use std::rc::Rc;

use crate::directory::Directory;
use crate::dynamic::decode_dynamic_object;
use crate::error::{has_known_custom_streamer, unsupported_root_class_with_streamers};
use crate::file::FileState;
use crate::object::{Object, decode_collection_object, decode_tclones_array, decode_tnamed};
use crate::raw::file::read_directory_header;
use crate::raw::key::{RawKey, read_object_payload};
use crate::raw::tree::decode_tree;
use crate::tree::Tree;
use crate::{Error, ErrorContext, ExpectedType, FoundType, Result};

/// Cheap metadata handle for an object stored in a ROOT file.
#[derive(Clone, Debug)]
pub struct Key {
    state: Rc<FileState>,
    file_version: u32,
    raw: RawKey,
    path: String,
}

impl Key {
    pub(crate) fn new(state: Rc<FileState>, file_version: u32, raw: RawKey, path: String) -> Self {
        Self {
            state,
            file_version,
            raw,
            path,
        }
    }

    /// Returns the canonical object path for this key within its directory.
    ///
    /// Nested directory entries use slash-separated paths such as
    /// `dir/sub/object`.
    #[must_use]
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Returns the local object name.
    #[must_use]
    pub fn name(&self) -> &str {
        self.raw.name()
    }

    /// Returns the object title stored in the key metadata.
    #[must_use]
    pub fn title(&self) -> &str {
        self.raw.title()
    }

    /// Returns the ROOT class name declared by the key.
    #[must_use]
    pub fn class_name(&self) -> &str {
        self.raw.class_name()
    }

    /// Returns the ROOT key cycle.
    #[must_use]
    pub fn cycle(&self) -> u16 {
        self.raw.cycle()
    }

    /// Returns the total on-disk size of the record, including key metadata.
    #[must_use]
    pub fn compressed_bytes(&self) -> u32 {
        self.raw.nbytes()
    }

    /// Returns the uncompressed object payload size declared by the key.
    #[must_use]
    pub fn uncompressed_bytes(&self) -> u32 {
        self.raw.objlen()
    }

    /// Returns the number of bytes occupied by the key metadata itself.
    #[must_use]
    pub fn key_len(&self) -> u16 {
        self.raw.key_len()
    }

    /// Returns the byte offset at which the full record begins in the file.
    #[must_use]
    pub fn seek_key(&self) -> u64 {
        self.raw.seek_key()
    }

