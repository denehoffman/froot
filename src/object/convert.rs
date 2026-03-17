use crate::directory::Directory;
use crate::dynamic::{DynamicObject, FromDynamicObject, ToDynamicObject};
use crate::tree::Tree;
use crate::value::{ClonesArrayObject, ListObject, MapObject, ObjArrayObject, ObjStringObject};
use crate::{Error, ErrorContext, ExpectedType, FoundType, Result};

use super::{FromRootObject, NamedObject, Object, ToBranchValue, ToRootObject};

impl FromRootObject for Object {
    fn from_root_object(object: Object) -> Result<Self> {
        Ok(object)
    }
}

impl FromRootObject for NamedObject {
    fn from_root_object(object: Object) -> Result<Self> {
        match object {
            Object::Named(named) => Ok(named),
            other => Err(root_class_mismatch("TNamed", &other)),
        }
    }
}

impl FromRootObject for Directory {
    fn from_root_object(object: Object) -> Result<Self> {
        match object {
            Object::Directory(directory) => Ok(directory),
            other => Err(root_class_mismatch("TDirectoryFile", &other)),
        }
    }
}

impl FromRootObject for Tree {
    fn from_root_object(object: Object) -> Result<Self> {
        match object {
            Object::Tree(tree) => Ok(tree),
            other => Err(root_class_mismatch("TTree", &other)),
        }
    }
}

impl FromRootObject for ObjStringObject {
    fn from_root_object(object: Object) -> Result<Self> {
        match object {
            Object::ObjString(value) => Ok(value),
            other => Err(root_class_mismatch("TObjString", &other)),
        }
    }
}

impl FromRootObject for ObjArrayObject {
    fn from_root_object(object: Object) -> Result<Self> {
        match object {
            Object::ObjArray(value) => Ok(value),
            other => Err(root_class_mismatch("TObjArray", &other)),
        }
    }
}

impl FromRootObject for ClonesArrayObject {
    fn from_root_object(object: Object) -> Result<Self> {
        match object {
            Object::ClonesArray(value) => Ok(value),
            other => Err(root_class_mismatch("TClonesArray", &other)),
        }
    }
}

impl FromRootObject for ListObject {
    fn from_root_object(object: Object) -> Result<Self> {
        match object {
            Object::List(value) => Ok(value),
            other => Err(root_class_mismatch("TList", &other)),
        }
    }
}

impl FromRootObject for MapObject {
    fn from_root_object(object: Object) -> Result<Self> {
        match object {
            Object::Map(value) => Ok(value),
            other => Err(root_class_mismatch("TMap", &other)),
        }
    }
}

impl FromRootObject for DynamicObject {
    fn from_root_object(object: Object) -> Result<Self> {
        match object {
            Object::Dynamic(dynamic) => Ok(dynamic),
            other => Err(dynamic_object_mismatch(&other)),
        }
    }
}

impl<T> FromRootObject for T
where
    T: FromDynamicObject,
{
    fn from_root_object(object: Object) -> Result<Self> {
        let dynamic = DynamicObject::from_root_object(object)?;
        T::from_dynamic_object(&dynamic)
    }
}

impl<T> ToRootObject for T
where
    T: ToBranchValue,
{
    fn to_root_object(&self) -> Result<Object> {
        Ok(Object::Dynamic(self.to_branch_value()?))
    }
}

impl<T> ToBranchValue for T
where
    T: ToDynamicObject,
{
    fn to_branch_value(&self) -> Result<DynamicObject> {
        self.to_dynamic_object()
    }
}

impl ToRootObject for Object {
    fn to_root_object(&self) -> Result<Object> {
        Ok(self.clone())
    }
}

impl ToBranchValue for DynamicObject {
    fn to_branch_value(&self) -> Result<DynamicObject> {
        Ok(self.clone())
    }
}

impl ToRootObject for ObjStringObject {
    fn to_root_object(&self) -> Result<Object> {
        Ok(Object::ObjString(self.clone()))
    }
}

impl ToRootObject for ObjArrayObject {
    fn to_root_object(&self) -> Result<Object> {
        Ok(Object::ObjArray(self.clone()))
    }
}

impl ToRootObject for ClonesArrayObject {
    fn to_root_object(&self) -> Result<Object> {
        Ok(Object::ClonesArray(self.clone()))
    }
}

impl ToRootObject for ListObject {
    fn to_root_object(&self) -> Result<Object> {
        Ok(Object::List(self.clone()))
    }
}

impl ToRootObject for MapObject {
    fn to_root_object(&self) -> Result<Object> {
        Ok(Object::Map(self.clone()))
    }
}

fn root_class_mismatch(expected: &str, object: &Object) -> Error {
    Error::SchemaMismatch {
        expected: ExpectedType::RootClass(expected.to_owned()),
        found: FoundType::RootClass(object.class_name().to_owned()),
        context: Box::new(
            ErrorContext::default()
                .with_class_name(object.class_name().to_owned())
                .with_object_path(object.name().to_owned()),
        ),
    }
}

fn dynamic_object_mismatch(object: &Object) -> Error {
    Error::SchemaMismatch {
        expected: ExpectedType::Description("dynamic object".to_owned()),
        found: FoundType::RootClass(object.class_name().to_owned()),
        context: Box::new(
            ErrorContext::default()
                .with_class_name(object.class_name().to_owned())
                .with_object_path(object.name().to_owned()),
        ),
    }
}
