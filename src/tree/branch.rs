use super::*;

/// Metadata and read access for a decoded supported `TBranch`.
#[derive(Clone, Debug)]
pub struct Branch {
    pub(crate) state: Rc<FileState>,
    pub(crate) path: String,
    pub(crate) name: String,
    pub(crate) title: String,
    pub(crate) class_name: String,
    pub(crate) object_class_name: Option<String>,
    pub(crate) object_class_version: Option<i32>,
    pub(crate) kind: BranchKind,
    pub(crate) storage: BranchStorage,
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
    /// let tree = file.read::<froot::Tree>("Events")?;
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
    /// let tree = file.read::<froot::Tree>("Events")?;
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
    /// let tree = file.read::<froot::Tree>("Events")?;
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
    /// let tree = file.read::<froot::Tree>("Events")?;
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

    pub(crate) fn found_type(&self) -> FoundType {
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

    pub(crate) fn entry_count_internal(&self) -> u64 {
        self.storage.entry_count()
    }

    pub(crate) fn baskets(&self) -> &[BasketMetadata] {
        self.storage.baskets()
    }

    pub(crate) fn flat_item_width(&self) -> usize {
        self.storage.storage_len().saturating_mul(
            self.storage
                .primitive()
                .expect("flat item width is only defined for primitive branches")
                .byte_width(),
        )
    }

    pub(crate) fn jagged_item_width(&self) -> usize {
        self.storage
            .primitive()
            .expect("jagged item width is only defined for primitive branches")
            .byte_width()
    }

    pub(crate) fn context(&self) -> ErrorContext {
        let mut context = self.state.path_context();
        context.branch_path = Some(self.path.clone());
        context.object_path = self
            .path
            .rsplit_once('/')
            .map(|(object_path, _)| object_path.to_owned());
        context
    }

    pub(crate) fn basket_context(&self, basket: usize, entry: u64, offset: u64) -> ErrorContext {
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

impl BranchKind {
    pub(crate) fn fixed_len(&self) -> Option<usize> {
        match self {
            Self::FixedArray { len, .. } => Some(*len),
            _ => None,
        }
    }

    pub(crate) fn counter_name(&self) -> Option<&str> {
        match self {
            Self::Jagged { counter_name, .. } => Some(counter_name.as_str()),
            _ => None,
        }
    }

    pub(crate) fn type_name(&self) -> &'static str {
        match self {
            Self::Primitive(item) | Self::FixedArray { item, .. } | Self::Jagged { item, .. } => {
                item.type_name()
            }
            Self::String(kind) => kind.type_name(),
            Self::ClonesArray => "TClonesArray",
            Self::Object => "ROOT object",
        }
    }

    pub(crate) fn leaf_class_name(&self) -> &'static str {
        match self {
            Self::Primitive(item) | Self::FixedArray { item, .. } | Self::Jagged { item, .. } => {
                item.leaf_class_name()
            }
            Self::String(kind) => kind.leaf_class_name(),
            Self::ClonesArray => "TLeafObject",
            Self::Object => "TLeafElement",
        }
    }

    pub(crate) fn is_flat(&self) -> bool {
        matches!(self, Self::Primitive(_) | Self::FixedArray { .. })
    }

    pub(crate) fn is_jagged(&self) -> bool {
        matches!(self, Self::Jagged { .. })
    }

    pub(crate) fn is_string(&self) -> bool {
        matches!(self, Self::String(_))
    }

    pub(crate) fn is_clones_array(&self) -> bool {
        matches!(self, Self::ClonesArray)
    }

    pub(crate) fn is_object(&self) -> bool {
        matches!(self, Self::Object)
    }
}

/// Supported ROOT string encodings exposed through the read API.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StringKind {
    CString,
    TString,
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

pub(crate) fn decode_i8(bytes: &[u8]) -> i8 {
    bytes[0] as i8
}

pub(crate) fn decode_u8(bytes: &[u8]) -> u8 {
    bytes[0]
}

pub(crate) fn decode_i16(bytes: &[u8]) -> i16 {
    let mut array = [0_u8; 2];
    array.copy_from_slice(bytes);
    i16::from_be_bytes(array)
}

pub(crate) fn decode_u16(bytes: &[u8]) -> u16 {
    let mut array = [0_u8; 2];
    array.copy_from_slice(bytes);
    u16::from_be_bytes(array)
}

pub(crate) fn decode_i32(bytes: &[u8]) -> i32 {
    let mut array = [0_u8; 4];
    array.copy_from_slice(bytes);
    i32::from_be_bytes(array)
}

pub(crate) fn decode_u32(bytes: &[u8]) -> u32 {
    let mut array = [0_u8; 4];
    array.copy_from_slice(bytes);
    u32::from_be_bytes(array)
}

pub(crate) fn decode_f32(bytes: &[u8]) -> f32 {
    f32::from_bits(decode_u32(bytes))
}

pub(crate) fn decode_i64(bytes: &[u8]) -> i64 {
    let mut array = [0_u8; 8];
    array.copy_from_slice(bytes);
    i64::from_be_bytes(array)
}

pub(crate) fn decode_u64(bytes: &[u8]) -> u64 {
    let mut array = [0_u8; 8];
    array.copy_from_slice(bytes);
    u64::from_be_bytes(array)
}

pub(crate) fn decode_f64(bytes: &[u8]) -> f64 {
    let mut array = [0_u8; 8];
    array.copy_from_slice(bytes);
    f64::from_bits(u64::from_be_bytes(array))
}

pub(crate) fn decode_bool(bytes: &[u8]) -> bool {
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
