//! The coding of a page taken over to a page a little different: what the two have in common keeps
//! its parse, the rest is parsed again at the code lengths of the first. A few milliseconds less
//! than a stream of Brotli's own, and a smaller one, as the first page's coding was searched.

use super::finest::Reach;
use super::held::Codes;
use super::read::word_bytes;
use super::state::{alike, lengths, ring_after, turned, Costs, Counts, Edit, Lengths, Offers, Places, State, Tally, View, Window, Work, FIRST_RING};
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
    counts: Counts,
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
    places: Places,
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

/// Where a page has each two and each three bytes.
struct Index {
    data: Vec<u8>,
    /// per place the one before it with the same three bytes, and with the same two
    three: Vec<u16>,
    two: Vec<u16>,
    /// the last place with each three bytes, and each two
    heads: [Box<[u16; 1 << 16]>; 2],
}

const NONE: u16 = u16::MAX;

/// What stands for three bytes, and for the first two of them: the page is almost all ASCII, so
/// other bytes seldom share the first.
fn keys(w: [u8; 3]) -> (u16, u16) {
    let two = u16::from_le_bytes([w[0], w[1]]);
    (two ^ u16::from(w[2]).wrapping_mul(0x9e5), two)
}

impl Default for Index {
    fn default() -> Index {
        let heads = || vec![NONE; 1 << 16].into_boxed_slice().try_into().unwrap();
        Index { data: Vec::new(), three: Vec::new(), two: Vec::new(), heads: [heads(), heads()] }
    }
}

impl Index {
    fn set(&mut self, data: &[u8]) {
        if self.data == data {
            return;
        }
        self.data.clear();
        self.data.extend_from_slice(data);
        let [threes, twos] = &mut self.heads;
        threes.fill(NONE);
        twos.fill(NONE);
        self.three.clear();
        self.three.resize(data.len(), NONE);
        self.two.clear();
        self.two.resize(data.len(), NONE);
        for (p, ((w, three), two)) in data.array_windows().zip(&mut self.three).zip(&mut self.two).enumerate() {
            let key = keys(*w);
            *three = std::mem::replace(&mut threes[key.0 as usize], p as u16);
            *two = std::mem::replace(&mut twos[key.1 as usize], p as u16);
        }
    }
}

/// Matches found as they are asked for, in a page made from another: the places of what the two
/// share are known from the other's index, which many pages are made from.
#[derive(Default)]
struct Finder {
    base: Index,
    data: Vec<u8>,
    /// a place of the base in the page, and back, if the three bytes there are in one stretch
    to: Vec<u16>,
    from: Vec<u16>,
    /// the other places of the page in order: with their keys, and for each key the last of them
    /// before with the same low bits
    new: Vec<New>,
    heads: [Vec<u16>; 2],
    copies: Vec<(u32, u32)>,
    words: Vec<(u32, Word)>,
    met: Met,
}

struct New {
    at: u16,
    keys: [u16; 2],
    before: [u16; 2],
}

/// The low bits of a key `New`s are looked up by.
const NEW_BITS: u32 = 8;

fn low(key: u16) -> usize {
    (key.wrapping_mul(0x9e37) >> (16 - NEW_BITS)) as usize
}

impl Finder {
    /// For `data`, which has the stretches `same` in common with `base`.
    fn set(&mut self, base: &[u8], data: &[u8], same: &[Same]) {
        self.base.set(base);
        self.data.clear();
        self.data.extend_from_slice(data);
        self.to.clear();
        self.from.clear();
        self.new.clear();
        for heads in &mut self.heads {
            heads.clear();
            heads.resize(1 << NEW_BITS, NONE);
        }
        for &(a, b, n) in same {
            // the last two places have bytes past its end
            let n = n.saturating_sub(2) as u16;
            self.to.resize(a as usize, NONE);
            self.to.extend(b as u16..b as u16 + n);
            self.renew(b as usize);
            self.from.extend(a as u16..a as u16 + n);
        }
        self.to.resize(base.len(), NONE);
        self.renew(data.len());
    }

    /// The places from the last known one to `to` are new.
    fn renew(&mut self, to: usize) {
        for p in self.from.len()..to {
            // the last two have no three bytes
            if let Some(&w) = self.data[p..].first_chunk() {
                let key = keys(w);
                let keys = [key.0, key.1];
                let mut k = 0;
                let before = keys.map(|key| {
                    k += 1;
                    std::mem::replace(&mut self.heads[k - 1][low(key)], self.new.len() as u16)
                });
                self.new.push(New { at: p as u16, keys, before });
            }
            self.from.push(NONE);
        }
    }

    /// The last place before `p` the base has too with the same key (0: of three bytes, 1: two), as
    /// a place of the base.
    fn shared_before(&self, k: usize, p: usize, key: u16) -> u16 {
        let next = [&self.base.three, &self.base.two][k];
        let at = self.from[p];
        let mut q = if at == NONE { self.base.heads[k][key as usize] } else { next[at as usize] };
        // (one that is gone is after any place)
        while q != NONE && self.to[q as usize] as usize >= p {
            q = next[q as usize];
        }
        q
    }

