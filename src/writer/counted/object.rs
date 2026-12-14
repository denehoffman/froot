use super::Branch;
use crate::{
    BudgetBuffer, EncodeTarget, EncoderRegistry, Error, ErrorKind, MemoryBudget, PreparedEncoder,
    RecordColumns, RecordView, TreeObject,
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
        object: TreeObject,
        field: &crate::FieldHandle,
    ) -> Result<Self, Error> {
        let vector = EncodeTarget::objectwise(b"TVector3", 3);
        let lorentz = EncodeTarget::objectwise(b"TLorentzVector", 4);
        let clones = |element| {
            let mut registry = EncoderRegistry::standard();
            registry.register_skim_clones(element)?;
            registry.prepare(EncodeTarget::objectwise(b"TClonesArray", 4), budget)
        };
        let mut primary = match object {
            TreeObject::Vector3 => EncoderRegistry::standard().prepare(vector, budget)?,
            TreeObject::LorentzVector => EncoderRegistry::standard().prepare(lorentz, budget)?,
            TreeObject::ClonesArray => clones(lorentz)?,
        };
        let mut alternative = (object == TreeObject::ClonesArray)
            .then(|| clones(vector))
            .transpose()?;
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
                    Error::codec(
                        ErrorKind::InvalidRequest,
                        "incompatible physics object record",
                    )
                })?
        };
        encoder.preflight(input)?;
        let class = self.class();
        let start = class.len() + 2;
        let mut bytes = budget.allocate_buffer(start + encoder.skim_capacity(input)?)?;
        let buffer = bytes.as_mut_slice();
        buffer[0] = class.len() as u8;
        buffer[1..start - 1].copy_from_slice(class);
        buffer[start - 1] = 0;
        let used = start + encoder.run(input, &mut buffer[start..])?;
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
        let plan = branch.object.as_mut().expect("object branch");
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
