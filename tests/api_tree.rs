use std::cell::Cell;
use std::fs::File as FsFile;
use std::path::PathBuf;

use froot::{
    BranchKind, DynamicField, DynamicObject, DynamicValue, Error, ExpectedType, File, FoundType,
    FromDynamicObject, LorentzVectorObject, PrimitiveKind, Result as FrootResult,
    RootObjectDecoder, UnsupportedKind,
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
struct TreeParticle {
    pt: f64,
    eta: f64,
    coords: [f64; 2],
    label: String,
}

impl FromDynamicObject for TreeParticle {
    fn from_dynamic_object(value: &DynamicObject) -> Result<Self, Error> {
        Ok(Self {
            pt: value.get("pt")?,
            eta: value.get("eta")?,
            coords: value.get_array("coords")?,
            label: value.get("label")?,
        })
    }
}

#[derive(Debug, PartialEq)]
struct TObjectTreeParticle {
    pt: f64,
    eta: f64,
    label: String,
}

impl FromDynamicObject for TObjectTreeParticle {
    fn from_dynamic_object(value: &DynamicObject) -> Result<Self, Error> {
        Ok(Self {
            pt: value.get("pt")?,
            eta: value.get("eta")?,
            label: value.get("label")?,
        })
    }
}

#[derive(Debug, PartialEq)]
struct CompositePoint {
    x: f64,
    y: f64,
}

impl FromDynamicObject for CompositePoint {
    fn from_dynamic_object(value: &DynamicObject) -> Result<Self, Error> {
        Ok(Self {
            x: value.get("x")?,
            y: value.get("y")?,
        })
    }
}

#[derive(Debug, PartialEq)]
struct CompositePointlessSplitValue {
    id: i32,
    point: CompositePoint,
}

impl FromDynamicObject for CompositePointlessSplitValue {
    fn from_dynamic_object(value: &DynamicObject) -> Result<Self, Error> {
        Ok(Self {
            id: value.get("id")?,
            point: value.get_object("point")?.cast()?,
        })
    }
}

#[derive(Debug, PartialEq)]
struct SplitBaseValue {
    id: i32,
    label: String,
    point: CompositePoint,
    flag: bool,
}

impl FromDynamicObject for SplitBaseValue {
    fn from_dynamic_object(value: &DynamicObject) -> Result<Self, Error> {
        Ok(Self {
            id: value.get("id")?,
            label: value.get("label")?,
            point: value.get_object("point")?.cast()?,
            flag: value.get("flag")?,
        })
    }
}

#[derive(Debug, PartialEq)]
struct CompositeTreeParticle {
    id: i32,
    note: String,
    point: CompositePoint,
    flag: bool,
}

#[derive(Debug, PartialEq)]
struct TreeVectorObject {
    id: i32,
    items: Vec<i32>,
    label: String,
}

#[derive(Debug, PartialEq)]
struct TreeStringVectorObject {
    id: i32,
    items: Vec<String>,
    label: String,
}

impl FromDynamicObject for TreeStringVectorObject {
    fn from_dynamic_object(value: &DynamicObject) -> Result<Self, Error> {
        Ok(Self {
            id: value.get("id")?,
            items: value.get_vec("items")?,
            label: value.get("label")?,
        })
    }
}

impl FromDynamicObject for TreeVectorObject {
    fn from_dynamic_object(value: &DynamicObject) -> Result<Self, Error> {
        Ok(Self {
            id: value.get("id")?,
            items: value.get_vec("items")?,
            label: value.get("label")?,
        })
    }
}

impl FromDynamicObject for CompositeTreeParticle {
    fn from_dynamic_object(value: &DynamicObject) -> Result<Self, Error> {
        Ok(Self {
            id: value.get("id")?,
            note: value.get("note")?,
            point: value.get_object("point")?.cast()?,
            flag: value.get("flag")?,
        })
    }
}

#[derive(Debug, PartialEq)]
struct SplitJaggedInner {
    m: i32,
    weights: Vec<f32>,
}

impl FromDynamicObject for SplitJaggedInner {
    fn from_dynamic_object(value: &DynamicObject) -> Result<Self, Error> {
        Ok(Self {
            m: value.get("m")?,
            weights: value.get_vec("weights")?,
        })
    }
}

#[derive(Debug, PartialEq)]
struct SplitJaggedValue {
    n: i32,
    samples: Vec<f64>,
    inner: SplitJaggedInner,
}

#[derive(Debug, PartialEq)]
struct SplitStringInner {
    note: String,
}

impl FromDynamicObject for SplitStringInner {
    fn from_dynamic_object(value: &DynamicObject) -> Result<Self, Error> {
        Ok(Self {
            note: value.get("note")?,
        })
    }
}

#[derive(Debug, PartialEq)]
struct SplitStringValue {
    id: i32,
    label: String,
    inner: SplitStringInner,
}

impl FromDynamicObject for SplitStringValue {
    fn from_dynamic_object(value: &DynamicObject) -> Result<Self, Error> {
        Ok(Self {
            id: value.get("id")?,
            label: value.get("label")?,
            inner: value.get_object("inner")?.cast()?,
        })
    }
}

#[derive(Debug, PartialEq)]
struct SplitArrayInner {
    axes: [f32; 3],
}

impl FromDynamicObject for SplitArrayInner {
    fn from_dynamic_object(value: &DynamicObject) -> Result<Self, Error> {
        Ok(Self {
            axes: value.get_array("axes")?,
        })
    }
}

#[derive(Debug, PartialEq)]
struct SplitArrayValue {
    id: i32,
    coords: [f64; 2],
    inner: SplitArrayInner,
}

impl FromDynamicObject for SplitArrayValue {
    fn from_dynamic_object(value: &DynamicObject) -> Result<Self, Error> {
        Ok(Self {
            id: value.get("id")?,
            coords: value.get_array("coords")?,
            inner: value.get_object("inner")?.cast()?,
        })
    }
}

#[derive(Debug, PartialEq)]
struct SplitIntegerInner {
    bits: [bool; 2],
    wide: [u64; 2],
}

impl FromDynamicObject for SplitIntegerInner {
    fn from_dynamic_object(value: &DynamicObject) -> Result<Self, Error> {
        Ok(Self {
            bits: value.get_array("bits")?,
            wide: value.get_array("wide")?,
        })
    }
}

#[derive(Debug, PartialEq)]
struct SplitIntegerValue {
    flag: bool,
    i16v: i16,
    u16v: u16,
    i64v: i64,
    u64v: u64,
    inner: SplitIntegerInner,
}

impl FromDynamicObject for SplitIntegerValue {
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
struct SplitStlInner {
    id: i32,
    values: Vec<i32>,
    labels: Vec<String>,
}

impl FromDynamicObject for SplitStlInner {
    fn from_dynamic_object(value: &DynamicObject) -> Result<Self, Error> {
        Ok(Self {
            id: value.get("id")?,
            values: value.get_vec("values")?,
            labels: value.get_vec("labels")?,
        })
    }
}

#[derive(Debug, PartialEq)]
struct SplitStlValue {
    event: i32,
    inner: SplitStlInner,
}

impl FromDynamicObject for SplitStlValue {
    fn from_dynamic_object(value: &DynamicObject) -> Result<Self, Error> {
        Ok(Self {
            event: value.get("event")?,
            inner: value.get_object("inner")?.cast()?,
        })
    }
}

#[derive(Debug, PartialEq)]
struct SplitVectorPoint {
    x: f64,
    y: f64,
}

#[derive(Debug, PartialEq)]
struct SplitVectorInner {
    points: Vec<SplitVectorPoint>,
}

impl FromDynamicObject for SplitVectorInner {
    fn from_dynamic_object(value: &DynamicObject) -> Result<Self, Error> {
        Ok(Self {
            points: object_array_points(value, "points")
                .into_iter()
                .map(|(x, y)| SplitVectorPoint { x, y })
                .collect(),
        })
    }
}

#[derive(Debug, PartialEq)]
struct SplitVectorValue {
    id: i32,
    inner: SplitVectorInner,
}

impl FromDynamicObject for SplitVectorValue {
    fn from_dynamic_object(value: &DynamicObject) -> Result<Self, Error> {
        Ok(Self {
            id: value.get("id")?,
            inner: value.get_object("inner")?.cast()?,
        })
    }
}

impl FromDynamicObject for SplitJaggedValue {
    fn from_dynamic_object(value: &DynamicObject) -> Result<Self, Error> {
        Ok(Self {
            n: value.get("n")?,
            samples: value.get_vec("samples")?,
            inner: value.get_object("inner")?.cast()?,
        })
    }
}

#[derive(Debug, PartialEq)]
struct CloneParticle {
    count: i32,
    weight: f32,
    label: String,
}

struct UnsupportedTreeDecoder {
    next_event: Cell<i32>,
}

impl UnsupportedTreeDecoder {
    fn new() -> Self {
        Self {
            next_event: Cell::new(1),
        }
    }
}

struct UnsupportedCloneDecoder {
    next_item: Cell<i32>,
}

impl UnsupportedCloneDecoder {
    fn new() -> Self {
        Self {
            next_item: Cell::new(1),
        }
    }
}

impl RootObjectDecoder for UnsupportedCloneDecoder {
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
                DynamicField::new("decoded_index", "decoded_index", index.into()),
                DynamicField::new("label", "label", label.into()),
            ],
        ))
    }
}

struct UnsupportedCloneWrongVersionDecoder;

impl RootObjectDecoder for UnsupportedCloneWrongVersionDecoder {
    fn class_name(&self) -> &str {
        "DemoUnsupportedClone"
    }

    fn class_version(&self) -> i16 {
        2
    }

    fn decode_object(
        &self,
        _payload: &[u8],
        _name: &str,
        _title: &str,
        _offset: u64,
    ) -> Result<DynamicObject, Error> {
        unreachable!("version-mismatched decoder should not be used")
    }
}

