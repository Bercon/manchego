//! The page as a Brotli stream (rust-brotli, quality 11, window 16 bits, both encoder modes, the
//! smaller wins) behind a cmd / PowerShell bootstrap. The default (Bootstrap::Tcp): the file is an
//! HTTP response, its headers and cmd's command in the same few lines, served raw over TCP. The
//! older one (Bootstrap::Http): the command hidden in the stream's leading metadata block, the
//! empty block (byte 0x0C) becomes ',' + c + 2 * c + 1 bytes of command line, served by
//! HttpListener. Bootstrap::Safe is one plain batch line with nothing undocumented in it. The
//! layouts, the scripts' history and the cuts in them: docs/BOOTSTRAP.md.

use crate::glsl::parse::Result;
use crate::recode;
use brotli::enc::backward_references::BrotliEncoderMode;
use brotli::enc::BrotliEncoderParams;
use std::io::Write;

/// The command line `<name>_launch.cmd` is made of (launcher).
const LAUNCH: &str = "powershell($h=[Net.HttpListener]@{}).Prefixes.Add(($u='http://[::1]:9999/'));\
$h.Start();saps $u;($r=$h.GetContext().Response).Headers.Add('Content-Encoding:br');\
$r.Close((gc '%~f0' -En 3),1)&exit/b";
pub const META_EXPLORER: &str = ",cd.&powershell($h=[Net.HttpListener]@{}).Prefixes.Add(($u='http://[::1]:9999/'));\
$h.Start();saps $u;($r=$h.GetContext().Response).Headers.Add('Content-Encoding:br');\
$r.Close((gc '%~f0' -En 3),1)&exit";

/// The TCP bootstrap's header for Chromium (Chrome, Edge), for a `.cmd` cmd stops in by itself (fits).
///
/// The browser takes a CR for a line break, and a first line of `http` for an HTTP/1.0 200 status
/// line. cmd drops the CR: `httpContent-Encoding:br` is one command to it, which can't exist, so it
/// prints an error and goes on to line 2. PowerShell listens on [::1]:8 with a raw socket (no admin,
/// no URL reservation), opens the browser and sends this very file with `SendFile`. `|% A*et` and
/// `|% S*le` (ForEach-Object with a member's name, which may hold wildcards) call `AcceptSocket` and
/// `SendFile`. PowerShell works out a pipeline's arguments before it runs the pipeline, so
/// `$l.Start()` and then `saps` have run by the time `AcceptSocket` waits. Both give null, which is
/// what SendFile's buffers before and after the file have to be. The flags, Disconnect (1) and
/// ReuseSocket (2), send a FIN, the end of the response, and wait for the browser to close its side:
/// a PowerShell that exits earlier can take the page with it.
///
/// It has no `&exit`: the body has to start with a CR and a NUL (open_stream). The CR and the LF
/// before it end what cmd reads, so it finds its way from line to line, and the NUL ends the batch.
pub const TCP: &str = "http\rContent-Encoding:br\npowershell(\"$l=[Net.Sockets.TcpListener]::new('::1',8))|%% A*et|\
%% S*le '%~f0'$l.Start()(saps http:[::1]:8)3\n\n";
/// TCP for any stream at any size: `&exit` ends cmd before line 2. cmd expands the undefined `%http%`
/// to nothing; Chromium takes a line with `http` after up to 4 other bytes as the status line.
pub const TCP_EXIT: &str = "%http%powershell(\"$l=[Net.Sockets.TcpListener]::new('::1',8))|%% A*et|\
%% S*le '%~f0'$l.Start()(saps http:[::1]:8)3\"&exit\nContent-Encoding:br\n\n";
/// TCP for Firefox too: Firefox wants `HTTP/1.<digit>`, a space and a status code (else it falls back
/// to HTTP/0.9 and shows the file as text, or waits forever), and takes no CR for a line break. To cmd
/// line 1 is a label, and line 2 a command that can't exist. It needs TCP's body.
pub const TCP_FIREFOX: &str = ":HTTP/1.0 2\nContent-Encoding:br\npowershell(\"$l=[Net.Sockets.TcpListener]::new('::1',8))|%% A*et|\
%% S*le '%~f0'$l.Start()(saps http:[::1]:8)3\n\n";
/// TCP_EXIT for Firefox too: `%HTTP/1.0 2 %` is still an undefined variable to cmd. The space before
/// the last `%` ends the status code.
pub const TCP_FIREFOX_EXIT: &str = "%HTTP/1.0 2 %powershell(\"$l=[Net.Sockets.TcpListener]::new('::1',8))|%% A*et|\
%% S*le '%~f0'$l.Start()(saps http:[::1]:8)3\"&exit\nContent-Encoding:br\n\n";

