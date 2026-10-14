use std::{fmt, io};

/// Known dataset/field/entry coordinates and the owner's observed accounting
/// at a failed read attempt. Unknown coordinates remain absent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadContext {
    pub dataset_key_offset: u64,
    pub field_index: Option<usize>,
    pub entries: Option<std::ops::Range<u64>>,
    pub accounting: crate::Accounting,
}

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

/// Context for a failed I/O range or ROOT structure. The operation identifies
/// whether byte offsets refer to source or destination. Failed reads are never
/// interpreted. The underlying I/O cause is preserved through `source()`.
#[derive(Debug)]
pub struct Error {
    pub kind: ErrorKind,
    pub context: &'static str,
    pub offset: u64,
    pub requested_bytes: u64,
    pub read_context: Option<ReadContext>,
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
            read_context: None,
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
            read_context: None,
            cause: Some(cause),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{:?}: {} at byte offset {} ({} bytes)",
            self.kind, self.context, self.offset, self.requested_bytes
        )?;
        if let Some(context) = &self.read_context {
            write!(
                f,
                " [dataset key {}, field {:?}, entries {:?}, accounted {}/{} bytes]",
                context.dataset_key_offset,
                context.field_index,
                context.entries,
                context.accounting.retained_bytes,
                context.accounting.limit_bytes
            )?;
        }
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