impl RootObjectDecoder for UnsupportedTreeDecoder {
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
                DynamicField::new("decoded_event", "decoded_event", event.into()),
                DynamicField::new("label", "label", label.into()),
            ],
        ))
    }
}

impl FromDynamicObject for CloneParticle {
    fn from_dynamic_object(value: &DynamicObject) -> Result<Self, Error> {
        Ok(Self {
            count: value.get("count")?,
            weight: value.get("weight")?,
            label: value.get("label")?,
        })
    }
}

#[test]
fn reads_flat_tree_metadata_from_path() {
    let file = File::open(fixture_path("flat_primitives.root")).unwrap();

    let tree = file.read::<froot::Tree>("Events").unwrap();

    assert_eq!(tree.path(), "Events");
    assert_eq!(tree.name(), "Events");
    assert_eq!(tree.title(), "flat primitives");
    assert_eq!(tree.entry_count(), 3);
    assert_eq!(tree.branches().len(), 4);

    let i = tree.branch("i").unwrap();
    assert_eq!(i.path(), "Events/i");
    assert_eq!(i.title(), "i/I");
    assert_eq!(i.class_name(), "TBranch");
    assert_eq!(i.leaf_class_name(), "TLeafI");
    assert_eq!(i.type_name(), "Int_t");
    assert_eq!(i.kind(), &BranchKind::Primitive(PrimitiveKind::Int32));
    assert_eq!(i.entry_count(), 3);
    assert_eq!(i.basket_count(), 1);
    assert_eq!(i.fixed_len(), None);

    let x = tree.branch("x").unwrap();
    assert_eq!(x.path(), "Events/x");
    assert_eq!(x.title(), "x/F");
    assert_eq!(x.leaf_class_name(), "TLeafF");
    assert_eq!(x.type_name(), "Float_t");
    assert_eq!(x.kind(), &BranchKind::Primitive(PrimitiveKind::Float32));
    assert_eq!(x.entry_count(), 3);
    assert_eq!(x.basket_count(), 1);
    assert_eq!(x.fixed_len(), None);

    let y = tree.branch("y").unwrap();
    assert_eq!(y.path(), "Events/y");
    assert_eq!(y.title(), "y/D");
    assert_eq!(y.leaf_class_name(), "TLeafD");
    assert_eq!(y.type_name(), "Double_t");
    assert_eq!(y.kind(), &BranchKind::Primitive(PrimitiveKind::Float64));
    assert_eq!(y.entry_count(), 3);
    assert_eq!(y.basket_count(), 1);
    assert_eq!(y.fixed_len(), None);

    let arr = tree.branch("arr").unwrap();
    assert_eq!(arr.path(), "Events/arr");
    assert_eq!(arr.title(), "arr[2]/I");
    assert_eq!(arr.leaf_class_name(), "TLeafI");
    assert_eq!(arr.type_name(), "Int_t");
    assert_eq!(
        arr.kind(),
        &BranchKind::FixedArray {
            item: PrimitiveKind::Int32,
            len: 2,
        }
    );
    assert_eq!(arr.entry_count(), 3);
    assert_eq!(arr.basket_count(), 1);
    assert_eq!(arr.fixed_len(), Some(2));
}

#[test]
fn reads_flat_tree_metadata_from_reader_and_key() {
    let reader = FsFile::open(fixture_path("flat_primitives.root")).unwrap();
    let file = File::from_reader(reader).unwrap();

    let tree = file.key("Events").unwrap().read::<froot::Tree>().unwrap();

    assert_eq!(tree.name(), "Events");
    assert_eq!(tree.entry_count(), 3);
    assert_eq!(tree.branches().len(), 4);
    assert_eq!(tree.branch("arr").unwrap().fixed_len(), Some(2));
    assert!(!tree.branch("arr").unwrap().is_compressed().unwrap());
}

