use crate::io::{ByteSource, FileSource, check_range};
use crate::resources::{BudgetBuffer, MemoryBudget, OwnerIdentity, Reservation};
use crate::{Accounting, CancellationToken, Error, ErrorKind, ReadOptions, cancellation};
use std::{io, path::Path, rc::Rc};

// Fixed byte arrays used while opening. Parsing uses borrowed metadata slices.
const OPEN_BYTES: u64 = 64 + 60;

/// Open a local ROOT file with an automatic memory budget.
///
/// Use [`RootFile::keys`] to discover names or open a dataset directly with
/// [`RootFile::tree`] or [`RootFile::rntuple`]. For a fixed memory limit,
/// pass [`ReadOptions`] to [`RootFile::open`].
pub fn open(path: impl AsRef<Path>) -> Result<RootFile<FileSource>, Error> {
    RootFile::open(path, ReadOptions::default())
}

/// A ROOT file and its top-level directory.
///
/// Lookups by name use the latest cycle. For a particular cycle, use
/// [`KeyCatalog::key_exact`] on [`key_catalog`](Self::key_catalog) and pass
/// the key to [`object_at`](Self::object_at).
/// Each call to [`directory`](Self::directory) opens one level.
pub struct RootFile<S> {
    source: ReadSource<S>,
    version: u32,
    root_offset: u64,
    end: u64,
    catalog: KeyCatalog,
    accounting: MemoryBudget,
    _owner_charge: Reservation,
}

impl RootFile<FileSource> {
    /// Open a local file with the supplied memory and I/O options.
    pub fn open(path: impl AsRef<Path>, options: ReadOptions) -> Result<Self, Error> {
        cancellation::check(options.cancellation.as_ref(), "opening local source", 0)?;
        let source = FileSource::open(path)
            .map_err(|cause| Error::io("opening local source", 0, 0, cause))?;
        Self::from_source(source, options)
    }
}

