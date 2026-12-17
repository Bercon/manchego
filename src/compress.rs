//! The page as a Brotli stream (rust-brotli, quality 11, window 16 bits, both encoder modes, the
//! smaller wins) behind a cmd / PowerShell bootstrap hidden in the stream's leading metadata block:
//! the empty block (byte 0x0C) becomes ',' + c + 2 * c + 1 bytes of command line. The layout, the
//! scripts' history and the cuts in them: docs/BOOTSTRAP.md.

use crate::glsl::parse::Result;
use brotli::enc::backward_references::BrotliEncoderMode;
use brotli::enc::BrotliEncoderParams;
use std::io::Write;

pub const META: &str = ",f 2>nul&powershell($h=[Net.HttpListener]@{}).Prefixes.Add(($u='http://[::1]:9999/'));\
$h.Start();saps $u;($r=$h.GetContext().Response).Headers.Add('Content-Encoding:br');\
$r.Close((gc '%~f0' -En 3),1)&exit/b";
pub const META_IF: &str = ",if 1==1 powershell ($h=[Net.HttpListener]@{}).Prefixes.Add(($u='http://localhost:9999/'));\
$h.Start();start $u;($r=$h.GetContext().Response).AddHeader('Content-Encoding','br');\
$r.Close((gc '%~f0' -En 3),1)&exit/b";
pub const META_EXPLORER: &str = ",cd.&powershell($h=[Net.HttpListener]@{}).Prefixes.Add(($u='http://[::1]:9999/'));\
$h.Start();saps $u;($r=$h.GetContext().Response).Headers.Add('Content-Encoding:br');\
$r.Close((gc '%~f0' -En 3),1)&exit";

/// The default `.cmd` header: `cd.&` instead of `f 2>nul&` and `exit` instead of `exit/b`, 6 bytes
/// smaller. Double-clicked it works the same; started from a console it closes that console.
/// `output.bootstrap: cmd_safe` (`cmd_safe_if`) also writes `<name>_safe.cmd` with META (or META_IF).
pub const DEFAULT: &str = META_EXPLORER;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Generic,
    Font,
}

/// How hard quality 11 searches: three limits that are constants in stock rust-brotli, made
/// parameters in its fork in vendor/brotli. The defaults are stock's, and give its streams byte
/// for byte. One setting at a time (set_encoder): the search's costs, the polish and the written
/// file all use it, so the search fits the page to the encoder that writes it (docs/BROTLI.md).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct Encoder {
    /// the optimal parse's passes, each with costs from the one before
    pub zopfli_passes: usize,
    /// the match candidates per position the optimal parse weighs
    pub zopfli_candidates: usize,
    /// the block splitter's minimum iterations refining its starting histograms
    pub refine_iterations: usize,
    /// experiment E1: the block splitter's rounds (stock 3, Google's C encoder 10)
    pub splitter_rounds: usize,
    /// experiment E3: the seed of the block splitter's random samples (stock 7)
    pub splitter_seed: u32,
    /// experiment E2: the smallest stream over the passes 1 to zopfli_passes, not the last
    /// pass's (a stream per pass count: zopfli_passes times the time)
    pub keep_best_pass: bool,
    /// experiment E2: the passes after the first take (damping x the previous costs + the new)
    /// / (damping + 1); 0 the new alone (stock), 3 Shrinkler's blend
    pub zopfli_damping: usize,
    /// experiment E4: the passes after the first cost each literal by its block type's and
    /// context's clustered histogram in the previous pass's metablock (stock: order 0)
    pub context_literal_costs: bool,
    /// experiment E5: rounds of an exact local search of the literal context map; 0 none
    pub context_map_search: usize,
}

/// The default: 3 passes and 1000 refining iterations, which won the settings race on most
/// examples (docs/BROTLI.md); slower per step than stock. The experiments are off.
impl Default for Encoder {
    fn default() -> Encoder {
        Encoder { zopfli_passes: 3, zopfli_candidates: 5, refine_iterations: 1000, ..Encoder::STOCK }
    }
}

impl Encoder {
    /// Stock rust-brotli's limits: its streams byte for byte.
    pub const STOCK: Encoder = Encoder {
        zopfli_passes: 2,
        zopfli_candidates: 5,
        refine_iterations: 100,
        splitter_rounds: 3,
        splitter_seed: 7,
        keep_best_pass: false,
        zopfli_damping: 0,
        context_literal_costs: false,
        context_map_search: 0,
    };

    pub fn check(&self) -> Result<()> {
        if self.zopfli_passes == 0 || self.zopfli_candidates == 0 {
            return Err("brotli: zopfli_passes and zopfli_candidates must be 1 or more".into());
        }
        if self.splitter_rounds == 0 {
            return Err("brotli: splitter_rounds must be 1 or more".into());
        }
        Ok(())
    }
}

