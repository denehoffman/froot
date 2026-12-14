//! TBranchObject binding. The leaf names the class, while the registry
//! selects its output version and the entry can identify its element class.
use super::*;

/// Unsplit physics object written as a TBranchObject.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TreeObject {
    /// A TLorentzVector with momentum and energy.
    LorentzVector,
    /// A TVector3 with three spatial components.
    Vector3,
    /// A TClonesArray of one consistent physics vector class, including holes.
    ClonesArray,
}

impl TreeObject {
    pub(crate) const fn class(self) -> &'static [u8] {
        match self {
            Self::LorentzVector => b"TLorentzVector",
            Self::Vector3 => b"TVector3",
            Self::ClonesArray => b"TClonesArray",
        }
    }
}

pub(super) const STANDARD: [(&[u8], u16); 3] = [
    (b"TObject", 1),
    (TreeObject::Vector3.class(), 3),
    (TreeObject::LorentzVector.class(), 4),
];

impl EncoderRegistry {
    pub(crate) fn prepare_branch(
        &self,
        class: &[u8],
        budget: &MemoryBudget,
    ) -> Result<(PreparedEncoder, Option<PreparedEncoder>), Error> {
        let mut targets = self.entries.iter().filter(|entry| entry.name == class);
        if let Some(entry) = targets.next() {
            if targets.next().is_some() {
                return Err(Error::codec(
                    ErrorKind::InvalidRequest,
                    "ambiguous object branch output version",
                ));
            }
            let encoder = self.prepare(EncodeTarget::objectwise(class, entry.version), budget)?;
            if encoder.is_vector() || encoder.string_encoding().is_some() {
                return Err(Error::codec(
                    ErrorKind::Unsupported,
                    "native branch requires TBranchElement",
                ));
            }
            return Ok((encoder, None));
        }
        if class != TreeObject::ClonesArray.class() {
            return Err(Error::codec(
                ErrorKind::Unsupported,
                "no object branch encoder registered",
            ));
        }
        // No element dictionary is attached to an unprojected clone branch.
        // Keep the qualified alternatives until the first accepted row.
        let clones = |element: TreeObject| {
            let mut registry = self.clone();
            let (name, version) = STANDARD
                .iter()
                .copied()
                .find(|(name, _)| *name == element.class())
                .expect("standard clone element");
            registry.register_skim_clones(EncodeTarget::objectwise(name, version))?;
            registry.prepare(EncodeTarget::objectwise(class, 4), budget)
        };
        Ok((
            clones(TreeObject::LorentzVector)?,
            Some(clones(TreeObject::Vector3)?),
        ))
    }
}

impl PreparedEncoder {
    pub(crate) fn skim_capacity(&self, input: RecordView<'_>) -> Result<usize, Error> {
        match self.data.entry_capacity {
            Some(measure) => measure(self, input),
            None => Ok(self.encoded_capacity()),
        }
    }

    /// ROOT's virtual TLeafObject prefix is identical in single and mixed trees.
    pub(crate) fn run_branch(
        &self,
        input: RecordView<'_>,
        bytes: &mut [u8],
    ) -> Result<usize, Error> {
        if self.is_vector() {
            return self.run_vector_entry(input, bytes);
        }
        if self.string_encoding().is_some() {
            return self.run(input, bytes);
        }
        let class = self.target().name();
        let start = class.len() + 2;
        bytes[0] = class.len() as u8;
        bytes[1..start - 1].copy_from_slice(class);
        bytes[start - 1] = 0;
        Ok(start + self.run(input, &mut bytes[start..])?)
    }
}
