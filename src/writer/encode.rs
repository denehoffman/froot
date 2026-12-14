use std::io::{self, Seek, SeekFrom, Write};

pub(super) const FILE_NAME: &[u8] = b"froot.root";
pub(super) const BEGIN: u64 = 100;
pub(super) const NAME_BYTES: u32 = 56;
pub(super) const PREFIX_END: u64 = BEGIN + NAME_BYTES as u64 + 60;
pub(super) const SMALL_FILE_LIMIT: u64 = 2_000_000_000;
pub(super) const MAX_FILE_EXTENT: u64 = crate::container::KEY_PARENT_LIMIT - 1;
pub(super) const fn file_version(end: u64) -> u32 {
    if end > SMALL_FILE_LIMIT {
        1_064_004
    } else {
        64_004
    }
}

#[derive(Clone, Copy)]
pub(super) struct KeyLocation {
    pub seek: u64,
    pub parent: u64,
    pub cycle: i16,
}

impl KeyLocation {
    pub(super) fn wide(self) -> bool {
        self.seek > SMALL_FILE_LIMIT || self.parent > SMALL_FILE_LIMIT
    }
}

pub(super) struct DirectoryHeader {
    pub location: KeyLocation,
    pub name_bytes: u32,
    pub list: u64,
    pub list_bytes: u32,
}

#[derive(Clone, Copy, Default)]
pub(super) struct BasketIndex {
    pub seek: u64,
    pub bytes: u32,
    pub decoded_bytes: u32,
    pub first: u64,
}
#[derive(Clone, Copy)]
pub(super) enum Layout<'a> {
    Scalar(crate::PrimitiveType),
    Fixed(&'a super::fixed::Target),
    CString(usize),
    Object(&'a [u8]),
}

#[derive(Clone, Copy)]
pub(super) struct Names<'a> {
    pub tree: &'a [u8],
    pub field: &'a [u8],
    pub leaf_title: &'a [u8],
    pub layout: Layout<'a>,
    pub compression: u32,
    pub user_info: Option<&'a super::user_info::Snapshot>,
}
impl<'a> Names<'a> {
    fn native_branch(&self) -> Option<(crate::MetadataClass<'static>, u32)> {
        let Layout::Object(name) = self.layout else {
            return None;
        };
        crate::vector::VectorClass::named(name)
            .map(|profile| (profile.evidence(), 0))
            .or_else(|| crate::StringEncoding::named(name).map(|kind| (kind.evidence(), u32::MAX)))
    }
    fn leaf_count(&self) -> usize {
        match self.layout {
            Layout::Fixed(fixed) => fixed.len(),
            _ => 1,
        }
    }

    fn leaves(&self) -> impl Iterator<Item = LeafSpec<'a>> + '_ {
        let leaf = |class: &'a [u8], width| LeafSpec {
            name: self.field,
            title: self.field,
            class,
            width,
            elements: 1,
            offset: 0,
            unsigned: false,
            object: false,
        };
        let (single, fixed) = match self.layout {
            Layout::Fixed(target) => (None, Some(target)),
            Layout::Scalar(kind) => (
                Some(LeafSpec {
                    unsigned: kind.leaf().unsigned,
                    ..leaf(kind.leaf().class.name(), kind.width())
                }),
                None,
            ),
            Layout::CString(extent) => (
                Some(LeafSpec {
                    elements: extent,
                    ..leaf(b"TLeafC", 1)
                }),
                None,
            ),
            Layout::Object(_) if self.native_branch().is_some() => {
                (Some(leaf(b"TLeafElement", 0)), None)
            }
            Layout::Object(name) => (
                Some(LeafSpec {
                    title: name,
                    object: true,
                    ..leaf(b"TLeafObject", 8)
                }),
                None,
            ),
        };
        single.into_iter().chain(
            fixed
                .into_iter()
                .flat_map(|fixed| fixed.specs(self.leaf_title)),
        )
    }
}

#[derive(Clone, Copy)]
pub(super) struct LeafSpec<'a> {
    pub name: &'a [u8],
    pub title: &'a [u8],
    pub class: &'a [u8],
    pub elements: usize,
    pub width: usize,
    pub offset: usize,
    pub unsigned: bool,
    pub object: bool,
}
#[derive(Clone, Copy, Default)]
pub(super) struct CounterReference {
    pub tag: u32,
    pub maximum: Option<u32>,
}

