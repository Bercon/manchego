//! The coding of a page taken over to a page a little different: what the two have in common keeps
//! its parse, the rest is parsed again at the code lengths of the first. A few milliseconds less
//! than a stream of Brotli's own, and a smaller one, as the first page's coding was searched.

use super::finest::Reach;
use super::held::Codes;
use super::read::word_bytes;
use super::state::{alike, lengths, Costs, Edit, Lengths, Offers, Places, State, Trees, View, Window, Work};
use super::{Coding, Copy, Meter, Page, Word};
use crate::rng::Rng;
use std::sync::{LazyLock, OnceLock};

/// A page with its coding.
#[derive(Clone, Debug)]
pub struct Coded {
    pub data: Vec<u8>,
    pub coding: Coding,
    /// the bits of its stream, with those codes (or quick ones, where they are smaller)
    pub bits: u32,
    trees: Trees,
    /// codes chosen with care for a page some steps before this one, made to suit this one
    held: Codes,
    /// those steps
    age: u32,
    /// the codes chosen anew, if it was long ago, once a page is made from this one
    again: OnceLock<Codes>,
    /// the trees' code lengths, once a page is made from this one
    lengths: OnceLock<Lengths>,
    /// and what they make its symbols cost
    costs: OnceLock<Costs>,
}

/// The codes are chosen with care anew after this many pages, each made from the one before.
const AGE: u32 = 30;

/// What `follow` works in, kept from call to call.
#[derive(Default)]
pub struct Follower {
    work: Work,
    window: Window,
    finder: Finder,
}

/// A stretch both pages have: (its start in the old one, in the new one, bytes).
type Same = (u32, u32, u32);

/// The stretches the pages share, in order in both.
fn shared(old: &[u8], new: &[u8]) -> Vec<Same> {
    let mut out: Vec<Same> = Vec::new();
    let front = alike(old, new, old.len().min(new.len()));
    let back = alike_back(&old[front..], &new[front..]);
    if front > 0 {
        out.push((0, 0, front as u32));
    }
    let (a_end, b_end) = (old.len() - back, new.len() - back);
    let (mut a, mut b) = (front, front);
    let mut grams: Option<Grams> = None;
    while a < a_end && b < b_end {
        // where they go on alike: a replacement of the same length first, then the shortest skip
        let mut next = (1..=3).find(|&k| starts_alike::<4>(old, a + k, new, b + k)).map(|k| (a + k, b + k));
        if next.is_none() {
            next = (1..=48usize).find_map(|sum| (0..=sum).map(|i| (a + i, b + sum - i)).find(|&(x, y)| starts_alike::<8>(old, x, new, y)));
        }
        if next.is_none() {
            let g = grams.get_or_insert_with(|| Grams::new(new, b, b_end));
            next = (a..a_end.saturating_sub(11)).find_map(|x| g.find(new, old[x..].first_chunk().unwrap(), b).map(|y| (x, y)));
        }
        let Some((x, y)) = next else { break };
        // it may start past the end of what differs
        let most = a_end.saturating_sub(x).min(b_end.saturating_sub(y));
        let n = if most == 0 { 0 } else { alike(&old[x..], &new[y..], most) };
        if n > 0 {
            out.push((x as u32, y as u32, n as u32));
        }
        (a, b) = (x + n.max(1), y + n.max(1));
    }
    if back > 0 {
        out.push((a_end as u32, b_end as u32, back as u32));
    }
    out
}

/// Whether the `N` bytes at `x` of one and at `y` of the other are the same.
fn starts_alike<const N: usize>(a: &[u8], x: usize, b: &[u8], y: usize) -> bool {
    let at = |s: &[u8], k: usize| s.get(k..).and_then(|s| s.first_chunk::<N>()).copied();
    at(a, x).is_some_and(|p| at(b, y) == Some(p))
}

/// How many bytes are the same at the end of both.
fn alike_back(a: &[u8], b: &[u8]) -> usize {
    let most = a.len().min(b.len());
    let (a, b) = (&a[a.len() - most..], &b[b.len() - most..]);
    let mut n = 0;
    while let (Some(x), Some(y)) = (a[..most - n].last_chunk(), b[..most - n].last_chunk()) {
        let other = u64::from_le_bytes(*x) ^ u64::from_le_bytes(*y);
        if other != 0 {
            return n + other.leading_zeros() as usize / 8;
        }
        n += 8;
    }
    n + a[..most - n].iter().rev().zip(b[..most - n].iter().rev()).take_while(|(x, y)| x == y).count()
}