impl std::fmt::Display for Encoder {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "zopfli_passes {}, zopfli_candidates {}, refine_iterations {}", self.zopfli_passes, self.zopfli_candidates, self.refine_iterations)?;
        let s = Encoder::STOCK;
        if self.splitter_rounds != s.splitter_rounds {
            write!(f, ", splitter_rounds {}", self.splitter_rounds)?;
        }
        if self.splitter_seed != s.splitter_seed {
            write!(f, ", splitter_seed {}", self.splitter_seed)?;
        }
        if self.keep_best_pass {
            write!(f, ", keep_best_pass")?;
        }
        if self.zopfli_damping != s.zopfli_damping {
            write!(f, ", zopfli_damping {}", self.zopfli_damping)?;
        }
        if self.context_literal_costs {
            write!(f, ", context_literal_costs")?;
        }
        if self.context_map_search != s.context_map_search {
            write!(f, ", context_map_search {}", self.context_map_search)?;
        }
        Ok(())
    }
}

static ENCODER: std::sync::RwLock<Option<Encoder>> = std::sync::RwLock::new(None);

/// The process's encoder setting (main sets it from the project file and the command line before
/// the build). Every stream of one search must come from one setting.
pub fn set_encoder(e: Encoder) -> Result<()> {
    e.check()?;
    *ENCODER.write().unwrap() = Some(e);
    Ok(())
}

/// The encoder setting in use: the default unless set_encoder set another.
pub fn encoder() -> Encoder {
    ENCODER.read().unwrap().unwrap_or_default()
}

fn params(mode: Mode, lgblock: i32) -> BrotliEncoderParams {
    params_with(mode, lgblock, encoder())
}

fn params_with(mode: Mode, lgblock: i32, e: Encoder) -> BrotliEncoderParams {
    let mut p = BrotliEncoderParams::default();
    p.quality = 11;
    p.lgwin = 16;
    p.lgblock = lgblock;
    p.zopfli_passes = e.zopfli_passes;
    p.zopfli_candidates = e.zopfli_candidates;
    p.refine_iterations = e.refine_iterations;
    p.splitter_rounds = e.splitter_rounds;
    p.splitter_seed = e.splitter_seed;
    p.zopfli_damping = e.zopfli_damping;
    p.context_literal_costs = e.context_literal_costs;
    p.context_map_search = e.context_map_search;
    p.mode = match mode {
        Mode::Font => BrotliEncoderMode::BROTLI_MODE_FONT,
        Mode::Generic => BrotliEncoderMode::BROTLI_MODE_GENERIC,
    };
    p
}

/// One stream through rust-brotli's stock writer and allocator: the empty metadata block (flush)
/// first, then the data. `stream` gives the same bytes faster.
pub fn stream_stock(data: &[u8], mode: Mode, lgblock: i32) -> Vec<u8> {
    let mut w = brotli::CompressorWriter::with_params(Vec::with_capacity(data.len() / 2), 4096, &params(mode, lgblock));
    w.flush().unwrap();
    w.write_all(data).unwrap();
    w.into_inner()
}

/// One stream, as `stream_stock` makes it (the same encoder calls, so the same bytes), with the
/// encoder's tables from this thread's pool: no fresh megabyte of zeroed memory, and its page
/// faults, per call.
pub fn stream(data: &[u8], mode: Mode, lgblock: i32) -> Vec<u8> {
    let mut nop = |_: &mut brotli::interface::PredictionModeContextMap<brotli::InputReferenceMut>,
                   _: &mut [brotli::interface::StaticCommand],
                   _: brotli::InputPair,
                   _: &mut Pool| ();
    drive_best(data, params(mode, lgblock), encoder(), &mut nop)
}

/// One stream, as `stream` makes it, with a given encoder setting instead of the process's.
pub fn stream_with(data: &[u8], mode: Mode, lgblock: i32, e: Encoder) -> Vec<u8> {
    let mut nop = |_: &mut brotli::interface::PredictionModeContextMap<brotli::InputReferenceMut>,
                   _: &mut [brotli::interface::StaticCommand],
                   _: brotli::InputPair,
                   _: &mut Pool| ();
    drive_best(data, params_with(mode, lgblock, e), e, &mut nop)
}

/// One stream through the pool with any quality and window (the probes' identity checks):
/// quality 11 and window 16 are `stream_with`.
pub fn stream_q(data: &[u8], mode: Mode, lgblock: i32, e: Encoder, quality: i32, lgwin: i32) -> Vec<u8> {
    let mut p = params_with(mode, lgblock, e);
    p.quality = quality;
    p.lgwin = lgwin;
    let mut nop = |_: &mut brotli::interface::PredictionModeContextMap<brotli::InputReferenceMut>,
                   _: &mut [brotli::interface::StaticCommand],
                   _: brotli::InputPair,
                   _: &mut Pool| ();
    drive_best(data, p, e, &mut nop)
}

/// S2: a Zopfli cost model fitted to one page's parse (the costs of each literal byte, command
/// and distance symbol), for costing other pages with fewer passes: `stream_from_model`.
#[derive(Clone, Debug, PartialEq)]
pub struct ZopfliModel {
    pub model: brotli::enc::manchego::ZopfliModel,
    /// a hash of the costs, for cache keys
    pub id: u64,
}