impl<S: ByteSource> RootFile<S> {
    /// Read the file header and root directory from a positional byte source.
    pub fn from_source(source: S, mut options: ReadOptions) -> Result<Self, Error> {
        let cancellation = options.cancellation.take();
        cancellation::check(cancellation.as_ref(), "opening ROOT source", 0)?;
        let source = ReadSource {
            source,
            cancellation,
        };
        let base = (std::mem::size_of::<Self>() - std::mem::size_of::<S>()) as u64;
        let accounting = crate::capacity::resolve(options)?;
        let owner_charge = accounting.reserve_at(base, "file owner metadata", 0)?;
        let _workspace = accounting.reserve_at(OPEN_BYTES, "file opening workspace", 0)?;
        let mut header = [0; 64];
        read(&source, 0, &mut header, "ROOT file header")?;
        let mut wire = Wire::new(&header, 0, "ROOT file header");
        if wire.take(4)? != b"root" {
            return Err(wire.bad("ROOT magic"));
        }
        let version = wire.u32()?;
        let wide = version >= 1_000_000;
        let release = if wide { version - 1_000_000 } else { version };
        // The producer release is a container boundary. Embedded classes
        // carry their own versions and must qualify independently.
        if !matches!(release, 30_505 | 40_000..=40_402 | 51_000..=53_438 | 60_000..=64_004) {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "unsupported ROOT file version",
                4,
                4,
            ));
        }
        let begin = u64::from(wire.u32()?);
        let end = wire.position_value(wide)?;
        wire.position_value(wide)?; // free-list seek
        wire.take(8)?; // free-list size and count
        let name_bytes = u64::from(wire.u32()?);
        let units_at = wire.position as u64;
        if wire.take(1)? != [if wide { 8 } else { 4 }] {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "file position width",
                units_at,
                1,
            ));
        }
        if begin < 64
            || end < begin
            || end > source.len()
            || end > i64::MAX as u64
            || name_bytes < 26
        {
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
        read(&source, begin, &mut header[..40], "root TFile key")?;
        let mut bootstrap = Wire::new(&header[..40], begin, "root TFile key");
        let numbers = parse_key_numbers(&mut bootstrap, false)?;
        if bootstrap.string()? != b"TFile"
            || numbers.offset != begin
            || numbers.parent_offset != 0
            || u64::from(numbers.record_bytes) < name_bytes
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
        // Before TDirectory acquired its UUID, the record ended after
        // the three 32-bit or 64-bit file positions.
        let length = directory_bytes(&directory);
        if u64::from(numbers.record_bytes) != name_bytes + length as u64 {
            return Err(bootstrap.bad("inconsistent root TFile record"));
        }
        let mut wire = Wire::new(&directory, directory_offset, "root directory header");
        let directory = parse_directory(&mut wire)?;
        if u64::from(directory.name_bytes) != name_bytes
            || directory.seek != begin
            || directory.parent != 0
        {
            return Err(wire.bad("inconsistent root directory identity"));
        }
        let list_offset = directory.list;
        let list_bytes = directory.list_bytes;
        if list_offset == 0
            || list_bytes < 30
            || list_offset < begin
            || list_offset
                .checked_add(list_bytes as u64)
                .is_none_or(|stop| stop > end)
        {
            return Err(wire.bad("missing or invalid finalized key list"));
        }
        accounting.check_at(
            list_bytes as u64 + index_control_bytes(),
            "root key list and opening workspace",
            list_offset,
        )?;
        let mut key_data = accounting.allocate_at(list_bytes, "root key list", list_offset)?;
        read(
            &source,
            list_offset,
            key_data.as_mut_slice(),
            "root key list",
        )?;
        let (list_start, count) =
            validate_key_list(key_data.as_slice(), list_offset, begin, begin, end, version)?;
        let catalog = KeyCatalog::new(key_data, list_start, list_offset, count, begin)?;
        source.check("opening ROOT source", begin)?;
        Ok(Self {
            source,
            version,
            root_offset: begin,
            end,
            catalog,
            accounting,
            _owner_charge: owner_charge,
        })
    }

    pub fn version(&self) -> u32 {
        self.version
    }
    pub fn source(&self) -> &S {
        &self.source.source
    }
    pub(crate) fn checked_source(&self) -> &ReadSource<S> {
        &self.source
    }
    pub(crate) fn check_cancelled(&self, context: &'static str, offset: u64) -> Result<(), Error> {
        self.source.check(context, offset)
    }
    pub(crate) fn cancellation(&self) -> Option<&CancellationToken> {
        self.source.cancellation.as_ref()
    }
    pub(crate) fn read_at(
        &self,
        offset: u64,
        dst: &mut [u8],
        context: &'static str,
    ) -> Result<(), Error> {
        read(&self.source, offset, dst, context)
    }
    pub(crate) fn source_end(&self) -> u64 {
        self.end
    }
    pub(crate) fn source_begin(&self) -> u64 {
        self.root_offset
    }
    /// Read the file's StreamerInfo key separately from the directory listing.
    /// The returned bytes count against the file budget until dropped.
    pub(crate) fn source_catalog(&self) -> Result<crate::SourceCatalog, Error> {
        self.read_source_catalog(false)
    }
    pub(crate) fn collection_catalog(&self) -> Result<crate::SourceCatalog, Error> {
        self.read_source_catalog(true)
    }
    fn read_source_catalog(&self, allow_empty: bool) -> Result<crate::SourceCatalog, Error> {
        let (wide, at, width) = if self.version >= 1_000_000 {
            (true, 45, 12)
        } else {
            (false, 37, 8)
        };
        let _workspace = self
            .accounting
            .reserve_at(12, "StreamerInfo header workspace", at)?;
        let mut location = [0; 12];
        read(
            &self.source,
            at,
            &mut location[..width],
            "StreamerInfo location",
        )?;
        let mut header = Wire::new(&location[..width], at, "StreamerInfo location");
        let offset = header.position_value(wide)?;
        let len = header.u32()? as usize;
        if allow_empty && offset == 0 && len == 0 {
            return crate::SourceCatalog::empty(&self.accounting);
        }
        if offset < self.root_offset
            || len < 26
            || offset
                .checked_add(len as u64)
                .is_none_or(|end| end > self.end)
        {
            return Err(Error::new(
                ErrorKind::Malformed,
                "StreamerInfo extent",
                offset,
                len as u64,
            ));
        }
        let mut data = self
            .accounting
            .allocate_at(len, "StreamerInfo record", offset)?;
        read(
            &self.source,
            offset,
            data.as_mut_slice(),
            "StreamerInfo record",
        )?;
        let mut wire = Wire::new(data.as_slice(), offset, "StreamerInfo key");
        // Geant4's ROOT 4 container writes cycle zero on this internal key.
        let key = parse_key_header(&mut wire, self.version == 40_000)?;
        if key.offset != offset
            || key.parent_offset != self.root_offset
            || key.record_bytes as usize != len
            || key.class_name != b"TList"
            || key.name != b"StreamerInfo"
        {
            return Err(wire.bad("StreamerInfo key identity"));
        }
        let key_bytes = key.key_bytes as usize;
        let logical = key.object_bytes as usize;
        let stored = key.compressed_extent();
        let data = crate::compression::expand(
            data,
            key_bytes,
            logical,
            &self.accounting,
            offset,
            self.cancellation(),
        )?;
        crate::SourceCatalog::parse(data, key_bytes, offset).map_err(|error| match stored {
            Some(stored) => stored.attribute(error),
            None => error,
        })
    }
    /// Load a checked key from its owning directory and validate its physical payload.
    pub(crate) fn payload_in(
        &self,
        key: &KeyDescriptor<'_>,
        class: &[u8],
        directory_offset: u64,
    ) -> Result<BudgetBuffer, Error> {
        if !key
            .owner
            .is_some_and(|owner| std::ptr::eq(owner, self.accounting.identity()))
            || key.parent_offset != directory_offset
        {
            return Err(Error::new(
                ErrorKind::InvalidHandle,
                "key belongs to another file or directory",
                key.offset,
                key.record_bytes as u64,
            ));
        }
        if key.class_name != class {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "object key class differs from the requested class",
                key.offset,
                key.record_bytes as u64,
            ));
        }
        let mut header = self.accounting.allocate_at(
            key.key_bytes as usize,
            "physical object key",
            key.offset,
        )?;
        read(
            &self.source,
            key.offset,
            header.as_mut_slice(),
            "physical object key",
        )?;
        let bytes = header.as_slice();
        if bytes[..16] != key.serialized[..16]
            || bytes[18..] != key.serialized[18..]
            || i16::from_be_bytes([bytes[16], bytes[17]]).checked_abs() != Some(key.cycle)
        {
            return Err(Error::new(
                ErrorKind::Malformed,
                "object key differs from index descriptor",
                key.offset,
                key.key_bytes as u64,
            ));
        }
        drop(header);
        let offset = key.offset + key.key_bytes as u64;
        let stored = (key.record_bytes - u32::from(key.key_bytes)) as usize;
        let mut payload = self
            .accounting
            .allocate_at(stored, "object payload", offset)?;
        read(
            &self.source,
            offset,
            payload.as_mut_slice(),
            "object payload",
        )?;
        crate::compression::expand(
            payload,
            0,
            key.object_bytes as usize,
            &self.accounting,
            offset,
            self.cancellation(),
        )
    }
    pub fn accounting(&self) -> Accounting {
        self.accounting.snapshot()
    }

    pub fn memory_budget(&self) -> MemoryBudget {
        self.accounting.clone()
    }
    pub fn budget_basis(&self) -> crate::BudgetBasis {
        self.accounting.basis()
    }
    pub fn key_catalog(&self) -> KeyCatalog {
        self.catalog.clone()
    }

    /// Borrow the root directory to use the same operations at every level.
    pub fn root_directory(&self) -> Directory<'_, S> {
        Directory {
            file: self,
            offset: self.root_offset,
            catalog: self.catalog.clone(),
        }
    }

    /// Open one child of the root directory. Slashes in the name are literal.
    pub fn directory(&self, name: impl AsRef<[u8]>) -> Result<Directory<'_, S>, Error> {
        self.root_directory().directory(name)
    }

    /// Read the latest cycle of a standalone record using the standard decoders.
    ///
    /// ```
    /// # fn main() -> Result<(), froot::Error> {
    /// # let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/conventional_records/records.root");
    /// let file = froot::open(path)?;
    /// let event = file.record("record")?;
    /// let energy = event.get::<f64>("energy")?;
    /// let x = event.get::<f64>(["point", "x"])?;
    /// # assert_eq!(x, 3.25);
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// For classes with custom streamers use [`record_with_registry`](Self::record_with_registry).
    pub fn record(&self, name: impl AsRef<[u8]>) -> Result<crate::LoadedObject, Error> {
        self.root_directory().record(name)
    }

    /// Read a specific cycle of a record at the file root.
    pub fn record_at(&self, key: &KeyDescriptor<'_>) -> Result<crate::LoadedObject, Error> {
        self.root_directory().record_at(key)
    }

    /// Read a record using custom decoders or a stricter metadata policy.
    pub fn record_with_registry(
        &self,
        name: impl AsRef<[u8]>,
        registry: &crate::DecoderRegistry,
    ) -> Result<crate::LoadedObject, Error> {
        self.root_directory().record_with_registry(name, registry)
    }

    /// Read a named object from the root directory's latest key cycle.
    pub fn object<T: crate::NamedObject>(&self, name: impl AsRef<[u8]>) -> Result<T, Error> {
        self.root_directory().object(name)
    }

    /// Read a named object at an explicit root key, including its selected cycle.
    pub fn object_at<T: crate::NamedObject>(&self, key: &KeyDescriptor<'_>) -> Result<T, Error> {
        self.root_directory().object_at(key)
    }

    /// Open the latest cycle of a TTree by its literal stored name.
    pub fn tree(&self, name: impl AsRef<[u8]>) -> Result<crate::TTree<'_, S>, Error> {
        self.root_directory().tree(name)
    }

    /// Open the latest cycle of an RNTuple by its literal stored name.
    pub fn rntuple(&self, name: impl AsRef<[u8]>) -> Result<crate::RNTuple<'_, S>, Error> {
        self.root_directory().rntuple(name)
    }

    /// Inspect a finalized RNTuple key from the root directory of this file.
    pub fn open_rntuple(&self, key: &KeyDescriptor<'_>) -> Result<crate::RNTuple<'_, S>, Error> {
        crate::rntuple::open(self, self.root_offset, key, None)
    }

    /// Open a finalized RNTuple and bind its streamed fields to exact registered decoders.
    pub fn open_rntuple_with_registry(
        &self,
        key: &KeyDescriptor<'_>,
        registry: &crate::DecoderRegistry,
    ) -> Result<crate::RNTuple<'_, S>, Error> {
        crate::rntuple::open(self, self.root_offset, key, Some(registry))
    }

    pub fn keys(&self) -> Keys<'_> {
        self.catalog.keys()
    }
}