/// The header with nothing but documented behaviour in it (Bootstrap::Safe): one batch line that
/// leaves with `exit/b`, HttpListener's own HTTP, and a whole Brotli stream behind the line, which
/// `select -Skip` cuts off (the header's length, in the header). The path goes through the
/// environment and `-lit` (LiteralPath), so an apostrophe or a square bracket in it does no harm;
/// `-nop` keeps the user's PowerShell profile out; a taken port has it try the next one (`$?` is
/// whether Start went well); the type and charset leave the browser nothing to guess.
pub const SAFE: &str = "set \"f=%~f0\"&powershell -nop \"do{$h=[Net.HttpListener]@{};\
$h.Prefixes.Add(($u='http://localhost:'+(9999+$i++)+'/'));$h.Start()}until($?);start $u;\
$r=$h.GetContext().Response;$r.ContentType='text/html;charset=utf-8';$r.AddHeader('Content-Encoding','br');\
$r.Close((gc -lit $env:f -En Byte|select -Skip 317),1)\"&exit/b\r\n";

/// The bytes of a batch file cmd reads at a time, for each line anew. A read ends early behind the
/// first line break pair, CR LF or LF CR (line_break_pair). After the line cmd goes back to the byte
/// after its line break by counting what follows it, up to the first NUL, from the end of what it
/// read. With a NUL among them it lands too far on: in the compressed page, which it then runs.
pub const CMD_BUFFER: usize = 8191;

/// Whether the bytes hold a CR LF or a LF CR. Any two bytes of a compressed page may be one: about 1
/// page of 4 KB in 8 has one.
pub fn line_break_pair(bytes: &[u8]) -> bool {
    bytes.windows(2).any(|w| w == b"\r\n" || w == b"\n\r")
}

/// How the `.cmd` serves itself (`output.server`). `output.bootstrap: cmd_safe` also writes
/// `<name>_safe.cmd`, which is Safe's, whatever this is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Bootstrap {
    /// TCP, Chromium only: the 135-byte header, or the 142-byte one over 8191 bytes
    #[default]
    Tcp,
    /// TCP, Chromium and Firefox: the 142-byte header, or the 149-byte one over 8191 bytes
    TcpFirefox,
    /// HttpListener: META_EXPLORER in the metadata block, 201 bytes, any browser
    Http,
    /// HttpListener with SAFE in front of the stream, 317 bytes: any browser, any path, and only
    /// what is documented
    Safe,
    /// no server: a ZIP file that unpacks itself, 48 bytes, the page packed with PPMd instead of
    /// Brotli (crate::zip)
    Zip,
}

impl Bootstrap {
    pub fn parse(s: &str) -> Option<Bootstrap> {
        match s {
            "tcp" => Some(Bootstrap::Tcp),
            "tcp_firefox" => Some(Bootstrap::TcpFirefox),
            "http" => Some(Bootstrap::Http),
            "safe" => Some(Bootstrap::Safe),
            "zip" => Some(Bootstrap::Zip),
            _ => None,
        }
    }

    /// The TCP headers: the one for a stream that stops cmd by itself (fits), and the one for any.
    fn tcp(self) -> Option<(&'static str, &'static str)> {
        match self {
            Bootstrap::Http | Bootstrap::Safe | Bootstrap::Zip => None,
            Bootstrap::Tcp => Some((TCP, TCP_EXIT)),
            Bootstrap::TcpFirefox => Some((TCP_FIREFOX, TCP_FIREFOX_EXIT)),
        }
    }

    /// The `.cmd`, and how many of its bytes are the header in front of the compressed page. Http: the
    /// script in the metadata block (the header's first byte is the one of the stream it replaces).
    /// TCP: the header, then the stream without its empty metadata block (the browser reads the body
    /// as a bare Brotli stream). Safe: the header, then that same bare stream.
    pub fn write(self, stream: &[u8]) -> Result<(Vec<u8>, usize)> {
        if self == Bootstrap::Zip {
            return Err("a ZIP .cmd has no Brotli stream".into());
        }
        let (header, body) = match self.tcp() {
            Some((short, any)) => fits(short, stream).map_or_else(|| (any, plain_stream(stream)), |body| (short, body)),
            None if self == Bootstrap::Safe => (SAFE, plain_stream(stream)),
            None => return Ok((bootstrap(stream, META_EXPLORER)?, 2 + meta_len(META_EXPLORER))),
        };
        Ok(([header.as_bytes(), &body].concat(), header.len()))
    }