    /// The last new place at or before the `m`th that is before `p` and has the key.
    fn new_before(&self, k: usize, mut m: u16, p: usize, key: u16) -> u16 {
        while m != NONE {
            let new = &self.new[m as usize];
            if new.keys[k] == key && (new.at as usize) < p {
                break;
            }
            m = new.before[k];
        }
        m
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
        let place = |q: u16| if q == NONE { NONE } else { self.to[q as usize] };
        let new_place = |m: u16| if m == NONE { NONE } else { self.new[m as usize].at };
        // the later of two places, if there are any: NONE + 1 is 0
        let later = |a: u16, b: u16| a.wrapping_add(1).max(b.wrapping_add(1)).wrapping_sub(1);
        // the nearest place of each length, and of two bytes; without that one there are none
        let two = u16::from_le_bytes([data[p], data[p + 1]]);
        let near = later(place(self.shared_before(1, p, two)), new_place(self.new_before(1, self.heads[1][low(two)], p, two)));
        if near != NONE {
            let q = near as usize;
            let mut longest = alike(&data[p..], &data[q..], n - p);
            self.copies.push(((p - q) as u32, longest as u32));
            if let Some(&w) = data[p..].first_chunk() {
                let key = keys(w).0;
                let mut old = self.shared_before(0, p, key);
                let mut new = self.new_before(0, self.heads[0][low(key)], p, key);
                let mut tries = CHAIN;
                while tries > 0 && p + longest < n {
                    let (a, b) = (place(old), new_place(new));
                    let at = later(a, b);
                    if at == NONE {
                        break;
                    }
                    let at = at as usize;
                    if data[at + longest] == data[p + longest] {
                        let len = alike(&data[p..], &data[at..], n - p);
                        if len > longest {
                            self.copies.push(((p - at) as u32, len as u32));
                            longest = len;
                        }
                    }
                    if a as usize == at {
                        old = self.base.three[old as usize];
                        while old != NONE && self.to[old as usize] == NONE {
                            old = self.base.three[old as usize];
                        }
                    } else {
                        new = self.new_before(0, self.new[new as usize].before[0], p, key);
                    }
                    tries -= 1;
                }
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

/// How many bits over what is asked a coding has to be, at the code lengths of the page it is made
/// from, to be given up: at lengths of its own it is mostly smaller, by 20 bits once in ten.
const STOP_MARGIN: i64 = 20;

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
        let (coding, bits, counts, held) = s.parts();
        Coded { data, coding, bits, counts, held, age, again: OnceLock::new(), lengths: OnceLock::new(), costs: OnceLock::new() }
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
        self.lengths.get_or_init(|| lengths(&self.counts.trees, &self.held, w))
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
        let mut s = State::known(&page, self.coding.clone(), self.counts.clone(), held, &mut f.work);
        s.know_lengths(self.lengths(&mut f.work).clone());
        f.finder.set(&self.data, &self.data, &[(0, 0, self.data.len() as u32)]);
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
        self.follow_under(data, u32::MAX, f).expect("no bits are too many")
    }

    /// `follow`, given up as soon as it is all but sure to come to over `most` bits.
    pub fn follow_under(&self, data: Vec<u8>, most: u32, f: &mut Follower) -> Option<Coded> {
        let same = shared(&self.data, &data);
        let n = data.len() as u32;
        // what is to be parsed again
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
        let old = &self.coding;
        // the copies as they can stay, and which of the old ones they are: up to the first change as
        // they are
        let front = same.first().map_or(0, |s| if s.0 == 0 && s.1 == 0 { s.2 } else { 0 });
        let mut copies: Vec<Copy> = Vec::with_capacity(old.copies.len() + 16);
        copies.extend_from_slice(&old.copies[..old.copies.partition_point(|c| c.end() <= front)]);
        let mut origin: Vec<u32> = Vec::with_capacity(old.copies.len());
        origin.extend(0..copies.len() as u32);
        self.keep(&data, &same, &mut copies, &mut origin, &mut anew);
        // the blocks where they were
        let mut coding = Coding { copies: Vec::with_capacity(copies.len() + 16), ..old.clone_without_copies() };
        for blocks in [&mut coding.literal_blocks, &mut coding.command_blocks, &mut coding.distance_blocks] {
            if blocks.len() == 1 {
                continue;
            }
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
        f.finder.set(&self.data, &data, &same);
        // the windows around what doesn't stay, as the copies `from..to` they make way for
        let mut windows: Vec<(usize, usize)> = Vec::new();
        for &(lo, hi) in &anew {
            let from = copies.partition_point(|c| c.end() <= lo).saturating_sub(AROUND);
            let to = (copies.partition_point(|c| c.at < hi) + AROUND).min(copies.len());
            match windows.last_mut() {
                Some(w) if from <= w.1 => w.1 = w.1.max(to),
                _ => windows.push((from, to)),
            }
        }
        // the symbols are those of the old page, less those of what goes and with those of what
        // comes; a block that is gone changes the numbers of the others, and they are counted anew
        let blocks = |c: &Coding| [c.literal_blocks.len(), c.command_blocks.len(), c.distance_blocks.len()];
        let lengths = self.lengths(&mut f.work);
        let mut tally = (blocks(old) == blocks(&coding)).then(|| Tally { n: self.counts.clone(), lengths, change: 0 });
        let most = i64::from(most) - i64::from(self.bits) + STOP_MARGIN;
        let costs = self.costs(&mut f.work);
        // from start to end: what stays, and the windows; how far each is: in the kept copies, and
        // in the old ones, and the last distances there in both
        let page = Page::with_modes(data, &[]);
        let (mut k, mut i) = (0, 0);
        let mut rings = [FIRST_RING; 2];
        if let Some(w) = windows.first() {
            // the first ones reach the same places
            (k, i) = (w.0, w.0);
            coding.copies.extend_from_slice(&copies[..k]);
            rings = [ring_after(&copies[..k]); 2];
        }
        for &(from, to) in &windows {
            let j = coding.copies.len();
            coding.copies.extend_from_slice(&copies[k..from]);
            if let Some(tally) = &mut tally {
                tally.reached(old, &coding, i, j, from - k, &mut rings);
            } else {
                rings[1] = coding.copies[j..].iter().fold(rings[1], |r, c| turned(&r, c.distance));
            }
            i += from - k;
            let start = coding.copies.last().map_or(0, Copy::end);
            let after = copies.get(to);
            let end = after.map_or(n, |c| c.at);
            f.places.set(&page.data, &coding, start as usize, end as usize);
            let j = coding.copies.len();
            let mut out = std::mem::take(&mut coding.copies);
            let view = View { page: &page, c: &coding, places: &f.places, costs };
            f.window.parse(&view, start as usize..end as usize, &rings[1], after, &mut f.finder, &mut out);
            coding.copies = out;
            // the copy after it goes with it: its literals are fewer or more
            coding.copies.extend(after);
            k = (to + 1).min(copies.len());
            let old_to = after.map_or(old.copies.len(), |_| origin[to] as usize + 1);
            let new = j..coding.copies.len();
            if let Some(tally) = &mut tally {
                rings[0] = tally.stretch(old, &self.data, i..old_to, after.is_none(), &rings[0], false);
                rings[1] = tally.stretch(&coding, &page.data, new, after.is_none(), &rings[1], true);
                // what is still to come may make up for it only with fewer bytes
                let rest = |c: Option<&Copy>, end: usize| end - c.map_or(end, |c| c.end() as usize);
                if i64::from(tally.change) > most && rest(after, page.data.len()) >= rest(after.map(|_| &old.copies[old_to - 1]), self.data.len()) {
                    return None;
                }
            } else {
                rings[1] = coding.copies[new].iter().fold(rings[1], |r, c| turned(&r, c.distance));
            }
            i = old_to;
        }
        let j = coding.copies.len();
        coding.copies.extend_from_slice(&copies[k..]);
        // parsed again at its own code lengths it would be 0-1 bits smaller, at half the time more
        let (held, age) = self.codes(&mut f.work);
        let mut s = if let Some(mut tally) = tally {
            tally.reached(old, &coding, i, j, copies.len() - k, &mut rings);
            if i64::from(tally.change) > most {
                return None;
            }
            let mut counts = tally.n;
            counts.tail(old, self.data.len() as u32, false);
            counts.tail(&coding, n, true);
            State::measured(coding, counts, held, Places::default(), Vec::new(), n, &mut f.work)
        } else {
            let page = Page::with_modes(page.data.clone(), &coding.modes);
            let places = Places::new(&page, &coding);
            State::placed(&page, coding, places, held, &mut f.work)
        };
        s.adopt(&mut f.work);
        Some(Coded::of(page.data, s, age))
    }

    /// The copies from the `copies.len()`th on as they can stay in `data`, which has the stretches
    /// `same` in common with the page, with their numbers in `origin`; what they no longer make is
    /// added to `anew`.
    fn keep(&self, data: &[u8], same: &[Same], copies: &mut Vec<Copy>, origin: &mut Vec<u32>, anew: &mut Vec<(u32, u32)>) {
        let alike = |p: u32, d: u32, most: u32| alike(&data[p as usize..], &data[(p - d) as usize..], most as usize) as u32;
        let mut k = 0;
        for (number, c) in self.coding.copies.iter().enumerate().skip(copies.len()) {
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
                    origin.push(number as u32);
                } else {
                    anew.push((at, at + len));
                }
                continue;
            }
            let was = from - c.distance;
            // the stretch its source starts in
            let source = same[..same.partition_point(|s| s.0 <= was)].last().filter(|s| was < s.0 + s.2);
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
                origin.push(number as u32);
            }
            if len2 < len {
                anew.push((at + len2, at + len));
            }
        }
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
