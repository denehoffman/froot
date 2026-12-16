//! Read and write CERN ROOT files from Rust.
//!
//! # Start with a file
//!
//! [`open`] a file and use [`RootFile::tree`] or [`RootFile::rntuple`] to select
//! a dataset. Both support rows and batches. Use [`create`] to start a new
//! file and [`PathWriter::finish`] to publish it.
//!
//! ```no_run
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let file = froot::open("run.root")?;
//! let events = file.tree("events")?;
//! for energy in events.branch::<f64>("energy")? {
//!     println!("{}", energy?);
//! }
//! # Ok(())
//! # }
//! ```
//!
//! # Find the right interface
//!
//! | Task | Start here |
//! | --- | --- |
//! | Iterate or skim events | [`tree`] for branches and UserInfo, [`rntuple`] for fields and attributes |
//! | Browse keys or read histograms, profiles and graphs | [`Directory`] and [`objects`] |
//! | Read a C++ object by member name | [`RootFile::record`] and [`RecordView::get`] |
//! | Create a file or choose durability | [`writing`] |
//! | Inspect types or build batches | [`schema`] |
//! | Use application-specific Rust types | [`mapping`] |
//! | Support a ROOT class or class version | [`codec`] |
//! | Supply a byte source or tune a memory budget | [`io`] and [`resources`] |
//!
//! The crate root also exports the types in these groups for direct imports.
//! The guide and specialist reference live in `docs/book/` in the repository.

#[cfg(doctest)]
mod guide_examples {
    #[doc = include_str!("../README.md")]
    mod quick_start {}
    #[doc = include_str!("../docs/book/guide/reading.md")]
    mod reading {}
    #[doc = include_str!("../docs/book/guide/iteration.md")]
    mod iteration {}
    #[doc = include_str!("../docs/book/guide/writing.md")]
    mod writing {}
    #[doc = include_str!("../docs/book/guide/histograms.md")]
    mod histograms {}
    #[doc = include_str!("../docs/book/reference/read-plans.md")]
    mod read_plans {}
    #[doc = include_str!("../docs/book/reference/writer-options.md")]
    mod writer_options {}
    #[doc = include_str!("../docs/book/reference/mappings.md")]
    mod mappings {}
    #[doc = include_str!("../docs/book/reference/objects.md")]
    mod objects {}
    #[doc = include_str!("../docs/book/reference/rntuple.md")]
    mod rntuple {}
}

pub mod codec;
pub mod io;
pub mod mapping;
pub mod objects;
pub mod resources;
pub mod rntuple;
pub mod schema;
pub mod tree;
pub mod writing;

mod batch;
mod cancellation;
mod capacity;
mod compression;
mod container;
mod decoder;
mod encoder;
mod error;
mod everyday;
mod leaf;
mod parallel;
mod physics;
mod primitive;
mod strings;
mod ttree;
mod value;
mod vector;
mod wire;
mod writer;

pub use batch::Scalar;
pub use container::{Directory, KeyCatalog, KeyDescriptor, Keys, RootFile, open};
pub use error::{Error, ErrorKind, ReadContext};
pub use everyday::{Rows, ScalarBatch, ScalarValues, ScanRow};
#[doc(inline)]
pub use objects::native::*;
#[doc(inline)]
pub use objects::{
    Graph, Profile, ProfileBin, ProfileError, TGraph, TGraphAsymmErrors, TGraphErrors, TH1C, TH1D,
    TH1F, TH1I, TH1L, TH1S, TH2C, TH2D, TH2F, TH2I, TH2L, TH2S, TH3C, TH3D, TH3F, TH3I, TH3L, TH3S,
    TNamed, TObjString, TParameter, TProfile, TProfile2D, TProfile3D,
};
#[doc(inline)]
pub use rntuple::RNTuple;
#[doc(inline)]
pub use schema::{EventBatch, Schema};
#[doc(inline)]
pub use tree::TTree;
#[doc(inline)]
pub use writing::{PathWriter, create};

// Existing imports remain valid. Document specialist types with their peers.
#[doc(no_inline)]
pub use codec::*;
#[doc(no_inline)]
pub use mapping::*;
#[doc(no_inline)]
pub use objects::{Histogram, LoadedObject, NamedObject, UserInfoProperties};
#[doc(no_inline)]
pub use resources::*;
#[doc(no_inline)]
pub use rntuple::*;
#[doc(no_inline)]
pub use schema::*;
#[doc(no_inline)]
pub use tree::*;
#[doc(hidden)]
pub use writer::PathObjectInput;
#[doc(no_inline)]
pub use writing::*;
