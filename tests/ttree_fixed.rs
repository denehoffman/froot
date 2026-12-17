use froot::io::{ByteSource, MemorySource};
use froot::{
    Error, ErrorKind, EventBatch, EventMapping, FieldHandle, FileWriter, FixedArrayColumns,
    FixedLeaf, LeafValues, PrimitiveSlice, PrimitiveType, ReadOptions, RootFile, Shape, TTree,
    WriteCompression, WriteOptions,
};
use std::io::Cursor;

const EVENTS: &[u8] = include_bytes!("fixtures/ttree_fixed/events.root");
const MATRIX: &[FixedLeaf<'_>] = &[FixedLeaf {
    name: b"matrix",
    primitive: PrimitiveType::I32,
    dimensions: &[2, 3],
}];
const SINGLE: &[FixedLeaf<'_>] = &[FixedLeaf {
    name: b"single",
    primitive: PrimitiveType::Bool,
    dimensions: &[1],
}];
const PACKET: &[FixedLeaf<'_>] = &[
    FixedLeaf {
        name: b"energy",
        primitive: PrimitiveType::F64,
        dimensions: &[],
    },
    FixedLeaf {
        name: b"tag",
        primitive: PrimitiveType::U32,
        dimensions: &[],
    },
    FixedLeaf {
        name: b"bins",
        primitive: PrimitiveType::U16,
        dimensions: &[2, 2],
    },
];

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

fn field<S: ByteSource>(tree: &TTree<'_, S>, name: &[u8]) -> FieldHandle {
    tree.schema().field_named(name).unwrap().unwrap()
}

struct Matrix;
impl EventMapping for Matrix {
    type Binding = FieldHandle;
    type Columns<'a> = FixedArrayColumns<'a>;
    type View<'a> = &'a [i32];

    fn bind(field: &FieldHandle) -> Result<Self::Binding, Error> {
        assert_eq!(field.shape(), Some(Shape::FixedArray(PrimitiveType::I32)));
        assert_eq!(field.dimensions(), Some([2, 3].as_slice()));
        Ok(field.clone())
    }

    fn bind_batch<'a>(
        field: &Self::Binding,
        batch: &'a EventBatch,
    ) -> Result<Self::Columns<'a>, Error> {
        batch.column(field)?.as_fixed_array()
    }

    fn view<'a>(column: &Self::Columns<'a>, row: usize) -> Self::View<'a> {
        let PrimitiveSlice::I32(values) = column.row(row).unwrap().values() else {
            unreachable!();
        };
        values
    }
}

