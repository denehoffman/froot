use froot::{
    ErrorKind, PrimitiveType, ReadOptions, RootFile, ScalarValue, Shape, io::MemorySource,
};
use xxhash_rust::xxh3::xxh3_64;

const RAW: &[u8] = include_bytes!("fixtures/rntuple_split/raw.root");
#[cfg(feature = "zlib")]
const ZLIB: &[u8] = include_bytes!("fixtures/rntuple_split/zlib.root");

const SCALARS: [(&[u8], PrimitiveType, u16); 11] = [
    (b"flag", PrimitiveType::Bool, 0),
    (b"i8", PrimitiveType::I8, 3),
    (b"u8", PrimitiveType::U8, 4),
    (b"i16", PrimitiveType::I16, 0x11),
    (b"u16", PrimitiveType::U16, 0x12),
    (b"i32", PrimitiveType::I32, 0x13),
    (b"u32", PrimitiveType::U32, 0x14),
    (b"i64", PrimitiveType::I64, 0x15),
    (b"u64", PrimitiveType::U64, 0x16),
    (b"f32", PrimitiveType::F32, 0x18),
    (b"f64", PrimitiveType::F64, 0x19),
];

fn expected(kind: PrimitiveType, entry: u64) -> ScalarValue {
    let i = (entry % 8) as usize;
    let signed = |min, max| [min, max, 0, -1, min + 7, 1, max / 3, -max / 7][i];
    let unsigned = |max| [0, max, 1, max - 7, 11, 93, max / 3, max / 7][i];
    match kind {
        PrimitiveType::Bool => ScalarValue::Bool(entry % 11 < 4),
        PrimitiveType::I8 => ScalarValue::I8(signed(i8::MIN.into(), i8::MAX.into()) as i8),
        PrimitiveType::U8 => ScalarValue::U8(unsigned(u8::MAX.into()) as u8),
        PrimitiveType::I16 => ScalarValue::I16(signed(i16::MIN.into(), i16::MAX.into()) as i16),
        PrimitiveType::U16 => ScalarValue::U16(unsigned(u16::MAX.into()) as u16),
        PrimitiveType::I32 => ScalarValue::I32(signed(i32::MIN.into(), i32::MAX.into()) as i32),
        PrimitiveType::U32 => ScalarValue::U32(unsigned(u32::MAX.into()) as u32),
        PrimitiveType::I64 => ScalarValue::I64(signed(i64::MIN, i64::MAX)),
        PrimitiveType::U64 => ScalarValue::U64(unsigned(u64::MAX)),
        PrimitiveType::F32 => ScalarValue::F32(f32::from_bits(
            [
                0x8000_0000,
                0xffc0_1234,
                0x7f80_0000,
                0xff80_0000,
                0x0000_0001,
                0x0000_0000,
                0xbc3d_9021,
                0x7fc0_5678,
            ][i],
        )),
        PrimitiveType::F64 => ScalarValue::F64(f64::from_bits(
            [
                0x8000_0000_0000_0000,
                0xfff8_0000_0000_1234,
                0x7ff0_0000_0000_0000,
                0xfff0_0000_0000_0000,
                1,
                0,
                0xbfa3_f05a_0000_0053,
                0x7ff8_0000_0000_5678,
            ][i],
        )),
    }
}

fn assert_same(actual: ScalarValue, expected: ScalarValue) {
    match (actual, expected) {
        (ScalarValue::F32(a), ScalarValue::F32(b)) => assert_eq!(a.to_bits(), b.to_bits()),
        (ScalarValue::F64(a), ScalarValue::F64(b)) => assert_eq!(a.to_bits(), b.to_bits()),
        (a, b) => assert_eq!(a, b),
    }
}

fn open(bytes: &[u8]) -> RootFile<MemorySource<&[u8]>> {
    RootFile::from_source(
        MemorySource::new(bytes),
        ReadOptions::with_budget(512_000).unwrap(),
    )
    .unwrap()
}

