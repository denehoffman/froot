use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code)]
pub(crate) struct StreamerDesc {
    pub(crate) class_name: &'static str,
    pub(crate) version: i16,
}

#[cfg_attr(not(test), allow(dead_code))]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct StreamerRegistry {
    classes: BTreeMap<String, BTreeMap<i32, StreamerSchema>>,
}

#[cfg_attr(not(test), allow(dead_code))]
impl StreamerRegistry {
    pub(crate) fn is_empty(&self) -> bool {
        self.classes.is_empty()
    }

    pub(crate) fn len(&self) -> usize {
        self.classes.values().map(BTreeMap::len).sum()
    }

    pub(crate) fn get_exact(&self, class_name: &str, version: i32) -> Option<&StreamerSchema> {
        self.classes.get(class_name)?.get(&version)
    }

    pub(crate) fn get_latest(&self, class_name: &str) -> Option<&StreamerSchema> {
        self.classes.get(class_name)?.values().next_back()
    }

    pub(crate) fn get_by_checksum(
        &self,
        class_name: &str,
        checksum: u32,
    ) -> Option<&StreamerSchema> {
        self.classes
            .get(class_name)?
            .values()
            .find(|schema| schema.checksum() == checksum)
    }

    pub(crate) fn versions(&self, class_name: &str) -> Option<Vec<i16>> {
        self.classes.get(class_name).map(|versions| {
            versions
                .keys()
                .filter_map(|version| i16::try_from(*version).ok())
                .collect()
        })
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = &StreamerSchema> {
        self.classes.values().flat_map(BTreeMap::values)
    }

    pub(super) fn insert(&mut self, schema: StreamerSchema) {
        self.classes
            .entry(schema.class_name.clone())
            .or_default()
            .insert(schema.version, schema);
    }

    pub(crate) fn register_schema(&mut self, schema: StreamerSchema) {
        self.insert(schema);
    }

    pub(crate) fn extend_from(&mut self, other: &StreamerRegistry) {
        for schema in other.iter() {
            self.insert(schema.clone());
        }
    }
}

#[cfg_attr(not(test), allow(dead_code))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StreamerSchema {
    class_name: String,
    version: i32,
    checksum: u32,
    elements: Vec<StreamerElementSchema>,
}

#[cfg_attr(not(test), allow(dead_code))]
impl StreamerSchema {
    pub(crate) fn new(
        class_name: String,
        version: i32,
        checksum: u32,
        elements: Vec<StreamerElementSchema>,
    ) -> Self {
        Self {
            class_name,
            version,
            checksum,
            elements,
        }
    }

    pub(crate) fn class_name(&self) -> &str {
        &self.class_name
    }

    pub(crate) fn version(&self) -> i32 {
        self.version
    }

    pub(crate) fn checksum(&self) -> u32 {
        self.checksum
    }

    pub(crate) fn elements(&self) -> &[StreamerElementSchema] {
        &self.elements
    }

    #[cfg(test)]
    pub(crate) fn for_test(
        class_name: &str,
        version: i32,
        elements: Vec<StreamerElementSchema>,
    ) -> Self {
        Self {
            class_name: class_name.to_owned(),
            version,
            checksum: 0,
            elements,
        }
    }
}

#[cfg_attr(not(test), allow(dead_code))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StreamerElementSchema {
    class_name: String,
    name: String,
    title: String,
    type_code: i32,
    type_name: String,
    size: i32,
    array_length: i32,
    array_dim: i32,
    max_index: [i32; 5],
    kind: StreamerElementSchemaKind,
}

#[cfg_attr(not(test), allow(dead_code))]
impl StreamerElementSchema {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        class_name: String,
        name: String,
        title: String,
        type_code: i32,
        type_name: String,
        size: i32,
        array_length: i32,
        array_dim: i32,
        max_index: [i32; 5],
        kind: StreamerElementSchemaKind,
    ) -> Self {
        Self {
            class_name,
            name,
            title,
            type_code,
            type_name,
            size,
            array_length,
            array_dim,
            max_index,
            kind,
        }
    }

    pub(crate) fn class_name(&self) -> &str {
        &self.class_name
    }

    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    pub(crate) fn title(&self) -> &str {
        &self.title
    }

    pub(crate) fn type_code(&self) -> i32 {
        self.type_code
    }

    pub(crate) fn type_name(&self) -> &str {
        &self.type_name
    }

    pub(crate) fn size(&self) -> i32 {
        self.size
    }

    pub(crate) fn array_length(&self) -> i32 {
        self.array_length
    }

    pub(crate) fn array_dim(&self) -> i32 {
        self.array_dim
    }

    pub(crate) fn max_index(&self) -> &[i32; 5] {
        &self.max_index
    }

    pub(crate) fn kind(&self) -> &StreamerElementSchemaKind {
        &self.kind
    }

    #[cfg(test)]
    pub(crate) fn basic_type_for_test(name: &str, type_name: &str) -> Self {
        Self {
            class_name: "TStreamerBasicType".to_owned(),
            name: name.to_owned(),
            title: String::new(),
            type_code: 0,
            type_name: type_name.to_owned(),
            size: 0,
            array_length: 0,
            array_dim: 0,
            max_index: [0; 5],
            kind: StreamerElementSchemaKind::BasicType,
        }
    }
}

#[cfg_attr(not(test), allow(dead_code))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum StreamerElementSchemaKind {
    Base {
        base_version: i32,
    },
    BasicType,
    BasicPointer {
        count_name: String,
        count_class: String,
        count_version: i32,
    },
    Object,
    ObjectAny,
    ObjectPointer,
    String,
    Stl {
        stl_type: i32,
        c_type: i32,
    },
}
