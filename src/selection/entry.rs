use crate::dynamic::DynamicValue;
use crate::layout::build_split_layout_object;
use crate::tree::{BranchItem, PrimitiveKind, SplitObjectSpec};
use crate::value::ClonesArrayObject;
use crate::{DynamicObject, FromDynamicObject};
use crate::{Error, ErrorContext, ExpectedType, FormatErrorKind, FoundType, Result};
use std::any::Any;
use std::fmt;

/// Owned projected row returned by [`crate::Selection`].
///
/// Entries only contain the branches named in the originating selection.
/// Flat values and strings are decoded on demand by [`Entry::get`].
/// Variable-length primitive branches can be accessed with
/// [`Entry::get_slice`], object branches with [`Entry::get_object`], and
/// `TClonesArray` object branches with [`Entry::get_clones`]. STL vector
/// branches can be accessed with [`Entry::get_vec`].
#[derive(Debug)]
pub struct Entry {
    pub(super) entry_index: u64,
    pub(super) context: ErrorContext,
    pub(super) fields: Vec<EntryField>,
}

impl Entry {
    /// Returns the zero-based entry index within the tree.
    #[must_use]
    pub fn entry_index(&self) -> u64 {
        self.entry_index
    }

    /// Decodes a selected branch value by name.
    ///
    /// Only branches included in the originating selection can be retrieved.
    /// Supported output types include numeric primitives, fixed-size arrays,
    /// and `String` for supported ROOT string branches.
    ///
    /// ```no_run
    /// let file = froot::File::open("data.root")?;
    /// let tree = file.read::<froot::Tree>("Events")?;
    /// let mut rows = tree.select(["px", "arr"])?;
    /// let first = rows.next().unwrap()?;
    ///
    /// let px: f32 = first.get("px")?;
    /// let arr: [i32; 2] = first.get("arr")?;
    /// # let _ = (px, arr);
    /// # Ok::<(), froot::Error>(())
    /// ```
    pub fn get<T>(&self, name: &str) -> Result<T>
    where
        T: BranchItem,
    {
        let field = self.find_field(name)?;

        match &field.value {
            EntryFieldValue::Flat(bytes)
                if field.type_name == T::root_type_name()
                    && field.layout == FieldLayout::Flat(T::len()) =>
            {
                T::decode(bytes).map_err(|error| error.with_context(field.context.clone()))
            }
            EntryFieldValue::String(bytes)
                if field.layout == FieldLayout::String && T::is_string() =>
            {
                T::decode(bytes).map_err(|error| error.with_context(field.context.clone()))
            }
            _ => Err(self.get_mismatch(field, T::expected_type())),
        }
    }

    /// Borrows a selected variable-length primitive branch by name.
    ///
    /// This accessor is intended for count-based jagged primitive branches
    /// selected through [`crate::Tree::select`].
    ///
    /// ```no_run
    /// let file = froot::File::open("data.root")?;
    /// let tree = file.read::<froot::Tree>("Events")?;
    /// let mut rows = tree.select(["tracks_pt"])?;
    /// let first = rows.next().unwrap()?;
    ///
    /// let tracks_pt: &[f32] = first.get_slice("tracks_pt")?;
    /// # let _ = tracks_pt;
    /// # Ok::<(), froot::Error>(())
    /// ```
    pub fn get_slice<T>(&self, name: &str) -> Result<&[T]>
    where
        T: SliceItem,
    {
        let field = self.find_field(name)?;

        match &field.value {
            EntryFieldValue::Jagged(values) if field.type_name == T::root_type_name() => values
                .as_slice::<T>()
                .ok_or_else(|| self.schema_mismatch(field, T::expected_type())),
            _ => Err(self.get_slice_mismatch(field, T::expected_type())),
        }
    }

    /// Decodes a selected STL vector branch into a `Vec` by name.
    ///
    /// This accessor is intended for supported ROOT `std::vector<T>` tree
    /// branches selected through [`crate::Tree::select`].
    pub fn get_vec<T>(&self, name: &str) -> Result<Vec<T>>
    where
        T: crate::dynamic::DynamicFieldValue,
    {
        let field = self.find_field(name)?;

        match &field.value {
            EntryFieldValue::Vector(values) if field.layout == FieldLayout::Vector => values
                .iter()
                .map(|value| {
                    T::decode(value).ok_or_else(|| {
                        self.schema_mismatch(
                            field,
                            ExpectedType::Description(format!("Vec<{}>", T::expected_type())),
                        )
                    })
                })
                .collect(),
            _ => Err(self.get_vec_mismatch(
                field,
                ExpectedType::Description(format!("Vec<{}>", T::expected_type())),
            )),
        }
    }

