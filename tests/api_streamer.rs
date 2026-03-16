use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use froot::{
    DynamicField, DynamicObject, Error, File, RootObjectDecoder, StreamerElementKind, SupportMode,
    UnsupportedSupportReason,
};

static NEXT_ID: AtomicUsize = AtomicUsize::new(0);

fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("data")
        .join(name)
}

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

struct DemoNestedDecoder {
    version: i16,
}

impl RootObjectDecoder for DemoNestedDecoder {
    fn class_name(&self) -> &str {
        "DemoNested"
    }

    fn class_version(&self) -> i16 {
        self.version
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
            vec![DynamicField::new("decoded_by", "", "streamer-test".into())],
        ))
    }
}

struct DemoUnsupportedCloneDecoder {
    version: i16,
}

impl RootObjectDecoder for DemoUnsupportedCloneDecoder {
    fn class_name(&self) -> &str {
        "DemoUnsupportedClone"
    }

    fn class_version(&self) -> i16 {
        self.version
    }

    fn decode_object(
        &self,
        _payload: &[u8],
        name: &str,
        title: &str,
        _offset: u64,
    ) -> Result<DynamicObject, Error> {
        Ok(DynamicObject::new(
            "DemoUnsupportedClone",
            name,
            title,
            vec![DynamicField::new("decoded_by", "", "clone-decoder".into())],
        ))
    }
}

#[test]
fn lists_root_generated_streamers() {
    let file = File::open(fixture_path("flat_primitives.root")).unwrap();

    let streamers = file.streamers().unwrap();
    assert!(!streamers.is_empty());

    let tree = streamers
        .iter()
        .find(|streamer| streamer.class_name() == "TTree" && streamer.version() == 20)
        .unwrap();
    assert_eq!(tree.checksum(), 1_919_213_695);

    let first = &tree.elements()[0];
    assert_eq!(first.class_name(), "TStreamerBase");
    assert_eq!(first.name(), "TNamed");
    assert_eq!(first.type_name(), "BASE");
    assert_eq!(first.title(), "The basis for a named object (name, title)");
    assert_eq!(first.type_code(), 67);
    assert_eq!(first.kind(), &StreamerElementKind::Base { base_version: 1 });

    let io_features = streamers
        .iter()
        .find(|streamer| streamer.class_name() == "ROOT::TIOFeatures")
        .unwrap();
    assert_eq!(io_features.version(), 1);
}

#[test]
fn lists_streamers_from_reader_sources() {
    let reader = fs::File::open(fixture_path("flat_primitives.root")).unwrap();
    let file = File::from_reader(reader).unwrap();

    let streamers = file.streamers().unwrap();
    assert!(
        streamers
            .iter()
            .any(|streamer| streamer.class_name() == "TTree" && streamer.version() == 20)
    );
}

#[test]
fn lists_writer_generated_streamers() {
    let path = output_path("streamers-api-write");
    remove_if_exists(&path);

    let mut file = File::create(&path).unwrap();
    {
        let mut tree = file.writer::<froot::Tree>("Events").unwrap();
        tree.branch::<i32>("run").unwrap();
        tree.branch::<f64>("px").unwrap();
        tree.write_entry((&1_i32, &1.5_f64)).unwrap();
    }
    file.close().unwrap();

    let reopened = File::open(&path).unwrap();
    let streamers = reopened.streamers().unwrap();

    assert!(
        streamers
            .iter()
            .any(|streamer| streamer.class_name() == "TTree" && streamer.version() == 20)
    );
    assert!(
        streamers
            .iter()
            .any(|streamer| streamer.class_name() == "TBranch" && streamer.version() == 13)
    );
    assert!(
        streamers
            .iter()
            .any(|streamer| streamer.class_name() == "TLeafI" && streamer.version() == 1)
    );
    assert!(
        streamers
            .iter()
            .any(|streamer| streamer.class_name() == "TLeafD" && streamer.version() == 1)
    );
    assert!(streamers.iter().any(|streamer| {
        streamer.class_name() == "ROOT::TIOFeatures" && streamer.version() == 7
    }));

    remove_if_exists(&path);
}

#[test]
fn reports_class_support_modes_for_root_generated_files() {
    let file = File::open(fixture_path("flat_primitives.root")).unwrap();
    let support = file.class_support().unwrap();

    let tree = support
        .iter()
        .find(|entry| entry.class_name() == "TTree" && entry.version() == 20)
        .unwrap();
    assert_eq!(tree.mode(), &SupportMode::BuiltIn);

    let branch = support
        .iter()
        .find(|entry| entry.class_name() == "TBranch" && entry.version() == 13)
        .unwrap();
    assert_eq!(branch.mode(), &SupportMode::BuiltIn);
}

