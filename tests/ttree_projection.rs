use froot::io::{ByteSource, MemorySource};
use froot::{ReadOptions, RootFile};
use std::cell::RefCell;

const EVENTS: &[u8] = include_bytes!("fixtures/ttree_projection/events.root");

#[test]
fn local_tree_opens_by_stored_name_and_rows_keep_their_values() {
    let file = froot::open(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/ttree_projection/events.root"
    ))
    .unwrap();
    let tree = file.tree("events").unwrap();
    let mut rows = tree.rows().unwrap();
    let first = rows.next().unwrap().unwrap();
    let second = rows.next().unwrap().unwrap();

    assert_eq!(second.entry(), 1);
    assert_eq!(first.entry(), 0);
    assert_eq!(first.get::<f64>("y").unwrap(), 0.25);
    assert_eq!(first.get::<i32>(b"x").unwrap(), -10);
    assert!(first.get::<f64>("x").is_err());
}

#[test]
fn everyday_branches_support_values_and_aligned_batches() {
    let file = RootFile::from_source(
        MemorySource::new(EVENTS),
        ReadOptions::with_budget(800_000).unwrap(),
    )
    .unwrap();
    let tree = file.tree(b"events").unwrap();
    let branch = tree.branch::<i32>("x").unwrap();
    let mut values = branch.into_iter();
    assert_eq!(values.next().unwrap().unwrap(), -10);
    assert_eq!(values.nth(511).unwrap().unwrap(), 1526);
    assert_eq!(values.last().unwrap().unwrap(), 6131);
    assert!(tree.branch::<u32>("x").is_err());
    assert!(tree.branch::<i32>("missing").is_err());

    let mut entry = 0;
    for batch in tree.branch::<f64>("y").unwrap().batches().unwrap() {
        let batch = batch.unwrap();
        assert_eq!(batch.entry_range().start, entry);
        for value in batch.as_slice() {
            assert_eq!(*value, entry as f64 + 0.25);
            entry += 1;
        }
        assert_eq!(batch.entry_range().end, entry);
    }
    assert_eq!(entry, 2048);

    entry = 0;
    let selection = tree.select(["x", "y"]).unwrap();
    for batch in selection.batches().unwrap() {
        let batch = batch.unwrap();
        assert_eq!(batch.entry_range().start, entry);
        assert!(batch.branch::<f64>("unrelated").is_err());
        for (&x, &y) in batch
            .branch::<i32>("x")
            .unwrap()
            .iter()
            .zip(batch.branch::<f64>("y").unwrap())
        {
            assert_eq!(x, 3 * entry as i32 - 10);
            assert_eq!(y, entry as f64 + 0.25);
            entry += 1;
        }
        assert_eq!(batch.entry_range().end, entry);
    }
    assert_eq!(entry, 2048);
    assert!(tree.select(["x", "x"]).is_err());
}

#[test]
fn everyday_batches_surface_a_basket_read_failure_once() {
    let mut corrupt = EVENTS.to_vec();
    // Last byte of the second y basket's self seek, qualified in the fixture manifest.
    corrupt[152_584] ^= 1;
    let file = RootFile::from_source(
        MemorySource::new(corrupt.as_slice()),
        ReadOptions::with_budget(800_000).unwrap(),
    )
    .unwrap();
    let tree = file.tree("events").unwrap();
    let mut batches = tree.branch::<f64>("y").unwrap().batches().unwrap();
    let error = batches.next().unwrap().err().unwrap();
    assert_eq!(error.kind, froot::ErrorKind::Malformed);
    assert!(batches.next().is_none());
}

#[test]
fn an_everyday_row_keeps_its_owner_charge_after_the_file_closes() {
    let (budget, row) = {
        let file = RootFile::from_source(
            MemorySource::new(EVENTS),
            ReadOptions::with_budget(800_000).unwrap(),
        )
        .unwrap();
        let tree = file.tree("events").unwrap();
        let row = tree
            .select(["x"])
            .unwrap()
            .rows()
            .unwrap()
            .next()
            .unwrap()
            .unwrap();
        (file.memory_budget(), row)
    };
    let retained = budget.snapshot().retained_bytes;
    assert_eq!(row.get::<i32>("x").unwrap(), -10);
    drop(row);
    assert!(budget.snapshot().retained_bytes < retained);
}

