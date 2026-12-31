//! The written file's last stage: a Brotli stream taken apart into what the encoder chose (its
//! parse, block types, context maps, prefix codes) and made smaller by changing those choices,
//! each change measured by the stream's exact bits (docs/BROTLI.md).
//!
//!   mod         the page and its `Coding`
//!   symbols     what a command says as symbols: length codes, contexts, distances
//!   dictionary  the static dictionary's words, and those a place of a page starts with
//!   codes       prefix codes: lengths, the exact size of a description, the description
//!   finest      the smallest code for a histogram, its description counted
//!   held        such a code kept while its counts change a little
//!   maps        context maps: their size, and what is free in them chosen
//!   read        a stream's choices, as a `Coding`
//!   tally       symbols counted, and the sizes `meter` and `state` have in common
//!   meter       a `Coding`'s exact size and its stream
//!   state       a `Coding` with its symbols counted: what a change of the parse costs
//!   parse       the cheapest parse of a window of the page at given costs
//!   search      the changes
//!   whole       the page parsed again as a whole, at the end
//!   ways        the ways a command may say its copy, chosen for the codes
//!   follow      the coding of a page made into that of a page a little different
//!
//! Only for our streams: a 16-bit window, the empty metadata block, then one compressed metablock,
//! and all of the page within the window (`LONGEST`).

mod codes;
mod dictionary;
mod finest;
mod follow;
mod held;
mod maps;
mod meter;
mod parse;
mod read;
mod search;
mod state;
mod symbols;
mod tally;
mod ways;
mod whole;

pub use codes::Care;
pub(crate) use follow::shared;
pub use follow::{Coded, Follower};
pub use meter::Meter;
pub use read::read;
pub use search::{Effort, Known, another, improve, touch_up};
pub use ways::settle;
pub use whole::parse_whole;

use dictionary::word_bits;
pub use dictionary::word_bytes;
use symbols::{command_symbol, contexts, distance_symbol, long_distance_symbol, named_distance};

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
        let bits = word_bits(self.len as usize);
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
    /// the symbol its distance is said by, where more than one names it: one more than the symbol of those for
    /// the last distances, or `FAR` for its own. 0, or one that doesn't name it there: the first
    /// that does, and the last distance by the command if it can be
    pub name: u8,
}

impl Copy {
    pub fn end(&self) -> u32 {
        self.at + self.len
    }
    /// The length its command says: a word's is without what the transform does to it.
    #[inline]
    fn said(&self) -> u32 {
        if self.distance == 0 { u32::from(self.word.len) } else { self.len }
    }
    /// The distance's symbol and extra bits (value, count), with the last distances before it; a
    /// word is a distance past the start of the page.
    #[inline]
    fn distance_symbol(&self, c: &Coding, ring: &[u32; 4]) -> (usize, u32, u32) {
        if self.distance == 0 {
            long_distance_symbol(self.at + 1 + self.word.id, c.postfix, c.direct)
        } else if self.name > 1 {
            named_distance(self.distance, self.name, ring, c.postfix, c.direct)
        } else {
            distance_symbol(self.distance, ring, c.postfix, c.direct)
        }
    }
    /// The symbol of its command, by the codes of its two lengths, and what `distance_symbol` gives if
    /// the command doesn't say that it is the last distance.
    #[inline]
    fn symbols(&self, c: &Coding, ring: &[u32; 4], insert: usize, copy: usize) -> (usize, Option<(usize, u32, u32)>) {
        let distance = self.distance_symbol(c, ring);
        let s = command_symbol(insert, copy, distance.0 == 0 && self.name != 1);
        (s, (s >= 128).then_some(distance))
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

    /// The number of command block types.
    fn command_types(&self) -> usize {
        self.command_blocks.iter().map(|b| b.1 as usize + 1).max().unwrap()
    }

    /// The literal (0) or the distance (1) context map.
    fn map(&self, k: usize) -> &[u8] {
        if k == 0 { &self.literal_map } else { &self.distance_map }
    }

    /// The literal (0), command (1) or distance (2) blocks, and how many types there are.
    fn blocks_mut(&mut self, which: usize) -> (usize, &mut Blocks) {
        match which {
            0 => (self.modes.len(), &mut self.literal_blocks),
            1 => (self.command_types(), &mut self.command_blocks),
            _ => (self.distance_map.len() / 4, &mut self.distance_blocks),
        }
    }

    /// One more block type (of `which` as in `blocks_mut`), with the contexts of type `t`.
    fn add_type(&mut self, which: usize, t: usize) {
        match which {
            0 => {
                self.modes.push(self.modes[t]);
                self.literal_map.extend_from_within(t * 64..(t + 1) * 64);
            }
            1 => {}
            _ => self.distance_map.extend_from_within(t * 4..(t + 1) * 4),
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
                    0 => word_bytes(c.word).is_some_and(|b| b == data[at..end]),
                    d => d <= at && data[at..end].iter().zip(&data[at - d..]).all(|(a, b)| a == b),
                };
            last = end;
            right
        })
    }
}

