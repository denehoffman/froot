use std::cell::{Cell, RefCell};
use std::fmt;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::codec::{RootKeyedObjectDecoder, RootObjectDecoder, RootRegistry};
use crate::key::Key;
use crate::raw::file::{DirectoryHeader, FileHeader, read_directory_header};
use crate::raw::key::{read_key_record, read_keys_list, read_object_payload};
use crate::rootio::streamer::StreamerRegistry;
use crate::source::Source;
use crate::writer::PendingWriter;
use crate::{Error, ErrorContext, FormatErrorKind, Result};

mod read;
mod write;

/// Opened ROOT file handle.
///
/// The initial implementation validates the file header and stores the source
/// for later key and object decoding. Higher-level directory, key, and tree
/// APIs will build on top of this type.
///
/// `File::open(path)` is the preferred full-capability constructor. It enables
/// sequential reads together with path-backed features that reopen the file for
/// deferred or parallel work, such as [`crate::Selection::plan_batches`],
/// [`crate::Selection::par_batches`], [`crate::Branch::par_iter`], and
/// [`crate::Branch::par_iter_jagged`].
///
/// `File::from_reader(reader)` supports the same sequential metadata, branch,
/// selection, row, and bounded-memory batch APIs, but it does not expose
/// features that require reopening the underlying source by path.
pub struct File {
    path: Option<PathBuf>,
    state: RefCell<Option<Rc<FileState>>>,
    header: RefCell<Option<FileHeader>>,
    pending_writer: RefCell<Option<PendingWriter>>,
    registry: RootRegistry,
    is_closed: Cell<bool>,
}

pub(crate) struct FileState {
    pub(crate) path: Option<PathBuf>,
    pub(crate) source: RefCell<Source>,
    streamer_record: Option<(u64, u32)>,
    file_streamer_registry: RefCell<Option<Rc<StreamerRegistry>>>,
    registry: RootRegistry,
}

impl fmt::Debug for FileState {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("FileState")
            .field("path", &self.path)
            .field("streamer_record", &self.streamer_record)
            .field(
                "has_cached_streamers",
                &self.file_streamer_registry.borrow().is_some(),
            )
            .field(
                "user_streamer_count",
                &self.registry.user_streamers.borrow().len(),
            )
            .field(
                "user_decoder_count",
                &self.registry.user_decoders.borrow().len(),
            )
            .field(
                "user_keyed_decoder_count",
                &self.registry.user_keyed_decoders.borrow().len(),
            )
            .field(
                "user_keyed_encoder_count",
                &self.registry.user_keyed_encoders.borrow().len(),
            )
            .finish_non_exhaustive()
    }
}

impl FileState {
    pub(crate) fn open(path: PathBuf) -> Result<Rc<Self>> {
        let source = Source::open(path.as_path())?;
        let (state, _header) = File::open_reader_state(source, RootRegistry::new())?;
        Ok(state)
    }

    pub(crate) fn path_context(&self) -> ErrorContext {
        self.path
            .clone()
            .map(|path| ErrorContext::default().with_file_path(path))
            .unwrap_or_default()
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn streamer_registry(&self) -> Result<Rc<StreamerRegistry>> {
        let file_registry = if let Some(registry) = self.file_streamer_registry.borrow().as_ref() {
            Rc::clone(registry)
        } else {
            let registry = if let Some((seek_info, nbytes_info)) = self.streamer_record {
                let mut source = self.source.borrow_mut();
                let key = read_key_record(source.reader_mut(), seek_info, nbytes_info)
                    .map_err(|error| error.with_context(self.path_context()))?;
                let payload = read_object_payload(source.reader_mut(), &key)
                    .map_err(|error| error.with_context(self.path_context()))?;

                crate::rootio::streamer::decode_streamer_registry(
                    &payload,
                    key.payload_offset(),
                    u32::from(key.key_len()),
                )
                .map_err(|error| error.with_context(self.path_context()))?
            } else {
                StreamerRegistry::default()
            };

            let registry = Rc::new(registry);
            *self.file_streamer_registry.borrow_mut() = Some(Rc::clone(&registry));
            registry
        };

        let mut merged = file_registry.as_ref().clone();
        merged.extend_from(&self.registry.user_streamers.borrow());
        Ok(Rc::new(merged))
    }

    pub(crate) fn streamer_versions(&self, class_name: &str) -> Option<Vec<i16>> {
        self.streamer_registry().ok()?.versions(class_name)
    }

    pub(crate) fn user_decoder(
        &self,
        class_name: &str,
        class_version: i16,
    ) -> Option<Rc<dyn RootObjectDecoder>> {
        self.registry
            .user_decoders
            .borrow()
            .iter()
            .find(|decoder| {
                decoder.class_name() == class_name && decoder.class_version() == class_version
            })
            .cloned()
    }

    pub(crate) fn user_decoder_for_versions(
        &self,
        class_name: &str,
        versions: &[i16],
    ) -> Option<(i16, Rc<dyn RootObjectDecoder>)> {
        versions.iter().find_map(|version| {
            self.user_decoder(class_name, *version)
                .map(|decoder| (*version, decoder))
        })
    }

    pub(crate) fn user_decoder_versions(&self, class_name: &str) -> Vec<i16> {
        let mut versions: Vec<_> = self
            .registry
            .user_decoders
            .borrow()
            .iter()
            .filter(|decoder| decoder.class_name() == class_name)
            .map(|decoder| decoder.class_version())
            .collect();
        versions.sort_unstable();
        versions.dedup();
        versions
    }

    pub(crate) fn user_keyed_decoder(
        &self,
        class_name: &str,
    ) -> Option<Rc<dyn RootKeyedObjectDecoder>> {
        self.registry
            .user_keyed_decoders
            .borrow()
            .iter()
            .rev()
            .find(|decoder| decoder.class_name() == class_name)
            .cloned()
    }
}

impl File {
    fn from_source(source: Source, registry: RootRegistry) -> Result<Self> {
        let path = source.path().map(Path::to_path_buf);
        let (state, header) = Self::open_reader_state(source, registry.clone())?;

        Ok(Self {
            path,
            state: RefCell::new(Some(state)),
            header: RefCell::new(Some(header)),
            pending_writer: RefCell::new(None),
            registry,
            is_closed: Cell::new(false),
        })
    }

