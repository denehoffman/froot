use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use froot::jagged;
use froot::{CollectionObject, ListObject, MapObject, ObjArrayObject, ObjStringObject, Object};
use froot::{
    Directory, DirectoryWriter, DynamicField, DynamicObject, DynamicValue, Error, File,
    FromDynamicObject, HasRootKeyedBuilderCodec, KeyedObjectInfo, RootKeyedBuilderCodec,
    RootKeyedObjectDecoder, RootKeyedObjectEncoder, RootObjectDecoder, RootObjectEncoder,
    RootRegistry, StreamerElement, StreamerElementKind, StreamerInfo, ToDynamicObject,
    UnsupportedKind,
};

static NEXT_ID: AtomicUsize = AtomicUsize::new(0);

fn output_path(stem: &str) -> PathBuf {
    let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join("test-output");
    fs::create_dir_all(&directory).unwrap();

    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    directory.join(format!("{stem}-{}-{id}.root", std::process::id()))
}

fn remove_if_exists(path: &Path) {
    if path.exists() {
        fs::remove_file(path).unwrap();
    }
}

fn maybe_keep_output(path: &Path, env_var: &str) -> bool {
    match std::env::var_os(env_var) {
        Some(target) => {
            let target = PathBuf::from(target);
            if target != path {
                if target.exists() {
                    fs::remove_file(&target).unwrap();
                }
                fs::copy(path, &target).unwrap();
            }
            true
        }
        None => false,
    }
}

#[derive(Debug, PartialEq)]
struct RegisteredKeyedObject {
    value: String,
}

impl FromDynamicObject for RegisteredKeyedObject {
    fn from_dynamic_object(object: &DynamicObject) -> Result<Self, Error> {
        Ok(Self {
            value: object.get("value")?,
        })
    }
}

impl ToDynamicObject for RegisteredKeyedObject {
    fn to_dynamic_object(&self) -> Result<DynamicObject, Error> {
        Ok(DynamicObject::new(
            "RegisteredKeyedObject",
            "",
            "",
            vec![DynamicField::new(
                "value",
                "custom keyed payload value",
                DynamicValue::String(self.value.clone()),
            )],
        ))
    }
}

struct RegisteredKeyedDecoder;

impl RootKeyedObjectDecoder for RegisteredKeyedDecoder {
    fn class_name(&self) -> &str {
        "RegisteredKeyedObject"
    }

    fn decode_keyed_object(&self, payload: &[u8], info: &KeyedObjectInfo) -> Result<Object, Error> {
        let value = String::from_utf8(payload.to_vec()).unwrap();
        Ok(Object::Dynamic(DynamicObject::new(
            info.class_name(),
            info.name(),
            info.title(),
            vec![DynamicField::new(
                "value",
                "custom keyed payload value",
                DynamicValue::String(value),
            )],
        )))
    }
}

struct RegisteredKeyedEncoder;

impl RootKeyedObjectEncoder for RegisteredKeyedEncoder {
    fn class_name(&self) -> &str {
        "RegisteredKeyedObject"
    }

    fn encode_keyed_object(&self, object: &Object) -> Result<Vec<u8>, Error> {
        let Object::Dynamic(object) = object else {
            unreachable!("registered keyed encoder is only used for dynamic objects");
        };
        Ok(object.get::<String>("value")?.into_bytes())
    }
}

struct RegisteredDirectoryBuilder;
struct RegisteredDirectoryBuilderCodec;

static REGISTERED_DIRECTORY_BUILDER_CODEC: RegisteredDirectoryBuilderCodec =
    RegisteredDirectoryBuilderCodec;

impl RootKeyedBuilderCodec<RegisteredDirectoryBuilder> for RegisteredDirectoryBuilderCodec {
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
        file: &'a mut File,
        path: &str,
    ) -> Result<Self::FileWriter<'a>, Error> {
        file.writer::<Directory>(path)
    }

    fn create_directory_writer<'a, 'b>(
        &self,
        directory: &'a mut DirectoryWriter<'b>,
        path: &str,
    ) -> Result<Self::DirectoryWriter<'a, 'b>, Error> {
        directory.writer::<Directory>(path)
    }
}

impl HasRootKeyedBuilderCodec for RegisteredDirectoryBuilder {
    type BuilderCodec = RegisteredDirectoryBuilderCodec;

    fn keyed_builder_codec() -> &'static Self::BuilderCodec {
        &REGISTERED_DIRECTORY_BUILDER_CODEC
    }
}

#[derive(Debug, PartialEq)]
struct WrittenNestedObject {
    ratio: f64,
    name: String,
}

impl FromDynamicObject for WrittenNestedObject {
    fn from_dynamic_object(object: &DynamicObject) -> Result<Self, Error> {
        Ok(Self {
            ratio: object.get("ratio")?,
            name: object.get("name")?,
        })
    }
}

impl ToDynamicObject for WrittenNestedObject {
    fn to_dynamic_object(&self) -> Result<DynamicObject, Error> {
        Ok(DynamicObject::new(
            "WrittenNestedObject",
            "nested",
            "nested object",
            vec![
                DynamicField::new("ratio", "ratio", self.ratio.into()),
                DynamicField::new("name", "name", self.name.clone().into()),
            ],
        ))
    }
}

#[derive(Debug, PartialEq)]
struct WrittenObject {
    count: i32,
    label: String,
    coords: [f64; 3],
    nested: WrittenNestedObject,
}

#[derive(Debug, PartialEq)]
struct AnotherWrittenObject {
    value: u64,
    enabled: bool,
}

#[derive(Debug, PartialEq)]
struct WrittenTreeObject {
    pt: f64,
    eta: f64,
    coords: [f64; 2],
    label: String,
}

#[derive(Debug, PartialEq, Clone)]
struct WrittenVectorObject {
    count: i32,
    values: Vec<i32>,
    label: String,
}

#[derive(Debug, PartialEq, Clone)]
struct WrittenStringVectorObject {
    count: i32,
    labels: Vec<String>,
    title: String,
}

#[derive(Debug, PartialEq, Clone)]
struct WrittenVectorPoint {
    x: f64,
    y: f64,
}

#[derive(Debug, PartialEq, Clone)]
struct WrittenObjectVectorObject {
    count: i32,
    items: Vec<WrittenVectorPoint>,
    label: String,
}

#[derive(Debug, PartialEq, Clone)]
struct WrittenTreeClone {
    count: i32,
    weight: f32,
    label: String,
}

#[derive(Debug, PartialEq)]
struct CustomEncodedObject {
    count: i32,
    label: String,
}

impl FromDynamicObject for AnotherWrittenObject {
    fn from_dynamic_object(object: &DynamicObject) -> Result<Self, Error> {
        Ok(Self {
            value: object.get("value")?,
            enabled: object.get("enabled")?,
        })
    }
}

impl ToDynamicObject for AnotherWrittenObject {
    fn to_dynamic_object(&self) -> Result<DynamicObject, Error> {
        Ok(DynamicObject::new(
            "AnotherWrittenObject",
            "summary",
            "another object",
            vec![
                DynamicField::new("value", "value", self.value.into()),
                DynamicField::new("enabled", "enabled", self.enabled.into()),
            ],
        ))
    }
}

impl FromDynamicObject for CustomEncodedObject {
    fn from_dynamic_object(object: &DynamicObject) -> Result<Self, Error> {
        Ok(Self {
            count: object.get("count")?,
            label: object.get("label")?,
        })
    }
}

impl FromDynamicObject for WrittenTreeObject {
    fn from_dynamic_object(object: &DynamicObject) -> Result<Self, Error> {
        Ok(Self {
            pt: object.get("pt")?,
            eta: object.get("eta")?,
            coords: object.get_array("coords")?,
            label: object.get("label")?,
        })
    }
}

impl ToDynamicObject for WrittenTreeObject {
    fn to_dynamic_object(&self) -> Result<DynamicObject, Error> {
        Ok(DynamicObject::new(
            "WrittenTreeObject",
            "FinalState",
            "tree object",
            vec![
                DynamicField::new("pt", "pt", self.pt.into()),
                DynamicField::new("eta", "eta", self.eta.into()),
                DynamicField::new(
                    "coords",
                    "coords",
                    vec![self.coords[0].into(), self.coords[1].into()].into(),
                ),
                DynamicField::new("label", "label", self.label.clone().into()),
            ],
        ))
    }
}

impl FromDynamicObject for WrittenVectorObject {
    fn from_dynamic_object(object: &DynamicObject) -> Result<Self, Error> {
        Ok(Self {
            count: object.get("count")?,
            values: object.get_vec("values")?,
            label: object.get("label")?,
        })
    }
}

