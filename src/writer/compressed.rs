use super::{
    encode::{self, BasketIndex, Encoder, Names, PayloadSize},
    metadata,
};
use crate::{BudgetBuffer, Error, ErrorKind, MemoryBudget, compression::ZlibEncoder};
use std::io::{self, Cursor, Seek, Write};

pub(super) struct ZlibOutput {
    codec: ZlibEncoder,
    buffer: BudgetBuffer,
    metadata: BudgetBuffer,
}
impl ZlibOutput {
    pub(super) fn new(budget: &MemoryBudget, level: u8) -> Result<Self, Error> {
        Ok(Self {
            codec: ZlibEncoder::new(budget, level)?,
            buffer: budget.allocate_buffer(0)?,
            metadata: budget.allocate_buffer(0)?,
        })
    }

    pub(super) fn reserve(
        &self,
        budget: &MemoryBudget,
        output: usize,
        metadata: usize,
        offset: u64,
    ) -> Result<BufferGrowth, Error> {
        let buffer = (output > self.buffer.len())
            .then(|| budget.allocate_at(output, "zlib output staging", offset))
            .transpose()?;
        let metadata = (metadata > self.metadata.len())
            .then(|| budget.allocate_at(metadata, "zlib metadata staging", offset))
            .transpose()?;
        Ok(BufferGrowth { buffer, metadata })
    }

    pub(super) fn apply(&mut self, growth: BufferGrowth) {
        if let Some(buffer) = growth.buffer {
            self.buffer = buffer;
        }
        if let Some(metadata) = growth.metadata {
            self.metadata = metadata;
        }
    }

    pub(super) fn encode<'a>(
        &'a mut self,
        input: &'a [u8],
        offset: u64,
    ) -> Result<&'a [u8], Error> {
        encode(&mut self.codec, &mut self.buffer, input, offset)
    }
}

pub(super) struct BufferGrowth {
    buffer: Option<BudgetBuffer>,
    metadata: Option<BudgetBuffer>,
}

fn encode<'a>(
    codec: &mut ZlibEncoder,
    buffer: &'a mut BudgetBuffer,
    input: &'a [u8],
    offset: u64,
) -> Result<&'a [u8], Error> {
    let target = buffer
        .as_mut_slice()
        .get_mut(..input.len())
        .ok_or_else(|| {
            Error::new(
                ErrorKind::Configuration,
                "zlib output exceeded its admitted capacity",
                offset,
                input.len() as u64,
            )
        })?;
    let result = codec.encode(input, target, offset)?;
    Ok(match result {
        Some(length) => &target[..length],
        None => input,
    })
}

pub(super) fn metadata_stage(tree_key: usize, tree_body: usize, info_body: usize) -> usize {
    (tree_key + tree_body)
        .max(encode::key_bytes(b"TList", b"StreamerInfo", b"Doubly linked list", false) + info_body)
}

pub(super) enum KeyBody<'a> {
    Object(&'a [u8]),
    Tree {
        names: &'a Names<'a>,
        index: &'a [BasketIndex],
        entries: u64,
    },
    StreamerInfo {
        profile: metadata::Profile,
        extra: &'a [Option<&'static metadata::Class>],
    },
}
impl KeyBody<'_> {
    fn emit<W: Write + Seek>(&self, output: &mut Encoder<'_, W>) -> io::Result<()> {
        match self {
            Self::Object(data) => output.bytes(data),
            Self::Tree {
                names,
                index,
                entries,
            } => output.tree(names, index, *entries),
            Self::StreamerInfo { profile, extra } => profile.emit(output, extra),
        }
    }
}

pub(super) struct KeyRecord<'a> {
    pub class: &'a [u8],
    pub name: &'a [u8],
    pub title: &'a [u8],
    pub decoded: usize,
    pub body: KeyBody<'a>,
}
impl KeyRecord<'_> {
    pub(super) fn header_bytes(&self) -> usize {
        encode::key_bytes(self.class, self.name, self.title, false)
    }
    pub(super) fn header<W: Write + Seek>(
        &self,
        e: &mut Encoder<'_, W>,
        offset: u64,
        size: PayloadSize,
    ) -> io::Result<()> {
        e.key_profile(
            self.class,
            self.name,
            self.title,
            offset,
            encode::BEGIN,
            size,
        )
    }
    pub(super) fn write<W: Write + Seek>(
        &self,
        destination: &mut Encoder<'_, W>,
        compression: Option<&mut ZlibOutput>,
    ) -> Result<PayloadSize, Error> {
        let offset = destination.pos;
        destination.base = offset;
        let io_error = |cause| {
            Error::io(
                "writing finalized ROOT key",
                offset,
                self.decoded as u64,
                cause,
            )
        };
        if let Some(compression) = compression {
            let input = match self.body {
                KeyBody::Object(bytes) => bytes,
                _ => {
                    // Bootstrap relative object tags from the same key position
                    // in the staging buffer as in the raw serializer.
                    let header = self.header_bytes();
                    let size = header.checked_add(self.decoded).ok_or_else(|| {
                        Error::new(
                            ErrorKind::InvalidRequest,
                            "ROOT key capacity overflow",
                            offset,
                            0,
                        )
                    })?;
                    let workspace = compression
                        .metadata
                        .as_mut_slice()
                        .get_mut(..size)
                        .ok_or_else(|| {
                            Error::new(
                                ErrorKind::Configuration,
                                "zlib metadata exceeded its admitted capacity",
                                offset,
                                size as u64,
                            )
                        })?;
                    let mut sink = Cursor::new(&mut *workspace);
                    sink.set_position(header as u64);
                    let mut encoder = Encoder {
                        sink: &mut sink,
                        pos: header as u64,
                        base: 0,
                    };
                    self.body.emit(&mut encoder).map_err(io_error)?;
                    if encoder.pos != size as u64 {
                        return Err(Error::new(
                            ErrorKind::Configuration,
                            "ROOT metadata staging size differs from plan",
                            offset,
                            size as u64,
                        ));
                    }
                    &workspace[header..]
                }
            };
            let stored = encode(
                &mut compression.codec,
                &mut compression.buffer,
                input,
                offset,
            )?;
            let size = PayloadSize {
                decoded: self.decoded,
                stored: stored.len(),
            };
            self.header(destination, offset, size).map_err(io_error)?;
            destination.bytes(stored).map_err(io_error)?;
            Ok(size)
        } else {
            let size = PayloadSize::raw(self.decoded);
            self.header(destination, offset, size).map_err(io_error)?;
            self.body.emit(destination).map_err(io_error)?;
            Ok(size)
        }
    }
}
