use super::*;
use crate::{PrimitiveSlice, Shape};

impl<W: Write + Seek> FileWriter<W> {
    /// Append one native slice per vector entry using the registered target.
    pub fn append_primitive_vectors(
        &mut self,
        entries: &[PrimitiveSlice<'_>],
    ) -> Result<(), WriteError> {
        self.check_open()?;
        let (schema, storage) = self.vector_rows(false, entries)?;
        self.append_records(crate::RecordColumns::new_at(&schema, &storage, 0, 0))
    }

    /// Write a single standalone primitive vector using the registered target.
    pub fn write_primitive_vector(&mut self, values: PrimitiveSlice<'_>) -> Result<(), WriteError> {
        self.check_open()?;
        let (schema, storage) = self.vector_rows(true, &[values])?;
        self.write_object(
            crate::RecordColumns::new_at(&schema, &storage, 0, 0)
                .row(0)
                .expect("one vector row"),
        )
    }

    fn vector_rows(
        &self,
        standalone: bool,
        rows: &[PrimitiveSlice<'_>],
    ) -> Result<(crate::Schema, crate::value::RecordStorage), WriteError> {
        let invalid =
            |reason| self.preflight_error(Error::codec(ErrorKind::InvalidRequest, reason));
        let record = self
            .record
            .as_ref()
            .filter(|record| record.standalone == standalone)
            .ok_or_else(|| invalid("writer has no primitive vector target for this mode"))?;
        let encoder = &record.encoder;
        let profile = encoder
            .vector_profile()
            .ok_or_else(|| invalid("writer has no primitive vector target"))?;
        let schema = encoder.schema();
        let field = schema
            .single_primitive_sequence()
            .filter(|field| field.element_shape() == Some(Shape::Primitive(profile.kind)))
            .ok_or_else(|| invalid("encoder schema requires structured vector input"))?;
        for row in rows {
            if row.kind() != profile.kind {
                return Err(invalid("primitive vector input type differs from target"));
            }
            if row
                .len()
                .checked_mul(profile.kind.width())
                .and_then(|bytes| bytes.checked_add(4))
                .is_none_or(|bytes| bytes > encoder.encoded_capacity())
            {
                return Err(invalid("primitive vector input exceeds encoder capacity"));
            }
        }
        let mut storage = crate::value::RecordStorage::new(&self.budget, schema, rows.len())
            .map_err(|error| self.preflight_error(error))?;
        for (row, values) in rows.iter().enumerate() {
            crate::RecordBuilder::for_row(schema, &mut storage, row)
                .set_primitive_sequence(field.name(), *values)
                .map_err(|error| self.preflight_error(error))?;
        }
        crate::value::validate(&mut storage).map_err(|error| self.preflight_error(error))?;
        Ok((schema.clone(), storage))
    }
}