impl ToDynamicObject for WrittenVectorObject {
    fn to_dynamic_object(&self) -> Result<DynamicObject, Error> {
        Ok(DynamicObject::new(
            "WrittenVectorObject",
            "vector_object",
            "vector object",
            vec![
                DynamicField::new("count", "count", self.count.into()),
                DynamicField::new(
                    "values",
                    "values",
                    DynamicValue::stl_vector(
                        self.values
                            .iter()
                            .copied()
                            .map(DynamicValue::from)
                            .collect(),
                    ),
                ),
                DynamicField::new("label", "label", self.label.clone().into()),
            ],
        ))
    }
}

impl FromDynamicObject for WrittenStringVectorObject {
    fn from_dynamic_object(object: &DynamicObject) -> Result<Self, Error> {
        Ok(Self {
            count: object.get("count")?,
            labels: object.get_vec("labels")?,
            title: object.get("title")?,
        })
    }
}

impl ToDynamicObject for WrittenStringVectorObject {
    fn to_dynamic_object(&self) -> Result<DynamicObject, Error> {
        Ok(DynamicObject::new(
            "WrittenStringVectorObject",
            "string_vector_object",
            "string vector object",
            vec![
                DynamicField::new("count", "count", self.count.into()),
                DynamicField::new(
                    "labels",
                    "labels",
                    DynamicValue::stl_vector(
                        self.labels
                            .iter()
                            .cloned()
                            .map(DynamicValue::from)
                            .collect(),
                    ),
                ),
                DynamicField::new("title", "title", self.title.clone().into()),
            ],
        ))
    }
}

impl FromDynamicObject for WrittenVectorPoint {
    fn from_dynamic_object(object: &DynamicObject) -> Result<Self, Error> {
        Ok(Self {
            x: object.get("x")?,
            y: object.get("y")?,
        })
    }
}

impl ToDynamicObject for WrittenVectorPoint {
    fn to_dynamic_object(&self) -> Result<DynamicObject, Error> {
        Ok(DynamicObject::new(
            "WrittenVectorPoint",
            "point",
            "vector point",
            vec![
                DynamicField::new("x", "x", self.x.into()),
                DynamicField::new("y", "y", self.y.into()),
            ],
        ))
    }
}

impl FromDynamicObject for WrittenObjectVectorObject {
    fn from_dynamic_object(object: &DynamicObject) -> Result<Self, Error> {
        let values = match object.field("items").map(|field| field.value()) {
            Some(DynamicValue::Array(values) | DynamicValue::Vector(values)) => values.as_slice(),
            _ => {
                return Err(Error::SchemaMismatch {
                    expected: froot::ExpectedType::Description("Vec<dynamic object>".to_owned()),
                    found: froot::FoundType::Description("non-array field".to_owned()),
                    context: Box::new(froot::ErrorContext::default()),
                });
            }
        };

        let items = values
            .iter()
            .map(|value| {
                let point = value.as_object().ok_or_else(|| Error::SchemaMismatch {
                    expected: froot::ExpectedType::Description("dynamic object".to_owned()),
                    found: froot::FoundType::Description("non-object field".to_owned()),
                    context: Box::new(froot::ErrorContext::default()),
                })?;
                point.cast::<WrittenVectorPoint>()
            })
            .collect::<Result<Vec<_>, _>>()?;

        Ok(Self {
            count: object.get("count")?,
            items,
            label: object.get("label")?,
        })
    }
}

impl ToDynamicObject for WrittenObjectVectorObject {
    fn to_dynamic_object(&self) -> Result<DynamicObject, Error> {
        let items = self
            .items
            .iter()
            .map(|point| point.to_dynamic_object().map(DynamicValue::from))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(DynamicObject::new(
            "WrittenObjectVectorObject",
            "object_vector_object",
            "object vector object",
            vec![
                DynamicField::new("count", "count", self.count.into()),
                DynamicField::new("items", "items", DynamicValue::stl_vector(items)),
                DynamicField::new("label", "label", self.label.clone().into()),
            ],
        ))
    }
}

impl FromDynamicObject for WrittenTreeClone {
    fn from_dynamic_object(object: &DynamicObject) -> Result<Self, Error> {
        Ok(Self {
            count: object.get("count")?,
            weight: object.get("weight")?,
            label: object.get("label")?,
        })
    }
}

impl ToDynamicObject for WrittenTreeClone {
    fn to_dynamic_object(&self) -> Result<DynamicObject, Error> {
        Ok(DynamicObject::new(
            "WrittenTreeClone",
            "item",
            "clone object",
            vec![
                DynamicField::new("count", "count", self.count.into()),
                DynamicField::new("weight", "weight", self.weight.into()),
                DynamicField::new("label", "label", self.label.clone().into()),
            ],
        ))
    }
}

impl ToDynamicObject for CustomEncodedObject {
    fn to_dynamic_object(&self) -> Result<DynamicObject, Error> {
        Ok(DynamicObject::new(
            "CustomEncodedObject",
            "custom",
            "custom encoded object",
            vec![
                DynamicField::new("count", "count", self.count.into()),
                DynamicField::new("label", "label", self.label.clone().into()),
            ],
        ))
    }
}

impl FromDynamicObject for WrittenObject {
    fn from_dynamic_object(object: &DynamicObject) -> Result<Self, Error> {
        Ok(Self {
            count: object.get("count")?,
            label: object.get("label")?,
            coords: object.get_array("coords")?,
            nested: object.get_object("nested")?.cast()?,
        })
    }
}

impl ToDynamicObject for WrittenObject {
    fn to_dynamic_object(&self) -> Result<DynamicObject, Error> {
        let nested = self.nested.to_dynamic_object()?;
        Ok(DynamicObject::new(
            "WrittenObject",
            "event",
            "demo object",
            vec![
                DynamicField::new("count", "count", self.count.into()),
                DynamicField::new("label", "label", self.label.clone().into()),
                DynamicField::new(
                    "coords",
                    "coords",
                    vec![
                        self.coords[0].into(),
                        self.coords[1].into(),
                        self.coords[2].into(),
                    ]
                    .into(),
                ),
                DynamicField::new("nested", "nested", nested.into()),
            ],
        ))
    }
}

fn written_nested_streamer(version: i32, checksum: u32) -> StreamerInfo {
    StreamerInfo::new(
        "WrittenNestedObject",
        version,
        checksum,
        vec![
            StreamerElement::new(
                "TStreamerBasicType",
                "ratio",
                "ratio",
                8,
                "Double_t",
                8,
                0,
                0,
                [0; 5],
                StreamerElementKind::BasicType,
            ),
            StreamerElement::new(
                "TStreamerString",
                "name",
                "name",
                65,
                "TString",
                24,
                0,
                0,
                [0; 5],
                StreamerElementKind::String,
            ),
        ],
    )
}

fn written_object_streamer(version: i32, checksum: u32) -> StreamerInfo {
    StreamerInfo::new(
        "WrittenObject",
        version,
        checksum,
        vec![
            StreamerElement::new(
                "TStreamerBasicType",
                "count",
                "count",
                3,
                "Int_t",
                4,
                0,
                0,
                [0; 5],
                StreamerElementKind::BasicType,
            ),
            StreamerElement::new(
                "TStreamerString",
                "label",
                "label",
                65,
                "TString",
                24,
                0,
                0,
                [0; 5],
                StreamerElementKind::String,
            ),
            StreamerElement::new(
                "TStreamerBasicType",
                "coords",
                "coords",
                28,
                "Double_t",
                24,
                3,
                1,
                [3, 0, 0, 0, 0],
                StreamerElementKind::BasicType,
            ),
            StreamerElement::new(
                "TStreamerObject",
                "nested",
                "nested",
                61,
                "WrittenNestedObject",
                0,
                0,
                0,
                [0; 5],
                StreamerElementKind::Object,
            ),
        ],
    )
}

fn custom_encoded_object_streamer(version: i32, checksum: u32) -> StreamerInfo {
    StreamerInfo::new(
        "CustomEncodedObject",
        version,
        checksum,
        vec![
            StreamerElement::new(
                "TStreamerBasicType",
                "count",
                "count",
                3,
                "Int_t",
                4,
                0,
                0,
                [0; 5],
                StreamerElementKind::BasicType,
            ),
            StreamerElement::new(
                "TStreamerString",
                "label",
                "label",
                65,
                "TString",
                24,
                0,
                0,
                [0; 5],
                StreamerElementKind::String,
            ),
        ],
    )
}

struct CustomEncodedObjectEncoder;

impl RootObjectEncoder for CustomEncodedObjectEncoder {
    fn class_name(&self) -> &str {
        "CustomEncodedObject"
    }

    fn class_version(&self) -> i16 {
        5
    }

    fn encode_object(&self, object: &DynamicObject) -> Result<Vec<u8>, Error> {
        let label = object.get::<String>("label")?;
        let count = object.get::<i32>("count")?;
        let mut payload = Vec::new();
        append_test_tstring(&mut payload, label.as_bytes());
        payload.extend_from_slice(&count.to_be_bytes());
        Ok(payload)
    }
}

struct DuplicateCustomEncodedObjectEncoder;

impl RootObjectEncoder for DuplicateCustomEncodedObjectEncoder {
    fn class_name(&self) -> &str {
        "CustomEncodedObject"
    }

