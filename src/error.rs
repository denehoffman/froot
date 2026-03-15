use std::io;
use std::path::PathBuf;

use thiserror::Error as ThisError;

use crate::rootio::streamer::has_known_custom_streamer;

/// Convenient result alias for the crate's public error type.
pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Structured context attached to user-visible errors when it is available.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ErrorContext {
    /// Local file path when the error originated from a path-backed source.
    pub file_path: Option<PathBuf>,
    /// Logical object path within the file.
    pub object_path: Option<String>,
    /// Canonical tree branch path.
    pub branch_path: Option<String>,
    /// ROOT class name, when relevant.
    pub class_name: Option<String>,
    /// ROOT class version, when relevant.
    pub class_version: Option<i16>,
    /// Byte offset associated with the failure, when known.
    pub offset: Option<u64>,
    /// Basket index associated with the failure, when known.
    pub basket: Option<usize>,
    /// Entry index associated with the failure, when known.
    pub entry: Option<u64>,
}

impl ErrorContext {
    /// Returns a new context tagged with a local file path.
    #[must_use]
    pub fn with_file_path(mut self, path: impl Into<PathBuf>) -> Self {
        self.file_path = Some(path.into());
        self
    }

    #[must_use]
    pub(crate) fn with_object_path(mut self, path: impl Into<String>) -> Self {
        self.object_path = Some(path.into());
        self
    }

    #[must_use]
    pub(crate) fn with_branch_path(mut self, path: impl Into<String>) -> Self {
        self.branch_path = Some(path.into());
        self
    }

    #[must_use]
    pub(crate) fn with_class_name(mut self, class_name: impl Into<String>) -> Self {
        self.class_name = Some(class_name.into());
        self
    }

    #[must_use]
    pub(crate) fn with_class_version(mut self, class_version: i16) -> Self {
        self.class_version = Some(class_version);
        self
    }

    /// Returns a new context tagged with a byte offset.
    #[must_use]
    pub fn with_offset(mut self, offset: u64) -> Self {
        self.offset = Some(offset);
        self
    }

    pub(crate) fn merge_from(&mut self, other: Self) {
        if self.file_path.is_none() {
            self.file_path = other.file_path;
        }
        if self.object_path.is_none() {
            self.object_path = other.object_path;
        }
        if self.branch_path.is_none() {
            self.branch_path = other.branch_path;
        }
        if self.class_name.is_none() {
            self.class_name = other.class_name;
        }
        if self.class_version.is_none() {
            self.class_version = other.class_version;
        }
        if self.offset.is_none() {
            self.offset = other.offset;
        }
        if self.basket.is_none() {
            self.basket = other.basket;
        }
        if self.entry.is_none() {
            self.entry = other.entry;
        }
    }
}

/// Public error type for the crate.
#[derive(Debug, ThisError)]
#[non_exhaustive]
pub enum Error {
    /// Underlying I/O failure while reading or writing bytes.
    #[error("I/O error: {source}")]
    Io {
        /// Original I/O error.
        #[source]
        source: io::Error,
        /// Additional structured context, when available.
        context: Box<ErrorContext>,
    },

    /// Invalid or internally inconsistent ROOT data.
    #[error("invalid ROOT format: {kind}")]
    Format {
        /// Specific format failure.
        kind: FormatErrorKind,
        /// Additional structured context, when available.
        context: Box<ErrorContext>,
    },

    /// Valid ROOT data that uses a feature not supported by `froot`.
    #[error("unsupported feature: {kind}")]
    Unsupported {
        /// Specific unsupported case.
        kind: UnsupportedKind,
        /// Additional structured context, when available.
        context: Box<ErrorContext>,
    },

    /// Requested Rust type does not match the on-disk schema.
    #[error("schema mismatch: expected {expected}, found {found}")]
    SchemaMismatch {
        /// Requested type.
        expected: ExpectedType,
        /// Actual on-disk type.
        found: FoundType,
        /// Additional structured context, when available.
        context: Box<ErrorContext>,
    },

    /// Requested object or branch path does not exist.
    #[error("missing path `{path}`")]
    MissingPath {
        /// Original lookup path.
        path: String,
        /// Additional structured context, when available.
        context: Box<ErrorContext>,
    },

    /// Requested short path matched multiple candidates.
    #[error("ambiguous path `{path}`")]
    AmbiguousPath {
        /// Original lookup path.
        path: String,
        /// Canonical candidate paths.
        candidates: Vec<String>,
        /// Additional structured context, when available.
        context: Box<ErrorContext>,
    },
}

