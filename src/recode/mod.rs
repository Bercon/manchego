//! The written file's last stage: a Brotli stream taken apart into what the encoder chose (its
//! parse, block types, context maps, prefix codes) and made smaller by changing those choices,
//! each change measured by the stream's exact bits (docs/BROTLI.md).
//!
//!   codes    prefix codes: lengths, the exact size of a description, the description
//!   finest   the smallest code for a histogram, its description counted
//!   read     a stream's choices, as a `Coding`
//!   mod      a `Coding`'s exact size and its stream
//!   state    a `Coding` with its symbols counted: what a change of the parse costs
//!   search   the changes
//!   follow   the coding of a page made into that of a page a little different
//!
//! Only for our streams: a 16-bit window, the empty metadata block, then one compressed metablock,
//! and all of the page within the window (`LONGEST`).

pub mod codes;
mod finest;
mod follow;
mod read;
mod search;
mod state;

pub use follow::{Coded, Follower};
pub use read::read;
pub use search::{another, improve, Effort};

use brotli::enc::histogram::{Context, ContextType};
pub use codes::Care;
use codes::{Bits, Code, Tables};
use std::collections::HashMap;
use std::sync::LazyLock;

/// Insert length codes: the first length and the extra bits.
const INSERT: [(u32, u32); 24] = [
    (0, 0), (1, 0), (2, 0), (3, 0), (4, 0), (5, 0), (6, 1), (8, 1), (10, 2), (14, 2), (18, 3), (26, 3),
    (34, 4), (50, 4), (66, 5), (98, 5), (130, 6), (194, 7), (322, 8), (578, 9), (1090, 10), (2114, 12), (6210, 14), (22594, 24),
];
/// Copy length codes.
const COPY: [(u32, u32); 24] = [
    (2, 0), (3, 0), (4, 0), (5, 0), (6, 0), (7, 0), (8, 0), (9, 0), (10, 1), (12, 1), (14, 2), (18, 2),
    (22, 3), (30, 3), (38, 4), (54, 4), (70, 5), (102, 5), (134, 6), (198, 7), (326, 8), (582, 9), (1094, 10), (2118, 24),
];
/// Block length codes.
const BLOCK: [(u32, u32); 26] = [
    (1, 2), (5, 2), (9, 2), (13, 2), (17, 3), (25, 3), (33, 3), (41, 3), (49, 4), (65, 4), (81, 4), (97, 4), (113, 5),
    (145, 5), (177, 5), (209, 5), (241, 6), (305, 6), (369, 7), (497, 8), (753, 9), (1265, 10), (2289, 11), (4337, 12), (8433, 13), (16625, 24),
];

/// The code of `v` in a table of (first value, extra bits).
fn code_of(table: &[(u32, u32)], v: u32) -> usize {
    table.partition_point(|&(first, _)| first <= v) - 1
}

/// `code_of` for the insert and the copy lengths, the common ones looked up.
fn insert_code(v: u32) -> usize {
    static LOW: [u8; 256] = low_codes(&INSERT);
    LOW.get(v as usize).map_or_else(|| code_of(&INSERT, v), |&c| c as usize)
}

const COPY_CODES: [u8; 256] = low_codes(&COPY);

fn copy_code(v: u32) -> usize {
    static LOW: [u8; 256] = COPY_CODES;
    LOW.get(v as usize).map_or_else(|| code_of(&COPY, v), |&c| c as usize)
}

const fn low_codes(table: &[(u32, u32); 24]) -> [u8; 256] {
    let mut out = [0; 256];
    let mut v = 0;
    let mut c = 0;
    while v < 256 {
        while c + 1 < 24 && table[c + 1].0 <= v as u32 {
            c += 1;
        }
        out[v] = c as u8;
        v += 1;
    }
    out
}

/// The insert-and-copy symbol of two length codes; under 128 the distance is the last one, unsaid.
const fn command_symbol(insert: usize, copy: usize, last_distance: bool) -> usize {
    let low = (copy & 7) | (insert & 7) << 3;
    if last_distance && insert < 8 && copy < 16 {
        return if copy < 8 { low } else { low | 64 };
    }
    // the cells of RFC 7932 section 5, by the high bits of both codes
    let cell = [[2, 3, 6], [4, 5, 8], [7, 9, 10]][insert >> 3][copy >> 3];
    cell << 6 | low
}

/// The literal contexts of a mode (LSB6, MSB6, UTF8, signed).
fn context(mode: u8, p1: u8, p2: u8) -> u8 {
    let mode = [ContextType::CONTEXT_LSB6, ContextType::CONTEXT_MSB6, ContextType::CONTEXT_UTF8, ContextType::CONTEXT_SIGNED][mode as usize];
    Context(p1, p2, mode)
}

/// The context of each place of the page.
fn contexts(mode: u8, data: &[u8]) -> Vec<u8> {
    // what the last byte says of it, and what the one before that does, looked up apart
    type Parts = ([u8; 256], [u8; 256]);
    static PARTS: LazyLock<[Parts; 4]> = LazyLock::new(|| [0, 1, 2, 3].map(|mode| (std::array::from_fn(|b| context(mode, b as u8, 0)), std::array::from_fn(|b| context(mode, 0, b as u8)))));
    let (last, before) = &PARTS[mode as usize];
    let mut out = Vec::with_capacity(data.len());
    out.extend(data.iter().take(1).map(|_| last[0]));
    out.extend(data.iter().take(data.len().min(2).saturating_sub(1)).map(|&b| last[b as usize]));
    out.extend(data[..data.len().max(1) - 1].windows(2).map(|w| last[w[1] as usize] | before[w[0] as usize]));
    out
}

