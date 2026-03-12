use crate::{Error, ErrorContext, Result};

/// Metadata for a decoded `TTree`.
///
/// This initial tree surface is metadata-only. It exposes the tree name,
/// title, entry count, and flat primitive branch metadata without decoding any
/// basket payloads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tree {
    path: String,
    name: String,
    title: String,
    entry_count: u64,
    branches: Vec<Branch>,
}

impl Tree {
    pub(crate) fn new(
        path: String,
        name: String,
        title: String,
        entry_count: u64,
        branches: Vec<Branch>,
    ) -> Self {
        Self {
            path,
            name,
            title,
            entry_count,
            branches,
        }
    }

    /// Returns the canonical object path of the tree within the file.
    #[must_use]
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Returns the tree name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Returns the tree title.
    #[must_use]
    pub fn title(&self) -> &str {
        &self.title
    }

    /// Returns the total number of entries recorded in the tree.
    #[must_use]
    pub fn entry_count(&self) -> u64 {
        self.entry_count
    }

    /// Returns the decoded top-level branch metadata in on-disk order.
    #[must_use]
    pub fn branches(&self) -> &[Branch] {
        &self.branches
    }

    /// Returns metadata for a single top-level branch by name.
    ///
    /// ```no_run
    /// let file = froot::File::open("data.root")?;
    /// let tree = file.tree("Events")?;
    /// let branch = tree.branch("px")?;
    /// # let _ = branch;
    /// # Ok::<(), froot::Error>(())
    /// ```
    pub fn branch(&self, name: &str) -> Result<&Branch> {
        self.branches
            .iter()
            .find(|branch| branch.name() == name)
            .ok_or_else(|| Error::MissingPath {
                path: name.to_owned(),
                context: Box::new(self.branch_context(name)),
            })
    }

    fn branch_context(&self, name: &str) -> ErrorContext {
        ErrorContext {
            object_path: Some(self.path.clone()),
            branch_path: Some(format!("{}/{}", self.path, name)),
            ..ErrorContext::default()
        }
    }
}

/// Metadata for a decoded flat primitive `TBranch`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Branch {
    path: String,
    name: String,
    title: String,
    class_name: String,
    leaf_class_name: String,
    type_name: String,
    fixed_len: Option<usize>,
}

impl Branch {
    pub(crate) fn new(
        path: String,
        name: String,
        title: String,
        class_name: String,
        leaf_class_name: String,
        type_name: String,
        fixed_len: Option<usize>,
    ) -> Self {
        Self {
            path,
            name,
            title,
            class_name,
            leaf_class_name,
            type_name,
            fixed_len,
        }
    }

    /// Returns the canonical branch path within its tree.
    #[must_use]
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Returns the branch name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Returns the branch title stored in ROOT metadata.
    #[must_use]
    pub fn title(&self) -> &str {
        &self.title
    }

    /// Returns the ROOT branch class name.
    #[must_use]
    pub fn class_name(&self) -> &str {
        &self.class_name
    }

    /// Returns the ROOT leaf class name for the branch payload.
    #[must_use]
    pub fn leaf_class_name(&self) -> &str {
        &self.leaf_class_name
    }

    /// Returns the ROOT primitive type name.
    #[must_use]
    pub fn type_name(&self) -> &str {
        &self.type_name
    }

    /// Returns the fixed array length for array-valued branches.
    ///
    /// Scalar branches return `None`.
    #[must_use]
    pub fn fixed_len(&self) -> Option<usize> {
        self.fixed_len
    }
}
