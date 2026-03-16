use std::path::PathBuf;

use froot::UnsupportedKind;
use froot::{
    DynamicField, DynamicObject, DynamicValue, Error, File, FoundType, FromDynamicObject,
    LorentzVectorObject, Object, RootObjectDecoder, RootRegistry, StreamerElement,
    StreamerElementKind, StreamerInfo, ToDynamicObject, Vector3Object,
};

const COMPRESSED_TITLE_REPETITIONS: usize = 128;

fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("data")
        .join(name)
}

fn object_array_points(object: &DynamicObject, field_name: &str) -> Vec<(f64, f64)> {
    let values = match object.field(field_name).unwrap().value() {
        DynamicValue::Array(values) | DynamicValue::Vector(values) => values.as_slice(),
        other => panic!("expected object array/vector field, found {other:?}"),
    };

    values
        .iter()
        .map(|value| {
            let point = value.as_object().unwrap();
            (
                point.get::<f64>("x").unwrap(),
                point.get::<f64>("y").unwrap(),
            )
        })
        .collect()
}

#[derive(Debug, PartialEq)]
struct DemoParticle {
    count: i32,
    weight: f32,
    label: String,
}

#[derive(Debug, PartialEq)]
struct DemoVectorValue {
    id: i32,
    items: Vec<i32>,
    label: String,
}

#[derive(Debug, PartialEq)]
struct DemoStringVectorValue {
    id: i32,
    items: Vec<String>,
    label: String,
}

impl FromDynamicObject for DemoStringVectorValue {
    fn from_dynamic_object(value: &DynamicObject) -> Result<Self, Error> {
        Ok(Self {
            id: value.get("id")?,
            items: value.get_vec("items")?,
            label: value.get("label")?,
        })
    }
}

impl FromDynamicObject for DemoVectorValue {
    fn from_dynamic_object(value: &DynamicObject) -> Result<Self, Error> {
        Ok(Self {
            id: value.get("id")?,
            items: value.get_vec("items")?,
            label: value.get("label")?,
        })
    }
}

impl FromDynamicObject for DemoParticle {
    fn from_dynamic_object(value: &DynamicObject) -> Result<Self, Error> {
        Ok(Self {
            count: value.get("count")?,
            weight: value.get("weight")?,
            label: value.get("label")?,
        })
    }
}

impl ToDynamicObject for DemoParticle {
    fn to_dynamic_object(&self) -> Result<DynamicObject, Error> {
        Ok(DynamicObject::new(
            "DemoParticle",
            "particle",
            "demo",
            vec![
                DynamicField::new("count", "count", self.count.into()),
                DynamicField::new("weight", "weight", self.weight.into()),
                DynamicField::new("label", "label", self.label.clone().into()),
            ],
        ))
    }
}

