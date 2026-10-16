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
        let offset = indexed_u64(&self.metadata, branch.basket_seeks, 0);
        let size = indexed_u32(&self.metadata, branch.basket_bytes, 0) as usize;
        let mut raw =
            self.file
                .memory_budget()
                .allocate_at(size, "collection preparation basket", offset)?;
        self.file
            .source()
            .read_exact_at(offset, raw.as_mut_slice())
            .map_err(|error| Error::io("collection header fetch", offset, size as u64, error))?;
        let view = BasketView::parse(
            raw.as_slice(),
            offset,
            self.file.source_begin(),
            indexed_u64(&self.metadata, branch.basket_entries, 1),
            &self.metadata.bytes.as_slice()[branch.name_start..branch.name_start + branch.name_len],
            self.name(),
            true,
        )?;
        let range = view.entry(0);
        let mut wire = Wire::new(&raw.as_slice()[range.clone()], offset + range.start as u64);
        let len = wire.u8()? as usize;
        if wire.take(len)? != class || wire.u8()? != 0 {
            return Err(wire.unsupported("collection runtime class prefix"));
        }
        crate::decoder::clones::selector(class, &wire, &self.file.memory_budget())
    }
}

impl<S: ByteSource> BatchReader<'_, S> {
    pub(super) fn decode_records(
        &self,
        count: usize,
        decoder: &crate::PreparedDecoder,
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
            let offset = indexed_u64(&self.metadata, branch.basket_seeks, i);
            let size = indexed_u32(&self.metadata, branch.basket_bytes, i) as usize;
            let mut raw =
                budget.allocate_at(size, "complete uncompressed object basket", offset)?;
            self.file
                .source()
                .read_exact_at(offset, raw.as_mut_slice())
                .map_err(|cause| {
                    Error::io("TTree object basket fetch", offset, size as u64, cause)
                })?;
            let view = BasketView::parse(
                raw.as_slice(),
                offset,
                self.file.source_begin(),
                end - start,
                self.physical.name(),
                &self.metadata.bytes.as_slice()[self.metadata.tree_name_start
                    ..self.metadata.tree_name_start + self.metadata.tree_name_len],
                true,
            )?;
            for entry in start.max(self.next)..end.min(stop) {
                let range = view.entry((entry - start) as usize);
                let mut wire =
                    Wire::new(&raw.as_slice()[range.clone()], offset + range.start as u64);
                let result = (|| {
                    let len = wire.u8()? as usize;
                    if wire.take(len)? != decoder.source_class().name() || wire.u8()? != 0 {
                        return Err(
                            wire.unsupported("entry runtime class differs from prepared source")
                        );
                    }
                    let mut row = RecordBuilder::for_row(
                        self.field.schema(),
                        &mut storage,
                        (entry - self.next) as usize,
                    );
                    let mut object = row.record(self.field.name())?;
                    decoder.run(&mut wire, &mut object, Some(self.metadata.key_offset))?;
                    wire.finish()?;
                    storage.validate_row((entry - self.next) as usize)
                })();
                result.map_err(|error| {
                    let mut error = crate::decoder::annotate(
                        error,
                        decoder.source_class(),
                        Some(self.metadata.key_offset),
                        "event decode",
                        &budget,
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
