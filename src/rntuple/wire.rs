use super::RNTupleEnvelopeExtent;
use crate::{BudgetBuffer, Error, ErrorKind, RootFile, io::ByteSource};
use std::ops::Range;
use xxhash_rust::xxh3::xxh3_64;

pub(super) use super::{FOOTER, HEADER, PAGE_LIST};

impl RNTupleEnvelopeExtent {
    pub(super) fn end(self) -> u64 {
        self.offset + self.stored_bytes
    }

    pub(super) fn validate<S: ByteSource>(
        self,
        file: &RootFile<S>,
        max_key_size: u64,
    ) -> Result<(), Error> {
        if self.offset < file.source_begin()
            || self.stored_bytes == 0
            || self.stored_bytes > self.decoded_bytes
            || !(16..1 << 48).contains(&self.decoded_bytes)
            || self.stored_bytes > file.source_end().saturating_sub(self.offset)
        {
            return Err(self.error(ErrorKind::Malformed, "invalid RNTuple envelope extent"));
        }
        if max_key_size != 0 && self.stored_bytes > max_key_size {
            return Err(self.error(
                ErrorKind::Unsupported,
                "RNTuple envelope spans multiple blobs",
            ));
        }
        Ok(())
    }

    pub(super) fn overlaps(self, other: Self) -> bool {
        self.overlaps_range(&(other.offset..other.end()))
    }

    pub(super) fn overlaps_range(self, other: &Range<u64>) -> bool {
        self.offset < other.end && other.start < self.end()
    }

    pub(super) fn read<S: ByteSource>(self, file: &RootFile<S>) -> Result<BudgetBuffer, Error> {
        let stored = usize::try_from(self.stored_bytes)
            .map_err(|_| self.error(ErrorKind::ResourceLimit, "stored RNTuple envelope size"))?;
        let decoded = usize::try_from(self.decoded_bytes)
            .map_err(|_| self.error(ErrorKind::ResourceLimit, "decoded RNTuple envelope size"))?;
        let budget = file.memory_budget();
        let mut bytes = budget.allocate_at(stored, "RNTuple envelope", self.offset)?;
        file.read_at(self.offset, bytes.as_mut_slice(), "RNTuple envelope")?;
        let expanded = crate::compression::expand_rntuple(
            &bytes,
            decoded,
            &budget,
            self.offset,
            file.cancellation(),
        )?;
        Ok(expanded.unwrap_or(bytes))
    }

    pub(super) fn error(self, kind: ErrorKind, reason: &'static str) -> Error {
        Error::new(kind, reason, self.offset, self.stored_bytes)
    }

    pub(super) fn attribute(self, error: Error) -> Error {
        if self.stored_bytes == self.decoded_bytes {
            return error;
        }
        crate::compression::StoredExtent {
            offset: self.offset,
            bytes: self.stored_bytes,
        }
        .attribute(error)
    }
}

/// A bounded little-endian view of an envelope or a frame within it. Positions
/// are relative to the full decoded envelope, including its preamble.
#[derive(Clone)]
pub(super) struct Wire<'a> {
    bytes: &'a [u8],
    pos: usize,
    end: usize,
    offset: u64,
}

impl<'a> Wire<'a> {
    pub(super) fn envelope(
        bytes: &'a [u8],
        extent: RNTupleEnvelopeExtent,
        kind: u16,
    ) -> Result<(Self, u64), Error> {
        let invalid = |reason| extent.error(ErrorKind::Malformed, reason);
        let checksum_pos = bytes
            .len()
            .checked_sub(8)
            .filter(|pos| *pos >= 8)
            .ok_or_else(|| invalid("truncated RNTuple envelope"))?;
        let preamble = u64::from_le_bytes(bytes[..8].try_into().unwrap());
        if preamble as u16 != kind || preamble >> 16 != bytes.len() as u64 {
            return Err(invalid("RNTuple envelope type or length mismatch"));
        }
        let checksum = u64::from_le_bytes(bytes[checksum_pos..].try_into().unwrap());
        if xxh3_64(&bytes[..checksum_pos]) != checksum {
            return Err(invalid("RNTuple envelope checksum mismatch"));
        }
        Ok((
            Self {
                bytes,
                pos: 8,
                end: checksum_pos,
                offset: extent.offset,
            },
            checksum,
        ))
    }

    pub(super) fn remaining(&self) -> usize {
        self.end - self.pos
    }

