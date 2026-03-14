use std::rc::Rc;

use crate::file::{FileState, join_key_path, parse_key_path};
use crate::key::Key;
use crate::object::Object;
use crate::raw::file::{DirectoryHeader, read_directory_header};
use crate::raw::key::read_keys_list;
use crate::tree::Tree;
use crate::{Error, ErrorContext, ExpectedType, FoundType, Result};

/// Metadata handle for a ROOT directory.
///
/// `Directory` provides metadata-only navigation over nested ROOT directories.
/// Child keys are listed in on-disk order, and relative lookup methods can be
/// used to descend into subdirectories without decoding object payloads.
#[derive(Clone, Debug)]
pub struct Directory {
    state: Rc<FileState>,
    file_version: u32,
    header: DirectoryHeader,
    path: String,
    name: String,
    title: String,
    is_root: bool,
}

impl Directory {
    pub(crate) fn root(state: Rc<FileState>, file_version: u32, header: DirectoryHeader) -> Self {
        Self {
            state,
            file_version,
            header,
            path: "/".to_owned(),
            name: "/".to_owned(),
            title: "/".to_owned(),
            is_root: true,
        }
    }

    pub(crate) fn nested(
        state: Rc<FileState>,
        file_version: u32,
        header: DirectoryHeader,
        path: String,
        name: String,
        title: String,
    ) -> Self {
        Self {
            state,
            file_version,
            header,
            path,
            name,
            title,
            is_root: false,
        }
    }

    /// Returns the canonical directory path.
    ///
    /// The root directory is represented as `/`.
    #[must_use]
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Returns the local directory name.
    ///
    /// The root directory name is `/`.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Returns the directory title stored in ROOT metadata.
    #[must_use]
    pub fn title(&self) -> &str {
        &self.title
    }

    /// Returns the immediate child keys in on-disk order.
    ///
    /// This method does not recurse into subdirectories.
    ///
    /// ```no_run
    /// let file = froot::File::open("data.root")?;
    /// let root = file.root_dir()?;
    /// for key in root.keys()? {
    ///     println!("{} {}", key.name(), key.class_name());
    /// }
    /// # Ok::<(), froot::Error>(())
    /// ```
    pub fn keys(&self) -> Result<Vec<Key>> {
        let mut source = self.state.source.borrow_mut();
        let raw_keys = read_keys_list(source.reader_mut(), &self.header)
            .map_err(|error| error.with_context(self.directory_context()))?;

        Ok(raw_keys
            .into_iter()
            .map(|raw_key| {
                Key::new(
                    Rc::clone(&self.state),
                    self.file_version,
                    raw_key.clone(),
                    join_key_path(self.key_parent_path(), raw_key.name()),
                )
            })
            .collect())
    }

    /// Returns the immediate child directories in on-disk order.
    ///
    /// ```no_run
    /// let file = froot::File::open("data.root")?;
    /// let root = file.root_dir()?;
    /// let subdirs = root.directories()?;
    /// # let _ = subdirs;
    /// # Ok::<(), froot::Error>(())
    /// ```
    pub fn directories(&self) -> Result<Vec<Directory>> {
        let mut directories = Vec::new();
        for key in self.keys()? {
            if key.class_name() == "TDirectoryFile" {
                directories.push(self.directory_from_key(&key)?);
            }
        }
        Ok(directories)
    }

    /// Returns one key by relative path within this directory.
    ///
    /// By default, lookup returns the newest cycle for a matching leaf name.
    /// Nested relative paths such as `sub/object` are resolved by descending
    /// through subdirectories.
    ///
    /// ```no_run
    /// let file = froot::File::open("data.root")?;
    /// let dir = file.directory("dir")?;
    /// let key = dir.key("sub/object;2")?;
    /// # let _ = key;
    /// # Ok::<(), froot::Error>(())
    /// ```
    pub fn key(&self, path: &str) -> Result<Key> {
        let lookup_path = trim_lookup_path(path);
        if let Some((parent, leaf)) = lookup_path.rsplit_once('/') {
            return self.directory(parent)?.key(leaf);
        }

        let (lookup_name, cycle) = parse_key_path(lookup_path);
        let keys = self.keys()?;
        let key = if let Some(cycle) = cycle {
            keys.into_iter()
                .find(|key| key.name() == lookup_name && key.cycle() == cycle)
        } else {
            keys.into_iter().find(|key| key.name() == lookup_name)
        };

        key.ok_or_else(|| Error::MissingPath {
            path: path.to_owned(),
            context: Box::new(self.lookup_context(path)),
        })
    }