    /// Returns a selected `TClonesArray` object branch by name.
    pub fn get_clones(&self, name: &str) -> Result<&ClonesArrayObject> {
        let field = self.find_field(name)?;

        match &field.value {
            EntryFieldValue::ClonesArray(object) if field.layout == FieldLayout::ClonesArray => {
                Ok(object)
            }
            _ => Err(self.get_clones_mismatch(field)),
        }
    }

    /// Returns typed values from a selected `TClonesArray` object branch.
    ///
    /// ```no_run
    /// struct Hit {
    ///     count: i32,
    /// }
    ///
    /// impl froot::FromDynamicObject for Hit {
    ///     fn from_dynamic_object(object: &froot::DynamicObject) -> froot::Result<Self> {
    ///         Ok(Self {
    ///             count: object.get("count")?,
    ///         })
    ///     }
    /// }
    ///
    /// let file = froot::File::open("data.root")?;
    /// let tree = file.read::<froot::Tree>("Events")?;
    /// let entry = tree.select(["hits"])?.next().transpose()?.unwrap();
    /// let hits = entry.cast_clones::<Hit>("hits")?;
    /// # let _ = hits;
    /// # Ok::<(), froot::Error>(())
    /// ```
    pub fn cast_clones<T>(&self, name: &str) -> Result<Vec<T>>
    where
        T: FromDynamicObject,
    {
        self.get_clones(name)?.cast_items::<T>()
    }

    /// Returns a selected supported object branch by name.
    pub fn get_object(&self, name: &str) -> Result<&DynamicObject> {
        let field = self.find_field(name)?;

        match &field.value {
            EntryFieldValue::Object(object) if field.layout == FieldLayout::Object => Ok(object),
            _ => Err(self.get_object_mismatch(field)),
        }
    }

    /// Returns a typed value from a selected supported object branch.
    ///
    /// ```no_run
    /// struct Particle {
    ///     pt: f64,
    /// }
    ///
    /// impl froot::FromDynamicObject for Particle {
    ///     fn from_dynamic_object(object: &froot::DynamicObject) -> froot::Result<Self> {
    ///         Ok(Self {
    ///             pt: object.get("pt")?,
    ///         })
    ///     }
    /// }
    ///
    /// let file = froot::File::open("data.root")?;
    /// let tree = file.read::<froot::Tree>("Events")?;
    /// let entry = tree.select(["FinalState"])?.next().transpose()?.unwrap();
    /// let particle = entry.cast_object::<Particle>("FinalState")?;
    /// # let _ = particle;
    /// # Ok::<(), froot::Error>(())
    /// ```
    pub fn cast_object<T>(&self, name: &str) -> Result<T>
    where
        T: FromDynamicObject,
    {
        self.get_object(name)?.cast::<T>()
    }

    fn find_field(&self, name: &str) -> Result<&EntryField> {
        self.fields
            .iter()
            .find(|field| field.name == name)
            .ok_or_else(|| Error::MissingPath {
                path: name.to_owned(),
                context: Box::new(self.context.clone()),
            })
    }

    fn schema_mismatch(&self, field: &EntryField, expected: ExpectedType) -> Error {
        let mut context = field.context.clone();
        context.entry = Some(self.entry_index);
        Error::SchemaMismatch {
            expected,
            found: found_type(&field.type_name, field.layout),
            context: Box::new(context),
        }
    }

    fn get_mismatch(&self, field: &EntryField, expected: ExpectedType) -> Error {
        match field.layout {
            FieldLayout::Jagged => self.schema_mismatch(
                field,
                ExpectedType::Description("slice via Entry::get_slice(...)".to_owned()),
            ),
            FieldLayout::Vector => self.schema_mismatch(
                field,
                ExpectedType::Description("Vec via Entry::get_vec(...)".to_owned()),
            ),
            FieldLayout::ClonesArray => self.schema_mismatch(
                field,
                ExpectedType::Description("TClonesArray via Entry::get_clones(...)".to_owned()),
            ),
            FieldLayout::Object => self.schema_mismatch(
                field,
                ExpectedType::Description("ROOT object via Entry::get_object(...)".to_owned()),
            ),
            _ => self.schema_mismatch(field, expected),
        }
    }

