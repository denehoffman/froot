use super::clones;
use crate::resources::BudgetArray;
use crate::vector::{CLASS_VERSION, VectorClass, VectorProfile};
use crate::wire::{ObjectMap, Pointer, Wire};
use crate::{BudgetBuffer, Error, ErrorKind, Reservation};
use std::rc::Rc;

#[derive(Clone, Copy, Default)]
struct Span {
    at: usize,
    len: usize,
}
#[derive(Clone, Copy, Default)]
struct Class {
    name: Span,
    version: u16,
    checksum: u32,
    members: Span,
}
#[derive(Clone, Copy, Default)]
struct Member {
    name: Span,
    title: Span,
    kind: Span,
    type_name: Span,
    type_code: u32,
    size: u32,
    array_len: u32,
    array_dim: u32,
    max_index: [u32; 5],
    base_version: Option<u16>,
    counter: Option<Counter>,
    stl: Option<(u32, u32)>,
}
#[derive(Clone, Copy)]
struct Counter {
    version: u32,
    name: Span,
    class: Span,
}
/// The class and member that supply a variable-length array’s count.
#[derive(PartialEq, Eq)]
pub struct SourceCounter<'a> {
    pub version: u32,
    pub name: &'a [u8],
    pub class: &'a [u8],
}
struct CatalogData {
    bytes: BudgetBuffer,
    classes: BudgetArray<Class>,
    members: BudgetArray<Member>,
    rules: BudgetArray<Span>,
    origin: u64,
    key_bytes: usize,
    _charge: Reservation,
}
/// Owned validated source declarations. Retaining a class retains its catalog
/// and owner accounting; no descriptor performs I/O.
#[derive(Clone)]
pub struct SourceCatalog {
    data: Rc<CatalogData>,
}
/// An immutable handle to a class declaration in the source catalog.
#[derive(Clone)]
pub struct SourceClass {
    catalog: SourceCatalog,
    index: Option<usize>,
    base_checksum: Option<u32>,
    collection: Option<CollectionClass>,
    string: Option<crate::StringEncoding>,
}
#[derive(Clone, Copy)]
enum CollectionClass {
    Vector(VectorClass),
    Clones,
}

impl CollectionClass {
    fn name(self) -> &'static [u8] {
        match self {
            Self::Vector(vector) => vector.evidence().name,
            Self::Clones => clones::NAME,
        }
    }

    fn version(self) -> u16 {
        match self {
            Self::Vector(vector) => vector.evidence().version,
            Self::Clones => clones::VERSION,
        }
    }
}

/// Where the reader obtained a source class declaration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceBasis {
    StreamerInfo,
    KnownBase,
    /// Compiled standard collection identified by a stored class or member.
    KnownCollection,
    /// Compiled string class identified by its stored class name.
    KnownString,
}
/// Persistent type and layout evidence for one member or base class.
#[derive(PartialEq, Eq)]
pub struct SourceMember<'a> {
    pub declaring_class: &'a [u8],
    pub name: &'a [u8],
    pub title: &'a [u8],
    pub streamer_kind: &'a [u8],
    pub type_name: &'a [u8],
    pub type_code: u32,
    pub size: u32,
    pub array_len: u32,
    pub array_dim: u32,
    pub max_index: [u32; 5],
    pub base_version: Option<u16>,
    pub base_checksum: Option<u32>,
    pub counter: Option<SourceCounter<'a>>,
    pub stl: Option<(u32, u32)>,
}
impl SourceMember<'_> {
    /// Older ROOT dictionaries retain typedef spellings. This comparison
    /// does not change the recorded name or replace type-code checks.
    pub(crate) fn matches_type_name(&self, expected: &[u8]) -> bool {
        crate::objects::matches_type_name(self.type_name, expected)
    }
}

