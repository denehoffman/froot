use super::*;
use crate::{
    ParallelOptions,
    compression::{expand, expand_rntuple},
};

#[cfg(feature = "libdeflate")]
#[test]
fn zlib_selects_the_encoder_after_workspace_admission() {
    let budget = MemoryBudget::new(2 * ZLIB_WORKSPACE as u64).unwrap();
    let baseline = budget.snapshot().retained_bytes;
    let one_encoder = baseline + ZLIB_WORKSPACE as u64;
    budget.set_limit(one_encoder).unwrap();
    for level in 1..=9 {
        let setting = WriteCompression::Zlib { level };
        let encoder = BlockEncoder::new(&budget, setting).unwrap();
        assert_eq!(
            matches!(encoder.state, State::NativeZlib(_)),
            level > 1 && crate::compression::NATIVE_CODEC_TARGET
        );
        assert_eq!(budget.snapshot().retained_bytes, one_encoder);
        let refused = BlockEncoder::new(&budget, setting).err().unwrap();
        assert_eq!(refused.kind, ErrorKind::ResourceLimit);
        drop(encoder);
        assert_eq!(budget.snapshot().retained_bytes, baseline);
    }
}

fn settings() -> impl Iterator<Item = WriteCompression> {
    let mut codecs = Vec::new();
    if cfg!(feature = "lz4") {
        codecs.push(WriteCompression::Lz4);
    }
    for level in 1..=9 {
        if cfg!(feature = "zstd") {
            codecs.push(WriteCompression::Zstd { level });
        }
        if cfg!(feature = "lzma") {
            codecs.push(WriteCompression::Xz { level });
        }
        if cfg!(feature = "zlib") {
            codecs.push(WriteCompression::Zlib { level });
        }
    }
    codecs.into_iter()
}

#[test]
fn all_levels_reuse_workspace_and_round_trip_across_block_boundaries() {
    let budget = MemoryBudget::new(32 * 1024 * 1024).unwrap();
    let start = budget.snapshot().retained_bytes;
    let input: Vec<u8> = (0..2 * BLOCK + 64).map(|n| (n % 31) as u8).collect();
    let mut output = vec![0; input.len()];
    for setting in settings() {
        let mut encoder = BlockEncoder::new(&budget, setting).unwrap();
        let active = budget.snapshot().retained_bytes;
        assert!(active > start);
        for len in [
            64,
            256,
            4096,
            16384,
            16385,
            32768,
            BLOCK,
            BLOCK + 1,
            input.len(),
        ] {
            let value = &input[..len];
            let n = encoder
                .encode(value, &mut output[..len], 0, None)
                .unwrap_or_else(|e| panic!("{setting:?} with {len} bytes: {e}"));
            assert_eq!(budget.snapshot().retained_bytes, active);
            if len >= 256 {
                assert!(n.is_some(), "{setting:?} did not shrink {len}");
            }
            if let Some(n) = n {
                let mut stored = budget.allocate_buffer(n).unwrap();
                stored.as_mut_slice().copy_from_slice(&output[..n]);
                let decoded = expand(stored, 0, len, &budget, 0, None).unwrap();
                assert_eq!(decoded.as_slice(), value);
            }
        }
        drop(encoder);
        assert_eq!(budget.snapshot().retained_bytes, start);
    }
}

#[test]
fn raw_fallback_and_cancellation_are_independent_of_worker_count() {
    let budget = MemoryBudget::new(64 * 1024 * 1024).unwrap();
    let mut seed = 19u64;
    let noise: Vec<_> = (0..BLOCK)
        .map(|_| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            (seed >> 40) as u8
        })
        .collect();
    let mut mixed = vec![0; 2 * BLOCK];
    mixed[BLOCK..].copy_from_slice(&noise);
    let mut target = vec![0; mixed.len()];
    let mut other = target.clone();
    let parallel = ParallelOptions::new(2, 32 * 1024 * 1024).unwrap();
    let cancelled = CancellationToken::new();
    cancelled.cancel();
    for setting in settings() {
        let mut encoder = BlockEncoder::new(&budget, setting).unwrap();
        assert_eq!(
            encoder
                .encode(&noise, &mut target[..BLOCK], 0, None)
                .unwrap(),
            None
        );
        assert_eq!(encoder.encode(&[], &mut [], 0, None).unwrap(), None);
        assert_eq!(
            encoder
                .encode(&mixed, &mut target, 0, Some(&cancelled))
                .unwrap_err()
                .kind,
            ErrorKind::Cancelled
        );
        // A basket can shrink overall even if a block grows. Every page
        // block must shrink, so RNTuple stores the whole mixed page raw.
        assert!(
            encoder
                .encode_rntuple(&mixed, &mut target, 0, None)
                .unwrap()
                .is_none()
        );
        assert!(
            encoder
                .encode_parallel(&mixed, &mut other, 0, None, (&budget, parallel), true)
                .unwrap()
                .is_none()
        );
        let n = encoder
            .encode(&mixed, &mut target, 0, None)
            .unwrap()
            .unwrap();
        let m = encoder
            .encode_parallel(&mixed, &mut other, 0, None, (&budget, parallel), false)
            .unwrap();
        assert_eq!(m, Some(n));
        assert_eq!(&target[..n], &other[..n]);
        let mut stored = budget.allocate_buffer(n).unwrap();
        stored.as_mut_slice().copy_from_slice(&target[..n]);
        assert_eq!(
            expand_rntuple(&stored, mixed.len(), &budget, 0, None)
                .err()
                .unwrap()
                .kind,
            ErrorKind::Malformed
        );
        assert_eq!(
            expand(stored, 0, mixed.len(), &budget, 0, None)
                .unwrap()
                .as_slice(),
            mixed
        );
    }
}

#[test]
fn compressible_pages_shrink_at_and_around_64_kib() {
    let budget = MemoryBudget::new(64 * 1024 * 1024).unwrap();
    let parallel = ParallelOptions::new(2, 32 * 1024 * 1024).unwrap();
    let page = 64 * 1024;
    let input: Vec<u8> = (0..3 * page + 1).map(|n| (n % 31) as u8).collect();
    let mut output = vec![0; input.len()];
    let mut other = vec![0; input.len()];
    for setting in settings() {
        let mut encoder = BlockEncoder::new(&budget, setting).unwrap();
        for len in [page - 1, page, page + 1, 2 * page, input.len()] {
            let value = &input[..len];
            let n = encoder
                .encode_rntuple(value, &mut output[..len], 0, None)
                .unwrap()
                .unwrap_or_else(|| panic!("{setting:?} stored {len} compressible bytes raw"));
            let size = encoder
                .encode_parallel(value, &mut other[..len], 0, None, (&budget, parallel), true)
                .unwrap();
            assert_eq!(size, Some(n));
            assert_eq!(output[..n], other[..n]);
            let mut stored = budget.allocate_buffer(n).unwrap();
            stored.as_mut_slice().copy_from_slice(&output[..n]);
            let decoded = expand_rntuple(&stored, len, &budget, 0, None)
                .unwrap()
                .unwrap();
            assert_eq!(decoded.as_slice(), value);
        }
    }
}
