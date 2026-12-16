//! A writer owns one admitted encoder. Optional workers own independent copies
//! and borrow only the codec state, never the sequential accounting controller.
mod parallel;

#[cfg(feature = "libdeflate")]
use super::libdeflate;

use super::{HEADER, require_lz4, require_xz, require_zlib, require_zstd};
use crate::{CancellationToken, Error, ErrorKind, MemoryBudget, Reservation, cancellation};

#[cfg(feature = "zlib")]
pub(super) const ZLIB_WORKSPACE: usize = 1 << 20;

/// Compression for ROOT keys, TTree baskets and RNTuple pages.
/// Each compressed setting needs the corresponding Cargo feature.
/// A unit that does not shrink is stored raw.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteCompression {
    /// No compression (the default).
    Raw,
    /// A zlib stream at level 1 through 9. The default build accelerates
    /// levels 2 through 9 with bundled libdeflate on supported native targets.
    Zlib { level: u8 },
    /// Fast LZ4 with a ROOT XXH64 checksum (ROOT setting 401).
    Lz4,
    /// Zstandard at ROOT level 1 through 9.
    Zstd { level: u8 },
    /// XZ/LZMA2 at preset 1 through 9. Enable the `lzma` feature.
    Xz { level: u8 },
}

impl WriteCompression {
    pub(crate) fn settings(self) -> u32 {
        match self {
            Self::Raw => 0,
            Self::Zlib { level } => 100 + u32::from(level),
            Self::Xz { level } => 200 + u32::from(level),
            Self::Lz4 => 401,
            Self::Zstd { level } => 500 + u32::from(level),
        }
    }

    fn validate(self) -> Result<(), Error> {
        match self {
            Self::Raw => Err(Error::codec(
                ErrorKind::InvalidRequest,
                "raw output has no encoder",
            )),
            Self::Zlib { level } | Self::Zstd { level } | Self::Xz { level }
                if !(1..=9).contains(&level) =>
            {
                Err(Error::codec(
                    ErrorKind::InvalidRequest,
                    "invalid ROOT compression level",
                ))
            }
            Self::Zlib { .. } => require_zlib(0),
            Self::Lz4 => require_lz4(0),
            Self::Zstd { .. } => require_zstd(0),
            Self::Xz { .. } => require_xz(0),
        }
    }
}

// Keys and baskets retain their original block boundaries.
const MAX_BLOCK: usize = 64 * 1024;
const BLOCK: usize = MAX_BLOCK - 1;

// Each RNTuple block must shrink on its own. Distribute a page over the
// minimum number of blocks so a short tail cannot force the entire page raw.
fn block_size(bytes: usize, require_shrinking_blocks: bool) -> usize {
    if !require_shrinking_blocks {
        BLOCK
    } else if bytes <= MAX_BLOCK {
        MAX_BLOCK
    } else {
        bytes.div_ceil(bytes.div_ceil(MAX_BLOCK))
    }
}

pub(crate) struct BlockEncoder {
    setting: WriteCompression,
    state: State,
    workspace: Reservation,
}

enum State {
    #[cfg(feature = "libdeflate")]
    NativeZlib(libdeflate::Encoder),
    #[cfg(feature = "zlib")]
    Zlib(Box<miniz_oxide::deflate::core::CompressorOxide>),
    #[cfg(feature = "lz4")]
    Lz4(Box<[u8]>),
    #[cfg(feature = "zstd")]
    Zstd(u8, Box<[u8]>),
    #[cfg(feature = "lzma")]
    Xz(u8, Box<[u8]>),
}

impl BlockEncoder {
    pub(crate) fn new(budget: &MemoryBudget, setting: WriteCompression) -> Result<Self, Error> {
        setting.validate()?;
        let (state, workspace) = State::admit(budget, setting)?;
        Ok(Self {
            setting,
            state,
            workspace,
        })
    }