/// Where a page has each twelve bytes.
struct Grams {
    /// by a hash of them the first place, and per place the next one of its hash
    first: Vec<u32>,
    next: Vec<u32>,
    from: usize,
}

impl Grams {
    const NONE: u32 = u32::MAX;
    /// The places in `from..to` whose twelve bytes end by `to`.
    fn new(data: &[u8], from: usize, to: usize) -> Grams {
        let mut first = vec![Grams::NONE; 1 << 12];
        let mut next = vec![Grams::NONE; to.saturating_sub(11).saturating_sub(from)];
        for (k, n) in next.iter_mut().enumerate().rev() {
            let h = Grams::hash(data[from + k..].first_chunk().unwrap());
            *n = std::mem::replace(&mut first[h], (from + k) as u32);
        }
        Grams { first, next, from }
    }
    fn hash(bytes: &[u8; 12]) -> usize {
        let part = |k: usize| u64::from(u32::from_le_bytes([bytes[k], bytes[k + 1], bytes[k + 2], bytes[k + 3]]));
        ((part(0) ^ part(4) << 16 ^ part(8) << 32).wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 52) as usize
    }
    /// The first place from `least` on that has these.
    fn find(&self, data: &[u8], bytes: &[u8; 12], least: usize) -> Option<usize> {
        let mut at = self.first[Grams::hash(bytes)];
        while at != Grams::NONE {
            let y = at as usize;
            if y >= least && data[y..].starts_with(bytes) {
                return Some(y);
            }
            at = self.next[y - self.from];
        }
        None
    }
}

/// Matches found as they are asked for.
struct Finder {
    data: Vec<u8>,
    /// per place the one before it with the same three bytes, and with the same two
    three: Vec<u16>,
    two: Vec<u16>,
    /// the last place with each three bytes, and each two
    heads: [Box<[u16; 1 << 16]>; 2],
    copies: Vec<(u32, u32)>,
    words: Vec<(u32, Word)>,
    met: Met,
}

const NONE: u16 = u16::MAX;

impl Default for Finder {
    fn default() -> Finder {
        let heads = || vec![NONE; 1 << 16].into_boxed_slice().try_into().unwrap();
        Finder { data: Vec::new(), three: Vec::new(), two: Vec::new(), heads: [heads(), heads()], copies: Vec::new(), words: Vec::new(), met: Met::default() }
    }
}

impl Finder {
    fn set(&mut self, data: &[u8]) {
        // often the page of the call before, taken on by the walk
        if self.data == data {
            return;
        }
        self.data.clear();
        self.data.extend_from_slice(data);
        let n = data.len();
        let [threes, twos] = &mut self.heads;
        threes.fill(NONE);
        twos.fill(NONE);
        self.three.clear();
        self.three.resize(n, NONE);
        self.two.clear();
        self.two.resize(n, NONE);
        for (p, ((w, three), two)) in data.windows(3).zip(&mut self.three).zip(&mut self.two).enumerate() {
            let key = u16::from_le_bytes([w[0], w[1]]);
            *two = std::mem::replace(&mut twos[key as usize], p as u16);
            // three bytes into sixteen bits: the page is almost all ASCII
            let key = key ^ u16::from(w[2]).wrapping_mul(0x9e5);
            *three = std::mem::replace(&mut threes[key as usize], p as u16);
        }
        if n >= 2 {
            self.two[n - 2] = twos[u16::from_le_bytes([data[n - 2], data[n - 1]]) as usize];
        }
    }
}

/// The most places looked at for a match.
const CHAIN: usize = 40;

