use std::cell::RefCell;
use std::fmt;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::codec::{
    BranchValueCodec, BranchValueWriteContext, KeyedRootCodec, RootObjectEncoder, RootRegistry,
    RootValueCodec, ValueWriteContext,
};
use crate::dynamic::{DynamicObject, DynamicValue};
use crate::object::{Object, ToBranchValue, ToRootObject};
use crate::raw::file::{DEFAULT_FILE_BEGIN, FileHeader};
use crate::root_object::CollectionObject;
use crate::rootio::classes::tree::{
    BranchBasketInfo, ObjectBranchSpec, PrimitiveBranchSpec, TBasketHeaderV3, TBranchElementV10,
    TBranchObjectV1, TBranchV13, TTreeV20, TreeBranchRecord,
};
use crate::rootio::encode_framed_object;
use crate::rootio::streamer::{
    StreamerElementSchemaKind, StreamerRegistry, dynamic_writer_streamer_info_payload,
    dynamic_writer_streamer_registry, ensure_generated_dynamic_schema,
    tree_and_dynamic_writer_streamer_info_payload, tree_writer_streamer_info_payload,
};
use crate::rootio::write::{
    append_tstring, frame_bytes, tstring_size, tstring_size_bytes, write_f32, write_f64, write_i16,
    write_i32, write_i64, write_u16, write_u32, write_u64,
};
use crate::tree::{PrimitiveKind, StringKind};
use crate::{Error, ErrorContext, ExpectedType, FoundType, Result, UnsupportedKind};

const SMALL_KEY_VERSION: u16 = 4;
const LARGE_KEY_VERSION: u16 = 1004;
const EMPTY_ROOT_DIRECTORY_VERSION: u16 = 5;
const SMALL_KEY_FIXED_BYTES: u16 = 26;
const LARGE_KEY_FIXED_BYTES: u16 = 34;
const TBASKET_FIXED_BYTES: u16 = 19;
const EMPTY_STREAMER_INFO_KEY_LEN: u16 = 64;
const EMPTY_STREAMER_INFO_PAYLOAD_LEN: u32 = 21;
const EMPTY_STREAMER_INFO_NBYTES: u32 = 85;
const EMPTY_KEYS_PAYLOAD_LEN: u32 = 4;
const EMPTY_FREE_PAYLOAD_LEN: u32 = 10;
const EMPTY_FREE_TRAILER: [u8; 4] = [0x77, 0x35, 0x94, 0x00];
const FILE_CLASS_NAME: &str = "TFile";
const STREAMER_LIST_CLASS_NAME: &str = "TList";
const STREAMER_LIST_NAME: &str = "StreamerInfo";
const STREAMER_LIST_TITLE: &str = "Doubly linked list";
const EMPTY_STREAMER_INFO_PAYLOAD: [u8; 21] = [
    0x40, 0x00, 0x00, 0x11, 0x00, 0x05, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00,
];
const UUID_PREFIX: [u8; 2] = [0x00, 0x01];
const BRANCH_BITS_OBJECT: u32 = 0x0010_1000;
const BRANCH_BITS_ANY: u32 = 0x0012_0000;

pub(crate) struct PendingWriter {
    path: PathBuf,
    content: PendingContent,
    registry: RootRegistry,
}

impl fmt::Debug for PendingWriter {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PendingWriter")
            .field("path", &self.path)
            .field("content", &self.content)
            .field(
                "user_streamer_count",
                &self.registry.user_streamers.borrow().len(),
            )
            .field(
                "user_encoder_count",
                &self.registry.user_encoders.borrow().len(),
            )
            .finish()
    }
}

#[derive(Debug)]
struct PendingContent {
    tree: Option<PendingTree>,
    objects: Vec<PendingObject>,
    directories: Vec<PendingDirectory>,
}

#[derive(Debug)]
struct PendingDirectory {
    name: String,
    title: String,
    content: PendingContent,
    user_streamers: Rc<RefCell<StreamerRegistry>>,
}

#[derive(Debug)]
struct PendingTree {
    name: String,
    title: String,
    branches: Vec<PendingBranch>,
    entry_count: u64,
    user_streamers: Rc<RefCell<StreamerRegistry>>,
}

#[derive(Debug)]
struct PendingBranch {
    name: String,
    title: String,
    hidden_from_entries: bool,
    storage: PendingBranchStorage,
}

#[derive(Debug)]
enum PendingBranchStorage {
    Primitive(PrimitiveBranchData),
    JaggedPrimitive(JaggedPrimitiveBranchData),
    String(StringBranchData),
    Object(ObjectBranchData),
    Clones(ClonesBranchData),
}

#[derive(Debug)]
struct PrimitiveBranchData {
    primitive: PrimitiveKind,
    len: usize,
    data: Vec<u8>,
}

#[derive(Debug)]
struct JaggedPrimitiveBranchData {
    primitive: PrimitiveKind,
    count_branch_index: usize,
    count_branch_name: String,
    entries: Vec<Vec<u8>>,
}

#[derive(Debug)]
struct StringBranchData {
    kind: StringKind,
    entries: Vec<Vec<u8>>,
}

#[derive(Debug)]
struct ObjectBranchData {
    prototype: DynamicObject,
    entries: Vec<DynamicObject>,
}

#[derive(Debug)]
struct ClonesBranchData {
    prototype: DynamicObject,
    entries: Vec<Vec<DynamicObject>>,
}

#[derive(Debug)]
struct PendingObject {
    key_name: String,
    key_title: String,
    object: PendingWritableObject,
}

#[derive(Debug)]
enum PendingWritableObject {
    Dynamic(DynamicObject),
    Collection(CollectionObject),
}

impl PendingWritableObject {
    fn class_name(&self) -> &str {
        match self {
            Self::Dynamic(object) => object.class_name(),
            Self::Collection(object) => object.class_name(),
        }
    }

    fn title(&self) -> &str {
        self.value_title()
    }

    fn value_title(&self) -> &str {
        match self {
            Self::Dynamic(object) => object.title(),
            Self::Collection(object) => object.title(),
        }
    }
}

impl KeyedRootCodec for PendingWritableObject {
    fn encode_keyed_payload(&self, context: &ValueWriteContext<'_>) -> Result<Vec<u8>> {
        match self {
            Self::Dynamic(object) => object.encode_keyed_payload(context),
            Self::Collection(object) => object.encode_keyed_payload(context),
        }
    }
}

trait KeyedWriteType: Sized {
    type FileWriter<'a>;

    type DirectoryWriter<'a, 'b>
    where
        'b: 'a;

    fn to_pending_keyed_object(&self) -> Result<PendingWritableObject>;

    fn create_keyed_file_writer<'a>(
        file: &'a mut crate::File,
        path: &str,
    ) -> Result<Self::FileWriter<'a>>;

    fn create_keyed_directory_writer<'a, 'b>(
        directory: &'a mut DirectoryWriter<'b>,
        path: &str,
    ) -> Result<Self::DirectoryWriter<'a, 'b>>;
}

impl<T> KeyedWriteType for T
where
    T: ToRootObject,
{
    type FileWriter<'a> = ();
    type DirectoryWriter<'a, 'b>
        = ()
    where
        'b: 'a;

    fn to_pending_keyed_object(&self) -> Result<PendingWritableObject> {
        pending_writable_object_from_public(&self.to_root_object()?)
    }

    fn create_keyed_file_writer<'a>(
        _file: &'a mut crate::File,
        _path: &str,
    ) -> Result<Self::FileWriter<'a>> {
        Err(Error::Unsupported {
            kind: UnsupportedKind::Feature {
                name: "payload-backed keyed objects do not support streaming writers",
            },
            context: Box::new(ErrorContext::default()),
        })
    }

    fn create_keyed_directory_writer<'a, 'b>(
        _directory: &'a mut DirectoryWriter<'b>,
        _path: &str,
    ) -> Result<Self::DirectoryWriter<'a, 'b>> {
        Err(Error::Unsupported {
            kind: UnsupportedKind::Feature {
                name: "payload-backed keyed objects do not support streaming writers",
            },
            context: Box::new(ErrorContext::default()),
        })
    }
}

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
    values: &'a [T],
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
    pending_writer: &'a RefCell<Option<PendingWriter>>,
    directory_path: Vec<usize>,
}

/// Writer for one pending top-level subdirectory.
pub struct DirectoryWriter<'a> {
    pending_writer: &'a RefCell<Option<PendingWriter>>,
    directory_path: Vec<usize>,
}

/// Streaming builder hook for keyed ROOT types that cannot be written as one
/// fully materialized payload.
pub trait RootBuildable: Sized {
    /// Writer returned when building this type at the file root.
    type FileWriter<'a>
    where
        Self: 'a;

    /// Writer returned when building this type inside a directory.
    type DirectoryWriter<'a, 'b>
    where
        Self: 'a,
        Self: 'b,
        'b: 'a;

    #[doc(hidden)]
    fn create_file_writer<'a>(
        file: &'a mut crate::File,
        path: &str,
    ) -> Result<Self::FileWriter<'a>>;

    #[doc(hidden)]
    fn create_directory_writer<'a, 'b>(
        directory: &'a mut DirectoryWriter<'b>,
        path: &str,
    ) -> Result<Self::DirectoryWriter<'a, 'b>>;
}

fn parse_directory_path<'a>(path: &'a str, file_path: &Path) -> Result<Vec<&'a str>> {
    let (directories, leaf) = parse_write_path(path, file_path)?;
    let mut all = directories;
    all.push(leaf);
    Ok(all)
}

fn ensure_pending_directory_path(
    content: &mut PendingContent,
    directories: &[&str],
    user_streamers: &Rc<RefCell<StreamerRegistry>>,
    file_path: &Path,
) -> Result<Vec<usize>> {
    let mut indices = Vec::with_capacity(directories.len());
    let mut current = content;

    for name in directories {
        if name.is_empty() || name.contains('/') {
            return Err(Error::Unsupported {
                kind: UnsupportedKind::Feature {
                    name: "directory names must be non-empty single path segments",
                },
                context: Box::new(file_context(file_path)),
            });
        }

        let index = if let Some(index) = current
            .directories
            .iter()
            .position(|directory| directory.name == *name)
        {
            index
        } else {
            current.directories.push(PendingDirectory {
                name: (*name).to_owned(),
                title: (*name).to_owned(),
                content: PendingContent {
                    tree: None,
                    objects: Vec::new(),
                    directories: Vec::new(),
                },
                user_streamers: Rc::clone(user_streamers),
            });
            current.directories.len() - 1
        };
        indices.push(index);
        current = &mut current.directories[index].content;
    }

    Ok(indices)
}

struct KeyRecord<'a> {
    nbytes: u32,
    version: u16,
    objlen: u32,
    key_len: u16,
    seek_key: u64,
    seek_pdir: u64,
    class_name: &'a str,
    name: &'a [u8],
    title: &'a [u8],
    extra_header: &'a [u8],
    payload: &'a [u8],
    datime: u32,
}

#[derive(Debug)]
struct OwnedKeyRecord {
    nbytes: u32,
    version: u16,
    objlen: u32,
    key_len: u16,
    seek_key: u64,
    seek_pdir: u64,
    class_name: String,
    name: Vec<u8>,
    title: Vec<u8>,
    extra_header: Vec<u8>,
    datime: u32,
}

type SerializedObjectRecord = (OwnedKeyRecord, Vec<u8>, Vec<u8>);

struct BuiltTreeRecords {
    baskets: Vec<BranchBasket>,
    record: OwnedKeyRecord,
    payload: Vec<u8>,
    header: Vec<u8>,
}

struct BuiltDirectoryRecords {
    directory_record: OwnedKeyRecord,
    directory_payload: Vec<u8>,
    directory_header: Vec<u8>,
    tree: Option<BuiltTreeRecords>,
    objects: Vec<SerializedObjectRecord>,
    directories: Vec<BuiltDirectoryRecords>,
    keys_record: OwnedKeyRecord,
    keys_payload: Vec<u8>,
}

impl PendingWriter {
    pub(crate) fn new(path: PathBuf, registry: RootRegistry) -> Self {
        Self {
            path,
            content: PendingContent {
                tree: None,
                objects: Vec::new(),
                directories: Vec::new(),
            },
            registry,
        }
    }

    pub(crate) fn finalize(&self) -> Result<()> {
        let user_streamers = self.registry.user_streamers.borrow();
        let user_encoders = self.registry.user_encoders.borrow();
        if !self.content.directories.is_empty() {
            return write_root_file_with_directories(
                self.path.as_path(),
                &self.content,
                &user_streamers,
                &user_encoders,
            );
        }

        match (self.content.tree.as_ref(), self.content.objects.is_empty()) {
            (None, true) => write_empty_root_file(self.path.as_path()),
            (Some(tree), true) => {
                write_tree_root_file(self.path.as_path(), tree, &user_streamers, &user_encoders)
            }
            (None, false) => write_objects_root_file(
                self.path.as_path(),
                &self.content.objects,
                &user_streamers,
                &user_encoders,
            ),
            (Some(tree), false) => write_tree_and_objects_root_file(
                self.path.as_path(),
                tree,
                &self.content.objects,
                &user_streamers,
                &user_encoders,
            ),
        }
    }

    fn tree_mut(&mut self) -> &mut PendingTree {
        self.content
            .tree
            .as_mut()
            .expect("tree writer should only exist for pending trees")
    }

    fn directory_mut_path(&mut self, path: &[usize]) -> &mut PendingDirectory {
        let (first, rest) = path
            .split_first()
            .expect("directory path should always contain at least one segment");
        let mut directory = &mut self.content.directories[*first];
        for index in rest {
            directory = &mut directory.content.directories[*index];
        }
        directory
    }

    pub(crate) fn write<T>(&mut self, path: &str, value: &T) -> Result<()>
    where
        T: ToRootObject,
    {
        let object = <T as KeyedWriteType>::to_pending_keyed_object(value)?;
        let (directories, leaf) = parse_write_path(path, self.path.as_path())?;
        let content = ensure_pending_content_path(
            &mut self.content,
            directories.as_slice(),
            &self.registry.user_streamers,
            self.path.as_path(),
        )?;
        content.objects.push(PendingObject {
            key_name: leaf.to_owned(),
            key_title: object.title().to_owned(),
            object,
        });
        Ok(())
    }

    pub(crate) fn path(&self) -> &Path {
        self.path.as_path()
    }

    pub(crate) fn ensure_directory_path(&mut self, path: &str) -> Result<Vec<usize>> {
        let directories = parse_directory_path(path, self.path.as_path())?;
        ensure_pending_directory_path(
            &mut self.content,
            directories.as_slice(),
            &self.registry.user_streamers,
            self.path.as_path(),
        )
    }

    pub(crate) fn ensure_tree_path(&mut self, path: &str) -> Result<Vec<usize>> {
        let (directories, leaf) = parse_write_path(path, self.path.as_path())?;
        let directory_path = ensure_pending_directory_path(
            &mut self.content,
            directories.as_slice(),
            &self.registry.user_streamers,
            self.path.as_path(),
        )?;
        let mut content = &mut self.content;
        for index in &directory_path {
            content = &mut content.directories[*index].content;
        }
        if content.tree.is_some() {
            return Err(Error::Unsupported {
                kind: UnsupportedKind::Feature {
                    name: if directory_path.is_empty() {
                        "multiple writable trees in one file"
                    } else {
                        "multiple writable trees in one directory"
                    },
                },
                context: Box::new(file_context(self.path.as_path())),
            });
        }
        content.tree.replace(PendingTree::new(
            leaf,
            Rc::clone(&self.registry.user_streamers),
        ));
        Ok(directory_path)
    }
}

impl PendingTree {
    fn new(name: &str, user_streamers: Rc<RefCell<StreamerRegistry>>) -> Self {
        Self {
            name: name.to_owned(),
            title: String::new(),
            branches: Vec::new(),
            entry_count: 0,
            user_streamers,
        }
    }

    fn branch<T>(&mut self, name: &str, path: &Path) -> Result<()>
    where
        T: TreeBranchType,
    {
        if self.entry_count != 0 {
            return Err(Error::Unsupported {
                kind: UnsupportedKind::Feature {
                    name: "declaring branches after writing entries",
                },
                context: Box::new(tree_context(path, &self.name)),
            });
        }

        if self.branches.iter().any(|branch| branch.name == name) {
            return Err(Error::Unsupported {
                kind: UnsupportedKind::Feature {
                    name: "duplicate branch names in a write session",
                },
                context: Box::new(tree_context(path, &self.name)),
            });
        }

        let primitive = T::primitive_kind();
        let len = T::storage_len();
        self.branches.push(PendingBranch {
            name: name.to_owned(),
            title: branch_title(name, primitive, len),
            hidden_from_entries: false,
            storage: PendingBranchStorage::Primitive(PrimitiveBranchData {
                primitive,
                len,
                data: Vec::new(),
            }),
        });
        Ok(())
    }

    fn branch_jagged_with_count_name<T>(
        &mut self,
        name: &str,
        count_branch_name: &str,
        path: &Path,
    ) -> Result<()>
    where
        T: JaggedBranchType,
    {
        if self.entry_count != 0 {
            return Err(Error::Unsupported {
                kind: UnsupportedKind::Feature {
                    name: "declaring branches after writing entries",
                },
                context: Box::new(tree_context(path, &self.name)),
            });
        }

        if self
            .branches
            .iter()
            .any(|branch| branch.name == name || branch.name == count_branch_name)
        {
            return Err(Error::Unsupported {
                kind: UnsupportedKind::Feature {
                    name: "duplicate branch names in a write session",
                },
                context: Box::new(tree_context(path, &self.name)),
            });
        }

        let count_branch_index = self.branches.len();
        self.branches.push(PendingBranch {
            name: count_branch_name.to_owned(),
            title: branch_title(count_branch_name, PrimitiveKind::Int32, 1),
            hidden_from_entries: true,
            storage: PendingBranchStorage::Primitive(PrimitiveBranchData {
                primitive: PrimitiveKind::Int32,
                len: 1,
                data: Vec::new(),
            }),
        });

        let primitive = T::primitive_kind();
        self.branches.push(PendingBranch {
            name: name.to_owned(),
            title: format!("{name}[{count_branch_name}]/{}", leaflist_code(primitive)),
            hidden_from_entries: false,
            storage: PendingBranchStorage::JaggedPrimitive(JaggedPrimitiveBranchData {
                primitive,
                count_branch_index,
                count_branch_name: count_branch_name.to_owned(),
                entries: Vec::new(),
            }),
        });
        Ok(())
    }

    fn branch_jagged<T>(&mut self, name: &str, count_branch_name: &str, path: &Path) -> Result<()>
    where
        T: JaggedBranchType,
    {
        self.branch_jagged_with_count_name::<T>(name, count_branch_name, path)
    }

    fn branch_object<T>(&mut self, name: &str, prototype: &T, path: &Path) -> Result<()>
    where
        T: ToBranchValue,
    {
        if self.entry_count != 0 {
            return Err(Error::Unsupported {
                kind: UnsupportedKind::Feature {
                    name: "declaring branches after writing entries",
                },
                context: Box::new(tree_context(path, &self.name)),
            });
        }

        if self.branches.iter().any(|branch| branch.name == name) {
            return Err(Error::Unsupported {
                kind: UnsupportedKind::Feature {
                    name: "duplicate branch names in a write session",
                },
                context: Box::new(tree_context(path, &self.name)),
            });
        }

        let prototype = prototype.to_branch_value()?;
        self.branches.push(PendingBranch {
            name: name.to_owned(),
            title: name.to_owned(),
            hidden_from_entries: false,
            storage: PendingBranchStorage::Object(ObjectBranchData {
                prototype,
                entries: Vec::new(),
            }),
        });
        Ok(())
    }