#[test]
fn discovers_and_projects_fixed_arrays_and_multi_leaf_branches() {
    let file = open(EVENTS);
    let tree = events(&file);
    let matrix = field(&tree, b"matrix");
    let packet = field(&tree, b"packet");
    let single = field(&tree, b"single");
    let counted = field(&tree, b"counted");
    assert_eq!(matrix.dimensions(), Some([2, 3].as_slice()));
    assert_eq!(
        matrix.element_shape(),
        Some(Shape::FixedArray(PrimitiveType::I32))
    );
    assert_eq!(single.dimensions(), Some([1].as_slice()));
    assert_eq!(
        single.element_shape(),
        Some(Shape::Primitive(PrimitiveType::Bool))
    );
    assert_eq!(packet.shape(), Some(Shape::Record));
    assert_eq!(counted.shape(), Some(Shape::Sequence));
    let mut children = packet.children().unwrap();
    let energy = children.next().unwrap();
    assert_eq!(energy.name(), b"energy");
    let tag = children.next().unwrap();
    assert_eq!(tag.name(), b"tag");
    let bins = children.next().unwrap();
    assert_eq!(bins.name(), b"bins");
    assert_eq!(bins.dimensions(), Some([2, 2].as_slice()));
    assert!(children.next().is_none());

    let member_plan = tree.prepare(&bins).unwrap();
    assert_eq!(member_plan.source_field().name(), b"bins");
    assert_eq!(member_plan.explain().physical_branch, b"packet");
    assert_eq!(member_plan.explain().basket_count, 3);
    assert!(member_plan.reader(8..26, 19, 7).is_err());
    let member = member_plan
        .reader(8..10, 10, 16)
        .unwrap()
        .try_next_batch()
        .unwrap()
        .unwrap();
    assert_eq!(
        member
            .column(member_plan.field())
            .unwrap()
            .as_fixed_array()
            .unwrap()
            .values(),
        PrimitiveSlice::U16(&[50032, 50033, 50034, 50035, 50036, 50037, 50038, 50039])
    );

    let plan = tree
        .prepare_projection(&[matrix, single, packet, bins])
        .unwrap();
    let mut fields = plan.schema().fields();
    let matrix = fields.next().unwrap();
    let single = fields.next().unwrap();
    let packet = fields.next().unwrap();
    let bins = fields.next().unwrap();
    let mapping = plan.prepare_mapping::<Matrix>(&matrix).unwrap();
    assert_eq!(plan.explain().last().unwrap().1.physical_branch, b"packet");
    let mut reader = plan.reader_with_cache(7..36, 12, 640, 5000).unwrap();
    let mut entry = 7;
    for batch in reader.batches() {
        let batch = batch.unwrap();
        let typed = batch.view_as(&mapping).unwrap();
        assert_eq!(typed.entry_range().start, entry);
        for (i, array) in typed.rows().enumerate() {
            let row = batch.row(i).unwrap();
            assert_eq!(row.entry(), entry);
            let base = entry as i32 * 100;
            assert_eq!(
                array,
                &[base, base + 1, base + 2, base + 10, base + 11, base + 12]
            );
            assert_eq!(
                row.fixed_array(&matrix).unwrap().values(),
                PrimitiveSlice::I32(array)
            );
            assert_eq!(
                row.fixed_array(&single).unwrap().values(),
                PrimitiveSlice::Bool(&[entry % 2 != 0])
            );
            let record = row.record(&packet).unwrap();
            let energy = record.field_named(b"energy").unwrap().unwrap();
            let tag = record.field_named(b"tag").unwrap().unwrap();
            let nested = record.field_named(b"bins").unwrap().unwrap();
            assert_eq!(record.f64(&energy).unwrap(), entry as f64 * 0.25 - 3.);
            assert_eq!(record.u32(&tag).unwrap(), 4_000_000_000 + entry as u32);
            let base = 50_000 + entry as u16 * 4;
            let direct = row.fixed_array(&bins).unwrap();
            assert_eq!(
                direct.values(),
                PrimitiveSlice::U16(&[base, base + 1, base + 2, base + 3])
            );
            assert_eq!(
                record.fixed_array(&nested).unwrap().values(),
                direct.values()
            );
            entry += 1;
        }
        assert!(
            batch
                .column(&matrix)
                .unwrap()
                .as_fixed_array()
                .unwrap()
                .row(batch.len())
                .is_err()
        );
    }
    assert_eq!(entry, 36);
}

fn append_branch<S: ByteSource>(
    tree: &TTree<'_, S>,
    name: &[u8],
    writer: &mut FileWriter<Cursor<Vec<u8>>>,
) {
    let plan = tree.prepare(&field(tree, name)).unwrap();
    let mut reader = plan.reader(0..tree.entries(), 11, 2000).unwrap();
    for batch in reader.batches() {
        let batch = batch.unwrap();
        let column = batch.column(plan.field()).unwrap();
        if name == b"packet" {
            let record = column.as_record().unwrap();
            let mut fields = record.fields();
            let energy = record
                .column(&fields.next().unwrap())
                .unwrap()
                .as_primitive()
                .unwrap();
            let tag = record
                .column(&fields.next().unwrap())
                .unwrap()
                .as_primitive()
                .unwrap();
            let bins = record
                .column(&fields.next().unwrap())
                .unwrap()
                .as_fixed_array()
                .unwrap();
            writer
                .append_leaflist(&[
                    LeafValues::Scalar(energy),
                    LeafValues::Scalar(tag),
                    bins.into(),
                ])
                .unwrap();
        } else {
            writer
                .append_leaflist(&[column.as_fixed_array().unwrap().into()])
                .unwrap();
        }
    }
}

