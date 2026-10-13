use crate::io::{ByteSource, FileSource, check_range};
use crate::resources::{admit, zeroed_bytes};
use crate::{Accounting, Error, ErrorKind, ReadOptions};
use std::path::Path;

// Fixed byte arrays used while opening. Parsing uses borrowed metadata slices.
const OPEN_BYTES: u64 = 64 + 60;

/// An opened file owner. This initial slice inspects root key descriptors from
/// finalized ROOT 6.40.04 small files (32-bit positions, directory 5, key 4).
/// Payload interpretation and nested-directory navigation are later slices.
pub struct RootFile<S> {
    source: S,
    version: u32,
    key_data: Box<[u8]>,
    list_start: usize,
    list_offset: u64,
    key_count: usize,
    accounting: Accounting,
}

impl RootFile<FileSource> {
    pub fn open(path: impl AsRef<Path>, options: ReadOptions) -> Result<Self, Error> {
        let source = FileSource::open(path)
            .map_err(|cause| Error::io("opening local source", 0, 0, cause))?;
        Self::from_source(source, options)
    }
}

impl<S: ByteSource> RootFile<S> {
    pub fn from_source(source: S, options: ReadOptions) -> Result<Self, Error> {
        let base = (std::mem::size_of::<Self>() - std::mem::size_of::<S>()) as u64;
        let limit = options.budget_bytes();
        admit(limit, base + OPEN_BYTES, "file opening workspace", 0)?;
        let mut header = [0; 64];
        read(&source, 0, &mut header, "ROOT file header")?;
        let mut wire = Wire::new(&header, 0, "ROOT file header");
        if wire.take(4)? != b"root" {
            return Err(wire.bad("ROOT magic"));
        }
        let version = wire.u32()?;
        if version != 64004 {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "file version (requires ROOT 6.40.04 small-file layout)",
                4,
                4,
            ));
        }
        let begin = u64::from(wire.u32()?);
        let end = u64::from(wire.u32()?);
        wire.take(12)?; // free-list seek, size and count
        let name_bytes = u64::from(wire.u32()?);
        if wire.take(1)? != [4] {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "file position width",
                32,
                1,
            ));
        }
        if begin < 64 || end < begin || end > source.len() || name_bytes < 26 {
            return Err(wire.bad("invalid file extent or root directory location"));
        }
        let directory_offset = begin
            .checked_add(name_bytes)
            .ok_or_else(|| wire.bad("directory offset overflow"))?;
        if directory_offset
            .checked_add(60)
            .is_none_or(|stop| stop > end)
        {
            return Err(wire.bad("root directory outside file extent"));
        }
        // The bootstrap record is ROOT's TFile key, independent of user keys.
        read(&source, begin, &mut header[..32], "root TFile key")?;
        let mut bootstrap = Wire::new(&header[..32], begin, "root TFile key");
        let numbers = parse_key_numbers(&mut bootstrap)?;
        if bootstrap.string()? != b"TFile"
            || numbers.offset != begin
            || numbers.parent_offset != 0
            || u64::from(numbers.record_bytes) != name_bytes + 60
            || u64::from(numbers.key_bytes) > name_bytes
            || numbers.object_bytes != numbers.record_bytes - u32::from(numbers.key_bytes)
        {
            return Err(bootstrap.bad("inconsistent root TFile record"));
        }
        let mut directory = [0; 60];
        read(
            &source,
            directory_offset,
            &mut directory,
            "root directory header",
        )?;
        let mut wire = Wire::new(&directory, directory_offset, "root directory header");
        if wire.u16()? != 5 {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "root directory version",
                directory_offset,
                2,
            ));
        }
        wire.take(8)?; // creation/modification timestamps
        let list_bytes = wire.u32()? as usize;
        if u64::from(wire.u32()?) != name_bytes
            || u64::from(wire.u32()?) != begin
            || wire.u32()? != 0
        {
            return Err(wire.bad("inconsistent root directory identity"));
        }
        let list_offset = u64::from(wire.u32()?);
        if list_offset == 0
            || list_bytes < 30
            || list_offset < begin
            || list_offset
                .checked_add(list_bytes as u64)
                .is_none_or(|stop| stop > end)
        {
            return Err(wire.bad("missing or invalid finalized key list"));
        }
        let retained = base
            .checked_add(list_bytes as u64)
            .ok_or_else(|| wire.bad("metadata size overflow"))?;
        let peak = retained
            .checked_add(OPEN_BYTES)
            .ok_or_else(|| wire.bad("workspace size overflow"))?;
        admit(
            limit,
            peak,
            "root key list and opening workspace",
            list_offset,
        )?;
        let mut key_data = zeroed_bytes(list_bytes, list_offset)?;
        read(&source, list_offset, &mut key_data, "root key list")?;
        let mut list = Wire::new(&key_data, list_offset, "root key list");
        let list_key = parse_key(&mut list)?;
        if list_key.offset != list_offset
            || list_key.parent_offset != begin
            || list_key.record_bytes as usize != list_bytes
        {
            return Err(list.bad("inconsistent key list record"));
        }
        if list_key.object_bytes != list_key.record_bytes - u32::from(list_key.key_bytes) {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "compressed root key list",
                list_offset,
                list_bytes as u64,
            ));
        }
        let count = list.u32()? as usize;
        if count > list.remaining() / 26 {
            return Err(list.bad("key count exceeds key list"));
        }
        let list_start = list.position;
        for _ in 0..count {
            let key = parse_key(&mut list)?;
            if key.offset < begin
                || key
                    .offset
                    .checked_add(u64::from(key.record_bytes))
                    .is_none_or(|stop| stop > end)
                || key.parent_offset != begin
            {
                return Err(list.bad("key record outside root directory or file extent"));
            }
        }
        if list.remaining() != 0 {
            return Err(list.bad("trailing key list bytes"));
        }
        Ok(Self {
            source,
            version,
            key_data,
            list_start,
            list_offset,
            key_count: count,
            accounting: Accounting {
                limit_bytes: limit,
                retained_bytes: retained,
                peak_bytes: peak,
            },
        })
    }

    pub fn version(&self) -> u32 {
        self.version
    }
    pub fn source(&self) -> &S {
        &self.source
    }
    pub fn accounting(&self) -> Accounting {
        self.accounting
    }

    /// Every descriptor was checked at opening. Names/titles/classes preserve
    /// their serialized bytes; callers choose whether to require UTF-8.
    pub fn keys(&self) -> Keys<'_> {
        Keys {
            wire: Wire {
                bytes: &self.key_data,
                position: self.list_start,
                origin: self.list_offset,
                context: "root key descriptor",
            },
            remaining: self.key_count,
        }
    }
}

