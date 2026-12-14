use super::*;
use crate::{UserInfoStringList, UserInfoStringMap, ttree::CollectionTarget};

pub(super) struct Item<'a> {
    position: usize,
    body: Body<'a>,
}

struct Header<'a> {
    version: u16,
    name: &'a [u8],
    status: (u32, u32),
    count: usize,
}

enum Body<'a> {
    Object(BoundObject<'a>),
    Map(UserInfoStringMap<'a>),
    List(UserInfoStringList<'a>),
}

fn properties((unique_id, bits): (u32, u32)) -> UserInfoProperties {
    UserInfoProperties {
        unique_id,
        status_bits: bits & !LIFETIME_BITS,
    }
}

impl<'a> Item<'a> {
    pub(super) fn bind(
        link: InfoLink<'a>,
        budget: &MemoryBudget,
        registry: &EncoderRegistry,
    ) -> Result<Self, Error> {
        let (position, body) = match link.target {
            LinkTarget::Built(target) => (link.index, Body::Object(target.bind(budget, registry)?)),
            LinkTarget::Loaded(entry) => {
                let body = if let Some(map) = entry.collection_map() {
                    Body::Map(map)
                } else if let Some(list) = entry.string_list() {
                    Body::List(list)
                } else {
                    match entry.object() {
                        ObjectAvailability::Available(object) => {
                            Body::Object(BoundObject::from_loaded(budget, registry, object, true)?)
                        }
                        ObjectAvailability::Unavailable(object) => {
                            return Err(Error::new(
                                ErrorKind::Unsupported,
                                "required UserInfo copy target is unavailable",
                                object.tree_key_offset(),
                                0,
                            ));
                        }
                    }
                };
                (entry.target_position(), body)
            }
        };
        let item = Self { position, body };
        item.validate()?;
        Ok(item)
    }

    fn validate(&self) -> Result<(), Error> {
        if let Some(Header { name, status, .. }) = self.header() {
            validate_string(name, true)?;
            validate_properties(properties(status))?;
            for (target, option) in self.links() {
                match target {
                    Some(CollectionTarget::String(target)) => {
                        validate_properties(properties(target.status))?;
                        validate_string(target.value, false)?;
                    }
                    Some(CollectionTarget::List(position, list)) => {
                        Self {
                            position,
                            body: Body::List(list),
                        }
                        .validate()?;
                    }
                    None => {}
                }
                if let Some(option) = option {
                    validate_string(option, true)?;
                }
            }
        }
        Ok(())
    }

    pub(super) fn visit_declarations(
        &self,
        visit: &mut impl FnMut(&'static metadata::Class) -> Result<(), Error>,
    ) -> Result<(), Error> {
        match &self.body {
            Body::Object(object) => object.visit_declarations(visit),
            Body::Map(_) => {
                visit(&metadata::USER_MAP)?;
                visit(&metadata::USER_STRING)
            }
            Body::List(_) => visit(&metadata::USER_STRING),
        }
    }

    fn header(&self) -> Option<Header<'a>> {
        match self.body {
            Body::Object(_) => None,
            Body::Map(map) => Some(Header {
                version: 3,
                name: map.name_bytes(),
                status: map.status(),
                count: map.pairs().len(),
            }),
            Body::List(list) => Some(Header {
                version: 5,
                name: list.name_bytes(),
                status: list.status(),
                count: list.entries().len(),
            }),
        }
    }

    fn links(&self) -> impl Iterator<Item = (Option<CollectionTarget<'a>>, Option<&'a [u8]>)> {
        let (map, list) = match self.body {
            Body::Object(_) => (None, None),
            Body::Map(map) => (Some(map), None),
            Body::List(list) => (None, Some(list)),
        };
        map.into_iter()
            .flat_map(|map| map.targets())
            .map(|target| (target, None))
            .chain(
                list.into_iter()
                    .flat_map(|list| list.targets())
                    .map(|(target, option)| (target.map(CollectionTarget::String), Some(option))),
            )
    }

    fn positions(&self) -> impl Iterator<Item = usize> + '_ {
        std::iter::once(self.position).chain(
            self.links()
                .filter_map(|(target, _)| target)
                .flat_map(|target| {
                    let (position, children) = match target {
                        CollectionTarget::String(string) => (string.position, None),
                        CollectionTarget::List(position, list) => (position, Some(list)),
                    };
                    std::iter::once(position).chain(
                        children
                            .into_iter()
                            .flat_map(|list| list.targets())
                            .filter_map(|(child, _)| child.map(|s| s.position)),
                    )
                }),
        )
    }

    pub(super) fn emit<W: Write + Seek>(
        &self,
        e: &mut Encoder<'_, W>,
        refs: &mut References<'_>,
    ) -> io::Result<()> {
        let class = match &self.body {
            Body::Object(object) => object.class.name,
            Body::Map(_) => b"TMap",
            Body::List(_) => b"TList",
        };
        let Some(target) = refs.begin(e, self.position, class)? else {
            return Ok(());
        };
        if let Body::Object(object) = &self.body {
            object.emit(e)?;
        } else {
            let Header {
                version,
                name,
                status,
                count,
            } = self.header().expect("collection header");
            let frame = e.begin_frame(version)?;
            tobject(e, properties(status))?;
            e.string(name)?;
            e.u32(count as u32)?;
            for (link, option) in self.links() {
                if let Some(CollectionTarget::List(position, list)) = link {
                    Self {
                        position,
                        body: Body::List(list),
                    }
                    .emit(e, refs)?;
                } else if let Some(CollectionTarget::String(string)) = link {
                    if let Some(pointer) = refs.begin(e, string.position, b"TObjString")? {
                        let body = e.begin_frame(1)?;
                        tobject(e, properties(string.status))?;
                        e.string(string.value)?;
                        e.end_frame(body)?;
                        e.end_frame(pointer)?;
                    }
                } else {
                    e.u32(0)?;
                }
                if let Some(option) = option {
                    e.string(option)?;
                }
            }
            e.end_frame(frame)?;
        }
        e.end_frame(target)
    }
}

// Source positions identify distinct objects even when their strings are equal.
// A selected link can become the first occurrence of a previously shared string.
#[derive(Clone, Copy, Default)]
pub(super) struct Tag {
    position: usize,
    output: u32,
}

pub(super) fn tags(
    budget: &MemoryBudget,
    items: &[Option<Item<'_>>],
) -> Result<BudgetArray<Tag>, Error> {
    let positions = || items.iter().flatten().flat_map(Item::positions);
    let mut tags = BudgetArray::filled(budget, positions().count(), Tag::default(), 0)?;
    for (tag, position) in tags.as_mut_slice().iter_mut().zip(positions()) {
        tag.position = position;
    }
    tags.as_mut_slice().sort_unstable_by_key(|tag| tag.position);
    Ok(tags)
}

pub(super) struct References<'a> {
    tags: &'a mut [Tag],
    aliases: Option<&'a mut [u32]>,
    pub count: usize,
}

impl<'a> References<'a> {
    pub(super) fn new(tags: &'a mut [Tag], aliases: Option<&'a mut [u32]>) -> Self {
        for tag in tags.iter_mut() {
            tag.output = 0;
        }
        Self {
            tags,
            aliases,
            count: 0,
        }
    }

    fn begin<W: Write + Seek>(
        &mut self,
        e: &mut Encoder<'_, W>,
        position: usize,
        class: &[u8],
    ) -> io::Result<Option<u64>> {
        let index = self
            .tags
            .binary_search_by_key(&position, |tag| tag.position)
            .expect("indexed UserInfo target");
        let tag = &mut self.tags[index];
        if tag.output == 0 {
            let (frame, output) = e.object(class)?;
            tag.output = output;
            Ok(Some(frame))
        } else {
            if let Some(aliases) = &mut self.aliases {
                aliases[self.count] = e.pos as u32;
            }
            self.count += 1;
            e.u32(tag.output)?;
            Ok(None)
        }
    }
}
