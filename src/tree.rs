use std::array;
use std::io::{Read, Seek, SeekFrom};
use std::marker::PhantomData;
use std::path::PathBuf;
use std::rc::Rc;
#[cfg(feature = "rayon")]
use std::sync::Arc;

use crate::error::unsupported_root_class_version;
use crate::file::FileState;
use crate::raw::key::{BasketRecord, read_basket_record};
use crate::root_object::dynamic::{
    decode_dynamic_branch_object_body, decode_dynamic_clones_array, decode_dynamic_object,
    decode_dynamic_stl_value,
};
use crate::root_object::{ClonesArrayObject, CollectionObject};
use crate::rootio::payload::ObjectCursor;
use crate::selection::Selection;
use crate::{DynamicField, DynamicObject, DynamicValue, FromDynamicObject};
use crate::{Error, ErrorContext, ExpectedType, FormatErrorKind, FoundType, Result};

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
    /// let tree = file.tree("Events")?;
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
    /// let tree = file.tree("Events")?;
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

#[derive(Clone, Debug)]
pub(crate) struct SplitObjectSpec {
    name: String,
    title: String,
    class_name: String,
    fields: Vec<SplitFieldSpec>,
}

impl SplitObjectSpec {
    pub(crate) fn new(
        name: String,
        title: String,
        class_name: String,
        fields: Vec<SplitFieldSpec>,
    ) -> Self {
        Self {
            name,
            title,
            class_name,
            fields,
        }
    }

    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    pub(crate) fn title(&self) -> &str {
        &self.title
    }

    pub(crate) fn class_name(&self) -> &str {
        &self.class_name
    }

    pub(crate) fn fields(&self) -> &[SplitFieldSpec] {
        &self.fields
    }
}

#[derive(Clone, Debug)]
pub(crate) enum SplitFieldSpec {
    Leaf {
        name: String,
        branch_name: String,
    },
    ObjectArray {
        name: String,
        object: SplitObjectSpec,
    },
    Object {
        name: String,
        object: SplitObjectSpec,
    },
}

impl SplitFieldSpec {
    pub(crate) fn leaf(name: String, branch_name: String) -> Self {
        Self::Leaf { name, branch_name }
    }

    pub(crate) fn object(name: String, object: SplitObjectSpec) -> Self {
        Self::Object { name, object }
    }

    pub(crate) fn object_array(name: String, object: SplitObjectSpec) -> Self {
        Self::ObjectArray { name, object }
    }
}

fn split_object_leaf_branches(spec: &SplitObjectSpec) -> Vec<&str> {
    let mut names = Vec::new();
    for field in spec.fields() {
        match field {
            SplitFieldSpec::Leaf { branch_name, .. } => names.push(branch_name.as_str()),
            SplitFieldSpec::ObjectArray { object, .. } | SplitFieldSpec::Object { object, .. } => {
                names.extend(split_object_leaf_branches(object))
            }
        }
    }
    names
}

/// Metadata and read access for a decoded supported `TBranch`.
#[derive(Clone, Debug)]
pub struct Branch {
    state: Rc<FileState>,
    path: String,
    name: String,
    title: String,
    class_name: String,
    object_class_name: Option<String>,
    object_class_version: Option<i32>,
    kind: BranchKind,
    storage: BranchStorage,
}

impl Branch {
    pub(crate) fn from_primitive(
        state: Rc<FileState>,
        header: BranchHeader,
        primitive: PrimitiveKind,
        len: usize,
        uses_offset_layout: bool,
        entry_count: u64,
        baskets: Vec<BasketMetadata>,
    ) -> Self {
        Self {
            state,
            path: header.path,
            name: header.name,
            title: header.title,
            class_name: header.class_name,
            object_class_name: None,
            object_class_version: None,
            kind: if len == 1 {
                BranchKind::Primitive(primitive)
            } else {
                BranchKind::FixedArray {
                    item: primitive,
                    len,
                }
            },
            storage: BranchStorage::Primitive(PrimitiveBranch {
                primitive,
                len,
                uses_offset_layout,
                entry_count,
                baskets,
            }),
        }
    }

    pub(crate) fn from_jagged(
        state: Rc<FileState>,
        header: BranchHeader,
        primitive: PrimitiveKind,
        counter_name: String,
        entry_count: u64,
        baskets: Vec<BasketMetadata>,
    ) -> Self {
        Self {
            state,
            path: header.path,
            name: header.name,
            title: header.title,
            class_name: header.class_name,
            object_class_name: None,
            object_class_version: None,
            kind: BranchKind::Jagged {
                item: primitive,
                counter_name: counter_name.clone(),
            },
            storage: BranchStorage::Jagged(JaggedBranch {
                primitive,
                counter_name,
                entry_count,
                baskets,
            }),
        }
    }

    pub(crate) fn from_string(
        state: Rc<FileState>,
        header: BranchHeader,
        string_kind: StringKind,
        entry_count: u64,
        baskets: Vec<BasketMetadata>,
    ) -> Self {
        Self {
            state,
            path: header.path,
            name: header.name,
            title: header.title,
            class_name: header.class_name,
            object_class_name: None,
            object_class_version: None,
            kind: BranchKind::String(string_kind),
            storage: BranchStorage::String(StringBranch {
                kind: string_kind,
                entry_count,
                baskets,
            }),
        }
    }

    pub(crate) fn from_clones_array(
        state: Rc<FileState>,
        header: BranchHeader,
        entry_count: u64,
        baskets: Vec<BasketMetadata>,
    ) -> Self {
        Self {
            state,
            path: header.path,
            name: header.name,
            title: header.title,
            class_name: header.class_name,
            object_class_name: Some("TClonesArray".to_owned()),
            object_class_version: None,
            kind: BranchKind::ClonesArray,
            storage: BranchStorage::ClonesArray(ClonesArrayBranch {
                entry_count,
                baskets,
            }),
        }
    }

    pub(crate) fn from_object(
        state: Rc<FileState>,
        header: BranchHeader,
        object_class_name: String,
        object_class_version: Option<i32>,
        entry_count: u64,
        baskets: Vec<BasketMetadata>,
    ) -> Self {
        Self {
            state,
            path: header.path,
            name: header.name,
            title: header.title,
            class_name: header.class_name,
            object_class_name: Some(object_class_name),
            object_class_version,
            kind: BranchKind::Object,
            storage: BranchStorage::Object(ObjectBranch {
                entry_count,
                baskets,
            }),
        }
    }

    pub(crate) fn from_split_object(
        tree_path: &str,
        branches: &[Branch],
        spec: &SplitObjectSpec,
    ) -> Option<Self> {
        let leaves = split_object_leaf_branches(spec)
            .into_iter()
            .map(|leaf_name| {
                branches
                    .iter()
                    .find(|branch| branch.name() == leaf_name)
                    .cloned()
            })
            .collect::<Option<Vec<_>>>()?;
        let first = leaves.first()?;
        Some(Self {
            state: Rc::clone(&first.state),
            path: format!("{tree_path}/{}", spec.name()),
            name: spec.name().to_owned(),
            title: spec.title().to_owned(),
            class_name: "TBranchElement".to_owned(),
            object_class_name: Some(spec.class_name().to_owned()),
            object_class_version: None,
            kind: BranchKind::Object,
            storage: BranchStorage::SplitObject(SplitObjectBranch {
                spec: spec.clone(),
                leaves,
            }),
        })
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

    /// Returns the ROOT object class name for supported object branches.
    #[must_use]
    pub fn object_class_name(&self) -> Option<&str> {
        self.object_class_name.as_deref()
    }

    /// Returns the declared ROOT class version for supported object branches.
    #[must_use]
    pub fn object_class_version(&self) -> Option<i32> {
        self.object_class_version
    }

    /// Returns the structured branch metadata kind.
    ///
    /// This exposes the logical branch shape without the internal basket
    /// metadata used for decoding.
    #[must_use]
    pub fn kind(&self) -> &BranchKind {
        &self.kind
    }

    /// Returns the ROOT leaf class name for the branch payload.
    #[must_use]
    pub fn leaf_class_name(&self) -> &'static str {
        self.kind.leaf_class_name()
    }

    /// Returns the ROOT primitive type name.
    #[must_use]
    pub fn type_name(&self) -> &str {
        match self.kind {
            BranchKind::Object => self
                .object_class_name
                .as_deref()
                .expect("object branches always carry an object class name"),
            _ => self.kind.type_name(),
        }
    }

    /// Returns the fixed array length for array-valued branches.
    ///
    /// Scalar and jagged branches return `None`.
    #[must_use]
    pub fn fixed_len(&self) -> Option<usize> {
        self.kind.fixed_len()
    }

    /// Returns the counter leaf name for count-based jagged branches.
    ///
    /// Flat scalar and fixed-size array branches return `None`.
    #[must_use]
    pub fn counter_name(&self) -> Option<&str> {
        self.kind.counter_name()
    }

    /// Returns the total number of entries addressable through this branch.
    ///
    /// For the currently supported top-level tree layouts, this matches the
    /// parent tree entry count.
    #[must_use]
    pub fn entry_count(&self) -> u64 {
        self.entry_count_internal()
    }

    /// Returns the number of decoded basket metadata records for this branch.
    ///
    /// This is a cheap metadata query. It does not read any basket payloads.
    #[must_use]
    pub fn basket_count(&self) -> usize {
        self.baskets().len()
    }

    /// Returns whether any basket payload for this branch is stored compressed.
    ///
    /// This reads basket key headers only. It does not decode basket payloads.
    pub fn is_compressed(&self) -> Result<bool> {
        let mut source = self.state.source.borrow_mut();
        for basket in self.baskets() {
            if read_basket_compression_flag(source.reader_mut(), basket.seek_key())
                .map_err(|error| error.with_context(self.context()))?
            {
                return Ok(true);
            }
        }

        Ok(false)
    }

    /// Returns a lazy iterator over a supported scalar-like branch.
    ///
    /// Supported item types are primitive Rust scalars such as `i8`, `u8`,
    /// `i16`, `u16`, `i32`, `u32`, `i64`, `u64`, `bool`, `f32`, and `f64`,
    /// `String`, and fixed-size arrays of supported primitive scalar types
    /// such as `[i16; 3]` or `[bool; 2]`.
    ///
    /// This sequential branch iterator is supported for both
    /// [`crate::File::open`] and [`crate::File::from_reader`].
    ///
    /// ```no_run
    /// let file = froot::File::open("data.root")?;
    /// let tree = file.tree("Events")?;
    /// let values = tree
    ///     .branch("px")?
    ///     .iter::<f64>()?
    ///     .collect::<froot::Result<Vec<_>>>()?;
    /// # let _ = values;
    /// # Ok::<(), froot::Error>(())
    /// ```
    pub fn iter<T>(&self) -> Result<BranchIter<T>>
    where
        T: BranchItem,
    {
        self.validate_flat_item::<T>()?;
        Ok(BranchIter::new(self.clone()))
    }