impl ZopfliModel {
    pub fn new(model: brotli::enc::manchego::ZopfliModel) -> ZopfliModel {
        let mut h = std::hash::DefaultHasher::new();
        for c in model.literal.iter().chain(&model.cmd).chain(&model.dist).chain([&model.min_cmd]) {
            std::hash::Hasher::write_u32(&mut h, c.to_bits());
        }
        ZopfliModel { model, id: std::hash::Hasher::finish(&h) }
    }

    /// The costs as one list (literal, command, distance symbols, the minimum command cost), for
    /// checkpoints.
    pub fn to_vec(&self) -> Vec<f32> {
        let m = &self.model;
        m.literal.iter().chain(&m.cmd).chain(&m.dist).chain([&m.min_cmd]).copied().collect()
    }

    pub fn from_vec(v: &[f32]) -> Option<ZopfliModel> {
        let mut m = brotli::enc::manchego::ZopfliModel::default();
        if v.len() != m.literal.len() + m.cmd.len() + m.dist.len() + 1 {
            return None;
        }
        let (l, rest) = v.split_at(m.literal.len());
        let (c, rest) = rest.split_at(m.cmd.len());
        let (d, rest) = rest.split_at(m.dist.len());
        m.literal.copy_from_slice(l);
        m.cmd.copy_from_slice(c);
        m.dist.copy_from_slice(d);
        m.min_cmd = rest[0];
        Some(ZopfliModel::new(m))
    }
}

/// S2: the stream `stream_with` gives, and the Zopfli cost model fitted to its last pass's parse.
pub fn fit_model(data: &[u8], mode: Mode, lgblock: i32, e: Encoder) -> (Vec<u8>, ZopfliModel) {
    brotli::enc::manchego::fit_next(true);
    let s = stream_with(data, mode, lgblock, Encoder { keep_best_pass: false, ..e });
    brotli::enc::manchego::fit_next(false);
    let m = brotli::enc::manchego::take_fitted().expect("a quality-11 call fits a model");
    (s, ZopfliModel::new(m))
}

/// S2: a stream whose first Zopfli pass starts from `model` instead of the literal estimate and
/// static costs, with `passes` passes in all (the setting's other limits as `e`'s).
pub fn stream_from_model(data: &[u8], mode: Mode, lgblock: i32, e: Encoder, model: &ZopfliModel, passes: usize) -> Vec<u8> {
    brotli::enc::manchego::set_start_model(Some(model.model));
    let s = stream_with(data, mode, lgblock, Encoder { zopfli_passes: passes, keep_best_pass: false, ..e });
    brotli::enc::manchego::set_start_model(None);
    s
}

/// One metablock's parse as the encoder reported it (heat.rs): its commands in order and its
/// literal context modelling.
#[derive(Clone, Debug, Default)]
pub struct Metablock {
    /// the first page byte it covers
    pub start: usize,
    pub commands: Vec<brotli::interface::StaticCommand>,
    /// the literal context mode (brotli::enc::histogram::ContextType as u8)
    pub context_mode: u8,
    /// per literal block type, 64 entries: the literal histogram cluster of each context
    pub literal_context_map: Vec<u8>,
}

/// The stream `stream` gives (the encoder's metablock logging doesn't change it) and the parse of
/// each metablock, from the encoder's metablock callback.
pub fn stream_logged(data: &[u8], mode: Mode, lgblock: i32) -> (Vec<u8>, Vec<Metablock>) {
    let mut p = params(mode, lgblock);
    // keep_best_pass: the log of the pass count whose stream is kept
    p.zopfli_passes = best_passes(data, &p, encoder());
    p.log_meta_block = true;
    let mut blocks: Vec<Metablock> = Vec::new();
    let mut at = 0;
    let mut log = |pm: &mut brotli::interface::PredictionModeContextMap<brotli::InputReferenceMut>,
                   cmds: &mut [brotli::interface::StaticCommand],
                   input: brotli::InputPair,
                   _: &mut Pool| {
        let len = input.0.data.len() + input.1.data.len();
        if len == 0 {
            return;
        }
        blocks.push(Metablock {
            start: at,
            commands: cmds.to_vec(),
            context_mode: pm.literal_prediction_mode().0,
            literal_context_map: pm.literal_context_map.data.to_vec(),
        });
        at += len;
    };
    let out = drive(data, p, &mut log);
    (out, blocks)
}

/// `drive`, but with `keep_best_pass` the smallest stream over the pass counts 1 to
/// zopfli_passes (the last of equal ones). The passes of a count are the first passes of a
/// higher count, so this is the smallest of the passes' streams.
fn drive_best<Cb>(data: &[u8], params: BrotliEncoderParams, e: Encoder, callback: &mut Cb) -> Vec<u8>
where
    Cb: FnMut(
        &mut brotli::interface::PredictionModeContextMap<brotli::InputReferenceMut>,
        &mut [brotli::interface::StaticCommand],
        brotli::InputPair,
        &mut Pool,
    ),
{
    if !e.keep_best_pass || params.zopfli_passes <= 1 || params.quality < 11 {
        return drive(data, params, callback);
    }
    let mut best: Option<Vec<u8>> = None;
    for passes in 1..=params.zopfli_passes {
        let mut p = params.clone();
        p.zopfli_passes = passes;
        let s = drive(data, p, callback);
        if best.as_ref().is_none_or(|b| s.len() <= b.len()) {
            best = Some(s);
        }
    }
    best.unwrap()
}

