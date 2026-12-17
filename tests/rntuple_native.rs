use froot::{
    Error, ErrorKind, EventBatch, EventMapping, FieldHandle, FieldValues, FixedArrayColumns,
    PrimitiveSlice, PrimitiveType, RNTuple, RNTupleFieldTarget, RNTupleWriteOptions, RNTupleWriter,
    ReadOptions, RootFile, Shape, WriteStage, WriterState,
    io::{ByteSource, MemorySource},
};
use std::{io::Cursor, ops::Range};
use xxhash_rust::xxh3::xxh3_64;

const PRODUCER: &[u8] = include_bytes!("fixtures/rntuple_native/producer.root");
const ENTRIES: usize = 53;
const MATRIX_AXES: &[usize] = &[2, 1, 3];
const C_AXES: &[usize] = &[2, 3];
const FLAG_AXES: &[usize] = &[5];
const F32_BITS: [u32; 6] = [
    0x8000_0000,
    0x7fc0_1234,
    0x7f80_0000,
    0xff80_0000,
    1,
    0x3f80_0000,
];
const F64_BITS: [u64; 6] = [
    0x8000_0000_0000_0000,
    0x7ff8_0000_0000_1234,
    0x7ff0_0000_0000_0000,
    0xfff0_0000_0000_0000,
    1,
    0x3ff0_0000_0000_0000,
];

struct Values {
    flag: Vec<bool>,
    i8: Vec<i8>,
    u8: Vec<u8>,
    i16: Vec<i16>,
    u16: Vec<u16>,
    i32: Vec<i32>,
    u32: Vec<u32>,
    i64: Vec<i64>,
    u64: Vec<u64>,
    f32: Vec<f32>,
    f64: Vec<f64>,
    matrix: Vec<f32>,
    flags: Vec<bool>,
    c_matrix: Vec<i16>,
}

fn repeat<T: Copy>(pattern: [T; 6]) -> Vec<T> {
    pattern.into_iter().cycle().take(ENTRIES).collect()
}

impl Values {
    fn new() -> Self {
        Self {
            flag: (0..ENTRIES).map(|i| i % 7 < 3).collect(),
            i8: repeat([i8::MIN, i8::MAX, 0, 17, -7, 1]),
            u8: repeat([0, u8::MAX, 0, 17, 19, 1]),
            i16: repeat([i16::MIN, i16::MAX, 0, 17, -7, 1]),
            u16: repeat([0, u16::MAX, 0, 17, 19, 1]),
            i32: repeat([i32::MIN, i32::MAX, 0, 17, -7, 1]),
            u32: repeat([0, u32::MAX, 0, 17, 19, 1]),
            i64: repeat([i64::MIN, i64::MAX, 0, 17, -7, 1]),
            u64: repeat([0, u64::MAX, 0, 17, 19, 1]),
            f32: repeat(F32_BITS.map(f32::from_bits)),
            f64: repeat(F64_BITS.map(f64::from_bits)),
            matrix: F32_BITS
                .into_iter()
                .cycle()
                .take(ENTRIES * 6)
                .map(f32::from_bits)
                .collect(),
            flags: (0..ENTRIES * 5).map(|i| i % 7 < 3).collect(),
            c_matrix: (0..ENTRIES)
                .flat_map(|i| (0..6).map(move |j| (i * 9 + j) as i16))
                .collect(),
        }
    }