/// The longest page: distances reach all of it.
pub const LONGEST: usize = (1 << 16) - 16;

/// The page and what its positions' costs are looked up from.
pub struct Page {
    pub data: Vec<u8>,
    /// per mode and position the literal's context
    contexts: [Vec<u8>; 4],
}

impl Page {
    pub fn new(data: &[u8]) -> Page {
        Page::with_modes(data.to_vec(), &[0, 1, 2, 3])
    }
    /// With the contexts of these modes alone.
    fn with_modes(data: Vec<u8>, modes: &[u8]) -> Page {
        let of = |mode| if modes.contains(&mode) { contexts(mode, &data) } else { Vec::new() };
        Page { contexts: [of(0), of(1), of(2), of(3)], data }
    }
}

/// A static dictionary word as copied: its length, and its number among the words of that length,
/// the transform above it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct Word {
    pub len: u8,
    pub id: u32,
}

impl Word {
    /// Its length, its index among the words of that length, and the transform.
    pub fn parts(&self) -> (u8, u16, u8) {
        let bits = read::word_bits(self.len as usize);
        (self.len, (self.id & ((1 << bits) - 1)) as u16, (self.id >> bits) as u8)
    }
}

/// Bytes the stream copies instead of spelling: from `distance` back, or a dictionary word.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Copy {
    pub at: u32,
    /// the page bytes it makes
    pub len: u32,
    /// 0: `word`
    pub distance: u32,
    pub word: Word,
}

impl Copy {
    pub fn end(&self) -> u32 {
        self.at + self.len
    }
}

/// One of the three symbol streams' block types: from a page position on, a type. A symbol belongs
/// to the last entry at or before where it starts (a command starts with its literals), so the
/// types stay where they are in the page when the parse around them changes.
pub type Blocks = Vec<(u32, u8)>;

/// Everything a metablock says besides its symbols' codes, which are chosen from it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Coding {
    pub postfix: u32,
    pub direct: u32,
    /// in page order, not overlapping; what they leave out is literals
    pub copies: Vec<Copy>,
    pub literal_blocks: Blocks,
    pub command_blocks: Blocks,
    pub distance_blocks: Blocks,
    /// a context mode per literal block type
    pub modes: Vec<u8>,
    /// 64 a literal block type
    pub literal_map: Vec<u8>,
    /// 4 a distance block type
    pub distance_map: Vec<u8>,
}

impl Coding {
    /// Literals alone, all in one code: what any page can be said with.
    pub fn plain() -> Coding {
        Coding {
            postfix: 0,
            direct: 0,
            copies: Vec::new(),
            literal_blocks: vec![(0, 0)],
            command_blocks: vec![(0, 0)],
            distance_blocks: vec![(0, 0)],
            modes: vec![2],
            literal_map: vec![0; 64],
            distance_map: vec![0; 4],
        }
    }

    /// Whether it says this page: its copies in order, each making the bytes that are there.
    pub fn fits(&self, page: &Page) -> bool {
        let data = &page.data;
        let mut last = 0;
        self.copies.iter().all(|c| {
            let (at, end) = (c.at as usize, c.end() as usize);
            let right = at >= last
                && end <= data.len()
                && match c.distance as usize {
                    0 => read::word_bytes(c.word).is_some_and(|b| b == data[at..end]),
                    d => d <= at && data[at..end].iter().zip(&data[at - d..]).all(|(a, b)| a == b),
                };
            last = end;
            right
        })
    }
}

/// The distance symbols' alphabet.
fn distance_alphabet(postfix: u32, direct: u32) -> usize {
    (16 + direct + (48 << postfix)) as usize
}

/// The extra bits of a distance symbol.
fn distance_extra(symbol: usize, postfix: u32, direct: u32) -> u32 {
    (symbol as u32).checked_sub(16 + direct).map_or(0, |s| 1 + (s >> (postfix + 1)))
}

/// A distance's symbol and extra bits (value, count), with the last distances (newest first).
fn distance_symbol(d: u32, ring: &[u32; 4], postfix: u32, direct: u32) -> (usize, u32, u32) {
    // most are far from all four: told by one branch
    let by = |r: u32| d.wrapping_sub(r).wrapping_add(3) <= 6;
    if !(by(ring[0]) | by(ring[1]) | (d == ring[2]) | (d == ring[3])) {
        return long_distance_symbol(d, postfix, direct);
    }
    for (k, &r) in ring.iter().enumerate() {
        if d == r {
            return (k, 0, 0);
        }
    }
    // the last two distances, 3 less to 3 more
    for (base, r) in [(4, ring[0]), (10, ring[1])] {
        if let Some(k) = [4, 2, 0, 0, 1, 3, 5].get(d.wrapping_sub(r).wrapping_add(3) as usize) {
            return (base + k, 0, 0);
        }
    }
    long_distance_symbol(d, postfix, direct)
}

fn long_distance_symbol(d: u32, postfix: u32, direct: u32) -> (usize, u32, u32) {
    if d <= direct {
        return (15 + d as usize, 0, 0);
    }
    let v = d - 1 - direct;
    let low = v & ((1 << postfix) - 1);
    let x = (v >> postfix) + 4;
    let bits = x.ilog2() - 1;
    let high = 2 * (bits - 1) + (x >> bits & 1);
    ((16 + direct + (high << postfix | low)) as usize, x & ((1 << bits) - 1), bits)
}

