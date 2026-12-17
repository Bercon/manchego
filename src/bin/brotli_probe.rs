//! brotli_probe: measurements of the Brotli encoder on fixed pages, for the encoder experiments
//! of docs/TODO.md. Deterministic, single-threaded unless said otherwise; not part of a build.
//!
//!   cargo run --release --bin brotli_probe -- alloc PAGE...
//!
//! A PAGE is a file of page bytes: a build's `<name>_uncompressed.html` (what Brotli compresses),
//! or a test snapshot (`tests/snapshots/*.html`, whose first line, the size, is skipped).

use manchego::compress::{self, Mode};
use std::path::Path;

const USAGE: &str = "usage: brotli_probe COMMAND ...

  alloc PAGE...      the bytes one quality-11 call (generic mode, the default encoder) asks of the
                     pool, zeroes and fills itself: the first call on a thread (fresh buffers) and
                     a second (pooled ones), with the buffers by type and length

  streams PAGE...    a digest of every stream of a fixed corpus: each page and 12 random edits of
                     it, both modes, quality 10 and 11, windows 16 and 22, three encoder settings
                     (stock, the default, 8 candidates and 2000 refining iterations); one line per
                     page and a total. Two encoders that print the same lines give the same streams

  sizes [-e SETTING]... [--threads N] PAGE...
                     each page compressed with each encoder setting: the generic mode's bits (the
                     search's cost, without the bootstrap) and the smaller mode's bytes, with the
                     difference to the first setting. A SETTING is the brotli: section in YAML's
                     flow style, keys left out at their defaults: -e '{}' (the default),
                     -e '{splitter_rounds: 10}', -e '{keep_best_pass: true, zopfli_damping: 3}'.
                     Without -e: the default alone. --threads: pages at once (default 1)

  census PROJECT CHECKPOINT [--walks K] [--moves M] [--seed S]
                     E6: what a quality-11 call recomputes after one of the search's moves. For
                     each of the checkpoint's first K walks (default all) and M random moves of its
                     state (default 100; moves that change nothing visible are drawn again), the
                     generic-mode call on the page and on the moved page, compared stage by stage:
                     the first changed byte p, and for the literal costs, the match lists, each
                     pass's nodes and commands the first position that differs (as a share of the
                     page: what a call could reuse). One row per move, then the means. PROJECT is
                     the manchego.yaml (or its folder) the checkpoint was made with

  fixed-model PROJECT CHECKPOINT [--walks K] [--moves M] [--passes N] [--seed S]
                     S2a: a Zopfli cost model fitted to each walk's state (its last pass's parse),
                     then M random moves of the state (default 200) costed both ways: the setting's
                     own call, and N passes (default 1) from the fitted model. Per walk and in all:
                     the rank correlation (Spearman) of the two costs over the moves, the mean
                     difference in bits and percent, and the ratio of the calls' times (one
                     thread, the machine as it is: indicative only)

A PAGE is a <name>_uncompressed.html or a tests/snapshots page (its size line skipped).";

fn fail(msg: &str) -> ! {
    eprintln!("brotli_probe: {msg}");
    std::process::exit(2)
}

/// The page bytes of a file: a snapshot's first line (`cmd 941`) is its size, not the page.
fn read_page(path: &Path) -> Vec<u8> {
    let b = std::fs::read(path).unwrap_or_else(|e| fail(&format!("{}: {e}", path.display())));
    if let Some(nl) = b.iter().position(|&c| c == b'\n') {
        let first = String::from_utf8_lossy(&b[..nl]);
        let mut words = first.split(' ');
        if let (Some("cmd" | "br"), Some(n), None) = (words.next(), words.next(), words.next())
            && n.trim().parse::<usize>().is_ok()
        {
            return b[nl + 1..].to_vec();
        }
    }
    b
}

fn name(path: &Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned())
}

