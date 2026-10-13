// THROWAWAY PROTOTYPE. Single-threaded audit instrumentation, not runtime code.
use flate2::{Compress, Compression, Decompress, FlushCompress, FlushDecompress, Status};
use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    ffi::c_void,
    fs::File,
    io::{Read, Write},
    path::Path,
    ptr,
    rc::Rc,
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
};
type Result<T> = std::result::Result<T, &'static str>;
const ENC: usize = 1024 * 1024;
const DEC: usize = 256 * 1024;

// Observe requested Rust layouts only during miniz operations; attribution
// survives scope changes. Evidence instrumentation, not a production allocator.
static OBSERVE: AtomicBool = AtomicBool::new(false);
static RUST_LIVE: AtomicUsize = AtomicUsize::new(0);
static RUST_PEAK: AtomicUsize = AtomicUsize::new(0);
struct Observer;
fn full_layout(l: Layout) -> (Layout, usize) {
    Layout::new::<[usize; 2]>().extend(l).unwrap()
}
unsafe impl GlobalAlloc for Observer {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let (full, offset) = full_layout(l);
        let p = unsafe { System.alloc(full) };
        if p.is_null() {
            return p;
        }
        let tracked = OBSERVE.load(Ordering::Relaxed);
        unsafe {
            p.cast::<[usize; 2]>().write([l.size(), tracked as usize]);
        }
        if tracked {
            let live = RUST_LIVE.fetch_add(l.size(), Ordering::Relaxed) + l.size();
            RUST_PEAK.fetch_max(live, Ordering::Relaxed);
        }
        unsafe { p.add(offset) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        let (full, offset) = full_layout(l);
        let base = unsafe { p.sub(offset) };
        let [bytes, tracked] = unsafe { base.cast::<[usize; 2]>().read() };
        if tracked != 0 {
            RUST_LIVE.fetch_sub(bytes, Ordering::Relaxed);
        }
        unsafe {
            System.dealloc(base, full);
        }
    }
}
#[global_allocator]
static ALLOC: Observer = Observer;
fn observe<T>(f: impl FnOnce() -> T, bound: usize) -> Result<(T, usize)> {
    if RUST_LIVE.load(Ordering::Relaxed) != 0 {
        return Err("observer has retained allocations");
    }
    RUST_PEAK.store(0, Ordering::Relaxed);
    OBSERVE.store(true, Ordering::Relaxed);
    let answer = f();
    OBSERVE.store(false, Ordering::Relaxed);
    let peak = RUST_PEAK.load(Ordering::Relaxed);
    if RUST_LIVE.load(Ordering::Relaxed) != 0 {
        return Err("miniz allocations leaked");
    }
    if peak > bound {
        return Err("audited miniz reservation exceeded");
    }
    Ok((answer, peak))
}

#[derive(Default)]
struct Budget {
    limit: usize,
    live: Cell<usize>,
    peak: Cell<usize>,
    native: Cell<usize>,
    native_peak: Cell<usize>,
    calls: Cell<usize>,
    denied: Cell<usize>,
}
impl Budget {
    fn new(limit: usize) -> Rc<Self> {
        Rc::new(Self {
            limit,
            ..Default::default()
        })
    }
    fn take(&self, n: usize) -> bool {
        let Some(next) = self.live.get().checked_add(n) else {
            return false;
        };
        if next > self.limit {
            return false;
        }
        self.live.set(next);
        self.peak.set(self.peak.get().max(next));
        true
    }
    fn give(&self, n: usize) {
        self.live.set(self.live.get() - n);
    }
    fn charge(self: &Rc<Self>, n: usize) -> Result<Charge> {
        if !self.take(n) {
            return Err("budget admission refused");
        }
        Ok(Charge {
            owner: self.clone(),
            bytes: n,
        })
    }
}
struct Charge {
    owner: Rc<Budget>,
    bytes: usize,
}
impl Drop for Charge {
    fn drop(&mut self) {
        self.owner.give(self.bytes);
    }
}
struct Bytes {
    data: Vec<u8>,
    _charge: Charge,
}
impl Bytes {
    fn new(b: &Rc<Budget>, n: usize) -> Result<Self> {
        let c = b.charge(n)?;
        let mut data = Vec::new();
        data.try_reserve_exact(n)
            .map_err(|_| "Rust allocation failure")?;
        if data.capacity() != n {
            return Err("unexpected Vec capacity");
        }
        data.resize(n, 0);
        Ok(Self { data, _charge: c })
    }
    fn load(b: &Rc<Budget>, path: &Path) -> Result<Self> {
        let mut f = File::open(path).map_err(|_| "fixture open failed")?;
        let n = usize::try_from(f.metadata().map_err(|_| "fixture metadata")?.len())
            .map_err(|_| "fixture extent")?;
        let mut out = Self::new(b, n)?;
        f.read_exact(&mut out.data)
            .map_err(|_| "fixture read failed")?;
        Ok(out)
    }
}