    fn fields(&self, rows: Range<usize>) -> [Case<'_>; 14] {
        let span = |elements| rows.start * elements..rows.end * elements;
        [
            Case::scalar(b"flag", 0, PrimitiveSlice::Bool(&self.flag[rows.clone()])),
            Case::scalar(b"i8", 3, PrimitiveSlice::I8(&self.i8[rows.clone()])),
            Case::scalar(b"u8", 4, PrimitiveSlice::U8(&self.u8[rows.clone()])),
            Case::scalar(b"i16", 5, PrimitiveSlice::I16(&self.i16[rows.clone()])),
            Case::scalar(b"u16", 6, PrimitiveSlice::U16(&self.u16[rows.clone()])),
            Case::scalar(b"i32", 7, PrimitiveSlice::I32(&self.i32[rows.clone()])),
            Case::scalar(b"u32", 8, PrimitiveSlice::U32(&self.u32[rows.clone()])),
            Case::scalar(b"i64", 9, PrimitiveSlice::I64(&self.i64[rows.clone()])),
            Case::scalar(b"u64", 10, PrimitiveSlice::U64(&self.u64[rows.clone()])),
            Case::scalar(b"f32", 12, PrimitiveSlice::F32(&self.f32[rows.clone()])),
            Case::scalar(b"f64", 13, PrimitiveSlice::F64(&self.f64[rows.clone()])),
            Case {
                name: b"matrix",
                code: 12,
                axes: MATRIX_AXES,
                values: PrimitiveSlice::F32(&self.matrix[span(6)]),
            },
            Case {
                name: b"flags",
                code: 0,
                axes: FLAG_AXES,
                values: PrimitiveSlice::Bool(&self.flags[span(5)]),
            },
            Case {
                name: b"c_matrix",
                code: 5,
                axes: C_AXES,
                values: PrimitiveSlice::I16(&self.c_matrix[span(6)]),
            },
        ]
    }
}

#[derive(Clone, Copy)]
struct Case<'a> {
    name: &'static [u8],
    code: u16,
    axes: &'static [usize],
    values: PrimitiveSlice<'a>,
}

impl<'a> Case<'a> {
    fn scalar(name: &'static [u8], code: u16, values: PrimitiveSlice<'a>) -> Self {
        Self {
            name,
            code,
            axes: &[],
            values,
        }
    }

    fn input(self) -> FieldValues<'a> {
        if self.axes.is_empty() {
            FieldValues::Scalar(self.values)
        } else {
            FieldValues::FixedArray {
                dimensions: self.axes,
                values: self.values,
            }
        }
    }

    fn target(self) -> RNTupleFieldTarget<'static> {
        RNTupleFieldTarget {
            name: self.name,
            primitive: self.values.kind(),
            dimensions: self.axes,
        }
    }
}

fn open(bytes: &[u8]) -> RootFile<MemorySource<&[u8]>> {
    RootFile::from_source(
        MemorySource::new(bytes),
        ReadOptions::with_budget(512_000).unwrap(),
    )
    .unwrap()
}

fn dataset<S: ByteSource>(file: &RootFile<S>) -> RNTuple<'_, S> {
    let keys = file.key_catalog();
    file.open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap()
}

fn equal_bits(a: PrimitiveSlice<'_>, b: PrimitiveSlice<'_>) -> bool {
    match (a, b) {
        (PrimitiveSlice::F32(a), PrimitiveSlice::F32(b)) => a
            .iter()
            .map(|x| x.to_bits())
            .eq(b.iter().map(|x| x.to_bits())),
        (PrimitiveSlice::F64(a), PrimitiveSlice::F64(b)) => a
            .iter()
            .map(|x| x.to_bits())
            .eq(b.iter().map(|x| x.to_bits())),
        _ => a == b,
    }
}

