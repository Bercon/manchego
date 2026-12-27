//! brotli_probe: measurements of the Brotli encoder on fixed pages, for changes to the
//! encoder. Deterministic, single-threaded unless said otherwise; not part of a build.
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

  follow PAGE...     random edits of each page: its coding carried over (recode::Coded::follow)
                     against the encoder's own stream, in bits and time
  recode [--chains N] [--steps N] [--from DIR] [--keep DIR] PAGE...
                     the written file's last stage (src/recode/): each page's smallest stream read
                     and written again with exact codes, then searched; every stream is decoded.
                     --keep: the last streams go to DIR (0.br, 1.br, ...), --from: the first ones
                     come from there. With --steps 0 the same codings, written by another version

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

/// The page bytes of a file, their line break after `<html>` as the build puts it.
fn built_page(path: &str) -> Vec<u8> {
    compress::page_bytes(&String::from_utf8_lossy(&read_page(Path::new(path))).replace("<html>\n", "<html>"))
}

fn name(path: &Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned())
}

/// What a call asks of the pool, and writes.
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
    let e: compress::Encoder = manchego::project::from_yaml(yaml).unwrap_or_else(|err| fail(&format!("-e {yaml}: {err}")));
    e.check().unwrap_or_else(|err| fail(&format!("-e {yaml}: {err}")));
    e
}

/// The pages' sizes under encoder settings.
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
            "--threads" => {
                threads = it.next().and_then(|t| t.parse().ok()).filter(|&t| t > 0).unwrap_or_else(|| fail("--threads: a count"))
            }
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
        "ZopfliNode" => 32,
        "HistogramLiteral" => 1040,
        "HistogramCommand" => 2832,
        "HistogramDistance" => 2192,
        _ => 8,
    }
}

/// The written file's last stage on fixed pages: the encoder's smallest stream, as read and
/// written again with exact codes, and after the search.
fn recode(args: &[String]) {
    use manchego::recode;
    let (mut effort, mut pages, mut it) = (recode::Effort::default(), Vec::new(), args.iter());
    let (mut from, mut keep) = (None, None);
    while let Some(a) = it.next() {
        if let "--from" | "--keep" = a.as_str() {
            let dir = it.next().map_or_else(|| fail(&format!("recode: {a} DIR")), std::path::PathBuf::from);
            *if a == "--from" { &mut from } else { &mut keep } = Some(dir);
            continue;
        }
        let mut number = || it.next().and_then(|v| v.parse().ok()).unwrap_or_else(|| fail(&format!("recode: {a} N")));
        match a.as_str() {
            "--chains" => effort.chains = number(),
            "--steps" => effort.steps = number(),
            _ => pages.push(a.clone()),
        }
    }
    let (mut sums, mut wins, began) = ([0i64; 4], [0; 2], std::time::Instant::now());
    for (k, p) in pages.iter().enumerate() {
        let data = built_page(p);
        let first = from.as_ref().map_or_else(
            || compress::smallest_stream(&data),
            |dir| std::fs::read(dir.join(format!("{k}.br"))).unwrap_or_else(|e| fail(&format!("{k}.br: {e}"))),
        );
        let bits = |s: &[u8]| compress::stream_bits(s) as i64;
        let Some(coding) = recode::read(&first, &data) else { fail(&format!("{p}: not read")) };
        let page = recode::Page::new(&data);
        let mut m = recode::Meter::default();
        let quick = i64::from(m.bits(&page, &coding));
        m.care = recode::Care::Best;
        let exact = i64::from(m.bits(&page, &coding));
        let again = m.stream(&page, &coding);
        let t = std::time::Instant::now();
        let mut better = recode::improve(&page, std::slice::from_ref(&coding), effort);
        if effort.steps > 0 {
            recode::parse_whole(&page, &mut better);
        }
        recode::settle(&page, &mut better, &mut m);
        let secs = t.elapsed().as_secs_f64();
        let last = m.stream(&page, &better);
        if let Some(dir) = &keep {
            let to = dir.join(format!("{k}.br"));
            std::fs::write(&to, &last).unwrap_or_else(|e| fail(&format!("{}: {e}", to.display())));
        }
        for s in [&again, &last] {
            let mut out = Vec::new();
            brotli::BrotliDecompress(&mut &s[..], &mut out).unwrap_or_else(|e| fail(&format!("{p}: {e}")));
            assert!(out == data, "{p}: another page");
        }
        println!(
            "{:<34} {} bits, {} copies, blocks {}/{}/{}, trees {}/{}; quick {:+}, exact {:+} ({} as written); searched {:+} bits, {:+} bytes, {} in all, {secs:.1} s",
            name(Path::new(p)),
            bits(&first),
            coding.copies.len(),
            coding.literal_blocks.len(),
            coding.command_blocks.len(),
            coding.distance_blocks.len(),
            coding.literal_map.iter().max().unwrap() + 1,
            coding.distance_map.iter().max().unwrap() + 1,
            quick - bits(&first),
            exact - bits(&first),
            bits(&again) - exact,
            bits(&last) - bits(&first),
            last.len() as i64 - first.len() as i64,
            m.bits(&page, &better)
        );
        for (k, v) in [first.len() as i64, again.len() as i64, last.len() as i64, bits(&last) - bits(&first)].into_iter().enumerate() {
            sums[k] += v;
        }
        wins[0] += i32::from(last.len() < first.len());
        wins[1] += i32::from(last.len() > first.len());
    }
    println!(
        "{} pages: {} bytes, exact codes {:+}, searched {:+} ({:+.2} a page, {:+.1} bits; {} smaller, {} bigger), {:.0} s",
        pages.len(),
        sums[0],
        sums[1] - sums[0],
        sums[2] - sums[0],
        (sums[2] - sums[0]) as f64 / pages.len() as f64,
        sums[3] as f64 / pages.len() as f64,
        wins[0],
        wins[1],
        began.elapsed().as_secs_f64()
    );
}

