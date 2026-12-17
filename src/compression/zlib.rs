//! One workspace per zlib context, independent of the selected implementation.
use super::Block;
#[cfg(feature = "libdeflate")]
use super::NATIVE_CODEC_TARGET;
use crate::{Error, ErrorKind, MemoryBudget, Reservation};
use miniz_oxide::{deflate::core::CompressorOxide, inflate::stream::InflateState};

#[cfg(feature = "libdeflate")]
mod libdeflate;
#[cfg(test)]
mod tests;

const DECODE_WORKSPACE: usize = 256 * 1024;
const ENCODE_WORKSPACE: usize = 1 << 20;
pub(super) const SUPPORTED: bool = super::CODEC_WORKSPACE_ARCH
    && size_of::<InflateState>() <= DECODE_WORKSPACE
    && size_of::<CompressorOxide>() <= 128 * 1024;

enum DecodeState {
    Miniz(Box<InflateState>),
    #[cfg(feature = "libdeflate")]
    Native(libdeflate::Decoder),
}

pub(super) struct Decoder {
    state: DecodeState,
    _workspace: Reservation,
}

impl Decoder {
    pub(super) fn new(budget: &MemoryBudget, offset: u64) -> Result<Self, Error> {
        let workspace = budget.reserve_at(
            DECODE_WORKSPACE as u64,
            "ROOT zlib decoder workspace",
            offset,
        )?;
        #[cfg(feature = "libdeflate")]
        if NATIVE_CODEC_TARGET {
            return Ok(Self {
                state: DecodeState::Native(libdeflate::Decoder::new(offset)?),
                _workspace: workspace,
            });
        }
        Ok(Self {
            state: DecodeState::Miniz(InflateState::new_boxed(miniz_oxide::DataFormat::Zlib)),
            _workspace: workspace,
        })
    }

    pub(super) fn decode(&mut self, block: Block<'_>, target: &mut [u8]) -> Result<(), Error> {
        let raw = matches!(block.algorithm, super::Algorithm::Deflate);
        let complete = match &mut self.state {
            #[cfg(feature = "libdeflate")]
            DecodeState::Native(decoder) => decoder.decompress_exact(block.body, target, raw),
            DecodeState::Miniz(state) => {
                use miniz_oxide::{DataFormat, MZFlush, MZStatus, inflate::stream::inflate};
                state.reset(if raw {
                    DataFormat::Raw
                } else {
                    DataFormat::Zlib
                });
                let result = inflate(state, block.body, target, MZFlush::Finish);
                result.status == Ok(MZStatus::StreamEnd)
                    && result.bytes_consumed == block.body.len()
                    && result.bytes_written == target.len()
            }
        };
        if !complete {
            return Err(Error::new(
                ErrorKind::Malformed,
                if raw {
                    "incomplete ROOT DEFLATE stream"
                } else {
                    "incomplete ROOT zlib stream or invalid Adler-32"
                },
                block.offset,
                block.body.len() as u64,
            ));
        }
        Ok(())
    }
}

pub(super) enum Encoder {
    Miniz(Box<CompressorOxide>),
    #[cfg(feature = "libdeflate")]
    Native(libdeflate::Encoder),
}

impl Encoder {
    // BlockEncoder keeps the reservation on the caller thread when sending
    // the codec state to a worker.
    pub(super) fn new(budget: &MemoryBudget, level: u8) -> Result<(Self, Reservation), Error> {
        let workspace =
            budget.reserve_at(ENCODE_WORKSPACE as u64, "ROOT zlib encoder workspace", 0)?;
        #[cfg(feature = "libdeflate")]
        // Miniz's fast parser is cheaper on noisy level-one input.
        if level > 1 && NATIVE_CODEC_TARGET {
            return Ok((Self::Native(libdeflate::Encoder::new(level)?), workspace));
        }
        let mut state = Box::<CompressorOxide>::default();
        state.set_format_and_level(miniz_oxide::DataFormat::Zlib, level);
        Ok((Self::Miniz(state), workspace))
    }

    pub(super) fn compress(
        &mut self,
        input: &[u8],
        target: &mut [u8],
        offset: u64,
    ) -> Result<Option<usize>, Error> {
        let state = match self {
            Self::Miniz(state) => state,
            #[cfg(feature = "libdeflate")]
            Self::Native(encoder) => return Ok(encoder.compress(input, target)),
        };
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
}
