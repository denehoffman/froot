use froot::{
    Durability, FieldValues, MultiFileWriter, PrimitiveSequenceColumns, PrimitiveSlice,
    PrimitiveType, RNTuple, RNTupleAttributeRelation, RNTupleFieldTarget, RNTupleHandle,
    RNTupleInput, RNTupleStreamedClass, RNTupleWriteField, RNTupleWriteTarget, ReadOptions,
    RecordView, RootFile, WriteCompression, WriteOptions, WriteStage,
    io::{ByteSource, FileSource},
};
use std::{
    cell::Cell,
    error::Error,
    fs::{self, File, OpenOptions},
    io,
    path::Path,
    time::Instant,
};

const BUDGET: u64 = 64 * 1024 * 1024;
const DECODED_BYTES: usize = 4 * 1024 * 1024;
type Result<T> = std::result::Result<T, Box<dyn Error>>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Family {
    Native,
    Streamed,
    Attributes,
}

struct MeasuredSource {
    file: FileSource,
    requests: Cell<u64>,
    requested: Cell<u64>,
    fetched: Cell<u64>,
}

impl ByteSource for MeasuredSource {
    fn len(&self) -> u64 {
        self.file.len()
    }

    fn read_exact_at(&self, offset: u64, dst: &mut [u8]) -> io::Result<()> {
        self.requests.set(self.requests.get() + 1);
        self.requested.set(self.requested.get() + dst.len() as u64);
        self.file.read_exact_at(offset, dst)?;
        self.fetched.set(self.fetched.get() + dst.len() as u64);
        Ok(())
    }
}

#[derive(Default)]
struct Reduction {
    entries: u64,
    words: u64,
    bytes: u64,
    digest: u64,
}

struct Row<'a> {
    sum: &'a mut Reduction,
    hash: u64,
}

impl Reduction {
    fn row(&mut self, index: u64) -> Row<'_> {
        Row {
            sum: self,
            hash: index + 1,
        }
    }
}

impl Row<'_> {
    fn add(&mut self, value: u64, width: u64) {
        self.hash = self.hash.wrapping_mul(1_000_003) ^ value.wrapping_add(width);
        self.sum.words += 1;
        self.sum.bytes += width;
    }

    fn i32(&mut self, value: i32) {
        self.add(u64::from(value as u32), 4);
    }

    fn finish(self) {
        self.sum.entries += 1;
        self.sum.digest = self.sum.digest.wrapping_add(self.hash);
    }
}

fn i32_field<'a>(name: &'a [u8], dimensions: &'a [usize]) -> RNTupleWriteField<'a> {
    RNTupleWriteField::Native(RNTupleFieldTarget {
        name,
        primitive: PrimitiveType::I32,
        dimensions,
    })
}

fn integers(values: &[i32]) -> RNTupleInput<'_> {
    RNTupleInput::Native(FieldValues::Scalar(PrimitiveSlice::I32(values)))
}

struct Destination {
    writer: MultiFileWriter<File>,
    events: RNTupleHandle,
}

impl Destination {
    fn new(path: &Path, family: Family, batch: usize) -> Result<Self> {
        let sink = OpenOptions::new().write(true).create_new(true).open(path)?;
        let mut writer = MultiFileWriter::new_with_sync(
            sink,
            WriteOptions::new(BUDGET, batch)?
                .with_compression(WriteCompression::Zlib { level: 4 })
                .with_durability(Durability::FileSync),
            |file| file.sync_all(),
        )
        .map_err(|failure| failure.error)?;
        let native = [
            i32_field(b"id", &[]),
            RNTupleWriteField::Sequence {
                name: b"hits",
                element: &i32_field(b"_0", &[2]),
            },
        ];
        let streamed = [RNTupleWriteField::Streamed {
            name: b"position",
            class: RNTupleStreamedClass::TVector3,
        }];
        let fields = match family {
            Family::Streamed => &streamed[..],
            Family::Attributes => &native[..1],
            Family::Native => &native[..],
        };
        let events = writer.add_rntuple(
            &writer.root(),
            b"events",
            RNTupleWriteTarget {
                fields,
                page_entries: batch.min(128),
                cluster_entries: batch,
                registry: None,
            },
        )?;
        if family == Family::Attributes {
            writer.create_rntuple_attribute_set(&events, b"quality", &[i32_field(b"code", &[])])?;
        }
        Ok(Self { writer, events })
    }

