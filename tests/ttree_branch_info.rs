use froot::{ErrorKind, PrimitiveType, ReadOptions, RootFile, io::MemorySource};

fn open(bytes: &[u8]) -> RootFile<MemorySource<&[u8]>> {
    RootFile::from_source(MemorySource::new(bytes), ReadOptions::default()).unwrap()
}

#[test]
fn branch_inventory_preserves_counts_before_read_preparation() {
    let file = open(include_bytes!("fixtures/ttree_legacy/partial.root"));
    let tree = file.tree("events").unwrap();
    assert_eq!(tree.entries(), 3);
    let mut branches = tree.branches();
    let id = branches.next().unwrap();
    assert_eq!(id.name(), b"id");
    assert_eq!(id.title(), b"id/I");
    assert_eq!(id.entries(), 3);
    assert_eq!(id.branch_class(), b"TBranch");
    assert_eq!(id.leaf_count(), 1);
    assert_eq!(id.primitive(), Some(PrimitiveType::I32));
    assert_eq!(id.children().len(), 0);

    let early_weight = branches.next().unwrap();
    assert_eq!(early_weight.name(), b"early_weight");
    assert_eq!(early_weight.primitive(), Some(PrimitiveType::F64));
    assert_eq!(early_weight.entries(), 1);
    assert_eq!(branches.len(), 0);

    let field = tree.schema().field_named(b"early_weight").unwrap().unwrap();
    assert_eq!(
        tree.prepare(&field).err().unwrap().kind,
        ErrorKind::Unsupported
    );
    let ids = tree.branch::<i32>("id").unwrap().into_iter();
    assert_eq!(ids.collect::<Result<Vec<_>, _>>().unwrap(), [20, 21, 22]);
}

#[test]
fn inventory_preserves_physical_children_of_split_branches() {
    let file = open(include_bytes!("fixtures/physics_split/events.root"));
    let tree = file.tree("events").unwrap();
    let four_vector = tree
        .branches()
        .find(|branch| branch.name() == b"p4.")
        .unwrap();
    assert_eq!(four_vector.branch_class(), b"TBranchElement");
    assert_eq!(
        four_vector.object_class(),
        Some(b"TLorentzVector".as_slice())
    );
    assert_eq!(four_vector.entries(), tree.entries());
    let p = four_vector
        .children()
        .find(|branch| branch.name() == b"p4.fP")
        .unwrap();
    assert!(p.children().any(|branch| branch.name() == b"p4.fP.fX"));
}
