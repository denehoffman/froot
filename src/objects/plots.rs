//! Shared, budgeted ROOT plot fields and counted object boundaries.
use super::{
    UserInfoProperties, binding,
    declaration::{Class, Counter, Element},
};
use crate::resources::BudgetArray;
use crate::wire::{Encoder, ObjectMap, Pointer, Wire};
use crate::{
    Directory, Error, ErrorKind, KeyDescriptor, MemoryBudget, SourceCatalog, io::ByteSource,
};
use crate::{SourceClass, SourceCounter};
use std::io::{self, Seek, Write};

pub(super) enum Values<T> {
    Owned(Vec<T>),
    Loaded(BudgetArray<T>),
}

impl<T> Values<T> {
    pub(super) fn as_slice(&self) -> &[T] {
        match self {
            Self::Owned(values) => values,
            Self::Loaded(values) => values.as_slice(),
        }
    }

    pub(super) fn as_mut_slice(&mut self) -> &mut [T] {
        match self {
            Self::Owned(values) => values,
            Self::Loaded(values) => values.as_mut_slice(),
        }
    }
}

impl<T: Copy> Values<T> {
    pub(super) fn copy_from(values: &[T], budget: &MemoryBudget) -> Result<Self, Error> {
        let Some(&first) = values.first() else {
            return Ok(Self::Owned(Vec::new()));
        };
        let mut data = BudgetArray::filled(budget, values.len(), first, 0)?;
        data.as_mut_slice().copy_from_slice(values);
        Ok(Self::Loaded(data))
    }
}

pub(super) struct Name {
    pub(super) properties: UserInfoProperties,
    pub(super) name: Values<u8>,
    pub(super) title: Values<u8>,
}

impl Name {
    pub(super) fn new(name: &[u8]) -> Self {
        Self {
            properties: UserInfoProperties::default(),
            name: Values::Owned(name.to_vec()),
            title: Values::Owned(Vec::new()),
        }
    }
}

pub(super) fn properties(wire: &mut Wire<'_>) -> Result<UserInfoProperties, Error> {
    let (unique_id, bits) = wire.tobject_status()?;
    Ok(UserInfoProperties {
        unique_id,
        status_bits: bits & !binding::LIFETIME_BITS,
    })
}

impl Name {
    pub(super) fn read(wire: &mut Wire<'_>, budget: &MemoryBudget) -> Result<Self, Error> {
        let mut wire = wire.frame(1)?;
        let properties = properties(&mut wire)?;
        let name = Values::copy_from(wire.string()?, budget)?;
        let title = Values::copy_from(wire.string()?, budget)?;
        wire.finish()?;
        Ok(Self {
            properties,
            name,
            title,
        })
    }

    pub(super) fn write<W: Write + Seek>(&self, encoder: &mut Encoder<'_, W>) -> io::Result<()> {
        encoder.named_with_status(
            self.name.as_slice(),
            self.title.as_slice(),
            self.properties.unique_id,
            self.properties.status_bits | crate::wire::K_NOT_DELETED,
        )
    }
}

pub(super) fn doubles<const N: usize>(wire: &mut Wire<'_>) -> Result<[f64; N], Error> {
    let mut values = [0.; N];
    for value in &mut values {
        *value = f64::from_bits(wire.u64()?);
    }
    Ok(values)
}

pub(super) fn read_frame<const N: usize>(
    wire: &mut Wire<'_>,
    version: u16,
) -> Result<[u8; N], Error> {
    let mut frame = wire.frame(version)?;
    let data = frame.take(N)?.try_into().unwrap();
    frame.finish()?;
    Ok(data)
}

pub(super) fn write_frame<W: Write + Seek>(
    encoder: &mut Encoder<'_, W>,
    version: u16,
    body: &[u8],
) -> io::Result<()> {
    let frame = encoder.begin_frame(version)?;
    encoder.bytes(body)?;
    encoder.end_frame(frame)
}

// Class tags are relative to the enclosing key, including for objects nested
// inside a graph or profile. Ordinary histograms have only null pointers.
pub(super) struct Pointers {
    key_bytes: usize,
    map: Option<ObjectMap>,
    pub catalog: Option<SourceCatalog>,
    pub depth: usize,
    pub height: usize,
    pub members: super::native::References,
}

impl Pointers {
    pub fn new(key_bytes: usize) -> Self {
        Self {
            key_bytes,
            map: None,
            catalog: None,
            depth: 0,
            height: 0,
            members: Default::default(),
        }
    }

    pub fn pointer<'a>(
        &mut self,
        wire: &mut Wire<'a>,
        budget: &MemoryBudget,
    ) -> Result<Pointer<'a>, Error> {
        if wire.clone().u32()? == 0 {
            wire.u32()?;
            return Ok(Pointer::Null);
        }
        if self.map.is_none() {
            self.map = Some(ObjectMap {
                marks: budget.allocate_at(wire.bytes.len(), "object tags", wire.origin())?,
                base: self.key_bytes,
            });
        }
        wire.pointer(self.map.as_mut().unwrap())
    }

    pub fn next<'a>(
        &mut self,
        wire: &mut Wire<'a>,
        budget: &MemoryBudget,
        expected: &[u8],
    ) -> Result<Option<Wire<'a>>, Error> {
        match self.pointer(wire, budget)? {
            Pointer::Null => Ok(None),
            Pointer::Object { class, body } if class == expected => Ok(Some(body)),
            _ => Err(wire.unsupported("unexpected plot pointer type or shared object")),
        }
    }
}