    /// The `.cmd`'s bits for a stream of `stream_bits` (stream_bits): Http drops the stream's
    /// first byte for its header, TCP drops its empty metadata block's 7 bits and has 3 more where it
    /// starts with a CR and a NUL (open_stream). A written TCP file is a byte bigger than this where
    /// zeros of the page's last symbol run into that byte.
    pub fn bits(self, stream_bits: usize) -> usize {
        let body = stream_bits - 7;
        let Some((short, any)) = self.tcp() else {
            return if self == Bootstrap::Safe { SAFE.len() * 8 + body } else { (1 + meta_len(META_EXPLORER)) * 8 + stream_bits };
        };
        if short.len() + (body + 3).div_ceil(8) <= CMD_BUFFER {
            short.len() * 8 + body + 3
        } else {
            any.len() * 8 + body
        }
    }

    /// For a page whose stream the short TCP header doesn't fit, as for its line break pair: a stream
    /// of a coding near `coding` that it does, the `.cmd` as small as this stream's bits would have it
    /// (or a byte or so more, if there is none). None: the stream will do, or nothing helps. `meter`:
    /// the one that wrote it.
    fn refit(self, stream: &[u8], page: &recode::Page, coding: &recode::Coding, meter: &mut recode::Meter) -> Option<Vec<u8>> {
        let (short, any) = self.tcp()?;
        let bits = stream_bits(stream);
        let cost = self.bits(bits);
        if cost > CMD_BUFFER * 8 || fits(short, stream).is_some() {
            return None;
        }
        let size = cost.div_ceil(8);
        (size..size + any.len() - short.len()).find_map(|size| {
            let wanted = |s: &[u8]| fits(short, s).is_some_and(|body| short.len() + body.len() <= size && decode_open(&body).is_some_and(|v| v == page.data));
            recode::another(page, coding, meter, (size * 8 - (cost - bits)) as u32, wanted)
        })
    }
}

/// The body for a header without `&exit`, if cmd stops by itself in the file they make: it reads
/// the file whole, and no line break pair in the page ends a read early.
fn fits(header: &str, stream: &[u8]) -> Option<Vec<u8>> {
    open_stream(stream).filter(|body| header.len() + body.len() <= CMD_BUFFER)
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
    drive_best(data, params(mode, lgblock), encoder())
}

/// One stream, as `stream` makes it, with a given encoder setting instead of the process's.
pub fn stream_with(data: &[u8], mode: Mode, lgblock: i32, e: Encoder) -> Vec<u8> {
    drive_best(data, params_with(mode, lgblock, e), e)
}

/// One stream through the pool with any quality and window (the probes' identity checks):
/// quality 11 and window 16 are `stream_with`.
pub fn stream_q(data: &[u8], mode: Mode, lgblock: i32, e: Encoder, quality: i32, lgwin: i32) -> Vec<u8> {
    let mut p = params_with(mode, lgblock, e);
    p.quality = quality;
    p.lgwin = lgwin;
    drive_best(data, p, e)
}

/// `drive`, but with `keep_best_pass` the smallest stream over the pass counts 1 to
/// zopfli_passes (the last of equal ones). The passes of a count are the first passes of a
/// higher count, so this is the smallest of the passes' streams.
fn drive_best(data: &[u8], params: BrotliEncoderParams, e: Encoder) -> Vec<u8> {
    if !e.keep_best_pass || params.zopfli_passes <= 1 || params.quality < 11 {
        return drive(data, params);
    }
    let mut best: Option<Vec<u8>> = None;
    for passes in 1..=params.zopfli_passes {
        let mut p = params.clone();
        p.zopfli_passes = passes;
        let s = drive(data, p);
        if best.as_ref().is_none_or(|b| s.len() <= b.len()) {
            best = Some(s);
        }
    }
    best.unwrap()
}

