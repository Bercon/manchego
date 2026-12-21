//! The page as a Brotli stream (rust-brotli, quality 11, window 16 bits, both encoder modes, the
//! smaller wins) behind a cmd / PowerShell bootstrap. The default (Bootstrap::Tcp): the file is an
//! HTTP response, its first line both cmd's command and the status line, served raw over TCP. The
//! older one (Bootstrap::Http): the command hidden in the stream's leading metadata block, the
//! empty block (byte 0x0C) becomes ',' + c + 2 * c + 1 bytes of command line, served by
//! HttpListener. The layouts, the scripts' history and the cuts in them: docs/BOOTSTRAP.md.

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

/// The TCP bootstrap's header for Chromium (Chrome, Edge): the first line is cmd's command and the
/// HTTP status line at once. cmd expands the undefined `%http%` to nothing; Chromium takes a line
/// starting with `http` after up to 4 other bytes as an HTTP/1.0 status line. PowerShell listens on
/// [::1]:8 with a raw socket (no admin, no URL reservation), opens the browser and sends this very
/// file with `SendFile`, whose `Disconnect` flag (1) then sends a FIN so the browser sees the end of
/// the response (`$a`, undefined, is null for the buffers before and after). `&exit` stops cmd
/// before line 2. Line 2 is the header, and the empty line 3 ends the headers.
pub const TCP: &str = "%http%powershell($l=[Net.Sockets.TcpListener]::new('::1',8)).Start();saps http:[::1]:8;\
$l.AcceptSocket().SendFile('%~f0',$a,$a,1)&exit\nContent-Encoding:br\n\n";
/// TCP for Firefox too: Firefox wants `HTTP/1.<digit>`, a space, a status code and another space
/// (else it falls back to HTTP/0.9 and shows the file as text, or waits forever). `%HTTP/1.0 2 %` is
/// still an undefined variable to cmd. 7 bytes more than TCP.
pub const TCP_FIREFOX: &str = "%HTTP/1.0 2 %powershell($l=[Net.Sockets.TcpListener]::new('::1',8)).Start();saps http:[::1]:8;\
$l.AcceptSocket().SendFile('%~f0',$a,$a,1)&exit\nContent-Encoding:br\n\n";

/// How the `.cmd` serves itself (`output.server`). `output.bootstrap: cmd_safe` (`cmd_safe_if`)
/// also writes `<name>_safe.cmd` with META (or META_IF), the HttpListener bootstrap, whatever this is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Bootstrap {
    /// TCP: the 156-byte header, Chromium only
    #[default]
    Tcp,
    /// TCP: the 163-byte header, Chromium and Firefox
    TcpFirefox,
    /// HttpListener: META_EXPLORER in the metadata block, 201 bytes, any browser
    Http,
}

impl Bootstrap {
    pub fn parse(s: &str) -> Option<Bootstrap> {
        match s {
            "tcp" => Some(Bootstrap::Tcp),
            "tcp_firefox" => Some(Bootstrap::TcpFirefox),
            "http" => Some(Bootstrap::Http),
            _ => None,
        }
    }

    /// The script: a TCP header, or the metadata block's command line.
    pub fn script(self) -> &'static str {
        match self {
            Bootstrap::Tcp => TCP,
            Bootstrap::TcpFirefox => TCP_FIREFOX,
            Bootstrap::Http => META_EXPLORER,
        }
    }

    /// The bytes in front of the compressed page (for Http, its first byte is the one of the
    /// stream it replaces).
    pub fn header_len(self) -> usize {
        match self {
            Bootstrap::Http => 2 + meta_len(META_EXPLORER),
            tcp => tcp.script().len(),
        }
    }

    /// The `.cmd`: Http the script in the metadata block; TCP the header, then the stream without
    /// its empty metadata block (plain_stream: the browser reads the body as a bare Brotli stream).
    pub fn write(self, stream: &[u8]) -> Result<Vec<u8>> {
        match self {
            Bootstrap::Http => bootstrap(stream, META_EXPLORER),
            tcp => Ok([tcp.script().as_bytes(), &plain_stream(stream)].concat()),
        }
    }

    /// The `.cmd`'s bits for a stream of `stream_bits` (stream_bits): Http drops the stream's
    /// first byte for its header, TCP drops its empty metadata block's 7 bits (plain_stream; for
    /// the few streams that shift doesn't fit, the written file is a byte bigger than this).
    pub fn bits(self, stream_bits: usize) -> usize {
        match self {
            Bootstrap::Http => (self.header_len() - 1) * 8 + stream_bits,
            tcp => tcp.header_len() * 8 + stream_bits - 7,
        }
    }
}

static BOOTSTRAP: std::sync::RwLock<Bootstrap> = std::sync::RwLock::new(Bootstrap::Tcp);

/// The process's bootstrap (main sets it from the project file): the search's sizes are its `.cmd`'s.
pub fn set_bootstrap(b: Bootstrap) {
    *BOOTSTRAP.write().unwrap() = b;
}

/// The bootstrap in use: Tcp unless set_bootstrap set another.
pub fn bootstrap_in_use() -> Bootstrap {
    *BOOTSTRAP.read().unwrap()
}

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
    /// the block splitter's rounds (stock 3, Google's C encoder 10)
    pub splitter_rounds: usize,
    /// the seed of the block splitter's random samples (stock 7)
    pub splitter_seed: u32,
    /// the smallest stream over the passes 1 to zopfli_passes, not the last
    /// pass's (a stream per pass count: zopfli_passes times the time)
    pub keep_best_pass: bool,
    /// the passes after the first take (damping x the previous costs + the new)
    /// / (damping + 1); 0 the new alone (stock), 3 Shrinkler's blend
    pub zopfli_damping: usize,
    /// the passes after the first cost each literal by its block type's and
    /// context's clustered histogram in the previous pass's metablock (stock: order 0)
    pub context_literal_costs: bool,
    /// rounds of an exact local search of the literal context map; 0 none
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