pub(crate) struct ReadSource<S> {
    source: S,
    cancellation: Option<CancellationToken>,
}

impl<S> ReadSource<S> {
    fn check(&self, context: &'static str, offset: u64) -> Result<(), Error> {
        cancellation::check(self.cancellation.as_ref(), context, offset)
    }
}

impl<S: ByteSource> ByteSource for ReadSource<S> {
    fn len(&self) -> u64 {
        self.source.len()
    }

    fn read_exact_at(&self, offset: u64, dst: &mut [u8]) -> io::Result<()> {
        cancellation::check_io(self.cancellation.as_ref())?;
        self.source.read_exact_at(offset, dst)?;
        cancellation::check_io(self.cancellation.as_ref())
    }
}

/// A directory view owned by an opened file. Names are literal bytes; lookup
/// never infers a hierarchy or cycle from punctuation in a name.
pub struct Directory<'a, S> {
    file: &'a RootFile<S>,
    offset: u64,
    catalog: KeyCatalog,
}

impl<'a, S: ByteSource> Directory<'a, S> {
    pub fn offset(&self) -> u64 {
        self.offset
    }

    pub fn keys(&self) -> Keys<'_> {
        self.catalog.keys()
    }
    pub fn key_catalog(&self) -> KeyCatalog {
        self.catalog.clone()
    }

    /// Read a named object by exact stored name, choosing the latest cycle.
    pub fn object<T: crate::NamedObject>(&self, name: impl AsRef<[u8]>) -> Result<T, Error> {
        self.object_at(&self.require_key(name.as_ref())?)
    }

    /// Read a named object at an explicit key from this directory.
    /// Use [`keys`](Self::keys) to discover names and classes or
    /// [`key_exact`](Self::key_exact) to select a specific cycle.
    pub fn object_at<T: crate::NamedObject>(&self, key: &KeyDescriptor<'_>) -> Result<T, Error> {
        if !key.belongs_to(self.file.accounting.identity()) || key.parent_offset() != self.offset {
            return Err(Error::new(
                ErrorKind::InvalidHandle,
                "key belongs to another file or directory",
                key.offset(),
                u64::from(key.key_bytes()),
            ));
        }
        self.file
            .check_cancelled("decoding named object", key.offset())?;
        let value = crate::objects::decode(self, key)?;
        self.file
            .check_cancelled("publishing named object", key.offset())?;
        Ok(value)
    }

    pub(crate) fn member_catalog(&self) -> Result<crate::SourceCatalog, Error> {
        self.file.collection_catalog()
    }

    pub(crate) fn object_budget(&self) -> MemoryBudget {
        self.file.memory_budget()
    }

    pub(crate) fn named_object_context(
        &self,
    ) -> Result<(crate::SourceCatalog, MemoryBudget), Error> {
        Ok((self.file.source_catalog()?, self.file.memory_budget()))
    }

    pub(crate) fn named_object_payload(
        &self,
        key: &KeyDescriptor<'_>,
        class: &[u8],
    ) -> Result<BudgetBuffer, Error> {
        self.file.payload_in(key, class, self.offset)
    }

    /// Read a record by its literal key name, choosing the latest cycle.
    pub fn record(&self, name: impl AsRef<[u8]>) -> Result<crate::LoadedObject, Error> {
        self.record_at(&self.require_key(name.as_ref())?)
    }

    /// Read a specific cycle with the standard decoders.
    pub fn record_at(&self, key: &KeyDescriptor<'_>) -> Result<crate::LoadedObject, Error> {
        self.load_object(&self.prepare_object(key, &crate::DecoderRegistry::standard())?)
    }

    /// Read a record using custom decoders or a stricter metadata policy.
    pub fn record_with_registry(
        &self,
        name: impl AsRef<[u8]>,
        registry: &crate::DecoderRegistry,
    ) -> Result<crate::LoadedObject, Error> {
        let key = self.require_key(name.as_ref())?;
        self.load_object(&self.prepare_object(&key, registry)?)
    }

    /// Prepare a standalone object stored in this directory.
    pub fn prepare_object(
        &self,
        key: &KeyDescriptor<'_>,
        registry: &crate::DecoderRegistry,
    ) -> Result<crate::ObjectPlan, Error> {
        self.file
            .prepare_object_in(key, registry, self.key_catalog())
    }

    /// Load a prepared object belonging to this directory and file owner.
    pub fn load_object(&self, plan: &crate::ObjectPlan) -> Result<crate::LoadedObject, Error> {
        if plan.directory_offset() != self.offset {
            return Err(Error::new(
                ErrorKind::InvalidHandle,
                "object plan belongs to another directory",
                plan.directory_offset(),
                0,
            ));
        }
        self.file.load_object(plan)
    }

    /// Open a TTree key from this file and directory.
    pub fn open_tree(&self, key: &KeyDescriptor<'_>) -> Result<crate::TTree<'a, S>, Error> {
        self.file.open_tree_in(self.offset, key)
    }

    /// Open the latest cycle of a TTree by its literal stored name.
    pub fn tree(&self, name: impl AsRef<[u8]>) -> Result<crate::TTree<'a, S>, Error> {
        self.open_tree(&self.require_key(name.as_ref())?)
    }

    /// Open the latest cycle of an RNTuple by its literal stored name.
    pub fn rntuple(&self, name: impl AsRef<[u8]>) -> Result<crate::RNTuple<'a, S>, Error> {
        self.open_rntuple(&self.require_key(name.as_ref())?)
    }

    /// Inspect a finalized RNTuple key from this file and directory.
    pub fn open_rntuple(&self, key: &KeyDescriptor<'_>) -> Result<crate::RNTuple<'a, S>, Error> {
        crate::rntuple::open(self.file, self.offset, key, None)
    }

    /// Open a finalized RNTuple in this directory with exact registered decoders.
    pub fn open_rntuple_with_registry(
        &self,
        key: &KeyDescriptor<'_>,
        registry: &crate::DecoderRegistry,
    ) -> Result<crate::RNTuple<'a, S>, Error> {
        crate::rntuple::open(self.file, self.offset, key, Some(registry))
    }

    /// Open an existing child directory by its literal name.
    pub fn directory(&self, name: impl AsRef<[u8]>) -> Result<Directory<'a, S>, Error> {
        self.open_directory(&self.require_key(name.as_ref())?)
    }

    /// Open only a supported directory key from this owner and this directory.
    /// The returned view borrows the file, not its parent view; dropping either
    /// directory releases its own charged index without invalidating the other.
    pub fn open_directory(&self, key: &KeyDescriptor<'_>) -> Result<Directory<'a, S>, Error> {
        if !key
            .owner
            .is_some_and(|owner| std::ptr::eq(owner, self.file.accounting.identity()))
            || key.parent_offset != self.offset
        {
            return Err(Error::new(
                ErrorKind::InvalidHandle,
                "key belongs to another file or directory",
                key.offset,
                u64::from(key.key_bytes),
            ));
        }
        if key.class_name != b"TDirectory" {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "key has no supported directory interpretation",
                key.offset,
                u64::from(key.record_bytes),
            ));
        }
        if !matches!(key.object_bytes, 30 | 42 | 48 | 60)
            || key.record_bytes - u32::from(key.key_bytes) != key.object_bytes
        {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "directory header layout or compression",
                key.offset,
                u64::from(key.record_bytes),
            ));
        }
        let scope = &self.file.accounting;
        let _workspace = scope.reserve_at(60, "directory opening workspace", key.offset)?;
        {
            let mut header = scope.allocate_at(
                usize::from(key.key_bytes),
                "directory physical key",
                key.offset,
            )?;
            read(
                &self.file.source,
                key.offset,
                header.as_mut_slice(),
                "directory physical key",
            )?;
            // KEEP is an index property: ROOT can negate the index cycle
            // without patching the physical key. All other header bytes and
            // the positive cycle identity must still match exactly.
            let physical_cycle =
                i16::from_be_bytes([header.as_slice()[16], header.as_slice()[17]]).checked_abs();
            if header.as_slice()[..16] != key.serialized[..16]
                || header.as_slice()[18..] != key.serialized[18..]
                || physical_cycle != Some(key.cycle)
            {
                return Err(Error::new(
                    ErrorKind::Malformed,
                    "directory key differs from its index descriptor",
                    key.offset,
                    u64::from(key.key_bytes),
                ));
            }
        }
        let body_offset = key
            .offset
            .checked_add(u64::from(key.key_bytes))
            .ok_or_else(|| {
                Error::new(
                    ErrorKind::Malformed,
                    "directory header offset overflow",
                    key.offset,
                    60,
                )
            })?;
        let mut storage = [0; 60];
        let body = &mut storage[..key.object_bytes as usize];
        read(&self.file.source, body_offset, body, "directory header")?;
        let mut wire = Wire::new(body, body_offset, "directory header");
        if body.len() != directory_bytes(body) {
            return Err(wire.bad("inconsistent directory record size"));
        }
        let directory = parse_directory(&mut wire)?;
        if directory.name_bytes != u32::from(key.key_bytes)
            || directory.seek != key.offset
            || directory.parent != self.offset
        {
            return Err(wire.bad("inconsistent directory identity"));
        }
        let list_offset = directory.list;
        let list_bytes = directory.list_bytes;
        if (list_offset == 0) != (list_bytes == 0)
            || (list_offset != 0
                && (list_bytes < 30
                    || list_offset < self.file.root_offset
                    || list_offset
                        .checked_add(list_bytes as u64)
                        .is_none_or(|end| end > self.file.end)))
        {
            return Err(wire.bad("invalid directory key list extent"));
        }
        scope.check_at(
            list_bytes as u64 + index_control_bytes(),
            "directory key list",
            list_offset,
        )?;
        let mut bytes = scope.allocate_at(list_bytes, "directory key list", list_offset)?;
        let (start, count) = if list_bytes == 0 {
            (0, 0)
        } else {
            read(
                &self.file.source,
                list_offset,
                bytes.as_mut_slice(),
                "directory key list",
            )?;
            validate_key_list(
                bytes.as_slice(),
                list_offset,
                key.offset,
                self.file.root_offset,
                self.file.end,
                self.file.version,
            )?
        };
        let catalog = KeyCatalog::new(bytes, start, list_offset, count, key.offset)?;
        Ok(Directory {
            file: self.file,
            offset: key.offset,
            catalog,
        })
    }

    pub fn key_latest(&self, name: &[u8]) -> Result<Option<KeyDescriptor<'_>>, Error> {
        self.catalog.key_latest(name)
    }

    pub(crate) fn require_key(&self, name: &[u8]) -> Result<KeyDescriptor<'_>, Error> {
        self.key_latest(name)?.ok_or_else(|| {
            Error::new(
                ErrorKind::InvalidRequest,
                "stored key not found",
                self.offset,
                0,
            )
        })
    }

    pub fn key_exact(&self, name: &[u8], cycle: i16) -> Result<Option<KeyDescriptor<'_>>, Error> {
        self.catalog.key_exact(name, cycle)
    }
}

