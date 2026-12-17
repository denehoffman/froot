use super::*;
use crate::{FieldHandle, PrimitiveSlice, Schema};

/// Match a complete input row to a skim's unique top-level names. Most rows
/// have the writer's order. A reordered projection still binds by exact name.
pub(super) struct SkimFields<'a> {
    source: &'a Schema,
    ordered: bool,
}

impl<'a> SkimFields<'a> {
    pub(super) fn new(
        source: &'a Schema,
        target: &Schema,
        mismatch: &'static str,
    ) -> Result<Self, Error> {
        if source.len() != target.len() {
            return Err(Error::codec(ErrorKind::InvalidRequest, mismatch));
        }
        Ok(Self {
            source,
            ordered: source.same_field_names(target),
        })
    }

    #[inline]
    pub(super) fn get(&self, target: &FieldHandle) -> Result<Option<FieldHandle>, Error> {
        if self.ordered {
            Ok(self.source.field_at(target.index))
        } else {
            self.source.field_named(target.name())
        }
    }
}

/// Explicitly named values for a required leaf in a fixed leaf list.
#[derive(Clone, Copy)]
pub struct NamedLeaf<'a> {
    pub name: &'a [u8],
    pub values: LeafValues<'a>,
}

/// Borrowed inputs declared for a literal output branch.
#[non_exhaustive]
pub enum WriterInput<'a> {
    Scalars {
        branch: &'a [u8],
        values: PrimitiveSlice<'a>,
    },
    /// All leaves, in the writer's declared order.
    LeafList {
        branch: &'a [u8],
        leaves: &'a [NamedLeaf<'a>],
    },
    /// Exact bytes for each output string. Callers choose text validation.
    Strings {
        branch: &'a [u8],
        values: &'a [&'a [u8]],
    },
    /// Structured input checked against the registered encoder's schema.
    Records {
        branch: &'a [u8],
        rows: crate::RecordColumns<'a>,
    },
}

/// An application-provided mapping from borrowed columns or owned rows to
/// the declared inputs of a TTree writer. Complete any fallible conversion
/// before handing values to the encoder.
pub trait WriterInputMapping {
    fn bind(&self) -> Result<WriterInput<'_>, Error>;
}

impl<W: Write + Seek> FileWriter<W> {
    /// Bind application input and append it to the existing tree schema.
    pub fn append_mapped(
        &mut self,
        mapping: &(impl WriterInputMapping + ?Sized),
    ) -> Result<(), WriteError> {
        self.check_open()?;
        let input = mapping
            .bind()
            .map_err(|error| self.preflight_error(error))?;
        self.append_bound_input(input)
    }

    /// Append explicitly named input using the same checks as a mapping.
    pub fn append_input(&mut self, input: WriterInput<'_>) -> Result<(), WriteError> {
        self.check_open()?;
        self.append_bound_input(input)
    }

    fn append_bound_input(&mut self, input: WriterInput<'_>) -> Result<(), WriteError> {
        let branch = match &input {
            WriterInput::Scalars { branch, .. }
            | WriterInput::LeafList { branch, .. }
            | WriterInput::Strings { branch, .. }
            | WriterInput::Records { branch, .. } => *branch,
        };
        if self.field.as_slice() != branch {
            return Err(self.preflight_error(Error::codec(
                ErrorKind::InvalidRequest,
                "writer input branch differs from the declared target",
            )));
        }
        match input {
            WriterInput::Scalars { values, .. } => self.append_scalars(values),
            WriterInput::Strings { values, .. } => self.append_strings(values),
            WriterInput::Records { rows, .. } => self.append_records(rows),
            WriterInput::LeafList { leaves, .. } => {
                self.append_leaves(leaves.iter().map(|leaf| (Some(leaf.name), leaf.values)))
            }
        }
    }
}
