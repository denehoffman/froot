#[cfg(feature = "zlib")]
use froot::PrimitiveSlice;
use froot::{ReadOptions, RootFile, io::MemorySource};

fn open(bytes: &[u8]) -> RootFile<MemorySource<&[u8]>> {
    RootFile::from_source(MemorySource::new(bytes), ReadOptions::default()).unwrap()
}

#[test]
fn reads_native_positional_rows_with_a_stored_index() {
    let file = open(include_bytes!("fixtures/ttree_legacy/indexed.root"));
    assert_eq!(file.version(), 64_000);
    let tree = file.tree("events").unwrap();
    let rows = tree.rows().unwrap().map(Result::unwrap);
    let values: Vec<_> = rows
        .map(|row| {
            (
                row.get::<i32>("id").unwrap(),
                row.get::<f64>("weight").unwrap(),
            )
        })
        .collect();
    assert_eq!(
        values,
        [(20, -2.5), (19, -1.5), (18, -0.5), (17, 0.5), (16, 1.5)]
    );
}

#[test]
fn reads_laddu_sink_bytes_and_retains_actual_marker_version() {
    let file = open(include_bytes!("fixtures/ttree_legacy/laddu.root"));
    assert_eq!(file.version(), 63_002);
    let tree = file.tree("events").unwrap();
    assert_eq!(tree.entries(), 12);
    assert!(
        tree.schema()
            .metadata_classes()
            .any(|class| { class.name == b"TAttMarker" && class.version == 2 })
    );
    let id = tree.schema().field_named(b"event_id").unwrap().unwrap();
    assert!(id.metadata_classes().any(|class| {
        class.name == b"ROOT::TIOFeatures" && class.version == 1 && class.checksum.is_none()
    }));
    let plan = tree.prepare_projection(&[id]).unwrap();
    assert!(
        plan.schema()
            .metadata_classes()
            .any(|class| { class.name == b"TAttMarker" && class.version == 2 })
    );
    let id = plan.schema().field_at(0).unwrap();
    let mut reader = plan.reader(9..12, 2, 512).unwrap();
    let first = reader.try_next_batch().unwrap().unwrap();
    assert_eq!(first.entry_range(), 9..11);
    let ids = first.column(&id).unwrap();
    assert_eq!(ids.as_u64().unwrap(), &[(1 << 63) + 9, (1 << 63) + 10]);
    let last = reader.try_next_batch().unwrap().unwrap();
    assert_eq!(
        last.column(&id).unwrap().as_u64().unwrap(),
        &[(1 << 63) + 11]
    );
    assert!(reader.try_next_batch().unwrap().is_none());
}

#[test]
fn reads_uproot_tree_with_reserved_directory_capacity() {
    let bytes = include_bytes!("fixtures/ttree_legacy/uproot-original.root");
    let file = open(bytes);
    assert_eq!(file.version(), 62_400);
    let tree = file.tree("events").unwrap();
    let values: Vec<_> = tree
        .rows()
        .unwrap()
        .map(|row| {
            let row = row.unwrap();
            (
                row.get::<u64>("event_id").unwrap(),
                row.get::<f32>("Weight").unwrap(),
            )
        })
        .collect();
    assert_eq!(values, [(1 << 63, -0.5), ((1 << 63) + 1, 1.25)]);

    let mut malformed = bytes.to_vec();
    let begin = u32::from_be_bytes(bytes[8..12].try_into().unwrap()) as usize;
    let name_bytes = u32::from_be_bytes(bytes[28..32].try_into().unwrap()) as usize;
    let directory = begin + name_bytes;
    let index =
        u32::from_be_bytes(bytes[directory + 26..directory + 30].try_into().unwrap()) as usize;
    let len = u32::from_be_bytes(bytes[index..index + 4].try_into().unwrap()) as usize;
    malformed[index + len - 1] = 1;
    let error = RootFile::from_source(MemorySource::new(malformed), ReadOptions::default())
        .err()
        .unwrap();
    assert_eq!(error.kind, froot::ErrorKind::Malformed);
    assert_eq!(error.context, "trailing key list bytes");
}

#[cfg(feature = "zlib")]
#[test]
fn reads_a_native_62404_tree_and_weighted_histogram() {
    let file = open(include_bytes!("fixtures/ttree_legacy/native624.root"));
    assert_eq!(file.version(), 62_404);
    let tree = file.tree("events").unwrap();
    assert_eq!(tree.entries(), 7);
    let selection = tree
        .select(["EventNumber", "NumBeam", "Beam__PID", "Weight"])
        .unwrap();
    let pid = selection
        .schema()
        .field_named(b"Beam__PID")
        .unwrap()
        .unwrap();
    for (index, row) in selection.rows().unwrap().enumerate() {
        let row = row.unwrap();
        let count = index % 4;
        assert_eq!(
            row.get::<u64>("EventNumber").unwrap(),
            (1 << 63) + index as u64
        );
        assert_eq!(row.get::<u32>("NumBeam").unwrap(), count as u32);
        assert_eq!(row.get::<f64>("Weight").unwrap(), index as f64 - 2.5);
        let values = row.view().primitive_sequence(&pid).unwrap();
        let start = 10 * index as i32;
        let expected: Vec<_> = (start..start + count as i32).collect();
        assert_eq!(values.values(), PrimitiveSlice::I32(&expected));
    }

    let histogram = file.object::<froot::Th1D>("polarization").unwrap();
    assert_eq!(histogram.edges(), [-2., 0., 3., 7.]);
    assert_eq!(histogram.with_flow_bins(), [0.5, 1., 2., 3., 4.]);
    assert_eq!(histogram.sumw2(), Some([0.25, 1., 4., 9., 16.].as_slice()));
    assert_eq!(histogram.entries(), 5.);
}

#[cfg(feature = "zlib")]
#[test]
fn reads_historical_amptools_counted_arrays_and_weights() {
    let file = open(include_bytes!("fixtures/ttree_legacy/amptools.root"));
    assert_eq!(file.version(), 63_006);
    let tree = file.tree("kin").unwrap();
    assert_eq!(tree.entries(), 2);
    let leaves = tree.schema();
    let energies = leaves.field_named(b"E_FinalState").unwrap().unwrap();
    let plan = tree.prepare(&energies).unwrap();
    let mut reader = plan.reader(0..2, 2, 512).unwrap();
    let batch = reader.try_next_batch().unwrap().unwrap();
    let column = batch.column(plan.field()).unwrap();
    let energies = column.as_primitive_sequence().unwrap();
    assert_eq!(energies.offsets(), &[0, 3, 6]);
    assert_eq!(
        energies.values(),
        PrimitiveSlice::F32(&[1., 2., 3., 2., 3., 4.])
    );
    assert_eq!(
        tree.branch::<f32>("Weight")
            .unwrap()
            .into_iter()
            .collect::<Result<Vec<_>, _>>()
            .unwrap(),
        [1.25, 0.5]
    );
}
