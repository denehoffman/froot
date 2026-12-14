use super::{BudgetArray, Error, MemoryBudget, ObjectMap, Pointer, Span, Wire};

pub(super) enum StringCollection {
    Map(StringMap),
    List(StringList),
}

#[derive(Clone, Copy)]
struct StoredString {
    position: usize,
    status: (u32, u32),
    value: Span,
}

#[derive(Clone, Copy)]
pub(crate) struct StringTarget<'a> {
    pub position: usize,
    pub status: (u32, u32),
    pub value: &'a [u8],
}

impl StoredString {
    fn target(self, bytes: &[u8]) -> StringTarget<'_> {
        StringTarget {
            position: self.position,
            status: self.status,
            value: self.value.bytes(bytes),
        }
    }
}

pub(crate) enum CollectionTarget<'a> {
    String(StringTarget<'a>),
    List(usize, UserInfoStringList<'a>),
}

pub(super) struct StringMap {
    status: (u32, u32),
    name: Span,
    pairs: BudgetArray<Pair>,
    lists: Option<BudgetArray<Option<(usize, StringList)>>>,
}

#[derive(Clone, Copy, Default)]
struct Pair {
    key: Option<StoredString>,
    value: Option<StoredString>,
}

pub(super) struct StringList {
    status: (u32, u32),
    name: Span,
    elements: BudgetArray<Element>,
}

#[derive(Clone, Copy, Default)]
struct Element {
    value: Option<StoredString>,
    option: Span,
}

/// A stored TMap with string or null objects, in serialized order.
#[derive(Clone, Copy)]
pub struct UserInfoStringMap<'a> {
    source: &'a StringMap,
    bytes: &'a [u8],
}

/// A TMap with string keys and nested string lists, such as DecayProductMap.
#[derive(Clone, Copy)]
pub struct UserInfoStringListMap<'a>(pub(super) UserInfoStringMap<'a>);

/// One stored string key and its list of string values.
#[derive(Clone, Copy)]
pub struct UserInfoStringListPair<'a> {
    pub key: Option<&'a [u8]>,
    pub value: Option<UserInfoStringList<'a>>,
}

impl<'a> UserInfoStringListMap<'a> {
    pub fn name_bytes(self) -> &'a [u8] {
        self.0.name_bytes()
    }

    pub fn pairs(self) -> impl ExactSizeIterator<Item = UserInfoStringListPair<'a>> {
        let lists = self.0.source.lists.as_ref().expect("list values");
        self.0
            .source
            .pairs
            .as_slice()
            .iter()
            .zip(lists.as_slice())
            .map(move |(pair, list)| UserInfoStringListPair {
                key: pair.key.map(|item| item.value.bytes(self.0.bytes)),
                value: list.as_ref().map(|(_, list)| list.view(self.0.bytes)),
            })
    }
}

/// The byte-exact key and value of a TMap link.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UserInfoStringPair<'a> {
    pub key: Option<&'a [u8]>,
    pub value: Option<&'a [u8]>,
}

/// A nested TList with string or null objects and their original link options.
#[derive(Clone, Copy)]
pub struct UserInfoStringList<'a> {
    source: &'a StringList,
    bytes: &'a [u8],
}

/// The byte-exact value and option of one nested TList link.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UserInfoStringElement<'a> {
    pub value: Option<&'a [u8]>,
    pub option: &'a [u8],
}

impl StringMap {
    pub(super) fn view<'a>(&'a self, bytes: &'a [u8]) -> UserInfoStringMap<'a> {
        UserInfoStringMap {
            source: self,
            bytes,
        }
    }
}

