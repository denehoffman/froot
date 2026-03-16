use std::cell::Cell;
use std::path::PathBuf;

use froot::{
    DynamicField, DynamicObject, DynamicValue, Error, File, FoundType, FromDynamicObject,
    LorentzVectorObject, Result as FrootResult, RootObjectDecoder,
};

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
struct SelectedParticle {
    pt: f64,
    label: String,
}

impl FromDynamicObject for SelectedParticle {
    fn from_dynamic_object(value: &DynamicObject) -> Result<Self, Error> {
        Ok(Self {
            pt: value.get("pt")?,
            label: value.get("label")?,
        })
    }
}

#[derive(Debug, PartialEq)]
struct SelectedCloneParticle {
    count: i32,
    label: String,
}

#[derive(Debug, PartialEq)]
struct SelectedLorentzParticle {
    p: (f64, f64, f64),
    e: f64,
}

#[derive(Debug, PartialEq)]
struct SelectedVectorObject {
    id: i32,
    items: Vec<i32>,
    label: String,
}

#[derive(Debug, PartialEq)]
struct SelectedStringVectorObject {
    id: i32,
    items: Vec<String>,
    label: String,
}

#[derive(Debug, PartialEq)]
struct SelectedSplitStringInner {
    note: String,
}

impl FromDynamicObject for SelectedSplitStringInner {
    fn from_dynamic_object(value: &DynamicObject) -> Result<Self, Error> {
        Ok(Self {
            note: value.get("note")?,
        })
    }
}

#[derive(Debug, PartialEq)]
struct SelectedSplitStringValue {
    id: i32,
    label: String,
    inner: SelectedSplitStringInner,
}

impl FromDynamicObject for SelectedSplitStringValue {
    fn from_dynamic_object(value: &DynamicObject) -> Result<Self, Error> {
        Ok(Self {
            id: value.get("id")?,
            label: value.get("label")?,
            inner: value.get_object("inner")?.cast()?,
        })
    }
}

#[derive(Debug, PartialEq)]
struct SelectedSplitArrayInner {
    axes: [f32; 3],
}

impl FromDynamicObject for SelectedSplitArrayInner {
    fn from_dynamic_object(value: &DynamicObject) -> Result<Self, Error> {
        Ok(Self {
            axes: value.get_array("axes")?,
        })
    }
}

#[derive(Debug, PartialEq)]
struct SelectedSplitArrayValue {
    id: i32,
    coords: [f64; 2],
    inner: SelectedSplitArrayInner,
}

impl FromDynamicObject for SelectedSplitArrayValue {
    fn from_dynamic_object(value: &DynamicObject) -> Result<Self, Error> {
        Ok(Self {
            id: value.get("id")?,
            coords: value.get_array("coords")?,
            inner: value.get_object("inner")?.cast()?,
        })
    }
}

#[derive(Debug, PartialEq)]
struct SelectedSplitIntegerInner {
    bits: [bool; 2],
    wide: [u64; 2],
}

impl FromDynamicObject for SelectedSplitIntegerInner {
    fn from_dynamic_object(value: &DynamicObject) -> Result<Self, Error> {
        Ok(Self {
            bits: value.get_array("bits")?,
            wide: value.get_array("wide")?,
        })
    }
}

#[derive(Debug, PartialEq)]
struct SelectedSplitIntegerValue {
    flag: bool,
    i16v: i16,
    u16v: u16,
    i64v: i64,
    u64v: u64,
    inner: SelectedSplitIntegerInner,
}

impl FromDynamicObject for SelectedSplitIntegerValue {
    fn from_dynamic_object(value: &DynamicObject) -> Result<Self, Error> {
        Ok(Self {
            flag: value.get("flag")?,
            i16v: value.get("i16v")?,
            u16v: value.get("u16v")?,
            i64v: value.get("i64v")?,
            u64v: value.get("u64v")?,
            inner: value.get_object("inner")?.cast()?,
        })
    }
}

#[derive(Debug, PartialEq)]
struct SelectedSplitStlInner {
    id: i32,
    values: Vec<i32>,
    labels: Vec<String>,
}

impl FromDynamicObject for SelectedSplitStlInner {
    fn from_dynamic_object(value: &DynamicObject) -> Result<Self, Error> {
        Ok(Self {
            id: value.get("id")?,
            values: value.get_vec("values")?,
            labels: value.get_vec("labels")?,
        })
    }
}

#[derive(Debug, PartialEq)]
struct SelectedSplitStlValue {
    event: i32,
    inner: SelectedSplitStlInner,
}

impl FromDynamicObject for SelectedSplitStlValue {
    fn from_dynamic_object(value: &DynamicObject) -> Result<Self, Error> {
        Ok(Self {
            event: value.get("event")?,
            inner: value.get_object("inner")?.cast()?,
        })
    }
}

#[derive(Debug, PartialEq)]
struct SelectedSplitVectorPoint {
    x: f64,
    y: f64,
}

#[derive(Debug, PartialEq)]
struct SelectedSplitVectorInner {
    points: Vec<SelectedSplitVectorPoint>,
}

impl FromDynamicObject for SelectedSplitVectorInner {
    fn from_dynamic_object(value: &DynamicObject) -> Result<Self, Error> {
        Ok(Self {
            points: object_array_points(value, "points")
                .into_iter()
                .map(|(x, y)| SelectedSplitVectorPoint { x, y })
                .collect(),
        })
    }
}

#[derive(Debug, PartialEq)]
struct SelectedSplitVectorValue {
    id: i32,
    inner: SelectedSplitVectorInner,
}

impl FromDynamicObject for SelectedSplitVectorValue {
    fn from_dynamic_object(value: &DynamicObject) -> Result<Self, Error> {
        Ok(Self {
            id: value.get("id")?,
            inner: value.get_object("inner")?.cast()?,
        })
    }
}

impl FromDynamicObject for SelectedStringVectorObject {
    fn from_dynamic_object(value: &DynamicObject) -> Result<Self, Error> {
        Ok(Self {
            id: value.get("id")?,
            items: value.get_vec("items")?,
            label: value.get("label")?,
        })
    }
}

impl FromDynamicObject for SelectedVectorObject {
    fn from_dynamic_object(value: &DynamicObject) -> Result<Self, Error> {
        Ok(Self {
            id: value.get("id")?,
            items: value.get_vec("items")?,
            label: value.get("label")?,
        })
    }
}

struct UnsupportedSelectionDecoder {
    next_event: Cell<i32>,
}

impl UnsupportedSelectionDecoder {
    fn new() -> Self {
        Self {
            next_event: Cell::new(1),
        }
    }
}

struct UnsupportedClonesSelectionDecoder {
    next_item: Cell<i32>,
}