#[test]
fn reports_class_support_modes_for_dynamic_and_unsupported_classes() {
    let file = File::open(fixture_path("unsupported_auto_streamed.root")).unwrap();
    let support = file.class_support().unwrap();

    let auto = support
        .iter()
        .find(|entry| entry.class_name() == "DemoAuto")
        .unwrap();
    assert_eq!(auto.mode(), &SupportMode::Dynamic);

    let composite = support
        .iter()
        .find(|entry| entry.class_name() == "DemoComposite")
        .unwrap();
    assert_eq!(composite.mode(), &SupportMode::Dynamic);

    let nested = support
        .iter()
        .find(|entry| entry.class_name() == "DemoNested")
        .unwrap();
    assert_eq!(
        nested.mode(),
        &SupportMode::Unsupported(UnsupportedSupportReason::UnsupportedSchema)
    );
}

#[test]
fn reports_class_support_modes_from_reader_sources() {
    let reader = fs::File::open(fixture_path("unsupported_auto_streamed.root")).unwrap();
    let file = File::from_reader(reader).unwrap();
    let support = file.class_support().unwrap();

    let auto = support
        .iter()
        .find(|entry| entry.class_name() == "DemoAuto")
        .unwrap();
    assert_eq!(auto.mode(), &SupportMode::Dynamic);

    let nested = support
        .iter()
        .find(|entry| entry.class_name() == "DemoNested")
        .unwrap();
    assert_eq!(
        nested.mode(),
        &SupportMode::Unsupported(UnsupportedSupportReason::UnsupportedSchema)
    );
}

#[test]
fn reports_class_support_for_supported_object_vector_schema() {
    let file = File::open(fixture_path("stl_object_vector_object.root")).unwrap();
    let support = file.class_support().unwrap();

    let object = support
        .iter()
        .find(|entry| entry.class_name() == "DemoObjectVectorObject")
        .unwrap();
    assert_eq!(object.mode(), &SupportMode::Dynamic);
}

#[test]
fn reports_class_support_for_supported_map_schema() {
    let file = File::open(fixture_path("stl_map_object.root")).unwrap();
    let support = file.class_support().unwrap();

    let object = support
        .iter()
        .find(|entry| entry.class_name() == "StlMapObject")
        .unwrap();
    assert_eq!(object.mode(), &SupportMode::Dynamic);
}

#[test]
fn reports_class_support_for_supported_nested_vector_schema() {
    let file = File::open(fixture_path("stl_nested_vector_object.root")).unwrap();
    let support = file.class_support().unwrap();

    let object = support
        .iter()
        .find(|entry| entry.class_name() == "DemoNestedVectorObject")
        .unwrap();
    assert_eq!(object.mode(), &SupportMode::Dynamic);
}

#[test]
fn reports_class_support_for_registered_custom_decoders() {
    let file = File::open(fixture_path("unsupported_auto_streamed.root")).unwrap();
    file.register_decoder(DemoNestedDecoder { version: 1 });
    let support = file.class_support().unwrap();

    let nested = support
        .iter()
        .find(|entry| entry.class_name() == "DemoNested")
        .unwrap();
    assert_eq!(nested.mode(), &SupportMode::CustomDecoder);
}

#[test]
fn reports_registered_decoder_version_mismatches_in_support() {
    let file = File::open(fixture_path("unsupported_auto_streamed.root")).unwrap();
    file.register_decoder(DemoNestedDecoder { version: 2 });
    let support = file.class_support().unwrap();

    let nested = support
        .iter()
        .find(|entry| entry.class_name() == "DemoNested")
        .unwrap();
    assert_eq!(
        nested.mode(),
        &SupportMode::Unsupported(UnsupportedSupportReason::RegisteredDecoder {
            available_versions: vec![2],
        })
    );
}

#[test]
fn reports_class_support_for_registered_clones_element_decoders() {
    let file = File::open(fixture_path("tree_unsupported_clones.root")).unwrap();
    file.register_decoder(DemoUnsupportedCloneDecoder { version: 1 });
    let support = file.class_support().unwrap();

    let clone = support
        .iter()
        .find(|entry| entry.class_name() == "DemoUnsupportedClone")
        .unwrap();
    assert_eq!(clone.mode(), &SupportMode::CustomDecoder);
}

#[test]
fn reports_clones_element_decoder_version_mismatches_in_support() {
    let file = File::open(fixture_path("tree_unsupported_clones.root")).unwrap();
    file.register_decoder(DemoUnsupportedCloneDecoder { version: 2 });
    let support = file.class_support().unwrap();

    let clone = support
        .iter()
        .find(|entry| entry.class_name() == "DemoUnsupportedClone")
        .unwrap();
    assert_eq!(
        clone.mode(),
        &SupportMode::Unsupported(UnsupportedSupportReason::RegisteredDecoder {
            available_versions: vec![2],
        })
    );
}
