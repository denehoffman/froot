use std::cell::RefCell;
use std::fmt;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::codec::{
    HasRootKeyedBuilderCodec, KeyedRootCodec, RootKeyedBuilderCodec, RootRegistry,
    ValueWriteContext,
};
use crate::directory::DirectoryWriter;
use crate::dynamic::DynamicObject;
use crate::object::{Object, ToBranchValue, ToRootObject};
use crate::rootio::streamer::{StreamerRegistry, ensure_generated_dynamic_schema};
use crate::tree::{JaggedBranchType, PrimitiveKind, StringKind, TreeBranchType};
use crate::value::CollectionObject;
use crate::{Error, ErrorContext, ExpectedType, FoundType, Result, UnsupportedKind};

use super::path::{
    branch_title, ensure_pending_content_path, ensure_pending_directory_path, file_context,
    leaflist_code, parse_directory_path, parse_write_path, tree_context,
};
use super::serialize::{
    EntryValue, write_empty_root_file, write_objects_root_file, write_root_file_with_directories,
    write_tree_and_objects_root_file, write_tree_root_file,
};

pub(crate) struct PendingWriter {
    path: PathBuf,
    pub(super) content: PendingContent,
    pub(super) registry: RootRegistry,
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
pub(super) struct PendingContent {
    pub(super) tree: Option<PendingTree>,
    pub(super) objects: Vec<PendingObject>,
    pub(super) directories: Vec<PendingDirectory>,
}

#[derive(Debug)]
pub(crate) struct PendingDirectory {
    pub(super) name: String,
    pub(super) title: String,
    pub(super) content: PendingContent,
    pub(super) user_streamers: Rc<RefCell<StreamerRegistry>>,
}

#[derive(Debug)]
pub(crate) struct PendingTree {
    pub(super) name: String,
    pub(super) title: String,
    pub(super) branches: Vec<PendingBranch>,
    pub(super) entry_count: u64,
    pub(super) user_streamers: Rc<RefCell<StreamerRegistry>>,
}

#[derive(Debug)]
pub(super) struct PendingBranch {
    pub(super) name: String,
    pub(super) title: String,
    pub(super) hidden_from_entries: bool,
    pub(super) storage: PendingBranchStorage,
}

#[derive(Debug)]
pub(super) enum PendingBranchStorage {
    Primitive(PrimitiveBranchData),
    JaggedPrimitive(JaggedPrimitiveBranchData),
    String(StringBranchData),
    Object(ObjectBranchData),
    Clones(ClonesBranchData),
}

#[derive(Debug)]
pub(super) struct PrimitiveBranchData {
    pub(super) primitive: PrimitiveKind,
    pub(super) len: usize,
    pub(super) data: Vec<u8>,
}

#[derive(Debug)]
pub(super) struct JaggedPrimitiveBranchData {
    pub(super) primitive: PrimitiveKind,
    pub(super) count_branch_index: usize,
    pub(super) count_branch_name: String,
    pub(super) entries: Vec<Vec<u8>>,
}

#[derive(Debug)]
pub(super) struct StringBranchData {
    pub(super) kind: StringKind,
    pub(super) entries: Vec<Vec<u8>>,
}

#[derive(Debug)]
pub(super) struct ObjectBranchData {
    pub(super) prototype: DynamicObject,
    pub(super) entries: Vec<DynamicObject>,
}

#[derive(Debug)]
pub(super) struct ClonesBranchData {
    pub(super) prototype: DynamicObject,
    pub(super) entries: Vec<Vec<DynamicObject>>,
}

#[derive(Debug)]
pub(super) struct PendingObject {
    pub(super) key_name: String,
    pub(super) key_title: String,
    pub(super) object: PendingWritableObject,
}

#[derive(Debug)]
pub(crate) enum PendingWritableObject {
    Dynamic(DynamicObject),
    Collection(CollectionObject),
}

impl PendingWritableObject {
    pub(crate) fn from_public(value: &Object) -> Result<Self> {
        match value {
            Object::ObjString(object) => Ok(Self::Collection(CollectionObject::ObjString(
                object.clone(),
            ))),
            Object::ObjArray(object) => {
                Ok(Self::Collection(CollectionObject::ObjArray(object.clone())))
            }
            Object::List(object) => Ok(Self::Collection(CollectionObject::List(object.clone()))),
            Object::Map(object) => Ok(Self::Collection(CollectionObject::Map(object.clone()))),
            Object::Dynamic(object) => Ok(Self::Dynamic(object.clone())),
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

    pub(super) fn class_name(&self) -> &str {
        match self {
            Self::Dynamic(object) => object.class_name(),
            Self::Collection(object) => object.class_name(),
        }
    }

    pub(super) fn title(&self) -> &str {
        self.value_title()
    }

    fn value_title(&self) -> &str {
        match self {
            Self::Dynamic(object) => object.title(),
            Self::Collection(object) => object.title(),
        }
    }

    fn to_public_object(&self) -> Object {
        match self {
            Self::Dynamic(object) => Object::Dynamic(object.clone()),
            Self::Collection(CollectionObject::ObjString(object)) => {
                Object::ObjString(object.clone())
            }
            Self::Collection(CollectionObject::ObjArray(object)) => {
                Object::ObjArray(object.clone())
            }
            Self::Collection(CollectionObject::List(object)) => Object::List(object.clone()),
            Self::Collection(CollectionObject::Map(object)) => Object::Map(object.clone()),
        }
    }
}

impl KeyedRootCodec for PendingWritableObject {
    fn encode_keyed_payload(&self, context: &ValueWriteContext<'_>) -> Result<Vec<u8>> {
        if let Some(encoder) = context
            .keyed_encoders
            .iter()
            .rev()
            .find(|encoder| encoder.class_name() == self.class_name())
        {
            return encoder.encode_keyed_object(&self.to_public_object());
        }
        match self {
            Self::Dynamic(object) => object.encode_keyed_payload(context),
            Self::Collection(object) => object.encode_keyed_payload(context),
        }
    }
}

/// Streaming builder hook for keyed ROOT types that cannot be written as one
/// fully materialized payload.
///
/// This is the user-facing typed adapter over [`crate::RootKeyedBuilderCodec`].
/// Types such as [`crate::Tree`] and [`crate::Directory`] use it to connect the
/// generic `File::writer::<T>(...)` / `DirectoryWriter::writer::<T>(...)`
/// surface to their concrete streaming builder implementation.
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

impl<T> RootBuildable for T
where
    T: HasRootKeyedBuilderCodec,
{
    type FileWriter<'a>
        =
        <<T as HasRootKeyedBuilderCodec>::BuilderCodec as RootKeyedBuilderCodec<T>>::FileWriter<'a>
    where
        Self: 'a;

    type DirectoryWriter<'a, 'b>
        =
        <<T as HasRootKeyedBuilderCodec>::BuilderCodec as RootKeyedBuilderCodec<T>>::DirectoryWriter<
            'a,
            'b,
        >
    where
        Self: 'a,
        Self: 'b,
        'b: 'a;

    fn create_file_writer<'a>(
        file: &'a mut crate::File,
        path: &str,
    ) -> Result<Self::FileWriter<'a>> {
        T::keyed_builder_codec().create_file_writer(file, path)
    }

