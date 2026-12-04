use froot::io::{ByteSource, MemorySource};
use froot::{CancellationToken, ErrorKind, ParallelOptions, PreparedRead, ReadOptions, RootFile};
use std::{
    io,
    sync::{Condvar, Mutex},
    thread,
    time::Duration,
};

const EVENTS: &[u8] = include_bytes!("fixtures/ttree_i32/events.root");

#[derive(Default)]
struct ControlledSource {
    state: Mutex<Reads>,
    ready: Condvar,
}

#[derive(Default)]
struct Reads {
    gate: Option<(u64, u64)>,
    first_started: bool,
    second_done: bool,
    completed: Vec<u64>,
    threads: Vec<thread::ThreadId>,
    cancel_on_second: Option<CancellationToken>,
    corrupt: Option<u64>,
    fail: Option<u64>,
}

impl ByteSource for ControlledSource {
    fn len(&self) -> u64 {
        EVENTS.len() as u64
    }

    fn read_exact_at(&self, offset: u64, output: &mut [u8]) -> io::Result<()> {
        let mut state = self.state.lock().unwrap();
        if state.gate.is_some_and(|(first, _)| offset == first) {
            state.first_started = true;
            self.ready.notify_all();
            let (guard, timeout) = self
                .ready
                .wait_timeout_while(state, Duration::from_secs(3), |state| !state.second_done)
                .unwrap();
            if timeout.timed_out() {
                return Err(io::ErrorKind::TimedOut.into());
            }
            state = guard;
        } else if state.gate.is_some_and(|(_, second)| offset == second) {
            let (guard, timeout) = self
                .ready
                .wait_timeout_while(state, Duration::from_secs(3), |state| !state.first_started)
                .unwrap();
            if timeout.timed_out() {
                return Err(io::ErrorKind::TimedOut.into());
            }
            state = guard;
        }
        state.completed.push(offset);
        state.threads.push(thread::current().id());
        if state.gate.is_some_and(|(_, second)| offset == second) {
            state.second_done = true;
            if let Some(cancellation) = &state.cancel_on_second {
                cancellation.cancel();
            }
            self.ready.notify_all();
        }
        if state.fail == Some(offset) {
            return Err(io::ErrorKind::TimedOut.into());
        }
        MemorySource::new(EVENTS).read_exact_at(offset, output)?;
        if state.corrupt == Some(offset) {
            output[0] ^= 1;
        }
        Ok(())
    }
}

fn primitive_plan<S: ByteSource>(file: &RootFile<S>) -> PreparedRead<'_, S> {
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let field = tree.schema().field_named(b"value.I").unwrap().unwrap();
    tree.prepare(&field).unwrap()
}

fn fetch_order(
    file: &RootFile<ControlledSource>,
    plan: &PreparedRead<'_, ControlledSource>,
) -> Vec<u64> {
    file.source().state.lock().unwrap().completed.clear();
    plan.reader(0..19, 19, 100)
        .unwrap()
        .try_next_batch()
        .unwrap()
        .unwrap();
    std::mem::take(&mut file.source().state.lock().unwrap().completed)
}

