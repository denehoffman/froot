//! ROOT's compressed key units and their block codecs.
#[cfg(not(feature = "zlib"))]
use crate::ParallelOptions;
use crate::{BudgetBuffer, CancellationToken, Error, ErrorKind, MemoryBudget, cancellation};

#[cfg(any(feature = "zstd", feature = "lzma"))]
mod native;
#[cfg(feature = "lzma")]
mod xz;
#[cfg(feature = "zlib")]
mod zlib_parallel;
#[cfg(feature = "zstd")]
mod zstd;

const HEADER: usize = 9;
const ZLIB: &[u8; 3] = b"ZL\x08";
const LZ4: &[u8; 3] = b"L4\x01";
const LZ4_CHECKSUM_BYTES: usize = 8;
const ZSTD: &[u8; 3] = b"ZS\x01";
const XZ: &[u8; 3] = b"XZ\x00";

const CODEC_WORKSPACE_ARCH: bool = cfg!(all(
    target_pointer_width = "64",
    target_endian = "little",
    any(target_arch = "x86_64", target_arch = "aarch64")
));
const NATIVE_CODEC_TARGET: bool = CODEC_WORKSPACE_ARCH
    && cfg!(any(
        target_os = "linux",
        target_os = "macos",
        target_os = "windows"
    ));

/// Decompressed fields have no exact on-disk position within this unit.
#[derive(Clone, Copy)]
pub(crate) struct StoredExtent {
    pub offset: u64,
    pub bytes: u64,
}
impl StoredExtent {
    pub(crate) fn attribute(self, mut error: Error) -> Error {
        if matches!(error.kind, ErrorKind::Malformed | ErrorKind::Unsupported) {
            error.offset = self.offset;
            error.requested_bytes = self.bytes;
        }
        error
    }
}

pub(crate) fn require_zlib(offset: u64) -> Result<(), Error> {
    #[cfg(not(feature = "zlib"))]
    return Err(Error::new(
        ErrorKind::Unsupported,
        "ROOT zlib feature is disabled",
        offset,
        0,
    ));

    #[cfg(feature = "zlib")]
    if CODEC_WORKSPACE_ARCH
        && std::mem::size_of::<miniz_oxide::inflate::stream::InflateState>() <= 256 * 1024
        && std::mem::size_of::<miniz_oxide::deflate::core::CompressorOxide>() <= 128 * 1024
    {
        Ok(())
    } else {
        Err(Error::new(
            ErrorKind::Unsupported,
            "ROOT zlib workspace profile is unqualified on this target",
            offset,
            0,
        ))
    }
}

#[derive(Clone)]
struct Blocks<'a> {
    remaining: &'a [u8],
    offset: u64,
}
#[derive(Clone, Copy)]
enum Algorithm {
    Zlib,
    Lz4,
    Zstd,
    Xz,
}
struct Block<'a> {
    algorithm: Algorithm,
    body: &'a [u8],
    offset: u64,
    output: usize,
}
impl<'a> Blocks<'a> {
    fn next(&mut self) -> Result<Option<Block<'a>>, Error> {
        if self.remaining.is_empty() {
            return Ok(None);
        }
        let bad = |reason| {
            Error::new(
                ErrorKind::Malformed,
                reason,
                self.offset,
                self.remaining.len() as u64,
            )
        };
        let header = self
            .remaining
            .get(..HEADER)
            .ok_or_else(|| bad("truncated ROOT compression header"))?;
        let (algorithm, minimum, invalid_lengths, outside_extent) = match &header[..2] {
            b"ZL" => {
                if header[2] != ZLIB[2] {
                    return Err(bad("invalid ROOT zlib compression method"));
                }
                require_zlib(self.offset)?;
                (
                    Algorithm::Zlib,
                    8,
                    "invalid ROOT zlib block lengths",
                    "ROOT zlib block exceeds stored extent",
                )
            }
            b"L4" => {
                if header[2] != LZ4[2] {
                    return Err(bad("invalid ROOT LZ4 compression method"));
                }
                require_lz4(self.offset)?;
                (
                    Algorithm::Lz4,
                    LZ4_CHECKSUM_BYTES + 1,
                    "invalid ROOT LZ4 block lengths",
                    "ROOT LZ4 block exceeds stored extent",
                )
            }
            b"ZS" => {
                if header[2] != ZSTD[2] {
                    return Err(bad("invalid ROOT Zstandard compression method"));
                }
                require_zstd(self.offset)?;
                (
                    Algorithm::Zstd,
                    9,
                    "invalid ROOT Zstandard block lengths",
                    "ROOT Zstandard block exceeds stored extent",
                )
            }
            b"XZ" => {
                if header[2] != XZ[2] {
                    return Err(bad("invalid ROOT XZ compression method"));
                }
                require_xz(self.offset)?;
                (
                    Algorithm::Xz,
                    32,
                    "invalid ROOT XZ block lengths",
                    "ROOT XZ block exceeds stored extent",
                )
            }
            _ => {
                return Err(Error::new(
                    ErrorKind::Unsupported,
                    "ROOT compression algorithm",
                    self.offset,
                    HEADER as u64,
                ));
            }
        };
        let length = |index| {
            u32::from_le_bytes([header[index], header[index + 1], header[index + 2], 0]) as usize
        };
        let stored = length(3);
        let output = length(6);
        if stored < minimum || output == 0 {
            return Err(bad(invalid_lengths));
        }
        let extent = HEADER + stored;
        let (block, rest) = self
            .remaining
            .split_at_checked(extent)
            .ok_or_else(|| bad(outside_extent))?;
        let offset = self.offset + HEADER as u64;
        self.remaining = rest;
        self.offset += extent as u64;
        Ok(Some(Block {
            algorithm,
            body: &block[HEADER..],
            offset,
            output,
        }))
    }
}

