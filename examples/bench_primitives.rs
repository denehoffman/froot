use froot::{
    Durability, MultiFileWriter, PrimitiveSlice, PrimitiveType, ReadOptions, RootFile,
    WriteOptions,
    io::{ByteSource, FileSource},
};
use std::{
    cell::Cell,
    env, fs,
    fs::{File, OpenOptions},
    hint::black_box,
    io,
    path::Path,
    time::Instant,
};

const BUDGET: u64 = 64 * 1024 * 1024;

#[derive(Default)]
struct Reduction {
    entries: usize,
    sum: i64,
    weighted_sum: i64,
}

impl Reduction {
    fn add(&mut self, values: impl IntoIterator<Item = i32>) {
        for value in values {
            self.entries += 1;
            self.sum += i64::from(value);
            self.weighted_sum += self.entries as i64 * i64::from(value);
        }
    }
}

struct CountedSource {
    file: FileSource,
    requests: Cell<u64>,
    requested: Cell<u64>,
    fetched: Cell<u64>,
}

impl ByteSource for CountedSource {
    fn len(&self) -> u64 {
        self.file.len()
    }

    fn read_exact_at(&self, offset: u64, out: &mut [u8]) -> io::Result<()> {
        self.requests.set(self.requests.get() + 1);
        self.requested.set(self.requested.get() + out.len() as u64);
        self.file.read_exact_at(offset, out)?;
        self.fetched.set(self.fetched.get() + out.len() as u64);
        Ok(())
    }
}

struct Measurement {
    elapsed_ns: u128,
    setup_ns: u128,
    first_batch_ns: Option<u128>,
    finish_ns: Option<u128>,
    preparation_ns: Option<u128>,
    reduction: Reduction,
    peak: u64,
    requests: Option<u64>,
    requested: Option<u64>,
    fetched: Option<u64>,
}

fn read(
    path: &Path,
    count: usize,
    batch: usize,
) -> Result<Measurement, Box<dyn std::error::Error>> {
    let start = Instant::now();
    let file = RootFile::from_source(
        CountedSource {
            file: FileSource::open(path)?,
            requests: Cell::new(0),
            requested: Cell::new(0),
            fetched: Cell::new(0),
        },
        ReadOptions::with_budget(BUDGET)?,
    )?;
    let keys = file.key_catalog();
    let key = keys.key_latest(b"events")?.ok_or("missing events tree")?;
    let tree = file.open_tree(&key)?;
    let field = tree
        .schema()
        .field_named(b"value")?
        .ok_or("missing value branch")?;
    let plan = tree.prepare(&field)?;
    let mut batches = plan.reader(0..count as u64, batch, batch * 4)?;
    let setup_ns = start.elapsed().as_nanos();
    let mut reduction = Reduction::default();
    let mut first_batch_ns = None;
    for batch in batches.batches() {
        let batch = batch?;
        reduction.add(batch.column(&field)?.as_i32()?.iter().copied());
        if first_batch_ns.is_none() {
            first_batch_ns = Some(start.elapsed().as_nanos());
        }
    }
    let elapsed_ns = start.elapsed().as_nanos();
    Ok(Measurement {
        elapsed_ns,
        setup_ns,
        first_batch_ns,
        finish_ns: None,
        preparation_ns: None,
        reduction,
        peak: file.accounting().peak_bytes,
        requests: Some(file.source().requests.get()),
        requested: Some(file.source().requested.get()),
        fetched: Some(file.source().fetched.get()),
    })
}

