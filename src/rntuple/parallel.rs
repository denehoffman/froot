use super::pages::{Page, PageBuffer};
use crate::{
    BudgetBuffer, Error, ErrorKind, ParallelOptions, RootFile, cancellation, container,
    io::ByteSource, parallel, resources::BudgetArray,
};

type Fetch<S> = fn(&RootFile<S>, &[Page], ParallelOptions) -> Result<Option<Wave>, Error>;

pub(super) struct PageFetch<S> {
    options: ParallelOptions,
    fetch: Fetch<S>,
}

impl<S: ByteSource + Send + Sync> PageFetch<S> {
    pub(super) fn new(options: ParallelOptions) -> Self {
        Self {
            options,
            fetch: fetch::<S>,
        }
    }
}

/// A sequence of validated, intersecting pages, consumed in element order.
pub(super) struct OrderedPages<'a, S> {
    file: &'a RootFile<S>,
    fetch: Option<&'a PageFetch<S>>,
    packed: PageBuffer,
    queued: Option<Wave>,
}

impl<'a, S: ByteSource> OrderedPages<'a, S> {
    pub(super) fn new(file: &'a RootFile<S>, fetch: Option<&'a PageFetch<S>>) -> Self {
        Self {
            file,
            fetch,
            packed: PageBuffer::default(),
            queued: None,
        }
    }

    pub(super) fn exchange_buffer(&mut self, buffer: &mut PageBuffer) {
        std::mem::swap(&mut self.packed, buffer);
    }

    pub(super) fn read(&mut self, pages: &[Page]) -> Result<&[u8], Error> {
        let page = pages[0];
        self.packed.read_with(page, || {
            if self.queued.is_none()
                && let Some(fetch) = self.fetch
            {
                self.queued = (fetch.fetch)(self.file, pages, fetch.options)?;
            }
            let Some(stored) = self.queued.as_mut().map(Wave::take) else {
                return page.read(self.file);
            };
            if self.queued.as_ref().is_some_and(Wave::is_empty) {
                self.queued = None;
            }
            let stored = stored?;
            let decoded = page.decoded_size()?;
            let expanded = match page.expand(self.file, &stored, decoded) {
                Err(error) if error.kind == ErrorKind::ResourceLimit && self.queued.is_some() => {
                    // The actual block codec is known only after reading. Give
                    // its required workspace priority over queued page bytes.
                    self.queued = None;
                    self.fetch = None;
                    page.expand(self.file, &stored, decoded)
                }
                result => result,
            }?;
            Ok(expanded.unwrap_or(stored))
        })
    }
}

struct Job {
    stored: BudgetBuffer,
    result: Option<Result<(), Error>>,
}

struct Wave {
    jobs: BudgetArray<Option<Job>>,
    next: usize,
}

impl Wave {
    fn take(&mut self) -> Result<BudgetBuffer, Error> {
        let job = self.jobs.as_mut_slice()[self.next]
            .take()
            .expect("admitted RNTuple page");
        self.next += 1;
        job.result.expect("completed RNTuple page fetch")?;
        Ok(job.stored)
    }

    fn is_empty(&self) -> bool {
        self.next == self.jobs.as_slice().len()
    }
}

fn fetch<S: ByteSource + Send + Sync>(
    file: &RootFile<S>,
    pages: &[Page],
    options: ParallelOptions,
) -> Result<Option<Wave>, Error> {
    let budget = file.memory_budget();
    let available = options.available(&budget);
    let overhead = size_of::<Option<Job>>() + parallel::HANDLE_BYTES;
    let mut used = 0usize;
    let mut count = 0;
    for &page in pages.iter().take(options.workers) {
        let Some((_, bytes)) = page.stored_extent() else {
            break;
        };
        used = used.saturating_add(bytes.saturating_add(overhead));
        if used > available
            || page.decoded_size().is_err()
            || pages[..count]
                .iter()
                .any(|saved| saved.shares_storage(page))
        {
            break;
        }
        count += 1;
    }
    if count < 2 {
        return Ok(None);
    }
    let pages = &pages[..count];
    let mut queue = BudgetArray::empty_slots(&budget, count)?;
    for (slot, &page) in queue.as_mut_slice().iter_mut().zip(pages) {
        let (offset, size) = page.stored_extent().expect("stored RNTuple page");
        *slot = Some(Job {
            stored: budget.allocate_at(size, "parallel RNTuple page", offset)?,
            result: None,
        });
    }
    let source = file.checked_source();
    let token = file.cancellation();
    let jobs = queue
        .as_mut_slice()
        .iter_mut()
        .zip(pages)
        .map(|(slot, &page)| {
            let job = slot.as_mut().expect("admitted RNTuple page");
            let buffer = job.stored.as_mut_slice();
            let result = &mut job.result;
            move || {
                *result = Some(page.read_stored(buffer, |offset, bytes, context| {
                    container::read(source, offset, bytes, context)
                }));
                Ok(())
            }
        });
    let offset = pages[0].stored_extent().unwrap().0;
    parallel::run(&budget, jobs, token, offset)?;
    cancellation::check(token, "completing RNTuple page fetches", offset)?;
    Ok(Some(Wave {
        jobs: queue,
        next: 0,
    }))
}
