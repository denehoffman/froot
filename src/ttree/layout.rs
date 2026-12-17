//! Class-version evidence for TTree and TBranch. Feature frames are
//! independent, even when a legacy branch appears in a newer tree.
use super::*;
use crate::objects::declaration::{Class, Element};

// TNtuple and TNtupleD wrap an ordinary TTree followed by the number
// of variables. Both declarations come from native_objects/trees.root.
const TUPLE_MEMBERS: &[Element] = &[
    Element::base(
        b"TTree",
        b"Tree descriptor (the main ROOT I/O class)",
        20,
        1919213695,
        768,
    ),
    Element::scalar(b"fNvar", b"Number of columns", PrimitiveType::I32),
];
static FLOAT: Class = Class::new(b"TNtuple", 2, 3097828523, TUPLE_MEMBERS);
static DOUBLE: Class = Class::new(b"TNtupleD", 1, 2380847219, TUPLE_MEMBERS);

#[derive(Clone, Copy)]
pub(crate) enum TreeClass {
    Tree,
    Ntuple,
    NtupleD,
}

impl TreeClass {
    pub(crate) fn named(name: &[u8]) -> Self {
        match name {
            b"TNtuple" => Self::Ntuple,
            b"TNtupleD" => Self::NtupleD,
            _ => Self::Tree,
        }
    }
    pub(crate) fn from_schema(schema: &Schema) -> Self {
        schema
            .metadata_classes()
            .next()
            .map_or(Self::Tree, |m| Self::named(m.name))
    }
    pub(crate) fn tuple(self) -> Option<(&'static Class, PrimitiveType)> {
        match self {
            Self::Tree => None,
            Self::Ntuple => Some((&FLOAT, PrimitiveType::F32)),
            Self::NtupleD => Some((&DOUBLE, PrimitiveType::F64)),
        }
    }
    pub(crate) fn name(self) -> &'static [u8] {
        self.tuple().map_or(b"TTree", |(class, _)| class.name)
    }
}

// Header counters and the trailing pointer inventory evolved separately.
// The version numbers are TTree class versions, independent of TFile.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum TreeTail {
    IndexArrays,
    Friends,
    UserInfo,
    BranchRef,
}

pub(super) struct TreeHeader {
    pub entries: u64,
    pub io: Option<u16>,
    pub tail: TreeTail,
}

impl TreeHeader {
    pub(super) fn read(version: u16, w: &mut Wire<'_>) -> Result<Self, Error> {
        use TreeTail::*;
        // Skip the fixed counters after fEntries and before any cluster ranges.
        let (floating, bytes, tail) = match version {
            5 => (true, 3 * 8 + 7 * 4, IndexArrays),
            9 => (true, 4 * 8 + 7 * 4, Friends),
            12 => (true, 4 * 8 + 7 * 4, UserInfo),
            15 | 16 => (false, 4 * 8 + 3 * 4 + 5 * 8, BranchRef),
            17 => (false, 4 * 8 + 4 * 4 + 5 * 8, BranchRef),
            18 => (false, 5 * 8 + 4 * 4 + 6 * 8, BranchRef),
            19 | 20 => (false, 5 * 8 + 4 * 4, BranchRef),
            _ => return Err(w.unsupported("ROOT metadata class version")),
        };
        let entries = entry_count(w, floating)?;
        w.take(bytes)?;
        if version >= 19 {
            let clusters = w.count()?;
            w.take(6 * 8)?;
            w.numeric_array(clusters, 8)?;
            w.numeric_array(clusters, 8)?;
        }
        let io = if version == 20 {
            let (io, supported) = w.io_features()?;
            if !supported {
                return Err(w.unsupported("TTree I/O feature bits"));
            }
            Some(io)
        } else {
            None
        };
        Ok(Self { entries, io, tail })
    }
}

