use super::*;
use crate::{UserInfoValue, ttree::CollectionKind as Kind};

pub(super) struct Item<'a> {
    position: usize,
    body: Body<'a>,
}

enum Body<'a> {
    Object(BoundObject<'a>),
    Collection(UserInfoValue<'a>),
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
                let body = if let Some(value) = entry.collection() {
                    validate(value)?;
                    Body::Collection(value)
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
        Ok(Self { position, body })
    }

    pub(super) fn visit_declarations(
        &self,
        visit: &mut dyn FnMut(&'static metadata::Class) -> Result<(), Error>,
    ) -> Result<(), Error> {
        match &self.body {
            Body::Object(object) => object.visit_declarations(visit),
            Body::Collection(value) => {
                let mut map = false;
                let mut string = false;
                walk(*value, &mut |child| match child.kind() {
                    Kind::String => string = true,
                    Kind::Map => map = true,
                    Kind::List => {} // TList belongs to every TTree profile.
                });
                if map {
                    visit(&crate::objects::declaration::USER_MAP)?;
                }
                if string {
                    visit(&crate::objects::declaration::USER_STRING)?;
                }
                Ok(())
            }
        }
    }

    pub(super) fn emit<W: Write + Seek>(
        &self,
        e: &mut Encoder<'_, W>,
        refs: &mut References<'_>,
    ) -> io::Result<()> {
        match &self.body {
            Body::Collection(value) => emit_value(*value, e, refs),
            Body::Object(object) => {
                if let Some(target) = refs.begin(e, self.position, object.class.name)? {
                    object.emit(e)?;
                    e.end_frame(target)?;
                }
                Ok(())
            }
        }
    }
}

fn validate(value: UserInfoValue<'_>) -> Result<(), Error> {
    validate_properties(properties(value.status()))?;
    validate_string(value.name_bytes(), value.kind() != Kind::String)?;
    for (target, option) in value.links() {
        if let Some(target) = target {
            validate(target)?;
        }
        if let Some(option) = option {
            validate_string(option, true)?;
        }
    }
    Ok(())
}

fn walk<'a>(value: UserInfoValue<'a>, visit: &mut dyn FnMut(UserInfoValue<'a>)) {
    visit(value);
    for (child, _) in value.links() {
        if let Some(child) = child {
            walk(child, visit);
        }
    }
}

fn emit_value<W: Write + Seek>(
    value: UserInfoValue<'_>,
    e: &mut Encoder<'_, W>,
    refs: &mut References<'_>,
) -> io::Result<()> {
    let Some(target) = refs.begin(e, value.position(), value.class_name())? else {
        return Ok(());
    };
    let version = match value.kind() {
        Kind::String => 1,
        Kind::List => 5,
        Kind::Map => 3,
    };
    let frame = e.begin_frame(version)?;
    tobject(e, properties(value.status()))?;
    e.string(value.name_bytes())?;
    let links = value.links();
    match value.kind() {
        Kind::Map => e.u32((links.len() / 2) as u32)?,
        Kind::List => e.u32(links.len() as u32)?,
        Kind::String => {}
    }
    for (link, option) in links {
        if let Some(link) = link {
            emit_value(link, e, refs)?;
        } else {
            e.u32(0)?;
        }
        if let Some(option) = option {
            e.string(option)?;
        }
    }
    e.end_frame(frame)?;
    e.end_frame(target)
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
    let positions = |visit: &mut dyn FnMut(usize)| {
        for item in items.iter().flatten() {
            match item.body {
                Body::Object(_) => visit(item.position),
                Body::Collection(value) => walk(value, &mut |child| visit(child.position())),
            }
        }
    };
    let mut count = 0;
    positions(&mut |_| count += 1);
    let mut tags = BudgetArray::filled(budget, count, Tag::default(), 0)?;
    let mut slots = tags.as_mut_slice().iter_mut();
    positions(&mut |position| slots.next().expect("measured tags").position = position);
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