#[test]
fn fixed_writer_round_trips_root_arrays_and_leaf_lists() {
    let source = open(EVENTS);
    let tree = events(&source);
    let profiles = [
        (WriteCompression::Raw, "raw"),
        (WriteCompression::Zlib { level: 4 }, "zlib"),
    ];
    for (compression, mode) in profiles {
        if mode == "zlib" && !cfg!(feature = "zlib") {
            continue;
        }
        for (name, leaves) in [("matrix", MATRIX), ("single", SINGLE), ("packet", PACKET)] {
            let options = WriteOptions::new(3_000_000, 8)
                .unwrap()
                .with_compression(compression);
            let mut writer = FileWriter::new_leaflist_tree(
                Cursor::new(Vec::new()),
                b"events",
                name.as_bytes(),
                leaves,
                options,
            )
            .unwrap();
            assert_eq!(
                writer.append(&[1]).unwrap_err().kind,
                ErrorKind::InvalidRequest
            );
            append_branch(&tree, name.as_bytes(), &mut writer);
            let output = writer.finish().unwrap();
            assert_eq!(output.entries, tree.entries());
            let bytes = output.destination.into_inner();
            let reopened = open(&bytes);
            let reopened = events(&reopened);
            let copied = field(&reopened, name.as_bytes());
            assert_eq!(copied.shape(), field(&tree, name.as_bytes()).shape());
            let plan = reopened.prepare(&copied).unwrap();
            assert_eq!(plan.explain().basket_count, 5);
            let mut reader = plan.reader(0..39, 16, 512).unwrap();
            let mut rows = 0;
            for batch in reader.batches() {
                let batch = batch.unwrap();
                let column = batch.column(plan.field()).unwrap();
                if name == "packet" {
                    assert_eq!(column.as_record().unwrap().len(), batch.len());
                } else {
                    assert_eq!(
                        column.as_fixed_array().unwrap().dimensions(),
                        leaves[0].dimensions
                    );
                }
                rows += batch.len();
            }
            assert_eq!(rows, 39);
            if let Some(dir) = std::env::var_os("FROOT_FIXED_FIXTURE_OUTPUT") {
                std::fs::write(
                    std::path::PathBuf::from(dir).join(format!("{name}-{mode}.root")),
                    bytes,
                )
                .unwrap();
            }
        }
    }
}

#[test]
fn fixed_writer_rejects_invalid_shapes_and_extents_before_accepting_rows() {
    for dimensions in [&[0][..], &[usize::MAX, 3], &[i32::MAX as usize, 2]] {
        let leaf = FixedLeaf {
            dimensions,
            ..MATRIX[0]
        };
        let options = WriteOptions::new(1_000_000, 8).unwrap();
        let error = FileWriter::new_leaflist_tree(
            Cursor::new(Vec::new()),
            b"events",
            b"matrix",
            &[leaf],
            options,
        )
        .err()
        .unwrap();
        assert_eq!(error.error.kind, ErrorKind::InvalidRequest);
        assert!(error.destination.into_inner().is_empty());
    }
    let options = WriteOptions::new(1_000_000, 8).unwrap();
    let mut writer = FileWriter::new_leaflist_tree(
        Cursor::new(Vec::new()),
        b"events",
        b"packet",
        PACKET,
        options,
    )
    .unwrap();
    let energies = LeafValues::Scalar(PrimitiveSlice::F64(&[1., 2.]));
    let tags = LeafValues::Scalar(PrimitiveSlice::U32(&[42, 43]));
    for (dimensions, bins) in [
        (&[4][..], &[1, 2, 3, 4, 5, 6, 7, 8][..]),
        (&[2, 2][..], &[1, 2, 3][..]),
        (&[2, 2][..], &[1, 2, 3, 4][..]),
    ] {
        let bins = LeafValues::FixedArray {
            dimensions,
            values: PrimitiveSlice::U16(bins),
        };
        let error = writer.append_leaflist(&[energies, tags, bins]).unwrap_err();
        assert_eq!(error.kind, ErrorKind::InvalidRequest);
        assert_eq!(writer.entries(), 0);
        assert_eq!(error.progress().unwrap().accepted_entries, 0);
    }
    writer
        .append_leaflist(&[
            energies,
            tags,
            LeafValues::FixedArray {
                dimensions: &[2, 2],
                values: PrimitiveSlice::U16(&[1, 2, 3, 4, 5, 6, 7, 8]),
            },
        ])
        .unwrap();
    assert_eq!(writer.finish().unwrap().entries, 2);
}

#[test]
fn disagreed_leaf_length_and_bad_payload_are_never_published() {
    let mut corrupt = EVENTS.to_vec();
    let name = b"matrix[2][3]";
    let title = corrupt
        .windows(name.len())
        .rposition(|bytes| bytes == name)
        .unwrap();
    corrupt[title + name.len() - 2] = b'4';
    let file = open(&corrupt);
    let tree = events(&file);
    let matrix = field(&tree, b"matrix");
    assert_eq!(matrix.shape(), None);
    assert_eq!(
        tree.prepare(&matrix).err().unwrap().kind,
        ErrorKind::Unsupported
    );
    assert!(tree.prepare(&field(&tree, b"packet")).is_ok());
    assert_eq!(tree.rows().err().unwrap().kind, ErrorKind::Unsupported);
    let selection = tree.select(["packet"]).unwrap();
    let first = selection.rows().unwrap().next().unwrap().unwrap();
    let packet = first.record("packet").unwrap();
    let energy = packet.field_named(b"energy").unwrap().unwrap();
    assert_eq!(packet.f64(&energy).unwrap(), -3.);
    assert!(first.get::<i32>("matrix").is_err());

    let mut corrupt = EVENTS.to_vec();
    let marker = b"\x07TBasket\x06single";
    let at = corrupt
        .windows(marker.len())
        .position(|bytes| bytes == marker)
        .unwrap()
        - 34;
    let header = u16::from_be_bytes(corrupt[at + 14..at + 16].try_into().unwrap()) as usize;
    corrupt[at + header + 3] = 2;
    let file = open(&corrupt);
    let tree = events(&file);
    let plan = tree.prepare(&field(&tree, b"single")).unwrap();
    let mut reader = plan.reader(1..9, 8, 8).unwrap();
    let error = reader.try_next_batch().err().unwrap();
    assert_eq!(error.kind, ErrorKind::Malformed);
    assert_eq!(error.read_context.unwrap().entries, Some(3..4));
    assert!(reader.try_next_batch().unwrap().is_none());
}