/// A value per symbol whose sum over a histogram tells it from others (splitmix64).
static MARKS: [[u64; 1024]; 3] = {
    let mut m = [[0; 1024]; 3];
    let mut k = 0;
    while k < 3 * 1024 {
        let mut z = (k as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        m[k / 1024][k % 1024] = z ^ (z >> 31);
        k += 1;
    }
    m
};

/// How often each symbol of one code is used.
#[derive(Clone, Debug)]
pub struct Histogram {
    counts: Vec<u32>,
    key: u64,
}

impl Histogram {
    fn new(alphabet: usize) -> Histogram {
        Histogram { counts: vec![0; alphabet], key: 0 }
    }
    fn clear(&mut self) {
        self.counts.fill(0);
        self.key = 0;
    }
    /// One use of `symbol` more or less.
    fn count(&mut self, kind: usize, symbol: usize, more: bool) {
        let m = MARKS[kind][symbol];
        if more {
            self.counts[symbol] += 1;
            self.key = self.key.wrapping_add(m);
        } else {
            self.counts[symbol] -= 1;
            self.key = self.key.wrapping_sub(m);
        }
    }
    /// The key, for counts made without it.
    fn set_key(&mut self, kind: usize) {
        self.key = self.counts.iter().zip(&MARKS[kind]).fold(0, |key, (&n, m)| key.wrapping_add(m.wrapping_mul(u64::from(n))));
    }
    /// What `Seen` knows its code's size by.
    fn key(&self, kind: usize, alphabet: usize) -> u64 {
        self.key.wrapping_mul(2 * kind as u64 + 1) ^ (alphabet as u64) << 40 ^ 0x55
    }
    /// The symbol of a command that only inserts, at the end: the copy after its literals is never
    /// made, so any copy length without extra bits will do, and the most used one costs least.
    fn tail_symbol(&self, insert: usize) -> usize {
        let options = (0..8).flat_map(|copy| [command_symbol(insert, copy, true), command_symbol(insert, copy, false)]);
        options.max_by_key(|&s| (self.counts[s], std::cmp::Reverse(s))).unwrap()
    }
}

/// The blocks of one symbol stream as sent: types numbered in order of first use, and lengths.
#[derive(Clone, Default)]
struct Split {
    /// (type as sent, symbols)
    blocks: Vec<(u8, u32)>,
    /// the coding's type each type as sent stands for
    types: Vec<u8>,
}

impl Split {
    fn clear(&mut self) {
        self.blocks.clear();
        self.types.clear();
    }
    /// A symbol of the coding's type `t`; its type as sent.
    fn add(&mut self, t: u8) -> usize {
        self.add_many(t, 1)
    }
    fn add_many(&mut self, t: u8, n: u32) -> usize {
        if n == 0 {
            return 0;
        }
        if let Some(last) = self.blocks.last_mut()
            && self.types[last.0 as usize] == t
        {
            last.1 += n;
            return last.0 as usize;
        }
        let k = self.types.iter().position(|&x| x == t).unwrap_or_else(|| {
            self.types.push(t);
            self.types.len() - 1
        });
        self.blocks.push((k as u8, n));
        k
    }
    /// The block type symbols, the length symbols and the extra bits of the lengths.
    fn symbols(&self) -> (Vec<usize>, Vec<usize>, u32) {
        let (mut last, mut before) = (1usize, 0usize);
        let mut types = Vec::with_capacity(self.blocks.len());
        for &(t, _) in &self.blocks {
            let t = t as usize;
            types.push(if t == last + 1 { 1 } else if t == before { 0 } else { t + 2 });
            (before, last) = (last, t);
        }
        let lengths: Vec<usize> = self.blocks.iter().map(|b| code_of(&BLOCK, b.1)).collect();
        let extra = lengths.iter().map(|&c| BLOCK[c].1).sum();
        (types, lengths, extra)
    }
}

/// The bits of a number of types or trees (1 to 256).
fn number_bits(n: usize) -> u32 {
    if n == 1 { 1 } else { 4 + (n - 1).ilog2() }
}

fn put_number(out: &mut Bits, n: usize) {
    if n == 1 {
        out.put(0, 1);
    } else {
        let bits = (n - 1).ilog2();
        out.put(1, 1);
        out.put(u64::from(bits), 3);
        out.put((n - 1 - (1 << bits)) as u64, bits);
    }
}

/// A context map's symbols: runs of zeros up to 2^most long as one symbol with extra bits.
fn map_symbols(map: &[u8], most: u32) -> Vec<(usize, u32, u32)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < map.len() {
        if map[i] != 0 {
            out.push((map[i] as usize + most as usize, 0, 0));
            i += 1;
            continue;
        }
        let mut n = 1u32;
        while i + (n as usize) < map.len() && map[i + n as usize] == 0 {
            n += 1;
        }
        i += n as usize;
        while n > 0 {
            if most == 0 {
                out.push((0, 0, 0));
                n -= 1;
            } else {
                let k = n.ilog2().min(most);
                let run = n.min((2 << k) - 1);
                out.push((k as usize, run - (1 << k), k));
                n -= run;
            }
        }
    }
    out
}

