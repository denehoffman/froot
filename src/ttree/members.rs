use super::*;
use crate::schema::MemberSelection;
use crate::value::RecordStorage;

pub(super) struct MemberProjection<'a, S> {
    pub(super) field: FieldHandle,
    kind: MemberRead<'a, S>,
    _charge: Reservation,
}

enum MemberRead<'a, S> {
    Enclosing(BudgetArray<usize>),
    Fixed(fixed::Layout, BudgetArray<usize>),
    Split {
        source: crate::SourceClass,
        reads: BudgetArray<Option<PreparedRead<'a, S>>>,
        fields: BudgetArray<(usize, usize)>,
    },
}

impl<'a, S: ByteSource> TTree<'a, S> {
    /// Project literal paths relative to one top-level field.
    ///
    /// Each segment is one stored name. Records and collection axes along
    /// the path remain visible, with only the selected members.
    pub fn prepare_members(
        &self,
        root: &FieldHandle,
        paths: &[&[&[u8]]],
    ) -> Result<PreparedRead<'a, S>, Error> {
        self.prepare_members_with_registry(root, paths, &crate::DecoderRegistry::standard())
    }

    pub fn prepare_members_with_registry(
        &self,
        root: &FieldHandle,
        paths: &[&[&[u8]]],
        registry: &crate::DecoderRegistry,
    ) -> Result<PreparedRead<'a, S>, Error> {
        let result = (|| {
            if !self.schema().contains(0, root) {
                return Err(Error::codec(
                    ErrorKind::InvalidHandle,
                    "member projection requires a root from this tree",
                ));
            }
            self.file
                .check_cancelled("preparing TTree members", self.metadata.key_offset)?;
            let budget = self.file.memory_budget();
            let branch = self.metadata.branches.as_slice()[root.index];
            let mut preparation = FieldPreparation {
                catalog: None,
                reserve_control: false,
            };
            if split::clones::is_selected(&self.metadata.branches, root.index) {
                let selection = MemberSelection::prepare(root, &budget, paths)?;
                let catalog = preparation.catalog(self.file)?;
                let plan = split::clones::Plan::prepare_selected(
                    self,
                    root,
                    selection.sources.as_slice(),
                    catalog,
                )?;
                return self.member_plan(root, selection.field, Some(plan), None);
            }
            if split::is_split_record(branch) {
                let selection = MemberSelection::prepare(root, &budget, paths)?;
                return self.prepare_split_members(root, selection, registry, &mut preparation);
            }
            let mut source = self.prepare_with_registry(root, registry)?;
            let selection = MemberSelection::prepare(source.field(), &budget, paths)?;
            let kind = match branch.fixed {
                Some(layout @ fixed::Layout::Record { .. }) => {
                    MemberRead::Fixed(layout, selection.sources)
                }
                _ => MemberRead::Enclosing(selection.sources),
            };
            source.member_projection = Some(member_projection(&budget, selection.field, kind)?);
            self.file
                .check_cancelled("preparing TTree members", self.metadata.key_offset)?;
            Ok(source)
        })();
        result.map_err(|mut error: Error| {
            if error.read_context.is_none() {
                error.read_context = Some(crate::ReadContext {
                    dataset_key_offset: self.metadata.key_offset,
                    field_index: self.schema().owns(root).then_some(root.index),
                    entries: None,
                    accounting: self.file.accounting(),
                });
            }
            error
        })
    }

    fn prepare_split_members(
        &self,
        root: &FieldHandle,
        selection: MemberSelection,
        registry: &crate::DecoderRegistry,
        preparation: &mut FieldPreparation,
    ) -> Result<PreparedRead<'a, S>, Error> {
        let budget = self.file.memory_budget();
        let schema = root.schema();
        let leaves = selection
            .sources
            .as_slice()
            .iter()
            .copied()
            .enumerate()
            .filter(|&(_, input)| schema.shape_at(input) != Some(Shape::Record));
        let count = leaves.clone().count();
        let mut reads = BudgetArray::empty_slots(&budget, count)?;
        let mut fields = BudgetArray::filled(&budget, count, (0, 0), 0)?;
        for ((read, field), (output, input)) in reads
            .as_mut_slice()
            .iter_mut()
            .zip(fields.as_mut_slice())
            .zip(leaves)
        {
            let plan = self.prepare_field(
                &FieldHandle::in_schema(schema, input),
                registry,
                preparation,
            )?;
            *field = (plan.source_field().index, output);
            *read = Some(plan);
        }
        let catalog = preparation.catalog(self.file)?;
        let branch = self.metadata.branches.as_slice()[root.index];
        let source = split::record_source(branch, catalog).ok_or_else(|| {
            Error::codec(
                ErrorKind::Unsupported,
                "split record class differs from catalog",
            )
        })?;
        let output = selection.field;
        let kind = MemberRead::Split {
            source,
            reads,
            fields,
        };
        let plan = member_projection(&budget, output.clone(), kind)?;
        self.member_plan(root, output, None, Some(plan))
    }

    fn member_plan(
        &self,
        root: &FieldHandle,
        field: FieldHandle,
        split_clones: Option<split::clones::Plan>,
        member_projection: Option<Rc<MemberProjection<'a, S>>>,
    ) -> Result<PreparedRead<'a, S>, Error> {
        self.file
            .check_cancelled("preparing TTree members", self.metadata.key_offset)?;
        let charge = self
            .file
            .memory_budget()
            .reserve(size_of::<PreparedRead<'a, S>>() as u64)?;
        Ok(PreparedRead {
            file: self.file,
            metadata: self.metadata.clone(),
            field,
            physical: root.clone(),
            decoder: None,
            split_clones,
            member_projection,
            _charge: Some(charge),
        })
    }
}