    /// Returns a parallel iterator over a supported scalar-like branch.
    ///
    /// This API is available with the `rayon` cargo feature and is only
    /// supported for files opened with [`crate::File::open`].
    ///
    /// Supported item types are primitive Rust scalars such as `i8`, `u8`,
    /// `i16`, `u16`, `i32`, `u32`, `i64`, `u64`, `bool`, `f32`, and `f64`,
    /// `String`, and fixed-size arrays of supported primitive scalar types
    /// such as `[i16; 3]` or `[bool; 2]`.
    ///
    /// ```no_run
    /// # #[cfg(feature = "rayon")] {
    /// use rayon::prelude::*;
    ///
    /// let file = froot::File::open("data.root")?;
    /// let tree = file.tree("Events")?;
    /// let values = tree
    ///     .branch("px")?
    ///     .par_iter::<f64>()?
    ///     .collect::<Vec<_>>()
    ///     .into_iter()
    ///     .collect::<froot::Result<Vec<_>>>()?;
    /// # let _ = values;
    /// # }
    /// # Ok::<(), froot::Error>(())
    /// ```
    #[cfg(feature = "rayon")]
    pub fn par_iter<T>(&self) -> Result<impl rayon::iter::IndexedParallelIterator<Item = Result<T>>>
    where
        T: BranchItem + Send,
    {
        use rayon::prelude::*;

        self.validate_flat_item::<T>()?;
        let plan = Arc::new(ParallelBranchPlan::new(self)?);
        let entry_count = self.parallel_entry_count()?;

        Ok((0..entry_count).into_par_iter().map_init(
            {
                let plan = Arc::clone(&plan);
                move || ParallelBranchWorker::new(Arc::clone(&plan))
            },
            |worker, entry| worker.read_flat::<T>(u64::try_from(entry).unwrap_or(u64::MAX)),
        ))
    }

    /// Returns a lazy iterator over a count-based jagged primitive branch.
    ///
    /// Each yielded item corresponds to one entry and contains an owned
    /// `Vec<T>` of that entry's variable-length values.
    ///
    /// This sequential jagged iterator is supported for both
    /// [`crate::File::open`] and [`crate::File::from_reader`].
    ///
    /// ```no_run
    /// let file = froot::File::open("data.root")?;
    /// let tree = file.tree("Events")?;
    /// let tracks = tree
    ///     .branch("tracks_pt")?
    ///     .iter_jagged::<f32>()?
    ///     .collect::<froot::Result<Vec<_>>>()?;
    /// # let _ = tracks;
    /// # Ok::<(), froot::Error>(())
    /// ```
    pub fn iter_jagged<T>(&self) -> Result<JaggedBranchIter<T>>
    where
        T: BranchItem,
    {
        self.validate_jagged_item::<T>()?;
        Ok(JaggedBranchIter::new(self.clone()))
    }

    /// Returns a lazy iterator over a `TClonesArray` object branch.
    ///
    /// Each yielded item corresponds to one tree entry and contains a decoded
    /// [`crate::ClonesArrayObject`].
    pub fn iter_clones(&self) -> Result<ClonesBranchIter> {
        if !self.kind.is_clones_array() {
            return Err(Error::SchemaMismatch {
                expected: ExpectedType::Description("TClonesArray".to_owned()),
                found: self.found_type(),
                context: Box::new(self.context()),
            });
        }

        Ok(ClonesBranchIter::new(self.clone()))
    }

    /// Returns a lazy iterator over a supported unsplit object branch.
    ///
    /// Each yielded item corresponds to one tree entry and contains a decoded
    /// [`crate::DynamicObject`].
    pub fn iter_objects(&self) -> Result<ObjectBranchIter> {
        if !self.kind.is_object() {
            return Err(Error::SchemaMismatch {
                expected: ExpectedType::Description("ROOT object".to_owned()),
                found: self.found_type(),
                context: Box::new(self.context()),
            });
        }

        Ok(ObjectBranchIter::new(self.clone()))
    }

    /// Returns a lazy iterator over typed values decoded from a supported
    /// unsplit object branch.
    pub fn iter_cast<T>(&self) -> Result<impl Iterator<Item = Result<T>>>
    where
        T: FromDynamicObject,
    {
        Ok(self
            .iter_objects()?
            .map(|object| object.and_then(|object| object.cast::<T>())))
    }

    /// Returns a lazy iterator over typed values decoded from a
    /// `TClonesArray` object branch.
    pub fn iter_cast_clones<T>(&self) -> Result<impl Iterator<Item = Result<Vec<T>>>>
    where
        T: FromDynamicObject,
    {
        Ok(self
            .iter_clones()?
            .map(|clones| clones.and_then(|clones| clones.cast_items::<T>())))
    }

    /// Returns a parallel iterator over a count-based jagged primitive branch.
    ///
    /// This API is available with the `rayon` cargo feature and is only
    /// supported for files opened with [`crate::File::open`].
    ///
    /// Each yielded item corresponds to one entry and contains an owned
    /// `Vec<T>` of that entry's variable-length values.
    ///
    /// ```no_run
    /// # #[cfg(feature = "rayon")] {
    /// use rayon::prelude::*;
    ///
    /// let file = froot::File::open("data.root")?;
    /// let tree = file.tree("Events")?;
    /// let tracks = tree
    ///     .branch("tracks_pt")?
    ///     .par_iter_jagged::<f32>()?
    ///     .collect::<Vec<_>>()
    ///     .into_iter()
    ///     .collect::<froot::Result<Vec<_>>>()?;
    /// # let _ = tracks;
    /// # }
    /// # Ok::<(), froot::Error>(())
    /// ```
    #[cfg(feature = "rayon")]
    pub fn par_iter_jagged<T>(
        &self,
    ) -> Result<impl rayon::iter::IndexedParallelIterator<Item = Result<Vec<T>>>>
    where
        T: BranchItem + Send,
    {
        use rayon::prelude::*;

        self.validate_jagged_item::<T>()?;
        let plan = Arc::new(ParallelBranchPlan::new(self)?);
        let entry_count = self.parallel_entry_count()?;

        Ok((0..entry_count).into_par_iter().map_init(
            {
                let plan = Arc::clone(&plan);
                move || ParallelBranchWorker::new(Arc::clone(&plan))
            },
            |worker, entry| worker.read_jagged::<T>(u64::try_from(entry).unwrap_or(u64::MAX)),
        ))
    }

    fn validate_flat_item<T>(&self) -> Result<()>
    where
        T: BranchItem,
    {
        if self.kind.is_string() {
            if T::is_string() {
                return Ok(());
            }

            return Err(Error::SchemaMismatch {
                expected: T::expected_type(),
                found: self.found_type(),
                context: Box::new(self.context()),
            });
        }

        if !self.kind.is_flat() {
            return Err(Error::SchemaMismatch {
                expected: T::expected_type(),
                found: self.found_type(),
                context: Box::new(self.context()),
            });
        }

        if self.type_name() == T::root_type_name() && self.storage.storage_len() == T::len() {
            return Ok(());
        }

        Err(Error::SchemaMismatch {
            expected: T::expected_type(),
            found: self.found_type(),
            context: Box::new(self.context()),
        })
    }

    fn validate_jagged_item<T>(&self) -> Result<()>
    where
        T: BranchItem,
    {
        if !self.kind.is_jagged() || self.type_name() != T::root_type_name() || T::len() != 1 {
            return Err(Error::SchemaMismatch {
                expected: T::expected_type(),
                found: self.found_type(),
                context: Box::new(self.context()),
            });
        }

        Ok(())
    }

    fn found_type(&self) -> FoundType {
        match &self.kind {
            BranchKind::Primitive(_) => FoundType::Primitive(self.type_name().to_owned()),
            BranchKind::FixedArray { len, .. } => {
                FoundType::Primitive(format!("{}[{}]", self.type_name(), len))
            }
            BranchKind::Jagged { .. } => FoundType::Primitive(format!("{}[]", self.type_name())),
            BranchKind::String(_) => FoundType::Description("ROOT string".to_owned()),
            BranchKind::ClonesArray => FoundType::Description("TClonesArray".to_owned()),
            BranchKind::Object => FoundType::RootClass(
                self.object_class_name
                    .clone()
                    .expect("object branches always carry an object class name"),
            ),
        }
    }

    pub(crate) fn primitive_kind(&self) -> Option<PrimitiveKind> {
        self.storage.primitive()
    }

    pub(crate) fn storage_len(&self) -> usize {
        self.storage.storage_len()
    }

    pub(crate) fn is_jagged(&self) -> bool {
        self.kind.is_jagged()
    }

    pub(crate) fn is_string(&self) -> bool {
        self.kind.is_string()
    }

    pub(crate) fn is_stl_vector(&self) -> bool {
        self.kind.is_object()
            && self
                .object_class_name
                .as_deref()
                .is_some_and(|type_name| type_name.starts_with("vector<"))
    }

    pub(crate) fn is_clones_array(&self) -> bool {
        self.kind.is_clones_array()
    }

    pub(crate) fn is_object(&self) -> bool {
        self.kind.is_object()
    }

    pub(crate) fn is_split_object(&self) -> bool {
        matches!(self.storage, BranchStorage::SplitObject(_))
    }

    fn entry_count_internal(&self) -> u64 {
        self.storage.entry_count()
    }

    fn baskets(&self) -> &[BasketMetadata] {
        self.storage.baskets()
    }

    fn flat_item_width(&self) -> usize {
        self.storage.storage_len().saturating_mul(
            self.storage
                .primitive()
                .expect("flat item width is only defined for primitive branches")
                .byte_width(),
        )
    }

    fn jagged_item_width(&self) -> usize {
        self.storage
            .primitive()
            .expect("jagged item width is only defined for primitive branches")
            .byte_width()
    }

    fn context(&self) -> ErrorContext {
        let mut context = self.state.path_context();
        context.branch_path = Some(self.path.clone());
        context.object_path = self
            .path
            .rsplit_once('/')
            .map(|(object_path, _)| object_path.to_owned());
        context
    }

    fn basket_context(&self, basket: usize, entry: u64, offset: u64) -> ErrorContext {
        let mut context = self.context();
        context.basket = Some(basket);
        context.entry = Some(entry);
        context.offset = Some(offset);
        context
    }

    pub(crate) fn error_context(&self) -> ErrorContext {
        self.context()
    }

    pub(crate) fn selection_cursor(&self) -> Result<BranchCursor> {
        Ok(BranchCursor::new(self.clone()))
    }

