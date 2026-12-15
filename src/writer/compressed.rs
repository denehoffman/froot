use super::{
    encode::{self, BasketIndex, BasketLayout, Encoder, KeyLocation, Names, PayloadSize},
    metadata,
    output::Output,
};
use crate::{
    BudgetBuffer, CancellationToken, Error, ErrorKind, MemoryBudget, ParallelOptions,
    compression::{BlockEncoder, WriteCompression},
};
use std::io::{self, Cursor, Seek, Write};

pub(super) struct CompressedOutput {
    codec: BlockEncoder,
    buffer: BudgetBuffer,
    metadata: BudgetBuffer,
    parallel: Option<ParallelOptions>,
}
impl CompressedOutput {
    pub(super) fn new(
        budget: &MemoryBudget,
        setting: WriteCompression,
        parallel: Option<ParallelOptions>,
    ) -> Result<Self, Error> {
        Ok(Self {
            codec: BlockEncoder::new(budget, setting)?,
            buffer: budget.allocate_buffer(0)?,
            metadata: budget.allocate_buffer(0)?,
            parallel,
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
            .then(|| budget.allocate_at(output, "compression output staging", offset))
            .transpose()?;
        let metadata = (metadata > self.metadata.len())
            .then(|| budget.allocate_at(metadata, "compression metadata staging", offset))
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
        token: Option<&CancellationToken>,
    ) -> Result<&'a [u8], Error> {
        encode(
            &mut self.codec,
            &mut self.buffer,
            input,
            offset,
            token,
            self.parallel,
            false,
        )
    }

    pub(super) fn encode_rntuple<'a>(
        &'a mut self,
        input: &'a [u8],
        offset: u64,
        token: Option<&CancellationToken>,
    ) -> Result<&'a [u8], Error> {
        encode(
            &mut self.codec,
            &mut self.buffer,
            input,
            offset,
            token,
            self.parallel,
            true,
        )
    }
}

pub(super) struct BufferGrowth {
    buffer: Option<BudgetBuffer>,
    metadata: Option<BudgetBuffer>,
}

fn encode<'a>(
    codec: &mut BlockEncoder,
    buffer: &'a mut BudgetBuffer,
    input: &'a [u8],
    offset: u64,
    token: Option<&CancellationToken>,
    parallel: Option<ParallelOptions>,
    require_shrinking_blocks: bool,
) -> Result<&'a [u8], Error> {
    let parallel = parallel.map(|options| (options, buffer.budget().clone()));
    let target = output_span(buffer, input.len(), offset)?;
    let result = match parallel {
        Some((options, budget)) => codec.encode_parallel(
            input,
            target,
            offset,
            token,
            (&budget, options),
            require_shrinking_blocks,
        )?,
        None if require_shrinking_blocks => codec.encode_rntuple(input, target, offset, token)?,
        None => codec.encode(input, target, offset, token)?,
    };
    Ok(match result {
        Some(length) => &target[..length],
        None => input,
    })
}

fn output_span(buffer: &mut BudgetBuffer, length: usize, offset: u64) -> Result<&mut [u8], Error> {
    buffer.as_mut_slice().get_mut(..length).ok_or_else(|| {
        Error::new(
            ErrorKind::Configuration,
            "compression output exceeded its admitted capacity",
            offset,
            length as u64,
        )
    })
}

pub(super) struct BasketData<'a> {
    pub payload: &'a mut [u8],
    pub used: usize,
    pub rows: usize,
    pub offsets: Option<&'a [u32]>,
}

pub(super) fn write_basket<W: Write + Seek>(
    output: &mut Encoder<'_, Output<W>>,
    names: &Names<'_>,
    data: BasketData<'_>,
    compression: Option<&mut CompressedOutput>,
) -> Result<BasketIndex, Error> {
    let start = output.pos;
    let BasketData {
        payload,
        used,
        rows,
        offsets,
    } = data;
    let error = |cause, bytes| Error::io("writing TTree basket", start, bytes as u64, cause);
    let Some(compression) = compression else {
        return output
            .basket_profile(names, &payload[..used], rows, offsets)
            .map_err(|cause| error(cause, used));
    };

    let key = encode::basket_key_bytes(names);
    let mut decoded = used;
    if let Some(offsets) = offsets {
        decoded += (offsets.len() + 2) * 4;
        let (words, _) = payload[used..decoded].as_chunks_mut::<4>();
        for (word, bytes) in encode::offset_words(offsets, key).zip(words) {
            bytes.copy_from_slice(&word.to_be_bytes());
        }
    }
    let stored = compression.encode(&payload[..decoded], start, output.sink.cancellation())?;
    output
        .basket_header(
            names,
            BasketLayout {
                data_bytes: used,
                rows,
                has_offsets: offsets.is_some(),
                body: PayloadSize {
                    decoded,
                    stored: stored.len(),
                },
            },
        )
        .and_then(|()| output.bytes(stored))
        .map_err(|cause| error(cause, decoded))?;
    Ok(BasketIndex {
        seek: start,
        bytes: (output.pos - start) as u32,
        decoded_bytes: (key + decoded) as u32,
        first: 0,
    })
}

