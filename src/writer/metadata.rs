use super::{
    builtin_metadata::CLASSES,
    encode::{Counter as ByteCounter, Encoder},
};
use std::io::{self, Seek, Write};

pub(crate) struct Class {
    pub name: &'static [u8],
    pub version: u32,
    pub checksum: u32,
    pub elements: &'static [Element],
}
pub(crate) struct Counter {
    pub version: u32,
    pub name: &'static [u8],
    pub class: &'static [u8],
}
pub(crate) struct Element {
    pub kind: &'static [u8],
    pub version: u16,
    pub name: &'static [u8],
    pub title: &'static [u8],
    pub type_code: u32,
    pub size: u32,
    pub array_len: u32,
    pub array_dim: u32,
    pub max_index: [u32; 5],
    pub type_name: &'static [u8],
    pub base_version: Option<u32>,
    pub counter: Option<Counter>,
    pub stl: Option<(u32, u32)>,
}

/// Encode declarations using Rust ROOT framing, rather than copying serialized
/// producer bytes. Static declarations contain no offsets, references or data.
#[derive(Clone, Copy)]
pub(crate) enum Profile {
    Scalar,
    Physics,
    Clones,
}
impl Profile {
    pub(crate) fn for_target(name: Option<&[u8]>) -> Self {
        match name {
            None => Self::Scalar,
            Some(b"TClonesArray") => Self::Clones,
            Some(_) => Self::Physics,
        }
    }
    fn tables(self) -> [&'static [Class]; 3] {
        [
            CLASSES,
            if matches!(self, Self::Scalar) {
                &[]
            } else {
                super::physics_metadata::CLASSES
            },
            if matches!(self, Self::Clones) {
                super::clones_metadata::CLASSES
            } else {
                &[]
            },
        ]
    }
    pub(super) fn emit<W: Write + Seek>(self, e: &mut Encoder<'_, W>) -> io::Result<()> {
        let list = e.begin_frame(5)?;
        e.tobject()?;
        e.string(b"")?;
        e.u32(
            self.tables()
                .iter()
                .map(|classes| classes.len() as u32)
                .sum(),
        )?;
        for class in self.tables().into_iter().flatten() {
            let (object, _) = e.object(b"TStreamerInfo")?;
            let info = e.begin_frame(10)?;
            e.named(class.name, b"")?;
            e.u32(class.checksum)?;
            e.u32(class.version)?;
            let (elements_object, _) = e.object(b"TObjArray")?;
            let elements = e.array(class.elements.len())?;
            for el in class.elements {
                let (object, _) = e.object(el.kind)?;
                let derived = e.begin_frame(el.version)?;
                let base = e.begin_frame(4)?;
                e.named(el.name, el.title)?;
                e.u32(el.type_code)?;
                e.u32(el.size)?;
                e.u32(el.array_len)?;
                e.u32(el.array_dim)?;
                for index in el.max_index {
                    e.u32(index)?;
                }
                e.string(el.type_name)?;
                e.end_frame(base)?;
                if let Some(version) = el.base_version {
                    e.u32(version)?;
                }
                if let Some(counter) = &el.counter {
                    e.u32(counter.version)?;
                    e.string(counter.name)?;
                    e.string(counter.class)?;
                }
                if let Some((kind, contained)) = el.stl {
                    e.u32(kind)?;
                    e.u32(contained)?;
                }
                e.end_frame(derived)?;
                e.end_frame(object)?;
            }
            e.end_frame(elements)?;
            e.end_frame(elements_object)?;
            e.end_frame(info)?;
            e.end_frame(object)?;
            e.u8(0)?; // Empty TList per-element option, distinct from TString.
        }
        e.end_frame(list)
    }
    pub(super) fn size(self) -> io::Result<usize> {
        let mut sink = ByteCounter::default();
        let mut e = Encoder {
            sink: &mut sink,
            pos: 0,
            base: 0,
        };
        self.emit(&mut e)?;
        Ok(e.pos as usize)
    }
    pub(crate) fn resident_bytes(self) -> u64 {
        let tables = self.tables();
        let mut bytes: usize = tables
            .iter()
            .map(|table| std::mem::size_of_val(*table))
            .sum();
        for class in tables.into_iter().flatten() {
            bytes += class.name.len() + std::mem::size_of_val(class.elements);
            for element in class.elements {
                bytes += element.kind.len()
                    + element.name.len()
                    + element.title.len()
                    + element.type_name.len();
                if let Some(counter) = &element.counter {
                    bytes += counter.name.len() + counter.class.len();
                }
            }
        }
        bytes as u64
    }
}
pub(crate) fn declaration(name: &[u8], version: u16) -> Option<&'static Class> {
    Profile::Clones
        .tables()
        .into_iter()
        .flatten()
        .find(|class| class.name == name && class.version == version as u32)
}
pub(super) fn target_schema(
    budget: &crate::MemoryBudget,
    tree: &[u8],
    field: &[u8],
) -> Result<crate::Schema, crate::Error> {
    let evidence = |name: &'static [u8]| {
        let class = CLASSES
            .iter()
            .find(|class| class.name == name)
            .expect("qualified built-in declaration");
        crate::MetadataClass {
            name: class.name,
            version: class.version as u16,
            checksum: Some(class.checksum),
        }
    };
    crate::Schema::build(
        budget,
        tree,
        &[evidence(b"TTree")],
        std::iter::once((
            field,
            Some(crate::Shape::Primitive(crate::PrimitiveType::I32)),
            [
                evidence(b"TBranch"),
                evidence(b"TLeaf"),
                evidence(b"TLeafI"),
            ]
            .into_iter(),
        )),
    )
}