    pub(crate) fn snapshot(&self) -> BranchSnapshot {
        BranchSnapshot {
            path: self.path.clone(),
            name: self.name.clone(),
            title: self.title.clone(),
            class_name: self.class_name.clone(),
            object_class_name: self.object_class_name.clone(),
            object_class_version: self.object_class_version,
            kind: match &self.storage {
                BranchStorage::Primitive(branch) => BranchSnapshotKind::Primitive {
                    primitive: branch.primitive,
                    len: branch.len,
                    uses_offset_layout: branch.uses_offset_layout,
                    entry_count: branch.entry_count,
                    baskets: branch.baskets.clone(),
                },
                BranchStorage::Jagged(branch) => BranchSnapshotKind::Jagged {
                    primitive: branch.primitive,
                    counter_name: branch.counter_name.clone(),
                    entry_count: branch.entry_count,
                    baskets: branch.baskets.clone(),
                },
                BranchStorage::String(branch) => BranchSnapshotKind::String {
                    kind: branch.kind,
                    entry_count: branch.entry_count,
                    baskets: branch.baskets.clone(),
                },
                BranchStorage::ClonesArray(branch) => BranchSnapshotKind::ClonesArray {
                    entry_count: branch.entry_count,
                    baskets: branch.baskets.clone(),
                },
                BranchStorage::Object(branch) => BranchSnapshotKind::Object {
                    entry_count: branch.entry_count,
                    baskets: branch.baskets.clone(),
                },
                BranchStorage::SplitObject(_) => {
                    unreachable!("synthetic split object branches are not snapshotted")
                }
            },
        }
    }

    #[cfg(feature = "rayon")]
    fn parallel_entry_count(&self) -> Result<usize> {
        usize::try_from(self.entry_count_internal()).map_err(|_| Error::Unsupported {
            kind: crate::UnsupportedKind::Feature {
                name: "parallel iteration on this platform requires entry counts that fit in usize",
            },
            context: Box::new(self.context()),
        })
    }
}

impl std::fmt::Display for Branch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.name())
    }
}

#[cfg(feature = "rayon")]
#[derive(Debug)]
struct ParallelBranchPlan {
    file_path: PathBuf,
    snapshot: BranchSnapshot,
    context: ErrorContext,
}

#[cfg(feature = "rayon")]
impl ParallelBranchPlan {
    fn new(branch: &Branch) -> Result<Self> {
        let file_path = branch
            .state
            .path
            .clone()
            .ok_or_else(|| Error::Unsupported {
                kind: crate::UnsupportedKind::Feature {
                    name: "parallel iteration requires File::open(path)",
                },
                context: Box::new(branch.context()),
            })?;

        Ok(Self {
            file_path,
            snapshot: branch.snapshot(),
            context: branch.context(),
        })
    }

    fn reopen_cursor(&self, entry: u64) -> Result<BranchCursor> {
        let state = open_state(self.file_path.clone())
            .map_err(|error| error.with_context(self.context.clone()))?;
        Ok(BranchCursor::from_entry(
            self.snapshot.clone().into_branch(state),
            entry,
        ))
    }
}

#[cfg(feature = "rayon")]
#[derive(Debug)]
struct ParallelBranchWorker {
    plan: Arc<ParallelBranchPlan>,
    cursor: Option<BranchCursor>,
}

#[cfg(feature = "rayon")]
impl ParallelBranchWorker {
    fn new(plan: Arc<ParallelBranchPlan>) -> Self {
        Self { plan, cursor: None }
    }

    fn cursor_at(&mut self, entry: u64) -> Result<&mut BranchCursor> {
        if self.cursor.is_none() {
            self.cursor = Some(self.plan.reopen_cursor(entry)?);
        }

        let cursor = self.cursor.as_mut().expect("cursor should be initialized");
        cursor.seek_to_entry(entry)?;
        Ok(cursor)
    }

    fn read_flat<T>(&mut self, entry: u64) -> Result<T>
    where
        T: BranchItem,
    {
        let cursor = self.cursor_at(entry)?;
        cursor.next_flat::<T>().map_err(|error| cursor.fail(error))
    }

    fn read_jagged<T>(&mut self, entry: u64) -> Result<Vec<T>>
    where
        T: BranchItem,
    {
        let cursor = self.cursor_at(entry)?;
        cursor
            .next_jagged::<T>()
            .map_err(|error| cursor.fail(error))
    }
}

/// Lazy iterator over values from a flat primitive ROOT branch.
#[derive(Debug)]
pub struct BranchIter<T> {
    cursor: BranchCursor,
    marker: PhantomData<T>,
}

impl<T> BranchIter<T> {
    fn new(branch: Branch) -> Self {
        Self {
            cursor: BranchCursor::new(branch),
            marker: PhantomData,
        }
    }
}

impl<T> Iterator for BranchIter<T>
where
    T: BranchItem,
{
    type Item = Result<T>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.cursor.is_finished() {
            return None;
        }

        match self.cursor.next_flat::<T>() {
            Ok(value) => Some(Ok(value)),
            Err(error) => Some(Err(self.cursor.fail(error))),
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.cursor.size_hint()
    }

    fn nth(&mut self, n: usize) -> Option<Self::Item> {
        if self.cursor.is_finished() {
            return None;
        }

        if let Err(error) = self.cursor.advance_entries(n) {
            return Some(Err(self.cursor.fail(error)));
        }

        self.next()
    }
}

/// Lazy iterator over values from a count-based jagged primitive ROOT branch.
#[derive(Debug)]
pub struct JaggedBranchIter<T> {
    cursor: BranchCursor,
    marker: PhantomData<T>,
}

impl<T> JaggedBranchIter<T> {
    fn new(branch: Branch) -> Self {
        Self {
            cursor: BranchCursor::new(branch),
            marker: PhantomData,
        }
    }
}

impl<T> Iterator for JaggedBranchIter<T>
where
    T: BranchItem,
{
    type Item = Result<Vec<T>>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.cursor.is_finished() {
            return None;
        }

        match self.cursor.next_jagged::<T>() {
            Ok(value) => Some(Ok(value)),
            Err(error) => Some(Err(self.cursor.fail(error))),
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.cursor.size_hint()
    }

    fn nth(&mut self, n: usize) -> Option<Self::Item> {
        if self.cursor.is_finished() {
            return None;
        }

        if let Err(error) = self.cursor.advance_entries(n) {
            return Some(Err(self.cursor.fail(error)));
        }

        self.next()
    }
}

/// Lazy iterator over `TClonesArray` values from a supported object branch.
#[derive(Debug)]
pub struct ClonesBranchIter {
    cursor: BranchCursor,
}

impl ClonesBranchIter {
    fn new(branch: Branch) -> Self {
        Self {
            cursor: BranchCursor::new(branch),
        }
    }
}

impl Iterator for ClonesBranchIter {
    type Item = Result<ClonesArrayObject>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.cursor.is_finished() {
            return None;
        }

        match self.cursor.next_clones() {
            Ok(value) => Some(Ok(value)),
            Err(error) => Some(Err(self.cursor.fail(error))),
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.cursor.size_hint()
    }

    fn nth(&mut self, n: usize) -> Option<Self::Item> {
        if self.cursor.is_finished() {
            return None;
        }

        if let Err(error) = self.cursor.advance_entries(n) {
            return Some(Err(self.cursor.fail(error)));
        }

        self.next()
    }
}

/// Lazy iterator over supported unsplit object branch values.
#[derive(Debug)]
pub struct ObjectBranchIter {
    inner: ObjectBranchIterInner,
}

impl ObjectBranchIter {
    fn new(branch: Branch) -> Self {
        let inner = match &branch.storage {
            BranchStorage::SplitObject(split) => {
                ObjectBranchIterInner::Split(SplitObjectIter::new(split.clone(), branch.context()))
            }
            _ => ObjectBranchIterInner::Direct(BranchCursor::new(branch)),
        };
        Self { inner }
    }
}

#[derive(Debug)]
enum ObjectBranchIterInner {
    Direct(BranchCursor),
    Split(SplitObjectIter),
}

#[derive(Debug)]
struct SplitObjectIter {
    context: ErrorContext,
    next_entry: u64,
    entry_count: u64,
    spec: SplitObjectSpec,
    cursors: Vec<(String, BranchCursor)>,
    failed: bool,
}

impl SplitObjectIter {
    fn new(branch: SplitObjectBranch, context: ErrorContext) -> Self {
        let entry_count = branch.entry_count();
        let cursors = branch
            .leaves
            .into_iter()
            .map(|branch| (branch.name().to_owned(), BranchCursor::new(branch)))
            .collect();
        Self {
            context,
            next_entry: 0,
            entry_count,
            spec: branch.spec,
            cursors,
            failed: false,
        }
    }

    fn is_finished(&self) -> bool {
        self.failed || self.next_entry >= self.entry_count
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        if self.failed {
            return (0, Some(0));
        }
        let remaining = self.entry_count.saturating_sub(self.next_entry);
        let remaining = usize::try_from(remaining).unwrap_or(usize::MAX);
        if remaining == 0 {
            (0, Some(0))
        } else {
            (1, Some(remaining))
        }
    }

    fn advance_entries(&mut self, count: usize) -> Result<()> {
        if self.failed || count == 0 {
            return Ok(());
        }
        for (_, cursor) in &mut self.cursors {
            cursor.advance_entries(count)?;
        }
        let delta = u64::try_from(count).unwrap_or(u64::MAX);
        self.next_entry = self.next_entry.saturating_add(delta).min(self.entry_count);
        Ok(())
    }

    fn fail(&mut self, error: Error) -> Error {
        self.failed = true;
        error
    }

    fn next_object(&mut self) -> Result<DynamicObject> {
        let object = build_split_object_from_cursors(&self.spec, &mut self.cursors, &self.context)?;
        self.next_entry = self.next_entry.saturating_add(1);
        Ok(object)
    }
}

impl Iterator for ObjectBranchIter {
    type Item = Result<DynamicObject>;