impl Offers for Finder {
    fn at(&mut self, p: usize) -> (&[(u32, u32)], &[(u32, Word)]) {
        self.copies.clear();
        self.words.clear();
        let data = &self.data[..];
        let n = data.len();
        // the nearest place of each length, and of two bytes; without that one there are none
        let near = self.two[p];
        if near != NONE {
            let q = near as usize;
            let mut longest = alike(&data[p..], &data[q..], n - p);
            self.copies.push(((p - q) as u32, longest as u32));
            let mut q = self.three[p];
            let mut tries = CHAIN;
            while q != NONE && tries > 0 && p + longest < n {
                let at = q as usize;
                if data[at + longest] == data[p + longest] {
                    let len = alike(&data[p..], &data[at..], n - p);
                    if len > longest {
                        self.copies.push(((p - at) as u32, len as u32));
                        longest = len;
                    }
                }
                q = self.three[at];
                tries -= 1;
            }
        }
        self.met.find(&data[p..], &mut self.words);
        (&self.copies, &self.words)
    }
}

/// The dictionary's words for the bytes met before, by the first 16: its own table is far too
/// large for the processor's caches, and the same bytes are met again and again.
struct Met {
    /// (the bytes, where their words are and how many), one at each hash of them
    slots: Vec<([u8; 16], u32, u32)>,
    /// (page bytes, word), sure up to 16 bytes
    words: Vec<(u32, Word)>,
}

const SLOT_BITS: u32 = 12;

impl Default for Met {
    fn default() -> Met {
        // no word starts with zeros
        Met { slots: vec![([0; 16], 0, 0); 1 << SLOT_BITS], words: Vec::new() }
    }
}