    fn class_version(&self) -> i16 {
        5
    }

    fn encode_object(&self, object: &DynamicObject) -> Result<Vec<u8>, Error> {
        CustomEncodedObjectEncoder.encode_object(object)
    }
}

struct OtherVersionCustomEncodedObjectEncoder;

impl RootObjectEncoder for OtherVersionCustomEncodedObjectEncoder {
    fn class_name(&self) -> &str {
        "CustomEncodedObject"
    }

    fn class_version(&self) -> i16 {
        7
    }

    fn encode_object(&self, object: &DynamicObject) -> Result<Vec<u8>, Error> {
        CustomEncodedObjectEncoder.encode_object(object)
    }
}

struct CustomEncodedObjectDecoder;

impl RootObjectDecoder for CustomEncodedObjectDecoder {
    fn class_name(&self) -> &str {
        "CustomEncodedObject"
    }

    fn class_version(&self) -> i16 {
        5
    }

    fn decode_object(
        &self,
        payload: &[u8],
        name: &str,
        title: &str,
        _offset: u64,
    ) -> Result<DynamicObject, Error> {
        let (label, consumed) = read_test_tstring(payload)?;
        let count_bytes =
            payload
                .get(consumed..consumed + 4)
                .ok_or_else(|| Error::Unsupported {
                    kind: froot::UnsupportedKind::Feature {
                        name: "custom test decoder truncated payload",
                    },
                    context: Box::default(),
                })?;
        let count = i32::from_be_bytes(count_bytes.try_into().expect("exact length"));
        Ok(DynamicObject::new(
            "CustomEncodedObject",
            name,
            title,
            vec![
                DynamicField::new("count", "count", count.into()),
                DynamicField::new("label", "label", label.into()),
            ],
        ))
    }
}

fn append_test_tstring(buffer: &mut Vec<u8>, bytes: &[u8]) {
    let len = u8::try_from(bytes.len()).unwrap_or(u8::MAX);
    buffer.push(len);
    buffer.extend_from_slice(bytes);
}

fn read_test_tstring(payload: &[u8]) -> Result<(String, usize), Error> {
    let len = *payload.first().ok_or_else(|| Error::Unsupported {
        kind: froot::UnsupportedKind::Feature {
            name: "custom test decoder missing string length",
        },
        context: Box::default(),
    })? as usize;
    let end = 1 + len;
    let bytes = payload.get(1..end).ok_or_else(|| Error::Unsupported {
        kind: froot::UnsupportedKind::Feature {
            name: "custom test decoder truncated string",
        },
        context: Box::default(),
    })?;
    let string = String::from_utf8(bytes.to_vec()).map_err(|_| Error::Unsupported {
        kind: froot::UnsupportedKind::Feature {
            name: "custom test decoder invalid UTF-8",
        },
        context: Box::default(),
    })?;
    Ok((string, end))
}

#[test]
fn creates_empty_root_file_that_reopens_cleanly() {
    let path = output_path("empty-write");
    remove_if_exists(&path);

    let file = File::create(&path).unwrap();
    assert_eq!(file.path(), Some(path.as_path()));
    assert_eq!(fs::metadata(&path).unwrap().len(), 0);
    assert_eq!(file.keys().unwrap().len(), 0);
    assert_eq!(file.root_dir().unwrap().keys().unwrap().len(), 0);
    assert!(fs::metadata(&path).unwrap().len() >= 100);
    file.close().unwrap();

    let reopened = File::open(&path).unwrap();
    assert_eq!(reopened.path(), Some(path.as_path()));
    assert_eq!(reopened.keys().unwrap().len(), 0);
    assert_eq!(reopened.root_dir().unwrap().keys().unwrap().len(), 0);

    remove_if_exists(&path);
}

#[test]
fn create_truncates_existing_non_root_contents() {
    let path = output_path("truncate-write");
    remove_if_exists(&path);

    fs::write(&path, b"not a root file").unwrap();
    assert!(File::open(&path).is_err());

    let file = File::create(&path).unwrap();
    assert_eq!(fs::metadata(&path).unwrap().len(), 0);
    assert_eq!(file.keys().unwrap().len(), 0);
    file.close().unwrap();

    let reopened = File::open(&path).unwrap();
    assert_eq!(reopened.keys().unwrap().len(), 0);
    assert!(fs::metadata(&path).unwrap().len() >= 100);

    remove_if_exists(&path);
}

#[test]
fn drop_keeps_empty_created_file_usable() {
    let path = output_path("drop-write");
    remove_if_exists(&path);

    {
        let file = File::create(&path).unwrap();
        assert_eq!(fs::metadata(&path).unwrap().len(), 0);
        assert_eq!(file.keys().unwrap().len(), 0);
    }

    let reopened = File::open(&path).unwrap();
    assert_eq!(reopened.keys().unwrap().len(), 0);
    assert_eq!(reopened.root_dir().unwrap().keys().unwrap().len(), 0);

    remove_if_exists(&path);
}

#[test]
fn close_finalizes_pending_empty_file_without_reads() {
    let path = output_path("close-write");
    remove_if_exists(&path);

    let file = File::create(&path).unwrap();
    assert_eq!(fs::metadata(&path).unwrap().len(), 0);
    file.close().unwrap();

    assert!(fs::metadata(&path).unwrap().len() >= 100);

    let reopened = File::open(&path).unwrap();
    assert_eq!(reopened.keys().unwrap().len(), 0);

    remove_if_exists(&path);
}

#[test]
fn writes_flat_tree_that_reopens_through_froot() {
    let path = output_path("tree-write");
    remove_if_exists(&path);

    let mut file = File::create(&path).unwrap();
    {
        let mut tree = file.writer::<froot::Tree>("Events").unwrap();
        tree.branch::<i32>("run").unwrap();
        tree.branch::<f64>("px").unwrap();
        tree.branch::<[f32; 2]>("cov").unwrap();

        tree.write_entry((&1_i32, &1.5_f64, &[1.0_f32, 0.0]))
            .unwrap();
        tree.write_entry((&2_i32, &2.5_f64, &[2.0_f32, 0.5]))
            .unwrap();
        tree.write_entry((&3_i32, &3.5_f64, &[3.0_f32, 1.0]))
            .unwrap();
    }
    file.close().unwrap();

    let reopened = File::open(&path).unwrap();
    let tree = reopened.read::<froot::Tree>("Events").unwrap();
    assert_eq!(tree.entry_count(), 3);

    let runs = tree
        .branch("run")
        .unwrap()
        .iter::<i32>()
        .unwrap()
        .collect::<froot::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(runs, vec![1, 2, 3]);

    let px = tree
        .branch("px")
        .unwrap()
        .iter::<f64>()
        .unwrap()
        .collect::<froot::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(px, vec![1.5, 2.5, 3.5]);

    let cov = tree
        .branch("cov")
        .unwrap()
        .iter::<[f32; 2]>()
        .unwrap()
        .collect::<froot::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(cov, vec![[1.0, 0.0], [2.0, 0.5], [3.0, 1.0]]);

    remove_if_exists(&path);
}

#[test]
fn writes_object_branch_tree_that_reopens_through_froot() {
    let path = output_path("tree-object-branch-write");
    remove_if_exists(&path);

    let first = WrittenTreeObject {
        pt: 10.5,
        eta: -0.25,
        coords: [1.0, 2.0],
        label: "first".to_owned(),
    };
    let second = WrittenTreeObject {
        pt: 20.5,
        eta: 0.75,
        coords: [3.0, 4.0],
        label: "second".to_owned(),
    };

    let mut file = File::create(&path).unwrap();
    {
        let mut tree = file.writer::<froot::Tree>("Events").unwrap();
        tree.branch::<i32>("event").unwrap();
        tree.branch_object("FinalState", &first).unwrap();
        tree.write_entry((&1_i32, &first)).unwrap();
        tree.write_entry((&2_i32, &second)).unwrap();
    }
    file.close().unwrap();

    let reopened = File::open(&path).unwrap();
    let tree = reopened.read::<froot::Tree>("Events").unwrap();
    assert_eq!(tree.entry_count(), 2);

    let events = tree
        .branch("event")
        .unwrap()
        .iter::<i32>()
        .unwrap()
        .collect::<froot::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(events, vec![1, 2]);

    let objects = tree
        .branch("FinalState")
        .unwrap()
        .iter_cast::<WrittenTreeObject>()
        .unwrap()
        .collect::<froot::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(objects, vec![first, second]);

    if !maybe_keep_output(&path, "FROOT_KEEP_WRITTEN_OBJECT_TREE_PATH") {
        remove_if_exists(&path);
    }
}