    /// Reads one object by relative path within this directory.
    ///
    /// This is a convenience wrapper over [`Directory::key`] followed by
    /// [`crate::Key::read`].
    ///
    /// ```no_run
    /// let file = froot::File::open("data.root")?;
    /// let dir = file.directory("dir")?;
    /// let object = dir.object("name")?;
    /// # let _ = object;
    /// # Ok::<(), froot::Error>(())
    /// ```
    pub fn object(&self, path: &str) -> Result<Object> {
        self.key(path)?.read()
    }

    /// Reads one tree by relative path within this directory.
    ///
    /// This is a convenience wrapper over [`Directory::key`] followed by
    /// [`crate::Key::read_tree`].
    ///
    /// ```no_run
    /// let file = froot::File::open("data.root")?;
    /// let dir = file.directory("dir")?;
    /// let tree = dir.tree("Events")?;
    /// # let _ = tree;
    /// # Ok::<(), froot::Error>(())
    /// ```
    pub fn tree(&self, path: &str) -> Result<Tree> {
        self.key(path)?.read_tree()
    }

    /// Returns one subdirectory by relative path within this directory.
    ///
    /// Empty paths and `/` return the current directory.
    ///
    /// ```no_run
    /// let file = froot::File::open("data.root")?;
    /// let root = file.root_dir()?;
    /// let sub = root.directory("dir/sub")?;
    /// # let _ = sub;
    /// # Ok::<(), froot::Error>(())
    /// ```
    pub fn directory(&self, path: &str) -> Result<Directory> {
        let lookup_path = trim_lookup_path(path);
        if lookup_path.is_empty() {
            return Ok(self.clone());
        }

        if let Some((parent, leaf)) = lookup_path.rsplit_once('/') {
            return self.directory(parent)?.directory(leaf);
        }

        let key = self.key(lookup_path)?;
        if key.class_name() != "TDirectoryFile" {
            return Err(Error::SchemaMismatch {
                expected: ExpectedType::RootClass("TDirectoryFile".to_owned()),
                found: FoundType::RootClass(key.class_name().to_owned()),
                context: Box::new(self.key_context(&key)),
            });
        }

        self.directory_from_key(&key)
    }

    fn directory_from_key(&self, key: &Key) -> Result<Directory> {
        let mut source = self.state.source.borrow_mut();
        let header = read_directory_header(
            source.reader_mut(),
            key.seek_key(),
            u32::from(key.key_len()),
            self.file_version,
            "directory record",
        )
        .map_err(|error| error.with_context(self.key_context(key)))?;

        Ok(Directory::nested(
            Rc::clone(&self.state),
            self.file_version,
            header,
            key.path().to_owned(),
            key.name().to_owned(),
            key.title().to_owned(),
        ))
    }

    fn key_parent_path(&self) -> Option<&str> {
        if self.is_root {
            None
        } else {
            Some(self.path.as_str())
        }
    }

    fn directory_context(&self) -> ErrorContext {
        self.state
            .path_context()
            .with_object_path(self.path.clone())
    }

    fn lookup_context(&self, path: &str) -> ErrorContext {
        self.directory_context().with_object_path(join_key_path(
            self.key_parent_path(),
            trim_lookup_path(path),
        ))
    }

    fn key_context(&self, key: &Key) -> ErrorContext {
        self.state
            .path_context()
            .with_object_path(key.path().to_owned())
            .with_class_name(key.class_name().to_owned())
            .with_offset(key.seek_key())
    }
}

impl std::fmt::Display for Directory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.path())
    }
}

fn trim_lookup_path(path: &str) -> &str {
    path.trim_matches('/')
}