    fn get_slice_mismatch(&self, field: &EntryField, expected: ExpectedType) -> Error {
        match field.layout {
            FieldLayout::Flat(_) | FieldLayout::String => self.schema_mismatch(
                field,
                ExpectedType::Description("scalar value via Entry::get(...)".to_owned()),
            ),
            FieldLayout::Vector => self.schema_mismatch(
                field,
                ExpectedType::Description("Vec via Entry::get_vec(...)".to_owned()),
            ),
            FieldLayout::ClonesArray => self.schema_mismatch(
                field,
                ExpectedType::Description("TClonesArray via Entry::get_clones(...)".to_owned()),
            ),
            FieldLayout::Object => self.schema_mismatch(
                field,
                ExpectedType::Description("ROOT object via Entry::get_object(...)".to_owned()),
            ),
            FieldLayout::Jagged => self.schema_mismatch(field, expected),
        }
    }

    fn get_vec_mismatch(&self, field: &EntryField, expected: ExpectedType) -> Error {
        match field.layout {
            FieldLayout::Flat(_) | FieldLayout::String => self.schema_mismatch(
                field,
                ExpectedType::Description("scalar value via Entry::get(...)".to_owned()),
            ),
            FieldLayout::Jagged => self.schema_mismatch(
                field,
                ExpectedType::Description("slice via Entry::get_slice(...)".to_owned()),
            ),
            FieldLayout::ClonesArray => self.schema_mismatch(
                field,
                ExpectedType::Description("TClonesArray via Entry::get_clones(...)".to_owned()),
            ),
            FieldLayout::Object => self.schema_mismatch(
                field,
                ExpectedType::Description("ROOT object via Entry::get_object(...)".to_owned()),
            ),
            FieldLayout::Vector => self.schema_mismatch(field, expected),
        }
    }

    fn get_object_mismatch(&self, field: &EntryField) -> Error {
        match field.layout {
            FieldLayout::ClonesArray => self.schema_mismatch(
                field,
                ExpectedType::Description("TClonesArray via Entry::get_clones(...)".to_owned()),
            ),
            FieldLayout::Vector => self.schema_mismatch(
                field,
                ExpectedType::Description("Vec via Entry::get_vec(...)".to_owned()),
            ),
            FieldLayout::Jagged => self.schema_mismatch(
                field,
                ExpectedType::Description("slice via Entry::get_slice(...)".to_owned()),
            ),
            FieldLayout::Flat(_) | FieldLayout::String => self.schema_mismatch(
                field,
                ExpectedType::Description("scalar value via Entry::get(...)".to_owned()),
            ),
            FieldLayout::Object => {
                self.schema_mismatch(field, ExpectedType::Description("ROOT object".to_owned()))
            }
        }
    }

    fn get_clones_mismatch(&self, field: &EntryField) -> Error {
        match field.layout {
            FieldLayout::Object => self.schema_mismatch(
                field,
                ExpectedType::Description("ROOT object via Entry::get_object(...)".to_owned()),
            ),
            FieldLayout::Vector => self.schema_mismatch(
                field,
                ExpectedType::Description("Vec via Entry::get_vec(...)".to_owned()),
            ),
            FieldLayout::Jagged => self.schema_mismatch(
                field,
                ExpectedType::Description("slice via Entry::get_slice(...)".to_owned()),
            ),
            FieldLayout::Flat(_) | FieldLayout::String => self.schema_mismatch(
                field,
                ExpectedType::Description("scalar value via Entry::get(...)".to_owned()),
            ),
            FieldLayout::ClonesArray => {
                self.schema_mismatch(field, ExpectedType::Description("TClonesArray".to_owned()))
            }
        }
    }
}