fn assert_values(ntuple: &RNTuple<'_, impl ByteSource>, values: &Values, producer: bool) {
    let cases = values.fields(0..ENTRIES);
    let count = cases.len() - usize::from(!producer);
    assert_eq!(ntuple.schema().len(), count);
    for (index, case) in cases[..count].iter().enumerate() {
        let field = ntuple.schema().field_named(case.name).unwrap().unwrap();
        assert_eq!(field.dimensions().unwrap_or(&[]), case.axes);
        let read = ntuple.prepare(&field).unwrap();
        let source = read.physical_column();
        assert_eq!(source.type_code, case.code);
        assert_eq!(
            source.bits_on_storage as usize,
            if case.code == 0 {
                1
            } else {
                8 * case.values.kind().width()
            }
        );
        let mut reader = read.reader(0..ENTRIES as u64, 7, 180).unwrap();
        for batch in reader.batches() {
            let batch = batch.unwrap();
            let got = batch.column(&field).unwrap();
            let got = if case.axes.is_empty() {
                got.as_primitive().unwrap()
            } else {
                got.as_fixed_array().unwrap().values()
            };
            let range = batch.entry_range();
            let expected = values.fields(range.start as usize..range.end as usize)[index].values;
            assert!(
                equal_bits(got, expected),
                "field {:?}, entries {range:?}",
                case.name
            );
        }
        assert_eq!(reader.next_entry(), ENTRIES as u64);
    }
}

struct MatrixBits;
impl EventMapping for MatrixBits {
    type Binding = FieldHandle;
    type Columns<'a> = FixedArrayColumns<'a>;
    type View<'a> = [u32; 6];

    fn bind(field: &FieldHandle) -> Result<Self::Binding, Error> {
        assert_eq!(field.shape(), Some(Shape::FixedArray(PrimitiveType::F32)));
        assert_eq!(field.dimensions(), Some(MATRIX_AXES));
        Ok(field.clone())
    }

    fn bind_batch<'a>(
        field: &FieldHandle,
        batch: &'a EventBatch,
    ) -> Result<Self::Columns<'a>, Error> {
        batch.column(field)?.as_fixed_array()
    }

    fn view<'a>(columns: &Self::Columns<'a>, row: usize) -> Self::View<'a> {
        let PrimitiveSlice::F32(values) = columns.row(row).unwrap().values() else {
            unreachable!()
        };
        std::array::from_fn(|i| values[i].to_bits())
    }
}

#[test]
fn reads_all_native_representations_in_root_produced_pages() {
    let file = open(PRODUCER);
    let ntuple = dataset(&file);
    assert_values(&ntuple, &Values::new(), true);
    let field = ntuple.schema().field_named(b"matrix").unwrap().unwrap();
    let read = ntuple.prepare(&field).unwrap();
    let mapping = read.prepare_mapping::<MatrixBits>().unwrap();
    let batch = read
        .reader(31..35, 5, 120)
        .unwrap()
        .try_next_batch()
        .unwrap()
        .unwrap();
    let typed = batch.view_as(&mapping).unwrap();
    assert_eq!(typed.entry_range(), 31..35);
    assert_eq!(typed.row(2).unwrap(), F32_BITS);
}

#[test]
fn writes_all_native_fields_under_one_fixed_schema() {
    let values = Values::new();
    let cases = values.fields(0..ENTRIES);
    let targets = cases.map(Case::target);
    let count = targets.len() - 1;
    let options = RNTupleWriteOptions::new(512_000, 3, 17).unwrap();
    let mut writer = RNTupleWriter::new_native(
        Cursor::new(Vec::new()),
        b"events",
        &targets[..count],
        options,
    )
    .unwrap();
    let declared: Vec<_> = writer.physical_columns().collect();
    assert_eq!(declared.len(), count);
    let one = values.fields(0..1).map(Case::input);
    let mut mismatched = values.fields(0..2).map(Case::input);
    mismatched[0] = one[0];
    assert_eq!(
        writer.append_fields(&mismatched[..count]).unwrap_err().kind,
        ErrorKind::InvalidRequest
    );
    assert_eq!(writer.entries(), 0);
    for (start, end) in [(0, 5), (5, 20), (20, 33), (33, 53)] {
        let input = values.fields(start..end).map(Case::input);
        writer.append_fields(&input[..count]).unwrap();
        if end == 33 {
            writer.flush().unwrap();
        }
    }
    let output = writer.finish().unwrap().destination.into_inner();
    let file = open(&output);
    let ntuple = dataset(&file);
    assert_eq!(ntuple.physical_columns(), declared);
    assert_values(&ntuple, &values, false);
    if let Some(path) = std::env::var_os("FROOT_RNTUPLE_NATIVE_OUTPUT") {
        std::fs::write(path, output).unwrap();
    }
}

