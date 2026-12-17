//! ROOT class dictionaries and prepared decoders and encoders.
//!
//! To inspect a stored object, start with [`RootFile::record`](crate::RootFile::record).
//! Use [`DecoderRegistry::standard`] or [`EncoderRegistry::standard`] for
//! built-in classes. Register custom factories before preparing a read or
//! write. Use [`mapping`](crate::mapping) for a Rust view of a known layout.

pub use crate::decoder::{
    DecodeContext, DecodeRequest, DecodeTransport, DecoderFactory, DecoderFraming,
    DecoderInterpretation, DecoderPlan, DecoderRegistry, DenseSequenceBuilder, MemberwiseBlock,
    MemberwiseDecodeContext, MemberwiseDecodeRequest, MemberwiseDecoderFactory,
    MemberwiseDecoderPlan, MetadataPolicy, ObjectContext, ObjectPlan, PreparedDecoder,
    PreparedMemberwiseDecoder, RegistrationPolicy, SequenceDecoder, SourceBasis, SourceCatalog,
    SourceClass, SourceCounter, SourceIdentity, SourceMember,
};
pub use crate::encoder::{
    ClassDeclaration, EncodeContext, EncodeErrorContext, EncodeRequest, EncodeTarget,
    EncodeTransport, EncoderCapabilities, EncoderFactory, EncoderFraming, EncoderPlan,
    EncoderRegistry, MemberDeclaration, ObjectMemberVersion, PreparedEncoder, TargetClass,
    TargetMember,
};
pub use crate::strings::StringEncoding;
