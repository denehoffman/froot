use super::*;
use crate::compression::{Algorithm, BlockEncoder, HEADER, WriteCompression, ZLIB, expand};
use flate2::{Compress, Compression, Decompress, FlushCompress, FlushDecompress, Status};

#[cfg(feature = "libdeflate")]
#[test]
fn native_zlib_decoder_uses_the_same_workspace_limit() {
    let owner = MemoryBudget::new(1 << 20).unwrap();
    let baseline = owner.snapshot().retained_bytes;
    let one = baseline + DECODE_WORKSPACE as u64;
    owner.set_limit(one).unwrap();
    let decoder = Decoder::new(&owner, 31).unwrap();
    assert_eq!(
        matches!(decoder.state, DecodeState::Native(_)),
        NATIVE_CODEC_TARGET
    );
    assert_eq!(owner.snapshot().retained_bytes, one);
    let refused = Decoder::new(&owner, 32).err().unwrap();
    assert_eq!(refused.kind, ErrorKind::ResourceLimit);
    assert_eq!(refused.offset, 32);
    drop(decoder);
    assert_eq!(owner.snapshot().retained_bytes, baseline);
}

#[test]
fn one_decoder_switches_between_cs_and_zl_with_exact_consumption() {
    let owner = MemoryBudget::new(1 << 20).unwrap();
    let mut decoder = Decoder::new(&owner, 0).unwrap();
    let expected = [0xa9; 137];
    let raw = miniz_oxide::deflate::compress_to_vec(&expected, 4);
    let wrapped = miniz_oxide::deflate::compress_to_vec_zlib(&expected, 4);
    let extra = [raw.as_slice(), &[0]].concat();
    for (algorithm, body, valid) in [
        (Algorithm::Zlib, wrapped.as_slice(), true),
        (Algorithm::Deflate, raw.as_slice(), true),
        (Algorithm::Deflate, &raw[..raw.len() - 1], false),
        (Algorithm::Deflate, extra.as_slice(), false),
        (Algorithm::Zlib, wrapped.as_slice(), true),
        (Algorithm::Deflate, wrapped.as_slice(), false),
        (Algorithm::Deflate, raw.as_slice(), true),
    ] {
        let block = Block {
            algorithm,
            body,
            offset: 31,
            output: expected.len(),
        };
        let mut output = [0; 137];
        let result = decoder.decode(block, &mut output);
        if valid {
            result.unwrap();
            assert_eq!(output, expected);
        } else {
            let error = result.unwrap_err();
            assert_eq!(error.kind, ErrorKind::Malformed);
            assert_eq!(error.offset, 31);
        }
    }
}

#[test]
fn zlib_rejects_incomplete_streams_and_incorrect_output_lengths() {
    let owner = MemoryBudget::new(1 << 20).unwrap();
    let mut decoder = Decoder::new(&owner, 0).unwrap();
    let input = [b'x'; 128];
    let mut compressed = miniz_oxide::deflate::compress_to_vec_zlib(&input, 4);
    let mut reject = |body: &[u8], size| {
        let block = Block {
            algorithm: Algorithm::Zlib,
            body,
            offset: 89,
            output: size,
        };
        let error = decoder.decode(block, &mut vec![0; size]).unwrap_err();
        assert_eq!(error.kind, ErrorKind::Malformed);
        assert_eq!(error.offset, 89);
        assert_eq!(error.requested_bytes, body.len() as u64);
    };
    reject(&compressed, input.len() - 1);
    reject(&compressed, input.len() + 1);
    reject(&compressed[..compressed.len() - 1], input.len());
    reject(&[compressed.as_slice(), &compressed].concat(), input.len());
    *compressed.last_mut().unwrap() ^= 1;
    reject(&compressed, input.len());
}

#[test]
fn qualified_flate2_streams_require_exact_zlib_consumption() {
    let owner = MemoryBudget::new(2_000_000).unwrap();
    let expected = [b'x'; 128];
    let mut compressor = Compress::new(Compression::fast(), true);
    let mut compressed = [0; 128];
    assert_eq!(
        compressor
            .compress(&expected, &mut compressed, FlushCompress::Finish)
            .unwrap(),
        Status::StreamEnd
    );
    let size = compressor.total_out() as usize;
    for suffix in [&[][..], &[0x05, 0x55][..]] {
        let mut bytes = owner.allocate_buffer(HEADER + size + suffix.len()).unwrap();
        let data = bytes.as_mut_slice();
        data[..3].copy_from_slice(ZLIB);
        data[3..6].copy_from_slice(&(size + suffix.len()).to_le_bytes()[..3]);
        data[6..9].copy_from_slice(&expected.len().to_le_bytes()[..3]);
        data[9..9 + size].copy_from_slice(&compressed[..size]);
        data[9 + size..].copy_from_slice(suffix);
        let decoded = expand(bytes, 0, expected.len(), &owner, 0, None);
        if suffix.is_empty() {
            assert_eq!(decoded.unwrap().as_slice(), expected);
        } else {
            assert_eq!(decoded.err().unwrap().kind, ErrorKind::Malformed);
        }
    }

    for level in 1..=9 {
        let mut encoder = BlockEncoder::new(&owner, WriteCompression::Zlib { level }).unwrap();
        let length = encoder
            .encode(&expected, &mut compressed, 0, None)
            .unwrap()
            .unwrap();
        let mut decoded = [0; 128];
        let mut inflater = Decompress::new(true);
        assert_eq!(
            inflater
                .decompress(
                    &compressed[HEADER..length],
                    &mut decoded,
                    FlushDecompress::Finish
                )
                .unwrap(),
            Status::StreamEnd
        );
        assert_eq!(inflater.total_in() as usize, length - HEADER);
        assert_eq!(decoded, expected);
    }
}

#[cfg(feature = "libdeflate")]
#[test]
fn zlib_selects_the_encoder_after_workspace_admission() {
    let budget = MemoryBudget::new(2 * ENCODE_WORKSPACE as u64).unwrap();
    let baseline = budget.snapshot().retained_bytes;
    let one_encoder = baseline + ENCODE_WORKSPACE as u64;
    budget.set_limit(one_encoder).unwrap();
    for level in 1..=9 {
        let encoder = Encoder::new(&budget, level).unwrap();
        assert_eq!(
            matches!(encoder.0, Encoder::Native(_)),
            level > 1 && crate::compression::NATIVE_CODEC_TARGET
        );
        assert_eq!(budget.snapshot().retained_bytes, one_encoder);
        let refused = Encoder::new(&budget, level).err().unwrap();
        assert_eq!(refused.kind, ErrorKind::ResourceLimit);
        drop(encoder);
        assert_eq!(budget.snapshot().retained_bytes, baseline);
    }
}