/// S1a: what a call writes.
fn alloc(pages: &[String]) {
    if pages.is_empty() {
        fail("alloc: no PAGE");
    }
    let kb = |b: usize| format!("{:.1}", b as f64 / 1024.0);
    println!("page\tbytes\tcall\tallocs\talloc_kb\tzeroed_reused_kb\tzeroed_fresh_kb\th10_fill_kb\tnodes_fill_kb\ttotal_written_kb");
    for p in pages {
        let path = Path::new(p);
        let data = read_page(path);
        // each page on a fresh thread: its first call finds the pool empty
        std::thread::scope(|s| {
            s.spawn(|| {
                let mut kinds = None;
                for call in ["first", "pooled"] {
                    let (_, st) = compress::alloc_stats(|| compress::stream(&data, Mode::Generic, 0));
                    let written = st.zeroed_reused + st.zeroed_fresh + st.fills.h10_buckets + st.fills.zopfli_nodes;
                    println!(
                        "{}\t{}\t{call}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                        name(path),
                        data.len(),
                        st.allocs,
                        kb(st.bytes),
                        kb(st.zeroed_reused),
                        kb(st.zeroed_fresh),
                        kb(st.fills.h10_buckets),
                        kb(st.fills.zopfli_nodes),
                        kb(written)
                    );
                    kinds = Some(st.by_kind);
                }
                if let Some(k) = kinds {
                    let mut v: Vec<_> = k.into_iter().collect();
                    v.sort_by_key(|((t, len), n)| std::cmp::Reverse(len * n * type_size(t)));
                    for ((t, len), n) in v.iter().take(12) {
                        println!("#  {}  {t}[{len}] x{n}", name(path));
                    }
                }
            });
        });
    }
}

/// A page's random edits for the identity corpus: substitutions, insertions, deletions and
/// copies of a run from elsewhere in the page (as the search's moves change it), seeded by the
/// page.
fn edits(data: &[u8], n: usize) -> Vec<Vec<u8>> {
    let key = manchego::search::page_key(data);
    let mut rng = manchego::rng::Rng::new(key.0);
    let mut out = Vec::new();
    for _ in 0..n {
        let mut d = data.to_vec();
        if d.len() < 64 {
            out.push(d);
            continue;
        }
        for _ in 0..1 + rng.below(3) {
            let at = rng.below(d.len() - 16);
            match rng.below(4) {
                0 => d[at] = d[rng.below(d.len())],
                1 => d.insert(at, d[rng.below(d.len())]),
                2 => {
                    d.remove(at);
                }
                _ => {
                    let from = rng.below(d.len() - 16);
                    let len = 1 + rng.below(12);
                    let run: Vec<u8> = d[from..from + len].to_vec();
                    d.splice(at..at + rng.below(len + 1), run);
                }
            }
        }
        out.push(d);
    }
    out
}

/// The identity corpus' digest.
fn streams(pages: &[String]) {
    if pages.is_empty() {
        fail("streams: no PAGE");
    }
    let settings = [
        compress::Encoder::STOCK,
        compress::Encoder::default(),
        compress::Encoder { zopfli_passes: 3, zopfli_candidates: 8, refine_iterations: 2000, ..compress::Encoder::STOCK },
    ];
    let mut total = std::collections::hash_map::DefaultHasher::new();
    let mut count = 0;
    for p in pages {
        let path = Path::new(p);
        let data = read_page(path);
        let mut corpus = vec![data.clone()];
        corpus.extend(edits(&data, 12));
        let mut h = std::collections::hash_map::DefaultHasher::new();
        let mut n = 0;
        let mut bytes = 0;
        for d in &corpus {
            for e in settings {
                for mode in compress::MODES {
                    for (q, w) in [(11, 16), (11, 22), (10, 16)] {
                        let s = compress::stream_q(d, mode, 0, e, q, w);
                        std::hash::Hasher::write(&mut h, &s);
                        std::hash::Hasher::write(&mut total, &s);
                        n += 1;
                        bytes += s.len();
                    }
                }
            }
        }
        count += n;
        println!("{}\t{n} streams\t{bytes} bytes\t{:016x}", name(path), std::hash::Hasher::finish(&h));
    }
    println!("total\t{count} streams\t{:016x}", std::hash::Hasher::finish(&total));
}

/// An encoder setting from YAML's flow style (the `brotli:` section's keys).
fn parse_setting(yaml: &str) -> compress::Encoder {
    let e: compress::Encoder = serde_yaml_ng::from_str(yaml).unwrap_or_else(|err| fail(&format!("-e {yaml}: {err}")));
    e.check().unwrap_or_else(|err| fail(&format!("-e {yaml}: {err}")));
    e
}

