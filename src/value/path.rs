//! Literal member paths for both standalone objects and event records.
use super::{LoadedObject, RecordView, invalid};
use crate::{Error, FieldHandle, FixedArrayView, Scalar};

/// One literal member name or a sequence of names, from the outer record inward.
///
/// Pass `"point.x"` for a single member containing a dot, or `["point", "x"]`
/// for a member inside `point`. Byte slices work for non-UTF-8 names.
pub trait MemberPath {
    /// The exact stored names to visit in order.
    fn segments(&self) -> impl Iterator<Item = &[u8]>;
}

impl<T: AsRef<[u8]> + ?Sized> MemberPath for &T {
    fn segments(&self) -> impl Iterator<Item = &[u8]> {
        std::iter::once((*self).as_ref())
    }
}

impl MemberPath for String {
    fn segments(&self) -> impl Iterator<Item = &[u8]> {
        std::iter::once(self.as_bytes())
    }
}

impl MemberPath for Vec<u8> {
    fn segments(&self) -> impl Iterator<Item = &[u8]> {
        std::iter::once(self.as_slice())
    }
}

impl<T: AsRef<[u8]>, const N: usize> MemberPath for [T; N] {
    fn segments(&self) -> impl Iterator<Item = &[u8]> {
        self.iter().map(AsRef::as_ref)
    }
}

impl LoadedObject {
    /// Read a scalar from this object. See [`RecordView::get`] for path syntax.
    pub fn get<T: Scalar>(&self, path: impl MemberPath) -> Result<T, Error> {
        self.record().get(path)
    }

    /// Borrow an inline array, including its stored dimensions.
    pub fn array(&self, path: impl MemberPath) -> Result<FixedArrayView<'_>, Error> {
        self.record().array(path)
    }
}

impl<'a> RecordView<'a> {
    /// Read a scalar by its literal name or by a sequence of member names.
    ///
    /// For example, `record.get::<f64>(["point", "x"])?` reads `point.x`.
    /// The stored type must match `T`. For repeated access to a column,
    /// bind the member handle once on [`RecordColumns`](crate::RecordColumns).
    #[inline]
    pub fn get<T: Scalar>(&self, path: impl MemberPath) -> Result<T, Error> {
        let (record, field) = self.resolve(path)?;
        let value = record
            .scalar(&field)
            .map_err(|e| e.with_field_name(field.name()))?;
        T::extract(value)
            .ok_or_else(|| invalid("column logical type mismatch").with_field_name(field.name()))
    }

    /// Borrow an inline array by name or nested path. A one-element array
    /// keeps its shape. Use [`FixedArrayView::values`] for row-major storage.
    pub fn array(&self, path: impl MemberPath) -> Result<FixedArrayView<'a>, Error> {
        let (record, field) = self.resolve(path)?;
        record
            .fixed_array(&field)
            .map_err(|e| e.with_field_name(field.name()))
    }

    fn resolve(&self, path: impl MemberPath) -> Result<(Self, FieldHandle), Error> {
        let mut current = *self;
        let mut names = path.segments().peekable();
        while let Some(name) = names.next() {
            let field = current
                .field_named(name)?
                .ok_or_else(|| invalid("missing record member").with_field_name(name))?;
            if names.peek().is_none() {
                return Ok((current, field));
            }
            current = current
                .record(&field)
                .map_err(|e| e.with_field_name(name))?;
        }
        Err(invalid("empty member path"))
    }
}
