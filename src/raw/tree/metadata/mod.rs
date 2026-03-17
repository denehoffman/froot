use std::rc::Rc;

use super::*;
use crate::FormatErrorKind;
use crate::rootio::streamer::StreamerElementSchemaKind;
use crate::tree::{
    Branch, BranchHeader, PrimitiveKind, SplitFieldSpec, SplitObjectSpec, StringKind,
};

mod model;
mod parse;
mod split;

pub(in crate::raw::tree) use self::model::{BranchRecord, LeafRecord, NamedFields};
use self::model::{LeafBase, LeafKind};