fn require_lz4(offset: u64) -> Result<(), Error> {
    if cfg!(feature = "lz4") {
        Ok(())
    } else {
        Err(Error::new(
            ErrorKind::Unsupported,
            "ROOT LZ4 feature is disabled",
            offset,
            0,
        ))
    }
}

fn require_zstd(offset: u64) -> Result<(), Error> {
    let reason = if !cfg!(feature = "zstd") {
        "ROOT Zstandard feature is disabled"
    } else if !NATIVE_CODEC_TARGET {
        "ROOT Zstandard workspace profile is unqualified on this target"
    } else {
        return Ok(());
    };
    Err(Error::new(ErrorKind::Unsupported, reason, offset, 0))
}

fn require_xz(offset: u64) -> Result<(), Error> {
    let reason = if !cfg!(feature = "lzma") {
        "ROOT XZ feature is disabled"
    } else if !NATIVE_CODEC_TARGET {
        "ROOT XZ workspace profile is unqualified on this target"
    } else {
        return Ok(());
    };
    Err(Error::new(ErrorKind::Unsupported, reason, offset, 0))
}

/// Keep the physical header and replace one complete compressed body with fully
/// checked logical bytes. An equal physical/logical extent is the raw layout.
pub(crate) fn expand(
    stored: BudgetBuffer,
    prefix: usize,
    logical_body: usize,
    budget: &MemoryBudget,
    origin: u64,
    token: Option<&CancellationToken>,
) -> Result<BudgetBuffer, Error> {
    let expanded = expand_unit(&stored, prefix, logical_body, budget, origin, token, false)?;
    Ok(expanded.unwrap_or(stored))
}

pub(crate) fn expand_rntuple(
    stored: &BudgetBuffer,
    logical_body: usize,
    budget: &MemoryBudget,
    origin: u64,
    token: Option<&CancellationToken>,
) -> Result<Option<BudgetBuffer>, Error> {
    expand_unit(stored, 0, logical_body, budget, origin, token, true)
}

fn expand_unit(
    stored: &BudgetBuffer,
    prefix: usize,
    logical_body: usize,
    budget: &MemoryBudget,
    origin: u64,
    token: Option<&CancellationToken>,
    require_shrinking_blocks: bool,
) -> Result<Option<BudgetBuffer>, Error> {
    cancellation::check(token, "opening ROOT record", origin)?;
    let bad = |reason| Error::new(ErrorKind::Malformed, reason, origin, stored.len() as u64);
    let input = stored
        .as_slice()
        .get(prefix..)
        .ok_or_else(|| bad("ROOT record prefix exceeds extent"))?;
    if input.len() == logical_body {
        return Ok(None);
    }
    if input.is_empty() || input.len() > logical_body {
        return Err(bad("inconsistent ROOT record stored and logical extents"));
    }
    let blocks = Blocks {
        remaining: input,
        offset: origin + prefix as u64,
    };
    // Admit only contiguous, exactly bounded block sequences. These checks
    // also reject a disabled codec before charging decoded payload/workspace.
    let mut scan = blocks.clone();
    let mut total = 0;
    while let Some(block) = scan.next()? {
        cancellation::check(token, "checking ROOT compression blocks", block.offset)?;
        // ROOT's RNTuple decoder requires each complete frame to shrink.
        let framed = HEADER + block.body.len();
        if require_shrinking_blocks && framed >= block.output {
            return Err(Error::new(
                ErrorKind::Malformed,
                "RNTuple compression block does not reduce size",
                block.offset - HEADER as u64,
                framed as u64,
            ));
        }
        total = usize::checked_add(total, block.output)
            .filter(|total| *total <= logical_body)
            .ok_or_else(|| {
                Error::new(
                    ErrorKind::Malformed,
                    "ROOT compression block exceeds declared output extent",
                    block.offset,
                    block.body.len() as u64,
                )
            })?;
    }
    if total != logical_body {
        return Err(bad(
            "ROOT compression blocks do not cover the declared output extent",
        ));
    }
    let logical_len = prefix
        .checked_add(logical_body)
        .ok_or_else(|| bad("ROOT record size overflow"))?;
    let mut decoded = budget.allocate_at(logical_len, "decompressed ROOT record", origin)?;
    decoded.as_mut_slice()[..prefix].copy_from_slice(&stored.as_slice()[..prefix]);
    decode(blocks, &mut decoded.as_mut_slice()[prefix..], budget, token)?;
    cancellation::check(token, "completing ROOT decompression", origin)?;
    Ok(Some(decoded))
}

