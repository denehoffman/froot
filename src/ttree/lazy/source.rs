//! Readers shared by views of one tree. Each branch keeps just its most
//! recently requested entry, so retaining or revisiting a row is safe.
use super::*;
use crate::decoder::clones::Slots;
use std::cell::RefCell;

pub(super) struct Source<'a, S> {
    pub tree: TTree<'a, S>,
    state: RefCell<State<'a, S>>,
    _charge: Reservation,
}

struct State<'a, S> {
    readers: BudgetArray<Option<Box<Reader<'a, S>>>>,
    preparation: FieldPreparation,
    registry: crate::DecoderRegistry,
}

struct Reader<'a, S> {
    cursor: BatchReader<'a, S>,
    cache: BasketCache,
    batch: Option<EventBatch>,
    slots: Option<Slots>,
    _charge: Reservation,
}

impl<'a, S: ByteSource> Source<'a, S> {
    pub fn new(tree: &TTree<'a, S>) -> Result<Rc<Self>, Error> {
        let budget = tree.file.memory_budget();
        let readers = BudgetArray::empty_slots(&budget, tree.schema().len())?;
        let charge = budget.reserve((size_of::<Self>() + 2 * size_of::<usize>()) as u64)?;
        Ok(Rc::new(Self {
            tree: TTree {
                file: tree.file,
                metadata: tree.metadata.clone(),
            },
            state: RefCell::new(State {
                readers,
                preparation: FieldPreparation {
                    catalog: None,
                    reserve_control: false,
                },
                registry: crate::DecoderRegistry::standard(),
            }),
            _charge: charge,
        }))
    }