    fn next(&mut self) -> Option<Self::Item> {
        match &mut self.inner {
            ObjectBranchIterInner::Direct(cursor) => {
                if cursor.is_finished() {
                    return None;
                }
                match cursor.next_object() {
                    Ok(value) => Some(Ok(value)),
                    Err(error) => Some(Err(cursor.fail(error))),
                }
            }
            ObjectBranchIterInner::Split(iter) => {
                if iter.is_finished() {
                    return None;
                }
                match iter.next_object() {
                    Ok(value) => Some(Ok(value)),
                    Err(error) => Some(Err(iter.fail(error))),
                }
            }
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        match &self.inner {
            ObjectBranchIterInner::Direct(cursor) => cursor.size_hint(),
            ObjectBranchIterInner::Split(iter) => iter.size_hint(),
        }
    }

    fn nth(&mut self, n: usize) -> Option<Self::Item> {
        match &mut self.inner {
            ObjectBranchIterInner::Direct(cursor) => {
                if cursor.is_finished() {
                    return None;
                }
                if let Err(error) = cursor.advance_entries(n) {
                    return Some(Err(cursor.fail(error)));
                }
                self.next()
            }
            ObjectBranchIterInner::Split(iter) => {
                if iter.is_finished() {
                    return None;
                }
                if let Err(error) = iter.advance_entries(n) {
                    return Some(Err(iter.fail(error)));
                }
                self.next()
            }
        }
    }
}

#[derive(Debug)]
pub(crate) struct BranchCursor {
    branch: Branch,
    next_entry: u64,
    current_basket: usize,
    loaded_basket: Option<LoadedBasket>,
    failed: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct BranchSnapshot {
    path: String,
    name: String,
    title: String,
    class_name: String,
    object_class_name: Option<String>,
    object_class_version: Option<i32>,
    kind: BranchSnapshotKind,
}

impl BranchSnapshot {
    pub(crate) fn into_branch(self, state: Rc<FileState>) -> Branch {
        Branch {
            state,
            path: self.path,
            name: self.name,
            title: self.title,
            class_name: self.class_name,
            object_class_name: self.object_class_name,
            object_class_version: self.object_class_version,
            kind: match &self.kind {
                BranchSnapshotKind::Primitive { primitive, len, .. } if *len == 1 => {
                    BranchKind::Primitive(*primitive)
                }
                BranchSnapshotKind::Primitive { primitive, len, .. } => BranchKind::FixedArray {
                    item: *primitive,
                    len: *len,
                },
                BranchSnapshotKind::Jagged {
                    primitive,
                    counter_name,
                    ..
                } => BranchKind::Jagged {
                    item: *primitive,
                    counter_name: counter_name.clone(),
                },
                BranchSnapshotKind::String { kind, .. } => BranchKind::String(*kind),
                BranchSnapshotKind::ClonesArray { .. } => BranchKind::ClonesArray,
                BranchSnapshotKind::Object { .. } => BranchKind::Object,
            },
            storage: match self.kind {
                BranchSnapshotKind::Primitive {
                    primitive,
                    len,
                    uses_offset_layout,
                    entry_count,
                    baskets,
                } => BranchStorage::Primitive(PrimitiveBranch {
                    primitive,
                    len,
                    uses_offset_layout,
                    entry_count,
                    baskets,
                }),
                BranchSnapshotKind::Jagged {
                    primitive,
                    counter_name,
                    entry_count,
                    baskets,
                } => BranchStorage::Jagged(JaggedBranch {
                    primitive,
                    counter_name,
                    entry_count,
                    baskets,
                }),
                BranchSnapshotKind::String {
                    kind,
                    entry_count,
                    baskets,
                } => BranchStorage::String(StringBranch {
                    kind,
                    entry_count,
                    baskets,
                }),
                BranchSnapshotKind::ClonesArray {
                    entry_count,
                    baskets,
                } => BranchStorage::ClonesArray(ClonesArrayBranch {
                    entry_count,
                    baskets,
                }),
                BranchSnapshotKind::Object {
                    entry_count,
                    baskets,
                } => BranchStorage::Object(ObjectBranch {
                    entry_count,
                    baskets,
                }),
            },
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) enum BranchSnapshotKind {
    Primitive {
        primitive: PrimitiveKind,
        len: usize,
        uses_offset_layout: bool,
        entry_count: u64,
        baskets: Vec<BasketMetadata>,
    },
    Jagged {
        primitive: PrimitiveKind,
        counter_name: String,
        entry_count: u64,
        baskets: Vec<BasketMetadata>,
    },
    String {
        kind: StringKind,
        entry_count: u64,
        baskets: Vec<BasketMetadata>,
    },
    ClonesArray {
        entry_count: u64,
        baskets: Vec<BasketMetadata>,
    },
    Object {
        entry_count: u64,
        baskets: Vec<BasketMetadata>,
    },
}

impl BranchCursor {
    pub(crate) fn new(branch: Branch) -> Self {
        Self {
            branch,
            next_entry: 0,
            current_basket: 0,
            loaded_basket: None,
            failed: false,
        }
    }

    pub(crate) fn from_entry(branch: Branch, next_entry: u64) -> Self {
        Self {
            branch,
            next_entry,
            current_basket: 0,
            loaded_basket: None,
            failed: false,
        }
    }

    fn is_finished(&self) -> bool {
        self.failed || self.next_entry >= self.branch.entry_count_internal()
    }

    pub(crate) fn fail(&mut self, error: Error) -> Error {
        self.failed = true;
        error
    }

    pub(crate) fn advance_entries(&mut self, count: usize) -> Result<()> {
        if self.failed || count == 0 {
            return Ok(());
        }

        let delta = u64::try_from(count).unwrap_or(u64::MAX);
        let target = self.next_entry.saturating_add(delta);
        self.seek_to_entry(target)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        if self.failed {
            return (0, Some(0));
        }

        let remaining = self
            .branch
            .entry_count_internal()
            .saturating_sub(self.next_entry);
        let remaining = usize::try_from(remaining).unwrap_or(usize::MAX);
        if remaining == 0 {
            (0, Some(0))
        } else {
            (1, Some(remaining))
        }
    }

    fn next_flat<T>(&mut self) -> Result<T>
    where
        T: BranchItem,
    {
        if self.branch.kind.is_string() {
            self.next_string_value(T::decode)
        } else {
            self.next_flat_value(T::decode)
        }
    }

    pub(crate) fn next_flat_bytes(&mut self) -> Result<Vec<u8>> {
        self.next_flat_value(|bytes| Ok(bytes.to_vec()))
    }

    fn next_flat_value<T>(&mut self, decode: impl FnOnce(&[u8]) -> Result<T>) -> Result<T> {
        let entry = self.next_entry;
        let basket_index = self.locate_basket(entry)?;
        self.ensure_basket_loaded(basket_index)?;

        let basket = self.branch.baskets()[basket_index].clone();
        let loaded = self
            .loaded_basket
            .as_ref()
            .expect("basket payload should be loaded");
        if let Some(layout) = loaded.offset_layout.as_ref() {
            let bytes = self.offset_layout_bytes(&basket, loaded, layout, entry)?;
            let width = self.branch.flat_item_width();
            if bytes.len() != width {
                return Err(Error::format(
                    FormatErrorKind::InvalidBasketLayout,
                    self.branch.basket_context(
                        basket_index,
                        basket.first_entry(),
                        basket.seek_key(),
                    ),
                ));
            }

            self.next_entry = self.next_entry.saturating_add(1);
            return decode(bytes);
        }

        let payload = &loaded.payload;
        let expected_bytes = usize::try_from(basket.entry_count())
            .ok()
            .and_then(|entries| entries.checked_mul(self.branch.flat_item_width()))
            .ok_or_else(|| {
                Error::format(
                    FormatErrorKind::InvalidBasketLayout,
                    self.branch.basket_context(
                        basket_index,
                        basket.first_entry(),
                        basket.seek_key(),
                    ),
                )
            })?;
        if payload.len() != expected_bytes {
            return Err(Error::format(
                FormatErrorKind::InvalidBasketLayout,
                self.branch
                    .basket_context(basket_index, basket.first_entry(), basket.seek_key()),
            ));
        }

        let local_entry = entry.saturating_sub(basket.first_entry());
        let width = self.branch.flat_item_width();
        let start = usize::try_from(local_entry)
            .ok()
            .and_then(|index| index.checked_mul(width))
            .ok_or_else(|| {
                Error::format(
                    FormatErrorKind::InvalidBasketLayout,
                    self.branch.basket_context(
                        basket_index,
                        basket.first_entry(),
                        basket.seek_key(),
                    ),
                )
            })?;
        let end = start.checked_add(width).ok_or_else(|| {
            Error::format(
                FormatErrorKind::InvalidBasketLayout,
                self.branch
                    .basket_context(basket_index, basket.first_entry(), basket.seek_key()),
            )
        })?;

        let bytes = payload.get(start..end).ok_or_else(|| {
            Error::format(
                FormatErrorKind::InvalidBasketLayout,
                self.branch
                    .basket_context(basket_index, basket.first_entry(), basket.seek_key()),
            )
        })?;

        self.next_entry = self.next_entry.saturating_add(1);
        decode(bytes)
    }

    pub(crate) fn next_string_bytes(&mut self) -> Result<Vec<u8>> {
        self.next_string_value(|bytes| Ok(bytes.to_vec()))
    }

    fn next_string_value<T>(&mut self, decode: impl FnOnce(&[u8]) -> Result<T>) -> Result<T> {
        let entry = self.next_entry;
        let basket_index = self.locate_basket(entry)?;
        self.ensure_basket_loaded(basket_index)?;

        let basket = self.branch.baskets()[basket_index].clone();
        let loaded = self
            .loaded_basket
            .as_ref()
            .expect("basket payload should be loaded");
        let layout = loaded.offset_layout.as_ref().ok_or_else(|| {
            Error::format(
                FormatErrorKind::InvalidBasketLayout,
                self.branch
                    .basket_context(basket_index, basket.first_entry(), basket.seek_key()),
            )
        })?;
        let bytes = self.offset_layout_bytes(&basket, loaded, layout, entry)?;
        let string_bytes = parse_root_string_bytes(bytes).map_err(|error| {
            error.with_context(self.branch.basket_context(
                basket_index,
                basket.first_entry(),
                basket.seek_key(),
            ))
        })?;

        self.next_entry = self.next_entry.saturating_add(1);
        decode(string_bytes).map_err(|error| {
            error.with_context(self.branch.basket_context(
                basket_index,
                basket.first_entry(),
                basket.seek_key(),
            ))
        })
    }

    fn next_jagged<T>(&mut self) -> Result<Vec<T>>
    where
        T: BranchItem,
    {
        self.next_jagged_value(|bytes, width| {
            if bytes.len() % width != 0 {
                return Err(Error::format(
                    FormatErrorKind::InvalidBasketLayout,
                    ErrorContext::default(),
                ));
            }

            bytes.chunks_exact(width).map(T::decode).collect()
        })
    }

    pub(crate) fn next_jagged_bytes(&mut self) -> Result<Vec<u8>> {
        self.next_jagged_value(|bytes, _width| Ok(bytes.to_vec()))
    }

    fn next_jagged_value<T>(
        &mut self,
        decode: impl FnOnce(&[u8], usize) -> Result<T>,
    ) -> Result<T> {
        let entry = self.next_entry;
        let basket_index = self.locate_basket(entry)?;
        self.ensure_basket_loaded(basket_index)?;

        let basket = self.branch.baskets()[basket_index].clone();
        let loaded = self
            .loaded_basket
            .as_ref()
            .expect("basket payload should be loaded");
        let layout = loaded.offset_layout.as_ref().ok_or_else(|| {
            Error::format(
                FormatErrorKind::InvalidBasketLayout,
                self.branch
                    .basket_context(basket_index, basket.first_entry(), basket.seek_key()),
            )
        })?;
        let bytes = self.offset_layout_bytes(&basket, loaded, layout, entry)?;
        let width = self.branch.jagged_item_width();
        let bytes = if bytes.len() % width == 0 {
            bytes
        } else if bytes
            .len()
            .checked_sub(1)
            .is_some_and(|len| len % width == 0)
        {
            &bytes[1..]
        } else {
            return Err(Error::format(
                FormatErrorKind::InvalidBasketLayout,
                self.branch
                    .basket_context(basket_index, basket.first_entry(), basket.seek_key()),
            ));
        };
        self.next_entry = self.next_entry.saturating_add(1);
        decode(bytes, width).map_err(|error| {
            error.with_context(self.branch.basket_context(
                basket_index,
                basket.first_entry(),
                basket.seek_key(),
            ))
        })
    }

    pub(crate) fn next_clones(&mut self) -> Result<ClonesArrayObject> {
        let entry = self.next_entry;
        let basket_index = self.locate_basket(entry)?;
        self.ensure_basket_loaded(basket_index)?;

        let basket = self.branch.baskets()[basket_index].clone();
        let loaded = self
            .loaded_basket
            .as_ref()
            .expect("basket payload should be loaded");
        let (bytes, entry_offset) = self.offset_layout_entry(&basket, loaded, entry)?;
        let registry = self.branch.state.streamer_registry()?;
        let basket_context =
            self.branch
                .basket_context(basket_index, basket.first_entry(), basket.seek_key());
        let (payload, payload_offset) =
            strip_clones_array_entry_prefix(bytes, entry_offset, basket_context.clone())?;
        let decoded = decode_dynamic_clones_array(
            payload,
            payload_offset,
            registry.as_ref(),
            Some(self.branch.state.as_ref()),
        )
        .map_err(|error| error.with_context(basket_context.clone()))?;

        self.next_entry = self.next_entry.saturating_add(1);
        Ok(ClonesArrayObject::new(
            decoded.name,
            decoded.element_class_name,
            decoded.element_class_version,
            decoded.items,
        ))
    }

    pub(crate) fn next_object(&mut self) -> Result<DynamicObject> {
        let entry = self.next_entry;
        let basket_index = self.locate_basket(entry)?;
        self.ensure_basket_loaded(basket_index)?;

        let basket = self.branch.baskets()[basket_index].clone();
        let loaded = self
            .loaded_basket
            .as_ref()
            .expect("basket payload should be loaded");
        let (bytes, entry_offset) = self.offset_layout_entry(&basket, loaded, entry)?;
        let basket_context =
            self.branch
                .basket_context(basket_index, basket.first_entry(), basket.seek_key());
        let object_class_name = self
            .branch
            .object_class_name
            .as_deref()
            .expect("object branches always carry an object class name");
        let decoded = self
            .decode_object_entry(
                bytes,
                entry_offset,
                object_class_name,
                basket_context.clone(),
            )
            .or_else(|_| {
                let version = i16::try_from(self.object_branch_version(object_class_name)?)
                    .unwrap_or(i16::MAX);
                let decoder_payload = if self.branch.class_name == "TBranchObject" {
                    let (payload, payload_offset) = strip_object_entry_prefix(
                        bytes,
                        entry_offset,
                        object_class_name,
                        basket_context.clone(),
                    )?;
                    (payload.to_vec(), payload_offset)
                } else {
                    (bytes.to_vec(), entry_offset)
                };
                self.branch
                    .state
                    .user_decoder(object_class_name, version)
                    .ok_or_else(|| {
                        unsupported_root_class_version(
                            object_class_name,
                            version,
                            self.branch.state.streamer_versions(object_class_name),
                            Some(self.branch.state.user_decoder_versions(object_class_name)),
                            basket_context.clone(),
                        )
                    })?
                    .decode_object(
                        decoder_payload.0.as_slice(),
                        &self.branch.name,
                        &self.branch.title,
                        decoder_payload.1,
                    )
            })
            .map_err(|error| error.with_context(basket_context.clone()))?;

        self.next_entry = self.next_entry.saturating_add(1);
        Ok(decoded)
    }

    pub(crate) fn next_stl_vector(&mut self) -> Result<Vec<DynamicValue>> {
        let entry = self.next_entry;
        let basket_index = self.locate_basket(entry)?;
        self.ensure_basket_loaded(basket_index)?;

        let basket = self.branch.baskets()[basket_index].clone();
        let loaded = self
            .loaded_basket
            .as_ref()
            .expect("basket payload should be loaded");
        let (bytes, entry_offset) = self.offset_layout_entry(&basket, loaded, entry)?;
        let basket_context =
            self.branch
                .basket_context(basket_index, basket.first_entry(), basket.seek_key());
        let type_name = self
            .branch
            .object_class_name
            .as_deref()
            .expect("STL vector branches always carry a declared type name");
        let registry = self.branch.state.streamer_registry()?;
        let value = decode_dynamic_stl_value(bytes, type_name, entry_offset, registry.as_ref())
            .map_err(|error| error.with_context(basket_context.clone()))?;

        self.next_entry = self.next_entry.saturating_add(1);
        value
            .as_vector()
            .map(|values| values.to_vec())
            .ok_or_else(|| Error::SchemaMismatch {
                expected: ExpectedType::Description("dynamic STL vector".to_owned()),
                found: FoundType::Description("non-vector dynamic value".to_owned()),
                context: Box::new(basket_context),
            })
    }

    fn decode_object_entry(
        &self,
        bytes: &[u8],
        entry_offset: u64,
        object_class_name: &str,
        basket_context: ErrorContext,
    ) -> Result<DynamicObject> {
        if self.branch.class_name == "TBranchObject" {
            let (payload, payload_offset) =
                strip_object_entry_prefix(bytes, entry_offset, object_class_name, basket_context)?;
            decode_dynamic_object(
                payload,
                object_class_name,
                &self.branch.name,
                &self.branch.title,
                payload_offset,
                self.branch.state.streamer_registry()?.as_ref(),
            )
        } else {
            decode_dynamic_branch_object_body(
                bytes,
                object_class_name,
                self.object_branch_version(object_class_name)?,
                &self.branch.name,
                &self.branch.title,
                entry_offset,
                self.branch.state.streamer_registry()?.as_ref(),
            )
        }
    }

    fn object_branch_version(&self, object_class_name: &str) -> Result<i32> {
        if let Some(version) = self.branch.object_class_version {
            return Ok(version);
        }
        self.branch
            .state
            .streamer_versions(object_class_name)
            .and_then(|versions| versions.last().copied().map(i32::from))
            .ok_or_else(|| {
                unsupported_root_class_version(
                    object_class_name,
                    1,
                    self.branch.state.streamer_versions(object_class_name),
                    Some(self.branch.state.user_decoder_versions(object_class_name)),
                    ErrorContext::default()
                        .with_object_path("Events")
                        .with_branch_path(self.branch.path.clone())
                        .with_class_name(object_class_name),
                )
            })
    }

    fn locate_basket(&mut self, entry: u64) -> Result<usize> {
        let basket_index = self.basket_index_for_entry(entry)?;
        if self.current_basket != basket_index {
            self.current_basket = basket_index;
        }
        if self
            .loaded_basket
            .as_ref()
            .is_some_and(|basket| basket.index != basket_index)
        {
            self.loaded_basket = None;
        }
        Ok(basket_index)
    }

    fn ensure_basket_loaded(&mut self, basket_index: usize) -> Result<()> {
        if self
            .loaded_basket
            .as_ref()
            .is_some_and(|basket| basket.index == basket_index)
        {
            return Ok(());
        }

        let basket = self.branch.baskets()[basket_index].clone();
        let context =
            self.branch
                .basket_context(basket_index, basket.first_entry(), basket.seek_key());

        let mut source = self.branch.state.source.borrow_mut();
        let record = read_basket_record(
            source.reader_mut(),
            basket.seek_key(),
            basket.compressed_bytes(),
        )
        .map_err(|error| error.with_context(context.clone()))?;

        if u64::from(record.nev_buf()) != basket.entry_count() {
            return Err(Error::format(FormatErrorKind::InvalidBasketLayout, context));
        }

        let offset_layout = if self.branch.storage.uses_offset_layout() {
            Some(parse_offset_layout(&record, basket.entry_count())?)
        } else {
            None
        };

        self.loaded_basket = Some(LoadedBasket {
            index: basket_index,
            key_len: record.key_len(),
            payload: record.payload().to_vec(),
            offset_layout,
        });
        Ok(())
    }

    fn offset_layout_bytes<'a>(
        &self,
        basket: &BasketMetadata,
        loaded: &'a LoadedBasket,
        layout: &OffsetLayout,
        entry: u64,
    ) -> Result<&'a [u8]> {
        let (bytes, _) = self.offset_layout_entry_with_layout(basket, loaded, layout, entry)?;
        Ok(bytes)
    }

