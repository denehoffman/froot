use froot::io::{ByteSource, MemorySource};
use froot::{
    CountedBranch, CountedTreeWriter, CountedValues, Error, ErrorKind, EventBatch, EventMapping,
    FieldHandle, PrimitiveSequenceColumns, PrimitiveSequenceView, PrimitiveSlice, PrimitiveType,
    ReadOptions, RootFile, Shape, TTree, WriteCompression, WriteOptions,
};
use std::io::Cursor;

const EVENTS: &[u8] = include_bytes!("fixtures/ttree_counted/events.root");

fn open(bytes: &[u8]) -> RootFile<MemorySource<&[u8]>> {
    RootFile::from_source(
        MemorySource::new(bytes),
        ReadOptions::with_budget(2_000_000).unwrap(),
    )
    .unwrap()
}

fn events<S: ByteSource>(file: &RootFile<S>) -> TTree<'_, S> {
    let keys = file.key_catalog();
    file.open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap()
}

#[test]
fn prepares_a_counted_branch_without_exposing_its_counter() {
    let file = open(EVENTS);
    let tree = events(&file);
    let pairs = tree.schema().field_named(b"pairs").unwrap().unwrap();
    assert_eq!(pairs.shape(), Some(Shape::Sequence));
    let plan = tree.prepare_projection(&[pairs]).unwrap();
    assert_eq!(plan.schema().len(), 1);
    let physical: Vec<_> = plan
        .explain()
        .next()
        .unwrap()
        .1
        .branches()
        .map(|dependency| (dependency.name, dependency.is_count))
        .collect();
    assert_eq!(physical, [(b"n".as_slice(), true), (b"pairs", false)]);
    let mut reader = plan.reader(0..23, 7, 256).unwrap();
    assert_eq!(
        reader.try_next_batch().unwrap().unwrap().entry_range(),
        0..7
    );
}

struct Pairs;
impl EventMapping for Pairs {
    type Binding = FieldHandle;
    type Columns<'a> = PrimitiveSequenceColumns<'a>;
    type View<'a> = PrimitiveSequenceView<'a>;

    fn bind(field: &FieldHandle) -> Result<Self::Binding, Error> {
        assert_eq!(field.shape(), Some(Shape::Sequence));
        assert_eq!(
            field.element_shape(),
            Some(Shape::FixedArray(PrimitiveType::F32))
        );
        assert_eq!(field.inner_dimensions(), Some([2].as_slice()));
        Ok(field.clone())
    }

    fn bind_batch<'a>(
        field: &FieldHandle,
        batch: &'a EventBatch,
    ) -> Result<Self::Columns<'a>, Error> {
        batch.column(field)?.as_primitive_sequence()
    }

    fn view<'a>(columns: &Self::Columns<'a>, row: usize) -> Self::View<'a> {
        columns.row(row).unwrap()
    }
}

fn count(entry: u64) -> usize {
    if entry < 2 {
        0
    } else {
        (entry as usize * 3) % 8
    }
}

