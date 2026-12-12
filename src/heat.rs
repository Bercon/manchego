//! Gray-box view of the cost: where the page's compressed bits go, estimated from the parse the
//! encoder reports (compress::stream_logged, rust-brotli's metablock callback; no fork).
//!
//! Each metablock's commands give the parse: literal runs, copies (distance, length) and static
//! dictionary words. The estimate rebuilds Brotli's symbol alphabets from them and costs every
//! symbol at its empirical entropy in that metablock (no Huffman rounding, no tree or header
//! costs, one block type per alphabet but the literal context clusters):
//! - a literal: -log2 p(byte | its context cluster), the cluster from the reported context map
//! - a copy or dictionary word: its insert-and-copy symbol, the length extra bits, its distance
//!   symbol (one of the last four distances, or a prefix code) and the distance extra bits, spread
//!   evenly over the bytes it copies.

use crate::compress::{self, Metablock, Mode};
use brotli::enc::command::{GetCopyLengthCode, GetInsertLengthCode};
use brotli::enc::constants::{kCopyExtra, kInsExtra};
use brotli::enc::histogram::{Context, ContextType};
use brotli::interface::{Command, StaticCommand};
use std::collections::HashMap;

/// The page bytes a command covers.
pub fn command_len(c: &StaticCommand) -> usize {
    match c {
        Command::Copy(c) => c.num_bytes as usize,
        Command::Dict(d) => d.final_size as usize,
        Command::Literal(l) => l.data.len(),
        _ => 0,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Literal,
    Copy,
    Dict,
}

/// A copy or a dictionary word in the stream.
#[derive(Clone, Debug, PartialEq)]
pub struct Ref {
    /// the page bytes it makes
    pub at: usize,
    pub len: usize,
    pub kind: Kind,
    /// a copy: how far back its source starts (the source is at - distance .. + len); a
    /// dictionary word: its distance code past the window
    pub distance: usize,
    /// its estimated bits, all of them
    pub bits: f32,
    /// those bits: the insert-and-copy symbol, the distance symbol, the extra bits (lengths and
    /// distance)
    pub parts: (f32, f32, u32),
    /// a dictionary word: its length, index among the words of that length and transform
    pub word: Option<(u8, u16, u8)>,
}

/// Per page byte: its estimated bits and how it was coded.
#[derive(Clone, Debug)]
pub struct Heat {
    pub bits: Vec<f32>,
    pub kind: Vec<Kind>,
    /// every copy and dictionary word, in page order
    pub refs: Vec<Ref>,
    /// the real stream's length
    pub stream_bytes: usize,
}

impl Heat {
    pub fn total_bits(&self) -> f64 {
        self.bits.iter().map(|&b| b as f64).sum()
    }
    /// Mean bits per byte over `lo..hi` (clamped to the page), 0 for an empty range.
    pub fn mean(&self, lo: usize, hi: usize) -> f64 {
        let (lo, hi) = (lo.min(self.bits.len()), hi.min(self.bits.len()));
        if hi <= lo { 0.0 } else { self.bits[lo..hi].iter().map(|&b| b as f64).sum::<f64>() / (hi - lo) as f64 }
    }
    /// The share of literal bytes in `lo..hi`.
    pub fn literal_share(&self, lo: usize, hi: usize) -> f64 {
        let (lo, hi) = (lo.min(self.kind.len()), hi.min(self.kind.len()));
        if hi <= lo { 0.0 } else { self.kind[lo..hi].iter().filter(|&&k| k == Kind::Literal).count() as f64 / (hi - lo) as f64 }
    }
}

/// The window's largest distance (lgwin 16): dictionary references count from past it.
const MAX_DISTANCE: usize = (1 << 16) - 16;
/// kBrotliDictionarySizeBitsByLength
const DICT_SIZE_BITS: [u32; 25] = [0, 0, 0, 0, 10, 10, 11, 11, 10, 10, 10, 10, 10, 9, 9, 8, 7, 7, 8, 7, 7, 6, 6, 5, 5];

/// A distance's symbol and extra bits (NPOSTFIX 0, NDIRECT 0), with the last-distance ring.
fn distance_symbol(d: usize, ring: &[usize; 4]) -> (u16, u32) {
    if let Some(j) = ring.iter().position(|&r| r == d) {
        return (j as u16, 0);
    }
    let dist = d + 3;
    let nbits = (usize::BITS - 1 - dist.leading_zeros()) - 1;
    let prefix = (dist >> nbits) & 1;
    (16 + 2 * (nbits as u16 - 1) + prefix as u16, nbits)
}

fn context_type(mode: u8) -> ContextType {
    match mode {
        0 => ContextType::CONTEXT_LSB6,
        1 => ContextType::CONTEXT_MSB6,
        2 => ContextType::CONTEXT_UTF8,
        _ => ContextType::CONTEXT_SIGNED,
    }
}

struct Histogram<K: std::hash::Hash + Eq> {
    counts: HashMap<K, u32>,
    total: u32,
}

impl<K: std::hash::Hash + Eq> Histogram<K> {
    fn new() -> Self {
        Histogram { counts: HashMap::new(), total: 0 }
    }
    fn add(&mut self, k: K) {
        *self.counts.entry(k).or_insert(0) += 1;
        self.total += 1;
    }
    fn bits(&self, k: &K) -> f64 {
        (self.total as f64 / self.counts[k] as f64).log2()
    }
}

/// A copy or dictionary word as costed: the byte range it covers and its symbols.
struct CopyEvent {
    at: usize,
    len: usize,
    command: (u16, u16),
    distance: u16,
    extra: u32,
    kind: Kind,
    dist: usize,
    word: Option<(u8, u16, u8)>,
}

fn metablock_heat(data: &[u8], mb: &Metablock, bits: &mut [f32], kind: &mut [Kind], ring: &mut [usize; 4], refs: &mut Vec<Ref>) {
    let mode = context_type(mb.context_mode);
    let mut literals: Vec<(usize, u16)> = Vec::new(); // (position, cluster << 8 | byte)
    let mut copies: Vec<CopyEvent> = Vec::new();
    let mut pos = mb.start;
    let mut btype = 0usize;
    let mut inserted = 0usize;
    for c in &mb.commands {
        match c {
            Command::BlockSwitchLiteral(s) => btype = (s.0).0 as usize,
            Command::Literal(l) => {
                for i in pos..pos + l.data.len() {
                    let (p1, p2) = (if i >= 1 { data[i - 1] } else { 0 }, if i >= 2 { data[i - 2] } else { 0 });
                    let ctx = Context(p1, p2, mode) as usize;
                    let cluster = mb.literal_context_map.get(btype * 64 + ctx).copied().unwrap_or(0) as u16;
                    literals.push((i, cluster << 8 | data[i] as u16));
                    kind[i] = Kind::Literal;
                }
                inserted += l.data.len();
                pos += l.data.len();
            }
            Command::Copy(_) | Command::Dict(_) => {
                let len = command_len(c);
                let (copy_len, dist, k) = match c {
                    Command::Copy(cp) => (cp.num_bytes as usize, cp.distance as usize, Kind::Copy),
                    Command::Dict(d) => {
                        let offset = ((d.transform as usize) << DICT_SIZE_BITS[d.word_size as usize]) | d.word_id as usize;
                        (d.word_size as usize, pos.min(MAX_DISTANCE) + 1 + offset, Kind::Dict)
                    }
                    _ => unreachable!(),
                };
                let (ins, cp) = (GetInsertLengthCode(inserted), GetCopyLengthCode(copy_len));
                let (dsym, dextra) = distance_symbol(dist, ring);
                if k == Kind::Copy && dsym != 0 {
                    ring.copy_within(0..3, 1);
                    ring[0] = dist;
                }
                copies.push(CopyEvent {
                    at: pos,
                    len,
                    command: (ins, cp),
                    distance: dsym,
                    extra: kInsExtra[ins as usize] + kCopyExtra[cp as usize] + dextra,
                    kind: k,
                    dist,
                    word: match c {
                        Command::Dict(d) => Some((d.word_size, d.word_id as u16, d.transform)),
                        _ => None,
                    },
                });
                kind[pos..pos + len].fill(k);
                inserted = 0;
                pos += len;
            }
            _ => {}
        }
    }
    // p(byte | cluster)
    let (mut lit, mut per_cluster) = (Histogram::new(), Histogram::new());
    for &(_, s) in &literals {
        lit.add(s);
        per_cluster.add(s >> 8);
    }
    let literal_bits = |s: u16| (per_cluster.counts[&(s >> 8)] as f64 / lit.counts[&s] as f64).log2();
    for &(i, s) in &literals {
        bits[i] = literal_bits(s) as f32;
    }
    let (mut cmd, mut dst) = (Histogram::new(), Histogram::new());
    for e in &copies {
        cmd.add(e.command);
        dst.add(e.distance);
    }
    for e in &copies {
        let (c, d) = (cmd.bits(&e.command), dst.bits(&e.distance));
        let b = c + d + e.extra as f64;
        bits[e.at..e.at + e.len].fill((b / e.len as f64) as f32);
        refs.push(Ref { at: e.at, len: e.len, kind: e.kind, distance: e.dist, bits: b as f32, parts: (c as f32, d as f32, e.extra), word: e.word });
    }
}

/// The heat of page bytes (compress::page_bytes) under one encoder mode.
pub fn heat(data: &[u8], mode: Mode) -> Heat {
    let (stream, blocks) = compress::stream_logged(data, mode, 0);
    let mut bits = vec![0f32; data.len()];
    let mut kind = vec![Kind::Literal; data.len()];
    let mut ring = [4, 11, 15, 16];
    let mut refs = Vec::new();
    for mb in &blocks {
        metablock_heat(data, mb, &mut bits, &mut kind, &mut ring, &mut refs);
    }
    refs.sort_by_key(|r| r.at);
    Heat { bits, kind, refs, stream_bytes: stream.len() }
}

fn escape(b: u8) -> String {
    match b {
        b'<' => "&lt;".into(),
        b'>' => "&gt;".into(),
        b'&' => "&amp;".into(),
        b'\n' => "\u{21b5}\n".into(),
        32..=126 => (b as char).to_string(),
        _ => format!("\\x{b:02x}"),
    }
}

/// A page showing the heat: every byte coloured by its bits (white 0, red 8 and more), literals
/// underlined, dictionary words in italics; hover for the numbers.
pub fn html(data: &[u8], h: &Heat, title: &str) -> String {
    let est = h.total_bits() / 8.0;
    let mut by_kind = [(0usize, 0f64); 3];
    for (i, &k) in h.kind.iter().enumerate() {
        by_kind[k as usize].0 += 1;
        by_kind[k as usize].1 += h.bits[i] as f64;
    }
    let row = |name: &str, k: Kind| {
        let (n, b) = by_kind[k as usize];
        format!("<tr><td>{name}</td><td>{n}</td><td>{:.0}</td><td>{:.2}</td></tr>", b / 8.0, if n > 0 { b / n as f64 } else { 0.0 })
    };
    let mut out = format!(
        "<!DOCTYPE html><meta charset=utf-8><title>{title}</title><style>body{{font:13px monospace;background:#fff;color:#000}}\
         pre{{white-space:pre-wrap;word-break:break-all}}.l{{text-decoration:underline}}.d{{font-style:italic}}\
         table{{border-collapse:collapse}}td{{padding:0 8px;text-align:right}}</style>\
         <h3>{title}</h3><p>{} page bytes, stream {} bytes, estimate {est:.0} bytes (symbols only: no trees or headers)</p>\
         <table><tr><td></td><td>bytes</td><td>est. bytes</td><td>bits/byte</td></tr>{}{}{}</table><pre>",
        data.len(),
        h.stream_bytes,
        row("literals", Kind::Literal),
        row("copies", Kind::Copy),
        row("dictionary", Kind::Dict)
    );
    let mut i = 0;
    while i < data.len() {
        // a run of one kind and one colour step
        let step = |j: usize| ((h.bits[j].min(8.0) * 4.0) as u32, h.kind[j]);
        let s = step(i);
        let mut j = i + 1;
        while j < data.len() && step(j) == s && h.bits[j] == h.bits[i] {
            j += 1;
        }
        let t = (h.bits[i] / 8.0).min(1.0);
        let (g, cls) = ((255.0 * (1.0 - t)) as u8, match h.kind[i] {
            Kind::Literal => "l",
            Kind::Copy => "c",
            Kind::Dict => "d",
        });
        let text: String = data[i..j].iter().map(|&b| escape(b)).collect();
        out.push_str(&format!("<span class={cls} style=background:rgb(255,{g},{g}) title=\"{:.2} bits/byte, {:?}, at {i}\">{text}</span>", h.bits[i], h.kind[i]));
        i = j;
    }
    out.push_str("</pre>");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heat_estimate_is_near_the_stream() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots");
        for e in std::fs::read_dir(dir).unwrap() {
            let b = std::fs::read(e.unwrap().path()).unwrap();
            let page = &b[b.iter().position(|&c| c == b'\n').unwrap() + 1..];
            let h = heat(page, Mode::Generic);
            let est = h.total_bits() / 8.0;
            // the symbols only: below the stream, but most of it
            assert!(est < h.stream_bytes as f64 && est > h.stream_bytes as f64 * 0.75, "{est} against {}", h.stream_bytes);
        }
    }

    #[test]
    fn distance_symbols() {
        let ring = [4, 11, 15, 16];
        assert_eq!(distance_symbol(11, &ring), (1, 0));
        assert_eq!(distance_symbol(1, &ring), (16, 1));
        assert_eq!(distance_symbol(2, &ring), (16, 1));
        assert_eq!(distance_symbol(3, &ring), (17, 1));
        assert_eq!(distance_symbol(5, &ring), (18, 2));
    }
}


#[cfg(test)]
mod timing {
    use super::*;
    /// `cargo test --release --lib heat_timing -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn heat_timing() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots");
        let pages: Vec<Vec<u8>> = std::fs::read_dir(dir).unwrap().map(|e| { let b = std::fs::read(e.unwrap().path()).unwrap(); b[b.iter().position(|&c| c == b'\n').unwrap() + 1..].to_vec() }).filter(|p| p.len() > 8000).collect();
        for (name, f) in [("stream", (|p: &[u8]| { std::hint::black_box(compress::stream(p, Mode::Generic, 0)); }) as fn(&[u8])), ("logged", |p| { std::hint::black_box(compress::stream_logged(p, Mode::Generic, 0)); }), ("heat", |p| { std::hint::black_box(heat(p, Mode::Generic)); })] {
            let t = std::time::Instant::now();
            for _ in 0..5 { for p in &pages { f(p); } }
            println!("{name}: {:.2} ms", t.elapsed().as_secs_f64() * 1e3 / (5 * pages.len()) as f64);
        }
    }
}