#[test]
fn reads_tree_user_info_metadata() {
    let file = File::open(fixture_path("tree_userinfo_maps.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    assert_eq!(tree.entry_count(), 3);
    assert_eq!(tree.user_info().len(), 3);

    let first = tree.user_info()[0].as_map().unwrap();
    assert_eq!(tree.user_info()[0].class_name(), "TMap");
    assert_eq!(first.name(), "NameToValue");
    assert_eq!(first.len(), 2);
    assert!(first.contains_str("alpha"));
    assert_eq!(
        first
            .get_str("alpha")
            .unwrap()
            .as_obj_string()
            .unwrap()
            .value(),
        "1"
    );
    assert_eq!(
        first
            .get_str("beta")
            .unwrap()
            .as_obj_string()
            .unwrap()
            .value(),
        "2"
    );
    assert!(first.get_str("missing").is_none());

    let second = tree.user_info()[1].as_list().unwrap();
    assert_eq!(tree.user_info()[1].class_name(), "TList");
    assert_eq!(second.name(), "Names");
    assert_eq!(second.len(), 2);
    assert_eq!(second.items()[0].as_obj_string().unwrap().value(), "first");
    assert_eq!(second.items()[1].as_obj_string().unwrap().value(), "second");

    let third = tree.user_info()[2].as_map().unwrap();
    assert_eq!(third.name(), "Mixed");
    assert_eq!(third.len(), 1);
    let nested = third.get_str("labels").unwrap().as_list().unwrap();
    assert_eq!(nested.name(), "Labels");
    assert_eq!(nested.len(), 2);
    assert_eq!(nested.items()[0].as_obj_string().unwrap().value(), "left");
    assert_eq!(nested.items()[1].as_obj_string().unwrap().value(), "right");

    let runs: Vec<i32> = tree
        .branch("run")
        .unwrap()
        .iter::<i32>()
        .unwrap()
        .collect::<FrootResult<_>>()
        .unwrap();
    assert_eq!(runs, vec![10, 11, 12]);
}

#[test]
fn reads_clones_array_branch_metadata() {
    let file = File::open(fixture_path("tree_clones.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    assert_eq!(tree.entry_count(), 2);
    assert_eq!(tree.branches().len(), 2);

    let clones = tree.branch("clones").unwrap();
    assert_eq!(clones.path(), "Events/clones");
    assert_eq!(clones.class_name(), "TBranchObject");
    assert_eq!(clones.leaf_class_name(), "TLeafObject");
    assert_eq!(clones.type_name(), "TClonesArray");
    assert_eq!(clones.kind(), &BranchKind::ClonesArray);
    assert_eq!(clones.entry_count(), 2);
    assert_eq!(clones.basket_count(), 1);
}

#[test]
fn iterates_clones_array_branch_entries() {
    let file = File::open(fixture_path("tree_clones.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let clones = tree
        .branch("clones")
        .unwrap()
        .iter_clones()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(clones.len(), 2);

    assert_eq!(clones[0].name(), "clones");
    assert_eq!(clones[0].element_class_name(), "DemoTreeClone");
    assert_eq!(clones[0].items().len(), 2);
    assert_eq!(clones[0].items()[0].get::<i32>("count").unwrap(), 1);
    assert_eq!(clones[0].items()[0].get::<f32>("weight").unwrap(), 1.5);
    assert_eq!(clones[0].items()[0].get::<String>("label").unwrap(), "one");
    assert_eq!(clones[0].items()[1].get::<i32>("count").unwrap(), 2);

    assert_eq!(clones[1].items().len(), 1);
    assert_eq!(clones[1].items()[0].get::<i32>("count").unwrap(), 3);
    assert_eq!(
        clones[1].items()[0].get::<String>("label").unwrap(),
        "three"
    );

    let first_counts: Vec<i32> = (&clones[0])
        .into_iter()
        .map(|item| item.get::<i32>("count").unwrap())
        .collect();
    assert_eq!(first_counts, vec![1, 2]);

    let first_typed = clones[0].cast_items::<CloneParticle>().unwrap();
    assert_eq!(
        first_typed,
        vec![
            CloneParticle {
                count: 1,
                weight: 1.5,
                label: "one".to_owned(),
            },
            CloneParticle {
                count: 2,
                weight: 2.5,
                label: "two".to_owned(),
            },
        ]
    );

    let second_typed = clones[1]
        .iter_cast::<CloneParticle>()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    assert_eq!(
        second_typed,
        vec![CloneParticle {
            count: 3,
            weight: 3.5,
            label: "three".to_owned(),
        }]
    );

    let typed_by_entry = tree
        .branch("clones")
        .unwrap()
        .iter_cast_clones::<CloneParticle>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    assert_eq!(
        typed_by_entry,
        vec![
            vec![
                CloneParticle {
                    count: 1,
                    weight: 1.5,
                    label: "one".to_owned(),
                },
                CloneParticle {
                    count: 2,
                    weight: 2.5,
                    label: "two".to_owned(),
                },
            ],
            vec![CloneParticle {
                count: 3,
                weight: 3.5,
                label: "three".to_owned(),
            }],
        ]
    );
}

#[test]
fn iterates_objectwise_clones_array_branch_entries() {
    let file = File::open(fixture_path("tree_clones_lorentz.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let clones = tree
        .branch("clones")
        .unwrap()
        .iter_clones()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(clones.len(), 2);
    assert_eq!(clones[0].element_class_name(), "TLorentzVector");
    assert_eq!(clones[0].items().len(), 2);
    let first = clones[0].items()[0].cast::<LorentzVectorObject>().unwrap();
    assert_eq!(first.x(), 1.0);
    assert_eq!(first.y(), 2.0);
    assert_eq!(first.z(), 3.0);
    assert_eq!(first.e(), 4.0);
    assert_eq!(
        clones[0].items()[1]
            .cast::<LorentzVectorObject>()
            .unwrap()
            .e(),
        5.5
    );

    let first_typed = clones[0].cast_items::<LorentzVectorObject>().unwrap();
    assert_eq!(
        first_typed,
        vec![
            LorentzVectorObject::from_dynamic_object(&clones[0].items()[0]).unwrap(),
            LorentzVectorObject::from_dynamic_object(&clones[0].items()[1]).unwrap(),
        ]
    );

    let typed_by_entry = tree
        .branch("clones")
        .unwrap()
        .iter_cast_clones::<LorentzVectorObject>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    assert_eq!(
        typed_by_entry,
        vec![
            vec![
                LorentzVectorObject::from_dynamic_object(&clones[0].items()[0]).unwrap(),
                LorentzVectorObject::from_dynamic_object(&clones[0].items()[1]).unwrap(),
            ],
            vec![LorentzVectorObject::from_dynamic_object(&clones[1].items()[0]).unwrap()],
        ]
    );
}

#[test]
fn reads_object_branch_metadata() {
    let file = File::open(fixture_path("tree_objects.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let branch = tree.branch("FinalState").unwrap();
    assert_eq!(branch.path(), "Events/FinalState");
    assert_eq!(branch.class_name(), "TBranchElement");
    assert_eq!(branch.leaf_class_name(), "TLeafElement");
    assert_eq!(branch.type_name(), "DemoTreeObject");
    assert_eq!(branch.object_class_name(), Some("DemoTreeObject"));
    assert_eq!(branch.kind(), &BranchKind::Object);
    assert_eq!(branch.entry_count(), 2);
    assert_eq!(branch.basket_count(), 1);
}

#[test]
fn iterates_object_branch_entries() {
    let file = File::open(fixture_path("tree_objects.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let objects = tree
        .branch("FinalState")
        .unwrap()
        .iter_objects()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(objects.len(), 2);
    assert_eq!(objects[0].class_name(), "DemoTreeObject");
    assert_eq!(objects[0].name(), "FinalState");
    assert_eq!(objects[0].get::<f64>("pt").unwrap(), 10.5);
    assert_eq!(objects[0].get::<f64>("eta").unwrap(), -0.25);
    assert_eq!(
        objects[0].get_array::<f64, 2>("coords").unwrap(),
        [1.0, 2.0]
    );
    assert_eq!(objects[0].get_vec::<f64>("coords").unwrap(), vec![1.0, 2.0]);
    assert_eq!(objects[0].get::<String>("label").unwrap(), "first");

    assert_eq!(objects[1].get::<f64>("pt").unwrap(), 20.5);
    assert_eq!(objects[1].get::<String>("label").unwrap(), "second");

    let first: TreeParticle = objects[0].cast().unwrap();
    assert_eq!(
        first,
        TreeParticle {
            pt: 10.5,
            eta: -0.25,
            coords: [1.0, 2.0],
            label: "first".to_owned(),
        }
    );

    let second = objects[1].cast::<TreeParticle>().unwrap();
    assert_eq!(
        second,
        TreeParticle {
            pt: 20.5,
            eta: 0.75,
            coords: [3.0, 4.0],
            label: "second".to_owned(),
        }
    );

    let typed = tree
        .branch("FinalState")
        .unwrap()
        .iter_cast::<TreeParticle>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    assert_eq!(
        typed,
        vec![
            TreeParticle {
                pt: 10.5,
                eta: -0.25,
                coords: [1.0, 2.0],
                label: "first".to_owned(),
            },
            TreeParticle {
                pt: 20.5,
                eta: 0.75,
                coords: [3.0, 4.0],
                label: "second".to_owned(),
            },
        ]
    );
}

#[test]
fn iterates_object_branch_entries_with_vector_fields() {
    let file = File::open(fixture_path("tree_stl_vector_object.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let objects = tree
        .branch("FinalState")
        .unwrap()
        .iter_objects()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(objects.len(), 2);
    assert_eq!(objects[0].class_name(), "DemoTreeVectorObject");
    assert_eq!(objects[0].get::<i32>("id").unwrap(), 11);
    assert_eq!(objects[0].get_vec::<i32>("items").unwrap(), vec![1, 2]);
    assert_eq!(objects[0].get::<String>("label").unwrap(), "first");
    assert_eq!(objects[1].get::<i32>("id").unwrap(), 22);
    assert_eq!(objects[1].get_vec::<i32>("items").unwrap(), vec![3, 5, 8]);
    assert_eq!(objects[1].get::<String>("label").unwrap(), "second");

    let typed = tree
        .branch("FinalState")
        .unwrap()
        .iter_cast::<TreeVectorObject>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    assert_eq!(
        typed,
        vec![
            TreeVectorObject {
                id: 11,
                items: vec![1, 2],
                label: "first".to_owned(),
            },
            TreeVectorObject {
                id: 22,
                items: vec![3, 5, 8],
                label: "second".to_owned(),
            },
        ]
    );
}

#[test]
fn iterates_object_branch_entries_with_tstring_vector_fields() {
    let file = File::open(fixture_path("tree_stl_tstring_object.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let objects = tree
        .branch("FinalState")
        .unwrap()
        .iter_objects()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(objects.len(), 2);
    assert_eq!(objects[0].class_name(), "DemoTreeStringVectorObject");
    assert_eq!(objects[0].get::<i32>("id").unwrap(), 101);
    assert_eq!(
        objects[0].get_vec::<String>("items").unwrap(),
        vec!["red".to_owned(), "green".to_owned()]
    );
    assert_eq!(objects[0].get::<String>("label").unwrap(), "first");
    assert_eq!(objects[1].get::<i32>("id").unwrap(), 202);
    assert_eq!(
        objects[1].get_vec::<String>("items").unwrap(),
        vec!["blue".to_owned(), "violet".to_owned(), "gold".to_owned()]
    );
    assert_eq!(objects[1].get::<String>("label").unwrap(), "second");

    let typed = tree
        .branch("FinalState")
        .unwrap()
        .iter_cast::<TreeStringVectorObject>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    assert_eq!(
        typed,
        vec![
            TreeStringVectorObject {
                id: 101,
                items: vec!["red".to_owned(), "green".to_owned()],
                label: "first".to_owned(),
            },
            TreeStringVectorObject {
                id: 202,
                items: vec!["blue".to_owned(), "violet".to_owned(), "gold".to_owned()],
                label: "second".to_owned(),
            },
        ]
    );
}

#[test]
fn iterates_object_branch_entries_with_object_vector_fields() {
    let file = File::open(fixture_path("tree_stl_object_vector_object.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let objects = tree
        .branch("FinalState")
        .unwrap()
        .iter_objects()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(objects.len(), 2);
    assert_eq!(objects[0].class_name(), "DemoTreeObjectVectorObject");
    assert_eq!(objects[0].get::<i32>("id").unwrap(), 111);
    assert_eq!(
        object_array_points(&objects[0], "items"),
        vec![(1.0, 2.0), (3.0, 4.0)]
    );
    assert_eq!(objects[0].get::<String>("label").unwrap(), "first");
    assert_eq!(objects[1].get::<i32>("id").unwrap(), 222);
    assert_eq!(object_array_points(&objects[1], "items"), vec![(5.0, 6.0)]);
    assert_eq!(objects[1].get::<String>("label").unwrap(), "second");
}

#[test]
fn iterates_object_branch_entries_with_nested_vector_fields() {
    let file = File::open(fixture_path("tree_stl_nested_vector_object.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let objects = tree
        .branch("value")
        .unwrap()
        .iter_objects()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(objects[0].get::<i32>("id").unwrap(), 101);
    assert_eq!(objects[0].get::<String>("label").unwrap(), "first");
    assert_eq!(
        objects[0].field("items").unwrap().value(),
        &DynamicValue::Vector(vec![
            DynamicValue::Vector(vec![DynamicValue::Int32(1), DynamicValue::Int32(2)]),
            DynamicValue::Vector(vec![DynamicValue::Int32(3), DynamicValue::Int32(4)]),
        ])
    );

    assert_eq!(objects[1].get::<i32>("id").unwrap(), 202);
    assert_eq!(objects[1].get::<String>("label").unwrap(), "second");
    assert_eq!(
        objects[1].field("items").unwrap().value(),
        &DynamicValue::Vector(vec![DynamicValue::Vector(vec![
            DynamicValue::Int32(5),
            DynamicValue::Int32(6),
            DynamicValue::Int32(7),
        ])])
    );
}

#[test]
fn iterates_object_branch_entries_with_map_fields() {
    let file = File::open(fixture_path("tree_stl_map_object.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let objects = tree
        .branch("value")
        .unwrap()
        .iter_objects()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(
        objects[0].get_map("values").unwrap(),
        &[
            (DynamicValue::Int32(1), DynamicValue::Int32(10)),
            (DynamicValue::Int32(3), DynamicValue::Int32(30)),
        ]
    );
    assert_eq!(
        objects[1].get_map("values").unwrap(),
        &[
            (DynamicValue::Int32(2), DynamicValue::Int32(20)),
            (DynamicValue::Int32(4), DynamicValue::Int32(40)),
            (DynamicValue::Int32(8), DynamicValue::Int32(80)),
        ]
    );
}

#[test]
fn iterates_object_branch_entries_with_object_map_fields() {
    let file = File::open(fixture_path("tree_stl_object_map_object.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let objects = tree
        .branch("value")
        .unwrap()
        .iter_objects()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(objects[0].get::<i32>("id").unwrap(), 101);
    assert_eq!(objects[0].get::<String>("label").unwrap(), "first");
    let first_entries = objects[0].get_map("values").unwrap();
    assert_eq!(first_entries.len(), 2);
    let DynamicValue::Object(alpha) = &first_entries[0].1 else {
        panic!("expected object-valued map entry");
    };
    assert_eq!(alpha.get::<f64>("x").unwrap(), 1.0);
    assert_eq!(alpha.get::<f64>("y").unwrap(), 2.0);

    assert_eq!(objects[1].get::<i32>("id").unwrap(), 202);
    assert_eq!(objects[1].get::<String>("label").unwrap(), "second");
    let second_entries = objects[1].get_map("values").unwrap();
    assert_eq!(second_entries.len(), 1);
    let DynamicValue::Object(gamma) = &second_entries[0].1 else {
        panic!("expected object-valued map entry");
    };
    assert_eq!(gamma.get::<f64>("x").unwrap(), 5.0);
    assert_eq!(gamma.get::<f64>("y").unwrap(), 6.0);
}

#[test]
fn reads_composite_object_branch_metadata() {
    let file = File::open(fixture_path("tree_composite_objects.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let branch = tree.branch("FinalState").unwrap();
    assert_eq!(branch.path(), "Events/FinalState");
    assert_eq!(branch.class_name(), "TBranchElement");
    assert_eq!(branch.leaf_class_name(), "TLeafElement");
    assert_eq!(branch.type_name(), "DemoTreeComposite");
    assert_eq!(branch.object_class_name(), Some("DemoTreeComposite"));
    assert_eq!(branch.kind(), &BranchKind::Object);
    assert_eq!(branch.entry_count(), 2);
    assert_eq!(branch.basket_count(), 1);
}

#[test]
fn iterates_composite_object_branch_entries() {
    let file = File::open(fixture_path("tree_composite_objects.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let objects = tree
        .branch("FinalState")
        .unwrap()
        .iter_objects()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(objects.len(), 2);
    assert_eq!(objects[0].class_name(), "DemoTreeComposite");
    assert_eq!(objects[0].get::<i32>("id").unwrap(), 42);
    assert_eq!(objects[0].get::<String>("note").unwrap(), "base-one");
    assert!(objects[0].get::<bool>("flag").unwrap());
    let point = objects[0].get_object("point").unwrap();
    assert_eq!(point.class_name(), "DemoTreePoint");
    assert_eq!(point.get::<f64>("x").unwrap(), -1.5);
    assert_eq!(point.get::<f64>("y").unwrap(), 9.25);

    let typed = tree
        .branch("FinalState")
        .unwrap()
        .iter_cast::<CompositeTreeParticle>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    assert_eq!(
        typed,
        vec![
            CompositeTreeParticle {
                id: 42,
                note: "base-one".to_owned(),
                point: CompositePoint { x: -1.5, y: 9.25 },
                flag: true,
            },
            CompositeTreeParticle {
                id: 77,
                note: "base-two".to_owned(),
                point: CompositePoint { x: 3.5, y: -4.75 },
                flag: false,
            },
        ]
    );
}

#[test]
fn reads_branch_object_lorentz_metadata() {
    let file = File::open(fixture_path("tree_branch_object_lorentz.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let branch = tree.branch("FinalState").unwrap();
    assert_eq!(branch.path(), "Events/FinalState");
    assert_eq!(branch.class_name(), "TBranchObject");
    assert_eq!(branch.leaf_class_name(), "TLeafElement");
    assert_eq!(branch.type_name(), "TLorentzVector");
    assert_eq!(branch.object_class_name(), Some("TLorentzVector"));
    assert_eq!(branch.kind(), &BranchKind::Object);
    assert_eq!(branch.entry_count(), 2);
    assert_eq!(branch.basket_count(), 1);
}

#[test]
fn iterates_branch_object_lorentz_entries() {
    let file = File::open(fixture_path("tree_branch_object_lorentz.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let objects = tree
        .branch("FinalState")
        .unwrap()
        .iter_objects()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(objects.len(), 2);
    assert_eq!(objects[0].class_name(), "TLorentzVector");
    let first = objects[0].cast::<LorentzVectorObject>().unwrap();
    assert_eq!(first.x(), 1.0);
    assert_eq!(first.y(), 2.0);
    assert_eq!(first.z(), 3.0);
    assert_eq!(first.e(), 4.0);

    let typed = tree
        .branch("FinalState")
        .unwrap()
        .iter_cast::<LorentzVectorObject>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    assert_eq!(typed[0].x(), 1.0);
    assert_eq!(typed[0].y(), 2.0);
    assert_eq!(typed[0].z(), 3.0);
    assert_eq!(typed[0].e(), 4.0);
    assert_eq!(typed[1].x(), -1.5);
    assert_eq!(typed[1].y(), 0.5);
    assert_eq!(typed[1].z(), 2.5);
    assert_eq!(typed[1].e(), 5.5);
}

#[test]
fn reads_tobject_object_branch_metadata() {
    let file = File::open(fixture_path("tree_tobject_objects.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let branch = tree.branch("FinalState").unwrap();
    assert_eq!(branch.path(), "Events/FinalState");
    assert_eq!(branch.class_name(), "TBranchElement");
    assert_eq!(branch.leaf_class_name(), "TLeafElement");
    assert_eq!(branch.type_name(), "DemoTObjectTreeObject");
    assert_eq!(branch.object_class_name(), Some("DemoTObjectTreeObject"));
    assert_eq!(branch.kind(), &BranchKind::Object);
    assert_eq!(branch.entry_count(), 2);
    assert_eq!(branch.basket_count(), 1);
}

#[test]
fn iterates_tobject_object_branch_entries() {
    let file = File::open(fixture_path("tree_tobject_objects.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let objects = tree
        .branch("FinalState")
        .unwrap()
        .iter_objects()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(objects.len(), 2);
    assert_eq!(objects[0].class_name(), "DemoTObjectTreeObject");
    assert_eq!(objects[0].name(), "FinalState");
    assert_eq!(objects[0].get::<f64>("pt").unwrap(), 10.5);
    assert_eq!(objects[0].get::<f64>("eta").unwrap(), -0.25);
    assert_eq!(objects[0].get::<String>("label").unwrap(), "first");
    assert_eq!(objects[0].get::<u32>("fUniqueID").unwrap(), 0);
    assert_eq!(objects[1].get::<f64>("pt").unwrap(), 20.5);
    assert_eq!(objects[1].get::<String>("label").unwrap(), "second");

    let typed = tree
        .branch("FinalState")
        .unwrap()
        .iter_cast::<TObjectTreeParticle>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    assert_eq!(
        typed,
        vec![
            TObjectTreeParticle {
                pt: 10.5,
                eta: -0.25,
                label: "first".to_owned(),
            },
            TObjectTreeParticle {
                pt: 20.5,
                eta: 0.75,
                label: "second".to_owned(),
            },
        ]
    );
}

#[test]
fn registered_decoder_reads_otherwise_unsupported_object_branch_entries() {
    let file = File::open(fixture_path("tree_unsupported_objects.root")).unwrap();
    file.register_decoder(UnsupportedTreeDecoder::new());
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let objects = tree
        .branch("FinalState")
        .unwrap()
        .iter_objects()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(objects.len(), 2);
    assert_eq!(objects[0].class_name(), "DemoUnsupportedTreeObject");
    assert_eq!(objects[0].get::<i32>("decoded_event").unwrap(), 1);
    assert_eq!(objects[0].get::<String>("label").unwrap(), "first");
    assert_eq!(objects[1].get::<i32>("decoded_event").unwrap(), 2);
    assert_eq!(objects[1].get::<String>("label").unwrap(), "second");
}

#[test]
fn registered_decoder_reads_otherwise_unsupported_clones_entries() {
    let file = File::open(fixture_path("tree_unsupported_clones.root")).unwrap();
    file.register_decoder(UnsupportedCloneDecoder::new());
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let entries = tree
        .branch("clones")
        .unwrap()
        .iter_clones()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].element_class_name(), "DemoUnsupportedClone");
    assert_eq!(entries[0].items().len(), 2);
    assert_eq!(
        entries[0].items()[0].get::<i32>("decoded_index").unwrap(),
        1
    );
    assert_eq!(
        entries[0].items()[0].get::<String>("label").unwrap(),
        "first"
    );
    assert_eq!(
        entries[0].items()[1].get::<i32>("decoded_index").unwrap(),
        2
    );
    assert_eq!(
        entries[0].items()[1].get::<String>("label").unwrap(),
        "second"
    );
    assert_eq!(entries[1].items().len(), 1);
    assert_eq!(
        entries[1].items()[0].get::<i32>("decoded_index").unwrap(),
        3
    );
    assert_eq!(
        entries[1].items()[0].get::<String>("label").unwrap(),
        "third"
    );
}

#[test]
fn clones_decoder_version_mismatches_surface_registered_versions() {
    let file = File::open(fixture_path("tree_unsupported_clones.root")).unwrap();
    file.register_decoder(UnsupportedCloneWrongVersionDecoder);
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let error = tree
        .branch("clones")
        .unwrap()
        .iter_clones()
        .unwrap()
        .next()
        .unwrap()
        .unwrap_err();

    match error {
        Error::Unsupported { kind, context } => {
            assert_eq!(
                kind,
                UnsupportedKind::RootClassVersionWithCustomDecoder {
                    class_name: "DemoUnsupportedClone".to_owned(),
                    version: 1,
                    available_versions: vec![2],
                }
            );
            assert_eq!(context.class_name.as_deref(), Some("DemoUnsupportedClone"));
            assert_eq!(context.class_version, Some(1));
            assert_eq!(context.branch_path.as_deref(), Some("Events/clones"));
        }
        other => panic!("unexpected error: {other:?}"),
    }
}

#[test]
fn reads_extended_integer_tree_metadata() {
    let file = File::open(fixture_path("integer_matrix.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    assert_eq!(tree.path(), "Events");
    assert_eq!(tree.name(), "Events");
    assert_eq!(tree.title(), "integer matrix");
    assert_eq!(tree.entry_count(), 3);
    assert_eq!(tree.branches().len(), 10);

    let flag = tree.branch("flag").unwrap();
    assert_eq!(flag.leaf_class_name(), "TLeafO");
    assert_eq!(flag.type_name(), "Bool_t");
    assert_eq!(flag.kind(), &BranchKind::Primitive(PrimitiveKind::Bool));

    let i8v = tree.branch("i8v").unwrap();
    assert_eq!(i8v.leaf_class_name(), "TLeafB");
    assert_eq!(i8v.type_name(), "Char_t");
    assert_eq!(i8v.kind(), &BranchKind::Primitive(PrimitiveKind::Int8));

    let u8v = tree.branch("u8v").unwrap();
    assert_eq!(u8v.leaf_class_name(), "TLeafB");
    assert_eq!(u8v.type_name(), "UChar_t");
    assert_eq!(u8v.kind(), &BranchKind::Primitive(PrimitiveKind::UInt8));

    let i16v = tree.branch("i16v").unwrap();
    assert_eq!(i16v.leaf_class_name(), "TLeafS");
    assert_eq!(i16v.type_name(), "Short_t");
    assert_eq!(i16v.kind(), &BranchKind::Primitive(PrimitiveKind::Int16));

    let u16v = tree.branch("u16v").unwrap();
    assert_eq!(u16v.leaf_class_name(), "TLeafS");
    assert_eq!(u16v.type_name(), "UShort_t");
    assert_eq!(u16v.kind(), &BranchKind::Primitive(PrimitiveKind::UInt16));

    let i64v = tree.branch("i64v").unwrap();
    assert_eq!(i64v.leaf_class_name(), "TLeafL");
    assert_eq!(i64v.type_name(), "Long64_t");
    assert_eq!(i64v.kind(), &BranchKind::Primitive(PrimitiveKind::Int64));

    let u64v = tree.branch("u64v").unwrap();
    assert_eq!(u64v.leaf_class_name(), "TLeafL");
    assert_eq!(u64v.type_name(), "ULong64_t");
    assert_eq!(u64v.kind(), &BranchKind::Primitive(PrimitiveKind::UInt64));

    let bits = tree.branch("bits").unwrap();
    assert_eq!(bits.leaf_class_name(), "TLeafO");
    assert_eq!(bits.type_name(), "Bool_t");
    assert_eq!(
        bits.kind(),
        &BranchKind::FixedArray {
            item: PrimitiveKind::Bool,
            len: 2,
        }
    );

    let shorts = tree.branch("shorts").unwrap();
    assert_eq!(shorts.leaf_class_name(), "TLeafS");
    assert_eq!(shorts.type_name(), "Short_t");
    assert_eq!(
        shorts.kind(),
        &BranchKind::FixedArray {
            item: PrimitiveKind::Int16,
            len: 3,
        }
    );

    let wide = tree.branch("wide").unwrap();
    assert_eq!(wide.leaf_class_name(), "TLeafL");
    assert_eq!(wide.type_name(), "ULong64_t");
    assert_eq!(
        wide.kind(),
        &BranchKind::FixedArray {
            item: PrimitiveKind::UInt64,
            len: 2,
        }
    );
}

#[test]
fn reads_zlib_compressed_tree_metadata() {
    let file = File::open(fixture_path("codec_zlib.root")).unwrap();

    let keys = file.keys().unwrap();
    let key = keys.iter().find(|key| key.path() == "Events").unwrap();
    assert!(key.uncompressed_bytes() > key.compressed_bytes());

    let tree = file.read::<froot::Tree>("Events").unwrap();

    assert_eq!(tree.path(), "Events");
    assert_eq!(tree.name(), "Events");
    assert_eq!(tree.entry_count(), 256);
    assert_eq!(tree.branches().len(), 4);
    assert_eq!(tree.branch("arr").unwrap().fixed_len(), Some(2));
    assert!(tree.branch("i").unwrap().is_compressed().unwrap());
}

#[test]
fn reads_jagged_branch_metadata() {
    let file = File::open(fixture_path("jagged_counts.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    assert_eq!(tree.entry_count(), 5);

    let n = tree.branch("n").unwrap();
    assert_eq!(n.type_name(), "Int_t");
    assert_eq!(n.kind(), &BranchKind::Primitive(PrimitiveKind::Int32));
    assert_eq!(n.entry_count(), 5);
    assert_eq!(n.basket_count(), 1);
    assert_eq!(n.fixed_len(), None);
    assert_eq!(n.counter_name(), None);

    let values = tree.branch("values").unwrap();
    assert_eq!(values.type_name(), "Float_t");
    assert_eq!(
        values.kind(),
        &BranchKind::Jagged {
            item: PrimitiveKind::Float32,
            counter_name: "n".to_owned(),
        }
    );
    assert_eq!(values.entry_count(), 5);
    assert_eq!(values.basket_count(), 1);
    assert_eq!(values.fixed_len(), None);
    assert_eq!(values.counter_name(), Some("n"));

    let tags = tree.branch("tags").unwrap();
    assert_eq!(tags.type_name(), "Int_t");
    assert_eq!(
        tags.kind(),
        &BranchKind::Jagged {
            item: PrimitiveKind::Int32,
            counter_name: "n".to_owned(),
        }
    );
    assert_eq!(tags.entry_count(), 5);
    assert_eq!(tags.basket_count(), 1);
    assert_eq!(tags.counter_name(), Some("n"));
}

#[test]
fn reads_jagged_integer_branch_metadata() {
    let file = File::open(fixture_path("jagged_integer_matrix.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    assert_eq!(tree.entry_count(), 4);

    let flags = tree.branch("flags").unwrap();
    assert_eq!(flags.type_name(), "Bool_t");
    assert_eq!(
        flags.kind(),
        &BranchKind::Jagged {
            item: PrimitiveKind::Bool,
            counter_name: "n".to_owned(),
        }
    );
    assert_eq!(flags.counter_name(), Some("n"));

    let deltas = tree.branch("deltas").unwrap();
    assert_eq!(deltas.type_name(), "Short_t");
    assert_eq!(
        deltas.kind(),
        &BranchKind::Jagged {
            item: PrimitiveKind::Int16,
            counter_name: "n".to_owned(),
        }
    );

    let ids = tree.branch("ids").unwrap();
    assert_eq!(ids.type_name(), "ULong64_t");
    assert_eq!(
        ids.kind(),
        &BranchKind::Jagged {
            item: PrimitiveKind::UInt64,
            counter_name: "n".to_owned(),
        }
    );
}

#[test]
fn resolves_nested_branch_paths() {
    let file = File::open(fixture_path("nested_paths.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    assert_eq!(tree.entry_count(), 3);
    assert_eq!(tree.branches().len(), 5);

    let energy = tree.branch("calo.energy").unwrap();
    assert_eq!(energy.name(), "calo.energy");
    assert_eq!(energy.path(), "Events/calo.energy");
    assert_eq!(energy.type_name(), "Float_t");

    let unique_suffix = tree.branch("energy").unwrap();
    assert_eq!(unique_suffix.name(), "calo.energy");
    assert_eq!(unique_suffix.path(), "Events/calo.energy");

    let jets_pt = tree.branch("jets.pt").unwrap();
    let values = jets_pt
        .iter::<f32>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    assert_eq!(values, vec![100.0, 101.0, 102.0]);
}

#[test]
fn ambiguous_nested_branch_suffix_returns_error() {
    let file = File::open(fixture_path("nested_paths.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let error = tree.branch("pt").unwrap_err();

    match error {
        Error::AmbiguousPath {
            path, candidates, ..
        } => {
            assert_eq!(path, "pt");
            assert_eq!(
                candidates,
                vec!["Events/jets.pt".to_owned(), "Events/tracks.pt".to_owned()]
            );
        }
        other => panic!("unexpected error: {other:?}"),
    }
}

#[test]
fn iterates_flat_primitive_scalar_branches() {
    let file = File::open(fixture_path("flat_primitives.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let i = tree
        .branch("i")
        .unwrap()
        .iter::<i32>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    assert_eq!(i, vec![1, 2, 3]);

    let x = tree
        .branch("x")
        .unwrap()
        .iter::<f32>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    assert_eq!(x, vec![0.5, 1.5, 2.5]);

    let y = tree
        .branch("y")
        .unwrap()
        .iter::<f64>()
        .unwrap()
        .skip(1)
        .take(1)
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    assert_eq!(y, vec![11.0]);
}

#[test]
fn branch_iter_size_hint_tracks_remaining_values() {
    let file = File::open(fixture_path("flat_primitives.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();
    let mut iter = tree.branch("i").unwrap().iter::<i32>().unwrap();

    assert_eq!(iter.size_hint(), (1, Some(3)));
    assert_eq!(iter.next().unwrap().unwrap(), 1);
    assert_eq!(iter.size_hint(), (1, Some(2)));
    assert_eq!(iter.next().unwrap().unwrap(), 2);
    assert_eq!(iter.size_hint(), (1, Some(1)));
    assert_eq!(iter.next().unwrap().unwrap(), 3);
    assert_eq!(iter.size_hint(), (0, Some(0)));
    assert!(iter.next().is_none());
}

#[test]
fn jagged_branch_iter_size_hint_tracks_remaining_values() {
    let file = File::open(fixture_path("jagged_counts.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();
    let mut iter = tree.branch("values").unwrap().iter_jagged::<f32>().unwrap();

    assert_eq!(iter.size_hint(), (1, Some(5)));
    assert_eq!(iter.next().unwrap().unwrap(), Vec::<f32>::new());
    assert_eq!(iter.size_hint(), (1, Some(4)));
    assert_eq!(iter.nth(1).unwrap().unwrap(), vec![20.25, 21.25, 22.25]);
    assert_eq!(iter.size_hint(), (1, Some(2)));
}

#[test]
fn iterates_fixed_size_primitive_arrays() {
    let file = File::open(fixture_path("flat_primitives.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let arr = tree
        .branch("arr")
        .unwrap()
        .iter::<[i32; 2]>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(arr, vec![[0, 10], [1, 11], [2, 12]]);
}

#[test]
fn iterates_extended_integer_and_bool_branches() {
    let file = File::open(fixture_path("integer_matrix.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let flags = tree
        .branch("flag")
        .unwrap()
        .iter::<bool>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    assert_eq!(flags, vec![true, false, true]);

    let i8v = tree
        .branch("i8v")
        .unwrap()
        .iter::<i8>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    assert_eq!(i8v, vec![-3, -2, -1]);

    let u8v = tree
        .branch("u8v")
        .unwrap()
        .iter::<u8>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    assert_eq!(u8v, vec![10, 11, 12]);

    let i16v = tree
        .branch("i16v")
        .unwrap()
        .iter::<i16>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    assert_eq!(i16v, vec![-1000, -999, -998]);

    let u16v = tree
        .branch("u16v")
        .unwrap()
        .iter::<u16>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    assert_eq!(u16v, vec![2000, 2001, 2002]);

    let i64v = tree
        .branch("i64v")
        .unwrap()
        .iter::<i64>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    assert_eq!(i64v, vec![-10_000_000_000, -9_999_999_999, -9_999_999_998]);

    let u64v = tree
        .branch("u64v")
        .unwrap()
        .iter::<u64>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    assert_eq!(u64v, vec![10_000_000_000, 10_000_000_001, 10_000_000_002]);

    let bits = tree
        .branch("bits")
        .unwrap()
        .iter::<[bool; 2]>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    assert_eq!(bits, vec![[true, false], [false, false], [true, true]]);

    let shorts = tree
        .branch("shorts")
        .unwrap()
        .iter::<[i16; 3]>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    assert_eq!(shorts, vec![[0, 100, -1], [1, 101, -2], [2, 102, -3]]);

    let wide = tree
        .branch("wide")
        .unwrap()
        .iter::<[u64; 2]>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    assert_eq!(
        wide,
        vec![
            [20_000_000_000, 30_000_000_000],
            [20_000_000_001, 30_000_000_001],
            [20_000_000_002, 30_000_000_002],
        ]
    );
}

#[test]
fn iterates_zlib_compressed_flat_tree_branches() {
    let file = File::open(fixture_path("codec_zlib.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let i = tree
        .branch("i")
        .unwrap()
        .iter::<i32>()
        .unwrap()
        .take(3)
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    assert_eq!(i, vec![1, 2, 3]);

    let y = tree
        .branch("y")
        .unwrap()
        .iter::<f64>()
        .unwrap()
        .skip(254)
        .take(2)
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    assert_eq!(y, vec![264.0, 265.0]);

    let arr = tree
        .branch("arr")
        .unwrap()
        .iter::<[i32; 2]>()
        .unwrap()
        .skip(42)
        .take(2)
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    assert_eq!(arr, vec![[42, 52], [43, 53]]);
}

#[test]
fn handles_lz4_compressed_tree_reads() {
    let file = File::open(fixture_path("codec_lz4.root")).unwrap();

    #[cfg(feature = "lz4")]
    {
        let tree = file.read::<froot::Tree>("Events").unwrap();
        assert_eq!(tree.entry_count(), 256);
        assert_eq!(tree.branch("arr").unwrap().fixed_len(), Some(2));

        let values = tree
            .branch("y")
            .unwrap()
            .iter::<f64>()
            .unwrap()
            .skip(254)
            .take(2)
            .collect::<FrootResult<Vec<_>>>()
            .unwrap();
        assert_eq!(values, vec![264.0, 265.0]);
    }

    #[cfg(not(feature = "lz4"))]
    {
        let error = file.read::<froot::Tree>("Events").unwrap_err();
        match error {
            Error::Unsupported {
                kind: froot::UnsupportedKind::CompressionCodec { codec },
                ..
            } => assert_eq!(codec, "lz4"),
            other => panic!("unexpected error: {other:?}"),
        }
    }
}

#[test]
fn reads_simple_split_object_tree_branches() {
    let path = fixture_path("unsupported_split_object.root");
    let file = File::open(&path).unwrap();
    let key = file.key("Events").unwrap();

    assert_eq!(key.class_name(), "TTree");

    let tree = file.read::<froot::Tree>("Events").unwrap();
    let names = tree
        .branches()
        .iter()
        .map(|branch| branch.name().to_owned())
        .collect::<Vec<_>>();
    assert_eq!(names, vec!["value.a".to_owned(), "value.b".to_owned()]);

    let branch_a = tree.branch("value.a").unwrap();
    assert_eq!(branch_a.path(), "Events/value.a");
    assert_eq!(branch_a.class_name(), "TBranchElement");
    assert_eq!(branch_a.type_name(), "Int_t");

    let branch_b = tree.branch("b").unwrap();
    assert_eq!(branch_b.path(), "Events/value.b");
    assert_eq!(branch_b.class_name(), "TBranchElement");
    assert_eq!(branch_b.type_name(), "Float_t");

    let values_a = tree
        .branch("a")
        .unwrap()
        .iter::<i32>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    let values_b = tree
        .branch("value.b")
        .unwrap()
        .iter::<f32>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    assert_eq!(values_a, vec![1, 2, 3]);
    assert_eq!(values_b, vec![0.5, 1.5, 2.5]);

    let key_tree = key.read::<froot::Tree>().unwrap();
    assert_eq!(key_tree.branch("value.a").unwrap().type_name(), "Int_t");
}

#[test]
fn reads_nested_split_object_tree_branches() {
    let path = fixture_path("nested_split_object.root");
    let file = File::open(&path).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let names = tree
        .branches()
        .iter()
        .map(|branch| branch.name().to_owned())
        .collect::<Vec<_>>();
    assert_eq!(
        names,
        vec![
            "value.id".to_owned(),
            "value.point.x".to_owned(),
            "value.point.y".to_owned(),
        ]
    );

    assert_eq!(tree.branch("value.id").unwrap().type_name(), "Int_t");
    assert_eq!(
        tree.branch("point.x").unwrap().path(),
        "Events/value.point.x"
    );
    assert_eq!(tree.branch("y").unwrap().type_name(), "Double_t");

    let ids = tree
        .branch("id")
        .unwrap()
        .iter::<i32>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    let xs = tree
        .branch("value.point.x")
        .unwrap()
        .iter::<f64>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    let ys = tree
        .branch("point.y")
        .unwrap()
        .iter::<f64>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(ids, vec![10, 11, 12]);
    assert_eq!(xs, vec![1.25, 2.25, 3.25]);
    assert_eq!(ys, vec![2.5, 4.5, 6.5]);

    let values = tree
        .branch("value")
        .unwrap()
        .iter_objects()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    assert_eq!(values[0].class_name(), "DemoNestedSplit");
    assert_eq!(values[0].get::<i32>("id").unwrap(), 10);
    let point = values[1].get_object("point").unwrap();
    assert_eq!(point.get::<f64>("x").unwrap(), 2.25);
    assert_eq!(point.get::<f64>("y").unwrap(), 4.5);

    let typed = tree
        .branch("value")
        .unwrap()
        .iter_cast::<CompositePointlessSplitValue>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    assert_eq!(
        typed,
        vec![
            CompositePointlessSplitValue {
                id: 10,
                point: CompositePoint { x: 1.25, y: 2.5 },
            },
            CompositePointlessSplitValue {
                id: 11,
                point: CompositePoint { x: 2.25, y: 4.5 },
            },
            CompositePointlessSplitValue {
                id: 12,
                point: CompositePoint { x: 3.25, y: 6.5 },
            },
        ]
    );
}

#[test]
fn reads_split_base_object_tree_branches() {
    let path = fixture_path("split_base_object.root");
    let file = File::open(&path).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let names = tree
        .branches()
        .iter()
        .map(|branch| branch.name().to_owned())
        .collect::<Vec<_>>();
    assert_eq!(
        names,
        vec![
            "value.id".to_owned(),
            "value.label".to_owned(),
            "value.point.x".to_owned(),
            "value.point.y".to_owned(),
            "value.flag".to_owned(),
        ]
    );

    assert_eq!(tree.branch("id").unwrap().type_name(), "Int_t");
    assert_eq!(tree.branch("label").unwrap().type_name(), "TString");
    assert_eq!(tree.branch("flag").unwrap().type_name(), "Bool_t");
    assert_eq!(
        tree.branch("point.x").unwrap().path(),
        "Events/value.point.x"
    );

    let ids = tree
        .branch("value.id")
        .unwrap()
        .iter::<i32>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    let labels = tree
        .branch("label")
        .unwrap()
        .iter::<String>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    let flags = tree
        .branch("flag")
        .unwrap()
        .iter::<bool>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(ids, vec![10, 11, 12]);
    assert_eq!(
        labels,
        vec!["alpha".to_owned(), "".to_owned(), "omega value".to_owned()]
    );
    assert_eq!(flags, vec![true, false, true]);

    let values = tree
        .branch("value")
        .unwrap()
        .iter_objects()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    assert_eq!(values[0].class_name(), "DemoSplitDerived");
    assert_eq!(values[0].get::<i32>("id").unwrap(), 10);
    assert_eq!(values[0].get::<String>("label").unwrap(), "alpha");
    assert!(values[0].get::<bool>("flag").unwrap());
    let point = values[1].get_object("point").unwrap();
    assert_eq!(point.get::<f64>("x").unwrap(), 2.25);
    assert_eq!(point.get::<f64>("y").unwrap(), 4.5);

    let typed = tree
        .branch("value")
        .unwrap()
        .iter_cast::<SplitBaseValue>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    assert_eq!(
        typed,
        vec![
            SplitBaseValue {
                id: 10,
                label: "alpha".to_owned(),
                point: CompositePoint { x: 1.25, y: 2.5 },
                flag: true,
            },
            SplitBaseValue {
                id: 11,
                label: "".to_owned(),
                point: CompositePoint { x: 2.25, y: 4.5 },
                flag: false,
            },
            SplitBaseValue {
                id: 12,
                label: "omega value".to_owned(),
                point: CompositePoint { x: 3.25, y: 6.5 },
                flag: true,
            },
        ]
    );
}

#[test]
fn reads_split_tstring_object_tree_branches() {
    let path = fixture_path("split_tstring_object.root");
    let file = File::open(&path).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let names = tree
        .branches()
        .iter()
        .map(|branch| branch.name().to_owned())
        .collect::<Vec<_>>();
    assert_eq!(
        names,
        vec![
            "value.id".to_owned(),
            "value.label".to_owned(),
            "value.inner.note".to_owned(),
        ]
    );

    assert_eq!(tree.branch("label").unwrap().type_name(), "TString");
    assert_eq!(
        tree.branch("inner.note").unwrap().path(),
        "Events/value.inner.note"
    );

    let labels = tree
        .branch("value.label")
        .unwrap()
        .iter::<String>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    let notes = tree
        .branch("note")
        .unwrap()
        .iter::<String>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(
        labels,
        vec!["alpha".to_owned(), "".to_owned(), "omega value".to_owned()]
    );
    assert_eq!(
        notes,
        vec![
            "first".to_owned(),
            "second note".to_owned(),
            "third".to_owned(),
        ]
    );

    let values = tree
        .branch("value")
        .unwrap()
        .iter_objects()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    assert_eq!(values[0].get::<String>("label").unwrap(), "alpha");
    assert_eq!(
        values[1]
            .get_object("inner")
            .unwrap()
            .get::<String>("note")
            .unwrap(),
        "second note"
    );
    let typed = tree
        .branch("value")
        .unwrap()
        .iter_cast::<SplitStringValue>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    assert_eq!(
        typed[2],
        SplitStringValue {
            id: 3,
            label: "omega value".to_owned(),
            inner: SplitStringInner {
                note: "third".to_owned(),
            },
        }
    );
}

#[test]
fn reads_split_array_object_tree_branches() {
    let path = fixture_path("split_array_object.root");
    let file = File::open(&path).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let names = tree
        .branches()
        .iter()
        .map(|branch| branch.name().to_owned())
        .collect::<Vec<_>>();
    assert_eq!(
        names,
        vec![
            "value.id".to_owned(),
            "value.coords".to_owned(),
            "value.inner.axes".to_owned(),
        ]
    );

    let coords = tree.branch("coords").unwrap();
    assert_eq!(coords.path(), "Events/value.coords");
    assert_eq!(
        coords.kind(),
        &BranchKind::FixedArray {
            item: PrimitiveKind::Float64,
            len: 2,
        }
    );

    let axes = tree.branch("inner.axes").unwrap();
    assert_eq!(axes.path(), "Events/value.inner.axes");
    assert_eq!(
        axes.kind(),
        &BranchKind::FixedArray {
            item: PrimitiveKind::Float32,
            len: 3,
        }
    );

    let coord_values = tree
        .branch("value.coords")
        .unwrap()
        .iter::<[f64; 2]>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    let axes_values = tree
        .branch("axes")
        .unwrap()
        .iter::<[f32; 3]>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(coord_values, vec![[1.0, 1.5], [-2.0, -2.5], [3.0, 3.5]]);
    assert_eq!(
        axes_values,
        vec![[10.0, 11.0, 12.0], [20.0, 21.0, 22.0], [30.0, 31.0, 32.0],]
    );

    let values = tree
        .branch("value")
        .unwrap()
        .iter_objects()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    assert_eq!(values[0].get_array::<f64, 2>("coords").unwrap(), [1.0, 1.5]);
    assert_eq!(
        values[1]
            .get_object("inner")
            .unwrap()
            .get_array::<f32, 3>("axes")
            .unwrap(),
        [20.0, 21.0, 22.0]
    );
    let typed = tree
        .branch("value")
        .unwrap()
        .iter_cast::<SplitArrayValue>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    assert_eq!(
        typed[2],
        SplitArrayValue {
            id: 3,
            coords: [3.0, 3.5],
            inner: SplitArrayInner {
                axes: [30.0, 31.0, 32.0],
            },
        }
    );
}

#[test]
fn reads_split_integer_object_tree_branches() {
    let path = fixture_path("split_integer_object.root");
    let file = File::open(&path).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let names = tree
        .branches()
        .iter()
        .map(|branch| branch.name().to_owned())
        .collect::<Vec<_>>();
    assert_eq!(
        names,
        vec![
            "value.flag".to_owned(),
            "value.i16v".to_owned(),
            "value.u16v".to_owned(),
            "value.i64v".to_owned(),
            "value.u64v".to_owned(),
            "value.inner.bits".to_owned(),
            "value.inner.wide".to_owned(),
        ]
    );

    assert_eq!(tree.branch("flag").unwrap().type_name(), "Bool_t");
    assert_eq!(tree.branch("i16v").unwrap().type_name(), "Short_t");
    assert_eq!(tree.branch("u16v").unwrap().type_name(), "UShort_t");
    assert_eq!(tree.branch("i64v").unwrap().type_name(), "Long64_t");
    assert_eq!(tree.branch("u64v").unwrap().type_name(), "ULong64_t");
    assert_eq!(
        tree.branch("bits").unwrap().kind(),
        &BranchKind::FixedArray {
            item: PrimitiveKind::Bool,
            len: 2,
        }
    );
    assert_eq!(
        tree.branch("inner.wide").unwrap().kind(),
        &BranchKind::FixedArray {
            item: PrimitiveKind::UInt64,
            len: 2,
        }
    );

    let flags = tree
        .branch("value.flag")
        .unwrap()
        .iter::<bool>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    let bits = tree
        .branch("bits")
        .unwrap()
        .iter::<[bool; 2]>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    let wide = tree
        .branch("wide")
        .unwrap()
        .iter::<[u64; 2]>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();

    assert_eq!(flags, vec![true, false, true]);
    assert_eq!(bits, vec![[true, false], [false, false], [true, true]]);
    assert_eq!(
        wide,
        vec![
            [20_000_000_000, 30_000_000_000],
            [20_000_000_001, 30_000_000_001],
            [20_000_000_002, 30_000_000_002],
        ]
    );

    let values = tree
        .branch("value")
        .unwrap()
        .iter_objects()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    assert!(values[0].get::<bool>("flag").unwrap());
    assert_eq!(values[1].get::<u16>("u16v").unwrap(), 2001);
    assert_eq!(
        values[2]
            .get_object("inner")
            .unwrap()
            .get_array::<u64, 2>("wide")
            .unwrap(),
        [20_000_000_002, 30_000_000_002]
    );
    let typed = tree
        .branch("value")
        .unwrap()
        .iter_cast::<SplitIntegerValue>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    assert_eq!(
        typed[0],
        SplitIntegerValue {
            flag: true,
            i16v: -1000,
            u16v: 2000,
            i64v: -10_000_000_000,
            u64v: 10_000_000_000,
            inner: SplitIntegerInner {
                bits: [true, false],
                wide: [20_000_000_000, 30_000_000_000],
            },
        }
    );
}

#[test]
fn reads_split_jagged_object_tree_branches() {
    let path = fixture_path("split_jagged_object.root");
    let file = File::open(&path).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let names = tree
        .branches()
        .iter()
        .map(|branch| branch.name().to_owned())
        .collect::<Vec<_>>();
    assert_eq!(
        names,
        vec![
            "value.n".to_owned(),
            "value.samples".to_owned(),
            "value.inner.m".to_owned(),
            "value.inner.weights".to_owned(),
        ]
    );

    let samples = tree.branch("value.samples").unwrap();
    assert_eq!(samples.path(), "Events/value.samples");
    assert_eq!(samples.type_name(), "Double_t");
    assert_eq!(
        samples.kind(),
        &BranchKind::Jagged {
            item: PrimitiveKind::Float64,
            counter_name: "value.n".to_owned(),
        }
    );
    assert_eq!(samples.counter_name(), Some("value.n"));

    let weights = tree.branch("weights").unwrap();
    assert_eq!(weights.path(), "Events/value.inner.weights");
    assert_eq!(weights.type_name(), "Float_t");
    assert_eq!(
        weights.kind(),
        &BranchKind::Jagged {
            item: PrimitiveKind::Float32,
            counter_name: "value.inner.m".to_owned(),
        }
    );
    assert_eq!(weights.counter_name(), Some("value.inner.m"));

    let sample_values = tree
        .branch("samples")
        .unwrap()
        .iter_jagged::<f64>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    assert_eq!(
        sample_values,
        vec![vec![], vec![1.25, 2.5], vec![-1.0, -2.0, -3.0]]
    );

    let weight_values = tree
        .branch("value.inner.weights")
        .unwrap()
        .iter_jagged::<f32>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    assert_eq!(
        weight_values,
        vec![vec![10.5], vec![20.5, 21.5, 22.5], vec![30.5, 31.5]]
    );

    let values = tree
        .branch("value")
        .unwrap()
        .iter_objects()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    assert_eq!(values[0].class_name(), "DemoSplitJagged");
    assert_eq!(values[0].get::<i32>("n").unwrap(), 0);
    assert_eq!(
        values[2].get_vec::<f64>("samples").unwrap(),
        vec![-1.0, -2.0, -3.0]
    );
    let inner = values[1].get_object("inner").unwrap();
    assert_eq!(inner.get::<i32>("m").unwrap(), 3);
    assert_eq!(
        inner.get_vec::<f32>("weights").unwrap(),
        vec![20.5, 21.5, 22.5]
    );

    let typed = tree
        .branch("value")
        .unwrap()
        .iter_cast::<SplitJaggedValue>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    assert_eq!(
        typed,
        vec![
            SplitJaggedValue {
                n: 0,
                samples: vec![],
                inner: SplitJaggedInner {
                    m: 1,
                    weights: vec![10.5],
                },
            },
            SplitJaggedValue {
                n: 2,
                samples: vec![1.25, 2.5],
                inner: SplitJaggedInner {
                    m: 3,
                    weights: vec![20.5, 21.5, 22.5],
                },
            },
            SplitJaggedValue {
                n: 3,
                samples: vec![-1.0, -2.0, -3.0],
                inner: SplitJaggedInner {
                    m: 2,
                    weights: vec![30.5, 31.5],
                },
            },
        ]
    );
}

#[test]
fn reads_split_stl_object_tree_branches() {
    let path = fixture_path("split_stl_object.root");
    let file = File::open(&path).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let names = tree
        .branches()
        .iter()
        .map(|branch| branch.name().to_owned())
        .collect::<Vec<_>>();
    assert_eq!(
        names,
        vec![
            "value.event".to_owned(),
            "value.inner.id".to_owned(),
            "value.inner.values".to_owned(),
            "value.inner.labels".to_owned(),
        ]
    );

    assert_eq!(tree.branch("event").unwrap().type_name(), "Int_t");
    assert_eq!(
        tree.branch("inner.values").unwrap().type_name(),
        "vector<int>"
    );
    assert_eq!(
        tree.branch("labels").unwrap().type_name(),
        "vector<TString>"
    );

    let values = tree
        .branch("value")
        .unwrap()
        .iter_objects()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    assert_eq!(values[0].get::<i32>("event").unwrap(), 1);
    let inner = values[0].get_object("inner").unwrap();
    assert_eq!(inner.get::<i32>("id").unwrap(), 10);
    assert_eq!(inner.get_vec::<i32>("values").unwrap(), vec![1, 2]);
    assert_eq!(
        inner.get_vec::<String>("labels").unwrap(),
        vec!["alpha".to_owned(), "beta".to_owned()]
    );
    assert_eq!(
        values[1]
            .get_object("inner")
            .unwrap()
            .get_vec::<i32>("values")
            .unwrap(),
        vec![]
    );
    assert_eq!(
        values[2]
            .get_object("inner")
            .unwrap()
            .get_vec::<String>("labels")
            .unwrap(),
        Vec::<String>::new()
    );

    let typed = tree
        .branch("value")
        .unwrap()
        .iter_cast::<SplitStlValue>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    assert_eq!(
        typed,
        vec![
            SplitStlValue {
                event: 1,
                inner: SplitStlInner {
                    id: 10,
                    values: vec![1, 2],
                    labels: vec!["alpha".to_owned(), "beta".to_owned()],
                },
            },
            SplitStlValue {
                event: 2,
                inner: SplitStlInner {
                    id: 11,
                    values: vec![],
                    labels: vec!["solo".to_owned()],
                },
            },
            SplitStlValue {
                event: 3,
                inner: SplitStlInner {
                    id: 12,
                    values: vec![-1, -2, -3],
                    labels: vec![],
                },
            },
        ]
    );
}

#[test]
fn reads_split_object_vector_tree_branches() {
    let path = fixture_path("split_object_vector_object.root");
    let file = File::open(&path).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let names = tree
        .branches()
        .iter()
        .map(|branch| branch.name().to_owned())
        .collect::<Vec<_>>();
    assert_eq!(
        names,
        vec![
            "value.id".to_owned(),
            "value.inner.points.x".to_owned(),
            "value.inner.points.y".to_owned(),
        ]
    );

    let xs = tree
        .branch("inner.points.x")
        .unwrap()
        .iter_jagged::<f64>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    let ys = tree
        .branch("y")
        .unwrap()
        .iter_jagged::<f64>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    assert_eq!(xs, vec![vec![1.0, 3.0], vec![], vec![-1.5]]);
    assert_eq!(ys, vec![vec![2.0, 4.0], vec![], vec![-2.5]]);

    let values = tree
        .branch("value")
        .unwrap()
        .iter_objects()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    assert_eq!(values[0].get::<i32>("id").unwrap(), 1);
    assert_eq!(
        object_array_points(values[0].get_object("inner").unwrap(), "points"),
        vec![(1.0, 2.0), (3.0, 4.0)]
    );
    assert!(object_array_points(values[1].get_object("inner").unwrap(), "points").is_empty());
    assert_eq!(
        object_array_points(values[2].get_object("inner").unwrap(), "points"),
        vec![(-1.5, -2.5)]
    );

    let typed = tree
        .branch("value")
        .unwrap()
        .iter_cast::<SplitVectorValue>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    assert_eq!(
        typed,
        vec![
            SplitVectorValue {
                id: 1,
                inner: SplitVectorInner {
                    points: vec![
                        SplitVectorPoint { x: 1.0, y: 2.0 },
                        SplitVectorPoint { x: 3.0, y: 4.0 },
                    ],
                },
            },
            SplitVectorValue {
                id: 2,
                inner: SplitVectorInner { points: vec![] },
            },
            SplitVectorValue {
                id: 3,
                inner: SplitVectorInner {
                    points: vec![SplitVectorPoint { x: -1.5, y: -2.5 }],
                },
            },
        ]
    );
}

#[test]
fn iterates_count_leaf_jagged_branches() {
    let file = File::open(fixture_path("jagged_counts.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let values = tree
        .branch("values")
        .unwrap()
        .iter_jagged::<f32>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    assert_eq!(
        values,
        vec![
            vec![],
            vec![10.25],
            vec![20.25, 21.25, 22.25],
            vec![30.25, 31.25],
            vec![40.25, 41.25, 42.25, 43.25],
        ]
    );

    let tags = tree
        .branch("tags")
        .unwrap()
        .iter_jagged::<i32>()
        .unwrap()
        .skip(1)
        .take(3)
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    assert_eq!(tags, vec![vec![100], vec![200, 201, 202], vec![300, 301]]);
}

#[test]
fn iterates_extended_jagged_integer_and_bool_branches() {
    let file = File::open(fixture_path("jagged_integer_matrix.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let flags = tree
        .branch("flags")
        .unwrap()
        .iter_jagged::<bool>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    assert_eq!(
        flags,
        vec![
            vec![],
            vec![false, true],
            vec![true],
            vec![false, true, false],
        ]
    );

    let deltas = tree
        .branch("deltas")
        .unwrap()
        .iter_jagged::<i16>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    assert_eq!(deltas, vec![vec![], vec![9, 8], vec![19], vec![29, 28, 27]]);

    let ids = tree
        .branch("ids")
        .unwrap()
        .iter_jagged::<u64>()
        .unwrap()
        .collect::<FrootResult<Vec<_>>>()
        .unwrap();
    assert_eq!(
        ids,
        vec![
            vec![],
            vec![100_000_000_100, 100_000_000_101],
            vec![100_000_000_200],
            vec![100_000_000_300, 100_000_000_301, 100_000_000_302],
        ]
    );
}

#[test]
fn branch_iters_support_nth_across_baskets() {
    let file = File::open(fixture_path("codec_zlib.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let value = tree
        .branch("y")
        .unwrap()
        .iter::<f64>()
        .unwrap()
        .nth(200)
        .unwrap()
        .unwrap();
    assert_eq!(value, 210.0);

    let arr = tree
        .branch("arr")
        .unwrap()
        .iter::<[i32; 2]>()
        .unwrap()
        .nth(127)
        .unwrap()
        .unwrap();
    assert_eq!(arr, [127, 137]);
}

#[test]
fn jagged_branch_iter_supports_nth() {
    let file = File::open(fixture_path("jagged_counts.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let values = tree
        .branch("values")
        .unwrap()
        .iter_jagged::<f32>()
        .unwrap()
        .nth(3)
        .unwrap()
        .unwrap();
    assert_eq!(values, vec![30.25, 31.25]);
}

#[test]
fn jagged_branch_iter_reports_schema_mismatch() {
    let file = File::open(fixture_path("jagged_counts.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let error = tree.branch("values").unwrap().iter::<f32>().unwrap_err();

    match error {
        Error::SchemaMismatch {
            expected, found, ..
        } => {
            assert_eq!(expected, ExpectedType::Rust("f32"));
            assert_eq!(found, FoundType::Primitive("Float_t[]".to_owned()));
        }
        other => panic!("unexpected error: {other:?}"),
    }
}

#[test]
fn branch_iter_reports_schema_mismatch() {
    let file = File::open(fixture_path("flat_primitives.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let error = tree.branch("x").unwrap().iter::<f64>().unwrap_err();

    match error {
        Error::SchemaMismatch {
            expected, found, ..
        } => {
            assert_eq!(expected, ExpectedType::Rust("f64"));
            assert_eq!(found, FoundType::Primitive("Float_t".to_owned()));
        }
        other => panic!("unexpected error: {other:?}"),
    }
}

#[test]
fn missing_tree_path_returns_missing_path() {
    let file = File::open(fixture_path("flat_primitives.root")).unwrap();

    let error = file.read::<froot::Tree>("Missing").unwrap_err();

    match error {
        Error::MissingPath { path, .. } => assert_eq!(path, "Missing"),
        other => panic!("unexpected error: {other:?}"),
    }
}

#[test]
fn missing_branch_returns_missing_path() {
    let file = File::open(fixture_path("flat_primitives.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let error = tree.branch("missing").unwrap_err();

    match error {
        Error::MissingPath { path, .. } => assert_eq!(path, "missing"),
        other => panic!("unexpected error: {other:?}"),
    }
}

#[test]
fn selection_rejects_ambiguous_nested_branch_suffix() {
    let file = File::open(fixture_path("nested_paths.root")).unwrap();
    let tree = file.read::<froot::Tree>("Events").unwrap();

    let error = tree.select(["pt"]).unwrap_err();

    match error {
        Error::AmbiguousPath {
            path, candidates, ..
        } => {
            assert_eq!(path, "pt");
            assert_eq!(
                candidates,
                vec!["Events/jets.pt".to_owned(), "Events/tracks.pt".to_owned()]
            );
        }
        other => panic!("unexpected error: {other:?}"),
    }
}

#[test]
fn read_tree_on_non_tree_key_returns_schema_mismatch() {
    let file = File::open(fixture_path("keys.root")).unwrap();

    let error = file.key("dup").unwrap().read::<froot::Tree>().unwrap_err();

    match error {
        Error::SchemaMismatch {
            expected, found, ..
        } => {
            assert_eq!(expected, ExpectedType::RootClass("TTree".to_owned()));
            assert_eq!(found, FoundType::RootClass("TNamed".to_owned()));
        }
        other => panic!("unexpected error: {other:?}"),
    }
}
