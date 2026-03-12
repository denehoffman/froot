use std::array;
use std::marker::PhantomData;
use std::rc::Rc;

use crate::file::FileState;
use crate::raw::key::read_object_record;
use crate::{Error, ErrorContext, ExpectedType, FormatErrorKind, FoundType, Result};

/// Metadata for a decoded `TTree`.
///
/// This initial tree surface exposes tree metadata together with lazy
/// iteration over flat primitive branches and fixed-size primitive arrays.
#[derive(Clone, Debug)]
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

/// Metadata and read access for a decoded flat primitive `TBranch`.
#[derive(Clone, Debug)]
pub struct Branch {
    state: Rc<FileState>,
    path: String,
    name: String,
    title: String,
    class_name: String,
    kind: BranchKind,
}

impl Branch {
    pub(crate) fn from_primitive(
        state: Rc<FileState>,
        header: BranchHeader,
        primitive: PrimitiveKind,
        len: usize,
        entry_count: u64,
        baskets: Vec<BasketMetadata>,
    ) -> Self {
        Self {
            state,
            path: header.path,
            name: header.name,
            title: header.title,
            class_name: header.class_name,
            kind: BranchKind::Primitive(PrimitiveBranch {
                primitive,
                len,
                entry_count,
                baskets,
            }),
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
    pub fn leaf_class_name(&self) -> &'static str {
        self.kind.primitive().leaf_class_name()
    }

    /// Returns the ROOT primitive type name.
    #[must_use]
    pub fn type_name(&self) -> &'static str {
        self.kind.primitive().type_name()
    }

    /// Returns the fixed array length for array-valued branches.
    ///
    /// Scalar branches return `None`.
    #[must_use]
    pub fn fixed_len(&self) -> Option<usize> {
        let len = self.kind.len();
        (len > 1).then_some(len)
    }

    /// Returns a lazy iterator over a flat primitive branch.
    ///
    /// Supported item types are `i32`, `u32`, `f32`, `f64`, and fixed-size
    /// arrays of those types such as `[i32; 2]`.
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
        self.validate_item::<T>()?;
        Ok(BranchIter::new(self.clone()))
    }

    fn validate_item<T>(&self) -> Result<()>
    where
        T: BranchItem,
    {
        if self.type_name() == T::root_type_name() && self.kind.len() == T::len() {
            return Ok(());
        }

        Err(Error::SchemaMismatch {
            expected: T::expected_type(),
            found: self.found_type(),
            context: Box::new(self.context()),
        })
    }

    fn found_type(&self) -> FoundType {
        let len = self.kind.len();
        if len == 1 {
            FoundType::Primitive(self.type_name().to_owned())
        } else {
            FoundType::Primitive(format!("{}[{len}]", self.type_name()))
        }
    }

    fn primitive(&self) -> PrimitiveKind {
        self.kind.primitive()
    }

    fn len(&self) -> usize {
        self.kind.len()
    }

    fn entry_count_internal(&self) -> u64 {
        self.kind.entry_count()
    }

    fn baskets(&self) -> &[BasketMetadata] {
        self.kind.baskets()
    }

    fn item_width(&self) -> usize {
        self.len().saturating_mul(self.primitive().byte_width())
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
}

/// Lazy iterator over values from a single ROOT branch.
#[derive(Debug)]
pub struct BranchIter<T> {
    branch: Branch,
    next_entry: u64,
    current_basket: usize,
    loaded_basket: Option<LoadedBasket>,
    failed: bool,
    marker: PhantomData<T>,
}