    fn lookup_context(&self, path: &str) -> ErrorContext {
        let mut context = self.path_context();
        context.object_path = Some(path.to_owned());
        context
    }

    fn finish_impl(&self) -> Result<()> {
        if self.is_closed.get() {
            return Ok(());
        }

        self.realize_pending_writer()?;
        self.is_closed.set(true);
        Ok(())
    }

    fn read_state(&self) -> Result<(Rc<FileState>, FileHeader)> {
        self.realize_pending_writer()?;

        let state = self
            .state
            .borrow()
            .as_ref()
            .cloned()
            .expect("read state must exist after finalization");
        let header = self
            .header
            .borrow()
            .as_ref()
            .cloned()
            .expect("file header must exist after finalization");

        Ok((state, header))
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn streamer_registry(&self) -> Result<StreamerRegistry> {
        let (state, _) = self.read_state()?;
        Ok(state.streamer_registry()?.as_ref().clone())
    }

    fn realize_pending_writer(&self) -> Result<()> {
        let Some(pending_writer) = self.pending_writer.borrow_mut().take() else {
            return Ok(());
        };

        pending_writer.finalize()?;
        let source = Source::open(pending_writer.path())?;
        let (state, header) = Self::open_reader_state(source, self.registry.clone())?;
        *self.state.borrow_mut() = Some(state);
        *self.header.borrow_mut() = Some(header);
        Ok(())
    }

    fn open_reader_state(
        mut source: Source,
        registry: RootRegistry,
    ) -> Result<(Rc<FileState>, FileHeader)> {
        let path = source.path().map(Path::to_path_buf);
        let path_context = path
            .clone()
            .map(|path| ErrorContext::default().with_file_path(path))
            .unwrap_or_default();

        let header = FileHeader::read_from(source.reader_mut())
            .map_err(|error| error.with_context(path_context.clone()))?;

        validate_file_length(source.reader_mut(), &header)
            .map_err(|error| error.with_context(path_context))?;

        let state = Rc::new(FileState {
            path,
            source: RefCell::new(source),
            streamer_record: if header.seek_info() != 0 && header.nbytes_info() != 0 {
                Some((header.seek_info(), header.nbytes_info()))
            } else {
                None
            },
            file_streamer_registry: RefCell::new(None),
            registry,
        });

        Ok((state, header))
    }

    fn path_context(&self) -> ErrorContext {
        self.path
            .clone()
            .map(|path| ErrorContext::default().with_file_path(path))
            .unwrap_or_default()
    }

    pub(crate) fn pending_writer_cell(&self) -> &RefCell<Option<PendingWriter>> {
        &self.pending_writer
    }

    pub(crate) fn writer_context(&self) -> ErrorContext {
        self.path_context()
    }
}

impl Drop for File {
    fn drop(&mut self) {
        let _ = self.finish_impl();
    }
}

impl fmt::Debug for File {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("File")
            .field("path", &self.path())
            .field("format_version", &self.format_version())
            .finish_non_exhaustive()
    }
}

impl fmt::Display for File {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(path) = self.path() {
            write!(f, "{}", path.display())
        } else {
            write!(f, "ROOT File (from reader)")
        }
    }
}