fn decode(
    mut blocks: Blocks<'_>,
    mut output: &mut [u8],
    _budget: &MemoryBudget,
    token: Option<&CancellationToken>,
) -> Result<(), Error> {
    #[cfg(feature = "zlib")]
    let mut zlib: Option<ZlibDecoder> = None;
    #[cfg(feature = "zstd")]
    let mut zstd: Option<zstd::Decoder> = None;
    while let Some(block) = blocks.next()? {
        cancellation::check(token, "decoding ROOT compression block", block.offset)?;
        let (target, rest) = output.split_at_mut(block.output);
        match block.algorithm {
            Algorithm::Zlib => {
                #[cfg(feature = "zlib")]
                {
                    let decoder = match &mut zlib {
                        Some(decoder) => decoder,
                        None => {
                            zlib.insert(ZlibDecoder::new(_budget, block.offset - HEADER as u64)?)
                        }
                    };
                    decoder.decode(block, target)?;
                }
                #[cfg(not(feature = "zlib"))]
                return require_zlib(block.offset);
            }
            Algorithm::Lz4 => decode_lz4(block, target, token)?,
            Algorithm::Zstd => {
                #[cfg(feature = "zstd")]
                {
                    let decoder = match &mut zstd {
                        Some(decoder) => decoder,
                        None => zstd.insert(zstd::Decoder::new(_budget, block.offset)?),
                    };
                    decoder.decode(block, target, token)?;
                }
                #[cfg(not(feature = "zstd"))]
                return require_zstd(block.offset);
            }
            Algorithm::Xz => {
                #[cfg(feature = "lzma")]
                xz::decode(block, target, _budget, token)?;
                #[cfg(not(feature = "lzma"))]
                return require_xz(block.offset);
            }
        }
        output = rest;
    }
    Ok(())
}

#[cfg(feature = "zlib")]
struct ZlibDecoder {
    state: Box<miniz_oxide::inflate::stream::InflateState>,
    _workspace: crate::Reservation,
}

#[cfg(feature = "zlib")]
impl ZlibDecoder {
    fn new(budget: &MemoryBudget, offset: u64) -> Result<Self, Error> {
        let workspace = budget.reserve_at(256 * 1024, "ROOT zlib decoder workspace", offset)?;
        Ok(Self {
            state: miniz_oxide::inflate::stream::InflateState::new_boxed(
                miniz_oxide::DataFormat::Zlib,
            ),
            _workspace: workspace,
        })
    }

    fn decode(&mut self, block: Block<'_>, target: &mut [u8]) -> Result<(), Error> {
        use miniz_oxide::{DataFormat, MZFlush, MZStatus, inflate::stream::inflate};
        let result = inflate(&mut self.state, block.body, target, MZFlush::Finish);
        if result.status != Ok(MZStatus::StreamEnd)
            || result.bytes_consumed != block.body.len()
            || result.bytes_written != target.len()
        {
            return Err(Error::new(
                ErrorKind::Malformed,
                "incomplete ROOT zlib stream or invalid Adler-32",
                block.offset,
                block.body.len() as u64,
            ));
        }
        self.state.reset(DataFormat::Zlib);
        Ok(())
    }
}

#[cfg(feature = "lz4")]
fn decode_lz4(
    block: Block<'_>,
    target: &mut [u8],
    token: Option<&CancellationToken>,
) -> Result<(), Error> {
    let (checksum, compressed) = block.body.split_at(LZ4_CHECKSUM_BYTES);
    if checksum != xxhash_rust::xxh64::xxh64(compressed, 0).to_be_bytes() {
        return Err(Error::new(
            ErrorKind::Malformed,
            "ROOT LZ4 XXH64 checksum mismatch",
            block.offset,
            block.body.len() as u64,
        ));
    }
    // The pinned safe/checked API exhausts the supplied raw block on success.
    // Both input and output already belong to the file owner.
    cancellation::check(token, "decoding ROOT LZ4 block", block.offset)?;
    if !matches!(lz4_flex::block::decompress_into(compressed, target), Ok(bytes) if bytes == target.len())
    {
        return Err(Error::new(
            ErrorKind::Malformed,
            "incomplete or invalid ROOT LZ4 block",
            block.offset + LZ4_CHECKSUM_BYTES as u64,
            compressed.len() as u64,
        ));
    }
    Ok(())
}