fn move_to_front(map: &[u8]) -> Vec<u8> {
    let mut order: Vec<u8> = (0..=255).collect();
    map.iter()
        .map(|&v| {
            let k = order.iter().position(|&x| x == v).unwrap();
            order.remove(k);
            order.insert(0, v);
            k as u8
        })
        .collect()
}

/// A context map's bits over its quickly chosen code's least for its form to be measured with care.
const FORMS: u32 = 20;

/// How a context map of `trees` clusters is sent: the bits, whether move-to-front, the zero runs.
fn map_form(tables: &mut Tables, map: &[u8], trees: usize, care: Care) -> (u32, bool, u32) {
    let mtf = move_to_front(map);
    let mut forms = Vec::new();
    for (front, m) in [(true, mtf.as_slice()), (false, map)] {
        let longest = m.split(|&v| v != 0).map(<[u8]>::len).max().unwrap_or(0) as u32;
        for most in 0..=if longest == 0 { 0 } else { longest.ilog2() } {
            let symbols = map_symbols(m, most);
            let alphabet = trees + most as usize;
            let mut counts = vec![0u32; alphabet];
            for s in &symbols {
                counts[s.0] += 1;
            }
            let rest = 1 + if most > 0 { 4 } else { 0 } + symbols.iter().map(|s| s.2).sum::<u32>() + 1;
            forms.push((rest + tables.bits(&counts, alphabet, Care::Quick), front, most, rest, counts));
        }
    }
    let least = forms.iter().map(|f| f.0).min().unwrap();
    if care != Care::Quick {
        for f in &mut forms {
            f.0 = if f.0 <= least + FORMS { f.3 + tables.bits(&f.4, f.4.len(), care) } else { u32::MAX };
        }
    }
    // (the first of the least)
    let f = forms.iter().min_by_key(|f| f.0).unwrap();
    (f.0, f.1, f.2)
}

/// The symbols of a coding, counted.
#[derive(Default)]
struct Counted {
    literals: Vec<Histogram>,
    commands: Vec<Histogram>,
    distances: Vec<Histogram>,
    literal_split: Split,
    command_split: Split,
    distance_split: Split,
    /// the maps as sent: unused contexts as the one before, clusters in order of first use
    literal_map: Vec<u8>,
    distance_map: Vec<u8>,
    /// the clusters' numbers as sent, and back
    literal_trees: Vec<u8>,
    distance_trees: Vec<u8>,
    extra: u32,
    /// the insert-only command at the end, as (command type, symbol)
    tail: Option<(usize, usize)>,
    used_literal: Vec<bool>,
    used_distance: Vec<bool>,
}

/// The sizes of codes and maps met before, by a hash of what they are for.
#[derive(Default)]
struct Seen(HashMap<u64, u32, std::hash::BuildHasherDefault<Same>>);

impl Seen {
    fn get(&mut self, key: u64, make: impl FnOnce() -> u32) -> u32 {
        // a few MB a thread at most
        if self.0.len() >= 1 << 17 {
            self.0.clear();
        }
        *self.0.entry(key).or_insert_with(make)
    }
}

/// The keys are hashes already.
#[derive(Default)]
struct Same(u64);
impl std::hash::Hasher for Same {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, _: &[u8]) {
        unreachable!("u64 keys only")
    }
    fn write_u64(&mut self, v: u64) {
        self.0 = v;
    }
}

/// What `Seen` knows a context map's size by.
fn map_key(map: &[u8], trees: usize, care: Care) -> u64 {
    map.iter().fold(trees as u64, |h, &v| (h ^ u64::from(v)).wrapping_mul(0x100_0000_01b3).rotate_left(23)) ^ (care as u64) << 62
}

fn split_bits(tables: &mut Tables, s: &Split, care: Care) -> u32 {
    let n = s.types.len();
    let mut bits = number_bits(n);
    if n > 1 {
        let (types, lengths, extra) = s.symbols();
        let mut t = vec![0u32; n + 2];
        let mut l = [0u32; 26];
        // the first block's type isn't sent
        for &x in &types[1..] {
            t[x] += 1;
        }
        for &x in &lengths {
            l[x] += 1;
        }
        bits += tables.bits(&t, n + 2, care) + tables.bits(&l, 26, care) + extra;
    }
    bits
}

/// What the symbols of a stream cost, in bits.
pub struct Costs {
    /// per page position the literal's, 0 in a copy
    pub literals: Vec<u8>,
    /// per copy: the insert-and-copy symbol, the distance symbol, the extra bits
    pub copies: Vec<(u32, u32, u32)>,
}

/// Measures codings from scratch, and writes them.
#[derive(Default)]
pub struct Meter {
    counted: Counted,
    tables: Tables,
    seen: Seen,
    pub care: Care,
}

/// The type at each place of a page, walked forwards.
struct Walker<'a> {
    blocks: &'a [(u32, u8)],
    k: usize,
}

impl Walker<'_> {
    fn at(&mut self, pos: u32) -> u8 {
        while self.k + 1 < self.blocks.len() && self.blocks[self.k + 1].0 <= pos {
            self.k += 1;
        }
        self.blocks[self.k].1
    }
}