#[cfg(test)]
mod tests {
    use super::symbols::{context, context_at};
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
            assert!((0..data.len()).all(|p| context_at(mode, &data, p) == whole[p]), "mode {mode}");
            for n in 0..4 {
                assert!(
                    contexts(mode, &data[600..600 + n])
                        == (0..n)
                            .map(|i| context(mode, if i > 0 { data[599 + i] } else { 0 }, if i > 1 { data[598 + i] } else { 0 }))
                            .collect::<Vec<_>>()
                );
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

    /// Random blocks of 2 to 5 types in all three streams: decoded, read back, written the same again,
    /// and the block types' part no bigger than with the next type always as symbol 1 and the last
    /// block's own length.
    #[test]
    fn blocks_of_any_types_are_the_same_page() {
        let pages = compress::test_pages();
        let data = pages.iter().min_by_key(|p| p.len()).unwrap();
        let page = Page::new(data);
        let from = read(&compress::stream(data, Mode::Generic, 0), data).unwrap();
        let mut rand = crate::rng::Rng::new(11);
        let mut m = Meter::best();
        for turn in 0..40 {
            let mut c = from.clone();
            for which in 0..3 {
                let types = 2 + rand.below(4);
                for _ in 1..types {
                    c.add_type(which, 0);
                }
                let (_, blocks) = c.blocks_mut(which);
                let mut at: Vec<u32> = (0..1 + rand.below(14)).map(|_| 1 + rand.below(data.len() - 1) as u32).collect();
                at.sort_unstable();
                at.dedup();
                // often two that take turns
                let few = if rand.below(2) == 0 { 2 } else { types };
                blocks.extend(at.into_iter().map(|p| (p, rand.below(few) as u8)));
            }
            let stream = m.stream(&page, &c);
            assert_eq!(stream.len(), m.bits(&page, &c).div_ceil(8) as usize, "turn {turn}");
            assert!(decoded(&stream) == *data, "turn {turn}");
            let again = read(&stream, data).unwrap();
            assert!(again.copies == c.copies && m.stream(&page, &again) == stream, "turn {turn}");
        }
    }

    /// Copies said by random symbols of those that name their distance: the same page, read back as
    /// said, the changes' bits those of the whole count; `settle` makes none bigger.
    #[test]
    fn distances_by_any_name_are_the_same_page() {
        let pages = compress::test_pages();
        let mut rand = crate::rng::Rng::new(13);
        for data in [&pages[0], pages.iter().min_by_key(|p| p.len()).unwrap()] {
            let page = Page::new(data);
            let from = read(&compress::stream(data, Mode::Generic, 0), data).unwrap();
            let mut m = Meter::with(Care::Close);
            for _ in 0..20 {
                let mut c = from.clone();
                let (mut ring, mut pos) = (symbols::FIRST_RING, 0);
                for k in 0..c.copies.len() {
                    let x = c.copies[k];
                    let ways = ways::ways(&c, &x, &ring, x.at - pos);
                    c.copies[k].name = ways[rand.below(ways.len())].name;
                    (ring, pos) = (symbols::turned(&ring, x.distance), x.end());
                }
                let stream = m.stream(&page, &c);
                assert_eq!(stream.len(), m.bits(&page, &c).div_ceil(8) as usize);
                assert!(decoded(&stream) == *data);
                let again = read(&stream, data).unwrap();
                assert!(again.copies == c.copies && c.copies.iter().any(|x| x.name != 0));
                assert!(m.stream(&page, &again) == stream);
            }
            let mut c = from.clone();
            let mut best = Meter::best();
            settle(&page, &mut c, &mut best);
            assert!(best.bits(&page, &c) <= best.bits(&page, &from));
            assert!(c.fits(&page) && decoded(&best.stream(&page, &c)) == *data);
        }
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
