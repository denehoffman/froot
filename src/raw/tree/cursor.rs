use super::*;
use crate::FormatErrorKind;

impl<'a> TreeCursor<'a> {
    pub(super) fn read_frame(
        &mut self,
        section: &'static str,
        field: &'static str,
    ) -> Result<Frame> {
        let start_offset = self.offset();
        let byte_count = self.read_u32(section)?;
        if byte_count & BYTE_COUNT_MASK == 0 {
            return Err(Error::format(
                FormatErrorKind::InvalidLength {
                    field,
                    value: i64::from(byte_count),
                },
                self.context_at(start_offset),
            ));
        }

        let remaining = usize::try_from(byte_count & !BYTE_COUNT_MASK).map_err(|_| {
            Error::format(
                FormatErrorKind::InvalidLength {
                    field,
                    value: i64::MAX,
                },
                self.context_at(start_offset),
            )
        })?;
        let end = self.position.checked_add(remaining).ok_or_else(|| {
            Error::format(
                FormatErrorKind::InvalidLength {
                    field,
                    value: i64::MAX,
                },
                self.context_at(start_offset),
            )
        })?;
        if end > self.bytes.len() {
            return Err(Error::format(
                FormatErrorKind::Truncated { section },
                self.context_at(start_offset),
            ));
        }

        let version = self.read_i16(section)?;
        Ok(Frame {
            end,
            version,
            start_offset,
        })
    }

    pub(super) fn finish_frame(&mut self, frame: Frame, what: &'static str) -> Result<()> {
        if self.position != frame.end {
            return Err(Error::format(
                FormatErrorKind::ImpossibleRange { what },
                self.context_at(frame.start_offset),
            ));
        }
        Ok(())
    }

    pub(super) fn skip(&mut self, len: usize, section: &'static str) -> Result<()> {
        let _bytes = self.read_bytes(len, section)?;
        Ok(())
    }

    pub(super) fn skip_i32_array(&mut self, len: usize, section: &'static str) -> Result<()> {
        self.skip(len.saturating_mul(std::mem::size_of::<i32>()), section)
    }

    pub(super) fn skip_i64_array(&mut self, len: usize, section: &'static str) -> Result<()> {
        self.skip(len.saturating_mul(std::mem::size_of::<i64>()), section)
    }

    pub(super) fn skip_f64_array(&mut self, len: usize, section: &'static str) -> Result<()> {
        self.skip(len.saturating_mul(std::mem::size_of::<f64>()), section)
    }

    pub(super) fn read_bool(&mut self, section: &'static str) -> Result<bool> {
        Ok(self.read_u8(section)? != 0)
    }

    pub(super) fn read_u8(&mut self, section: &'static str) -> Result<u8> {
        let bytes = self.read_array::<1>(section)?;
        Ok(bytes[0])
    }

    pub(super) fn read_i16(&mut self, section: &'static str) -> Result<i16> {
        Ok(self.read_u16(section)? as i16)
    }

    pub(super) fn read_u16(&mut self, section: &'static str) -> Result<u16> {
        let bytes = self.read_array::<2>(section)?;
        Ok(u16::from_be_bytes(bytes))
    }

    pub(super) fn read_i32(&mut self, section: &'static str) -> Result<i32> {
        let bytes = self.read_array::<4>(section)?;
        Ok(i32::from_be_bytes(bytes))
    }

    pub(super) fn read_u32(&mut self, section: &'static str) -> Result<u32> {
        let bytes = self.read_array::<4>(section)?;
        Ok(u32::from_be_bytes(bytes))
    }

    pub(super) fn peek_u32(&self, section: &'static str) -> Result<u32> {
        let end = self.position.checked_add(4).ok_or_else(|| {
            Error::format(
                FormatErrorKind::InvalidLength {
                    field: "buffer cursor position",
                    value: i64::MAX,
                },
                self.context_now(),
            )
        })?;
        if end > self.bytes.len() {
            return Err(Error::format(
                FormatErrorKind::Truncated { section },
                self.context_now(),
            ));
        }
        let mut array = [0_u8; 4];
        array.copy_from_slice(&self.bytes[self.position..end]);
        Ok(u32::from_be_bytes(array))
    }

    pub(super) fn read_i64(&mut self, section: &'static str) -> Result<i64> {
        let bytes = self.read_array::<8>(section)?;
        Ok(i64::from_be_bytes(bytes))
    }

    pub(super) fn read_f32(&mut self, section: &'static str) -> Result<f32> {
        Ok(f32::from_bits(self.read_u32(section)?))
    }