/// The pass count whose stream `drive_best` keeps.
fn best_passes(data: &[u8], params: &BrotliEncoderParams, e: Encoder) -> usize {
    if !e.keep_best_pass || params.zopfli_passes <= 1 || params.quality < 11 {
        return params.zopfli_passes;
    }
    let mut nop = |_: &mut brotli::interface::PredictionModeContextMap<brotli::InputReferenceMut>,
                   _: &mut [brotli::interface::StaticCommand],
                   _: brotli::InputPair,
                   _: &mut Pool| ();
    let mut best = (usize::MAX, params.zopfli_passes);
    for passes in 1..=params.zopfli_passes {
        let mut p = params.clone();
        p.zopfli_passes = passes;
        let len = drive(data, p, &mut nop).len();
        if len <= best.0 {
            best = (len, passes);
        }
    }
    best.1
}

/// The writer's calls on a fresh encoder: flush on no input, the data, then finish.
fn drive<Cb>(data: &[u8], params: BrotliEncoderParams, callback: &mut Cb) -> Vec<u8>
where
    Cb: FnMut(
        &mut brotli::interface::PredictionModeContextMap<brotli::InputReferenceMut>,
        &mut [brotli::interface::StaticCommand],
        brotli::InputPair,
        &mut Pool,
    ),
{
    use brotli::enc::encode::{BrotliEncoderDestroyInstance, BrotliEncoderOperation as Op, BrotliEncoderStateStruct};
    let mut state = BrotliEncoderStateStruct::new(Pool);
    state.params = params;
    let mut out = Vec::with_capacity(data.len() / 2);
    let mut buf = [0u8; 4096];
    let mut total = Some(0);
    for (op, input) in [(Op::BROTLI_OPERATION_FLUSH, &[][..]), (Op::BROTLI_OPERATION_PROCESS, data), (Op::BROTLI_OPERATION_FINISH, &[][..])] {
        let (mut avail_in, mut in_off) = (input.len(), 0);
        loop {
            let (mut avail_out, mut out_off) = (buf.len(), 0);
            let ok = state.compress_stream(op, &mut avail_in, input, &mut in_off, &mut avail_out, &mut buf, &mut out_off, &mut total, callback);
            assert!(ok, "brotli: compress_stream failed");
            out.extend_from_slice(&buf[..out_off]);
            let done = match op {
                Op::BROTLI_OPERATION_PROCESS => avail_in == 0,
                Op::BROTLI_OPERATION_FLUSH => !state.has_more_output(),
                _ => state.is_finished(),
            };
            if done {
                break;
            }
        }
    }
    BrotliEncoderDestroyInstance(&mut state);
    out
}

/// The encoder's memory: every buffer it frees is kept in a pool of this thread, by element type
/// and length, and handed back reset to `T::default()` (the encoder expects zeroed memory, as the
/// stock allocator's `vec![T::default(); len]` gives it), except where the encoder says it needs
/// no zeroing (`brotli::enc::manchego::Want`): a buffer it writes before it reads, and the H10
/// bucket table, which it hands back all one value and takes again so, without refilling it.
#[derive(Default)]
pub struct Pool;

/// An encoder buffer.
pub struct PoolMem<T>(Box<[T]>);

impl<T> Default for PoolMem<T> {
    fn default() -> Self {
        PoolMem(Vec::new().into_boxed_slice())
    }
}
impl<T> brotli::SliceWrapper<T> for PoolMem<T> {
    fn slice(&self) -> &[T] {
        &self.0
    }
}
impl<T> brotli::SliceWrapperMut<T> for PoolMem<T> {
    fn slice_mut(&mut self) -> &mut [T] {
        &mut self.0
    }
}

/// Buffers kept per (type, length); more than this many of one kind are dropped.
const POOL_DEPTH: usize = 4;

/// A shelf of the pool: element type, length, and the value every element has (a buffer the
/// encoder freed as `freeing_filled`), or None (any contents).
type Shelf = (std::any::TypeId, usize, Option<u32>);