pub(super) fn read<S: ByteSource, L, T>(
    directory: &Directory<'_, S>,
    key: &KeyDescriptor<'_>,
    class: &[u8],
    qualify: impl FnOnce(&SourceCatalog) -> Option<L>,
    parse: impl FnOnce(&mut Wire<'_>, &MemoryBudget, &L, &mut Pointers) -> Result<T, Error>,
) -> Result<T, Error> {
    let (catalog, budget) = directory.named_object_context()?;
    let layout = qualify(&catalog).ok_or_else(|| {
        Error::new(
            ErrorKind::Unsupported,
            "unqualified plot class dictionary",
            key.offset(),
            0,
        )
    })?;

    let payload = directory.named_object_payload(key, class)?;
    let mut wire = Wire::new(
        payload.as_slice(),
        key.offset() + u64::from(key.key_bytes()),
    )
    .in_compressed_unit(key.compressed_extent());
    let mut pointers = Pointers::new(key.key_bytes() as usize);
    pointers.catalog = Some(catalog);
    let plot = parse(&mut wire, &budget, &layout, &mut pointers)?;
    wire.finish()?;
    Ok(plot)
}
pub(super) struct Style {
    line: [u8; 6],
    fill: [u8; 4],
    marker: [u8; 8],
}

impl Default for Style {
    fn default() -> Self {
        Self {
            line: [2, 90, 0, 1, 0, 1],
            fill: [0, 0, 3, 233],
            marker: [0, 1, 0, 1, 63, 128, 0, 0],
        }
    }
}

impl Style {
    pub fn graph() -> Self {
        Self {
            line: [0, 1, 0, 1, 0, 1],
            fill: [0, 0, 3, 232],
            ..Self::default()
        }
    }

    pub fn read(wire: &mut Wire<'_>, style: u16, marker: u16) -> Result<Self, Error> {
        Ok(Self {
            line: read_frame(wire, style)?,
            fill: read_frame(wire, style)?,
            marker: read_frame(wire, marker)?,
        })
    }

    pub fn write<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
        write_frame(e, 2, &self.line)?;
        write_frame(e, 2, &self.fill)?;
        write_frame(e, 3, &self.marker)
    }
}

pub(super) fn matches(catalog: &SourceCatalog, class: &Class) -> Option<SourceClass> {
    qualified(
        catalog,
        class.name,
        class.version as u16,
        class.checksum,
        class.elements,
    )
}
pub(super) const fn base(class: &Class, title: &'static [u8], size: u32) -> Element {
    Element::base(
        class.name,
        title,
        class.version as u16,
        class.checksum,
        size,
    )
}

pub(super) fn qualified(
    catalog: &SourceCatalog,
    name: &[u8],
    version: u16,
    checksum: u32,
    fields: &[Element],
) -> Option<SourceClass> {
    let source = catalog.resolve(name, Some(version)).ok()?;
    let members = source.members();
    if source.checksum() != Some(checksum) || members.len() != fields.len() {
        return None;
    }
    let valid = members.zip(fields).all(|(member, expected)| {
        same_field(&member, expected, version)
            && (member.base_version.map(u32::from) == expected.base_version
                || (matches!(name, b"TH1" | b"TGraph")
                    && member.name == b"TAttMarker"
                    && member.base_version == Some(2)))
            && member.base_checksum == expected.base_version.map(|_| expected.max_index[1])
    });
    valid.then_some(source)
}

pub(super) fn same_field(
    member: &crate::decoder::SourceMember<'_>,
    expected: &Element,
    version: u16,
) -> bool {
    member.name == expected.name
        && member.streamer_kind == expected.kind
        && member.matches_type_name(expected.type_name)
        && member.type_code == expected.type_code
        && member.array_len == expected.array_len
        && member.array_dim == expected.array_dim
        && member.counter
            == expected.counter.as_ref().map(|counter| SourceCounter {
                version: if counter.class == member.declaring_class {
                    u32::from(version)
                } else {
                    counter.version
                },
                name: counter.name,
                class: counter.class,
            })
}

pub(super) const NAMED: Element = {
    let mut element = Element::base(
        b"TNamed",
        b"The basis for a named object (name, title)",
        1,
        0xdfb74a3c,
        64,
    );
    element.type_code = 67;
    element
};

pub(super) const fn count(name: &'static [u8], title: &'static [u8]) -> Element {
    Element::member(b"TStreamerBasicType", name, title, b"int", 6, 4)
}

pub(super) const fn pointer(
    name: &'static [u8],
    title: &'static [u8],
    type_name: &'static [u8],
    code: u32,
    version: u32,
    count: &'static [u8],
    class: &'static [u8],
) -> Element {
    let mut element = Element::member(b"TStreamerBasicPointer", name, title, type_name, code, 8);
    element.counter = Some(Counter {
        version,
        name: count,
        class,
    });
    element
}
