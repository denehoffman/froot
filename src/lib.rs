//! Rust ROOT-file inspection through exact positional byte sources.
#![doc = include_str!("../README.md")]
mod container;
mod error;
pub mod io;
mod resources;

pub use container::{Directory, KeyDescriptor, Keys, RootFile};
pub use error::{Error, ErrorKind};
pub use resources::{Accounting, ReadOptions};