#[derive(Debug)]
pub(super) struct EntryField {
    pub(super) name: String,
    pub(super) type_name: String,
    pub(super) layout: FieldLayout,
    pub(super) context: ErrorContext,
    pub(super) value: EntryFieldValue,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FieldLayout {
    Flat(usize),
    Jagged,
    String,
    Vector,
    ClonesArray,
    Object,
}

#[derive(Debug)]
pub(super) enum EntryFieldValue {
    Flat(Vec<u8>),
    Jagged(JaggedValues),
    String(Vec<u8>),
    Vector(Vec<DynamicValue>),
    ClonesArray(ClonesArrayObject),
    Object(DynamicObject),
}

pub(super) fn decode_jagged_values(primitive: PrimitiveKind, bytes: Vec<u8>) -> JaggedValues {
    match primitive {
        PrimitiveKind::Int8 => {
            JaggedValues::new(bytes.into_iter().map(|value| value as i8).collect())
        }
        PrimitiveKind::UInt8 => JaggedValues::new(bytes),
        PrimitiveKind::Int16 => JaggedValues::new(bytes.chunks_exact(2).map(decode_i16).collect()),
        PrimitiveKind::UInt16 => JaggedValues::new(bytes.chunks_exact(2).map(decode_u16).collect()),
        PrimitiveKind::Int32 => JaggedValues::new(bytes.chunks_exact(4).map(decode_i32).collect()),
        PrimitiveKind::UInt32 => JaggedValues::new(bytes.chunks_exact(4).map(decode_u32).collect()),
        PrimitiveKind::Int64 => JaggedValues::new(bytes.chunks_exact(8).map(decode_i64).collect()),
        PrimitiveKind::UInt64 => JaggedValues::new(bytes.chunks_exact(8).map(decode_u64).collect()),
        PrimitiveKind::Bool => {
            JaggedValues::new(bytes.into_iter().map(|value| value != 0).collect())
        }
        PrimitiveKind::Float32 => {
            JaggedValues::new(bytes.chunks_exact(4).map(decode_f32).collect())
        }
        PrimitiveKind::Float64 => {
            JaggedValues::new(bytes.chunks_exact(8).map(decode_f64).collect())
        }
    }
}

fn found_type(type_name: &str, layout: FieldLayout) -> FoundType {
    match layout {
        FieldLayout::Flat(1) => FoundType::Primitive(type_name.to_owned()),
        FieldLayout::Flat(len) => FoundType::Primitive(format!("{type_name}[{len}]")),
        FieldLayout::Jagged => FoundType::Primitive(format!("{type_name}[]")),
        FieldLayout::String => FoundType::Description("ROOT string".to_owned()),
        FieldLayout::Vector => FoundType::Description(format!("{type_name} STL vector")),
        FieldLayout::ClonesArray => FoundType::Description("TClonesArray".to_owned()),
        FieldLayout::Object => FoundType::RootClass(type_name.to_owned()),
    }
}

pub(super) fn build_split_object(
    spec: &SplitObjectSpec,
    fields: &[EntryField],
    context: &ErrorContext,
) -> Result<DynamicObject> {
    build_split_layout_object(spec, context, &mut |branch_name| {
        let entry_field = fields
            .iter()
            .find(|field| field.name == branch_name)
            .ok_or_else(|| Error::MissingPath {
                path: branch_name.to_owned(),
                context: Box::new(context.clone()),
            })?;
        entry_field_to_dynamic_value(entry_field)
    })
}

fn entry_field_to_dynamic_value(field: &EntryField) -> Result<DynamicValue> {
    match (&field.value, field.layout) {
        (EntryFieldValue::Flat(bytes), FieldLayout::Flat(1)) => {
            primitive_bytes_to_value(&field.type_name, bytes)
        }
        (EntryFieldValue::Flat(bytes), FieldLayout::Flat(len)) => {
            let width = primitive_byte_width(&field.type_name)?;
            let values = bytes
                .chunks_exact(width)
                .take(len)
                .map(|chunk| primitive_bytes_to_value(&field.type_name, chunk))
                .collect::<Result<Vec<_>>>()?;
            Ok(DynamicValue::from(values))
        }
        (EntryFieldValue::Jagged(values), FieldLayout::Jagged) => {
            jagged_values_to_dynamic(&field.type_name, values)
        }
        (EntryFieldValue::String(bytes), FieldLayout::String) => Ok(DynamicValue::from(
            String::from_utf8(bytes.clone())
                .map_err(|_| Error::format(FormatErrorKind::InvalidUtf8, field.context.clone()))?,
        )),
        (EntryFieldValue::Vector(values), FieldLayout::Vector) => {
            Ok(DynamicValue::stl_vector(values.clone()))
        }
        (EntryFieldValue::Object(object), FieldLayout::Object) => {
            Ok(DynamicValue::from(object.clone()))
        }
        _ => Err(Error::SchemaMismatch {
            expected: ExpectedType::Description("dynamic split object field".to_owned()),
            found: found_type(&field.type_name, field.layout),
            context: Box::new(field.context.clone()),
        }),
    }
}

fn primitive_byte_width(type_name: &str) -> Result<usize> {
    Ok(match type_name {
        "Char_t" | "UChar_t" | "Bool_t" => 1,
        "Short_t" | "UShort_t" => 2,
        "Int_t" | "UInt_t" | "Float_t" => 4,
        "Long64_t" | "ULong64_t" | "Double_t" => 8,
        other => {
            return Err(Error::Unsupported {
                kind: crate::UnsupportedKind::Feature {
                    name: "unsupported primitive split object field type",
                },
                context: Box::new(ErrorContext::default().with_class_name(other)),
            });
        }
    })
}

fn primitive_bytes_to_value(type_name: &str, bytes: &[u8]) -> Result<DynamicValue> {
    Ok(match type_name {
        "Char_t" => DynamicValue::from(decode_i8(bytes)),
        "UChar_t" => DynamicValue::from(decode_u8(bytes)),
        "Short_t" => DynamicValue::from(decode_i16(bytes)),
        "UShort_t" => DynamicValue::from(decode_u16(bytes)),
        "Int_t" => DynamicValue::from(decode_i32(bytes)),
        "UInt_t" => DynamicValue::from(decode_u32(bytes)),
        "Long64_t" => DynamicValue::from(decode_i64(bytes)),
        "ULong64_t" => DynamicValue::from(decode_u64(bytes)),
        "Bool_t" => DynamicValue::from(decode_bool(bytes)),
        "Float_t" => DynamicValue::from(decode_f32(bytes)),
        "Double_t" => DynamicValue::from(decode_f64(bytes)),
        other => {
            return Err(Error::Unsupported {
                kind: crate::UnsupportedKind::Feature {
                    name: "unsupported primitive split object field type",
                },
                context: Box::new(ErrorContext::default().with_class_name(other)),
            });
        }
    })
}

fn jagged_values_to_dynamic(type_name: &str, values: &JaggedValues) -> Result<DynamicValue> {
    let values = match type_name {
        "Char_t" => values
            .as_slice::<i8>()
            .unwrap()
            .iter()
            .copied()
            .map(DynamicValue::from)
            .collect::<Vec<_>>(),
        "UChar_t" => values
            .as_slice::<u8>()
            .unwrap()
            .iter()
            .copied()
            .map(DynamicValue::from)
            .collect::<Vec<_>>(),
        "Short_t" => values
            .as_slice::<i16>()
            .unwrap()
            .iter()
            .copied()
            .map(DynamicValue::from)
            .collect::<Vec<_>>(),
        "UShort_t" => values
            .as_slice::<u16>()
            .unwrap()
            .iter()
            .copied()
            .map(DynamicValue::from)
            .collect::<Vec<_>>(),
        "Int_t" => values
            .as_slice::<i32>()
            .unwrap()
            .iter()
            .copied()
            .map(DynamicValue::from)
            .collect::<Vec<_>>(),
        "UInt_t" => values
            .as_slice::<u32>()
            .unwrap()
            .iter()
            .copied()
            .map(DynamicValue::from)
            .collect::<Vec<_>>(),
        "Long64_t" => values
            .as_slice::<i64>()
            .unwrap()
            .iter()
            .copied()
            .map(DynamicValue::from)
            .collect::<Vec<_>>(),
        "ULong64_t" => values
            .as_slice::<u64>()
            .unwrap()
            .iter()
            .copied()
            .map(DynamicValue::from)
            .collect::<Vec<_>>(),
        "Bool_t" => values
            .as_slice::<bool>()
            .unwrap()
            .iter()
            .copied()
            .map(DynamicValue::from)
            .collect::<Vec<_>>(),
        "Float_t" => values
            .as_slice::<f32>()
            .unwrap()
            .iter()
            .copied()
            .map(DynamicValue::from)
            .collect::<Vec<_>>(),
        "Double_t" => values
            .as_slice::<f64>()
            .unwrap()
            .iter()
            .copied()
            .map(DynamicValue::from)
            .collect::<Vec<_>>(),
        other => {
            return Err(Error::Unsupported {
                kind: crate::UnsupportedKind::Feature {
                    name: "unsupported jagged split object field type",
                },
                context: Box::new(ErrorContext::default().with_class_name(other)),
            });
        }
    };
    Ok(DynamicValue::from(values))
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

pub(super) struct JaggedValues(Box<dyn Any>);

impl JaggedValues {
    fn new<T>(values: Vec<T>) -> Self
    where
        T: 'static,
    {
        Self(Box::new(values))
    }

    fn as_slice<T>(&self) -> Option<&[T]>
    where
        T: 'static,
    {
        self.0.downcast_ref::<Vec<T>>().map(Vec::as_slice)
    }
}

impl fmt::Debug for JaggedValues {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("JaggedValues(..)")
    }
}

/// Marker trait for primitive item types that can be borrowed as slices from
/// selected jagged branch values.
pub trait SliceItem: private::Sealed + Sized + 'static {
    #[doc(hidden)]
    fn root_type_name() -> &'static str;