impl SourceCatalog {
    pub(crate) fn empty(budget: &crate::MemoryBudget) -> Result<Self, Error> {
        let charge = budget.reserve((size_of::<CatalogData>() + 2 * size_of::<usize>()) as u64)?;
        Ok(Self {
            data: Rc::new(CatalogData {
                bytes: budget.allocate_buffer(0)?,
                classes: BudgetArray::filled(budget, 0, Class::default(), 0)?,
                members: BudgetArray::filled(budget, 0, Member::default(), 0)?,
                rules: BudgetArray::filled(budget, 0, Span::default(), 0)?,
                origin: 0,
                key_bytes: 0,
                _charge: charge,
            }),
        })
    }

    pub(crate) fn primitive_vector(
        &self,
        profile: VectorProfile,
        checksum: Option<u32>,
    ) -> Result<SourceClass, Error> {
        self.vector_class(VectorClass::Primitive(profile.kind), checksum)
    }

    pub(crate) fn vector_class(
        &self,
        vector: VectorClass,
        checksum: Option<u32>,
    ) -> Result<SourceClass, Error> {
        let evidence = vector.evidence();
        if checksum.is_some_and(|checksum| Some(checksum) != evidence.checksum) {
            return Err(Error::codec(
                ErrorKind::Unsupported,
                "vector branch checksum",
            ));
        }
        if matches!(vector, VectorClass::Geant4(_))
            || self.classes().any(|class| class.name() == evidence.name)
        {
            if !self
                .classes()
                .any(|class| class.name() == evidence.name && class.version() == evidence.version)
            {
                return Err(Error::codec(
                    ErrorKind::Unsupported,
                    "unsupported vector class version",
                ));
            }
            let class = self.resolve(evidence.name, Some(evidence.version))?;
            if !class.matches_vector(vector) {
                return Err(Error::codec(
                    ErrorKind::Unsupported,
                    "contradictory vector StreamerInfo",
                ));
            }
            return Ok(class);
        }
        Ok(SourceClass {
            catalog: self.clone(),
            index: None,
            base_checksum: checksum,
            collection: Some(CollectionClass::Vector(vector)),
            string: None,
        })
    }

    /// ROOT can omit the outer custom StreamerInfo from the RNTuple catalog.
    /// In that case the qualified field declaration supplies its own identity.
    pub(crate) fn streamed_clones(
        &self,
        field: crate::MetadataClass<'_>,
    ) -> Result<SourceClass, Error> {
        if !clones::admits(field) {
            return Err(Error::codec(
                ErrorKind::Unsupported,
                "unqualified RNTuple TClonesArray declaration",
            ));
        }
        if self
            .classes()
            .any(|class| class.name() == field.name && class.version() == field.version)
        {
            return self.resolve(field.name, Some(field.version));
        }
        Ok(SourceClass {
            catalog: self.clone(),
            index: None,
            base_checksum: field.checksum,
            collection: Some(CollectionClass::Clones),
            string: None,
        })
    }

    pub(crate) fn string_class(
        &self,
        encoding: crate::StringEncoding,
        checksum: Option<u32>,
    ) -> Result<SourceClass, Error> {
        let expected = encoding.evidence();
        if checksum.is_some() && checksum != expected.checksum {
            return Err(Error::codec(
                ErrorKind::Unsupported,
                "string source checksum",
            ));
        }
        if self.classes().any(|class| class.name() == expected.name) {
            let class = self.resolve(expected.name, Some(expected.version))?;
            if class.checksum() != expected.checksum || class.members().len() != 0 {
                return Err(Error::codec(
                    ErrorKind::Unsupported,
                    "contradictory string StreamerInfo",
                ));
            }
            return Ok(class);
        }
        Ok(SourceClass {
            catalog: self.clone(),
            index: None,
            base_checksum: checksum,
            collection: None,
            string: Some(encoding),
        })
    }

    pub(crate) fn parse(bytes: BudgetBuffer, key_bytes: usize, origin: u64) -> Result<Self, Error> {
        Self::parse_list(bytes, key_bytes, origin, false)
    }

    pub(crate) fn parse_streamed_list(bytes: BudgetBuffer, origin: u64) -> Result<Self, Error> {
        Self::parse_list(bytes, 0, origin, true)
    }