/// Immutable, shared directory metadata. Clones retain the same allocation
/// and controller after the reader is dropped; getters perform no source I/O.
#[derive(Clone)]
pub struct KeyCatalog {
    index: Rc<KeyIndex>,
}

struct KeyIndex {
    bytes: BudgetBuffer,
    start: usize,
    offset: u64,
    count: usize,
    parent: u64,
    _control_charge: Reservation,
}

fn index_control_bytes() -> u64 {
    (std::mem::size_of::<KeyIndex>() + 2 * std::mem::size_of::<usize>()) as u64
}

impl KeyCatalog {
    fn new(
        bytes: BudgetBuffer,
        start: usize,
        offset: u64,
        count: usize,
        parent: u64,
    ) -> Result<Self, Error> {
        let charge =
            bytes
                .budget()
                .reserve_at(index_control_bytes(), "key catalog metadata", offset)?;
        Ok(Self {
            index: Rc::new(KeyIndex {
                bytes,
                start,
                offset,
                count,
                parent,
                _control_charge: charge,
            }),
        })
    }
    pub fn keys(&self) -> Keys<'_> {
        Keys {
            wire: Wire {
                bytes: self.index.bytes.as_slice(),
                position: self.index.start,
                origin: self.index.offset,
                context: "directory key descriptor",
            },
            remaining: self.index.count,
            owner: self.index.bytes.budget().identity(),
        }
    }
    pub fn directory_offset(&self) -> u64 {
        self.index.parent
    }
    pub fn key_latest(&self, name: &[u8]) -> Result<Option<KeyDescriptor<'_>>, Error> {
        self.lookup(name, None)
    }
    pub fn key_exact(&self, name: &[u8], cycle: i16) -> Result<Option<KeyDescriptor<'_>>, Error> {
        if cycle <= 0 {
            return Err(Error::new(
                ErrorKind::InvalidRequest,
                "key cycle must be positive",
                self.index.parent,
                0,
            ));
        }
        self.lookup(name, Some(cycle))
    }
    fn lookup(&self, name: &[u8], cycle: Option<i16>) -> Result<Option<KeyDescriptor<'_>>, Error> {
        let mut selected: Option<KeyDescriptor<'_>> = None;
        let mut ambiguous = false;
        for key in self.keys() {
            let key = key?;
            if key.name() != name || cycle.is_some_and(|cycle| key.cycle() != cycle) {
                continue;
            }
            if let Some(previous) = selected {
                if key.cycle() == previous.cycle() {
                    ambiguous = true;
                    continue;
                }
                if key.cycle() < previous.cycle() {
                    continue;
                }
            }
            selected = Some(key);
            ambiguous = false;
        }
        if let Some(key) = selected.filter(|_| ambiguous) {
            return Err(Error::new(
                ErrorKind::Malformed,
                "ambiguous duplicate key cycle",
                key.offset(),
                u64::from(key.key_bytes()),
            ));
        }
        Ok(selected)
    }
}