#[cfg(not(feature = "lz4"))]
fn decode_lz4(
    block: Block<'_>,
    _target: &mut [u8],
    _token: Option<&CancellationToken>,
) -> Result<(), Error> {
    require_lz4(block.offset)
}

pub(crate) struct ZlibEncoder {
    #[cfg(feature = "zlib")]
    state: Box<miniz_oxide::deflate::core::CompressorOxide>,
    #[cfg(feature = "zlib")]
    level: u8,
    #[cfg(feature = "zlib")]
    _workspace: crate::Reservation,
}

#[cfg(feature = "zlib")]
const ZLIB_WORKSPACE: usize = 1024 * 1024;
// Keep one encoded block well within ROOT's 24-bit extent fields.
#[cfg(feature = "zlib")]
const ZLIB_BLOCK: usize = 64 * 1024 - 1;

impl ZlibEncoder {
    pub(crate) fn new(budget: &MemoryBudget, level: u8) -> Result<Self, Error> {
        require_zlib(0)?;
        #[cfg(feature = "zlib")]
        {
            use miniz_oxide::DataFormat;
            let workspace =
                budget.reserve_at(ZLIB_WORKSPACE as u64, "ROOT zlib encoder workspace", 0)?;
            let mut state = Box::<miniz_oxide::deflate::core::CompressorOxide>::default();
            state.set_format_and_level(DataFormat::Zlib, level);
            Ok(Self {
                state,
                level,
                _workspace: workspace,
            })
        }
        #[cfg(not(feature = "zlib"))]
        {
            let _ = (budget, level);
            unreachable!("zlib feature check")
        }
    }

    /// Try one ROOT unit in a caller-supplied output span. The caller uses the
    /// raw unit if the framed compressed representation would be larger.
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
        #[cfg(feature = "zlib")]
        {
            let mut used = 0;
            for chunk in input.chunks(ZLIB_BLOCK) {
                cancellation::check(token, "encoding ROOT zlib block", offset)?;
                let Some(written) =
                    encode_zlib_block(&mut self.state, chunk, &mut output[used..], offset)?
                else {
                    return Ok(None);
                };
                if require_shrinking_blocks && written >= chunk.len() {
                    return Ok(None);
                }
                used += written;
            }
            Ok((used < input.len()).then_some(used))
        }
        #[cfg(not(feature = "zlib"))]
        {
            let _ = (input, output, token, require_shrinking_blocks);
            require_zlib(offset)?;
            unreachable!("zlib feature check")
        }
    }

    #[cfg(not(feature = "zlib"))]
    pub(crate) fn encode_parallel(
        &mut self,
        input: &[u8],
        output: &mut [u8],
        offset: u64,
        token: Option<&CancellationToken>,
        _limits: (&MemoryBudget, ParallelOptions),
        require_shrinking_blocks: bool,
    ) -> Result<Option<usize>, Error> {
        self.encode_unit(input, output, offset, token, require_shrinking_blocks)
    }
}

#[cfg(feature = "zlib")]
fn encode_zlib_block(
    state: &mut miniz_oxide::deflate::core::CompressorOxide,
    input: &[u8],
    output: &mut [u8],
    offset: u64,
) -> Result<Option<usize>, Error> {
    use miniz_oxide::{MZError, MZFlush, MZStatus, deflate::stream::deflate};
    let Some((header, target)) = output.split_at_mut_checked(HEADER) else {
        return Ok(None);
    };
    state.reset();
    let result = deflate(state, input, target, MZFlush::Finish);
    match result.status {
        Ok(MZStatus::StreamEnd) if result.bytes_consumed == input.len() => {}
        Ok(MZStatus::Ok) if result.bytes_written == target.len() => return Ok(None),
        Err(MZError::Buf) => return Ok(None),
        _ => {
            return Err(Error::new(
                ErrorKind::Configuration,
                "ROOT zlib encoder did not complete a block",
                offset,
                input.len() as u64,
            ));
        }
    }
    let stored = result.bytes_written;
    debug_assert!(stored <= 0x00ff_ffff);
    header[..3].copy_from_slice(ZLIB);
    header[3..6].copy_from_slice(&stored.to_le_bytes()[..3]);
    header[6..9].copy_from_slice(&input.len().to_le_bytes()[..3]);
    Ok(Some(HEADER + stored))
}

#[cfg(all(test, feature = "zlib"))]
mod tests {
    use super::*;
    use flate2::{Compress, Compression, Decompress, FlushCompress, FlushDecompress, Status};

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

        let mut encoder = ZlibEncoder::new(&owner, 1).unwrap();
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
