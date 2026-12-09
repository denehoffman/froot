use froot::io::{ByteSource, FileSource};
use froot::{
    CountedBranch, CountedTreeWriter, CountedValues, DecoderRegistry, EncodeTarget,
    EncoderRegistry, EventBatch, FileWriter, LoadedObject, MultiFileWriter, ObjectAvailability,
    ParallelOptions, PrimitiveSlice, PrimitiveType, ReadOptions, RecordView, RegistrationPolicy,
    RootFile, Shape, WriteCompression, WriteOptions,
};
use std::error::Error;
use std::fs::{self, File, OpenOptions};
use std::hint::black_box;
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Instant;

#[path = "../tests/fixtures/conventional_records/declarations.rs"]
mod conventional;
#[path = "../tests/fixtures/custom_streamers/consumer/src/lib.rs"]
#[allow(dead_code)]
mod custom;

const BUDGET: u64 = 64 * 1024 * 1024;
const IN_FLIGHT: usize = 4 * 1024 * 1024;
const DECODED_BYTES: usize = 4 * 1024 * 1024;
type Result<T> = std::result::Result<T, Box<dyn Error>>;

#[derive(Clone, Copy)]
struct ReadBatch {
    events: usize,
    decoded_bytes: usize,
}

struct WriteMetrics {
    peak: u64,
    finalization_ns: u128,
    sync_and_close_ns: u128,
}

struct Workload<'a> {
    family: &'a str,
    source: &'a Path,
    tree: &'a [u8],
    branch: &'a [u8],
}

struct MeasuredSource {
    file: FileSource,
    requests: AtomicU64,
    fetched: AtomicU64,
}

impl ByteSource for MeasuredSource {
    fn len(&self) -> u64 {
        self.file.len()
    }

    fn read_exact_at(&self, offset: u64, dst: &mut [u8]) -> io::Result<()> {
        self.requests.fetch_add(1, Relaxed);
        self.file.read_exact_at(offset, dst)?;
        self.fetched.fetch_add(dst.len() as u64, Relaxed);
        Ok(())
    }
}

fn open(source: &Path) -> Result<RootFile<MeasuredSource>> {
    Ok(RootFile::from_source(
        MeasuredSource {
            file: FileSource::open(source)?,
            requests: AtomicU64::new(0),
            fetched: AtomicU64::new(0),
        },
        ReadOptions::with_budget(BUDGET)?,
    )?)
}

#[derive(Default)]
struct Reduction {
    rows: u64,
    words: u64,
    bytes: u64,
    digest: u64,
}

struct Row {
    hash: u64,
    words: u64,
    bytes: u64,
    owned: Option<Vec<(u64, u64)>>,
}

impl Row {
    fn new(index: u64, owned: bool) -> Self {
        Self {
            hash: index.wrapping_add(1),
            words: 0,
            bytes: 0,
            owned: owned.then(Vec::new),
        }
    }

    fn push(&mut self, word: u64, width: u64) {
        if let Some(owned) = &mut self.owned {
            owned.push((word, width));
        } else {
            self.consume(word, width);
        }
    }

    fn consume(&mut self, word: u64, width: u64) {
        self.words += 1;
        self.bytes += width;
        self.hash = self.hash.wrapping_mul(1_000_003) ^ word.wrapping_add(width);
    }

    fn i32(&mut self, value: i32) {
        self.push(u64::from(value as u32), 4);
    }

    fn f64(&mut self, value: f64) {
        self.push(value.to_bits(), 8);
    }

    fn string(&mut self, bytes: &[u8]) {
        self.push(bytes.len() as u64, 0);
        for &byte in bytes {
            self.push(u64::from(byte), 1);
        }
    }

    fn finish(mut self, result: &mut Reduction) {
        if let Some(words) = self.owned.take() {
            for &(word, width) in black_box(&words) {
                self.consume(word, width);
            }
        }
        result.rows += 1;
        result.words += self.words;
        result.bytes += self.bytes;
        result.digest = result.digest.wrapping_add(self.hash);
    }
}