    fn access<T>(
        &self,
        index: usize,
        f: impl FnOnce(&mut Reader<'a, S>) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let mut state = self
            .state
            .try_borrow_mut()
            .map_err(|_| invalid("recursive lazy tree read"))?;
        let State {
            readers,
            preparation,
            registry,
        } = &mut *state;
        let slot = &mut readers.as_mut_slice()[index];
        if slot.is_none() {
            let field = self.tree.schema().field_at(index).expect("source field");
            let plan = self.tree.prepare_field(&field, registry, preparation)?;
            let cursor = plan.reader(0..self.tree.entries(), 1, usize::MAX)?;
            let budget = self.tree.file.memory_budget();
            let charge = budget
                .reserve((size_of::<Reader<'a, S>>() - size_of::<BatchReader<'a, S>>()) as u64)?;
            let cache = BasketCache::new(
                &budget,
                cursor.metadata.branches.as_slice()[index]
                    .counted
                    .map_or(1, |_| 2),
                crate::everyday::BATCH_BYTES,
                cache::Retention::Recent,
            )?;
            *slot = Some(Box::new(Reader {
                cursor,
                cache,
                batch: None,
                slots: None,
                _charge: charge,
            }));
        }
        f(slot.as_mut().expect("initialized branch"))
    }

    pub fn field(&self, index: usize) -> Result<FieldHandle, Error> {
        self.access(index, |r| Ok(r.cursor.field.clone()))
    }

    pub fn element(
        &self,
        index: usize,
        name: &[u8],
    ) -> Result<(FieldHandle, Option<crate::SourceClass>), Error> {
        self.access(index, |r| {
            let field = &r.cursor.field;
            let dims;
            let (ty, class) = if let Some(element) = r
                .cursor
                .decoder
                .as_ref()
                .and_then(crate::PreparedDecoder::clone_element)
            {
                (
                    FieldType::Record(element.schema()),
                    Some(element.source().clone()),
                )
            } else if let Some(child) = r
                .cursor
                .decoder
                .as_ref()
                .and_then(crate::PreparedDecoder::vector_element)
            {
                (
                    FieldType::Record(child.schema()),
                    Some(child.source_class().clone()),
                )
            } else if let Some(split) = &r.cursor.split_clones {
                (
                    FieldType::Record(split.element_schema()?),
                    Some(split.source().clone()),
                )
            } else {
                let (kind, inner) = match field.shape() {
                    Some(Shape::Sequence) if field.sequence_primitive().is_some() => (
                        field.sequence_primitive().unwrap(),
                        field.inner_dimensions().unwrap_or_default(),
                    ),
                    Some(Shape::FixedArray(kind)) => {
                        dims = field.dimensions().unwrap_or_default();
                        (
                            kind,
                            dims.get(1..)
                                .ok_or_else(|| invalid("missing array extent"))?,
                        )
                    }
                    _ => {
                        return Err(invalid("indexed branch must be an array or collection")
                            .with_field_name(field.name()));
                    }
                };
                let ty = if inner.is_empty() {
                    FieldType::Primitive(kind)
                } else {
                    FieldType::FixedArray(kind, inner)
                };
                (ty, None)
            };
            Ok((synthetic(&self.tree, name, ty)?, class))
        })
    }

    pub fn read(&self, entry: u64, branch: usize, index: Option<usize>) -> Result<Value, Error> {
        self.read_member(entry, branch, index, None, None)
    }
    pub fn read_member(
        &self,
        entry: u64,
        branch: usize,
        index: Option<usize>,
        member: Option<&[u8]>,
        group_len: Option<usize>,
    ) -> Result<Value, Error> {
        let file = self.tree.file;
        let key = self.tree.metadata.key_offset;
        file.check_cancelled("reading lazy TTree row", key)?;
        let fetch = || {
            self.access(branch, |reader| {
                if reader.cursor.next != entry {
                    reader.cursor.next = entry;
                    reader.slots = None;
                    reader.batch = None;
                }
                reader.read(index, member, group_len)
            })
        };
        let mut result = fetch();
        if matches!(&result,Err(e) if e.kind==ErrorKind::ResourceLimit) {
            // Decoded rows and baskets are optional. Keep the prepared plans,
            // evict all optional storage, and retry the same coordinate once.
            let mut state = self
                .state
                .try_borrow_mut()
                .map_err(|_| invalid("recursive lazy tree read"))?;
            for reader in state.readers.as_mut_slice().iter_mut().flatten() {
                reader.cache.release();
                reader.slots = None;
                reader.batch = None;
            }
            drop(state);
            result = fetch();
        }
        result.map_err(|mut e| {
            if let Some(i) = index {
                e.set_element_index(i);
            }
            e.read_context = Some(crate::ReadContext {
                dataset_key_offset: key,
                field_index: Some(branch),
                entries: Some(entry..entry + 1),
                accounting: file.accounting(),
            });
            e.with_field_name(
                self.tree
                    .schema()
                    .field_at(branch)
                    .expect("bound branch")
                    .name(),
            )
        })
    }
}

impl<S: ByteSource> Reader<'_, S> {
    fn read(
        &mut self,
        index: Option<usize>,
        member: Option<&[u8]>,
        group_len: Option<usize>,
    ) -> Result<Value, Error> {
        if let Some(batch) = &self.batch {
            return Ok(Value::Batch(batch.clone(), index));
        }
        let cursor = &self.cursor;
        let mut window = ReadWindow {
            cache: &mut self.cache,
            selected: None,
        };
        if let (Some(i), Some(len)) = (index, group_len)
            && let Some(leaf) = cursor.metadata.branches.as_slice()[cursor.physical.index].counted
            && let Some(value) = leaf.element(cursor, &mut window, len, i)?
        {
            return Ok(Value::Scalar(value));
        }
        if let Some(i) = index
            && let Some(child) = cursor
                .decoder
                .as_ref()
                .and_then(crate::PreparedDecoder::indexed_element)
        {
            let mut result = None;
            let branch = cursor.metadata.branches.as_slice()[cursor.physical.index];
            cursor.visit_entries(
                branch,
                BasketEntries::Offsets,
                1,
                &mut window,
                None,
                |basket, _, _, range| {
                    let mut wire = basket.wire(range);
                    let read = || {
                        let size = wire.u8()? as usize;
                        if wire.take(size)? != crate::decoder::clones::NAME || wire.u8()? != 0 {
                            return Err(wire.unsupported("collection runtime class prefix"));
                        }
                        let slots = match &mut self.slots {
                            Some(slots) => slots,
                            None => self.slots.insert(Slots::open(wire.clone(), child)?),
                        };
                        slots.load(wire, child, cursor.metadata.key_offset, i, member)
                    };
                    result = Some(read().map_err(|e| basket.attribute(e))?);
                    Ok(())
                },
            )?;
            return Ok(Value::Object(result.expect("visited one entry")));
        }
        let batch = cursor.decode_using(1, &mut window)?;
        self.batch = Some(batch.clone());
        Ok(Value::Batch(batch, index))
    }
}
