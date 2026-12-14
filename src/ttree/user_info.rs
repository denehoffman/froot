use super::*;
use crate::compression::StoredExtent;
use crate::{
    DecoderRegistry, LoadedObject, MemoryBudget, MetadataClass, ReadContext, SourceCatalog,
    SourceClass,
};

mod strings;
pub(crate) use strings::CollectionTarget;
use strings::StringCollection;
pub use strings::{
    UserInfoStringElement, UserInfoStringList, UserInfoStringListMap, UserInfoStringListPair,
    UserInfoStringMap, UserInfoStringPair,
};

pub(super) struct Location {
    pub at: usize,
    pub origin: u64,
    pub stored: Option<StoredExtent>,
    pub map: ObjectMap,
}

#[derive(Clone, Copy, Default)]
struct Span {
    start: usize,
    len: usize,
}

impl Span {
    fn of(slice: &[u8], bytes: &[u8]) -> Self {
        Self {
            start: slice.as_ptr() as usize - bytes.as_ptr() as usize,
            len: slice.len(),
        }
    }

    fn bytes(self, bytes: &[u8]) -> &[u8] {
        &bytes[self.start..self.start + self.len]
    }

    fn contains(self, position: usize) -> bool {
        (self.start..self.start + self.len).contains(&position)
    }
}

#[derive(Clone, Copy, Default)]
struct Link {
    target: usize,
    option: Span,
}

struct Target {
    position: usize,
    value: TargetValue,
    strings: Option<StringCollection>,
}

enum TargetValue {
    Available(LoadedObject),
    Unavailable(Descriptor),
}

struct Descriptor {
    class: Span,
    version: Option<u16>,
    source: Option<SourceClass>,
    body: Span,
    reason: &'static str,
}

struct ListData {
    owner: Rc<Metadata>,
    name: Span,
    unique_id: u32,
    status_bits: u32,
    links: BudgetArray<Link>,
    targets: BudgetArray<Option<Target>>,
    _charge: Reservation,
}

/// Loaded TTree UserInfo, including ordered links and their shared targets.
/// Clones retain the same loaded context and perform no source I/O.
#[derive(Clone)]
pub struct UserInfo {
    data: Rc<ListData>,
}

impl UserInfo {
    fn raw(&self) -> &[u8] {
        self.data.owner.bytes.as_slice()
    }

    pub fn class(&self) -> MetadataClass<'static> {
        metadata_class(b"TList", 5)
    }

    pub fn name_bytes(&self) -> &[u8] {
        self.data.name.bytes(self.raw())
    }

    pub fn unique_id(&self) -> u32 {
        self.data.unique_id
    }

    /// Raw stored TObject status bits of the list.
    pub fn status_bits(&self) -> u32 {
        self.data.status_bits
    }

    pub fn len(&self) -> usize {
        self.data.links.as_slice().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn entry(&self, position: usize) -> Option<UserInfoEntry<'_>> {
        (position < self.len()).then_some(UserInfoEntry {
            info: self,
            position,
        })
    }

    pub fn entries(&self) -> impl ExactSizeIterator<Item = UserInfoEntry<'_>> {
        (0..self.len()).map(|position| UserInfoEntry {
            info: self,
            position,
        })
    }

    /// Find every link with the given literal name, in list order. An entry
    /// without known naming information prevents an exhaustive result.
    pub fn find_all_named<'a>(
        &'a self,
        name: &[u8],
    ) -> Result<impl Iterator<Item = UserInfoEntry<'a>>, Error> {
        if let Some(entry) = self.entries().find(|entry| entry.name_bytes().is_none()) {
            return Err(self.name_error(
                ErrorKind::Unsupported,
                "UserInfo name lookup is incomplete",
                entry.position(),
            ));
        }
        Ok(self
            .entries()
            .filter(move |entry| entry.name_bytes() == Some(name)))
    }

    /// Return the unique matching link if every entry's name can be checked.
    /// Duplicate links are ambiguous even when they reference one object.
    pub fn find_unique_named(&self, name: &[u8]) -> Result<Option<UserInfoEntry<'_>>, Error> {
        let mut found = None;
        let mut unknown = None;
        for entry in self.entries() {
            let Some(candidate) = entry.name_bytes() else {
                unknown.get_or_insert(entry.position());
                continue;
            };
            if candidate == name && found.replace(entry).is_some() {
                return Err(self.name_error(
                    ErrorKind::InvalidRequest,
                    "ambiguous UserInfo link name",
                    entry.position(),
                ));
            }
        }
        if let Some(position) = unknown {
            return Err(self.name_error(
                ErrorKind::Unsupported,
                "UserInfo name lookup is incomplete",
                position,
            ));
        }
        Ok(found)
    }

    fn name_error(&self, kind: ErrorKind, context: &'static str, position: usize) -> Error {
        let owner = &self.data.owner;
        let mut error = Error::new(kind, context, owner.key_offset, 0);
        error.set_element_index(position);
        error.read_context = Some(ReadContext {
            dataset_key_offset: owner.key_offset,
            field_index: None,
            entries: None,
            accounting: owner.bytes.budget().snapshot(),
        });
        error
    }
}