    #[doc(hidden)]
    fn expected_type() -> ExpectedType;

    #[doc(hidden)]
    fn byte_width() -> usize;

    #[doc(hidden)]
    fn decode(bytes: &[u8]) -> Self;
}

macro_rules! impl_slice_item {
    ($ty:ty, $root_type:literal) => {
        impl private::Sealed for $ty {}

        impl SliceItem for $ty {
            fn root_type_name() -> &'static str {
                $root_type
            }

            fn expected_type() -> ExpectedType {
                ExpectedType::Rust(stringify!($ty))
            }

            fn byte_width() -> usize {
                std::mem::size_of::<$ty>()
            }

            fn decode(bytes: &[u8]) -> Self {
                decode_value::<$ty>(bytes)
            }
        }
    };
}

impl_slice_item!(i8, "Char_t");
impl_slice_item!(u8, "UChar_t");
impl_slice_item!(i16, "Short_t");
impl_slice_item!(u16, "UShort_t");
impl_slice_item!(i32, "Int_t");
impl_slice_item!(u32, "UInt_t");
impl_slice_item!(i64, "Long64_t");
impl_slice_item!(u64, "ULong64_t");
impl_slice_item!(bool, "Bool_t");
impl_slice_item!(f32, "Float_t");
impl_slice_item!(f64, "Double_t");