#[test]
fn rejects_invalid_target_and_input_extents_before_accepting_values() {
    let options = || RNTupleWriteOptions::new(64_000, 3, 7).unwrap();
    let target = |dimensions| RNTupleFieldTarget {
        name: b"array",
        primitive: PrimitiveType::U16,
        dimensions,
    };
    for dimensions in [&[2, 0][..], &[usize::MAX, 2], &[i32::MAX as usize]] {
        let result = RNTupleWriter::new_native(
            Cursor::new(Vec::new()),
            b"events",
            &[target(dimensions)],
            options(),
        );
        let failure = result.err().unwrap();
        assert_eq!(failure.error.kind, ErrorKind::InvalidRequest);
        assert_eq!(failure.progress.stage, WriteStage::Untouched);
        assert!(failure.destination.into_inner().is_empty());
    }
    let mut writer = RNTupleWriter::new_native(
        Cursor::new(Vec::new()),
        b"events",
        &[target(&[2, 1])],
        options(),
    )
    .unwrap();
    for input in [
        FieldValues::FixedArray {
            dimensions: &[1, 2],
            values: PrimitiveSlice::U16(&[2, 3]),
        },
        FieldValues::FixedArray {
            dimensions: &[2, 1],
            values: PrimitiveSlice::U16(&[2, 3, 4]),
        },
        FieldValues::FixedArray {
            dimensions: &[2, 1],
            values: PrimitiveSlice::I16(&[2, 3]),
        },
    ] {
        assert_eq!(
            writer.append_fields(&[input]).unwrap_err().kind,
            ErrorKind::InvalidRequest
        );
        assert_eq!(writer.state(), WriterState::Open);
        assert_eq!(writer.entries(), 0);
    }
    writer
        .append_fields(&[FieldValues::FixedArray {
            dimensions: &[2, 1],
            values: PrimitiveSlice::U16(&[7, 8]),
        }])
        .unwrap();
    assert_eq!(writer.finish().unwrap().entries, 1);
}

#[test]
fn rejects_a_wrong_global_element_offset_for_a_fixed_array() {
    let file = open(PRODUCER);
    let ntuple = dataset(&file);
    let extent = ntuple.cluster_groups()[1].page_list;
    let field = ntuple.schema().field_named(b"matrix").unwrap().unwrap();
    let column = ntuple.prepare(&field).unwrap().physical_column().id.index();
    assert_eq!(extent.stored_bytes, extent.decoded_bytes);
    let mut bytes = PRODUCER.to_vec();
    let start = extent.offset as usize;
    let end = start + extent.stored_bytes as usize;
    let (data, checksum) = bytes[start..end].split_at_mut(extent.stored_bytes as usize - 8);
    let frame_size = |data: &[u8], offset| {
        i64::from_le_bytes(data[offset..offset + 8].try_into().unwrap()).unsigned_abs() as usize
    };
    let locations = 16 + frame_size(data, 16);
    let mut cursor = locations + 24;
    for _ in 0..column {
        cursor += frame_size(data, cursor);
    }
    let position = cursor + frame_size(data, cursor) - 12;
    // Entry 33 starts the second cluster, and each matrix contributes six elements.
    assert_eq!(&data[position..position + 8], &(33u64 * 6).to_le_bytes());
    data[position..position + 8].copy_from_slice(&33u64.to_le_bytes());
    checksum.copy_from_slice(&xxh3_64(data).to_le_bytes());
    let file = open(&bytes);
    let ntuple = dataset(&file);
    let field = ntuple.schema().field_named(b"matrix").unwrap().unwrap();
    let mut reader = ntuple
        .prepare(&field)
        .unwrap()
        .reader(33..34, 1, 24)
        .unwrap();
    let error = reader.try_next_batch().err().unwrap();
    assert_eq!(
        (error.kind, error.context),
        (
            ErrorKind::Malformed,
            "RNTuple page range differs from its cluster element range"
        )
    );
    assert_eq!(reader.next_entry(), 33);
}