    pub(crate) fn encode(
        &mut self,
        input: &[u8],
        output: &mut [u8],
        offset: u64,
        token: Option<&CancellationToken>,
    ) -> Result<Option<usize>, Error> {
        self.encode_unit(input, output, offset, token, false)
    }

    pub(crate) fn encode_rntuple(
        &mut self,
        input: &[u8],
        output: &mut [u8],
        offset: u64,
        token: Option<&CancellationToken>,
    ) -> Result<Option<usize>, Error> {
        self.encode_unit(input, output, offset, token, true)
    }

    fn encode_unit(
        &mut self,
        input: &[u8],
        output: &mut [u8],
        offset: u64,
        token: Option<&CancellationToken>,
        require_shrinking_blocks: bool,
    ) -> Result<Option<usize>, Error> {
        let mut used = 0;
        for chunk in input.chunks(block_size(input.len(), require_shrinking_blocks)) {
            cancellation::check(token, "encoding ROOT compression block", offset)?;
            let Some(written) = self.state.encode(chunk, &mut output[used..], offset)? else {
                return Ok(None);
            };
            if require_shrinking_blocks && written >= chunk.len() {
                return Ok(None);
            }
            used += written;
        }
        Ok((used < input.len()).then_some(used))
    }
}

// With every codec disabled this enum is empty and the dispatch arms vanish.
#[cfg_attr(
    not(any(feature = "zlib", feature = "lz4", feature = "zstd", feature = "lzma")),
    allow(unused_variables)
)]
impl State {
    fn admit(
        budget: &MemoryBudget,
        setting: WriteCompression,
    ) -> Result<(Self, Reservation), Error> {
        match setting {
            #[cfg(feature = "zlib")]
            WriteCompression::Zlib { level } => {
                let workspace =
                    budget.reserve_at(ZLIB_WORKSPACE as u64, "ROOT zlib encoder workspace", 0)?;
                #[cfg(feature = "libdeflate")]
                // Miniz's fast parser is cheaper on noisy level-one input.
                if level > 1 && super::NATIVE_CODEC_TARGET {
                    return Ok((
                        Self::NativeZlib(libdeflate::Encoder::new(level)?),
                        workspace,
                    ));
                }
                let mut state = Box::<miniz_oxide::deflate::core::CompressorOxide>::default();
                state.set_format_and_level(miniz_oxide::DataFormat::Zlib, level);
                Ok((Self::Zlib(state), workspace))
            }
            #[cfg(feature = "lz4")]
            WriteCompression::Lz4 => {
                // compress_into requires the worst-case bound even for a short
                // output. Also charge the largest possible 4096-entry hash table.
                let bytes = lz4_flex::block::get_maximum_output_size(MAX_BLOCK);
                let workspace = budget.reserve_at(
                    (bytes + 4096 * 4) as u64,
                    "ROOT LZ4 encoder workspace",
                    0,
                )?;
                Ok((
                    Self::Lz4(crate::resources::zeroed_bytes(bytes, 0)?),
                    workspace,
                ))
            }
            #[cfg(feature = "zstd")]
            WriteCompression::Zstd { level } => {
                // ROOT scales its nine settings to native Zstandard levels.
                let level = 2 * level;
                let bytes = super::zstd::encoder_size(level, MAX_BLOCK)?;
                let workspace =
                    budget.reserve_at(bytes as u64, "ROOT Zstandard encoder workspace", 0)?;
                Ok((
                    Self::Zstd(level, crate::resources::zeroed_bytes(bytes, 0)?),
                    workspace,
                ))
            }
            #[cfg(feature = "lzma")]
            WriteCompression::Xz { level } => {
                let bytes = super::xz::encoder_size(level, MAX_BLOCK)?;
                let workspace = budget.reserve_at(bytes as u64, "ROOT XZ encoder workspace", 0)?;
                Ok((
                    Self::Xz(level, crate::resources::zeroed_bytes(bytes, 0)?),
                    workspace,
                ))
            }
            _ => unreachable!("only validated compression settings have an encoder"),
        }
    }