fn read(
    source: &impl ByteSource,
    offset: u64,
    dst: &mut [u8],
    context: &'static str,
) -> Result<(), Error> {
    check_range(source.len(), offset, dst.len())
        .map_err(|cause| Error::io(context, offset, dst.len() as u64, cause))?;
    source
        .read_exact_at(offset, dst)
        .map_err(|cause| Error::io(context, offset, dst.len() as u64, cause))
}

/// Borrowed immutable ROOT key metadata; key cycle and payload class identity
/// are independent. No payload is fetched to produce this descriptor.
#[derive(Debug, Clone, Copy)]
pub struct KeyDescriptor<'a> {
    name: &'a [u8],
    title: &'a [u8],
    class_name: &'a [u8],
    cycle: i16,
    kept: bool,
    offset: u64,
    parent_offset: u64,
    record_bytes: u32,
    object_bytes: u32,
    key_bytes: u16,
}

impl<'a> KeyDescriptor<'a> {
    pub fn name(self) -> &'a [u8] {
        self.name
    }
    pub fn title(self) -> &'a [u8] {
        self.title
    }
    pub fn class_name(self) -> &'a [u8] {
        self.class_name
    }
    pub fn cycle(self) -> i16 {
        self.cycle
    }
    /// ROOT's KEEP status is separate from the positive key cycle number.
    pub fn is_kept(self) -> bool {
        self.kept
    }
    pub fn offset(self) -> u64 {
        self.offset
    }
    pub fn record_bytes(self) -> u32 {
        self.record_bytes
    }
    pub fn object_bytes(self) -> u32 {
        self.object_bytes
    }
    pub fn key_bytes(self) -> u16 {
        self.key_bytes
    }
}

/// Descriptor iteration borrows the owner's charged metadata, without copies.
pub struct Keys<'a> {
    wire: Wire<'a>,
    remaining: usize,
}
impl<'a> Iterator for Keys<'a> {
    type Item = Result<KeyDescriptor<'a>, Error>;
    fn next(&mut self) -> Option<Self::Item> {
        if self.remaining == 0 {
            return None;
        }
        self.remaining -= 1;
        Some(parse_key(&mut self.wire))
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.remaining, Some(self.remaining))
    }
}
impl ExactSizeIterator for Keys<'_> {}
impl std::iter::FusedIterator for Keys<'_> {}