/// The writer's calls on a fresh encoder: flush on no input, the data, then finish.
fn drive(data: &[u8], params: BrotliEncoderParams) -> Vec<u8> {
    use brotli::enc::encode::{BrotliEncoderDestroyInstance, BrotliEncoderOperation as Op, BrotliEncoderStateStruct};
    let mut state = BrotliEncoderStateStruct::new(Pool);
    state.params = params;
    // the encoder reports each metablock's parse: not needed
    let mut nop = |_: &mut brotli::interface::PredictionModeContextMap<brotli::InputReferenceMut>,
                   _: &mut [brotli::interface::StaticCommand],
                   _: brotli::InputPair,
                   _: &mut Pool| ();
    let mut out = Vec::with_capacity(data.len() / 2);
    let mut buf = [0u8; 4096];
    let mut total = Some(0);
    for (op, input) in [(Op::BROTLI_OPERATION_FLUSH, &[][..]), (Op::BROTLI_OPERATION_PROCESS, data), (Op::BROTLI_OPERATION_FINISH, &[][..])] {
        let (mut avail_in, mut in_off) = (input.len(), 0);
        loop {
            let (mut avail_out, mut out_off) = (buf.len(), 0);
            let ok = state.compress_stream(op, &mut avail_in, input, &mut in_off, &mut avail_out, &mut buf, &mut out_off, &mut total, &mut nop);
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
    into_page_bytes(html.to_string())
}

/// `page_bytes` of a page the caller is done with.
pub fn into_page_bytes(mut html: String) -> Vec<u8> {
    if bootstrap_in_use() == Bootstrap::Zip {
        // (a file called .htm needs no tag to be a page)
        return html.strip_prefix("<html>").map_or_else(|| html.clone().into_bytes(), |h| h.as_bytes().to_vec());
    }
    let mut from = 0;
    // (a character is found much faster than a string)
    while let Some(k) = html[from..].find('<') {
        from += k + 1;
        if html[from..].starts_with("html>") {
            from += "html>".len();
            html.insert(from, '\n');
        }
    }
    html.into_bytes()
}

/// The rounds of the literal context map's local search the written file also tries: 9 bytes off
/// the 27 final pages of 200k builds, none bigger, but three times a build's time as the search's
/// cost (docs/EXPERIMENTS.md), so the written file's alone.
pub const WRITTEN_CONTEXT_MAP_SEARCH: usize = 4;

/// The smallest stream the encoder makes of `data` over both modes and the block sizes (its own
/// choice, 0, and 16 to 24), each with the search's encoder setting and with the context map
/// searched as well: a few dozen streams of one page.
pub fn smallest_stream(data: &[u8]) -> Vec<u8> {
    let lgblocks: Vec<i32> = std::iter::once(0).chain(16..=24).collect();
    let base = encoder();
    let mut encoders = vec![base];
    if base.context_map_search == 0 {
        encoders.push(Encoder { context_map_search: WRITTEN_CONTEXT_MAP_SEARCH, ..base });
    }
    // the streams at once, the first with the smallest entry in this order (the search's setting first)
    let mut tries: Vec<(Encoder, Mode, i32)> = Vec::new();
    for &e in &encoders {
        for &m in &MODES {
            tries.extend(lgblocks.iter().map(|&lb| (e, m, lb)));
        }
    }
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let streams = crate::search::optimizer::par_map(&tries, threads, |&(e, mode, lb)| stream_with(data, mode, lb, e));
    streams.into_iter().min_by_key(|s| stream_bits(s)).unwrap()
}

/// The written file's stream: the smallest the encoder makes, then made smaller by the search of
/// its parse, block types, maps and codes (recode) for `effort`, which starts from `coding` if the
/// size search ended with one. Only a stream that decodes to the page and is smaller replaces the
/// encoder's. If it is for a `.cmd` of `server`'s, it is one that the short header fits (refit).
pub fn compress_page(html: &str, server: Option<Bootstrap>, coding: Option<&recode::Coding>, effort: recode::Effort) -> Result<Vec<u8>> {
    let data = page_bytes(html);
    if data.len() > 1 << 16 {
        return Err("meta bootstrap: the page is over the 64 KB Brotli window it uses".into());
    }
    let stream = smallest_stream(&data);
    let page = recode::Page::new(&data);
    let coding = match coding {
        Some(c) if c.fits(&page) => Some(c.clone()),
        _ => recode::read(&stream, &data),
    };
    let Some(coding) = coding.filter(|_| data.len() <= recode::LONGEST) else { return Ok(stream) };
    let coding = recode::improve(&page, &[coding], effort);
    let mut meter = recode::Meter::best();
    let better = meter.stream(&page, &coding);
    let mut decoded = Vec::new();
    let right = brotli::BrotliDecompress(&mut &better[..], &mut decoded).is_ok() && decoded == data;
    if !right {
        return Err("the written file's own encoder (recode) made a stream that isn't the page: a bug".into());
    }
    let stream = if better.len() < stream.len() { better } else { stream };
    Ok(server.and_then(|b| b.refit(&stream, &page, &coding, &mut meter)).unwrap_or(stream))
}

/// The .cmd file: the script in the metadata block, then the rest of the stream.
fn bootstrap(stream: &[u8], script: &str) -> Result<Vec<u8>> {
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
    let Some(mut out) = shift_stream(stream) else { return stream.to_vec() };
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

/// The stream without its empty metadata block, the rest moved 7 bits down (plain_stream), in as
/// many bytes: the last one may be padding alone. None when it doesn't start with that block. Not
/// checked: it may not decode.
fn shift_stream(stream: &[u8]) -> Option<Vec<u8>> {
    if stream.first() != Some(&0x0C) {
        return None;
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
    Some(out)
}

/// The plain stream (plain_stream) with a CR and a NUL for its first bytes and no line break pair, 3
/// bits longer: the body the headers without `&exit` need. The plain stream starts with WBITS 0,
/// ISLAST 1, ISLASTEMPTY 0, MNIBBLES 0 and the 16 bits of MLEN - 1, then the page's one meta-block.
/// Here WBITS is 1, 0, 1, 1 (a window of 23 bits, which takes no memory the page doesn't fill). The
/// block is said not to be the last one, and then has ISUNCOMPRESSED 0 in place of ISLASTEMPTY. With
/// MLEN - 1 rounded up to a multiple of 512, the first 16 bits are the two bytes.
///
/// The stream then ends inside a block that says it is longer than the page. The browsers' decoders
/// hand over what they have decoded and don't mind the missing end. None when the page has more than
/// one meta-block or MLEN can't round up (within 512 bytes of 64 KB), when the stream wouldn't give
/// exactly the page, or with a pair (pad_stream).
fn open_stream(stream: &[u8]) -> Option<Vec<u8>> {
    let mut page = Vec::new();
    brotli::BrotliDecompress(&mut &stream[..], &mut page).ok()?;
    let plain = shift_stream(stream)?;
    let head = u32::from_le_bytes([*plain.first()?, *plain.get(1)?, *plain.get(2)?, 0]);
    // from bit 0: WBITS, ISLAST, ISLASTEMPTY, MNIBBLES (2 bits), MLEN - 1 (16 bits)
    if head & 0x1F != 0b00010 || (head >> 5 & 0xFFFF) as usize + 1 != page.len() {
        return None;
    }
    let len = (head >> 5 & 0xFFFF).next_multiple_of(512);
    if len > 0xFFFF {
        return None;
    }
    // WBITS (4 bits), ISLAST 0, MNIBBLES 0 (2 bits), MLEN - 1 (16 bits), ISUNCOMPRESSED 0
    let head = 0b1101 | len << 7;
    let mut out = head.to_le_bytes()[..3].to_vec();
    // then the plain stream from its bit 21, at bit 24
    out.resize((plain.len() * 8 + 3).div_ceil(8), 0);
    for k in 21..plain.len() * 8 {
        out[(k + 3) >> 3] |= (plain[k >> 3] >> (k & 7) & 1) << ((k + 3) & 7);
    }
    // zeros at the end are padding, or bits of the page's last symbol: the decode tells
    let whole = out.len();
    while out.last() == Some(&0) {
        out.pop();
    }
    (out.len()..=whole).find_map(|n| {
        let mut out = out.clone();
        out.resize(n, 0);
        pad_stream(out, &page)
    })
}

/// A stream that ends early, with the first padding (the bits over the last byte's top 1) that gives
/// exactly the page and no line break pair: zeros, but where they would start one more symbol. None
/// when no padding does.
fn pad_stream(mut out: Vec<u8>, page: &[u8]) -> Option<Vec<u8>> {
    let end = out.len() - 1;
    if line_break_pair(&out[..end]) {
        return None;
    }
    let last = out[end];
    let free = last.leading_zeros();
    (0..1u32 << free).find_map(|pad| {
        out[end] = last | (pad << (8 - free)) as u8;
        (!line_break_pair(&out[end.saturating_sub(1)..]) && decode_open(&out).is_some_and(|v| v == page)).then(|| out.clone())
    })
}

/// What a browser gets of a stream that may end early: decoded as far as it goes. None where the
/// decoder finds an error, not just an early end.
fn decode_open(stream: &[u8]) -> Option<Vec<u8>> {
    // the writer keeps back what its buffer has no room for when the stream ends early, so the
    // buffer is bigger than a meta-block of 4 nibbles (64 KB)
    let mut w = brotli::DecompressorWriter::new(Vec::new(), 1 << 17);
    w.write_all(stream).ok()?;
    Some(w.into_inner().unwrap_or_else(|v| v))
}

/// `<name>_launch.cmd`, written beside a `<name>.html.br`: LAUNCH as a plain batch file that
/// serves the `.br` next to it (not itself) with Content-Encoding: br and Content-Type: text/html, so
/// the stream can be watched without a web server. Not part of the entry and not counted against the budget.
pub fn launcher(br_name: &str) -> String {
    let file = format!("%~dp0{}", br_name.replace('\'', "''"));
    let line = LAUNCH.replace("'%~f0'", &format!("'{file}'"));
    // the .cmd leaves the type to the browser's sniffing; a launcher has bytes to spare
    let line = line.replace("Headers.Add('Content-Encoding:br');", "Headers.Add('Content-Encoding:br');$r.ContentType='text/html';");
    assert!(line.contains("ContentType"), "LAUNCH sets Content-Encoding");
    assert!(line.contains(&file), "LAUNCH reads '%~f0'");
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

/// The cost of a page whose stream has this many bits (bits_cost).
pub fn cost_of_bits(bits: usize) -> usize {
    bootstrap_in_use().bits(bits)
}

/// The cost of page bytes in bits (bytes_cost, finer): the .cmd's bits (the bootstrap in use),
/// its last byte's padding left out, the smallest over the modes. bytes_cost is its bits rounded
/// up to bytes.
pub fn bits_cost(data: &[u8], modes: &[Mode]) -> usize {
    if bootstrap_in_use() == Bootstrap::Zip {
        return crate::zip::bits_cost(data);
    }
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
    if b == Bootstrap::Zip {
        return crate::zip::bits_cost(data).div_ceil(8);
    }
    modes.iter().map(|&m| b.bits(stream_bits(&stream(data, m, 0))).div_ceil(8)).min().unwrap()
}

/// The example pages (tests/snapshots: a size line, then the page).
#[cfg(test)]
pub fn test_pages() -> Vec<Vec<u8>> {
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

#[cfg(test)]
mod tests {
    use super::test_pages as pages;
    use super::*;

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

    /// The headers' sizes, and each bootstrap's .cmd is the size its cost says, or a byte more where
    /// the stream ends in zeros that stream_bits takes for padding: the stream behind its header,
    /// decoding to the page.
    #[test]
    fn bootstraps_are_their_costs() {
        let sizes = [(TCP, 135), (TCP_EXIT, 142), (TCP_FIREFOX, 142), (TCP_FIREFOX_EXIT, 149), (SAFE, 317)];
        for (h, size) in sizes {
            assert_eq!(h.len(), size, "{h}");
        }
        for b in [Bootstrap::Tcp, Bootstrap::TcpFirefox, Bootstrap::Http, Bootstrap::Safe] {
            let mut exact = 0;
            for p in pages() {
                let s = stream(&p, Mode::Generic, 0);
                let (cmd, n) = b.write(&s).unwrap();
                let (short, open) = match b {
                    Bootstrap::Http => (201, false),
                    Bootstrap::Safe => (SAFE.len(), false),
                    Bootstrap::Zip => unreachable!(),
                    Bootstrap::Tcp => (TCP.len(), n != TCP_EXIT.len()),
                    Bootstrap::TcpFirefox => (TCP_FIREFOX.len(), n != TCP_FIREFOX_EXIT.len()),
                };
                let bits = if n == short { b.bits(stream_bits(&s)) } else { n * 8 + stream_bits(&s) - 7 };
                let over = cmd.len() - bits.div_ceil(8);
                assert!(over <= 1, "{b:?}: {over}");
                exact += (n == short && over == 0) as usize;
                // Http: the metadata block's body is the script, so the whole file is the stream
                let body = if b == Bootstrap::Http { &cmd[..] } else { &cmd[n..] };
                assert!(decode_open(body).unwrap() == p, "{b:?}");
                assert_eq!(brotli::BrotliDecompress(&mut &body[..], &mut Vec::new()).is_ok(), !open, "{b:?}: the end of the stream");
            }
            assert!(exact > 0, "{b:?}");
        }
    }

    /// The safe header is one line cmd leaves at its end, skips exactly itself, and serves the page as
    /// the plain .br file has it.
    #[test]
    fn safe_header_skips_itself() {
        assert!(SAFE.is_ascii() && SAFE.ends_with("&exit/b\r\n") && SAFE.lines().count() == 1);
        assert!(SAFE.contains(&format!("-Skip {})", SAFE.len())));
        for p in pages() {
            let s = stream(&p, Mode::Generic, 0);
            let (cmd, n) = Bootstrap::Safe.write(&s).unwrap();
            assert!(cmd[..n] == *SAFE.as_bytes() && cmd[n..] == plain_stream(&s));
        }
    }

    /// cmd's rules for a `.cmd` (docs/BOOTSTRAP.md): `&exit` ends line 1, or the file is one read and
    /// its only line break pair is the header's last LF and the body's first CR, with a NUL behind it.
    fn cmd_stops(cmd: &[u8], n: usize) {
        let header = std::str::from_utf8(&cmd[..n]).unwrap();
        assert!(!header.contains('\0') && header.ends_with("\n\n"), "{header}");
        if header.lines().next().unwrap().ends_with("&exit") {
            return;
        }
        assert!(header == TCP || header == TCP_FIREFOX, "{header}");
        assert!(cmd.len() <= CMD_BUFFER, "{}", cmd.len());
        assert!(!line_break_pair(&cmd[..n]) && !line_break_pair(&cmd[n..]), "a pair");
        assert_eq!(cmd[n..n + 2], *b"\r\0");
    }

    /// Every header the build writes is one cmd stops behind, whatever the page: some thousand streams
    /// of about 4 KB, of which 1 in 8 has a line break pair.
    #[test]
    fn cmd_stops_behind_every_header() {
        assert!(META_EXPLORER.ends_with("&exit"));
        let mut headers = std::collections::BTreeMap::new();
        for len in 5000..6000 {
            let page = noise(len, 23, "();function(");
            let s = stream(&page[..len], Mode::Generic, 0);
            for b in [Bootstrap::Tcp, Bootstrap::TcpFirefox] {
                let (cmd, n) = b.write(&s).unwrap();
                cmd_stops(&cmd, n);
                assert!(decode_open(&cmd[n..]).unwrap() == page[..len], "{b:?} {len}");
                *headers.entry((b == Bootstrap::Tcp, n)).or_insert(0) += 1;
            }
        }
        println!("{headers:?}");
        for (key, least) in [((true, 135), 800), ((true, 142), 50), ((false, 142), 800), ((false, 149), 50)] {
            assert!(headers.get(&key).is_some_and(|&n| n >= least), "{key:?}: {headers:?}");
        }
    }

    /// A page whose stream has a line break pair gets another as small without one: the short header
    /// for all of some 200 pages, 1 in 7 of which had a pair.
    #[test]
    fn pairs_are_avoided() {
        let pages: Vec<Vec<u8>> = pages().into_iter().filter(|p| p.len() > 6000).collect();
        let pages: Vec<Vec<u8>> = pages.iter().flat_map(|p| (0..30).map(move |k| [&p[..], format!("<!--{k}-->").as_bytes()].concat())).collect();
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
        let pairs = crate::search::optimizer::par_map(&pages, threads, |data| {
            let page = recode::Page::new(data);
            let coding = recode::read(&stream(data, Mode::Generic, 0), data).unwrap();
            let first = recode::Meter::best().stream(&page, &coding);
            let mut pairs = 0;
            for b in [Bootstrap::Tcp, Bootstrap::TcpFirefox] {
                let short = b.tcp().unwrap().0;
                let had = fits(short, &first).is_none();
                let better = b.refit(&first, &page, &coding, &mut recode::Meter::best());
                assert_eq!(better.is_some(), had);
                let (cmd, n) = b.write(better.as_ref().unwrap_or(&first)).unwrap();
                cmd_stops(&cmd, n);
                assert_eq!(n, short.len());
                let size = b.bits(stream_bits(&first)).div_ceil(8);
                assert!(cmd.len() <= size + usize::from(!had), "{} for {size}", cmd.len());
                assert!(decode_open(&cmd[n..]).unwrap() == *data);
                pairs += usize::from(had);
            }
            pairs
        });
        let (pairs, pages) = (pairs.iter().sum::<usize>(), pages.len());
        println!("{pairs} of {pages} pages' two files with a pair");
        assert!(pairs > 20, "{pairs}");
    }

    /// The written files of the example pages are ones cmd stops in.
    #[test]
    fn written_pages_stop_cmd() {
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
        crate::search::optimizer::par_map(&pages(), threads, |p| {
            let html = String::from_utf8(p.clone()).unwrap().replace("<html>\n", "<html>");
            for b in [Bootstrap::Tcp, Bootstrap::TcpFirefox] {
                let (cmd, n) = b.write(&compress_page(&html, Some(b), None, recode::Effort { chains: 2, steps: 1_000 }).unwrap()).unwrap();
                cmd_stops(&cmd, n);
                assert_eq!(n, b.tcp().unwrap().0.len());
                assert!(decode_open(&cmd[n..]).unwrap() == page_bytes(&html));
            }
        });
    }

    /// Random base-64 digits, about 6 bits each, with `every` such digits before each `then`.
    fn noise(len: usize, every: usize, then: &str) -> Vec<u8> {
        let mut x = 1u32;
        let mut page = b"<html><script>".to_vec();
        while page.len() < len {
            for _ in 0..every {
                x = x.wrapping_mul(1664525).wrapping_add(1013904223);
                page.push(b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"[(x >> 26) as usize]);
            }
            page.extend(then.bytes());
        }
        page
    }

    /// Over CMD_BUFFER bytes the TCP headers are the ones with `&exit`, and the cost says so.
    #[test]
    fn big_tcp_files_exit() {
        let mut sizes = [0, 0];
        for len in (14800..=16000).step_by(30) {
            let mut page = noise(len, 23, "();function(");
            page.extend(b"();function(){}</script>");
            let s = stream(&page, Mode::Generic, 0);
            for (b, short, any) in [(Bootstrap::Tcp, TCP, TCP_EXIT), (Bootstrap::TcpFirefox, TCP_FIREFOX, TCP_FIREFOX_EXIT)] {
                let (cmd, n) = b.write(&s).unwrap();
                cmd_stops(&cmd, n);
                let bits = b.bits(stream_bits(&s));
                let big = bits != short.len() * 8 + stream_bits(&s) - 4;
                assert_eq!(big, short.len() + (stream_bits(&s) - 4).div_ceil(8) > CMD_BUFFER, "{len}");
                if big {
                    assert_eq!((n, bits), (any.len(), any.len() * 8 + stream_bits(&s) - 7), "{len}");
                }
                sizes[big as usize] += 1;
            }
        }
        assert!(sizes[0] > 0 && sizes[1] > 0, "both headers: {sizes:?}");
    }

    /// The free bits after the page's last symbol: noise is one insert, and with zeros there the copy
    /// after it, which MLEN cuts off, would add to the page. A length MLEN can't round up from keeps
    /// the stream whole, behind the header with `&exit`, however small the file.
    #[test]
    fn open_streams_give_the_page_or_none() {
        let mut found = 0;
        for (len, digits) in (1000..1040).zip(noise(40 * 1040, 1, "").chunks(1040)) {
            let page = [b"<html><script>", &digits[14..len]].concat();
            let s = stream(&page, Mode::Generic, 0);
            let plain = shift_stream(&s).unwrap();
            let Some(open) = open_stream(&s) else { continue };
            assert!(open.starts_with(b"\r\0") && open.len() <= plain.len() + 1 && !line_break_pair(&open), "{len}");
            assert!(decode_open(&open).unwrap() == page, "{len}");
            found += 1;
        }
        assert!(found > 35, "but for line break pairs, all 40: {found}");
        let mut page = noise(65530, 1, "requestAnimationFrame(");
        page.truncate(65530);
        let s = stream(&page, Mode::Generic, 0);
        assert!(open_stream(&s).is_none());
        let (cmd, n) = Bootstrap::Tcp.write(&s).unwrap();
        assert!(n == TCP_EXIT.len() && cmd.len() < CMD_BUFFER, "{n} {}", cmd.len());
        let mut out = Vec::new();
        brotli::BrotliDecompress(&mut &cmd[n..], &mut out).unwrap();
        assert!(out == page);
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