    fn offset_layout_entry<'a>(
        &self,
        basket: &BasketMetadata,
        loaded: &'a LoadedBasket,
        entry: u64,
    ) -> Result<(&'a [u8], u64)> {
        let layout = loaded.offset_layout.as_ref().ok_or_else(|| {
            Error::format(
                FormatErrorKind::InvalidBasketLayout,
                self.branch
                    .basket_context(loaded.index, basket.first_entry(), basket.seek_key()),
            )
        })?;
        self.offset_layout_entry_with_layout(basket, loaded, layout, entry)
    }

    fn offset_layout_entry_with_layout<'a>(
        &self,
        basket: &BasketMetadata,
        loaded: &'a LoadedBasket,
        layout: &OffsetLayout,
        entry: u64,
    ) -> Result<(&'a [u8], u64)> {
        let local_entry =
            usize::try_from(entry.saturating_sub(basket.first_entry())).map_err(|_| {
                Error::format(
                    FormatErrorKind::InvalidBasketLayout,
                    self.branch.basket_context(
                        loaded.index,
                        basket.first_entry(),
                        basket.seek_key(),
                    ),
                )
            })?;
        let start_abs = layout.offsets.get(local_entry).copied().ok_or_else(|| {
            Error::format(
                FormatErrorKind::InvalidBasketLayout,
                self.branch
                    .basket_context(loaded.index, basket.first_entry(), basket.seek_key()),
            )
        })?;
        let end_abs = layout
            .offsets
            .get(local_entry + 1)
            .copied()
            .filter(|offset| *offset != 0)
            .unwrap_or(
                u32::from(loaded.key_len) + u32::try_from(layout.data_end).unwrap_or(u32::MAX),
            );
        let start = start_abs
            .checked_sub(u32::from(loaded.key_len))
            .ok_or_else(|| {
                Error::format(
                    FormatErrorKind::InvalidBasketLayout,
                    self.branch.basket_context(
                        loaded.index,
                        basket.first_entry(),
                        basket.seek_key(),
                    ),
                )
            })?;
        let end = end_abs
            .checked_sub(u32::from(loaded.key_len))
            .ok_or_else(|| {
                Error::format(
                    FormatErrorKind::InvalidBasketLayout,
                    self.branch.basket_context(
                        loaded.index,
                        basket.first_entry(),
                        basket.seek_key(),
                    ),
                )
            })?;
        let start = usize::try_from(start).map_err(|_| {
            Error::format(
                FormatErrorKind::InvalidBasketLayout,
                self.branch
                    .basket_context(loaded.index, basket.first_entry(), basket.seek_key()),
            )
        })?;
        let end = usize::try_from(end).map_err(|_| {
            Error::format(
                FormatErrorKind::InvalidBasketLayout,
                self.branch
                    .basket_context(loaded.index, basket.first_entry(), basket.seek_key()),
            )
        })?;
        if end < start || end > layout.data_end {
            return Err(Error::format(
                FormatErrorKind::InvalidBasketLayout,
                self.branch
                    .basket_context(loaded.index, basket.first_entry(), basket.seek_key()),
            ));
        }

        let bytes = loaded.payload.get(start..end).ok_or_else(|| {
            Error::format(
                FormatErrorKind::InvalidBasketLayout,
                self.branch
                    .basket_context(loaded.index, basket.first_entry(), basket.seek_key()),
            )
        })?;
        let entry_offset = basket
            .seek_key()
            .saturating_add(u64::from(loaded.key_len))
            .saturating_add(u64::try_from(start).unwrap_or(u64::MAX));
        Ok((bytes, entry_offset))
    }

