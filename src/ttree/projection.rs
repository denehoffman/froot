use super::*;

struct Projection<'a, S> {
    file: &'a RootFile<S>,
    metadata: Rc<Metadata>,
    schema: Schema,
    fields: BudgetArray<Option<PreparedRead<'a, S>>>,
    _charge: Reservation,
}

/// A reusable TTree read plan. Output fields follow the order of the selection.
pub struct PreparedProjection<'a, S> {
    plan: Rc<Projection<'a, S>>,
}
impl<'a, S: ByteSource> TTree<'a, S> {
    pub fn prepare_projection(
        &self,
        fields: &[FieldHandle],
    ) -> Result<PreparedProjection<'a, S>, Error> {
        self.prepare_projection_with_registry(fields, &crate::DecoderRegistry::standard())
    }

    pub fn prepare_projection_with_registry(
        &self,
        fields: &[FieldHandle],
        registry: &crate::DecoderRegistry,
    ) -> Result<PreparedProjection<'a, S>, Error> {
        let invalid = |kind, reason| self.projection_error(kind, reason);
        for (index, field) in fields.iter().enumerate() {
            if !self.schema().owns(field) {
                return Err(invalid(
                    ErrorKind::InvalidHandle,
                    "projection field belongs to another schema",
                ));
            }
            if fields[..index].iter().any(|prior| prior.same(field)) {
                return Err(invalid(
                    ErrorKind::InvalidRequest,
                    "duplicate TTree projection field",
                ));
            }
        }
        self.prepare_projection_fields(fields.iter().cloned(), registry)
    }

    // The caller has resolved distinct fields from this tree's schema.
    pub(super) fn prepare_projection_fields(
        &self,
        fields: impl ExactSizeIterator<Item = FieldHandle>,
        registry: &crate::DecoderRegistry,
    ) -> Result<PreparedProjection<'a, S>, Error> {
        if fields.len() == 0 {
            return Err(self.projection_error(ErrorKind::InvalidRequest, "empty TTree projection"));
        }
        let budget = self.file.memory_budget();
        let mut layouts = BudgetArray::empty_slots(&budget, fields.len())?;
        let mut preparation = FieldPreparation {
            catalog: None,
            reserve_control: false,
        };
        for (slot, field) in layouts.as_mut_slice().iter_mut().zip(fields) {
            *slot = Some(self.prepare_field(&field, registry, &mut preparation)?);
        }
        self.freeze_projection(layouts)
    }

    /// Combine prepared fields and member selections from this tree in caller order.
    /// Bind mappings against the returned projection's schema.
    pub fn combine_prepared(
        &self,
        plans: impl IntoIterator<IntoIter: ExactSizeIterator, Item = PreparedRead<'a, S>>,
    ) -> Result<PreparedProjection<'a, S>, Error> {
        let plans = plans.into_iter();
        let invalid = |kind, context| self.projection_error(kind, context);
        if plans.len() == 0 {
            return Err(invalid(ErrorKind::InvalidRequest, "empty TTree projection"));
        }
        let mut layouts = BudgetArray::empty_slots(&self.file.memory_budget(), plans.len())?;
        for (index, plan) in plans.enumerate() {
            if !Rc::ptr_eq(&self.metadata, &plan.metadata) {
                return Err(invalid(
                    ErrorKind::InvalidHandle,
                    "prepared selection belongs to another tree",
                ));
            }
            let (prior, remaining) = layouts.as_mut_slice().split_at_mut(index);
            let slot = remaining.first_mut().ok_or_else(|| {
                invalid(
                    ErrorKind::InvalidRequest,
                    "incorrect prepared selection count",
                )
            })?;
            if prior
                .iter()
                .flatten()
                .any(|prior: &PreparedRead<'_, S>| prior.field().name() == plan.field().name())
            {
                return Err(invalid(
                    ErrorKind::InvalidRequest,
                    "duplicate projected root name",
                ));
            }
            *slot = Some(plan);
        }
        if layouts.as_slice().last().is_some_and(Option::is_none) {
            return Err(invalid(
                ErrorKind::InvalidRequest,
                "incorrect prepared selection count",
            ));
        }
        self.freeze_projection(layouts)
    }

    pub(super) fn projection_error(&self, kind: ErrorKind, reason: &'static str) -> Error {
        let mut error = Error::new(kind, reason, self.metadata.key_offset, 0);
        error.read_context = Some(crate::ReadContext {
            dataset_key_offset: self.metadata.key_offset,
            field_index: None,
            entries: None,
            accounting: self.file.accounting(),
        });
        error
    }

    fn freeze_projection(
        &self,
        layouts: BudgetArray<Option<PreparedRead<'a, S>>>,
    ) -> Result<PreparedProjection<'a, S>, Error> {
        let budget = self.file.memory_budget();
        let charge = budget.reserve(
            (std::mem::size_of::<Projection<'_, S>>() + 2 * std::mem::size_of::<usize>()) as u64,
        )?;
        let mut schema = Schema::projection(
            &budget,
            self.name(),
            self.metadata.classes().as_slice(),
            layouts.as_slice().iter().flatten().map(PreparedRead::field),
        )?;
        let fields = layouts.as_slice();
        schema.set_tree_bindings(
            &budget,
            fields.iter().map(|plan| {
                let plan = plan.as_ref().expect("prepared field");
                let index = plan.source_field().index;
                let object = if plan.member_projection.is_none()
                    && plan.field().shape() == Some(Shape::Record)
                {
                    self.schema().tree_object(index)
                } else {
                    None
                };
                let counter = self.schema().tree_counter(index).and_then(|counter| {
                    fields.iter().position(|candidate| {
                        candidate.as_ref().is_some_and(|candidate| {
                            candidate.source_field().index == counter
                                && matches!(
                                    candidate.field().shape(),
                                    Some(Shape::Primitive(PrimitiveType::I32 | PrimitiveType::U32))
                                )
                        })
                    })
                });
                (counter, object)
            }),
        )?;
        self.file
            .check_cancelled("preparing TTree projection", self.metadata.key_offset)?;
        Ok(PreparedProjection {
            plan: Rc::new(Projection {
                file: self.file,
                metadata: self.metadata.clone(),
                schema,
                fields: layouts,
                _charge: charge,
            }),
        })
    }
}
impl<'a, S: ByteSource> PreparedProjection<'a, S> {
    pub(super) fn tree(&self) -> TTree<'a, S> {
        TTree {
            file: self.plan.file,
            metadata: self.plan.metadata.clone(),
        }
    }

    pub(super) fn reads(&self) -> impl Iterator<Item = &PreparedRead<'a, S>> {
        self.plan.fields.as_slice().iter().flatten()
    }

    pub fn schema(&self) -> &Schema {
        &self.plan.schema
    }

    /// Bind an application view to one of the projected fields.
    pub fn prepare_mapping<M: crate::EventMapping>(
        &self,
        field: &FieldHandle,
    ) -> Result<crate::PreparedMapping<M>, Error> {
        let source = self.source_field(field)?;
        crate::PreparedMapping::new(
            field,
            crate::ReadContext {
                dataset_key_offset: self.plan.metadata.key_offset,
                field_index: Some(source.index),
                entries: None,
                accounting: self.plan.file.accounting(),
            },
            self.plan.file.memory_budget(),
        )
    }

    /// Physical dependencies for each field, in the original selection order.
    pub fn explain(&self) -> impl Iterator<Item = (FieldHandle, ReadExplanation<'_>)> {
        self.schema().fields().zip(
            self.plan
                .fields
                .as_slice()
                .iter()
                .flatten()
                .map(PreparedRead::explain),
        )
    }

    pub fn source_field(&self, field: &FieldHandle) -> Result<&FieldHandle, Error> {
        if !self.schema().contains(0, field) {
            return Err(Error::codec(
                ErrorKind::InvalidHandle,
                "field belongs to another projection",
            ));
        }
        Ok(self.plan.fields.as_slice()[field.index]
            .as_ref()
            .expect("prepared field")
            .source_field())
    }

    /// Begin a synchronous reader. One complete basket at a time is decoded
    /// for each successive field plan in the projection.
    pub fn reader(
        &self,
        range: Range<u64>,
        event_cap: usize,
        byte_target: usize,
    ) -> Result<ProjectionReader<'a, S>, Error> {
        self.reader_with_cache(range, event_cap, byte_target, 0)
    }

    /// Keep up to `cache_bytes` of recently used baskets within the file budget.
    /// If a batch needs that memory, the reader frees the cache and continues
    /// without it. Pass zero to disable caching from the start.
    pub fn reader_with_cache(
        &self,
        range: Range<u64>,
        event_cap: usize,
        byte_target: usize,
        cache_bytes: usize,
    ) -> Result<ProjectionReader<'a, S>, Error> {
        self.plan
            .file
            .check_cancelled("creating projection reader", self.plan.metadata.key_offset)?;
        let row_bytes = self.schema().row_bytes()?;
        if range.start > range.end
            || range.end > self.plan.metadata.entries
            || event_cap == 0
            || byte_target < row_bytes
        {
            return Err(Error::new(
                ErrorKind::InvalidRequest,
                "invalid entry range or batch targets",
                self.plan.metadata.key_offset,
                0,
            ));
        }
        let charge = self
            .plan
            .file
            .memory_budget()
            .reserve(std::mem::size_of::<ProjectionReader<'_, S>>() as u64)?;
        let cache = BasketCache::new(
            &self.plan.file.memory_budget(),
            self.schema().len(),
            cache_bytes,
            cache::Retention::Recent,
        )?;
        Ok(ProjectionReader {
            plan: self.plan.clone(),
            next: range.start,
            end: range.end,
            cap: event_cap.min(byte_target / row_bytes),
            failed: false,
            cache,
            _charge: charge,
        })
    }
}