fn demo_particle_streamer() -> StreamerInfo {
    StreamerInfo::new(
        "DemoParticle",
        4,
        4_444,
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
                "TStreamerBasicType",
                "weight",
                "weight",
                5,
                "Float_t",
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

#[derive(Debug, Default)]
struct DemoNestedDecoder;

impl RootObjectDecoder for DemoNestedDecoder {
    fn class_name(&self) -> &str {
        "DemoNested"
    }

    fn class_version(&self) -> i16 {
        1
    }

    fn decode_object(
        &self,
        _payload: &[u8],
        name: &str,
        title: &str,
        _offset: u64,
    ) -> Result<DynamicObject, Error> {
        Ok(DynamicObject::new(
            "DemoNested",
            name,
            title,
            vec![DynamicField::new(
                "decoded_by",
                "decoded_by",
                "custom decoder".into(),
            )],
        ))
    }
}

#[test]
fn reads_tnamed_object_from_key() {
    let file = File::open(fixture_path("keys.root")).unwrap();

    let object = file.key("dup;1").unwrap().read::<froot::Object>().unwrap();

    assert_eq!(object.class_name(), "TNamed");
    assert_eq!(object.name(), "dup");
    assert_eq!(object.title(), "first cycle");

    match object {
        Object::Named(named) => {
            assert_eq!(named.name(), "dup");
            assert_eq!(named.title(), "first cycle");
        }
        _ => panic!("unexpected object variant"),
    }
}

#[test]
fn reads_top_level_collection_objects() {
    let file = File::open(fixture_path("top_level_collections.root")).unwrap();

    let greeting = file
        .key("greeting")
        .unwrap()
        .read::<froot::Object>()
        .unwrap();
    assert_eq!(greeting.class_name(), "TObjString");
    assert_eq!(greeting.name(), "hello");
    assert_eq!(greeting.title(), "Collectable string class");
    assert_eq!(greeting.as_obj_string().unwrap().value(), "hello");

    let labels = file.read::<froot::Object>("labels").unwrap();
    assert_eq!(labels.class_name(), "TList");
    let list = labels.as_list().unwrap();
    assert_eq!(list.name(), "Labels");
    assert_eq!(list.len(), 2);
    assert_eq!(list.items()[0].as_obj_string().unwrap().value(), "first");
    assert_eq!(list.items()[1].as_obj_string().unwrap().value(), "second");

    let lookup = file.read::<froot::Object>("lookup").unwrap();
    assert_eq!(lookup.class_name(), "TMap");
    let map = lookup.as_map().unwrap();
    assert_eq!(map.name(), "Lookup");
    assert_eq!(map.len(), 2);
    assert!(map.contains_str("alpha"));
    assert_eq!(
        map.get_str("alpha")
            .unwrap()
            .as_obj_string()
            .unwrap()
            .value(),
        "1"
    );
    let nested = map.get_str("nested").unwrap().as_list().unwrap();
    assert_eq!(nested.name(), "Nested");
    assert_eq!(nested.items()[0].as_obj_string().unwrap().value(), "left");
    assert_eq!(nested.items()[1].as_obj_string().unwrap().value(), "right");

    let bundle = file.read::<froot::Object>("bundle").unwrap();
    assert_eq!(bundle.class_name(), "TObjArray");
    let array = bundle.as_obj_array().unwrap();
    assert_eq!(array.name(), "Bundle");
    assert_eq!(array.len(), 3);
    assert_eq!(
        array.items()[0]
            .as_ref()
            .unwrap()
            .as_obj_string()
            .unwrap()
            .value(),
        "outer"
    );

    let bundle_labels = array.items()[1].as_ref().unwrap().as_list().unwrap();
    assert_eq!(bundle_labels.name(), "BundleLabels");
    assert_eq!(
        bundle_labels.items()[0].as_obj_string().unwrap().value(),
        "left"
    );
    assert_eq!(
        bundle_labels.items()[1].as_obj_string().unwrap().value(),
        "right"
    );

    let inner = array.items()[2].as_ref().unwrap().as_obj_array().unwrap();
    assert_eq!(inner.name(), "Inner");
    assert_eq!(inner.len(), 1);
    assert_eq!(
        inner.items()[0]
            .as_ref()
            .unwrap()
            .as_obj_string()
            .unwrap()
            .value(),
        "deep"
    );
}

#[test]
fn reads_top_level_clones_array_object() {
    let file = File::open(fixture_path("top_level_clones.root")).unwrap();

    let object = file.read::<froot::Object>("clones").unwrap();
    assert_eq!(object.class_name(), "TClonesArray");
    assert_eq!(object.name(), "Clones");

    let clones = object.as_clones_array().expect("clones array object");
    assert_eq!(clones.name(), "Clones");
    assert_eq!(clones.element_class_name(), "DemoClone");
    assert_eq!(clones.element_class_version(), Some(1));
    assert_eq!(clones.len(), 2);

    let first = &clones.items()[0];
    assert_eq!(first.class_name(), "DemoClone");
    assert_eq!(
        first.field("count").unwrap().value(),
        &DynamicValue::Int32(1)
    );
    assert_eq!(
        first.field("weight").unwrap().value(),
        &DynamicValue::Float32(1.5)
    );
    assert_eq!(
        first.field("label").unwrap().value(),
        &DynamicValue::String("one".to_owned())
    );

    let second = &clones.items()[1];
    assert_eq!(second.class_name(), "DemoClone");
    assert_eq!(
        second.field("count").unwrap().value(),
        &DynamicValue::Int32(2)
    );
    assert_eq!(
        second.field("weight").unwrap().value(),
        &DynamicValue::Float32(2.5)
    );
    assert_eq!(
        second.field("label").unwrap().value(),
        &DynamicValue::String("two".to_owned())
    );

    let counts: Vec<i32> = clones
        .into_iter()
        .map(|item| item.get::<i32>("count").unwrap())
        .collect();
    assert_eq!(counts, vec![1, 2]);

    let typed = clones.cast_items::<DemoParticle>().unwrap();
    assert_eq!(
        typed,
        vec![
            DemoParticle {
                count: 1,
                weight: 1.5,
                label: "one".to_owned(),
            },
            DemoParticle {
                count: 2,
                weight: 2.5,
                label: "two".to_owned(),
            },
        ]
    );
}

#[test]
fn casts_dynamic_physics_objects_through_public_wrappers() {
    let file = File::open(fixture_path("tree_branch_object_lorentz.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();
    let object = tree
        .branch("FinalState")
        .unwrap()
        .iter_objects()
        .unwrap()
        .next()
        .unwrap()
        .unwrap();

    let lorentz = object.cast::<LorentzVectorObject>().unwrap();
    assert_eq!(lorentz.x(), 1.0);
    assert_eq!(lorentz.y(), 2.0);
    assert_eq!(lorentz.z(), 3.0);
    assert_eq!(lorentz.e(), 4.0);

    let point = object
        .get_object("fP")
        .unwrap()
        .cast::<Vector3Object>()
        .unwrap();
    assert_eq!(point.x(), 1.0);
    assert_eq!(point.y(), 2.0);
    assert_eq!(point.z(), 3.0);
}

#[test]
fn dynamic_object_traits_support_in_memory_roundtrip() {
    let particle = DemoParticle {
        count: 4,
        weight: 6.5,
        label: "four".to_owned(),
    };

    let dynamic = particle.to_dynamic_object().unwrap();
    assert_eq!(dynamic.class_name(), "DemoParticle");
    assert_eq!(dynamic.name(), "particle");
    assert_eq!(dynamic.title(), "demo");
    assert_eq!(dynamic.get::<i32>("count").unwrap(), 4);
    assert_eq!(dynamic.get::<f32>("weight").unwrap(), 6.5);
    assert_eq!(dynamic.get::<String>("label").unwrap(), "four");

    let roundtrip = DemoParticle::from_dynamic_object(&dynamic).unwrap();
    assert_eq!(roundtrip, particle);

    let nested = DynamicObject::new(
        "DemoWrapper",
        "wrapper",
        "",
        vec![
            DynamicField::new("particle", "", dynamic.clone().into()),
            DynamicField::new("coords", "", vec![1.0_f64.into(), 2.0_f64.into()].into()),
        ],
    );
    assert_eq!(nested.get_object("particle").unwrap(), &dynamic);
    assert_eq!(nested.get_vec::<f64>("coords").unwrap(), vec![1.0, 2.0]);
}

#[test]
fn registered_streamers_show_up_in_public_metadata_and_support() {
    let file = File::open(fixture_path("empty.root")).unwrap();
    file.register_streamer(demo_particle_streamer());

    let streamers = file.streamers().unwrap();
    assert!(
        streamers
            .iter()
            .any(|info| info.class_name() == "DemoParticle"
                && info.version() == 4
                && info.checksum() == 4_444)
    );

    let support = file.class_support().unwrap();
    assert!(support.iter().any(|entry| {
        entry.class_name() == "DemoParticle"
            && entry.version() == 4
            && matches!(entry.mode(), froot::SupportMode::Dynamic)
    }));
}

#[test]
fn reads_tnamed_object_from_file_convenience_helper() {
    let file = File::open(fixture_path("keys.root")).unwrap();

    let object = file.read::<froot::Object>("dup;1").unwrap();

    assert_eq!(object.class_name(), "TNamed");
    assert_eq!(object.name(), "dup");
    assert_eq!(object.title(), "first cycle");
}

#[test]
fn reads_nested_tnamed_object_from_file_convenience_helper() {
    let file = File::open(fixture_path("directories_keys.root")).unwrap();

    let object = file.read::<froot::Object>("dir/sub/deep").unwrap();

    assert_eq!(object.class_name(), "TNamed");
    assert_eq!(object.name(), "deep");
    assert_eq!(object.title(), "deep value");
}

#[test]
fn reads_directory_object_from_key_and_file_helpers() {
    let file = File::open(fixture_path("directories_keys.root")).unwrap();

    let object = file.key("dir").unwrap().read::<froot::Object>().unwrap();
    assert_eq!(object.class_name(), "TDirectoryFile");
    assert_eq!(object.name(), "dir");
    assert_eq!(object.title(), "dir title");

    match object {
        Object::Directory(directory) => {
            assert_eq!(directory.path(), "dir");
            assert_eq!(directory.name(), "dir");
            assert_eq!(directory.title(), "dir title");
            assert_eq!(directory.keys().unwrap().len(), 4);
        }
        _ => panic!("unexpected object variant"),
    }

    let object = file.read::<froot::Object>("dir/sub").unwrap();
    assert_eq!(object.class_name(), "TDirectoryFile");
    let directory = object.as_directory().expect("directory object");
    assert_eq!(directory.path(), "dir/sub");
    assert_eq!(directory.name(), "sub");
    assert_eq!(directory.title(), "subdir title");
}

#[test]
fn reads_tree_object_from_key_and_file_helpers() {
    let file = File::open(fixture_path("flat_primitives.root")).unwrap();

    let object = file.key("Events").unwrap().read::<froot::Object>().unwrap();
    assert_eq!(object.class_name(), "TTree");
    assert_eq!(object.name(), "Events");
    assert_eq!(object.title(), "flat primitives");

    match object {
        Object::Tree(tree) => {
            assert_eq!(tree.path(), "Events");
            assert_eq!(tree.entry_count(), 3);
            assert_eq!(tree.branch("arr").unwrap().fixed_len(), Some(2));
        }
        _ => panic!("unexpected object variant"),
    }

    let object = file.read::<froot::Object>("Events").unwrap();
    let tree = object.as_tree().expect("tree object");
    assert_eq!(tree.name(), "Events");
    assert_eq!(tree.entry_count(), 3);
    assert_eq!(tree.branch("i").unwrap().type_name(), "Int_t");
}

#[test]
fn reads_latest_cycle_tnamed_object() {
    let file = File::open(fixture_path("keys.root")).unwrap();

    let object = file.key("dup").unwrap().read::<froot::Object>().unwrap();

    assert_eq!(object.class_name(), "TNamed");
    assert_eq!(object.name(), "dup");
    assert_eq!(object.title(), "second cycle");
}

#[test]
fn propagates_missing_key_before_read() {
    let file = File::open(fixture_path("keys.root")).unwrap();

    let error = file.key("missing").unwrap_err();

    match error {
        Error::MissingPath { path, .. } => assert_eq!(path, "missing"),
        other => panic!("unexpected error: {other:?}"),
    }
}

#[test]
fn reads_zlib_compressed_tnamed_object() {
    let file = File::open(fixture_path("compressed_named.root")).unwrap();

    let key = file.key("compressed").unwrap();
    assert!(key.compressed_bytes() - u32::from(key.key_len()) < key.uncompressed_bytes());

    let object = key.read::<froot::Object>().unwrap();

    assert_eq!(object.class_name(), "TNamed");
    assert_eq!(object.name(), "compressed");
    assert_eq!(object.title(), compressed_title());
}

fn compressed_title() -> String {
    "zlib payload ".repeat(COMPRESSED_TITLE_REPETITIONS)
}

#[test]
fn handles_lz4_compressed_tnamed_object() {
    let file = File::open(fixture_path("codec_lz4.root")).unwrap();
    let key = file.key("compressed").unwrap();

    #[cfg(feature = "lz4")]
    {
        let object = key.read::<froot::Object>().unwrap();
        assert_eq!(object.class_name(), "TNamed");
        assert_eq!(object.name(), "compressed");
        assert_eq!(object.title(), lz4_title());
    }

    #[cfg(not(feature = "lz4"))]
    {
        let error = key.read::<froot::Object>().unwrap_err();
        match error {
            Error::Unsupported {
                kind: UnsupportedKind::CompressionCodec { codec },
                ..
            } => assert_eq!(codec, "lz4"),
            other => panic!("unexpected error: {other:?}"),
        }
    }
}

#[cfg(feature = "lz4")]
fn lz4_title() -> String {
    "lz4 payload ".repeat(COMPRESSED_TITLE_REPETITIONS)
}

#[test]
fn rejects_custom_streamer_object_with_specific_error() {
    let path = fixture_path("unsupported_custom_streamer.root");
    let file = File::open(&path).unwrap();
    let key = file.key("stamp").unwrap();

    assert_eq!(key.class_name(), "TDatime");

    let error = key.read::<froot::Object>().unwrap_err();
    match error {
        Error::Unsupported {
            kind: UnsupportedKind::CustomStreamer { class_name },
            context,
        } => {
            assert_eq!(class_name, "TDatime");
            assert_eq!(context.file_path.as_deref(), Some(path.as_path()));
            assert_eq!(context.object_path.as_deref(), Some("stamp"));
            assert_eq!(context.branch_path, None);
            assert_eq!(context.class_name.as_deref(), Some("TDatime"));
            assert_eq!(context.offset, Some(key.seek_key()));
        }
        other => panic!("unexpected error: {other:?}"),
    }
}

#[test]
fn reads_auto_streamed_object_dynamically() {
    let path = fixture_path("unsupported_auto_streamed.root");
    let file = File::open(&path).unwrap();
    let object = file.key("value").unwrap().read::<froot::Object>().unwrap();

    assert_eq!(object.class_name(), "DemoAuto");
    assert_eq!(object.name(), "value");

    let dynamic = object.as_dynamic().expect("dynamic object");
    assert_eq!(dynamic.class_name(), "DemoAuto");
    assert_eq!(dynamic.name(), "value");
    assert_eq!(dynamic.get::<i32>("count").unwrap(), 7);
    assert_eq!(dynamic.get::<f32>("weight").unwrap(), 3.5);
    assert_eq!(dynamic.get_array::<f64, 2>("coords").unwrap(), [1.25, 2.5]);
    assert_eq!(dynamic.get_vec::<f64>("coords").unwrap(), vec![1.25, 2.5]);
    assert_eq!(
        dynamic.field("coords").unwrap().value(),
        &DynamicValue::Array(vec![
            DynamicValue::Float64(1.25),
            DynamicValue::Float64(2.5),
        ])
    );
    assert_eq!(dynamic.get::<String>("label").unwrap(), "demo");
    let typed: DemoParticle = dynamic.cast().unwrap();
    assert_eq!(
        typed,
        DemoParticle {
            count: 7,
            weight: 3.5,
            label: "demo".to_owned(),
        }
    );

    let typed = object.cast::<DemoParticle>().unwrap();
    assert_eq!(
        typed,
        DemoParticle {
            count: 7,
            weight: 3.5,
            label: "demo".to_owned(),
        }
    );
}

#[test]
fn reads_nested_auto_streamed_object_and_base_fields_dynamically() {
    let path = fixture_path("unsupported_auto_streamed.root");
    let file = File::open(&path).unwrap();
    let object = file
        .key("composite")
        .unwrap()
        .read::<froot::Object>()
        .unwrap();

    assert_eq!(object.class_name(), "DemoComposite");

    let dynamic = object.as_dynamic().expect("dynamic object");
    assert_eq!(dynamic.get::<i32>("id").unwrap(), 42);
    assert_eq!(dynamic.get::<String>("note").unwrap(), "base");
    assert!(dynamic.get::<bool>("flag").unwrap());

    let point = dynamic.get_object("point").unwrap();
    assert_eq!(point.class_name(), "DemoPoint");
    assert_eq!(point.name(), "point");
    assert_eq!(point.get::<f64>("x").unwrap(), -1.5);
    assert_eq!(point.get::<f64>("y").unwrap(), 9.25);
}

#[test]
fn reads_auto_streamed_object_with_vector_field_dynamically() {
    let path = fixture_path("stl_vector_object.root");
    let file = File::open(&path).unwrap();
    let object = file.key("value").unwrap().read::<froot::Object>().unwrap();

    assert_eq!(object.class_name(), "DemoVectorObject");

    let dynamic = object.as_dynamic().expect("dynamic object");
    assert_eq!(dynamic.class_name(), "DemoVectorObject");
    assert_eq!(dynamic.get::<i32>("id").unwrap(), 7);
    assert_eq!(dynamic.get_vec::<i32>("items").unwrap(), vec![1, 2, 3, 5]);
    assert_eq!(dynamic.get::<String>("label").unwrap(), "vector demo");
    assert_eq!(
        dynamic.field("items").unwrap().value(),
        &DynamicValue::Vector(vec![
            DynamicValue::Int32(1),
            DynamicValue::Int32(2),
            DynamicValue::Int32(3),
            DynamicValue::Int32(5),
        ])
    );

    let typed: DemoVectorValue = dynamic.cast().unwrap();
    assert_eq!(
        typed,
        DemoVectorValue {
            id: 7,
            items: vec![1, 2, 3, 5],
            label: "vector demo".to_owned(),
        }
    );
}

#[test]
fn reads_auto_streamed_object_with_tstring_vector_field_dynamically() {
    let path = fixture_path("stl_tstring_object.root");
    let file = File::open(&path).unwrap();
    let object = file.key("value").unwrap().read::<froot::Object>().unwrap();

    assert_eq!(object.class_name(), "DemoStringVectorObject");

    let dynamic = object.as_dynamic().expect("dynamic object");
    assert_eq!(dynamic.class_name(), "DemoStringVectorObject");
    assert_eq!(dynamic.get::<i32>("id").unwrap(), 9);
    assert_eq!(
        dynamic.get_vec::<String>("items").unwrap(),
        vec!["alpha".to_owned(), "beta".to_owned(), "gamma".to_owned()]
    );
    assert_eq!(
        dynamic.get::<String>("label").unwrap(),
        "string vector demo"
    );

    let typed: DemoStringVectorValue = dynamic.cast().unwrap();
    assert_eq!(
        typed,
        DemoStringVectorValue {
            id: 9,
            items: vec!["alpha".to_owned(), "beta".to_owned(), "gamma".to_owned()],
            label: "string vector demo".to_owned(),
        }
    );
}

#[test]
fn reads_auto_streamed_object_with_object_vector_field_dynamically() {
    let path = fixture_path("stl_object_vector_object.root");
    let file = File::open(&path).unwrap();
    let object = file.key("value").unwrap().read::<froot::Object>().unwrap();

    assert_eq!(object.class_name(), "DemoObjectVectorObject");

    let dynamic = object.as_dynamic().expect("dynamic object");
    assert_eq!(dynamic.class_name(), "DemoObjectVectorObject");
    assert_eq!(dynamic.get::<i32>("id").unwrap(), 13);
    assert_eq!(
        object_array_points(dynamic, "items"),
        vec![(1.0, 2.0), (3.0, 5.0)]
    );
    assert_eq!(
        dynamic.get::<String>("label").unwrap(),
        "object vector demo"
    );
}

#[test]
fn reads_auto_streamed_object_with_nested_vector_field_dynamically() {
    let path = fixture_path("stl_nested_vector_object.root");
    let file = File::open(&path).unwrap();
    let object = file.key("value").unwrap().read::<froot::Object>().unwrap();

    assert_eq!(object.class_name(), "DemoNestedVectorObject");

    let dynamic = object.as_dynamic().expect("dynamic object");
    assert_eq!(dynamic.get::<i32>("id").unwrap(), 21);
    assert_eq!(
        dynamic.get::<String>("label").unwrap(),
        "nested vector demo"
    );
    assert_eq!(
        dynamic.field("items").unwrap().value(),
        &DynamicValue::Vector(vec![
            DynamicValue::Vector(vec![DynamicValue::Int32(1), DynamicValue::Int32(2)]),
            DynamicValue::Vector(vec![
                DynamicValue::Int32(3),
                DynamicValue::Int32(4),
                DynamicValue::Int32(5),
            ]),
        ])
    );
}

#[test]
fn reads_auto_streamed_object_with_map_field_dynamically() {
    let path = fixture_path("stl_map_object.root");
    let file = File::open(&path).unwrap();
    let object = file.key("object").unwrap().read::<froot::Object>().unwrap();

    assert_eq!(object.class_name(), "StlMapObject");

    let dynamic = object.as_dynamic().expect("dynamic object");
    let entries = dynamic.get_map("values").unwrap();
    assert_eq!(
        entries,
        &[
            (DynamicValue::Int32(1), DynamicValue::Int32(10)),
            (DynamicValue::Int32(2), DynamicValue::Int32(20)),
            (DynamicValue::Int32(4), DynamicValue::Int32(40)),
        ]
    );
}

#[test]
fn reads_auto_streamed_object_with_object_map_field_dynamically() {
    let path = fixture_path("stl_object_map_object.root");
    let file = File::open(&path).unwrap();
    let object = file.key("value").unwrap().read::<froot::Object>().unwrap();

    assert_eq!(object.class_name(), "DemoObjectMapObject");

    let dynamic = object.as_dynamic().expect("dynamic object");
    assert_eq!(dynamic.get::<i32>("id").unwrap(), 17);
    assert_eq!(dynamic.get::<String>("label").unwrap(), "object map demo");

    let entries = dynamic.get_map("values").unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].0, DynamicValue::String("first".to_owned()));
    assert_eq!(entries[1].0, DynamicValue::String("second".to_owned()));

    let DynamicValue::Object(first) = &entries[0].1 else {
        panic!("expected object-valued map entry");
    };
    assert_eq!(first.get::<f64>("x").unwrap(), 1.0);
    assert_eq!(first.get::<f64>("y").unwrap(), 2.0);

    let DynamicValue::Object(second) = &entries[1].1 else {
        panic!("expected object-valued map entry");
    };
    assert_eq!(second.get::<f64>("x").unwrap(), 3.0);
    assert_eq!(second.get::<f64>("y").unwrap(), 5.0);
}

#[test]
fn dynamic_object_get_reports_missing_fields_and_schema_mismatches() {
    let path = fixture_path("unsupported_auto_streamed.root");
    let file = File::open(&path).unwrap();
    let object = file.key("value").unwrap().read::<froot::Object>().unwrap();
    let dynamic = object.as_dynamic().unwrap();

    let missing = dynamic.get::<i32>("missing").unwrap_err();
    match missing {
        Error::MissingPath { path, context } => {
            assert_eq!(path, "missing");
            assert_eq!(context.class_name.as_deref(), Some("DemoAuto"));
            assert_eq!(context.object_path.as_deref(), Some("value"));
            assert_eq!(context.branch_path.as_deref(), Some("missing"));
        }
        other => panic!("unexpected error: {other:?}"),
    }

    let mismatch = dynamic.get::<f64>("count").unwrap_err();
    match mismatch {
        Error::SchemaMismatch {
            expected, found, ..
        } => {
            assert_eq!(expected.to_string(), "f64");
            assert_eq!(found, FoundType::Primitive("Int_t".to_owned()));
        }
        other => panic!("unexpected error: {other:?}"),
    }

    let wrong_container = dynamic.get_vec::<f64>("count").unwrap_err();
    match wrong_container {
        Error::SchemaMismatch {
            expected, found, ..
        } => {
            assert_eq!(expected.to_string(), "Vec<f64>");
            assert_eq!(found, FoundType::Primitive("Int_t".to_owned()));
        }
        other => panic!("unexpected error: {other:?}"),
    }

    let wrong_element = dynamic.get_vec::<f32>("coords").unwrap_err();
    match wrong_element {
        Error::SchemaMismatch {
            expected, found, ..
        } => {
            assert_eq!(expected.to_string(), "Vec<f32>");
            assert_eq!(found, FoundType::Primitive("Double_t".to_owned()));
        }
        other => panic!("unexpected error: {other:?}"),
    }

    let wrong_len = dynamic.get_array::<f64, 3>("coords").unwrap_err();
    match wrong_len {
        Error::SchemaMismatch {
            expected, found, ..
        } => {
            assert_eq!(expected.to_string(), "[f64; 3]");
            assert_eq!(
                found,
                FoundType::Description("dynamic array of length 2".to_owned())
            );
        }
        other => panic!("unexpected error: {other:?}"),
    }
}

#[test]
fn rejects_nested_auto_streamed_object_with_streamer_schema_details() {
    let path = fixture_path("unsupported_auto_streamed.root");
    let file = File::open(&path).unwrap();
    let key = file.key("nested").unwrap();

    assert_eq!(key.class_name(), "DemoNested");

    let error = key.read::<froot::Object>().unwrap_err();
    match error {
        Error::Unsupported {
            kind: UnsupportedKind::Feature { name },
            context,
        } => {
            assert_eq!(name, "nested STL maps in dynamic object fields");
            assert_eq!(context.file_path.as_deref(), Some(path.as_path()));
            assert_eq!(context.object_path.as_deref(), Some("nested"));
            assert_eq!(context.branch_path.as_deref(), Some("items"));
            assert_eq!(context.class_name.as_deref(), Some("DemoNested"));
            assert!(context.offset.is_some());
        }
        other => panic!("unexpected error: {other:?}"),
    }
}

#[test]
fn registered_decoder_reads_otherwise_unsupported_top_level_object() {
    let file = File::open(fixture_path("unsupported_auto_streamed.root")).unwrap();
    file.register_decoder(DemoNestedDecoder);

    let object = file.read::<froot::Object>("nested").unwrap();
    assert_eq!(object.class_name(), "DemoNested");

    let dynamic = object.as_dynamic().expect("dynamic object");
    assert_eq!(dynamic.name(), "nested");
    assert_eq!(
        dynamic.get::<String>("decoded_by").unwrap(),
        "custom decoder"
    );
}

#[test]
fn opens_with_shared_registry_for_registered_extensions() {
    let registry = RootRegistry::new();
    registry.register_streamer(demo_particle_streamer());
    registry.register_decoder(DemoNestedDecoder);

    let empty = File::open_with_registry(fixture_path("empty.root"), registry.clone()).unwrap();
    let support = empty
        .class_support()
        .unwrap()
        .into_iter()
        .find(|support| support.class_name() == "DemoParticle")
        .unwrap();
    assert_eq!(support.version(), 4);

    let unsupported =
        File::open_with_registry(fixture_path("unsupported_auto_streamed.root"), registry).unwrap();
    let object = unsupported.read::<froot::Object>("nested").unwrap();
    let decoded = object.as_dynamic().expect("dynamic object");
    assert_eq!(decoded.class_name(), "DemoNested");
    assert_eq!(
        decoded.get::<String>("decoded_by").unwrap(),
        "custom decoder".to_owned()
    );
}
