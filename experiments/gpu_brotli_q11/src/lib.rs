//! Experiment G2: rust-brotli 9.1.5's quality 11 (vendor/brotli, as manchego runs it) ported to CUDA.
//! One GPU thread encodes one page; the batch API returns a valid Brotli stream per page, or None
//! where the page must be done on the CPU (an arena or table limit was hit).

use cudarc::driver::{CudaContext, CudaFunction, CudaModule, CudaSlice, CudaStream, DeviceRepr, LaunchConfig, PushKernelArg};
use std::sync::Arc;

static CUBIN: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/g2.cubin"));

/// Values below this have FastLog2 tabled from the CPU encoder's own function.
const LOG2_N: usize = 1 << 20;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Generic,
    Font,
}

/// The encoder setting (manchego's `Encoder`; p3_1000 is the default).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct JobParams {
    pub zopfli_passes: u32,
    pub zopfli_candidates: u32,
    pub refine_iterations: u32,
    pub splitter_rounds: u32,
    pub splitter_seed: u32,
    pub lgwin: u32,
}
unsafe impl DeviceRepr for JobParams {}

impl Default for JobParams {
    fn default() -> Self {
        JobParams { zopfli_passes: 3, zopfli_candidates: 5, refine_iterations: 1000, splitter_rounds: 3, splitter_seed: 7, lgwin: 16 }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct TablesHost {
    size_bits_by_length: u64,
    offsets_by_length: u64,
    data: u64,
    buckets: u64,
    words: u64,
    log2: u64,
    log2u16: u64,
    log2_n: u32,
    _pad: u32,
}

pub struct Gpu {
    pub ctx: Arc<CudaContext>,
    pub stream: Arc<CudaStream>,
    _module: Arc<CudaModule>,
    func: CudaFunction,
    _tables: Vec<CudaSlice<u8>>,
    /// Bytes of scratch a page gets: `arena_base + arena_per_byte * len` (a page that needs more
    /// is flagged and left to the CPU).
    pub arena_base: usize,
    pub arena_per_byte: usize,
    /// Device bytes one launch may use for arenas and outputs.
    pub launch_budget: usize,
}

/// What a batch gave for one page.
pub struct Out {
    pub stream: Option<Vec<u8>>,
    pub err: u32,
    /// [0] arena bytes at the peak; [1..] clock64 at the stage boundaries: 1 start, 7 hasher
    /// ready, 2 matches found, 3 Zopfli passes done, 4 metablock built, 5 stream written.
    pub stats: [u64; 8],
}

fn env_or(k: &str, d: usize) -> usize {
    std::env::var(k).ok().and_then(|s| s.parse().ok()).unwrap_or(d)
}

fn as_bytes<T>(v: &[T]) -> &[u8] {
    unsafe { std::slice::from_raw_parts(v.as_ptr() as *const u8, std::mem::size_of_val(v)) }
}

impl Gpu {
    pub fn new() -> Result<Gpu, Box<dyn std::error::Error>> {
        let ctx = CudaContext::new(0)?;
        let stream = ctx.default_stream();
        let module = ctx.load_module(cudarc::nvrtc::Ptx::from_binary(CUBIN.to_vec()))?;
        let func = module.load_function("g2_encode")?;
        // The deep call chains keep big local arrays (Huffman tree writers): give each thread room.
        ctx.set_limit(cudarc::driver::sys::CUlimit::CU_LIMIT_STACK_SIZE, 32 * 1024)?;

        use brotli::enc::static_dict::kBrotliEncDictionary as D;
        use brotli::enc::static_dict_lut::{kStaticDictionaryBuckets, kStaticDictionaryWords};
        let log2: Vec<f32> = (0..LOG2_N as u64).map(brotli::enc::util::FastLog2).collect();
        let log2u16: Vec<f32> = (0..=u16::MAX).map(brotli::enc::util::FastLog2u16).collect();
        let mut keep = Vec::new();
        let mut up = |b: &[u8]| -> Result<u64, Box<dyn std::error::Error>> {
            let mut s = stream.alloc_zeros::<u8>(b.len().max(1))?;
            stream.memcpy_htod(b, &mut s)?;
            let p = {
                use cudarc::driver::DevicePtr;
                let (p, _g) = s.device_ptr(&stream);
                p
            };
            keep.push(s);
            Ok(p)
        };
        let t = TablesHost {
            size_bits_by_length: up(&D.size_bits_by_length[..])?,
            offsets_by_length: up(as_bytes(&D.offsets_by_length[..]))?,
            data: up(&D.data[..])?,
            buckets: up(as_bytes(&kStaticDictionaryBuckets[..]))?,
            words: up(as_bytes(&kStaticDictionaryWords[..]))?,
            log2: up(as_bytes(&log2))?,
            log2u16: up(as_bytes(&log2u16))?,
            log2_n: LOG2_N as u32,
            _pad: 0,
        };
        let set = |name: &str, b: &[u8]| -> Result<(), Box<dyn std::error::Error>> {
            let mut g = module.get_global(name, &stream)?;
            assert_eq!(g.len(), b.len(), "{name}: size");
            stream.memcpy_htod(b, &mut g)?;
            Ok(())
        };
        set("g_tables", as_bytes(std::slice::from_ref(&t)))?;
        set("g_utf8_ctx", &brotli::enc::constants::kUTF8ContextLookup[..])?;
        set("g_signed3_ctx", &brotli::enc::constants::kSigned3BitContextLookup[..])?;
        stream.synchronize()?;
        let (free, _) = ctx.mem_get_info()?;
        Ok(Gpu { ctx, stream, _module: module, func, _tables: keep, arena_base: env_or("G2_ARENA_BASE", 768 << 10), arena_per_byte: env_or("G2_ARENA_PER_BYTE", 128), launch_budget: env_or("G2_BUDGET_MB", (free >> 20) * 6 / 10) << 20 })
    }

    fn arena_for(&self, len: usize) -> usize {
        (self.arena_base + self.arena_per_byte * len + 255) & !255
    }

    /// Device bytes a page takes in a launch.
    fn footprint(&self, len: usize) -> usize {
        self.arena_for(len) + 3 * len + 1100
    }

    /// Encodes the pages, as many per launch as `launch_budget` holds.
    pub fn compress(&self, pages: &[(&[u8], Mode)], p: JobParams) -> Result<Vec<Out>, Box<dyn std::error::Error>> {
        let mut outs = Vec::with_capacity(pages.len());
        let mut i = 0;
        while i < pages.len() {
            let (mut j, mut used) = (i, 0);
            while j < pages.len() && (j == i || used + self.footprint(pages[j].0.len()) <= self.launch_budget) {
                used += self.footprint(pages[j].0.len());
                j += 1;
            }
            outs.extend(self.compress_batch(&pages[i..j], p)?);
            i = j;
        }
        Ok(outs)
    }

    fn compress_batch(&self, pages: &[(&[u8], Mode)], p: JobParams) -> Result<Vec<Out>, Box<dyn std::error::Error>> {
        let n = pages.len();
        let mut input = Vec::new();
        let mut off = Vec::with_capacity(n);
        let mut len = Vec::with_capacity(n);
        let mut modes = Vec::with_capacity(n);
        let mut max_page = 0;
        for (d, m) in pages {
            assert!(d.len() < 1 << 24);
            off.push(input.len() as u64);
            len.push(d.len() as u32);
            modes.push(if *m == Mode::Font { 2u8 } else { 0u8 });
            input.extend_from_slice(d);
            max_page = max_page.max(d.len());
        }
        input.resize(input.len() + 64, 0);
        let out_stride = (2 * max_page + 1024) as u64;
        let s = &self.stream;
        let d_input = s.clone_htod(&input)?;
        let d_off = s.clone_htod(&off)?;
        let d_len = s.clone_htod(&len)?;
        let d_modes = s.clone_htod(&modes)?;
        let mut arena_off = Vec::with_capacity(n + 1);
        arena_off.push(0u64);
        for (d, _) in pages {
            arena_off.push(arena_off.last().unwrap() + self.arena_for(d.len()) as u64);
        }
        let d_arena_off = s.clone_htod(&arena_off)?;
        let mut d_arena = unsafe { s.alloc::<u8>(*arena_off.last().unwrap() as usize)? };
        let mut d_out = s.alloc_zeros::<u8>(out_stride as usize * n)?;
        let mut d_out_len = s.alloc_zeros::<u32>(n)?;
        let mut d_errs = s.alloc_zeros::<u32>(n)?;
        let mut d_stats = s.alloc_zeros::<u64>(8 * n)?;
        let threads = 32u32;
        let cfg = LaunchConfig { grid_dim: ((n as u32).div_ceil(threads), 1, 1), block_dim: (threads, 1, 1), shared_mem_bytes: 0 };
        let n_jobs = n as u32;
        let mut b = s.launch_builder(&self.func);
        b.arg(&d_input).arg(&d_off).arg(&d_len).arg(&d_modes).arg(&n_jobs).arg(&p).arg(&mut d_arena).arg(&d_arena_off).arg(&mut d_out).arg(&out_stride).arg(&mut d_out_len).arg(&mut d_errs).arg(&mut d_stats);
        unsafe { b.launch(cfg)? };
        let out = s.clone_dtoh(&d_out)?;
        let out_len = s.clone_dtoh(&d_out_len)?;
        let errs = s.clone_dtoh(&d_errs)?;
        let stats = s.clone_dtoh(&d_stats)?;
        Ok((0..n)
            .map(|i| {
                let o = i * out_stride as usize;
                let stream = (errs[i] == 0).then(|| out[o..o + out_len[i] as usize].to_vec());
                Out { stream, err: errs[i], stats: stats[8 * i..8 * i + 8].try_into().unwrap() }
            })
            .collect())
    }
}

/// rust-brotli quality 11 on the CPU, as manchego's `compress::stream_with` runs it (the same
/// encoder calls: an empty flush, then the data).
pub fn cpu(data: &[u8], mode: Mode, p: JobParams) -> Vec<u8> {
    use std::io::Write;
    let mut q = brotli::enc::BrotliEncoderParams::default();
    q.quality = 11;
    q.lgwin = p.lgwin as i32;
    q.lgblock = 0;
    q.zopfli_passes = p.zopfli_passes as _;
    q.zopfli_candidates = p.zopfli_candidates as _;
    q.refine_iterations = p.refine_iterations as _;
    q.splitter_rounds = p.splitter_rounds as _;
    q.splitter_seed = p.splitter_seed as _;
    q.mode = match mode {
        Mode::Font => brotli::enc::backward_references::BrotliEncoderMode::BROTLI_MODE_FONT,
        Mode::Generic => brotli::enc::backward_references::BrotliEncoderMode::BROTLI_MODE_GENERIC,
    };
    let mut w = brotli::CompressorWriter::with_params(Vec::new(), 4096, &q);
    w.flush().unwrap();
    w.write_all(data).unwrap();
    w.into_inner()
}

/// Decodes a Brotli stream.
pub fn decode(s: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    brotli_decompressor::BrotliDecompress(&mut std::io::Cursor::new(s), &mut out).map_err(|e| e.to_string())?;
    Ok(out)
}

/// The snapshot pages in the repository's tests/snapshots (the first line, a size, dropped).
pub fn snapshot_pages() -> Vec<(String, Vec<u8>)> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/snapshots");
    let mut v: Vec<_> = std::fs::read_dir(&dir)
        .expect("tests/snapshots")
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "html"))
        .collect();
    v.sort();
    v.into_iter()
        .map(|p| {
            let b = std::fs::read(&p).unwrap();
            let nl = b.iter().position(|&c| c == b'\n').map_or(0, |i| i + 1);
            (p.file_stem().unwrap().to_string_lossy().into_owned(), b[nl..].to_vec())
        })
        .collect()
}