/// Ordered multi-field batch reader. Resource refusal preserves its next entry.
pub struct ProjectionReader<'a, S> {
    plan: Rc<Projection<'a, S>>,
    next: u64,
    end: u64,
    cap: usize,
    failed: bool,
    cache: BasketCache,
    _charge: Reservation,
}
impl<'a, S: ByteSource> ProjectionReader<'a, S> {
    // An automatic scan needs only the baskets that straddle batch boundaries.
    pub(super) fn reuse_spanning_baskets(&mut self, bytes: usize) -> Result<(), Error> {
        if self.end - self.next > self.cap as u64 {
            self.cache = BasketCache::new(
                &self.plan.file.memory_budget(),
                self.plan.schema.len(),
                bytes,
                cache::Retention::Spanning,
            )?;
        }
        Ok(())
    }

    /// Entry at which the next projection batch would start.
    pub fn next_entry(&self) -> u64 {
        self.next
    }

    pub fn batches(&mut self) -> ProjectionBatches<'_, 'a, S> {
        ProjectionBatches {
            reader: self,
            stopped: false,
        }
    }

    pub fn try_next_batch(&mut self) -> Result<Option<EventBatch>, Error> {
        self.try_next_from(None)
    }

    // When given entry numbers, next and end are positions in that list.
    // Each retry takes a shorter prefix of the very same selection.
    pub(super) fn try_next_from(
        &mut self,
        selected: Option<&[u64]>,
    ) -> Result<Option<EventBatch>, Error> {
        if self.failed || self.next == self.end {
            return Ok(None);
        }
        let start = self.next;
        let prefix = |count: usize| selected.map(|ids| &ids[start as usize..][..count]);
        let (count, result) = fit_batch(self.next..self.end, self.cap, |count| {
            match self.decode(count, prefix(count)) {
                Err(error) if error.kind == ErrorKind::ResourceLimit && self.cache.release() => {
                    self.decode(count, prefix(count))
                }
                result => result,
            }
        });
        match result.and_then(|batch| {
            self.plan
                .file
                .check_cancelled("publishing projected batch", self.plan.metadata.key_offset)?;
            Ok(batch)
        }) {
            Ok(batch) => {
                self.next += count as u64;
                Ok(Some(batch))
            }
            Err(mut error) => {
                self.failed = error.kind != ErrorKind::ResourceLimit;
                if self.failed {
                    self.cache.release();
                }
                self.context(&mut error, None, self.source_range(count, prefix(count)));
                Err(error)
            }
        }
    }