/// The rounds of the literal context map's local search the written file also tries: 9 bytes off
/// the 27 final pages of 200k builds, none bigger, but three times a build's time as the search's
/// cost (docs/EXPERIMENTS.md), so the written file's alone.
pub const WRITTEN_CONTEXT_MAP_SEARCH: usize = 4;

/// The smallest stream over both modes and the block sizes (the encoder's own choice, 0, and
/// 16 to 24), each with the search's encoder setting and with the context map searched as well:
/// the written file's, so a few dozen streams of one page.
pub fn compress_page(html: &str) -> Result<Vec<u8>> {
    let data = page_bytes(html);
    if data.len() > 1 << 16 {
        return Err("meta bootstrap: the page is over the 64 KB Brotli window it uses".into());
    }
    let lgblocks: Vec<i32> = std::iter::once(0).chain(16..=24).collect();
    let base = encoder();
    let mut encoders = vec![base];
    if base.context_map_search == 0 {
        encoders.push(Encoder { context_map_search: WRITTEN_CONTEXT_MAP_SEARCH, ..base });
    }
    // the streams at once, the first smallest in this order (the search's setting first)
    let mut tries: Vec<(Encoder, Mode, i32)> = Vec::new();
    for &e in &encoders {
        for &m in &MODES {
            tries.extend(lgblocks.iter().map(|&lb| (e, m, lb)));
        }
    }
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let streams = crate::search::optimizer::par_map(&tries, threads, |&(e, mode, lb)| stream_with(&data, mode, lb, e));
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
    let meta_len = meta_len(script);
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

/// The metadata block's length for a script starting ',' + c: 2 * c + 1.
fn meta_len(script: &str) -> usize {
    ((script.as_bytes()[1] as usize) << 1) + 1
}

/// The bits of a stream, about: its bytes but the zero bits at the top of the last one, which
/// hold the padding (and any zero bits the stream ends in). At least one bit of the last byte
/// counts, so the bits round up to the stream's bytes.
pub fn stream_bits(stream: &[u8]) -> usize {
    stream.len() * 8 - stream.last().map_or(0, |b| (b.leading_zeros() as usize).min(7))
}

/// The cost of page bytes in bits (bytes_cost, finer): the .cmd's bits (the bootstrap in use),
/// its last byte's padding left out, the smallest over the modes. bytes_cost is its bits rounded
/// up to bytes.
pub fn bits_cost(data: &[u8], modes: &[Mode]) -> usize {
    let bits = modes.iter().map(|&m| stream_bits(&stream(data, m, 0))).min().unwrap();
    bootstrap_in_use().bits(bits)
}

/// bits_cost of one mode with an early stop (brotli::enc::manchego::stop_begin), and the first
/// pass of the optimal parse's estimate (bits): the cost is None when the estimate is above
/// `bound`. With an infinite bound the cost is bits_cost's.
pub fn bits_cost_bounded(data: &[u8], mode: Mode, bound: f64) -> (Option<usize>, f64) {
    brotli::enc::manchego::stop_begin(bound);
    let s = stream(data, mode, 0);
    let (pass1, stopped) = brotli::enc::manchego::stop_end();
    ((!stopped).then(|| bootstrap_in_use().bits(stream_bits(&s))), pass1)
}

/// Both encoder modes.
pub const MODES: [Mode; 2] = [Mode::Generic, Mode::Font];

/// The cost of a page: the size of the .cmd (the bootstrap in use), the smallest over the modes.
pub fn cost(html: &str, modes: &[Mode]) -> usize {
    bytes_cost(&page_bytes(html), modes)
}

/// The cost of page bytes (page_bytes): the size of the .cmd (the bootstrap in use), the smallest
/// over the modes.
pub fn bytes_cost(data: &[u8], modes: &[Mode]) -> usize {
    let b = bootstrap_in_use();
    modes.iter().map(|&m| b.bits(stream_bits(&stream(data, m, 0))).div_ceil(8)).min().unwrap()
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

    /// The clearing the pool and the encoder skip isn't needed: with the buffers the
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

    /// The encoder experiments: each decodes back to the page in both modes, and each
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

    /// The headers' sizes, and each bootstrap's .cmd is the size its cost says (TCP: a byte more
    /// for a stream plain_stream keeps whole): the stream behind its header, decoding to the page.
    #[test]
    fn bootstraps_are_their_costs() {
        assert_eq!(Bootstrap::Tcp.header_len(), 156);
        assert_eq!(Bootstrap::TcpFirefox.header_len(), 163);
        assert_eq!(Bootstrap::Http.header_len(), 201);
        for b in [Bootstrap::Tcp, Bootstrap::TcpFirefox, Bootstrap::Http] {
            assert!(b.script().lines().next().unwrap().ends_with("&exit"), "{b:?}");
            for p in pages() {
                let s = stream(&p, Mode::Generic, 0);
                let cmd = b.write(&s).unwrap();
                // TCP's plain stream: a byte over the cost where the shift doesn't fit (plain_stream)
                let over = (b != Bootstrap::Http && plain_stream(&s) == s) as usize;
                assert_eq!(cmd.len(), b.bits(stream_bits(&s)).div_ceil(8) + over, "{b:?}");
                // Http: the metadata block's body is the script, so the whole file is the stream
                let body = if b == Bootstrap::Http { &cmd[..] } else { &cmd[b.header_len()..] };
                let mut out = Vec::new();
                brotli::BrotliDecompress(&mut &body[..], &mut out).unwrap();
                assert!(out == p, "{b:?}");
            }
        }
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

