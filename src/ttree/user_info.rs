use super::*;
use crate::compression::StoredExtent;
use crate::{
    DecoderRegistry, LoadedObject, MemoryBudget, MetadataClass, ReadContext, SourceCatalog,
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
}

enum TargetValue {
    Available(LoadedObject),
    Unavailable(Descriptor),
}

struct Descriptor {
    class: Span,
    version: Option<u16>,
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

    pub fn position(self) -> usize {
        self.position
    }

    pub fn option_bytes(self) -> &'a [u8] {
        self.link().option.bytes(self.info.raw())
    }

    /// Check whether two links reference the same target in this snapshot.
    pub fn same_target(self, other: Self) -> bool {
        Rc::ptr_eq(&self.info.data, &other.info.data) && self.link().target == other.link().target
    }

    pub fn object(self) -> ObjectAvailability<'a> {
        let target = self.info.data.targets.as_slice()[self.link().target]
            .as_ref()
            .expect("validated UserInfo link");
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
                    Pointer::Reference(position) => targets.as_slice()[..unique]
                        .binary_search_by_key(&position, |target: &Option<Target>| {
                            target
                                .as_ref()
                                .expect("registered UserInfo object")
                                .position
                        })
                        .map_err(|_| {
                            list.unsupported("UserInfo reference outside its admitted targets")
                        })?,
                    Pointer::Object { class, body } => {
                        let value = decode.decode(class, body)?;
                        targets.as_mut_slice()[unique] = Some(Target {
                            position: at,
                            value,
                        });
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
    fn decode(&mut self, class: &[u8], body: Wire<'_>) -> Result<TargetValue, Error> {
        let unavailable = |version, reason| {
            TargetValue::Unavailable(Descriptor {
                class: Span::of(class, body.bytes),
                version,
                body: Span {
                    start: body.at,
                    len: body.remaining(),
                },
                reason,
            })
        };
        if !matches!(class, b"TNamed" | b"TObjString") {
            return Ok(unavailable(None, "unsupported UserInfo object class"));
        }
        let (version, _) = body.clone().frame_any()?;
        if self.catalogue.is_none() {
            self.catalogue = Some(self.file.source_catalog()?);
        }
        let catalogue = self.catalogue.as_ref().expect("UserInfo source catalogue");
        let decoder = catalogue
            .resolve(class, Some(version))
            .and_then(|source| self.registry.prepare(source, self.budget, 0));
        let decoder = match decoder {
            Ok(decoder) => decoder,
            Err(error) if error.kind == ErrorKind::Unsupported => {
                return Ok(unavailable(Some(version), error.context));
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