impl<T> BranchIter<T> {
    fn new(branch: Branch) -> Self {
        Self {
            branch,
            next_entry: 0,
            current_basket: 0,
            loaded_basket: None,
            failed: false,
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
        if self.failed || self.next_entry >= self.branch.entry_count_internal() {
            return None;
        }

        match self.read_next() {
            Ok(value) => Some(Ok(value)),
            Err(error) => {
                self.failed = true;
                Some(Err(error))
            }
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let remaining = self
            .branch
            .entry_count_internal()
            .saturating_sub(self.next_entry);
        let remaining = usize::try_from(remaining).unwrap_or(usize::MAX);
        (remaining, Some(remaining))
    }
}

impl<T> BranchIter<T>
where
    T: BranchItem,
{
    fn read_next(&mut self) -> Result<T> {
        let entry = self.next_entry;
        let basket_index = self.locate_basket(entry)?;
        self.ensure_basket_loaded(basket_index)?;

        let basket = self.branch.baskets()[basket_index].clone();
        let payload = &self
            .loaded_basket
            .as_ref()
            .expect("basket payload should be loaded")
            .payload;
        let local_entry = entry.saturating_sub(basket.first_entry());
        let width = self.branch.item_width();
        let start = usize::try_from(local_entry)
            .ok()
            .and_then(|index| index.checked_mul(width))
            .ok_or_else(|| {
                Error::format(
                    FormatErrorKind::InvalidBasketLayout,
                    self.branch
                        .basket_context(basket_index, basket.first_entry(), basket.seek_key()),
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
        Ok(T::decode(bytes))
    }

    fn locate_basket(&mut self, entry: u64) -> Result<usize> {
        while self.current_basket < self.branch.baskets().len() {
            let basket = &self.branch.baskets()[self.current_basket];
            if entry < basket.first_entry() {
                return Err(Error::format(
                    FormatErrorKind::InvalidBasketLayout,
                    self.branch.basket_context(
                        self.current_basket,
                        basket.first_entry(),
                        basket.seek_key(),
                    ),
                ));
            }
            if entry < basket.end_entry() {
                return Ok(self.current_basket);
            }
            self.current_basket += 1;
            self.loaded_basket = None;
        }

        Err(Error::format(
            FormatErrorKind::InvalidBasketLayout,
            self.branch.context(),
        ))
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
        let context = self
            .branch
            .basket_context(basket_index, basket.first_entry(), basket.seek_key());
        let expected_bytes = usize::try_from(basket.entry_count())
            .ok()
            .and_then(|entries| entries.checked_mul(self.branch.item_width()))
            .ok_or_else(|| Error::format(FormatErrorKind::InvalidBasketLayout, context.clone()))?;

        let mut source = self.branch.state.source.borrow_mut();
        let (raw_key, payload) = read_object_record(
            source.reader_mut(),
            basket.seek_key(),
            basket.compressed_bytes(),
        )
        .map_err(|error| error.with_context(context.clone()))?;

        if raw_key.class_name() != "TBasket" || payload.len() != expected_bytes {
            return Err(Error::format(FormatErrorKind::InvalidBasketLayout, context));
        }

        self.loaded_basket = Some(LoadedBasket {
            index: basket_index,
            payload,
        });
        Ok(())
    }
}

/// Marker trait for types that can be read from a flat primitive branch.
pub trait BranchItem: private::Sealed + Sized {
    #[doc(hidden)]
    fn root_type_name() -> &'static str;

    #[doc(hidden)]
    fn len() -> usize;

    #[doc(hidden)]
    fn expected_type() -> ExpectedType;

    #[doc(hidden)]
    fn decode(bytes: &[u8]) -> Self;
}

#[derive(Clone, Debug)]
enum BranchKind {
    Primitive(PrimitiveBranch),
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

impl BranchKind {
    fn primitive(&self) -> PrimitiveKind {
        match self {
            Self::Primitive(branch) => branch.primitive,
        }
    }

    fn len(&self) -> usize {
        match self {
            Self::Primitive(branch) => branch.len,
        }
    }

    fn entry_count(&self) -> u64 {
        match self {
            Self::Primitive(branch) => branch.entry_count,
        }
    }

    fn baskets(&self) -> &[BasketMetadata] {
        match self {
            Self::Primitive(branch) => &branch.baskets,
        }
    }
}

#[derive(Clone, Debug)]
struct PrimitiveBranch {
    primitive: PrimitiveKind,
    len: usize,
    entry_count: u64,
    baskets: Vec<BasketMetadata>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PrimitiveKind {
    Int32,
    UInt32,
    Float32,
    Float64,
}

impl PrimitiveKind {
    pub(crate) fn type_name(self) -> &'static str {
        match self {
            Self::Int32 => "Int_t",
            Self::UInt32 => "UInt_t",
            Self::Float32 => "Float_t",
            Self::Float64 => "Double_t",
        }
    }

    pub(crate) fn leaf_class_name(self) -> &'static str {
        match self {
            Self::Int32 | Self::UInt32 => "TLeafI",
            Self::Float32 => "TLeafF",
            Self::Float64 => "TLeafD",
        }
    }

    fn byte_width(self) -> usize {
        match self {
            Self::Int32 | Self::UInt32 | Self::Float32 => 4,
            Self::Float64 => 8,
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
    payload: Vec<u8>,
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

fn decode_f64(bytes: &[u8]) -> f64 {
    let mut array = [0_u8; 8];
    array.copy_from_slice(bytes);
    f64::from_bits(u64::from_be_bytes(array))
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

            fn decode(bytes: &[u8]) -> Self {
                $decoder(bytes)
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

            fn decode(bytes: &[u8]) -> Self {
                array::from_fn(|index| {
                    let start = index * $width;
                    let end = start + $width;
                    $decoder(&bytes[start..end])
                })
            }
        }
    };
}

impl_branch_item!(i32, "Int_t", 4, decode_i32);
impl_branch_item!(u32, "UInt_t", 4, decode_u32);
impl_branch_item!(f32, "Float_t", 4, decode_f32);
impl_branch_item!(f64, "Double_t", 8, decode_f64);

mod private {
    pub trait Sealed {}
}