/// The map as sent: an unused context takes the cluster before it, and the clusters are numbered
/// in order of first use (`trees`: the coding's cluster of each).
fn sent_map(map: &[u8], types: &[u8], per: usize, used: &[bool], trees: &mut Vec<u8>, out: &mut Vec<u8>) {
    trees.clear();
    out.clear();
    let first = types.iter().enumerate().flat_map(|(k, &t)| (0..per).map(move |c| (k, t as usize, c))).find(|&(k, _, c)| used[k * per + c]).map_or(0, |(_, t, c)| map[t * per + c]);
    let mut last = 0u8;
    trees.push(first);
    for (k, &t) in types.iter().enumerate() {
        for c in 0..per {
            if used[k * per + c] {
                let cluster = map[t as usize * per + c];
                last = trees.iter().position(|&x| x == cluster).unwrap_or_else(|| {
                    trees.push(cluster);
                    trees.len() - 1
                }) as u8;
            }
            out.push(last);
        }
    }
}

impl Meter {
    /// One with the best codes, as the written file has them.
    pub fn best() -> Meter {
        Meter { care: Care::Best, ..Meter::default() }
    }

    /// Counts the symbols of `c`.
    fn count(&mut self, page: &Page, c: &Coding) {
        let n = &mut self.counted;
        let alphabet = distance_alphabet(c.postfix, c.direct);
        let sized = |h: &mut Vec<Histogram>, k: usize, size: usize| {
            for x in h.iter_mut().take(k) {
                if x.counts.len() == size { x.clear() } else { *x = Histogram::new(size) }
            }
            while h.len() < k {
                h.push(Histogram::new(size));
            }
        };
        let clusters = |m: &[u8]| m.iter().max().map_or(1, |&x| x as usize + 1);
        sized(&mut n.literals, clusters(&c.literal_map), 256);
        sized(&mut n.commands, c.command_blocks.iter().map(|b| b.1 as usize + 1).max().unwrap_or(1), 704);
        sized(&mut n.distances, clusters(&c.distance_map), alphabet);
        n.literal_split.clear();
        n.command_split.clear();
        n.distance_split.clear();
        n.used_literal.clear();
        n.used_literal.resize(c.modes.len() * 64, false);
        n.used_distance.clear();
        n.used_distance.resize(c.distance_map.len(), false);
        n.extra = 0;
        n.tail = None;
        let mut literal_at = Walker { blocks: &c.literal_blocks, k: 0 };
        let mut command_at = Walker { blocks: &c.command_blocks, k: 0 };
        let mut distance_at = Walker { blocks: &c.distance_blocks, k: 0 };
        let mut ring = [4u32, 11, 15, 16];
        let mut pos = 0u32;
        let end = page.data.len() as u32;
        let mut k = 0;
        while pos < end {
            let copy = c.copies.get(k);
            k += 1;
            let to = copy.map_or(end, |x| x.at);
            // the literals
            for p in pos..to {
                let t = literal_at.at(p) as usize;
                let sent = n.literal_split.add(t as u8);
                let ctx = page.contexts[c.modes[t] as usize][p as usize] as usize;
                n.used_literal[sent * 64 + ctx] = true;
                n.literals[c.literal_map[t * 64 + ctx] as usize].count(0, page.data[p as usize] as usize, true);
            }
            let insert = insert_code(to - pos);
            n.extra += INSERT[insert].1;
            let command = command_at.at(pos) as usize;
            n.command_split.add(command as u8);
            let Some(x) = copy else {
                n.tail = Some((command, insert));
                break;
            };
            let said = if x.distance == 0 { u32::from(x.word.len) } else { x.len };
            let copy_code = copy_code(said);
            n.extra += COPY[copy_code].1;
            let (d, _, bits) = if x.distance == 0 { long_distance_symbol(x.at + 1 + x.word.id, c.postfix, c.direct) } else { distance_symbol(x.distance, &ring, c.postfix, c.direct) };
            let s = command_symbol(insert, copy_code, d == 0);
            n.commands[command].count(1, s, true);
            if s >= 128 {
                let t = distance_at.at(x.at) as usize;
                let sent = n.distance_split.add(t as u8);
                let ctx = (said as usize - 2).min(3);
                n.used_distance[sent * 4 + ctx] = true;
                n.distances[c.distance_map[t * 4 + ctx] as usize].count(2, d, true);
                n.extra += bits;
            }
            if x.distance != 0 && d != 0 {
                ring = [x.distance, ring[0], ring[1], ring[2]];
            }
            pos = x.end();
        }
        if let Some((t, insert)) = n.tail {
            let s = n.commands[t].tail_symbol(insert);
            n.commands[t].count(1, s, true);
            n.tail = Some((t, s));
        }
        for s in [&mut n.literal_split, &mut n.command_split, &mut n.distance_split] {
            if s.blocks.is_empty() {
                s.types.push(0);
            }
        }
        sent_map(&c.literal_map, &n.literal_split.types, 64, &n.used_literal, &mut n.literal_trees, &mut n.literal_map);
        sent_map(&c.distance_map, &n.distance_split.types, 4, &n.used_distance, &mut n.distance_trees, &mut n.distance_map);
    }

    /// The exact bits of the stream `c` gives.
    pub fn bits(&mut self, page: &Page, c: &Coding) -> u32 {
        self.count(page, c);
        let (n, tables, seen, care) = (&self.counted, &mut self.tables, &mut self.seen, self.care);
        let mut bits = HEADER + n.extra + 2 + 4 + 2 * n.literal_split.types.len() as u32;
        for s in [&n.literal_split, &n.command_split, &n.distance_split] {
            bits += split_bits(tables, s, care);
        }
        for (map, trees) in [(&n.literal_map, &n.literal_trees), (&n.distance_map, &n.distance_trees)] {
            bits += number_bits(trees.len());
            if trees.len() > 1 {
                bits += seen.get(map_key(map, trees.len(), care), || map_form(tables, map, trees.len(), care).0);
            }
        }
        let alphabet = distance_alphabet(c.postfix, c.direct);
        for (kind, trees, h, alphabet) in [(0, &n.literal_trees, &n.literals, 256), (1, &n.command_split.types, &n.commands, 704), (2, &n.distance_trees, &n.distances, alphabet)] {
            for &t in trees {
                let h = &h[t as usize];
                bits += seen.get(h.key(kind, alphabet) ^ (care as u64) << 62, || tables.bits(&h.counts, alphabet, care));
            }
        }
        bits
    }