fn validate_file_length<R>(reader: &mut R, header: &FileHeader) -> Result<()>
where
    R: Read + Seek + ?Sized,
{
    let file_size = reader
        .seek(SeekFrom::End(0))
        .map_err(|source| Error::io(source, ErrorContext::default()))?;

    if file_size < u64::from(header.begin()) {
        return Err(Error::format(
            FormatErrorKind::Truncated {
                section: "file contents",
            },
            ErrorContext::default().with_offset(file_size),
        ));
    }

    if header.end() > file_size {
        return Err(Error::format(
            FormatErrorKind::Truncated {
                section: "file contents",
            },
            ErrorContext::default().with_offset(header.end()),
        ));
    }

    reader
        .seek(SeekFrom::Start(0))
        .map_err(|source| Error::io(source, ErrorContext::default()))?;

    Ok(())
}

pub(crate) fn parse_key_path(path: &str) -> (&str, Option<u16>) {
    match path.rsplit_once(';') {
        Some((name, cycle)) if !name.is_empty() => match cycle.parse::<u16>() {
            Ok(cycle) => (name, Some(cycle)),
            Err(_) => (path, None),
        },
        _ => (path, None),
    }
}

fn collect_directory_keys<R>(
    reader: &mut R,
    state: &Rc<FileState>,
    file_header: &FileHeader,
    directory: &DirectoryHeader,
    parent_path: Option<&str>,
) -> Result<Vec<Key>>
where
    R: Read + Seek + ?Sized,
{
    let raw_keys = read_keys_list(reader, directory)?;
    let mut keys = Vec::new();

    for raw_key in raw_keys {
        let path = join_key_path(parent_path, raw_key.name());
        let is_directory = raw_key.class_name() == "TDirectoryFile";
        keys.push(Key::new(
            Rc::clone(state),
            file_header.version(),
            raw_key.clone(),
            path.clone(),
        ));

        if is_directory {
            let directory = read_directory_header(
                reader,
                raw_key.seek_key(),
                u32::from(raw_key.key_len()),
                file_header.version(),
                "directory record",
            )?;
            keys.extend(collect_directory_keys(
                reader,
                state,
                file_header,
                &directory,
                Some(&path),
            )?);
        }
    }

    Ok(keys)
}

pub(crate) fn join_key_path(parent_path: Option<&str>, name: &str) -> String {
    match parent_path {
        Some(parent) if !parent.is_empty() => format!("{parent}/{name}"),
        _ => name.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::File;
    use crate::rootio::streamer::StreamerElementSchemaKind;

    static NEXT_ID: AtomicUsize = AtomicUsize::new(0);

    fn fixture_path(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("fixtures")
            .join("data")
            .join(name)
    }

    fn output_path(stem: &str) -> PathBuf {
        let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join("test-output");
        fs::create_dir_all(&directory).unwrap();

        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        directory.join(format!("{stem}-{}-{id}.root", std::process::id()))
    }

    fn remove_if_exists(path: &Path) {
        if path.exists() {
            fs::remove_file(path).unwrap();
        }
    }

    #[test]
    fn reads_root_generated_streamer_registry() {
        let file = File::open(fixture_path("flat_primitives.root")).unwrap();
        let registry = file.streamer_registry().unwrap();

        assert!(!registry.is_empty());
        assert!(registry.len() >= 10);

        let tree = registry.get_exact("TTree", 20).unwrap();
        assert_eq!(tree.class_name(), "TTree");
        assert_eq!(tree.version(), 20);
        assert_eq!(tree.checksum(), 1_919_213_695);
        assert_eq!(tree.elements()[0].class_name(), "TStreamerBase");
        assert_eq!(tree.elements()[0].name(), "TNamed");
        assert_eq!(
            tree.elements()[0].title(),
            "The basis for a named object (name, title)"
        );
        assert_eq!(tree.elements()[0].type_code(), 67);
        assert_eq!(tree.elements()[0].type_name(), "BASE");
        assert!(matches!(
            tree.elements()[0].kind(),
            StreamerElementSchemaKind::Base { base_version: 1 }
        ));

        let tio = registry.get_exact("ROOT::TIOFeatures", 1).unwrap();
        assert_eq!(tio.elements().len(), 1);
        assert_eq!(tio.elements()[0].name(), "fIOBits");
    }

    #[test]
    fn reads_writer_generated_streamer_registry() {
        let path = output_path("streamers-write");
        remove_if_exists(&path);

        let mut file = File::create(&path).unwrap();
        {
            let mut tree = file.writer::<crate::Tree>("Events").unwrap();
            tree.branch::<i32>("run").unwrap();
            tree.branch::<f64>("px").unwrap();
            tree.write_entry((&1_i32, &1.5_f64)).unwrap();
        }
        file.close().unwrap();

        let reopened = File::open(&path).unwrap();
        let registry = reopened.streamer_registry().unwrap();

        assert!(registry.get_exact("TTree", 20).is_some());
        assert!(registry.get_exact("TBranch", 13).is_some());
        assert!(registry.get_exact("TLeafI", 1).is_some());
        assert!(registry.get_exact("TLeafD", 1).is_some());
        assert!(registry.get_exact("ROOT::TIOFeatures", 7).is_some());

        remove_if_exists(&path);
    }
}
