mod collections;
use super::{
    FileWriter, WriteError, compressed,
    encode::{self, Counter, Encoder},
    metadata, multi,
};
use crate::objects::binding::{
    BoundObject, LIFETIME_BITS, ObjectInput, Target, UserInfoProperties, tobject,
    validate_properties, validate_string,
};
use crate::{
    BudgetBuffer, EncodeTarget, EncoderRegistry, Error, ErrorKind, MemoryBudget,
    ObjectAvailability, RecordView, ScalarValue, UserInfo, UserInfoEntry, resources::BudgetArray,
};
use collections::{Item, References, Tag};
use std::{
    io::{self, Cursor, Seek, Write},
    rc::Rc,
};

/// An object declared by one UserInfo builder. Reusing a handle creates an alias.
#[derive(Clone)]
pub struct UserInfoTarget {
    owner: Rc<()>,
    index: usize,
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
        let mut objects = BudgetArray::empty_slots(budget, input.target_slots())?;
        for position in 0..input.len() {
            let link = input.link(position)?;
            validate_string(link.option, true)?;
            let output = &mut objects.as_mut_slice()[link.index];
            if output.is_none() {
                *output = Some(Item::bind(link, budget, registry)?);
            }
        }
        let declarations = multi::bind_declarations(budget, profile, extra, |visit| {
            for object in objects.as_slice().iter().flatten() {
                object.visit_declarations(visit)?;
            }
            Ok(())
        })?;
        let mut counter = Counter::default();
        let mut tags = collections::tags(budget, objects.as_slice())?;
        let (size, alias_count) = encode_info(
            &mut counter,
            input,
            objects.as_slice(),
            tags.as_mut_slice(),
            None,
        )?;
        let mut bytes = budget.allocate_buffer(size)?;
        let mut aliases = BudgetArray::filled(budget, alias_count, 0u32, 0)?;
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

fn encode_info<W: Write + Seek>(
    sink: &mut W,
    input: SnapshotInput<'_>,
    objects: &[Option<Item<'_>>],
    tags: &mut [Tag],
    aliases: Option<&mut [u32]>,
) -> Result<(usize, usize), Error> {
    let mut refs = References::new(tags, aliases);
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
            let item = objects[index].as_ref().expect("bound UserInfo target");
            item.emit(&mut e, &mut refs)?;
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
    Ok((e.pos as usize, refs.count))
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
        let (snapshot, info_body, growth) = (|| {
            let snapshot = self.prepare_user_info(input, registry)?;

            let info_body = self
                .plan
                .profile()
                .size(self.extra_declarations_for(snapshot.as_ref()))
                .map_err(|cause| {
                    Error::io("measuring UserInfo declarations", self.extent, 0, cause)
                })?;
            let other = (encode::key_bytes(b"TList", b"StreamerInfo", b"Doubly linked list", true)
                + info_body
                + 2 * encode::key_bytes(b"TFile", encode::FILE_NAME, b"", true)
                + encode::key_bytes(self.key_class(), self.tree.as_slice(), b"", true)
                + 30) as u64;
            let growth = self.admit_user_info(
                snapshot.as_ref(),
                self.compression.as_ref(),
                info_body,
                other,
                self.extent,
            )?;
            Ok((snapshot, info_body, growth))
        })()
        .map_err(|error| self.preflight_error(error))?;
        self.check_cancelled("accepting TTree UserInfo")?;
        self.accept_user_info(snapshot, info_body);
        if let Some(growth) = growth {
            self.compression
                .as_mut()
                .expect("compression workspace")
                .apply(growth);
        }
        Ok(())
    }

    pub(super) fn accept_user_info(&mut self, snapshot: Option<Snapshot>, info_body: usize) {
        self.user_info = snapshot;
        self.info_bytes = Some(info_body);
    }

    pub(super) fn prepare_user_info(
        &self,
        input: Option<SnapshotInput<'_>>,
        registry: &EncoderRegistry,
    ) -> Result<Option<Snapshot>, Error> {
        if self.plan.standalone().is_some() {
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
                    self.plan.profile(),
                    self.base_extra_declarations(),
                )
            })
            .transpose()
    }

    pub(super) fn admit_user_info(
        &self,
        snapshot: Option<&Snapshot>,
        compression: Option<&compressed::CompressedOutput>,
        info_body: usize,
        other_output: u64,
        extent: u64,
    ) -> Result<Option<compressed::BufferGrowth>, Error> {
        let tree_key = encode::key_bytes(self.key_class(), self.tree.as_slice(), b"", false);
        let (tree_body, largest, output) = if let Some(skim) = self.plan.skim() {
            let measured = skim.output_extent(self.tree.as_slice(), snapshot)?;
            (measured.tree_body, measured.largest, measured.extent)
        } else {
            let pending = usize::from(self.pending_rows != 0);
            let index = &self.index.as_slice()[..self.baskets + pending];
            let names = self.names_with_user_info(snapshot);
            let tree_body = encode::tree_size(&names, index, self.entries).map_err(|_| {
                Error::codec(
                    ErrorKind::InvalidRequest,
                    "UserInfo exceeds TTree metadata framing",
                )
            })?;
            let output = self.remaining_output_for(&names, tree_body, tree_key + 8)?;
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