fn member_projection<'a, S>(
    budget: &crate::MemoryBudget,
    field: FieldHandle,
    kind: MemberRead<'a, S>,
) -> Result<Rc<MemberProjection<'a, S>>, Error> {
    let charge =
        budget.reserve((size_of::<MemberProjection<'a, S>>() + 2 * size_of::<usize>()) as u64)?;
    Ok(Rc::new(MemberProjection {
        field,
        kind,
        _charge: charge,
    }))
}

impl<S: ByteSource> MemberProjection<'_, S> {
    pub(super) fn split_fields(&self) -> Option<&[(usize, usize)]> {
        match &self.kind {
            MemberRead::Split { fields, .. } => Some(fields.as_slice()),
            MemberRead::Enclosing(_) | MemberRead::Fixed(..) => None,
        }
    }

    pub(super) fn split_source(&self) -> Option<&crate::SourceClass> {
        match &self.kind {
            MemberRead::Split { source, .. } => Some(source),
            MemberRead::Enclosing(_) | MemberRead::Fixed(..) => None,
        }
    }

    pub(super) fn decode(
        &self,
        reader: &BatchReader<'_, S>,
        count: usize,
        cache: &mut BasketCache,
    ) -> Result<EventBatch, Error> {
        match &self.kind {
            MemberRead::Enclosing(sources) => reader
                .decode_body(count, cache)?
                .retain_record_members(&self.field, sources.as_slice()),
            MemberRead::Fixed(layout, sources) => fixed::decode_selected(
                reader,
                *layout,
                &self.field,
                Some(sources.as_slice()),
                count,
                cache,
            ),
            MemberRead::Split {
                source,
                reads,
                fields,
            } => {
                let budget = reader.file.memory_budget();
                let charge = EventBatch::reserve_control(&budget)?;
                let schema = self.field.schema();
                let mut storage = RecordStorage::new(&budget, schema, count)?;
                for index in 0..schema.field_count() {
                    if schema.shape_at(index) == Some(Shape::Record) {
                        storage.mark_column(index);
                    }
                }
                for (read, &(physical, index)) in
                    reads.as_slice().iter().flatten().zip(fields.as_slice())
                {
                    let entries = reader.next..reader.next + count as u64;
                    let values = read
                        .reader(entries.clone(), count, usize::MAX)
                        .and_then(|leaf| leaf.decode_using(count, cache))
                        .map_err(|mut error| {
                            error
                                .read_context
                                .get_or_insert_with(|| crate::ReadContext {
                                    dataset_key_offset: reader.metadata.key_offset,
                                    field_index: Some(physical),
                                    entries: Some(entries),
                                    accounting: reader.file.accounting(),
                                });
                            error
                        })?;
                    let column = values.column(read.field())?;
                    let input = match read.field().shape() {
                        Some(Shape::FixedArray(_)) => column.as_fixed_array()?.values(),
                        _ => column.as_primitive()?,
                    };
                    let (start, output) = storage.primitive_output(index);
                    output.copy_at(start, input);
                }
                crate::value::validate(&mut storage)?;
                Ok(EventBatch::records(
                    self.field.clone(),
                    reader.physical.clone(),
                    source.clone(),
                    reader.next,
                    count,
                    storage,
                    charge,
                ))
            }
        }
    }
}
