use super::{Branch, ByteSource, Metadata, PrimitiveType, TTree};

/// A serialized TTree branch, including its own entry count and child branches.
///
/// Descriptors borrow the loaded TTree metadata. They do not prepare a decoder
/// or read any baskets.
#[derive(Clone, Copy)]
pub struct BranchInfo<'a> {
    metadata: &'a Metadata,
    branch: &'a Branch,
}

impl<'a> BranchInfo<'a> {
    pub fn name(self) -> &'a [u8] {
        self.branch.physical_name(self.metadata.bytes.as_slice())
    }

    pub fn title(self) -> &'a [u8] {
        self.branch.title.name(self.metadata.bytes.as_slice())
    }

    /// The serialized branch class, such as `TBranchElement`.
    pub fn branch_class(self) -> &'static [u8] {
        if self.branch.object {
            b"TBranchObject"
        } else if self.branch.element.is_some() {
            b"TBranchElement"
        } else {
            b"TBranch"
        }
    }

    /// The class name recorded on an object or split branch.
    pub fn object_class(self) -> Option<&'a [u8]> {
        let bytes = self.metadata.bytes.as_slice();
        let name = if let Some(element) = &self.branch.element {
            element.class.name(bytes)
        } else {
            &bytes[self.branch.class_start..self.branch.class_start + self.branch.class_len]
        };
        (!name.is_empty()).then_some(name)
    }

    /// The entry count stored by this branch, which can differ from the tree's count.
    pub fn entries(self) -> u64 {
        self.branch.stored_entries
    }

    pub fn leaf_count(self) -> usize {
        self.branch.leaf_count
    }

    /// Primitive type recorded for a branch with a single recognized leaf.
    pub fn primitive(self) -> Option<PrimitiveType> {
        (self.branch.leaf_count == 1)
            .then_some(self.branch.primitive)
            .flatten()
    }

    pub fn children(self) -> impl ExactSizeIterator<Item = Self> {
        self.branch.physical_children.iter().map(move |index| Self {
            metadata: self.metadata,
            branch: &self.metadata.branches.as_slice()[index],
        })
    }
}

impl<S: ByteSource> TTree<'_, S> {
    /// Iterate over top-level serialized branches in file order.
    pub fn branches(&self) -> impl ExactSizeIterator<Item = BranchInfo<'_>> {
        self.metadata.branches.as_slice()[..self.schema().len()]
            .iter()
            .map(|branch| BranchInfo {
                metadata: &self.metadata,
                branch,
            })
    }
}
