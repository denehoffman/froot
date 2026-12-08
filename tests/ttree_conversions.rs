use froot::{
    BytesColumns, Error, ErrorKind, EventBatch, EventMapping, FieldHandle, FileWriter, FixedLeaf,
    LeafValues, MultiFileWriter, NamedLeaf, PrimitiveSlice, PrimitiveType, ReadOptions, RootFile,
    ScalarValue, TypedBatch, WriteOptions, WriterInput, WriterInputMapping, io::MemorySource,
};
use std::io::Cursor;

const EVENTS: &[u8] = include_bytes!("fixtures/ttree_projection/events.root");

struct EventNumber;

impl EventMapping for EventNumber {
    type Binding = FieldHandle;
    type Columns<'a> = &'a [i32];
    type View<'a> = i32;

    fn bind(field: &FieldHandle) -> Result<Self::Binding, Error> {
        Ok(field.clone())
    }

    fn bind_batch<'a>(
        field: &Self::Binding,
        batch: &'a EventBatch,
    ) -> Result<Self::Columns<'a>, Error> {
        batch.column(field)?.as_i32()
    }

    fn view<'a>(values: &Self::Columns<'a>, row: usize) -> Self::View<'a> {
        values[row]
    }
}

struct BorrowedEvents<'a> {
    name: &'a [u8],
    numbers: &'a [i32],
}

#[test]
fn file_writer_keeps_its_destination_if_the_application_mapping_panics() {
    struct Panicking;
    impl WriterInputMapping for Panicking {
        fn bind(&self) -> Result<WriterInput<'_>, Error> {
            panic!("application mapping failed");
        }
    }
    let mut writer = MultiFileWriter::new(
        Cursor::new(Vec::new()),
        WriteOptions::new(300_000, 2).unwrap(),
    )
    .unwrap();
    let tree = writer
        .add_scalar_tree(
            &writer.root(),
            b"mapped",
            b"event_number",
            PrimitiveType::I32,
        )
        .unwrap();
    let unwind = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        writer.append_mapped(&tree, &Panicking)
    }));
    assert!(unwind.is_err());
    assert_eq!(writer.entries(&tree).unwrap(), 0);
    writer
        .append_mapped(
            &tree,
            &BorrowedEvents {
                name: b"event_number",
                numbers: &[42],
            },
        )
        .unwrap();
    assert_eq!(writer.finish().unwrap().entries(&tree).unwrap(), 1);
}

impl WriterInputMapping for BorrowedEvents<'_> {
    fn bind(&self) -> Result<WriterInput<'_>, Error> {
        Ok(WriterInput::Scalars {
            branch: self.name,
            values: PrimitiveSlice::I32(self.numbers),
        })
    }
}

