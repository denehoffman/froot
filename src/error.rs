use std::{fmt, io, sync::Arc};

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
    Cancelled,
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
    details: Option<Box<ErrorDetails>>,
}

#[derive(Debug, Clone, Default)]
struct ErrorDetails {
    cause: Option<Arc<io::Error>>,
    object: Option<crate::ObjectContext>,
    encode: Option<crate::EncodeErrorContext>,
    element_index: Option<usize>,
    field_name: Option<Box<[u8]>>,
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
            details: None,
        }
    }
    pub(crate) fn io(
        context: &'static str,
        offset: u64,
        requested_bytes: u64,
        cause: io::Error,
    ) -> Self {
        let kind = if cause
            .get_ref()
            .is_some_and(|cause| cause.is::<crate::cancellation::CancelledIo>())
        {
            ErrorKind::Cancelled
        } else {
            ErrorKind::Io
        };
        Self {
            kind,
            context,
            offset,
            requested_bytes,
            read_context: None,
            details: Some(Box::new(ErrorDetails {
                cause: Some(Arc::new(cause)),
                object: None,
                encode: None,
                element_index: None,
                field_name: None,
            })),
        }
    }
    pub fn object_context(&self) -> Option<&crate::ObjectContext> {
        self.details.as_ref().and_then(|d| d.object.as_ref())
    }
    /// Zero-based position within a decoded sequence, distinct from the event
    /// entry or the collection's stored lower bound.
    pub fn element_index(&self) -> Option<usize> {
        self.details
            .as_ref()
            .and_then(|details| details.element_index)
    }
    pub(crate) fn set_element_index(&mut self, index: usize) {
        self.details
            .get_or_insert_with(Default::default)
            .element_index
            .get_or_insert(index);
    }
    pub fn encode_context(&self) -> Option<&crate::EncodeErrorContext> {
        self.details
            .as_ref()
            .and_then(|details| details.encode.as_ref())
    }
    /// Literal field or branch name when the error identifies one.
    pub fn field_name(&self) -> Option<&[u8]> {
        self.details.as_ref()?.field_name.as_deref()
    }
    pub(crate) fn with_field_name(mut self, name: &[u8]) -> Self {
        self.details.get_or_insert_with(Default::default).field_name =
            Some(name[..name.len().min(1024)].into());
        self
    }
    pub(crate) fn encode_context_mut(&mut self) -> Option<&mut crate::EncodeErrorContext> {
        self.details
            .as_mut()
            .and_then(|details| details.encode.as_mut())
    }
    pub(crate) fn set_encode_context(&mut self, context: crate::EncodeErrorContext) {
        self.details.get_or_insert_with(Default::default).encode = Some(context);
    }
    pub(crate) fn object_context_mut(&mut self) -> Option<&mut crate::ObjectContext> {
        self.details.as_mut().and_then(|d| d.object.as_mut())
    }
    pub(crate) fn set_object_context(&mut self, context: crate::ObjectContext) {
        self.details.get_or_insert_with(Default::default).object = Some(context);
    }
    pub(crate) fn io_cause(&self) -> Option<&io::Error> {
        self.details.as_ref().and_then(|d| d.cause.as_deref())
    }
    pub(crate) fn set_cause(&mut self, cause: io::Error) {
        self.details.get_or_insert_with(Default::default).cause = Some(Arc::new(cause));
    }
    pub(crate) fn duplicate(&self) -> Self {
        Self {
            kind: self.kind,
            context: self.context,
            offset: self.offset,
            requested_bytes: self.requested_bytes,
            read_context: self.read_context.clone(),
            details: self.details.clone(),
        }
    }

    pub(crate) fn diagnostic_bytes(&self) -> u64 {
        self.details.as_ref().map_or(0, |details| {
            size_of::<ErrorDetails>() as u64
                + details.field_name.as_ref().map_or(0, |name| name.len()) as u64
                + u64::from(details.cause.is_some())
                    * (size_of::<io::Error>() + 2 * size_of::<usize>()) as u64
        })
    }

    /// A custom codec or mapping error; the framework adds available operation
    /// context during preparation and decoding.
    pub fn codec(kind: ErrorKind, context: &'static str) -> Self {
        Self::new(kind, context, 0, 0)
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
        if let Some(context) = self.object_context() {
            write!(
                f,
                " [object {:?}, class {}, prepared version {:?}, observed {:?}, checksum {:?}, stage {}]",
                context.key_offset,
                String::from_utf8_lossy(context.source.name()),
                context.source.version,
                context.observed_version,
                context.source.checksum,
                context.stage
            )?;
        }
        if let Some(cause) = self.io_cause() {
            write!(f, ": {cause}")?;
        }
        if let Some(index) = self.element_index() {
            write!(f, " [sequence element {index}]")?;
        }
        if let Some(name) = self.field_name() {
            write!(f, " [field {:?}]", String::from_utf8_lossy(name))?;
        }
        if let Some(context) = self.encode_context() {
            write!(
                f,
                " [target {} version {}, stage {}, entries {:?}, accounted {}/{} bytes]",
                String::from_utf8_lossy(context.target.name()),
                context.target.version(),
                context.stage,
                context.entries,
                context.accounting.retained_bytes,
                context.accounting.limit_bytes
            )?;
        }
        Ok(())
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.io_cause().map(|cause| cause as _)
    }
}