thread_local! {
    static POOL: std::cell::RefCell<std::collections::HashMap<Shelf, Vec<Box<dyn std::any::Any>>>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

impl<T: Clone + Default + 'static> brotli::Allocator<T> for Pool {
    type AllocatedMemory = PoolMem<T>;
    fn alloc_cell(&mut self, len: usize) -> PoolMem<T> {
        use brotli::enc::manchego::{handed_filled, want, Want};
        if len == 0 {
            return PoolMem::default();
        }
        let want = want();
        let t = std::any::TypeId::of::<T>();
        // (the buffer, whether it is filled as Want::Filled asked)
        let kept = POOL.with(|p| {
            let mut p = p.borrow_mut();
            let mut take = |filled| p.get_mut(&(t, len, filled)).and_then(|v| v.pop());
            match want {
                Want::Filled(v) => take(Some(v)).map(|b| (b, true)).or_else(|| take(None).map(|b| (b, false))),
                _ => take(None).map(|b| (b, false)),
            }
        });
        let kept = kept.and_then(|(b, filled)| b.downcast::<Box<[T]>>().ok().map(|b| (b, filled)));
        let zero = want == Want::Zeroed && kept.is_some();
        if STATS_ON.get() {
            count_alloc::<T>(len, zero, kept.is_none());
        }
        match kept {
            Some((mut b, filled)) => {
                if filled {
                    handed_filled();
                }
                if zero {
                    b.fill(T::default());
                }
                PoolMem(*b)
            }
            None => PoolMem(vec![T::default(); len].into_boxed_slice()),
        }
    }
    fn free_cell(&mut self, mem: PoolMem<T>) {
        if mem.0.is_empty() {
            return;
        }
        let shelf = (std::any::TypeId::of::<T>(), mem.0.len(), brotli::enc::manchego::freeing_filled());
        POOL.with(|p| {
            let mut p = p.borrow_mut();
            let kept = p.entry(shelf).or_default();
            if kept.len() < POOL_DEPTH {
                kept.push(Box::new(mem.0));
            }
        });
    }
}

impl brotli::enc::BrotliAlloc for Pool {}