#[test]
fn writes_object_branch_tree_with_stl_vector_field() {
    let path = output_path("tree-object-branch-write-stl-vector");
    remove_if_exists(&path);

    let first = WrittenVectorObject {
        count: 2,
        values: vec![1, 2],
        label: "first".to_owned(),
    };
    let second = WrittenVectorObject {
        count: 3,
        values: vec![3, 4, 5],
        label: "second".to_owned(),
    };

    let mut file = File::create(&path).unwrap();
    {
        let mut tree = file.writer::<froot::Tree>("Events").unwrap();
        tree.branch::<i32>("event").unwrap();
        tree.branch_object("FinalState", &first).unwrap();
        tree.write_entry((&1_i32, &first)).unwrap();
        tree.write_entry((&2_i32, &second)).unwrap();
    }
    file.close().unwrap();

    let reopened = File::open(&path).unwrap();
    let tree = reopened.read::<froot::Tree>("Events").unwrap();
    let objects = tree
        .branch("FinalState")
        .unwrap()
        .iter_cast::<WrittenVectorObject>()
        .unwrap()
        .collect::<froot::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(objects, vec![first, second]);

    if !maybe_keep_output(&path, "FROOT_KEEP_WRITTEN_STL_OBJECT_TREE_PATH") {
        remove_if_exists(&path);
    }
}

#[test]
fn writes_object_branch_tree_with_tstring_vector_field() {
    let path = output_path("tree-object-branch-write-tstring-vector");
    remove_if_exists(&path);

    let first = WrittenStringVectorObject {
        count: 2,
        labels: vec!["alpha".to_owned(), "beta".to_owned()],
        title: "first".to_owned(),
    };
    let second = WrittenStringVectorObject {
        count: 3,
        labels: vec!["gamma".to_owned(), "delta".to_owned(), "epsilon".to_owned()],
        title: "second".to_owned(),
    };

    let mut file = File::create(&path).unwrap();
    {
        let mut tree = file.writer::<froot::Tree>("Events").unwrap();
        tree.branch::<i32>("event").unwrap();
        tree.branch_object("FinalState", &first).unwrap();
        tree.write_entry((&1_i32, &first)).unwrap();
        tree.write_entry((&2_i32, &second)).unwrap();
    }
    file.close().unwrap();

    let reopened = File::open(&path).unwrap();
    let tree = reopened.read::<froot::Tree>("Events").unwrap();
    let objects = tree
        .branch("FinalState")
        .unwrap()
        .iter_cast::<WrittenStringVectorObject>()
        .unwrap()
        .collect::<froot::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(objects, vec![first, second]);

    if !maybe_keep_output(&path, "FROOT_KEEP_WRITTEN_TSTRING_VECTOR_OBJECT_TREE_PATH") {
        remove_if_exists(&path);
    }
}

#[test]
fn writes_object_branch_tree_with_object_vector_field() {
    let path = output_path("tree-object-branch-write-object-vector");
    remove_if_exists(&path);

    let first = WrittenObjectVectorObject {
        count: 2,
        items: vec![
            WrittenVectorPoint { x: 1.0, y: 2.0 },
            WrittenVectorPoint { x: 3.0, y: 5.0 },
        ],
        label: "first".to_owned(),
    };
    let second = WrittenObjectVectorObject {
        count: 1,
        items: vec![WrittenVectorPoint { x: 8.0, y: 13.0 }],
        label: "second".to_owned(),
    };

    let mut file = File::create(&path).unwrap();
    {
        let mut tree = file.writer::<froot::Tree>("Events").unwrap();
        tree.branch::<i32>("event").unwrap();
        tree.branch_object("FinalState", &first).unwrap();
        tree.write_entry((&1_i32, &first)).unwrap();
        tree.write_entry((&2_i32, &second)).unwrap();
    }
    file.close().unwrap();

    let reopened = File::open(&path).unwrap();
    let tree = reopened.read::<froot::Tree>("Events").unwrap();
    let objects = tree
        .branch("FinalState")
        .unwrap()
        .iter_cast::<WrittenObjectVectorObject>()
        .unwrap()
        .collect::<froot::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(objects, vec![first, second]);

    if !maybe_keep_output(&path, "FROOT_KEEP_WRITTEN_OBJECT_VECTOR_OBJECT_TREE_PATH") {
        remove_if_exists(&path);
    }
}

#[test]
fn writes_object_branch_tree_with_registered_encoder() {
    let path = output_path("tree-object-branch-write-custom-encoder");
    remove_if_exists(&path);

    let first = CustomEncodedObject {
        count: 17,
        label: "custom".to_owned(),
    };
    let second = CustomEncodedObject {
        count: 23,
        label: "branch".to_owned(),
    };

    let mut file = File::create(&path).unwrap();
    file.register_streamer(custom_encoded_object_streamer(5, 5_005));
    file.register_encoder(CustomEncodedObjectEncoder);
    {
        let mut tree = file.writer::<froot::Tree>("Events").unwrap();
        tree.branch::<i32>("event").unwrap();
        tree.branch_object("FinalState", &first).unwrap();
        tree.write_entry((&1_i32, &first)).unwrap();
        tree.write_entry((&2_i32, &second)).unwrap();
    }
    file.close().unwrap();

    let reopened = File::open(&path).unwrap();
    reopened.register_decoder(CustomEncodedObjectDecoder);
    let tree = reopened.read::<froot::Tree>("Events").unwrap();
    let decoded = tree
        .branch("FinalState")
        .unwrap()
        .iter_cast::<CustomEncodedObject>()
        .unwrap()
        .collect::<froot::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(decoded, vec![first, second]);

    remove_if_exists(&path);
}

#[test]
fn custom_encoder_requires_matching_streamer_schema_for_object_branches() {
    let path = output_path("tree-object-branch-write-custom-encoder-missing-streamer");
    remove_if_exists(&path);

    let value = CustomEncodedObject {
        count: 17,
        label: "custom".to_owned(),
    };

    let mut file = File::create(&path).unwrap();
    file.register_encoder(CustomEncodedObjectEncoder);
    {
        let mut tree = file.writer::<froot::Tree>("Events").unwrap();
        tree.branch_object("FinalState", &value).unwrap();
        tree.write_entry((&value,)).unwrap();
    }
    let error = file.close().unwrap_err();
    match error {
        Error::Unsupported { kind, context } => {
            assert_eq!(
                kind,
                UnsupportedKind::CustomEncoderMissingStreamer {
                    class_name: "CustomEncodedObject".to_owned(),
                }
            );
            assert_eq!(context.class_name.as_deref(), Some("CustomEncodedObject"));
            assert_eq!(context.branch_path.as_deref(), Some("Events/FinalState"));
        }
        other => panic!("unexpected error: {other:?}"),
    }

    remove_if_exists(&path);
}

#[test]
fn custom_encoder_reports_version_mismatch_for_object_branches() {
    let path = output_path("tree-object-branch-write-custom-encoder-version-mismatch");
    remove_if_exists(&path);

    let value = CustomEncodedObject {
        count: 17,
        label: "custom".to_owned(),
    };

    let mut file = File::create(&path).unwrap();
    file.register_streamer(custom_encoded_object_streamer(5, 5_005));
    file.register_encoder(OtherVersionCustomEncodedObjectEncoder);
    {
        let mut tree = file.writer::<froot::Tree>("Events").unwrap();
        tree.branch_object("FinalState", &value).unwrap();
        tree.write_entry((&value,)).unwrap();
    }
    let error = file.close().unwrap_err();
    match error {
        Error::Unsupported { kind, context } => {
            assert_eq!(
                kind,
                UnsupportedKind::CustomEncoderVersionMissing {
                    class_name: "CustomEncodedObject".to_owned(),
                    version: 5,
                    available_versions: vec![7],
                }
            );
            assert_eq!(context.class_name.as_deref(), Some("CustomEncodedObject"));
            assert_eq!(context.class_version, Some(5));
            assert_eq!(context.branch_path.as_deref(), Some("Events/FinalState"));
        }
        other => panic!("unexpected error: {other:?}"),
    }

    remove_if_exists(&path);
}

#[test]
fn custom_encoder_reports_duplicate_registrations_for_object_branches() {
    let path = output_path("tree-object-branch-write-custom-encoder-duplicate");
    remove_if_exists(&path);

    let value = CustomEncodedObject {
        count: 17,
        label: "custom".to_owned(),
    };

    let mut file = File::create(&path).unwrap();
    file.register_streamer(custom_encoded_object_streamer(5, 5_005));
    file.register_encoder(CustomEncodedObjectEncoder);
    file.register_encoder(DuplicateCustomEncodedObjectEncoder);
    {
        let mut tree = file.writer::<froot::Tree>("Events").unwrap();
        tree.branch_object("FinalState", &value).unwrap();
        tree.write_entry((&value,)).unwrap();
    }
    let error = file.close().unwrap_err();
    match error {
        Error::Unsupported { kind, context } => {
            assert_eq!(
                kind,
                UnsupportedKind::DuplicateCustomEncoder {
                    class_name: "CustomEncodedObject".to_owned(),
                    version: 5,
                }
            );
            assert_eq!(context.class_name.as_deref(), Some("CustomEncodedObject"));
            assert_eq!(context.class_version, Some(5));
            assert_eq!(context.branch_path.as_deref(), Some("Events/FinalState"));
        }
        other => panic!("unexpected error: {other:?}"),
    }

    remove_if_exists(&path);
}