#[test]
fn reads_native_fixed_arrays_through_shared_rows_and_columns() {
    let bytes = include_bytes!("fixtures/rntuple_discovery/mixed-raw.root");
    let file = RootFile::from_source(
        MemorySource::new(bytes.as_slice()),
        ReadOptions::with_budget(100_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let ntuple = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let field = ntuple.schema().field_named(b"pair").unwrap().unwrap();
    assert_eq!(field.shape(), Some(Shape::FixedArray(PrimitiveType::F32)));
    assert_eq!(field.dimensions(), Some(&[2][..]));
    let prepared = ntuple.prepare(&field).unwrap();
    let source = prepared.physical_column();
    assert_ne!(
        source.field,
        ntuple
            .fields()
            .find(|field| field.name == "pair")
            .unwrap()
            .id
    );
    let batch = prepared
        .reader(0..2, 2, 16)
        .unwrap()
        .try_next_batch()
        .unwrap()
        .unwrap();
    assert_eq!(batch.entry_range(), 0..2);
    let column = batch.column(&field).unwrap().as_fixed_array().unwrap();
    assert_eq!(
        column.values(),
        PrimitiveSlice::F32(&[1.5, -1.5, 2.5, -2.5])
    );
    assert_eq!(
        batch.row(1).unwrap().fixed_array(&field).unwrap().values(),
        PrimitiveSlice::F32(&[2.5, -2.5])
    );
}

#[test]
fn automatic_fixed_fields_share_a_budget_and_retry_before_shortening_batches() {
    let x: Vec<_> = (0..5500_i32).map(|i| i - 3000).collect();
    let pairs: Vec<_> = (0..11_000_u16).map(|i| i.wrapping_mul(19)).collect();
    let fields = [
        Case::scalar(b"x", 0x07, PrimitiveSlice::I32(&x)),
        Case {
            name: b"pairs",
            code: 0x06,
            axes: &[2],
            values: PrimitiveSlice::U16(&pairs),
        },
    ];
    let options = RNTupleWriteOptions::new(512_000, 2500, 3700).unwrap();
    let mut writer = RNTupleWriter::new_native(
        Cursor::new(Vec::new()),
        b"events",
        &fields.map(Case::target),
        options,
    )
    .unwrap();
    writer.append_fields(&fields.map(Case::input)).unwrap();
    let output = writer.finish().unwrap().destination.into_inner();
    for pressure in [false, true] {
        let file = open(&output);
        let ntuple = dataset(&file);
        let baseline = file.accounting().retained_bytes;
        let mut batches = ntuple.select(["pairs", "x"]).unwrap().batches().unwrap();
        let start = file.accounting().retained_bytes;
        if pressure {
            // Two outputs leave room for just one 10,000-byte page.
            file.memory_budget().set_limit(start + 22_000).unwrap();
        }
        for (i, expected) in x.chunks(1024).enumerate() {
            let batch = batches.next().unwrap().unwrap();
            assert_eq!(batch.field::<i32>("x").unwrap(), expected);
            let first = i * 1024 * 2;
            let actual = batch
                .field_column("pairs")
                .unwrap()
                .as_fixed_array()
                .unwrap();
            assert_eq!(
                actual.values(),
                PrimitiveSlice::U16(&pairs[first..first + expected.len() * 2])
            );
            drop(batch);
            if i == 0 {
                assert_eq!(file.accounting().retained_bytes > start, !pressure);
            }
        }
        assert!(batches.next().is_none());
        assert_eq!(file.accounting().retained_bytes, baseline);
    }
}
