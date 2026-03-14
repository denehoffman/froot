use crate::{Error, ErrorContext, FormatErrorKind, Result};

const BYTE_COUNT_MASK: u32 = 0x4000_0000;
const OBJECT_REFERENCED_BIT: u32 = 1 << 4;

#[derive(Clone, Copy, Debug)]
pub(crate) struct ObjectFrame {
    pub(crate) end: usize,
    pub(crate) version: i16,
    pub(crate) start_offset: u64,
}

pub(crate) struct ObjectCursor<'a> {
    bytes: &'a [u8],
    position: usize,
    base_offset: u64,
}

impl<'a> ObjectCursor<'a> {
    pub(crate) fn new(bytes: &'a [u8], base_offset: u64) -> Self {
        Self {
            bytes,
            position: 0,
            base_offset,
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.bytes.len()
    }

    pub(crate) fn position(&self) -> usize {
        self.position
    }

    pub(crate) fn remaining_bytes(&self) -> &'a [u8] {
        &self.bytes[self.position..]
    }

    pub(crate) fn set_position(&mut self, position: usize) {
        self.position = position;
    }

    pub(crate) fn offset(&self) -> u64 {
        self.base_offset + u64::try_from(self.position).unwrap_or(u64::MAX)
    }

    pub(crate) fn relative_offset_u32(&self, context: ErrorContext) -> Result<u32> {
        u32::try_from(self.position).map_err(|_| {
            Error::format(
                FormatErrorKind::InvalidOffset {
                    field: "buffer cursor position",
                    value: u64::MAX,
                },
                context.with_offset(self.offset()),
            )
        })
    }

    pub(crate) fn read_frame(
        &mut self,
        section: &'static str,
        field: &'static str,
        context: ErrorContext,
    ) -> Result<ObjectFrame> {
        let start_offset = self.offset();
        let byte_count = self.read_u32(section, context.clone())?;
        if byte_count & BYTE_COUNT_MASK == 0 {
            return Err(Error::format(
                FormatErrorKind::InvalidLength {
                    field,
                    value: i64::from(byte_count),
                },
                context.with_offset(start_offset),
            ));
        }

        let remaining = usize::try_from(byte_count & !BYTE_COUNT_MASK).map_err(|_| {
            Error::format(
                FormatErrorKind::InvalidLength {
                    field,
                    value: i64::MAX,
                },
                context.clone().with_offset(start_offset),
            )
        })?;
        let end = self.position.checked_add(remaining).ok_or_else(|| {
            Error::format(
                FormatErrorKind::InvalidLength {
                    field,
                    value: i64::MAX,
                },
                context.clone().with_offset(start_offset),
            )
        })?;
        if end > self.bytes.len() {
            return Err(Error::format(
                FormatErrorKind::Truncated { section },
                context.with_offset(start_offset),
            ));
        }

        let version = self.read_i16(section, context.clone().with_offset(start_offset))?;
        Ok(ObjectFrame {
            end,
            version,
            start_offset,
        })
    }

    pub(crate) fn finish_frame(
        &mut self,
        frame: ObjectFrame,
        what: &'static str,
        context: ErrorContext,
    ) -> Result<()> {
        if self.position != frame.end {
            return Err(Error::format(
                FormatErrorKind::ImpossibleRange { what },
                context.with_offset(frame.start_offset),
            ));
        }
        Ok(())
    }

    pub(crate) fn read_tobject_header(
        &mut self,
        section: &'static str,
        context: ErrorContext,
    ) -> Result<()> {
        let _version = self.read_u16(section, context.clone())?;
        let _unique_id = self.read_u32(section, context.clone())?;
        let bits = self.read_u32(section, context.clone())?;
        if bits & OBJECT_REFERENCED_BIT != 0 {
            let _pid = self.read_u16(section, context)?;
        }
        Ok(())
    }

