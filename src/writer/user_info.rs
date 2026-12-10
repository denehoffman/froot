use super::{
    FileWriter, WriteError, compressed,
    encode::{self, Counter, Encoder},
    metadata, multi,
};
use crate::{
    BudgetBuffer, EncodeTarget, EncodeTransport, EncoderRegistry, Error, ErrorKind, LoadedObject,
    MemoryBudget, ObjectAvailability, PreparedEncoder, RecordView, ScalarValue, UserInfo,
    UserInfoEntry, resources::BudgetArray,
};
use std::{
    io::{self, Cursor, Seek, Write},
    rc::Rc,
};

// ROOT derives these two flags from the lifetime of the new object.
const LIFETIME_BITS: u32 = (1 << 24) | (1 << 25);

/// Persisted TObject properties for a list or an object in UserInfo.
#[derive(Clone, Copy, Default)]
pub struct UserInfoProperties {
    pub unique_id: u32,
    pub status_bits: u32,
}

/// An object declared by one UserInfo builder. Reusing a handle creates an alias.
#[derive(Clone)]
pub struct UserInfoTarget {
    owner: Rc<()>,
    index: usize,
}

struct Target<'a> {
    input: ObjectInput<'a>,
    properties: UserInfoProperties,
}

enum ObjectInput<'a> {
    Named(&'a [u8], &'a [u8]),
    String(&'a [u8]),
    Parameter(EncodeTarget<'a>, &'a [u8], ScalarValue),
    Record(EncodeTarget<'a>, RecordView<'a>),
}

/// Ordered metadata input. The tree writer copies it into its own budget at attachment.
pub struct UserInfoBuilder<'a> {
    name: &'a [u8],
    properties: UserInfoProperties,
    owner: Rc<()>,
    targets: Vec<Target<'a>>,
    links: Vec<(usize, &'a [u8])>,
}

impl<'a> UserInfoBuilder<'a> {
    pub fn new(name: &'a [u8]) -> Self {
        Self {
            name,
            properties: UserInfoProperties::default(),
            owner: Rc::new(()),
            targets: Vec::new(),
            links: Vec::new(),
        }
    }

    pub fn set_name(&mut self, name: &'a [u8]) {
        self.name = name;
    }

    pub fn set_properties(&mut self, properties: UserInfoProperties) {
        self.properties = properties;
    }

    pub fn add_named(&mut self, name: &'a [u8], title: &'a [u8]) -> Result<UserInfoTarget, Error> {
        self.add(ObjectInput::Named(name, title))
    }

    /// Add a TObjString with its exact byte payload.
    pub fn add_string(&mut self, value: &'a [u8]) -> Result<UserInfoTarget, Error> {
        self.add(ObjectInput::String(value))
    }

    /// Add a numeric parameter with an explicit version-2 specialization.
    pub fn add_parameter(
        &mut self,
        target: EncodeTarget<'a>,
        name: &'a [u8],
        value: ScalarValue,
    ) -> Result<UserInfoTarget, Error> {
        self.add(ObjectInput::Parameter(target, name, value))
    }

    /// Bind a structural record through an exact TObject-derived encoder at attachment.
    pub fn add_object(
        &mut self,
        target: EncodeTarget<'a>,
        value: RecordView<'a>,
    ) -> Result<UserInfoTarget, Error> {
        self.add(ObjectInput::Record(target, value))
    }

    fn add(&mut self, input: ObjectInput<'a>) -> Result<UserInfoTarget, Error> {
        let index = self.targets.len();
        self.targets
            .try_reserve(1)
            .map_err(|_| Error::codec(ErrorKind::Allocation, "UserInfo targets"))?;
        self.targets.push(Target {
            input,
            properties: UserInfoProperties::default(),
        });
        Ok(UserInfoTarget {
            owner: self.owner.clone(),
            index,
        })
    }