    /// Optional charged basket bytes and cache descriptors retained by this reader.
    pub fn cached_bytes(&self) -> usize {
        self.cache.retained_bytes()
    }

    fn source_range(&self, count: usize, selected: Option<&[u64]>) -> Range<u64> {
        match selected {
            Some(ids) => ids[0]..ids[count - 1] + 1,
            None => self.next..self.next + count as u64,
        }
    }

    fn context(&self, error: &mut Error, field: Option<usize>, range: Range<u64>) {
        if error.read_context.is_none() {
            error.read_context = Some(crate::ReadContext {
                dataset_key_offset: self.plan.metadata.key_offset,
                field_index: field,
                entries: Some(range),
                accounting: self.plan.file.accounting(),
            });
        }
    }

    fn decode(&mut self, count: usize, selected: Option<&[u64]>) -> Result<EventBatch, Error> {
        self.plan
            .file
            .check_cancelled("decoding projected batch", self.plan.metadata.key_offset)?;
        let budget = self.plan.file.memory_budget();
        let charge = EventBatch::reserve_control(&budget)?;
        let range = self.source_range(count, selected);
        let entries = if let Some(ids) = selected {
            let mut retained =
                BudgetArray::filled(&budget, count, 0, self.plan.metadata.key_offset)?;
            retained.as_mut_slice().copy_from_slice(ids);
            Some(retained)
        } else {
            None
        };
        let mut columns = BudgetArray::empty_slots(&budget, self.plan.fields.as_slice().len())?;
        for (slot, plan) in columns
            .as_mut_slice()
            .iter_mut()
            .zip(self.plan.fields.as_slice().iter().flatten())
        {
            let result = plan
                .reader(range.clone(), count, usize::MAX)
                .and_then(|reader| {
                    reader.decode_using(
                        count,
                        &mut ReadWindow {
                            cache: &mut self.cache,
                            selected,
                        },
                    )
                });
            *slot = Some(result.map_err(|mut error| {
                self.context(&mut error, Some(plan.source_field().index), range.clone());
                error
            })?);
        }
        Ok(EventBatch::projection(
            self.plan.schema.field_at(0).expect("nonempty projection"),
            range.start,
            count,
            columns,
            entries,
            charge,
        ))
    }
}

/// Fallible iterator over a multi-field projection.
pub struct ProjectionBatches<'r, 'a, S> {
    reader: &'r mut ProjectionReader<'a, S>,
    stopped: bool,
}
impl<S: ByteSource> Iterator for ProjectionBatches<'_, '_, S> {
    type Item = Result<EventBatch, Error>;
    fn next(&mut self) -> Option<Self::Item> {
        if self.stopped {
            return None;
        }
        match self.reader.try_next_batch() {
            Ok(Some(batch)) => Some(Ok(batch)),
            Ok(None) => {
                self.stopped = true;
                None
            }
            Err(error) => {
                self.stopped = true;
                Some(Err(error))
            }
        }
    }
}
impl<S: ByteSource> std::iter::FusedIterator for ProjectionBatches<'_, '_, S> {}