/// A small deterministic generator (xorshift64*).
pub struct Rng(pub u64);
impl Rng {
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    pub fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

/// A random small edit, like the search's candidates (as experiments/gpu_brotli makes them).
pub fn edit(page: &[u8], r: &mut Rng) -> Vec<u8> {
    let mut p = page.to_vec();
    let n = p.len();
    match r.below(4) {
        0 => {
            let i = r.below(n);
            p[i] = page[r.below(n)];
        }
        1 => {
            let i = r.below(n - 8);
            let k = 1 + r.below(6);
            p.drain(i..i + k);
        }
        2 => {
            let i = r.below(n);
            let j = r.below(n - 8);
            let k = 1 + r.below(8);
            let ins: Vec<u8> = page[j..j + k].to_vec();
            p.splice(i..i, ins);
        }
        _ => {
            let a = r.below(n - 40);
            let k = 2 + r.below(18);
            let (x, y) = (page[a..a + k].to_vec(), page[a + k..a + 2 * k].to_vec());
            p[a..a + k].copy_from_slice(&y);
            p[a + k..a + 2 * k].copy_from_slice(&x);
        }
    }
    p
}

/// The snapshot pages and `extra` random edits of them.
pub fn test_pages(extra: usize, seed: u64) -> Vec<Vec<u8>> {
    let base: Vec<Vec<u8>> = snapshot_pages().into_iter().map(|(_, p)| p).collect();
    let mut r = Rng(seed | 1);
    let mut v = base.clone();
    for k in 0..extra {
        let b = &base[k % base.len()];
        let mut p = edit(b, &mut r);
        if r.below(2) == 0 {
            p = edit(&p, &mut r);
        }
        v.push(p);
    }
    v
}