    pub fn set_target_properties(
        &mut self,
        target: &UserInfoTarget,
        properties: UserInfoProperties,
    ) -> Result<(), Error> {
        let index = self.target_index(target)?;
        if matches!(self.targets[index].input, ObjectInput::Record(..)) {
            return Err(Error::codec(
                ErrorKind::InvalidRequest,
                "record input supplies its own TObject properties",
            ));
        }
        self.targets[index].properties = properties;
        Ok(())
    }

    pub fn push(&mut self, target: &UserInfoTarget, option: &'a [u8]) -> Result<(), Error> {
        let index = self.target_index(target)?;
        self.links
            .try_reserve(1)
            .map_err(|_| Error::codec(ErrorKind::Allocation, "UserInfo links"))?;
        self.links.push((index, option));
        Ok(())
    }

    fn target_index(&self, target: &UserInfoTarget) -> Result<usize, Error> {
        if Rc::ptr_eq(&target.owner, &self.owner) {
            Ok(target.index)
        } else {
            Err(Error::codec(
                ErrorKind::InvalidHandle,
                "UserInfo target belongs to another builder",
            ))
        }
    }
}

pub(super) struct Snapshot {
    bytes: BudgetBuffer,
    aliases: BudgetArray<u32>,
    declarations: Option<multi::Declarations>,
}

#[derive(Clone, Copy)]
pub(super) enum SnapshotInput<'a> {
    Build(&'a UserInfoBuilder<'a>),
    Copy {
        source: &'a UserInfo,
        positions: Option<&'a [usize]>,
    },
}

enum LinkTarget<'a> {
    Built(&'a Target<'a>),
    Loaded(UserInfoEntry<'a>),
}

struct InfoLink<'a> {
    index: usize,
    option: &'a [u8],
    target: LinkTarget<'a>,
}

impl<'a> SnapshotInput<'a> {
    fn header(self) -> (&'a [u8], UserInfoProperties) {
        match self {
            Self::Build(builder) => (builder.name, builder.properties),
            Self::Copy { source, .. } => (
                source.name_bytes(),
                UserInfoProperties {
                    unique_id: source.unique_id(),
                    status_bits: source.status_bits() & !LIFETIME_BITS,
                },
            ),
        }
    }

    fn len(self) -> usize {
        match self {
            Self::Build(builder) => builder.links.len(),
            Self::Copy { source, positions } => {
                positions.map_or(source.len(), |positions| positions.len())
            }
        }
    }

    fn target_slots(self) -> usize {
        if self.len() == 0 {
            return 0;
        }
        match self {
            Self::Build(builder) => builder.targets.len(),
            Self::Copy { source, .. } => source.len(),
        }
    }

    fn link(self, position: usize) -> Result<InfoLink<'a>, Error> {
        match self {
            Self::Build(builder) => {
                let (index, option) = builder.links[position];
                Ok(InfoLink {
                    index,
                    option,
                    target: LinkTarget::Built(&builder.targets[index]),
                })
            }
            Self::Copy { source, positions } => {
                let position = positions.map_or(position, |positions| positions[position]);
                let entry = source.entry(position).ok_or_else(|| {
                    Error::codec(
                        ErrorKind::InvalidRequest,
                        "UserInfo selection position is outside the source list",
                    )
                })?;
                Ok(InfoLink {
                    index: entry.target_index(),
                    option: entry.option_bytes(),
                    target: LinkTarget::Loaded(entry),
                })
            }
        }
    }
}

pub(super) struct BoundObject<'a> {
    pub(super) class: &'static metadata::Class,
    body: ObjectBody<'a>,
}