/// E1-E5: the pages' sizes under encoder settings.
fn sizes(args: &[String]) {
    let mut settings: Vec<(String, compress::Encoder)> = Vec::new();
    let mut threads = 1;
    let mut pages = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "-e" => {
                let y = it.next().unwrap_or_else(|| fail("-e: a setting"));
                settings.push((y.clone(), parse_setting(y)));
            }
            "--threads" => threads = it.next().and_then(|t| t.parse().ok()).filter(|&t| t > 0).unwrap_or_else(|| fail("--threads: a count")),
            _ => pages.push(a.clone()),
        }
    }
    if pages.is_empty() {
        fail("sizes: no PAGE");
    }
    if settings.is_empty() {
        settings.push(("{}".into(), compress::Encoder::default()));
    }
    for (k, (y, e)) in settings.iter().enumerate() {
        println!("# setting {k}: {y} = {e}");
    }
    let mut head = "page\tbytes".to_string();
    for k in 0..settings.len() {
        head += &format!("\tbits{k}\tbytes{k}");
        if k > 0 {
            head += &format!("\tdbits{k}\tdbytes{k}");
        }
    }
    println!("{head}");
    let rows = manchego::search::optimizer::par_map(&pages, threads, |p| {
        let data = read_page(Path::new(p));
        let r: Vec<(usize, usize)> = settings
            .iter()
            .map(|(_, e)| {
                let bits = compress::stream_bits(&compress::stream_with(&data, Mode::Generic, 0, *e));
                let bytes = compress::MODES.iter().map(|&m| compress::stream_with(&data, m, 0, *e).len()).min().unwrap();
                (bits, bytes)
            })
            .collect();
        (data.len(), r)
    });
    let mut totals = vec![(0usize, 0usize); settings.len()];
    for (p, (len, r)) in pages.iter().zip(&rows) {
        let mut line = format!("{}\t{len}", name(Path::new(p)));
        for (k, &(bits, bytes)) in r.iter().enumerate() {
            line += &format!("\t{bits}\t{bytes}");
            if k > 0 {
                line += &format!("\t{}\t{}", bits as i64 - r[0].0 as i64, bytes as i64 - r[0].1 as i64);
            }
            totals[k].0 += bits;
            totals[k].1 += bytes;
        }
        println!("{line}");
    }
    let mut line = format!("total\t{}", rows.iter().map(|r| r.0).sum::<usize>());
    for (k, &(bits, bytes)) in totals.iter().enumerate() {
        line += &format!("\t{bits}\t{bytes}");
        if k > 0 {
            line += &format!("\t{}\t{}", bits as i64 - totals[0].0 as i64, bytes as i64 - totals[0].1 as i64);
        }
    }
    println!("{line}");
}

/// A project file (or its folder's manchego.yaml), with the encoder its brotli: section sets.
fn load_project(path: &str) -> manchego::project::Project {
    let mut p = std::path::PathBuf::from(path);
    if p.is_dir() {
        p = p.join("manchego.yaml");
    }
    let project = manchego::project::Project::load(&p).unwrap_or_else(|e| fail(&e));
    compress::set_encoder(project.brotli).unwrap_or_else(|e| fail(&e));
    project
}

/// Options shared by the checkpoint probes: --walks K, --moves M, --seed S; the rest positional.
struct WalkArgs {
    positional: Vec<String>,
    walks: usize,
    moves: usize,
    seed: u64,
    passes: usize,
}

fn walk_args(args: &[String], moves: usize) -> WalkArgs {
    let mut w = WalkArgs { positional: Vec::new(), walks: usize::MAX, moves, seed: 0, passes: 1 };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut num = |what: &str| -> u64 { it.next().and_then(|v| v.parse().ok()).unwrap_or_else(|| fail(&format!("{what}: a number"))) };
        match a.as_str() {
            "--walks" => w.walks = num("--walks") as usize,
            "--moves" => w.moves = num("--moves") as usize,
            "--seed" => w.seed = num("--seed"),
            "--passes" => w.passes = num("--passes") as usize,
            _ => w.positional.push(a.clone()),
        }
    }
    w
}

/// A random move of `parent` whose page differs from `parent_page` (drawn again up to 3 times,
/// as the walks do), with its kind; None if every draw changed nothing visible.
fn random_child(
    setup: &manchego::build::SearchSetup,
    parent: &manchego::search::state::SearchState,
    parent_page: &[u8],
    rng: &mut manchego::rng::Rng,
) -> Option<(Vec<u8>, manchego::search::state::MoveKind)> {
    for _ in 0..4 {
        let mut child = parent.clone();
        let kind = child.mutate(rng);
        let page = setup.page(&mut child);
        if page != parent_page {
            return Some((page, kind));
        }
    }
    None
}

/// The first index where two sequences differ (the shorter's length if one is a prefix).
fn first_diff<T: PartialEq>(a: &[T], b: &[T]) -> usize {
    a.iter().zip(b).position(|(x, y)| x != y).unwrap_or(a.len().min(b.len()))
}

