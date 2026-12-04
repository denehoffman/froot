use super::*;

#[derive(Clone, Copy)]
pub(super) struct CStringTarget {
    pub maximum: usize,
    pub extent: usize,
}

impl CStringTarget {
    pub fn new(maximum: usize, field: &[u8]) -> Result<Self, Error> {
        if maximum >= 0x4000_0000 - 5
            || field
                .iter()
                .any(|&byte| matches!(byte, b'[' | b']' | b'/' | b':'))
        {
            return Err(Error::codec(
                ErrorKind::InvalidRequest,
                "invalid character leaf target",
            ));
        }
        Ok(Self { maximum, extent: 1 })
    }
}

const CHAR_MEMBERS: &[metadata::Element] = &[
    metadata::Element::base(
        b"TLeaf",
        b"Leaf: description of a Branch data type",
        2,
        1830715730,
        112,
    ),
    metadata::Element::scalar(
        b"fMinimum",
        b"Minimum value if leaf range is specified",
        crate::PrimitiveType::I32,
    ),
    metadata::Element::scalar(
        b"fMaximum",
        b"Maximum value if leaf range is specified",
        crate::PrimitiveType::I32,
    ),
];
pub(super) static CHAR_LEAF: metadata::Class =
    metadata::Class::new(b"TLeafC", 1, 4226003699, CHAR_MEMBERS);
pub(super) static STD_STRING: metadata::Class = metadata::Class::new(b"string", 2, 1852773892, &[]);

impl<W: Write + Seek> FileWriter<W> {
    /// Create a single ordinary ROOT /C branch with a maximum input length.
    pub fn new_cstring_tree(
        destination: W,
        tree: &[u8],
        field: &[u8],
        maximum: usize,
        options: WriteOptions,
    ) -> Result<Self, WriteFailure<W>> {
        Self::new_inner(
            destination,
            tree,
            field,
            options,
            TargetRequest::CString(maximum),
        )
    }

    /// Append one byte string per entry to a string class or character leaf.
    /// Strings passed to a /C target omit its implicit C terminator.
    pub fn append_strings(&mut self, values: &[&[u8]]) -> Result<(), WriteError> {
        self.check_open()?;
        if let Some(target) = self.cstring {
            return self.append_cstrings(target, values);
        }
        let (schema, storage) = self.string_rows(false, values)?;
        self.append_records(crate::RecordColumns::new_at(&schema, &storage, 0, 0))
    }

    /// Write exactly one standalone byte-preserving string class.
    pub fn write_string(&mut self, value: &[u8]) -> Result<(), WriteError> {
        self.check_open()?;
        let (schema, storage) = self.string_rows(true, &[value])?;
        self.write_object(
            crate::RecordColumns::new_at(&schema, &storage, 0, 0)
                .row(0)
                .expect("one string row"),
        )
    }

    fn string_rows(
        &self,
        standalone: bool,
        values: &[&[u8]],
    ) -> Result<(crate::Schema, crate::value::RecordStorage), WriteError> {
        let invalid =
            |reason| self.preflight_error(Error::codec(ErrorKind::InvalidRequest, reason));
        let record = self
            .record
            .as_ref()
            .filter(|record| {
                record.standalone == standalone && record.encoder.string_encoding().is_some()
            })
            .ok_or_else(|| invalid("writer has no string class target for this mode"))?;
        let schema = record.encoder.schema();
        let field = schema
            .single_bytes()
            .ok_or_else(|| invalid("encoder requires structured string input"))?;
        if values
            .iter()
            .any(|value| value.len() > record.encoder.encoded_capacity())
        {
            return Err(invalid("string input exceeds encoder capacity"));
        }
        let mut storage = crate::value::RecordStorage::new(&self.budget, schema, values.len())
            .map_err(|error| self.preflight_error(error))?;
        for (row, value) in values.iter().enumerate() {
            crate::RecordBuilder::for_row(schema, &mut storage, row)
                .set_bytes(field.name(), value)
                .map_err(|error| self.preflight_error(error))?;
        }
        crate::value::validate(&mut storage).map_err(|error| self.preflight_error(error))?;
        Ok((schema.clone(), storage))
    }

    fn append_cstrings(
        &mut self,
        target: CStringTarget,
        values: &[&[u8]],
    ) -> Result<(), WriteError> {
        for bytes in values {
            if bytes.len() > target.maximum || bytes.contains(&0) {
                return Err(self.preflight_error(Error::codec(
                    ErrorKind::InvalidRequest,
                    "character leaf byte limit or embedded terminator",
                )));
            }
        }
        if values.is_empty() {
            return Ok(());
        }
        self.preflight(values.len())
            .map_err(|error| self.preflight_error(error))?;
        for bytes in values {
            self.check_cancelled("accepting character leaf entry")?;
            self.offsets.as_mut_slice()[self.pending_rows] = self.used as u32;
            if !bytes.is_empty() {
                let (prefix, length) = crate::strings::prefix(bytes.len());
                let at = self.used;
                let end = at + length + bytes.len();
                let output = self.pending.as_mut_slice();
                output[at..at + length].copy_from_slice(&prefix[..length]);
                output[at + length..end].copy_from_slice(bytes);
                self.used = end;
            }
            let target = self.cstring.as_mut().expect("character leaf target");
            target.extent = target.extent.max(bytes.len() + 1);
            self.pending_rows += 1;
            self.entries += 1;
            if self.pending_rows == self.target {
                self.flush_basket()?;
            }
        }
        self.check_cancelled("completing character leaf append")
    }
}