enum ObjectBody<'a> {
    Histogram(&'a crate::Th1D),
    Standard {
        properties: UserInfoProperties,
        strings: [Option<&'a [u8]>; 2],
        value: Option<ScalarValue>,
    },
    Record {
        encoder: PreparedEncoder,
        bytes: BudgetBuffer,
        used: usize,
    },
}

impl<'a> Target<'a> {
    fn bind(
        &self,
        budget: &MemoryBudget,
        registry: &EncoderRegistry,
    ) -> Result<BoundObject<'a>, Error> {
        let standard = |class, strings, value| {
            Ok(BoundObject {
                class,
                body: ObjectBody::Standard {
                    properties: self.properties,
                    strings,
                    value,
                },
            })
        };
        validate_properties(self.properties)?;
        match self.input {
            ObjectInput::Named(name, title) => {
                validate_string(name, true)?;
                validate_string(title, false)?;
                standard(
                    metadata::declaration(b"TNamed", 1).expect("standard TNamed"),
                    [Some(name), Some(title)],
                    None,
                )
            }
            ObjectInput::String(value) => {
                validate_string(value, false)?;
                standard(&metadata::USER_STRING, [Some(value), None], None)
            }
            ObjectInput::Parameter(target, name, value) => {
                validate_string(name, true)?;
                let (class, kind) = metadata::USER_PARAMETERS
                    .iter()
                    .copied()
                    .find(|(class, _)| {
                        class.name == target.name
                            && class.version == u32::from(target.version)
                            && target.transport == EncodeTransport::Objectwise
                    })
                    .ok_or_else(|| {
                        Error::codec(
                            ErrorKind::Unsupported,
                            "unqualified UserInfo parameter target",
                        )
                    })?;
                if kind != value.kind() {
                    return Err(Error::codec(
                        ErrorKind::InvalidRequest,
                        "UserInfo parameter value differs from its target type",
                    ));
                }
                standard(class, [Some(name), None], Some(value))
            }
            ObjectInput::Record(target, input) => {
                BoundObject::bind_record(budget, registry, target, input, true)
            }
        }
    }
}

impl<'a> BoundObject<'a> {
    pub(super) fn bind_histogram(histogram: &'a crate::Th1D) -> Self {
        Self {
            class: &metadata::histogram::TH1D,
            body: ObjectBody::Histogram(histogram),
        }
    }

    pub(super) fn bind_string(
        value: &'a [u8],
        properties: UserInfoProperties,
        budget: &MemoryBudget,
        registry: &EncoderRegistry,
    ) -> Result<Self, Error> {
        Target {
            input: ObjectInput::String(value),
            properties,
        }
        .bind(budget, registry)
    }

    pub(super) fn from_loaded(
        budget: &MemoryBudget,
        registry: &EncoderRegistry,
        input: &'a LoadedObject,
        user_info: bool,
    ) -> Result<Self, Error> {
        let source = input.source_class();
        let target = EncodeTarget::objectwise(source.name(), source.version());
        let record = input.record();
        let long32 = source.name() == b"TParameter<long>"
            && source
                .members()
                .any(|member| member.name == b"fVal" && member.size == 4);
        let standard = match source.name() {
            b"TNamed" if source.version() == 1 => Some(ObjectInput::Named(
                record.bytes(&copy_field(record, b"fName")?)?,
                record.bytes(&copy_field(record, b"fTitle")?)?,
            )),
            b"TObjString" if source.version() == 1 => Some(ObjectInput::String(
                record.bytes(&copy_field(record, b"fString")?)?,
            )),
            class
                if source.version() == 2
                    && metadata::USER_PARAMETERS
                        .iter()
                        .any(|(entry, _)| entry.name == class) =>
            {
                let value = record.scalar(&copy_field(record, b"fVal")?)?;
                let value = match (long32, value) {
                    (true, ScalarValue::I32(value)) => ScalarValue::I64(i64::from(value)),
                    (_, value) => value,
                };
                Some(ObjectInput::Parameter(
                    target,
                    record.bytes(&copy_field(record, b"fName")?)?,
                    value,
                ))
            }
            _ => None,
        };
        let mut bound = if let Some(input) = standard {
            let base = record.record(&copy_field(record, b"TObject")?)?;
            let properties = UserInfoProperties {
                unique_id: base.u32(&copy_field(base, b"fUniqueID")?)?,
                status_bits: base.u32(&copy_field(base, b"fBits")?)? & !LIFETIME_BITS,
            };
            Target { input, properties }.bind(budget, registry)?
        } else {
            Self::bind_record(budget, registry, target, record, user_info)?
        };
        if source
            .checksum()
            .is_some_and(|checksum| checksum != bound.class.checksum)
        {
            return Err(Error::codec(
                ErrorKind::Unsupported,
                "source and output class checksums differ",
            ));
        }
        if long32 {
            bound.class = &metadata::USER_LONG32;
        }
        Ok(bound)
    }