#[test]
fn a_single_aliased_leaf_keeps_branch_and_member_identities() {
    for (dimensions, input) in [
        (&[][..], LeafValues::Scalar(PrimitiveSlice::U16(&[10, 11]))),
        (
            &[1][..],
            LeafValues::FixedArray {
                dimensions: &[1],
                values: PrimitiveSlice::U16(&[10, 11]),
            },
        ),
    ] {
        let declarations = [FixedLeaf {
            name: b"count",
            primitive: PrimitiveType::U16,
            dimensions,
        }];
        let mut writer = FileWriter::new_leaflist_tree(
            Cursor::new(Vec::new()),
            b"events",
            b"packet",
            &declarations,
            WriteOptions::new(800_000, 4).unwrap(),
        )
        .unwrap();
        let target = writer.schema().field_named(b"packet").unwrap().unwrap();
        assert_eq!(target.shape(), Some(Shape::Record));
        let target_child = target.children().unwrap().next().unwrap();
        assert_eq!(target_child.name(), b"count");
        writer.append_leaflist(&[input]).unwrap();
        let bytes = writer.finish().unwrap().destination.into_inner();
        let file = open(&bytes);
        let tree = events(&file);
        let branch = field(&tree, b"packet");
        let child = branch.children().unwrap().next().unwrap();
        assert_eq!(child.name(), b"count");
        assert_eq!(child.shape(), target_child.shape());
        let plan = tree.prepare(&child).unwrap();
        assert_eq!(plan.source_field().name(), b"count");
        assert_eq!(plan.explain().physical_branch, b"packet");
        let batch = plan
            .reader(0..2, 2, 4)
            .unwrap()
            .try_next_batch()
            .unwrap()
            .unwrap();
        let column = batch.column(plan.field()).unwrap();
        let values = if dimensions.is_empty() {
            column.as_primitive().unwrap()
        } else {
            column.as_fixed_array().unwrap().values()
        };
        assert_eq!(values, PrimitiveSlice::U16(&[10, 11]));
    }
}

#[test]
fn retained_fixed_columns_are_charged_and_resource_retry_keeps_entry_coordinates() {
    let file = open(EVENTS);
    let tree = events(&file);
    let plan = tree.prepare(&field(&tree, b"packet")).unwrap();
    let budget = file.memory_budget();
    let original_limit = budget.snapshot().limit_bytes;
    let mut reader = plan.reader(0..39, 5, 100).unwrap();
    let baseline = budget.snapshot().retained_bytes;
    let first = reader.try_next_batch().unwrap().unwrap();
    let live = budget.snapshot().retained_bytes;
    assert!(live >= baseline + 5 * 20);
    budget.set_limit(live).unwrap();
    let refusal = reader.try_next_batch().err().unwrap();
    assert_eq!(refusal.kind, ErrorKind::ResourceLimit);
    assert_eq!(refusal.read_context.unwrap().entries, Some(5..6));
    assert_eq!(budget.snapshot().retained_bytes, live);
    drop(first);
    assert_eq!(budget.snapshot().retained_bytes, baseline);
    budget.set_limit(original_limit).unwrap();
    assert_eq!(
        reader.try_next_batch().unwrap().unwrap().entry_range(),
        5..10
    );
}

#[test]
fn selected_fixed_arrays_keep_their_shape_across_baskets() -> Result<(), froot::Error> {
    let file = open(EVENTS);
    let tree = events(&file);
    let ids = [0, 7, 35];
    let batch = tree
        .select(["matrix"])?
        .batches_for(&ids)?
        .next()
        .unwrap()?;
    let matrix = batch.branch_column("matrix")?.as_fixed_array()?;
    for (row, entry) in ids.into_iter().enumerate() {
        let base = 100 * entry as i32;
        assert_eq!(
            matrix.row(row)?.values(),
            PrimitiveSlice::I32(&[base, base + 1, base + 2, base + 10, base + 11, base + 12])
        );
    }
    Ok(())
}