    fn append(&mut self, columns: &[RNTupleInput<'_>]) -> Result<()> {
        self.writer.append_rntuple(&self.events, columns)?;
        Ok(())
    }

    fn finish(self, entries: u64) -> Result<u64> {
        let budget = self.writer.memory_budget();
        let result = self.writer.finish().map_err(|failure| failure.error)?;
        if result.progress.stage != WriteStage::FileSynced
            || result.rntuple_entries(&self.events)? != entries
        {
            return Err("output did not synchronize the complete dataset".into());
        }
        drop(result.destination);
        Ok(budget.snapshot().peak_bytes)
    }
}

fn reduce_native(
    sum: &mut Reduction,
    first: u64,
    ids: &[i32],
    hits: Option<PrimitiveSequenceColumns<'_>>,
) -> Result<()> {
    for (local, &id) in ids.iter().enumerate() {
        let mut row = sum.row(first + local as u64);
        row.i32(id);
        if let Some(hits) = hits {
            let item = hits.row(local)?;
            row.add(item.len() as u64, 8);
            let PrimitiveSlice::I32(values) = item.values() else {
                return Err("expected i32 hits".into());
            };
            for &value in values {
                row.i32(value);
            }
        }
        row.finish();
    }
    Ok(())
}

fn reduce_position(
    sum: &mut Reduction,
    index: u64,
    record: RecordView<'_>,
    project: bool,
) -> Result<()> {
    let get = |name: &[u8]| -> Result<_> {
        Ok(record.field_named(name)?.ok_or("missing streamed member")?)
    };
    let mut row = sum.row(index);
    row.add(record.f64(&get(b"fX")?)?.to_bits(), 8);
    if !project {
        row.add(record.f64(&get(b"fY")?)?.to_bits(), 8);
        row.add(record.f64(&get(b"fZ")?)?.to_bits(), 8);
        let base = record.record(&get(b"TObject")?)?;
        for (name, mask) in [
            (b"fUniqueID".as_slice(), u32::MAX),
            (b"fBits", !0x0300_0000),
        ] {
            let field = base.field_named(name)?.ok_or("missing TObject member")?;
            row.add(u64::from(base.u32(&field)? & mask), 4);
        }
    }
    row.finish();
    Ok(())
}

fn scan(
    source: &RNTuple<'_, MeasuredSource>,
    family: Family,
    project: bool,
    batch: usize,
    mut output: Option<&mut Destination>,
) -> Result<Reduction> {
    let entries = source.entries();
    let mut sum = Reduction::default();
    if family == Family::Streamed {
        let field = source
            .schema()
            .field_named(b"position")?
            .ok_or("missing position")?;
        let plan = source.prepare(&field)?;
        for rows in plan.reader(0..entries, batch, DECODED_BYTES)?.batches() {
            let rows = rows?;
            let records = rows.column(&field)?.as_record()?;
            for (local, entry) in rows.entry_range().enumerate() {
                reduce_position(&mut sum, entry, records.row(local)?, project)?;
            }
            if let Some(target) = output.as_deref_mut() {
                target.append(&[RNTupleInput::Streamed(records)])?;
            }
        }
        return Ok(sum);
    }

    if family == Family::Attributes && project {
        let set = source
            .open_attribute_set("quality")?
            .ok_or("missing quality")?;
        let range = source.entry_range(entries / 4..3 * entries / 4)?;
        for matched in set
            .query(
                &range,
                RNTupleAttributeRelation::ContainedBy,
                batch,
                DECODED_BYTES,
            )?
            .matches()
        {
            let entry = matched?.entry;
            let mut row = sum.row(entry);
            row.add(entry, 8);
            row.finish();
        }
        return Ok(sum);
    }

    let id = source.schema().field_named(b"id")?.ok_or("missing id")?;
    let ids = source.prepare(&id)?;
    let hits = if family == Family::Native && !project {
        let field = source
            .schema()
            .field_named(b"hits")?
            .ok_or("missing hits")?;
        Some(source.prepare(&field)?)
    } else {
        None
    };
    let mut hit_rows = hits
        .as_ref()
        .map(|plan| plan.reader(0..entries, batch, DECODED_BYTES))
        .transpose()?;
    for ids in ids.reader(0..entries, batch, DECODED_BYTES)?.batches() {
        let ids = ids?;
        let values = ids.column(&id)?.as_i32()?;
        if let Some(reader) = &mut hit_rows {
            let data = reader.try_next_batch()?.ok_or("missing hit batch")?;
            if data.entry_range() != ids.entry_range() {
                return Err("id and hit batch ranges differ".into());
            }
            let data = data.column(data.field())?.as_primitive_sequence()?;
            reduce_native(&mut sum, ids.entry_range().start, values, Some(data))?;
            if let Some(target) = output.as_deref_mut() {
                target.append(&[
                    integers(values),
                    RNTupleInput::Sequence {
                        offsets: data.offsets(),
                        elements: &RNTupleInput::Native(FieldValues::FixedArray {
                            dimensions: data.inner_dimensions(),
                            values: data.values(),
                        }),
                    },
                ])?;
            }
        } else {
            reduce_native(&mut sum, ids.entry_range().start, values, None)?;
            if let Some(target) = output.as_deref_mut() {
                target.append(&[integers(values)])?;
            }
        }
    }
    if family == Family::Attributes {
        let set = source
            .open_attribute_set("quality")?
            .ok_or("missing quality")?;
        for values in set
            .reader(0..set.entries(), batch, DECODED_BYTES)?
            .batches()
        {
            let values = values?;
            let records = values.records();
            let code = records
                .field_named(b"code")?
                .ok_or("missing quality code")?;
            for (local, ordinal) in values.entry_range().enumerate() {
                let range = values.range(local)?;
                let value = records.row(local)?.i32(&code)?;
                let mut row = sum.row(entries + ordinal);
                row.add(range.start, 8);
                row.add(range.end, 8);
                row.i32(value);
                row.finish();
                if let Some(target) = output.as_deref_mut() {
                    target.writer.append_rntuple_attribute(
                        &target.events,
                        b"quality",
                        range.start,
                        range.end - range.start,
                        &[integers(&[value])],
                    )?;
                }
            }
        }
    }
    Ok(sum)
}

fn proc(path: &str, key: &str) -> Result<u64> {
    let text = fs::read_to_string(path)?;
    let value = text
        .lines()
        .find_map(|line| line.strip_prefix(key))
        .and_then(|line| line.split_whitespace().next())
        .ok_or("missing Linux process metric")?;
    Ok(value.parse()?)
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let [_, mode, family, path, batch, rest @ ..] = args.as_slice() else {
        return Err("missing benchmark arguments".into());
    };
    let family = match &family[..] {
        "native" => Family::Native,
        "streamed" => Family::Streamed,
        "attributes" => Family::Attributes,
        _ => return Err("unknown workload".into()),
    };
    let destination = match (&mode[..], rest) {
        ("full" | "project", []) => None,
        ("write", [path]) => Some(Path::new(path)),
        _ => return Err("invalid measurement mode".into()),
    };
    let batch = batch.parse::<usize>()?;
    let read = proc("/proc/self/io", "read_bytes:")?;
    let written = proc("/proc/self/io", "write_bytes:")?;
    let start = Instant::now();
    let file = RootFile::from_source(
        MeasuredSource {
            file: FileSource::open(path)?,
            requests: Cell::new(0),
            requested: Cell::new(0),
            fetched: Cell::new(0),
        },
        ReadOptions::with_budget(BUDGET)?,
    )?;
    let keys = file.key_catalog();
    let events = file.open_rntuple(&keys.key_latest(b"events")?.ok_or("missing events")?)?;
    let mut output = destination
        .map(|path| Destination::new(path, family, batch))
        .transpose()?;
    let sum = scan(&events, family, mode == "project", batch, output.as_mut())?;
    let mut finish_ns = "null".to_owned();
    let mut destination_peak = "null".to_owned();
    if let Some(output) = output {
        let before_finish = Instant::now();
        let peak = output.finish(events.entries())?;
        finish_ns = before_finish.elapsed().as_nanos().to_string();
        destination_peak = peak.to_string();
    }
    let elapsed = start.elapsed().as_nanos();
    let source = file.source();
    let read = proc("/proc/self/io", "read_bytes:")? - read;
    let written = proc("/proc/self/io", "write_bytes:")? - written;
    println!(
        concat!(
            "{{\"elapsed_ns\":{},\"rss_kib\":{},\"finish_ns\":{},",
            "\"storage_read_bytes\":{},\"storage_written_bytes\":{},",
            "\"source_requests\":{},\"source_requested_bytes\":{},\"source_fetched_bytes\":{},",
            "\"accounted_peak_bytes\":{},\"destination_accounted_peak_bytes\":{},",
            "\"reduction\":{{\"entries\":{},\"words\":{},\"logical_bytes\":{},\"digest\":{}}}}}"
        ),
        elapsed,
        proc("/proc/self/status", "VmHWM:")?,
        finish_ns,
        read,
        written,
        source.requests.get(),
        source.requested.get(),
        source.fetched.get(),
        file.accounting().peak_bytes,
        destination_peak,
        sum.entries,
        sum.words,
        sum.bytes,
        sum.digest,
    );
    Ok(())
}
