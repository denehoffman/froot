use std::cell::RefCell;
use std::path::{Path, PathBuf};

use crate::directory::DirectoryWriter;
use crate::keyed::KeyedWriteType;
use crate::writer::{PendingTree, PendingWriter, RootBuildable};
use crate::{
    Error, ErrorContext, ExpectedType, PrimitiveKind, Result, ToBranchValue, UnsupportedKind,
};

/// Declares a supported branch type for the schema-first tree writer.
pub trait TreeBranchType: private::Sealed {
    #[doc(hidden)]
    fn primitive_kind() -> PrimitiveKind;

    #[doc(hidden)]
    fn storage_len() -> usize;

    #[doc(hidden)]
    fn expected_type() -> ExpectedType;
}

/// Declares a supported scalar element type for count-based jagged tree branches.
pub trait JaggedBranchType: private::Sealed {
    #[doc(hidden)]
    fn primitive_kind() -> PrimitiveKind;

    #[doc(hidden)]
    fn expected_type() -> ExpectedType;
}

/// One variable-length primitive branch entry passed to [`TreeWriter::write_entry`].
#[derive(Clone, Copy, Debug)]
pub struct Jagged<'a, T> {
    pub(crate) values: &'a [T],
}

/// Wraps one variable-length primitive slice for a jagged tree branch entry.
#[must_use]
pub fn jagged<T>(values: &[T]) -> Jagged<'_, T> {
    Jagged { values }
}

/// One entry passed to [`TreeWriter::write_entry`].
pub trait TreeEntry: private::Sealed {
    #[doc(hidden)]
    fn write_into(self, writer: &mut TreeWriter<'_>) -> Result<()>;
}

/// Writer for one pending `TTree`.
pub struct TreeWriter<'a> {
    pub(crate) pending_writer: &'a RefCell<Option<PendingWriter>>,
    pub(crate) directory_path: Vec<usize>,
}

impl<'a> TreeWriter<'a> {
    pub(crate) fn from_tree_path(
        pending_writer: &'a RefCell<Option<PendingWriter>>,
        directory_path: Vec<usize>,
    ) -> Self {
        Self {
            pending_writer,
            directory_path,
        }
    }

    /// Declares one flat primitive or fixed-array branch.
    ///
    /// Supported types are Rust primitives such as `i32`, `u64`, `bool`,
    /// `f32`, and `f64`, plus fixed-size arrays of those primitive types such
    /// as `[f32; 4]`.
    pub fn branch<T>(&mut self, name: &str) -> Result<()>
    where
        T: TreeBranchType,
    {
        self.with_tree_mut(|tree, path| tree.branch::<T>(name, path))
    }

    /// Declares one unsplit schema-described object branch.
    ///
    /// The prototype value is only used to declare the branch class and schema
    /// shape. Written entries must produce compatible [`crate::DynamicObject`]
    /// values through [`crate::ToBranchValue`].
    pub fn branch_object<T>(&mut self, name: &str, prototype: &T) -> Result<()>
    where
        T: ToBranchValue,
    {
        self.with_tree_mut(|tree, path| tree.branch_object(name, prototype, path))
    }

    /// Declares one scalar `TString` branch.
    pub fn branch_string(&mut self, name: &str) -> Result<()> {
        self.with_tree_mut(|tree, path| tree.branch_string(name, path))
    }

    /// Declares one count-based jagged primitive branch.
    ///
    /// `froot` writes and manages the corresponding count branch
    /// automatically. The on-file count branch name defaults to `n{name}`.
    /// Entry values for this branch are passed with [`jagged`].
    pub fn branch_jagged<T>(&mut self, name: &str) -> Result<()>
    where
        T: JaggedBranchType,
    {
        self.with_tree_mut(|tree, path| {
            tree.branch_jagged::<T>(
                name,
                generated_jagged_count_branch_name(name).as_str(),
                path,
            )
        })
    }

    /// Declares one count-based jagged primitive branch with an explicit count branch name.
    pub fn branch_jagged_with_count<T>(&mut self, name: &str, count_branch_name: &str) -> Result<()>
    where
        T: JaggedBranchType,
    {
        self.with_tree_mut(|tree, path| tree.branch_jagged::<T>(name, count_branch_name, path))
    }

    /// Declares one `TClonesArray` object branch.
    pub fn branch_clones<T>(&mut self, name: &str, prototype: &T) -> Result<()>
    where
        T: ToBranchValue,
    {
        self.with_tree_mut(|tree, path| tree.branch_clones(name, prototype, path))
    }

