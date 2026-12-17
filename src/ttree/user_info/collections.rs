//! One representation for the TMap and TList pointer streams in UserInfo.
//! Positions, not string contents, identify objects when references are relocated.
use super::{BudgetArray, Error, MemoryBudget, ObjectMap, Pointer, Span, Wire};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    String,
    List,
    Map,
}

pub(super) struct Node {
    position: usize,
    status: (u32, u32),
    kind: Kind,
    name: Span,
    links: Option<BudgetArray<Option<Link>>>,
}

struct Link {
    target: Option<Node>,
    option: Option<Span>,
}

/// A borrowed TMap, TList or TObjString inside TTree UserInfo.
/// Inspect maps with [`pairs`](Self::pairs), lists with [`entries`](Self::entries)
/// and strings with [`string_bytes`](Self::string_bytes). Null links are preserved.
#[derive(Clone, Copy)]
pub struct UserInfoValue<'a> {
    node: &'a Node,
    bytes: &'a [u8],
}

impl Node {
    pub(super) fn view<'a>(&'a self, bytes: &'a [u8]) -> UserInfoValue<'a> {
        UserInfoValue { node: self, bytes }
    }
}

impl<'a> UserInfoValue<'a> {
    /// The ROOT class of this value.
    pub fn class_name(self) -> &'static [u8] {
        match self.kind() {
            Kind::Map => b"TMap",
            Kind::List => b"TList",
            Kind::String => b"TObjString",
        }
    }

    /// Exact stored collection name or TObjString contents.
    pub fn name_bytes(self) -> &'a [u8] {
        self.node.name.bytes(self.bytes)
    }

    /// Exact TObjString contents, including non-UTF-8 bytes.
    pub fn string_bytes(self) -> Option<&'a [u8]> {
        (self.kind() == Kind::String).then(|| self.name_bytes())
    }

    /// Whether these links refer to the same object in the same tree metadata.
    pub fn same_target(self, other: Self) -> bool {
        std::ptr::eq(self.bytes, other.bytes) && self.position() == other.position()
    }

    /// Stored map pairs in wire order. Both keys and values may be null.
    pub fn pairs(self) -> Option<impl ExactSizeIterator<Item = (Option<Self>, Option<Self>)>> {
        (self.kind() == Kind::Map).then(|| {
            self.raw()
                .as_chunks::<2>()
                .0
                .iter()
                .map(move |pair| (self.target(&pair[0]), self.target(&pair[1])))
        })
    }

    /// Stored list targets and their byte-exact link options, in list order.
    pub fn entries(self) -> Option<impl ExactSizeIterator<Item = (Option<Self>, &'a [u8])>> {
        (self.kind() == Kind::List).then(|| {
            self.links()
                .map(|(value, option)| (value, option.expect("list option")))
        })
    }

    fn raw(self) -> &'a [Option<Link>] {
        self.node.links.as_ref().map_or(&[], BudgetArray::as_slice)
    }

    fn target(self, link: &'a Option<Link>) -> Option<Self> {
        link.as_ref()
            .expect("decoded link")
            .target
            .as_ref()
            .map(|node| node.view(self.bytes))
    }

    pub(crate) fn links(self) -> impl ExactSizeIterator<Item = (Option<Self>, Option<&'a [u8]>)> {
        self.raw().iter().map(move |link| {
            let option = link
                .as_ref()
                .expect("decoded link")
                .option
                .map(|span| span.bytes(self.bytes));
            (self.target(link), option)
        })
    }

    pub(crate) fn position(self) -> usize {
        self.node.position
    }
    pub(crate) fn status(self) -> (u32, u32) {
        self.node.status
    }
    pub(crate) fn kind(self) -> Kind {
        self.node.kind
    }
}

// A recursive object must not expand into an unbounded tree. Each stored
// edge is charged to the file and references retain the original position.
const MAX_DEPTH: usize = 16;