fn field(record: RecordView<'_>, name: &[u8]) -> Result<froot::FieldHandle> {
    record
        .field_named(name)?
        .ok_or_else(|| format!("missing member {:?}", String::from_utf8_lossy(name)).into())
}

fn vector(words: &mut Row, record: RecordView<'_>) -> Result<()> {
    for axis in [b"fX", b"fY", b"fZ"] {
        words.f64(record.f64(&field(record, axis)?)?);
    }
    Ok(())
}

fn lorentz(words: &mut Row, record: RecordView<'_>, narrow: bool) -> Result<()> {
    words.f64(record.f64(&field(record, b"fE")?)?);
    if !narrow {
        vector(words, record.record(&field(record, b"fP")?)?)?;
    }
    Ok(())
}

fn record(words: &mut Row, record: RecordView<'_>, family: &str, narrow: bool) -> Result<()> {
    match family {
        "physics" => lorentz(words, record, narrow)?,
        "clones" => {
            let slots = record.sequence(&field(record, b"elements")?)?;
            words.push(slots.len() as u64, 0);
            for slot in 0..slots.len() {
                let child = slots.optional_row(slot)?;
                words.push(u64::from(child.is_some()), 0);
                if let Some(child) = child {
                    lorentz(words, child, narrow)?;
                }
            }
        }
        "automatic" => {
            words.i32(record.i32(&field(record, b"ordinal")?)?);
            if !narrow {
                words.f64(record.f64(&field(record, b"energy")?)?);
                let base = record.record(&field(record, b"RunBase")?)?;
                words.i32(base.i32(&field(base, b"run")?)?);
                let point = record.record(&field(record, b"point")?)?;
                words.push(u64::from(point.u32(&field(point, b"channel")?)?), 4);
                words.f64(point.f64(&field(point, b"x")?)?);
            }
        }
        "custom1" | "custom2" => {
            words.i32(record.i32(&field(record, b"id")?)?);
            if !narrow {
                words.f64(record.f64(&field(record, b"energy")?)?);
                vector(words, record.record(&field(record, b"momentum")?)?)?;
            }
        }
        _ => return Err("unknown record family".into()),
    }
    Ok(())
}

fn custom_version(family: &str) -> Option<u16> {
    match family {
        "custom1" => Some(1),
        "custom2" => Some(2),
        _ => None,
    }
}

fn decoders(family: &str) -> Result<DecoderRegistry> {
    let mut registry = DecoderRegistry::standard();
    if let Some(version) = custom_version(family) {
        custom::register_decoder(
            &mut registry,
            version,
            custom::Codec::default(),
            RegistrationPolicy::RejectConflict,
        )?;
    }
    Ok(registry)
}

fn user_info(
    tree: &froot::TTree<'_, MeasuredSource>,
    reduction: &mut Reduction,
    index: u64,
) -> Result<()> {
    let snapshot = tree.load_user_info()?.ok_or("missing UserInfo")?;
    let mut row = Row::new(index, false);
    // The generated mixed file gives this list one named note. Its name
    // and link metadata count as a separate operation in the result.
    row.push(snapshot.len() as u64, 0);
    row.string(snapshot.name_bytes());
    for link in snapshot.entries() {
        let ObjectAvailability::Available(value) = link.object() else {
            return Err("missing metadata record".into());
        };
        let value = value.record();
        row.string(value.bytes(&field(value, b"fName")?)?);
        row.string(value.bytes(&field(value, b"fTitle")?)?);
    }
    row.finish(reduction);
    Ok(())
}

