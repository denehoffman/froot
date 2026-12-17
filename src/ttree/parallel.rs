use super::*;
use crate::{ParallelOptions, cancellation, parallel};

type Fetch<S> = fn(
    &RootFile<S>,
    &Metadata,
    Branch,
    usize,
    u64,
    ParallelOptions,
) -> Result<Option<Fetches>, Error>;

pub(super) struct FetchPlan<S> {
    options: ParallelOptions,
    fetch: Fetch<S>,
}

impl<'a, S: ByteSource + Send + Sync> PreparedRead<'a, S> {
    /// Read an ordinary primitive branch with bounded parallel basket fetches.
    /// The reader validates and publishes batches on the calling thread.
    ///
    /// A shared source must qualify for the worker threads independently.
    /// ```compile_fail
    /// use froot::{ParallelOptions, PreparedRead, io::MemorySource};
    /// use std::rc::Rc;
    ///
    /// fn read(plan: &PreparedRead<'_, MemorySource<Rc<[u8]>>>) {
    ///     let options = ParallelOptions::new(2, 1024).unwrap();
    ///     let _reader = plan.parallel_reader(0..4, 4, 16, options);
    /// }
    /// ```
    pub fn parallel_reader(
        &self,
        range: Range<u64>,
        event_cap: usize,
        byte_target: usize,
        options: ParallelOptions,
    ) -> Result<BatchReader<'a, S>, Error> {
        let branch = self.metadata.branches.as_slice()[self.physical.index];
        if self.decoder.is_some()
            || self.split_clones.is_some()
            || branch.element.is_some()
            || branch.fixed.is_some()
            || branch.counted.is_some()
            || branch.cstring.is_some()
            || !matches!(self.field.shape(), Some(Shape::Primitive(_)))
        {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "parallel fetch requires an ordinary primitive branch",
                self.metadata.key_offset,
                0,
            ));
        }
        let mut reader = self.reader(range, event_cap, byte_target)?;
        reader.fetch = Some(FetchPlan {
            options,
            fetch: fetch::<S>,
        });
        Ok(reader)
    }
}

pub(super) struct Fetches {
    first: usize,
    jobs: BudgetArray<Option<BasketFetch>>,
}

struct BasketFetch {
    data: BudgetBuffer,
    result: Option<Result<(), Error>>,
}

impl<S: ByteSource> FetchPlan<S> {
    pub(super) fn load(
        &self,
        queue: &mut Option<Fetches>,
        file: &RootFile<S>,
        metadata: &Metadata,
        branch: Branch,
        basket: usize,
        stop: u64,
    ) -> Result<Option<BudgetBuffer>, Error> {
        if let Some(result) = queue.as_mut().and_then(|wave| wave.take(basket)) {
            return result.map(Some);
        }
        *queue = None;
        *queue = (self.fetch)(file, metadata, branch, basket, stop, self.options)?;
        queue
            .as_mut()
            .and_then(|wave| wave.take(basket))
            .transpose()
    }
}

impl Fetches {
    fn take(&mut self, basket: usize) -> Option<Result<BudgetBuffer, Error>> {
        let job = self
            .jobs
            .as_mut_slice()
            .get_mut(basket.checked_sub(self.first)?)?
            .take()?;
        Some(
            job.result
                .expect("completed basket fetch")
                .map(|()| job.data),
        )
    }
}

fn fetch<S: ByteSource + Send + Sync>(
    file: &RootFile<S>,
    metadata: &Metadata,
    branch: Branch,
    first: usize,
    stop: u64,
    options: ParallelOptions,
) -> Result<Option<Fetches>, Error> {
    let budget = file.memory_budget();
    let available = options.available(&budget);
    let per_slot = size_of::<Option<BasketFetch>>() + parallel::HANDLE_BYTES;
    let mut used = 0usize;
    let candidates = first..branch.baskets.min(first.saturating_add(options.workers));
    let count = candidates
        .take_while(|&index| {
            if indexed_u64(metadata, branch.basket_entries, index) >= stop {
                return false;
            }
            let bytes = indexed_u32(metadata, branch.basket_bytes, index) as usize;
            used = used.saturating_add(bytes.saturating_add(per_slot));
            used <= available
        })
        .count();
    if count < 2 {
        return Ok(None);
    }

    let mut pending = BudgetArray::empty_slots(&budget, count)?;
    let extents = (first..first + count).map(|index| {
        (
            indexed_u64(metadata, branch.basket_seeks, index),
            indexed_u32(metadata, branch.basket_bytes, index) as usize,
        )
    });
    for (slot, (offset, bytes)) in pending.as_mut_slice().iter_mut().zip(extents.clone()) {
        *slot = Some(BasketFetch {
            data: budget.allocate_at(bytes, "parallel TTree basket", offset)?,
            result: None,
        });
    }
    let source = file.source();
    let token = file.cancellation();
    let jobs = pending
        .as_mut_slice()
        .iter_mut()
        .zip(extents)
        .map(|(slot, (offset, bytes))| {
            let slot = slot.as_mut().expect("admitted basket");
            let dst = slot.data.as_mut_slice();
            let result = &mut slot.result;
            move || {
                *result = Some((|| {
                    cancellation::check(token, "fetching TTree basket", offset)?;
                    source.read_exact_at(offset, dst).map_err(|cause| {
                        Error::io("TTree basket fetch", offset, bytes as u64, cause)
                    })?;
                    cancellation::check(token, "completing TTree basket fetch", offset)
                })());
                Ok(())
            }
        });
    parallel::run(&budget, jobs, token, metadata.key_offset)?;
    Ok(Some(Fetches {
        first,
        jobs: pending,
    }))
}
