use super::{BudgetArray, Error, MemoryBudget, ObjectMap, Pointer, Span, Wire};

pub(super) enum StringCollection {
    Map(StringMap),
    List(StringList),
}

pub(super) struct StringMap {
    name: Span,
    pairs: BudgetArray<Pair>,
}

#[derive(Clone, Copy, Default)]
struct Pair {
    key: Option<Span>,
    value: Option<Span>,
}

pub(super) struct StringList {
    name: Span,
    elements: BudgetArray<Element>,
}

#[derive(Clone, Copy, Default)]
struct Element {
    value: Option<Span>,
    option: Span,
}

/// A stored TMap with string or null objects, in serialized order.
#[derive(Clone, Copy)]
pub struct UserInfoStringMap<'a> {
    source: &'a StringMap,
    bytes: &'a [u8],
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

    pub fn pairs(self) -> impl ExactSizeIterator<Item = UserInfoStringPair<'a>> {
        self.source
            .pairs
            .as_slice()
            .iter()
            .map(move |pair| UserInfoStringPair {
                key: pair.key.map(|span| span.bytes(self.bytes)),
                value: pair.value.map(|span| span.bytes(self.bytes)),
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

    pub fn entries(self) -> impl ExactSizeIterator<Item = UserInfoStringElement<'a>> {
        self.source
            .elements
            .as_slice()
            .iter()
            .map(move |link| UserInfoStringElement {
                value: link.value.map(|span| span.bytes(self.bytes)),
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
    if version != 3 {
        return Err(frame.unsupported("UserInfo TMap version"));
    }
    frame.tobject()?;
    let name = Span::of(frame.string()?, frame.bytes);
    let count = frame.count()?;
    if count > frame.remaining() / 8 {
        return Err(frame.bad("TMap pair count exceeds its frame"));
    }
    let mut pairs = BudgetArray::filled(budget, count, Pair::default(), frame.origin())?;
    for pair in pairs.as_mut_slice() {
        pair.key = read_string(&mut frame, map)?;
        pair.value = read_string(&mut frame, map)?;
    }
    frame.finish()?;
    body.finish()?;
    Ok(StringMap { name, pairs })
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
    frame.tobject()?;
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
    Ok(StringList { name, elements })
}

fn read_string(input: &mut Wire<'_>, map: &mut ObjectMap) -> Result<Option<Span>, Error> {
    let pointer = match input.pointer(map)? {
        Pointer::Reference(at) => {
            let mut target = Wire::new(input.bytes, input.origin());
            target.at = at;
            target.pointer(map)?
        }
        pointer => pointer,
    };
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
            frame.tobject()?;
            let bytes = frame.string()?;
            let span = Span::of(bytes, frame.bytes);
            frame.finish()?;
            body.finish()?;
            Ok(Some(span))
        }
        _ => Err(input.unsupported("UserInfo collection object class")),
    }
}