impl UnsupportedClonesSelectionDecoder {
    fn new() -> Self {
        Self {
            next_item: Cell::new(1),
        }
    }
}

impl RootObjectDecoder for UnsupportedClonesSelectionDecoder {
    fn class_name(&self) -> &str {
        "DemoUnsupportedClone"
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
        let index = self.next_item.get();
        self.next_item.set(index + 1);
        let label = match index {
            1 => "first",
            2 => "second",
            _ => "third",
        };

        Ok(DynamicObject::new(
            "DemoUnsupportedClone",
            name,
            title,
            vec![
                DynamicField::new("decoded_index", "", index.into()),
                DynamicField::new("label", "", label.into()),
            ],
        ))
    }
}

impl RootObjectDecoder for UnsupportedSelectionDecoder {
    fn class_name(&self) -> &str {
        "DemoUnsupportedTreeObject"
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
        let event = self.next_event.get();
        self.next_event.set(event + 1);
        let label = if event == 1 { "first" } else { "second" };

        Ok(DynamicObject::new(
            "DemoUnsupportedTreeObject",
            name,
            title,
            vec![
                DynamicField::new("decoded_event", "", event.into()),
                DynamicField::new("label", "", label.into()),
            ],
        ))
    }
}

impl FromDynamicObject for SelectedCloneParticle {
    fn from_dynamic_object(value: &DynamicObject) -> Result<Self, Error> {
        Ok(Self {
            count: value.get("count")?,
            label: value.get("label")?,
        })
    }
}

impl FromDynamicObject for SelectedLorentzParticle {
    fn from_dynamic_object(value: &DynamicObject) -> Result<Self, Error> {
        let value = value.cast::<LorentzVectorObject>()?;
        Ok(Self {
            p: (value.x(), value.y(), value.z()),
            e: value.e(),
        })
    }
}