fn verify_scalars(bytes: &[u8]) {
    let file = open(bytes);
    let keys = file.key_catalog();
    let ntuple = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let entries = 1..62;
    for (name, kind, code) in SCALARS {
        let field = ntuple.schema().field_named(name).unwrap().unwrap();
        assert_eq!(field.shape(), Some(Shape::Primitive(kind)), "{name:?}");
        let plan = ntuple.prepare(&field).unwrap();
        assert_eq!(plan.physical_column().type_code, code);
        let mut reader = plan.reader(entries.clone(), 7, 128).unwrap();
        let mut next = entries.start;
        for batch in reader.batches() {
            let batch = batch.unwrap();
            for row in 0..batch.len() {
                let value = batch.row(row).unwrap();
                assert_eq!(value.entry(), next);
                assert_same(value.scalar(&field).unwrap(), expected(kind, next));
                next += 1;
            }
        }
        assert_eq!(next, entries.end);
    }
    for (name, axes, kind, code) in [
        (
            b"matrix".as_slice(),
            [2, 3].as_slice(),
            PrimitiveType::I16,
            0x11,
        ),
        (b"flags".as_slice(), [5].as_slice(), PrimitiveType::Bool, 0),
    ] {
        let field = ntuple.schema().field_named(name).unwrap().unwrap();
        assert_eq!(field.dimensions(), Some(axes));
        let plan = ntuple.prepare(&field).unwrap();
        assert_eq!(plan.physical_column().type_code, code);
        let mut reader = plan.reader(entries.clone(), 5, 128).unwrap();
        for batch in reader.batches() {
            let batch = batch.unwrap();
            for (row, entry) in batch.entry_range().enumerate() {
                let array = batch.row(row).unwrap().fixed_array(&field).unwrap();
                assert_eq!(array.dimensions(), axes);
                let values = array.values();
                for index in 0..values.len() {
                    assert_same(
                        values.get(index).unwrap(),
                        expected(kind, entry * values.len() as u64 + index as u64),
                    );
                }
            }
        }
    }
    let pair = ntuple.schema().field_named(b"pair").unwrap().unwrap();
    let plan = ntuple.prepare(&pair).unwrap();
    assert_eq!(
        plan.physical_columns()
            .map(|col| col.type_code)
            .collect::<Vec<_>>(),
        [0x13, 0x18]
    );
    let mut reader = plan.reader(entries, 5, 128).unwrap();
    for batch in reader.batches() {
        let batch = batch.unwrap();
        let columns = batch.column(&pair).unwrap().as_record().unwrap();
        let first = columns.field_named(b"_0").unwrap().unwrap();
        let second = columns.field_named(b"_1").unwrap().unwrap();
        for (local, entry) in batch.entry_range().enumerate() {
            let row = columns.row(local).unwrap();
            assert_same(
                row.scalar(&first).unwrap(),
                expected(PrimitiveType::I32, entry + 3),
            );
            assert_same(
                row.scalar(&second).unwrap(),
                expected(PrimitiveType::F32, entry + 5),
            );
        }
    }
}

#[test]
fn reads_root_split_scalars_fixed_axes_and_packed_bits() {
    verify_scalars(RAW);
}

#[cfg(feature = "zlib")]
#[test]
fn reads_compressed_split_pages_after_decompression() {
    verify_scalars(ZLIB);
}

fn edit_column(lane: usize, edit: impl FnOnce(&mut [u8])) -> Vec<u8> {
    let file = open(RAW);
    let keys = file.key_catalog();
    let ntuple = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let list = ntuple.cluster_groups()[0].page_list;
    assert_eq!(list.stored_bytes, list.decoded_bytes);
    let mut modified = RAW.to_vec();
    let list = &mut modified[list.offset as usize..(list.offset + list.stored_bytes) as usize];
    let len = |bytes: &[u8], at| {
        i64::from_le_bytes(bytes[at..at + 8].try_into().unwrap()).unsigned_abs() as usize
    };
    let mut frame = 16 + len(list, 16) + 2 * 12;
    for _ in 0..lane {
        frame += len(list, frame);
    }
    let end = frame + len(list, frame);
    edit(&mut list[frame..end]);
    let checksum = list.len() - 8;
    let hash = xxh3_64(&list[..checksum]);
    list[checksum..].copy_from_slice(&hash.to_le_bytes());
    modified
}

fn assert_unpublished(bytes: &[u8], name: &[u8], context: &'static str) {
    let file = open(bytes);
    let keys = file.key_catalog();
    let ntuple = file
        .open_rntuple(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let field = ntuple.schema().field_named(name).unwrap().unwrap();
    let plan = ntuple.prepare(&field).unwrap();
    let mut reader = plan.reader(0..5, 5, 128).unwrap();
    let error = reader.try_next_batch().err().unwrap();
    assert_eq!((error.kind, error.context), (ErrorKind::Malformed, context));
    assert_eq!(reader.next_entry(), 0);
}

#[test]
fn rejects_oversized_split_and_bit_pages_before_publishing() {
    for (lane, field, bits) in [(3, b"i16".as_slice(), 16u32), (12, b"flags".as_slice(), 1)] {
        let altered = edit_column(lane, |column| {
            let elements = i32::from_le_bytes(column[12..16].try_into().unwrap()).unsigned_abs();
            let actual = u32::from_le_bytes(column[16..20].try_into().unwrap());
            assert_eq!(actual, (elements * bits).div_ceil(8));
            column[16..20].copy_from_slice(&(actual + 1).to_le_bytes());
        });
        assert_unpublished(&altered, field, "invalid RNTuple sealed page extent");
    }
}

#[test]
fn rejects_inconsistent_split_array_coordinates() {
    let altered = edit_column(11, |column| {
        let offset = column.len() - 12;
        assert_eq!(&column[offset..offset + 8], &0u64.to_le_bytes());
        column[offset..offset + 8].copy_from_slice(&1u64.to_le_bytes());
    });
    assert_unpublished(
        &altered,
        b"matrix",
        "RNTuple page range differs from its cluster element range",
    );
}