    pub(super) fn bind_record(
        budget: &MemoryBudget,
        registry: &EncoderRegistry,
        target: EncodeTarget<'_>,
        input: RecordView<'_>,
        user_info: bool,
    ) -> Result<Self, Error> {
        let encoder = registry.prepare(target, budget)?;
        if user_info && !encoder.counted_tobject() {
            return Err(Error::codec(
                ErrorKind::InvalidRequest,
                "UserInfo requires a counted TObject-derived encoder",
            ));
        }
        if !input.compatible(encoder.schema()) {
            return Err(Error::codec(
                ErrorKind::InvalidRequest,
                "incompatible object schema for output encoder",
            ));
        }
        encoder.preflight(input)?;
        let capacity = encoder
            .record_string_size(input)
            .unwrap_or_else(|| encoder.encoded_capacity());
        let mut bytes = budget.allocate_buffer(capacity)?;
        let used = encoder.run(input, bytes.as_mut_slice())?;
        Ok(Self {
            class: encoder.target().declaration(),
            body: ObjectBody::Record {
                encoder,
                bytes,
                used,
            },
        })
    }

    pub(super) fn size(&self) -> io::Result<usize> {
        let mut counter = Counter::default();
        let mut encoder = Encoder {
            sink: &mut counter,
            pos: 0,
            base: 0,
        };
        self.emit(&mut encoder)?;
        Ok(encoder.pos as usize)
    }

    pub(super) fn emit<W: Write + Seek>(&self, e: &mut Encoder<'_, W>) -> io::Result<()> {
        match &self.body {
            ObjectBody::Histogram(histogram) => histogram.emit(e),
            ObjectBody::Standard {
                properties,
                strings,
                value,
            } => {
                let body = e.begin_frame(self.class.version as u16)?;
                tobject(e, *properties)?;
                for bytes in strings.iter().flatten() {
                    e.string(bytes)?;
                }
                if let Some(value) = value {
                    let mut bytes = [0; 8];
                    let bytes = &mut bytes[..value.kind().width()];
                    value.write_wire(bytes);
                    e.bytes(bytes)?;
                }
                e.end_frame(body)
            }
            ObjectBody::Record { bytes, used, .. } => e.bytes(&bytes.as_slice()[..*used]),
        }
    }

    pub(super) fn visit_declarations(
        &self,
        visit: &mut impl FnMut(&'static metadata::Class) -> Result<(), Error>,
    ) -> Result<(), Error> {
        match &self.body {
            ObjectBody::Histogram(_) => metadata::histogram::DECLARATIONS
                .into_iter()
                .try_for_each(visit),
            ObjectBody::Standard { .. } => visit(self.class),
            ObjectBody::Record { encoder, .. } => encoder.visit_streamer_declarations(visit),
        }
    }
}

fn copy_field(record: RecordView<'_>, name: &[u8]) -> Result<crate::FieldHandle, Error> {
    record.field_named(name)?.ok_or_else(|| {
        Error::codec(
            ErrorKind::Unsupported,
            "required metadata field is unavailable",
        )
    })
}

impl Snapshot {
    pub(super) fn added_tree_bytes(&self) -> usize {
        self.bytes.as_slice().len() - 4
    }

    pub(super) fn extra_declarations(&self) -> &[Option<&'static metadata::Class>] {
        self.declarations
            .as_ref()
            .map_or(&[], |extra| extra.classes.as_slice())
    }

