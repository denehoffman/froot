use std::path::PathBuf;

use froot::{
    DynamicObject, Entry, Error, ExpectedType, File, FoundType, FromDynamicObject, FromEntry,
    Result as FrootResult,
};

fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("data")
        .join(name)
}

#[derive(Debug, PartialEq)]
struct FlatRow {
    i: i32,
    arr: [i32; 2],
}

impl FromEntry for FlatRow {
    fn projection() -> &'static [&'static str] {
        &["i", "arr"]
    }

    fn from_entry(entry: &Entry) -> FrootResult<Self> {
        Ok(Self {
            i: entry.get("i")?,
            arr: entry.get("arr")?,
        })
    }
}

#[derive(Debug, PartialEq)]
struct JaggedRow {
    n: i32,
    values: Vec<f32>,
}

impl FromEntry for JaggedRow {
    fn projection() -> &'static [&'static str] {
        &["n", "values"]
    }

    fn from_entry(entry: &Entry) -> FrootResult<Self> {
        Ok(Self {
            n: entry.get("n")?,
            values: entry.get_slice::<f32>("values")?.to_vec(),
        })
    }
}

#[derive(Debug, PartialEq)]
struct JaggedIntegerRow {
    n: i32,
    flags: Vec<bool>,
    deltas: Vec<i16>,
    ids: Vec<u64>,
}

impl FromEntry for JaggedIntegerRow {
    fn projection() -> &'static [&'static str] {
        &["n", "flags", "deltas", "ids"]
    }

    fn from_entry(entry: &Entry) -> FrootResult<Self> {
        Ok(Self {
            n: entry.get("n")?,
            flags: entry.get_slice::<bool>("flags")?.to_vec(),
            deltas: entry.get_slice::<i16>("deltas")?.to_vec(),
            ids: entry.get_slice::<u64>("ids")?.to_vec(),
        })
    }
}

#[derive(Debug, PartialEq)]
struct StringRow {
    id: i32,
    label: String,
}

impl FromEntry for StringRow {
    fn projection() -> &'static [&'static str] {
        &["id", "label"]
    }

    fn from_entry(entry: &Entry) -> FrootResult<Self> {
        Ok(Self {
            id: entry.get("id")?,
            label: entry.get("label")?,
        })
    }
}

#[derive(Debug)]
struct IntegerRow {
    flag: bool,
    i64v: i64,
    wide: [u64; 2],
    bits: [bool; 2],
}

#[derive(Debug, PartialEq)]
struct ObjectRowParticle {
    pt: f64,
    label: String,
}

impl FromDynamicObject for ObjectRowParticle {
    fn from_dynamic_object(value: &DynamicObject) -> Result<Self, Error> {
        Ok(Self {
            pt: value.get("pt")?,
            label: value.get("label")?,
        })
    }
}

#[derive(Debug, PartialEq)]
struct ObjectBranchRow {
    event: i32,
    final_state: ObjectRowParticle,
}

impl FromEntry for ObjectBranchRow {
    fn projection() -> &'static [&'static str] {
        &["event", "FinalState"]
    }

    fn from_entry(entry: &Entry) -> FrootResult<Self> {
        Ok(Self {
            event: entry.get("event")?,
            final_state: entry.cast_object("FinalState")?,
        })
    }
}

#[derive(Debug, PartialEq)]
struct CloneRowParticle {
    count: i32,
    label: String,
}

impl FromDynamicObject for CloneRowParticle {
    fn from_dynamic_object(value: &DynamicObject) -> Result<Self, Error> {
        Ok(Self {
            count: value.get("count")?,
            label: value.get("label")?,
        })
    }
}

#[derive(Debug, PartialEq)]
struct ClonesBranchRow {
    event: i32,
    clones: Vec<CloneRowParticle>,
}

impl FromEntry for ClonesBranchRow {
    fn projection() -> &'static [&'static str] {
        &["event", "clones"]
    }

    fn from_entry(entry: &Entry) -> FrootResult<Self> {
        Ok(Self {
            event: entry.get("event")?,
            clones: entry.cast_clones("clones")?,
        })
    }
}

impl FromEntry for IntegerRow {
    fn projection() -> &'static [&'static str] {
        &["flag", "i64v", "wide", "bits"]
    }

    fn from_entry(entry: &Entry) -> FrootResult<Self> {
        Ok(Self {
            flag: entry.get("flag")?,
            i64v: entry.get("i64v")?,
            wide: entry.get("wide")?,
            bits: entry.get("bits")?,
        })
    }
}

#[derive(Debug)]
struct MissingProjectionRow;

impl FromEntry for MissingProjectionRow {
    fn projection() -> &'static [&'static str] {
        &["missing"]
    }

    fn from_entry(_entry: &Entry) -> FrootResult<Self> {
        unreachable!("projection should fail before iteration")
    }
}

#[derive(Debug)]
struct MismatchRow;

impl FromEntry for MismatchRow {
    fn projection() -> &'static [&'static str] {
        &["x"]
    }

    fn from_entry(entry: &Entry) -> FrootResult<Self> {
        let _: i32 = entry.get("x")?;
        Ok(Self)
    }
}