#[test]
fn writes_clones_branch_tree_that_reopens_through_froot() {
    let path = output_path("tree-clones-branch-write");
    remove_if_exists(&path);

    let prototype = WrittenTreeClone {
        count: 0,
        weight: 0.0,
        label: String::new(),
    };
    let first = vec![
        WrittenTreeClone {
            count: 1,
            weight: 1.5,
            label: "one".to_owned(),
        },
        WrittenTreeClone {
            count: 2,
            weight: 2.5,
            label: "two".to_owned(),
        },
    ];
    let second = vec![WrittenTreeClone {
        count: 3,
        weight: 3.5,
        label: "three".to_owned(),
    }];

    let mut file = File::create(&path).unwrap();
    {
        let mut tree = file.writer::<froot::Tree>("Events").unwrap();
        tree.branch::<i32>("event").unwrap();
        tree.branch_clones("clones", &prototype).unwrap();
        tree.write_entry((&1_i32, first.as_slice())).unwrap();
        tree.write_entry((&2_i32, second.as_slice())).unwrap();
    }
    file.close().unwrap();

    let reopened = File::open(&path).unwrap();
    let clones_streamer = reopened
        .streamers()
        .unwrap()
        .into_iter()
        .find(|streamer| streamer.class_name() == "WrittenTreeClone")
        .unwrap();
    assert_eq!(clones_streamer.version(), 1);
    assert_ne!(clones_streamer.checksum(), 0);
    assert_eq!(clones_streamer.elements()[0].name(), "TObject");
    let tree = reopened.read::<froot::Tree>("Events").unwrap();
    assert_eq!(tree.entry_count(), 2);

    let clones = tree
        .branch("clones")
        .unwrap()
        .iter_cast_clones::<WrittenTreeClone>()
        .unwrap()
        .collect::<froot::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(clones, vec![first.clone(), second.clone()]);

    if !maybe_keep_output(&path, "FROOT_KEEP_WRITTEN_CLONES_TREE_PATH") {
        remove_if_exists(&path);
    }
}

#[test]
fn writes_clones_branch_tree_with_registered_encoder() {
    let path = output_path("tree-clones-branch-write-custom-encoder");
    remove_if_exists(&path);

    let prototype = CustomEncodedObject {
        count: 0,
        label: String::new(),
    };
    let first = vec![
        CustomEncodedObject {
            count: 17,
            label: "custom".to_owned(),
        },
        CustomEncodedObject {
            count: 23,
            label: "branch".to_owned(),
        },
    ];
    let second = vec![CustomEncodedObject {
        count: 31,
        label: "clones".to_owned(),
    }];

    let mut file = File::create(&path).unwrap();
    file.register_streamer(custom_encoded_object_streamer(5, 5_005));
    file.register_encoder(CustomEncodedObjectEncoder);
    {
        let mut tree = file.writer::<froot::Tree>("Events").unwrap();
        tree.branch::<i32>("event").unwrap();
        tree.branch_clones("clones", &prototype).unwrap();
        tree.write_entry((&1_i32, first.as_slice())).unwrap();
        tree.write_entry((&2_i32, second.as_slice())).unwrap();
    }
    file.close().unwrap();

    let reopened = File::open(&path).unwrap();
    reopened.register_decoder(CustomEncodedObjectDecoder);
    let tree = reopened.read::<froot::Tree>("Events").unwrap();
    let clones = tree
        .branch("clones")
        .unwrap()
        .iter_cast_clones::<CustomEncodedObject>()
        .unwrap()
        .collect::<froot::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(clones, vec![first, second]);

    remove_if_exists(&path);
}

#[test]
fn custom_encoder_requires_matching_streamer_schema_for_clones_branches() {
    let path = output_path("tree-clones-branch-write-custom-encoder-missing-streamer");
    remove_if_exists(&path);

    let prototype = CustomEncodedObject {
        count: 0,
        label: String::new(),
    };
    let values = vec![CustomEncodedObject {
        count: 17,
        label: "custom".to_owned(),
    }];

    let mut file = File::create(&path).unwrap();
    file.register_encoder(CustomEncodedObjectEncoder);
    {
        let mut tree = file.writer::<froot::Tree>("Events").unwrap();
        tree.branch_clones("clones", &prototype).unwrap();
        tree.write_entry((values.as_slice(),)).unwrap();
    }
    let error = file.close().unwrap_err();
    match error {
        Error::Unsupported { kind, context } => {
            assert_eq!(
                kind,
                UnsupportedKind::CustomEncoderVersionMissing {
                    class_name: "CustomEncodedObject".to_owned(),
                    version: 1,
                    available_versions: vec![5],
                },
            );
            assert_eq!(context.class_name.as_deref(), Some("CustomEncodedObject"));
            assert_eq!(context.class_version, Some(1));
            assert_eq!(context.branch_path.as_deref(), Some("Events/clones"));
        }
        other => panic!("unexpected error: {other:?}"),
    }

    remove_if_exists(&path);
}

#[test]
fn custom_encoder_reports_version_mismatch_for_clones_branches() {
    let path = output_path("tree-clones-branch-write-custom-encoder-version-mismatch");
    remove_if_exists(&path);

    let prototype = CustomEncodedObject {
        count: 0,
        label: String::new(),
    };
    let values = vec![CustomEncodedObject {
        count: 17,
        label: "custom".to_owned(),
    }];

    let mut file = File::create(&path).unwrap();
    file.register_streamer(custom_encoded_object_streamer(5, 5_005));
    file.register_encoder(OtherVersionCustomEncodedObjectEncoder);
    {
        let mut tree = file.writer::<froot::Tree>("Events").unwrap();
        tree.branch_clones("clones", &prototype).unwrap();
        tree.write_entry((values.as_slice(),)).unwrap();
    }
    let error = file.close().unwrap_err();
    match error {
        Error::Unsupported { kind, context } => {
            assert_eq!(
                kind,
                UnsupportedKind::CustomEncoderVersionMissing {
                    class_name: "CustomEncodedObject".to_owned(),
                    version: 5,
                    available_versions: vec![7],
                }
            );
            assert_eq!(context.class_name.as_deref(), Some("CustomEncodedObject"));
            assert_eq!(context.class_version, Some(5));
            assert_eq!(context.branch_path.as_deref(), Some("Events/clones"));
        }
        other => panic!("unexpected error: {other:?}"),
    }

    remove_if_exists(&path);
}

#[test]
fn custom_encoder_reports_duplicate_registrations_for_clones_branches() {
    let path = output_path("tree-clones-branch-write-custom-encoder-duplicate");
    remove_if_exists(&path);

    let prototype = CustomEncodedObject {
        count: 0,
        label: String::new(),
    };
    let values = vec![CustomEncodedObject {
        count: 17,
        label: "custom".to_owned(),
    }];

    let mut file = File::create(&path).unwrap();
    file.register_streamer(custom_encoded_object_streamer(5, 5_005));
    file.register_encoder(CustomEncodedObjectEncoder);
    file.register_encoder(DuplicateCustomEncodedObjectEncoder);
    {
        let mut tree = file.writer::<froot::Tree>("Events").unwrap();
        tree.branch_clones("clones", &prototype).unwrap();
        tree.write_entry((values.as_slice(),)).unwrap();
    }
    let error = file.close().unwrap_err();
    match error {
        Error::Unsupported { kind, context } => {
            assert_eq!(
                kind,
                UnsupportedKind::DuplicateCustomEncoder {
                    class_name: "CustomEncodedObject".to_owned(),
                    version: 5,
                }
            );
            assert_eq!(context.class_name.as_deref(), Some("CustomEncodedObject"));
            assert_eq!(context.class_version, Some(5));
            assert_eq!(context.branch_path.as_deref(), Some("Events/clones"));
        }
        other => panic!("unexpected error: {other:?}"),
    }

    remove_if_exists(&path);
}

#[test]
fn writes_tstring_branch_tree_that_reopens_through_froot() {
    let path = output_path("tree-tstring-write");
    remove_if_exists(&path);

    let values = vec![
        String::new(),
        "alpha".to_owned(),
        "L".repeat(300),
        "omega value".to_owned(),
    ];

    let mut file = File::create(&path).unwrap();
    {
        let mut tree = file.writer::<froot::Tree>("Events").unwrap();
        tree.branch::<i32>("id").unwrap();
        tree.branch_string("label").unwrap();
        for (index, value) in values.iter().enumerate() {
            tree.write_entry((&(index as i32), value)).unwrap();
        }
    }
    file.close().unwrap();

    let reopened = File::open(&path).unwrap();
    let tree = reopened.read::<froot::Tree>("Events").unwrap();
    let branch = tree.branch("label").unwrap();
    assert_eq!(branch.class_name(), "TBranchElement");
    assert_eq!(branch.leaf_class_name(), "TLeafElement");
    assert_eq!(branch.type_name(), "TString");

    let read = branch
        .iter::<String>()
        .unwrap()
        .collect::<froot::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(read, values);

    if !maybe_keep_output(&path, "FROOT_KEEP_WRITTEN_TSTRING_TREE_PATH") {
        remove_if_exists(&path);
    }
}

