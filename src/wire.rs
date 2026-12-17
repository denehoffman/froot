mod encode;
use crate::compression::StoredExtent;
use crate::{BudgetBuffer, Error, ErrorKind};
pub(crate) use encode::{Counter, Encoder};

// Older ROOT readers take kNotDeleted from the stream when adding objects
// to lists. Unlike kIsOnHeap, it must be set for every live list member.
pub(crate) const K_NOT_DELETED: u32 = 1 << 25;

#[derive(Clone)]
pub(crate) struct Wire<'a> {
    pub bytes: &'a [u8],
    pub at: usize,
    end: usize,
    origin: u64,
    stored: Option<StoredExtent>,
}
impl<'a> Wire<'a> {
    pub fn new(bytes: &'a [u8], origin: u64) -> Self {
        Self {
            bytes,
            at: 0,
            end: bytes.len(),
            origin,
            stored: None,
        }
    }
    pub fn in_compressed_unit(mut self, stored: Option<StoredExtent>) -> Self {
        self.stored = stored;
        self
    }
    pub fn error(&self, kind: ErrorKind, context: &'static str) -> Error {
        let error = Error::new(kind, context, self.origin + self.at as u64, 0);
        match self.stored {
            Some(stored) => stored.attribute(error),
            None => error,
        }
    }
    pub fn bad(&self, context: &'static str) -> Error {
        self.error(ErrorKind::Malformed, context)
    }
    pub fn unsupported(&self, context: &'static str) -> Error {
        self.error(ErrorKind::Unsupported, context)
    }
    pub fn remaining(&self) -> usize {
        self.end - self.at
    }
    pub fn finish(self) -> Result<(), Error> {
        if self.at != self.end {
            return Err(self.bad("serialized object byte count mismatch"));
        }
        Ok(())
    }
    pub(crate) fn slice(mut self, span: std::ops::Range<usize>) -> Result<Self, Error> {
        if span.start < self.at || span.start > span.end || span.end > self.end {
            return Err(self.bad("invalid frame extent"));
        }
        self.at = span.start;
        self.end = span.end;
        Ok(self)
    }
    pub fn take(&mut self, size: usize) -> Result<&'a [u8], Error> {
        let end = self
            .at
            .checked_add(size)
            .filter(|&end| end <= self.end)
            .ok_or_else(|| self.bad("truncated serialized structure"))?;
        let bytes = &self.bytes[self.at..end];
        self.at = end;
        Ok(bytes)
    }
    pub fn u8(&mut self) -> Result<u8, Error> {
        Ok(self.take(1)?[0])
    }
    pub fn u16(&mut self) -> Result<u16, Error> {
        Ok(u16::from_be_bytes(self.take(2)?.try_into().unwrap()))
    }
    pub fn u32(&mut self) -> Result<u32, Error> {
        Ok(u32::from_be_bytes(self.take(4)?.try_into().unwrap()))
    }
    pub fn u64(&mut self) -> Result<u64, Error> {
        Ok(u64::from_be_bytes(self.take(8)?.try_into().unwrap()))
    }
    pub fn count(&mut self) -> Result<usize, Error> {
        let n = self.u32()?;
        if n > i32::MAX as u32 {
            return Err(self.bad("negative serialized count"));
        }
        Ok(n as usize)
    }
    pub fn entries(&mut self) -> Result<u64, Error> {
        let n = self.u64()?;
        if n > i64::MAX as u64 {
            return Err(self.bad("negative entry coordinate"));
        }
        Ok(n)
    }
    pub fn string(&mut self) -> Result<&'a [u8], Error> {
        let n = self.u8()?;
        let n = if n == 255 {
            self.u32()? as usize
        } else {
            n as usize
        };
        self.take(n)
    }
    pub fn cstring(&mut self) -> Result<&'a [u8], Error> {
        let len = self.bytes[self.at..self.end]
            .iter()
            .position(|&b| b == 0)
            .ok_or_else(|| self.bad("unterminated class name"))?;
        let text = self.take(len)?;
        self.take(1)?;
        Ok(text)
    }
    fn counted(&mut self, count: u32) -> Result<Self, Error> {
        if count & 0xc0000000 != 0x40000000 {
            return Err(self.unsupported("unframed or memberwise ROOT object"));
        }
        let len = (count & 0x3fffffff) as usize;
        let start = self.at;
        self.take(len)?;
        Ok(Self {
            bytes: self.bytes,
            at: start,
            end: self.at,
            origin: self.origin,
            stored: self.stored,
        })
    }
    pub fn frame_any(&mut self) -> Result<(u16, Self), Error> {
        let count = self.u32()?;
        let mut inner = self.counted(count)?;
        let version = inner.u16()?;
        Ok((version, inner))
    }
    pub fn origin(&self) -> u64 {
        self.origin
    }
    pub fn frame(&mut self, version: u16) -> Result<Self, Error> {
        let count = self.u32()?;
        let mut inner = self.counted(count)?;
        if inner.u16()? != version {
            return Err(inner.unsupported("ROOT metadata class version"));
        }
        Ok(inner)
    }
    pub fn tobject(&mut self) -> Result<(), Error> {
        self.tobject_bits().map(|_| ())
    }
    pub fn tobject_bits(&mut self) -> Result<u32, Error> {
        self.tobject_status().map(|(_, bits)| bits)
    }
    pub fn tobject_status(&mut self) -> Result<(u32, u32), Error> {
        if self.u16()? != 1 {
            return Err(self.unsupported("TObject version"));
        }
        let unique_id = self.u32()?;
        let bits = self.u32()?;
        if bits & (1 << 4) != 0 {
            return Err(self.unsupported("persistent TObject reference"));
        }
        Ok((unique_id, bits))
    }
    pub fn named(&mut self) -> Result<&'a [u8], Error> {
        self.named_with_title().map(|(name, _)| name)
    }
    pub fn named_with_title(&mut self) -> Result<(&'a [u8], &'a [u8]), Error> {
        let mut inner = self.frame(1)?;
        inner.tobject()?;
        let name = inner.string()?;
        let title = inner.string()?;
        inner.finish()?;
        Ok((name, title))
    }
    pub fn io_features(&mut self) -> Result<(u16, bool), Error> {
        let (version, mut inner) = self.frame_any()?;
        match version {
            0 if inner.u32()? == 0x1aa12f10 => {}
            0 => return Err(inner.unsupported("TIOFeatures checksum")),
            1 => {}
            _ => return Err(inner.unsupported("TIOFeatures version")),
        };
        // oxyroot 0.1.25 stores the zero feature byte without a checksum.
        let supported = inner.u8()? == 0;
        inner.finish()?;
        Ok((version, supported))
    }
    pub fn array(&mut self) -> Result<(Self, usize), Error> {
        let mut inner = self.frame(3)?;
        inner.tobject()?;
        inner.string()?;
        let count = inner.count()?;
        if count > inner.remaining() / 4 {
            return Err(inner.bad("object array count exceeds frame"));
        }
        if inner.u32()? != 0 {
            return Err(inner.unsupported("nonzero object-array lower bound"));
        }
        Ok((inner, count))
    }
    pub fn numeric_array(&mut self, count: usize, width: usize) -> Result<usize, Error> {
        let presence = self.u8()?;
        if presence == 0 && count == 0 {
            return Ok(self.at);
        }
        if presence != 1 {
            return Err(self.bad("missing or invalid metadata index array"));
        }
        let start = self.at;
        let size = count
            .checked_mul(width)
            .ok_or_else(|| self.bad("metadata index capacity overflow"))?;
        self.take(size)?;
        Ok(start)
    }
    pub fn pointer(&mut self, map: &mut ObjectMap) -> Result<Pointer<'a>, Error> {
        let start = self.at;
        let count = self.u32()?;
        if count == 0 {
            return Ok(Pointer::Null);
        }
        if count & 0x40000000 == 0 {
            let position = map
                .position(count, 2)
                .ok_or_else(|| self.bad("invalid object reference tag"))?;
            return Ok(Pointer::Reference(position));
        }
        let mut body = self.counted(count)?;
        let class_position = body.at;
        let tag = body.u32()?;
        if tag & 0x8000_0000 == 0 {
            // Some writers include a byte count around a reference tag.
            let position = map
                .position(tag, 2)
                .ok_or_else(|| body.bad("invalid counted object reference tag"))?;
            body.finish()?;
            return Ok(Pointer::Reference(position));
        }
        let class = if tag == u32::MAX {
            map.marks.as_mut_slice()[class_position] |= 1;
            body.cstring()?
        } else {
            let at = map
                .position(tag & 0x7fffffff, 1)
                .ok_or_else(|| body.bad("invalid class reference tag"))?;
            let mut name = Wire::new(body.bytes, self.origin);
            name.at = at + 4;
            name.cstring()?
        };
        map.marks.as_mut_slice()[start] |= 2;
        Ok(Pointer::Object { class, body })
    }
}
pub(crate) enum Pointer<'a> {
    Null,
    Reference(usize),
    Object { class: &'a [u8], body: Wire<'a> },
}
pub(crate) struct ObjectMap {
    pub marks: BudgetBuffer,
    pub base: usize,
}
impl ObjectMap {
    fn position(&self, tag: u32, kind: u8) -> Option<usize> {
        let index = (tag as usize).checked_sub(self.base + 2)?;
        self.marks
            .as_slice()
            .get(index)
            .filter(|&&mark| mark & kind != 0)
            .map(|_| index)
    }
}