#[test]
fn a_projection_publishes_selected_columns_in_order_across_unequal_baskets() {
    let file = RootFile::from_source(
        MemorySource::new(EVENTS),
        ReadOptions::with_budget(800_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let x = tree.schema().field_named(b"x").unwrap().unwrap();
    let y = tree.schema().field_named(b"y").unwrap().unwrap();
    let plan = tree.prepare_projection(&[y, x]).unwrap();
    let mut reader = plan.reader(508..772, 65, 2000).unwrap();
    let y = plan.schema().field_at(0).unwrap();
    let x = plan.schema().field_at(1).unwrap();
    let mapping = plan.prepare_mapping::<SignedColumn>(&x).unwrap();
    assert_eq!((y.name(), x.name()), (b"y".as_slice(), b"x".as_slice()));
    let mut entry = 508;
    for result in reader.batches() {
        let batch = result.unwrap();
        let values = batch.view_as(&mapping).unwrap();
        assert_eq!(batch.entry_range().start, entry);
        for row in 0..batch.len() {
            let view = batch.row(row).unwrap();
            assert_eq!(view.entry(), entry);
            assert_eq!(view.f64(&y).unwrap(), entry as f64 + 0.25);
            assert_eq!(view.i32(&x).unwrap(), 3 * entry as i32 - 10);
            assert_eq!(values.row(row).unwrap(), 3 * entry as i32 - 10);
            entry += 1;
        }
    }
    assert_eq!(entry, 772);
}

struct SignedColumn;
impl froot::EventMapping for SignedColumn {
    type Binding = froot::FieldHandle;
    type Columns<'a> = &'a [i32];
    type View<'a> = i32;

    fn bind(field: &froot::FieldHandle) -> Result<Self::Binding, froot::Error> {
        assert_eq!(
            field.shape(),
            Some(froot::Shape::Primitive(froot::PrimitiveType::I32))
        );
        Ok(field.clone())
    }
    fn bind_batch<'a>(
        binding: &Self::Binding,
        batch: &'a froot::EventBatch,
    ) -> Result<Self::Columns<'a>, froot::Error> {
        batch.column(binding)?.as_i32()
    }
    fn view<'a>(columns: &Self::Columns<'a>, row: usize) -> Self::View<'a> {
        columns[row]
    }
}

