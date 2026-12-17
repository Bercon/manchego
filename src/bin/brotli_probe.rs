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
        _ => {
            println!("{USAGE}");
            std::process::exit(if args.is_empty() { 0 } else { 2 })
        }
    }
}
