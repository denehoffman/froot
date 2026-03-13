use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use froot::{File, StreamerElementKind};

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
        let mut tree = file.create_tree("Events").unwrap();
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