pub(super) fn read(
    position: usize,
    class: &[u8],
    body: Wire<'_>,
    map: &mut ObjectMap,
    budget: &MemoryBudget,
) -> Result<Node, Error> {
    Reader {
        map,
        budget,
        path: [0; MAX_DEPTH],
    }
    .node(position, class, body, 0)
}

struct Reader<'a> {
    map: &'a mut ObjectMap,
    budget: &'a MemoryBudget,
    path: [usize; MAX_DEPTH],
}

impl Reader<'_> {
    fn node(
        &mut self,
        position: usize,
        class: &[u8],
        mut body: Wire<'_>,
        depth: usize,
    ) -> Result<Node, Error> {
        if depth == MAX_DEPTH || self.path[..depth].contains(&position) {
            return Err(body.unsupported("cyclic or deeply nested UserInfo collection"));
        }
        self.path[depth] = position;
        let kind = match class {
            b"TMap" => Kind::Map,
            b"TList" => Kind::List,
            b"TObjString" => Kind::String,
            _ => return Err(body.unsupported("UserInfo collection object class")),
        };
        let (version, mut frame) = body.frame_any()?;
        let status = match (kind, version) {
            (Kind::Map, 1 | 2) => (0, 0),
            (Kind::Map, 3) | (Kind::List, 5) | (Kind::String, 1) => frame.tobject_status()?,
            _ => return Err(frame.unsupported("UserInfo collection object version")),
        };
        let name = if kind == Kind::Map && version == 1 {
            Span::default()
        } else {
            Span::of(frame.string()?, frame.bytes)
        };
        let links = if kind == Kind::String {
            None
        } else {
            let count = frame.count()?;
            let (arity, minimum) = if kind == Kind::Map { (2, 8) } else { (1, 5) };
            if count > frame.remaining() / minimum {
                return Err(frame.bad("UserInfo collection count exceeds its frame"));
            }
            let mut links = BudgetArray::empty_slots(self.budget, count * arity)?;
            for slot in links.as_mut_slice() {
                let (at, pointer) = resolve(&mut frame, self.map)?;
                let target = match pointer {
                    Pointer::Null => None,
                    Pointer::Object { class, body } => {
                        Some(self.node(at, class, body, depth + 1)?)
                    }
                    Pointer::Reference(_) => return Err(frame.bad("indirect collection reference")),
                };
                let option = if kind == Kind::List {
                    Some(Span::of(
                        crate::strings::read_value(&mut frame)?,
                        frame.bytes,
                    ))
                } else {
                    None
                };
                *slot = Some(Link { target, option });
            }
            Some(links)
        };
        frame.finish()?;
        body.finish()?;
        Ok(Node {
            position,
            status,
            kind,
            name,
            links,
        })
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::UserInfoStringPair;

    #[test]
    fn cyclic_collections_stop_before_expanding_the_reference() {
        // A v2 map containing a null key and a reference to itself.
        let mut bytes = Vec::from(b"\x40\0\0\x1c\xff\xff\xff\xffTMap\0\x40\0\0\x0f\0\x02\0");
        bytes.extend_from_slice(&1u32.to_be_bytes());
        bytes.extend_from_slice(&0u32.to_be_bytes());
        bytes.extend_from_slice(&2u32.to_be_bytes());
        let budget = MemoryBudget::new(4096).unwrap();
        let mut map = ObjectMap {
            marks: budget.allocate_buffer(bytes.len()).unwrap(),
            base: 0,
        };
        let mut wire = Wire::new(&bytes, 0);
        let Pointer::Object { class, body } = wire.pointer(&mut map).unwrap() else {
            panic!()
        };
        let error = read(0, class, body, &mut map, &budget).err().unwrap();
        assert_eq!(error.kind, crate::ErrorKind::Unsupported);
    }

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
            let map = read(0, b"TMap", Wire::new(&data, 0), &mut references, &budget).unwrap();
            let map = map.view(&data).string_map().unwrap();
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
