use super::*;
use crate::objects::plots::Pointers;
use std::io::Cursor;

fn bytes(f: impl FnOnce(&mut Encoder<'_, Cursor<Vec<u8>>>) -> io::Result<()>) -> Vec<u8> {
    let mut data = Cursor::new(Vec::new());
    f(&mut Encoder {
        sink: &mut data,
        pos: 0,
        base: 0,
    })
    .unwrap();
    data.into_inner()
}

fn decode<T: Model>(source: &[u8], budget: &MemoryBudget) -> Result<T, Error> {
    let mut wire = Wire::new(source, 0);
    let mut pointers = Pointers::new(0);
    let value = T::read(
        &mut wire,
        &mut Input {
            pointers: &mut pointers,
            budget: budget.clone(),
        },
    )?;
    wire.finish()?;
    Ok(value)
}

#[test]
fn historical_vectors_keep_the_correct_base_and_write_the_current_layout() {
    let budget = MemoryBudget::new(4096).unwrap();
    for version in [1, 2, 3, 4] {
        let data = bytes(|e| {
            let start = e.begin_frame(version)?;
            if version != 2 {
                e.tobject(7, 0)?;
            }
            for x in [1.25_f64, -2., 3.] {
                e.u64(x.to_bits())?;
            }
            e.end_frame(start)
        });
        let result = decode::<TVector3>(&data, &budget);
        if version == 4 {
            assert_eq!(result.unwrap_err().kind, ErrorKind::Unsupported);
            continue;
        }
        let vector = result.unwrap();
        assert_eq!(vector.object.unique_id, if version == 2 { 0 } else { 7 });
        assert_eq!((vector.x, vector.y, vector.z), (1.25, -2., 3.));
        let copy = bytes(|e| vector.write(e));
        assert_eq!(&copy[4..6], &[0, 3]);
        assert_eq!(decode::<TVector3>(&copy, &budget).unwrap(), vector);
    }
}

#[test]
fn version_one_index_keeps_packed_keys() {
    let data = bytes(|e| {
        let start = e.begin_frame(1)?;
        let parent = e.begin_frame(1)?;
        e.named(b"", b"")?;
        e.end_frame(parent)?;
        e.string(b"id")?;
        e.string(b"0")?;
        e.u64(2)?;
        for x in [1 << 31, 2 << 31, 1, 0] {
            e.u64(x)?;
        }
        e.end_frame(start)
    });
    let budget = MemoryBudget::new(4096).unwrap();
    let index = decode::<TTreeIndex>(&data, &budget).unwrap();
    assert!(index.minor_values().is_none());
    assert_eq!(index.major_values(), &[1 << 31, 2 << 31]);
    assert_eq!(index.entry_numbers(), &[1, 0]);
    let copy = bytes(|e| index.write(e));
    assert_eq!(&copy[4..6], &[0, 1]);
    assert!(decode::<TTreeIndex>(&copy[..copy.len() - 1], &budget).is_err());
}

#[test]
fn declared_extents_are_checked_before_allocating_and_reservations_are_released() {
    let budget = MemoryBudget::new(512).unwrap();
    let initial = budget.snapshot().retained_bytes;
    for size in [-1, i32::MAX] {
        assert_eq!(
            decode::<TArrayD>(&size.to_be_bytes(), &budget)
                .err()
                .unwrap()
                .kind,
            ErrorKind::Malformed
        );
    }
    let data = bytes(|e| TArrayD::new(vec![0.; 100]).write(e));
    assert_eq!(
        decode::<TArrayD>(&data, &budget).err().unwrap().kind,
        ErrorKind::ResourceLimit
    );
    assert_eq!(budget.snapshot().retained_bytes, initial);
    budget.set_limit(2048).unwrap();
    let array = decode::<TArrayD>(&data, &budget).unwrap();
    assert!(budget.snapshot().retained_bytes >= initial + 800);
    drop(array);
    assert_eq!(budget.snapshot().retained_bytes, initial);
}

fn linked_arrays(n: usize, cycle: bool) -> Vec<u8> {
    bytes(|e| {
        let outer = e.array(n)?;
        let mut previous = 0;
        for _ in 0..n {
            let (object, tag) = e.object(b"TObjArray")?;
            let inner = e.array(1)?;
            e.u32(if cycle { tag } else { previous })?;
            e.end_frame(inner)?;
            e.end_frame(object)?;
            previous = tag;
        }
        e.end_frame(outer)
    })
}

#[test]
fn references_cannot_create_cycles_or_bypass_the_depth_limit() {
    let budget = MemoryBudget::new(1_000_000).unwrap();
    let initial = budget.snapshot().retained_bytes;
    let a = decode::<TObjArray>(&linked_arrays(MAX_DEPTH, false), &budget).unwrap();
    let copy = bytes(|e| a.write(e));
    assert_eq!(
        decode::<TObjArray>(&copy, &budget).unwrap().len(),
        MAX_DEPTH
    );
    drop(a);
    for bad in [linked_arrays(1, true), linked_arrays(MAX_DEPTH + 1, false)] {
        let error = decode::<TObjArray>(&bad, &budget).err().unwrap();
        assert_eq!(error.kind, ErrorKind::Unsupported);
    }
    assert_eq!(budget.snapshot().retained_bytes, initial);
}

#[test]
fn clone_extents_and_slot_versions_are_checked_before_publication() {
    let budget = MemoryBudget::new(100_000).unwrap();
    let initial = budget.snapshot().retained_bytes;
    let frame = |bits, n, lower, presence, version| {
        bytes(|e| {
            let start = e.begin_frame(4)?;
            e.tobject(0, bits)?;
            e.string(b"clones")?;
            e.string(b"TObjString;1")?;
            e.u32(n)?;
            e.u32(lower)?;
            e.u8(presence)?;
            let item = e.begin_frame(version)?;
            e.tobject(42, 0)?;
            e.string(b"x")?;
            e.end_frame(item)?;
            e.end_frame(start)
        })
    };
    let valid = frame(0, 1, 0, 1, 1);
    assert_eq!(decode::<TClonesArray>(&valid, &budget).unwrap().len(), 1);
    for bad in [
        frame(0, i32::MAX as u32, 0, 1, 1),
        frame(0, 1, i32::MAX as u32, 1, 1),
        frame(0, 1, 0, 2, 1),
        frame(0, 1, 0, 1, 2),
        frame(crate::decoder::clones::BYPASS_STREAMER, 2, 0, 1, 1),
    ] {
        let error = decode::<TClonesArray>(&bad, &budget).err().unwrap();
        assert_eq!(error.kind, ErrorKind::Malformed);
        assert_eq!(budget.snapshot().retained_bytes, initial);
    }
}