    /// The bits of the symbols of `c`'s stream.
    pub fn costs(&mut self, page: &Page, c: &Coding) -> Costs {
        self.count(page, c);
        let (n, tables, care) = (&self.counted, &mut self.tables, self.care);
        let alphabet = distance_alphabet(c.postfix, c.direct);
        let mut lengths = |h: &[Histogram], alphabet: usize| h.iter().map(|h| tables.code(&h.counts, alphabet, care).0.lengths).collect::<Vec<_>>();
        let (literals, commands, distances) = (lengths(&n.literals, 256), lengths(&n.commands, 704), lengths(&n.distances, alphabet));
        let mut out = Costs { literals: vec![0; page.data.len()], copies: Vec::with_capacity(c.copies.len()) };
        let mut at = [&c.literal_blocks, &c.command_blocks, &c.distance_blocks].map(|blocks| Walker { blocks, k: 0 });
        let mut ring = [4u32, 11, 15, 16];
        let mut pos = 0u32;
        for to in c.copies.iter().map(Some).chain([None]) {
            for p in pos..to.map_or(page.data.len() as u32, |x| x.at) {
                let t = at[0].at(p) as usize;
                let cluster = c.literal_map[t * 64 + page.contexts[c.modes[t] as usize][p as usize] as usize];
                out.literals[p as usize] = literals[cluster as usize][page.data[p as usize] as usize];
            }
            let Some(x) = to else { break };
            let said = if x.distance == 0 { u32::from(x.word.len) } else { x.len };
            let (insert, copy) = (insert_code(x.at - pos), copy_code(said));
            let (d, _, bits) = if x.distance == 0 { long_distance_symbol(x.at + 1 + x.word.id, c.postfix, c.direct) } else { distance_symbol(x.distance, &ring, c.postfix, c.direct) };
            let s = command_symbol(insert, copy, d == 0);
            let mut parts = (u32::from(commands[at[1].at(pos) as usize][s]), 0, INSERT[insert].1 + COPY[copy].1);
            if s >= 128 {
                let cluster = c.distance_map[at[2].at(x.at) as usize * 4 + (said as usize - 2).min(3)];
                parts.1 = u32::from(distances[cluster as usize][d]);
                parts.2 += bits;
            }
            out.copies.push(parts);
            if x.distance != 0 && d != 0 {
                ring = [x.distance, ring[0], ring[1], ring[2]];
            }
            pos = x.end();
        }
        out
    }