impl Error {
    pub(crate) fn io(source: io::Error, context: ErrorContext) -> Self {
        Self::Io {
            source,
            context: Box::new(context),
        }
    }

    pub(crate) fn format(kind: FormatErrorKind, context: ErrorContext) -> Self {
        Self::Format {
            kind,
            context: Box::new(context),
        }
    }

    #[must_use]
    pub fn context(&self) -> &ErrorContext {
        match self {
            Self::Io { context, .. }
            | Self::Format { context, .. }
            | Self::Unsupported { context, .. }
            | Self::SchemaMismatch { context, .. }
            | Self::MissingPath { context, .. }
            | Self::AmbiguousPath { context, .. } => context.as_ref(),
        }
    }

    pub(crate) fn with_context(mut self, context: ErrorContext) -> Self {
        self.context_mut().merge_from(context);
        self
    }

    fn context_mut(&mut self) -> &mut ErrorContext {
        match self {
            Self::Io { context, .. }
            | Self::Format { context, .. }
            | Self::Unsupported { context, .. }
            | Self::SchemaMismatch { context, .. }
            | Self::MissingPath { context, .. }
            | Self::AmbiguousPath { context, .. } => context.as_mut(),
        }
    }
}

impl From<io::Error> for Error {
    fn from(source: io::Error) -> Self {
        Self::io(source, ErrorContext::default())
    }
}

pub(crate) fn unsupported_root_class_with_streamers(
    class_name: &str,
    available_versions: Option<Vec<i16>>,
    decoder_versions: Option<Vec<i16>>,
    mut context: ErrorContext,
) -> Error {
    if context.class_name.is_none() {
        context.class_name = Some(class_name.to_owned());
    }

    let kind =
        if let Some(decoder_versions) = decoder_versions.filter(|versions| !versions.is_empty()) {
            UnsupportedKind::RootClassWithCustomDecoder {
                class_name: class_name.to_owned(),
                available_versions: decoder_versions,
            }
        } else if has_known_custom_streamer(class_name) {
            UnsupportedKind::CustomStreamer {
                class_name: class_name.to_owned(),
            }
        } else if let Some(available_versions) =
            available_versions.filter(|versions| !versions.is_empty())
        {
            UnsupportedKind::RootClassWithStreamer {
                class_name: class_name.to_owned(),
                available_versions,
            }
        } else {
            UnsupportedKind::RootClass {
                class_name: class_name.to_owned(),
            }
        };

    Error::Unsupported {
        kind,
        context: Box::new(context),
    }
}

pub(crate) fn unsupported_root_class_version(
    class_name: &str,
    version: i16,
    available_versions: Option<Vec<i16>>,
    decoder_versions: Option<Vec<i16>>,
    mut context: ErrorContext,
) -> Error {
    if context.class_name.is_none() {
        context.class_name = Some(class_name.to_owned());
    }
    if context.class_version.is_none() {
        context.class_version = Some(version);
    }

    let kind =
        if let Some(decoder_versions) = decoder_versions.filter(|versions| !versions.is_empty()) {
            UnsupportedKind::RootClassVersionWithCustomDecoder {
                class_name: class_name.to_owned(),
                version,
                available_versions: decoder_versions,
            }
        } else if let Some(available_versions) =
            available_versions.filter(|versions| !versions.is_empty())
        {
            UnsupportedKind::RootClassVersionWithStreamer {
                class_name: class_name.to_owned(),
                version,
                available_versions,
            }
        } else {
            UnsupportedKind::RootClassVersion {
                class_name: class_name.to_owned(),
                version,
            }
        };

    Error::Unsupported {
        kind,
        context: Box::new(context),
    }
}