/// E6: the census of identical encoder state after a move.
fn census(args: &[String]) {
    let w = walk_args(args, 100);
    let [project, checkpoint] = &w.positional[..] else { fail("census: PROJECT CHECKPOINT") };
    let project = load_project(project);
    let (setup, states, _) = manchego::build::checkpoint_walks(&project, Path::new(checkpoint)).unwrap_or_else(|e| fail(&e));
    let e = compress::encoder();
    let run = |page: &[u8]| {
        brotli::enc::manchego::census_start();
        compress::stream_with(page, Mode::Generic, 0, e);
        brotli::enc::manchego::census_take().unwrap_or_default()
    };
    let passes = e.zopfli_passes;
    let mut head = "walk\tmove\tkind\tn\tdlen\tp\tlit\tmatch".to_string();
    for k in 1..=passes {
        head += &format!("\tnodes{k}\tcmds{k}");
    }
    println!("{head}");
    // per stage: the sum of first-differing positions as a share of n, and of p
    let stages = 2 + 2 * passes;
    let mut share = vec![0.0f64; stages + 1];
    let mut rows = 0usize;
    for (k, parent) in states.iter().enumerate().take(w.walks) {
        let mut parent = parent.clone();
        let ppage = setup.page(&mut parent);
        let pc = run(&ppage);
        let mut rng = manchego::rng::Rng::new(w.seed ^ (k as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15));
        for m in 0..w.moves {
            let Some((cpage, kind)) = random_child(&setup, &parent, &ppage, &mut rng) else { continue };
            let cc = run(&cpage);
            let n = ppage.len();
            let p = first_diff(&ppage, &cpage);
            // a command list's first difference as the byte it starts at
            let cmd_at = |a: &[(u64, u32)], b: &[(u64, u32)]| -> usize { a[..first_diff(a, b)].iter().map(|c| c.1 as usize).sum() };
            let mut firsts = vec![p, first_diff(&pc.literal_costs, &cc.literal_costs), first_diff(&pc.matches, &cc.matches)];
            for q in 0..passes {
                firsts.push(first_diff(&pc.nodes[q], &cc.nodes[q]));
                firsts.push(cmd_at(&pc.commands[q], &cc.commands[q]));
            }
            let mut line = format!("{k}\t{m}\t{kind:?}\t{n}\t{}", cpage.len() as i64 - n as i64);
            for (i, f) in firsts.iter().enumerate() {
                line += &format!("\t{f}");
                share[i] += *f as f64 / n as f64;
            }
            println!("{line}");
            rows += 1;
        }
    }
    if rows == 0 {
        fail("census: no move changed the page");
    }
    let mut names = vec!["p".to_string(), "literal costs".into(), "match lists".into()];
    for q in 1..=passes {
        names.push(format!("pass {q} nodes"));
        names.push(format!("pass {q} commands"));
    }
    println!("# {rows} moves; the mean share of the page before the first difference (what a call could reuse):");
    for (name, s) in names.iter().zip(&share) {
        println!("#   {name:18} {:.3}", s / rows as f64);
    }
}

/// Ranks with ties averaged (1-based).
fn ranks(v: &[f64]) -> Vec<f64> {
    let mut idx: Vec<usize> = (0..v.len()).collect();
    idx.sort_by(|&a, &b| v[a].total_cmp(&v[b]));
    let mut r = vec![0.0; v.len()];
    let mut i = 0;
    while i < idx.len() {
        let mut j = i;
        while j + 1 < idx.len() && v[idx[j + 1]] == v[idx[i]] {
            j += 1;
        }
        let avg = (i + j) as f64 / 2.0 + 1.0;
        for &k in &idx[i..=j] {
            r[k] = avg;
        }
        i = j + 1;
    }
    r
}

/// Spearman's rank correlation: Pearson's of the ranks.
fn spearman(a: &[f64], b: &[f64]) -> f64 {
    let (ra, rb) = (ranks(a), ranks(b));
    let n = a.len() as f64;
    let (ma, mb) = (ra.iter().sum::<f64>() / n, rb.iter().sum::<f64>() / n);
    let cov: f64 = ra.iter().zip(&rb).map(|(x, y)| (x - ma) * (y - mb)).sum();
    let va: f64 = ra.iter().map(|x| (x - ma).powi(2)).sum();
    let vb: f64 = rb.iter().map(|y| (y - mb).powi(2)).sum();
    if va == 0.0 || vb == 0.0 { f64::NAN } else { cov / (va * vb).sqrt() }
}

