//! Shared ROOT wire framing and a seekable measuring sink.
use std::io::{self, Seek, SeekFrom, Write};

pub(crate) struct Encoder<'a, W> {
    pub sink: &'a mut W,
    pub pos: u64,
    pub base: u64,
}
impl<W: Write + Seek> Encoder<'_, W> {
    pub fn bytes(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.sink.write_all(bytes)?;
        self.pos += bytes.len() as u64;
        Ok(())
    }
    pub fn u8(&mut self, n: u8) -> io::Result<()> {
        self.bytes(&[n])
    }
    pub fn u16(&mut self, n: u16) -> io::Result<()> {
        self.bytes(&n.to_be_bytes())
    }
    pub fn u32(&mut self, n: u32) -> io::Result<()> {
        self.bytes(&n.to_be_bytes())
    }
    pub fn u64(&mut self, n: u64) -> io::Result<()> {
        self.bytes(&n.to_be_bytes())
    }
    pub fn seek(&mut self, offset: u64) -> io::Result<()> {
        self.sink.seek(SeekFrom::Start(offset))?;
        self.pos = offset;
        Ok(())
    }
    pub fn string(&mut self, s: &[u8]) -> io::Result<()> {
        if s.len() >= 255 {
            self.u8(255)?;
            self.u32(s.len() as u32)?;
        } else {
            self.u8(s.len() as u8)?;
        }
        self.bytes(s)
    }
    pub fn begin_frame(&mut self, version: u16) -> io::Result<u64> {
        let start = self.pos;
        self.u32(0)?;
        self.u16(version)?;
        Ok(start)
    }
    pub fn end_frame(&mut self, start: u64) -> io::Result<()> {
        let end = self.pos;
        let size = end - start - 4;
        if size >= 0x40000000 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "ROOT frame exceeds 30-bit count",
            ));
        }
        self.seek(start)?;
        self.u32(size as u32 | 0x40000000)?;
        self.seek(end)
    }
    pub fn object(&mut self, class: &[u8]) -> io::Result<(u64, u32)> {
        let at = self.pos;
        self.u32(0)?;
        self.u32(u32::MAX)?;
        self.bytes(class)?;
        self.u8(0)?;
        Ok((at, (at - self.base + 2) as u32))
    }
    pub fn tobject(&mut self, unique_id: u32, bits: u32) -> io::Result<()> {
        self.u16(1)?;
        self.u32(unique_id)?;
        self.u32(bits)
    }
    pub fn named(&mut self, name: &[u8], title: &[u8]) -> io::Result<()> {
        self.named_with_status(name, title, 0, 0)
    }
    pub fn named_with_status(
        &mut self,
        name: &[u8],
        title: &[u8],
        unique_id: u32,
        bits: u32,
    ) -> io::Result<()> {
        let frame = self.begin_frame(1)?;
        self.tobject(unique_id, bits)?;
        self.string(name)?;
        self.string(title)?;
        self.end_frame(frame)
    }
    pub fn array(&mut self, count: usize) -> io::Result<u64> {
        self.array_with_bits(count, 0)
    }
    pub fn array_with_bits(&mut self, count: usize, bits: u32) -> io::Result<u64> {
        let frame = self.begin_frame(3)?;
        self.tobject(0, bits)?;
        self.string(b"")?;
        self.u32(count as u32)?;
        self.u32(0)?;
        Ok(frame)
    }
}

#[derive(Default)]
pub(crate) struct Counter {
    pos: u64,
    end: u64,
}
impl Write for Counter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.pos = self
            .pos
            .checked_add(bytes.len() as u64)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "output count overflow"))?;
        self.end = self.end.max(self.pos);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
impl Seek for Counter {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        let value = match from {
            SeekFrom::Start(n) => n as i128,
            SeekFrom::End(n) => self.end as i128 + n as i128,
            SeekFrom::Current(n) => self.pos as i128 + n as i128,
        };
        self.pos = u64::try_from(value)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "invalid count position"))?;
        Ok(self.pos)
    }
}