    /// The stream `c` gives.
    pub fn stream(&mut self, page: &Page, c: &Coding) -> Vec<u8> {
        self.count(page, c);
        let (n, care) = (&self.counted, self.care);
        let mut out = Bits::default();
        // the window, the empty metadata block's header, to the next byte
        out.put(0x0c, 8);
        let len = page.data.len();
        let nibbles = if len <= 1 << 16 { 4 } else { 5 };
        out.put(1, 1);
        out.put(0, 1);
        out.put(nibbles - 4, 2);
        out.put(len as u64 - 1, nibbles as u32 * 4);
        // the block types
        struct Switches {
            types: Vec<usize>,
            lengths: Vec<usize>,
            codes: Option<(Code, Code)>,
            left: u32,
            k: usize,
        }
        let tables = &mut self.tables;
        let mut switches = [&n.literal_split, &n.command_split, &n.distance_split].map(|s| {
            let (types, lengths, _) = s.symbols();
            let many = s.types.len();
            put_number(&mut out, many);
            let mut codes = None;
            let left = s.blocks.first().map_or(0, |b| b.1);
            if many > 1 {
                let mut t = vec![0u32; many + 2];
                let mut l = [0u32; 26];
                for &x in &types[1..] {
                    t[x] += 1;
                }
                for &x in &lengths {
                    l[x] += 1;
                }
                let t = tables.code(&t, many + 2, care).0;
                let l = tables.code(&l, 26, care).0;
                t.write(&mut out);
                l.write(&mut out);
                l.put(&mut out, lengths[0]);
                out.put(u64::from(left - BLOCK[lengths[0]].0), BLOCK[lengths[0]].1);
                codes = Some((t, l));
            }
            Switches { types, lengths, codes, left, k: 0 }
        });
        let splits = [&n.literal_split, &n.command_split, &n.distance_split];
        // before a symbol of a stream: its block's switch where one ends; its type as sent
        let mut next = |out: &mut Bits, which: usize| -> usize {
            let s = &mut switches[which];
            if s.left == 0 {
                s.k += 1;
                s.left = splits[which].blocks[s.k].1;
                let (t, l) = s.codes.as_ref().unwrap();
                t.put(out, s.types[s.k]);
                l.put(out, s.lengths[s.k]);
                let (first, bits) = BLOCK[s.lengths[s.k]];
                out.put(u64::from(s.left - first), bits);
            }
            s.left -= 1;
            splits[which].blocks[s.k].0 as usize
        };
        out.put(u64::from(c.postfix), 2);
        out.put(u64::from(c.direct >> c.postfix), 4);
        for &t in &n.literal_split.types {
            out.put(u64::from(c.modes[t as usize]), 2);
        }
        for (map, trees) in [(&n.literal_map, &n.literal_trees), (&n.distance_map, &n.distance_trees)] {
            put_number(&mut out, trees.len());
            if trees.len() > 1 {
                let (_, front, most) = map_form(tables, map, trees.len(), care);
                out.put(u64::from(most > 0), 1);
                if most > 0 {
                    out.put(u64::from(most) - 1, 4);
                }
                let symbols = if front { map_symbols(&move_to_front(map), most) } else { map_symbols(map, most) };
                let alphabet = trees.len() + most as usize;
                let mut counts = vec![0u32; alphabet];
                for s in &symbols {
                    counts[s.0] += 1;
                }
                let code = tables.code(&counts, alphabet, care).0;
                code.write(&mut out);
                for &(s, extra, bits) in &symbols {
                    code.put(&mut out, s);
                    out.put(u64::from(extra), bits);
                }
                out.put(u64::from(front), 1);
            }
        }
        let alphabet = distance_alphabet(c.postfix, c.direct);
        let mut write = |trees: &[u8], h: &[Histogram], alphabet: usize| -> Vec<Code> {
            trees
                .iter()
                .map(|&t| {
                    let code = tables.code(&h[t as usize].counts, alphabet, care).0;
                    code.write(&mut out);
                    code
                })
                .collect()
        };
        let literals = write(&n.literal_trees, &n.literals, 256);
        let commands = write(&n.command_split.types, &n.commands, 704);
        let distances = write(&n.distance_trees, &n.distances, alphabet);
        // the commands
        let mut ring = [4u32, 11, 15, 16];
        let mut pos = 0u32;
        let mut k = 0;
        while (pos as usize) < len {
            let copy = c.copies.get(k);
            k += 1;
            let to = copy.map_or(len as u32, |x| x.at);
            let insert = insert_code(to - pos);
            let t = next(&mut out, 1);
            let insert_extra = (u64::from(to - pos - INSERT[insert].0), INSERT[insert].1);
            let mut distance = None;
            match copy {
                None => {
                    commands[t].put(&mut out, n.tail.unwrap().1);
                    out.put(insert_extra.0, insert_extra.1);
                }
                Some(x) => {
                    let said = if x.distance == 0 { u32::from(x.word.len) } else { x.len };
                    let code = copy_code(said);
                    let d = if x.distance == 0 { long_distance_symbol(x.at + 1 + x.word.id, c.postfix, c.direct) } else { distance_symbol(x.distance, &ring, c.postfix, c.direct) };
                    let s = command_symbol(insert, code, d.0 == 0);
                    commands[t].put(&mut out, s);
                    out.put(insert_extra.0, insert_extra.1);
                    out.put(u64::from(said - COPY[code].0), COPY[code].1);
                    if s >= 128 {
                        distance = Some((d, (said as usize - 2).min(3)));
                    }
                    if x.distance != 0 && d.0 != 0 {
                        ring = [x.distance, ring[0], ring[1], ring[2]];
                    }
                }
            }
            for p in pos..to {
                let t = next(&mut out, 0);
                let mode = c.modes[n.literal_split.types[t] as usize] as usize;
                let tree = n.literal_map[t * 64 + page.contexts[mode][p as usize] as usize] as usize;
                literals[tree].put(&mut out, page.data[p as usize] as usize);
            }
            if let Some(((d, extra, bits), ctx)) = distance {
                let t = next(&mut out, 2);
                distances[n.distance_map[t * 4 + ctx] as usize].put(&mut out, d);
                out.put(u64::from(extra), bits);
            }
            pos = copy.map_or(len as u32, Copy::end);
        }
        out.bytes
    }
}

