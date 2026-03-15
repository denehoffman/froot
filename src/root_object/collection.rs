use crate::dynamic::{DynamicObject, FromDynamicObject};

/// Read-only decoded ROOT collection/string object.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum CollectionObject {
    /// Decoded `TObjString`.
    ObjString(ObjStringObject),
    /// Decoded `TObjArray`.
    ObjArray(ObjArrayObject),
    /// Decoded `TList`.
    List(ListObject),
    /// Decoded `TMap`.
    Map(MapObject),
}

impl CollectionObject {
    /// Returns the ROOT class name of the decoded object.
    #[must_use]
    pub fn class_name(&self) -> &str {
        match self {
            Self::ObjString(_) => "TObjString",
            Self::ObjArray(_) => "TObjArray",
            Self::List(_) => "TList",
            Self::Map(_) => "TMap",
        }
    }

    /// Returns the ROOT object name.
    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            Self::ObjString(string) => string.name(),
            Self::ObjArray(array) => array.name(),
            Self::List(list) => list.name(),
            Self::Map(map) => map.name(),
        }
    }

    /// Returns the ROOT object title.
    #[must_use]
    pub fn title(&self) -> &str {
        match self {
            Self::ObjString(string) => string.title(),
            Self::ObjArray(array) => array.title(),
            Self::List(list) => list.title(),
            Self::Map(map) => map.title(),
        }
    }

    /// Returns the decoded `TObjString` view when this object is a string.
    #[must_use]
    pub fn as_obj_string(&self) -> Option<&ObjStringObject> {
        match self {
            Self::ObjString(string) => Some(string),
            Self::ObjArray(_) | Self::List(_) | Self::Map(_) => None,
        }
    }

    /// Returns the decoded `TObjArray` view when this object is an object array.
    #[must_use]
    pub fn as_obj_array(&self) -> Option<&ObjArrayObject> {
        match self {
            Self::ObjString(_) | Self::List(_) | Self::Map(_) => None,
            Self::ObjArray(array) => Some(array),
        }
    }

    /// Returns the decoded `TList` view when this object is a list.
    #[must_use]
    pub fn as_list(&self) -> Option<&ListObject> {
        match self {
            Self::ObjString(_) | Self::ObjArray(_) | Self::Map(_) => None,
            Self::List(list) => Some(list),
        }
    }

    /// Returns the decoded `TMap` view when this object is a map.
    #[must_use]
    pub fn as_map(&self) -> Option<&MapObject> {
        match self {
            Self::ObjString(_) | Self::ObjArray(_) | Self::List(_) => None,
            Self::Map(map) => Some(map),
        }
    }

    pub(crate) fn obj_string(value: String) -> Self {
        Self::ObjString(ObjStringObject { value })
    }

    pub(crate) fn list(name: String, items: Vec<CollectionObject>) -> Self {
        Self::List(ListObject { name, items })
    }

    pub(crate) fn obj_array(name: String, items: Vec<Option<CollectionObject>>) -> Self {
        Self::ObjArray(ObjArrayObject { name, items })
    }

    pub(crate) fn map(name: String, entries: Vec<(CollectionObject, CollectionObject)>) -> Self {
        Self::Map(MapObject { name, entries })
    }

    pub(crate) fn into_list_items(self) -> Option<Vec<CollectionObject>> {
        match self {
            Self::List(list) => Some(list.items),
            Self::ObjString(_) | Self::ObjArray(_) | Self::Map(_) => None,
        }
    }
}

/// Read-only `TObjString` object.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObjStringObject {
    value: String,
}

impl ObjStringObject {
    /// Creates one `TObjString` object.
    #[must_use]
    pub fn new(value: impl Into<String>) -> Self {
        Self {
            value: value.into(),
        }
    }

    /// Returns the string value stored by the `TObjString`.
    #[must_use]
    pub fn value(&self) -> &str {
        &self.value
    }

    /// Returns the ROOT object name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.value
    }

    /// Returns the ROOT object title.
    #[must_use]
    pub fn title(&self) -> &str {
        "Collectable string class"
    }
}

/// Read-only `TObjArray` object.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObjArrayObject {
    name: String,
    items: Vec<Option<CollectionObject>>,
}

impl ObjArrayObject {
    /// Creates one `TObjArray` object.
    #[must_use]
    pub fn new(name: impl Into<String>, items: Vec<Option<CollectionObject>>) -> Self {
        Self {
            name: name.into(),
            items,
        }
    }

    /// Returns the ROOT object name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Returns the ROOT object title.
    #[must_use]
    pub fn title(&self) -> &str {
        "An array of objects"
    }

    /// Returns the decoded object slots in on-disk order.
    #[must_use]
    pub fn items(&self) -> &[Option<CollectionObject>] {
        &self.items
    }

    /// Returns the number of slots in the array.
    #[must_use]
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Returns `true` when the array contains no slots.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Iterates over the decoded object slots in on-disk order.
    pub fn iter(&self) -> impl ExactSizeIterator<Item = &Option<CollectionObject>> {
        self.items.iter()
    }
}

/// Read-only `TClonesArray` object.
#[derive(Clone, Debug, PartialEq)]
pub struct ClonesArrayObject {
    name: String,
    element_class_name: String,
    element_class_version: Option<i32>,
    items: Vec<DynamicObject>,
}

impl ClonesArrayObject {
    /// Returns the ROOT object name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Returns the ROOT object title.
    #[must_use]
    pub fn title(&self) -> &str {
        "An array of clone objects"
    }

    /// Returns the declared ROOT element class name.
    #[must_use]
    pub fn element_class_name(&self) -> &str {
        &self.element_class_name
    }