/// A link in the original TList order. Options belong to links.
#[derive(Clone, Copy)]
pub struct UserInfoEntry<'a> {
    info: &'a UserInfo,
    position: usize,
}

impl<'a> UserInfoEntry<'a> {
    fn link(self) -> Link {
        self.info.data.links.as_slice()[self.position]
    }

    pub(crate) fn target_position(self) -> usize {
        self.target().position
    }

    pub(crate) fn target_index(self) -> usize {
        self.link().target
    }

    pub fn position(self) -> usize {
        self.position
    }

    pub fn option_bytes(self) -> &'a [u8] {
        self.link().option.bytes(self.info.raw())
    }

    /// Literal naming bytes from the target's admitted class semantics.
    /// A TObjString uses its string payload as its name.
    pub fn name_bytes(self) -> Option<&'a [u8]> {
        if let Some(map) = self.collection_map() {
            return Some(map.name_bytes());
        }
        if let Some(list) = self.string_list() {
            return Some(list.name_bytes());
        }
        let ObjectAvailability::Available(object) = self.object() else {
            return None;
        };
        let name = crate::decoder::metadata_name_field(object.source_class().name())?;
        let value = object.record();
        let field = value.field_named(name).ok()??;
        value.bytes(&field).ok()
    }

    /// Return the stored TMap when its keys and values are strings or null links.
    pub fn string_map(self) -> Option<UserInfoStringMap<'a>> {
        self.collection_map().filter(|map| !map.has_lists())
    }

    /// A string-keyed TMap with string-list values, including GlueX DecayProductMap.
    pub fn string_list_map(self) -> Option<UserInfoStringListMap<'a>> {
        self.collection_map()
            .filter(|map| map.has_lists())
            .map(UserInfoStringListMap)
    }

    pub(crate) fn collection_map(self) -> Option<UserInfoStringMap<'a>> {
        match self.target().strings.as_ref()? {
            StringCollection::Map(map) => Some(map.view(self.info.raw())),
            StringCollection::List(_) => None,
        }
    }

    /// Return a nested TList when its members are strings or null links.
    pub fn string_list(self) -> Option<UserInfoStringList<'a>> {
        match self.target().strings.as_ref()? {
            StringCollection::List(list) => Some(list.view(self.info.raw())),
            StringCollection::Map(_) => None,
        }
    }

    fn target(self) -> &'a Target {
        self.info.data.targets.as_slice()[self.link().target]
            .as_ref()
            .expect("validated UserInfo link")
    }

    /// Check whether two links reference the same target in this snapshot.
    pub fn same_target(self, other: Self) -> bool {
        Rc::ptr_eq(&self.info.data, &other.info.data) && self.link().target == other.link().target
    }

    /// Return the generic codec value. String collections have separate borrowed views.
    pub fn object(self) -> ObjectAvailability<'a> {
        let target = self.target();
        match &target.value {
            TargetValue::Available(value) => ObjectAvailability::Available(value),
            TargetValue::Unavailable(descriptor) => {
                ObjectAvailability::Unavailable(UnavailableUserObject {
                    info: self.info,
                    position: target.position,
                    descriptor,
                })
            }
        }
    }
}