    fn encode(
        &mut self,
        input: &[u8],
        output: &mut [u8],
        offset: u64,
    ) -> Result<Option<usize>, Error> {
        let Some((header, target)) = output.split_at_mut_checked(HEADER) else {
            return Ok(None);
        };
        let (magic, size) = self.body(input, target, offset)?;
        let Some(stored) = size else { return Ok(None) };
        debug_assert!(stored <= 0x00ff_ffff);
        header[..3].copy_from_slice(magic);
        header[3..6].copy_from_slice(&stored.to_le_bytes()[..3]);
        header[6..9].copy_from_slice(&input.len().to_le_bytes()[..3]);
        Ok(Some(HEADER + stored))
    }

    fn body(
        &mut self,
        input: &[u8],
        output: &mut [u8],
        offset: u64,
    ) -> Result<(&'static [u8; 3], Option<usize>), Error> {
        match *self {
            #[cfg(feature = "libdeflate")]
            Self::NativeZlib(ref mut encoder) => Ok((super::ZLIB, encoder.compress(input, output))),
            #[cfg(feature = "zlib")]
            Self::Zlib(ref mut state) => Ok((super::ZLIB, zlib(state, input, output, offset)?)),
            #[cfg(feature = "lz4")]
            Self::Lz4(ref mut scratch) => Ok((super::LZ4, lz4(scratch, input, output, offset)?)),
            #[cfg(feature = "zstd")]
            Self::Zstd(level, ref mut scratch) => Ok((
                super::ZSTD,
                super::zstd::encode(level, scratch, input, output, offset)?,
            )),
            #[cfg(feature = "lzma")]
            Self::Xz(level, ref mut scratch) => Ok((
                super::XZ,
                super::xz::encode(level, scratch, input, output, offset)?,
            )),
        }
    }
}

#[cfg(feature = "zlib")]
fn zlib(
    state: &mut miniz_oxide::deflate::core::CompressorOxide,
    input: &[u8],
    target: &mut [u8],
    offset: u64,
) -> Result<Option<usize>, Error> {
    use miniz_oxide::{MZError, MZFlush, MZStatus, deflate::stream::deflate};
    state.reset();
    let result = deflate(state, input, target, MZFlush::Finish);
    match result.status {
        Ok(MZStatus::StreamEnd) if result.bytes_consumed == input.len() => {
            Ok(Some(result.bytes_written))
        }
        Ok(MZStatus::Ok) if result.bytes_written == target.len() => Ok(None),
        Err(MZError::Buf) => Ok(None),
        _ => Err(Error::new(
            ErrorKind::Configuration,
            "ROOT zlib encoder did not complete a block",
            offset,
            input.len() as u64,
        )),
    }
}

#[cfg(feature = "lz4")]
fn lz4(
    scratch: &mut [u8],
    input: &[u8],
    output: &mut [u8],
    offset: u64,
) -> Result<Option<usize>, Error> {
    let written = lz4_flex::block::compress_into(input, scratch).map_err(|_| {
        Error::new(
            ErrorKind::Configuration,
            "ROOT LZ4 encoder exceeded its bound",
            offset,
            input.len() as u64,
        )
    })?;
    let stored = super::LZ4_CHECKSUM_BYTES + written;
    let Some(target) = output.get_mut(..stored) else {
        return Ok(None);
    };
    let (checksum, compressed) = target.split_at_mut(super::LZ4_CHECKSUM_BYTES);
    compressed.copy_from_slice(&scratch[..written]);
    checksum.copy_from_slice(&xxhash_rust::xxh64::xxh64(compressed, 0).to_be_bytes());
    Ok(Some(stored))
}

#[cfg(all(
    test,
    any(feature = "zlib", feature = "lz4", feature = "zstd", feature = "lzma")
))]
mod tests;