/// S2a: a fitted model's one-pass cost against the real cost on random moves.
fn fixed_model(args: &[String]) {
    let w = walk_args(args, 200);
    let [project, checkpoint] = &w.positional[..] else { fail("fixed-model: PROJECT CHECKPOINT") };
    let project = load_project(project);
    let (setup, states, _) = manchego::build::checkpoint_walks(&project, Path::new(checkpoint)).unwrap_or_else(|e| fail(&e));
    let e = compress::encoder();
    println!("# real: {e}; fixed: {} pass(es) from the model fitted to the walk's state", w.passes);
    println!("walk\tn\tmoves\tspearman\tmean_real_bits\tmean_diff_bits\tmean_diff_pct\tparent_real\tparent_fixed\ttime_ratio");
    let (mut all_real, mut all_fixed) = (Vec::new(), Vec::new());
    let (mut t_real, mut t_fixed) = (0.0f64, 0.0f64);
    let mut rhos = Vec::new();
    for (k, parent) in states.iter().enumerate().take(w.walks) {
        let mut parent = parent.clone();
        let ppage = setup.page(&mut parent);
        let (pstream, model) = compress::fit_model(&ppage, Mode::Generic, 0, e);
        let pfixed = compress::stream_bits(&compress::stream_from_model(&ppage, Mode::Generic, 0, e, &model, w.passes));
        let mut rng = manchego::rng::Rng::new(w.seed ^ (k as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let (mut real, mut fixed) = (Vec::new(), Vec::new());
        for _ in 0..w.moves {
            let Some((page, _)) = random_child(&setup, &parent, &ppage, &mut rng) else { continue };
            let t = std::time::Instant::now();
            let r = compress::stream_bits(&compress::stream_with(&page, Mode::Generic, 0, e));
            t_real += t.elapsed().as_secs_f64();
            let t = std::time::Instant::now();
            let f = compress::stream_bits(&compress::stream_from_model(&page, Mode::Generic, 0, e, &model, w.passes));
            t_fixed += t.elapsed().as_secs_f64();
            real.push(r as f64);
            fixed.push(f as f64);
        }
        if real.is_empty() {
            continue;
        }
        let rho = spearman(&real, &fixed);
        let n = real.len() as f64;
        let mean_real = real.iter().sum::<f64>() / n;
        let diff = fixed.iter().zip(&real).map(|(f, r)| f - r).sum::<f64>() / n;
        println!(
            "{k}\t{}\t{}\t{rho:.4}\t{mean_real:.1}\t{diff:+.2}\t{:+.3}\t{}\t{pfixed}\t{:.3}",
            ppage.len(),
            real.len(),
            100.0 * diff / mean_real,
            compress::stream_bits(&pstream),
            t_fixed / t_real.max(1e-12)
        );
        rhos.push(rho);
        all_real.extend(real);
        all_fixed.extend(fixed);
    }
    if all_real.is_empty() {
        fail("fixed-model: no move changed a page");
    }
    let n = all_real.len() as f64;
    let diff = all_fixed.iter().zip(&all_real).map(|(f, r)| f - r).sum::<f64>() / n;
    let mean_real = all_real.iter().sum::<f64>() / n;
    println!(
        "# {} moves over {} walks: Spearman per walk, mean {:.4} (min {:.4}); the fixed model's cost {diff:+.2} bits ({:+.3}%) on average; time fixed / real {:.3} (one thread, indicative)",
        all_real.len(),
        rhos.len(),
        rhos.iter().sum::<f64>() / rhos.len() as f64,
        rhos.iter().copied().fold(f64::INFINITY, f64::min),
        100.0 * diff / mean_real,
        t_fixed / t_real.max(1e-12)
    );
}

/// Bytes per element of the encoder's buffer types, for sorting the listing (an estimate for
/// the histogram types).
fn type_size(t: &str) -> usize {
    match t {
        "u8" => 1,
        "u16" | "s16" => 2,
        "u32" | "i32" | "f32" => 4,
        "u64" | "Command" | "f64" => 8,
        "ZopfliNode" => 16,
        "HistogramLiteral" => 1040,
        "HistogramCommand" => 2832,
        "HistogramDistance" => 2192,
        _ => 8,
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("alloc") => alloc(&args[1..]),
        Some("streams") => streams(&args[1..]),
        Some("sizes") => sizes(&args[1..]),
        Some("census") => census(&args[1..]),
        Some("fixed-model") => fixed_model(&args[1..]),
        _ => {
            println!("{USAGE}");
            std::process::exit(if args.is_empty() { 0 } else { 2 })
        }
    }
}