/// Availability of a non-null UserInfo target. A framed unsupported target
/// can retain its link and identity without exposing its payload as a value.
pub enum ObjectAvailability<'a> {
    Available(&'a LoadedObject),
    Unavailable(UnavailableUserObject<'a>),
}

#[derive(Clone, Copy)]
pub struct UnavailableUserObject<'a> {
    info: &'a UserInfo,
    position: usize,
    descriptor: &'a Descriptor,
}

impl<'a> UnavailableUserObject<'a> {
    pub fn class_name(self) -> &'a [u8] {
        self.descriptor.class.bytes(self.info.raw())
    }

    pub fn class_version(self) -> Option<u16> {
        self.descriptor.version
    }

    /// Exact source declaration when available in the catalog.
    pub fn source_class(self) -> Option<&'a SourceClass> {
        self.descriptor.source.as_ref()
    }

    pub fn tree_key_offset(self) -> u64 {
        self.info.data.owner.key_offset
    }

    /// Object tag position in the decoded TTree key payload.
    pub fn payload_offset(self) -> usize {
        self.position
    }

    pub fn reason(self) -> &'static str {
        self.descriptor.reason
    }
}

impl<S: ByteSource> TTree<'_, S> {
    /// Explicitly load the optional list owned by this tree.
    pub fn load_user_info(&self) -> Result<Option<UserInfo>, Error> {
        if self.metadata.user_info.is_none() {
            return Ok(None);
        }
        self.load_user_info_with_registry(&DecoderRegistry::standard())
    }

    pub fn load_user_info_with_registry(
        &self,
        registry: &DecoderRegistry,
    ) -> Result<Option<UserInfo>, Error> {
        let Some(location) = &self.metadata.user_info else {
            return Ok(None);
        };
        self.read_user_info(location, registry)
            .and_then(|info| {
                self.file
                    .check_cancelled("publishing UserInfo", self.metadata.key_offset)?;
                Ok(info)
            })
            .map(Some)
            .map_err(|mut error| {
                error.read_context = Some(ReadContext {
                    dataset_key_offset: self.metadata.key_offset,
                    field_index: None,
                    entries: None,
                    accounting: self.file.accounting(),
                });
                if let Some(context) = error.object_context_mut() {
                    context.key_offset = Some(self.metadata.key_offset);
                }
                error
            })
    }

    fn read_user_info(
        &self,
        location: &Location,
        registry: &DecoderRegistry,
    ) -> Result<UserInfo, Error> {
        let budget = self.file.memory_budget();
        let mut marks = budget.allocate_at(
            location.map.marks.len(),
            "UserInfo object tags",
            location.origin,
        )?;
        marks
            .as_mut_slice()
            .copy_from_slice(location.map.marks.as_slice());
        let mut map = ObjectMap {
            marks,
            base: location.map.base,
        };
        let bytes = self.metadata.bytes.as_slice();
        let mut input = Wire::new(bytes, location.origin).in_compressed_unit(location.stored);
        input.at = location.at;
        let Pointer::Object {
            class: b"TList",
            mut body,
        } = input.pointer(&mut map)?
        else {
            return Err(input.unsupported("UserInfo requires an ordinary owned TList"));
        };
        let mut list = body.frame(5)?;
        let (unique_id, status_bits) = list.tobject_status()?;
        let name = Span::of(list.string()?, bytes);
        let count = list.count()?;
        if count > list.remaining() / 5 {
            return Err(list.bad("UserInfo link count exceeds TList extent"));
        }
        let charge = budget.reserve_at(
            (size_of::<ListData>() + 2 * size_of::<usize>()) as u64,
            "UserInfo control",
            self.metadata.key_offset,
        )?;
        let mut links =
            BudgetArray::filled(&budget, count, Link::default(), self.metadata.key_offset)?;
        let mut targets = BudgetArray::empty_slots(&budget, count)?;
        let mut unique = 0;
        // Ordinary top-level targets arrive in increasing wire order. Defer
        // references into collections so their earlier offsets cannot disturb
        // the binary search for subsequent top-level links.
        let mut nested = None;
        let mut nested_count = 0;
        let mut decode = TargetDecoder {
            file: self.file,
            registry,
            catalogue: None,
            budget: &budget,
            key_offset: self.metadata.key_offset,
        };
        for (position, link) in links.as_mut_slice().iter_mut().enumerate() {
            self.file
                .check_cancelled("decoding UserInfo link", self.metadata.key_offset)?;
            let at = list.at;
            let result = (|| {
                let pointer = list.pointer(&mut map).map_err(|error| {
                    unresolved_pointer(error, &list, at, map.base, &targets.as_slice()[..unique])
                })?;
                let target = match pointer {
                    Pointer::Null => return Err(list.unsupported("serialized null UserInfo link")),
                    Pointer::Reference(offset) => {
                        let registered = &targets.as_slice()[..unique];
                        match registered.binary_search_by_key(&offset, |target: &Option<Target>| {
                            target
                                .as_ref()
                                .expect("registered UserInfo object")
                                .position
                        }) {
                            Ok(index) => index,
                            Err(index) => {
                                let parent = registered[..index].last().and_then(Option::as_ref);
                                if !parent.is_some_and(|parent| parent.strings.is_some() &&
                                    matches!(&parent.value, TargetValue::Unavailable(d) if d.body.contains(offset))) {
                                    return Err(list.unsupported("UserInfo reference outside its admitted targets"));
                                }
                                if nested.is_none() {
                                    nested = Some(BudgetArray::filled(
                                        &budget,
                                        count - position,
                                        (0, 0),
                                        location.origin,
                                    )?);
                                }
                                nested.as_mut().expect("nested links").as_mut_slice()
                                    [nested_count] = (offset, position);
                                nested_count += 1;
                                // Patched after all direct links have been registered.
                                usize::MAX
                            }
                        }
                    }
                    Pointer::Object { class, body } => {
                        targets.as_mut_slice()[unique] =
                            Some(decode.target(at, class, body, &mut map)?);
                        unique += 1;
                        unique - 1
                    }
                };
                let option = Span::of(crate::strings::read_value(&mut list)?, bytes);
                Ok(Link { target, option })
            })();
            *link = result.map_err(|mut error: Error| {
                error.set_element_index(position);
                error
            })?;
        }
        list.finish()?;
        body.finish()?;
        if let Some(mut nested) = nested {
            let pending = &mut nested.as_mut_slice()[..nested_count];
            pending.sort_unstable();
            for group in pending.chunk_by(|a, b| a.0 == b.0) {
                self.file
                    .check_cancelled("decoding nested UserInfo target", self.metadata.key_offset)?;
                let (offset, position) = group[0];
                let mut wire =
                    Wire::new(bytes, location.origin).in_compressed_unit(location.stored);
                wire.at = offset;
                let Pointer::Object { class, body } = wire.pointer(&mut map)? else {
                    return Err(wire.bad("nested UserInfo reference target"));
                };
                let target =
                    decode
                        .target(offset, class, body, &mut map)
                        .map_err(|mut error| {
                            error.set_element_index(position);
                            error
                        })?;
                targets.as_mut_slice()[unique] = Some(target);
                for &(_, link) in group {
                    links.as_mut_slice()[link].target = unique;
                }
                unique += 1;
            }
        }
        if let Some(catalogue) = &decode.catalogue {
            for target in targets.as_mut_slice()[..unique].iter_mut().flatten() {
                if let TargetValue::Unavailable(descriptor) = &mut target.value
                    && descriptor.source.is_none()
                    && let Some(version) = descriptor.version
                {
                    descriptor.source = catalogue
                        .resolve(descriptor.class.bytes(bytes), Some(version))
                        .ok();
                }
            }
        }
        Ok(UserInfo {
            data: Rc::new(ListData {
                owner: self.metadata.clone(),
                name,
                unique_id,
                status_bits,
                links,
                targets,
                _charge: charge,
            }),
        })
    }
}

