use crate::directory::Directory;
use crate::dynamic::{DynamicObject, FromDynamicObject};
use crate::tree::Tree;
use crate::value::{ClonesArrayObject, ListObject, MapObject, ObjArrayObject, ObjStringObject};
use crate::{Error, ErrorContext, ExpectedType, FoundType, Result};

mod convert;

/// Conversion from a decoded keyed ROOT object into a concrete Rust type.
///
/// [`crate::File::read`], [`crate::Directory::read`], and [`crate::Key::read`]
/// decode one keyed ROOT object and then convert it through this trait.
///
/// Built-in ROOT wrappers like [`Object`], [`Tree`], [`Directory`],
/// [`ObjStringObject`], and [`MapObject`] implement it directly. Any type that
/// implements [`crate::FromDynamicObject`] also implements `FromRootObject`,
/// which lets typed dynamic adapters work directly at the file boundary:
///
/// ```no_run
/// struct Particle {
///     pt: f64,
/// }
///
/// impl froot::FromDynamicObject for Particle {
///     fn from_dynamic_object(object: &froot::DynamicObject) -> froot::Result<Self> {
///         Ok(Self {
///             pt: object.get("pt")?,
///         })
///     }
/// }
///
/// let file = froot::File::open("data.root")?;
/// let particle = file.read::<Particle>("event")?;
/// # let _ = particle;
/// # Ok::<(), froot::Error>(())
/// ```
pub trait FromRootObject: Sized {
    /// Converts one decoded keyed ROOT object into `Self`.
    fn from_root_object(object: Object) -> Result<Self>;
}

/// Conversion from a typed Rust value into a payload-backed ROOT object.
///
/// This is the write-side counterpart to [`FromRootObject`]. It is used by
/// generic top-level file and directory writes.
///
/// Any type that implements [`crate::ToDynamicObject`] also implements
/// `ToRootObject`, which means ordinary schema-described objects can be written
/// through the generic file boundary without wrapping them manually.
pub trait ToRootObject {
    /// Converts `self` into one payload-backed ROOT object.
    fn to_root_object(&self) -> Result<Object>;
}

/// Conversion from a typed Rust value into a branch-capable ROOT object value.
///
/// Branch-capable values are a subset of payload-backed keyed objects. In the
/// current writer surface they are used by unsplit object branches and
/// `TClonesArray` branches.
///
/// Any type that implements [`crate::ToDynamicObject`] also implements
/// `ToBranchValue`.
pub trait ToBranchValue {
    /// Converts `self` into one branch-capable dynamic object value.
    fn to_branch_value(&self) -> Result<DynamicObject>;
}

/// Decoded ROOT object.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum Object {
    /// Decoded `TNamed`.
    Named(NamedObject),
    /// Decoded `TDirectoryFile`.
    Directory(Directory),
    /// Decoded `TTree`.
    Tree(Tree),
    /// Decoded `TObjString`.
    ObjString(ObjStringObject),
    /// Decoded `TObjArray`.
    ObjArray(ObjArrayObject),
    /// Decoded `TClonesArray`.
    ClonesArray(ClonesArrayObject),
    /// Decoded `TList`.
    List(ListObject),
    /// Decoded `TMap`.
    Map(MapObject),
    /// Dynamically decoded object described by `TStreamerInfo`.
    Dynamic(DynamicObject),
}

impl Object {
    /// Returns the ROOT class name of the decoded object.
    #[must_use]
    pub fn class_name(&self) -> &str {
        match self {
            Self::Named(_) => "TNamed",
            Self::Directory(_) => "TDirectoryFile",
            Self::Tree(_) => "TTree",
            Self::ObjString(_) => "TObjString",
            Self::ObjArray(_) => "TObjArray",
            Self::ClonesArray(_) => "TClonesArray",
            Self::List(_) => "TList",
            Self::Map(_) => "TMap",
            Self::Dynamic(object) => object.class_name(),
        }
    }