/// What the encoder's calls on one thread asked of the pool, and what the encoder filled itself
/// (`alloc_stats`).
#[derive(Clone, Debug, Default)]
pub struct AllocStats {
    /// buffers handed out, and their bytes
    pub allocs: usize,
    pub bytes: usize,
    /// bytes zeroed: reused buffers the pool reset, and fresh ones from the system allocator
    pub zeroed_reused: usize,
    pub zeroed_fresh: usize,
    /// per element type and length: buffers handed out
    pub by_kind: std::collections::BTreeMap<(&'static str, usize), usize>,
    /// the bytes the encoder filled itself (the H10 bucket table, the Zopfli nodes)
    pub fills: brotli::enc::manchego::Fills,
}

thread_local! {
    static STATS_ON: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static STATS: std::cell::RefCell<AllocStats> = std::cell::RefCell::new(AllocStats::default());
}

fn count_alloc<T>(len: usize, zeroed: bool, fresh: bool) {
    let bytes = len * size_of::<T>();
    STATS.with(|s| {
        let mut s = s.borrow_mut();
        s.allocs += 1;
        s.bytes += bytes;
        if zeroed {
            s.zeroed_reused += bytes;
        }
        if fresh {
            s.zeroed_fresh += bytes;
        }
        let name = std::any::type_name::<T>();
        *s.by_kind.entry((name.rsplit("::").next().unwrap_or(name), len)).or_default() += 1;
    });
}

/// `f`'s result and what its encoder calls on this thread allocated, zeroed and filled. Off
/// otherwise: a pool allocation then checks one thread-local flag.
pub fn alloc_stats<R>(f: impl FnOnce() -> R) -> (R, AllocStats) {
    STATS.with(|s| *s.borrow_mut() = AllocStats::default());
    brotli::enc::manchego::start();
    STATS_ON.set(true);
    let r = f();
    STATS_ON.set(false);
    let mut stats = STATS.with(|s| std::mem::take(&mut *s.borrow_mut()));
    stats.fills = brotli::enc::manchego::take();
    (r, stats)
}

/// The bytes compressed: `<html>` gets a line break (`<html>\n` is a static dictionary word).
pub fn page_bytes(html: &str) -> Vec<u8> {
    html.replace("<html>", "<html>\n").into_bytes()
}

/// The smallest stream over both modes and the block sizes (the encoder's own choice, 0, and
/// 16 to 24): the written file's, so a couple of dozen streams of one page.
pub fn compress_page(html: &str) -> Result<Vec<u8>> {
    let data = page_bytes(html);
    if data.len() > 1 << 16 {
        return Err("meta bootstrap: the page is over the 64 KB Brotli window it uses".into());
    }
    let lgblocks: Vec<i32> = std::iter::once(0).chain(16..=24).collect();
    // the streams at once, the first smallest in this order
    let tries: Vec<(Mode, i32)> = MODES.iter().flat_map(|&m| lgblocks.iter().map(move |&lb| (m, lb))).collect();
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let streams = crate::search::optimizer::par_map(&tries, threads, |&(mode, lb)| stream(&data, mode, lb));
    let mut best: Option<Vec<u8>> = None;
    for s in streams {
        if best.as_ref().is_none_or(|b| s.len() < b.len()) {
            best = Some(s);
        }
    }
    Ok(best.unwrap())
}

/// The .cmd file: the script in the metadata block, then the rest of the stream.
pub fn bootstrap(stream: &[u8], script: &str) -> Result<Vec<u8>> {
    if stream[0] != 0x0C {
        return Err("meta bootstrap: the stream doesn't start with WBITS 16 and an empty metadata block".into());
    }
    let line = script.as_bytes();
    if line[0] != 0x2C || line[1] >= 0x80 {
        return Err("meta bootstrap: the script must start with ',' and an ASCII character".into());
    }
    let meta_len = ((line[1] as usize) << 1) + 1;
    let body = &line[2..];
    if body.len() + 1 > meta_len {
        return Err(format!("meta bootstrap: the script is {} bytes too long", body.len() + 1 - meta_len));
    }
    let mut out = Vec::with_capacity(2 + meta_len + stream.len());
    out.extend_from_slice(line);
    out.resize(2 + meta_len - 1, b' ');
    out.push(b'\n');
    out.extend_from_slice(&stream[1..]);
    Ok(out)
}

/// The stream as a plain `.br` file, for a compo that takes the compressed page with no bootstrap:
/// the empty metadata block left out. That block takes the first byte's last 7 bits (and the
/// byte boundary after it), so what follows moves 7 bits down: the WBITS bit stays, the rest
/// shifts in after it. That saves the last byte when its padding has a spare bit (7 times in 8).
/// The shift is checked by decoding; a stream it doesn't fit (a byte-aligned block further on)
/// is kept whole, metadata block and all.
pub fn plain_stream(stream: &[u8]) -> Vec<u8> {
    if stream.first() != Some(&0x0C) {
        return stream.to_vec();
    }
    // bit k of the output is bit k + 7 of the input, but bit 0 (WBITS 16: a 0) stays
    let bits = stream.len() * 8;
    let get = |k: usize| k < bits && stream[k >> 3] >> (k & 7) & 1 == 1;
    let n = (bits - 7).div_ceil(8);
    let mut out = vec![0u8; n];
    for k in 1..bits - 7 {
        if get(k + 7) {
            out[k >> 3] |= 1 << (k & 7);
        }
    }
    // the last byte holds only the input's last bit: a 0 there is padding (the decode checks it)
    if out.len() > 1 && out.last() == Some(&0) {
        out.pop();
    }
    let decode = |s: &[u8]| {
        let mut v = Vec::new();
        brotli::BrotliDecompress(&mut &s[..], &mut v).ok().map(|_| v)
    };
    match (decode(&out), decode(stream)) {
        (Some(a), Some(b)) if a == b && out.len() < stream.len() => out,
        _ => stream.to_vec(),
    }
}

/// `<name>_launch.cmd`, written beside a `<name>.html.br`: META's command line as a plain batch
/// file that serves the `.br` next to it (not itself) with Content-Encoding: br and Content-Type: text/html, so the stream can
/// be watched without a web server. Not part of the entry and not counted against the budget.
pub fn launcher(br_name: &str) -> String {
    let file = format!("%~dp0{}", br_name.replace('\'', "''"));
    let line = META.strip_prefix(",f 2>nul&").expect("META starts with its prefix");
    let line = line.replace("'%~f0'", &format!("'{file}'"));
    // the .cmd leaves the type to the browser's sniffing; a launcher has bytes to spare
    let line = line.replace("Headers.Add('Content-Encoding:br');", "Headers.Add('Content-Encoding:br');$r.ContentType='text/html';");
    assert!(line.contains("ContentType"), "META sets Content-Encoding");
    assert!(line.contains(&file), "META reads '%~f0'");
    format!("@echo off
rem Serves {br_name} on http://[::1]:9999/ with Content-Encoding: br and opens the browser there.
{line}
")
}

/// The bootstrapped size of a stream (the search's cost).
pub fn bootstrapped_size(stream_len: usize, script: &str) -> usize {
    let meta_len = ((script.as_bytes()[1] as usize) << 1) + 1;
    2 + meta_len + stream_len - 1
}

/// The bits of a stream, about: its bytes but the zero bits at the top of the last one, which
/// hold the padding (and any zero bits the stream ends in). At least one bit of the last byte
/// counts, so the bits round up to the stream's bytes.
pub fn stream_bits(stream: &[u8]) -> usize {
    stream.len() * 8 - stream.last().map_or(0, |b| (b.leading_zeros() as usize).min(7))
}

/// The cost of page bytes in bits (bytes_cost, finer): the default .cmd's bits, its last byte's
/// padding left out, the smallest over the modes. bytes_cost is its bits rounded up to bytes.
pub fn bits_cost(data: &[u8], modes: &[Mode]) -> usize {
    let bits = modes.iter().map(|&m| stream_bits(&stream(data, m, 0))).min().unwrap();
    bootstrapped_size(0, DEFAULT) * 8 + bits
}

/// Both encoder modes.
pub const MODES: [Mode; 2] = [Mode::Generic, Mode::Font];

/// The cost of a page: the size of the default .cmd, the smallest over the modes.
pub fn cost(html: &str, modes: &[Mode]) -> usize {
    bytes_cost(&page_bytes(html), modes)
}

/// The cost of page bytes (page_bytes): the size of the default .cmd, the smallest over the modes.
pub fn bytes_cost(data: &[u8], modes: &[Mode]) -> usize {
    bootstrapped_size(modes.iter().map(|&m| stream(data, m, 0).len()).min().unwrap(), DEFAULT)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The example pages (tests/snapshots: a size line, then the page).
    fn pages() -> Vec<Vec<u8>> {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots");
        let mut out: Vec<Vec<u8>> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| {
                let b = std::fs::read(e.unwrap().path()).unwrap();
                b[b.iter().position(|&c| c == b'\n').unwrap() + 1..].to_vec()
            })
            .collect();
        out.sort();
        out
    }

    #[test]
    fn launcher_serves_the_br_beside_it() {
        let l = launcher("it's.html.br");
        assert!(l.starts_with("@echo off
"));
        assert!(l.contains("powershell($h=[Net.HttpListener]"));
        assert!(l.contains("(gc '%~dp0it''s.html.br' -En 3)"));
        assert!(!l.contains("%~f0") && !l.contains(",f 2>nul"));
        assert!(l.contains("$r.ContentType='text/html'"));
        assert!(l.trim_end().ends_with("exit/b"));
    }

    /// The bits cost rounds up to the bytes cost: the uncounted bits are zeros at the top of the
    /// last byte.
    #[test]
    fn bits_cost_is_the_bytes_cost_finer() {
        for p in pages() {
            assert_eq!(bits_cost(&p, &MODES).div_ceil(8), bytes_cost(&p, &MODES));
            let s = stream(&p, Mode::Generic, 0);
            let bits = stream_bits(&s);
            assert!(bits > (s.len() - 1) * 8 && bits <= s.len() * 8);
            assert_eq!(*s.last().unwrap() as u16 >> (bits - (s.len() - 1) * 8), 0);
        }
    }

    #[test]
    fn pooled_streams_are_the_stock_ones() {
        let pages = pages();
        assert!(pages.len() >= 9);
        // twice: the second round on the pooled (reused) buffers
        for _ in 0..2 {
            for p in &pages {
                for mode in MODES {
                    assert!(stream(p, mode, 0) == stream_stock(p, mode, 0), "{mode:?}");
                }
            }
        }
        // the block sizes compress_page tries
        for lb in [16, 24] {
            assert!(stream(&pages[0], Mode::Font, lb) == stream_stock(&pages[0], Mode::Font, lb), "{lb}");
        }
        assert!(stream(b"", Mode::Generic, 0) == stream_stock(b"", Mode::Generic, 0));
    }

    /// The clearing the pool and the encoder skip (S1) isn't needed: with the buffers the
    /// encoder asks without zeroing filled with garbage, and the H10 bucket table checked to be
    /// all its fill value when it is handed back, every stream is still the stock allocator's.
    /// Pages and edits of them, both modes, quality 10 and 11, windows 16 and 22, and twice,
    /// the second round on pooled buffers.
    #[test]
    fn skipped_clearing_is_not_needed() {
        let mut corpus = pages();
        for p in pages() {
            let mut q = p.clone();
            q.truncate(p.len() * 2 / 3);
            q.extend_from_slice(&p[p.len() / 5..p.len() / 3]);
            corpus.push(q);
        }
        let stock = |data: &[u8], mode: Mode, q: i32, w: i32| {
            let mut p = params_with(mode, 0, Encoder::default());
            p.quality = q;
            p.lgwin = w;
            let mut wr = brotli::CompressorWriter::with_params(Vec::new(), 4096, &p);
            wr.flush().unwrap();
            wr.write_all(data).unwrap();
            wr.into_inner()
        };
        std::thread::spawn(move || {
            brotli::enc::manchego::set_poison(true);
            for _ in 0..2 {
                for p in &corpus {
                    for mode in MODES {
                        for (q, w) in [(11, 16), (11, 22), (10, 16)] {
                            assert!(stream_q(p, mode, 0, Encoder::default(), q, w) == stock(p, mode, q, w), "{mode:?} {q} {w}");
                        }
                    }
                }
            }
        })
        .join()
        .unwrap();
    }

    /// The encoder settings: STOCK is stock's stream; the measured ones decode back to the
    /// page and change the stream of some page (docs/BROTLI.md).
    #[test]
    fn encoder_settings() {
        // the crate's own writer with its own limits
        let crate_stock = |data: &[u8], mode: Mode| {
            let mut w = brotli::CompressorWriter::with_params(Vec::new(), 4096, &params_with(mode, 0, Encoder::STOCK));
            w.flush().unwrap();
            w.write_all(data).unwrap();
            w.into_inner()
        };
        let pages = pages();
        for p in &pages {
            for mode in MODES {
                assert!(stream_with(p, mode, 0, Encoder::STOCK) == crate_stock(p, mode), "{mode:?}");
            }
        }
        for e in [
            Encoder { zopfli_passes: 3, zopfli_candidates: 5, refine_iterations: 1000, ..Encoder::STOCK },
            Encoder { zopfli_passes: 3, zopfli_candidates: 8, refine_iterations: 1000, ..Encoder::STOCK },
            Encoder { zopfli_passes: 3, zopfli_candidates: 8, refine_iterations: 2000, ..Encoder::STOCK },
        ] {
            let mut changed = 0;
            for p in &pages {
                let s = stream_with(p, Mode::Generic, 0, e);
                let mut out = Vec::new();
                brotli::BrotliDecompress(&mut &s[..], &mut out).unwrap();
                assert!(out == *p, "{e}");
                changed += (s != crate_stock(p, Mode::Generic)) as usize;
            }
            assert!(changed > 0, "{e} changes no stream");
        }
        assert!(Encoder { zopfli_passes: 0, ..Encoder::default() }.check().is_err());
    }

    /// The encoder experiments (E1-E5): each decodes back to the page in both modes, and each
    /// but the splitter's changes some page's stream (the splitter's changed none when added).
    #[test]
    fn experimental_encoders_decode() {
        let pages = pages();
        let d = Encoder::default();
        for (e, must_change) in [
            (Encoder { splitter_rounds: 10, ..d }, false),
            (Encoder { splitter_seed: 12345, ..d }, false),
            (Encoder { keep_best_pass: true, ..d }, true),
            (Encoder { zopfli_damping: 3, ..d }, true),
            (Encoder { context_literal_costs: true, ..d }, true),
            (Encoder { context_map_search: 2, ..d }, true),
        ] {
            let mut changed = 0;
            for p in &pages {
                for mode in MODES {
                    let s = stream_with(p, mode, 0, e);
                    let mut out = Vec::new();
                    brotli::BrotliDecompress(&mut &s[..], &mut out).unwrap();
                    assert!(out == *p, "{e}");
                    changed += (s != stream_with(p, mode, 0, d)) as usize;
                    if e.keep_best_pass || e.context_map_search > 0 {
                        assert!(s.len() <= stream_with(p, mode, 0, d).len(), "{e} is bigger");
                    }
                }
            }
            assert!(!must_change || changed > 0, "{e} changes no stream");
        }
        assert!(Encoder { splitter_rounds: 0, ..d }.check().is_err());
    }

    /// S2: a model fitted to a page decodes; a stream from it with N passes is a valid stream
    /// of another page, and with the page's own model and one pass it is close to the page's
    /// stream; the model's list form gives it back.
    #[test]
    fn fixed_zopfli_models() {
        let pages = pages();
        let e = Encoder::default();
        for p in &pages {
            let (s, m) = fit_model(p, Mode::Generic, 0, e);
            assert!(s == stream_with(p, Mode::Generic, 0, e));
            assert_eq!(ZopfliModel::from_vec(&m.to_vec()), Some(m.clone()));
            let mut edited = p.clone();
            edited.truncate(p.len() * 3 / 4);
            edited.extend_from_slice(&p[p.len() / 4..p.len() / 2]);
            for passes in [1, 2] {
                for data in [p, &edited] {
                    let f = stream_from_model(data, Mode::Generic, 0, e, &m, passes);
                    let mut out = Vec::new();
                    brotli::BrotliDecompress(&mut &f[..], &mut out).unwrap();
                    assert!(out == *data);
                }
            }
            let own = stream_from_model(p, Mode::Generic, 0, e, &m, 1).len();
            assert!(own * 100 <= s.len() * 102, "{own} against {}", s.len());
        }
        // and off again: the stream is the setting's
        assert!(stream_with(&pages[0], Mode::Generic, 0, e) == stream_with(&pages[0], Mode::Generic, 0, Encoder { ..e }));
    }

    /// The plain .br: decodes to the page, at most the stream's size, mostly a byte smaller.
    #[test]
    fn plain_streams_decode_to_the_page() {
        let mut smaller = 0;
        let pages = pages();
        for p in &pages {
            let s = stream(p, Mode::Generic, 0);
            let plain = plain_stream(&s);
            let mut out = Vec::new();
            brotli::BrotliDecompress(&mut &plain[..], &mut out).unwrap();
            assert!(out == *p);
            assert!(plain.len() <= s.len());
            smaller += (plain.len() < s.len()) as usize;
        }
        assert!(smaller > 0, "no page's plain stream is smaller");
    }

    #[test]
    fn logged_streams_are_the_same_and_cover_the_page() {
        for p in pages() {
            for mode in MODES {
                let (s, blocks) = stream_logged(&p, mode, 0);
                assert!(s == stream(&p, mode, 0), "{mode:?}");
                assert!(!blocks.is_empty());
                let covered: usize = blocks.iter().flat_map(|b| &b.commands).map(crate::heat::command_len).sum();
                assert_eq!(covered, p.len(), "{mode:?}");
            }
        }
    }

    /// `cargo test --release --lib brotli_timing -- --ignored --nocapture`: ms per stream, stock
    /// and pooled, on one thread and on every thread at once.
    #[test]
    #[ignore = "a timing, not a check"]
    fn brotli_timing() {
        let pages = pages();
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
        for (name, f) in [("stock", stream_stock as fn(&[u8], Mode, i32) -> Vec<u8>), ("pooled", stream)] {
            for t in [1, threads] {
                let began = std::time::Instant::now();
                let rounds = 6;
                std::thread::scope(|s| {
                    for _ in 0..t {
                        s.spawn(|| {
                            for _ in 0..rounds {
                                for p in &pages {
                                    std::hint::black_box(f(p, Mode::Generic, 0));
                                }
                            }
                        });
                    }
                });
                let calls = (rounds * pages.len()) as f64;
                println!("{name} {t} threads: {:.2} ms per stream (per thread)", began.elapsed().as_secs_f64() * 1e3 / calls);
            }
        }
    }
}