fn check_values<S: ByteSource>(tree: &TTree<'_, S>) {
    let ids = tree.schema().field_named(b"ids").unwrap().unwrap();
    let pairs = tree.schema().field_named(b"pairs").unwrap().unwrap();
    let count_field = tree.schema().field_named(b"n").unwrap().unwrap();
    let projection = tree.prepare_projection(&[pairs, ids]).unwrap();
    let projected_pairs = projection.schema().field_at(0).unwrap();
    let projected_ids = projection.schema().field_at(1).unwrap();
    assert_eq!(
        projected_ids.element_shape(),
        Some(Shape::Primitive(PrimitiveType::I32))
    );
    let mapping = projection
        .prepare_mapping::<Pairs>(&projected_pairs)
        .unwrap();
    let mut ranges = projection.explain();
    let (_, a) = ranges.next().unwrap();
    let (_, b) = ranges.next().unwrap();
    assert_ne!(a.basket_count, b.basket_count);
    assert_eq!(a.branches().next().unwrap().name, b"n");
    assert_eq!(b.branches().next().unwrap().name, b"n");
    assert_eq!(a.branches().last().unwrap().name, b"pairs");
    assert_eq!(b.branches().last().unwrap().name, b"ids");
    assert!(projection.schema().field_named(b"n").unwrap().is_none());
    let mut read = projection.reader_with_cache(0..23, 9, 256, 8_192).unwrap();
    let mut seen = 0;
    for batch in read.batches() {
        let batch = batch.unwrap();
        assert!(
            batch
                .source_field_for(&projected_pairs)
                .unwrap()
                .schema()
                .same_dataset(tree.schema())
        );
        assert!(
            batch
                .source_field_for(&projected_ids)
                .unwrap()
                .schema()
                .same_dataset(tree.schema())
        );
        let typed = batch.view_as(&mapping).unwrap();
        for (i, pairs) in typed.rows().enumerate() {
            let row = batch.row(i).unwrap();
            assert_eq!(row.entry(), seen);
            let len = count(seen);
            let ids = row.primitive_sequence(&projected_ids).unwrap();
            assert_eq!(ids.len(), len);
            assert_eq!(pairs.len(), len);
            assert_eq!(pairs.inner_dimensions(), &[2]);
            let expected_ids: Vec<_> = (0..len).map(|i| 100 * seen as i32 + i as i32).collect();
            assert_eq!(ids.values(), PrimitiveSlice::I32(&expected_ids));
            for i in 0..len {
                assert_eq!(
                    pairs.element(i),
                    Some(PrimitiveSlice::F32(&[
                        seen as f32 + 0.5 * i as f32,
                        -(seen as f32) - 0.25 * i as f32,
                    ]))
                );
            }
            assert_eq!(pairs.element(len), None);
            seen += 1;
        }
    }
    assert_eq!(seen, 23);
    let plan = tree.prepare(&count_field).unwrap();
    let batch = plan
        .reader(7..12, 5, 20)
        .unwrap()
        .try_next_batch()
        .unwrap()
        .unwrap();
    assert_eq!(
        batch.column(plan.field()).unwrap().as_i32().unwrap(),
        &[5, 0, 3, 6, 1]
    );
}

#[test]
fn shared_counter_preserves_zero_counts_fixed_inner_dimensions_and_values() {
    let file = open(EVENTS);
    check_values(&events(&file));
}

const UPROOT_AMPTOOLS: &[u8] = include_bytes!("fixtures/ttree_counted/uproot-amptools.root");

#[test]
fn reads_uproot_counted_arrays_with_an_explicit_basket_end() -> Result<(), Error> {
    let file = open(UPROOT_AMPTOOLS);
    let tree = file.tree("kin")?;
    let selected = tree.select(["NumFinalState", "E_FinalState"])?;
    let batch = selected.batches()?.next().unwrap()?;
    assert_eq!(batch.branch::<i32>("NumFinalState")?, &[2, 3]);
    let energies = batch
        .branch_column("E_FinalState")?
        .as_primitive_sequence()?;
    assert_eq!(energies.offsets(), &[0, 2, 5]);
    assert_eq!(
        energies.values(),
        PrimitiveSlice::F32(&[1., 2., 1., 2., 3.])
    );
    Ok(())
}

#[test]
fn rejects_terminal_offsets_that_disagree_with_the_basket_end() -> Result<(), Error> {
    // E_FinalState's raw offset table starts at basket byte 626 + fLast.
    // Its length and two entry starts precede the terminal word.
    let terminal = 626 + 98 + 3 * 4;
    for value in [97_u32, 99] {
        let mut bytes = UPROOT_AMPTOOLS.to_vec();
        let slot = &mut bytes[terminal..terminal + 4];
        assert_eq!(slot, 98_u32.to_be_bytes());
        slot.copy_from_slice(&value.to_be_bytes());
        let file = open(&bytes);
        let tree = file.tree("kin")?;
        let selected = tree.select(["E_FinalState"])?;
        let mut batches = selected.batches()?;
        let error = batches.next().unwrap().err().unwrap();
        assert_eq!(error.kind, ErrorKind::Unsupported);
        assert_eq!(error.context, "basket terminal offset slot");
        assert!(batches.next().is_none());
    }
    Ok(())
}