impl Met {
    /// As `Dictionary::find`.
    fn find(&mut self, data: &[u8], out: &mut Vec<(u32, Word)>) {
        if !DICTIONARY.may_start(data) {
            return;
        }
        let Some(first) = data.first_chunk::<16>() else { return DICTIONARY.find(data, out) };
        let whole = u128::from_le_bytes(*first);
        let hash = (whole as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ (whole >> 64) as u64;
        let slot = (hash.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> (64 - SLOT_BITS)) as usize;
        if self.slots[slot].0 != *first {
            // what gives way leaves its words behind
            if self.words.len() > 1 << 16 {
                self.words.clear();
                self.slots.fill(([0; 16], 0, 0));
            }
            let from = self.words.len();
            DICTIONARY.starting(data, |n, word| {
                if n <= 12 || word_bytes(word).unwrap().iter().zip(first).all(|(a, b)| a == b) {
                    self.words.push((n, word));
                }
            });
            self.slots[slot] = (*first, from as u32, (self.words.len() - from) as u32);
        }
        let (_, from, many) = self.slots[slot];
        for &(n, word) in &self.words[from as usize..][..many as usize] {
            if n <= 16 || data.starts_with(&word_bytes(word).unwrap()) {
                cheapest(n, word, out);
            }
        }
    }
}

/// `word`, which makes `n` bytes, unless `out` has one with a smaller number.
fn cheapest(n: u32, word: Word, out: &mut Vec<(u32, Word)>) {
    match out.iter_mut().find(|x| x.0 == n) {
        Some(x) if x.1.id > word.id => x.1 = word,
        Some(_) => {}
        None => out.push((n, word)),
    }
}

/// The dictionary's words with every transform, by their first four bytes.
pub struct Dictionary {
    words: Vec<Start>,
    /// by a hash of the four bytes, where its words may start
    from: Vec<u32>,
    /// a bit for each hash of four bytes that some word starts with; those with the same first
    /// two are together, as a page has few such pairs
    any: Vec<[u64; 8]>,
}

/// A word by its first twelve bytes, zeros past its end.
struct Start {
    four: u32,
    eight: [u32; 2],
    /// its number << 11, the bytes it makes << 5, its length
    word: u32,
}

pub static DICTIONARY: LazyLock<Dictionary> = LazyLock::new(|| {
    let mut words = Vec::new();
    let mut any = vec![[0; 8]; 1 << 11];
    for len in 4..=24u8 {
        for id in 0.. {
            let Some(b) = word_bytes(Word { len, id }) else { break };
            if b.len() < 4 {
                continue;
            }
            let part = |at: usize| u32::from_le_bytes([0, 1, 2, 3].map(|k| b.get(at + k).copied().unwrap_or(0)));
            words.push(Start { four: part(0), eight: [part(4), part(8)], word: id << 11 | (b.len() as u32) << 5 | u32::from(len) });
            let (line, bit) = Dictionary::bit(part(0));
            any[line][bit >> 6] |= 1 << (bit & 63);
        }
    }
    words.sort_unstable_by_key(|w| (Dictionary::hash(w.four), w.four, w.word >> 11, w.word & 31));
    let mut from = vec![0u32; (1 << 18) + 1];
    for w in &words {
        from[Dictionary::hash(w.four) + 1] += 1;
    }
    for k in 1..from.len() {
        from[k] += from[k - 1];
    }
    Dictionary { words, from, any }
});

impl Dictionary {
    fn hash(four: u32) -> usize {
        (four.wrapping_mul(0x9e37_79b1) >> 14) as usize
    }
    /// The place in `any` of four bytes.
    fn bit(four: u32) -> (usize, usize) {
        let hash = |two: u32, bits: u32| (two.wrapping_mul(0x9e37_79b1) >> (32 - bits)) as usize;
        (hash(four & 0xffff, 11), hash(four >> 16, 9))
    }
    /// False if no word starts with the first four bytes: nine places in ten.
    fn may_start(&self, data: &[u8]) -> bool {
        data.first_chunk().is_some_and(|&four| {
            let (line, bit) = Dictionary::bit(u32::from_le_bytes(four));
            self.any[line][bit >> 6] >> (bit & 63) & 1 == 1
        })
    }
    /// The words `data` starts with (page bytes, word), the cheapest of each number of bytes.
    pub fn find(&self, data: &[u8], out: &mut Vec<(u32, Word)>) {
        self.starting(data, |n, word| {
            if n <= 12 || data.starts_with(&word_bytes(word).unwrap()) {
                cheapest(n, word, out);
            }
        });
    }
    /// The words (page bytes, word) whose first twelve bytes, or all if they are fewer, `data`
    /// starts with.
    fn starting(&self, data: &[u8], mut each: impl FnMut(u32, Word)) {
        let part = |at: usize| u32::from_le_bytes([0, 1, 2, 3].map(|k| data.get(at + k).copied().unwrap_or(0)));
        let (four, eight) = (part(0), u64::from(part(4)) | u64::from(part(8)) << 32);
        let h = Dictionary::hash(four);
        for w in &self.words[self.from[h] as usize..self.from[h + 1] as usize] {
            let n = w.word >> 5 & 63;
            let other = eight ^ (u64::from(w.eight[0]) | u64::from(w.eight[1]) << 32);
            let past = if n >= 12 { 0 } else { u64::MAX << (8 * (n - 4)) };
            if w.four == four && other & !past == 0 && n as usize <= data.len() {
                each(n, Word { len: (w.word & 31) as u8, id: w.word >> 11 });
            }
        }
    }
}

/// Copies parsed again around a change, on either side.
const AROUND: usize = 1;

impl Coded {
    pub fn new(data: &[u8], coding: Coding, f: &mut Follower) -> Coded {
        let page = Page::with_modes(data.to_vec(), &coding.modes);
        let mut s = State::new(&page, coding, &mut f.work);
        s.hold(Reach::One, &mut f.work);
        Coded::of(page.data.clone(), s, 0)
    }

    fn of(data: Vec<u8>, s: State, age: u32) -> Coded {
        let (coding, bits, trees, held) = s.parts();
        Coded { data, coding, bits, trees, held, age, again: OnceLock::new(), lengths: OnceLock::new(), costs: OnceLock::new() }
    }

    /// The codes a page made from this one starts with, and their age there.
    fn codes(&self, w: &mut Work) -> (Codes, u32) {
        if self.age < AGE {
            return (self.held.clone(), self.age + 1);
        }
        let codes = self.again.get_or_init(|| {
            let page = Page::with_modes(self.data.clone(), &self.coding.modes);
            let mut s = State::with(&page, self.coding.clone(), self.held.clone(), w);
            s.hold(Reach::None, w);
            s.held().clone()
        });
        (codes.clone(), 1)
    }

    /// Its bits, counted anew.
    #[cfg(test)]
    pub fn counted(&self) -> u32 {
        let page = Page::new(&self.data);
        State::with(&page, self.coding.clone(), self.held.clone(), &mut Work::default()).bits
    }

    fn lengths(&self, w: &mut Work) -> &Lengths {
        self.lengths.get_or_init(|| lengths(&self.trees, &self.held, w))
    }