    /// Returns the declared ROOT element class version when it was encoded.
    #[must_use]
    pub fn element_class_version(&self) -> Option<i32> {
        self.element_class_version
    }

    /// Returns the decoded element objects in on-disk order.
    #[must_use]
    pub fn items(&self) -> &[DynamicObject] {
        &self.items
    }

    /// Returns the number of elements in the array.
    #[must_use]
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Returns `true` when the array contains no elements.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Iterates over the decoded element objects in on-disk order.
    pub fn iter(&self) -> impl ExactSizeIterator<Item = &DynamicObject> {
        self.items.iter()
    }

    /// Iterates over typed decoded elements through
    /// [`crate::FromDynamicObject`].
    ///
    /// ```no_run
    /// struct Hit {
    ///     count: i32,
    /// }
    ///
    /// impl froot::FromDynamicObject for Hit {
    ///     fn from_dynamic_object(object: &froot::DynamicObject) -> froot::Result<Self> {
    ///         Ok(Self {
    ///             count: object.get("count")?,
    ///         })
    ///     }
    /// }
    ///
    /// # let clones: froot::ClonesArrayObject = todo!();
    /// let hits = clones.iter_cast::<Hit>().collect::<froot::Result<Vec<_>>>()?;
    /// # let _ = hits;
    /// # Ok::<(), froot::Error>(())
    /// ```
    pub fn iter_cast<'a, T>(&'a self) -> impl ExactSizeIterator<Item = crate::Result<T>> + 'a
    where
        T: FromDynamicObject + 'a,
    {
        self.items.iter().map(T::from_dynamic_object)
    }

    /// Decodes all elements into a typed vector through
    /// [`crate::FromDynamicObject`].
    ///
    /// ```no_run
    /// struct Hit {
    ///     count: i32,
    /// }
    ///
    /// impl froot::FromDynamicObject for Hit {
    ///     fn from_dynamic_object(object: &froot::DynamicObject) -> froot::Result<Self> {
    ///         Ok(Self {
    ///             count: object.get("count")?,
    ///         })
    ///     }
    /// }
    ///
    /// # let clones: froot::ClonesArrayObject = todo!();
    /// let hits = clones.cast_items::<Hit>()?;
    /// # let _ = hits;
    /// # Ok::<(), froot::Error>(())
    /// ```
    pub fn cast_items<T>(&self) -> crate::Result<Vec<T>>
    where
        T: FromDynamicObject,
    {
        self.iter_cast().collect()
    }

    pub(crate) fn new(
        name: String,
        element_class_name: String,
        element_class_version: Option<i32>,
        items: Vec<DynamicObject>,
    ) -> Self {
        Self {
            name,
            element_class_name,
            element_class_version,
            items,
        }
    }
}

impl<'a> IntoIterator for &'a ClonesArrayObject {
    type Item = &'a DynamicObject;
    type IntoIter = std::slice::Iter<'a, DynamicObject>;

    fn into_iter(self) -> Self::IntoIter {
        self.items.iter()
    }
}

/// Read-only `TList` object.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListObject {
    name: String,
    items: Vec<CollectionObject>,
}

impl ListObject {
    /// Creates one `TList` object.
    #[must_use]
    pub fn new(name: impl Into<String>, items: Vec<CollectionObject>) -> Self {
        Self {
            name: name.into(),
            items,
        }
    }

    /// Returns the ROOT object name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Returns the ROOT object title.
    #[must_use]
    pub fn title(&self) -> &str {
        "Doubly linked list"
    }

    /// Returns the decoded list entries in on-disk order.
    #[must_use]
    pub fn items(&self) -> &[CollectionObject] {
        &self.items
    }

    /// Returns the number of list entries.
    #[must_use]
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Returns `true` when the list contains no entries.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Iterates over the decoded list entries in on-disk order.
    pub fn iter(&self) -> impl ExactSizeIterator<Item = &CollectionObject> {
        self.items.iter()
    }
}

/// Read-only `TMap` object.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MapObject {
    name: String,
    entries: Vec<(CollectionObject, CollectionObject)>,
}

impl MapObject {
    /// Creates one `TMap` object.
    #[must_use]
    pub fn new(
        name: impl Into<String>,
        entries: Vec<(CollectionObject, CollectionObject)>,
    ) -> Self {
        Self {
            name: name.into(),
            entries,
        }
    }

    /// Returns the ROOT object name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Returns the ROOT object title.
    #[must_use]
    pub fn title(&self) -> &str {
        "A (key,value) map"
    }

    /// Returns the decoded key/value entries in on-disk order.
    #[must_use]
    pub fn entries(&self) -> &[(CollectionObject, CollectionObject)] {
        &self.entries
    }

    /// Returns the number of key/value entries.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns `true` when the map contains no entries.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Iterates over the decoded key/value entries in on-disk order.
    pub fn iter(&self) -> impl ExactSizeIterator<Item = &(CollectionObject, CollectionObject)> {
        self.entries.iter()
    }

    /// Returns the value for a `TObjString` key when the map contains one.
    ///
    /// This is a convenience helper for the common `TObjString -> ...` case.
    /// Maps with non-string keys remain fully accessible through [`Self::entries`]
    /// and [`Self::iter`].
    #[must_use]
    pub fn get_str(&self, key: &str) -> Option<&CollectionObject> {
        self.entries.iter().find_map(|(entry_key, value)| {
            let string = entry_key.as_obj_string()?;
            (string.value() == key).then_some(value)
        })
    }

    /// Returns `true` when the map contains a matching `TObjString` key.
    #[must_use]
    pub fn contains_str(&self, key: &str) -> bool {
        self.get_str(key).is_some()
    }
}