    pub(crate) fn read_tstring(
        &mut self,
        section: &'static str,
        trim_at_nul: bool,
        context: ErrorContext,
    ) -> Result<String> {
        let len = self.read_u8(section, context.clone())?;
        let len = if len == u8::MAX {
            usize::try_from(self.read_u32(section, context.clone())?).map_err(|_| {
                Error::format(
                    FormatErrorKind::InvalidLength {
                        field: "TString length",
                        value: i64::MAX,
                    },
                    context.clone().with_offset(self.offset()),
                )
            })?
        } else {
            usize::from(len)
        };

        if len == 0 {
            return Ok(String::new());
        }

        let bytes = self.read_bytes(len, section, context.clone())?;
        let bytes = if trim_at_nul {
            let end = bytes
                .iter()
                .position(|byte| *byte == 0)
                .unwrap_or(bytes.len());
            &bytes[..end]
        } else {
            bytes
        };

        std::str::from_utf8(bytes).map(str::to_owned).map_err(|_| {
            Error::format(
                FormatErrorKind::InvalidUtf8,
                context.with_offset(self.offset()),
            )
        })
    }

    pub(crate) fn read_cstring(
        &mut self,
        section: &'static str,
        context: ErrorContext,
    ) -> Result<String> {
        let start = self.position;
        let end = self.bytes[start..]
            .iter()
            .position(|byte| *byte == 0)
            .ok_or_else(|| {
                Error::format(
                    FormatErrorKind::Truncated { section },
                    context.clone().with_offset(self.offset()),
                )
            })?;
        let end = start + end;
        let bytes = &self.bytes[start..end];
        self.position = end + 1;
        std::str::from_utf8(bytes).map(str::to_owned).map_err(|_| {
            Error::format(
                FormatErrorKind::InvalidUtf8,
                context.with_offset(self.offset()),
            )
        })
    }

    pub(crate) fn read_u8(&mut self, section: &'static str, context: ErrorContext) -> Result<u8> {
        Ok(self.read_array::<1>(section, context)?[0])
    }

    pub(crate) fn read_i16(&mut self, section: &'static str, context: ErrorContext) -> Result<i16> {
        Ok(i16::from_be_bytes(self.read_array::<2>(section, context)?))
    }

    pub(crate) fn read_u16(&mut self, section: &'static str, context: ErrorContext) -> Result<u16> {
        Ok(u16::from_be_bytes(self.read_array::<2>(section, context)?))
    }

    pub(crate) fn read_i32(&mut self, section: &'static str, context: ErrorContext) -> Result<i32> {
        Ok(i32::from_be_bytes(self.read_array::<4>(section, context)?))
    }

    pub(crate) fn read_u32(&mut self, section: &'static str, context: ErrorContext) -> Result<u32> {
        Ok(u32::from_be_bytes(self.read_array::<4>(section, context)?))
    }

    pub(crate) fn read_i64(&mut self, section: &'static str, context: ErrorContext) -> Result<i64> {
        Ok(i64::from_be_bytes(self.read_array::<8>(section, context)?))
    }

    pub(crate) fn read_u64(&mut self, section: &'static str, context: ErrorContext) -> Result<u64> {
        Ok(u64::from_be_bytes(self.read_array::<8>(section, context)?))
    }

    pub(crate) fn read_f32(&mut self, section: &'static str, context: ErrorContext) -> Result<f32> {
        Ok(f32::from_bits(self.read_u32(section, context)?))
    }

    pub(crate) fn read_f64(&mut self, section: &'static str, context: ErrorContext) -> Result<f64> {
        Ok(f64::from_bits(self.read_u64(section, context)?))
    }

    pub(crate) fn skip(
        &mut self,
        len: usize,
        section: &'static str,
        context: ErrorContext,
    ) -> Result<()> {
        let _ = self.read_bytes(len, section, context)?;
        Ok(())
    }

    pub(crate) fn read_bytes(
        &mut self,
        len: usize,
        section: &'static str,
        context: ErrorContext,
    ) -> Result<&'a [u8]> {
        let end = self.position.checked_add(len).ok_or_else(|| {
            Error::format(
                FormatErrorKind::InvalidLength {
                    field: "ROOT object buffer cursor",
                    value: i64::MAX,
                },
                context.clone().with_offset(self.offset()),
            )
        })?;
        if end > self.bytes.len() {
            return Err(Error::format(
                FormatErrorKind::Truncated { section },
                context.with_offset(self.offset()),
            ));
        }
        let bytes = &self.bytes[self.position..end];
        self.position = end;
        Ok(bytes)
    }

    fn read_array<const N: usize>(
        &mut self,
        section: &'static str,
        context: ErrorContext,
    ) -> Result<[u8; N]> {
        let bytes = self.read_bytes(N, section, context)?;
        let mut array = [0_u8; N];
        array.copy_from_slice(bytes);
        Ok(array)
    }
}