pub(crate) fn read(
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
    owner: Option<&'a OwnerIdentity>,
    serialized: &'a [u8],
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
    pub(crate) fn belongs_to(self, owner: &OwnerIdentity) -> bool {
        self.owner.is_some_and(|actual| std::ptr::eq(owner, actual))
    }

    pub(crate) fn compressed_extent(self) -> Option<crate::compression::StoredExtent> {
        (self.object_bytes > self.record_bytes - u32::from(self.key_bytes)).then_some(
            crate::compression::StoredExtent {
                offset: self.offset,
                bytes: self.record_bytes as u64,
            },
        )
    }
    pub(crate) fn attribute_payload_error(self, error: Error) -> Error {
        match self.compressed_extent() {
            Some(stored) => stored.attribute(error),
            None => error,
        }
    }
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
    /// Exact serialized directory-index key header, without a payload or source read.
    pub fn raw_header(self) -> &'a [u8] {
        self.serialized
    }
    pub fn parent_offset(self) -> u64 {
        self.parent_offset
    }
    pub fn key_version(self) -> u16 {
        u16::from_be_bytes([self.serialized[4], self.serialized[5]])
    }
    /// ROOT's packed timestamp, without timezone or display transformation.
    pub fn timestamp_raw(self) -> u32 {
        u32::from_be_bytes([
            self.serialized[10],
            self.serialized[11],
            self.serialized[12],
            self.serialized[13],
        ])
    }
    /// Signed on-file cycle. Negative values carry ROOT's KEEP flag.
    pub fn stored_cycle(self) -> i16 {
        i16::from_be_bytes([self.serialized[16], self.serialized[17]])
    }
}

