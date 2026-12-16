//! Named ROOT objects and the payloads shared with tree metadata.
//!
//! Read an object with [`Directory::object`] or write one with
//! [`write_object`](crate::WritableDirectory::write_object). Use the ROOT class
//! name stored in the key, for example [`TH1D`], [`TH2F`], or [`TH3I`].
//!
//! | Bin type | One axis | Two axes | Three axes |
//! | --- | --- | --- | --- |
//! | `i8` | [`TH1C`] | [`TH2C`] | [`TH3C`] |
//! | `i16` | [`TH1S`] | [`TH2S`] | [`TH3S`] |
//! | `i32` | [`TH1I`] | [`TH2I`] | [`TH3I`] |
//! | `i64` | [`TH1L`] | [`TH2L`] | [`TH3L`] |
//! | `f32` | [`TH1F`] | [`TH2F`] | [`TH3F`] |
//! | `f64` | [`TH1D`] | [`TH2D`] | [`TH3D`] |
//!
//! See [`Histogram`] for bin contents and labels. Use [`TProfile`],
//! [`TProfile2D`] or [`TProfile3D`] for weighted means. For ordered points
//! use [`TGraph`], [`TGraphErrors`] or [`TGraphAsymmErrors`]. For metadata use
//! [`TNamed`], [`TObjString`] or [`TParameter`].
//!
//! Read a stored [`TLorentzVector`] directly, or use [`TMatrixD`] and
//! [`TMatrixDSym`] for dense and symmetric matrices. Collections such as
//! [`TList`] and [`TObjArray`] expose their members as [`CollectionValue`].
//! A [`RooFitResult`] exposes the fitted parameters and covariance matrix.
//! [`TTreeIndex`] is also available through [`TTree::index`](crate::TTree::index).
//!
//! `froot` reads plot and fit data without evaluating formulas, executing
//! commands or opening graphics windows. A class can have several stored
//! versions. Each reader accepts only the layouts it understands.
pub(crate) mod binding;
pub(crate) mod declaration;
use crate::io::ByteSource;
pub use crate::value::LoadedObject;
use crate::{
    DecoderRegistry, Directory, EncoderRegistry, Error, ErrorKind, FieldHandle, KeyDescriptor,
    MemoryBudget,
};
use binding::BoundObject;
pub use binding::UserInfoProperties;
mod graph;
mod histogram;
pub use graph::{Graph, TGraph, TGraphAsymmErrors, TGraphErrors};
pub(crate) mod conventional;
mod metadata;
pub(crate) mod native;
pub use native::*;
mod numeric;
pub(crate) use numeric::{NumericMember, matches_type_name};
mod plots;
pub use histogram::*;
pub use metadata::{TNamed, TObjString, TParameter};

/// A type supported by the everyday named-object reader and writer.
#[allow(private_bounds)]
pub trait NamedObject: codec::Codec {}

mod codec {
    use super::*;

    pub(crate) trait Codec: Sized {
        const CLASS: &'static [u8];

        fn accepts(class: &[u8]) -> bool {
            class == Self::CLASS
        }

        fn read<S: ByteSource>(
            directory: &Directory<'_, S>,
            key: &KeyDescriptor<'_>,
        ) -> Result<Self, Error>;

        fn bind<'a>(
            &'a self,
            budget: &MemoryBudget,
            registry: &EncoderRegistry,
        ) -> Result<BoundObject<'a>, Error>;
    }
}

pub(crate) fn decode<T: NamedObject, S: ByteSource>(
    directory: &Directory<'_, S>,
    key: &KeyDescriptor<'_>,
) -> Result<T, Error> {
    if !T::accepts(key.class_name()) {
        return Err(Error::new(
            ErrorKind::Unsupported,
            "stored class differs from requested object type",
            key.offset(),
            u64::from(key.record_bytes()),
        ));
    }
    T::read(directory, key)
}
