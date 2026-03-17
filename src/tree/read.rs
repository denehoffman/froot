use super::*;

/// Metadata for a decoded `TTree`.
///
/// This initial tree surface exposes tree metadata together with lazy
/// iteration over flat primitive branches, supported ROOT string branches,
/// fixed-size primitive arrays, and count-based jagged primitive branches.
#[derive(Clone, Debug)]
pub struct Tree {
    path: String,
    name: String,
    title: String,
    entry_count: u64,
    user_info: Vec<CollectionObject>,
    branches: Vec<Branch>,
    split_branches: Vec<Branch>,
    split_objects: Vec<SplitObjectSpec>,
}

impl Tree {
    pub(crate) fn new(
        path: String,
        name: String,
        title: String,
        entry_count: u64,
        user_info: Vec<CollectionObject>,
        branches: Vec<Branch>,
        split_objects: Vec<SplitObjectSpec>,
    ) -> Self {
        let split_branches = split_objects
            .iter()
            .filter_map(|spec| Branch::from_split_object(&path, &branches, spec))
            .collect();
        Self {
            path,
            name,
            title,
            entry_count,
            user_info,
            branches,
            split_branches,
            split_objects,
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

    /// Returns the decoded `fUserInfo` metadata objects in on-disk order.
    ///
    /// This surface is read-only and currently exposes the embedded metadata
    /// object kinds that `froot` decodes inside tree metadata: `TList`,
    /// `TMap`, and `TObjString`.
    #[must_use]
    pub fn user_info(&self) -> &[CollectionObject] {
        &self.user_info
    }

    /// Returns the decoded top-level branch metadata in on-disk order.
    #[must_use]
    pub fn branches(&self) -> &[Branch] {
        &self.branches
    }

    /// Returns metadata for a single top-level branch by name.
    ///
    /// Exact canonical names are preferred for dotted branch paths such as
    /// `jets.pt`. A dotted suffix such as `pt` or `inner.value` is also
    /// accepted when it resolves to exactly one branch. Ambiguous suffix
    /// lookups return [`crate::Error::AmbiguousPath`].
    ///
    /// ```no_run
    /// let file = froot::File::open("data.root")?;
    /// let tree = file.read::<froot::Tree>("Events")?;
    /// let branch = tree.branch("px")?;
    /// # let _ = branch;
    /// # Ok::<(), froot::Error>(())
    /// ```
    pub fn branch(&self, name: &str) -> Result<&Branch> {
        if let Some(branch) = self.branches.iter().find(|branch| branch.name() == name) {
            return Ok(branch);
        }
        if let Some(branch) = self
            .split_branches
            .iter()
            .find(|branch| branch.name() == name)
        {
            return Ok(branch);
        }

        let mut matches = self
            .branches
            .iter()
            .chain(self.split_branches.iter())
            .filter(|branch| branch_name_matches_lookup(branch.name(), name));
        let Some(branch) = matches.next() else {
            return Err(Error::MissingPath {
                path: name.to_owned(),
                context: Box::new(self.branch_context(name)),
            });
        };

        if matches.next().is_some() {
            let candidates = self
                .branches
                .iter()
                .chain(self.split_branches.iter())
                .filter(|candidate| branch_name_matches_lookup(candidate.name(), name))
                .map(|candidate| candidate.path().to_owned())
                .collect();
            return Err(Error::AmbiguousPath {
                path: name.to_owned(),
                candidates,
                context: Box::new(self.branch_context(name)),
            });
        }

        Ok(branch)
    }

    /// Returns a lazy projection over a subset of supported branches.
    ///
    /// The returned iterator yields owned [`crate::Entry`] values. Scalars,
    /// fixed-size arrays, and strings are accessed with
    /// [`crate::Entry::get`], while count-based jagged primitive branches are accessed with
    /// [`crate::Entry::get_slice`].
    ///
    /// ```no_run
    /// let file = froot::File::open("data.root")?;
    /// let tree = file.read::<froot::Tree>("Events")?;
    ///
    /// let mut rows = tree.select(["px", "py"])?;
    /// let first = rows.next().unwrap()?;
    /// let px: f32 = first.get("px")?;
    /// let py: f64 = first.get("py")?;
    /// # let _ = (px, py);
    /// # Ok::<(), froot::Error>(())
    /// ```
    pub fn select<I, S>(&self, names: I) -> Result<Selection>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        Selection::new(self, names)
    }

    fn branch_context(&self, name: &str) -> ErrorContext {
        ErrorContext {
            object_path: Some(self.path.clone()),
            branch_path: Some(format!("{}/{}", self.path, name)),
            ..ErrorContext::default()
        }
    }

    pub(crate) fn split_object(&self, name: &str) -> Result<&SplitObjectSpec> {
        if let Some(object) = self
            .split_objects
            .iter()
            .find(|object| object.name() == name)
        {
            return Ok(object);
        }

        let mut matches = self
            .split_objects
            .iter()
            .filter(|object| branch_name_matches_lookup(object.name(), name));
        let Some(object) = matches.next() else {
            return Err(Error::MissingPath {
                path: name.to_owned(),
                context: Box::new(self.branch_context(name)),
            });
        };

        if matches.next().is_some() {
            let candidates = self
                .split_objects
                .iter()
                .filter(|candidate| branch_name_matches_lookup(candidate.name(), name))
                .map(|candidate| format!("{}/{}", self.path, candidate.name()))
                .collect();
            return Err(Error::AmbiguousPath {
                path: name.to_owned(),
                candidates,
                context: Box::new(self.branch_context(name)),
            });
        }

        Ok(object)
    }
}