struct TargetDecoder<'a, S> {
    file: &'a RootFile<S>,
    registry: &'a DecoderRegistry,
    catalogue: Option<SourceCatalog>,
    budget: &'a MemoryBudget,
    key_offset: u64,
}

impl<S: ByteSource> TargetDecoder<'_, S> {
    fn target(
        &mut self,
        at: usize,
        class: &[u8],
        body: Wire<'_>,
        map: &mut ObjectMap,
    ) -> Result<Target, Error> {
        let strings = match class {
            b"TMap" => strings::read_map(body.clone(), map, self.budget)
                .map(StringCollection::Map)
                .map(Some),
            b"TList" => strings::read_list(body.clone(), map, self.budget)
                .map(StringCollection::List)
                .map(Some),
            _ => Ok(None),
        };
        let strings = match strings {
            Ok(strings) => strings,
            Err(error) if error.kind == ErrorKind::Unsupported => None,
            Err(error) => return Err(error),
        };
        let value = self.decode(class, body)?;
        Ok(Target {
            position: at,
            value,
            strings,
        })
    }

    fn decode(&mut self, class: &[u8], body: Wire<'_>) -> Result<TargetValue, Error> {
        let unavailable = |version, source, reason| {
            TargetValue::Unavailable(Descriptor {
                class: Span::of(class, body.bytes),
                version,
                source,
                body: Span {
                    start: body.at,
                    len: body.remaining(),
                },
                reason,
            })
        };
        let version = if crate::decoder::metadata_name_field(class).is_some() {
            body.clone().frame_any()?.0
        } else {
            let version = counted_version(&body);
            let require_explicit = !matches!(class, b"TVector3" | b"TLorentzVector");
            let Some(version) = version.filter(|&version| {
                self.registry
                    .has_registration(class, version, require_explicit)
                    && !self.registry.needs_collection_header(class, version)
            }) else {
                return Ok(unavailable(
                    version,
                    None,
                    "unsupported UserInfo object class",
                ));
            };
            version
        };
        if self.catalogue.is_none() {
            self.catalogue = Some(self.file.source_catalog()?);
        }
        let catalogue = self.catalogue.as_ref().expect("UserInfo source catalogue");
        let source = match catalogue.resolve(class, Some(version)) {
            Ok(source) => source,
            Err(error) if error.kind == ErrorKind::Unsupported => {
                return Ok(unavailable(Some(version), None, error.context));
            }
            Err(error) => return Err(error),
        };
        let decoder = match self.registry.prepare(source.clone(), self.budget, 0) {
            Ok(decoder) => decoder,
            Err(error) if error.kind == ErrorKind::Unsupported => {
                return Ok(unavailable(Some(version), Some(source), error.context));
            }
            Err(error) => return Err(error),
        };
        self.file
            .check_cancelled("decoding UserInfo target", self.key_offset)?;
        decoder
            .load_value(body, self.key_offset)
            .map_err(|error| decoder.annotate(error, Some(self.key_offset), "load UserInfo target"))
            .map(TargetValue::Available)
    }
}