    fn seek_to_entry(&mut self, entry: u64) -> Result<()> {
        let entry_count = self.branch.entry_count_internal();
        let target = entry.min(entry_count);
        self.next_entry = target;

        if target >= entry_count {
            self.current_basket = self.branch.baskets().len();
            self.loaded_basket = None;
            return Ok(());
        }

        let basket_index = self.basket_index_for_entry(target)?;
        self.current_basket = basket_index;
        if self
            .loaded_basket
            .as_ref()
            .is_some_and(|basket| basket.index != basket_index)
        {
            self.loaded_basket = None;
        }

        Ok(())
    }

    fn basket_index_for_entry(&self, entry: u64) -> Result<usize> {
        let baskets = self.branch.baskets();
        let basket_index = baskets.partition_point(|basket| basket.end_entry() <= entry);
        let Some(basket) = baskets.get(basket_index) else {
            return Err(Error::format(
                FormatErrorKind::InvalidBasketLayout,
                self.branch.context(),
            ));
        };

        if entry < basket.first_entry() {
            return Err(Error::format(
                FormatErrorKind::InvalidBasketLayout,
                self.branch
                    .basket_context(basket_index, basket.first_entry(), basket.seek_key()),
            ));
        }

        Ok(basket_index)
    }
}

/// Marker trait for types that can be read from a supported branch.
pub trait BranchItem: private::Sealed + Sized {
    #[doc(hidden)]
    fn root_type_name() -> &'static str;

    #[doc(hidden)]
    fn len() -> usize;

    #[doc(hidden)]
    fn expected_type() -> ExpectedType;

    #[doc(hidden)]
    fn decode(bytes: &[u8]) -> Result<Self>;

    #[doc(hidden)]
    fn is_string() -> bool {
        false
    }
}

/// Structured metadata describing the logical shape of a branch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BranchKind {
    /// One primitive value per entry.
    Primitive(PrimitiveKind),
    /// A fixed-size primitive array per entry.
    FixedArray { item: PrimitiveKind, len: usize },
    /// A count-based variable-length primitive array per entry.
    Jagged {
        item: PrimitiveKind,
        counter_name: String,
    },
    /// A supported ROOT string branch.
    String(StringKind),
    /// A `TClonesArray` object branch.
    ClonesArray,
    /// A supported unsplit schema-described object branch.
    Object,
}

#[derive(Clone, Debug)]
pub(crate) struct BranchHeader {
    path: String,
    name: String,
    title: String,
    class_name: String,
}

impl BranchHeader {
    pub(crate) fn new(path: String, name: String, title: String, class_name: String) -> Self {
        Self {
            path,
            name,
            title,
            class_name,
        }
    }
}

fn branch_name_matches_lookup(candidate: &str, lookup: &str) -> bool {
    let Some(prefix_len) = candidate.len().checked_sub(lookup.len() + 1) else {
        return false;
    };

    candidate.ends_with(lookup) && candidate.as_bytes()[prefix_len] == b'.'
}

pub(crate) fn open_state(path: PathBuf) -> Result<Rc<FileState>> {
    FileState::open(path)
}

impl BranchKind {
    fn fixed_len(&self) -> Option<usize> {
        match self {
            Self::FixedArray { len, .. } => Some(*len),
            _ => None,
        }
    }

    fn counter_name(&self) -> Option<&str> {
        match self {
            Self::Jagged { counter_name, .. } => Some(counter_name.as_str()),
            _ => None,
        }
    }

    fn type_name(&self) -> &'static str {
        match self {
            Self::Primitive(item) | Self::FixedArray { item, .. } | Self::Jagged { item, .. } => {
                item.type_name()
            }
            Self::String(kind) => kind.type_name(),
            Self::ClonesArray => "TClonesArray",
            Self::Object => "ROOT object",
        }
    }

    fn leaf_class_name(&self) -> &'static str {
        match self {
            Self::Primitive(item) | Self::FixedArray { item, .. } | Self::Jagged { item, .. } => {
                item.leaf_class_name()
            }
            Self::String(kind) => kind.leaf_class_name(),
            Self::ClonesArray => "TLeafObject",
            Self::Object => "TLeafElement",
        }
    }

    fn is_flat(&self) -> bool {
        matches!(self, Self::Primitive(_) | Self::FixedArray { .. })
    }

    fn is_jagged(&self) -> bool {
        matches!(self, Self::Jagged { .. })
    }

    fn is_string(&self) -> bool {
        matches!(self, Self::String(_))
    }

    fn is_clones_array(&self) -> bool {
        matches!(self, Self::ClonesArray)
    }

    fn is_object(&self) -> bool {
        matches!(self, Self::Object)
    }
}

#[derive(Clone, Debug)]
enum BranchStorage {
    Primitive(PrimitiveBranch),
    Jagged(JaggedBranch),
    String(StringBranch),
    ClonesArray(ClonesArrayBranch),
    Object(ObjectBranch),
    SplitObject(SplitObjectBranch),
}

impl BranchStorage {
    fn primitive(&self) -> Option<PrimitiveKind> {
        match self {
            Self::Primitive(branch) => Some(branch.primitive),
            Self::Jagged(branch) => Some(branch.primitive),
            Self::String(_) | Self::ClonesArray(_) | Self::Object(_) | Self::SplitObject(_) => None,
        }
    }

    fn entry_count(&self) -> u64 {
        match self {
            Self::Primitive(branch) => branch.entry_count,
            Self::Jagged(branch) => branch.entry_count,
            Self::String(branch) => branch.entry_count,
            Self::ClonesArray(branch) => branch.entry_count,
            Self::Object(branch) => branch.entry_count,
            Self::SplitObject(branch) => branch.entry_count(),
        }
    }

    fn baskets(&self) -> &[BasketMetadata] {
        match self {
            Self::Primitive(branch) => &branch.baskets,
            Self::Jagged(branch) => &branch.baskets,
            Self::String(branch) => &branch.baskets,
            Self::ClonesArray(branch) => &branch.baskets,
            Self::Object(branch) => &branch.baskets,
            Self::SplitObject(_) => &[],
        }
    }

    fn storage_len(&self) -> usize {
        match self {
            Self::Primitive(branch) => branch.len,
            Self::Jagged(_)
            | Self::String(_)
            | Self::ClonesArray(_)
            | Self::Object(_)
            | Self::SplitObject(_) => 1,
        }
    }

    fn uses_offset_layout(&self) -> bool {
        matches!(
            self,
            Self::Primitive(PrimitiveBranch {
                uses_offset_layout: true,
                ..
            }) | Self::Jagged(_)
                | Self::String(_)
                | Self::ClonesArray(_)
                | Self::Object(_)
                | Self::SplitObject(_)
        )
    }
}

#[derive(Clone, Debug)]
struct PrimitiveBranch {
    primitive: PrimitiveKind,
    len: usize,
    uses_offset_layout: bool,
    entry_count: u64,
    baskets: Vec<BasketMetadata>,
}

#[derive(Clone, Debug)]
struct JaggedBranch {
    primitive: PrimitiveKind,
    counter_name: String,
    entry_count: u64,
    baskets: Vec<BasketMetadata>,
}

#[derive(Clone, Debug)]
struct StringBranch {
    kind: StringKind,
    entry_count: u64,
    baskets: Vec<BasketMetadata>,
}

#[derive(Clone, Debug)]
struct ClonesArrayBranch {
    entry_count: u64,
    baskets: Vec<BasketMetadata>,
}

#[derive(Clone, Debug)]
struct ObjectBranch {
    entry_count: u64,
    baskets: Vec<BasketMetadata>,
}

#[derive(Clone, Debug)]
struct SplitObjectBranch {
    spec: SplitObjectSpec,
    leaves: Vec<Branch>,
}

impl SplitObjectBranch {
    fn entry_count(&self) -> u64 {
        self.leaves
            .first()
            .map(Branch::entry_count_internal)
            .unwrap_or_default()
    }
}

/// Supported ROOT string encodings exposed through the read API.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StringKind {
    CString,
    TString,
}

/// Supported primitive scalar element types exposed through the read API.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrimitiveKind {
    Int8,
    UInt8,
    Int16,
    UInt16,
    Int32,
    UInt32,
    Int64,
    UInt64,
    Bool,
    Float32,
    Float64,
}

impl PrimitiveKind {
    pub(crate) fn type_name(self) -> &'static str {
        match self {
            Self::Int8 => "Char_t",
            Self::UInt8 => "UChar_t",
            Self::Int16 => "Short_t",
            Self::UInt16 => "UShort_t",
            Self::Int32 => "Int_t",
            Self::UInt32 => "UInt_t",
            Self::Int64 => "Long64_t",
            Self::UInt64 => "ULong64_t",
            Self::Bool => "Bool_t",
            Self::Float32 => "Float_t",
            Self::Float64 => "Double_t",
        }
    }

    pub(crate) fn leaf_class_name(self) -> &'static str {
        match self {
            Self::Int8 | Self::UInt8 => "TLeafB",
            Self::Int16 | Self::UInt16 => "TLeafS",
            Self::Int32 | Self::UInt32 => "TLeafI",
            Self::Int64 | Self::UInt64 => "TLeafL",
            Self::Bool => "TLeafO",
            Self::Float32 => "TLeafF",
            Self::Float64 => "TLeafD",
        }
    }

    pub(crate) fn byte_width(self) -> usize {
        match self {
            Self::Int8 | Self::UInt8 | Self::Bool => 1,
            Self::Int16 | Self::UInt16 => 2,
            Self::Int32 | Self::UInt32 | Self::Float32 => 4,
            Self::Int64 | Self::UInt64 | Self::Float64 => 8,
        }
    }
}