    /// Make the unread portion its own text backing while preserving file offsets.
    pub(super) fn localize(self) -> (Self, &'a [u8]) {
        let bytes = &self.bytes[self.pos..self.end];
        (
            Self {
                bytes,
                pos: 0,
                end: bytes.len(),
                offset: self.offset(),
            },
            bytes,
        )
    }

    pub(super) fn offset(&self) -> u64 {
        self.offset.saturating_add(self.pos as u64)
    }

    pub(super) fn bad(&self, reason: &'static str) -> Error {
        Error::new(
            ErrorKind::Malformed,
            reason,
            self.offset(),
            self.remaining() as u64,
        )
    }

    pub(super) fn unsupported(&self, reason: &'static str) -> Error {
        Error::new(
            ErrorKind::Unsupported,
            reason,
            self.offset(),
            self.remaining() as u64,
        )
    }

    fn take(&mut self, len: usize) -> Result<&'a [u8], Error> {
        if len > self.remaining() {
            return Err(self.bad("truncated RNTuple metadata"));
        }
        let start = self.pos;
        self.pos += len;
        Ok(&self.bytes[start..self.pos])
    }

    pub(super) fn u16(&mut self) -> Result<u16, Error> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }

    pub(super) fn u32(&mut self) -> Result<u32, Error> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }

    pub(super) fn u64(&mut self) -> Result<u64, Error> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }

    pub(super) fn length_prefixed(&mut self) -> Result<&'a [u8], Error> {
        let len = self.u32()? as usize;
        self.take(len)
    }

    pub(super) fn text(&mut self) -> Result<Text, Error> {
        let bytes = self.length_prefixed()?;
        let len = bytes.len();
        let start = self.pos - len;
        if std::str::from_utf8(bytes).is_err() {
            return Err(Error::new(
                ErrorKind::Malformed,
                "invalid UTF-8 in RNTuple metadata",
                self.offset.saturating_add(start as u64),
                len as u64,
            ));
        }
        Ok(Text { start, len })
    }

    pub(super) fn name(&mut self) -> Result<Text, Error> {
        let span = self.text()?;
        let name = span.get(self.bytes);
        if !super::valid_name(name) {
            return Err(Error::new(
                ErrorKind::Malformed,
                "invalid RNTuple metadata name",
                self.offset.saturating_add(span.start as u64),
                span.len as u64,
            ));
        }
        Ok(span)
    }

    fn frame(&mut self, list: bool) -> Result<Self, Error> {
        let start = self.pos;
        let size = self.u64()? as i64;
        if (size < 0) != list {
            return Err(self.bad("unexpected RNTuple frame kind"));
        }
        let len = usize::try_from(size.unsigned_abs())
            .ok()
            .filter(|len| (8..=self.end - start).contains(len))
            .ok_or_else(|| self.bad("invalid RNTuple frame size"))?;
        let pos = self.pos;
        self.pos = start + len;
        Ok(Self {
            bytes: self.bytes,
            pos,
            end: self.pos,
            offset: self.offset,
        })
    }

    pub(super) fn record(&mut self) -> Result<Self, Error> {
        self.frame(false)
    }

    pub(super) fn list(&mut self, min_item_bytes: usize) -> Result<(Self, usize), Error> {
        let mut frame = self.frame(true)?;
        let count = frame.u32()? as usize;
        if count > frame.remaining() / min_item_bytes {
            return Err(frame.bad("RNTuple item count exceeds list frame"));
        }
        Ok((frame, count))
    }

    pub(super) fn zero_features(&mut self) -> Result<(), Error> {
        match self.u64()? {
            0 => Ok(()),
            flags if flags & 1 != 0 => {
                Err(self.unsupported("RNTuple nested deferred columns are unsupported"))
            }
            _ => Err(self.unsupported("RNTuple envelope uses unsupported feature flags")),
        }
    }

    pub(super) fn associate(&mut self, header_checksum: u64) -> Result<(), Error> {
        if self.u64()? != header_checksum {
            return Err(self.bad("RNTuple envelope does not match its header checksum"));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct Text {
    start: usize,
    len: usize,
}

impl Text {
    pub(super) fn is_empty(self) -> bool {
        self.len == 0
    }

    pub(super) fn rebase(self, base: usize) -> Self {
        Self {
            start: self.start + base,
            ..self
        }
    }

    pub(super) fn bytes(self, bytes: &[u8]) -> &[u8] {
        &bytes[self.start..self.start + self.len]
    }

    pub(super) fn get(self, bytes: &[u8]) -> &str {
        std::str::from_utf8(self.bytes(bytes)).expect("RNTuple metadata text was validated")
    }
}