fn catalog(
    file: &RootFile<MeasuredSource>,
    mut consume: impl FnMut(u64, froot::KeyDescriptor<'_>, &LoadedObject) -> Result<()>,
) -> Result<u64> {
    let root = file.root_directory();
    let key = root.key_latest(b"run")?.ok_or("missing run directory")?;
    let directory = root.open_directory(&key)?;
    let registry = DecoderRegistry::standard();
    let mut keys = directory
        .keys()
        .collect::<std::result::Result<Vec<_>, _>>()?;
    keys.sort_by_key(|key| (key.name(), key.cycle()));
    for (index, key) in keys.iter().enumerate() {
        if key.class_name() != b"TObjString" {
            return Err("unexpected catalog class".into());
        }
        let plan = directory.prepare_object(key, &registry)?;
        let value = directory.load_object(&plan)?;
        consume(index as u64, *key, &value)?;
    }
    Ok(keys.len() as u64)
}

fn selected_arrays(
    batch: &EventBatch,
    plan: &froot::Schema,
    mode: &str,
    offset: u64,
    result: &mut Reduction,
) -> Result<()> {
    let count = plan.field_named(b"n")?.ok_or("missing count")?;
    let counts = batch.column(&count)?.as_i32()?;
    let ids = plan.field_named(b"ids")?.ok_or("missing ids")?;
    let ids = batch.column(&ids)?.as_primitive_sequence()?;
    let flags = plan.field_named(b"flags")?;
    let flags = flags
        .as_ref()
        .map(|field| batch.column(field)?.as_primitive_sequence())
        .transpose()?;
    let first = offset + batch.entry_range().start;
    for (index, &count) in counts.iter().enumerate() {
        if mode == "filter" && count < 2 {
            continue;
        }
        let mut words = Row::new(
            if mode == "filter" {
                0
            } else {
                first + index as u64
            },
            mode == "owned",
        );
        words.i32(count);
        for column in [Some(&ids), flags.as_ref()].into_iter().flatten() {
            let PrimitiveSlice::I32(values) = column.row(index)?.values() else {
                return Err("unexpected jagged element type".into());
            };
            for &value in values {
                words.i32(value);
            }
        }
        words.finish(result);
    }
    Ok(())
}

fn read(
    workload: Workload<'_>,
    mode: &str,
    passes: u64,
    batch: ReadBatch,
    threads: usize,
) -> Result<()> {
    let Workload {
        family,
        source,
        tree: name,
        branch,
    } = workload;
    let start = Instant::now();
    let file = open(source)?;
    if family == "catalog" {
        let mut result = Reduction::default();
        let mut offset = 0;
        for _ in 0..passes {
            offset += catalog(&file, |index, key, value| {
                let mut row = Row::new(offset + index, false);
                row.string(key.name());
                row.i32(i32::from(key.cycle()));
                let value = value.record();
                row.string(value.bytes(&field(value, b"fString")?)?);
                row.finish(&mut result);
                Ok(())
            })?;
        }
        print(start, &result, &file, None);
        return Ok(());
    }
    let keys = file.key_catalog();
    let tree = file.open_tree(&keys.key_latest(name)?.ok_or("missing input tree")?)?;
    let mut result = Reduction::default();
    let size = tree.entries();
    let owned = mode == "owned";
    let narrow = matches!(mode, "project" | "filter" | "counter");
    if family == "metadata" {
        for pass in 0..passes {
            user_info(&tree, &mut result, pass)?;
        }
    } else if family == "jagged" || family == "mixed" {
        if mode == "counter" {
            let count = tree.schema().field_named(b"n")?.ok_or("missing count")?;
            let plan = tree.prepare(&count)?;
            for _ in 0..passes {
                let mut reader = if threads > 1 {
                    plan.parallel_reader(
                        0..size,
                        batch.events,
                        batch.decoded_bytes,
                        ParallelOptions::new(threads, IN_FLIGHT)?,
                    )?
                } else {
                    plan.reader(0..size, batch.events, batch.decoded_bytes)?
                };
                for batch in reader.batches() {
                    let batch = batch?;
                    for &count in batch.column(plan.field())?.as_i32()? {
                        let mut row = Row::new(0, false);
                        row.i32(count);
                        row.finish(&mut result);
                    }
                }
            }
        } else {
            let fields: &[&[u8]] = if narrow {
                &[b"n", b"ids"]
            } else {
                &[b"n", b"ids", b"flags"]
            };
            let selected = fields
                .iter()
                .map(|name| {
                    tree.schema()
                        .field_named(name)?
                        .ok_or_else(|| "missing jagged field".into())
                })
                .collect::<Result<Vec<_>>>()?;
            let plan = tree.prepare_projection(&selected)?;
            for pass in 0..passes {
                let mut reader = plan.reader(0..size, batch.events, batch.decoded_bytes)?;
                for batch in reader.batches() {
                    selected_arrays(&batch?, plan.schema(), mode, pass * (size + 1), &mut result)?;
                }
                if family == "mixed" {
                    user_info(&tree, &mut result, pass * (size + 1) + size)?;
                }
            }
        }
    } else {
        let root = tree
            .schema()
            .field_named(branch)?
            .ok_or("missing object branch")?;
        let registry = decoders(family)?;
        let sequence = root.shape() == Some(Shape::Sequence);
        let plan = if family == "physics" && branch.ends_with(b".") && !narrow {
            tree.prepare_members_with_registry(
                &root,
                &[&[b"fE"], &[b"fP", b"fX"], &[b"fP", b"fY"], &[b"fP", b"fZ"]],
                &registry,
            )?
        } else if narrow && family != "vectors" {
            let path: &[&[u8]] = match family {
                "physics" => &[b"fE"],
                "clones" if sequence => &[b"fE"],
                "clones" => &[b"elements", b"fE"],
                "automatic" => &[b"ordinal"],
                _ => &[b"id"],
            };
            tree.prepare_members_with_registry(&root, &[path], &registry)?
        } else {
            tree.prepare_with_registry(&root, &registry)?
        };
        for pass in 0..passes {
            let mut reader = plan.reader(0..size, batch.events, batch.decoded_bytes)?;
            for batch in reader.batches() {
                let batch = batch?;
                let sequences = if sequence {
                    Some(batch.column(plan.field())?.as_sequence()?)
                } else {
                    None
                };
                for index in 0..batch.len() {
                    let row = batch.row(index)?;
                    let mut words = Row::new(pass * size + row.entry(), owned);
                    if let Some(sequences) = &sequences {
                        let elements = sequences.row(index)?;
                        words.push(elements.len() as u64, 0);
                        for item in 0..elements.len() {
                            if family == "clones" {
                                words.push(1, 0);
                            }
                            lorentz(&mut words, elements.row(item)?, narrow)?;
                        }
                    } else {
                        record(&mut words, row.record(plan.field())?, family, narrow)?;
                    }
                    words.finish(&mut result);
                }
            }
        }
    }
    print(start, &result, &file, None);
    Ok(())
}

fn print(
    start: Instant,
    result: &Reduction,
    file: &RootFile<MeasuredSource>,
    write: Option<WriteMetrics>,
) {
    let elapsed = start.elapsed().as_nanos();
    let status = fs::read_to_string("/proc/self/status").unwrap_or_default();
    let rss = status
        .lines()
        .find_map(|line| {
            line.strip_prefix("VmHWM:")
                .and_then(|r| r.split_whitespace().next())
        })
        .unwrap_or("null");
    let peak = file.accounting().peak_bytes;
    let writer_metrics = match write {
        Some(write) => format!(
            "\"destination_accounted_peak\":{},\"finalization_ns\":{},\"sync_and_close_ns\":{}",
            write.peak, write.finalization_ns, write.sync_and_close_ns
        ),
        None => "\"destination_accounted_peak\":null,\"finalization_ns\":null,\"sync_and_close_ns\":null".into(),
    };
    println!(
        "{{\"elapsed_ns\":{elapsed},\"rows\":{},\"words\":{},\"logical_bytes\":{},\"digest\":{},\"rss_kib\":{rss},\"accounted_peak\":{peak},{writer_metrics},\"source_requests\":{},\"source_fetched_bytes\":{}}}",
        result.rows,
        result.words,
        result.bytes,
        result.digest,
        file.source().requests.load(Relaxed),
        file.source().fetched.load(Relaxed)
    );
}

fn finish_file(
    budget: &froot::MemoryBudget,
    finish: impl FnOnce() -> Result<File>,
) -> Result<WriteMetrics> {
    let finalization = Instant::now();
    let destination = finish()?;
    let finalization_ns = finalization.elapsed().as_nanos();
    let sync = Instant::now();
    destination.sync_all()?;
    drop(destination);
    let sync_and_close_ns = sync.elapsed().as_nanos();
    Ok(WriteMetrics {
        peak: budget.snapshot().peak_bytes,
        finalization_ns,
        sync_and_close_ns,
    })
}

fn write(
    workload: Workload<'_>,
    output: &Path,
    codec: &str,
    basket_entries: usize,
    input_batch: ReadBatch,
) -> Result<()> {
    let Workload {
        family,
        source,
        tree: name,
        branch,
    } = workload;
    let options = WriteOptions::new(BUDGET, basket_entries)?.with_compression(match codec {
        "raw" => WriteCompression::Raw,
        "zlib" => WriteCompression::Zlib { level: 4 },
        _ => return Err("unknown output compression".into()),
    });
    let start = Instant::now();
    let file = open(source)?;
    let destination = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(output)?;
    if family == "catalog" {
        let mut writer = MultiFileWriter::new(destination, options).map_err(|f| f.error)?;
        let dir = writer.add_directory(&writer.root(), b"run")?;
        let budget = writer.memory_budget();
        let encoders = EncoderRegistry::standard();
        let rows = catalog(&file, |_, key, value| {
            writer.copy_object(&dir, &key, value, Default::default(), &encoders)?;
            Ok(())
        })?;
        let metrics = finish_file(&budget, || {
            Ok(writer.finish().map_err(|f| f.error)?.destination)
        })?;
        print(
            start,
            &Reduction {
                rows,
                ..Reduction::default()
            },
            &file,
            Some(metrics),
        );
        return Ok(());
    }
    let keys = file.key_catalog();
    let tree = file.open_tree(&keys.key_latest(name)?.ok_or("missing source tree")?)?;
    let metrics = if family == "jagged" || family == "mixed" {
        let fields =
            [b"n".as_slice(), b"ids", b"flags"].map(|name| tree.schema().field_named(name));
        let [count, ids, flags] = fields;
        let plan = tree.prepare_projection(&[
            count?.ok_or("missing n")?,
            ids?.ok_or("missing ids")?,
            flags?.ok_or("missing flags")?,
        ])?;
        let [count, ids, flags] = [b"n".as_slice(), b"ids", b"flags"]
            .map(|name| plan.schema().field_named(name).unwrap().unwrap());
        let branches = [b"ids".as_slice(), b"flags"].map(|name| CountedBranch {
            name,
            primitive: PrimitiveType::I32,
            inner_dimensions: &[],
            basket_entries,
        });
        let mut writer = CountedTreeWriter::new(destination, name, b"n", &branches, options)
            .map_err(|f| f.error)?;
        if family == "mixed" {
            let snapshot = tree.load_user_info()?.ok_or("missing mixed UserInfo")?;
            writer.copy_user_info(Some(&snapshot), &EncoderRegistry::standard())?;
        }
        let budget = writer.memory_budget();
        let mut reader = plan.reader(
            0..tree.entries(),
            input_batch.events,
            input_batch.decoded_bytes,
        )?;
        for batch in reader.batches() {
            let batch = batch?;
            let n = batch.column(&count)?.as_i32()?;
            let id = batch.column(&ids)?.as_primitive_sequence()?;
            let flag = batch.column(&flags)?.as_primitive_sequence()?;
            writer.append(n, &[CountedValues::from(id), CountedValues::from(flag)])?;
        }
        finish_file(&budget, || {
            Ok(writer.finish().map_err(|f| f.error)?.destination)
        })?
    } else {
        let field = tree
            .schema()
            .field_named(branch)?
            .ok_or("missing source record")?;
        let decoder = decoders(family)?;
        let plan = tree.prepare_with_registry(&field, &decoder)?;
        let mut encoders = if family == "automatic" {
            conventional::encoders()?
        } else {
            EncoderRegistry::standard()
        };
        let target = match family {
            "physics" => EncodeTarget::objectwise(b"TLorentzVector", 4),
            "vectors" => {
                encoders.register_lorentz_vector(8)?;
                EncodeTarget::objectwise(b"vector<TLorentzVector>", 6)
            }
            "clones" => {
                encoders.register_clones(EncodeTarget::objectwise(b"TLorentzVector", 4), 8, 64)?;
                EncodeTarget::objectwise(b"TClonesArray", 4)
            }
            "automatic" => EncodeTarget::objectwise(b"RunEvent", 1),
            "custom1" | "custom2" => {
                let version = custom_version(family).ok_or("missing custom version")?;
                custom::register_encoder(
                    &mut encoders,
                    version,
                    custom::Codec::default(),
                    RegistrationPolicy::RejectConflict,
                )?;
                EncodeTarget::objectwise(b"ExternalRecord", version)
            }
            _ => return Err("no writer for this family".into()),
        };
        let mut writer =
            FileWriter::new_record_tree(destination, name, branch, target, &encoders, options)
                .map_err(|f| f.error)?;
        let budget = writer.memory_budget();
        let mut reader = plan.reader(
            0..tree.entries(),
            input_batch.events,
            input_batch.decoded_bytes,
        )?;
        for batch in reader.batches() {
            let batch = batch?;
            let records = if family == "vectors" {
                batch.record_columns()?
            } else {
                batch.column(plan.field())?.as_record()?
            };
            writer.append_records(records)?;
        }
        finish_file(&budget, || {
            Ok(writer.finish().map_err(|f| f.error)?.destination)
        })?
    };
    print(
        start,
        &Reduction {
            rows: tree.entries(),
            ..Reduction::default()
        },
        &file,
        Some(metrics),
    );
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let [_, operation, family, source, tree, branch, rest @ ..] = args.as_slice() else {
        return Err("usage: bench_ttree read|write family source tree branch ...".into());
    };
    let workload = Workload {
        family,
        source: Path::new(source),
        tree: tree.as_bytes(),
        branch: branch.as_bytes(),
    };
    match (operation.as_str(), rest) {
        ("read", [mode, passes, events, threads, extra @ ..]) => {
            let decoded_bytes = match extra {
                [] => DECODED_BYTES,
                [decoded_bytes] => decoded_bytes.parse()?,
                _ => return Err("expected an optional decoded byte target".into()),
            };
            let batch = ReadBatch {
                events: events.parse()?,
                decoded_bytes,
            };
            read(workload, mode, passes.parse()?, batch, threads.parse()?)
        }
        ("write", [output, codec, basket, extra @ ..]) => {
            let basket = basket.parse()?;
            let input_batch = match extra {
                [] => ReadBatch {
                    events: basket,
                    decoded_bytes: DECODED_BYTES,
                },
                [events, decoded_bytes] => ReadBatch {
                    events: events.parse()?,
                    decoded_bytes: decoded_bytes.parse()?,
                },
                _ => return Err("expected optional input batch event and byte targets".into()),
            };
            write(workload, Path::new(output), codec, basket, input_batch)
        }
        _ => Err("invalid workload command".into()),
    }
}