/// Descriptor iteration borrows the owner's charged metadata, without copies.
pub struct Keys<'a> {
    wire: Wire<'a>,
    remaining: usize,
    owner: &'a OwnerIdentity,
}
impl<'a> Iterator for Keys<'a> {
    type Item = Result<KeyDescriptor<'a>, Error>;
    fn next(&mut self) -> Option<Self::Item> {
        if self.remaining == 0 {
            return None;
        }
        self.remaining -= 1;
        Some(parse_key(&mut self.wire).map(|mut key| {
            key.owner = Some(self.owner);
            key
        }))
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.remaining, Some(self.remaining))
    }
}
impl ExactSizeIterator for Keys<'_> {}
impl std::iter::FusedIterator for Keys<'_> {}

fn parse_key<'a>(wire: &mut Wire<'a>) -> Result<KeyDescriptor<'a>, Error> {
    parse_key_header(wire, false)
}

fn parse_key_header<'a>(
    wire: &mut Wire<'a>,
    allow_zero_cycle: bool,
) -> Result<KeyDescriptor<'a>, Error> {
    let start = wire.position;
    let KeyNumbers {
        record_bytes,
        object_bytes,
        key_bytes,
        cycle,
        kept,
        offset,
        parent_offset,
    } = parse_key_numbers(wire, allow_zero_cycle)?;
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
        owner: None,
        serialized: &wire.bytes[start..stop],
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