    fn parse_list(
        bytes: BudgetBuffer,
        key_bytes: usize,
        origin: u64,
        wrapped: bool,
    ) -> Result<Self, Error> {
        let budget = bytes.budget().clone();
        let charge = budget.reserve(
            (std::mem::size_of::<CatalogData>() + 2 * std::mem::size_of::<usize>()) as u64,
        )?;
        let mut map = ObjectMap {
            marks: budget.allocate_at(
                bytes.len() - key_bytes,
                "StreamerInfo object tags",
                origin,
            )?,
            base: key_bytes,
        };
        let payload = &bytes.as_slice()[key_bytes..];
        let (nc, nm, nr) = scan(
            payload,
            origin + key_bytes as u64,
            wrapped,
            &mut map,
            |_, _| {},
            |_, _| {},
            |_, _| {},
        )?;
        let mut classes = BudgetArray::filled(&budget, nc, Class::default(), origin)?;
        let mut members = BudgetArray::filled(&budget, nm, Member::default(), origin)?;
        let mut rules = BudgetArray::filled(&budget, nr, Span::default(), origin)?;
        map.marks.as_mut_slice().fill(0);
        scan(
            payload,
            origin + key_bytes as u64,
            wrapped,
            &mut map,
            |i, c| classes.as_mut_slice()[i] = c,
            |i, m| members.as_mut_slice()[i] = m,
            |i, rule| rules.as_mut_slice()[i] = rule,
        )?;
        Ok(Self {
            data: Rc::new(CatalogData {
                bytes,
                classes,
                members,
                rules,
                origin,
                key_bytes,
                _charge: charge,
            }),
        })
    }
    fn text(&self, span: Span) -> &[u8] {
        &self.data.bytes.as_slice()
            [self.data.key_bytes + span.at..self.data.key_bytes + span.at + span.len]
    }
    /// Original ROOT schema-evolution declarations, retained as bytes only.
    /// No C++ rule is executed and no application schema is changed implicitly.
    pub fn schema_rules(&self) -> impl ExactSizeIterator<Item = &[u8]> {
        self.data
            .rules
            .as_slice()
            .iter()
            .map(|&span| self.text(span))
    }
    pub fn classes(&self) -> impl ExactSizeIterator<Item = SourceClass> + '_ {
        (0..self.data.classes.as_slice().len()).map(|index| SourceClass {
            catalog: self.clone(),
            index: Some(index),
            base_checksum: None,
            collection: None,
            string: None,
        })
    }
    /// Exact version selection; missing version information is not a latest-version request.
    pub fn resolve(&self, name: &[u8], version: Option<u16>) -> Result<SourceClass, Error> {
        let mut chosen: Option<SourceClass> = None;
        for class in self
            .classes()
            .filter(|c| c.name() == name && version.is_none_or(|v| v == c.version()))
        {
            if let Some(previous) = &chosen {
                if previous.version() != class.version()
                    || previous.checksum() != class.checksum()
                    || !previous.members().eq(class.members())
                {
                    return Err(Error::new(
                        ErrorKind::Unsupported,
                        "ambiguous source class definitions",
                        self.data.origin,
                        0,
                    ));
                }
            } else {
                chosen = Some(class);
            }
        }
        if let Some(class) = chosen {
            return Ok(class);
        }
        if let Some(profile) = VectorProfile::named(name)
            && version.is_none_or(|version| version == CLASS_VERSION)
            && self.data.members.as_slice().iter().any(|member| {
                self.text(member.kind) == b"TStreamerSTL"
                    && profile.qualified_member(
                        self.text(member.type_name),
                        member.type_code,
                        member.stl,
                    )
            })
        {
            return self.primitive_vector(profile, None);
        }
        // TObject is an uncounted standard base in this admitted profile. A
        // known base version is required; no absent catalog checksum is invented.
        let base = crate::physics::OBJECT_V1;
        if name == base.name && version == Some(base.version) {
            let mut checksum = None;
            let mut found = false;
            for member in self
                .data
                .members
                .as_slice()
                .iter()
                .filter(|m| self.text(m.name) == name && m.base_version == version)
            {
                let observed = (member.max_index[1] != 0).then_some(member.max_index[1]);
                if found && checksum != observed {
                    return Err(Error::new(
                        ErrorKind::Unsupported,
                        "conflicting base checksum evidence",
                        self.data.origin,
                        0,
                    ));
                }
                found = true;
                checksum = observed;
            }
            if !found {
                return Err(Error::new(
                    ErrorKind::Unsupported,
                    "missing base representation evidence",
                    self.data.origin,
                    0,
                ));
            }
            return Ok(SourceClass {
                catalog: self.clone(),
                index: None,
                base_checksum: checksum,
                collection: None,
                string: None,
            });
        }
        Err(Error::new(
            ErrorKind::Unsupported,
            "source class/version is absent from catalog",
            self.data.origin,
            0,
        ))
    }
}
impl SourceClass {
    pub(super) fn matches_vector(&self, vector: VectorClass) -> bool {
        let evidence = vector.evidence();
        self.name() == evidence.name
            && self.version() == evidence.version
            && self.checksum() == evidence.checksum
            && self.members().len() == 1
            && self.members().all(|member| {
                member.name == b"This"
                    && member.streamer_kind == b"TStreamerSTL"
                    && vector.qualified_member(member.type_name, member.type_code, member.stl)
            })
    }