#[test]
fn borrows_typed_values_and_requires_an_explicit_target_name() {
    let file = RootFile::from_source(
        MemorySource::new(EVENTS),
        ReadOptions::with_budget(900_000).unwrap(),
    )
    .unwrap();
    let input_keys = file.key_catalog();
    let tree = file
        .open_tree(&input_keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let source = tree.schema().field_named(b"x").unwrap().unwrap();
    let plan = tree.prepare(&source).unwrap();
    let mapping = plan.prepare_mapping::<EventNumber>().unwrap();
    let batch = plan
        .reader(3..7, 4, 4096)
        .unwrap()
        .try_next_batch()
        .unwrap()
        .unwrap();
    let typed = batch.view_as(&mapping).unwrap();
    assert_eq!(typed.rows().collect::<Vec<_>>(), [-1, 2, 5, 8]);
    let mut writer = FileWriter::new_scalar_tree(
        Cursor::new(Vec::new()),
        b"mapped",
        b"event_number",
        PrimitiveType::I32,
        WriteOptions::new(300_000, 2).unwrap(),
    )
    .unwrap();
    let wrong = BorrowedEvents {
        name: b"x",
        numbers: typed.columns(),
    };
    let error = writer.append_mapped(&wrong).unwrap_err();
    assert_eq!(error.kind, ErrorKind::InvalidRequest);
    assert_eq!(error.progress().unwrap().accepted_entries, 0);
    let mapped = BorrowedEvents {
        name: b"event_number",
        numbers: typed.columns(),
    };
    writer.append_mapped(&mapped).unwrap();
    let output = writer.finish().unwrap().destination.into_inner();
    let output = RootFile::from_source(
        MemorySource::new(output),
        ReadOptions::with_budget(900_000).unwrap(),
    )
    .unwrap();
    let keys = output.key_catalog();
    let output_tree = output
        .open_tree(&keys.key_latest(b"mapped").unwrap().unwrap())
        .unwrap();
    assert!(output_tree.schema().field_named(b"x").unwrap().is_none());
    let name = output_tree
        .schema()
        .field_named(b"event_number")
        .unwrap()
        .unwrap();
    let written = output_tree
        .prepare(&name)
        .unwrap()
        .reader(0..4, 4, 4096)
        .unwrap()
        .try_next_batch()
        .unwrap()
        .unwrap();
    assert_eq!(
        written.column(&name).unwrap().as_i32().unwrap(),
        batch.column(&source).unwrap().as_i32().unwrap()
    );
}

#[test]
fn owned_narrowing_reports_the_exact_source_entry_and_preserves_the_batch() {
    let file = RootFile::from_source(
        MemorySource::new(EVENTS),
        ReadOptions::with_budget(900_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let key = keys.key_latest(b"events").unwrap().unwrap();
    let tree = file.open_tree(&key).unwrap();
    let event = tree.schema().field_named(b"x").unwrap().unwrap();
    let plan = tree.prepare(&event).unwrap();
    let mapping = plan.prepare_mapping::<EventNumber>().unwrap();
    let batch = plan
        .reader(44..48, 4, 4096)
        .unwrap()
        .try_next_batch()
        .unwrap()
        .unwrap();
    let typed = batch.view_as(&mapping).unwrap();
    let mut narrowed = typed.try_map_rows(|value| {
        i8::try_from(value)
            .map_err(|_| Error::codec(ErrorKind::InvalidRequest, "event number does not fit i8"))
    });
    assert_eq!(narrowed.next().unwrap().unwrap(), 122);
    assert_eq!(narrowed.next().unwrap().unwrap(), 125);
    let error = narrowed.next().unwrap().unwrap_err();
    let context = error.read_context.unwrap();
    assert_eq!(context.dataset_key_offset, key.offset());
    assert!(context.field_index.is_none());
    assert_eq!(context.entries, Some(46..47));
    assert_eq!(
        batch.column(&event).unwrap().as_i32().unwrap(),
        [122, 125, 128, 131]
    );
    assert_eq!(typed.row(3).unwrap(), 131);
}

fn field(parent: &FieldHandle, name: &[u8]) -> Result<FieldHandle, Error> {
    parent
        .children()
        .into_iter()
        .flatten()
        .find(|field| field.name() == name)
        .ok_or_else(|| Error::codec(ErrorKind::InvalidRequest, "missing kinematics field"))
}

struct Kinematics;

struct KinematicsView {
    px: f64,
    event: i32,
}

#[derive(Debug, PartialEq)]
struct OutputEvent {
    px: f64,
    event_number: i8,
    category: u16,
}

impl TryFrom<KinematicsView> for OutputEvent {
    type Error = Error;

    fn try_from(view: KinematicsView) -> Result<Self, Error> {
        let event_number = i8::try_from(view.event)
            .map_err(|_| Error::codec(ErrorKind::InvalidRequest, "event number does not fit i8"))?;
        Ok(Self {
            px: view.px,
            event_number,
            category: 7,
        })
    }
}

impl EventMapping for Kinematics {
    type Binding = (FieldHandle, FieldHandle, FieldHandle, FieldHandle);
    type Columns<'a> = (&'a [f64], &'a [i32]);
    type View<'a> = KinematicsView;

    fn bind(p4: &FieldHandle) -> Result<Self::Binding, Error> {
        let momentum = field(p4, b"fP")?;
        let px = field(&momentum, b"fX")?;
        let event = p4
            .schema()
            .field_named(b"x")?
            .ok_or_else(|| Error::codec(ErrorKind::InvalidRequest, "missing event number"))?;
        Ok((p4.clone(), momentum, px, event))
    }

    fn bind_batch<'a>(
        (p4, momentum, px, event): &Self::Binding,
        batch: &'a EventBatch,
    ) -> Result<Self::Columns<'a>, Error> {
        Ok((
            batch
                .column(p4)?
                .as_record()?
                .column(momentum)?
                .as_record()?
                .column(px)?
                .as_f64()?,
            batch.column(event)?.as_i32()?,
        ))
    }

    fn view<'a>((px, events): &Self::Columns<'a>, row: usize) -> Self::View<'a> {
        KinematicsView {
            px: px[row],
            event: events[row],
        }
    }
}

struct FlatInput<'a>(&'a [NamedLeaf<'a>]);

impl WriterInputMapping for FlatInput<'_> {
    fn bind(&self) -> Result<WriterInput<'_>, Error> {
        Ok(WriterInput::LeafList {
            branch: b"flat",
            leaves: self.0,
        })
    }
}