    fn costs(&self, w: &mut Work) -> &Costs {
        self.costs.get_or_init(|| {
            let mut out = Costs::default();
            out.set(&self.coding, self.lengths(w), (0, 0), None);
            out
        })
    }

    /// The tree a literal after these two bytes is said with at a place of the page.
    pub fn literal_tree(&self, p: u32, before: [u8; 2]) -> u8 {
        let blocks = &self.coding.literal_blocks;
        let t = blocks[blocks.partition_point(|x| x.0 <= p).max(1) - 1].1 as usize;
        self.coding.literal_map[t * 64 + super::context(self.coding.modes[t], before[1], before[0]) as usize]
    }

    /// Per tree what each byte costs as a literal, in 1/16 bit.
    pub fn literal_costs(&self, f: &mut Follower) -> &[[u32; 256]] {
        self.costs(&mut f.work).literals()
    }

    /// The bits of the smallest codes for it, and its stream.
    pub fn stream(&self) -> (u32, Vec<u8>) {
        let page = Page::with_modes(self.data.clone(), &self.coding.modes);
        let mut m = Meter::best();
        (m.bits(&page, &self.coding), m.stream(&page, &self.coding))
    }

    /// The same page's coding after `windows` random stretches of it were parsed again, the symbol
    /// costs a little off at random, each kept if the stream gets no bigger.
    pub fn refine(&self, seed: u64, windows: usize, f: &mut Follower) -> Coded {
        let mut rand = Rng::new(seed);
        let page = Page::with_modes(self.data.clone(), &self.coding.modes);
        let (held, age) = self.codes(&mut f.work);
        let mut s = State::placed(&page, self.coding.clone(), Places::new(&page, &self.coding), held, &mut f.work);
        s.know_lengths(self.lengths(&mut f.work).clone());
        f.finder.set(&self.data);
        let mut edit = Edit::default();
        for _ in 0..windows {
            let n = s.c.copies.len();
            if n == 0 {
                break;
            }
            let from = rand.below(n);
            let to = (from + 1 + rand.below(12)).min(n);
            let noise = (rand.below(9) as u32, rand.next_u64());
            s.parse_again(&page, from, to, noise, &mut f.finder, &mut f.window, &mut edit);
            if s.c.copies[from..to] != edit.new[..] {
                let now = s.bits;
                s.try_edit(&page, &edit, 8, &mut f.work, |bits| bits <= now);
            }
        }
        Coded::of(page.data, s, age)
    }

