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
        _ => {
            println!("{USAGE}");
            std::process::exit(if args.is_empty() { 0 } else { 2 })
        }
    }
}