const ARRAYS: &[CountedBranch<'static>] = &[
    CountedBranch {
        name: b"ids",
        primitive: PrimitiveType::I32,
        inner_dimensions: &[],
        basket_entries: 7,
    },
    CountedBranch {
        name: b"pairs",
        primitive: PrimitiveType::F32,
        inner_dimensions: &[2],
        basket_entries: 4,
    },
];

#[test]
fn writes_counter_data_and_unequal_baskets_from_borrowed_projection() {
    let file = open(EVENTS);
    let tree = events(&file);
    let inputs = [b"n".as_slice(), b"ids", b"pairs"]
        .map(|name| tree.schema().field_named(name).unwrap().unwrap());
    let projection = tree.prepare_projection(&inputs).unwrap();
    let mut fields = projection.schema().fields();
    let counts = fields.next().unwrap();
    let ids = fields.next().unwrap();
    let pairs = fields.next().unwrap();
    for (compression, profile) in [
        (WriteCompression::Raw, "raw"),
        (WriteCompression::Zlib { level: 4 }, "zlib"),
    ] {
        if profile == "zlib" && !cfg!(feature = "zlib") {
            continue;
        }
        let options = WriteOptions::new(3_000_000, 5)
            .unwrap()
            .with_compression(compression);
        let mut writer =
            CountedTreeWriter::new(Cursor::new(Vec::new()), b"events", b"n", ARRAYS, options)
                .unwrap();
        let mut reader = projection.reader(0..23, 6, 512).unwrap();
        for batch in reader.batches() {
            let batch = batch.unwrap();
            let counts = batch.column(&counts).unwrap().as_i32().unwrap();
            let ids = batch.column(&ids).unwrap().as_primitive_sequence().unwrap();
            let pairs = batch
                .column(&pairs)
                .unwrap()
                .as_primitive_sequence()
                .unwrap();
            writer.append(counts, &[ids.into(), pairs.into()]).unwrap();
            if writer.entries() == 6 {
                writer.flush().unwrap();
            }
        }
        let done = writer.finish().unwrap();
        let bytes = done.destination.into_inner();
        assert_eq!(done.entries, 23);
        assert_eq!(done.extent, bytes.len() as u64);
        let reopened = open(&bytes);
        check_values(&events(&reopened));
        if let Some(dir) = std::env::var_os("FROOT_COUNTED_FIXTURE_OUTPUT") {
            std::fs::write(
                std::path::PathBuf::from(dir).join(format!("counted-{profile}.root")),
                bytes,
            )
            .unwrap();
        }
    }
}

#[test]
fn rejects_invalid_or_incomplete_input_and_can_retry_budget_refusal() {
    let options = WriteOptions::new(800_000, 2).unwrap();
    let mut writer =
        CountedTreeWriter::new(Cursor::new(Vec::new()), b"events", b"n", ARRAYS, options).unwrap();
    let ids = CountedValues {
        offsets: &[0, 0, 1],
        inner_dimensions: &[],
        values: PrimitiveSlice::I32(&[9]),
    };
    let pairs = CountedValues {
        offsets: &[0, 0, 1],
        inner_dimensions: &[2],
        values: PrimitiveSlice::F32(&[0.5, -1.]),
    };
    let wrong_offsets = CountedValues {
        offsets: &[0, 1, 1],
        ..pairs
    };
    let wrong_shape = CountedValues {
        inner_dimensions: &[1, 2],
        ..pairs
    };
    let short = CountedValues {
        values: PrimitiveSlice::F32(&[0.5]),
        ..pairs
    };
    for (counts, fields) in [
        (&[-1, 1][..], &[ids, pairs][..]),
        (&[0, 1][..], &[ids][..]),
        (&[0, 1][..], &[ids, wrong_offsets][..]),
        (&[0, 1][..], &[ids, wrong_shape][..]),
        (&[0, 1][..], &[ids, short][..]),
    ] {
        let error = writer.append(counts, fields).unwrap_err();
        assert_eq!(error.kind, ErrorKind::InvalidRequest);
        assert_eq!(error.progress().unwrap().accepted_entries, 0);
        assert_eq!(writer.entries(), 0);
    }
    let budget = writer.memory_budget();
    let retained = writer.accounting().retained_bytes;
    budget.set_limit(retained).unwrap();
    assert_eq!(
        writer.append(&[0, 1], &[ids, pairs]).unwrap_err().kind,
        ErrorKind::ResourceLimit
    );
    assert_eq!(writer.entries(), 0);
    assert_eq!(writer.accounting().retained_bytes, retained);
    budget.set_limit(800_000).unwrap();
    writer.append(&[0, 1], &[ids, pairs]).unwrap();
    assert_eq!(writer.finish().unwrap().entries, 2);
}