#[derive(Clone, Copy)]
pub(super) struct PayloadSize {
    pub decoded: usize,
    pub stored: usize,
}
impl PayloadSize {
    pub(super) fn raw(bytes: usize) -> Self {
        Self {
            decoded: bytes,
            stored: bytes,
        }
    }
}
pub(super) struct BasketLayout {
    pub rows: usize,
    pub data_bytes: usize,
    pub has_offsets: bool,
    pub body: PayloadSize,
}
pub(super) fn basket_key_bytes(names: &Names<'_>) -> usize {
    key_bytes(b"TBasket", names.field, names.tree, true) + 19
}
pub(super) fn offset_words(offsets: &[u32], key: usize) -> impl Iterator<Item = u32> + '_ {
    std::iter::once(offsets.len() as u32 + 1)
        .chain(offsets.iter().map(move |offset| key as u32 + offset))
        .chain(std::iter::once(0))
}
pub(super) const fn string_bytes(s: &[u8]) -> usize {
    s.len() + if s.len() >= 255 { 5 } else { 1 }
}
pub(super) const fn key_bytes(class: &[u8], name: &[u8], title: &[u8], large: bool) -> usize {
    (if large { 34 } else { 26 }) + string_bytes(class) + string_bytes(name) + string_bytes(title)
}
pub(super) struct Encoder<'a, W> {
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
    pub fn tobject(&mut self) -> io::Result<()> {
        self.u16(1)?;
        self.u32(0)?;
        self.u32(0)
    }
    pub fn named(&mut self, name: &[u8], title: &[u8]) -> io::Result<()> {
        let frame = self.begin_frame(1)?;
        self.tobject()?;
        self.string(name)?;
        self.string(title)?;
        self.end_frame(frame)
    }
    pub fn array(&mut self, count: usize) -> io::Result<u64> {
        let frame = self.begin_frame(3)?;
        self.tobject()?;
        self.string(b"")?;
        self.u32(count as u32)?;
        self.u32(0)?;
        Ok(frame)
    }
    pub fn features(&mut self) -> io::Result<()> {
        let frame = self.begin_frame(0)?;
        self.u32(0x1aa12f10)?;
        self.u8(0)?;
        self.end_frame(frame)
    }
    pub fn key(
        &mut self,
        class: &[u8],
        name: &[u8],
        title: &[u8],
        seek: u64,
        parent: u64,
        body: usize,
    ) -> io::Result<()> {
        self.key_profile(class, name, title, seek, parent, PayloadSize::raw(body))
    }
    pub(super) fn key_profile(
        &mut self,
        class: &[u8],
        name: &[u8],
        title: &[u8],
        seek: u64,
        parent: u64,
        body: PayloadSize,
    ) -> io::Result<()> {
        self.located_key(
            class,
            name,
            title,
            KeyLocation {
                seek,
                parent,
                cycle: 1,
            },
            body,
        )
    }
    pub(super) fn located_key(
        &mut self,
        class: &[u8],
        name: &[u8],
        title: &[u8],
        location: KeyLocation,
        body: PayloadSize,
    ) -> io::Result<()> {
        let wide = location.wide();
        let key = key_bytes(class, name, title, wide);
        if key > i16::MAX as usize
            || body.decoded > i32::MAX as usize
            || body.stored > i32::MAX as usize - key
            || location.parent >= crate::container::KEY_PARENT_LIMIT
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "ROOT key exceeds record width",
            ));
        }
        self.u32((key + body.stored) as u32)?;
        self.u16(if wide { 1004 } else { 4 })?;
        self.u32(body.decoded as u32)?;
        self.u32(0x7c420000)?;
        self.u16(key as u16)?;
        self.u16(location.cycle as u16)?;
        self.file_position(location.seek, wide)?;
        self.file_position(location.parent, wide)?;
        self.string(class)?;
        self.string(name)?;
        self.string(title)
    }
    pub fn header(
        &mut self,
        end: u64,
        free: u64,
        free_bytes: u32,
        info: u64,
        info_bytes: u32,
        compression: u32,
    ) -> io::Result<()> {
        let wide = end > SMALL_FILE_LIMIT;
        self.seek(0)?;
        self.bytes(b"root")?;
        self.u32(file_version(end))?;
        self.u32(BEGIN as u32)?;
        self.file_position(end, wide)?;
        self.file_position(free, wide)?;
        self.u32(free_bytes)?;
        self.u32(u32::from(free != 0))?;
        self.u32(NAME_BYTES)?;
        self.u8(if wide { 8 } else { 4 })?;
        self.u32(compression)?;
        self.file_position(info, wide)?;
        self.u32(info_bytes)?;
        self.u16(1)?;
        self.bytes(&[0; 16])?;
        self.bytes(&[0; 37][..(BEGIN - self.pos) as usize])
    }
    fn file_position(&mut self, position: u64, wide: bool) -> io::Result<()> {
        if wide {
            self.u64(position)
        } else {
            let position = u32::try_from(position).map_err(io::Error::other)?;
            self.u32(position)
        }
    }

    pub(super) fn free_list(&mut self) -> io::Result<(u64, u32, u64)> {
        let free = self.pos;
        let location = KeyLocation {
            seek: free,
            parent: BEGIN,
            cycle: 1,
        };
        let key = key_bytes(b"TFile", FILE_NAME, b"", location.wide());
        let wide = free + key as u64 + 10 > SMALL_FILE_LIMIT;
        let body = if wide { 18 } else { 10 };
        let end = free + (key + body) as u64;
        if end > MAX_FILE_EXTENT {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "ROOT free list exceeds file extent",
            ));
        }
        let last = if wide {
            (end + 1_000_000_000).min(MAX_FILE_EXTENT)
        } else {
            SMALL_FILE_LIMIT
        };
        self.located_key(b"TFile", FILE_NAME, b"", location, PayloadSize::raw(body))?;
        self.u16(if wide { 1001 } else { 1 })?;
        self.file_position(end, wide)?;
        self.file_position(last, wide)?;
        Ok((free, (key + body) as u32, end))
    }
    pub fn directory(&mut self, list: u64, list_bytes: u32) -> io::Result<()> {
        self.directory_header(DirectoryHeader {
            location: KeyLocation {
                seek: BEGIN,
                parent: 0,
                cycle: 1,
            },
            name_bytes: NAME_BYTES,
            list,
            list_bytes,
        })
    }
    pub(super) fn directory_header(&mut self, header: DirectoryHeader) -> io::Result<()> {
        let wide = header.location.wide() || header.list > SMALL_FILE_LIMIT;
        self.u16(if wide { 1005 } else { 5 })?;
        self.u32(0x7c420000)?;
        self.u32(0x7c420000)?;
        self.u32(header.list_bytes)?;
        self.u32(header.name_bytes)?;
        self.file_position(header.location.seek, wide)?;
        self.file_position(header.location.parent, wide)?;
        self.file_position(header.list, wide)?;
        self.u16(1)?;
        self.bytes(&[0; 16])?;
        if wide { Ok(()) } else { self.bytes(&[0; 12]) }
    }
    pub fn prefix(&mut self, compression: u32) -> io::Result<()> {
        self.header(0, 0, 0, 0, 0, compression)?;
        self.key(b"TFile", FILE_NAME, b"", BEGIN, 0, 72)?;
        self.string(FILE_NAME)?;
        self.string(b"")?;
        self.directory(0, 0)
    }
    pub fn basket_profile(
        &mut self,
        names: &Names<'_>,
        data: &[u8],
        rows: usize,
        offsets: Option<&[u32]>,
    ) -> io::Result<BasketIndex> {
        let start = self.pos;
        let key = basket_key_bytes(names);
        let body = data.len() + offsets.map_or(0, |offsets| (offsets.len() + 2) * 4);
        self.basket_header(
            names,
            BasketLayout {
                rows,
                data_bytes: data.len(),
                has_offsets: offsets.is_some(),
                body: PayloadSize::raw(body),
            },
        )?;
        self.bytes(data)?;
        if let Some(offsets) = offsets {
            for word in offset_words(offsets, key) {
                self.u32(word)?;
            }
        }
        Ok(BasketIndex {
            seek: start,
            bytes: (key + body) as u32,
            decoded_bytes: (key + body) as u32,
            first: 0,
        })
    }
    pub(super) fn basket_header(
        &mut self,
        names: &Names<'_>,
        layout: BasketLayout,
    ) -> io::Result<()> {
        let start = self.pos;
        let key = basket_key_bytes(names);
        self.u32((key + layout.body.stored) as u32)?;
        self.u16(1004)?;
        self.u32(layout.body.decoded as u32)?;
        self.u32(0x7c420000)?;
        self.u16(key as u16)?;
        self.u16(0)?;
        self.u64(start)?;
        self.u64(BEGIN)?;
        self.string(b"TBasket")?;
        self.string(names.field)?;
        self.string(names.tree)?;
        self.u16(3)?;
        self.u32((key + layout.body.decoded) as u32)?;
        let entry_size = if layout.has_offsets {
            layout.rows + 1
        } else {
            layout.data_bytes / layout.rows
        };
        self.u32(entry_size as u32)?;
        self.u32(layout.rows as u32)?;
        self.u32((key + layout.data_bytes) as u32)?;
        self.u8(0)
    }
    pub fn tree(
        &mut self,
        names: &Names<'_>,
        index: &[BasketIndex],
        entries: u64,
    ) -> io::Result<()> {
        let (stored, decoded) = index_sizes(index);
        let tree = self.tree_header(names.tree, entries, stored, decoded)?;
        let branches = self.array(1)?;
        let leaf_start =
            self.tree_branch(names, index, entries, None, CounterReference::default())?;
        self.end_frame(branches)?;
        let aliases = self.array(names.leaf_count())?;
        let mut counter = Counter::default();
        counter.seek(SeekFrom::Start(leaf_start))?;
        let mut references = Encoder {
            sink: &mut counter,
            pos: leaf_start,
            base: self.base,
        };
        for leaf in names.leaves() {
            self.u32(references.leaf(leaf, CounterReference::default())?)?;
        }
        self.end_frame(aliases)?;
        self.tree_footer(tree, names.user_info)
    }

    pub(super) fn tree_header(
        &mut self,
        name: &[u8],
        entries: u64,
        stored: u64,
        decoded: u64,
    ) -> io::Result<u64> {
        let tree = self.begin_frame(20)?;
        self.named(name, b"")?;
        let line = self.begin_frame(2)?;
        self.u16(602)?;
        self.u16(1)?;
        self.u16(1)?;
        self.end_frame(line)?;
        self.fill()?;
        let marker = self.begin_frame(3)?;
        self.u16(1)?;
        self.u16(1)?;
        self.u32(1f32.to_bits())?;
        self.end_frame(marker)?;
        self.u64(entries)?;
        self.u64(decoded)?;
        self.u64(stored)?;
        self.u64(0)?;
        self.u64(0)?;
        self.u64(1f64.to_bits())?;
        self.u32(0)?;
        self.u32(25)?;
        self.u32(0)?;
        self.u32(1000)?;
        self.u32(0)?;
        self.u64(i64::MAX as u64)?;
        self.u64(i64::MAX as u64)?;
        self.u64(0)?;
        self.u64(0)?;
        self.u64(0)?;
        self.u64(1_000_000)?;
        self.u8(0)?;
        self.u8(0)?;
        self.features()?;
        Ok(tree)
    }

    pub(super) fn tree_footer(
        &mut self,
        tree: u64,
        user_info: Option<&super::user_info::Snapshot>,
    ) -> io::Result<()> {
        for _ in 0..5 {
            self.u32(0)?;
        }
        if let Some(info) = user_info {
            info.emit(self)?;
        } else {
            self.u32(0)?;
        }
        self.u32(0)?;
        self.end_frame(tree)
    }

    pub(super) fn tree_branch(
        &mut self,
        names: &Names<'_>,
        index: &[BasketIndex],
        entries: u64,
        explicit_leaf: Option<LeafSpec<'_>>,
        reference: CounterReference,
    ) -> io::Result<u64> {
        let (stored, decoded) = index_sizes(index);
        let capacity = (index.len() + 1).max(10);
        let native = names.native_branch();
        let class = if let Layout::Object(name) = names.layout {
            Some(name)
        } else {
            None
        };
        let (object, _) = self.object(if native.is_some() {
            b"TBranchElement"
        } else if class.is_some() {
            b"TBranchObject"
        } else {
            b"TBranch"
        })?;
        let object_branch = if class.is_some() {
            Some(self.begin_frame(if native.is_some() { 10 } else { 1 })?)
        } else {
            None
        };
        let branch = self.begin_frame(13)?;
        self.named(
            names.field,
            if native.is_some() {
                names.field
            } else {
                names.leaf_title
            },
        )?;
        self.fill()?;
        self.u32(names.compression)?;
        self.u32(32_000)?;
        self.u32(
            if class.is_some() || matches!(names.layout, Layout::CString(_)) || reference.tag != 0 {
                1000
            } else {
                0
            },
        )?;
        self.u32(index.len() as u32)?;
        self.u64(entries)?;
        self.features()?;
        self.u32(0)?;
        self.u32(capacity as u32)?;
        self.u32(0)?;
        self.u64(entries)?;
        self.u64(0)?;
        self.u64(decoded)?;
        self.u64(stored)?;
        let children = self.array(0)?;
        self.end_frame(children)?;
        let leaves = self.array(names.leaf_count())?;
        let leaf_start = self.pos;
        for leaf in explicit_leaf
            .into_iter()
            .chain(names.leaves().filter(|_| explicit_leaf.is_none()))
        {
            self.leaf(leaf, reference)?;
        }
        self.end_frame(leaves)?;
        let resident = self.array(0)?;
        self.end_frame(resident)?;
        self.u8(1)?;
        for i in 0..capacity {
            self.u32(index.get(i).map_or(0, |b| b.bytes))?;
        }
        self.u8(1)?;
        for i in 0..capacity {
            self.u64(if i == index.len() {
                entries
            } else {
                index.get(i).map_or(0, |b| b.first)
            })?;
        }
        self.u8(1)?;
        for i in 0..capacity {
            self.u64(index.get(i).map_or(0, |b| b.seek))?;
        }
        self.string(b"")?;
        self.end_frame(branch)?;
        if let Some(frame) = object_branch {
            self.string(class.unwrap())?;
            if let Some((evidence, branch_type)) = native {
                self.string(b"")?; // Parent name.
                self.string(b"")?; // Contained class name.
                self.u32(evidence.checksum.expect("known ROOT class checksum"))?;
                self.u16(evidence.version)?;
                self.u32(u32::MAX)?; // Top-level branch ID (-1).
                self.u32(branch_type)?; // Ordinary objectwise branch.
                self.u32(u32::MAX)?; // Streamer member type (-1).
                self.u32(0)?; // Maximum entries and count-branch pointers.
                self.u32(0)?;
                self.u32(0)?;
            }
            self.end_frame(frame)?;
        }
        self.end_frame(object)?;
        Ok(leaf_start)
    }

    fn leaf(&mut self, spec: LeafSpec<'_>, counter: CounterReference) -> io::Result<u32> {
        let (object, reference) = self.object(spec.class)?;
        let leaf_frame = self.begin_frame(if spec.object { 4 } else { 1 })?;
        let base = self.begin_frame(2)?;
        self.named(spec.name, spec.title)?;
        self.u32(spec.elements as u32)?;
        self.u32(spec.width as u32)?;
        self.u32(spec.offset as u32)?;
        self.u8(u8::from(counter.maximum.is_some()))?;
        self.u8(u8::from(spec.unsigned))?;
        self.u32(counter.tag)?;
        self.end_frame(base)?;
        if spec.object {
            self.u8(1)?;
        } else if spec.class == b"TLeafElement" {
            self.u32(u32::MAX)?; // Top-level leaf ID (-1).
            self.u32(u32::MAX)?; // Streamer member type (-1).
        } else if spec.class == b"TLeafC" {
            self.u32(0)?;
            self.u32(spec.elements as u32)?;
        } else if let Some(maximum) = counter.maximum {
            self.u32(0)?;
            self.u32(maximum)?;
        } else {
            self.bytes(&[0; 16][..2 * spec.width])?;
        }
        self.end_frame(leaf_frame)?;
        self.end_frame(object)?;
        Ok(reference)
    }

    fn fill(&mut self) -> io::Result<()> {
        let f = self.begin_frame(2)?;
        self.u16(0)?;
        self.u16(1001)?;
        self.end_frame(f)
    }
}

pub(super) fn index_sizes(index: &[BasketIndex]) -> (u64, u64) {
    (
        index.iter().map(|basket| u64::from(basket.bytes)).sum(),
        index
            .iter()
            .map(|basket| u64::from(basket.decoded_bytes))
            .sum(),
    )
}

#[derive(Default)]
pub(super) struct Counter {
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
pub(super) fn tree_size(
    names: &Names<'_>,
    index: &[BasketIndex],
    entries: u64,
) -> io::Result<usize> {
    let key = key_bytes(b"TTree", names.tree, b"", true) as u64;
    let mut counter = Counter::default();
    counter.seek(SeekFrom::Start(key))?;
    let mut e = Encoder {
        sink: &mut counter,
        pos: key,
        base: 0,
    };
    let without_info = Names {
        user_info: None,
        ..*names
    };
    e.tree(&without_info, index, entries)?;
    let base = (e.pos - key) as usize;
    let Some(info) = names.user_info else {
        return Ok(base);
    };
    let size = base + info.added_tree_bytes();
    if key + size as u64 >= 0x4000_0000 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "UserInfo exceeds TTree metadata framing",
        ));
    }
    Ok(size)
}