fn validate_key_list(
    bytes: &[u8],
    offset: u64,
    parent: u64,
    begin: u64,
    end: u64,
    file_version: u32,
) -> Result<(usize, usize), Error> {
    let mut list = Wire::new(bytes, offset, "directory key list");
    let list_key = parse_key(&mut list)?;
    if list_key.offset != offset
        || list_key.parent_offset != parent
        || list_key.record_bytes as usize != bytes.len()
    {
        return Err(list.bad("inconsistent key list record"));
    }
    if list_key.object_bytes != list_key.record_bytes - u32::from(list_key.key_bytes) {
        return Err(Error::new(
            ErrorKind::Unsupported,
            "compressed directory key list",
            offset,
            bytes.len() as u64,
        ));
    }
    let count = list.u32()? as usize;
    if count > list.remaining() / 26 {
        return Err(list.bad("key count exceeds key list"));
    }
    let start = list.position;
    for _ in 0..count {
        let key = parse_key(&mut list)?;
        if key.offset < begin
            || key
                .offset
                .checked_add(u64::from(key.record_bytes))
                .is_none_or(|stop| stop > end)
            || key.parent_offset != parent
        {
            return Err(list.bad("key record outside directory or file extent"));
        }
    }
    // ROOT reserves eight additional bytes for indexes written in large files.
    let root_padding = file_version >= 1_000_000 && list.remaining() == 8;
    // uproot's 6.24.00 profile reserves zero-filled space for directory growth.
    let uproot_padding = matches!(file_version, 62_400 | 1_062_400)
        && bytes[list.position..].iter().all(|&byte| byte == 0);
    if list.remaining() != 0 && !root_padding && !uproot_padding {
        return Err(list.bad("trailing key list bytes"));
    }
    Ok((start, count))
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

struct DirectoryNumbers {
    name_bytes: u32,
    list_bytes: usize,
    seek: u64,
    parent: u64,
    list: u64,
}

// The directory version determines the position width and the space
// reserved after those positions for the UUID and future wide offsets.
fn directory_bytes(bytes: &[u8]) -> usize {
    match u16::from_be_bytes([bytes[0], bytes[1]]) {
        1 => 30,
        1001 => 42,
        3 => 48,
        _ => 60,
    }
}

fn parse_directory(wire: &mut Wire<'_>) -> Result<DirectoryNumbers, Error> {
    let wide = match wire.u16()? {
        1 | 3..=5 => false,
        1001 | 1004 | 1005 => true,
        _ => {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "directory header version",
                wire.origin,
                2,
            ));
        }
    };
    wire.take(8)?; // creation/modification timestamps
    let list_bytes = wire.u32()? as usize;
    let name_bytes = wire.u32()?;
    let seek = wire.position_value(wide)?;
    let parent = wire.position_value(wide)?;
    let list = wire.position_value(wide)?;
    Ok(DirectoryNumbers {
        name_bytes,
        list_bytes,
        seek,
        parent,
        list,
    })
}

