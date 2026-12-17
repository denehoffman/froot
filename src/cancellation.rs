use crate::{Error, ErrorKind};
use std::{
    fmt, io,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

/// A shared, one-way cancellation request for synchronous froot operations.
/// Clones may be cancelled from another thread.
#[derive(Debug, Clone, Default)]
pub struct CancellationToken(Arc<AtomicBool>);

impl CancellationToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

pub(crate) fn check(
    token: Option<&CancellationToken>,
    context: &'static str,
    offset: u64,
) -> Result<(), Error> {
    if token.is_some_and(CancellationToken::is_cancelled) {
        return Err(Error::new(ErrorKind::Cancelled, context, offset, 0));
    }
    Ok(())
}

#[derive(Debug)]
pub(crate) struct CancelledIo;

impl fmt::Display for CancelledIo {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("cancellation requested")
    }
}

impl std::error::Error for CancelledIo {}

pub(crate) fn check_io(token: Option<&CancellationToken>) -> io::Result<()> {
    if token.is_some_and(CancellationToken::is_cancelled) {
        // Interrupted would be retried by standard exact I/O helpers.
        return Err(io::Error::other(CancelledIo));
    }
    Ok(())
}