    pub(super) fn read_f64(&mut self, section: &'static str) -> Result<f64> {
        let bytes = self.read_array::<8>(section)?;
        Ok(f64::from_bits(u64::from_be_bytes(bytes)))
    }

    pub(super) fn read_u64_from_i64(
        &mut self,
        field: &'static str,
        section: &'static str,
    ) -> Result<u64> {
        let value = self.read_i64(section)?;
        u64::try_from(value).map_err(|_| {
            Error::format(
                FormatErrorKind::InvalidLength { field, value },
                self.context_now(),
            )
        })
    }

    pub(super) fn read_len_i32(
        &mut self,
        field: &'static str,
        section: &'static str,
    ) -> Result<usize> {
        let value = self.read_i32(section)?;
        usize::try_from(value).map_err(|_| {
            Error::format(
                FormatErrorKind::InvalidLength {
                    field,
                    value: i64::from(value),
                },
                self.context_now(),
            )
        })
    }

    pub(super) fn read_tstring(&mut self, section: &'static str) -> Result<String> {
        let len = self.read_u8(section)?;
        let len = if len == u8::MAX {
            usize::try_from(self.read_u32(section)?).map_err(|_| {
                Error::format(
                    FormatErrorKind::InvalidLength {
                        field: "TString length",
                        value: i64::MAX,
                    },
                    self.context_now(),
                )
            })?
        } else {
            usize::from(len)
        };

        if len == 0 {
            return Ok(String::new());
        }

        let bytes = self.read_bytes(len, section)?;
        let end = bytes
            .iter()
            .position(|byte| *byte == 0)
            .unwrap_or(bytes.len());
        std::str::from_utf8(&bytes[..end])
            .map(str::to_owned)
            .map_err(|_| Error::format(FormatErrorKind::InvalidUtf8, self.context_now()))
    }

    pub(super) fn read_cstring(&mut self, section: &'static str) -> Result<String> {
        let start = self.position;
        let end = self.bytes[start..]
            .iter()
            .position(|byte| *byte == 0)
            .ok_or_else(|| {
                Error::format(FormatErrorKind::Truncated { section }, self.context_now())
            })?;
        let end = start + end;
        let bytes = &self.bytes[start..end];
        self.position = end + 1;
        std::str::from_utf8(bytes)
            .map(str::to_owned)
            .map_err(|_| Error::format(FormatErrorKind::InvalidUtf8, self.context_now()))
    }

    pub(super) fn read_bytes(&mut self, len: usize, section: &'static str) -> Result<&'a [u8]> {
        let end = self.position.checked_add(len).ok_or_else(|| {
            Error::format(
                FormatErrorKind::InvalidLength {
                    field: "buffer cursor position",
                    value: i64::MAX,
                },
                self.context_now(),
            )
        })?;

        if end > self.bytes.len() {
            return Err(Error::format(
                FormatErrorKind::Truncated { section },
                self.context_now(),
            ));
        }

        let bytes = &self.bytes[self.position..end];
        self.position = end;
        Ok(bytes)
    }

    pub(super) fn read_array<const N: usize>(&mut self, section: &'static str) -> Result<[u8; N]> {
        let bytes = self.read_bytes(N, section)?;
        let mut array = [0_u8; N];
        array.copy_from_slice(bytes);
        Ok(array)
    }

    pub(super) fn offset(&self) -> u64 {
        self.base_offset + u64::try_from(self.position).unwrap_or(u64::MAX)
    }

    pub(super) fn relative_offset(&self) -> Result<u32> {
        u32::try_from(self.position).map_err(|_| {
            Error::format(
                FormatErrorKind::InvalidOffset {
                    field: "buffer cursor position",
                    value: u64::MAX,
                },
                self.context_now(),
            )
        })
    }

    pub(super) fn context_now(&self) -> ErrorContext {
        self.context_at(self.offset())
    }

    pub(super) fn context_at(&self, offset: u64) -> ErrorContext {
        ErrorContext::default()
            .with_object_path(self.object_path.clone())
            .with_offset(offset)
    }

    pub(super) fn branch_context_at(&self, offset: u64, branch_name: &str) -> ErrorContext {
        self.context_at(offset)
            .with_branch_path(format!("{}/{}", self.object_path, branch_name))
    }

    pub(super) fn unsupported_feature(&self, name: &'static str, offset: u64) -> Error {
        Error::Unsupported {
            kind: UnsupportedKind::Feature { name },
            context: Box::new(self.context_at(offset)),
        }
    }
}
