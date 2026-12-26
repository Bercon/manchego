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
    /// Per block after the first, the symbols that name its type: the type before the last, the
    /// next after the last (0 after the highest), the type itself.
    fn names(&self) -> impl Iterator<Item = [Option<usize>; 3]> {
        let many = self.types.len();
        (1..self.blocks.len()).map(move |k| {
            let (t, last) = (usize::from(self.blocks[k].0), usize::from(self.blocks[k - 1].0));
            let before = if k < 2 { 1 } else { usize::from(self.blocks[k - 2].0) };
            [(t == before).then_some(0), (t == (last + 1) % many).then_some(1), Some(t + 2)]
        })
    }

    /// The type symbols where the next type is always 1, and the one before the last otherwise 0.
    fn plain_types(&self) -> Vec<usize> {
        // (type 0 after the highest by that isn't)
        self.names().map(|n| if n[2] == Some(2) { n[0].or(n[2]) } else { n[1].or(n[0]).or(n[2]) }.unwrap()).collect()
    }

    /// The type symbols where each in turn is the one that names the most blocks left.
    fn few_types(&self) -> Vec<usize> {
        let names: Vec<[Option<usize>; 3]> = self.names().collect();
        let mut out = vec![usize::MAX; names.len()];
        while out.contains(&usize::MAX) {
            let mut fits = [0u32; 258];
            for (n, _) in names.iter().zip(&out).filter(|x| *x.1 == usize::MAX) {
                n.iter().flatten().for_each(|&s| fits[s] += 1);
            }
            let most = (0..fits.len()).max_by_key(|&s| (fits[s], std::cmp::Reverse(s))).unwrap();
            for (n, o) in names.iter().zip(&mut out).filter(|x| *x.1 == usize::MAX) {
                if n.contains(&Some(most)) {
                    *o = most;
                }
            }
        }
        out
    }

    /// The blocks as sent, of two types or more. As written the type symbols are those of the smaller
    /// code of two choices, and the last block may say that it is longer than it is; the searches,
    /// which don't end smaller by it, take the plain ones.
    pub fn switches(&self, tables: &mut Tables, care: Care) -> Switches {
        let many = self.types.len();
        let mut counted = |types: Vec<usize>| {
            let mut counts = vec![0u32; many + 2];
            types.iter().for_each(|&s| counts[s] += 1);
            (tables.bits(&counts, many + 2, care), types, counts)
        };
        let mut best = counted(self.plain_types());
        if care == Care::Best {
            let other = counted(self.few_types());
            if other.0 < best.0 {
                best = other;
            }
        }
        let (type_bits, types, type_counts) = best;
        let mut lengths: Vec<usize> = self.blocks.iter().map(|b| code_of(&BLOCK, b.1)).collect();
        let mut length_counts = [0u32; 26];
        for &s in &lengths {
            length_counts[s] += 1;
        }
        // nothing is left to count when the page ends, so the last block's length may be any that isn't
        // less: the first of a longer code that another block has
        let (last, mut said) = (lengths[lengths.len() - 1], self.blocks[self.blocks.len() - 1].1);
        let mut length_bits = tables.bits(&length_counts, 26, care) + BLOCK[last].1;
        let rest: u32 = lengths[..lengths.len() - 1].iter().map(|&s| BLOCK[s].1).sum();
        let own = length_counts;
        for s in (last + 1..26).filter(|&s| care == Care::Best && own[s] > 0) {
            let mut counts = own;
            counts[last] -= 1;
            counts[s] += 1;
            let bits = tables.bits(&counts, 26, care) + BLOCK[s].1;
            if bits < length_bits {
                (length_bits, length_counts, said) = (bits, counts, BLOCK[s].0);
                *lengths.last_mut().unwrap() = s;
            }
        }
        Switches { bits: type_bits + length_bits + rest, types, lengths, type_counts, length_counts, said }
    }
}

/// The blocks of one symbol stream in symbols, and the two codes' bits with them and their extra bits.
pub struct Switches {
    /// the first block's type isn't sent: these are the others'
    pub types: Vec<usize>,
    pub lengths: Vec<usize>,
    pub type_counts: Vec<u32>,
    pub length_counts: [u32; 26],
    /// how many symbols the last block says it has
    pub said: u32,
    pub bits: u32,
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
    number_bits(n) + if n > 1 { s.switches(tables, care).bits } else { 0 }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rng::Rng;

    /// The blocks a decoder makes of the switches: the types, and the last one as long as it is or longer.
    #[test]
    fn switches_say_the_blocks_in_no_more_bits() {
        let mut rand = Rng::new(17);
        let mut tables = Tables::default();
        let mut smaller = 0;
        for turn in 0..1_000 {
            let (types, n) = (2 + rand.below(4), 2 + rand.below(12));
            let mut s = Split::default();
            for _ in 0..n {
                s.add_many(rand.below(types) as u8, 1 + (rand.below(40) * rand.below(60)) as u32);
            }
            let many = s.types.len();
            if many < 2 {
                continue;
            }
            let x = s.switches(&mut tables, Care::Best);
            let (mut last, mut before) = (0, 1);
            for (k, &(t, n)) in s.blocks.iter().enumerate() {
                if k > 0 {
                    let t = match x.types[k - 1] {
                        0 => before,
                        1 => (last + 1) % many,
                        s => s - 2,
                    };
                    (before, last) = (last, t);
                }
                assert_eq!(last, usize::from(t), "turn {turn}");
                let said = if k + 1 == s.blocks.len() { x.said } else { n };
                let (first, bits) = BLOCK[x.lengths[k]];
                assert!(said >= n && said >= first && said - first < 1 << bits, "turn {turn}");
            }
            // the next type always 1, else the one before the last 0; the length as it is
            let (mut t, mut l) = (vec![0; many + 2], [0; 26]);
            let (mut last, mut before, mut extra, mut plain_types) = (0, 1, 0, Vec::new());
            for (k, &(to, n)) in s.blocks.iter().enumerate() {
                let to = usize::from(to);
                if k > 0 {
                    let next = (to == last + 1).then_some(1);
                    let symbol = next.or((to == before).then_some(0)).unwrap_or(to + 2);
                    plain_types.push(symbol);
                    t[symbol] += 1;
                    (before, last) = (last, to);
                }
                let code = code_of(&BLOCK, n);
                l[code] += 1;
                extra += BLOCK[code].1;
            }
            let plain = tables.bits(&t, many + 2, Care::Best) + tables.bits(&l, 26, Care::Best) + extra;
            assert_eq!(s.switches(&mut tables, Care::Quick).types, plain_types, "turn {turn}");
            smaller += i32::from(x.bits < plain);
            assert!(x.bits <= plain, "turn {turn}: {} and {plain}, {:?}", x.bits, s.blocks);
        }
        assert!(smaller > 250);
    }
}
