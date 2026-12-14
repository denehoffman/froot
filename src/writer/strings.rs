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
        if let Plan::CString(target) = self.plan {
            return self.append_cstrings(target, values);
        }
        let encoder = self.string_encoder(false)?;
        let Some(largest) = values.iter().map(|bytes| bytes.len()).max() else {
            return Ok(());
        };
        let mut scratch = self.string_row(&encoder, largest)?;
        for (row, bytes) in values.iter().enumerate() {
            self.check_record_row(&encoder, scratch.set(bytes), row)?;
        }
        let row_bytes = encoder
            .string_size(largest)
            .unwrap_or_else(|| self.plan.row_capacity());
        let target = self.admit_append(values.len(), row_bytes)?;
        for bytes in values {
            self.write_record_row(&encoder, scratch.set(bytes), target)?;
        }
        self.check_cancelled("completing record append")
    }

    /// Write exactly one standalone byte-preserving string class.
    pub fn write_string(&mut self, value: &[u8]) -> Result<(), WriteError> {
        self.check_open()?;
        let encoder = self.string_encoder(true)?;
        let mut scratch = self.string_row(&encoder, value.len())?;
        self.write_object(scratch.set(value))
    }

    fn string_encoder(&self, standalone: bool) -> Result<crate::PreparedEncoder, WriteError> {
        let record = self
            .plan
            .record()
            .filter(|record| {
                record.standalone == standalone && record.encoder.string_encoding().is_some()
            })
            .ok_or_else(|| {
                self.preflight_error(Error::codec(
                    ErrorKind::InvalidRequest,
                    "writer has no string class target for this mode",
                ))
            })?;
        if record.encoder.schema().single_bytes().is_none() {
            return Err(self.preflight_error(Error::codec(
                ErrorKind::InvalidRequest,
                "encoder requires structured string input",
            )));
        }
        Ok(record.encoder.clone())
    }

    fn string_row(
        &self,
        encoder: &crate::PreparedEncoder,
        largest: usize,
    ) -> Result<crate::value::variable::SingleBytesRow, WriteError> {
        if largest > encoder.encoded_capacity() {
            return Err(self.preflight_error(Error::codec(
                ErrorKind::InvalidRequest,
                "string input exceeds encoder capacity",
            )));
        }
        crate::value::variable::SingleBytesRow::new(&self.budget, encoder.schema(), largest)
            .map_err(|error| self.preflight_error(error))
    }

    fn append_cstrings(
        &mut self,
        target: CStringTarget,
        values: &[&[u8]],
    ) -> Result<(), WriteError> {
        let mut maximum = 0;
        for bytes in values {
            if bytes.len() > target.maximum || bytes.contains(&0) {
                return Err(self.preflight_error(Error::codec(
                    ErrorKind::InvalidRequest,
                    "character leaf byte limit or embedded terminator",
                )));
            }
            if !bytes.is_empty() {
                let (_, length) = crate::strings::prefix(bytes.len());
                maximum = maximum.max(length + bytes.len());
            }
        }
        if values.is_empty() {
            return Ok(());
        }
        let basket_rows = self.admit_append(values.len(), maximum)?;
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
            let Plan::CString(target) = &mut self.plan else {
                unreachable!("character leaf target")
            };
            target.extent = target.extent.max(bytes.len() + 1);
            self.pending_rows += 1;
            self.entries += 1;
            if self.pending_rows == basket_rows {
                self.flush_basket()?;
            }
        }
        self.check_cancelled("completing character leaf append")
    }
}