    /// Returns the decoded object name.
    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            Self::Named(named) => named.name(),
            Self::Directory(directory) => directory.name(),
            Self::Tree(tree) => tree.name(),
            Self::ObjString(object) => object.name(),
            Self::ObjArray(object) => object.name(),
            Self::ClonesArray(object) => object.name(),
            Self::List(object) => object.name(),
            Self::Map(object) => object.name(),
            Self::Dynamic(object) => object.name(),
        }
    }

    /// Returns the decoded object title.
    #[must_use]
    pub fn title(&self) -> &str {
        match self {
            Self::Named(named) => named.title(),
            Self::Directory(directory) => directory.title(),
            Self::Tree(tree) => tree.title(),
            Self::ObjString(object) => object.title(),
            Self::ObjArray(object) => object.title(),
            Self::ClonesArray(object) => object.title(),
            Self::List(object) => object.title(),
            Self::Map(object) => object.title(),
            Self::Dynamic(object) => object.title(),
        }
    }

    /// Returns the decoded `TNamed` view when the object is a `TNamed`.
    #[must_use]
    pub fn as_named(&self) -> Option<&NamedObject> {
        match self {
            Self::Named(named) => Some(named),
            Self::Directory(_)
            | Self::Tree(_)
            | Self::ObjString(_)
            | Self::ObjArray(_)
            | Self::ClonesArray(_)
            | Self::List(_)
            | Self::Map(_)
            | Self::Dynamic(_) => None,
        }
    }

    /// Returns the decoded `TDirectoryFile` view when the object is a directory.
    #[must_use]
    pub fn as_directory(&self) -> Option<&Directory> {
        match self {
            Self::Named(_)
            | Self::Tree(_)
            | Self::ObjString(_)
            | Self::ObjArray(_)
            | Self::ClonesArray(_)
            | Self::List(_)
            | Self::Map(_)
            | Self::Dynamic(_) => None,
            Self::Directory(directory) => Some(directory),
        }
    }

    /// Returns the decoded `TTree` view when the object is a `TTree`.
    #[must_use]
    pub fn as_tree(&self) -> Option<&Tree> {
        match self {
            Self::Named(_)
            | Self::Directory(_)
            | Self::ObjString(_)
            | Self::ObjArray(_)
            | Self::ClonesArray(_)
            | Self::List(_)
            | Self::Map(_)
            | Self::Dynamic(_) => None,
            Self::Tree(tree) => Some(tree),
        }
    }

    /// Returns the dynamically decoded view when the object is schema-driven.
    #[must_use]
    pub fn as_dynamic(&self) -> Option<&DynamicObject> {
        match self {
            Self::Named(_)
            | Self::Directory(_)
            | Self::Tree(_)
            | Self::ObjString(_)
            | Self::ObjArray(_)
            | Self::ClonesArray(_)
            | Self::List(_)
            | Self::Map(_) => None,
            Self::Dynamic(object) => Some(object),
        }
    }

    /// Returns the decoded `TObjString` view when the object is a `TObjString`.
    #[must_use]
    pub fn as_obj_string(&self) -> Option<&ObjStringObject> {
        match self {
            Self::ObjString(object) => Some(object),
            Self::Named(_)
            | Self::Directory(_)
            | Self::Tree(_)
            | Self::ObjArray(_)
            | Self::ClonesArray(_)
            | Self::List(_)
            | Self::Map(_)
            | Self::Dynamic(_) => None,
        }
    }

    /// Returns the decoded `TObjArray` view when the object is a `TObjArray`.
    #[must_use]
    pub fn as_obj_array(&self) -> Option<&ObjArrayObject> {
        match self {
            Self::ObjArray(object) => Some(object),
            Self::Named(_)
            | Self::Directory(_)
            | Self::Tree(_)
            | Self::ObjString(_)
            | Self::ClonesArray(_)
            | Self::List(_)
            | Self::Map(_)
            | Self::Dynamic(_) => None,
        }
    }

    /// Returns the decoded `TClonesArray` view when the object is a `TClonesArray`.
    #[must_use]
    pub fn as_clones_array(&self) -> Option<&ClonesArrayObject> {
        match self {
            Self::ClonesArray(object) => Some(object),
            Self::Named(_)
            | Self::Directory(_)
            | Self::Tree(_)
            | Self::ObjString(_)
            | Self::ObjArray(_)
            | Self::List(_)
            | Self::Map(_)
            | Self::Dynamic(_) => None,
        }
    }

    /// Returns the decoded `TList` view when the object is a `TList`.
    #[must_use]
    pub fn as_list(&self) -> Option<&ListObject> {
        match self {
            Self::List(object) => Some(object),
            Self::Named(_)
            | Self::Directory(_)
            | Self::Tree(_)
            | Self::ObjString(_)
            | Self::ObjArray(_)
            | Self::ClonesArray(_)
            | Self::Map(_)
            | Self::Dynamic(_) => None,
        }
    }

    /// Returns the decoded `TMap` view when the object is a `TMap`.
    #[must_use]
    pub fn as_map(&self) -> Option<&MapObject> {
        match self {
            Self::Map(object) => Some(object),
            Self::Named(_)
            | Self::Directory(_)
            | Self::Tree(_)
            | Self::ObjString(_)
            | Self::ObjArray(_)
            | Self::ClonesArray(_)
            | Self::List(_)
            | Self::Dynamic(_) => None,
        }
    }

    /// Converts a dynamic-backed object into a user type through
    /// [`crate::FromDynamicObject`].
    ///
    /// ```no_run
    /// struct Particle {
    ///     pt: f64,
    /// }
    ///
    /// impl froot::FromDynamicObject for Particle {
    ///     fn from_dynamic_object(object: &froot::DynamicObject) -> froot::Result<Self> {
    ///         Ok(Self {
    ///             pt: object.get("pt")?,
    ///         })
    ///     }
    /// }
    ///
    /// let file = froot::File::open("data.root")?;
    /// let particle = file.read::<froot::Object>("event")?.cast::<Particle>()?;
    /// # let _ = particle;
    /// # Ok::<(), froot::Error>(())
    /// ```
    pub fn cast<T>(&self) -> Result<T>
    where
        T: FromDynamicObject,
    {
        let dynamic = self.as_dynamic().ok_or_else(|| Error::SchemaMismatch {
            expected: ExpectedType::Description("dynamic object".to_owned()),
            found: FoundType::RootClass(self.class_name().to_owned()),
            context: Box::new(
                ErrorContext::default()
                    .with_class_name(self.class_name().to_owned())
                    .with_object_path(self.name().to_owned()),
            ),
        })?;

        dynamic.cast()
    }
}

/// Decoded `TNamed` object.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NamedObject {
    pub(crate) name: String,
    pub(crate) title: String,
}

impl NamedObject {
    /// Returns the object name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Returns the object title.
    #[must_use]
    pub fn title(&self) -> &str {
        &self.title
    }
}
