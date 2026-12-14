use super::Branch;
use crate::{
    BudgetBuffer, EncoderRegistry, Error, ErrorKind, MemoryBudget, PreparedEncoder, RecordColumns,
    RecordView,
};

/// A clone array's element is stored in the entries, not in TLeafObject.
/// Bind it on the first accepted entry, including an empty array.
pub(super) struct Plan {
    primary: PreparedEncoder,
    alternative: Option<PreparedEncoder>,
}

impl Plan {
    pub(super) fn new(
        budget: &MemoryBudget,
        class: &[u8],
        registry: &EncoderRegistry,
        field: &crate::FieldHandle,
    ) -> Result<Self, Error> {
        let (mut primary, mut alternative) = registry.prepare_branch(class, budget)?;
        // A prepared projection already carries the full element layout.
        if let Some(fields) = field.children() {
            let matches = |plan: &PreparedEncoder| {
                crate::value::compatible(
                    field.children().expect("projected record"),
                    plan.schema().fields(),
                    0,
                )
            };
            if !crate::value::compatible(fields, primary.schema().fields(), 0) {
                primary = alternative.take().filter(matches).ok_or_else(|| {
                    Error::codec(
                        ErrorKind::Unsupported,
                        "unsupported projected object layout",
                    )
                })?;
            }
            alternative = None;
        }
        Ok(Self {
            primary,
            alternative,
        })
    }

    pub(super) fn visit_declarations(
        &self,
        visit: &mut dyn FnMut(&'static crate::ClassDeclaration) -> Result<(), Error>,
    ) -> Result<(), Error> {
        self.primary.visit_streamer_declarations(visit)?;
        if let Some(plan) = &self.alternative {
            plan.visit_streamer_declarations(visit)?;
        }
        Ok(())
    }

    pub(super) fn class(&self) -> &'static [u8] {
        self.primary.target().name()
    }

    pub(super) fn accepts(&self, columns: RecordColumns<'_>) -> bool {
        columns.compatible(self.primary.schema())
            || self
                .alternative
                .as_ref()
                .is_some_and(|p| columns.compatible(p.schema()))
    }

    pub(super) fn stage(
        &self,
        budget: &MemoryBudget,
        input: RecordView<'_>,
    ) -> Result<Encoded, Error> {
        let encoder = if input.compatible(self.primary.schema()) {
            &self.primary
        } else {
            self.alternative
                .as_ref()
                .filter(|p| input.compatible(p.schema()))
                .ok_or_else(|| {
                    Error::codec(ErrorKind::InvalidRequest, "incompatible object record")
                })?
        };
        encoder.preflight(input)?;
        let capacity = self.class().len() + 2 + encoder.skim_capacity(input)?;
        let mut bytes = budget.allocate_buffer(capacity)?;
        let used = encoder.run_branch(input, bytes.as_mut_slice())?;
        Ok(Encoded {
            bytes,
            used,
            element: encoder.element_target().map(|target| target.name()),
        })
    }
}

pub(super) struct Encoded {
    bytes: BudgetBuffer,
    used: usize,
    element: Option<&'static [u8]>,
}

impl Encoded {
    pub(super) fn size(&self) -> i32 {
        self.used as i32
    }

    pub(super) fn append(&self, branch: &mut Branch) {
        let super::Payload::Object(plan) = &mut branch.payload else {
            unreachable!("object branch")
        };
        if let Some(alternative) = plan.alternative.take()
            && self.element == alternative.element_target().map(|target| target.name())
        {
            plan.primary = alternative;
        }
        branch.offsets.as_mut_slice()[branch.rows] = branch.used as u32;
        branch.pending.as_mut_slice()[branch.used..branch.used + self.used]
            .copy_from_slice(&self.bytes.as_slice()[..self.used]);
        branch.used += self.used;
        branch.rows += 1;
    }
}
