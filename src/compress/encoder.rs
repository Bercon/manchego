//! rust-brotli at quality 11 with a window of 16 bits: how hard it searches (Encoder), and one
//! stream of it.

use super::pool::Pool;
use crate::glsl::parse::Result;
use brotli::enc::BrotliEncoderParams;
use brotli::enc::backward_references::BrotliEncoderMode;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Generic,
    Font,
}

/// Both encoder modes.
pub const MODES: [Mode; 2] = [Mode::Generic, Mode::Font];

/// How hard quality 11 searches: three limits that are constants in stock rust-brotli, made
/// parameters in its fork in vendor/brotli. Encoder::STOCK gives stock's streams byte for byte.
/// One setting at a time (set_encoder): the search's costs with `search.cost: brotli`,
/// and the streams the coded search and the written file start from (docs/BROTLI.md).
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
        write!(
            f,
            "zopfli_passes {}, zopfli_candidates {}, refine_iterations {}",
            self.zopfli_passes, self.zopfli_candidates, self.refine_iterations
        )?;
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

/// One stream, as the stock writer makes it (the same encoder calls, so the same bytes), with the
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
    for (op, input) in [(Op::BROTLI_OPERATION_FLUSH, &[][..]), (Op::BROTLI_OPERATION_PROCESS, data), (Op::BROTLI_OPERATION_FINISH, &[][..])]
    {
        let (mut avail_in, mut in_off) = (input.len(), 0);
        loop {
            let (mut avail_out, mut out_off) = (buf.len(), 0);
            let ok =
                state.compress_stream(op, &mut avail_in, input, &mut in_off, &mut avail_out, &mut buf, &mut out_off, &mut total, &mut nop);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compress::test_pages as pages;
    use std::io::Write;

    /// One stream through rust-brotli's stock writer and allocator: the empty metadata block (flush)
    /// first, then the data. `stream` gives the same bytes faster.
    fn stock(data: &[u8], params: &BrotliEncoderParams) -> Vec<u8> {
        let mut w = brotli::CompressorWriter::with_params(Vec::new(), 4096, params);
        w.flush().unwrap();
        w.write_all(data).unwrap();
        w.into_inner()
    }

    fn stream_stock(data: &[u8], mode: Mode, lgblock: i32) -> Vec<u8> {
        stock(data, &params(mode, lgblock))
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
        let stock_at = |data: &[u8], mode: Mode, q: i32, w: i32| {
            let mut p = params_with(mode, 0, Encoder::default());
            p.quality = q;
            p.lgwin = w;
            stock(data, &p)
        };
        std::thread::spawn(move || {
            brotli::enc::manchego::set_poison(true);
            for _ in 0..2 {
                for p in &corpus {
                    for mode in MODES {
                        for (q, w) in [(11, 16), (11, 22), (10, 16)] {
                            assert!(stream_q(p, mode, 0, Encoder::default(), q, w) == stock_at(p, mode, q, w), "{mode:?} {q} {w}");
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
        let crate_stock = |data: &[u8], mode: Mode| stock(data, &params_with(mode, 0, Encoder::STOCK));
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