/// How well a coding follows its page: per page, random edits like the search's (a letter for
/// another everywhere, two stretches traded, a byte gone), each followed from the page's coding
/// and compressed by the encoder.
fn follow(pages: &[String]) {
    use manchego::recode;
    let mut rand = manchego::rng::Rng::new(1);
    let mut f = recode::Follower::default();
    for p in pages {
        let data = built_page(p);
        let page = recode::Page::new(&data);
        let c = recode::improve(
            &page,
            &[recode::read(&compress::smallest_stream(&data), &data).unwrap()],
            recode::Effort { chains: 8, steps: 40_000 },
        );
        let base = recode::Coded::new(&data, c, &mut f);
        let bits = |d: &[u8]| compress::bits_cost(d, &compress::MODES[..1]) as i64;
        let brotli = bits(&data);
        println!("{}: {} bits, the encoder's {brotli}", name(Path::new(p)), base.bits);
        let n = data.len();
        for kind in 0..4 {
            let (mut by, mut own, mut secs) = (Vec::new(), Vec::new(), [0.0; 2]);
            for turn in 0..200 {
                let mut d = data.clone();
                match kind {
                    0 => {
                        let (a, b) = (b'a' + rand.below(26) as u8, b'a' + rand.below(26) as u8);
                        let from = rand.below(n * 3 / 4);
                        for x in &mut d[from..from + n / 4] {
                            *x = if *x == a {
                                b
                            } else if *x == b {
                                a
                            } else {
                                *x
                            };
                        }
                    }
                    1 => {
                        let (at, l1, l2) = (rand.below(n - 200), 10 + rand.below(60), 10 + rand.below(60));
                        d[at..at + l1 + l2].rotate_left(l1);
                    }
                    2 => {
                        d.remove(rand.below(n));
                    }
                    _ => {
                        let at = rand.below(n - 1);
                        d.swap(at, at + 1);
                    }
                }
                let t = std::time::Instant::now();
                let own_bits = bits(&d);
                secs[0] += t.elapsed().as_secs_f64();
                let t = std::time::Instant::now();
                let c = base.follow(d.clone(), &mut f);
                secs[1] += t.elapsed().as_secs_f64();
                if turn % 100 == 0 {
                    let mut out = Vec::new();
                    brotli::BrotliDecompress(&mut &c.stream().1[..], &mut out).unwrap();
                    assert!(out == d);
                }
                by.push(i64::from(c.bits) - i64::from(base.bits));
                own.push(own_bits - brotli);
            }
            let mean = |v: &[i64]| v.iter().sum::<i64>() as f64 / v.len() as f64;
            println!(
                "  {}: followed {:+.1} bits, encoded {:+.1}; {:.2} ms, {:.2} ms",
                ["letters", "traded", "removed", "swapped"][kind],
                mean(&by),
                mean(&own),
                secs[1] * 5.0,
                secs[0] * 5.0
            );
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("alloc") => alloc(&args[1..]),
        Some("streams") => streams(&args[1..]),
        Some("sizes") => sizes(&args[1..]),
        Some("recode") => recode(&args[1..]),
        Some("follow") => follow(&args[1..]),
        _ => {
            println!("{USAGE}");
            std::process::exit(if args.is_empty() { 0 } else { 2 })
        }
    }
}