impl<'a> UserInfoStringMap<'a> {
    pub fn name_bytes(self) -> &'a [u8] {
        self.source.name.bytes(self.bytes)
    }

    pub(crate) fn status(self) -> (u32, u32) {
        self.source.status
    }

    pub(super) fn has_lists(self) -> bool {
        self.source.lists.is_some()
    }

    pub(crate) fn targets(self) -> impl Iterator<Item = Option<CollectionTarget<'a>>> {
        let string = move |s: StoredString| CollectionTarget::String(s.target(self.bytes));
        self.source
            .pairs
            .as_slice()
            .iter()
            .enumerate()
            .flat_map(move |(index, pair)| {
                let value = if let Some(lists) = &self.source.lists {
                    lists.as_slice()[index]
                        .as_ref()
                        .map(|(at, list)| CollectionTarget::List(*at, list.view(self.bytes)))
                } else {
                    pair.value.map(string)
                };
                [pair.key.map(string), value]
            })
    }

    pub fn pairs(self) -> impl ExactSizeIterator<Item = UserInfoStringPair<'a>> {
        self.source
            .pairs
            .as_slice()
            .iter()
            .map(move |pair| UserInfoStringPair {
                key: pair.key.map(|item| item.value.bytes(self.bytes)),
                value: pair.value.map(|item| item.value.bytes(self.bytes)),
            })
    }
}

impl StringList {
    pub(super) fn view<'a>(&'a self, bytes: &'a [u8]) -> UserInfoStringList<'a> {
        UserInfoStringList {
            source: self,
            bytes,
        }
    }
}

impl<'a> UserInfoStringList<'a> {
    pub fn name_bytes(self) -> &'a [u8] {
        self.source.name.bytes(self.bytes)
    }

    pub(crate) fn status(self) -> (u32, u32) {
        self.source.status
    }

    pub(crate) fn targets(self) -> impl Iterator<Item = (Option<StringTarget<'a>>, &'a [u8])> {
        self.source.elements.as_slice().iter().map(move |link| {
            (
                link.value.map(|item| item.target(self.bytes)),
                link.option.bytes(self.bytes),
            )
        })
    }

    pub fn entries(self) -> impl ExactSizeIterator<Item = UserInfoStringElement<'a>> {
        self.source
            .elements
            .as_slice()
            .iter()
            .map(move |link| UserInfoStringElement {
                value: link.value.map(|item| item.value.bytes(self.bytes)),
                option: link.option.bytes(self.bytes),
            })
    }
}

pub(super) fn read_map(
    mut body: Wire<'_>,
    map: &mut ObjectMap,
    budget: &MemoryBudget,
) -> Result<StringMap, Error> {
    let (version, mut frame) = body.frame_any()?;
    let mut status = (0, 0);
    let name = match version {
        1 => Span::default(),
        2 => Span::of(frame.string()?, frame.bytes),
        3 => {
            status = frame.tobject_status()?;
            Span::of(frame.string()?, frame.bytes)
        }
        _ => return Err(frame.unsupported("UserInfo TMap version")),
    };
    let count = frame.count()?;
    if count > frame.remaining() / 8 {
        return Err(frame.bad("TMap pair count exceeds its frame"));
    }
    let mut pairs = BudgetArray::filled(budget, count, Pair::default(), frame.origin())?;
    let mut lists = None;
    let mut has_strings = false;
    for (index, pair) in pairs.as_mut_slice().iter_mut().enumerate() {
        pair.key = read_string(&mut frame, map)?;
        let (at, pointer) = resolve(&mut frame, map)?;
        if let Pointer::Object {
            class: b"TList",
            body,
        } = pointer
        {
            if lists.is_none() {
                lists = Some(BudgetArray::empty_slots(budget, count)?);
            }
            lists.as_mut().expect("list slots").as_mut_slice()[index] =
                Some((at, read_list(body, map, budget)?));
        } else {
            pair.value = string_body(&frame, at, pointer)?;
            has_strings |= pair.value.is_some();
        }
    }
    if has_strings && lists.is_some() {
        return Err(frame.unsupported("mixed string and list map values"));
    }
    frame.finish()?;
    body.finish()?;
    Ok(StringMap {
        name,
        pairs,
        lists,
        status,
    })
}

