use std::array;
use std::io::{Read, Seek, SeekFrom};
use std::marker::PhantomData;
use std::path::PathBuf;
use std::rc::Rc;
#[cfg(feature = "rayon")]
use std::sync::Arc;

use crate::error::unsupported_root_class_version;
use crate::file::FileState;
use crate::layout::{build_split_layout_object, layout_objects_into_dynamic};
use crate::raw::key::{BasketRecord, read_basket_record};
use crate::rootio::payload::ObjectCursor;
use crate::selection::Selection;
use crate::value::dynamic::{
    decode_dynamic_branch_object_body, decode_dynamic_clones_array, decode_dynamic_object,
    decode_dynamic_stl_value,
};
use crate::value::{ClonesArrayObject, CollectionObject};
use crate::{DynamicObject, DynamicValue, FromDynamicObject};
use crate::{Error, ErrorContext, ExpectedType, FormatErrorKind, FoundType, Result};

mod branch;
mod read;
pub mod write;
pub use branch::{
    Branch, BranchItem, BranchIter, BranchKind, ClonesBranchIter, JaggedBranchIter,
    ObjectBranchIter, PrimitiveKind, StringKind,
};
use branch::{
    decode_f32, decode_f64, decode_i8, decode_i16, decode_i32, decode_i64, decode_u8, decode_u16,
    decode_u32, decode_u64,
};
pub use read::Tree;
pub use write::{Jagged, JaggedBranchType, TreeBranchType, TreeEntry, TreeWriter, jagged};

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
            layout_objects_into_dynamic(decoded.items),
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

#[derive(Clone, Debug)]
pub(crate) enum BranchStorage {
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
pub(crate) struct PrimitiveBranch {
    primitive: PrimitiveKind,
    len: usize,
    uses_offset_layout: bool,
    entry_count: u64,
    baskets: Vec<BasketMetadata>,
}

#[derive(Clone, Debug)]
pub(crate) struct JaggedBranch {
    primitive: PrimitiveKind,
    counter_name: String,
    entry_count: u64,
    baskets: Vec<BasketMetadata>,
}

#[derive(Clone, Debug)]
pub(crate) struct StringBranch {
    kind: StringKind,
    entry_count: u64,
    baskets: Vec<BasketMetadata>,
}

#[derive(Clone, Debug)]
pub(crate) struct ClonesArrayBranch {
    entry_count: u64,
    baskets: Vec<BasketMetadata>,
}

#[derive(Clone, Debug)]
pub(crate) struct ObjectBranch {
    entry_count: u64,
    baskets: Vec<BasketMetadata>,
}

#[derive(Clone, Debug)]
pub(crate) struct SplitObjectBranch {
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
    build_split_layout_object(spec, context, &mut |branch_name| {
        let (_, cursor) = cursors
            .iter_mut()
            .find(|(cursor_name, _)| cursor_name == branch_name)
            .ok_or_else(|| Error::MissingPath {
                path: branch_name.to_owned(),
                context: Box::new(context.clone()),
            })?;
        split_cursor_value(cursor)
    })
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