#[test]
fn writes_jagged_primitive_tree_that_reopens_through_froot() {
    let path = output_path("tree-jagged-write");
    remove_if_exists(&path);

    let values = [
        vec![1.5_f64, 2.5_f64],
        vec![],
        vec![3.5_f64, 4.5_f64, 5.5_f64],
    ];

    let mut file = File::create(&path).unwrap();
    {
        let mut tree = file.writer::<froot::Tree>("Events").unwrap();
        tree.branch_jagged::<f64>("values").unwrap();
        for entry in &values {
            tree.write_entry((jagged(entry.as_slice()),)).unwrap();
        }
    }
    file.close().unwrap();

    let reopened = File::open(&path).unwrap();
    let tree = reopened.read::<froot::Tree>("Events").unwrap();
    let count_values = tree
        .branch("nvalues")
        .unwrap()
        .iter::<i32>()
        .unwrap()
        .collect::<froot::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(count_values, vec![2, 0, 3]);

    let branch = tree.branch("values").unwrap();
    assert_eq!(branch.counter_name(), Some("nvalues"));
    let read_values = branch
        .iter_jagged::<f64>()
        .unwrap()
        .map(|entry| entry.map(|slice| slice.to_vec()))
        .collect::<froot::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(read_values, values);

    if !maybe_keep_output(&path, "FROOT_KEEP_WRITTEN_JAGGED_TREE_PATH") {
        remove_if_exists(&path);
    }
}

#[test]
fn writes_jagged_primitive_tree_with_explicit_count_name() {
    let path = output_path("tree-jagged-write-explicit");
    remove_if_exists(&path);

    let values = [vec![1_i16, 2_i16], vec![3_i16]];

    let mut file = File::create(&path).unwrap();
    {
        let mut tree = file.writer::<froot::Tree>("Events").unwrap();
        tree.branch_jagged_with_count::<i16>("values", "n").unwrap();
        for entry in &values {
            tree.write_entry((jagged(entry.as_slice()),)).unwrap();
        }
    }
    file.close().unwrap();

    let reopened = File::open(&path).unwrap();
    let tree = reopened.read::<froot::Tree>("Events").unwrap();
    assert_eq!(tree.branch("values").unwrap().counter_name(), Some("n"));
    let counts = tree
        .branch("n")
        .unwrap()
        .iter::<i32>()
        .unwrap()
        .collect::<froot::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(counts, vec![2, 1]);

    remove_if_exists(&path);
}

#[test]
fn writes_top_level_dynamic_object_that_reopens_through_froot() {
    let path = output_path("object-write");
    remove_if_exists(&path);

    let mut file = File::create(&path).unwrap();
    let value = WrittenObject {
        count: 7,
        label: "seven".to_owned(),
        coords: [1.5, 2.5, 3.5],
        nested: WrittenNestedObject {
            ratio: 0.25,
            name: "quarter".to_owned(),
        },
    };
    file.write("event", &value).unwrap();
    file.close().unwrap();

    let reopened = File::open(&path).unwrap();
    let object = reopened.read::<froot::Object>("event").unwrap();
    let decoded = object.cast::<WrittenObject>().unwrap();
    assert_eq!(decoded, value);

    let classes: Vec<_> = reopened
        .streamers()
        .unwrap()
        .into_iter()
        .map(|info| (info.class_name().to_owned(), info.version()))
        .collect();
    assert!(classes.contains(&("WrittenObject".to_owned(), 1)));
    assert!(classes.contains(&("WrittenNestedObject".to_owned(), 1)));

    if !maybe_keep_output(&path, "FROOT_KEEP_WRITTEN_OBJECT_PATH") {
        remove_if_exists(&path);
    }
}

#[test]
fn registered_keyed_codecs_roundtrip_through_file_read_and_write() {
    let path = output_path("object-write-registered-keyed-codec");
    remove_if_exists(&path);

    let registry = RootRegistry::new();
    registry.register_keyed_decoder(RegisteredKeyedDecoder);
    registry.register_keyed_encoder(RegisteredKeyedEncoder);

    let mut file = File::create_with_registry(&path, registry.clone()).unwrap();
    let value = RegisteredKeyedObject {
        value: "hello keyed codec".to_owned(),
    };
    file.write("registered", &value).unwrap();
    file.close().unwrap();

    let reopened = File::open_with_registry(&path, registry).unwrap();
    let decoded = reopened
        .read::<RegisteredKeyedObject>("registered")
        .unwrap();
    assert_eq!(decoded, value);

    remove_if_exists(&path);
}

#[test]
fn registered_keyed_builder_codec_roundtrips_through_file_writer() {
    let path = output_path("object-write-registered-keyed-builder-codec");
    remove_if_exists(&path);

    let mut file = File::create(&path).unwrap();
    let value = WrittenObject {
        count: 11,
        label: "builder".to_owned(),
        coords: [4.0, 5.0, 6.0],
        nested: WrittenNestedObject {
            ratio: 0.5,
            name: "half".to_owned(),
        },
    };

    let mut directory = file
        .writer::<RegisteredDirectoryBuilder>("analysis")
        .unwrap();
    directory.write("event", &value).unwrap();
    file.close().unwrap();

    let reopened = File::open(&path).unwrap();
    let decoded = reopened
        .read::<froot::Object>("analysis/event")
        .unwrap()
        .cast::<WrittenObject>()
        .unwrap();
    assert_eq!(decoded, value);

    remove_if_exists(&path);
}

#[test]
fn writes_top_level_dynamic_object_with_stl_vector_field() {
    let path = output_path("object-write-stl-vector");
    remove_if_exists(&path);

    let mut file = File::create(&path).unwrap();
    let value = WrittenVectorObject {
        count: 7,
        values: vec![10, 20, 30],
        label: "seven".to_owned(),
    };
    file.write("vector_object", &value).unwrap();
    file.close().unwrap();

    let reopened = File::open(&path).unwrap();
    let object = reopened.read::<froot::Object>("vector_object").unwrap();
    let decoded = object.cast::<WrittenVectorObject>().unwrap();
    assert_eq!(decoded, value);

    let streamers = reopened.streamers().unwrap();
    let info = streamers
        .iter()
        .find(|info| info.class_name() == "WrittenVectorObject")
        .unwrap();
    let values = info
        .elements()
        .iter()
        .find(|element| element.name() == "values")
        .unwrap();
    assert_eq!(values.class_name(), "TStreamerSTL");

    if !maybe_keep_output(&path, "FROOT_KEEP_WRITTEN_STL_OBJECT_PATH") {
        remove_if_exists(&path);
    }
}

#[test]
fn writes_top_level_dynamic_object_with_tstring_vector_field() {
    let path = output_path("object-write-tstring-vector");
    remove_if_exists(&path);

    let mut file = File::create(&path).unwrap();
    let value = WrittenStringVectorObject {
        count: 7,
        labels: vec!["one".to_owned(), "two".to_owned(), "three".to_owned()],
        title: "demo".to_owned(),
    };
    file.write("string_vector_object", &value).unwrap();
    file.close().unwrap();

    let reopened = File::open(&path).unwrap();
    let object = reopened
        .read::<froot::Object>("string_vector_object")
        .unwrap();
    let decoded = object.cast::<WrittenStringVectorObject>().unwrap();
    assert_eq!(decoded, value);

    let streamers = reopened.streamers().unwrap();
    let info = streamers
        .iter()
        .find(|info| info.class_name() == "WrittenStringVectorObject")
        .unwrap();
    let labels = info
        .elements()
        .iter()
        .find(|element| element.name() == "labels")
        .unwrap();
    assert_eq!(labels.class_name(), "TStreamerSTL");
    assert_eq!(labels.type_name(), "vector<TString>");

    if !maybe_keep_output(&path, "FROOT_KEEP_WRITTEN_TSTRING_VECTOR_OBJECT_PATH") {
        remove_if_exists(&path);
    }
}

