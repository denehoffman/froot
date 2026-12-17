//! Resolve each classic writer request once, before publishing any bytes.
use super::*;
use crate::{PrimitiveType, Schema};
use encode::Layout;
use metadata::Profile;

pub(super) enum Plan {
    Scalar(PrimitiveType),
    Fixed(fixed::Target),
    CString(strings::CStringTarget),
    Record(RecordTarget),
    Skim(counted::skim::Target),
}

impl TargetRequest<'_> {
    pub(super) fn prepare(
        self,
        budget: &MemoryBudget,
        tree: &[u8],
        field: &[u8],
        config: WriterConfig,
    ) -> Result<(Plan, Schema, BudgetBuffer), Error> {
        let leaf_title = |code| -> Result<BudgetBuffer, Error> {
            let mut title = budget.allocate_buffer(field.len() + 2)?;
            title.as_mut_slice()[..field.len()].copy_from_slice(field);
            title.as_mut_slice()[field.len()..].copy_from_slice(&[b'/', code]);
            Ok(title)
        };
        Ok(match self {
            Self::Scalar(kind) => (
                Plan::Scalar(kind),
                metadata::target_schema(budget, tree, field, kind)?,
                leaf_title(kind.leaf().code)?,
            ),
            Self::Fixed(leaves) => {
                let (target, schema, title) = fixed::Target::new(budget, tree, field, leaves)?;
                (Plan::Fixed(target), schema, title)
            }
            Self::CString(maximum) => (
                Plan::CString(strings::CStringTarget::new(maximum, field)?),
                Schema::record(
                    budget,
                    tree,
                    &[crate::RecordField {
                        name: field,
                        value: crate::FieldType::Bytes,
                    }],
                )?,
                leaf_title(b'C')?,
            ),
            Self::Record(request) => {
                let encoder = request.registry.prepare(request.target, budget)?;
                let record = RecordTarget {
                    declarations: encoder.extra_declarations()?,
                    encoder,
                    standalone: request.standalone,
                };
                let schema = record.schema(budget, tree, field)?;
                let name = record.encoder.target().name();
                let mut title = budget.allocate_buffer(name.len())?;
                title.as_mut_slice().copy_from_slice(name);
                (Plan::Record(record), schema, title)
            }
            Self::Skim(schema, registry) => (
                Plan::Skim(counted::skim::Target::new(
                    budget, tree, schema, registry, config,
                )?),
                schema.copy_tree_leaves(budget, tree)?,
                // Each branch owns its own title.
                budget.allocate_buffer(0)?,
            ),
        })
    }
}

impl RecordTarget {
    fn schema(&self, budget: &MemoryBudget, tree: &[u8], field: &[u8]) -> Result<Schema, Error> {
        Ok(if self.standalone {
            self.encoder.schema().clone()
        } else if self.encoder.target().name() == crate::vector::LORENTZ_NAME
            && self.encoder.schema().single_record_sequence().is_some()
        {
            self.encoder
                .schema()
                .name_codec_field(budget, tree, &[], field)?
                .schema()
                .clone()
        } else {
            let shape = if self.encoder.string_encoding().is_some()
                && self.encoder.schema().single_bytes().is_some()
            {
                crate::FieldType::Bytes
            } else if let Some(profile) = self.encoder.vector_profile()
                && self
                    .encoder
                    .schema()
                    .single_primitive_sequence()
                    .is_some_and(|field| {
                        field.sequence_primitive() == Some(profile.kind)
                            && field.inner_dimensions() == Some(&[])
                    })
            {
                crate::FieldType::PrimitiveSequence(profile.kind, &[])
            } else {
                crate::FieldType::Record(self.encoder.schema())
            };
            crate::Schema::record(
                budget,
                tree,
                &[crate::RecordField {
                    name: field,
                    value: shape,
                }],
            )?
        })
    }
}

impl Plan {
    pub(super) fn profile(&self) -> Profile {
        match self {
            Self::Scalar(kind) => Profile::Scalar(kind.leaf().class),
            Self::Fixed(target) => Profile::Fixed(target.classes),
            Self::CString(_) => Profile::CString,
            Self::Record(record) => Profile::for_target(Some(record.encoder.target().name())),
            Self::Skim(target) => target.profile,
        }
    }

    pub(super) fn layout(&self) -> Layout<'_> {
        match self {
            Self::Scalar(kind) => Layout::Scalar(*kind),
            Self::Fixed(target) => Layout::Fixed(target),
            Self::CString(target) => Layout::CString(target.extent),
            Self::Record(record) => Layout::Object(record.encoder.target().name()),
            Self::Skim(_) => unreachable!("each skim branch supplies its own layout"),
        }
    }

    pub(super) fn record(&self) -> Option<&RecordTarget> {
        if let Self::Record(record) = self {
            Some(record)
        } else {
            None
        }
    }
    pub(super) fn standalone(&self) -> Option<&RecordTarget> {
        self.record().filter(|record| record.standalone)
    }
    pub(super) fn fixed(&self) -> Option<&fixed::Target> {
        if let Self::Fixed(target) = self {
            Some(target)
        } else {
            None
        }
    }
    pub(super) fn skim(&self) -> Option<&counted::skim::Target> {
        if let Self::Skim(target) = self {
            Some(target)
        } else {
            None
        }
    }
    pub(super) fn skim_mut(&mut self) -> Option<&mut counted::skim::Target> {
        if let Self::Skim(target) = self {
            Some(target)
        } else {
            None
        }
    }
    pub(super) fn has_offsets(&self) -> bool {
        matches!(self, Self::Record(_) | Self::CString(_))
    }

    pub(super) fn row_capacity(&self) -> usize {
        match self {
            Self::Scalar(kind) => kind.width(),
            Self::Fixed(target) => target.width,
            Self::CString(target) => target.maximum + 5,
            Self::Record(record) => {
                let encoder = &record.encoder;
                if encoder.is_vector() {
                    encoder.embedded_capacity()
                } else if encoder.string_encoding().is_some() {
                    encoder.encoded_capacity()
                } else {
                    encoder.encoded_capacity() + encoder.target().name().len() + 2
                }
            }
            Self::Skim(_) => unreachable!("capacity is measured per branch"),
        }
    }
}