    /// Writes one entry in declared branch order.
    ///
    /// Each tuple item is passed by reference and must match the declared
    /// branch schema exactly.
    pub fn write_entry<T>(&mut self, entry: T) -> Result<()>
    where
        T: TreeEntry,
    {
        entry.write_into(self)
    }

    pub(crate) fn with_tree_mut<R>(
        &mut self,
        f: impl FnOnce(&mut PendingTree, &Path) -> Result<R>,
    ) -> Result<R> {
        let path = self.path();
        let mut pending_writer = self.pending_writer.borrow_mut();
        let pending_writer = pending_writer
            .as_mut()
            .expect("tree writer requires a pending file writer");
        if self.directory_path.is_empty() {
            f(pending_writer.tree_mut(), path.as_path())
        } else {
            let directory = pending_writer.directory_mut_path(self.directory_path.as_slice());
            f(directory.tree_mut(), path.as_path())
        }
    }

    fn path(&self) -> PathBuf {
        self.pending_writer
            .borrow()
            .as_ref()
            .expect("tree writer requires a pending file writer")
            .path()
            .to_path_buf()
    }
}

fn generated_jagged_count_branch_name(branch_name: &str) -> String {
    format!("n{branch_name}")
}

impl KeyedWriteType for crate::Tree {
    type FileWriter<'a> = TreeWriter<'a>;
    type DirectoryWriter<'a, 'b>
        = TreeWriter<'a>
    where
        'b: 'a;

    fn to_pending_keyed_object(&self) -> Result<crate::writer::PendingWritableObject> {
        Err(Error::Unsupported {
            kind: UnsupportedKind::Feature {
                name: "trees are written through streaming builders, not payload-backed writes",
            },
            context: Box::new(ErrorContext::default()),
        })
    }

    fn create_keyed_file_writer<'a>(
        file: &'a mut crate::File,
        path: &str,
    ) -> Result<Self::FileWriter<'a>> {
        if file.pending_writer_cell().borrow().is_none() {
            return Err(Error::Unsupported {
                kind: UnsupportedKind::Feature {
                    name: "tree writing requires File::create(path) before finalization",
                },
                context: Box::new(file.writer_context()),
            });
        }

        let directory_path = file
            .pending_writer_cell()
            .borrow_mut()
            .as_mut()
            .expect("tree writer requires a pending file writer")
            .ensure_tree_path(path)?;
        Ok(TreeWriter::from_tree_path(
            file.pending_writer_cell(),
            directory_path,
        ))
    }

    fn create_keyed_directory_writer<'a, 'b>(
        directory: &'a mut DirectoryWriter<'b>,
        path: &str,
    ) -> Result<Self::DirectoryWriter<'a, 'b>> {
        let file_path = directory.path();
        let relative_path = directory.with_directory_mut(|pending_directory| {
            pending_directory.ensure_tree_path(path, file_path.as_path())
        })?;
        let mut full_path = directory.directory_path.clone();
        full_path.extend(relative_path);
        Ok(TreeWriter::from_tree_path(
            directory.pending_writer,
            full_path,
        ))
    }
}

impl RootBuildable for crate::Tree {
    type FileWriter<'a>
        = TreeWriter<'a>
    where
        Self: 'a;
    type DirectoryWriter<'a, 'b>
        = TreeWriter<'a>
    where
        Self: 'a,
        Self: 'b,
        'b: 'a;

    fn create_file_writer<'a>(
        file: &'a mut crate::File,
        path: &str,
    ) -> Result<Self::FileWriter<'a>> {
        <Self as KeyedWriteType>::create_keyed_file_writer(file, path)
    }

    fn create_directory_writer<'a, 'b>(
        directory: &'a mut DirectoryWriter<'b>,
        path: &str,
    ) -> Result<Self::DirectoryWriter<'a, 'b>> {
        <Self as KeyedWriteType>::create_keyed_directory_writer(directory, path)
    }
}

pub(crate) mod private {
    use crate::{ExpectedType, FoundType, PrimitiveKind};

    pub trait Sealed {}

    pub trait ScalarBranchElement: Sealed + Copy {
        fn primitive_kind() -> PrimitiveKind;
        fn rust_type_name() -> &'static str;
        fn expected_type() -> ExpectedType {
            ExpectedType::Rust(Self::rust_type_name())
        }
        fn found_type() -> FoundType {
            FoundType::Primitive(Self::rust_type_name().to_owned())
        }
        fn encode_scalar(self, buffer: &mut Vec<u8>);
    }
}