pub(super) fn read_list(
    mut body: Wire<'_>,
    map: &mut ObjectMap,
    budget: &MemoryBudget,
) -> Result<StringList, Error> {
    let (version, mut frame) = body.frame_any()?;
    if version != 5 {
        return Err(frame.unsupported("nested UserInfo TList version"));
    }
    let status = frame.tobject_status()?;
    let name = Span::of(frame.string()?, frame.bytes);
    let count = frame.count()?;
    if count > frame.remaining() / 5 {
        return Err(frame.bad("nested TList link count exceeds its frame"));
    }
    let mut elements = BudgetArray::filled(budget, count, Element::default(), frame.origin())?;
    for link in elements.as_mut_slice() {
        link.value = read_string(&mut frame, map)?;
        link.option = Span::of(crate::strings::read_value(&mut frame)?, frame.bytes);
    }
    frame.finish()?;
    body.finish()?;
    Ok(StringList {
        name,
        elements,
        status,
    })
}

fn read_string(input: &mut Wire<'_>, map: &mut ObjectMap) -> Result<Option<StoredString>, Error> {
    let (at, pointer) = resolve(input, map)?;
    string_body(input, at, pointer)
}

fn resolve<'a>(input: &mut Wire<'a>, map: &mut ObjectMap) -> Result<(usize, Pointer<'a>), Error> {
    let mut position = input.at;
    let pointer = match input.pointer(map)? {
        Pointer::Reference(at) => {
            position = at;
            let mut target = Wire::new(input.bytes, input.origin());
            target.at = at;
            target.pointer(map)?
        }
        pointer => pointer,
    };
    Ok((position, pointer))
}

fn string_body(
    input: &Wire<'_>,
    position: usize,
    pointer: Pointer<'_>,
) -> Result<Option<StoredString>, Error> {
    match pointer {
        Pointer::Null => Ok(None),
        Pointer::Object {
            class: b"TObjString",
            mut body,
        } => {
            let (version, mut frame) = body.frame_any()?;
            if version != 1 {
                return Err(frame.unsupported("UserInfo collection TObjString version"));
            }
            let status = frame.tobject_status()?;
            let bytes = frame.string()?;
            let span = Span::of(bytes, frame.bytes);
            frame.finish()?;
            body.finish()?;
            Ok(Some(StoredString {
                position,
                status,
                value: span,
            }))
        }
        _ => Err(input.unsupported("UserInfo collection object class")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn historical_map_frames_preserve_pairs_with_and_without_a_stored_name() {
        fn frame(version: u16, body: &[u8]) -> Vec<u8> {
            let count = 0x4000_0000 | (2 + body.len() as u32);
            [count.to_be_bytes().as_slice(), &version.to_be_bytes(), body].concat()
        }

        let key = frame(1, b"\x00\x01\x00\x00\x00\x00\x00\x00\x00\x00\x03pid");
        let mut pointer = Vec::from(b"\xff\xff\xff\xffTObjString\0");
        pointer.extend_from_slice(&key);
        let count = 0x4000_0000 | pointer.len() as u32;

        let budget = MemoryBudget::new(4096).unwrap();
        for (version, prefix, name) in [(1, &b""[..], &b""[..]), (2, b"\x03map", b"map")] {
            let body = [
                prefix,
                &1u32.to_be_bytes(),
                &count.to_be_bytes(),
                &pointer,
                &0u32.to_be_bytes(),
            ]
            .concat();
            let data = frame(version, &body);
            let mut references = ObjectMap {
                marks: budget.allocate_buffer(data.len()).unwrap(),
                base: 0,
            };
            let map = read_map(Wire::new(&data, 0), &mut references, &budget).unwrap();
            let map = map.view(&data);
            assert_eq!(map.name_bytes(), name);
            let mut pairs = map.pairs();
            assert_eq!(
                pairs.next(),
                Some(UserInfoStringPair {
                    key: Some(b"pid"),
                    value: None,
                }),
            );
            assert_eq!(pairs.next(), None);
        }
    }
}