    fn branch_string(&mut self, name: &str, path: &Path) -> Result<()> {
        if self.entry_count != 0 {
            return Err(Error::Unsupported {
                kind: UnsupportedKind::Feature {
                    name: "declaring branches after writing entries",
                },
                context: Box::new(tree_context(path, &self.name)),
            });
        }

        if self.branches.iter().any(|branch| branch.name == name) {
            return Err(Error::Unsupported {
                kind: UnsupportedKind::Feature {
                    name: "duplicate branch names in a write session",
                },
                context: Box::new(tree_context(path, &self.name)),
            });
        }

        self.branches.push(PendingBranch {
            name: name.to_owned(),
            title: name.to_owned(),
            hidden_from_entries: false,
            storage: PendingBranchStorage::String(StringBranchData {
                kind: StringKind::TString,
                entries: Vec::new(),
            }),
        });
        Ok(())
    }

    fn branch_clones<T>(&mut self, name: &str, prototype: &T, path: &Path) -> Result<()>
    where
        T: ToBranchValue,
    {
        if self.entry_count != 0 {
            return Err(Error::Unsupported {
                kind: UnsupportedKind::Feature {
                    name: "declaring branches after writing entries",
                },
                context: Box::new(tree_context(path, &self.name)),
            });
        }

        if self.branches.iter().any(|branch| branch.name == name) {
            return Err(Error::Unsupported {
                kind: UnsupportedKind::Feature {
                    name: "duplicate branch names in a write session",
                },
                context: Box::new(tree_context(path, &self.name)),
            });
        }

        let prototype = prototype.to_branch_value()?;
        {
            let mut user_streamers = self.user_streamers.borrow_mut();
            if user_streamers.get_latest(prototype.class_name()).is_none() {
                ensure_generated_dynamic_schema(&mut user_streamers, &prototype, true)?;
            }
        }
        self.branches.push(PendingBranch {
            name: name.to_owned(),
            title: name.to_owned(),
            hidden_from_entries: false,
            storage: PendingBranchStorage::Clones(ClonesBranchData {
                prototype,
                entries: Vec::new(),
            }),
        });
        Ok(())
    }

    fn validate_branch_value<V>(&self, index: usize, value: &V, path: &Path) -> Result<()>
    where
        V: EntryValue,
    {
        let index = self.visible_branch_index(index)?;
        let user_streamers = self.user_streamers.borrow();
        value.validate(self, index, &user_streamers, path, &self.name)
    }

    fn write_branch_value<V>(&mut self, index: usize, value: V, path: &Path) -> Result<()>
    where
        V: EntryValue,
    {
        let index = self.visible_branch_index(index)?;
        let user_streamers = self.user_streamers.borrow().clone();
        let tree_name = self.name.clone();
        value.encode_into(self, index, &user_streamers, path, &tree_name)
    }

    fn validate_entry_arity(&self, arity: usize, path: &Path) -> Result<()> {
        if self
            .branches
            .iter()
            .filter(|branch| !branch.hidden_from_entries)
            .count()
            == arity
        {
            return Ok(());
        }

        Err(Error::SchemaMismatch {
            expected: ExpectedType::Description(format!(
                "{} declared branches",
                self.branches
                    .iter()
                    .filter(|branch| !branch.hidden_from_entries)
                    .count()
            )),
            found: FoundType::Description(format!("{arity} entry values")),
            context: Box::new(tree_context(path, &self.name)),
        })
    }

    fn visible_branch_index(&self, visible_index: usize) -> Result<usize> {
        self.branches
            .iter()
            .enumerate()
            .filter(|(_, branch)| !branch.hidden_from_entries)
            .nth(visible_index)
            .map(|(index, _)| index)
            .ok_or_else(|| Error::SchemaMismatch {
                expected: ExpectedType::Description(format!(
                    "{} declared branches",
                    self.branches
                        .iter()
                        .filter(|branch| !branch.hidden_from_entries)
                        .count()
                )),
                found: FoundType::Description(format!("missing branch index {visible_index}")),
                context: Box::new(ErrorContext::default().with_object_path(self.name.clone())),
            })
    }
}

impl PendingDirectory {
    fn tree_mut(&mut self) -> &mut PendingTree {
        self.content
            .tree
            .as_mut()
            .expect("directory tree writer should only exist for pending trees")
    }

    fn write<T>(&mut self, path: &str, value: &T, file_path: &Path) -> Result<()>
    where
        T: ToRootObject,
    {
        let object = <T as KeyedWriteType>::to_pending_keyed_object(value)?;
        let (directories, leaf) = parse_write_path(path, file_path)?;
        let content = ensure_pending_content_path(
            &mut self.content,
            directories.as_slice(),
            &self.user_streamers,
            file_path,
        )?;
        content.objects.push(PendingObject {
            key_name: leaf.to_owned(),
            key_title: object.title().to_owned(),
            object,
        });
        Ok(())
    }

    fn ensure_directory_path(&mut self, path: &str, file_path: &Path) -> Result<Vec<usize>> {
        let directories = parse_directory_path(path, file_path)?;
        ensure_pending_directory_path(
            &mut self.content,
            directories.as_slice(),
            &self.user_streamers,
            file_path,
        )
    }

    fn ensure_tree_path(&mut self, path: &str, file_path: &Path) -> Result<Vec<usize>> {
        let (directories, leaf) = parse_write_path(path, file_path)?;
        let directory_path = ensure_pending_directory_path(
            &mut self.content,
            directories.as_slice(),
            &self.user_streamers,
            file_path,
        )?;
        let mut content = &mut self.content;
        for index in &directory_path {
            content = &mut content.directories[*index].content;
        }
        if content.tree.is_some() {
            return Err(Error::Unsupported {
                kind: UnsupportedKind::Feature {
                    name: "multiple writable trees in one directory",
                },
                context: Box::new(file_context(file_path)),
            });
        }
        content
            .tree
            .replace(PendingTree::new(leaf, Rc::clone(&self.user_streamers)));
        Ok(directory_path)
    }
}

fn parse_write_path<'a>(path: &'a str, file_path: &Path) -> Result<(Vec<&'a str>, &'a str)> {
    let trimmed = path.trim_matches('/');
    if trimmed.is_empty() {
        return Err(Error::MissingPath {
            path: path.to_owned(),
            context: Box::new(file_context(file_path)),
        });
    }

    let segments: Vec<_> = trimmed.split('/').collect();
    if segments.iter().any(|segment| segment.is_empty()) {
        return Err(Error::Unsupported {
            kind: UnsupportedKind::Feature {
                name: "write paths must not contain empty segments",
            },
            context: Box::new(file_context(file_path).with_object_path(path.to_owned())),
        });
    }

    let (leaf, directories) = segments
        .split_last()
        .expect("non-empty write path should always have a leaf segment");
    Ok((directories.to_vec(), *leaf))
}

fn ensure_pending_content_path<'a>(
    content: &'a mut PendingContent,
    directories: &[&str],
    user_streamers: &Rc<RefCell<StreamerRegistry>>,
    file_path: &Path,
) -> Result<&'a mut PendingContent> {
    let indices = ensure_pending_directory_path(content, directories, user_streamers, file_path)?;
    let mut current = content;
    for index in indices {
        current = &mut current.directories[index].content;
    }
    Ok(current)
}

impl PendingBranch {
    fn expected_type(&self) -> ExpectedType {
        match &self.storage {
            PendingBranchStorage::Primitive(branch) => {
                if branch.len == 1 {
                    ExpectedType::Description(branch.primitive.type_name().to_owned())
                } else {
                    ExpectedType::Description(format!(
                        "{}[{}]",
                        branch.primitive.type_name(),
                        branch.len
                    ))
                }
            }
            PendingBranchStorage::JaggedPrimitive(branch) => ExpectedType::Description(format!(
                "{}[{}]",
                branch.primitive.type_name(),
                branch.count_branch_name
            )),
            PendingBranchStorage::Object(branch) => {
                ExpectedType::Description(branch.prototype.class_name().to_owned())
            }
            PendingBranchStorage::String(branch) => {
                ExpectedType::Description(branch.kind.type_name().to_owned())
            }
            PendingBranchStorage::Clones(branch) => ExpectedType::Description(format!(
                "TClonesArray<{}>",
                branch.prototype.class_name()
            )),
        }
    }
}

fn generated_jagged_count_branch_name(branch_name: &str) -> String {
    format!("n{branch_name}")
}