pub(super) fn metadata_stage(tree_key: usize, tree_body: usize, info_body: usize) -> usize {
    (tree_key + 8 + tree_body)
        .max(encode::key_bytes(b"TList", b"StreamerInfo", b"Doubly linked list", true) + info_body)
}

pub(super) enum KeyBody<'a> {
    Object(&'a [u8]),
    Value(&'a crate::objects::binding::BoundObject<'a>),
    Counted(super::counted::TreeMetadata<'a>),
    Tree {
        names: Names<'a>,
        index: &'a [BasketIndex],
        entries: u64,
    },
    StreamerInfo {
        profile: metadata::Profile,
        extra: &'a [Option<&'static metadata::Class>],
    },
    SharedStreamerInfo(&'a [Option<&'static metadata::Class>]),
}
impl KeyBody<'_> {
    fn emit<W: Write + Seek>(&self, output: &mut Encoder<'_, W>) -> io::Result<()> {
        match self {
            Self::Object(data) => output.bytes(data),
            Self::Value(object) => object.emit(output),
            Self::Counted(tree) => tree.emit(output),
            Self::Tree {
                names,
                index,
                entries,
            } => output.tree(names, index, *entries),
            Self::StreamerInfo { profile, extra } => profile.emit(output, extra),
            Self::SharedStreamerInfo(classes) => {
                metadata::emit_classes(output, classes.iter().flatten().copied())
            }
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
    pub(super) fn header_bytes(&self, wide: bool) -> usize {
        encode::key_bytes(self.class, self.name, self.title, wide)
    }
    pub(super) fn header<W: Write + Seek>(
        &self,
        e: &mut Encoder<'_, W>,
        offset: u64,
        size: PayloadSize,
    ) -> io::Result<()> {
        e.located_key(
            self.class,
            self.name,
            self.title,
            KeyLocation {
                seek: offset,
                parent: encode::BEGIN,
                cycle: 1,
            },
            size,
        )
    }
    pub(super) fn write<W: Write + Seek>(
        &self,
        destination: &mut Encoder<'_, Output<W>>,
        compression: Option<&mut CompressedOutput>,
    ) -> Result<PayloadSize, Error> {
        let location = KeyLocation {
            seek: destination.pos,
            parent: encode::BEGIN,
            cycle: 1,
        };
        self.write_in(destination, location, compression)
    }
    pub(super) fn write_in<W: Write + Seek>(
        &self,
        destination: &mut Encoder<'_, Output<W>>,
        location: KeyLocation,
        compression: Option<&mut CompressedOutput>,
    ) -> Result<PayloadSize, Error> {
        let offset = location.seek;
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
                    let header = self.header_bytes(location.wide());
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
                                "compression metadata exceeded its admitted capacity",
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
                destination.sink.cancellation(),
                compression.parallel,
                false,
            )?;
            let size = PayloadSize {
                decoded: self.decoded,
                stored: stored.len(),
            };
            destination
                .located_key(self.class, self.name, self.title, location, size)
                .map_err(io_error)?;
            destination.bytes(stored).map_err(io_error)?;
            Ok(size)
        } else {
            let size = PayloadSize::raw(self.decoded);
            destination
                .located_key(self.class, self.name, self.title, location, size)
                .map_err(io_error)?;
            self.body.emit(destination).map_err(io_error)?;
            Ok(size)
        }
    }
}

pub(super) fn finalize<W: Write + Seek>(
    sink: &mut Output<W>,
    tree_offset: u64,
    key: &KeyRecord<'_>,
    catalogue: &KeyRecord<'_>,
    mut compression: Option<&mut CompressedOutput>,
    settings: u32,
) -> Result<u64, Error> {
    let mut e = Encoder {
        sink,
        pos: tree_offset,
        base: tree_offset,
    };
    let size = key.write(&mut e, compression.as_deref_mut())?;
    let info = e.pos;
    catalogue.write(&mut e, compression)?;
    let info_bytes = (e.pos - info) as u32;
    (|| {
        let list = e.pos;
        let list_wide = list > encode::SMALL_FILE_LIMIT;
        let list_body = 4
            + key.header_bytes(tree_offset > encode::SMALL_FILE_LIMIT)
            + if list_wide { 8 } else { 0 };
        let list_bytes = encode::key_bytes(b"TFile", encode::FILE_NAME, b"", list_wide) + list_body;
        e.key(
            b"TFile",
            encode::FILE_NAME,
            b"",
            list,
            encode::BEGIN,
            list_body,
        )?;
        e.u32(1)?;
        key.header(&mut e, tree_offset, size)?;
        if list_wide {
            e.bytes(&[0; 8])?;
        }
        let (free, free_bytes, end) = e.free_list()?;
        e.seek(encode::BEGIN + encode::NAME_BYTES as u64)?;
        e.directory(list, list_bytes as u32)?;
        e.header(end, free, free_bytes, info, info_bytes, settings)?;
        e.seek(end)?;
        Ok(end)
    })()
    .map_err(|cause| Error::io("finalizing ROOT file", tree_offset, 0, cause))
}
