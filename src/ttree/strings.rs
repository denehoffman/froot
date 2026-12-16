use super::*;
use crate::value::{RecordBuilder, RecordStorage};

pub(super) fn decode<S: ByteSource>(
    reader: &BatchReader<'_, S>,
    capacity: usize,
    rows: usize,
    cache: &mut BasketCache,
) -> Result<EventBatch, Error> {
    let metadata = &reader.metadata;
    let branch = metadata.branches.as_slice()[reader.physical.index];
    let budget = reader.file.memory_budget();
    let charge = EventBatch::reserve_control(&budget)?;
    let mut storage = RecordStorage::new(&budget, reader.field.schema(), rows)?;
    reader.visit_entries(
        branch,
        BasketEntries::PossiblyEmpty,
        rows,
        cache,
        None,
        |basket, entry, range| {
            let mut wire = basket.wire(range);
            let result = (|| {
                let value = if wire.remaining() == 0 {
                    &[]
                } else {
                    crate::strings::read_value(&mut wire)?
                };
                if value.len() >= capacity || value.contains(&0) {
                    return Err(wire.bad("character leaf extent or embedded terminator"));
                }
                wire.finish()?;
                RecordBuilder::for_row(
                    reader.field.schema(),
                    &mut storage,
                    (entry - reader.next) as usize,
                )
                .set_bytes(reader.field.name(), value)
            })();
            result.map_err(|error| {
                let mut error = basket.attribute(error);
                error.read_context = Some(crate::ReadContext {
                    dataset_key_offset: metadata.key_offset,
                    field_index: Some(reader.physical.index),
                    entries: Some(entry..entry + 1),
                    accounting: budget.snapshot(),
                });
                error
            })
        },
    )?;
    crate::value::validate(&mut storage)?;
    Ok(EventBatch::structural(
        reader.field.clone(),
        reader.physical.clone(),
        None,
        reader.next,
        rows,
        storage,
        charge,
    ))
}