fn pending_writable_object_from_public(value: &Object) -> Result<PendingWritableObject> {
    match value {
        Object::ObjString(object) => Ok(PendingWritableObject::Collection(
            CollectionObject::ObjString(object.clone()),
        )),
        Object::ObjArray(object) => Ok(PendingWritableObject::Collection(
            CollectionObject::ObjArray(object.clone()),
        )),
        Object::List(object) => Ok(PendingWritableObject::Collection(CollectionObject::List(
            object.clone(),
        ))),
        Object::Map(object) => Ok(PendingWritableObject::Collection(CollectionObject::Map(
            object.clone(),
        ))),
        Object::Dynamic(object) => Ok(PendingWritableObject::Dynamic(object.clone())),
        _ => Err(Error::Unsupported {
            kind: UnsupportedKind::Feature {
                name: "writing unsupported top-level ROOT object classes",
            },
            context: Box::new(
                ErrorContext::default()
                    .with_class_name(value.class_name().to_owned())
                    .with_object_path(value.name().to_owned()),
            ),
        }),
    }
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

    fn with_tree_mut<R>(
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

impl KeyedWriteType for crate::Tree {
    type FileWriter<'a> = TreeWriter<'a>;
    type DirectoryWriter<'a, 'b>
        = TreeWriter<'a>
    where
        'b: 'a;

    fn to_pending_keyed_object(&self) -> Result<PendingWritableObject> {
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
                kind: crate::UnsupportedKind::Feature {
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

impl KeyedWriteType for crate::Directory {
    type FileWriter<'a> = DirectoryWriter<'a>;
    type DirectoryWriter<'a, 'b>
        = DirectoryWriter<'a>
    where
        'b: 'a;

    fn to_pending_keyed_object(&self) -> Result<PendingWritableObject> {
        Err(Error::Unsupported {
            kind: UnsupportedKind::Feature {
                name: "directories are written through streaming builders, not payload-backed writes",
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
                kind: crate::UnsupportedKind::Feature {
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

    fn create_keyed_directory_writer<'a, 'b>(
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

impl RootBuildable for crate::Directory {
    type FileWriter<'a>
        = DirectoryWriter<'a>
    where
        Self: 'a;
    type DirectoryWriter<'a, 'b>
        = DirectoryWriter<'a>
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
    pub fn writer<T>(&mut self, path: &str) -> Result<T::DirectoryWriter<'_, 'a>>
    where
        T: RootBuildable,
    {
        T::create_directory_writer(self, path)
    }

    fn with_directory_mut<R>(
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

    fn path(&self) -> PathBuf {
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

pub(crate) fn write_empty_root_file(path: &Path) -> Result<()> {
    let name = path.to_string_lossy();
    let name_bytes = name.as_bytes();
    let name_len = u16::try_from(name_bytes.len()).unwrap_or(u16::MAX);
    let datime = packed_root_datetime_now();

    let file_key_len = SMALL_KEY_FIXED_BYTES
        .checked_add(tstring_size(FILE_CLASS_NAME))
        .and_then(|size| size.checked_add(tstring_size_bytes(name_bytes.len())))
        .and_then(|size| size.checked_add(tstring_size("")))
        .unwrap_or(u16::MAX);
    let file_objlen = 62_u32.saturating_add(u32::from(name_len));
    let file_nbytes = u32::from(file_key_len).saturating_add(file_objlen);

    let seek_info = u64::from(DEFAULT_FILE_BEGIN).saturating_add(u64::from(file_nbytes));
    let seek_keys = seek_info.saturating_add(u64::from(EMPTY_STREAMER_INFO_NBYTES));

    let keys_key_len = file_key_len;
    let keys_nbytes = u32::from(keys_key_len).saturating_add(EMPTY_KEYS_PAYLOAD_LEN);
    let nbytes_name = 36_u32.saturating_add(u32::from(name_len).saturating_mul(2));

    let seek_free = seek_keys.saturating_add(u64::from(keys_nbytes));
    let free_key_len = file_key_len;
    let nbytes_free = u32::from(free_key_len).saturating_add(EMPTY_FREE_PAYLOAD_LEN);
    let end = seek_free.saturating_add(u64::from(nbytes_free));

    let uuid = make_uuid(path);
    let header = FileHeader::for_empty_file(
        end,
        seek_free,
        nbytes_free,
        1,
        nbytes_name,
        seek_info,
        EMPTY_STREAMER_INFO_NBYTES,
        uuid,
    );

    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(path)
        .map_err(|source| Error::io(source, file_context(path)))?;

    header
        .write_to(&mut file)
        .map_err(|source| Error::io(source, file_context(path)))?;

    let header_size = 63usize;
    let begin = usize::try_from(DEFAULT_FILE_BEGIN).unwrap_or(0);
    if begin > header_size {
        write_zeros(&mut file, begin - header_size, path)?;
    }

    let file_payload = file_payload(
        name_bytes,
        keys_nbytes,
        nbytes_name,
        u32::try_from(seek_keys).unwrap_or(u32::MAX),
        uuid,
        file_objlen,
        datime,
    );
    write_key_record(
        &mut file,
        KeyRecord {
            nbytes: file_nbytes,
            version: SMALL_KEY_VERSION,
            objlen: file_objlen,
            key_len: file_key_len,
            seek_key: u64::from(DEFAULT_FILE_BEGIN),
            seek_pdir: 0,
            class_name: FILE_CLASS_NAME,
            name: name_bytes,
            title: b"",
            extra_header: b"",
            payload: &file_payload,
            datime,
        },
        path,
    )?;

    write_key_record(
        &mut file,
        KeyRecord {
            nbytes: EMPTY_STREAMER_INFO_NBYTES,
            version: SMALL_KEY_VERSION,
            objlen: EMPTY_STREAMER_INFO_PAYLOAD_LEN,
            key_len: EMPTY_STREAMER_INFO_KEY_LEN,
            seek_key: seek_info,
            seek_pdir: u64::from(DEFAULT_FILE_BEGIN),
            class_name: STREAMER_LIST_CLASS_NAME,
            name: STREAMER_LIST_NAME.as_bytes(),
            title: STREAMER_LIST_TITLE.as_bytes(),
            extra_header: b"",
            payload: &EMPTY_STREAMER_INFO_PAYLOAD,
            datime,
        },
        path,
    )?;

    let zero_keys = 0_u32.to_be_bytes();
    write_key_record(
        &mut file,
        KeyRecord {
            nbytes: keys_nbytes,
            version: SMALL_KEY_VERSION,
            objlen: EMPTY_KEYS_PAYLOAD_LEN,
            key_len: keys_key_len,
            seek_key: seek_keys,
            seek_pdir: u64::from(DEFAULT_FILE_BEGIN),
            class_name: FILE_CLASS_NAME,
            name: name_bytes,
            title: b"",
            extra_header: b"",
            payload: &zero_keys,
            datime,
        },
        path,
    )?;

    let free_payload = free_payload(end);
    write_key_record(
        &mut file,
        KeyRecord {
            nbytes: nbytes_free,
            version: SMALL_KEY_VERSION,
            objlen: EMPTY_FREE_PAYLOAD_LEN,
            key_len: free_key_len,
            seek_key: seek_free,
            seek_pdir: u64::from(DEFAULT_FILE_BEGIN),
            class_name: FILE_CLASS_NAME,
            name: name_bytes,
            title: b"",
            extra_header: b"",
            payload: &free_payload,
            datime,
        },
        path,
    )?;

    file.flush()
        .map_err(|source| Error::io(source, file_context(path)))?;

    Ok(())
}

fn write_tree_root_file(
    path: &Path,
    tree: &PendingTree,
    user_streamers: &StreamerRegistry,
    user_encoders: &[Rc<dyn RootObjectEncoder>],
) -> Result<()> {
    if tree.branches.is_empty() {
        return Err(Error::Unsupported {
            kind: UnsupportedKind::Feature {
                name: "writing trees without declared branches",
            },
            context: Box::new(tree_context(path, &tree.name)),
        });
    }

    let name = path.to_string_lossy();
    let name_bytes = name.as_bytes();
    let name_len = u16::try_from(name_bytes.len()).unwrap_or(u16::MAX);
    let datime = packed_root_datetime_now();

    let file_key_len = SMALL_KEY_FIXED_BYTES
        .checked_add(tstring_size(FILE_CLASS_NAME))
        .and_then(|size| size.checked_add(tstring_size_bytes(name_bytes.len())))
        .and_then(|size| size.checked_add(tstring_size("")))
        .unwrap_or(u16::MAX);
    let file_objlen = 62_u32.saturating_add(u32::from(name_len));
    let file_nbytes = u32::from(file_key_len).saturating_add(file_objlen);
    let nbytes_name = 36_u32.saturating_add(u32::from(name_len).saturating_mul(2));

    let mut next_offset = u64::from(DEFAULT_FILE_BEGIN).saturating_add(u64::from(file_nbytes));
    let mut branch_baskets = Vec::with_capacity(tree.branches.len());
    let basket_context = BranchBasketContext {
        path,
        tree_name: &tree.name,
        user_streamers,
        user_encoders,
    };
    for branch in &tree.branches {
        let basket = if tree.entry_count == 0 {
            BranchBasket::empty()
        } else {
            BranchBasket::new(
                branch,
                &basket_context,
                tree.entry_count,
                next_offset,
                u64::from(DEFAULT_FILE_BEGIN),
            )?
        };
        next_offset = next_offset.saturating_add(u64::from(basket.nbytes));
        branch_baskets.push(basket);
    }

    let tree_key_len = key_header_len(
        SMALL_KEY_VERSION,
        "TTree",
        tree.name.as_bytes(),
        tree.title.as_bytes(),
        b"",
    );
    let tree_payload = serialize_tree_payload(tree, &branch_baskets, tree_key_len, user_streamers)?;
    let tree_record = KeyRecord {
        nbytes: key_record_nbytes(
            SMALL_KEY_VERSION,
            "TTree",
            tree.name.as_bytes(),
            tree.title.as_bytes(),
            b"",
            &tree_payload,
        ),
        version: SMALL_KEY_VERSION,
        objlen: u32::try_from(tree_payload.len()).unwrap_or(u32::MAX),
        key_len: tree_key_len,
        seek_key: next_offset,
        seek_pdir: u64::from(DEFAULT_FILE_BEGIN),
        class_name: "TTree",
        name: tree.name.as_bytes(),
        title: tree.title.as_bytes(),
        extra_header: b"",
        payload: &tree_payload,
        datime,
    };
    let tree_header = serialize_key_header(&tree_record);
    let tree_key_offset = next_offset;
    next_offset = next_offset.saturating_add(u64::from(tree_record.nbytes));

    let streamer_info_key_len = key_header_len(
        SMALL_KEY_VERSION,
        STREAMER_LIST_CLASS_NAME,
        STREAMER_LIST_NAME.as_bytes(),
        STREAMER_LIST_TITLE.as_bytes(),
        b"",
    );
    let mut dynamic_objects = Vec::new();
    collect_tree_dynamic_objects(&mut dynamic_objects, tree);
    let tree_streamer_info_payload = if dynamic_objects.is_empty() {
        tree_writer_streamer_info_payload().to_vec()
    } else {
        tree_and_dynamic_writer_streamer_info_payload(dynamic_objects.as_slice(), user_streamers)?
    };
    let streamer_info_nbytes = key_record_nbytes(
        SMALL_KEY_VERSION,
        STREAMER_LIST_CLASS_NAME,
        STREAMER_LIST_NAME.as_bytes(),
        STREAMER_LIST_TITLE.as_bytes(),
        b"",
        tree_streamer_info_payload.as_slice(),
    );
    let seek_info = next_offset;
    next_offset = next_offset.saturating_add(u64::from(streamer_info_nbytes));

    let keys_key_len = file_key_len;
    let keys_payload_len =
        EMPTY_KEYS_PAYLOAD_LEN.saturating_add(u32::try_from(tree_header.len()).unwrap_or(u32::MAX));
    let keys_nbytes = u32::from(keys_key_len).saturating_add(keys_payload_len);
    let seek_keys = next_offset;
    next_offset = next_offset.saturating_add(u64::from(keys_nbytes));

    let free_key_len = file_key_len;
    let nbytes_free = u32::from(free_key_len).saturating_add(EMPTY_FREE_PAYLOAD_LEN);
    let seek_free = next_offset;
    let end = seek_free.saturating_add(u64::from(nbytes_free));

    let uuid = make_uuid(path);
    let header = FileHeader::for_empty_file(
        end,
        seek_free,
        nbytes_free,
        1,
        nbytes_name,
        seek_info,
        streamer_info_nbytes,
        uuid,
    );

    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(path)
        .map_err(|source| Error::io(source, file_context(path)))?;

    header
        .write_to(&mut file)
        .map_err(|source| Error::io(source, file_context(path)))?;

    let header_size = 63usize;
    let begin = usize::try_from(DEFAULT_FILE_BEGIN).unwrap_or(0);
    if begin > header_size {
        write_zeros(&mut file, begin - header_size, path)?;
    }

    let file_payload = file_payload(
        name_bytes,
        keys_nbytes,
        nbytes_name,
        u32::try_from(seek_keys).unwrap_or(u32::MAX),
        uuid,
        file_objlen,
        datime,
    );
    write_key_record(
        &mut file,
        KeyRecord {
            nbytes: file_nbytes,
            version: SMALL_KEY_VERSION,
            objlen: file_objlen,
            key_len: file_key_len,
            seek_key: u64::from(DEFAULT_FILE_BEGIN),
            seek_pdir: 0,
            class_name: FILE_CLASS_NAME,
            name: name_bytes,
            title: b"",
            extra_header: b"",
            payload: &file_payload,
            datime,
        },
        path,
    )?;

    for basket in &branch_baskets {
        if tree.entry_count == 0 {
            continue;
        }

        write_key_record(
            &mut file,
            KeyRecord {
                nbytes: basket.nbytes,
                version: LARGE_KEY_VERSION,
                objlen: u32::try_from(basket.payload.len()).unwrap_or(u32::MAX),
                key_len: basket.key_len,
                seek_key: basket.seek_key,
                seek_pdir: basket.seek_pdir,
                class_name: "TBasket",
                name: basket.name.as_bytes(),
                title: tree.name.as_bytes(),
                extra_header: &basket.header,
                payload: &basket.payload,
                datime,
            },
            path,
        )?;
    }

    let tree_nbytes = tree_record.nbytes;
    write_key_record(&mut file, tree_record, path)?;

    write_key_record(
        &mut file,
        KeyRecord {
            nbytes: streamer_info_nbytes,
            version: SMALL_KEY_VERSION,
            objlen: u32::try_from(tree_streamer_info_payload.len()).unwrap_or(u32::MAX),
            key_len: streamer_info_key_len,
            seek_key: seek_info,
            seek_pdir: u64::from(DEFAULT_FILE_BEGIN),
            class_name: STREAMER_LIST_CLASS_NAME,
            name: STREAMER_LIST_NAME.as_bytes(),
            title: STREAMER_LIST_TITLE.as_bytes(),
            extra_header: b"",
            payload: tree_streamer_info_payload.as_slice(),
            datime,
        },
        path,
    )?;

    let mut keys_payload = Vec::with_capacity(usize::try_from(keys_payload_len).unwrap_or(0));
    keys_payload.extend_from_slice(&1_u32.to_be_bytes());
    keys_payload.extend_from_slice(&tree_header);
    write_key_record(
        &mut file,
        KeyRecord {
            nbytes: keys_nbytes,
            version: SMALL_KEY_VERSION,
            objlen: keys_payload_len,
            key_len: keys_key_len,
            seek_key: seek_keys,
            seek_pdir: u64::from(DEFAULT_FILE_BEGIN),
            class_name: FILE_CLASS_NAME,
            name: name_bytes,
            title: b"",
            extra_header: b"",
            payload: &keys_payload,
            datime,
        },
        path,
    )?;

    let free_payload = free_payload(end);
    write_key_record(
        &mut file,
        KeyRecord {
            nbytes: nbytes_free,
            version: SMALL_KEY_VERSION,
            objlen: EMPTY_FREE_PAYLOAD_LEN,
            key_len: free_key_len,
            seek_key: seek_free,
            seek_pdir: u64::from(DEFAULT_FILE_BEGIN),
            class_name: FILE_CLASS_NAME,
            name: name_bytes,
            title: b"",
            extra_header: b"",
            payload: &free_payload,
            datime,
        },
        path,
    )?;

    debug_assert_eq!(
        seek_keys,
        tree_key_offset
            .saturating_add(u64::from(tree_nbytes))
            .saturating_add(u64::from(streamer_info_nbytes))
    );

    file.flush()
        .map_err(|source| Error::io(source, file_context(path)))?;

    Ok(())
}

fn build_object_records(
    pending: &[PendingObject],
    start_offset: u64,
    seek_pdir: u64,
    datime: u32,
    user_streamers: &StreamerRegistry,
    user_encoders: &[Rc<dyn RootObjectEncoder>],
) -> Result<Vec<SerializedObjectRecord>> {
    let mut next_offset = start_offset;
    let mut objects: Vec<SerializedObjectRecord> = Vec::with_capacity(pending.len());
    for pending_object in pending {
        let object = &pending_object.object;
        let key_name = pending_object.key_name.as_bytes();
        let key_title = pending_object.key_title.as_bytes();
        let payload = serialize_top_level_object(object, user_streamers, user_encoders)?;
        let record = OwnedKeyRecord {
            nbytes: key_record_nbytes(
                SMALL_KEY_VERSION,
                object.class_name(),
                key_name,
                key_title,
                b"",
                &payload,
            ),
            version: SMALL_KEY_VERSION,
            objlen: u32::try_from(payload.len()).unwrap_or(u32::MAX),
            key_len: key_header_len(
                SMALL_KEY_VERSION,
                object.class_name(),
                key_name,
                key_title,
                b"",
            ),
            seek_key: next_offset,
            seek_pdir,
            class_name: object.class_name().to_owned(),
            name: key_name.to_vec(),
            title: key_title.to_vec(),
            extra_header: Vec::new(),
            datime,
        };
        let header = serialize_key_header(&KeyRecord {
            nbytes: record.nbytes,
            version: record.version,
            objlen: record.objlen,
            key_len: record.key_len,
            seek_key: record.seek_key,
            seek_pdir: record.seek_pdir,
            class_name: record.class_name.as_str(),
            name: record.name.as_slice(),
            title: record.title.as_slice(),
            extra_header: record.extra_header.as_slice(),
            payload: &payload,
            datime: record.datime,
        });
        next_offset = next_offset.saturating_add(u64::from(record.nbytes));
        objects.push((record, payload, header));
    }
    Ok(objects)
}

fn build_tree_records(
    tree: &PendingTree,
    path: &Path,
    start_offset: u64,
    seek_pdir: u64,
    datime: u32,
    user_streamers: &StreamerRegistry,
    user_encoders: &[Rc<dyn RootObjectEncoder>],
) -> Result<Option<BuiltTreeRecords>> {
    let Some(tree) = Some(tree).filter(|tree| !tree.branches.is_empty()) else {
        return Ok(None);
    };

    let mut next_offset = start_offset;
    let mut branch_baskets = Vec::with_capacity(tree.branches.len());
    let basket_context = BranchBasketContext {
        path,
        tree_name: &tree.name,
        user_streamers,
        user_encoders,
    };
    for branch in &tree.branches {
        let basket = if tree.entry_count == 0 {
            BranchBasket::empty()
        } else {
            BranchBasket::new(
                branch,
                &basket_context,
                tree.entry_count,
                next_offset,
                seek_pdir,
            )?
        };
        next_offset = next_offset.saturating_add(u64::from(basket.nbytes));
        branch_baskets.push(basket);
    }

    let tree_key_len = key_header_len(
        SMALL_KEY_VERSION,
        "TTree",
        tree.name.as_bytes(),
        tree.title.as_bytes(),
        b"",
    );
    let tree_payload = serialize_tree_payload(tree, &branch_baskets, tree_key_len, user_streamers)?;
    let record = OwnedKeyRecord {
        nbytes: key_record_nbytes(
            SMALL_KEY_VERSION,
            "TTree",
            tree.name.as_bytes(),
            tree.title.as_bytes(),
            b"",
            &tree_payload,
        ),
        version: SMALL_KEY_VERSION,
        objlen: u32::try_from(tree_payload.len()).unwrap_or(u32::MAX),
        key_len: tree_key_len,
        seek_key: next_offset,
        seek_pdir,
        class_name: "TTree".to_owned(),
        name: tree.name.as_bytes().to_vec(),
        title: tree.title.as_bytes().to_vec(),
        extra_header: Vec::new(),
        datime,
    };
    let header = serialize_key_header(&KeyRecord {
        nbytes: record.nbytes,
        version: record.version,
        objlen: record.objlen,
        key_len: record.key_len,
        seek_key: record.seek_key,
        seek_pdir: record.seek_pdir,
        class_name: record.class_name.as_str(),
        name: record.name.as_slice(),
        title: record.title.as_slice(),
        extra_header: record.extra_header.as_slice(),
        payload: &tree_payload,
        datime: record.datime,
    });

    Ok(Some(BuiltTreeRecords {
        baskets: branch_baskets,
        record,
        payload: tree_payload,
        header,
    }))
}

fn build_directory_records(
    path: &Path,
    directory: &PendingDirectory,
    start_offset: u64,
    seek_parent: u64,
    datime: u32,
    user_streamers: &StreamerRegistry,
    user_encoders: &[Rc<dyn RootObjectEncoder>],
) -> Result<BuiltDirectoryRecords> {
    let directory_key_len = key_header_len(
        SMALL_KEY_VERSION,
        "TDirectory",
        directory.name.as_bytes(),
        directory.title.as_bytes(),
        b"",
    );
    let empty_directory_payload = [0_u8; 60];
    let directory_record = OwnedKeyRecord {
        nbytes: key_record_nbytes(
            SMALL_KEY_VERSION,
            "TDirectory",
            directory.name.as_bytes(),
            directory.title.as_bytes(),
            b"",
            &empty_directory_payload,
        ),
        version: SMALL_KEY_VERSION,
        objlen: 60,
        key_len: directory_key_len,
        seek_key: start_offset,
        seek_pdir: seek_parent,
        class_name: "TDirectory".to_owned(),
        name: directory.name.as_bytes().to_vec(),
        title: directory.title.as_bytes().to_vec(),
        extra_header: Vec::new(),
        datime,
    };
    let directory_header = serialize_key_header(&KeyRecord {
        nbytes: directory_record.nbytes,
        version: directory_record.version,
        objlen: directory_record.objlen,
        key_len: directory_record.key_len,
        seek_key: directory_record.seek_key,
        seek_pdir: directory_record.seek_pdir,
        class_name: directory_record.class_name.as_str(),
        name: directory_record.name.as_slice(),
        title: directory_record.title.as_slice(),
        extra_header: directory_record.extra_header.as_slice(),
        payload: &empty_directory_payload,
        datime: directory_record.datime,
    });

    let tree = if let Some(tree) = directory.content.tree.as_ref() {
        build_tree_records(
            tree,
            path,
            start_offset.saturating_add(u64::from(directory_record.nbytes)),
            directory_record.seek_key,
            datime,
            user_streamers,
            user_encoders,
        )?
    } else {
        None
    };
    let objects_start = tree
        .as_ref()
        .map(|tree| {
            tree.record
                .seek_key
                .saturating_add(u64::from(tree.record.nbytes))
        })
        .unwrap_or_else(|| start_offset.saturating_add(u64::from(directory_record.nbytes)));
    let objects = build_object_records(
        &directory.content.objects,
        objects_start,
        directory_record.seek_key,
        datime,
        user_streamers,
        user_encoders,
    )?;

    let mut next_offset = objects
        .last()
        .map(|(record, _, _)| record.seek_key.saturating_add(u64::from(record.nbytes)))
        .or_else(|| {
            tree.as_ref().map(|tree| {
                tree.record
                    .seek_key
                    .saturating_add(u64::from(tree.record.nbytes))
            })
        })
        .unwrap_or_else(|| start_offset.saturating_add(u64::from(directory_record.nbytes)));

    let mut directories = Vec::with_capacity(directory.content.directories.len());
    for child in &directory.content.directories {
        let records = build_directory_records(
            path,
            child,
            next_offset,
            directory_record.seek_key,
            datime,
            user_streamers,
            user_encoders,
        )?;
        next_offset = records
            .keys_record
            .seek_key
            .saturating_add(u64::from(records.keys_record.nbytes));
        directories.push(records);
    }

    let keys_key_len = directory_key_len;
    let tree_header_len = tree
        .as_ref()
        .map(|tree| u32::try_from(tree.header.len()).unwrap_or(u32::MAX))
        .unwrap_or(0);
    let object_headers_len = objects.iter().fold(0_u32, |total, (_, _, header)| {
        total.saturating_add(u32::try_from(header.len()).unwrap_or(u32::MAX))
    });
    let directory_headers_len = directories.iter().fold(0_u32, |total, directory| {
        total.saturating_add(u32::try_from(directory.directory_header.len()).unwrap_or(u32::MAX))
    });
    let keys_payload_len = EMPTY_KEYS_PAYLOAD_LEN
        .saturating_add(tree_header_len)
        .saturating_add(object_headers_len);
    let keys_payload_len = keys_payload_len.saturating_add(directory_headers_len);
    let keys_nbytes = u32::from(keys_key_len).saturating_add(keys_payload_len);
    let seek_keys = next_offset;

    let directory_payload = directory_payload(
        keys_nbytes,
        u32::from(directory_key_len),
        u32::try_from(directory_record.seek_key).unwrap_or(u32::MAX),
        u32::try_from(seek_parent).unwrap_or(u32::MAX),
        u32::try_from(seek_keys).unwrap_or(u32::MAX),
        make_uuid(Path::new(&directory.name)),
        datime,
    );

    let mut keys_payload = Vec::with_capacity(usize::try_from(keys_payload_len).unwrap_or(0));
    keys_payload.extend_from_slice(
        &u32::try_from(usize::from(tree.is_some()) + objects.len() + directories.len())
            .unwrap_or(u32::MAX)
            .to_be_bytes(),
    );
    if let Some(tree) = &tree {
        keys_payload.extend_from_slice(&tree.header);
    }
    for (_, _, header) in &objects {
        keys_payload.extend_from_slice(header);
    }
    for directory in &directories {
        keys_payload.extend_from_slice(&directory.directory_header);
    }

    let keys_record = OwnedKeyRecord {
        nbytes: keys_nbytes,
        version: SMALL_KEY_VERSION,
        objlen: keys_payload_len,
        key_len: keys_key_len,
        seek_key: seek_keys,
        seek_pdir: directory_record.seek_key,
        class_name: "TDirectory".to_owned(),
        name: directory.name.as_bytes().to_vec(),
        title: directory.title.as_bytes().to_vec(),
        extra_header: Vec::new(),
        datime,
    };

    Ok(BuiltDirectoryRecords {
        directory_record,
        directory_payload,
        directory_header,
        tree,
        objects,
        directories,
        keys_record,
        keys_payload,
    })
}

fn write_objects_root_file(
    path: &Path,
    pending: &[PendingObject],
    user_streamers: &StreamerRegistry,
    user_encoders: &[Rc<dyn RootObjectEncoder>],
) -> Result<()> {
    if pending.is_empty() {
        return write_empty_root_file(path);
    }

    for object in pending {
        if object.key_name.is_empty() {
            return Err(Error::Unsupported {
                kind: UnsupportedKind::Feature {
                    name: "writing top-level objects without a key name",
                },
                context: Box::new(file_context(path)),
            });
        }
    }

    let name = path.to_string_lossy();
    let name_bytes = name.as_bytes();
    let name_len = u16::try_from(name_bytes.len()).unwrap_or(u16::MAX);
    let datime = packed_root_datetime_now();

    let file_key_len = SMALL_KEY_FIXED_BYTES
        .checked_add(tstring_size(FILE_CLASS_NAME))
        .and_then(|size| size.checked_add(tstring_size_bytes(name_bytes.len())))
        .and_then(|size| size.checked_add(tstring_size("")))
        .unwrap_or(u16::MAX);
    let file_objlen = 62_u32.saturating_add(u32::from(name_len));
    let file_nbytes = u32::from(file_key_len).saturating_add(file_objlen);
    let nbytes_name = 36_u32.saturating_add(u32::from(name_len).saturating_mul(2));

    let objects = build_object_records(
        pending,
        u64::from(DEFAULT_FILE_BEGIN).saturating_add(u64::from(file_nbytes)),
        u64::from(DEFAULT_FILE_BEGIN),
        datime,
        user_streamers,
        user_encoders,
    )?;

    let dynamic_objects: Vec<_> = pending
        .iter()
        .filter_map(|item| match &item.object {
            PendingWritableObject::Dynamic(object) => Some(object.clone()),
            PendingWritableObject::Collection(_) => None,
        })
        .collect();
    let tree_streamer_info_payload =
        dynamic_writer_streamer_info_payload(dynamic_objects.as_slice(), user_streamers)?;
    let streamer_info_key_len = key_header_len(
        SMALL_KEY_VERSION,
        STREAMER_LIST_CLASS_NAME,
        STREAMER_LIST_NAME.as_bytes(),
        STREAMER_LIST_TITLE.as_bytes(),
        b"",
    );
    let streamer_info_nbytes = key_record_nbytes(
        SMALL_KEY_VERSION,
        STREAMER_LIST_CLASS_NAME,
        STREAMER_LIST_NAME.as_bytes(),
        STREAMER_LIST_TITLE.as_bytes(),
        b"",
        &tree_streamer_info_payload,
    );
    let seek_info = objects
        .last()
        .map(|(record, _, _)| record.seek_key.saturating_add(u64::from(record.nbytes)))
        .unwrap_or(u64::from(DEFAULT_FILE_BEGIN).saturating_add(u64::from(file_nbytes)));

    let keys_key_len = file_key_len;
    let object_headers_len = objects.iter().fold(0_u32, |total, (_, _, header)| {
        total.saturating_add(u32::try_from(header.len()).unwrap_or(u32::MAX))
    });
    let keys_payload_len = EMPTY_KEYS_PAYLOAD_LEN.saturating_add(object_headers_len);
    let keys_nbytes = u32::from(keys_key_len).saturating_add(keys_payload_len);
    let seek_keys = seek_info.saturating_add(u64::from(streamer_info_nbytes));

    let free_key_len = file_key_len;
    let nbytes_free = u32::from(free_key_len).saturating_add(EMPTY_FREE_PAYLOAD_LEN);
    let seek_free = seek_keys.saturating_add(u64::from(keys_nbytes));
    let end = seek_free.saturating_add(u64::from(nbytes_free));

    let uuid = make_uuid(path);
    let header = FileHeader::for_empty_file(
        end,
        seek_free,
        nbytes_free,
        1,
        nbytes_name,
        seek_info,
        streamer_info_nbytes,
        uuid,
    );

    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(path)
        .map_err(|source| Error::io(source, file_context(path)))?;

    header
        .write_to(&mut file)
        .map_err(|source| Error::io(source, file_context(path)))?;

    let header_size = 63usize;
    let begin = usize::try_from(DEFAULT_FILE_BEGIN).unwrap_or(0);
    if begin > header_size {
        write_zeros(&mut file, begin - header_size, path)?;
    }

    let file_payload = file_payload(
        name_bytes,
        keys_nbytes,
        nbytes_name,
        u32::try_from(seek_keys).unwrap_or(u32::MAX),
        uuid,
        file_objlen,
        datime,
    );
    write_key_record(
        &mut file,
        KeyRecord {
            nbytes: file_nbytes,
            version: SMALL_KEY_VERSION,
            objlen: file_objlen,
            key_len: file_key_len,
            seek_key: u64::from(DEFAULT_FILE_BEGIN),
            seek_pdir: 0,
            class_name: FILE_CLASS_NAME,
            name: name_bytes,
            title: b"",
            extra_header: b"",
            payload: &file_payload,
            datime,
        },
        path,
    )?;

    for (record, payload, _) in &objects {
        write_key_record(
            &mut file,
            KeyRecord {
                nbytes: record.nbytes,
                version: record.version,
                objlen: record.objlen,
                key_len: record.key_len,
                seek_key: record.seek_key,
                seek_pdir: record.seek_pdir,
                class_name: record.class_name.as_str(),
                name: record.name.as_slice(),
                title: record.title.as_slice(),
                extra_header: record.extra_header.as_slice(),
                payload,
                datime: record.datime,
            },
            path,
        )?;
    }

    write_key_record(
        &mut file,
        KeyRecord {
            nbytes: streamer_info_nbytes,
            version: SMALL_KEY_VERSION,
            objlen: u32::try_from(tree_streamer_info_payload.len()).unwrap_or(u32::MAX),
            key_len: streamer_info_key_len,
            seek_key: seek_info,
            seek_pdir: u64::from(DEFAULT_FILE_BEGIN),
            class_name: STREAMER_LIST_CLASS_NAME,
            name: STREAMER_LIST_NAME.as_bytes(),
            title: STREAMER_LIST_TITLE.as_bytes(),
            extra_header: b"",
            payload: &tree_streamer_info_payload,
            datime,
        },
        path,
    )?;

    let mut keys_payload = Vec::with_capacity(usize::try_from(keys_payload_len).unwrap_or(0));
    keys_payload.extend_from_slice(
        &u32::try_from(objects.len())
            .unwrap_or(u32::MAX)
            .to_be_bytes(),
    );
    for (_, _, header) in &objects {
        keys_payload.extend_from_slice(header);
    }
    write_key_record(
        &mut file,
        KeyRecord {
            nbytes: keys_nbytes,
            version: SMALL_KEY_VERSION,
            objlen: keys_payload_len,
            key_len: keys_key_len,
            seek_key: seek_keys,
            seek_pdir: u64::from(DEFAULT_FILE_BEGIN),
            class_name: FILE_CLASS_NAME,
            name: name_bytes,
            title: b"",
            extra_header: b"",
            payload: &keys_payload,
            datime,
        },
        path,
    )?;

    let free_payload = free_payload(end);
    write_key_record(
        &mut file,
        KeyRecord {
            nbytes: nbytes_free,
            version: SMALL_KEY_VERSION,
            objlen: EMPTY_FREE_PAYLOAD_LEN,
            key_len: free_key_len,
            seek_key: seek_free,
            seek_pdir: u64::from(DEFAULT_FILE_BEGIN),
            class_name: FILE_CLASS_NAME,
            name: name_bytes,
            title: b"",
            extra_header: b"",
            payload: &free_payload,
            datime,
        },
        path,
    )?;

    file.flush()
        .map_err(|source| Error::io(source, file_context(path)))?;

    Ok(())
}

fn write_tree_and_objects_root_file(
    path: &Path,
    tree: &PendingTree,
    objects_pending: &[PendingObject],
    user_streamers: &StreamerRegistry,
    user_encoders: &[Rc<dyn RootObjectEncoder>],
) -> Result<()> {
    if tree.branches.is_empty() {
        return Err(Error::Unsupported {
            kind: UnsupportedKind::Feature {
                name: "writing trees without declared branches",
            },
            context: Box::new(tree_context(path, &tree.name)),
        });
    }

    let name = path.to_string_lossy();
    let name_bytes = name.as_bytes();
    let name_len = u16::try_from(name_bytes.len()).unwrap_or(u16::MAX);
    let datime = packed_root_datetime_now();

    let file_key_len = SMALL_KEY_FIXED_BYTES
        .checked_add(tstring_size(FILE_CLASS_NAME))
        .and_then(|size| size.checked_add(tstring_size_bytes(name_bytes.len())))
        .and_then(|size| size.checked_add(tstring_size("")))
        .unwrap_or(u16::MAX);
    let file_objlen = 62_u32.saturating_add(u32::from(name_len));
    let file_nbytes = u32::from(file_key_len).saturating_add(file_objlen);
    let nbytes_name = 36_u32.saturating_add(u32::from(name_len).saturating_mul(2));

    let mut next_offset = u64::from(DEFAULT_FILE_BEGIN).saturating_add(u64::from(file_nbytes));
    let mut branch_baskets = Vec::with_capacity(tree.branches.len());
    let basket_context = BranchBasketContext {
        path,
        tree_name: &tree.name,
        user_streamers,
        user_encoders,
    };
    for branch in &tree.branches {
        let basket = if tree.entry_count == 0 {
            BranchBasket::empty()
        } else {
            BranchBasket::new(
                branch,
                &basket_context,
                tree.entry_count,
                next_offset,
                u64::from(DEFAULT_FILE_BEGIN),
            )?
        };
        next_offset = next_offset.saturating_add(u64::from(basket.nbytes));
        branch_baskets.push(basket);
    }

    let tree_key_len = key_header_len(
        SMALL_KEY_VERSION,
        "TTree",
        tree.name.as_bytes(),
        tree.title.as_bytes(),
        b"",
    );
    let tree_payload = serialize_tree_payload(tree, &branch_baskets, tree_key_len, user_streamers)?;
    let tree_record = KeyRecord {
        nbytes: key_record_nbytes(
            SMALL_KEY_VERSION,
            "TTree",
            tree.name.as_bytes(),
            tree.title.as_bytes(),
            b"",
            &tree_payload,
        ),
        version: SMALL_KEY_VERSION,
        objlen: u32::try_from(tree_payload.len()).unwrap_or(u32::MAX),
        key_len: tree_key_len,
        seek_key: next_offset,
        seek_pdir: u64::from(DEFAULT_FILE_BEGIN),
        class_name: "TTree",
        name: tree.name.as_bytes(),
        title: tree.title.as_bytes(),
        extra_header: b"",
        payload: &tree_payload,
        datime,
    };
    let tree_header = serialize_key_header(&tree_record);
    next_offset = next_offset.saturating_add(u64::from(tree_record.nbytes));

    let objects = build_object_records(
        objects_pending,
        next_offset,
        u64::from(DEFAULT_FILE_BEGIN),
        datime,
        user_streamers,
        user_encoders,
    )?;
    let seek_info = objects
        .last()
        .map(|(record, _, _)| record.seek_key.saturating_add(u64::from(record.nbytes)))
        .unwrap_or(next_offset);

    let mut dynamic_objects: Vec<_> = objects_pending
        .iter()
        .filter_map(|item| match &item.object {
            PendingWritableObject::Dynamic(object) => Some(object.clone()),
            PendingWritableObject::Collection(_) => None,
        })
        .collect();
    collect_tree_dynamic_objects(&mut dynamic_objects, tree);
    let streamer_payload =
        tree_and_dynamic_writer_streamer_info_payload(dynamic_objects.as_slice(), user_streamers)?;
    let streamer_info_key_len = key_header_len(
        SMALL_KEY_VERSION,
        STREAMER_LIST_CLASS_NAME,
        STREAMER_LIST_NAME.as_bytes(),
        STREAMER_LIST_TITLE.as_bytes(),
        b"",
    );
    let streamer_info_nbytes = key_record_nbytes(
        SMALL_KEY_VERSION,
        STREAMER_LIST_CLASS_NAME,
        STREAMER_LIST_NAME.as_bytes(),
        STREAMER_LIST_TITLE.as_bytes(),
        b"",
        &streamer_payload,
    );

    let keys_key_len = file_key_len;
    let object_headers_len = objects.iter().fold(0_u32, |total, (_, _, header)| {
        total.saturating_add(u32::try_from(header.len()).unwrap_or(u32::MAX))
    });
    let keys_payload_len = EMPTY_KEYS_PAYLOAD_LEN
        .saturating_add(u32::try_from(tree_header.len()).unwrap_or(u32::MAX))
        .saturating_add(object_headers_len);
    let keys_nbytes = u32::from(keys_key_len).saturating_add(keys_payload_len);
    let seek_keys = seek_info.saturating_add(u64::from(streamer_info_nbytes));

    let free_key_len = file_key_len;
    let nbytes_free = u32::from(free_key_len).saturating_add(EMPTY_FREE_PAYLOAD_LEN);
    let seek_free = seek_keys.saturating_add(u64::from(keys_nbytes));
    let end = seek_free.saturating_add(u64::from(nbytes_free));

    let uuid = make_uuid(path);
    let header = FileHeader::for_empty_file(
        end,
        seek_free,
        nbytes_free,
        1,
        nbytes_name,
        seek_info,
        streamer_info_nbytes,
        uuid,
    );

    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(path)
        .map_err(|source| Error::io(source, file_context(path)))?;

    header
        .write_to(&mut file)
        .map_err(|source| Error::io(source, file_context(path)))?;

    let header_size = 63usize;
    let begin = usize::try_from(DEFAULT_FILE_BEGIN).unwrap_or(0);
    if begin > header_size {
        write_zeros(&mut file, begin - header_size, path)?;
    }

    let file_payload = file_payload(
        name_bytes,
        keys_nbytes,
        nbytes_name,
        u32::try_from(seek_keys).unwrap_or(u32::MAX),
        uuid,
        file_objlen,
        datime,
    );
    write_key_record(
        &mut file,
        KeyRecord {
            nbytes: file_nbytes,
            version: SMALL_KEY_VERSION,
            objlen: file_objlen,
            key_len: file_key_len,
            seek_key: u64::from(DEFAULT_FILE_BEGIN),
            seek_pdir: 0,
            class_name: FILE_CLASS_NAME,
            name: name_bytes,
            title: b"",
            extra_header: b"",
            payload: &file_payload,
            datime,
        },
        path,
    )?;

    for basket in &branch_baskets {
        if tree.entry_count == 0 {
            continue;
        }
        write_key_record(
            &mut file,
            KeyRecord {
                nbytes: basket.nbytes,
                version: LARGE_KEY_VERSION,
                objlen: u32::try_from(basket.payload.len()).unwrap_or(u32::MAX),
                key_len: basket.key_len,
                seek_key: basket.seek_key,
                seek_pdir: basket.seek_pdir,
                class_name: "TBasket",
                name: basket.name.as_bytes(),
                title: tree.name.as_bytes(),
                extra_header: &basket.header,
                payload: &basket.payload,
                datime,
            },
            path,
        )?;
    }

    write_key_record(&mut file, tree_record, path)?;

    for (record, payload, _) in &objects {
        write_key_record(
            &mut file,
            KeyRecord {
                nbytes: record.nbytes,
                version: record.version,
                objlen: record.objlen,
                key_len: record.key_len,
                seek_key: record.seek_key,
                seek_pdir: record.seek_pdir,
                class_name: record.class_name.as_str(),
                name: record.name.as_slice(),
                title: record.title.as_slice(),
                extra_header: record.extra_header.as_slice(),
                payload,
                datime: record.datime,
            },
            path,
        )?;
    }

    write_key_record(
        &mut file,
        KeyRecord {
            nbytes: streamer_info_nbytes,
            version: SMALL_KEY_VERSION,
            objlen: u32::try_from(streamer_payload.len()).unwrap_or(u32::MAX),
            key_len: streamer_info_key_len,
            seek_key: seek_info,
            seek_pdir: u64::from(DEFAULT_FILE_BEGIN),
            class_name: STREAMER_LIST_CLASS_NAME,
            name: STREAMER_LIST_NAME.as_bytes(),
            title: STREAMER_LIST_TITLE.as_bytes(),
            extra_header: b"",
            payload: &streamer_payload,
            datime,
        },
        path,
    )?;

    let mut keys_payload = Vec::with_capacity(usize::try_from(keys_payload_len).unwrap_or(0));
    keys_payload.extend_from_slice(
        &u32::try_from(1 + objects.len())
            .unwrap_or(u32::MAX)
            .to_be_bytes(),
    );
    keys_payload.extend_from_slice(&tree_header);
    for (_, _, header) in &objects {
        keys_payload.extend_from_slice(header);
    }
    write_key_record(
        &mut file,
        KeyRecord {
            nbytes: keys_nbytes,
            version: SMALL_KEY_VERSION,
            objlen: keys_payload_len,
            key_len: keys_key_len,
            seek_key: seek_keys,
            seek_pdir: u64::from(DEFAULT_FILE_BEGIN),
            class_name: FILE_CLASS_NAME,
            name: name_bytes,
            title: b"",
            extra_header: b"",
            payload: &keys_payload,
            datime,
        },
        path,
    )?;

    let free_payload = free_payload(end);
    write_key_record(
        &mut file,
        KeyRecord {
            nbytes: nbytes_free,
            version: SMALL_KEY_VERSION,
            objlen: EMPTY_FREE_PAYLOAD_LEN,
            key_len: free_key_len,
            seek_key: seek_free,
            seek_pdir: u64::from(DEFAULT_FILE_BEGIN),
            class_name: FILE_CLASS_NAME,
            name: name_bytes,
            title: b"",
            extra_header: b"",
            payload: &free_payload,
            datime,
        },
        path,
    )?;

    file.flush()
        .map_err(|source| Error::io(source, file_context(path)))?;

    Ok(())
}

fn write_root_file_with_directories(
    path: &Path,
    content: &PendingContent,
    user_streamers: &StreamerRegistry,
    user_encoders: &[Rc<dyn RootObjectEncoder>],
) -> Result<()> {
    if let Some(tree) = content.tree.as_ref()
        && tree.branches.is_empty()
    {
        return Err(Error::Unsupported {
            kind: UnsupportedKind::Feature {
                name: "writing trees without declared branches",
            },
            context: Box::new(tree_context(path, &tree.name)),
        });
    }

    for object in &content.objects {
        if object.key_name.is_empty() {
            return Err(Error::Unsupported {
                kind: UnsupportedKind::Feature {
                    name: "writing top-level objects without a key name",
                },
                context: Box::new(file_context(path)),
            });
        }
    }

    for directory in &content.directories {
        validate_directory_content(path, directory)?;
    }

    let name = path.to_string_lossy();
    let name_bytes = name.as_bytes();
    let name_len = u16::try_from(name_bytes.len()).unwrap_or(u16::MAX);
    let datime = packed_root_datetime_now();

    let file_key_len = SMALL_KEY_FIXED_BYTES
        .checked_add(tstring_size(FILE_CLASS_NAME))
        .and_then(|size| size.checked_add(tstring_size_bytes(name_bytes.len())))
        .and_then(|size| size.checked_add(tstring_size("")))
        .unwrap_or(u16::MAX);
    let file_objlen = 62_u32.saturating_add(u32::from(name_len));
    let file_nbytes = u32::from(file_key_len).saturating_add(file_objlen);
    let nbytes_name = 36_u32.saturating_add(u32::from(name_len).saturating_mul(2));

    let root_tree = if let Some(tree) = content.tree.as_ref() {
        build_tree_records(
            tree,
            path,
            u64::from(DEFAULT_FILE_BEGIN).saturating_add(u64::from(file_nbytes)),
            u64::from(DEFAULT_FILE_BEGIN),
            datime,
            user_streamers,
            user_encoders,
        )?
    } else {
        None
    };
    let root_objects_start = root_tree
        .as_ref()
        .map(|tree| {
            tree.record
                .seek_key
                .saturating_add(u64::from(tree.record.nbytes))
        })
        .unwrap_or_else(|| u64::from(DEFAULT_FILE_BEGIN).saturating_add(u64::from(file_nbytes)));
    let root_objects = build_object_records(
        &content.objects,
        root_objects_start,
        u64::from(DEFAULT_FILE_BEGIN),
        datime,
        user_streamers,
        user_encoders,
    )?;

    let mut next_offset = root_objects
        .last()
        .map(|(record, _, _)| record.seek_key.saturating_add(u64::from(record.nbytes)))
        .or_else(|| {
            root_tree.as_ref().map(|tree| {
                tree.record
                    .seek_key
                    .saturating_add(u64::from(tree.record.nbytes))
            })
        })
        .unwrap_or_else(|| u64::from(DEFAULT_FILE_BEGIN).saturating_add(u64::from(file_nbytes)));

    let mut directories = Vec::with_capacity(content.directories.len());
    for directory in &content.directories {
        let records = build_directory_records(
            path,
            directory,
            next_offset,
            u64::from(DEFAULT_FILE_BEGIN),
            datime,
            user_streamers,
            user_encoders,
        )?;
        next_offset = records
            .keys_record
            .seek_key
            .saturating_add(u64::from(records.keys_record.nbytes));
        directories.push(records);
    }

    let mut dynamic_objects: Vec<DynamicObject> = content
        .objects
        .iter()
        .filter_map(|item| match &item.object {
            PendingWritableObject::Dynamic(object) => Some(object.clone()),
            PendingWritableObject::Collection(_) => None,
        })
        .collect();
    if let Some(tree) = &content.tree {
        collect_tree_dynamic_objects(&mut dynamic_objects, tree);
    }
    for directory in &content.directories {
        collect_directory_dynamic_objects(&mut dynamic_objects, directory);
    }
    let has_tree = content.tree.is_some() || content.directories.iter().any(directory_has_tree);
    let streamer_payload = if has_tree {
        tree_and_dynamic_writer_streamer_info_payload(dynamic_objects.as_slice(), user_streamers)?
    } else {
        dynamic_writer_streamer_info_payload(dynamic_objects.as_slice(), user_streamers)?
    };
    let streamer_info_key_len = key_header_len(
        SMALL_KEY_VERSION,
        STREAMER_LIST_CLASS_NAME,
        STREAMER_LIST_NAME.as_bytes(),
        STREAMER_LIST_TITLE.as_bytes(),
        b"",
    );
    let streamer_info_nbytes = key_record_nbytes(
        SMALL_KEY_VERSION,
        STREAMER_LIST_CLASS_NAME,
        STREAMER_LIST_NAME.as_bytes(),
        STREAMER_LIST_TITLE.as_bytes(),
        b"",
        &streamer_payload,
    );
    let seek_info = next_offset;

    let root_headers_len = root_tree
        .as_ref()
        .map(|tree| u32::try_from(tree.header.len()).unwrap_or(u32::MAX))
        .unwrap_or(0)
        .saturating_add(root_objects.iter().fold(0_u32, |total, (_, _, header)| {
            total.saturating_add(u32::try_from(header.len()).unwrap_or(u32::MAX))
        }))
        .saturating_add(directories.iter().fold(0_u32, |total, directory| {
            total
                .saturating_add(u32::try_from(directory.directory_header.len()).unwrap_or(u32::MAX))
        }));
    let keys_payload_len = EMPTY_KEYS_PAYLOAD_LEN.saturating_add(root_headers_len);
    let keys_nbytes = u32::from(file_key_len).saturating_add(keys_payload_len);
    let seek_keys = seek_info.saturating_add(u64::from(streamer_info_nbytes));

    let free_key_len = file_key_len;
    let nbytes_free = u32::from(free_key_len).saturating_add(EMPTY_FREE_PAYLOAD_LEN);
    let seek_free = seek_keys.saturating_add(u64::from(keys_nbytes));
    let end = seek_free.saturating_add(u64::from(nbytes_free));

    let uuid = make_uuid(path);
    let header = FileHeader::for_empty_file(
        end,
        seek_free,
        nbytes_free,
        1,
        nbytes_name,
        seek_info,
        streamer_info_nbytes,
        uuid,
    );

    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(path)
        .map_err(|source| Error::io(source, file_context(path)))?;

    header
        .write_to(&mut file)
        .map_err(|source| Error::io(source, file_context(path)))?;

    let header_size = 63usize;
    let begin = usize::try_from(DEFAULT_FILE_BEGIN).unwrap_or(0);
    if begin > header_size {
        write_zeros(&mut file, begin - header_size, path)?;
    }

    let file_payload = file_payload(
        name_bytes,
        keys_nbytes,
        nbytes_name,
        u32::try_from(seek_keys).unwrap_or(u32::MAX),
        uuid,
        file_objlen,
        datime,
    );
    write_key_record(
        &mut file,
        KeyRecord {
            nbytes: file_nbytes,
            version: SMALL_KEY_VERSION,
            objlen: file_objlen,
            key_len: file_key_len,
            seek_key: u64::from(DEFAULT_FILE_BEGIN),
            seek_pdir: 0,
            class_name: FILE_CLASS_NAME,
            name: name_bytes,
            title: b"",
            extra_header: b"",
            payload: &file_payload,
            datime,
        },
        path,
    )?;

    if let Some(tree) = &root_tree {
        for basket in &tree.baskets {
            if basket.nbytes == 0 {
                continue;
            }
            write_key_record(
                &mut file,
                KeyRecord {
                    nbytes: basket.nbytes,
                    version: LARGE_KEY_VERSION,
                    objlen: u32::try_from(basket.payload.len()).unwrap_or(u32::MAX),
                    key_len: basket.key_len,
                    seek_key: basket.seek_key,
                    seek_pdir: basket.seek_pdir,
                    class_name: "TBasket",
                    name: basket.name.as_bytes(),
                    title: tree.record.name.as_slice(),
                    extra_header: &basket.header,
                    payload: &basket.payload,
                    datime,
                },
                path,
            )?;
        }
        write_key_record(
            &mut file,
            KeyRecord {
                nbytes: tree.record.nbytes,
                version: tree.record.version,
                objlen: tree.record.objlen,
                key_len: tree.record.key_len,
                seek_key: tree.record.seek_key,
                seek_pdir: tree.record.seek_pdir,
                class_name: tree.record.class_name.as_str(),
                name: tree.record.name.as_slice(),
                title: tree.record.title.as_slice(),
                extra_header: tree.record.extra_header.as_slice(),
                payload: &tree.payload,
                datime: tree.record.datime,
            },
            path,
        )?;
    }

    for (record, payload, _) in &root_objects {
        write_key_record(
            &mut file,
            KeyRecord {
                nbytes: record.nbytes,
                version: record.version,
                objlen: record.objlen,
                key_len: record.key_len,
                seek_key: record.seek_key,
                seek_pdir: record.seek_pdir,
                class_name: record.class_name.as_str(),
                name: record.name.as_slice(),
                title: record.title.as_slice(),
                extra_header: record.extra_header.as_slice(),
                payload,
                datime: record.datime,
            },
            path,
        )?;
    }

    for directory in &directories {
        write_directory_records_recursive(&mut file, directory, path, datime)?;
    }

    write_key_record(
        &mut file,
        KeyRecord {
            nbytes: streamer_info_nbytes,
            version: SMALL_KEY_VERSION,
            objlen: u32::try_from(streamer_payload.len()).unwrap_or(u32::MAX),
            key_len: streamer_info_key_len,
            seek_key: seek_info,
            seek_pdir: u64::from(DEFAULT_FILE_BEGIN),
            class_name: STREAMER_LIST_CLASS_NAME,
            name: STREAMER_LIST_NAME.as_bytes(),
            title: STREAMER_LIST_TITLE.as_bytes(),
            extra_header: b"",
            payload: &streamer_payload,
            datime,
        },
        path,
    )?;

    let mut root_keys_payload = Vec::with_capacity(usize::try_from(keys_payload_len).unwrap_or(0));
    root_keys_payload.extend_from_slice(
        &u32::try_from(usize::from(root_tree.is_some()) + root_objects.len() + directories.len())
            .unwrap_or(u32::MAX)
            .to_be_bytes(),
    );
    if let Some(tree) = &root_tree {
        root_keys_payload.extend_from_slice(&tree.header);
    }
    for (_, _, header) in &root_objects {
        root_keys_payload.extend_from_slice(header);
    }
    for directory in &directories {
        root_keys_payload.extend_from_slice(&directory.directory_header);
    }
    write_key_record(
        &mut file,
        KeyRecord {
            nbytes: keys_nbytes,
            version: SMALL_KEY_VERSION,
            objlen: keys_payload_len,
            key_len: file_key_len,
            seek_key: seek_keys,
            seek_pdir: u64::from(DEFAULT_FILE_BEGIN),
            class_name: FILE_CLASS_NAME,
            name: name_bytes,
            title: b"",
            extra_header: b"",
            payload: &root_keys_payload,
            datime,
        },
        path,
    )?;

    let free_payload = free_payload(end);
    write_key_record(
        &mut file,
        KeyRecord {
            nbytes: nbytes_free,
            version: SMALL_KEY_VERSION,
            objlen: EMPTY_FREE_PAYLOAD_LEN,
            key_len: free_key_len,
            seek_key: seek_free,
            seek_pdir: u64::from(DEFAULT_FILE_BEGIN),
            class_name: FILE_CLASS_NAME,
            name: name_bytes,
            title: b"",
            extra_header: b"",
            payload: &free_payload,
            datime,
        },
        path,
    )?;

    file.flush()
        .map_err(|source| Error::io(source, file_context(path)))?;

    Ok(())
}

fn validate_directory_content(path: &Path, directory: &PendingDirectory) -> Result<()> {
    if let Some(tree) = directory.content.tree.as_ref()
        && tree.branches.is_empty()
    {
        return Err(Error::Unsupported {
            kind: UnsupportedKind::Feature {
                name: "writing trees without declared branches",
            },
            context: Box::new(tree_context(path, &tree.name)),
        });
    }

    for object in &directory.content.objects {
        if object.key_name.is_empty() {
            return Err(Error::Unsupported {
                kind: UnsupportedKind::Feature {
                    name: "writing directory objects without a key name",
                },
                context: Box::new(file_context(path)),
            });
        }
    }

    for child in &directory.content.directories {
        validate_directory_content(path, child)?;
    }

    Ok(())
}

fn collect_directory_dynamic_objects(
    buffer: &mut Vec<DynamicObject>,
    directory: &PendingDirectory,
) {
    if let Some(tree) = &directory.content.tree {
        collect_tree_dynamic_objects(buffer, tree);
    }
    buffer.extend(
        directory
            .content
            .objects
            .iter()
            .filter_map(|item| match &item.object {
                PendingWritableObject::Dynamic(object) => Some(object.clone()),
                PendingWritableObject::Collection(_) => None,
            }),
    );
    for child in &directory.content.directories {
        collect_directory_dynamic_objects(buffer, child);
    }
}

fn collect_tree_dynamic_objects(buffer: &mut Vec<DynamicObject>, tree: &PendingTree) {
    for branch in &tree.branches {
        if let PendingBranchStorage::Object(object_branch) = &branch.storage {
            buffer.push(object_branch.prototype.clone());
            buffer.extend(object_branch.entries.iter().cloned());
        } else if let PendingBranchStorage::JaggedPrimitive(_) = &branch.storage {
            continue;
        } else if let PendingBranchStorage::String(_) = &branch.storage {
            continue;
        } else if let PendingBranchStorage::Clones(clones_branch) = &branch.storage {
            buffer.push(clones_branch.prototype.clone());
            for entry in &clones_branch.entries {
                buffer.extend(entry.iter().cloned());
            }
        }
    }
}

fn directory_has_tree(directory: &PendingDirectory) -> bool {
    directory.content.tree.is_some() || directory.content.directories.iter().any(directory_has_tree)
}

fn write_directory_records_recursive(
    file: &mut impl Write,
    directory: &BuiltDirectoryRecords,
    path: &Path,
    datime: u32,
) -> Result<()> {
    write_key_record(
        file,
        KeyRecord {
            nbytes: directory.directory_record.nbytes,
            version: directory.directory_record.version,
            objlen: directory.directory_record.objlen,
            key_len: directory.directory_record.key_len,
            seek_key: directory.directory_record.seek_key,
            seek_pdir: directory.directory_record.seek_pdir,
            class_name: directory.directory_record.class_name.as_str(),
            name: directory.directory_record.name.as_slice(),
            title: directory.directory_record.title.as_slice(),
            extra_header: directory.directory_record.extra_header.as_slice(),
            payload: &directory.directory_payload,
            datime: directory.directory_record.datime,
        },
        path,
    )?;

    if let Some(tree) = &directory.tree {
        for basket in &tree.baskets {
            if basket.nbytes == 0 {
                continue;
            }
            write_key_record(
                file,
                KeyRecord {
                    nbytes: basket.nbytes,
                    version: LARGE_KEY_VERSION,
                    objlen: u32::try_from(basket.payload.len()).unwrap_or(u32::MAX),
                    key_len: basket.key_len,
                    seek_key: basket.seek_key,
                    seek_pdir: basket.seek_pdir,
                    class_name: "TBasket",
                    name: basket.name.as_bytes(),
                    title: tree.record.name.as_slice(),
                    extra_header: &basket.header,
                    payload: &basket.payload,
                    datime,
                },
                path,
            )?;
        }

        write_key_record(
            file,
            KeyRecord {
                nbytes: tree.record.nbytes,
                version: tree.record.version,
                objlen: tree.record.objlen,
                key_len: tree.record.key_len,
                seek_key: tree.record.seek_key,
                seek_pdir: tree.record.seek_pdir,
                class_name: tree.record.class_name.as_str(),
                name: tree.record.name.as_slice(),
                title: tree.record.title.as_slice(),
                extra_header: tree.record.extra_header.as_slice(),
                payload: &tree.payload,
                datime: tree.record.datime,
            },
            path,
        )?;
    }

    for (record, payload, _) in &directory.objects {
        write_key_record(
            file,
            KeyRecord {
                nbytes: record.nbytes,
                version: record.version,
                objlen: record.objlen,
                key_len: record.key_len,
                seek_key: record.seek_key,
                seek_pdir: record.seek_pdir,
                class_name: record.class_name.as_str(),
                name: record.name.as_slice(),
                title: record.title.as_slice(),
                extra_header: record.extra_header.as_slice(),
                payload,
                datime: record.datime,
            },
            path,
        )?;
    }

    for child in &directory.directories {
        write_directory_records_recursive(file, child, path, datime)?;
    }

    write_key_record(
        file,
        KeyRecord {
            nbytes: directory.keys_record.nbytes,
            version: directory.keys_record.version,
            objlen: directory.keys_record.objlen,
            key_len: directory.keys_record.key_len,
            seek_key: directory.keys_record.seek_key,
            seek_pdir: directory.keys_record.seek_pdir,
            class_name: directory.keys_record.class_name.as_str(),
            name: directory.keys_record.name.as_slice(),
            title: directory.keys_record.title.as_slice(),
            extra_header: directory.keys_record.extra_header.as_slice(),
            payload: &directory.keys_payload,
            datime: directory.keys_record.datime,
        },
        path,
    )
}

fn serialize_top_level_object(
    object: &PendingWritableObject,
    user_streamers: &StreamerRegistry,
    user_encoders: &[Rc<dyn RootObjectEncoder>],
) -> Result<Vec<u8>> {
    let context = ValueWriteContext {
        streamers: user_streamers,
        encoders: user_encoders,
    };
    object.encode_keyed_payload(&context)
}

fn serialize_collection_object_top_level(object: &CollectionObject) -> Result<Vec<u8>> {
    match object {
        CollectionObject::ObjString(string) => Ok(serialize_obj_string_object(string)),
        CollectionObject::ObjArray(array) => serialize_obj_array_object(array),
        CollectionObject::List(list) => serialize_list_object(list),
        CollectionObject::Map(map) => serialize_map_object(map),
    }
}

fn serialize_collection_object_any(object: &CollectionObject) -> Result<Vec<u8>> {
    Ok(crate::rootio::write::wrap_object_any_new_class(
        object.class_name(),
        serialize_collection_object_top_level(object)?.as_slice(),
    ))
}

fn serialize_obj_string_object(object: &crate::root_object::ObjStringObject) -> Vec<u8> {
    let mut body = Vec::new();
    write_i16(&mut body, 1);
    write_u32(&mut body, 0);
    write_u32(&mut body, 0);
    append_tstring(&mut body, object.value().as_bytes());
    frame_bytes(1, &body)
}

fn serialize_obj_array_object(object: &crate::root_object::ObjArrayObject) -> Result<Vec<u8>> {
    let objects = object
        .items()
        .iter()
        .map(|item| match item {
            Some(item) => serialize_collection_object_any(item),
            None => {
                let mut bytes = Vec::new();
                write_u32(&mut bytes, 0);
                Ok(bytes)
            }
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(encode_framed_object(
        &crate::rootio::classes::common::TObjArrayV3 {
            bits: 0,
            name: object.name().to_owned(),
            lower_bound: 0,
            objects,
        },
    ))
}

fn serialize_list_object(object: &crate::root_object::ListObject) -> Result<Vec<u8>> {
    let mut body = Vec::new();
    write_i16(&mut body, 5);
    write_u32(&mut body, 0);
    write_u32(&mut body, 0);
    append_tstring(&mut body, object.name().as_bytes());
    write_i32(&mut body, i32::try_from(object.len()).unwrap_or(i32::MAX));
    for item in object.items() {
        body.extend_from_slice(&serialize_collection_object_any(item)?);
        body.push(0);
    }
    Ok(frame_bytes(5, &body))
}

fn serialize_map_object(object: &crate::root_object::MapObject) -> Result<Vec<u8>> {
    let mut body = Vec::new();
    write_i16(&mut body, 3);
    write_u32(&mut body, 0);
    write_u32(&mut body, 0);
    append_tstring(&mut body, object.name().as_bytes());
    write_i32(&mut body, i32::try_from(object.len()).unwrap_or(i32::MAX));
    for (key, value) in object.iter() {
        body.extend_from_slice(&serialize_collection_object_any(key)?);
        body.extend_from_slice(&serialize_collection_object_any(value)?);
    }
    Ok(frame_bytes(3, &body))
}

impl RootValueCodec for DynamicObject {
    fn encode_value_payload(&self, context: &ValueWriteContext<'_>) -> Result<Vec<u8>> {
        serialize_dynamic_value_payload(self, context.streamers, context.encoders)
    }
}

impl BranchValueCodec for DynamicObject {
    fn encode_branch_payload(&self, context: &BranchValueWriteContext<'_>) -> Result<Vec<u8>> {
        serialize_dynamic_branch_value_payload(self, context)
    }

    fn matches_branch_shape(&self, prototype: &Self) -> bool {
        dynamic_object_matches_shape(self, prototype)
    }
}

impl RootValueCodec for CollectionObject {
    fn encode_value_payload(&self, _context: &ValueWriteContext<'_>) -> Result<Vec<u8>> {
        serialize_collection_object_top_level(self)
    }
}

fn serialize_dynamic_object(
    object: &DynamicObject,
    user_streamers: &StreamerRegistry,
) -> Result<Vec<u8>> {
    let mut body = Vec::new();
    serialize_dynamic_object_fields(object, &mut body, user_streamers)?;
    let version = user_streamers
        .get_latest(object.class_name())
        .map(|schema| schema.version())
        .unwrap_or(1);
    Ok(frame_bytes(
        i16::try_from(version).unwrap_or(i16::MAX),
        &body,
    ))
}

fn serialize_dynamic_value_payload(
    object: &DynamicObject,
    user_streamers: &StreamerRegistry,
    user_encoders: &[Rc<dyn RootObjectEncoder>],
) -> Result<Vec<u8>> {
    let encoders: Vec<_> = user_encoders
        .iter()
        .filter(|encoder| encoder.class_name() == object.class_name())
        .collect();
    if encoders.is_empty() {
        return serialize_dynamic_object(object, user_streamers);
    }

    let version = user_streamers
        .get_latest(object.class_name())
        .map(|schema| schema.version())
        .ok_or_else(|| Error::Unsupported {
            kind: UnsupportedKind::CustomEncoderMissingStreamer {
                class_name: object.class_name().to_owned(),
            },
            context: Box::new(
                ErrorContext::default()
                    .with_class_name(object.class_name().to_owned())
                    .with_object_path(object.name().to_owned()),
            ),
        })?;
    let version = i16::try_from(version).unwrap_or(i16::MAX);
    let matching: Vec<_> = encoders
        .into_iter()
        .filter(|encoder| encoder.class_version() == version)
        .collect();
    let encoder = if matching.len() > 1 {
        return Err(Error::Unsupported {
            kind: UnsupportedKind::DuplicateCustomEncoder {
                class_name: object.class_name().to_owned(),
                version,
            },
            context: Box::new(
                ErrorContext::default()
                    .with_class_name(object.class_name().to_owned())
                    .with_class_version(version)
                    .with_object_path(object.name().to_owned()),
            ),
        });
    } else if let Some(encoder) = matching.into_iter().next() {
        encoder
    } else {
        let mut available_versions: Vec<_> = user_encoders
            .iter()
            .filter(|encoder| encoder.class_name() == object.class_name())
            .map(|encoder| encoder.class_version())
            .collect();
        available_versions.sort_unstable();
        available_versions.dedup();
        return Err(Error::Unsupported {
            kind: UnsupportedKind::CustomEncoderVersionMissing {
                class_name: object.class_name().to_owned(),
                version,
                available_versions,
            },
            context: Box::new(
                ErrorContext::default()
                    .with_class_name(object.class_name().to_owned())
                    .with_class_version(version)
                    .with_object_path(object.name().to_owned()),
            ),
        });
    };
    encoder.encode_object(object)
}

fn serialize_dynamic_object_branch_entries(
    objects: &[DynamicObject],
    key_len: u16,
    user_streamers: &StreamerRegistry,
    user_encoders: &[Rc<dyn RootObjectEncoder>],
    path: &Path,
    tree_name: &str,
    branch_name: &str,
) -> Result<(Vec<u8>, usize)> {
    let mut payload = Vec::new();
    let mut offsets = Vec::with_capacity(objects.len().saturating_add(1));
    let key_len = u32::from(key_len);

    for object in objects {
        offsets.push(key_len.saturating_add(u32::try_from(payload.len()).unwrap_or(u32::MAX)));
        payload.extend_from_slice(&serialize_dynamic_branch_object_body(
            object,
            user_streamers,
            user_encoders,
            path,
            tree_name,
            branch_name,
        )?);
    }
    let data_len = payload.len();
    offsets.push(0);

    write_u32(
        &mut payload,
        u32::try_from(offsets.len()).unwrap_or(u32::MAX),
    );
    for offset in offsets {
        write_u32(&mut payload, offset);
    }

    Ok((payload, data_len))
}

fn serialize_string_branch_entries(entries: &[Vec<u8>], key_len: u16) -> (Vec<u8>, usize) {
    let mut payload = Vec::new();
    let mut offsets = Vec::with_capacity(entries.len().saturating_add(1));
    let key_len = u32::from(key_len);

    for entry in entries {
        offsets.push(key_len.saturating_add(u32::try_from(payload.len()).unwrap_or(u32::MAX)));
        append_tstring(&mut payload, entry);
    }
    let data_len = payload.len();
    offsets.push(key_len.saturating_add(u32::try_from(data_len).unwrap_or(u32::MAX)));

    write_u32(
        &mut payload,
        u32::try_from(offsets.len()).unwrap_or(u32::MAX),
    );
    for offset in offsets {
        write_u32(&mut payload, offset);
    }

    (payload, data_len)
}

fn serialize_jagged_primitive_branch_entries(
    entries: &[Vec<u8>],
    key_len: u16,
) -> (Vec<u8>, usize) {
    let mut payload = Vec::new();
    let mut offsets = Vec::with_capacity(entries.len().saturating_add(1));
    let key_len = u32::from(key_len);

    for entry in entries {
        offsets.push(key_len.saturating_add(u32::try_from(payload.len()).unwrap_or(u32::MAX)));
        payload.extend_from_slice(entry);
    }
    let data_len = payload.len();
    offsets.push(0);

    write_u32(
        &mut payload,
        u32::try_from(offsets.len()).unwrap_or(u32::MAX),
    );
    for offset in offsets {
        write_u32(&mut payload, offset);
    }

    (payload, data_len)
}

fn serialize_dynamic_clones_branch_entries(
    prototype: &DynamicObject,
    entries: &[Vec<DynamicObject>],
    key_len: u16,
    context: &ClonesBranchWriteContext<'_>,
) -> Result<(Vec<u8>, usize)> {
    let mut payload = Vec::new();
    let mut offsets = Vec::with_capacity(entries.len().saturating_add(1));
    let key_len = u32::from(key_len);

    for entry in entries {
        offsets.push(key_len.saturating_add(u32::try_from(payload.len()).unwrap_or(u32::MAX)));
        payload.extend_from_slice(&serialize_dynamic_clones_array(
            prototype,
            entry.as_slice(),
            context,
        )?);
    }
    let data_len = payload.len();
    offsets.push(key_len.saturating_add(u32::try_from(data_len).unwrap_or(u32::MAX)));

    write_u32(
        &mut payload,
        u32::try_from(offsets.len()).unwrap_or(u32::MAX),
    );
    for offset in offsets {
        write_u32(&mut payload, offset);
    }

    Ok((payload, data_len))
}

fn serialize_dynamic_branch_object_body(
    object: &DynamicObject,
    user_streamers: &StreamerRegistry,
    user_encoders: &[Rc<dyn RootObjectEncoder>],
    path: &Path,
    tree_name: &str,
    branch_name: &str,
) -> Result<Vec<u8>> {
    let context = BranchValueWriteContext {
        path,
        tree_name,
        branch_name,
        streamers: user_streamers,
        encoders: user_encoders,
    };
    object.encode_branch_payload(&context)
}

fn serialize_dynamic_branch_value_payload(
    object: &DynamicObject,
    context: &BranchValueWriteContext<'_>,
) -> Result<Vec<u8>> {
    if let Some(payload) = maybe_encode_custom_branch_object(
        object,
        context.streamers,
        context.encoders,
        context.path,
        context.tree_name,
        context.branch_name,
    )? {
        return Ok(payload);
    }

    if let Some(schema) = context.streamers.get_latest(object.class_name()) {
        let mut body = Vec::new();
        serialize_dynamic_object_schema_body(object, schema, &mut body, context.streamers)?;
        Ok(body)
    } else {
        let mut body = Vec::new();
        serialize_dynamic_object_fields(object, &mut body, context.streamers)?;
        Ok(body)
    }
}

fn serialize_dynamic_object_fields(
    object: &DynamicObject,
    buffer: &mut Vec<u8>,
    user_streamers: &StreamerRegistry,
) -> Result<()> {
    for field in object.fields() {
        match field.value() {
            DynamicValue::Vector(_) => {
                serialize_dynamic_stl_value(field.value(), buffer, user_streamers)?
            }
            _ => serialize_dynamic_value(field.value(), buffer, user_streamers)?,
        }
    }
    Ok(())
}

fn maybe_encode_custom_branch_object(
    object: &DynamicObject,
    user_streamers: &StreamerRegistry,
    user_encoders: &[Rc<dyn RootObjectEncoder>],
    path: &Path,
    tree_name: &str,
    branch_name: &str,
) -> Result<Option<Vec<u8>>> {
    let encoders: Vec<_> = user_encoders
        .iter()
        .filter(|encoder| encoder.class_name() == object.class_name())
        .collect();
    if encoders.is_empty() {
        return Ok(None);
    }

    let version = user_streamers
        .get_latest(object.class_name())
        .map(|schema| schema.version())
        .ok_or_else(|| Error::Unsupported {
            kind: UnsupportedKind::CustomEncoderMissingStreamer {
                class_name: object.class_name().to_owned(),
            },
            context: Box::new(
                branch_context(path, tree_name, branch_name)
                    .with_class_name(object.class_name().to_owned()),
            ),
        })?;
    let version = i16::try_from(version).unwrap_or(i16::MAX);
    let matching: Vec<_> = encoders
        .into_iter()
        .filter(|encoder| encoder.class_version() == version)
        .collect();
    let encoder = if matching.len() > 1 {
        return Err(Error::Unsupported {
            kind: UnsupportedKind::DuplicateCustomEncoder {
                class_name: object.class_name().to_owned(),
                version,
            },
            context: Box::new(
                branch_context(path, tree_name, branch_name)
                    .with_class_name(object.class_name().to_owned())
                    .with_class_version(version),
            ),
        });
    } else if let Some(encoder) = matching.into_iter().next() {
        encoder
    } else {
        let mut available_versions: Vec<_> = user_encoders
            .iter()
            .filter(|encoder| encoder.class_name() == object.class_name())
            .map(|encoder| encoder.class_version())
            .collect();
        available_versions.sort_unstable();
        available_versions.dedup();
        return Err(Error::Unsupported {
            kind: UnsupportedKind::CustomEncoderVersionMissing {
                class_name: object.class_name().to_owned(),
                version,
                available_versions,
            },
            context: Box::new(
                branch_context(path, tree_name, branch_name)
                    .with_class_name(object.class_name().to_owned())
                    .with_class_version(version),
            ),
        });
    };

    encoder.encode_object(object).map(Some)
}

fn serialize_dynamic_clones_array(
    prototype: &DynamicObject,
    items: &[DynamicObject],
    context: &ClonesBranchWriteContext<'_>,
) -> Result<Vec<u8>> {
    for item in items {
        validate_object_branch_shape(item, prototype, Path::new(""), "", prototype.name())?;
    }

    let element_version = context
        .basket
        .user_streamers
        .get_latest(prototype.class_name())
        .map(|schema| schema.version())
        .unwrap_or(1);
    let declared = format!("{};{}", prototype.class_name(), element_version);

    let mut body = Vec::new();
    write_u16(&mut body, 1);
    write_u32(&mut body, 0);
    write_u32(&mut body, 0x0000_1000);
    append_tstring(&mut body, prototype.name().as_bytes());
    append_tstring(&mut body, declared.as_bytes());
    write_i32(&mut body, i32::try_from(items.len()).unwrap_or(i32::MAX));
    write_i32(&mut body, 0);

    let uses_custom_encoder = context
        .basket
        .user_encoders
        .iter()
        .any(|encoder| encoder.class_name() == prototype.class_name());
    if uses_custom_encoder {
        let branch_context = BranchValueWriteContext {
            path: context.basket.path,
            tree_name: context.basket.tree_name,
            branch_name: context.branch_name,
            streamers: context.basket.user_streamers,
            encoders: context.basket.user_encoders,
        };
        for item in items {
            let payload = item.encode_branch_payload(&branch_context)?;
            body.extend_from_slice(&frame_bytes(
                i16::try_from(element_version).unwrap_or(i16::MAX),
                &payload,
            ));
        }
    } else if let Some(schema) = context
        .basket
        .user_streamers
        .get_exact(prototype.class_name(), element_version)
        .or_else(|| {
            context
                .basket
                .user_streamers
                .get_latest(prototype.class_name())
        })
    {
        serialize_memberwise_dynamic_objects(
            schema,
            items,
            &mut body,
            context.basket.user_streamers,
        )?;
    } else {
        return Err(Error::Unsupported {
            kind: UnsupportedKind::Feature {
                name: "writing TClonesArray branches without registered streamers",
            },
            context: Box::new(
                ErrorContext::default()
                    .with_class_name(prototype.class_name().to_owned())
                    .with_object_path(prototype.name().to_owned()),
            ),
        });
    }

    Ok(frame_bytes(4, &body))
}

fn serialize_dynamic_object_schema_body(
    object: &DynamicObject,
    schema: &crate::rootio::streamer::StreamerSchema,
    buffer: &mut Vec<u8>,
    user_streamers: &StreamerRegistry,
) -> Result<()> {
    for element in schema.elements() {
        match element.kind() {
            crate::rootio::streamer::StreamerElementSchemaKind::Base { base_version: _ }
                if element.name() == "TObject" =>
            {
                let unique_id = object
                    .field("fUniqueID")
                    .map_or(Ok(0_u32), |field| match field.value() {
                        DynamicValue::UInt32(value) => Ok(*value),
                        _ => Err(Error::SchemaMismatch {
                            expected: ExpectedType::Description("u32".to_owned()),
                            found: FoundType::Description("non-u32 TObject field".to_owned()),
                            context: Box::new(
                                ErrorContext::default()
                                    .with_class_name(object.class_name().to_owned())
                                    .with_branch_path("fUniqueID".to_owned()),
                            ),
                        }),
                    })?;
                let bits =
                    object
                        .field("fBits")
                        .map_or(Ok(0_u32), |field| match field.value() {
                            DynamicValue::UInt32(value) => Ok(*value),
                            _ => Err(Error::SchemaMismatch {
                                expected: ExpectedType::Description("u32".to_owned()),
                                found: FoundType::Description("non-u32 TObject field".to_owned()),
                                context: Box::new(
                                    ErrorContext::default()
                                        .with_class_name(object.class_name().to_owned())
                                        .with_branch_path("fBits".to_owned()),
                                ),
                            }),
                        })?;
                write_u16(buffer, 1);
                write_u32(buffer, unique_id);
                write_u32(buffer, bits);
            }
            crate::rootio::streamer::StreamerElementSchemaKind::Base { base_version } => {
                let base = user_streamers
                    .get_exact(element.name(), *base_version)
                    .ok_or_else(|| Error::Unsupported {
                        kind: UnsupportedKind::RootClassVersion {
                            class_name: element.name().to_owned(),
                            version: i16::try_from(*base_version).unwrap_or(i16::MAX),
                        },
                        context: Box::new(
                            ErrorContext::default()
                                .with_class_name(object.class_name().to_owned())
                                .with_branch_path(element.name().to_owned()),
                        ),
                    })?;
                serialize_dynamic_object_schema_body(object, base, buffer, user_streamers)?;
            }
            crate::rootio::streamer::StreamerElementSchemaKind::BasicType
            | crate::rootio::streamer::StreamerElementSchemaKind::String
            | crate::rootio::streamer::StreamerElementSchemaKind::Object
            | crate::rootio::streamer::StreamerElementSchemaKind::ObjectAny => {
                let field = object
                    .field(element.name())
                    .ok_or_else(|| Error::MissingPath {
                        path: element.name().to_owned(),
                        context: Box::new(
                            ErrorContext::default()
                                .with_class_name(object.class_name().to_owned())
                                .with_branch_path(element.name().to_owned()),
                        ),
                    })?;
                serialize_dynamic_value(field.value(), buffer, user_streamers)?;
            }
            crate::rootio::streamer::StreamerElementSchemaKind::Stl { stl_type, .. } => {
                if *stl_type != 1 {
                    return Err(Error::Unsupported {
                        kind: UnsupportedKind::Feature {
                            name: "writing unsupported STL schema elements",
                        },
                        context: Box::new(
                            ErrorContext::default()
                                .with_class_name(object.class_name().to_owned())
                                .with_branch_path(element.name().to_owned()),
                        ),
                    });
                }
                let field = object
                    .field(element.name())
                    .ok_or_else(|| Error::MissingPath {
                        path: element.name().to_owned(),
                        context: Box::new(
                            ErrorContext::default()
                                .with_class_name(object.class_name().to_owned())
                                .with_branch_path(element.name().to_owned()),
                        ),
                    })?;
                serialize_dynamic_stl_value(field.value(), buffer, user_streamers)?;
            }
            crate::rootio::streamer::StreamerElementSchemaKind::BasicPointer { .. }
            | crate::rootio::streamer::StreamerElementSchemaKind::ObjectPointer => {
                return Err(Error::Unsupported {
                    kind: UnsupportedKind::Feature {
                        name: "writing unsupported object-branch schema elements",
                    },
                    context: Box::new(
                        ErrorContext::default()
                            .with_class_name(object.class_name().to_owned())
                            .with_branch_path(element.name().to_owned()),
                    ),
                });
            }
        }
    }
    Ok(())
}

fn serialize_memberwise_dynamic_objects(
    schema: &crate::rootio::streamer::StreamerSchema,
    objects: &[DynamicObject],
    buffer: &mut Vec<u8>,
    user_streamers: &StreamerRegistry,
) -> Result<()> {
    use crate::rootio::streamer::StreamerElementSchemaKind;

    for element in schema.elements() {
        match element.kind() {
            StreamerElementSchemaKind::BasicType | StreamerElementSchemaKind::String => {
                for object in objects {
                    let field = object
                        .field(element.name())
                        .ok_or_else(|| Error::MissingPath {
                            path: element.name().to_owned(),
                            context: Box::new(
                                ErrorContext::default()
                                    .with_class_name(object.class_name().to_owned())
                                    .with_branch_path(element.name().to_owned()),
                            ),
                        })?;
                    serialize_dynamic_value(field.value(), buffer, user_streamers)?;
                }
            }
            StreamerElementSchemaKind::Base { base_version } if element.name() == "TObject" => {
                for object in objects {
                    let unique_id = object
                        .field("fUniqueID")
                        .and_then(|field| match field.value() {
                            DynamicValue::UInt32(value) => Some(*value),
                            _ => None,
                        })
                        .unwrap_or(0);
                    let bits = object
                        .field("fBits")
                        .and_then(|field| match field.value() {
                            DynamicValue::UInt32(value) => Some(*value),
                            _ => None,
                        })
                        .unwrap_or(0);
                    write_u16(buffer, 1);
                    write_u32(buffer, unique_id);
                    write_u32(buffer, bits);
                }
            }
            StreamerElementSchemaKind::Base { base_version } => {
                let base_schema = user_streamers
                    .get_exact(element.name(), *base_version)
                    .ok_or_else(|| Error::Unsupported {
                        kind: UnsupportedKind::RootClassVersion {
                            class_name: element.name().to_owned(),
                            version: i16::try_from(*base_version).unwrap_or(i16::MAX),
                        },
                        context: Box::new(
                            ErrorContext::default().with_class_name(element.name().to_owned()),
                        ),
                    })?;
                serialize_memberwise_dynamic_objects(base_schema, objects, buffer, user_streamers)?;
            }
            StreamerElementSchemaKind::Object | StreamerElementSchemaKind::ObjectAny => {
                let mut nested = Vec::with_capacity(objects.len());
                for object in objects {
                    let field = object
                        .field(element.name())
                        .ok_or_else(|| Error::MissingPath {
                            path: element.name().to_owned(),
                            context: Box::new(
                                ErrorContext::default()
                                    .with_class_name(object.class_name().to_owned())
                                    .with_branch_path(element.name().to_owned()),
                            ),
                        })?;
                    let DynamicValue::Object(value) = field.value() else {
                        return Err(Error::SchemaMismatch {
                            expected: ExpectedType::Description("nested ROOT object".to_owned()),
                            found: FoundType::Description("non-object field".to_owned()),
                            context: Box::new(
                                ErrorContext::default()
                                    .with_class_name(object.class_name().to_owned())
                                    .with_branch_path(element.name().to_owned()),
                            ),
                        });
                    };
                    nested.push((**value).clone());
                }
                let nested_class = element.type_name().trim().trim_end_matches('*').trim();
                let nested_schema =
                    user_streamers
                        .get_latest(nested_class)
                        .ok_or_else(|| Error::Unsupported {
                            kind: UnsupportedKind::RootClass {
                                class_name: nested_class.to_owned(),
                            },
                            context: Box::new(
                                ErrorContext::default()
                                    .with_class_name(nested_class.to_owned())
                                    .with_branch_path(element.name().to_owned()),
                            ),
                        })?;
                serialize_memberwise_dynamic_objects(
                    nested_schema,
                    nested.as_slice(),
                    buffer,
                    user_streamers,
                )?;
            }
            StreamerElementSchemaKind::BasicPointer { .. }
            | StreamerElementSchemaKind::ObjectPointer
            | StreamerElementSchemaKind::Stl { .. } => {
                return Err(Error::Unsupported {
                    kind: UnsupportedKind::Feature {
                        name: "writing unsupported memberwise clones schema elements",
                    },
                    context: Box::new(
                        ErrorContext::default()
                            .with_class_name(schema.class_name().to_owned())
                            .with_branch_path(element.name().to_owned()),
                    ),
                });
            }
        }
    }

    Ok(())
}

fn serialize_dynamic_value(
    value: &DynamicValue,
    buffer: &mut Vec<u8>,
    user_streamers: &StreamerRegistry,
) -> Result<()> {
    match value {
        DynamicValue::Bool(value) => buffer.push(u8::from(*value)),
        DynamicValue::Int8(value) => buffer.push(*value as u8),
        DynamicValue::UInt8(value) => buffer.push(*value),
        DynamicValue::Int16(value) => write_i16(buffer, *value),
        DynamicValue::UInt16(value) => write_u16(buffer, *value),
        DynamicValue::Int32(value) => write_i32(buffer, *value),
        DynamicValue::UInt32(value) => write_u32(buffer, *value),
        DynamicValue::Int64(value) => write_i64(buffer, *value),
        DynamicValue::UInt64(value) => write_u64(buffer, *value),
        DynamicValue::Float32(value) => write_f32(buffer, *value),
        DynamicValue::Float64(value) => write_f64(buffer, *value),
        DynamicValue::String(value) => append_tstring(buffer, value.as_bytes()),
        DynamicValue::Object(object) => {
            buffer.extend_from_slice(&serialize_dynamic_object(object, user_streamers)?)
        }
        DynamicValue::Array(values) => {
            if values.is_empty() {
                return Err(Error::Unsupported {
                    kind: UnsupportedKind::Feature {
                        name: "writing empty dynamic arrays",
                    },
                    context: Box::new(file_context(Path::new(""))),
                });
            }
            for value in values {
                match value {
                    DynamicValue::Array(_)
                    | DynamicValue::Vector(_)
                    | DynamicValue::Map(_)
                    | DynamicValue::String(_)
                    | DynamicValue::Object(_) => {
                        return Err(Error::Unsupported {
                            kind: UnsupportedKind::Feature {
                                name: "writing non-primitive dynamic arrays",
                            },
                            context: Box::new(file_context(Path::new(""))),
                        });
                    }
                    _ => serialize_dynamic_value(value, buffer, user_streamers)?,
                }
            }
        }
        DynamicValue::Vector(_) => {
            return Err(Error::Unsupported {
                kind: UnsupportedKind::Feature {
                    name: "writing STL vectors outside STL schema elements",
                },
                context: Box::new(file_context(Path::new(""))),
            });
        }
        DynamicValue::Map(_) => {
            return Err(Error::Unsupported {
                kind: UnsupportedKind::Feature {
                    name: "writing STL maps outside STL schema elements",
                },
                context: Box::new(file_context(Path::new(""))),
            });
        }
    }
    Ok(())
}

fn serialize_dynamic_stl_value(
    value: &DynamicValue,
    buffer: &mut Vec<u8>,
    user_streamers: &StreamerRegistry,
) -> Result<()> {
    let DynamicValue::Vector(values) = value else {
        return Err(Error::Unsupported {
            kind: UnsupportedKind::Feature {
                name: "writing unsupported STL schema elements",
            },
            context: Box::new(file_context(Path::new(""))),
        });
    };
    let mut body = Vec::new();
    write_i32(&mut body, i32::try_from(values.len()).unwrap_or(i32::MAX));
    for value in values {
        match value {
            DynamicValue::String(text) => append_tstring(&mut body, text.as_bytes()),
            DynamicValue::Object(object) => {
                body.extend_from_slice(&serialize_dynamic_object(object, user_streamers)?);
            }
            DynamicValue::Array(_) | DynamicValue::Vector(_) => {
                return Err(Error::Unsupported {
                    kind: UnsupportedKind::Feature {
                        name: "writing non-primitive STL vectors",
                    },
                    context: Box::new(file_context(Path::new(""))),
                });
            }
            _ => serialize_dynamic_value(value, &mut body, user_streamers)?,
        }
    }
    buffer.extend_from_slice(&frame_bytes(9, &body));
    Ok(())
}

#[derive(Debug)]
struct BranchBasket {
    name: String,
    key_len: u16,
    nbytes: u32,
    seek_key: u64,
    seek_pdir: u64,
    header: Vec<u8>,
    payload: Vec<u8>,
}

struct BranchBasketContext<'a> {
    path: &'a Path,
    tree_name: &'a str,
    user_streamers: &'a StreamerRegistry,
    user_encoders: &'a [Rc<dyn RootObjectEncoder>],
}

struct ClonesBranchWriteContext<'a> {
    basket: &'a BranchBasketContext<'a>,
    branch_name: &'a str,
}

impl BranchBasket {
    fn empty() -> Self {
        Self {
            name: String::new(),
            key_len: 0,
            nbytes: 0,
            seek_key: 0,
            seek_pdir: 0,
            header: Vec::new(),
            payload: Vec::new(),
        }
    }

    fn new(
        branch: &PendingBranch,
        context: &BranchBasketContext<'_>,
        entry_count: u64,
        seek_key: u64,
        seek_pdir: u64,
    ) -> Result<Self> {
        let key_len = key_header_len(
            LARGE_KEY_VERSION,
            "TBasket",
            branch.name.as_bytes(),
            context.tree_name.as_bytes(),
            &[0_u8; TBASKET_FIXED_BYTES as usize],
        );
        let (payload, entry_size, data_len) = match &branch.storage {
            PendingBranchStorage::Primitive(branch) => (
                branch.data.clone(),
                u32::try_from(branch.primitive.byte_width().saturating_mul(branch.len))
                    .unwrap_or(u32::MAX),
                branch.data.len(),
            ),
            PendingBranchStorage::JaggedPrimitive(branch) => {
                let payload =
                    serialize_jagged_primitive_branch_entries(branch.entries.as_slice(), key_len);
                (payload.0, 0, payload.1)
            }
            PendingBranchStorage::String(branch) => {
                let payload = serialize_string_branch_entries(branch.entries.as_slice(), key_len);
                (payload.0, 0, payload.1)
            }
            PendingBranchStorage::Object(object_branch) => {
                let payload = serialize_dynamic_object_branch_entries(
                    object_branch.entries.as_slice(),
                    key_len,
                    context.user_streamers,
                    context.user_encoders,
                    context.path,
                    context.tree_name,
                    &branch.name,
                )?;
                (payload.0, 0, payload.1)
            }
            PendingBranchStorage::Clones(clones_branch) => {
                let clones_context = ClonesBranchWriteContext {
                    basket: context,
                    branch_name: &branch.name,
                };
                let payload = serialize_dynamic_clones_branch_entries(
                    &clones_branch.prototype,
                    clones_branch.entries.as_slice(),
                    key_len,
                    &clones_context,
                )?;
                (payload.0, 0, payload.1)
            }
        };
        let header = TBasketHeaderV3 {
            entry_size,
            entry_count,
            key_len,
            payload_len: payload.len(),
            data_len,
        }
        .encode();
        let nbytes =
            u32::from(key_len).saturating_add(u32::try_from(payload.len()).unwrap_or(u32::MAX));

        Ok(Self {
            name: branch.name.clone(),
            key_len,
            nbytes,
            seek_key,
            seek_pdir,
            header,
            payload,
        })
    }
}

fn serialize_tree_payload(
    tree: &PendingTree,
    baskets: &[BranchBasket],
    tree_key_len: u16,
    user_streamers: &StreamerRegistry,
) -> Result<Vec<u8>> {
    let mut dynamic_objects = Vec::new();
    collect_tree_dynamic_objects(&mut dynamic_objects, tree);
    let effective_streamers = dynamic_writer_streamer_registry(&dynamic_objects, user_streamers)?;

    let mut count_branch_maxima_i32 = std::collections::BTreeMap::new();
    let mut count_branch_maxima_u32 = std::collections::BTreeMap::new();
    for branch in &tree.branches {
        if let PendingBranchStorage::JaggedPrimitive(jagged) = &branch.storage {
            let max_count = jagged
                .entries
                .iter()
                .map(|entry| entry.len() / jagged.primitive.byte_width())
                .max()
                .unwrap_or(0);
            match &tree.branches[jagged.count_branch_index].storage {
                PendingBranchStorage::Primitive(primitive)
                    if primitive.primitive == PrimitiveKind::Int32 && primitive.len == 1 =>
                {
                    count_branch_maxima_i32
                        .entry(jagged.count_branch_index)
                        .and_modify(|current: &mut i32| {
                            *current = (*current).max(i32::try_from(max_count).unwrap_or(i32::MAX))
                        })
                        .or_insert(i32::try_from(max_count).unwrap_or(i32::MAX));
                }
                PendingBranchStorage::Primitive(primitive)
                    if primitive.primitive == PrimitiveKind::UInt32 && primitive.len == 1 =>
                {
                    count_branch_maxima_u32
                        .entry(jagged.count_branch_index)
                        .and_modify(|current: &mut u32| {
                            *current = (*current).max(u32::try_from(max_count).unwrap_or(u32::MAX))
                        })
                        .or_insert(u32::try_from(max_count).unwrap_or(u32::MAX));
                }
                _ => {}
            }
        }
    }

    let branches = tree
        .branches
        .iter()
        .enumerate()
        .zip(baskets)
        .map(|((branch_index, branch), basket)| {
            let basket = (tree.entry_count != 0).then_some(BranchBasketInfo {
                nbytes: basket.nbytes,
                seek_key: basket.seek_key,
            });
            match &branch.storage {
                PendingBranchStorage::Primitive(primitive) => {
                    TreeBranchRecord::Primitive(TBranchV13 {
                        spec: PrimitiveBranchSpec {
                            name: &branch.name,
                            title: &branch.title,
                            primitive: primitive.primitive,
                            len: primitive.len,
                            counter_name: None,
                            counter_branch_index: None,
                            counter_max: None,
                            leaf_max_i32: count_branch_maxima_i32.get(&branch_index).copied(),
                            leaf_max_u32: count_branch_maxima_u32.get(&branch_index).copied(),
                        },
                        entry_count: tree.entry_count,
                        basket,
                    })
                }
                PendingBranchStorage::JaggedPrimitive(primitive) => {
                    TreeBranchRecord::Primitive(TBranchV13 {
                        spec: PrimitiveBranchSpec {
                            name: &branch.name,
                            title: &branch.title,
                            primitive: primitive.primitive,
                            len: 1,
                            counter_name: Some(&primitive.count_branch_name),
                            counter_branch_index: Some(primitive.count_branch_index),
                            counter_max: Some(
                                primitive
                                    .entries
                                    .iter()
                                    .map(|entry| entry.len() / primitive.primitive.byte_width())
                                    .max()
                                    .unwrap_or(0),
                            ),
                            leaf_max_i32: None,
                            leaf_max_u32: None,
                        },
                        entry_count: tree.entry_count,
                        basket,
                    })
                }
                PendingBranchStorage::String(string) => {
                    let checksum = effective_streamers
                        .get_latest(string.kind.type_name())
                        .map(|schema| schema.checksum())
                        .unwrap_or(0);
                    TreeBranchRecord::Object(TBranchElementV10 {
                        spec: ObjectBranchSpec {
                            name: &branch.name,
                            title: &branch.title,
                            class_name: string.kind.type_name(),
                            class_version: 2,
                            checksum,
                            branch_bits: BRANCH_BITS_ANY,
                        },
                        entry_count: tree.entry_count,
                        basket,
                    })
                }
                PendingBranchStorage::Object(object) => {
                    let (version, checksum, branch_bits) = effective_streamers
                        .get_latest(object.prototype.class_name())
                        .map(|schema| {
                            (
                                schema.version(),
                                schema.checksum(),
                                branch_bits_for_schema(schema),
                            )
                        })
                        .unwrap_or((1, 0, BRANCH_BITS_ANY));
                    TreeBranchRecord::Object(TBranchElementV10 {
                        spec: ObjectBranchSpec {
                            name: &branch.name,
                            title: &branch.title,
                            class_name: object.prototype.class_name(),
                            class_version: i16::try_from(version).unwrap_or(i16::MAX),
                            checksum,
                            branch_bits,
                        },
                        entry_count: tree.entry_count,
                        basket,
                    })
                }
                PendingBranchStorage::Clones(_clones) => {
                    TreeBranchRecord::Clones(TBranchObjectV1 {
                        spec: ObjectBranchSpec {
                            name: &branch.name,
                            title: &branch.title,
                            class_name: "TClonesArray",
                            class_version: 0,
                            checksum: 0,
                            branch_bits: BRANCH_BITS_OBJECT,
                        },
                        entry_count: tree.entry_count,
                        basket,
                    })
                }
            }
        })
        .collect::<Vec<_>>();

    Ok(encode_framed_object(&TTreeV20 {
        name: &tree.name,
        title: &tree.title,
        entry_count: tree.entry_count,
        tree_key_len,
        branches: &branches,
    }))
}

fn branch_bits_for_schema(schema: &crate::rootio::streamer::StreamerSchema) -> u32 {
    let is_tobject = schema.elements().iter().any(|element| {
        element.name() == "TObject"
            && matches!(
                element.kind(),
                StreamerElementSchemaKind::Base { base_version: 1 }
            )
    });
    if is_tobject {
        BRANCH_BITS_OBJECT
    } else {
        BRANCH_BITS_ANY
    }
}

fn file_payload(
    name: &[u8],
    nbytes_keys: u32,
    nbytes_name: u32,
    seek_keys: u32,
    uuid: [u8; 18],
    payload_len: u32,
    datime: u32,
) -> Vec<u8> {
    let mut payload = Vec::with_capacity(usize::try_from(payload_len).unwrap_or(0));
    append_tstring(&mut payload, name);
    append_tstring(&mut payload, b"");
    payload.extend_from_slice(&EMPTY_ROOT_DIRECTORY_VERSION.to_be_bytes());
    payload.extend_from_slice(&datime.to_be_bytes());
    payload.extend_from_slice(&datime.to_be_bytes());
    payload.extend_from_slice(&nbytes_keys.to_be_bytes());
    payload.extend_from_slice(&nbytes_name.to_be_bytes());
    payload.extend_from_slice(&DEFAULT_FILE_BEGIN.to_be_bytes());
    payload.extend_from_slice(&0_u32.to_be_bytes());
    payload.extend_from_slice(&seek_keys.to_be_bytes());
    payload.extend_from_slice(&uuid);

    let payload_target = usize::try_from(payload_len).unwrap_or(0);
    if payload_target > payload.len() {
        payload.resize(payload_target, 0);
    }

    payload
}

fn directory_payload(
    nbytes_keys: u32,
    nbytes_name: u32,
    seek_dir: u32,
    seek_parent: u32,
    seek_keys: u32,
    uuid: [u8; 18],
    datime: u32,
) -> Vec<u8> {
    let mut payload = Vec::with_capacity(60);
    payload.extend_from_slice(&EMPTY_ROOT_DIRECTORY_VERSION.to_be_bytes());
    payload.extend_from_slice(&datime.to_be_bytes());
    payload.extend_from_slice(&datime.to_be_bytes());
    payload.extend_from_slice(&nbytes_keys.to_be_bytes());
    payload.extend_from_slice(&nbytes_name.to_be_bytes());
    payload.extend_from_slice(&seek_dir.to_be_bytes());
    payload.extend_from_slice(&seek_parent.to_be_bytes());
    payload.extend_from_slice(&seek_keys.to_be_bytes());
    payload.extend_from_slice(&uuid);
    payload.resize(60, 0);
    payload
}

fn free_payload(end: u64) -> [u8; 10] {
    let mut payload = [0_u8; 10];
    payload[0..2].copy_from_slice(&UUID_PREFIX);
    payload[2..6].copy_from_slice(&u32::try_from(end).unwrap_or(u32::MAX).to_be_bytes());
    payload[6..10].copy_from_slice(&EMPTY_FREE_TRAILER);
    payload
}

fn write_key_record(writer: &mut impl Write, record: KeyRecord<'_>, path: &Path) -> Result<()> {
    writer
        .write_all(&serialize_key_header(&record))
        .and_then(|_| writer.write_all(record.extra_header))
        .and_then(|_| writer.write_all(record.payload))
        .map_err(|source| Error::io(source, file_context(path)))
}

fn write_zeros(writer: &mut impl Write, len: usize, path: &Path) -> Result<()> {
    writer
        .write_all(&vec![0; len])
        .map_err(|source| Error::io(source, file_context(path)))
}

fn make_uuid(path: &Path) -> [u8; 18] {
    let mut uuid = [0_u8; 18];
    uuid[0..2].copy_from_slice(&UUID_PREFIX);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let seed = nanos ^ u128::from(std::process::id());
    let path_hash = path
        .to_string_lossy()
        .bytes()
        .fold(0_u128, |acc, byte| acc.rotate_left(5) ^ u128::from(byte));
    let mixed = seed ^ path_hash.rotate_left(17);
    uuid[2..10].copy_from_slice(&u64::try_from(mixed >> 64).unwrap_or(0).to_be_bytes());
    uuid[10..18].copy_from_slice(
        &u64::try_from(mixed & u128::from(u64::MAX))
            .unwrap_or(0)
            .to_be_bytes(),
    );
    uuid
}

fn packed_root_datetime_now() -> u32 {
    let duration = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let total_seconds = duration.as_secs();
    let days = i64::try_from(total_seconds / 86_400).unwrap_or(i64::MAX);
    let seconds_of_day = u32::try_from(total_seconds % 86_400).unwrap_or(0);

    let (year, month, day) = civil_from_days(days);
    let hour = seconds_of_day / 3_600;
    let minute = (seconds_of_day % 3_600) / 60;
    let second = seconds_of_day % 60;
    let year_field = year.saturating_sub(1995).max(0);

    (u32::try_from(year_field).unwrap_or(0) << 26)
        | (month << 22)
        | (day << 17)
        | (hour << 12)
        | (minute << 6)
        | second
}

fn civil_from_days(days_since_unix_epoch: i64) -> (i32, u32, u32) {
    let z = days_since_unix_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let mut year = i32::try_from(yoe + era * 400).unwrap_or(0);
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = u32::try_from(doy - (153 * mp + 2) / 5 + 1).unwrap_or(1);
    let month = u32::try_from(mp + if mp < 10 { 3 } else { -9 }).unwrap_or(1);
    if month <= 2 {
        year += 1;
    }
    (year, month, day)
}

fn file_context(path: &Path) -> ErrorContext {
    ErrorContext::default().with_file_path(path.to_path_buf())
}

fn tree_context(path: &Path, tree_name: &str) -> ErrorContext {
    ErrorContext::default()
        .with_file_path(path.to_path_buf())
        .with_object_path(tree_name.to_owned())
}

fn branch_context(path: &Path, tree_name: &str, branch_name: &str) -> ErrorContext {
    tree_context(path, tree_name).with_branch_path(format!("{tree_name}/{branch_name}"))
}

fn branch_title(name: &str, primitive: PrimitiveKind, len: usize) -> String {
    if len == 1 {
        format!("{name}/{}", leaflist_code(primitive))
    } else {
        format!("{name}[{len}]/{}", leaflist_code(primitive))
    }
}

fn branch_found_type(branch: &PendingBranch) -> String {
    match &branch.storage {
        PendingBranchStorage::Primitive(primitive) => {
            if primitive.len == 1 {
                primitive.primitive.type_name().to_owned()
            } else {
                format!("{}[{}]", primitive.primitive.type_name(), primitive.len)
            }
        }
        PendingBranchStorage::JaggedPrimitive(jagged) => {
            format!(
                "{}[{}]",
                jagged.primitive.type_name(),
                jagged.count_branch_name
            )
        }
        PendingBranchStorage::String(string) => string.kind.type_name().to_owned(),
        PendingBranchStorage::Object(object) => object.prototype.class_name().to_owned(),
        PendingBranchStorage::Clones(clones) => {
            format!("TClonesArray<{}>", clones.prototype.class_name())
        }
    }
}

fn leaflist_code(kind: PrimitiveKind) -> char {
    match kind {
        PrimitiveKind::Int8 => 'B',
        PrimitiveKind::UInt8 => 'b',
        PrimitiveKind::Int16 => 'S',
        PrimitiveKind::UInt16 => 's',
        PrimitiveKind::Int32 => 'I',
        PrimitiveKind::UInt32 => 'i',
        PrimitiveKind::Int64 => 'L',
        PrimitiveKind::UInt64 => 'l',
        PrimitiveKind::Bool => 'O',
        PrimitiveKind::Float32 => 'F',
        PrimitiveKind::Float64 => 'D',
    }
}

fn key_record_nbytes(
    version: u16,
    class_name: &str,
    name: &[u8],
    title: &[u8],
    extra_header: &[u8],
    payload: &[u8],
) -> u32 {
    u32::from(key_header_len(
        version,
        class_name,
        name,
        title,
        extra_header,
    ))
    .saturating_add(u32::try_from(payload.len()).unwrap_or(u32::MAX))
}

fn key_header_len(
    version: u16,
    class_name: &str,
    name: &[u8],
    title: &[u8],
    extra_header: &[u8],
) -> u16 {
    let fixed = if version > 1000 {
        LARGE_KEY_FIXED_BYTES
    } else {
        SMALL_KEY_FIXED_BYTES
    };

    fixed
        .checked_add(tstring_size(class_name))
        .and_then(|size| size.checked_add(tstring_size_bytes(name.len())))
        .and_then(|size| size.checked_add(tstring_size_bytes(title.len())))
        .and_then(|size| size.checked_add(u16::try_from(extra_header.len()).unwrap_or(u16::MAX)))
        .unwrap_or(u16::MAX)
}

fn serialize_key_header(record: &KeyRecord<'_>) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(usize::from(record.key_len));
    let cycle = if record.class_name == "TBasket" { 0 } else { 1 };
    write_u32(&mut bytes, record.nbytes);
    write_u16(&mut bytes, record.version);
    write_u32(&mut bytes, record.objlen);
    write_u32(&mut bytes, record.datime);
    write_u16(&mut bytes, record.key_len);
    write_u16(&mut bytes, cycle);
    if record.version > 1000 {
        write_u64(&mut bytes, record.seek_key);
        write_u64(&mut bytes, record.seek_pdir);
    } else {
        write_u32(
            &mut bytes,
            u32::try_from(record.seek_key).unwrap_or(u32::MAX),
        );
        write_u32(
            &mut bytes,
            u32::try_from(record.seek_pdir).unwrap_or(u32::MAX),
        );
    }
    append_tstring(&mut bytes, record.class_name.as_bytes());
    append_tstring(&mut bytes, record.name);
    append_tstring(&mut bytes, record.title);
    bytes
}

trait EntryValue {
    fn validate(
        &self,
        tree: &PendingTree,
        index: usize,
        _user_streamers: &StreamerRegistry,
        path: &Path,
        tree_name: &str,
    ) -> Result<()>;

    fn encode_into(
        self,
        tree: &mut PendingTree,
        index: usize,
        user_streamers: &StreamerRegistry,
        path: &Path,
        tree_name: &str,
    ) -> Result<()>;
}

mod private {
    use super::{ExpectedType, FoundType, PrimitiveKind};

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

macro_rules! impl_scalar_branch_element {
    ($ty:ty, $kind:expr, $rust:literal, $encode:expr) => {
        impl private::Sealed for $ty {}
        impl private::ScalarBranchElement for $ty {
            fn primitive_kind() -> PrimitiveKind {
                $kind
            }

            fn rust_type_name() -> &'static str {
                $rust
            }

            fn encode_scalar(self, buffer: &mut Vec<u8>) {
                $encode(self, buffer);
            }
        }

        impl TreeBranchType for $ty {
            fn primitive_kind() -> PrimitiveKind {
                <$ty as private::ScalarBranchElement>::primitive_kind()
            }

            fn storage_len() -> usize {
                1
            }

            fn expected_type() -> ExpectedType {
                <$ty as private::ScalarBranchElement>::expected_type()
            }
        }

        impl JaggedBranchType for $ty {
            fn primitive_kind() -> PrimitiveKind {
                <$ty as private::ScalarBranchElement>::primitive_kind()
            }

            fn expected_type() -> ExpectedType {
                ExpectedType::Description(format!(
                    "{}[]",
                    <$ty as private::ScalarBranchElement>::rust_type_name()
                ))
            }
        }

        impl EntryValue for &$ty {
            fn validate(
                &self,
                tree: &PendingTree,
                index: usize,
                _user_streamers: &StreamerRegistry,
                path: &Path,
                tree_name: &str,
            ) -> Result<()> {
                let branch = &tree.branches[index];
                match &branch.storage {
                    PendingBranchStorage::Primitive(primitive) => {
                        if primitive.primitive
                            == <$ty as private::ScalarBranchElement>::primitive_kind()
                            && primitive.len == 1
                        {
                            Ok(())
                        } else {
                            Err(Error::SchemaMismatch {
                                expected: branch.expected_type(),
                                found: <$ty as private::ScalarBranchElement>::found_type(),
                                context: Box::new(branch_context(path, tree_name, &branch.name)),
                            })
                        }
                    }
                    PendingBranchStorage::JaggedPrimitive(_)
                    | PendingBranchStorage::String(_)
                    | PendingBranchStorage::Object(_)
                    | PendingBranchStorage::Clones(_) => Err(Error::SchemaMismatch {
                        expected: branch.expected_type(),
                        found: <$ty as private::ScalarBranchElement>::found_type(),
                        context: Box::new(branch_context(path, tree_name, &branch.name)),
                    }),
                }
            }

            fn encode_into(
                self,
                tree: &mut PendingTree,
                index: usize,
                _user_streamers: &StreamerRegistry,
                path: &Path,
                tree_name: &str,
            ) -> Result<()> {
                let branch = &mut tree.branches[index];
                let PendingBranchStorage::Primitive(primitive) = &mut branch.storage else {
                    return Err(Error::SchemaMismatch {
                        expected: branch.expected_type(),
                        found: <$ty as private::ScalarBranchElement>::found_type(),
                        context: Box::new(branch_context(path, tree_name, &branch.name)),
                    });
                };
                <$ty as private::ScalarBranchElement>::encode_scalar(*self, &mut primitive.data);
                Ok(())
            }
        }
    };
}

impl_scalar_branch_element!(
    i8,
    PrimitiveKind::Int8,
    "i8",
    |value: i8, buffer: &mut Vec<u8>| {
        buffer.push(value as u8);
    }
);
impl_scalar_branch_element!(
    u8,
    PrimitiveKind::UInt8,
    "u8",
    |value: u8, buffer: &mut Vec<u8>| {
        buffer.push(value);
    }
);
impl_scalar_branch_element!(
    i16,
    PrimitiveKind::Int16,
    "i16",
    |value: i16, buffer: &mut Vec<u8>| {
        write_i16(buffer, value);
    }
);
impl_scalar_branch_element!(
    u16,
    PrimitiveKind::UInt16,
    "u16",
    |value: u16, buffer: &mut Vec<u8>| {
        write_u16(buffer, value);
    }
);
impl_scalar_branch_element!(
    i32,
    PrimitiveKind::Int32,
    "i32",
    |value: i32, buffer: &mut Vec<u8>| {
        write_i32(buffer, value);
    }
);
impl_scalar_branch_element!(
    u32,
    PrimitiveKind::UInt32,
    "u32",
    |value: u32, buffer: &mut Vec<u8>| {
        write_u32(buffer, value);
    }
);
impl_scalar_branch_element!(
    i64,
    PrimitiveKind::Int64,
    "i64",
    |value: i64, buffer: &mut Vec<u8>| {
        write_i64(buffer, value);
    }
);
impl_scalar_branch_element!(
    u64,
    PrimitiveKind::UInt64,
    "u64",
    |value: u64, buffer: &mut Vec<u8>| {
        write_u64(buffer, value);
    }
);
impl_scalar_branch_element!(
    bool,
    PrimitiveKind::Bool,
    "bool",
    |value: bool, buffer: &mut Vec<u8>| {
        buffer.push(u8::from(value));
    }
);
impl_scalar_branch_element!(f32, PrimitiveKind::Float32, "f32", |value: f32,
                                                                 buffer: &mut Vec<
    u8,
>| {
    write_f32(buffer, value);
});
impl_scalar_branch_element!(f64, PrimitiveKind::Float64, "f64", |value: f64,
                                                                 buffer: &mut Vec<
    u8,
>| {
    write_f64(buffer, value);
});

impl<T, const N: usize> private::Sealed for [T; N] where T: private::ScalarBranchElement {}

impl<T, const N: usize> TreeBranchType for [T; N]
where
    T: private::ScalarBranchElement,
{
    fn primitive_kind() -> PrimitiveKind {
        T::primitive_kind()
    }

    fn storage_len() -> usize {
        N
    }

    fn expected_type() -> ExpectedType {
        ExpectedType::Description(format!("[{}; {}]", T::rust_type_name(), N))
    }
}

impl<T, const N: usize> EntryValue for &[T; N]
where
    T: private::ScalarBranchElement,
{
    fn validate(
        &self,
        tree: &PendingTree,
        index: usize,
        _user_streamers: &StreamerRegistry,
        path: &Path,
        tree_name: &str,
    ) -> Result<()> {
        let branch = &tree.branches[index];
        let found = FoundType::Description(format!("[{}; {}]", T::rust_type_name(), N));
        match &branch.storage {
            PendingBranchStorage::Primitive(primitive)
                if primitive.primitive == T::primitive_kind() && primitive.len == N =>
            {
                Ok(())
            }
            _ => Err(Error::SchemaMismatch {
                expected: branch.expected_type(),
                found,
                context: Box::new(branch_context(path, tree_name, &branch.name)),
            }),
        }
    }

    fn encode_into(
        self,
        tree: &mut PendingTree,
        index: usize,
        _user_streamers: &StreamerRegistry,
        path: &Path,
        tree_name: &str,
    ) -> Result<()> {
        let branch = &mut tree.branches[index];
        let PendingBranchStorage::Primitive(primitive) = &mut branch.storage else {
            return Err(Error::SchemaMismatch {
                expected: branch.expected_type(),
                found: FoundType::Description(format!("[{}; {}]", T::rust_type_name(), N)),
                context: Box::new(branch_context(path, tree_name, &branch.name)),
            });
        };
        for value in self.iter().copied() {
            T::encode_scalar(value, &mut primitive.data);
        }
        Ok(())
    }
}

impl<T> EntryValue for &T
where
    T: ToBranchValue,
{
    fn validate(
        &self,
        tree: &PendingTree,
        index: usize,
        _user_streamers: &StreamerRegistry,
        path: &Path,
        tree_name: &str,
    ) -> Result<()> {
        let object = self.to_branch_value()?;
        let found = FoundType::Description(object.class_name().to_owned());
        let branch = &tree.branches[index];
        match &branch.storage {
            PendingBranchStorage::Object(object_branch) => {
                if object.class_name() != object_branch.prototype.class_name() {
                    return Err(Error::SchemaMismatch {
                        expected: branch.expected_type(),
                        found,
                        context: Box::new(branch_context(path, tree_name, &branch.name)),
                    });
                }
                validate_object_branch_shape(
                    &object,
                    &object_branch.prototype,
                    path,
                    tree_name,
                    &branch.name,
                )
            }
            PendingBranchStorage::JaggedPrimitive(_)
            | PendingBranchStorage::Primitive(_)
            | PendingBranchStorage::String(_)
            | PendingBranchStorage::Clones(_) => Err(Error::SchemaMismatch {
                expected: branch.expected_type(),
                found,
                context: Box::new(branch_context(path, tree_name, &branch.name)),
            }),
        }
    }

    fn encode_into(
        self,
        tree: &mut PendingTree,
        index: usize,
        _user_streamers: &StreamerRegistry,
        path: &Path,
        tree_name: &str,
    ) -> Result<()> {
        let object = self.to_branch_value()?;
        let branch = &mut tree.branches[index];
        match &mut branch.storage {
            PendingBranchStorage::Object(object_branch) => {
                object_branch.entries.push(object);
                Ok(())
            }
            PendingBranchStorage::JaggedPrimitive(_)
            | PendingBranchStorage::Primitive(_)
            | PendingBranchStorage::String(_)
            | PendingBranchStorage::Clones(_) => Err(Error::SchemaMismatch {
                expected: branch.expected_type(),
                found: FoundType::Description(object.class_name().to_owned()),
                context: Box::new(branch_context(path, tree_name, &branch.name)),
            }),
        }
    }
}

impl<T> EntryValue for Jagged<'_, T>
where
    T: private::ScalarBranchElement,
{
    fn validate(
        &self,
        tree: &PendingTree,
        index: usize,
        _user_streamers: &StreamerRegistry,
        path: &Path,
        tree_name: &str,
    ) -> Result<()> {
        let branch = &tree.branches[index];
        match &branch.storage {
            PendingBranchStorage::JaggedPrimitive(jagged)
                if jagged.primitive == T::primitive_kind() =>
            {
                Ok(())
            }
            _ => Err(Error::SchemaMismatch {
                expected: branch.expected_type(),
                found: FoundType::Description(format!("{}[]", T::rust_type_name())),
                context: Box::new(branch_context(path, tree_name, &branch.name)),
            }),
        }
    }

    fn encode_into(
        self,
        tree: &mut PendingTree,
        index: usize,
        _user_streamers: &StreamerRegistry,
        path: &Path,
        tree_name: &str,
    ) -> Result<()> {
        let branch_name = tree.branches[index].name.clone();
        let (count_branch_index, count_branch_name) = match &tree.branches[index].storage {
            PendingBranchStorage::JaggedPrimitive(jagged) => {
                (jagged.count_branch_index, jagged.count_branch_name.clone())
            }
            _ => {
                return Err(Error::SchemaMismatch {
                    expected: tree.branches[index].expected_type(),
                    found: FoundType::Description(format!("{}[]", T::rust_type_name())),
                    context: Box::new(branch_context(path, tree_name, &branch_name)),
                });
            }
        };

        let count_len = i32::try_from(self.values.len()).map_err(|_| Error::SchemaMismatch {
            expected: ExpectedType::Description("jagged count fitting in i32".to_owned()),
            found: FoundType::Description(format!("{} items", self.values.len())),
            context: Box::new(branch_context(path, tree_name, &count_branch_name)),
        })?;

        let count_branch = &mut tree.branches[count_branch_index];
        let PendingBranchStorage::Primitive(count_primitive) = &mut count_branch.storage else {
            return Err(Error::SchemaMismatch {
                expected: ExpectedType::Description("scalar integer count branch".to_owned()),
                found: FoundType::Description(branch_found_type(count_branch)),
                context: Box::new(branch_context(path, tree_name, &count_branch_name)),
            });
        };
        if count_primitive.primitive != PrimitiveKind::Int32 || count_primitive.len != 1 {
            return Err(Error::SchemaMismatch {
                expected: ExpectedType::Description("scalar Int_t count branch".to_owned()),
                found: FoundType::Description(branch_found_type(count_branch)),
                context: Box::new(branch_context(path, tree_name, &count_branch_name)),
            });
        }
        write_i32(&mut count_primitive.data, count_len);

        let branch = &mut tree.branches[index];
        let PendingBranchStorage::JaggedPrimitive(jagged) = &mut branch.storage else {
            return Err(Error::SchemaMismatch {
                expected: branch.expected_type(),
                found: FoundType::Description(format!("{}[]", T::rust_type_name())),
                context: Box::new(branch_context(path, tree_name, &branch.name)),
            });
        };

        let mut entry = Vec::with_capacity(
            self.values
                .len()
                .saturating_mul(T::primitive_kind().byte_width()),
        );
        for value in self.values.iter().copied() {
            T::encode_scalar(value, &mut entry);
        }
        jagged.entries.push(entry);
        Ok(())
    }
}

impl<T> EntryValue for &[T]
where
    T: ToBranchValue,
{
    fn validate(
        &self,
        tree: &PendingTree,
        index: usize,
        _user_streamers: &StreamerRegistry,
        path: &Path,
        tree_name: &str,
    ) -> Result<()> {
        let branch = &tree.branches[index];
        let PendingBranchStorage::Clones(clones_branch) = &branch.storage else {
            return Err(Error::SchemaMismatch {
                expected: branch.expected_type(),
                found: FoundType::Description("slice".to_owned()),
                context: Box::new(branch_context(path, tree_name, &branch.name)),
            });
        };
        for item in *self {
            let object = item.to_branch_value()?;
            if object.class_name() != clones_branch.prototype.class_name() {
                return Err(Error::SchemaMismatch {
                    expected: branch.expected_type(),
                    found: FoundType::Description(object.class_name().to_owned()),
                    context: Box::new(branch_context(path, tree_name, &branch.name)),
                });
            }
            validate_object_branch_shape(
                &object,
                &clones_branch.prototype,
                path,
                tree_name,
                &branch.name,
            )?;
        }
        Ok(())
    }

    fn encode_into(
        self,
        tree: &mut PendingTree,
        index: usize,
        _user_streamers: &StreamerRegistry,
        path: &Path,
        tree_name: &str,
    ) -> Result<()> {
        let branch = &mut tree.branches[index];
        let PendingBranchStorage::Clones(clones_branch) = &mut branch.storage else {
            return Err(Error::SchemaMismatch {
                expected: branch.expected_type(),
                found: FoundType::Description("slice".to_owned()),
                context: Box::new(branch_context(path, tree_name, &branch.name)),
            });
        };
        let mut entry = Vec::with_capacity(self.len());
        for item in self {
            entry.push(item.to_branch_value()?);
        }
        clones_branch.entries.push(entry);
        Ok(())
    }
}

impl EntryValue for &str {
    fn validate(
        &self,
        tree: &PendingTree,
        index: usize,
        _user_streamers: &StreamerRegistry,
        path: &Path,
        tree_name: &str,
    ) -> Result<()> {
        let branch = &tree.branches[index];
        match &branch.storage {
            PendingBranchStorage::String(string_branch)
                if string_branch.kind == StringKind::TString =>
            {
                Ok(())
            }
            _ => Err(Error::SchemaMismatch {
                expected: branch.expected_type(),
                found: FoundType::Primitive("str".to_owned()),
                context: Box::new(branch_context(path, tree_name, &branch.name)),
            }),
        }
    }

    fn encode_into(
        self,
        tree: &mut PendingTree,
        index: usize,
        _user_streamers: &StreamerRegistry,
        path: &Path,
        tree_name: &str,
    ) -> Result<()> {
        let branch = &mut tree.branches[index];
        let PendingBranchStorage::String(string_branch) = &mut branch.storage else {
            return Err(Error::SchemaMismatch {
                expected: branch.expected_type(),
                found: FoundType::Primitive("str".to_owned()),
                context: Box::new(branch_context(path, tree_name, &branch.name)),
            });
        };
        string_branch.entries.push(self.as_bytes().to_vec());
        Ok(())
    }
}

impl EntryValue for &String {
    fn validate(
        &self,
        tree: &PendingTree,
        index: usize,
        user_streamers: &StreamerRegistry,
        path: &Path,
        tree_name: &str,
    ) -> Result<()> {
        self.as_str()
            .validate(tree, index, user_streamers, path, tree_name)
    }

    fn encode_into(
        self,
        tree: &mut PendingTree,
        index: usize,
        user_streamers: &StreamerRegistry,
        path: &Path,
        tree_name: &str,
    ) -> Result<()> {
        self.as_str()
            .encode_into(tree, index, user_streamers, path, tree_name)
    }
}

fn validate_object_branch_shape(
    object: &DynamicObject,
    prototype: &DynamicObject,
    path: &Path,
    tree_name: &str,
    branch_name: &str,
) -> Result<()> {
    if !object.matches_branch_shape(prototype) {
        return Err(Error::SchemaMismatch {
            expected: ExpectedType::Description(prototype.class_name().to_owned()),
            found: FoundType::Description(object.class_name().to_owned()),
            context: Box::new(branch_context(path, tree_name, branch_name)),
        });
    }
    Ok(())
}

fn dynamic_object_matches_shape(object: &DynamicObject, prototype: &DynamicObject) -> bool {
    object.fields().len() == prototype.fields().len()
        && object
            .fields()
            .iter()
            .zip(prototype.fields())
            .all(|(field, expected)| {
                field.name() == expected.name()
                    && dynamic_value_matches_shape(field.value(), expected.value())
            })
}

fn dynamic_value_matches_shape(value: &DynamicValue, expected: &DynamicValue) -> bool {
    match (value, expected) {
        (DynamicValue::Bool(_), DynamicValue::Bool(_))
        | (DynamicValue::Int8(_), DynamicValue::Int8(_))
        | (DynamicValue::UInt8(_), DynamicValue::UInt8(_))
        | (DynamicValue::Int16(_), DynamicValue::Int16(_))
        | (DynamicValue::UInt16(_), DynamicValue::UInt16(_))
        | (DynamicValue::Int32(_), DynamicValue::Int32(_))
        | (DynamicValue::UInt32(_), DynamicValue::UInt32(_))
        | (DynamicValue::Int64(_), DynamicValue::Int64(_))
        | (DynamicValue::UInt64(_), DynamicValue::UInt64(_))
        | (DynamicValue::Float32(_), DynamicValue::Float32(_))
        | (DynamicValue::Float64(_), DynamicValue::Float64(_))
        | (DynamicValue::String(_), DynamicValue::String(_)) => true,
        (DynamicValue::Object(value), DynamicValue::Object(expected)) => {
            value.class_name() == expected.class_name()
                && value.fields().len() == expected.fields().len()
                && value
                    .fields()
                    .iter()
                    .zip(expected.fields())
                    .all(|(field, expected_field)| {
                        field.name() == expected_field.name()
                            && dynamic_value_matches_shape(field.value(), expected_field.value())
                    })
        }
        (DynamicValue::Array(values), DynamicValue::Array(expected)) => {
            values.len() == expected.len()
                && values
                    .iter()
                    .zip(expected)
                    .all(|(value, expected)| dynamic_value_matches_shape(value, expected))
        }
        (DynamicValue::Vector(values), DynamicValue::Vector(expected)) => {
            let Some(expected_item) = expected.first() else {
                return values.is_empty();
            };
            values
                .iter()
                .all(|value| dynamic_value_matches_shape(value, expected_item))
        }
        _ => false,
    }
}

macro_rules! impl_tree_entry_tuple {
    ($arity:expr; $($index:tt => $ty:ident : $value:ident),+) => {
        impl<$($ty,)+> private::Sealed for ($($ty,)+)
        where
            $($ty: EntryValue,)+
        {}

        impl<$($ty,)+> TreeEntry for ($($ty,)+)
        where
            $($ty: EntryValue,)+
        {
            fn write_into(self, writer: &mut TreeWriter<'_>) -> Result<()> {
                writer.with_tree_mut(|tree, path| write_tree_entry_tuple($arity, self, tree, path))
            }
        }
    };
}

fn write_tree_entry_tuple<T>(
    arity: usize,
    entry: T,
    tree: &mut PendingTree,
    path: &Path,
) -> Result<()>
where
    T: TreeEntryTuple,
{
    tree.validate_entry_arity(arity, path)?;
    entry.write_values(tree, path)?;
    tree.entry_count = tree.entry_count.saturating_add(1);
    Ok(())
}

trait TreeEntryTuple {
    fn write_values(self, tree: &mut PendingTree, path: &Path) -> Result<()>;
}

macro_rules! impl_tree_entry_tuple_values {
    ($($index:tt => $ty:ident : $value:ident),+) => {
        impl<$($ty,)+> TreeEntryTuple for ($($ty,)+)
        where
            $($ty: EntryValue,)+
        {
            fn write_values(self, tree: &mut PendingTree, path: &Path) -> Result<()> {
                let ($($value,)+) = self;
                $(tree.validate_branch_value($index, &$value, path)?;)+
                $(tree.write_branch_value($index, $value, path)?;)+
                Ok(())
            }
        }
    };
}

impl_tree_entry_tuple_values!(0 => A: a);
impl_tree_entry_tuple_values!(0 => A: a, 1 => B: b);
impl_tree_entry_tuple_values!(0 => A: a, 1 => B: b, 2 => C: c);
impl_tree_entry_tuple_values!(0 => A: a, 1 => B: b, 2 => C: c, 3 => D: d);
impl_tree_entry_tuple_values!(0 => A: a, 1 => B: b, 2 => C: c, 3 => D: d, 4 => E: e);
impl_tree_entry_tuple_values!(0 => A: a, 1 => B: b, 2 => C: c, 3 => D: d, 4 => E: e, 5 => F: f);
impl_tree_entry_tuple!(1; 0 => A: a);
impl_tree_entry_tuple!(2; 0 => A: a, 1 => B: b);
impl_tree_entry_tuple!(3; 0 => A: a, 1 => B: b, 2 => C: c);
impl_tree_entry_tuple!(4; 0 => A: a, 1 => B: b, 2 => C: c, 3 => D: d);
impl_tree_entry_tuple!(5; 0 => A: a, 1 => B: b, 2 => C: c, 3 => D: d, 4 => E: e);
impl_tree_entry_tuple!(6; 0 => A: a, 1 => B: b, 2 => C: c, 3 => D: d, 4 => E: e, 5 => F: f);