fn parse_key<'a>(wire: &mut Wire<'a>) -> Result<KeyDescriptor<'a>, Error> {
    let start = wire.position;
    let KeyNumbers {
        record_bytes,
        object_bytes,
        key_bytes,
        cycle,
        kept,
        offset,
        parent_offset,
    } = parse_key_numbers(wire)?;
    let stop = start
        .checked_add(usize::from(key_bytes))
        .ok_or_else(|| wire.bad("key size overflow"))?;
    let bytes = wire
        .bytes
        .get(wire.position..stop)
        .ok_or_else(|| wire.bad("truncated key header"))?;
    let mut strings = Wire::new(
        bytes,
        wire.origin + wire.position as u64,
        "key identity strings",
    );
    let class_name = strings.string()?;
    let name = strings.string()?;
    let title = strings.string()?;
    if strings.remaining() != 0 {
        return Err(strings.bad("key header length differs from identity strings"));
    }
    wire.position = stop;
    Ok(KeyDescriptor {
        name,
        title,
        class_name,
        cycle,
        kept,
        offset,
        parent_offset,
        record_bytes,
        object_bytes,
        key_bytes,
    })
}

struct KeyNumbers {
    record_bytes: u32,
    object_bytes: u32,
    key_bytes: u16,
    cycle: i16,
    kept: bool,
    offset: u64,
    parent_offset: u64,
}

fn parse_key_numbers(wire: &mut Wire<'_>) -> Result<KeyNumbers, Error> {
    let start = wire.position;
    let record_bytes = wire.u32()?;
    if wire.u16()? != 4 {
        return Err(Error::new(
            ErrorKind::Unsupported,
            "ROOT key version",
            wire.origin + start as u64 + 4,
            2,
        ));
    }
    let object_bytes = wire.u32()?;
    wire.take(4)?; // timestamp
    let key_bytes = wire.u16()?;
    let stored_cycle = wire.u16()? as i16;
    let kept = stored_cycle < 0;
    let cycle = stored_cycle
        .checked_abs()
        .ok_or_else(|| wire.bad("invalid key cycle magnitude"))?;
    let offset = u64::from(wire.u32()?);
    let parent_offset = u64::from(wire.u32()?);
    if record_bytes > i32::MAX as u32
        || object_bytes > i32::MAX as u32
        || key_bytes < 26
        || key_bytes > i16::MAX as u16
        || record_bytes < u32::from(key_bytes)
        || cycle == 0
    {
        return Err(wire.bad("invalid key sizes or cycle"));
    }
    Ok(KeyNumbers {
        record_bytes,
        object_bytes,
        key_bytes,
        cycle,
        kept,
        offset,
        parent_offset,
    })
}

struct Wire<'a> {
    bytes: &'a [u8],
    position: usize,
    origin: u64,
    context: &'static str,
}
impl<'a> Wire<'a> {
    fn new(bytes: &'a [u8], origin: u64, context: &'static str) -> Self {
        Self {
            bytes,
            position: 0,
            origin,
            context,
        }
    }
    fn remaining(&self) -> usize {
        self.bytes.len() - self.position
    }
    fn bad(&self, context: &'static str) -> Error {
        Error::new(
            ErrorKind::Malformed,
            context,
            self.origin + self.position as u64,
            0,
        )
    }
    fn take(&mut self, size: usize) -> Result<&'a [u8], Error> {
        let stop = self
            .position
            .checked_add(size)
            .ok_or_else(|| self.bad("wire length overflow"))?;
        let bytes = self.bytes.get(self.position..stop).ok_or_else(|| {
            Error::new(
                ErrorKind::Malformed,
                self.context,
                self.origin + self.position as u64,
                size as u64,
            )
        })?;
        self.position = stop;
        Ok(bytes)
    }
    fn u16(&mut self) -> Result<u16, Error> {
        let bytes = self.take(2)?;
        Ok(u16::from_be_bytes([bytes[0], bytes[1]]))
    }
    fn u32(&mut self) -> Result<u32, Error> {
        let bytes = self.take(4)?;
        Ok(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }
    fn string(&mut self) -> Result<&'a [u8], Error> {
        let prefix = self.take(1)?[0];
        let size = if prefix == 255 {
            self.u32()?
        } else {
            u32::from(prefix)
        };
        let size = usize::try_from(size).map_err(|_| self.bad("string length exceeds usize"))?;
        self.take(size)
    }
}
