use super::*;
use crate::value::{RecordBuilder, RecordStorage};

impl<S: ByteSource> TTree<'_, S> {
    pub(super) fn collection_selector(
        &self,
        branch: Branch,
        class: &[u8],
    ) -> Result<Option<crate::decoder::clones::Selector>, Error> {
        if class != b"TClonesArray" || branch.baskets == 0 {
            return Ok(None);
        }
        let basket =
            BasketView::load(self.file, &self.metadata, branch, 0, BasketEntries::Offsets)?;
        let range = basket.view.entry(basket.raw.as_slice(), 0);
        (|| {
            let mut wire = basket.wire(range);
            let len = wire.u8()? as usize;
            if wire.take(len)? != class || wire.u8()? != 0 {
                return Err(wire.unsupported("collection runtime class prefix"));
            }
            crate::decoder::clones::selector(class, &wire, &self.file.memory_budget())
        })()
        .map_err(|error| basket.attribute(error))
    }
}

impl<S: ByteSource> BatchReader<'_, S> {
    pub(super) fn decode_records(
        &self,
        count: usize,
        decoder: &crate::PreparedDecoder,
        cache: &mut BasketCache,
    ) -> Result<EventBatch, Error> {
        let budget = self.file.memory_budget();
        let charge = EventBatch::reserve_control(&budget)?;
        let mut storage = RecordStorage::new(&budget, self.field.schema(), count)?;
        let branch = self.metadata.branches.as_slice()[self.physical.index];
        let stop = self.next + count as u64;
        let mut filled = 0;
        for i in 0..branch.baskets {
            let start = indexed_u64(&self.metadata, branch.basket_entries, i);
            let end = indexed_u64(&self.metadata, branch.basket_entries, i + 1);
            if end <= self.next || start >= stop {
                continue;
            }
            let basket =
                cache.load(self.file, &self.metadata, branch, i, BasketEntries::Offsets)?;
            for entry in start.max(self.next)..end.min(stop) {
                self.file
                    .check_cancelled("decoding event record", basket.offset)?;
                let range = basket
                    .view
                    .entry(basket.raw.as_slice(), (entry - start) as usize);
                let mut wire = basket.wire(range);
                let result = (|| {
                    let row_index = (entry - self.next) as usize;
                    let mut decode = |wire: &mut Wire<'_>| {
                        if self.field.sequence_primitive().is_some()
                            || self.field.shape() == Some(Shape::Bytes)
                        {
                            // Both scopes contain one identical sequence column. The codec
                            // uses its prepared name while the batch uses the branch name.
                            let mut row =
                                RecordBuilder::for_row(decoder.schema(), &mut storage, row_index);
                            decoder.run(wire, &mut row, Some(self.metadata.key_offset))
                        } else {
                            let mut row = RecordBuilder::for_row(
                                self.field.schema(),
                                &mut storage,
                                row_index,
                            );
                            decoder.run(
                                wire,
                                &mut row.record(self.field.name())?,
                                Some(self.metadata.key_offset),
                            )
                        }
                    };
                    if branch.element.and_then(|element| element.vector).is_some() {
                        let mut body = wire.frame(crate::vector::STREAMER_FRAME)?;
                        decode(&mut body)?;
                        body.finish()?;
                    } else if branch.element.and_then(|element| element.text).is_some() {
                        decode(&mut wire)?;
                    } else {
                        let len = wire.u8()? as usize;
                        if wire.take(len)? != decoder.source_class().name() || wire.u8()? != 0 {
                            return Err(wire
                                .unsupported("entry runtime class differs from prepared source"));
                        }
                        decode(&mut wire)?;
                    }
                    wire.finish()?;
                    storage.validate_row(row_index)
                })();
                result.map_err(|error| {
                    let mut error = decoder.annotate(
                        basket.attribute(error),
                        Some(self.metadata.key_offset),
                        "event decode",
                    );
                    error.read_context = Some(crate::ReadContext {
                        dataset_key_offset: self.metadata.key_offset,
                        field_index: Some(self.physical.index),
                        entries: Some(entry..entry + 1),
                        accounting: self.file.accounting(),
                    });
                    error
                })?;
                filled += 1;
            }
            cache.keep(branch, i, BasketEntries::Offsets, basket);
        }
        if filled != count {
            return Err(Error::new(
                ErrorKind::Malformed,
                "incomplete record batch coverage",
                self.metadata.key_offset,
                count as u64,
            ));
        }
        crate::value::validate(&mut storage)?;
        Ok(EventBatch::records(
            self.field.clone(),
            self.physical.clone(),
            decoder.source_class().clone(),
            self.next,
            count,
            storage,
            charge,
        ))
    }
}
