use crate::{
    CancellationToken, Error, ErrorKind, MemoryBudget, cancellation, resources::BudgetArray,
};
use std::thread::{self, ScopedJoinHandle};

/// Limits optional TTree work to one in-flight unit per worker and a separate
/// byte limit. Every unit is also admitted against the file owner's budget.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParallelOptions {
    pub(crate) workers: usize,
    pub(crate) bytes: usize,
}

impl ParallelOptions {
    pub fn new(workers: usize, in_flight_bytes: usize) -> Result<Self, Error> {
        if workers == 0 || in_flight_bytes == 0 {
            return Err(Error::codec(
                ErrorKind::InvalidRequest,
                "parallel worker and byte limits must be nonzero",
            ));
        }
        Ok(Self {
            workers,
            bytes: in_flight_bytes,
        })
    }

    pub(crate) fn available(self, budget: &MemoryBudget) -> usize {
        let accounting = budget.snapshot();
        let available = accounting
            .limit_bytes
            .saturating_sub(accounting.retained_bytes);
        self.bytes
            .min(usize::try_from(available).unwrap_or(usize::MAX))
    }
}

type Worker<'scope> = ScopedJoinHandle<'scope, Result<(), Error>>;
pub(crate) const HANDLE_BYTES: usize = size_of::<Option<Worker<'static>>>();

/// The caller reserves every job's input, output, and context before launching
/// the wave. Only actual Send work crosses into the worker threads.
pub(crate) fn run<F>(
    budget: &MemoryBudget,
    jobs: impl ExactSizeIterator<Item = F>,
    token: Option<&CancellationToken>,
    offset: u64,
) -> Result<(), Error>
where
    F: FnOnce() -> Result<(), Error> + Send,
{
    thread::scope(|scope| {
        let mut workers = BudgetArray::empty_slots(budget, jobs.len())?;
        let mut launch_error = None;
        for (slot, job) in workers.as_mut_slice().iter_mut().zip(jobs) {
            if let Err(error) = cancellation::check(token, "launching TTree worker", offset) {
                launch_error = Some(error);
                break;
            }
            match thread::Builder::new().spawn_scoped(scope, job) {
                Ok(worker) => *slot = Some(worker),
                Err(cause) => {
                    launch_error = Some(Error::io("launching TTree worker", offset, 0, cause));
                    break;
                }
            }
        }
        let mut first_error = None;
        for worker in workers.as_mut_slice().iter_mut().filter_map(Option::take) {
            let result = worker.join().unwrap_or_else(|_| {
                Err(Error::new(
                    ErrorKind::Configuration,
                    "TTree worker panicked",
                    offset,
                    0,
                ))
            });
            if let Err(error) = result {
                first_error.get_or_insert(error);
            }
        }
        match first_error.or(launch_error) {
            Some(error) => Err(error),
            None => Ok(()),
        }
    })
}