/// The bits before the block types: the window and the empty metadata block (a byte), and the
/// metablock's header (ISLAST, ISLASTEMPTY, MNIBBLES, MLEN of a page of 64 KB or less).
const HEADER: u32 = 8 + 1 + 1 + 2 + 16;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compress::{self, Mode};

    fn decoded(stream: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        brotli::BrotliDecompress(&mut &stream[..], &mut out).unwrap();
        out
    }

    #[test]
    fn streams_read_back_and_written_again() {
        for data in compress::test_pages() {
            let page = Page::new(&data);
            for mode in compress::MODES {
                let stream = compress::stream(&data, mode, 0);
                let c = read(&stream, &data).unwrap();
                let mut m = Meter::best();
                let bits = m.bits(&page, &c);
                let again = m.stream(&page, &c);
                assert!(decoded(&again) == data);
                assert_eq!(again.len(), bits.div_ceil(8) as usize);
                assert!(again.len() <= stream.len(), "{mode:?}");
                assert!(read(&again, &data).unwrap().copies == c.copies);
            }
        }
    }

    /// The search: every step's bits checked against the whole count (`anneal`), a smaller stream
    /// of the same page, the same on every run.
    #[test]
    fn improved_streams_are_smaller_and_the_same_page() {
        let pages = compress::test_pages();
        let data = pages.iter().min_by_key(|p| p.len()).unwrap();
        let page = Page::new(data);
        let c = read(&compress::stream(data, Mode::Generic, 0), data).unwrap();
        let effort = Effort { chains: 4, steps: 4_000 };
        let better = improve(&page, std::slice::from_ref(&c), effort);
        assert!(better == improve(&page, std::slice::from_ref(&c), effort));
        let mut m = Meter::best();
        assert!(m.bits(&page, &better) < m.bits(&page, &c));
        assert!(decoded(&m.stream(&page, &better)) == *data);
    }

    #[test]
    fn contexts_by_their_parts() {
        let data: Vec<u8> = (0..=255u8).flat_map(|a| (0..=255u8).flat_map(move |b| [a, b])).collect();
        for mode in 0..4 {
            let at = |i: usize| if i == 0 { 0 } else { data[i - 1] };
            let whole: Vec<u8> = (0..data.len()).map(|i| context(mode, at(i), at(i.max(1) - 1))).collect();
            assert!(contexts(mode, &data) == whole, "mode {mode}");
            for n in 0..4 {
                assert!(contexts(mode, &data[600..600 + n]) == (0..n).map(|i| context(mode, if i > 0 { data[599 + i] } else { 0 }, if i > 1 { data[598 + i] } else { 0 })).collect::<Vec<_>>());
            }
        }
    }

    /// Blocks of several types and maps of several clusters in all three streams: what the
    /// encoder seldom makes of a small page.
    #[test]
    fn streams_with_blocks_and_maps() {
        let pages = compress::test_pages();
        let data = &pages[0];
        let page = Page::new(data);
        let mut c = read(&compress::stream(data, Mode::Generic, 0), data).unwrap();
        let n = data.len() as u32;
        let (third, half) = (n / 3, n / 2);
        c.modes = vec![2, 0, 1];
        c.literal_blocks = vec![(0, 0), (100, 1), (third, 2), (half, 0), (half + 50, 1)];
        c.literal_map = (0..192).map(|k| (k * 7 % 5) as u8).collect();
        c.command_blocks = vec![(0, 0), (third, 1), (half, 0)];
        c.distance_blocks = vec![(0, 0), (half, 1)];
        c.distance_map = vec![0, 1, 1, 2, 2, 0, 1, 1];
        (c.postfix, c.direct) = (1, 4);
        let mut m = Meter::best();
        let stream = m.stream(&page, &c);
        assert_eq!(stream.len(), m.bits(&page, &c).div_ceil(8) as usize);
        assert!(decoded(&stream) == *data);
        let again = read(&stream, data).unwrap();
        assert!(m.stream(&page, &again) == stream);
    }
    /// Edits like the search's, each followed from the last page's coding: the stream is the new
    /// page's, and its bits are those of the whole count.
    #[test]
    fn codings_follow_their_page() {
        let pages = compress::test_pages();
        let mut f = Follower::default();
        let mut rand = crate::rng::Rng::new(7);
        for data in [&pages[0], pages.iter().min_by_key(|p| p.len()).unwrap()] {
            let c = read(&compress::stream(data, Mode::Generic, 0), data).unwrap();
            let mut now = Coded::new(data, c, &mut f);
            for turn in 0..60 {
                let mut d = now.data.clone();
                let at = rand.below(d.len() - 300);
                let n = 1 + rand.below(100);
                match turn % 6 {
                    0 => d[at..].iter_mut().take(300).filter(|b| **b == b'a').for_each(|b| *b = b'q'),
                    1 => d[at..at + 2 * n].rotate_left(n),
                    2 => drop(d.drain(at..at + n)),
                    3 => {
                        let part = d[at..at + n].to_vec();
                        let to = rand.below(d.len());
                        d.splice(to..to, part);
                    }
                    4 => d.insert(at, b'~'),
                    _ => {}
                }
                let next = now.follow(d.clone(), &mut f);
                let next = if turn % 2 == 0 { next.refine(turn, 20, &mut f) } else { next };
                assert!(next.data == d);
                let page = Page::new(&d);
                assert_eq!(next.bits, Meter::default().bits(&page, &next.coding), "turn {turn}");
                let stream = Meter::default().stream(&page, &next.coding);
                assert_eq!(stream.len(), next.bits.div_ceil(8) as usize, "turn {turn}");
                assert!(decoded(&stream) == d, "turn {turn}");
                now = next;
            }
        }
    }

    /// A coding fits the page it is of and no other; the plain one fits, and says, any.
    #[test]
    fn codings_fit_their_page() {
        let pages = compress::test_pages();
        for data in &pages {
            let page = Page::new(data);
            let c = read(&compress::stream(data, Mode::Generic, 0), data).unwrap();
            assert!(c.fits(&page) && Coding::plain().fits(&page));
            assert!(decoded(&Meter::default().stream(&page, &Coding::plain())) == *data);
            let first = c.copies[0];
            let mut other = data.clone();
            other[first.at as usize] ^= 1;
            // (the byte may be the source of a copy too, but the first one's own copy is wrong now)
            assert!(!c.fits(&Page::new(&other)) && !c.fits(&Page::new(&data[..data.len() / 2])));
        }
    }

    /// A page followed to itself keeps its coding.
    #[test]
    fn a_page_unchanged_keeps_its_coding() {
        let data = &compress::test_pages()[0];
        let c = read(&compress::stream(data, Mode::Generic, 0), data).unwrap();
        let mut f = Follower::default();
        let now = Coded::new(data, c, &mut f);
        let same = now.follow(data.clone(), &mut f);
        assert!(same.coding == now.coding && same.bits == now.bits);
    }
}