#[test]
fn writes_top_level_dynamic_object_with_object_vector_field() {
    let path = output_path("object-write-object-vector");
    remove_if_exists(&path);

    let mut file = File::create(&path).unwrap();
    let value = WrittenObjectVectorObject {
        count: 2,
        items: vec![
            WrittenVectorPoint { x: 1.0, y: 2.0 },
            WrittenVectorPoint { x: 3.0, y: 5.0 },
        ],
        label: "demo".to_owned(),
    };
    file.write("object_vector_object", &value).unwrap();
    file.close().unwrap();

    let reopened = File::open(&path).unwrap();
    let object = reopened
        .read::<froot::Object>("object_vector_object")
        .unwrap();
    let decoded = object.cast::<WrittenObjectVectorObject>().unwrap();
    assert_eq!(decoded, value);

    let streamers = reopened.streamers().unwrap();
    let info = streamers
        .iter()
        .find(|info| info.class_name() == "WrittenObjectVectorObject")
        .unwrap();
    let items = info
        .elements()
        .iter()
        .find(|element| element.name() == "items")
        .unwrap();
    assert_eq!(items.class_name(), "TStreamerSTL");
    assert_eq!(items.type_name(), "vector<WrittenVectorPoint>");
    assert_eq!(items.type_code(), 500);

    if !maybe_keep_output(&path, "FROOT_KEEP_WRITTEN_OBJECT_VECTOR_OBJECT_PATH") {
        remove_if_exists(&path);
    }
}

#[test]
fn writes_top_level_dynamic_object_with_registered_streamers() {
    let path = output_path("object-write-registered");
    remove_if_exists(&path);

    let mut file = File::create(&path).unwrap();
    file.register_streamers([
        written_nested_streamer(7, 7_001),
        written_object_streamer(3, 3_001),
    ]);

    let value = WrittenObject {
        count: 7,
        label: "registered".to_owned(),
        coords: [9.0, 8.0, 7.0],
        nested: WrittenNestedObject {
            ratio: 2.5,
            name: "inner".to_owned(),
        },
    };

    file.write("event", &value).unwrap();
    file.close().unwrap();

    let reopened = File::open(&path).unwrap();
    let object = reopened.read::<froot::Object>("event").unwrap();
    let decoded = object.cast::<WrittenObject>().unwrap();
    assert_eq!(decoded, value);

    let streamers = reopened.streamers().unwrap();
    assert!(
        streamers
            .iter()
            .any(|info| info.class_name() == "WrittenObject"
                && info.version() == 3
                && info.checksum() == 3_001)
    );
    assert!(
        streamers
            .iter()
            .any(|info| info.class_name() == "WrittenNestedObject"
                && info.version() == 7
                && info.checksum() == 7_001)
    );

    remove_if_exists(&path);
}

#[test]
fn creates_with_shared_registry_for_registered_extensions() {
    let path = output_path("object-write-shared-registry");
    remove_if_exists(&path);

    let registry = RootRegistry::new();
    registry.register_streamers([
        written_nested_streamer(7, 7_001),
        written_object_streamer(3, 3_001),
    ]);

    let mut file = File::create_with_registry(&path, registry.clone()).unwrap();
    let value = WrittenObject {
        count: 9,
        label: "shared".to_owned(),
        coords: [4.0, 5.0, 6.0],
        nested: WrittenNestedObject {
            ratio: 1.25,
            name: "inside".to_owned(),
        },
    };

    file.write("event", &value).unwrap();
    file.close().unwrap();

    let reopened = File::open_with_registry(&path, registry).unwrap();
    let decoded = reopened
        .read::<froot::Object>("event")
        .unwrap()
        .cast::<WrittenObject>()
        .unwrap();
    assert_eq!(decoded, value);

    remove_if_exists(&path);
}

#[test]
fn writes_top_level_dynamic_object_with_registered_encoder() {
    let path = output_path("object-write-custom-encoder");
    remove_if_exists(&path);

    let mut file = File::create(&path).unwrap();
    file.register_streamer(custom_encoded_object_streamer(5, 5_005));
    file.register_encoder(CustomEncodedObjectEncoder);

    let value = CustomEncodedObject {
        count: 17,
        label: "custom".to_owned(),
    };

    file.write("custom", &value).unwrap();
    file.close().unwrap();

    let reopened = File::open(&path).unwrap();
    reopened.register_decoder(CustomEncodedObjectDecoder);
    let object = reopened.read::<froot::Object>("custom").unwrap();
    let decoded = object.cast::<CustomEncodedObject>().unwrap();
    assert_eq!(decoded, value);

    let streamers = reopened.streamers().unwrap();
    assert!(
        streamers
            .iter()
            .any(|info| info.class_name() == "CustomEncodedObject"
                && info.version() == 5
                && info.checksum() == 5_005)
    );

    remove_if_exists(&path);
}

#[test]
fn custom_encoder_requires_matching_streamer_schema() {
    let path = output_path("object-write-custom-encoder-missing-streamer");
    remove_if_exists(&path);

    let mut file = File::create(&path).unwrap();
    file.register_encoder(CustomEncodedObjectEncoder);

    let value = CustomEncodedObject {
        count: 17,
        label: "custom".to_owned(),
    };

    file.write("custom", &value).unwrap();
    let error = file.close().unwrap_err();
    match error {
        Error::Unsupported { kind, context } => {
            assert_eq!(
                kind,
                UnsupportedKind::CustomEncoderMissingStreamer {
                    class_name: "CustomEncodedObject".to_owned(),
                }
            );
            assert_eq!(context.class_name.as_deref(), Some("CustomEncodedObject"));
            assert_eq!(context.object_path.as_deref(), Some("custom"));
        }
        other => panic!("unexpected error: {other:?}"),
    }

    remove_if_exists(&path);
}

#[test]
fn custom_encoder_reports_version_mismatch() {
    let path = output_path("object-write-custom-encoder-version-mismatch");
    remove_if_exists(&path);

    let mut file = File::create(&path).unwrap();
    file.register_streamer(custom_encoded_object_streamer(5, 5_005));
    file.register_encoder(OtherVersionCustomEncodedObjectEncoder);

    let value = CustomEncodedObject {
        count: 17,
        label: "custom".to_owned(),
    };

    file.write("custom", &value).unwrap();
    let error = file.close().unwrap_err();
    match error {
        Error::Unsupported { kind, context } => {
            assert_eq!(
                kind,
                UnsupportedKind::CustomEncoderVersionMissing {
                    class_name: "CustomEncodedObject".to_owned(),
                    version: 5,
                    available_versions: vec![7],
                }
            );
            assert_eq!(context.class_name.as_deref(), Some("CustomEncodedObject"));
            assert_eq!(context.class_version, Some(5));
            assert_eq!(context.object_path.as_deref(), Some("custom"));
        }
        other => panic!("unexpected error: {other:?}"),
    }

    remove_if_exists(&path);
}

#[test]
fn custom_encoder_reports_duplicate_registrations() {
    let path = output_path("object-write-custom-encoder-duplicate");
    remove_if_exists(&path);

    let mut file = File::create(&path).unwrap();
    file.register_streamer(custom_encoded_object_streamer(5, 5_005));
    file.register_encoder(CustomEncodedObjectEncoder);
    file.register_encoder(DuplicateCustomEncodedObjectEncoder);

    let value = CustomEncodedObject {
        count: 17,
        label: "custom".to_owned(),
    };

    file.write("custom", &value).unwrap();
    let error = file.close().unwrap_err();
    match error {
        Error::Unsupported { kind, context } => {
            assert_eq!(
                kind,
                UnsupportedKind::DuplicateCustomEncoder {
                    class_name: "CustomEncodedObject".to_owned(),
                    version: 5,
                }
            );
            assert_eq!(context.class_name.as_deref(), Some("CustomEncodedObject"));
            assert_eq!(context.class_version, Some(5));
            assert_eq!(context.object_path.as_deref(), Some("custom"));
        }
        other => panic!("unexpected error: {other:?}"),
    }

    remove_if_exists(&path);
}

#[test]
fn writes_multiple_top_level_dynamic_objects_that_reopen_through_froot() {
    let path = output_path("objects-write");
    remove_if_exists(&path);

    let first = WrittenObject {
        count: 7,
        label: "seven".to_owned(),
        coords: [1.5, 2.5, 3.5],
        nested: WrittenNestedObject {
            ratio: 0.25,
            name: "quarter".to_owned(),
        },
    };
    let second = AnotherWrittenObject {
        value: 42,
        enabled: true,
    };

    let mut file = File::create(&path).unwrap();
    file.write("event", &first).unwrap();
    file.write("summary", &second).unwrap();
    file.close().unwrap();

    let reopened = File::open(&path).unwrap();
    let object = reopened
        .read::<froot::Object>("event")
        .unwrap()
        .cast::<WrittenObject>()
        .unwrap();
    let summary = reopened
        .read::<froot::Object>("summary")
        .unwrap()
        .cast::<AnotherWrittenObject>()
        .unwrap();
    assert_eq!(object, first);
    assert_eq!(summary, second);

    let mut classes: Vec<_> = reopened
        .streamers()
        .unwrap()
        .into_iter()
        .map(|info| (info.class_name().to_owned(), info.version()))
        .collect();
    classes.sort();
    assert!(classes.contains(&("WrittenObject".to_owned(), 1)));
    assert!(classes.contains(&("WrittenNestedObject".to_owned(), 1)));
    assert!(classes.contains(&("AnotherWrittenObject".to_owned(), 1)));

    if !maybe_keep_output(&path, "FROOT_KEEP_WRITTEN_OBJECTS_PATH") {
        remove_if_exists(&path);
    }
}

