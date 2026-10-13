use std::{fmt, io};

/// Distinguishes source failures, malformed bytes, unavailable interpretation,
/// and finite owner-budget refusal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    Io,
    Malformed,
    Unsupported,
    ResourceLimit,
    Allocation,
    InvalidRequest,
    InvalidHandle,
    Configuration,
}

/// Context for a failed source range or ROOT structure. Failed reads are never
/// interpreted. The underlying I/O cause is preserved through `source()`.
#[derive(Debug)]
pub struct Error {
    pub kind: ErrorKind,
    pub context: &'static str,
    pub offset: u64,
    pub requested_bytes: u64,
    pub(crate) cause: Option<io::Error>,
}

impl Error {
    pub(crate) fn new(
        kind: ErrorKind,
        context: &'static str,
        offset: u64,
        requested_bytes: u64,
    ) -> Self {
        Self {
            kind,
            context,
            offset,
            requested_bytes,
            cause: None,
        }
    }
    pub(crate) fn io(
        context: &'static str,
        offset: u64,
        requested_bytes: u64,
        cause: io::Error,
    ) -> Self {
        Self {
            kind: ErrorKind::Io,
            context,
            offset,
            requested_bytes,
            cause: Some(cause),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{:?}: {} at source offset {} ({} bytes)",
            self.kind, self.context, self.offset, self.requested_bytes
        )?;
        if let Some(cause) = &self.cause {
            write!(f, ": {cause}")?;
        }
        Ok(())
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.cause.as_ref().map(|cause| cause as _)
    }
}