// Native requests admitted before System.alloc, with 16-byte alignment and
// prefix-owned charge until C calls free. Old and new allocations coexist.
const HEADER: usize = 16;
unsafe fn native_alloc(opaque: *mut c_void, n: usize) -> *mut c_void {
    let b = unsafe { &*opaque.cast::<Budget>() };
    let Some(size) = n.checked_add(HEADER) else {
        return ptr::null_mut();
    };
    let Ok(layout) = Layout::from_size_align(size, 16) else {
        return ptr::null_mut();
    };
    if !b.take(size) {
        b.denied.set(b.denied.get().saturating_add(1));
        return ptr::null_mut();
    }
    let p = unsafe { System.alloc(layout) };
    if p.is_null() {
        b.give(size);
        return ptr::null_mut();
    }
    unsafe {
        p.cast::<usize>().write(size);
    }
    b.calls.set(b.calls.get().saturating_add(1));
    b.native.set(b.native.get() + size);
    b.native_peak.set(b.native_peak.get().max(b.native.get()));
    unsafe { p.add(HEADER).cast() }
}
unsafe fn native_free(opaque: *mut c_void, p: *mut c_void) {
    if p.is_null() {
        return;
    }
    let b = unsafe { &*opaque.cast::<Budget>() };
    let base = unsafe { p.cast::<u8>().sub(HEADER) };
    let size = unsafe { base.cast::<usize>().read() };
    b.native.set(b.native.get() - size);
    b.give(size);
    unsafe {
        System.dealloc(base, Layout::from_size_align_unchecked(size, 16));
    }
}
unsafe extern "C" fn zalloc(o: *mut c_void, n: usize) -> *mut c_void {
    unsafe { native_alloc(o, n) }
}
unsafe extern "C" fn zfree(o: *mut c_void, p: *mut c_void) {
    unsafe {
        native_free(o, p);
    }
}
extern "C" fn xalloc(o: *mut c_void, n: usize, s: usize) -> *mut c_void {
    match n.checked_mul(s) {
        Some(size) => unsafe { native_alloc(o, size) },
        None => ptr::null_mut(),
    }
}
extern "C" fn xfree(o: *mut c_void, p: *mut c_void) {
    unsafe {
        native_free(o, p);
    }
}
struct ZCtx {
    raw: *mut zstd_sys::ZSTD_DCtx,
    _owner: Rc<Budget>,
}
impl ZCtx {
    fn new(b: &Rc<Budget>) -> Result<Self> {
        let mem = zstd_sys::ZSTD_customMem {
            customAlloc: Some(zalloc),
            customFree: Some(zfree),
            opaque: Rc::as_ptr(b) as *mut c_void,
        };
        let raw = unsafe { zstd_sys::ZSTD_createDCtx_advanced(mem) };
        if raw.is_null() {
            return Err("Zstd context allocation refused");
        }
        Ok(Self {
            raw,
            _owner: b.clone(),
        })
    }
    fn decode(&mut self, input: &[u8], output: &mut [u8]) -> Result<()> {
        zcheck(unsafe {
            zstd_sys::ZSTD_DCtx_reset(
                self.raw,
                zstd_sys::ZSTD_ResetDirective::ZSTD_reset_session_only,
            )
        })?;
        let log =
            (usize::BITS - (self._owner.limit.max(1) - 1).leading_zeros()).clamp(10, 31) as i32;
        zcheck(unsafe {
            zstd_sys::ZSTD_DCtx_setParameter(
                self.raw,
                zstd_sys::ZSTD_dParameter::ZSTD_d_windowLogMax,
                log,
            )
        })?;
        let exact =
            unsafe { zstd_sys::ZSTD_findFrameCompressedSize(input.as_ptr().cast(), input.len()) };
        zcheck(exact)?;
        if exact != input.len() {
            return Err("Zstd trailing data");
        }
        let mut source = zstd_sys::ZSTD_inBuffer {
            src: input.as_ptr().cast(),
            size: input.len(),
            pos: 0,
        };
        let mut extra = [0u8; 1];
        let mut produced = 0;
        loop {
            // Small slices force native history/workspace rather than benefiting
            // only from the complete caller output buffer optimization.
            let finishing = produced == output.len();
            let mut target = zstd_sys::ZSTD_outBuffer {
                dst: if finishing {
                    extra.as_mut_ptr().cast()
                } else {
                    unsafe { output.as_mut_ptr().add(produced).cast() }
                },
                size: if finishing {
                    1
                } else {
                    (output.len() - produced).min(1024)
                },
                pos: 0,
            };
            let before = source.pos;
            let remaining =
                unsafe { zstd_sys::ZSTD_decompressStream(self.raw, &mut target, &mut source) };
            zcheck(remaining)?;
            if finishing && target.pos != 0 {
                return Err("Zstd excess output");
            }
            produced += target.pos;
            if remaining == 0 {
                if source.pos != input.len() || produced != output.len() {
                    return Err("Zstd length mismatch");
                }
                return Ok(());
            }
            if before == source.pos && target.pos == 0 {
                return Err("Zstd stalled/truncated");
            }
        }
    }
}
impl Drop for ZCtx {
    fn drop(&mut self) {
        unsafe {
            zstd_sys::ZSTD_freeDCtx(self.raw);
        }
    }
}
fn zcheck(n: usize) -> Result<()> {
    if unsafe { zstd_sys::ZSTD_isError(n) } != 0 {
        Err("Zstd codec/window/allocation error")
    } else {
        Ok(())
    }
}
fn xdecode(b: &Rc<Budget>, input: &[u8], output: &mut [u8]) -> Result<()> {
    let _control = b.charge(
        std::mem::size_of::<lzma_sys::lzma_stream>()
            + std::mem::size_of::<lzma_sys::lzma_allocator>(),
    )?;
    let allocator = lzma_sys::lzma_allocator {
        alloc: Some(xalloc),
        free: Some(xfree),
        opaque: Rc::as_ptr(b) as *mut c_void,
    };
    let mut stream: lzma_sys::lzma_stream = unsafe { std::mem::zeroed() };
    stream.allocator = &allocator;
    let init = unsafe {
        lzma_sys::lzma_stream_decoder(
            &mut stream,
            b.limit as u64,
            lzma_sys::LZMA_TELL_UNSUPPORTED_CHECK,
        )
    };
    if init != lzma_sys::LZMA_OK {
        unsafe {
            lzma_sys::lzma_end(&mut stream);
        }
        return Err("XZ initialization refused");
    }
    stream.next_in = input.as_ptr();
    stream.avail_in = input.len();
    let mut extra = [0u8; 1];
    let answer = loop {
        let produced = stream.total_out as usize;
        stream.next_out = if produced == output.len() {
            extra.as_mut_ptr()
        } else {
            unsafe { output.as_mut_ptr().add(produced) }
        };
        stream.avail_out = if produced == output.len() {
            1
        } else {
            (output.len() - produced).min(1024)
        };
        let before = (stream.total_in, stream.total_out);
        let code = unsafe { lzma_sys::lzma_code(&mut stream, lzma_sys::LZMA_FINISH) };
        if stream.total_out > output.len() as u64 {
            break Err("XZ excess output");
        }
        if code == lzma_sys::LZMA_STREAM_END {
            break if stream.avail_in == 0 && stream.total_out == output.len() as u64 {
                Ok(())
            } else {
                Err("XZ length/trailing data")
            };
        }
        if code != lzma_sys::LZMA_OK {
            break Err("XZ integrity/memory/stream error");
        }
        if before == (stream.total_in, stream.total_out) {
            break Err("XZ stalled/truncated");
        }
    };
    unsafe {
        lzma_sys::lzma_end(&mut stream);
    }
    answer
}
fn inflate(d: &mut Decompress, input: &[u8], output: &mut [u8]) -> Result<()> {
    d.reset(true);
    let status = d
        .decompress(input, output, FlushDecompress::Finish)
        .map_err(|_| "zlib integrity error")?;
    let status = if status != Status::StreamEnd && d.total_out() == output.len() as u64 {
        let mut extra = [0; 1];
        d.decompress(
            &input[d.total_in() as usize..],
            &mut extra,
            FlushDecompress::Finish,
        )
        .map_err(|_| "zlib final integrity error")?
    } else {
        status
    };
    if status != Status::StreamEnd
        || d.total_in() != input.len() as u64
        || d.total_out() != output.len() as u64
    {
        return Err("zlib length/truncated/trailing data");
    }
    Ok(())
}
fn u24(s: &[u8]) -> usize {
    s[0] as usize | ((s[1] as usize) << 8) | ((s[2] as usize) << 16)
}
fn put24(dst: &mut [u8], n: usize) {
    dst.copy_from_slice(&(n as u32).to_le_bytes()[..3]);
}
fn blocks(
    input: &[u8],
    expected: usize,
    mut f: impl FnMut(&[u8; 2], u8, &[u8], std::ops::Range<usize>) -> Result<()>,
) -> Result<usize> {
    let (mut p, mut written, mut count) = (0usize, 0usize, 0usize);
    while p < input.len() {
        let h = input.get(p..p + 9).ok_or("short ROOT header")?;
        let n = u24(&h[3..6]);
        let size = u24(&h[6..9]);
        let end = p
            .checked_add(9)
            .and_then(|v| v.checked_add(n))
            .ok_or("ROOT extent overflow")?;
        let outend = written.checked_add(size).ok_or("ROOT output overflow")?;
        if size == 0 || outend > expected {
            return Err("ROOT output declaration mismatch");
        }
        let body = input.get(p + 9..end).ok_or("short ROOT body")?;
        f(&[h[0], h[1]], h[2], body, written..outend)?;
        p = end;
        written = outend;
        count += 1;
    }
    if written != expected {
        return Err("ROOT total output mismatch");
    }
    Ok(count)
}
fn decode(b: &Rc<Budget>, kind: &str, input: &[u8], size: usize) -> Result<(Bytes, usize, usize)> {
    let mut out = Bytes::new(b, size)?;
    if kind == "raw" {
        if input.len() != size {
            return Err("raw length");
        }
        out.data.copy_from_slice(input);
        return Ok((out, 1, 0));
    }
    let mut rust_peak = 0;
    let count = match kind {
        "zlib" => {
            if std::mem::size_of::<miniz_oxide::inflate::stream::InflateState>() > DEC {
                return Err("pinned InflateState size guard");
            }
            let _reservation = b.charge(DEC)?;
            let (answer, peak) = observe(
                || {
                    let mut d = Decompress::new(true);
                    blocks(input, size, |tag, method, body, range| {
                        if tag != b"ZL" || method != 8 {
                            return Err("zlib ROOT method");
                        }
                        inflate(&mut d, body, &mut out.data[range])
                    })
                },
                DEC,
            )?;
            rust_peak = peak;
            answer?
        }
        "lz4" => blocks(input, size, |tag, method, body, range| {
            if tag != b"L4" || method != 1 || body.len() < 8 {
                return Err("LZ4 ROOT method");
            }
            let checksum = u64::from_be_bytes(body[..8].try_into().unwrap());
            if xxhash_rust::xxh64::xxh64(&body[8..], 0) != checksum {
                return Err("LZ4 checksum mismatch");
            }
            let n = lz4_flex::block::decompress_into(&body[8..], &mut out.data[range.clone()])
                .map_err(|_| "LZ4 body invalid")?;
            if n != range.len() {
                return Err("LZ4 output mismatch");
            }
            Ok(())
        })?,
        "zstd" => {
            let _control = b.charge(std::mem::size_of::<ZCtx>())?;
            let mut ctx = ZCtx::new(b)?;
            blocks(input, size, |tag, method, body, range| {
                if tag != b"ZS" || method != 1 {
                    return Err("Zstd ROOT method");
                }
                ctx.decode(body, &mut out.data[range])
            })?
        }
        "xz" => blocks(input, size, |tag, method, body, range| {
            if tag != b"XZ" || method != 0 {
                return Err("XZ ROOT method");
            }
            xdecode(b, body, &mut out.data[range])
        })?,
        _ => return Err("unknown codec"),
    };
    Ok((out, count, rust_peak))
}
fn encode(b: &Rc<Budget>, input: &[u8]) -> Result<(Bytes, usize)> {
    if std::mem::size_of::<miniz_oxide::deflate::core::CompressorOxide>() > 128 * 1024 {
        return Err("pinned compressor size guard");
    }
    let chunks = input.len().div_ceil(32768);
    let mut out = Bytes::new(b, input.len() * 2 + chunks * 4096)?;
    let _reservation = b.charge(ENC)?;
    let (result, peak) = observe(
        || {
            let mut c = Compress::new(Compression::new(6), true);
            let mut p = 0;
            for chunk in input.chunks(32768) {
                c.reset();
                let status = c
                    .compress(chunk, &mut out.data[p + 9..], FlushCompress::Finish)
                    .map_err(|_| "zlib encoding error")?;
                if status != Status::StreamEnd || c.total_in() != chunk.len() as u64 {
                    return Err("zlib incomplete encode");
                }
                let packed = c.total_out() as usize;
                out.data[p..p + 3].copy_from_slice(&[b'Z', b'L', 8]);
                put24(&mut out.data[p + 3..p + 6], packed);
                put24(&mut out.data[p + 6..p + 9], chunk.len());
                p += 9 + packed;
            }
            Ok(p)
        },
        ENC,
    )?;
    out.data.truncate(result?);
    Ok((out, peak))
}
fn metrics(name: &str, b: &Budget, rust_peak: usize) {
    println!(
        "{name}: accounted_peak={} native_peak={} native_calls={} denied={} miniz_peak={} live={}",
        b.peak.get(),
        b.native_peak.get(),
        b.calls.get(),
        b.denied.get(),
        rust_peak,
        b.live.get()
    );
}
fn extra_fixtures(dir: &Path) -> Result<()> {
    // Caller fixture production, not a Zstd writer compatibility claim.
    let source = std::fs::read(dir.join("repeated.raw")).map_err(|_| "extra source")?;
    let ctx = unsafe { zstd_sys::ZSTD_createCCtx() };
    if ctx.is_null() {
        return Err("fixture context");
    }
    zcheck(unsafe {
        zstd_sys::ZSTD_CCtx_setParameter(ctx, zstd_sys::ZSTD_cParameter::ZSTD_c_checksumFlag, 1)
    })?;
    zcheck(unsafe {
        zstd_sys::ZSTD_CCtx_setParameter(ctx, zstd_sys::ZSTD_cParameter::ZSTD_c_contentSizeFlag, 0)
    })?;
    let mut body = vec![0; unsafe { zstd_sys::ZSTD_compressBound(source.len()) }];
    let n = unsafe {
        zstd_sys::ZSTD_compress2(
            ctx,
            body.as_mut_ptr().cast(),
            body.len(),
            source.as_ptr().cast(),
            source.len(),
        )
    };
    unsafe {
        zstd_sys::ZSTD_freeCCtx(ctx);
    };
    zcheck(n)?;
    body.truncate(n);
    if body[4] & 0x20 != 0 || body[4] & 4 == 0 {
        return Err("fixture Zstd frame flags");
    }
    let mut framed = vec![0; 9 + n];
    framed[..3].copy_from_slice(&[b'Z', b'S', 1]);
    put24(&mut framed[3..6], n);
    put24(&mut framed[6..9], source.len());
    framed[9..].copy_from_slice(&body);
    std::fs::write(dir.join("checksummed.zstd"), &framed).map_err(|_| "fixture write")?;
    // Non-single-segment window descriptor: exponent17 =>128MiB. Header
    // has no CRC; frame's content checksum remains valid. ROOT checks it below.
    framed[9 + 5] = 17 << 3;
    std::fs::write(dir.join("large-window.zstd"), &framed).map_err(|_| "fixture write")?;
    let mut xz = std::fs::read(dir.join("repeated.xz")).map_err(|_| "XZ fixture")?;
    let mut p = 0;
    while p < xz.len() {
        let packed = u24(&xz[p + 3..p + 6]);
        let start = p + 9 + 12;
        if xz[start..start + 4] != [2, 0, 0x21, 1] {
            return Err("unexpected XZ filter header");
        }
        xz[start + 4] = 28; // LZMA2 dictionary64MiB, stream data/values unchanged.
        let crc = unsafe { lzma_sys::lzma_crc32(xz[start..start + 8].as_ptr(), 8, 0) };
        xz[start + 8..start + 12].copy_from_slice(&crc.to_le_bytes());
        p += 9 + packed;
    }
    std::fs::write(dir.join("large-dictionary.xz"), &xz).map_err(|_| "fixture write")?;
    for (name, kind, limit) in [
        ("checksummed.zstd", "zstd", 32 * 1024 * 1024),
        ("large-window.zstd", "zstd", 256 * 1024 * 1024),
        ("large-dictionary.xz", "xz", 96 * 1024 * 1024),
    ] {
        let b = Budget::new(limit);
        let input = Bytes::load(&b, &dir.join(name))?;
        let (out, _, _) = decode(&b, kind, &input.data, source.len())?;
        if out.data != source {
            return Err("extra fixture values");
        }
        drop(out);
        drop(input);
        metrics(name, &b, 0);
        if b.live.get() != 0 {
            return Err("extra cleanup");
        }
    }
    for (name, kind) in [("large-window.zstd", "zstd"), ("large-dictionary.xz", "xz")] {
        let b = Budget::new(32 * 1024 * 1024);
        let input = Bytes::load(&b, &dir.join(name))?;
        if decode(&b, kind, &input.data, source.len()).is_ok() {
            return Err("large declaration unexpectedly fit");
        }
        drop(input);
        metrics(&format!("refused/{name}"), &b, 0);
        if b.live.get() != 0 {
            return Err("large refusal cleanup");
        }
    }
    let b = Budget::new(256 * 1024 * 1024);
    let first = Bytes::load(&b, &dir.join("repeated.zstd"))?;
    let larger = Bytes::load(&b, &dir.join("large-window.zstd"))?;
    let good = Bytes::load(&b, &dir.join("checksummed.zstd"))?;
    let mut out = Bytes::new(&b, source.len())?;
    let _control = b.charge(std::mem::size_of::<ZCtx>())?;
    let mut ctx = ZCtx::new(&b)?;
    let n = u24(&first.data[3..6]);
    ctx.decode(&first.data[9..9 + n], &mut out.data[..32768])?;
    ctx.decode(&larger.data[9..], &mut out.data)?;
    // Reuse after actual native workspace growth and after a checksum error.
    let mut bad = Bytes::new(&b, good.data.len())?;
    bad.data.copy_from_slice(&good.data);
    let last = bad.data.len() - 1;
    bad.data[last] ^= 1;
    if ctx.decode(&bad.data[9..], &mut out.data).is_ok() {
        return Err("reuse corrupt checksum accepted");
    }
    ctx.decode(&good.data[9..], &mut out.data)?;
    if out.data != source {
        return Err("reuse values");
    }
    drop(ctx);
    drop(_control);
    drop(out);
    drop(bad);
    drop(first);
    drop(larger);
    drop(good);
    metrics("Zstd-growth-error-reset-reuse", &b, 0);
    if b.live.get() != 0 {
        return Err("reuse cleanup");
    }
    let mut data = std::fs::read(dir.join("checksummed.zstd")).map_err(|_| "checksum fixture")?;
    let last = data.len() - 1;
    data[last] ^= 1;
    let b = Budget::new(32 * 1024 * 1024);
    let c = b.charge(data.capacity())?;
    if decode(&b, "zstd", &data, source.len()).is_ok() {
        return Err("corrupt Zstd checksum accepted");
    }
    drop(c);
    drop(data);
    if b.live.get() != 0 {
        return Err("checksum cleanup");
    }
    println!("Zstd explicit frame-checksum corruption rejected; cleanup=0");
    Ok(())
}
fn rejection(dir: &Path, kind: &str, label: &str, mutate: impl FnOnce(&mut Vec<u8>)) -> Result<()> {
    // Mutated caller fixture creation is outside the admitted codec operation.
    let mut data =
        std::fs::read(dir.join(format!("repeated.{kind}"))).map_err(|_| "mutation fixture")?;
    mutate(&mut data);
    let b = Budget::new(32 * 1024 * 1024);
    let charge = b.charge(data.capacity())?;
    let result = decode(&b, kind, &data, 131072);
    if result.is_ok() {
        return Err("negative case unexpectedly accepted");
    }
    drop(result);
    drop(charge);
    drop(data);
    if b.live.get() != 0 || b.native.get() != 0 {
        return Err("negative case leaked");
    }
    println!("rejected {kind}/{label}; cleanup=0");
    Ok(())
}
fn run(dir: &Path) -> Result<()> {
    println!("THROWAWAY compression/workspace probe; no runtime crate implementation");
    println!(
        "libzstd={} liblzma={}",
        unsafe { zstd_sys::ZSTD_versionNumber() },
        unsafe { lzma_sys::lzma_version_number() }
    );
    for name in ["repeated", "mixed", "noise"] {
        for kind in ["raw", "zlib", "lz4", "zstd", "xz"] {
            let path = dir.join(format!("{name}.{kind}"));
            if !path.exists() {
                continue;
            }
            let expected =
                std::fs::read(dir.join(format!("{name}.raw"))).map_err(|_| "oracle fixture")?;
            let b = Budget::new(32 * 1024 * 1024);
            let input = Bytes::load(&b, &path)?;
            let (out, count, rust_peak) = decode(&b, kind, &input.data, expected.len())?;
            if out.data != expected {
                return Err("ROOT producer payload mismatch");
            }
            drop(input);
            if b.live.get() != out.data.capacity() {
                return Err("retained output charge mismatch");
            }
            println!(
                "decoded {name}/{kind}: blocks={count} exact={}",
                out.data.len()
            );
            drop(out);
            metrics(&format!("{name}/{kind}"), &b, rust_peak);
            if b.live.get() != 0 || b.native.get() != 0 {
                return Err("successful case leaked");
            }
        }
    }
    for kind in ["zlib", "lz4", "zstd", "xz"] {
        rejection(dir, kind, "truncated", |v| {
            v.pop();
        })?;
        rejection(dir, kind, "wrong-output-length", |v| {
            let n = u24(&v[6..9]);
            put24(&mut v[6..9], n - 1);
        })?;
        rejection(dir, kind, "wrong-method", |v| {
            v[2] ^= 0xff;
        })?;
        rejection(dir, kind, "corrupted-tail/checksum", |v| {
            let last = 9 + u24(&v[3..6]) - 1;
            v[last] ^= 0x80;
        })?;
        rejection(dir, kind, "trailing-body-byte", |v| {
            let n = u24(&v[3..6]);
            v.insert(9 + n, 0xcc);
            put24(&mut v[3..6], n + 1);
        })?;
        if kind == "lz4" {
            rejection(dir, kind, "malformed-tail-with-valid-checksum", |v| {
                let n = u24(&v[3..6]);
                v.insert(9 + n, 0xff);
                put24(&mut v[3..6], n + 1);
                let hash = xxhash_rust::xxh64::xxh64(&v[17..9 + n + 1], 0);
                v[9..17].copy_from_slice(&hash.to_be_bytes());
            })?;
        }
        let b = Budget::new(160000);
        let input = Bytes::load(&b, &dir.join(format!("repeated.{kind}")))?;
        let answer = decode(&b, kind, &input.data, 131072);
        if kind != "lz4" && answer.is_ok() {
            return Err("tight codec workspace unexpectedly fit");
        }
        drop(answer);
        drop(input);
        metrics(&format!("tight/{kind}"), &b, 0);
        if b.live.get() != 0 || b.native.get() != 0 {
            return Err("tight cleanup failed");
        }
    }
    let b = Budget::new(4 * 1024 * 1024);
    let input = Bytes::load(&b, &dir.join("repeated.raw"))?;
    let (encoded, peak) = encode(&b, &input.data)?;
    let (decoded, _, _) = decode(&b, "zlib", &encoded.data, input.data.len())?;
    if decoded.data != input.data {
        return Err("Rust zlib output mismatch");
    }
    File::create(dir.join("rust.zlib"))
        .and_then(|mut f| f.write_all(&encoded.data))
        .map_err(|_| "zlib output write")?;
    drop(decoded);
    drop(encoded);
    drop(input);
    metrics("Rust-zlib-writer", &b, peak);
    if b.live.get() != 0 {
        return Err("encoder cleanup failed");
    }
    let b = Budget::new(410000);
    let input = Bytes::load(&b, &dir.join("repeated.zlib"))?;
    let (retained, _, _) = decode(&b, "zlib", &input.data, 131072)?;
    if decode(&b, "zlib", &input.data, 131072).is_ok() {
        return Err("retained pressure missing");
    }
    let independent = Budget::new(410000);
    drop(decode(&independent, "zlib", &input.data, 131072)?);
    if independent.live.get() != 0 {
        return Err("independent scope leak");
    }
    drop(retained);
    drop(decode(&b, "zlib", &input.data, 131072)?);
    drop(input);
    if b.live.get() != 0 {
        return Err("retry scope leak");
    }
    println!("retained pressure: refusal, independent scope, drop, retry all observed");
    let owner = Budget::new(410000);
    let input = Bytes::load(&owner, &dir.join("repeated.zlib"))?;
    let (retained, _, _) = decode(&owner, "zlib", &input.data, 131072)?;
    drop(input);
    let weak = Rc::downgrade(&owner);
    drop(owner);
    let kept = weak.upgrade().ok_or("retained controller lost")?;
    if kept.live.get() != 131072 {
        return Err("retained charge lost with owner");
    }
    drop(retained);
    if kept.live.get() != 0 {
        return Err("retained charge release");
    }
    drop(kept);
    if weak.upgrade().is_some() {
        return Err("accounting controller leaked");
    }
    println!("retained storage outlives original owner; last release drops controller");
    if xxhash_rust::xxh64::xxh64(b"", 0) != 0xef46db3751d8e999
        || xxhash_rust::xxh3::xxh3_64(b"") != 0x2d06800538d394c2
    {
        return Err("hash vectors");
    }
    println!("hash vectors: XXH64 and XXH3-64 exact");
    Ok(())
}
fn main() {
    let dir = std::env::args().nth(1).unwrap_or_else(|| "fixtures".into());
    if let Err(e) = run(Path::new(&dir)).and_then(|_| extra_fixtures(Path::new(&dir))) {
        eprintln!("PROBE FAILED: {e}");
        std::process::exit(1);
    }
}