#[test]
fn explicitly_flattens_members_and_supplies_the_new_required_column() {
    let file = RootFile::from_source(
        MemorySource::new(EVENTS),
        ReadOptions::with_budget(900_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let event = tree.schema().field_named(b"x").unwrap().unwrap();
    let p4 = tree.schema().field_named(b"p4").unwrap().unwrap();
    let plan = tree
        .combine_prepared([
            tree.prepare(&event).unwrap(),
            tree.prepare_members(&p4, &[&[b"fP", b"fX"]]).unwrap(),
        ])
        .unwrap();
    let event = plan.schema().field_named(b"x").unwrap().unwrap();
    let p4 = plan.schema().field_named(b"p4").unwrap().unwrap();
    let momentum = field(&p4, b"fP").unwrap();
    let px = field(&momentum, b"fX").unwrap();
    let mapping = plan.prepare_mapping::<Kinematics>(&p4).unwrap();
    let batch = plan
        .reader(41..45, 4, 4096)
        .unwrap()
        .try_next_batch()
        .unwrap()
        .unwrap();
    let typed = batch.view_as(&mapping).unwrap();
    let owned: Vec<_> = typed
        .try_map_rows(OutputEvent::try_from)
        .collect::<Result<_, _>>()
        .unwrap();
    let source = batch
        .column(&p4)
        .unwrap()
        .as_record()
        .unwrap()
        .column(&momentum)
        .unwrap()
        .as_record()
        .unwrap();
    for (row, output) in owned.iter().enumerate() {
        assert_eq!(output.px, source.row(row).unwrap().f64(&px).unwrap());
        assert_eq!(
            output.event_number,
            i8::try_from(batch.row(row).unwrap().i32(&event).unwrap()).unwrap()
        );
        assert_eq!(output.category, 7);
    }

    let mut writer = FileWriter::new_leaflist_tree(
        Cursor::new(Vec::new()),
        b"converted",
        b"flat",
        &[
            FixedLeaf {
                name: b"px",
                primitive: PrimitiveType::F64,
                dimensions: &[],
            },
            FixedLeaf {
                name: b"event_number",
                primitive: PrimitiveType::I8,
                dimensions: &[],
            },
            FixedLeaf {
                name: b"category",
                primitive: PrimitiveType::U16,
                dimensions: &[],
            },
        ],
        WriteOptions::new(300_000, 2).unwrap(),
    )
    .unwrap();
    let numbers = owned.iter().map(|row| row.event_number).collect::<Vec<_>>();
    let categories = owned.iter().map(|row| row.category).collect::<Vec<_>>();
    let leaves = [
        NamedLeaf {
            name: b"px",
            values: LeafValues::Scalar(PrimitiveSlice::F64(typed.columns().0)),
        },
        NamedLeaf {
            name: b"event_number",
            values: LeafValues::Scalar(PrimitiveSlice::I8(&numbers)),
        },
        NamedLeaf {
            name: b"category",
            values: LeafValues::Scalar(PrimitiveSlice::U16(&categories)),
        },
    ];
    let missing = writer.append_mapped(&FlatInput(&leaves[..2])).unwrap_err();
    assert_eq!(missing.kind, ErrorKind::InvalidRequest);
    assert_eq!(missing.progress().unwrap().accepted_entries, 0);
    let wrong_name = [
        NamedLeaf {
            name: b"unrelated",
            ..leaves[0]
        },
        leaves[1],
        leaves[2],
    ];
    assert_eq!(
        writer
            .append_mapped(&FlatInput(&wrong_name))
            .unwrap_err()
            .kind,
        ErrorKind::InvalidRequest
    );
    assert_eq!(writer.entries(), 0);
    writer.append_mapped(&FlatInput(&leaves)).unwrap();
    writer
        .append_input(WriterInput::LeafList {
            branch: b"flat",
            leaves: &leaves,
        })
        .unwrap();
    let output = writer.finish().unwrap().destination.into_inner();
    if let Some(path) = std::env::var_os("FROOT_CONVERSION_FIXTURE_OUTPUT") {
        std::fs::write(path, &output).unwrap();
    }
    let output = RootFile::from_source(
        MemorySource::new(output),
        ReadOptions::with_budget(900_000).unwrap(),
    )
    .unwrap();
    let keys = output.key_catalog();
    let tree = output
        .open_tree(&keys.key_latest(b"converted").unwrap().unwrap())
        .unwrap();
    let flat = tree.schema().field_named(b"flat").unwrap().unwrap();
    let plan = tree.prepare(&flat).unwrap();
    let written = plan
        .reader(0..8, 8, 4096)
        .unwrap()
        .try_next_batch()
        .unwrap()
        .unwrap();
    let record = written.column(plan.field()).unwrap().as_record().unwrap();
    let px = field(plan.field(), b"px").unwrap();
    let number = field(plan.field(), b"event_number").unwrap();
    let category = field(plan.field(), b"category").unwrap();
    for (row, expected) in owned.iter().cycle().take(8).enumerate() {
        let actual = record.row(row).unwrap();
        assert_eq!(actual.f64(&px).unwrap(), expected.px);
        assert_eq!(
            actual.scalar(&number).unwrap(),
            ScalarValue::I8(expected.event_number)
        );
        assert_eq!(
            actual.scalar(&category).unwrap(),
            ScalarValue::U16(expected.category)
        );
    }
}

struct Text;

impl EventMapping for Text {
    type Binding = FieldHandle;
    type Columns<'a> = BytesColumns<'a>;
    type View<'a> = &'a [u8];

    fn bind(field: &FieldHandle) -> Result<Self::Binding, Error> {
        Ok(field.clone())
    }

    fn bind_batch<'a>(
        field: &Self::Binding,
        batch: &'a EventBatch,
    ) -> Result<Self::Columns<'a>, Error> {
        batch.column(field)?.as_bytes()
    }

    fn view<'a>(columns: &Self::Columns<'a>, row: usize) -> Self::View<'a> {
        columns.row(row).unwrap()
    }
}