#[test]
fn writes_tree_and_top_level_object_that_reopen_through_froot() {
    let path = output_path("tree-object-write");
    remove_if_exists(&path);

    let object = AnotherWrittenObject {
        value: 42,
        enabled: true,
    };

    let mut file = File::create(&path).unwrap();
    {
        let mut tree = file.writer::<froot::Tree>("Events").unwrap();
        tree.branch::<i32>("run").unwrap();
        tree.branch::<f64>("px").unwrap();
        tree.write_entry((&1_i32, &1.5_f64)).unwrap();
        tree.write_entry((&2_i32, &2.5_f64)).unwrap();
    }
    file.write("summary", &object).unwrap();
    file.close().unwrap();

    let reopened = File::open(&path).unwrap();
    let tree = reopened.read::<froot::Tree>("Events").unwrap();
    assert_eq!(tree.entry_count(), 2);
    let runs = tree
        .branch("run")
        .unwrap()
        .iter::<i32>()
        .unwrap()
        .collect::<froot::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(runs, vec![1, 2]);

    let summary = reopened
        .read::<froot::Object>("summary")
        .unwrap()
        .cast::<AnotherWrittenObject>()
        .unwrap();
    assert_eq!(summary, object);

    if !maybe_keep_output(&path, "FROOT_KEEP_WRITTEN_MIXED_PATH") {
        remove_if_exists(&path);
    }
}

#[test]
fn writes_directory_tree_and_object_that_reopen_through_froot() {
    let path = output_path("nested-directory-write");
    remove_if_exists(&path);

    let object = AnotherWrittenObject {
        value: 42,
        enabled: true,
    };

    let mut file = File::create(&path).unwrap();
    {
        let mut tree = file.writer::<froot::Tree>("analysis/Events").unwrap();
        tree.branch::<i32>("run").unwrap();
        tree.branch::<f64>("px").unwrap();
        tree.write_entry((&1_i32, &1.5_f64)).unwrap();
        tree.write_entry((&2_i32, &2.5_f64)).unwrap();
    }
    {
        let mut directory = file.writer::<froot::Directory>("analysis").unwrap();
        directory.write("summary", &object).unwrap();
        {
            let mut tree = directory.writer::<froot::Tree>("sub/MoreEvents").unwrap();
            tree.branch::<i32>("run").unwrap();
            tree.write_entry((&9_i32,)).unwrap();
            tree.write_entry((&10_i32,)).unwrap();
        }
    }
    let nested_object = AnotherWrittenObject {
        value: 99,
        enabled: false,
    };
    {
        let mut nested_directory = file.writer::<froot::Directory>("analysis/meta").unwrap();
        nested_directory.write("summary", &nested_object).unwrap();
    }
    file.close().unwrap();

    let reopened = File::open(&path).unwrap();
    let directory = reopened.directory("analysis").unwrap();
    let tree = directory.read::<froot::Tree>("Events").unwrap();
    assert_eq!(tree.entry_count(), 2);
    let runs = tree
        .branch("run")
        .unwrap()
        .iter::<i32>()
        .unwrap()
        .collect::<froot::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(runs, vec![1, 2]);

    let summary = directory
        .read::<froot::Object>("summary")
        .unwrap()
        .cast::<AnotherWrittenObject>()
        .unwrap();
    assert_eq!(summary, object);

    let nested_tree = reopened
        .directory("analysis/sub")
        .unwrap()
        .read::<froot::Tree>("MoreEvents")
        .unwrap();
    let nested_runs = nested_tree
        .branch("run")
        .unwrap()
        .iter::<i32>()
        .unwrap()
        .collect::<froot::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(nested_runs, vec![9, 10]);

    let nested_summary = reopened
        .directory("analysis/meta")
        .unwrap()
        .read::<froot::Object>("summary")
        .unwrap()
        .cast::<AnotherWrittenObject>()
        .unwrap();
    assert_eq!(
        nested_summary,
        AnotherWrittenObject {
            value: 99,
            enabled: false,
        }
    );

    if !maybe_keep_output(&path, "FROOT_KEEP_WRITTEN_DIRECTORY_PATH") {
        remove_if_exists(&path);
    }
}

#[test]
fn writes_top_level_collection_objects_that_reopen_through_froot() {
    let path = output_path("collection-object-write");
    remove_if_exists(&path);

    let greeting = Object::ObjString(ObjStringObject::new("hello world"));
    let labels = Object::List(ListObject::new(
        "labels",
        vec![
            CollectionObject::ObjString(ObjStringObject::new("alpha")),
            CollectionObject::ObjString(ObjStringObject::new("beta")),
        ],
    ));
    let mapping = Object::Map(MapObject::new(
        "mapping",
        vec![
            (
                CollectionObject::ObjString(ObjStringObject::new("left")),
                CollectionObject::ObjString(ObjStringObject::new("right")),
            ),
            (
                CollectionObject::ObjString(ObjStringObject::new("up")),
                CollectionObject::List(ListObject::new(
                    "coords",
                    vec![
                        CollectionObject::ObjString(ObjStringObject::new("north")),
                        CollectionObject::ObjString(ObjStringObject::new("east")),
                    ],
                )),
            ),
        ],
    ));
    let array = Object::ObjArray(ObjArrayObject::new(
        "items",
        vec![
            Some(CollectionObject::ObjString(ObjStringObject::new("first"))),
            None,
            Some(CollectionObject::List(ListObject::new(
                "embedded",
                vec![CollectionObject::ObjString(ObjStringObject::new("item"))],
            ))),
        ],
    ));

    let mut file = File::create(&path).unwrap();
    file.write("hello world", &greeting).unwrap();
    file.write("labels", &labels).unwrap();
    file.write("mapping", &mapping).unwrap();
    file.write("items", &array).unwrap();
    file.close().unwrap();

    let reopened = File::open(&path).unwrap();

    let greeting = reopened.read::<froot::Object>("hello world").unwrap();
    assert_eq!(greeting.as_obj_string().unwrap().value(), "hello world");

    let labels = reopened.read::<froot::Object>("labels").unwrap();
    let labels = labels.as_list().unwrap();
    assert_eq!(labels.len(), 2);
    assert_eq!(labels.items()[0].as_obj_string().unwrap().value(), "alpha");
    assert_eq!(labels.items()[1].as_obj_string().unwrap().value(), "beta");

    let mapping = reopened.read::<froot::Object>("mapping").unwrap();
    let mapping = mapping.as_map().unwrap();
    assert_eq!(mapping.len(), 2);
    assert_eq!(
        mapping
            .get_str("left")
            .unwrap()
            .as_obj_string()
            .unwrap()
            .value(),
        "right"
    );
    let up = mapping.get_str("up").unwrap().as_list().unwrap();
    assert_eq!(up.items()[0].as_obj_string().unwrap().value(), "north");
    assert_eq!(up.items()[1].as_obj_string().unwrap().value(), "east");

    let array = reopened.read::<froot::Object>("items").unwrap();
    let array = array.as_obj_array().unwrap();
    assert_eq!(array.len(), 3);
    assert_eq!(
        array.items()[0]
            .as_ref()
            .unwrap()
            .as_obj_string()
            .unwrap()
            .value(),
        "first"
    );
    assert!(array.items()[1].is_none());
    assert_eq!(
        array.items()[2]
            .as_ref()
            .unwrap()
            .as_list()
            .unwrap()
            .items()[0]
            .as_obj_string()
            .unwrap()
            .value(),
        "item"
    );

    if !maybe_keep_output(&path, "FROOT_KEEP_WRITTEN_COLLECTIONS_PATH") {
        remove_if_exists(&path);
    }
}

#[test]
fn writes_directory_collection_object_that_reopens_through_froot() {
    let path = output_path("directory-collection-object-write");
    remove_if_exists(&path);

    let summary = Object::Map(MapObject::new(
        "summary",
        vec![(
            CollectionObject::ObjString(ObjStringObject::new("status")),
            CollectionObject::ObjString(ObjStringObject::new("ok")),
        )],
    ));

    let mut file = File::create(&path).unwrap();
    {
        let mut directory = file.writer::<froot::Directory>("meta").unwrap();
        directory.write("summary", &summary).unwrap();
    }
    file.close().unwrap();

    let reopened = File::open(&path).unwrap();
    let summary = reopened
        .directory("meta")
        .unwrap()
        .read::<froot::Object>("summary")
        .unwrap();
    let summary = summary.as_map().unwrap();
    assert_eq!(
        summary
            .get_str("status")
            .unwrap()
            .as_obj_string()
            .unwrap()
            .value(),
        "ok"
    );

    if !maybe_keep_output(&path, "FROOT_KEEP_WRITTEN_DIRECTORY_COLLECTIONS_PATH") {
        remove_if_exists(&path);
    }
}
