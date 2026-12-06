use super::{RNTuple, RNTupleAttributeSet, RNTupleBatchReader, range_columns};
use crate::{Error, ErrorKind, EventBatch, ReadContext, RootFile, io::ByteSource};
use std::ops::Range;

/// Validated half-open entry coordinates in a particular RNTuple in an open file.
pub struct RNTupleEntryRange<'a, S> {
    file: &'a RootFile<S>,
    owner_offset: u64,
    entries: Range<u64>,
}

impl<'a, S: ByteSource> RNTuple<'a, S> {
    /// Bind a half-open range to this dataset. An empty range at EOF is valid.
    pub fn entry_range(&self, entries: Range<u64>) -> Result<RNTupleEntryRange<'a, S>, Error> {
        if entries.start > entries.end || entries.end > self.entries() {
            return Err(Error::new(
                ErrorKind::InvalidRequest,
                "RNTuple query range is outside its owner entries",
                self.key_offset,
                0,
            ));
        }
        Ok(RNTupleEntryRange {
            file: self.file,
            owner_offset: self.key_offset,
            entries,
        })
    }
}

/// How a stored, nonempty attribute range relates to a nonempty query range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RNTupleAttributeRelation {
    /// The stored range contains the entire query. Use a one-entry range for point coverage.
    Contains,
    /// The stored range lies entirely within the query.
    ContainedBy,
    /// The stored range and query share at least one entry.
    Intersects,
}

impl RNTupleAttributeRelation {
    fn selects(self, stored: &Range<u64>, query: &Range<u64>) -> bool {
        !stored.is_empty()
            && match self {
                Self::Contains => stored.start <= query.start && query.end <= stored.end,
                Self::ContainedBy => query.start <= stored.start && stored.end <= query.end,
                Self::Intersects => stored.start < query.end && query.start < stored.end,
            }
    }
}

/// The original row ID and owner range of an attribute that matched a query.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RNTupleAttributeMatch {
    pub entry: u64,
    pub range: Range<u64>,
}

impl<'a, S: ByteSource> RNTupleAttributeSet<'a, S> {
    /// Scan original attribute ranges in stored order with bounded batch targets.
    ///
    /// The query range must belong to the set's owner. Empty query ranges yield
    /// no matches. Read user values with `reader` using the match's original
    /// attribute-row ID.
    pub fn query(
        &self,
        range: &RNTupleEntryRange<'_, S>,
        relation: RNTupleAttributeRelation,
        event_cap: usize,
        byte_target: usize,
    ) -> Result<RNTupleAttributeQuery<'_, 'a, S>, Error> {
        if !std::ptr::eq(range.file, self.data.file) || range.owner_offset != self.owner_offset {
            return Err(Error::new(
                ErrorKind::InvalidHandle,
                "RNTuple query range belongs to another owner",
                self.owner_offset,
                0,
            ));
        }
        let end = if range.entries.is_empty() {
            0
        } else {
            self.entries()
        };
        let mut reader = self
            .data
            .prepare(&self.start)?
            .reader(0..end, event_cap, byte_target)?;
        reader.attribute_read = Some(self.attribute_read(false));
        Ok(RNTupleAttributeQuery {
            set: self,
            reader: Some(reader),
            range: range.entries.clone(),
            relation,
            batch: None,
            row: 0,
        })
    }
}

/// An ordered, bounded scan of a linked attribute set's range columns.
pub struct RNTupleAttributeQuery<'r, 'a, S> {
    set: &'r RNTupleAttributeSet<'a, S>,
    reader: Option<RNTupleBatchReader<'r, 'a, S>>,
    range: Range<u64>,
    relation: RNTupleAttributeRelation,
    batch: Option<EventBatch>,
    row: usize,
}

impl<S: ByteSource> RNTupleAttributeQuery<'_, '_, S> {
    /// Read the next match. A resource-limit error is retryable.
    pub fn try_next_match(&mut self) -> Result<Option<RNTupleAttributeMatch>, Error> {
        let result = self.scan();
        match &result {
            Ok(Some(_)) => (),
            Err(error) if error.kind == ErrorKind::ResourceLimit => (),
            _ => {
                self.batch = None;
                self.reader = None;
            }
        }
        result
    }

    fn scan(&mut self) -> Result<Option<RNTupleAttributeMatch>, Error> {
        let Some(reader) = &mut self.reader else {
            return Ok(None);
        };
        loop {
            if let Some(batch) = &self.batch {
                let (starts, lengths) = range_columns(batch, &self.set.start, &self.set.length)?;
                while self.row < batch.len() {
                    let row = self.row;
                    self.row += 1;
                    let range = starts[row]..starts[row] + lengths[row];
                    if self.relation.selects(&range, &self.range) {
                        let entry = batch.entry_at(row)?;
                        let data = &self.set.data;
                        data.file
                            .check_cancelled("publishing RNTuple attribute match", data.key_offset)
                            .map_err(|mut error| {
                                error.read_context = Some(ReadContext {
                                    dataset_key_offset: data.key_offset,
                                    field_index: Some(self.set.start.index),
                                    entries: Some(entry..entry + 1),
                                    accounting: data.file.accounting(),
                                });
                                error
                            })?;
                        return Ok(Some(RNTupleAttributeMatch { entry, range }));
                    }
                }
            }
            self.batch = None;
            self.row = 0;
            self.batch = reader.try_next_batch()?;
            if self.batch.is_none() {
                return Ok(None);
            }
        }
    }

    /// Iterate over matches until completion or the first error.
    pub fn matches(&mut self) -> impl Iterator<Item = Result<RNTupleAttributeMatch, Error>> + '_ {
        let mut stopped = false;
        std::iter::from_fn(move || {
            if stopped {
                return None;
            }
            let next = self.try_next_match();
            stopped = !matches!(next, Ok(Some(_)));
            next.transpose()
        })
    }
}