#[test]
fn nested_record_and_sequence_handles_belong_to_the_projection_schema() {
    use froot::Shape;

    let file = RootFile::from_source(
        MemorySource::new(EVENTS),
        ReadOptions::with_budget(800_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let p4 = tree.schema().field_named(b"p4").unwrap().unwrap();
    let x = tree.schema().field_named(b"x").unwrap().unwrap();
    let plan = tree.prepare_projection(&[x.clone(), p4.clone()]).unwrap();
    let field = plan.schema().field_named(b"p4").unwrap().unwrap();
    let momentum = field
        .children()
        .unwrap()
        .find(|child| child.name() == b"fP")
        .unwrap();
    let x_component = momentum
        .children()
        .unwrap()
        .find(|child| child.name() == b"fX")
        .unwrap();
    let expected = plan
        .reader(127..131, 4, 1024)
        .unwrap()
        .try_next_batch()
        .unwrap()
        .unwrap();
    assert!(
        plan.source_field(&field)
            .unwrap()
            .schema()
            .same_dataset(p4.schema())
    );
    assert_eq!(
        expected.source_class_for(&field).unwrap().unwrap().name(),
        b"TLorentzVector"
    );
    assert!(expected.column(&x).is_err());
    let projected = expected.column(&field).unwrap().as_record().unwrap();
    let values = projected.column(&momentum).unwrap().as_record().unwrap();
    assert_eq!(
        values.column(&x_component).unwrap().as_f64().unwrap(),
        [127.125, 128.125, 129.125, 130.125]
    );
    assert_eq!(
        expected
            .row(3)
            .unwrap()
            .record(&field)
            .unwrap()
            .record(&momentum)
            .unwrap()
            .f64(&x_component)
            .unwrap(),
        130.125
    );

    let mut writer = froot::FileWriter::new_record_tree(
        std::io::Cursor::new(Vec::new()),
        b"projected",
        b"p4",
        froot::EncodeTarget::objectwise(b"TLorentzVector", 4),
        &froot::EncoderRegistry::standard(),
        froot::WriteOptions::new(800_000, 2).unwrap(),
    )
    .unwrap();
    writer
        .append_input(froot::WriterInput::Records {
            branch: b"p4",
            rows: projected,
        })
        .unwrap();
    let written = writer.finish().unwrap();
    assert_eq!(written.entries, 4);
    if let Some(path) = std::env::var_os("FROOT_PROJECTION_FIXTURE_OUTPUT") {
        std::fs::write(path, written.destination.into_inner()).unwrap();
    }

    let source = include_bytes!("fixtures/clones_sparse/sparse.root");
    let file = RootFile::from_source(
        MemorySource::new(source.as_slice()),
        ReadOptions::with_budget(800_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let p4 = tree.schema().field_named(b"p4s").unwrap().unwrap();
    let v3 = tree.schema().field_named(b"v3s").unwrap().unwrap();
    let plan = tree.prepare_projection(&[v3, p4]).unwrap();
    let field = plan.schema().field_at(1).unwrap();
    let elements = field
        .children()
        .unwrap()
        .find(|child| child.name() == b"elements")
        .unwrap();
    let energy = elements
        .children()
        .unwrap()
        .find(|child| child.name() == b"fE")
        .unwrap();
    assert_eq!(elements.element_shape(), Some(Shape::Optional));
    let batch = plan
        .reader(0..5, 5, 2048)
        .unwrap()
        .try_next_batch()
        .unwrap()
        .unwrap();
    let records = batch.column(&field).unwrap().as_record().unwrap();
    let elements = records.column(&elements).unwrap().as_sequence().unwrap();
    let flat = elements.optional_elements().unwrap();
    assert!(flat.validity().contains(&0));
    assert!(flat.validity().contains(&1));
    let first_dense = (0..elements.len())
        .flat_map(|row| {
            let seq = elements.row(row).unwrap();
            (0..seq.len()).filter_map(move |slot| seq.optional_row(slot).unwrap())
        })
        .next()
        .unwrap();
    assert!(first_dense.f64(&energy).unwrap().is_finite());
}

#[test]
fn necessary_fields_fit_when_their_largest_baskets_cannot_coexist() {
    let file = RootFile::from_source(
        MemorySource::new(EVENTS),
        ReadOptions::with_budget(800_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let x = tree.schema().field_named(b"x").unwrap().unwrap();
    let y = tree.schema().field_named(b"y").unwrap().unwrap();
    let plan = tree.prepare_projection(&[x, y]).unwrap();
    let mut reader = plan.reader(767..773, 6, 72).unwrap();
    let budget = file.memory_budget();
    let baseline = budget.snapshot().retained_bytes;
    // Manifest: the covering x and y baskets are 3142 and 8262 bytes.
    // Admits the larger basket and compact output, but less than both inputs.
    budget.set_limit(baseline + 9500).unwrap();
    let batch = reader.try_next_batch().unwrap().unwrap();
    assert_eq!(batch.entry_range(), 767..773);
    assert_eq!(
        batch
            .column(&plan.schema().field_at(0).unwrap())
            .unwrap()
            .as_i32()
            .unwrap(),
        [2291, 2294, 2297, 2300, 2303, 2306]
    );
    assert!(budget.snapshot().retained_bytes - baseline < 2118);
    assert_eq!(budget.snapshot().limit_bytes, baseline + 9500);
    drop(reader);
    drop(plan);
    drop(tree);
    drop(keys);
    drop(file);
    let field = batch.schema().field_named(b"y").unwrap().unwrap();
    assert_eq!(batch.column(&field).unwrap().as_f64().unwrap()[0], 767.25);
    let controller = froot::MemoryBudget::new(9500)
        .unwrap()
        .snapshot()
        .retained_bytes;
    assert!(budget.snapshot().retained_bytes > controller);
    drop(field);
    drop(batch);
    assert_eq!(budget.snapshot().retained_bytes, controller);
}

#[test]
fn retained_output_refuses_promptly_and_retry_resumes_the_first_unpublished_entry() {
    use froot::ErrorKind;

    let file = RootFile::from_source(
        MemorySource::new(EVENTS),
        ReadOptions::with_budget(800_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let x = tree.schema().field_named(b"x").unwrap().unwrap();
    let y = tree.schema().field_named(b"y").unwrap().unwrap();
    let plan = tree.prepare_projection(&[x, y]).unwrap();
    let mut reader = plan.reader(0..500, 128, 2000).unwrap();
    let budget = file.memory_budget();
    let baseline = budget.snapshot().retained_bytes;
    budget.set_limit(baseline + 7500).unwrap();
    let mut held = Vec::new();
    let mut next = 0;
    {
        let mut batches = reader.batches();
        loop {
            match batches
                .next()
                .expect("pressure must occur before final entry")
            {
                Ok(batch) => {
                    assert_eq!(batch.entry_range().start, next);
                    next = batch.entry_range().end;
                    held.push(batch);
                }
                Err(error) => {
                    assert_eq!(error.kind, ErrorKind::ResourceLimit);
                    assert_eq!(error.read_context.unwrap().entries, Some(next..next + 1));
                    assert!(batches.next().is_none());
                    break;
                }
            }
        }
    }
    assert!(held[0].len() < 128);
    let retained = budget.snapshot().retained_bytes;
    let last_owner = held[0].clone();
    assert_eq!(budget.snapshot().retained_bytes, retained);
    drop(held.remove(0));
    assert_eq!(budget.snapshot().retained_bytes, retained);
    assert_eq!(
        reader.try_next_batch().err().unwrap().kind,
        ErrorKind::ResourceLimit
    );
    assert_eq!(
        last_owner
            .column(&plan.schema().field_at(0).unwrap())
            .unwrap()
            .as_i32()
            .unwrap()[0],
        -10
    );
    drop(last_owner);
    drop(held);
    assert_eq!(budget.snapshot().retained_bytes, baseline);
    let batch = reader.try_next_batch().unwrap().unwrap();
    assert_eq!(batch.entry_range().start, next);
    assert_eq!(
        batch
            .row(0)
            .unwrap()
            .f64(&plan.schema().field_at(1).unwrap())
            .unwrap(),
        next as f64 + 0.25
    );
}

struct Counting<'a> {
    bytes: &'a [u8],
    reads: RefCell<Vec<(u64, usize)>>,
}

impl ByteSource for Counting<'_> {
    fn len(&self) -> u64 {
        self.bytes.len() as u64
    }
    fn read_exact_at(&self, offset: u64, dst: &mut [u8]) -> std::io::Result<()> {
        self.reads.borrow_mut().push((offset, dst.len()));
        MemorySource::new(self.bytes).read_exact_at(offset, dst)
    }
}

#[test]
fn automatic_scans_read_each_spanning_basket_once() {
    use froot::{MultiFileWriter, PrimitiveSlice, PrimitiveType, WriteCompression, WriteOptions};
    use std::io::Cursor;

    // Both branches change baskets in the third batch. Moving x forward
    // must not evict the tail of the first y basket.
    let x: Vec<i32> = (0..5000).map(|i| i % 83).collect();
    let y: Vec<i32> = (0..5000).map(|i| i % 97).collect();
    for compression in [
        WriteCompression::Raw,
        #[cfg(feature = "zlib")]
        WriteCompression::Zlib { level: 1 },
    ] {
        let options = WriteOptions::new(3_000_000, 2500)
            .unwrap()
            .with_compression(compression);
        let mut writer = MultiFileWriter::new(Cursor::new(Vec::new()), options).unwrap();
        let events = writer
            .add_scalar_columns_tree(
                &writer.root(),
                b"events",
                &[("x", PrimitiveType::I32), ("y", PrimitiveType::I32)],
            )
            .unwrap();
        writer
            .append_scalar_columns(&events, &[PrimitiveSlice::I32(&x), PrimitiveSlice::I32(&y)])
            .unwrap();
        let bytes = writer.finish().unwrap().destination.into_inner();
        let source = Counting {
            bytes: &bytes,
            reads: RefCell::new(Vec::new()),
        };
        let file =
            RootFile::from_source(&source, ReadOptions::with_budget(800_000).unwrap()).unwrap();
        let tree = file.tree("events").unwrap();
        let baseline = file.accounting().retained_bytes;
        source.reads.borrow_mut().clear();
        let mut batches = tree.branch::<i32>("x").unwrap().batches().unwrap();
        let reader_bytes = file.accounting().retained_bytes;
        for chunk in x.chunks(1024) {
            assert_eq!(batches.next().unwrap().unwrap().as_slice(), chunk);
        }
        // Neither basket is needed by a later batch. Release both before EOF.
        assert_eq!(file.accounting().retained_bytes, reader_bytes);
        assert!(batches.next().is_none());
        assert_eq!(file.accounting().retained_bytes, baseline);
        assert_eq!(source.reads.borrow().len(), 2);

        source.reads.borrow_mut().clear();
        let mut rows = tree.rows().unwrap();
        for (&x, &y) in x.iter().zip(&y) {
            let row = rows.next().unwrap().unwrap();
            assert_eq!(row.get::<i32>("x").unwrap(), x);
            assert_eq!(row.get::<i32>("y").unwrap(), y);
        }
        assert!(rows.next().is_none());
        assert_eq!(source.reads.borrow().len(), 4);
        assert_eq!(file.accounting().retained_bytes, baseline);
    }
}

#[test]
fn automatic_scans_release_optional_storage_under_pressure() {
    let file = RootFile::from_source(
        MemorySource::new(EVENTS),
        ReadOptions::with_budget(800_000).unwrap(),
    )
    .unwrap();
    let tree = file.tree("events").unwrap();
    let baseline = file.accounting().retained_bytes;
    let mut batches = tree.select(["x", "y"]).unwrap().batches().unwrap();
    // Enough for the largest required basket (8262 bytes) and a short batch.
    file.memory_budget()
        .set_limit(file.accounting().retained_bytes + 12_000)
        .unwrap();
    let mut entry = 0;
    for batch in &mut batches {
        let batch = batch.unwrap();
        assert_eq!(batch.entry_range().start, entry);
        assert!(batch.len() < 1024);
        for (&x, &y) in batch
            .branch::<i32>("x")
            .unwrap()
            .iter()
            .zip(batch.branch::<f64>("y").unwrap())
        {
            assert_eq!(x, 3 * entry as i32 - 10);
            assert_eq!(y, entry as f64 + 0.25);
            entry += 1;
        }
    }
    assert_eq!(entry, tree.entries());
    assert_eq!(file.accounting().retained_bytes, baseline);
}

#[test]
fn an_optional_cache_reuses_whole_baskets_and_releases_them_before_shortening() {
    use froot::ErrorKind;

    let source = Counting {
        bytes: EVENTS,
        reads: RefCell::new(Vec::new()),
    };
    let file = RootFile::from_source(&source, ReadOptions::with_budget(800_000).unwrap()).unwrap();
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let x = tree.schema().field_named(b"x").unwrap().unwrap();
    let y = tree.schema().field_named(b"y").unwrap().unwrap();
    let plan = tree.prepare_projection(&[x, y]).unwrap();
    let mut reader = plan.reader_with_cache(0..12, 4, 48, 20_000).unwrap();
    let budget = file.memory_budget();
    let baseline = budget.snapshot().retained_bytes;
    let reads = &source.reads;
    reads.borrow_mut().clear();
    let first = reader.try_next_batch().unwrap().unwrap();
    let second = reader.try_next_batch().unwrap().unwrap();
    assert_eq!(first.entry_range(), 0..4);
    assert_eq!(second.entry_range(), 4..8);
    assert_eq!(&*reads.borrow(), &[(32775, 2118), (56555, 6214)]);
    drop(second);
    assert!(budget.snapshot().retained_bytes >= baseline + 2118 + 6214);
    assert!(reader.cached_bytes() >= 2118 + 6214);
    assert!(reader.cached_bytes() <= 20_000);
    budget.set_limit(baseline + 8000).unwrap();
    let third = reader.try_next_batch().unwrap().unwrap();
    assert_eq!(third.entry_range(), 8..12);
    assert_eq!(reader.cached_bytes(), 0);
    assert_eq!(
        &*reads.borrow(),
        &[(32775, 2118), (56555, 6214), (32775, 2118), (56555, 6214)]
    );
    assert!(budget.snapshot().retained_bytes - baseline < 2118);

    let mut oversized = plan.reader(768..769, 1, 12).unwrap();
    let failure = oversized.try_next_batch().err().unwrap();
    assert_eq!(failure.kind, ErrorKind::ResourceLimit);
    assert_eq!(failure.offset, 152559);
    assert_eq!(failure.context, "complete ROOT basket");
    assert!(failure.requested_bytes > budget.snapshot().limit_bytes);
    budget.set_limit(800_000).unwrap();
    assert_eq!(
        oversized.try_next_batch().unwrap().unwrap().entry_range(),
        768..769
    );
}

#[test]
fn a_failed_later_branch_releases_work_without_publishing_a_partial_projection() {
    use froot::ErrorKind;

    let mut bytes = EVENTS.to_vec();
    bytes[152559 + 25] ^= 1; // Second y basket's self seek, from the ROOT manifest.
    let file = RootFile::from_source(
        MemorySource::new(bytes),
        ReadOptions::with_budget(800_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let x = tree.schema().field_named(b"x").unwrap().unwrap();
    let y = tree.schema().field_named(b"y").unwrap().unwrap();
    let plan = tree.prepare_projection(&[x, y]).unwrap();
    let mut reader = plan.reader(767..770, 1, 12).unwrap();
    let first = reader.try_next_batch().unwrap().unwrap();
    let baseline = file.accounting().retained_bytes;
    let error = reader.try_next_batch().err().unwrap();
    assert_eq!(error.kind, ErrorKind::Malformed);
    let context = error.read_context.unwrap();
    assert_eq!(context.entries, Some(768..769));
    assert_eq!(context.field_index, Some(1));
    assert_eq!(file.accounting().retained_bytes, baseline);
    assert_eq!(first.entry_range(), 767..768);
    assert!(reader.try_next_batch().unwrap().is_none());
}

#[test]
fn a_staged_projection_fetches_only_baskets_containing_selected_entries() {
    let source = Counting {
        bytes: EVENTS,
        reads: RefCell::new(Vec::new()),
    };
    let file = RootFile::from_source(&source, ReadOptions::with_budget(800_000).unwrap()).unwrap();
    let tree = file.tree("events").unwrap();
    let keep: Vec<_> = tree
        .select(["x"])
        .unwrap()
        .rows()
        .unwrap()
        .filter_map(|row| {
            let row = row.unwrap();
            matches!(row.get::<i32>("x").unwrap(), -7 | -4 | 6131).then(|| row.entry())
        })
        .collect();
    assert_eq!(keep, [1, 2, 2047]);
    let selected = tree.select(["x", "y"]).unwrap();
    source.reads.borrow_mut().clear();

    for invalid in [&[0, 0][..], &[4, 3], &[0, 2048], &[u64::MAX]] {
        assert_eq!(
            selected.rows_for(invalid).err().unwrap().kind,
            froot::ErrorKind::InvalidRequest
        );
    }
    assert!(selected.batches_for(&[]).unwrap().next().is_none());
    assert!(source.reads.borrow().is_empty());
    let batch = selected
        .batches_for(&keep)
        .unwrap()
        .next()
        .unwrap()
        .unwrap();
    assert_eq!(batch.entries(), keep);
    assert_eq!(batch.branch::<i32>("x").unwrap(), [-7, -4, 6131]);
    assert_eq!(batch.branch::<f64>("y").unwrap(), [1.25, 2.25, 2047.25]);
    assert_eq!(batch.row(2).unwrap().entry(), 2047);
    assert!(batch.row(3).is_err());
    // Both middle baskets are skipped. Each other basket is fetched once.
    assert_eq!(
        *source.reads.borrow(),
        [(32775, 2118), (193314, 3142), (56555, 6214), (196456, 2118)]
    );
    let row = selected.rows_for(&keep).unwrap().last().unwrap().unwrap();
    drop(keep);
    drop(selected);
    drop(tree);
    drop(file);
    assert_eq!(row.entry(), 2047);
    assert_eq!(row.view().entry(), 2047);
    assert_eq!(row.get::<i32>("x").unwrap(), 6131);
    assert_eq!(batch.entries(), [1, 2, 2047]);
}

#[test]
fn selected_entries_stay_aligned_when_the_budget_shortens_batches() {
    let file = RootFile::from_source(
        MemorySource::new(EVENTS),
        ReadOptions::with_budget(800_000).unwrap(),
    )
    .unwrap();
    let tree = file.tree("events").unwrap();
    let selected = tree.select(["x", "y"]).unwrap();
    let entries: Vec<_> = (0..2048).filter(|i| i % 3 != 0).collect();
    let budget = file.memory_budget();
    let baseline = budget.snapshot().retained_bytes;
    budget.set_limit(baseline + 16_000).unwrap();
    let mut seen = 0;
    let mut batches = 0;
    for batch in selected.batches_for(&entries).unwrap() {
        let batch = batch.unwrap();
        assert!(!batch.is_empty());
        let x = batch.branch::<i32>("x").unwrap();
        let y = batch
            .column(&batch.schema().field_at(1).unwrap())
            .unwrap()
            .as_f64()
            .unwrap();
        for (i, &e) in batch.entries().iter().enumerate() {
            assert_eq!(e, entries[seen]);
            assert_eq!(x[i], 3 * e as i32 - 10);
            assert_eq!(y[i], e as f64 + 0.25);
            seen += 1;
        }
        batches += 1;
    }
    assert!(batches > 2);
    assert_eq!(seen, entries.len());
    assert_eq!(budget.snapshot().retained_bytes, baseline);
}
