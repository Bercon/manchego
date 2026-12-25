//! Symbols counted, and the sizes of what is said of them: for the whole count (`meter`) and for the
//! changes (`state`).

use super::codes::{Bits, Care, Tables};
use super::symbols::{BLOCK, code_of, command_symbol};
use std::collections::HashMap;

/// A value per symbol whose sum over a histogram tells it from others (splitmix64).
pub static MARKS: [[u64; 1024]; 3] = {
    let mut m = [[0; 1024]; 3];
    let (mut k, mut x) = (0, 0);
    while k < 3 * 1024 {
        m[k / 1024][k % 1024] = crate::rng::splitmix(&mut x);
        k += 1;
    }
    m
};

/// How often each symbol of one code is used.
#[derive(Clone, Debug)]
pub struct Histogram {
    pub counts: Vec<u32>,
    pub key: u64,
}

impl Histogram {
    pub fn new(alphabet: usize) -> Histogram {
        Histogram { counts: vec![0; alphabet], key: 0 }
    }
    pub fn clear(&mut self) {
        self.counts.fill(0);
        self.key = 0;
    }
    /// One use of `symbol` more or less.
    pub fn count(&mut self, kind: usize, symbol: usize, more: bool) {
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
    pub fn set_key(&mut self, kind: usize) {
        self.key = self.counts.iter().zip(&MARKS[kind]).fold(0, |key, (&n, m)| key.wrapping_add(m.wrapping_mul(u64::from(n))));
    }
    /// What `Seen` knows its code's size by.
    pub fn key(&self, kind: usize, alphabet: usize) -> u64 {
        self.key.wrapping_mul(2 * kind as u64 + 1) ^ (alphabet as u64) << 40 ^ 0x55
    }
    /// The symbol of a command that only inserts, at the end: the copy after its literals is never
    /// made, so any copy length without extra bits will do, and the most used one costs least.
    pub fn tail_symbol(&self, insert: usize) -> usize {
        let options = (0..8).flat_map(|copy| [command_symbol(insert, copy, true), command_symbol(insert, copy, false)]);
        options.max_by_key(|&s| (self.counts[s], std::cmp::Reverse(s))).unwrap()
    }
}

/// The blocks of one symbol stream as sent: types numbered in order of first use, and lengths.
#[derive(Clone, Default)]
pub struct Split {
    /// (type as sent, symbols)
    pub blocks: Vec<(u8, u32)>,
    /// the coding's type each type as sent stands for
    pub types: Vec<u8>,
}

impl Split {
    pub fn clear(&mut self) {
        self.blocks.clear();
        self.types.clear();
    }
    /// A symbol of the coding's type `t`; its type as sent.
    pub fn add(&mut self, t: u8) -> usize {
        self.add_many(t, 1)
    }
    pub fn add_many(&mut self, t: u8, n: u32) -> usize {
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
    pub fn symbols(&self) -> (Vec<usize>, Vec<usize>, u32) {
        let (mut last, mut before) = (1usize, 0usize);
        let mut types = Vec::with_capacity(self.blocks.len());
        for &(t, _) in &self.blocks {
            let t = t as usize;
            types.push(if t == last + 1 {
                1
            } else if t == before {
                0
            } else {
                t + 2
            });
            (before, last) = (last, t);
        }
        let lengths: Vec<usize> = self.blocks.iter().map(|b| code_of(&BLOCK, b.1)).collect();
        let extra = lengths.iter().map(|&c| BLOCK[c].1).sum();
        (types, lengths, extra)
    }
}

/// How often each symbol of `Split::symbols` is sent, for `many` types.
pub fn switch_counts(types: &[usize], lengths: &[usize], many: usize) -> (Vec<u32>, [u32; 26]) {
    let mut t = vec![0u32; many + 2];
    let mut l = [0u32; 26];
    // the first block's type isn't sent
    for &x in &types[1..] {
        t[x] += 1;
    }
    for &x in lengths {
        l[x] += 1;
    }
    (t, l)
}

/// The bits of a number of types or trees (1 to 256).
pub fn number_bits(n: usize) -> u32 {
    if n == 1 { 1 } else { 4 + (n - 1).ilog2() }
}

pub fn put_number(out: &mut Bits, n: usize) {
    if n == 1 {
        out.put(0, 1);
    } else {
        let bits = (n - 1).ilog2();
        out.put(1, 1);
        out.put(u64::from(bits), 3);
        out.put((n - 1 - (1 << bits)) as u64, bits);
    }
}

/// The sizes of codes and maps met before, by a hash of what they are for.
#[derive(Default)]
pub struct Seen(HashMap<u64, u32, std::hash::BuildHasherDefault<Same>>);

impl Seen {
    pub fn get(&mut self, key: u64, make: impl FnOnce() -> u32) -> u32 {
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
pub fn map_key(map: &[u8], trees: usize, care: Care) -> u64 {
    map.iter().fold(trees as u64, |h, &v| (h ^ u64::from(v)).wrapping_mul(0x100_0000_01b3).rotate_left(23)) ^ (care as u64) << 62
}

pub fn split_bits(tables: &mut Tables, s: &Split, care: Care) -> u32 {
    let n = s.types.len();
    let mut bits = number_bits(n);
    if n > 1 {
        let (types, lengths, extra) = s.symbols();
        let (t, l) = switch_counts(&types, &lengths, n);
        bits += tables.bits(&t, n + 2, care) + tables.bits(&l, 26, care) + extra;
    }
    bits
}

/// The map as sent: an unused context takes the cluster before it, and the clusters are numbered
/// in order of first use (`trees`: the coding's cluster of each).
pub fn sent_map(map: &[u8], types: &[u8], per: usize, used: &[bool], trees: &mut Vec<u8>, out: &mut Vec<u8>) {
    trees.clear();
    out.clear();
    let first = types
        .iter()
        .enumerate()
        .flat_map(|(k, &t)| (0..per).map(move |c| (k, t as usize, c)))
        .find(|&(k, _, c)| used[k * per + c])
        .map_or(0, |(_, t, c)| map[t * per + c]);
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

/// The bits before the block types: the window and the empty metadata block (a byte), and the
/// metablock's header (ISLAST, ISLASTEMPTY, MNIBBLES, MLEN of a page of 64 KB or less).
pub const HEADER: u32 = 8 + 1 + 1 + 2 + 16;