pub(crate) const KEY_PARENT_LIMIT: u64 = 1 << 48;

fn parse_key_numbers(wire: &mut Wire<'_>, allow_zero_cycle: bool) -> Result<KeyNumbers, Error> {
    let start = wire.position;
    let record_bytes = wire.u32()?;
    let wide = match wire.u16()? {
        2..=4 => false,
        1002..=1004 => true,
        _ => {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "ROOT key version",
                wire.origin + start as u64 + 4,
                2,
            ));
        }
    };
    let object_bytes = wire.u32()?;
    wire.take(4)?; // timestamp
    let key_bytes = wire.u16()?;
    let stored_cycle = wire.u16()? as i16;
    let kept = stored_cycle < 0;
    let cycle = stored_cycle
        .checked_abs()
        .ok_or_else(|| wire.bad("invalid key cycle magnitude"))?;
    let offset = wire.position_value(wide)?;
    let parent_offset = wire.position_value(wide)?;
    if parent_offset >= KEY_PARENT_LIMIT {
        return Err(Error::new(
            ErrorKind::Unsupported,
            "ROOT key process-ID offset",
            wire.origin + start as u64 + 26,
            8,
        ));
    }
    if record_bytes > i32::MAX as u32
        || object_bytes > i32::MAX as u32
        || key_bytes < if wide { 34 } else { 26 }
        || key_bytes > i16::MAX as u16
        || record_bytes < u32::from(key_bytes)
        || (cycle == 0 && !allow_zero_cycle)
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
    fn position_value(&mut self, wide: bool) -> Result<u64, Error> {
        if wide {
            Ok(u64::from_be_bytes(self.take(8)?.try_into().unwrap()))
        } else {
            Ok(u64::from(self.u32()?))
        }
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