fn counted_version(body: &Wire<'_>) -> Option<u16> {
    let mut outer = body.clone();
    let (version, _) = outer.frame_any().ok()?;
    outer.finish().ok()?;
    (1..0x4000).contains(&version).then_some(version)
}

fn unresolved_pointer(
    error: Error,
    list: &Wire<'_>,
    at: usize,
    base: usize,
    known: &[Option<Target>],
) -> Error {
    let (offset, mask) = match error.context {
        "invalid object reference tag" => (0, u32::MAX),
        "invalid class reference tag" => (4, 0x7fff_ffff),
        _ => return error,
    };
    // These references may be valid in ROOT but require interpreting a body
    // this reader skipped. Bounds alone do not establish the target identity.
    let target = list
        .bytes
        .get(at + offset..at + offset + 4)
        .and_then(|bytes| {
            ((u32::from_be_bytes(bytes.try_into().unwrap()) & mask) as usize).checked_sub(base + 2)
        });
    let skipped = target.is_some_and(|target| known.iter().flatten().any(|object| {
        matches!(&object.value, TargetValue::Unavailable(descriptor) if descriptor.body.contains(target))
    }));
    if skipped {
        let mut error = error;
        error.kind = ErrorKind::Unsupported;
        error.context = "UserInfo reference enters an unavailable object";
        error
    } else {
        error
    }
}