fn decode_value<T>(bytes: &[u8]) -> T
where
    T: DecodeValue,
{
    T::decode(bytes)
}

trait DecodeValue: Sized {
    fn decode(bytes: &[u8]) -> Self;
}

impl DecodeValue for i8 {
    fn decode(bytes: &[u8]) -> Self {
        decode_i8(bytes)
    }
}

impl DecodeValue for u8 {
    fn decode(bytes: &[u8]) -> Self {
        decode_u8(bytes)
    }
}

impl DecodeValue for i16 {
    fn decode(bytes: &[u8]) -> Self {
        decode_i16(bytes)
    }
}

impl DecodeValue for u16 {
    fn decode(bytes: &[u8]) -> Self {
        decode_u16(bytes)
    }
}

impl DecodeValue for i32 {
    fn decode(bytes: &[u8]) -> Self {
        decode_i32(bytes)
    }
}

impl DecodeValue for u32 {
    fn decode(bytes: &[u8]) -> Self {
        decode_u32(bytes)
    }
}

impl DecodeValue for f32 {
    fn decode(bytes: &[u8]) -> Self {
        decode_f32(bytes)
    }
}

impl DecodeValue for i64 {
    fn decode(bytes: &[u8]) -> Self {
        decode_i64(bytes)
    }
}

impl DecodeValue for u64 {
    fn decode(bytes: &[u8]) -> Self {
        decode_u64(bytes)
    }
}

impl DecodeValue for f64 {
    fn decode(bytes: &[u8]) -> Self {
        decode_f64(bytes)
    }
}

impl DecodeValue for bool {
    fn decode(bytes: &[u8]) -> Self {
        decode_bool(bytes)
    }
}

mod private {
    pub trait Sealed {}
}