struct CheckedText<'a, 'batch> {
    view: &'a TypedBatch<'batch, Text>,
    values: &'a [&'batch [u8]],
}

impl WriterInputMapping for CheckedText<'_, '_> {
    fn bind(&self) -> Result<WriterInput<'_>, Error> {
        for value in self.view.try_map_rows(|bytes| {
            std::str::from_utf8(bytes)
                .map_err(|_| Error::codec(ErrorKind::InvalidRequest, "invalid text for label"))
        }) {
            value?;
        }
        Ok(WriterInput::Strings {
            branch: b"label",
            values: self.values,
        })
    }
}

#[test]
fn checked_text_mapping_leaves_the_bytes_and_writer_available_on_failure() {
    let file = RootFile::from_source(
        MemorySource::new(include_bytes!("fixtures/ttree_strings/events.root").as_slice()),
        ReadOptions::with_budget(900_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let source = tree.schema().field_named(b"std").unwrap().unwrap();
    let plan = tree.prepare(&source).unwrap();
    let mapping = plan.prepare_mapping::<Text>().unwrap();
    let batch = plan
        .reader(0..3, 3, 4096)
        .unwrap()
        .try_next_batch()
        .unwrap()
        .unwrap();
    let typed = batch.view_as(&mapping).unwrap();
    let values = typed.rows().collect::<Vec<_>>();
    let mut writer = FileWriter::new_cstring_tree(
        Cursor::new(Vec::new()),
        b"labels",
        b"label",
        16,
        WriteOptions::new(300_000, 2).unwrap(),
    )
    .unwrap();
    writer
        .append_input(WriterInput::Strings {
            branch: b"label",
            values: &values[..2],
        })
        .unwrap();
    let error = writer
        .append_mapped(&CheckedText {
            view: &typed,
            values: &values,
        })
        .unwrap_err();
    assert_eq!(error.kind, ErrorKind::InvalidRequest);
    assert_eq!(error.read_context.as_ref().unwrap().entries, Some(2..3));
    assert_eq!(error.progress().unwrap().accepted_entries, 2);
    assert_eq!(writer.entries(), 2);
    let raw = batch.column(plan.field()).unwrap().as_bytes().unwrap();
    assert!(raw.utf8(2).is_err());
    assert_eq!(raw.row(2).unwrap(), [0x80, 0xff, 0xc3, 0x28]);
    assert_eq!(typed.row(2).unwrap(), raw.row(2).unwrap());
    assert_eq!(raw.utf8(1).unwrap(), "plain");
    let valid = plan
        .reader(0..2, 2, 4096)
        .unwrap()
        .try_next_batch()
        .unwrap()
        .unwrap();
    let valid = valid.view_as(&mapping).unwrap();
    writer
        .append_mapped(&CheckedText {
            view: &valid,
            values: &values[..2],
        })
        .unwrap();
    let output = writer.finish().unwrap();
    assert_eq!(output.entries, 4);
    if let Some(path) = std::env::var_os("FROOT_CONVERSION_TEXT_OUTPUT") {
        std::fs::write(path, output.destination.into_inner()).unwrap();
    }
}