    pub(super) fn declarations_or<'a>(
        &'a self,
        base: &'a [Option<&'static metadata::Class>],
    ) -> &'a [Option<&'static metadata::Class>] {
        self.declarations
            .as_ref()
            .map_or(base, |extra| extra.classes.as_slice())
    }

    pub(super) fn prepare(
        budget: &MemoryBudget,
        input: SnapshotInput<'_>,
        registry: &EncoderRegistry,
        profile: metadata::Profile,
        extra: &[Option<&'static metadata::Class>],
    ) -> Result<Self, Error> {
        let (name, properties) = input.header();
        validate_string(name, true)?;
        validate_properties(properties)?;
        if input.len() > i32::MAX as usize {
            return Err(Error::codec(
                ErrorKind::InvalidRequest,
                "too many UserInfo links",
            ));
        }
        let mut tags = BudgetArray::filled(budget, input.target_slots(), 0u32, 0)?;
        let mut objects = BudgetArray::empty_slots(budget, input.target_slots())?;
        let mut originals = 0;
        for position in 0..input.len() {
            let link = input.link(position)?;
            validate_string(link.option, true)?;
            let output = &mut objects.as_mut_slice()[link.index];
            if output.is_none() {
                *output = Some(match link.target {
                    LinkTarget::Built(target) => target.bind(budget, registry)?,
                    LinkTarget::Loaded(entry) => match entry.object() {
                        ObjectAvailability::Available(object) => {
                            BoundObject::from_loaded(budget, registry, object, true)?
                        }
                        ObjectAvailability::Unavailable(object) => {
                            return Err(Error::new(
                                ErrorKind::Unsupported,
                                "required UserInfo copy target is unavailable",
                                object.tree_key_offset(),
                                0,
                            ));
                        }
                    },
                });
                originals += 1;
            }
        }
        let declarations = bind_declarations(budget, objects.as_slice(), profile, extra)?;
        let mut counter = Counter::default();
        let size = encode_info(
            &mut counter,
            input,
            objects.as_slice(),
            tags.as_mut_slice(),
            None,
        )?;
        let mut bytes = budget.allocate_buffer(size)?;
        let mut aliases = BudgetArray::filled(budget, input.len() - originals, 0u32, 0)?;
        tags.as_mut_slice().fill(0);
        let mut sink = Cursor::new(bytes.as_mut_slice());
        encode_info(
            &mut sink,
            input,
            objects.as_slice(),
            tags.as_mut_slice(),
            Some(aliases.as_mut_slice()),
        )?;
        Ok(Self {
            bytes,
            aliases,
            declarations,
        })
    }

    pub(super) fn emit<W: Write + Seek>(&self, encoder: &mut Encoder<'_, W>) -> io::Result<()> {
        let origin = encoder.pos - encoder.base;
        let bytes = self.bytes.as_slice();
        let mut start = 0;
        for &offset in self.aliases.as_slice() {
            let at = offset as usize;
            let local = u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap());
            let relocated = origin + u64::from(local);
            if relocated >= 0x4000_0000 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "UserInfo alias exceeds ROOT tag width",
                ));
            }
            encoder.bytes(&bytes[start..at])?;
            encoder.u32(relocated as u32)?;
            start = at + 4;
        }
        encoder.bytes(&bytes[start..])
    }
}