impl StringKind {
    pub(crate) fn type_name(self) -> &'static str {
        match self {
            Self::CString => "Char_t",
            Self::TString => "TString",
        }
    }

    pub(crate) fn leaf_class_name(self) -> &'static str {
        match self {
            Self::CString => "TLeafC",
            Self::TString => "TLeafElement",
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct BasketMetadata {
    seek_key: u64,
    compressed_bytes: u32,
    first_entry: u64,
    entry_count: u64,
}

impl BasketMetadata {
    pub(crate) fn new(
        seek_key: u64,
        compressed_bytes: u32,
        first_entry: u64,
        entry_count: u64,
    ) -> Self {
        Self {
            seek_key,
            compressed_bytes,
            first_entry,
            entry_count,
        }
    }

    pub(crate) fn seek_key(&self) -> u64 {
        self.seek_key
    }

    pub(crate) fn compressed_bytes(&self) -> u32 {
        self.compressed_bytes
    }

    pub(crate) fn first_entry(&self) -> u64 {
        self.first_entry
    }

    pub(crate) fn entry_count(&self) -> u64 {
        self.entry_count
    }

    pub(crate) fn end_entry(&self) -> u64 {
        self.first_entry.saturating_add(self.entry_count)
    }
}

#[derive(Debug)]
struct LoadedBasket {
    index: usize,
    key_len: u16,
    payload: Vec<u8>,
    offset_layout: Option<OffsetLayout>,
}

#[derive(Clone, Debug)]
struct OffsetLayout {
    data_end: usize,
    offsets: Vec<u32>,
}

fn parse_offset_layout(record: &BasketRecord, entry_count: u64) -> Result<OffsetLayout> {
    let key_len = usize::from(record.key_len());
    let last = usize::try_from(record.last()).map_err(|_| {
        Error::format(
            FormatErrorKind::InvalidBasketLayout,
            ErrorContext::default(),
        )
    })?;
    if last < key_len {
        return Err(Error::format(
            FormatErrorKind::InvalidBasketLayout,
            ErrorContext::default(),
        ));
    }

    let payload = record.payload();
    let expected_offset_count = entry_count.checked_add(1).ok_or_else(|| {
        Error::format(
            FormatErrorKind::InvalidBasketLayout,
            ErrorContext::default(),
        )
    })?;
    let offset_count = usize::try_from(expected_offset_count).map_err(|_| {
        Error::format(
            FormatErrorKind::InvalidBasketLayout,
            ErrorContext::default(),
        )
    })?;
    let trailer_len = 4_usize
        .checked_add(offset_count.saturating_mul(4))
        .ok_or_else(|| {
            Error::format(
                FormatErrorKind::InvalidBasketLayout,
                ErrorContext::default(),
            )
        })?;
    let parse_trailer = |data_end: usize| -> Result<OffsetLayout> {
        if payload.len() != data_end + trailer_len {
            return Err(Error::format(
                FormatErrorKind::InvalidBasketLayout,
                ErrorContext::default(),
            ));
        }

        let count = read_u32(payload, data_end)?;
        if u64::from(count) != expected_offset_count {
            return Err(Error::format(
                FormatErrorKind::InvalidBasketLayout,
                ErrorContext::default(),
            ));
        }

        let mut offsets = Vec::with_capacity(offset_count);
        let mut position = data_end + 4;
        for _ in 0..offset_count {
            offsets.push(read_u32(payload, position)?);
            position += 4;
        }

        Ok(OffsetLayout { data_end, offsets })
    };

    parse_trailer(last - key_len).or_else(|_| {
        payload
            .len()
            .checked_sub(trailer_len)
            .ok_or_else(|| {
                Error::format(
                    FormatErrorKind::InvalidBasketLayout,
                    ErrorContext::default(),
                )
            })
            .and_then(parse_trailer)
    })
}

fn read_basket_compression_flag<R>(reader: &mut R, offset: u64) -> Result<bool>
where
    R: Read + Seek + ?Sized,
{
    let mut header = [0_u8; 16];
    reader
        .seek(SeekFrom::Start(offset))
        .map_err(|source| Error::io(source, ErrorContext::default().with_offset(offset)))?;
    reader
        .read_exact(&mut header)
        .map_err(|source| match source.kind() {
            std::io::ErrorKind::UnexpectedEof => Error::format(
                FormatErrorKind::Truncated {
                    section: "TBasket key header",
                },
                ErrorContext::default().with_offset(offset),
            ),
            _ => Error::io(source, ErrorContext::default().with_offset(offset)),
        })?;

    let nbytes = u32::from_be_bytes(header[0..4].try_into().unwrap());
    let objlen = u32::from_be_bytes(header[6..10].try_into().unwrap());
    let key_len = u16::from_be_bytes(header[14..16].try_into().unwrap());

    if nbytes < u32::from(key_len) {
        return Err(Error::format(
            FormatErrorKind::InvalidLength {
                field: "TBasket::fNbytes",
                value: i64::from(nbytes),
            },
            ErrorContext::default().with_offset(offset),
        ));
    }

    Ok(objlen > nbytes - u32::from(key_len))
}

fn read_u32(bytes: &[u8], offset: usize) -> Result<u32> {
    let slice = bytes.get(offset..offset + 4).ok_or_else(|| {
        Error::format(
            FormatErrorKind::InvalidBasketLayout,
            ErrorContext::default(),
        )
    })?;
    let mut array = [0_u8; 4];
    array.copy_from_slice(slice);
    Ok(u32::from_be_bytes(array))
}

fn parse_root_string_bytes(bytes: &[u8]) -> Result<&[u8]> {
    if bytes.is_empty() {
        return Ok(bytes);
    }

    let len_char = *bytes.first().ok_or_else(|| {
        Error::format(
            FormatErrorKind::InvalidBasketLayout,
            ErrorContext::default(),
        )
    })?;
    if len_char < u8::MAX {
        let len = usize::from(len_char);
        let end = 1usize.checked_add(len).ok_or_else(|| {
            Error::format(
                FormatErrorKind::InvalidBasketLayout,
                ErrorContext::default(),
            )
        })?;
        let string = bytes.get(1..end).ok_or_else(|| {
            Error::format(
                FormatErrorKind::InvalidBasketLayout,
                ErrorContext::default(),
            )
        })?;
        if end != bytes.len() {
            return Err(Error::format(
                FormatErrorKind::InvalidBasketLayout,
                ErrorContext::default(),
            ));
        }
        return Ok(string);
    }

    let len = usize::try_from(read_u32(bytes, 1)?).map_err(|_| {
        Error::format(
            FormatErrorKind::InvalidBasketLayout,
            ErrorContext::default(),
        )
    })?;
    let start = 5usize;
    let end = start.checked_add(len).ok_or_else(|| {
        Error::format(
            FormatErrorKind::InvalidBasketLayout,
            ErrorContext::default(),
        )
    })?;
    let string = bytes.get(start..end).ok_or_else(|| {
        Error::format(
            FormatErrorKind::InvalidBasketLayout,
            ErrorContext::default(),
        )
    })?;
    if end != bytes.len() {
        return Err(Error::format(
            FormatErrorKind::InvalidBasketLayout,
            ErrorContext::default(),
        ));
    }
    Ok(string)
}

fn build_split_object_from_cursors(
    spec: &SplitObjectSpec,
    cursors: &mut [(String, BranchCursor)],
    context: &ErrorContext,
) -> Result<DynamicObject> {
    let mut dynamic_fields = Vec::with_capacity(spec.fields().len());
    for field in spec.fields() {
        match field {
            SplitFieldSpec::Leaf { name, branch_name } => {
                let (_, cursor) = cursors
                    .iter_mut()
                    .find(|(cursor_name, _)| cursor_name == branch_name)
                    .ok_or_else(|| Error::MissingPath {
                        path: branch_name.clone(),
                        context: Box::new(context.clone()),
                    })?;
                dynamic_fields.push(DynamicField::new(
                    name.clone(),
                    "",
                    split_cursor_value(cursor)?,
                ));
            }
            SplitFieldSpec::ObjectArray { name, object } => {
                let items = build_split_object_array_from_cursors(object, cursors, context)?;
                dynamic_fields.push(DynamicField::new(
                    name.clone(),
                    "",
                    DynamicValue::from(items),
                ));
            }
            SplitFieldSpec::Object { name, object } => {
                dynamic_fields.push(DynamicField::new(
                    name.clone(),
                    "",
                    DynamicValue::from(build_split_object_from_cursors(object, cursors, context)?),
                ));
            }
        }
    }

    Ok(DynamicObject::new(
        spec.class_name().to_owned(),
        spec.name().to_owned(),
        spec.title().to_owned(),
        dynamic_fields,
    ))
}

fn build_split_object_array_from_cursors(
    spec: &SplitObjectSpec,
    cursors: &mut [(String, BranchCursor)],
    context: &ErrorContext,
) -> Result<Vec<DynamicValue>> {
    let columns = build_split_object_array_columns(spec, cursors, context)?;
    let len = columns.first().map_or(0, SplitArrayColumn::len);
    if columns.iter().any(|column| column.len() != len) {
        return Err(Error::SchemaMismatch {
            expected: ExpectedType::Description(
                "matching split object-array field lengths".to_owned(),
            ),
            found: FoundType::Description("mismatched split object-array field lengths".to_owned()),
            context: Box::new(context.clone()),
        });
    }

    let mut items = Vec::with_capacity(len);
    for index in 0..len {
        let mut fields = Vec::with_capacity(columns.len());
        for column in &columns {
            fields.push(column.field_at(index));
        }
        items.push(DynamicValue::from(DynamicObject::new(
            spec.class_name().to_owned(),
            String::new(),
            String::new(),
            fields,
        )));
    }
    Ok(items)
}

fn build_split_object_array_columns(
    spec: &SplitObjectSpec,
    cursors: &mut [(String, BranchCursor)],
    context: &ErrorContext,
) -> Result<Vec<SplitArrayColumn>> {
    let mut columns = Vec::with_capacity(spec.fields().len());
    for field in spec.fields() {
        match field {
            SplitFieldSpec::Leaf { name, branch_name } => {
                let (_, cursor) = cursors
                    .iter_mut()
                    .find(|(cursor_name, _)| cursor_name == branch_name)
                    .ok_or_else(|| Error::MissingPath {
                        path: branch_name.clone(),
                        context: Box::new(context.clone()),
                    })?;
                let value = split_cursor_value(cursor)?;
                let DynamicValue::Array(values) = value else {
                    return Err(Error::SchemaMismatch {
                        expected: ExpectedType::Description("split object-array leaf".to_owned()),
                        found: cursor.branch.found_type(),
                        context: Box::new(cursor.branch.context()),
                    });
                };
                columns.push(SplitArrayColumn::Values {
                    name: name.clone(),
                    values,
                });
            }
            SplitFieldSpec::ObjectArray { name, object } => {
                let items = build_split_object_array_from_cursors(object, cursors, context)?;
                columns.push(SplitArrayColumn::Values {
                    name: name.clone(),
                    values: items,
                });
            }
            SplitFieldSpec::Object { name, object } => {
                let items = build_split_object_array_columns(object, cursors, context)?;
                columns.push(SplitArrayColumn::Objects {
                    name: name.clone(),
                    class_name: object.class_name().to_owned(),
                    columns: items,
                });
            }
        }
    }
    Ok(columns)
}

enum SplitArrayColumn {
    Values {
        name: String,
        values: Vec<DynamicValue>,
    },
    Objects {
        name: String,
        class_name: String,
        columns: Vec<SplitArrayColumn>,
    },
}

impl SplitArrayColumn {
    fn len(&self) -> usize {
        match self {
            Self::Values { values, .. } => values.len(),
            Self::Objects { columns, .. } => columns.first().map_or(0, Self::len),
        }
    }

    fn field_at(&self, index: usize) -> DynamicField {
        match self {
            Self::Values { name, values } => {
                DynamicField::new(name.clone(), "", values[index].clone())
            }
            Self::Objects {
                name,
                class_name,
                columns,
            } => {
                let fields = columns
                    .iter()
                    .map(|column| column.field_at(index))
                    .collect();
                DynamicField::new(
                    name.clone(),
                    "",
                    DynamicValue::from(DynamicObject::new(
                        class_name.clone(),
                        String::new(),
                        String::new(),
                        fields,
                    )),
                )
            }
        }
    }
}

fn split_cursor_value(cursor: &mut BranchCursor) -> Result<DynamicValue> {
    match &cursor.branch.kind {
        BranchKind::Primitive(_) => primitive_branch_value(cursor),
        BranchKind::FixedArray { len, .. } => fixed_array_branch_value(cursor, *len),
        BranchKind::Jagged { .. } => jagged_branch_value(cursor),
        BranchKind::String(_) => string_branch_value(cursor),
        BranchKind::Object if cursor.branch.is_stl_vector() => {
            Ok(DynamicValue::stl_vector(cursor.next_stl_vector()?))
        }
        BranchKind::ClonesArray | BranchKind::Object => Err(Error::SchemaMismatch {
            expected: ExpectedType::Description("split object leaf".to_owned()),
            found: cursor.branch.found_type(),
            context: Box::new(cursor.branch.context()),
        }),
    }
}

fn primitive_branch_value(cursor: &mut BranchCursor) -> Result<DynamicValue> {
    let bytes = cursor.next_flat_bytes()?;
    primitive_bytes_to_dynamic(cursor.branch.type_name(), &bytes)
}

fn fixed_array_branch_value(cursor: &mut BranchCursor, len: usize) -> Result<DynamicValue> {
    let bytes = cursor.next_flat_bytes()?;
    let width = primitive_byte_width(cursor.branch.type_name())?;
    let values = bytes
        .chunks_exact(width)
        .take(len)
        .map(|chunk| primitive_bytes_to_dynamic(cursor.branch.type_name(), chunk))
        .collect::<Result<Vec<_>>>()?;
    Ok(DynamicValue::from(values))
}

fn jagged_branch_value(cursor: &mut BranchCursor) -> Result<DynamicValue> {
    let bytes = cursor.next_jagged_bytes()?;
    let width = cursor.branch.jagged_item_width();
    if bytes.len() % width != 0 {
        return Err(Error::format(
            FormatErrorKind::InvalidBasketLayout,
            cursor.branch.context(),
        ));
    }
    let values = bytes
        .chunks_exact(width)
        .map(|chunk| primitive_bytes_to_dynamic(cursor.branch.type_name(), chunk))
        .collect::<Result<Vec<_>>>()?;
    Ok(DynamicValue::from(values))
}

fn string_branch_value(cursor: &mut BranchCursor) -> Result<DynamicValue> {
    let bytes = cursor.next_string_bytes()?;
    Ok(DynamicValue::from(String::from_utf8(bytes).map_err(
        |_| Error::format(FormatErrorKind::InvalidUtf8, cursor.branch.context()),
    )?))
}

fn primitive_bytes_to_dynamic(type_name: &str, bytes: &[u8]) -> Result<DynamicValue> {
    Ok(match type_name {
        "Char_t" => DynamicValue::from(decode_i8(bytes)),
        "UChar_t" => DynamicValue::from(decode_u8(bytes)),
        "Short_t" => DynamicValue::from(decode_i16(bytes)),
        "UShort_t" => DynamicValue::from(decode_u16(bytes)),
        "Int_t" => DynamicValue::from(decode_i32(bytes)),
        "UInt_t" => DynamicValue::from(decode_u32(bytes)),
        "Long64_t" => DynamicValue::from(decode_i64(bytes)),
        "ULong64_t" => DynamicValue::from(decode_u64(bytes)),
        "Bool_t" => DynamicValue::from(decode_u8(bytes) != 0),
        "Float_t" => DynamicValue::from(decode_f32(bytes)),
        "Double_t" => DynamicValue::from(decode_f64(bytes)),
        other => {
            return Err(Error::SchemaMismatch {
                expected: ExpectedType::Description("supported primitive split field".to_owned()),
                found: FoundType::Primitive(other.to_owned()),
                context: Box::new(ErrorContext::default()),
            });
        }
    })
}

fn primitive_byte_width(type_name: &str) -> Result<usize> {
    Ok(match type_name {
        "Char_t" | "UChar_t" | "Bool_t" => 1,
        "Short_t" | "UShort_t" => 2,
        "Int_t" | "UInt_t" | "Float_t" => 4,
        "Long64_t" | "ULong64_t" | "Double_t" => 8,
        other => {
            return Err(Error::SchemaMismatch {
                expected: ExpectedType::Description("supported primitive split field".to_owned()),
                found: FoundType::Primitive(other.to_owned()),
                context: Box::new(ErrorContext::default()),
            });
        }
    })
}

fn strip_object_entry_prefix<'a>(
    bytes: &'a [u8],
    offset: u64,
    expected_class_name: &str,
    context: ErrorContext,
) -> Result<(&'a [u8], u64)> {
    if bytes.len() >= 4 {
        let mut header = [0_u8; 4];
        header.copy_from_slice(&bytes[..4]);
        if u32::from_be_bytes(header) & 0x4000_0000 != 0 {
            return Ok((bytes, offset));
        }
    }

    let mut cursor = ObjectCursor::new(bytes, offset);
    let class_name = cursor.read_tstring("TBranchObject basket payload", true, context.clone())?;
    if class_name != expected_class_name {
        return Err(Error::Unsupported {
            kind: crate::UnsupportedKind::BranchShape {
                description: format!(
                    "object branch entry uses unsupported class prefix `{class_name}`"
                ),
            },
            context: Box::new(context),
        });
    }

    if cursor.remaining_bytes().first().copied() == Some(0) {
        cursor.skip(1, "TBranchObject basket payload", context.clone())?;
    }

    Ok((cursor.remaining_bytes(), cursor.offset()))
}