    pub(crate) fn same_definition(&self, other: &Self) -> bool {
        self.name() == other.name()
            && self.version() == other.version()
            && self.checksum() == other.checksum()
            && self.basis() == other.basis()
            && self.members().eq(other.members())
    }
    pub fn name(&self) -> &[u8] {
        self.index
            .map(|i| {
                self.catalog
                    .text(self.catalog.data.classes.as_slice()[i].name)
            })
            .unwrap_or_else(|| {
                self.collection
                    .map(CollectionClass::name)
                    .or_else(|| self.string.map(|kind| kind.evidence().name))
                    .unwrap_or(crate::physics::OBJECT_V1.name)
            })
    }
    pub fn version(&self) -> u16 {
        self.index
            .map(|i| self.catalog.data.classes.as_slice()[i].version)
            .or_else(|| self.collection.map(CollectionClass::version))
            .unwrap_or(if self.string.is_some() {
                crate::strings::VERSION
            } else {
                crate::physics::OBJECT_V1.version
            })
    }
    pub fn checksum(&self) -> Option<u32> {
        self.index
            .map(|i| self.catalog.data.classes.as_slice()[i].checksum)
            .or(self.base_checksum)
    }
    pub fn basis(&self) -> SourceBasis {
        if self.index.is_some() {
            SourceBasis::StreamerInfo
        } else if self.collection.is_some() {
            SourceBasis::KnownCollection
        } else if self.string.is_some() {
            SourceBasis::KnownString
        } else {
            SourceBasis::KnownBase
        }
    }
    pub fn catalog(&self) -> &SourceCatalog {
        &self.catalog
    }
    pub fn members(&self) -> impl ExactSizeIterator<Item = SourceMember<'_>> {
        let span = self
            .index
            .map(|i| self.catalog.data.classes.as_slice()[i].members)
            .unwrap_or_default();
        self.catalog.data.members.as_slice()[span.at..span.at + span.len]
            .iter()
            .map(|m| SourceMember {
                declaring_class: self.name(),
                name: self.catalog.text(m.name),
                title: self.catalog.text(m.title),
                streamer_kind: self.catalog.text(m.kind),
                type_name: self.catalog.text(m.type_name),
                type_code: m.type_code,
                size: m.size,
                array_len: m.array_len,
                array_dim: m.array_dim,
                max_index: m.max_index,
                base_version: m.base_version,
                base_checksum: m
                    .base_version
                    .and_then(|_| (m.max_index[1] != 0).then_some(m.max_index[1])),
                counter: m.counter.map(|c| SourceCounter {
                    version: c.version,
                    name: self.catalog.text(c.name),
                    class: self.catalog.text(c.class),
                }),
                stl: m.stl,
            })
    }
}
impl std::fmt::Debug for SourceClass {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SourceClass")
            .field("name", &String::from_utf8_lossy(self.name()))
            .field("version", &self.version())
            .field("checksum", &self.checksum())
            .field("basis", &self.basis())
            .finish()
    }
}
fn span(text: &[u8], bytes: &[u8]) -> Span {
    Span {
        at: text.as_ptr() as usize - bytes.as_ptr() as usize,
        len: text.len(),
    }
}
fn scan(
    bytes: &[u8],
    origin: u64,
    wrapped: bool,
    map: &mut ObjectMap,
    mut class_out: impl FnMut(usize, Class),
    mut member_out: impl FnMut(usize, Member),
    mut rule_out: impl FnMut(usize, Span),
) -> Result<(usize, usize, usize), Error> {
    let mut outer = Wire::new(bytes, origin);
    let mut object;
    let container = if wrapped {
        let Pointer::Object {
            class: b"TList",
            body,
        } = outer.pointer(map)?
        else {
            return Err(outer.bad("invalid RNTuple StreamerInfo list object"));
        };
        outer.finish()?;
        object = body;
        &mut object
    } else {
        &mut outer
    };
    let (list_version, mut list) = container.frame_any()?;
    if !matches!(list_version, 4 | 5) {
        return Err(list.unsupported("StreamerInfo list version"));
    }
    container.clone().finish()?;
    list.tobject()?;
    list.string()?;
    let count = list.count()?;
    if count > list.remaining() / 4 {
        return Err(list.bad("StreamerInfo list count"));
    }
    let mut member_at = 0;
    let mut class_at = 0;
    let mut rule_at = 0;
    for _ in 0..count {
        let Pointer::Object { class, mut body } = list.pointer(map)? else {
            return Err(list.unsupported("referenced StreamerInfo definition"));
        };
        if class == b"TList" {
            let mut rules = body.frame(5)?;
            rules.tobject()?;
            if rules.string()? != b"listOfRules" {
                return Err(rules.unsupported("unknown StreamerInfo companion list"));
            }
            let n = rules.count()?;
            if n > rules.remaining() / 4 {
                return Err(rules.bad("schema rule count"));
            }
            for _ in 0..n {
                let Pointer::Object { class, mut body } = rules.pointer(map)? else {
                    return Err(rules.unsupported("referenced schema rule"));
                };
                if class != b"TObjString" {
                    return Err(body.unsupported("schema rule representation"));
                }
                let mut text = body.frame(1)?;
                text.tobject()?;
                rule_out(rule_at, span(text.string()?, bytes));
                rule_at += 1;
                text.finish()?;
                body.finish()?;
                if rules.u8()? != 0 {
                    return Err(rules.unsupported("schema rule option"));
                }
            }
            rules.finish()?;
            body.finish()?;
            if list.u8()? != 0 {
                return Err(list.unsupported("schema rule list option"));
            }
            continue;
        }
        if class != b"TStreamerInfo" {
            return Err(body.unsupported("StreamerInfo list element class"));
        }
        let (info_version, mut info) = body.frame_any()?;
        if !matches!((list_version, info_version), (4, 2 | 4) | (5, 4 | 8..=10)) {
            return Err(info.unsupported("TStreamerInfo record version"));
        }
        let name = info.named()?;
        let checksum = info.u32()?;
        let version = info.u32()?;
        if version > u16::MAX as u32 {
            return Err(info.unsupported("source class version width"));
        }
        let Pointer::Object {
            class,
            body: mut elements_body,
        } = info.pointer(map)?
        else {
            return Err(info.unsupported("referenced streamer elements"));
        };
        if class != b"TObjArray" {
            return Err(info.unsupported("streamer element array class"));
        }
        let (mut array, n) = elements_body.array()?;
        let start = member_at;
        for _ in 0..n {
            let Pointer::Object {
                class: kind,
                mut body,
            } = array.pointer(map)?
            else {
                return Err(array.unsupported("referenced streamer element"));
            };
            let mut wrapper = body.frame(match kind {
                b"TStreamerBase" => 3,
                b"TStreamerObjectAnyPointer" => 1,
                b"TStreamerArtificial" => 0,
                b"TStreamerLoop" | b"TStreamerSTLstring" => 2,
                b"TStreamerBasicType"
                | b"TStreamerObject"
                | b"TStreamerString"
                | b"TStreamerObjectAny"
                | b"TStreamerObjectPointer"
                | b"TStreamerBasicPointer" => 2,
                b"TStreamerSTL" if info_version == 2 => 2,
                b"TStreamerSTL" => 3,
                _ => {
                    return Err(
                        body.unsupported("streamer element kind outside admitted metadata profile")
                    );
                }
            })?;
            // TStreamerSTLstring adds no fields to its counted TStreamerSTL base.
            let mut stl_base = if kind == b"TStreamerSTLstring" {
                Some(wrapper.frame(3)?)
            } else {
                None
            };
            let derived = stl_base.as_mut().unwrap_or(&mut wrapper);
            let mut element = derived.frame(if info_version == 2 { 2 } else { 4 })?;
            let mut named = element.frame(1)?;
            named.tobject()?;
            let member_name = named.string()?;
            let title = named.string()?;
            named.finish()?;
            let type_code = element.u32()?;
            let size = element.u32()?;
            let array_len = element.u32()?;
            let array_dim = element.u32()?;
            if array_dim > 5 {
                return Err(element.bad("streamer array dimensions"));
            }
            let mut max_index = [0; 5];
            for index in &mut max_index {
                *index = element.u32()?;
            }
            let type_name = element.string()?;
            element.finish()?;
            let base_version = if kind == b"TStreamerBase" {
                Some(
                    u16::try_from(derived.u32()?)
                        .map_err(|_| derived.unsupported("base version width"))?,
                )
            } else {
                None
            };
            let counter = if matches!(kind, b"TStreamerBasicPointer" | b"TStreamerLoop") {
                Some(Counter {
                    version: derived.u32()?,
                    name: span(derived.string()?, bytes),
                    class: span(derived.string()?, bytes),
                })
            } else {
                None
            };
            let stl = if matches!(kind, b"TStreamerSTL" | b"TStreamerSTLstring") {
                Some((derived.u32()?, derived.u32()?))
            } else {
                None
            };
            if let Some(base) = stl_base {
                base.finish()?;
            }
            wrapper.finish()?;
            body.finish()?;
            member_out(
                member_at,
                Member {
                    name: span(member_name, bytes),
                    title: span(title, bytes),
                    kind: span(kind, bytes),
                    type_name: span(type_name, bytes),
                    type_code,
                    size,
                    array_len,
                    array_dim,
                    max_index,
                    base_version,
                    counter,
                    stl,
                },
            );
            member_at = member_at
                .checked_add(1)
                .ok_or_else(|| array.bad("streamer member count overflow"))?;
        }
        array.finish()?;
        elements_body.finish()?;
        info.finish()?;
        body.finish()?;
        // Standard short option is empty for this metadata bootstrap profile.
        if list.u8()? != 0 {
            return Err(list.unsupported("StreamerInfo list option"));
        }
        class_out(
            class_at,
            Class {
                name: span(name, bytes),
                version: version as u16,
                checksum,
                members: Span { at: start, len: n },
            },
        );
        class_at += 1;
    }
    list.finish()?;
    Ok((class_at, member_at, rule_at))
}

#[test]
#[cfg(feature = "zlib")]
fn reads_the_legacy_amptools_streamer_catalog() {
    use crate::{ReadOptions, RootFile, io::MemorySource};

    let file = RootFile::from_source(
        MemorySource::new(
            include_bytes!("../../tests/fixtures/ttree_legacy/amptools.root").as_slice(),
        ),
        ReadOptions::default(),
    )
    .unwrap();
    let catalog = file.source_catalog().unwrap();
    let tree = catalog.resolve(b"TTree", Some(20)).unwrap();
    assert!(tree.members().any(|member| member.name == b"fBranches"));
}