#[test]
fn invalid_counts_never_publish_a_partial_projection() {
    for (mutated, message) in [
        (-1i32, "invalid counted leaf entry count"),
        (i32::MAX, "invalid counted leaf entry count"),
        (1, "counted leaf byte extent differs from counter"),
    ] {
        let mut bytes = EVENTS.to_vec();
        let marker = b"\x07TBasket\x01n";
        let basket = bytes
            .windows(marker.len())
            .position(|window| window == marker)
            .unwrap()
            - 34;
        let key = u16::from_be_bytes(bytes[basket + 14..basket + 16].try_into().unwrap()) as usize;
        let row = 1;
        let at = basket + key + row * 4;
        bytes[at..at + 4].copy_from_slice(&mutated.to_be_bytes());
        let file = open(&bytes);
        let tree = events(&file);
        let ids = tree.schema().field_named(b"ids").unwrap().unwrap();
        let pairs = tree.schema().field_named(b"pairs").unwrap().unwrap();
        let plan = tree.prepare_projection(&[ids, pairs]).unwrap();
        let mut reader = plan.reader(0..23, 10, 1_000).unwrap();
        let error = reader.try_next_batch().err().unwrap();
        assert_eq!(error.kind, ErrorKind::Malformed);
        assert_eq!(error.context, message);
        assert_eq!(error.read_context.unwrap().entries, Some(1..2));
        assert!(reader.try_next_batch().unwrap().is_none());
    }
}

#[test]
fn writes_empty_counted_trees_and_baskets_with_no_child_values() {
    for counts in [&[][..], &[0, 0, 0][..]] {
        let mut writer = CountedTreeWriter::new(
            Cursor::new(Vec::new()),
            b"events",
            b"n",
            ARRAYS,
            WriteOptions::new(800_000, 2).unwrap(),
        )
        .unwrap();
        let offsets = vec![0; counts.len() + 1];
        writer
            .append(
                counts,
                &[
                    CountedValues {
                        offsets: &offsets,
                        inner_dimensions: &[],
                        values: PrimitiveSlice::I32(&[]),
                    },
                    CountedValues {
                        offsets: &offsets,
                        inner_dimensions: &[2],
                        values: PrimitiveSlice::F32(&[]),
                    },
                ],
            )
            .unwrap();
        let bytes = writer.finish().unwrap().destination.into_inner();
        let file = open(&bytes);
        let tree = events(&file);
        let pairs = tree.schema().field_named(b"pairs").unwrap().unwrap();
        let plan = tree.prepare(&pairs).unwrap();
        let mut reader = plan.reader(0..counts.len() as u64, 8, 256).unwrap();
        if counts.is_empty() {
            assert!(reader.try_next_batch().unwrap().is_none());
        } else {
            let batch = reader.try_next_batch().unwrap().unwrap();
            let column = batch
                .column(plan.field())
                .unwrap()
                .as_primitive_sequence()
                .unwrap();
            assert_eq!(column.offsets(), &[0, 0, 0, 0]);
            assert_eq!(column.inner_dimensions(), &[2]);
            assert!(column.values().is_empty());
            assert!(batch.source_field().schema().same_dataset(tree.schema()));
        }
    }
}