#[test]
fn publishes_entries_in_order_even_when_the_second_basket_fetch_finishes_first() {
    let file = RootFile::from_source(
        ControlledSource::default(),
        ReadOptions::with_budget(1_000_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let field = tree.schema().field_named(b"value.I").unwrap().unwrap();
    let plan = tree.prepare(&field).unwrap();
    file.source().state.lock().unwrap().completed.clear();
    let mut serial = plan.reader(0..19, 19, 100).unwrap();
    let expected = serial.try_next_batch().unwrap().unwrap();
    let order = std::mem::take(&mut file.source().state.lock().unwrap().completed);
    assert!(order.len() >= 2);
    file.source().state.lock().unwrap().gate = Some((order[0], order[1]));

    let mut reader = plan
        .parallel_reader(0..19, 19, 100, ParallelOptions::new(2, 100_000).unwrap())
        .unwrap();
    let actual = reader.try_next_batch().unwrap().unwrap();
    assert_eq!(actual.entry_range(), 0..19);
    assert_eq!(
        actual.column(&field).unwrap().as_i32().unwrap(),
        expected.column(&field).unwrap().as_i32().unwrap()
    );
    assert_eq!(
        &file.source().state.lock().unwrap().completed[..2],
        &[order[1], order[0]]
    );
    assert!(reader.try_next_batch().unwrap().is_none());
}

#[test]
fn a_parallel_wave_reports_the_earliest_failure_and_releases_its_queue() {
    let file = RootFile::from_source(
        ControlledSource::default(),
        ReadOptions::with_budget(1_000_000).unwrap(),
    )
    .unwrap();
    let plan = primitive_plan(&file);
    let offsets = fetch_order(&file, &plan);
    {
        let mut state = file.source().state.lock().unwrap();
        state.gate = Some((offsets[0], offsets[1]));
        state.corrupt = Some(offsets[0]);
        state.fail = Some(offsets[1]);
    }
    let mut reader = plan
        .parallel_reader(0..19, 19, 100, ParallelOptions::new(2, 100_000).unwrap())
        .unwrap();
    let retained = file.accounting().retained_bytes;
    let error = reader.try_next_batch().err().unwrap();
    assert_eq!(error.kind, ErrorKind::Malformed);
    assert_eq!(reader.next_entry(), 0);
    assert_eq!(file.accounting().retained_bytes, retained);
    assert_eq!(
        file.source().state.lock().unwrap().completed,
        [offsets[1], offsets[0]]
    );
    assert!(reader.try_next_batch().unwrap().is_none());
}

#[test]
fn cancellation_during_a_wave_keeps_previous_batches_and_releases_unpublished_work() {
    let cancellation = CancellationToken::new();
    let file = RootFile::from_source(
        ControlledSource::default(),
        ReadOptions::with_budget(1_000_000)
            .unwrap()
            .with_cancellation(cancellation.clone()),
    )
    .unwrap();
    let plan = primitive_plan(&file);
    let offsets = fetch_order(&file, &plan);
    let previous = plan
        .reader(0..2, 2, 8)
        .unwrap()
        .try_next_batch()
        .unwrap()
        .unwrap();
    {
        let mut state = file.source().state.lock().unwrap();
        state.completed.clear();
        state.gate = Some((offsets[0], offsets[1]));
        state.cancel_on_second = Some(cancellation);
    }
    let mut reader = plan
        .parallel_reader(2..19, 17, 100, ParallelOptions::new(2, 100_000).unwrap())
        .unwrap();
    let retained = file.accounting().retained_bytes;
    assert_eq!(
        reader.try_next_batch().err().unwrap().kind,
        ErrorKind::Cancelled
    );
    assert_eq!(reader.next_entry(), 2);
    assert_eq!(file.accounting().retained_bytes, retained);
    assert_eq!(
        file.source().state.lock().unwrap().completed,
        [offsets[1], offsets[0]]
    );
    assert_eq!(
        previous.column(plan.field()).unwrap().as_i32().unwrap(),
        [0, -1]
    );
    assert!(reader.try_next_batch().unwrap().is_none());
}

#[test]
fn a_small_in_flight_byte_limit_uses_sequential_fetches() {
    let file = RootFile::from_source(
        ControlledSource::default(),
        ReadOptions::with_budget(1_000_000).unwrap(),
    )
    .unwrap();
    let plan = primitive_plan(&file);
    let offsets = fetch_order(&file, &plan);
    file.source().state.lock().unwrap().threads.clear();
    let mut reader = plan
        .parallel_reader(0..19, 19, 100, ParallelOptions::new(4, 1).unwrap())
        .unwrap();
    let batch = reader.try_next_batch().unwrap().unwrap();
    let state = file.source().state.lock().unwrap();
    assert_eq!(state.completed, offsets);
    assert!(
        state
            .threads
            .iter()
            .all(|&thread| thread == std::thread::current().id())
    );
    assert_eq!(batch.entry_range(), 0..19);
}

#[test]
fn owner_pressure_blocks_fetches_and_retry_starts_at_the_same_entry() {
    let file = RootFile::from_source(
        ControlledSource::default(),
        ReadOptions::with_budget(1_000_000).unwrap(),
    )
    .unwrap();
    let plan = primitive_plan(&file);
    let previous = plan
        .reader(0..2, 2, 8)
        .unwrap()
        .try_next_batch()
        .unwrap()
        .unwrap();
    let mut reader = plan
        .parallel_reader(2..19, 17, 100, ParallelOptions::new(2, 100_000).unwrap())
        .unwrap();
    let budget = file.memory_budget();
    let before = budget.snapshot();
    budget.set_limit(before.retained_bytes).unwrap();
    file.source().state.lock().unwrap().completed.clear();

    assert_eq!(
        reader.try_next_batch().err().unwrap().kind,
        ErrorKind::ResourceLimit
    );
    assert_eq!(reader.next_entry(), 2);
    assert!(file.source().state.lock().unwrap().completed.is_empty());
    assert_eq!(budget.snapshot().retained_bytes, before.retained_bytes);

    budget.set_limit(before.limit_bytes).unwrap();
    let recovered = reader.try_next_batch().unwrap().unwrap();
    assert_eq!(recovered.entry_range(), 2..19);
    assert_eq!(
        previous.column(plan.field()).unwrap().as_i32().unwrap(),
        [0, -1]
    );
}

#[test]
fn parallel_compression_requests_require_zlib_before_any_output() {
    let options = froot::WriteOptions::new(100_000, 2)
        .unwrap()
        .with_parallel_compression(ParallelOptions::new(2, 100_000).unwrap());
    let error = froot::FileWriter::new(std::io::Cursor::new(Vec::new()), b"events", b"x", options)
        .err()
        .unwrap();
    assert_eq!(error.error.kind, ErrorKind::Unsupported);
    assert_eq!(error.progress.stage, froot::WriteStage::Untouched);
    assert!(error.destination.into_inner().is_empty());
}

#[test]
fn a_sequential_decoder_plan_has_no_parallel_fetch_route() {
    let file = RootFile::from_source(
        MemorySource::new(include_bytes!("fixtures/ttree_projection/events.root").as_slice()),
        ReadOptions::with_budget(1_000_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    let plan = tree
        .prepare(&tree.schema().field_named(b"p4").unwrap().unwrap())
        .unwrap();
    assert!(
        plan.reader(0..1, 1, 512)
            .unwrap()
            .try_next_batch()
            .unwrap()
            .is_some()
    );
    let error = plan
        .parallel_reader(0..1, 1, 512, ParallelOptions::new(2, 100_000).unwrap())
        .err()
        .unwrap();
    assert_eq!(error.kind, ErrorKind::Unsupported);
}

#[cfg(feature = "zlib")]
#[test]
fn parallel_compression_keeps_emission_on_the_caller_and_preserves_the_file() {
    use froot::{FileWriter, WriteCompression, WriteOptions};
    use std::{
        io::{Cursor, Seek, SeekFrom, Write},
        rc::Rc,
        thread,
    };

    struct LocalDestination {
        cursor: Cursor<Vec<u8>>,
        caller: Rc<thread::ThreadId>,
    }
    impl Write for LocalDestination {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            assert_eq!(*self.caller, thread::current().id());
            self.cursor.write(bytes)
        }
        fn flush(&mut self) -> io::Result<()> {
            assert_eq!(*self.caller, thread::current().id());
            self.cursor.flush()
        }
    }
    impl Seek for LocalDestination {
        fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
            assert_eq!(*self.caller, thread::current().id());
            self.cursor.seek(position)
        }
    }

    let values = vec![42; 40_000];
    let write = |parallel, limit| {
        let options = WriteOptions::new(limit, values.len())
            .unwrap()
            .with_compression(WriteCompression::Zlib { level: 4 });
        let options = match parallel {
            Some(options_limit) => options.with_parallel_compression(options_limit),
            None => options,
        };
        let mut writer = FileWriter::new(
            LocalDestination {
                cursor: Cursor::new(Vec::new()),
                caller: Rc::new(thread::current().id()),
            },
            b"events",
            b"value.I",
            options,
        )
        .unwrap();
        writer.append(&values).unwrap();
        let peak = writer.accounting().peak_bytes;
        let bytes = writer.finish().unwrap().destination.cursor.into_inner();
        (bytes, peak)
    };
    let options = ParallelOptions::new(2, 3_000_000).unwrap();
    let (serial, serial_peak) = write(None, 12_000_000);
    let (parallel, parallel_peak) = write(Some(options), 12_000_000);
    assert_eq!(parallel, serial);
    assert!(parallel_peak > serial_peak + 2_000_000);
    let (under_pressure, constrained_peak) = write(Some(options), 3_000_000);
    assert_eq!(under_pressure, serial);
    assert_eq!(constrained_peak, serial_peak);

    let file = RootFile::from_source(
        MemorySource::new(parallel),
        ReadOptions::with_budget(2_000_000).unwrap(),
    )
    .unwrap();
    let keys = file.key_catalog();
    let tree = file
        .open_tree(&keys.key_latest(b"events").unwrap().unwrap())
        .unwrap();
    assert_eq!(tree.entries(), values.len() as u64);
    let field = tree.schema().field_named(b"value.I").unwrap().unwrap();
    let plan = tree.prepare(&field).unwrap();
    let mut reader = plan
        .reader(0..tree.entries(), values.len(), values.len() * 4)
        .unwrap();
    let batch = reader.try_next_batch().unwrap().unwrap();
    assert_eq!(batch.column(&field).unwrap().as_i32().unwrap(), values);
}