fn bind_declarations(
    budget: &MemoryBudget,
    objects: &[Option<BoundObject<'_>>],
    profile: metadata::Profile,
    extra: &[Option<&'static metadata::Class>],
) -> Result<Option<multi::Declarations>, Error> {
    let mut count = 0usize;
    for object in objects.iter().flatten() {
        object.visit_declarations(&mut |_| {
            count = count
                .checked_add(1)
                .ok_or_else(|| Error::codec(ErrorKind::ResourceLimit, "UserInfo class count"))?;
            Ok(())
        })?;
    }
    let mut classes = BudgetArray::empty_slots(budget, count)?;
    let mut slots = classes.as_mut_slice().iter_mut();
    for object in objects.iter().flatten() {
        object.visit_declarations(&mut |class| {
            let slot = slots.next().expect("measured UserInfo declarations");
            if let Some(existing) = profile
                .classes()
                .find(|existing| existing.name == class.name && existing.version == class.version)
            {
                if existing != class {
                    return Err(Error::codec(
                        ErrorKind::InvalidRequest,
                        "conflicting UserInfo class declaration",
                    ));
                }
            } else {
                *slot = Some(class);
            }
            Ok(())
        })?;
    }
    multi::declarations(budget, extra, classes.as_slice().iter().flatten().copied())
}

fn validate_string(bytes: &[u8], c_string: bool) -> Result<(), Error> {
    if bytes.len() >= 0x4000_0000 || (c_string && bytes.contains(&0)) {
        return Err(Error::codec(
            ErrorKind::InvalidRequest,
            "invalid UserInfo name, option, or string extent",
        ));
    }
    Ok(())
}

fn validate_properties(properties: UserInfoProperties) -> Result<(), Error> {
    if properties.status_bits & (0xff00_0000 | (1 << 4)) != 0 {
        return Err(Error::codec(
            ErrorKind::InvalidRequest,
            "unqualified UserInfo TObject status bits",
        ));
    }
    Ok(())
}

fn encode_info<W: Write + Seek>(
    sink: &mut W,
    input: SnapshotInput<'_>,
    objects: &[Option<BoundObject<'_>>],
    tags: &mut [u32],
    mut aliases: Option<&mut [u32]>,
) -> Result<usize, Error> {
    let mut e = Encoder {
        sink,
        pos: 0,
        base: 0,
    };
    let emit = (|| {
        let (object, _) = e.object(b"TList")?;
        let list = e.begin_frame(5)?;
        let (name, properties) = input.header();
        tobject(&mut e, properties)?;
        e.string(name)?;
        e.u32(input.len() as u32)?;
        for position in 0..input.len() {
            let InfoLink { index, option, .. } =
                input.link(position).expect("validated UserInfo link");
            if tags[index] == 0 {
                let item = objects[index].as_ref().expect("bound UserInfo target");
                let (target, tag) = e.object(item.class.name)?;
                tags[index] = tag;
                item.emit(&mut e)?;
                e.end_frame(target)?;
            } else {
                if let Some(refs) = aliases.as_mut() {
                    let (first, rest) = std::mem::take(refs)
                        .split_first_mut()
                        .expect("measured alias count");
                    *first = e.pos as u32;
                    *refs = rest;
                }
                e.u32(tags[index])?;
            }
            e.string(option)?;
        }
        e.end_frame(list)?;
        e.end_frame(object)
    })();
    emit.map_err(|_| {
        Error::codec(
            ErrorKind::InvalidRequest,
            "UserInfo exceeds ROOT object framing",
        )
    })?;
    Ok(e.pos as usize)
}

fn tobject<W: Write + Seek>(
    e: &mut Encoder<'_, W>,
    properties: UserInfoProperties,
) -> io::Result<()> {
    e.u16(1)?;
    e.u32(properties.unique_id)?;
    e.u32(properties.status_bits)
}

impl<W: Write + Seek> FileWriter<W> {
    /// Set or replace the tree's UserInfo, or clear it with `None`.
    pub fn set_user_info(&mut self, input: Option<&UserInfoBuilder<'_>>) -> Result<(), WriteError> {
        self.set_user_info_with_registry(input, &EncoderRegistry::standard())
    }

    /// Attach UserInfo containing records bound through the supplied encoder registry.
    pub fn set_user_info_with_registry(
        &mut self,
        input: Option<&UserInfoBuilder<'_>>,
        registry: &EncoderRegistry,
    ) -> Result<(), WriteError> {
        self.update_user_info(input.map(SnapshotInput::Build), registry)
    }

    /// Re-encode the source list with fresh ROOT references. `None` clears the list.
    pub fn copy_user_info(
        &mut self,
        source: Option<&UserInfo>,
        registry: &EncoderRegistry,
    ) -> Result<(), WriteError> {
        self.update_user_info(
            source.map(|source| SnapshotInput::Copy {
                source,
                positions: None,
            }),
            registry,
        )
    }

    /// Copy only the given source link positions, in the supplied order.
    pub fn copy_user_info_selected(
        &mut self,
        source: &UserInfo,
        positions: &[usize],
        registry: &EncoderRegistry,
    ) -> Result<(), WriteError> {
        self.update_user_info(
            Some(SnapshotInput::Copy {
                source,
                positions: Some(positions),
            }),
            registry,
        )
    }

    fn update_user_info(
        &mut self,
        input: Option<SnapshotInput<'_>>,
        registry: &EncoderRegistry,
    ) -> Result<(), WriteError> {
        self.check_open()?;
        let (snapshot, growth) = (|| {
            let snapshot = self.prepare_user_info(input, registry)?;
            let names = self.names_with_user_info(snapshot.as_ref());
            let info_body = self
                .metadata_profile()
                .size(self.extra_declarations_for(snapshot.as_ref()))
                .map_err(|cause| {
                    Error::io("measuring UserInfo declarations", self.extent, 0, cause)
                })?;
            let other = (encode::key_bytes(b"TList", b"StreamerInfo", b"Doubly linked list", true)
                + info_body
                + 2 * encode::key_bytes(b"TFile", encode::FILE_NAME, b"", true)
                + encode::key_bytes(b"TTree", names.tree, b"", true)
                + 30) as u64;
            let growth = self.admit_user_info(
                &names,
                self.compression.as_ref(),
                info_body,
                other,
                self.extent,
            )?;
            Ok((snapshot, growth))
        })()
        .map_err(|error| self.preflight_error(error))?;
        self.check_cancelled("accepting TTree UserInfo")?;
        self.user_info = snapshot;
        if let Some(growth) = growth {
            self.compression
                .as_mut()
                .expect("zlib workspace")
                .apply(growth);
        }
        Ok(())
    }

    pub(super) fn prepare_user_info(
        &self,
        input: Option<SnapshotInput<'_>>,
        registry: &EncoderRegistry,
    ) -> Result<Option<Snapshot>, Error> {
        if self.key_class() != b"TTree" {
            return Err(Error::codec(
                ErrorKind::InvalidRequest,
                "UserInfo requires a TTree writer",
            ));
        }
        input
            .map(|info| {
                Snapshot::prepare(
                    &self.budget,
                    info,
                    registry,
                    self.metadata_profile(),
                    self.base_extra_declarations(),
                )
            })
            .transpose()
    }

    pub(super) fn admit_user_info(
        &self,
        names: &encode::Names<'_>,
        compression: Option<&compressed::ZlibOutput>,
        info_body: usize,
        other_output: u64,
        extent: u64,
    ) -> Result<Option<compressed::BufferGrowth>, Error> {
        let tree_key = encode::key_bytes(b"TTree", names.tree, b"", false);
        let (tree_body, largest, output) = if let Some(skim) = &self.skim {
            let measured = skim.output_extent(names.tree, names.user_info)?;
            (measured.tree_body, measured.largest, measured.extent)
        } else {
            let pending = usize::from(self.pending_rows != 0);
            let index = &self.index.as_slice()[..self.baskets + pending];
            let tree_body = encode::tree_size(names, index, self.entries).map_err(|_| {
                Error::codec(
                    ErrorKind::InvalidRequest,
                    "UserInfo exceeds TTree metadata framing",
                )
            })?;
            let output = self.remaining_output_for(names, tree_body, tree_key + 8)?;
            (tree_body, tree_body, output)
        };
        super::multi::check_extent(extent, other_output + output)?;
        compression
            .map(|compression| {
                compression.reserve(
                    &self.budget,
                    largest.max(info_body),
                    compressed::metadata_stage(tree_key, tree_body, info_body),
                    extent,
                )
            })
            .transpose()
    }
}
