use std::cell::RefCell;
use std::path::PathBuf;

use crate::codec::{HasRootKeyedBuilderCodec, RootKeyedBuilderCodec};
use crate::object::ToRootObject;
use crate::writer::{PendingDirectory, PendingWriter, RootBuildable};
use crate::{Error, Result, UnsupportedKind};

use super::Directory;

/// Writer for one pending top-level or nested subdirectory.
pub struct DirectoryWriter<'a> {
    pub(crate) pending_writer: &'a RefCell<Option<PendingWriter>>,
    pub(crate) directory_path: Vec<usize>,
}

/// Built-in keyed builder codec for [`crate::Directory`].
pub struct DirectoryBuilderCodec;

static DIRECTORY_BUILDER_CODEC: DirectoryBuilderCodec = DirectoryBuilderCodec;

impl RootKeyedBuilderCodec<Directory> for DirectoryBuilderCodec {
    type FileWriter<'a> = DirectoryWriter<'a>;
    type DirectoryWriter<'a, 'b>
        = DirectoryWriter<'a>
    where
        'b: 'a;

    fn class_name(&self) -> &str {
        "TDirectoryFile"
    }

    fn create_file_writer<'a>(
        &self,
        file: &'a mut crate::File,
        path: &str,
    ) -> Result<Self::FileWriter<'a>> {
        if file.pending_writer_cell().borrow().is_none() {
            return Err(Error::Unsupported {
                kind: UnsupportedKind::Feature {
                    name: "directory writing requires File::create(path) before finalization",
                },
                context: Box::new(file.writer_context()),
            });
        }

        let directory_path = file
            .pending_writer_cell()
            .borrow_mut()
            .as_mut()
            .expect("directory writer requires a pending file writer")
            .ensure_directory_path(path)?;
        Ok(DirectoryWriter::from_directory_path(
            file.pending_writer_cell(),
            directory_path,
        ))
    }

    fn create_directory_writer<'a, 'b>(
        &self,
        directory: &'a mut DirectoryWriter<'b>,
        path: &str,
    ) -> Result<Self::DirectoryWriter<'a, 'b>> {
        let file_path = directory.path();
        let mut relative_path = directory.with_directory_mut(|pending_directory| {
            pending_directory.ensure_directory_path(path, file_path.as_path())
        })?;
        let mut full_path = directory.directory_path.clone();
        full_path.append(&mut relative_path);
        Ok(DirectoryWriter::from_directory_path(
            directory.pending_writer,
            full_path,
        ))
    }
}

impl HasRootKeyedBuilderCodec for Directory {
    type BuilderCodec = DirectoryBuilderCodec;

    fn keyed_builder_codec() -> &'static Self::BuilderCodec {
        &DIRECTORY_BUILDER_CODEC
    }
}

impl<'a> DirectoryWriter<'a> {
    pub(crate) fn from_directory_path(
        pending_writer: &'a RefCell<Option<PendingWriter>>,
        directory_path: Vec<usize>,
    ) -> Self {
        Self {
            pending_writer,
            directory_path,
        }
    }

    /// Starts a streaming writer for a keyed ROOT type inside this directory.
    pub fn writer<T>(&mut self, path: &str) -> Result<<T as RootBuildable>::DirectoryWriter<'_, 'a>>
    where
        T: RootBuildable,
    {
        T::create_directory_writer(self, path)
    }

    pub(crate) fn with_directory_mut<R>(
        &self,
        f: impl FnOnce(&mut PendingDirectory) -> Result<R>,
    ) -> Result<R> {
        let mut pending_writer = self.pending_writer.borrow_mut();
        let directory = pending_writer
            .as_mut()
            .expect("directory writer requires a pending file writer")
            .directory_mut_path(self.directory_path.as_slice());
        f(directory)
    }

    pub(crate) fn path(&self) -> PathBuf {
        self.pending_writer
            .borrow()
            .as_ref()
            .expect("directory writer requires a pending file writer")
            .path()
            .to_path_buf()
    }

    /// Writes one schema-described object inside this directory.
    pub fn write<T>(&mut self, path: &str, value: &T) -> Result<()>
    where
        T: ToRootObject,
    {
        let file_path = self.path();
        self.with_directory_mut(|directory| directory.write(path, value, file_path.as_path()))
    }
}