impl TreeTail {
    pub(super) fn read(
        self,
        tree: &mut Wire<'_>,
        mut map: ObjectMap,
        stored: Option<crate::compression::StoredExtent>,
    ) -> Result<(Option<IndexLocation>, Option<user_info::Location>), Error> {
        let origin = tree.origin();
        let has_index = matches!(self, Self::UserInfo | Self::BranchRef);
        if has_index {
            skip_list(tree, &mut map, "tree alias class")?;
        }
        // Legacy TArrayD/TArrayI indices do not change positional reads.
        for width in [8, 4] {
            let n = tree.count()?;
            if has_index && n != 0 {
                return Err(tree.unsupported("legacy tree entry index"));
            }
            tree.take(
                n.checked_mul(width)
                    .ok_or_else(|| tree.bad("tree index extent"))?,
            )?;
        }
        if self == Self::IndexArrays {
            return Ok((None, None));
        }
        // Defer the index arrays until requested. They can be much
        // larger than all the branch descriptions combined.
        let index = if has_index {
            match tree.pointer(&mut map)? {
                Pointer::Null => None,
                Pointer::Object {
                    class: b"TTreeIndex",
                    body,
                } => Some(IndexLocation {
                    bytes: split::Span {
                        start: body.at,
                        len: body.remaining(),
                    },
                    origin: origin + body.at as u64,
                    stored,
                }),
                _ => return Err(tree.unsupported("TTree index class")),
            }
        } else {
            None
        };
        // Never follow a friend file name stored in an untrusted tree.
        skip_list(tree, &mut map, "tree friends class")?;
        if self == Self::Friends {
            return Ok((index, None));
        }
        let at = tree.at;
        let present = !matches!(tree.pointer(&mut map)?, Pointer::Null);
        if self == Self::BranchRef && tree.u32()? != 0 {
            return Err(tree.unsupported("tree auxiliary object"));
        }
        Ok((
            index,
            present.then_some(user_info::Location {
                at,
                origin,
                stored,
                map,
            }),
        ))
    }
}

fn skip_list(tree: &mut Wire<'_>, map: &mut ObjectMap, context: &'static str) -> Result<(), Error> {
    match tree.pointer(map)? {
        Pointer::Null
        | Pointer::Object {
            class: b"TList", ..
        } => Ok(()),
        _ => Err(tree.unsupported(context)),
    }
}

pub(super) fn entry_count(w: &mut Wire<'_>, floating: bool) -> Result<u64, Error> {
    if !floating {
        return w.entries();
    }
    let value = f64::from_bits(w.u64()?);
    if !(0.0..=9_007_199_254_740_992.0).contains(&value) || value.fract() != 0. {
        return Err(w.bad("invalid floating-point entry count"));
    }
    Ok(value as u64)
}

pub(super) struct BranchLayout {
    pub legacy_counts: bool,
    pub first_entry: bool,
    pub features: bool,
}

impl BranchLayout {
    pub fn select(version: u16, w: &Wire<'_>) -> Result<Self, Error> {
        let (legacy_counts, first_entry, features) = match version {
            8 | 9 => (true, false, false),
            10 => (false, false, false),
            11 | 12 => (false, true, false),
            13 => (false, true, true),
            _ => return Err(w.unsupported("ROOT metadata class version")),
        };
        Ok(Self {
            legacy_counts,
            first_entry,
            features,
        })
    }
    pub fn index(&self, w: &mut Wire<'_>, capacity: usize) -> Result<(Index, Index), Error> {
        let entries = Index::read(w, capacity, self.legacy_counts)?;
        let narrow = self.legacy_counts && w.clone().u8()? != 2;
        let seeks = if self.legacy_counts && !narrow {
            w.u8()?;
            let start = w.at;
            w.take(
                capacity
                    .checked_mul(8)
                    .ok_or_else(|| w.bad("basket seek count overflow"))?,
            )?;
            Index {
                start: start as u32,
                narrow,
            }
        } else {
            Index::read(w, capacity, narrow)?
        };
        Ok((entries, seeks))
    }
}

// Every index lives inside a bounded, counted TTree frame.
#[derive(Default, Clone, Copy)]
pub(super) struct Index {
    pub start: u32,
    pub narrow: bool,
}