#[test]
fn rows_decode_flat_owned_values() {
    let file = File::open(fixture_path("flat_primitives.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let rows = tree
        .rows::<FlatRow>()
        .unwrap()
        .skip(1)
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(
        rows,
        vec![
            FlatRow { i: 2, arr: [1, 11] },
            FlatRow { i: 3, arr: [2, 12] },
        ]
    );
}

#[test]
fn rows_size_hint_tracks_remaining_rows() {
    let file = File::open(fixture_path("flat_primitives.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();
    let mut rows = tree.rows::<FlatRow>().unwrap();

    assert_eq!(rows.size_hint(), (1, Some(3)));
    assert_eq!(
        rows.next().unwrap().unwrap(),
        FlatRow { i: 1, arr: [0, 10] }
    );
    assert_eq!(rows.size_hint(), (1, Some(2)));
    assert_eq!(
        rows.next().unwrap().unwrap(),
        FlatRow { i: 2, arr: [1, 11] }
    );
    assert_eq!(rows.size_hint(), (1, Some(1)));
    assert_eq!(
        rows.next().unwrap().unwrap(),
        FlatRow { i: 3, arr: [2, 12] }
    );
    assert_eq!(rows.size_hint(), (0, Some(0)));
    assert!(rows.next().is_none());
}

#[test]
fn rows_decode_jagged_owned_values() {
    let file = File::open(fixture_path("jagged_counts.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let rows = tree
        .rows::<JaggedRow>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(
        rows,
        vec![
            JaggedRow {
                n: 0,
                values: vec![],
            },
            JaggedRow {
                n: 1,
                values: vec![10.25],
            },
            JaggedRow {
                n: 3,
                values: vec![20.25, 21.25, 22.25],
            },
            JaggedRow {
                n: 2,
                values: vec![30.25, 31.25],
            },
            JaggedRow {
                n: 4,
                values: vec![40.25, 41.25, 42.25, 43.25],
            },
        ]
    );
}

#[test]
fn rows_decode_jagged_integer_values() {
    let file = File::open(fixture_path("jagged_integer_matrix.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let rows = tree
        .rows::<JaggedIntegerRow>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(
        rows,
        vec![
            JaggedIntegerRow {
                n: 0,
                flags: vec![],
                deltas: vec![],
                ids: vec![],
            },
            JaggedIntegerRow {
                n: 2,
                flags: vec![false, true],
                deltas: vec![9, 8],
                ids: vec![100_000_000_100, 100_000_000_101],
            },
            JaggedIntegerRow {
                n: 1,
                flags: vec![true],
                deltas: vec![19],
                ids: vec![100_000_000_200],
            },
            JaggedIntegerRow {
                n: 3,
                flags: vec![false, true, false],
                deltas: vec![29, 28, 27],
                ids: vec![100_000_000_300, 100_000_000_301, 100_000_000_302],
            },
        ]
    );
}

#[test]
fn rows_decode_string_values() {
    let file = File::open(fixture_path("strings.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let third = tree.rows::<StringRow>().unwrap().nth(2).unwrap().unwrap();

    assert_eq!(
        third,
        StringRow {
            id: 2,
            label: "L".repeat(300),
        }
    );
}

#[test]
fn rows_decode_extended_integer_values() {
    let file = File::open(fixture_path("integer_matrix.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let rows = tree
        .rows::<IntegerRow>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(rows.len(), 3);
    assert!(rows[0].flag);
    assert_eq!(rows[0].i64v, -10_000_000_000);
    assert_eq!(rows[0].wide, [20_000_000_000, 30_000_000_000]);
    assert_eq!(rows[0].bits, [true, false]);

    assert!(!rows[1].flag);
    assert_eq!(rows[1].i64v, -9_999_999_999);
    assert_eq!(rows[1].wide, [20_000_000_001, 30_000_000_001]);
    assert_eq!(rows[1].bits, [false, false]);

    assert!(rows[2].flag);
    assert_eq!(rows[2].i64v, -9_999_999_998);
    assert_eq!(rows[2].wide, [20_000_000_002, 30_000_000_002]);
    assert_eq!(rows[2].bits, [true, true]);
}

#[test]
fn rows_decode_object_branch_values() {
    let file = File::open(fixture_path("tree_objects.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let rows = tree
        .rows::<ObjectBranchRow>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(
        rows,
        vec![
            ObjectBranchRow {
                event: 1,
                final_state: ObjectRowParticle {
                    pt: 10.5,
                    label: "first".to_owned(),
                },
            },
            ObjectBranchRow {
                event: 2,
                final_state: ObjectRowParticle {
                    pt: 20.5,
                    label: "second".to_owned(),
                },
            },
        ]
    );
}

#[test]
fn rows_decode_clones_branch_values() {
    let file = File::open(fixture_path("tree_clones.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let rows = tree
        .rows::<ClonesBranchRow>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(
        rows,
        vec![
            ClonesBranchRow {
                event: 1,
                clones: vec![
                    CloneRowParticle {
                        count: 1,
                        label: "one".to_owned(),
                    },
                    CloneRowParticle {
                        count: 2,
                        label: "two".to_owned(),
                    },
                ],
            },
            ClonesBranchRow {
                event: 2,
                clones: vec![CloneRowParticle {
                    count: 3,
                    label: "three".to_owned(),
                }],
            },
        ]
    );
}

#[test]
fn rows_report_missing_projection_paths() {
    let file = File::open(fixture_path("flat_primitives.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let error = tree.rows::<MissingProjectionRow>().unwrap_err();

    match error {
        Error::MissingPath { path, .. } => assert_eq!(path, "missing"),
        other => panic!("unexpected error: {other:?}"),
    }
}

#[test]
fn rows_report_schema_mismatches_from_entry_decoding() {
    let file = File::open(fixture_path("flat_primitives.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let error = tree
        .rows::<MismatchRow>()
        .unwrap()
        .next()
        .unwrap()
        .unwrap_err();

    match error {
        Error::SchemaMismatch {
            expected, found, ..
        } => {
            assert_eq!(expected, ExpectedType::Rust("i32"));
            assert_eq!(found, FoundType::Primitive("Float_t".to_owned()));
        }
        other => panic!("unexpected error: {other:?}"),
    }
}