fn strip_clones_array_entry_prefix(
    bytes: &[u8],
    offset: u64,
    context: ErrorContext,
) -> Result<(&[u8], u64)> {
    strip_object_entry_prefix(bytes, offset, "TClonesArray", context)
}

fn decode_i8(bytes: &[u8]) -> i8 {
    bytes[0] as i8
}

fn decode_u8(bytes: &[u8]) -> u8 {
    bytes[0]
}

fn decode_i16(bytes: &[u8]) -> i16 {
    let mut array = [0_u8; 2];
    array.copy_from_slice(bytes);
    i16::from_be_bytes(array)
}

fn decode_u16(bytes: &[u8]) -> u16 {
    let mut array = [0_u8; 2];
    array.copy_from_slice(bytes);
    u16::from_be_bytes(array)
}

fn decode_i32(bytes: &[u8]) -> i32 {
    let mut array = [0_u8; 4];
    array.copy_from_slice(bytes);
    i32::from_be_bytes(array)
}

fn decode_u32(bytes: &[u8]) -> u32 {
    let mut array = [0_u8; 4];
    array.copy_from_slice(bytes);
    u32::from_be_bytes(array)
}

fn decode_f32(bytes: &[u8]) -> f32 {
    f32::from_bits(decode_u32(bytes))
}

fn decode_i64(bytes: &[u8]) -> i64 {
    let mut array = [0_u8; 8];
    array.copy_from_slice(bytes);
    i64::from_be_bytes(array)
}

fn decode_u64(bytes: &[u8]) -> u64 {
    let mut array = [0_u8; 8];
    array.copy_from_slice(bytes);
    u64::from_be_bytes(array)
}

fn decode_f64(bytes: &[u8]) -> f64 {
    let mut array = [0_u8; 8];
    array.copy_from_slice(bytes);
    f64::from_bits(u64::from_be_bytes(array))
}

fn decode_bool(bytes: &[u8]) -> bool {
    bytes[0] != 0
}

macro_rules! impl_branch_item {
    ($ty:ty, $root_type:literal, $width:expr, $decoder:ident) => {
        impl private::Sealed for $ty {}

        impl BranchItem for $ty {
            fn root_type_name() -> &'static str {
                $root_type
            }

            fn len() -> usize {
                1
            }

            fn expected_type() -> ExpectedType {
                ExpectedType::Rust(stringify!($ty))
            }

            fn decode(bytes: &[u8]) -> Result<Self> {
                Ok($decoder(bytes))
            }
        }

        impl<const N: usize> private::Sealed for [$ty; N] {}

        impl<const N: usize> BranchItem for [$ty; N] {
            fn root_type_name() -> &'static str {
                $root_type
            }

            fn len() -> usize {
                N
            }

            fn expected_type() -> ExpectedType {
                ExpectedType::Description(format!("[{}; {N}]", stringify!($ty)))
            }

            fn decode(bytes: &[u8]) -> Result<Self> {
                Ok(array::from_fn(|index| {
                    let start = index * $width;
                    let end = start + $width;
                    $decoder(&bytes[start..end])
                }))
            }
        }
    };
}

impl_branch_item!(i8, "Char_t", 1, decode_i8);
impl_branch_item!(u8, "UChar_t", 1, decode_u8);
impl_branch_item!(i16, "Short_t", 2, decode_i16);
impl_branch_item!(u16, "UShort_t", 2, decode_u16);
impl_branch_item!(i32, "Int_t", 4, decode_i32);
impl_branch_item!(u32, "UInt_t", 4, decode_u32);
impl_branch_item!(i64, "Long64_t", 8, decode_i64);
impl_branch_item!(u64, "ULong64_t", 8, decode_u64);
impl_branch_item!(bool, "Bool_t", 1, decode_bool);
impl_branch_item!(f32, "Float_t", 4, decode_f32);
impl_branch_item!(f64, "Double_t", 8, decode_f64);

impl private::Sealed for String {}

impl BranchItem for String {
    fn root_type_name() -> &'static str {
        "Char_t"
    }

    fn len() -> usize {
        1
    }

    fn expected_type() -> ExpectedType {
        ExpectedType::Rust("String")
    }

    fn decode(bytes: &[u8]) -> Result<Self> {
        String::from_utf8(bytes.to_vec())
            .map_err(|_| Error::format(FormatErrorKind::InvalidUtf8, ErrorContext::default()))
    }

    fn is_string() -> bool {
        true
    }
}

mod private {
    pub trait Sealed {}
}
