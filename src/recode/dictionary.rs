//! Brotli's static dictionary: the words, and those a place of a page starts with.

use super::Word;
use brotli_decompressor::dictionary::{kBrotliDictionary, kBrotliDictionaryOffsetsByLength, kBrotliDictionarySizeBitsByLength};
use brotli_decompressor::transform::{kNumTransforms, TransformDictionaryWord};
use std::sync::LazyLock;

/// The bits of an index among the dictionary's words of a length (0: none of it).
pub fn word_bits(len: usize) -> u32 {
    kBrotliDictionarySizeBitsByLength.get(len).map_or(0, |&b| u32::from(b))
}

/// The bytes a dictionary word makes; None if there is no such word.
pub fn word_bytes(w: Word) -> Option<Vec<u8>> {
    let len = w.len as usize;
    let bits = word_bits(len);
    if bits == 0 {
        return None;
    }
    let (index, transform) = (w.id & ((1 << bits) - 1), w.id >> bits);
    if transform as i32 >= kNumTransforms {
        return None;
    }
    let at = kBrotliDictionaryOffsetsByLength[len] as usize + index as usize * len;
    let mut out = [0u8; 256];
    let n = TransformDictionaryWord(&mut out, &kBrotliDictionary[at..at + len], len as i32, transform as i32);
    Some(out[..n as usize].to_vec())
}

/// The dictionary's words for the bytes met before, by the first 16: its own table is far too
/// large for the processor's caches, and the same bytes are met again and again.
pub struct Met {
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
    pub fn find(&mut self, data: &[u8], out: &mut Vec<(u32, Word)>) {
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