/// Detailed description of a format-level failure.
#[derive(Debug, Clone, PartialEq, Eq, ThisError)]
#[non_exhaustive]
pub enum FormatErrorKind {
    /// The file does not begin with the `root` magic bytes.
    #[error("bad magic bytes")]
    BadMagic,
    /// The file ended before the required bytes for a section were available.
    #[error("truncated {section}")]
    Truncated { section: &'static str },
    /// A length-like field has an invalid value.
    #[error("invalid length in `{field}`: {value}")]
    InvalidLength { field: &'static str, value: i64 },
    /// An offset-like field has an invalid value.
    #[error("invalid offset in `{field}`: {value}")]
    InvalidOffset { field: &'static str, value: u64 },
    /// A range or relationship between fields is impossible.
    #[error("impossible range for {what}")]
    ImpossibleRange { what: &'static str },
    /// The file encodes an invalid basket layout.
    #[error("invalid basket layout")]
    InvalidBasketLayout,
    /// Streamer metadata is malformed.
    #[error("invalid streamer information")]
    InvalidStreamerInfo,
    /// Compressed payload bytes are malformed or inconsistent.
    #[error("invalid compressed data")]
    InvalidCompression,
    /// A supported string payload is not valid UTF-8.
    #[error("invalid UTF-8")]
    InvalidUtf8,
}

/// Detailed description of a valid but unsupported ROOT construct.
#[derive(Debug, Clone, PartialEq, Eq, ThisError)]
#[non_exhaustive]
pub enum UnsupportedKind {
    /// Compression codec not yet implemented.
    #[error("compression codec `{codec}`")]
    CompressionCodec { codec: String },
    /// ROOT class not yet implemented.
    #[error("ROOT class `{class_name}`")]
    RootClass { class_name: String },
    /// ROOT class not yet implemented, but the file provides streamer schema.
    #[error("ROOT class `{class_name}` (file provides streamer versions {available_versions:?})")]
    RootClassWithStreamer {
        class_name: String,
        available_versions: Vec<i16>,
    },
    /// ROOT class not yet implemented, but a user decoder is registered for
    /// one or more versions.
    #[error("ROOT class `{class_name}` (registered decoder versions {available_versions:?})")]
    RootClassWithCustomDecoder {
        class_name: String,
        available_versions: Vec<i16>,
    },
    /// Specific version of a ROOT class not yet implemented.
    #[error("ROOT class `{class_name}` version {version}")]
    RootClassVersion { class_name: String, version: i16 },
    /// Specific version of a ROOT class not yet implemented, but the file
    /// provides streamer schema for one or more versions.
    #[error(
        "ROOT class `{class_name}` version {version} (file provides streamer versions {available_versions:?})"
    )]
    RootClassVersionWithStreamer {
        class_name: String,
        version: i16,
        available_versions: Vec<i16>,
    },
    /// Specific version of a ROOT class not yet implemented, but a user
    /// decoder is registered for one or more versions.
    #[error(
        "ROOT class `{class_name}` version {version} (registered decoder versions {available_versions:?})"
    )]
    RootClassVersionWithCustomDecoder {
        class_name: String,
        version: i16,
        available_versions: Vec<i16>,
    },
    /// User-defined or custom-streamed class.
    #[error("custom streamer for `{class_name}`")]
    CustomStreamer { class_name: String },
    /// Split object layout not yet implemented.
    #[error("split object layout")]
    SplitObjectLayout,
    /// Unsupported branch structure.
    #[error("branch shape `{description}`")]
    BranchShape { description: String },
    /// Unsupported ROOT leaf type.
    #[error("leaf type `{root_type}`")]
    LeafType { root_type: String },
    /// Unsupported collection type.
    #[error("collection type `{type_name}`")]
    CollectionType { type_name: String },
    /// A custom object encoder was registered without a matching streamer
    /// schema for the encoded class.
    #[error("custom object encoder for `{class_name}` requires a registered streamer schema")]
    CustomEncoderMissingStreamer { class_name: String },
    /// Custom object encoders were registered for a class, but none match the
    /// currently selected streamer version.
    #[error(
        "custom object encoder for `{class_name}` version {version} is missing (registered encoder versions {available_versions:?})"
    )]
    CustomEncoderVersionMissing {
        class_name: String,
        version: i16,
        available_versions: Vec<i16>,
    },
    /// More than one custom object encoder was registered for the same class
    /// and version.
    #[error("duplicate custom object encoders for `{class_name}` version {version}")]
    DuplicateCustomEncoder { class_name: String, version: i16 },
    /// Deferred or intentionally unsupported feature.
    #[error("feature `{name}`")]
    Feature { name: &'static str },
}

/// Expected Rust-side type in a schema mismatch.
#[derive(Debug, Clone, PartialEq, Eq, ThisError)]
#[non_exhaustive]
pub enum ExpectedType {
    /// Primitive or array-like Rust type spelled as a string.
    #[error("{0}")]
    Rust(&'static str),
    /// Expected ROOT class name.
    #[error("{0}")]
    RootClass(String),
    /// Fallback human-readable description.
    #[error("{0}")]
    Description(String),
}

/// Found on-disk type in a schema mismatch.
#[derive(Debug, Clone, PartialEq, Eq, ThisError)]
#[non_exhaustive]
pub enum FoundType {
    /// Primitive or array-like ROOT/Rust type spelled as a string.
    #[error("{0}")]
    Primitive(String),
    /// Found ROOT class name.
    #[error("{0}")]
    RootClass(String),
    /// Fallback human-readable description.
    #[error("{0}")]
    Description(String),
}