fn write(
    path: &Path,
    count: usize,
    batch: usize,
    level: u8,
) -> Result<Measurement, Box<dyn std::error::Error>> {
    let prepare = Instant::now();
    let values: Vec<i32> = (0..count)
        .map(|index| ((index * 73 + 19) % 8192) as i32 - 4096)
        .collect();
    let mut reduction = Reduction::default();
    reduction.add(values.iter().copied());
    let preparation_ns = Some(prepare.elapsed().as_nanos());
    let start = Instant::now();
    let sink = OpenOptions::new().write(true).create_new(true).open(path)?;
    let options = WriteOptions::new(BUDGET, batch)?
        .with_compression(froot::WriteCompression::Zlib { level })
        .with_durability(Durability::FileSync);
    let mut writer =
        MultiFileWriter::new_with_sync(sink, options, |file: &mut File| file.sync_all())
            .map_err(|failure| failure.error)?;
    let tree = writer.add_scalar_tree(&writer.root(), b"events", b"value", PrimitiveType::I32)?;
    let budget = writer.memory_budget();
    let setup_ns = start.elapsed().as_nanos();
    for chunk in values.chunks(batch) {
        writer.append_scalars(&tree, PrimitiveSlice::I32(black_box(chunk)))?;
    }
    let finish_started = start.elapsed().as_nanos();
    let receipt = writer.finish().map_err(|failure| failure.error)?;
    let stage = receipt.progress.stage;
    let entries = receipt.entries(&tree)?;
    drop(receipt.destination);
    let elapsed_ns = start.elapsed().as_nanos();
    if stage != froot::WriteStage::FileSynced || entries != count as u64 {
        return Err("froot did not finish and synchronize the full tree".into());
    }
    Ok(Measurement {
        elapsed_ns,
        setup_ns,
        first_batch_ns: None,
        finish_ns: Some(elapsed_ns - finish_started),
        preparation_ns,
        reduction,
        peak: budget.snapshot().peak_bytes,
        requests: None,
        requested: None,
        fetched: None,
    })
}

fn proc_number(path: &str, key: &str) -> Result<u64, Box<dyn std::error::Error>> {
    let data = fs::read_to_string(path)?;
    let value = data
        .lines()
        .find_map(|line| line.strip_prefix(key))
        .and_then(|value| value.split_whitespace().next())
        .ok_or("missing Linux proc metric")?;
    Ok(value.parse()?)
}

fn storage() -> Result<(u64, u64), Box<dyn std::error::Error>> {
    Ok((
        proc_number("/proc/self/io", "read_bytes:")?,
        proc_number("/proc/self/io", "write_bytes:")?,
    ))
}

fn optional(value: Option<impl ToString>) -> String {
    value.map_or_else(|| "null".into(), |number| number.to_string())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = env::args();
    let _program = args.next();
    let operation = args.next().ok_or("expected read or write")?;
    let path = args.next().ok_or("expected output or input path")?;
    let count = args.next().ok_or("expected entry count")?.parse()?;
    let batch = args.next().ok_or("expected batch entries")?.parse()?;
    let level = args.next().ok_or("expected compression level")?.parse()?;
    let before = storage()?;
    let result = match operation.as_str() {
        "read" => read(Path::new(&path), count, batch)?,
        "write" => write(Path::new(&path), count, batch, level)?,
        _ => return Err("expected read or write".into()),
    };
    let after = storage()?;
    let rss = proc_number("/proc/self/status", "VmHWM:")?;
    println!(
        concat!(
            "{{\"elapsed_ns\":{},\"setup_ns\":{},\"first_batch_ns\":{},\"finish_ns\":{},",
            "\"input_preparation_ns\":{},\"rss_kib\":{},",
            "\"storage_read_bytes\":{},\"storage_write_bytes\":{},\"accounted_peak_bytes\":{},",
            "\"source_requests\":{},\"source_requested_bytes\":{},\"source_fetched_bytes\":{},",
            "\"reduction\":{{\"entries\":{},\"sum\":{},\"weighted_sum\":{}}}}}"
        ),
        result.elapsed_ns,
        result.setup_ns,
        optional(result.first_batch_ns),
        optional(result.finish_ns),
        optional(result.preparation_ns),
        rss,
        after.0.saturating_sub(before.0),
        after.1.saturating_sub(before.1),
        result.peak,
        optional(result.requests),
        optional(result.requested),
        optional(result.fetched),
        result.reduction.entries,
        result.reduction.sum,
        result.reduction.weighted_sum,
    );
    Ok(())
}