impl Index {
    pub(super) fn get(self, bytes: &[u8], i: usize) -> u64 {
        let data = &bytes[self.start as usize..];
        if self.narrow {
            u64::from(u32::from_be_bytes(data.as_chunks::<4>().0[i]))
        } else {
            u64::from_be_bytes(data.as_chunks::<8>().0[i])
        }
    }

    fn read(w: &mut Wire<'_>, count: usize, narrow: bool) -> Result<Self, Error> {
        let start = w.numeric_array(count, if narrow { 4 } else { 8 })?;
        Ok(Self {
            start: start as u32,
            narrow,
        })
    }
}

pub(super) fn attribute(w: &mut Wire<'_>, size: usize) -> Result<u16, Error> {
    let (version, mut frame) = w.frame_any()?;
    if !matches!(version, 1 | 2) {
        return Err(frame.unsupported("TTree attribute version"));
    }
    frame.take(size)?;
    frame.finish()?;
    Ok(version)
}

#[derive(Clone, Copy)]
pub(super) struct Versions {
    pub class: TreeClass,
    pub tree: u16,
    pub line: u16,
    pub fill: u16,
    pub marker: u16,
    pub io: Option<u16>,
}

pub(super) const fn metadata_class(
    name: &'static [u8],
    version: u16,
) -> crate::MetadataClass<'static> {
    crate::MetadataClass {
        name,
        version,
        checksum: None,
    }
}
fn io_class(version: u16) -> crate::MetadataClass<'static> {
    crate::MetadataClass {
        name: b"ROOT::TIOFeatures",
        version,
        checksum: (version == 0).then_some(0x1aa12f10),
    }
}
pub(super) struct TreeClasses {
    classes: [crate::MetadataClass<'static>; 9],
    range: Range<usize>,
}

impl TreeClasses {
    pub(super) fn new(versions: Versions) -> Self {
        let array = metadata_class(b"TObjArray", 3);
        let tuple = versions.class.tuple();
        let classes = [
            tuple.map_or(array, |(class, _)| {
                metadata_class(class.name, class.version as u16)
            }),
            metadata_class(b"TTree", versions.tree),
            metadata_class(b"TNamed", 1),
            metadata_class(b"TObject", 1),
            metadata_class(b"TAttLine", versions.line),
            metadata_class(b"TAttFill", versions.fill),
            metadata_class(b"TAttMarker", versions.marker),
            versions.io.map_or(array, io_class),
            array,
        ];
        Self {
            classes,
            range: usize::from(tuple.is_none())..8 + usize::from(versions.io.is_some()),
        }
    }

    pub(super) fn as_slice(&self) -> &[crate::MetadataClass<'static>] {
        &self.classes[self.range.clone()]
    }
}

impl Metadata {
    pub(super) fn classes(&self) -> TreeClasses {
        TreeClasses::new(self.versions)
    }
}

impl Branch {
    pub(super) fn metadata_classes(
        self,
    ) -> impl Iterator<Item = crate::MetadataClass<'static>> + Clone {
        [
            metadata_class(b"TBranch", self.branch_version),
            metadata_class(b"TNamed", 1),
            metadata_class(b"TObject", 1),
            metadata_class(b"TAttFill", self.fill_version),
        ]
        .into_iter()
        .chain(self.io_version.map(io_class))
        .chain([metadata_class(b"TObjArray", 3)])
        .chain(
            [
                (self.leaf_classes != 0).then_some(metadata_class(b"TLeaf", 2)),
                self.object.then_some(metadata_class(b"TLeafObject", 4)),
                (self.leaf_classes & LEAF_C != 0).then_some(metadata_class(b"TLeafC", 1)),
                self.object.then_some(metadata_class(b"TBranchObject", 1)),
                self.element
                    .map(|e| metadata_class(b"TBranchElement", e.layout_version)),
                (self.leaf_classes & LEAF_ELEMENT != 0)
                    .then_some(metadata_class(b"TLeafElement", 1)),
            ]
            .into_iter()
            .flatten(),
        )
        .chain(
            LeafClass::ALL
                .into_iter()
                .filter(move |class| class.mask() & self.leaf_classes != 0)
                .map(|class| metadata_class(class.name(), class.version())),
        )
    }
}
