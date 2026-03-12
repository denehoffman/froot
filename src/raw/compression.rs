#[cfg(feature = "lz4")]
use lz4_flex::block::decompress_into;
use miniz_oxide::inflate::decompress_to_vec_zlib;
#[cfg(feature = "lz4")]
use xxhash_rust::xxh64::xxh64;

use crate::{Error, ErrorContext, FormatErrorKind, Result, UnsupportedKind};

const ROOT_COMPRESSION_HEADER_LEN: usize = 9;
#[cfg(feature = "lz4")]
const ROOT_LZ4_CHECKSUM_LEN: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CompressionCodec {
    Zlib,
    Old,
    Lzma,
    Lz4,
    Zstd,
}

impl CompressionCodec {
    fn name(self) -> &'static str {
        match self {
            Self::Zlib => "zlib",
            Self::Old => "old",
            Self::Lzma => "lzma",
            Self::Lz4 => "lz4",
            Self::Zstd => "zstd",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CompressionBlockHeader {
    codec: CompressionCodec,
    compressed_len: usize,
    uncompressed_len: usize,
}

impl CompressionBlockHeader {
    fn read(bytes: &[u8], offset: u64) -> Result<Self> {
        if bytes.len() < ROOT_COMPRESSION_HEADER_LEN {
            return Err(Error::format(
                FormatErrorKind::Truncated {
                    section: "compressed block header",
                },
                ErrorContext::default().with_offset(offset),
            ));
        }

        let codec = match &bytes[..3] {
            b"ZL\x08" => CompressionCodec::Zlib,
            b"CS\x08" => CompressionCodec::Old,
            b"XZ\0" => CompressionCodec::Lzma,
            [b'L', b'4', _] => CompressionCodec::Lz4,
            b"ZS\x01" => CompressionCodec::Zstd,
            _ => {
                return Err(Error::format(
                    FormatErrorKind::InvalidCompression,
                    ErrorContext::default().with_offset(offset),
                ));
            }
        };

        let compressed_len = read_u24(&bytes[3..6]);
        let uncompressed_len = read_u24(&bytes[6..9]);
        if compressed_len == 0 || uncompressed_len == 0 {
            return Err(Error::format(
                FormatErrorKind::InvalidCompression,
                ErrorContext::default().with_offset(offset),
            ));
        }

        Ok(Self {
            codec,
            compressed_len,
            uncompressed_len,
        })
    }

    fn total_len(self) -> usize {
        ROOT_COMPRESSION_HEADER_LEN + self.compressed_len
    }
}

pub(crate) fn decompress_root_payload(
    bytes: &[u8],
    expected_len: usize,
    offset: u64,
) -> Result<Vec<u8>> {
    let mut position = 0usize;
    let mut payload = Vec::with_capacity(expected_len);

    while payload.len() < expected_len {
        let header_offset = offset + u64::try_from(position).unwrap_or(u64::MAX);
        let header = CompressionBlockHeader::read(&bytes[position..], header_offset)?;
        let next = position.checked_add(header.total_len()).ok_or_else(|| {
            Error::format(
                FormatErrorKind::ImpossibleRange {
                    what: "compressed block range",
                },
                ErrorContext::default().with_offset(header_offset),
            )
        })?;
        if next > bytes.len() {
            return Err(Error::format(
                FormatErrorKind::Truncated {
                    section: "compressed block payload",
                },
                ErrorContext::default().with_offset(header_offset),
            ));
        }

        let block = &bytes[position + ROOT_COMPRESSION_HEADER_LEN..next];
        let decompressed = decompress_block(header, block, header_offset)?;
        if decompressed.len() != header.uncompressed_len {
            return Err(Error::format(
                FormatErrorKind::InvalidCompression,
                ErrorContext::default().with_offset(header_offset),
            ));
        }

        payload.extend_from_slice(&decompressed);
        if payload.len() > expected_len {
            return Err(Error::format(
                FormatErrorKind::ImpossibleRange {
                    what: "compressed payload output",
                },
                ErrorContext::default().with_offset(header_offset),
            ));
        }

        position = next;
    }

    if payload.len() != expected_len || position != bytes.len() {
        return Err(Error::format(
            FormatErrorKind::InvalidCompression,
            ErrorContext::default().with_offset(offset),
        ));
    }

    Ok(payload)
}

fn decompress_block(header: CompressionBlockHeader, block: &[u8], offset: u64) -> Result<Vec<u8>> {
    match header.codec {
        CompressionCodec::Zlib => decompress_to_vec_zlib(block).map_err(|_| {
            Error::format(
                FormatErrorKind::InvalidCompression,
                ErrorContext::default().with_offset(offset),
            )
        }),
        CompressionCodec::Lz4 => decompress_lz4_block(block, header.uncompressed_len, offset),
        _ => Err(Error::Unsupported {
            kind: UnsupportedKind::CompressionCodec {
                codec: header.codec.name().to_owned(),
            },
            context: Box::new(ErrorContext::default().with_offset(offset)),
        }),
    }
}

#[cfg(feature = "lz4")]
fn decompress_lz4_block(block: &[u8], uncompressed_len: usize, offset: u64) -> Result<Vec<u8>> {
    let Some((checksum_bytes, payload)) = block.split_first_chunk::<ROOT_LZ4_CHECKSUM_LEN>() else {
        return Err(Error::format(
            FormatErrorKind::InvalidCompression,
            ErrorContext::default().with_offset(offset),
        ));
    };

    let expected_checksum = u64::from_be_bytes(*checksum_bytes);
    let actual_checksum = xxh64(payload, 0);
    if actual_checksum != expected_checksum {
        return Err(Error::format(
            FormatErrorKind::InvalidCompression,
            ErrorContext::default().with_offset(offset),
        ));
    }

    let mut output = vec![0_u8; uncompressed_len];
    let written = decompress_into(payload, &mut output).map_err(|_| {
        Error::format(
            FormatErrorKind::InvalidCompression,
            ErrorContext::default().with_offset(offset),
        )
    })?;
    if written != uncompressed_len {
        return Err(Error::format(
            FormatErrorKind::InvalidCompression,
            ErrorContext::default().with_offset(offset),
        ));
    }

    Ok(output)
}

#[cfg(not(feature = "lz4"))]
fn decompress_lz4_block(block: &[u8], uncompressed_len: usize, offset: u64) -> Result<Vec<u8>> {
    let _ = (block, uncompressed_len);
    Err(Error::Unsupported {
        kind: UnsupportedKind::CompressionCodec {
            codec: CompressionCodec::Lz4.name().to_owned(),
        },
        context: Box::new(ErrorContext::default().with_offset(offset)),
    })
}

fn read_u24(bytes: &[u8]) -> usize {
    usize::from(bytes[0]) | (usize::from(bytes[1]) << 8) | (usize::from(bytes[2]) << 16)
}