    /// The coding of `data`, made from this page's.
    pub fn follow(&self, data: Vec<u8>, f: &mut Follower) -> Coded {
        let same = shared(&self.data, &data);
        // a place of the old page in the new one
        let mut stretch = vec![same.len() as u32; self.data.len()];
        for (k, s) in same.iter().enumerate() {
            stretch[s.0 as usize..(s.0 + s.2) as usize].fill(k as u32);
        }
        let n = data.len() as u32;
        let alike = |p: u32, d: u32, most: u32| alike(&data[p as usize..], &data[(p - d) as usize..], most as usize) as u32;
        // the copies as they can stay, and what is to be parsed again
        let mut copies: Vec<Copy> = Vec::with_capacity(self.coding.copies.len() + 16);
        let mut anew: Vec<(u32, u32)> = Vec::new();
        let mut last = 0;
        for s in &same {
            if s.1 > last || (s.1 == last && s.0 > 0 && last > 0) {
                anew.push((last, s.1));
            }
            last = s.1 + s.2;
        }
        if last < n {
            anew.push((last, n));
        }
        let mut k = 0;
        for c in &self.coding.copies {
            // its longest part in one stretch
            while k + 1 < same.len() && same[k + 1].0 <= c.at {
                k += 1;
            }
            let mut part = (0u32, 0u32, 0u32);
            for s in same[k.min(same.len())..].iter().take_while(|s| s.0 < c.end()) {
                let (from, to) = (c.at.max(s.0), c.end().min(s.0 + s.2));
                if to > from && to - from > part.2 {
                    part = (from, from - s.0 + s.1, to - from);
                }
            }
            let (from, at, len) = part;
            if len < 2 {
                continue;
            }
            if c.distance == 0 {
                if len == c.len {
                    copies.push(Copy { at, ..*c });
                } else {
                    anew.push((at, at + len));
                }
                continue;
            }
            let was = from - c.distance;
            let source = same.get(stretch[was as usize] as usize);
            let (d, len2) = match source {
                // all of what it copies is there, as it was
                Some(s) if was + len <= s.0 + s.2 && was - s.0 + s.1 < at => (at - (was - s.0 + s.1), len),
                _ => {
                    let d = source.map(|s| was - s.0 + s.1).filter(|&s| s < at).map_or(c.distance, |s| at - s);
                    (d, if d <= at { alike(at, d, len) } else { 0 })
                }
            };
            if len2 >= 2 {
                copies.push(Copy { at, len: len2, distance: d, word: Word::default() });
            }
            if len2 < len {
                anew.push((at + len2, at + len));
            }
        }
        // the blocks where they were
        let mut coding = Coding { copies: Vec::with_capacity(copies.len() + 16), ..self.coding.clone_without_copies() };
        for blocks in [&mut coding.literal_blocks, &mut coding.command_blocks, &mut coding.distance_blocks] {
            let mut at = 0;
            let mut out = vec![blocks[0]];
            for &(p, t) in &blocks[1..] {
                let k = same.partition_point(|s| s.0 <= p);
                let to = if k == 0 { p } else { (same[k - 1].1 + (p - same[k - 1].0)).min(same.get(k).map_or(n, |s| s.1)) };
                if to > at && to < n {
                    out.push((to, t));
                    at = to;
                }
            }
            *blocks = out;
        }
        anew.sort_unstable();
        f.finder.set(&data);
        let page = Page::with_modes(data, &coding.modes);
        let places = Places::new(&page, &coding);
        // from start to end: what stays, and windows around what doesn't
        let mut ring = [4u32, 11, 15, 16];
        let turn = |ring: &mut [u32; 4], c: &Copy| {
            if c.distance != 0 && c.distance != ring[0] {
                *ring = [c.distance, ring[0], ring[1], ring[2]];
            }
        };
        let mut windows: Vec<(u32, u32)> = Vec::new();
        for &(lo, hi) in &anew {
            let from = copies.partition_point(|c| c.end() <= lo).saturating_sub(AROUND);
            let to = (copies.partition_point(|c| c.at < hi) + AROUND).min(copies.len());
            let start = if from == 0 { 0 } else { copies[from - 1].end() };
            let end = copies.get(to).map_or(n, |c| c.at);
            match windows.last_mut() {
                Some(w) if start <= w.1 => w.1 = w.1.max(end),
                _ => windows.push((start, end)),
            }
        }
        let mut k = 0;
        for &(start, end) in &windows {
            while k < copies.len() && copies[k].at < start {
                turn(&mut ring, &copies[k]);
                coding.copies.push(copies[k]);
                k += 1;
            }
            while k < copies.len() && copies[k].at < end {
                k += 1;
            }
            let before = coding.copies.len();
            let mut out = std::mem::take(&mut coding.copies);
            let view = View { page: &page, c: &coding, places: &places, costs: self.costs(&mut f.work) };
            f.window.parse(&view, start as usize..end as usize, &ring, copies.get(k), &mut f.finder, &mut out);
            coding.copies = out;
            for c in &coding.copies[before..] {
                turn(&mut ring, c);
            }
        }
        coding.copies.extend_from_slice(&copies[k..]);
        // parsed again at its own code lengths it would be 0-1 bits smaller, at half the time more
        let (held, age) = self.codes(&mut f.work);
        let mut s = State::placed(&page, coding, places, held, &mut f.work);
        s.adopt(&mut f.work);
        Coded::of(page.data, s, age)
    }
}

impl Coding {
    fn clone_without_copies(&self) -> Coding {
        Coding {
            postfix: self.postfix,
            direct: self.direct,
            copies: Vec::new(),
            literal_blocks: self.literal_blocks.clone(),
            command_blocks: self.command_blocks.clone(),
            distance_blocks: self.distance_blocks.clone(),
            modes: self.modes.clone(),
            literal_map: self.literal_map.clone(),
            distance_map: self.distance_map.clone(),
        }
    }
}