#[test]
fn selects_flat_entries_and_decodes_values_by_name() {
    let file = File::open(fixture_path("flat_primitives.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let entries = tree
        .select(["i", "x", "arr"])
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(entries.len(), 3);
    assert_eq!(entries[0].entry_index(), 0);
    assert_eq!(entries[0].get::<i32>("i").unwrap(), 1);
    assert_eq!(entries[0].get::<f32>("x").unwrap(), 0.5);
    assert_eq!(entries[0].get::<[i32; 2]>("arr").unwrap(), [0, 10]);

    assert_eq!(entries[2].entry_index(), 2);
    assert_eq!(entries[2].get::<i32>("i").unwrap(), 3);
    assert_eq!(entries[2].get::<f32>("x").unwrap(), 2.5);
    assert_eq!(entries[2].get::<[i32; 2]>("arr").unwrap(), [2, 12]);
}

#[test]
fn selection_supports_standard_iterator_adapters() {
    let file = File::open(fixture_path("flat_primitives.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let entries = tree
        .select(["y", "arr"])
        .unwrap()
        .skip(1)
        .take(1)
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].entry_index(), 1);
    assert_eq!(entries[0].get::<f64>("y").unwrap(), 11.0);
    assert_eq!(entries[0].get::<[i32; 2]>("arr").unwrap(), [1, 11]);
}

#[test]
fn selects_extended_integer_and_bool_entries() {
    let file = File::open(fixture_path("integer_matrix.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let entries = tree
        .select(["flag", "i16v", "u64v", "bits", "wide"])
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(entries.len(), 3);

    assert!(entries[0].get::<bool>("flag").unwrap());
    assert_eq!(entries[0].get::<i16>("i16v").unwrap(), -1000);
    assert_eq!(entries[0].get::<u64>("u64v").unwrap(), 10_000_000_000);
    assert_eq!(entries[0].get::<[bool; 2]>("bits").unwrap(), [true, false]);
    assert_eq!(
        entries[0].get::<[u64; 2]>("wide").unwrap(),
        [20_000_000_000, 30_000_000_000]
    );

    assert!(entries[2].get::<bool>("flag").unwrap());
    assert_eq!(entries[2].get::<i16>("i16v").unwrap(), -998);
    assert_eq!(entries[2].get::<u64>("u64v").unwrap(), 10_000_000_002);
    assert_eq!(entries[2].get::<[bool; 2]>("bits").unwrap(), [true, true]);
    assert_eq!(
        entries[2].get::<[u64; 2]>("wide").unwrap(),
        [20_000_000_002, 30_000_000_002]
    );
}

#[test]
fn selection_size_hint_tracks_remaining_entries() {
    let file = File::open(fixture_path("flat_primitives.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();
    let mut selection = tree.select(["i", "x"]).unwrap();

    assert_eq!(selection.size_hint(), (1, Some(3)));
    let first = selection.next().unwrap().unwrap();
    assert_eq!(first.entry_index(), 0);
    assert_eq!(selection.size_hint(), (1, Some(2)));
    let second = selection.next().unwrap().unwrap();
    assert_eq!(second.entry_index(), 1);
    assert_eq!(selection.size_hint(), (1, Some(1)));
    let third = selection.next().unwrap().unwrap();
    assert_eq!(third.entry_index(), 2);
    assert_eq!(selection.size_hint(), (0, Some(0)));
    assert!(selection.next().is_none());
}

#[test]
fn selection_supports_nth_across_large_skips() {
    let file = File::open(fixture_path("codec_zlib.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let entry = tree
        .select(["i", "y", "arr"])
        .unwrap()
        .nth(200)
        .unwrap()
        .unwrap();

    assert_eq!(entry.entry_index(), 200);
    assert_eq!(entry.get::<i32>("i").unwrap(), 201);
    assert_eq!(entry.get::<f64>("y").unwrap(), 210.0);
    assert_eq!(entry.get::<[i32; 2]>("arr").unwrap(), [200, 210]);
}

#[test]
fn selection_nth_supports_jagged_entries() {
    let file = File::open(fixture_path("jagged_counts.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let entry = tree
        .select(["n", "values", "tags"])
        .unwrap()
        .nth(2)
        .unwrap()
        .unwrap();

    assert_eq!(entry.entry_index(), 2);
    assert_eq!(entry.get::<i32>("n").unwrap(), 3);
    assert_eq!(
        entry.get_slice::<f32>("values").unwrap(),
        &[20.25, 21.25, 22.25]
    );
    assert_eq!(entry.get_slice::<i32>("tags").unwrap(), &[200, 201, 202]);
}

#[test]
fn selects_clones_array_entries() {
    let file = File::open(fixture_path("tree_clones.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let entries = tree
        .select(["event", "clones"])
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].get::<i32>("event").unwrap(), 1);
    let clones = entries[0].get_clones("clones").unwrap();
    assert_eq!(clones.element_class_name(), "DemoTreeClone");
    assert_eq!(clones.items().len(), 2);
    assert_eq!(clones.items()[0].get::<i32>("count").unwrap(), 1);
    assert_eq!(clones.items()[0].get::<String>("label").unwrap(), "one");
    let typed = clones
        .iter_cast::<SelectedCloneParticle>()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    assert_eq!(
        typed,
        vec![
            SelectedCloneParticle {
                count: 1,
                label: "one".to_owned(),
            },
            SelectedCloneParticle {
                count: 2,
                label: "two".to_owned(),
            },
        ]
    );
    assert_eq!(entries[1].get::<i32>("event").unwrap(), 2);
    let second = entries[1].get_clones("clones").unwrap();
    assert_eq!(second.items().len(), 1);
    let second_typed = second.cast_items::<SelectedCloneParticle>().unwrap();
    assert_eq!(
        second_typed,
        vec![SelectedCloneParticle {
            count: 3,
            label: "three".to_owned(),
        }]
    );

    let typed_from_entry = entries[0]
        .cast_clones::<SelectedCloneParticle>("clones")
        .unwrap();
    assert_eq!(
        typed_from_entry,
        vec![
            SelectedCloneParticle {
                count: 1,
                label: "one".to_owned(),
            },
            SelectedCloneParticle {
                count: 2,
                label: "two".to_owned(),
            },
        ]
    );
}

#[test]
fn selects_objectwise_clones_array_entries() {
    let file = File::open(fixture_path("tree_clones_lorentz.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let entries = tree
        .select(["clones"])
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(entries.len(), 2);
    let first = entries[0].get_clones("clones").unwrap();
    assert_eq!(first.element_class_name(), "TLorentzVector");
    assert_eq!(first.items().len(), 2);
    assert_eq!(first.items()[0].get::<f64>("fE").unwrap(), 4.0);
    let typed = first
        .iter_cast::<SelectedLorentzParticle>()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    assert_eq!(
        typed,
        vec![
            SelectedLorentzParticle {
                p: (1.0, 2.0, 3.0),
                e: 4.0,
            },
            SelectedLorentzParticle {
                p: (-1.5, 0.5, 2.5),
                e: 5.5,
            },
        ]
    );

    let second_typed = entries[1]
        .cast_clones::<SelectedLorentzParticle>("clones")
        .unwrap();
    assert_eq!(
        second_typed,
        vec![SelectedLorentzParticle {
            p: (0.25, -0.5, 1.25),
            e: 2.0,
        }]
    );
}

#[test]
fn selects_object_entries() {
    let file = File::open(fixture_path("tree_objects.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let entries = tree
        .select(["event", "FinalState"])
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].get::<i32>("event").unwrap(), 1);
    let object = entries[0].get_object("FinalState").unwrap();
    assert_eq!(object.class_name(), "DemoTreeObject");
    assert_eq!(object.get::<f64>("pt").unwrap(), 10.5);
    assert_eq!(object.get_array::<f64, 2>("coords").unwrap(), [1.0, 2.0]);
    let typed: SelectedParticle = object.cast().unwrap();
    assert_eq!(
        typed,
        SelectedParticle {
            pt: 10.5,
            label: "first".to_owned(),
        }
    );
    assert_eq!(entries[1].get::<i32>("event").unwrap(), 2);
    let typed = entries[1]
        .get_object("FinalState")
        .unwrap()
        .cast::<SelectedParticle>()
        .unwrap();
    assert_eq!(
        typed,
        SelectedParticle {
            pt: 20.5,
            label: "second".to_owned(),
        }
    );

    let typed_from_entry = entries[0]
        .cast_object::<SelectedParticle>("FinalState")
        .unwrap();
    assert_eq!(
        typed_from_entry,
        SelectedParticle {
            pt: 10.5,
            label: "first".to_owned(),
        }
    );
}

#[test]
fn selects_simple_split_object_tree_branches() {
    let file = File::open(fixture_path("unsupported_split_object.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let entries = tree
        .select(["a", "value.b"])
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(entries.len(), 3);
    assert_eq!(entries[0].get::<i32>("value.a").unwrap(), 1);
    assert_eq!(entries[0].get::<f32>("value.b").unwrap(), 0.5);
    assert_eq!(entries[1].get::<i32>("value.a").unwrap(), 2);
    assert_eq!(entries[1].get::<f32>("value.b").unwrap(), 1.5);
    assert_eq!(entries[2].get::<i32>("value.a").unwrap(), 3);
    assert_eq!(entries[2].get::<f32>("value.b").unwrap(), 2.5);
}

#[test]
fn selects_nested_split_object_tree_branches() {
    let file = File::open(fixture_path("nested_split_object.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let entries = tree
        .select(["id", "value.point.x", "point.y"])
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(entries.len(), 3);
    assert_eq!(entries[0].get::<i32>("value.id").unwrap(), 10);
    assert_eq!(entries[0].get::<f64>("value.point.x").unwrap(), 1.25);
    assert_eq!(entries[0].get::<f64>("value.point.y").unwrap(), 2.5);
    assert_eq!(entries[1].get::<i32>("value.id").unwrap(), 11);
    assert_eq!(entries[1].get::<f64>("value.point.x").unwrap(), 2.25);
    assert_eq!(entries[1].get::<f64>("value.point.y").unwrap(), 4.5);
    assert_eq!(entries[2].get::<i32>("value.id").unwrap(), 12);
    assert_eq!(entries[2].get::<f64>("value.point.x").unwrap(), 3.25);
    assert_eq!(entries[2].get::<f64>("value.point.y").unwrap(), 6.5);
}

#[test]
fn selects_split_base_object_tree_branches() {
    let file = File::open(fixture_path("split_base_object.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let rows = tree
        .select(["value"]) // reconstructed split parent
        .unwrap()
        .map(|entry| {
            let entry = entry?;
            let value = entry.get_object("value")?;
            let point = value.get_object("point")?;
            Ok::<_, Error>((
                value.get::<i32>("id")?,
                value.get::<String>("label")?,
                point.get::<f64>("x")?,
                point.get::<f64>("y")?,
                value.get::<bool>("flag")?,
            ))
        })
        .collect::<Result<Vec<_>, _>>()
        .unwrap();

    assert_eq!(
        rows,
        vec![
            (10, "alpha".to_owned(), 1.25, 2.5, true),
            (11, "".to_owned(), 2.25, 4.5, false),
            (12, "omega value".to_owned(), 3.25, 6.5, true),
        ]
    );

    let suffix_rows = tree
        .select(["value.label", "value.point.x", "value.flag"])
        .unwrap()
        .map(|entry| {
            let entry = entry?;
            Ok::<_, Error>((
                entry.get::<String>("value.label")?,
                entry.get::<f64>("value.point.x")?,
                entry.get::<bool>("value.flag")?,
            ))
        })
        .collect::<Result<Vec<_>, _>>()
        .unwrap();

    assert_eq!(
        suffix_rows,
        vec![
            ("alpha".to_owned(), 1.25, true),
            ("".to_owned(), 2.25, false),
            ("omega value".to_owned(), 3.25, true),
        ]
    );
}

#[test]
fn selects_reconstructed_nested_split_objects() {
    let file = File::open(fixture_path("nested_split_object.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let entries = tree
        .select(["value"])
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(entries.len(), 3);

    let first = entries[0].get_object("value").unwrap();
    assert_eq!(first.get::<i32>("id").unwrap(), 10);
    let point = first.get_object("point").unwrap();
    assert_eq!(point.get::<f64>("x").unwrap(), 1.25);
    assert_eq!(point.get::<f64>("y").unwrap(), 2.5);

    let third = entries[2].get_object("value").unwrap();
    assert_eq!(third.get::<i32>("id").unwrap(), 12);
    let point = third.get_object("point").unwrap();
    assert_eq!(point.get::<f64>("x").unwrap(), 3.25);
    assert_eq!(point.get::<f64>("y").unwrap(), 6.5);
}

#[test]
fn selects_split_tstring_object_tree_branches() {
    let file = File::open(fixture_path("split_tstring_object.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let entries = tree
        .select(["id", "label", "value.inner.note"])
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(entries.len(), 3);
    assert_eq!(entries[0].get::<i32>("value.id").unwrap(), 1);
    assert_eq!(entries[0].get::<String>("value.label").unwrap(), "alpha");
    assert_eq!(
        entries[0].get::<String>("value.inner.note").unwrap(),
        "first"
    );
    assert_eq!(entries[1].get::<i32>("value.id").unwrap(), 2);
    assert_eq!(entries[1].get::<String>("value.label").unwrap(), "");
    assert_eq!(
        entries[1].get::<String>("value.inner.note").unwrap(),
        "second note"
    );
    assert_eq!(entries[2].get::<i32>("value.id").unwrap(), 3);
    assert_eq!(
        entries[2].get::<String>("value.label").unwrap(),
        "omega value"
    );
    assert_eq!(
        entries[2].get::<String>("value.inner.note").unwrap(),
        "third"
    );
}

#[test]
fn selects_split_array_object_tree_branches() {
    let file = File::open(fixture_path("split_array_object.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let entries = tree
        .select(["id", "coords", "value.inner.axes"])
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(entries.len(), 3);
    assert_eq!(entries[0].get::<i32>("value.id").unwrap(), 1);
    assert_eq!(
        entries[0].get::<[f64; 2]>("value.coords").unwrap(),
        [1.0, 1.5]
    );
    assert_eq!(
        entries[0].get::<[f32; 3]>("value.inner.axes").unwrap(),
        [10.0, 11.0, 12.0]
    );
    assert_eq!(entries[1].get::<i32>("value.id").unwrap(), 2);
    assert_eq!(
        entries[1].get::<[f64; 2]>("value.coords").unwrap(),
        [-2.0, -2.5]
    );
    assert_eq!(
        entries[1].get::<[f32; 3]>("value.inner.axes").unwrap(),
        [20.0, 21.0, 22.0]
    );
    assert_eq!(entries[2].get::<i32>("value.id").unwrap(), 3);
    assert_eq!(
        entries[2].get::<[f64; 2]>("value.coords").unwrap(),
        [3.0, 3.5]
    );
    assert_eq!(
        entries[2].get::<[f32; 3]>("value.inner.axes").unwrap(),
        [30.0, 31.0, 32.0]
    );
}

#[test]
fn selects_split_integer_object_tree_branches() {
    let file = File::open(fixture_path("split_integer_object.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let entries = tree
        .select([
            "flag",
            "i16v",
            "u16v",
            "i64v",
            "u64v",
            "bits",
            "value.inner.wide",
        ])
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(entries.len(), 3);
    assert!(entries[0].get::<bool>("value.flag").unwrap());
    assert_eq!(entries[0].get::<i16>("value.i16v").unwrap(), -1000);
    assert_eq!(entries[0].get::<u16>("value.u16v").unwrap(), 2000);
    assert_eq!(
        entries[0].get::<i64>("value.i64v").unwrap(),
        -10_000_000_000
    );
    assert_eq!(entries[0].get::<u64>("value.u64v").unwrap(), 10_000_000_000);
    assert_eq!(
        entries[0].get::<[bool; 2]>("value.inner.bits").unwrap(),
        [true, false]
    );
    assert_eq!(
        entries[0].get::<[u64; 2]>("value.inner.wide").unwrap(),
        [20_000_000_000, 30_000_000_000]
    );

    assert!(!entries[1].get::<bool>("value.flag").unwrap());
    assert_eq!(entries[1].get::<i16>("value.i16v").unwrap(), -999);
    assert_eq!(entries[1].get::<u16>("value.u16v").unwrap(), 2001);
    assert_eq!(entries[1].get::<i64>("value.i64v").unwrap(), -9_999_999_999);
    assert_eq!(entries[1].get::<u64>("value.u64v").unwrap(), 10_000_000_001);
    assert_eq!(
        entries[1].get::<[bool; 2]>("value.inner.bits").unwrap(),
        [false, false]
    );
    assert_eq!(
        entries[1].get::<[u64; 2]>("value.inner.wide").unwrap(),
        [20_000_000_001, 30_000_000_001]
    );
}

#[test]
fn selects_split_jagged_object_tree_branches() {
    let file = File::open(fixture_path("split_jagged_object.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let entries = tree
        .select([
            "value.n",
            "value.samples",
            "value.inner.m",
            "value.inner.weights",
        ])
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(entries.len(), 3);

    assert_eq!(entries[0].get::<i32>("value.n").unwrap(), 0);
    assert_eq!(entries[0].get_slice::<f64>("value.samples").unwrap(), &[]);
    assert_eq!(entries[0].get::<i32>("value.inner.m").unwrap(), 1);
    assert_eq!(
        entries[0].get_slice::<f32>("value.inner.weights").unwrap(),
        &[10.5]
    );

    assert_eq!(entries[1].get::<i32>("value.n").unwrap(), 2);
    assert_eq!(
        entries[1].get_slice::<f64>("value.samples").unwrap(),
        &[1.25, 2.5]
    );
    assert_eq!(entries[1].get::<i32>("value.inner.m").unwrap(), 3);
    assert_eq!(
        entries[1].get_slice::<f32>("value.inner.weights").unwrap(),
        &[20.5, 21.5, 22.5]
    );

    assert_eq!(entries[2].get::<i32>("value.n").unwrap(), 3);
    assert_eq!(
        entries[2].get_slice::<f64>("value.samples").unwrap(),
        &[-1.0, -2.0, -3.0]
    );
    assert_eq!(entries[2].get::<i32>("value.inner.m").unwrap(), 2);
    assert_eq!(
        entries[2].get_slice::<f32>("value.inner.weights").unwrap(),
        &[30.5, 31.5]
    );
}

#[test]
fn selects_reconstructed_split_jagged_objects() {
    let file = File::open(fixture_path("split_jagged_object.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let entries = tree
        .select(["value"])
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(entries.len(), 3);

    let first = entries[0].get_object("value").unwrap();
    assert_eq!(first.get::<i32>("n").unwrap(), 0);
    assert_eq!(first.get_vec::<f64>("samples").unwrap(), Vec::<f64>::new());
    let inner = first.get_object("inner").unwrap();
    assert_eq!(inner.get::<i32>("m").unwrap(), 1);
    assert_eq!(inner.get_vec::<f32>("weights").unwrap(), vec![10.5]);

    let second = entries[1].get_object("value").unwrap();
    assert_eq!(second.get::<i32>("n").unwrap(), 2);
    assert_eq!(second.get_vec::<f64>("samples").unwrap(), vec![1.25, 2.5]);
    let inner = second.get_object("inner").unwrap();
    assert_eq!(inner.get::<i32>("m").unwrap(), 3);
    assert_eq!(
        inner.get_vec::<f32>("weights").unwrap(),
        vec![20.5, 21.5, 22.5]
    );
}

#[test]
fn selects_reconstructed_split_tstring_objects() {
    let file = File::open(fixture_path("split_tstring_object.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let entries = tree
        .select(["value"])
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(entries.len(), 3);
    let first = entries[0].get_object("value").unwrap();
    assert_eq!(first.get::<String>("label").unwrap(), "alpha");
    assert_eq!(
        first
            .get_object("inner")
            .unwrap()
            .get::<String>("note")
            .unwrap(),
        "first"
    );

    let typed = entries[2]
        .cast_object::<SelectedSplitStringValue>("value")
        .unwrap();
    assert_eq!(
        typed,
        SelectedSplitStringValue {
            id: 3,
            label: "omega value".to_owned(),
            inner: SelectedSplitStringInner {
                note: "third".to_owned(),
            },
        }
    );
}

#[test]
fn selects_reconstructed_split_array_objects() {
    let file = File::open(fixture_path("split_array_object.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let entries = tree
        .select(["value"])
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(entries.len(), 3);
    let first = entries[0].get_object("value").unwrap();
    assert_eq!(first.get_array::<f64, 2>("coords").unwrap(), [1.0, 1.5]);
    assert_eq!(
        first
            .get_object("inner")
            .unwrap()
            .get_array::<f32, 3>("axes")
            .unwrap(),
        [10.0, 11.0, 12.0]
    );

    let typed = entries[1]
        .cast_object::<SelectedSplitArrayValue>("value")
        .unwrap();
    assert_eq!(
        typed,
        SelectedSplitArrayValue {
            id: 2,
            coords: [-2.0, -2.5],
            inner: SelectedSplitArrayInner {
                axes: [20.0, 21.0, 22.0],
            },
        }
    );
}

#[test]
fn selects_reconstructed_split_integer_objects() {
    let file = File::open(fixture_path("split_integer_object.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let entries = tree
        .select(["value"])
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(entries.len(), 3);
    let first = entries[0].get_object("value").unwrap();
    assert!(first.get::<bool>("flag").unwrap());
    assert_eq!(
        first
            .get_object("inner")
            .unwrap()
            .get_array::<bool, 2>("bits")
            .unwrap(),
        [true, false]
    );

    let typed = entries[2]
        .cast_object::<SelectedSplitIntegerValue>("value")
        .unwrap();
    assert_eq!(
        typed,
        SelectedSplitIntegerValue {
            flag: true,
            i16v: -998,
            u16v: 2002,
            i64v: -9_999_999_998,
            u64v: 10_000_000_002,
            inner: SelectedSplitIntegerInner {
                bits: [true, true],
                wide: [20_000_000_002, 30_000_000_002],
            },
        }
    );
}

#[test]
fn selects_split_stl_object_tree_branches() {
    let file = File::open(fixture_path("split_stl_object.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let entries = tree
        .select(["value.inner.values", "value.inner.labels"])
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(
        entries[0].get_vec::<i32>("value.inner.values").unwrap(),
        vec![1, 2]
    );
    assert_eq!(
        entries[0].get_vec::<String>("value.inner.labels").unwrap(),
        vec!["alpha".to_owned(), "beta".to_owned()]
    );

    assert!(
        entries[2]
            .get_vec::<String>("value.inner.labels")
            .unwrap()
            .is_empty()
    );
}

#[test]
fn selects_reconstructed_split_stl_objects() {
    let file = File::open(fixture_path("split_stl_object.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let entries = tree
        .select(["value"])
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    let first = entries[0].get_object("value").unwrap();
    assert_eq!(first.get::<i32>("event").unwrap(), 1);
    let inner = first.get_object("inner").unwrap();
    assert_eq!(inner.get::<i32>("id").unwrap(), 10);
    assert_eq!(inner.get_vec::<i32>("values").unwrap(), vec![1, 2]);
    assert_eq!(
        inner.get_vec::<String>("labels").unwrap(),
        vec!["alpha".to_owned(), "beta".to_owned()]
    );

    let typed = tree
        .select(["value"])
        .unwrap()
        .map(|entry| entry.and_then(|entry| entry.cast_object::<SelectedSplitStlValue>("value")))
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(
        typed,
        vec![
            SelectedSplitStlValue {
                event: 1,
                inner: SelectedSplitStlInner {
                    id: 10,
                    values: vec![1, 2],
                    labels: vec!["alpha".to_owned(), "beta".to_owned()],
                },
            },
            SelectedSplitStlValue {
                event: 2,
                inner: SelectedSplitStlInner {
                    id: 11,
                    values: vec![],
                    labels: vec!["solo".to_owned()],
                },
            },
            SelectedSplitStlValue {
                event: 3,
                inner: SelectedSplitStlInner {
                    id: 12,
                    values: vec![-1, -2, -3],
                    labels: vec![],
                },
            },
        ]
    );
}

#[test]
fn selects_split_object_vector_tree_branches() {
    let file = File::open(fixture_path("split_object_vector_object.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let entries = tree
        .select(["value.inner.points.x", "value.inner.points.y"])
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(
        entries[0].get_slice::<f64>("value.inner.points.x").unwrap(),
        &[1.0, 3.0]
    );
    assert_eq!(
        entries[2].get_slice::<f64>("value.inner.points.y").unwrap(),
        &[-2.5]
    );
}

#[test]
fn selects_reconstructed_split_object_vector_objects() {
    let file = File::open(fixture_path("split_object_vector_object.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let entries = tree
        .select(["value"])
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    let first = entries[0].get_object("value").unwrap();
    assert_eq!(first.get::<i32>("id").unwrap(), 1);
    assert_eq!(
        object_array_points(first.get_object("inner").unwrap(), "points"),
        vec![(1.0, 2.0), (3.0, 4.0)]
    );

    let typed = tree
        .select(["value"])
        .unwrap()
        .map(|entry| entry.and_then(|entry| entry.cast_object::<SelectedSplitVectorValue>("value")))
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(
        typed,
        vec![
            SelectedSplitVectorValue {
                id: 1,
                inner: SelectedSplitVectorInner {
                    points: vec![
                        SelectedSplitVectorPoint { x: 1.0, y: 2.0 },
                        SelectedSplitVectorPoint { x: 3.0, y: 4.0 },
                    ],
                },
            },
            SelectedSplitVectorValue {
                id: 2,
                inner: SelectedSplitVectorInner { points: vec![] },
            },
            SelectedSplitVectorValue {
                id: 3,
                inner: SelectedSplitVectorInner {
                    points: vec![SelectedSplitVectorPoint { x: -1.5, y: -2.5 }],
                },
            },
        ]
    );
}

#[test]
fn selects_composite_object_entries() {
    let file = File::open(fixture_path("tree_composite_objects.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let entries = tree
        .select(["event", "FinalState"])
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].get::<i32>("event").unwrap(), 1);
    let first = entries[0].get_object("FinalState").unwrap();
    assert_eq!(first.class_name(), "DemoTreeComposite");
    assert_eq!(first.get::<i32>("id").unwrap(), 42);
    assert_eq!(first.get::<String>("note").unwrap(), "base-one");
    assert!(first.get::<bool>("flag").unwrap());
    let point = first.get_object("point").unwrap();
    assert_eq!(point.get::<f64>("x").unwrap(), -1.5);
    assert_eq!(point.get::<f64>("y").unwrap(), 9.25);

    let second = entries[1].get_object("FinalState").unwrap();
    assert_eq!(second.get::<i32>("id").unwrap(), 77);
    assert_eq!(second.get::<String>("note").unwrap(), "base-two");
    assert!(!second.get::<bool>("flag").unwrap());
}

#[test]
fn selects_object_entries_with_vector_fields() {
    let file = File::open(fixture_path("tree_stl_vector_object.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let entries = tree
        .select(["event", "FinalState"])
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].get::<i32>("event").unwrap(), 1);
    let first = entries[0].get_object("FinalState").unwrap();
    assert_eq!(first.class_name(), "DemoTreeVectorObject");
    assert_eq!(first.get::<i32>("id").unwrap(), 11);
    assert_eq!(first.get_vec::<i32>("items").unwrap(), vec![1, 2]);
    assert_eq!(first.get::<String>("label").unwrap(), "first");
    let typed = entries[0]
        .cast_object::<SelectedVectorObject>("FinalState")
        .unwrap();
    assert_eq!(
        typed,
        SelectedVectorObject {
            id: 11,
            items: vec![1, 2],
            label: "first".to_owned(),
        }
    );

    assert_eq!(entries[1].get::<i32>("event").unwrap(), 2);
    let second = entries[1].get_object("FinalState").unwrap();
    assert_eq!(second.get::<i32>("id").unwrap(), 22);
    assert_eq!(second.get_vec::<i32>("items").unwrap(), vec![3, 5, 8]);
    assert_eq!(second.get::<String>("label").unwrap(), "second");
}

#[test]
fn selects_object_entries_with_tstring_vector_fields() {
    let file = File::open(fixture_path("tree_stl_tstring_object.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let entries = tree
        .select(["event", "FinalState"])
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].get::<i32>("event").unwrap(), 1);
    let first = entries[0].get_object("FinalState").unwrap();
    assert_eq!(first.class_name(), "DemoTreeStringVectorObject");
    assert_eq!(first.get::<i32>("id").unwrap(), 101);
    assert_eq!(
        first.get_vec::<String>("items").unwrap(),
        vec!["red".to_owned(), "green".to_owned()]
    );
    assert_eq!(first.get::<String>("label").unwrap(), "first");
    let typed = entries[0]
        .cast_object::<SelectedStringVectorObject>("FinalState")
        .unwrap();
    assert_eq!(
        typed,
        SelectedStringVectorObject {
            id: 101,
            items: vec!["red".to_owned(), "green".to_owned()],
            label: "first".to_owned(),
        }
    );

    assert_eq!(entries[1].get::<i32>("event").unwrap(), 2);
    let second = entries[1].get_object("FinalState").unwrap();
    assert_eq!(second.get::<i32>("id").unwrap(), 202);
    assert_eq!(
        second.get_vec::<String>("items").unwrap(),
        vec!["blue".to_owned(), "violet".to_owned(), "gold".to_owned()]
    );
    assert_eq!(second.get::<String>("label").unwrap(), "second");
}

#[test]
fn selects_object_entries_with_object_vector_fields() {
    let file = File::open(fixture_path("tree_stl_object_vector_object.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let entries = tree
        .select(["event", "FinalState"])
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].get::<i32>("event").unwrap(), 1);
    let first = entries[0].get_object("FinalState").unwrap();
    assert_eq!(first.class_name(), "DemoTreeObjectVectorObject");
    assert_eq!(first.get::<i32>("id").unwrap(), 111);
    assert_eq!(
        object_array_points(first, "items"),
        vec![(1.0, 2.0), (3.0, 4.0)]
    );
    assert_eq!(first.get::<String>("label").unwrap(), "first");

    assert_eq!(entries[1].get::<i32>("event").unwrap(), 2);
    let second = entries[1].get_object("FinalState").unwrap();
    assert_eq!(second.get::<i32>("id").unwrap(), 222);
    assert_eq!(object_array_points(second, "items"), vec![(5.0, 6.0)]);
    assert_eq!(second.get::<String>("label").unwrap(), "second");
}

#[test]
fn selects_object_entries_with_nested_vector_fields() {
    let file = File::open(fixture_path("tree_stl_nested_vector_object.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let entries = tree
        .select(["value"])
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(
        entries[0]
            .get_object("value")
            .unwrap()
            .field("items")
            .unwrap()
            .value(),
        &DynamicValue::Vector(vec![
            DynamicValue::Vector(vec![DynamicValue::Int32(1), DynamicValue::Int32(2)]),
            DynamicValue::Vector(vec![DynamicValue::Int32(3), DynamicValue::Int32(4)]),
        ])
    );
    assert_eq!(
        entries[1]
            .get_object("value")
            .unwrap()
            .field("items")
            .unwrap()
            .value(),
        &DynamicValue::Vector(vec![DynamicValue::Vector(vec![
            DynamicValue::Int32(5),
            DynamicValue::Int32(6),
            DynamicValue::Int32(7),
        ])])
    );
}

#[test]
fn selects_object_entries_with_map_fields() {
    let file = File::open(fixture_path("tree_stl_map_object.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let entries = tree
        .select(["value"])
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(
        entries[0]
            .get_object("value")
            .unwrap()
            .get_map("values")
            .unwrap(),
        &[
            (DynamicValue::Int32(1), DynamicValue::Int32(10)),
            (DynamicValue::Int32(3), DynamicValue::Int32(30)),
        ]
    );
    assert_eq!(
        entries[1]
            .get_object("value")
            .unwrap()
            .get_map("values")
            .unwrap(),
        &[
            (DynamicValue::Int32(2), DynamicValue::Int32(20)),
            (DynamicValue::Int32(4), DynamicValue::Int32(40)),
            (DynamicValue::Int32(8), DynamicValue::Int32(80)),
        ]
    );
}

#[test]
fn selects_object_entries_with_object_map_fields() {
    let file = File::open(fixture_path("tree_stl_object_map_object.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let entries = tree
        .select(["value"])
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    let first_values = entries[0]
        .get_object("value")
        .unwrap()
        .get_map("values")
        .unwrap();
    assert_eq!(first_values.len(), 2);
    let DynamicValue::Object(alpha) = &first_values[0].1 else {
        panic!("expected object-valued map entry");
    };
    assert_eq!(alpha.get::<f64>("x").unwrap(), 1.0);
    assert_eq!(alpha.get::<f64>("y").unwrap(), 2.0);

    let second_values = entries[1]
        .get_object("value")
        .unwrap()
        .get_map("values")
        .unwrap();
    assert_eq!(second_values.len(), 1);
    let DynamicValue::Object(gamma) = &second_values[0].1 else {
        panic!("expected object-valued map entry");
    };
    assert_eq!(gamma.get::<f64>("x").unwrap(), 5.0);
    assert_eq!(gamma.get::<f64>("y").unwrap(), 6.0);
}

#[test]
fn selects_branch_object_lorentz_entries() {
    let file = File::open(fixture_path("tree_branch_object_lorentz.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let entries = tree
        .select(["event", "FinalState"])
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].get::<i32>("event").unwrap(), 1);
    let first = entries[0]
        .get_object("FinalState")
        .unwrap()
        .cast::<LorentzVectorObject>()
        .unwrap();
    assert_eq!(first.x(), 1.0);
    assert_eq!(first.y(), 2.0);
    assert_eq!(first.z(), 3.0);
    assert_eq!(first.e(), 4.0);

    let second = entries[1]
        .get_object("FinalState")
        .unwrap()
        .cast::<LorentzVectorObject>()
        .unwrap();
    assert_eq!(second.e(), 5.5);
}

#[test]
fn selects_tobject_object_entries() {
    let file = File::open(fixture_path("tree_tobject_objects.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let entries = tree
        .select(["event", "FinalState"])
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].get::<i32>("event").unwrap(), 1);
    let first = entries[0].get_object("FinalState").unwrap();
    assert_eq!(first.class_name(), "DemoTObjectTreeObject");
    assert_eq!(first.get::<f64>("pt").unwrap(), 10.5);
    assert_eq!(first.get::<String>("label").unwrap(), "first");
    assert_eq!(first.get::<u32>("fUniqueID").unwrap(), 0);
    let first_typed = entries[0]
        .cast_object::<SelectedParticle>("FinalState")
        .unwrap();
    assert_eq!(
        first_typed,
        SelectedParticle {
            pt: 10.5,
            label: "first".to_owned(),
        }
    );

    assert_eq!(entries[1].get::<i32>("event").unwrap(), 2);
    let second = entries[1].get_object("FinalState").unwrap();
    assert_eq!(second.get::<f64>("pt").unwrap(), 20.5);
    assert_eq!(second.get::<String>("label").unwrap(), "second");
}

#[test]
fn selects_object_entries_through_registered_decoder() {
    let file = File::open(fixture_path("tree_unsupported_objects.root")).unwrap();
    file.register_decoder(UnsupportedSelectionDecoder::new());
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let entries = tree
        .select(["event", "FinalState"])
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].get::<i32>("event").unwrap(), 1);
    let first = entries[0].get_object("FinalState").unwrap();
    assert_eq!(first.get::<i32>("decoded_event").unwrap(), 1);
    assert_eq!(first.get::<String>("label").unwrap(), "first");

    assert_eq!(entries[1].get::<i32>("event").unwrap(), 2);
    let second = entries[1].get_object("FinalState").unwrap();
    assert_eq!(second.get::<i32>("decoded_event").unwrap(), 2);
    assert_eq!(second.get::<String>("label").unwrap(), "second");
}

#[test]
fn selects_clones_entries_through_registered_decoder() {
    let file = File::open(fixture_path("tree_unsupported_clones.root")).unwrap();
    file.register_decoder(UnsupportedClonesSelectionDecoder::new());
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let entries = tree
        .select(["event", "clones"])
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].get::<i32>("event").unwrap(), 1);
    let first = entries[0].get_clones("clones").unwrap();
    assert_eq!(first.element_class_name(), "DemoUnsupportedClone");
    assert_eq!(first.items()[0].get::<i32>("decoded_index").unwrap(), 1);
    assert_eq!(first.items()[0].get::<String>("label").unwrap(), "first");
    assert_eq!(first.items()[1].get::<i32>("decoded_index").unwrap(), 2);
    assert_eq!(first.items()[1].get::<String>("label").unwrap(), "second");

    assert_eq!(entries[1].get::<i32>("event").unwrap(), 2);
    let second = entries[1].get_clones("clones").unwrap();
    assert_eq!(second.items()[0].get::<i32>("decoded_index").unwrap(), 3);
    assert_eq!(second.items()[0].get::<String>("label").unwrap(), "third");
}

#[test]
fn entry_get_reports_missing_paths_and_schema_mismatches() {
    let file = File::open(fixture_path("flat_primitives.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();
    let entry = tree
        .select(["x"])
        .unwrap()
        .next()
        .transpose()
        .unwrap()
        .unwrap();

    let missing = entry.get::<f32>("missing").unwrap_err();
    match missing {
        Error::MissingPath { path, .. } => assert_eq!(path, "missing"),
        other => panic!("unexpected error: {other:?}"),
    }

    let mismatch = entry.get::<f64>("x").unwrap_err();
    match mismatch {
        Error::SchemaMismatch {
            expected, found, ..
        } => {
            assert_eq!(expected.to_string(), "f64");
            assert_eq!(found, FoundType::Primitive("Float_t".to_owned()));
        }
        other => panic!("unexpected error: {other:?}"),
    }
}

#[test]
fn selects_jagged_entries_and_borrows_slices() {
    let file = File::open(fixture_path("jagged_counts.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let entries = tree
        .select(["n", "values", "tags"])
        .unwrap()
        .skip(1)
        .take(3)
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(entries.len(), 3);

    assert_eq!(entries[0].entry_index(), 1);
    assert_eq!(entries[0].get::<i32>("n").unwrap(), 1);
    assert_eq!(entries[0].get_slice::<f32>("values").unwrap(), &[10.25]);
    assert_eq!(entries[0].get_slice::<i32>("tags").unwrap(), &[100]);

    assert_eq!(entries[1].entry_index(), 2);
    assert_eq!(entries[1].get::<i32>("n").unwrap(), 3);
    assert_eq!(
        entries[1].get_slice::<f32>("values").unwrap(),
        &[20.25, 21.25, 22.25]
    );
    assert_eq!(
        entries[1].get_slice::<i32>("tags").unwrap(),
        &[200, 201, 202]
    );

    assert_eq!(entries[2].entry_index(), 3);
    assert_eq!(entries[2].get::<i32>("n").unwrap(), 2);
    assert_eq!(
        entries[2].get_slice::<f32>("values").unwrap(),
        &[30.25, 31.25]
    );
    assert_eq!(entries[2].get_slice::<i32>("tags").unwrap(), &[300, 301]);
}

#[test]
fn selects_jagged_integer_entries_and_borrows_slices() {
    let file = File::open(fixture_path("jagged_integer_matrix.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let entries = tree
        .select(["n", "flags", "deltas", "ids"])
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(entries.len(), 4);

    assert_eq!(entries[0].get::<i32>("n").unwrap(), 0);
    assert_eq!(entries[0].get_slice::<bool>("flags").unwrap(), &[]);
    assert_eq!(entries[0].get_slice::<i16>("deltas").unwrap(), &[]);
    assert_eq!(entries[0].get_slice::<u64>("ids").unwrap(), &[]);

    assert_eq!(entries[1].get::<i32>("n").unwrap(), 2);
    assert_eq!(
        entries[1].get_slice::<bool>("flags").unwrap(),
        &[false, true]
    );
    assert_eq!(entries[1].get_slice::<i16>("deltas").unwrap(), &[9, 8]);
    assert_eq!(
        entries[1].get_slice::<u64>("ids").unwrap(),
        &[100_000_000_100, 100_000_000_101]
    );

    assert_eq!(entries[3].get::<i32>("n").unwrap(), 3);
    assert_eq!(
        entries[3].get_slice::<bool>("flags").unwrap(),
        &[false, true, false]
    );
    assert_eq!(
        entries[3].get_slice::<i16>("deltas").unwrap(),
        &[29, 28, 27]
    );
    assert_eq!(
        entries[3].get_slice::<u64>("ids").unwrap(),
        &[100_000_000_300, 100_000_000_301, 100_000_000_302]
    );
}

#[test]
fn entry_get_slice_reports_schema_mismatches() {
    let file = File::open(fixture_path("jagged_counts.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();
    let entry = tree
        .select(["n", "values"])
        .unwrap()
        .next()
        .transpose()
        .unwrap()
        .unwrap();

    let scalar = entry.get_slice::<i32>("n").unwrap_err();
    match scalar {
        Error::SchemaMismatch {
            expected, found, ..
        } => {
            assert_eq!(expected.to_string(), "scalar value via Entry::get(...)");
            assert_eq!(found, FoundType::Primitive("Int_t".to_owned()));
        }
        other => panic!("unexpected error: {other:?}"),
    }

    let mismatch = entry.get_slice::<f64>("values").unwrap_err();
    match mismatch {
        Error::SchemaMismatch {
            expected, found, ..
        } => {
            assert_eq!(expected.to_string(), "f64");
            assert_eq!(found, FoundType::Primitive("Float_t[]".to_owned()));
        }
        other => panic!("unexpected error: {other:?}"),
    }
}

#[test]
fn entry_accessor_errors_suggest_the_right_method() {
    let file = File::open(fixture_path("tree_objects.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();
    let object_entry = tree
        .select(["FinalState"])
        .unwrap()
        .next()
        .transpose()
        .unwrap()
        .unwrap();

    let object_mismatch = object_entry.get::<f64>("FinalState").unwrap_err();
    match object_mismatch {
        Error::SchemaMismatch {
            expected, found, ..
        } => {
            assert_eq!(
                expected.to_string(),
                "ROOT object via Entry::get_object(...)"
            );
            assert_eq!(found, FoundType::RootClass("DemoTreeObject".to_owned()));
        }
        other => panic!("unexpected error: {other:?}"),
    }

    let clones_file = File::open(fixture_path("tree_clones.root")).unwrap();
    let clones_tree = clones_file.read::<froot::Tree>("Events").unwrap();
    let clones_entry = clones_tree
        .select(["clones"])
        .unwrap()
        .next()
        .transpose()
        .unwrap()
        .unwrap();

    let clones_mismatch = clones_entry.get_object("clones").unwrap_err();
    match clones_mismatch {
        Error::SchemaMismatch {
            expected, found, ..
        } => {
            assert_eq!(
                expected.to_string(),
                "TClonesArray via Entry::get_clones(...)"
            );
            assert_eq!(found, FoundType::Description("TClonesArray".to_owned()));
        }
        other => panic!("unexpected error: {other:?}"),
    }

    let jagged_file = File::open(fixture_path("jagged_counts.root")).unwrap();
    let jagged_tree = jagged_file.read::<froot::Tree>("Events").unwrap();
    let jagged_entry = jagged_tree
        .select(["values"])
        .unwrap()
        .next()
        .transpose()
        .unwrap()
        .unwrap();

    let jagged_mismatch = jagged_entry.get::<f32>("values").unwrap_err();
    match jagged_mismatch {
        Error::SchemaMismatch {
            expected, found, ..
        } => {
            assert_eq!(expected.to_string(), "slice via Entry::get_slice(...)");
            assert_eq!(found, FoundType::Primitive("Float_t[]".to_owned()));
        }
        other => panic!("unexpected error: {other:?}"),
    }
}