    /// Reads and decodes the object referenced by this key.
    ///
    /// The initial implementation supports uncompressed and zlib-compressed
    /// `TNamed`, `TDirectoryFile`, `TTree`, and a narrow schema-driven subset
    /// of auto-streamed classes described by `TStreamerInfo`, plus
    /// LZ4-compressed payloads when the `lz4` cargo feature is enabled. It
    /// returns structured `Unsupported` errors for other classes or
    /// compression codecs.
    ///
    /// ```no_run
    /// let file = froot::File::open("data.root")?;
    /// let object = file.key("name")?.read()?;
    /// # let _ = object;
    /// # Ok::<(), froot::Error>(())
    /// ```
    pub fn read(&self) -> Result<Object> {
        let available_versions = self.state.streamer_versions(self.class_name());
        if self.class_name() != "TNamed"
            && self.class_name() != "TTree"
            && self.class_name() != "TDirectoryFile"
            && self.class_name() != "TObjString"
            && self.class_name() != "TObjArray"
            && self.class_name() != "TClonesArray"
            && self.class_name() != "TList"
            && self.class_name() != "TMap"
        {
            if has_known_custom_streamer(self.class_name()) {
                return Err(unsupported_root_class_with_streamers(
                    self.class_name(),
                    available_versions,
                    self.object_context(),
                ));
            }

            let Some(_available_versions) = available_versions else {
                return Err(unsupported_root_class_with_streamers(
                    self.class_name(),
                    None,
                    self.object_context(),
                ));
            };

            let registry = self
                .state
                .streamer_registry()
                .map_err(|error| error.with_context(self.object_context()))?;
            let payload = {
                let mut source = self.state.source.borrow_mut();
                read_object_payload(source.reader_mut(), &self.raw)
            }
            .map_err(|error| error.with_context(self.object_context()))?;

            return decode_dynamic_object(
                &payload,
                self.class_name(),
                self.name(),
                self.title(),
                self.raw.payload_offset(),
                registry.as_ref(),
            )
            .map(Object::Dynamic)
            .map_err(|error| error.with_context(self.object_context()));
        }

        match self.class_name() {
            "TNamed" => {
                let mut source = self.state.source.borrow_mut();
                let payload = read_object_payload(source.reader_mut(), &self.raw)
                    .map_err(|error| error.with_context(self.object_context()))?;

                decode_tnamed(&payload, self.raw.payload_offset())
                    .map_err(|error| error.with_context(self.object_context()))
            }
            "TObjString" | "TObjArray" | "TList" | "TMap" => {
                let mut source = self.state.source.borrow_mut();
                let payload = read_object_payload(source.reader_mut(), &self.raw)
                    .map_err(|error| error.with_context(self.object_context()))?;

                decode_collection_object(
                    &payload,
                    self.class_name(),
                    self.raw.payload_offset(),
                    u32::from(self.raw.key_len()),
                )
                .map_err(|error| error.with_context(self.object_context()))
            }
            "TClonesArray" => {
                let registry = self
                    .state
                    .streamer_registry()
                    .map_err(|error| error.with_context(self.object_context()))?;
                let payload = {
                    let mut source = self.state.source.borrow_mut();
                    read_object_payload(source.reader_mut(), &self.raw)
                }
                .map_err(|error| error.with_context(self.object_context()))?;

                decode_tclones_array(&payload, self.raw.payload_offset(), registry.as_ref())
                    .map_err(|error| error.with_context(self.object_context()))
            }
            "TDirectoryFile" => {
                let mut source = self.state.source.borrow_mut();
                let header = read_directory_header(
                    source.reader_mut(),
                    self.raw.seek_key(),
                    u32::from(self.raw.key_len()),
                    self.file_version,
                    "directory record",
                )
                .map_err(|error| error.with_context(self.object_context()))?;

                Ok(Object::Directory(Directory::nested(
                    Rc::clone(&self.state),
                    self.file_version,
                    header,
                    self.path.clone(),
                    self.name().to_owned(),
                    self.title().to_owned(),
                )))
            }
            "TTree" => {
                let payload = {
                    let mut source = self.state.source.borrow_mut();
                    read_object_payload(source.reader_mut(), &self.raw)
                }
                .map_err(|error| error.with_context(self.object_context()))?;

                decode_tree(
                    &payload,
                    self.raw.payload_offset(),
                    u32::from(self.raw.key_len()),
                    self.path.clone(),
                    Rc::clone(&self.state),
                )
                .map(Object::Tree)
                .map_err(|error| error.with_context(self.object_context()))
            }
            _ => unreachable!("unsupported_root_class above already filters classes"),
        }
    }

    /// Reads and decodes the initial tree surface for a `TTree` key.
    ///
    /// This entry point exposes the tree name, title, entry count, branch
    /// metadata, and flat primitive branch iteration.
    ///
    /// ```no_run
    /// let file = froot::File::open("data.root")?;
    /// let tree = file.key("Events")?.read_tree()?;
    /// # let _ = tree;
    /// # Ok::<(), froot::Error>(())
    /// ```
    pub fn read_tree(&self) -> Result<Tree> {
        if self.class_name() != "TTree" {
            return Err(Error::SchemaMismatch {
                expected: ExpectedType::RootClass("TTree".to_owned()),
                found: FoundType::RootClass(self.class_name().to_owned()),
                context: Box::new(self.object_context()),
            });
        }

        let payload = {
            let mut source = self.state.source.borrow_mut();
            read_object_payload(source.reader_mut(), &self.raw)
        }
        .map_err(|error| error.with_context(self.object_context()))?;

        decode_tree(
            &payload,
            self.raw.payload_offset(),
            u32::from(self.raw.key_len()),
            self.path.clone(),
            Rc::clone(&self.state),
        )
        .map_err(|error| error.with_context(self.object_context()))
    }

    fn object_context(&self) -> ErrorContext {
        self.state
            .path_context()
            .with_object_path(self.path.clone())
            .with_class_name(self.raw.class_name().to_owned())
            .with_offset(self.raw.seek_key())
    }
}