    fn create_directory_writer<'a, 'b>(
        directory: &'a mut DirectoryWriter<'b>,
        path: &str,
    ) -> Result<Self::DirectoryWriter<'a, 'b>> {
        T::keyed_builder_codec().create_directory_writer(directory, path)
    }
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
        let user_keyed_encoders = self.registry.user_keyed_encoders.borrow();
        if !self.content.directories.is_empty() {
            return write_root_file_with_directories(
                self.path.as_path(),
                &self.content,
                &user_streamers,
                &user_encoders,
                &user_keyed_encoders,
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
                &user_keyed_encoders,
            ),
            (Some(tree), false) => write_tree_and_objects_root_file(
                self.path.as_path(),
                tree,
                &self.content.objects,
                &user_streamers,
                &user_encoders,
                &user_keyed_encoders,
            ),
        }
    }

    pub(crate) fn tree_mut(&mut self) -> &mut PendingTree {
        self.content
            .tree
            .as_mut()
            .expect("tree writer should only exist for pending trees")
    }

    pub(crate) fn directory_mut_path(&mut self, path: &[usize]) -> &mut PendingDirectory {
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
        let object = PendingWritableObject::from_public(&value.to_root_object()?)?;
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

    pub(crate) fn branch<T>(&mut self, name: &str, path: &Path) -> Result<()>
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

    pub(crate) fn branch_jagged_with_count_name<T>(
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

    pub(crate) fn branch_jagged<T>(
        &mut self,
        name: &str,
        count_branch_name: &str,
        path: &Path,
    ) -> Result<()>
    where
        T: JaggedBranchType,
    {
        self.branch_jagged_with_count_name::<T>(name, count_branch_name, path)
    }

    pub(crate) fn branch_object<T>(&mut self, name: &str, prototype: &T, path: &Path) -> Result<()>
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

    pub(crate) fn branch_string(&mut self, name: &str, path: &Path) -> Result<()> {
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

    pub(crate) fn branch_clones<T>(&mut self, name: &str, prototype: &T, path: &Path) -> Result<()>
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

    pub(crate) fn validate_branch_value<V>(
        &self,
        index: usize,
        value: &V,
        path: &Path,
    ) -> Result<()>
    where
        V: EntryValue,
    {
        let index = self.visible_branch_index(index)?;
        let user_streamers = self.user_streamers.borrow();
        value.validate(self, index, &user_streamers, path, &self.name)
    }

    pub(crate) fn write_branch_value<V>(
        &mut self,
        index: usize,
        value: V,
        path: &Path,
    ) -> Result<()>
    where
        V: EntryValue,
    {
        let index = self.visible_branch_index(index)?;
        let user_streamers = self.user_streamers.borrow().clone();
        let tree_name = self.name.clone();
        value.encode_into(self, index, &user_streamers, path, &tree_name)
    }

    pub(crate) fn validate_entry_arity(&self, arity: usize, path: &Path) -> Result<()> {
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

    pub(crate) fn visible_branch_index(&self, visible_index: usize) -> Result<usize> {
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
    pub(crate) fn tree_mut(&mut self) -> &mut PendingTree {
        self.content
            .tree
            .as_mut()
            .expect("directory tree writer should only exist for pending trees")
    }

    pub(crate) fn write<T>(&mut self, path: &str, value: &T, file_path: &Path) -> Result<()>
    where
        T: ToRootObject,
    {
        let object = PendingWritableObject::from_public(&value.to_root_object()?)?;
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

    pub(crate) fn ensure_directory_path(
        &mut self,
        path: &str,
        file_path: &Path,
    ) -> Result<Vec<usize>> {
        let directories = parse_directory_path(path, file_path)?;
        ensure_pending_directory_path(
            &mut self.content,
            directories.as_slice(),
            &self.user_streamers,
            file_path,
        )
    }

    pub(crate) fn ensure_tree_path(&mut self, path: &str, file_path: &Path) -> Result<Vec<usize>> {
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

impl PendingBranch {
    pub(super) fn expected_type(&self) -> ExpectedType {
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
