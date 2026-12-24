//! A coding with its symbols counted, so that a change of the parse costs only what it touches.

use super::finest::Reach;
use super::held::{Codes, Held};
use super::codes::{Tables, MAX};
use super::search::Matches;
use super::{
    command_symbol, context_at, copy_code, insert_code, distance_alphabet, distance_extra, distance_symbol, long_distance_symbol, map_form, map_key, number_bits, sent_map, split_bits, Care, Coding, Copy, Histogram, Page, Seen, Split, Word, COPY, COPY_CODES, HEADER, INSERT, MARKS,
};

/// The copies `from..to` of a parse made way for `new`.
#[derive(Clone, Debug, Default)]
pub struct Edit {
    pub from: usize,
    pub to: usize,
    pub new: Vec<Copy>,
}

/// One use of a symbol more or less.
#[derive(Clone, Copy, Debug)]
struct Use {
    kind: u8,
    tree: u8,
    /// the block it is in, by place in the coding's list
    block: u16,
    symbol: u16,
    /// the entry of the context map it goes through (commands: none)
    entry: u16,
    more: bool,
}

/// Per page position what a symbol starting there belongs to: fixed by the block types and the
/// maps, whatever the parse.
#[derive(Clone, Default)]
pub struct Places {
    literal_block: Vec<u16>,
    literal_entry: Vec<u16>,
    literal_tree: Vec<u8>,
    command_block: Vec<u16>,
    distance_block: Vec<u16>,
}

impl Places {
    pub fn new(page: &Page, c: &Coding) -> Places {
        let n = page.data.len();
        let block_at = |blocks: &[(u32, u8)]| {
            let mut out = Vec::with_capacity(n);
            for (k, b) in blocks.iter().enumerate() {
                let end = blocks.get(k + 1).map_or(n, |x| x.0 as usize).min(n);
                out.resize(end.max(b.0 as usize), k as u16);
            }
            out
        };
        let literal_block = block_at(&c.literal_blocks);
        let (mut literal_entry, mut literal_tree) = (Vec::with_capacity(n), Vec::with_capacity(n));
        for (k, b) in c.literal_blocks.iter().enumerate() {
            let end = c.literal_blocks.get(k + 1).map_or(n, |x| x.0 as usize).min(n);
            let t = b.1 as usize;
            let map = &c.literal_map[t * 64..(t + 1) * 64];
            // empty past the end
            let contexts = page.contexts[c.modes[t] as usize].get(b.0 as usize..end).unwrap_or(&[]);
            literal_entry.extend(contexts.iter().map(|&x| (t * 64) as u16 + u16::from(x)));
            literal_tree.extend(contexts.iter().map(|&x| map[x as usize & 63]));
        }
        Places { literal_block, literal_entry, literal_tree, command_block: block_at(&c.command_blocks), distance_block: block_at(&c.distance_blocks) }
    }

    /// What `Window::parse` asks of `from..=to`, in the places of an earlier page: the rest of them
    /// is that page's, or nothing.
    pub fn set(&mut self, data: &[u8], c: &Coding, from: usize, to: usize) {
        let n = data.len();
        if self.literal_tree.len() < n {
            self.literal_tree.resize(n, 0);
            self.command_block.resize(n, 0);
            self.distance_block.resize(n, 0);
        }
        let to = (to + 1).min(n);
        for (blocks, out) in [(&c.command_blocks, &mut self.command_block), (&c.distance_blocks, &mut self.distance_block)] {
            for (k, part) in block_parts(blocks, from, to) {
                out[part].fill(k as u16);
            }
        }
        for (k, part) in block_parts(&c.literal_blocks, from, to) {
            let t = c.literal_blocks[k].1 as usize;
            let map = &c.literal_map[t * 64..(t + 1) * 64];
            for p in part {
                self.literal_tree[p] = map[context_at(c.modes[t], data, p) as usize & 63];
            }
        }
    }
}

/// The symbols of a page's coding, counted.
#[derive(Clone, Debug, Default)]
pub struct Counts {
    /// literals by cluster, commands by type, distances by cluster
    pub trees: Trees,
    /// symbols in each block
    in_block: [Vec<u32>; 3],
    /// symbols through each entry of the literal and the distance map
    in_entry: [Vec<u32>; 2],
    /// the extra bits
    extra: u32,
}

#[derive(Clone)]
pub struct State {
    pub c: Coding,
    pub bits: u32,
    places: Places,
    /// the last distances before each copy, and after the last
    rings: Vec<[u32; 4]>,
    n: Counts,
    tree_bits: [Vec<u32>; 3],
    /// codes chosen with care for the trees a while ago (`hold`), measured by if they still do better
    /// than the quick ones
    held: Codes,
    /// the code lengths now, for a first guess of a change's worth: set by `know_lengths`
    lengths: Lengths,
    /// each symbol's uses through each entry, an alphabet an entry (`know_entries`)
    by_entry: [Vec<u16>; 2],
    /// where the page ends
    end: u32,
    split_bits: [u32; 3],
    /// the maps' bits, and which clusters are in use
    map_bits: [u32; 2],
    used: [Vec<u8>; 2],
}

/// The nodes a copy at one place is tried after. 8 give the same bits, at 1.3 times the time.
const HEADS: usize = 4;

/// The copy lengths, 2 and up, whose costs are worked out side by side.
const NEAR: usize = 16;
/// Something of each of them, where the processor reads and writes them all at once.
#[derive(Clone, Copy, Debug)]
#[repr(align(64))]
struct Near([u32; NEAR]);
static NOTHING: Near = Near([0; NEAR]);

/// The lengths of a match worth trying among the `NEAR`: 2 to 12, all of it, and one less (0 for
/// those, all ones for the rest), by its length; the last row is for every longer one.
static TRIED: [Near; NEAR + 4] = {
    let mut out = [Near([u32::MAX; NEAR]); NEAR + 4];
    let mut len = 2;
    while len < NEAR + 4 {
        let mut l = 2;
        while l < NEAR + 2 {
            if l <= len && (l <= 12 || l + 1 >= len) {
                out[len].0[l - 2] = 0;
            }
            l += 1;
        }
        len += 1;
    }
    out
};

/// Per insert length code the symbol and the extra bits of a command that copies each of the
/// `NEAR` lengths, its distance said; and the symbol with the last distance, unsaid.
static COMMANDS: [[(u16, u16, u16); NEAR]; 24] = {
    let mut out = [[(0, 0, 0); NEAR]; 24];
    let mut insert = 0;
    while insert < 24 {
        let mut k = 0;
        while k < NEAR {
            let copy = COPY_CODES[k + 2] as usize;
            out[insert][k] = (command_symbol(insert, copy, false) as u16, (INSERT[insert].1 + COPY[copy].1) as u16, command_symbol(insert, copy, true) as u16);
            k += 1;
        }
        insert += 1;
    }
    out
};

/// What the symbols cost in 1/16 bit, laid out for `Window::parse`.
#[derive(Clone, Debug, Default)]
pub struct Costs {
    /// per tree
    literals: Vec<[u32; 256]>,
    /// per type
    commands: Vec<[u32; MAX]>,
    /// per type and insert length code, each of the `NEAR` lengths with the extra bits: the
    /// distance said, and (the first 8 codes) the last one, unsaid
    said: Vec<[Near; 24]>,
    unsaid: Vec<[Near; 8]>,
    /// per block type and symbol, after a copy of each of the `NEAR` lengths, with the extra bits
    distances: Vec<Near>,
    alphabet: usize,
    /// per tree the distance symbols' costs, `distances` is made from
    trees: Vec<[u32; DISTANCES]>,
}

/// The most distance symbols there can be.
const DISTANCES: usize = 16 + (15 << 3) + (48 << 3);

impl Costs {
    /// What the literals cost, per tree.
    pub fn literals(&self) -> &[[u32; 256]] {
        &self.literals
    }

    /// The costs from the code lengths, each off by up to `noise.0` bits at random (by
    /// `noise.1`); a symbol not in use yet is taken as 12 bits, if `own` doesn't say otherwise.
    pub fn set(&mut self, c: &Coding, lengths: &Lengths, noise: (u32, u64), own: Option<&Own>) {
        let fresh = |kind: usize, t: usize| own.map_or(12 * 16, |o| o.fresh[kind][t]);
        self.literals.clear();
        self.literals.extend(lengths[0].iter().enumerate().map(|(t, l)| noisy(0, t, l, noise, fresh(0, t))));
        self.commands.clear();
        self.commands.extend(lengths[1].iter().enumerate().map(|(t, l)| noisy(1, t, l, noise, fresh(1, t))));
        self.trees.clear();
        self.trees.extend(lengths[2].iter().enumerate().map(|(t, l)| noisy(2, t, l, noise, fresh(2, t))));
        for &(kind, t, s, more) in own.map_or(&[][..], |o| &o.more) {
            let (t, s) = (t as usize, s as usize);
            *match kind {
                0 => &mut self.literals[t][s],
                1 => &mut self.commands[t][s],
                _ => &mut self.trees[t][s],
            } += more;
        }
        self.said.clear();
        self.unsaid.clear();
        for costs in &self.commands {
            self.said.push(std::array::from_fn(|insert| Near(COMMANDS[insert].map(|(s, extra, _)| costs[s as usize] + u32::from(extra) * 16))));
            self.unsaid.push(std::array::from_fn(|insert| Near(COMMANDS[insert].map(|(_, extra, s)| costs[s as usize] + u32::from(extra) * 16))));
        }
        self.alphabet = distance_alphabet(c.postfix, c.direct);
        self.distances.clear();
        for clusters in c.distance_map.as_chunks::<4>().0 {
            let trees = clusters.map(|t| &self.trees[t as usize]);
            self.distances.extend((0..self.alphabet).map(|s| {
                let extra = distance_extra(s, c.postfix, c.direct) * 16;
                Near(std::array::from_fn(|k| trees[k.min(3)][s] + extra))
            }));
        }
    }
}

/// What a window's symbols cost without the window: the code lengths come from counts it is part of,
/// so that a symbol it alone uses looks as cheap as if it were there anyway.
#[derive(Clone, Debug, Default)]
pub struct Own {
    /// per tree, a symbol not in use: the longest length, and `SAID`
    fresh: [Vec<u32>; 3],
    /// (kind, tree, symbol, the 1/16 bits it costs more)
    more: Vec<(u8, u8, u16, u32)>,
    uses: Vec<Use>,
}

/// The 1/16 bits that a new symbol adds to a code's description.
const SAID: u32 = 3 * 16;

impl Own {
    /// The symbols `self.uses` taken out of the trees.
    fn set(&mut self, trees: &Trees, lengths: &Lengths) {
        for (fresh, lengths) in self.fresh.iter_mut().zip(lengths) {
            fresh.clear();
            fresh.extend(lengths.iter().map(|l| u32::from(*l.iter().max().unwrap()).max(3) * 16 + SAID));
        }
        self.more.clear();
        self.uses.sort_unstable_by_key(|u| (u.kind, u.tree, u.symbol));
        for same in self.uses.chunk_by(|a, b| (a.kind, a.tree, a.symbol) == (b.kind, b.tree, b.symbol)) {
            let u = same[0];
            let (kind, t, s) = (u.kind as usize, u.tree as usize, u.symbol as usize);
            let n = trees[kind][t].counts[s];
            let left = n.saturating_sub(same.len() as u32);
            let more = if left == 0 { self.fresh[kind][t].saturating_sub(u32::from(lengths[kind][t][s]) * 16) } else { ((n as f32 / left as f32).log2() * 16.0) as u32 };
            if more > 0 {
                self.more.push((u.kind, u.tree, u.symbol, more));
            }
        }
    }
}

/// The costs of a tree's symbols (`Costs::set`), of those not in use `fresh`.
fn noisy<const N: usize>(kind: usize, tree: usize, lengths: &[u8], noise: (u32, u64), fresh: u32) -> [u32; N] {
    let mut out = [0; N];
    for (x, &l) in out.iter_mut().zip(lengths) {
        *x = if l == 0 { fresh } else { u32::from(l) * 16 };
    }
    if noise.0 > 0 {
        let salt = noise.1.rotate_left(tree as u32 * 7);
        let m = u64::from(noise.0 * 16);
        // the remainder by `m` as a multiplication: right for 24 bits by 7
        let part = (1 << 32) / m + 1;
        for (x, mark) in out.iter_mut().zip(&MARKS[kind]).take(lengths.len()) {
            let r = (mark ^ salt).wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 40;
            *x += (r - ((r * part) >> 32) * m) as u32;
        }
    }
    out
}

/// What a window is parsed in. Per place in it the cheapest way there known: its cost, and the
/// copy that ends there as the place its literals start << 16 | its distance (0: a word).
#[derive(Default)]
pub struct Window {
    /// the costs `State::parse_again` parses by
    costs: Costs,
    /// the window's own symbols taken out of those, if so
    pub own: Option<Own>,
    literals: Vec<u32>,
    cost: Vec<u32>,
    way: Vec<u32>,
    /// where that copy starts, and its word if it is one
    at: Vec<u32>,
    words: Vec<Word>,
    /// the last distances after it
    rings: Vec<[u32; 4]>,
}

/// What can be copied at a place of the page.
pub trait Offers {
    /// Matches (distance, longest length), and dictionary words (page bytes, word).
    fn at(&mut self, p: usize) -> (&[(u32, u32)], &[(u32, Word)]);
}

impl Offers for &Matches {
    fn at(&mut self, p: usize) -> (&[(u32, u32)], &[(u32, Word)]) {
        (&self.copies[p], &self.words[p])
    }
}

/// The code lengths of a coding's trees: literals, commands, distances.
pub type Lengths = [Vec<Vec<u8>>; 3];
/// The counts of their symbols.
pub type Trees = [Vec<Histogram>; 3];

/// The code lengths of the trees: the held codes' (after `State::adopt`), else the quick ones'.
pub fn lengths(trees: &Trees, held: &Codes, w: &mut Work) -> Lengths {
    std::array::from_fn(|kind| {
        let held = held[kind].iter().map(Some).chain(std::iter::repeat(None));
        trees[kind].iter().zip(held).map(|(h, held)| match held {
            Some(held) if held.suits(&h.counts) => held.lengths.clone(),
            _ => Tables::lengths_of(&h.counts, w.quick(h, kind).1),
        }).collect()
    })
}

/// What a window is parsed with.
pub struct View<'a> {
    pub page: &'a Page,
    pub c: &'a Coding,
    pub places: &'a Places,
    pub costs: &'a Costs,
}

/// A node copies are tried after.
#[derive(Clone, Copy, Default)]
struct Head {
    /// its place in the window
    at: usize,
    /// its cost less the literals up to it
    key: i32,
    kind: usize,
    ring: [u32; 4],
}

/// A match at a distance one of the symbols 0 to 15 stands for.
#[derive(Clone, Copy, Default)]
struct Hit {
    symbol: usize,
    distance: u32,
    len: usize,
}

/// Takes the ways that cost less than those known: commands at `said` and `base`, after the nodes
/// of `from`, their distances at `to`, for the lengths `tried`; `way` is what `from` leaves out
/// of the way. Not inlined, and without a choice made in it, so that it is compiled to a few
/// instructions on all of them at once.
#[inline(never)]
fn relax(known: &mut Ways, said: &Near, from: &Near, to: &Near, tried: &Near, base: u32, way: u32) {
    let mut cost = [0; NEAR];
    for i in 0..NEAR {
        cost[i] = (said.0[i] + base + to.0[i]) | tried.0[i];
    }
    let mut better = [0; NEAR];
    for i in 0..NEAR {
        better[i] = u32::from(cost[i] < known.cost.0[i]).wrapping_neg();
    }
    for i in 0..NEAR {
        known.cost.0[i] = known.cost.0[i].min(cost[i]);
    }
    for i in 0..NEAR {
        known.way.0[i] = known.way.0[i] & !better[i] | (from.0[i] | way) & better[i];
    }
}

/// The cheapest ways known of the `NEAR` lengths.
struct Ways {
    cost: Near,
    way: Near,
}

/// The ways to the places past those, from `k`.
struct Far<'a> {
    cost: &'a mut [u32],
    way: &'a mut [u32],
    at: &'a mut [u32],
    k: u32,
}

impl Far<'_> {
    /// Takes the (cost, way) of a copy of `len` bytes if it is cheaper; it is only worked out if
    /// `least`, which it can't be under, is.
    #[inline(always)]
    fn relax(&mut self, len: usize, least: u32, by: impl FnOnce() -> (u32, u32)) {
        let to = len - 2 - NEAR;
        if least < self.cost[to] {
            let (cost, way) = by();
            if cost < self.cost[to] {
                (self.cost[to], self.way[to], self.at[to]) = (cost, way, self.k);
            }
        }
    }
}

/// `k` for the lengths whose cost has changed.
#[inline(never)]
fn started(at: &mut [u32; NEAR], now: &[u32; NEAR], was: &[u32; NEAR], k: u32) {
    for i in 0..NEAR {
        let changed = u32::from(now[i] != was[i]).wrapping_neg();
        at[i] = at[i] & !changed | k & changed;
    }
}

impl Window {
    /// The cheapest way through a window of the page, with the last distances `ring` before it and
    /// the copy `after` it: its copies, added to `out`. The last distances are those of the
    /// cheapest way to each position, so it isn't always the best there is.
    pub fn parse(&mut self, v: &View, window: std::ops::Range<usize>, ring: &[u32; 4], after: Option<&Copy>, offers: &mut impl Offers, out: &mut Vec<Copy>) {
        let (c, places, costs) = (v.c, v.places, v.costs);
        let data = &v.page.data[..];
        let (start, end) = (window.start, window.end);
        let n = end - start;
        self.literals.clear();
        self.literals.push(0);
        let mut sum = 0;
        for (&t, &b) in places.literal_tree[start..end].iter().zip(&data[start..end]) {
            sum += costs.literals[t as usize][b as usize];
            self.literals.push(sum);
        }
        let literals = &self.literals[..];
        let kind_at = |s: usize| c.command_blocks[places.command_block[start + s] as usize].1 as usize;
        // the distance symbols' costs of a copy at `k`
        let distances_at = |k: usize| &costs.distances[c.distance_blocks[places.distance_block[start + k] as usize].1 as usize * costs.alphabet..][..costs.alphabet];
        // some to spare past the end, for the `NEAR` lengths at once
        self.cost.clear();
        self.cost.resize(n + 2 + NEAR, u32::MAX);
        if self.way.len() < n + 2 + NEAR {
            self.way.resize(n + 2 + NEAR, 0);
            self.at.resize(n + 2 + NEAR, 0);
            self.words.resize(n + 2 + NEAR, Word::default());
            self.rings.resize(n + 2 + NEAR, [0; 4]);
        }
        let (cost, way, starts) = (&mut self.cost[..], &mut self.way[..], &mut self.at[..]);
        let (words_to, rings) = (&mut self.words[..], &mut self.rings[..]);
        cost[0] = 0;
        rings[0] = *ring;
        // the few nodes a copy may follow: the cheapest, less the literals up to them
        let mut heads = [Head::default(); HEADS];
        let mut many = 0;
        let mut hits = [[Hit::default(); 16]; HEADS];
        for k in 0..n {
            if cost[k] != u32::MAX {
                // nothing comes back to it: its last distances are settled
                if k > 0 {
                    rings[k] = turned(&rings[way[k] as usize >> 16], way[k] & 0xffff);
                }
                let key = cost[k] as i32 - literals[k] as i32;
                let at = heads[..many].iter().position(|h| h.key > key).unwrap_or(many);
                if at < HEADS {
                    many = (many + 1).min(HEADS);
                    for i in (at + 1..many).rev() {
                        heads[i] = heads[i - 1];
                    }
                    heads[at] = Head { at: k, key, kind: kind_at(k), ring: rings[k] };
                }
            }
            let p = start + k;
            let most = n - k;
            if most < 2 {
                continue;
            }
            let heads = &heads[..many];
            let (matches, words) = offers.at(p);
            // the matches at the distances the last four stand for, once for heads that share them
            let mut found = [(0, 0); HEADS];
            let mut any = !matches.is_empty() || !words.is_empty();
            for (i, h) in heads.iter().enumerate() {
                found[i] = if let Some(j) = heads[..i].iter().position(|x| x.ring == h.ring) {
                    found[j]
                } else {
                    let mut left = recent_hits(data, p, &h.ring);
                    let mut m = 0;
                    while left != 0 {
                        let symbol = left.trailing_zeros() as usize;
                        left &= left - 1;
                        let distance = recent(&h.ring)[symbol];
                        hits[i][m] = Hit { symbol, distance, len: alike(&data[p..], &data[p - distance as usize..], most) };
                        m += 1;
                    }
                    any |= m > 0;
                    (i, m)
                };
            }
            if !any {
                continue;
            }
            let distances = distances_at(k);
            let (near, far) = cost[k + 2..].split_first_chunk_mut::<NEAR>().unwrap();
            let (near_way, far_way) = way[k + 2..].split_first_chunk_mut::<NEAR>().unwrap();
            let (near_at, far_at) = starts[k + 2..].split_first_chunk_mut::<NEAR>().unwrap();
            let mut far = Far { cost: far, way: far_way, at: far_at, k: k as u32 };
            let mut now = Ways { cost: Near(*near), way: Near(*near_way) };
            let far_lengths = |len: usize| [len, len - 1].into_iter().filter(|&l| l >= 2 + NEAR);
            // per copy length the cheapest command that says its distance, and its node
            let mut via = Ways { cost: Near([u32::MAX; NEAR]), way: Near([0; NEAR]) };
            for (h, &(list, m)) in heads.iter().zip(&found) {
                let insert = insert_code((k - h.at) as u32);
                let base = (h.key + literals[k] as i32) as u32;
                let said = &costs.said[h.kind][insert];
                let from = (h.at as u32) << 16;
                relax(&mut via, said, &NOTHING, &NOTHING, &NOTHING, base, from);
                for hit in &hits[list][..m] {
                    let tried = &TRIED[hit.len.min(NEAR + 3)];
                    let to = &distances[hit.symbol];
                    let unsaid = hit.symbol == 0 && insert < 8;
                    let (said, to_near) = if unsaid { (&costs.unsaid[h.kind][insert], &NOTHING) } else { (said, to) };
                    relax(&mut now, said, &NOTHING, to_near, tried, base, from | hit.distance);
                    for l in far_lengths(hit.len) {
                        let least = base + if unsaid { 0 } else { to.0[3] };
                        far.relax(l, least, || {
                            let copy = copy_code(l as u32);
                            let short = unsaid && copy < 16;
                            let to = if unsaid && !short { to.0[3] } else { 0 };
                            (least + to + costs.commands[h.kind][command_symbol(insert, copy, short)] + (INSERT[insert].1 + COPY[copy].1) * 16, from | hit.distance)
                        });
                    }
                }
            }
            // the same for a length code past those
            let via_far = |copy: usize| {
                let mut best = (u32::MAX, 0);
                for h in heads {
                    let insert = insert_code((k - h.at) as u32);
                    let cost = (h.key + literals[k] as i32) as u32 + costs.commands[h.kind][command_symbol(insert, copy, false)] + (INSERT[insert].1 + COPY[copy].1) * 16;
                    if cost < best.0 {
                        best = (cost, (h.at as u32) << 16);
                    }
                }
                best
            };
            for &(d, len) in matches {
                let len = (len as usize).min(most);
                let to = &distances[long_distance_symbol(d, c.postfix, c.direct).0];
                let tried = &TRIED[len.min(NEAR + 3)];
                relax(&mut now, &via.cost, &via.way, to, tried, 0, d);
                for l in far_lengths(len) {
                    // no node costs less to go on from than the first
                    far.relax(l, (heads[0].key + literals[k] as i32) as u32 + to.0[3], || {
                        let (cost, from) = via_far(copy_code(l as u32));
                        (cost + to.0[3], from | d)
                    });
                }
            }
            started(near_at, &now.cost.0, near, k as u32);
            (*near, *near_way) = (now.cost.0, now.way.0);
            for &(len, word) in words {
                if len as usize <= most {
                    let said = word.len as usize - 2;
                    let (by, from) = if said < NEAR { (via.cost.0[said], via.way.0[said]) } else { via_far(copy_code(u32::from(word.len))) };
                    let by = by + distances[long_distance_symbol(p as u32 + 1 + word.id, c.postfix, c.direct).0].0[said.min(3)];
                    let to = k + len as usize;
                    if by < cost[to] {
                        (cost[to], way[to], starts[to], words_to[to]) = (by, from, k as u32, word);
                    }
                }
            }
        }
        // on to the copy after the window
        let mut last = (u32::MAX, 0);
        // from the end, where the best is most often: of the same cost the first place is taken
        for s in (0..=n).rev() {
            if cost[s] == u32::MAX {
                continue;
            }
            let mut all = cost[s] + literals[n] - literals[s];
            // what follows only adds to it
            if all > last.0 {
                continue;
            }
            if let Some(x) = after {
                let ring = if s == 0 { *ring } else { turned(&rings[way[s] as usize >> 16], way[s] & 0xffff) };
                let said = if x.distance == 0 { u32::from(x.word.len) } else { x.len };
                let (d, _, _) = if x.distance == 0 { long_distance_symbol(x.at + 1 + x.word.id, c.postfix, c.direct) } else { distance_symbol(x.distance, &ring, c.postfix, c.direct) };
                let insert = insert_code((n - s) as u32);
                let symbol = command_symbol(insert, copy_code(said), d == 0);
                all += costs.commands[kind_at(s)][symbol] + INSERT[insert].1 * 16;
                if symbol >= 128 {
                    all += distances_at(n)[d].0[(said as usize - 2).min(3)] - distance_extra(d, c.postfix, c.direct) * 16;
                }
            }
            if all <= last.0 {
                last = (all, s);
            }
        }
        let first = out.len();
        let mut k = last.1;
        while k > 0 {
            let distance = way[k] & 0xffff;
            let word = if distance == 0 { words_to[k] } else { Word::default() };
            out.push(Copy { at: start as u32 + starts[k], len: k as u32 - starts[k], distance, word });
            k = way[k] as usize >> 16;
        }
        out[first..].reverse();
    }
}

/// The last distances after a copy from `d` back (0: a word).
pub fn turned(ring: &[u32; 4], d: u32) -> [u32; 4] {
    if d == 0 || d == ring[0] { *ring } else { [d, ring[0], ring[1], ring[2]] }
}

/// How many bytes, up to `most`, are the same at the start of both.
pub fn alike(a: &[u8], b: &[u8], most: usize) -> usize {
    let mut n = 0;
    while n < most {
        let (Some(x), Some(y)) = (a[n..].first_chunk(), b[n..].first_chunk()) else {
            return n + a[n..].iter().zip(&b[n..]).take(most - n).take_while(|(x, y)| x == y).count();
        };
        let other = u64::from_le_bytes(*x) ^ u64::from_le_bytes(*y);
        if other != 0 {
            return most.min(n + other.trailing_zeros() as usize / 8);
        }
        n += 8;
    }
    most
}

/// The symbols 0 to 15 whose distances have the two bytes at `p`, a bit each.
fn recent_hits(data: &[u8], p: usize, ring: &[u32; 4]) -> u32 {
    let pair = [data[p], data[p + 1]];
    let there = |d: usize| d > 0 && d <= p && data[p - d..][..2] == pair;
    let mut hits = u32::from(there(ring[2] as usize)) << 2 | u32::from(there(ring[3] as usize)) << 3;
    // the last two distances, from 3 more to 3 less, are seven places in a row
    for (d, symbols) in [(ring[0] as usize, [9, 7, 5, 0, 4, 6, 8]), (ring[1] as usize, [15, 13, 11, 1, 10, 12, 14])] {
        if d > 3 && d + 3 <= p {
            let bytes = u64::from_le_bytes(*data[p - d - 3..].first_chunk().unwrap());
            // the top bit of each byte that is `b`
            let is = |b: u8| {
                let x = bytes ^ (u64::from(b) * 0x0101_0101_0101_0101);
                !(((x & 0x7f7f_7f7f_7f7f_7f7f) + 0x7f7f_7f7f_7f7f_7f7f) | x | 0x7f7f_7f7f_7f7f_7f7f)
            };
            let mut both = is(pair[0]) & is(pair[1]) >> 8;
            while both != 0 {
                hits |= 1 << symbols[both.trailing_zeros() as usize / 8];
                both &= both - 1;
            }
        } else {
            for (k, &s) in symbols.iter().enumerate() {
                hits |= u32::from(there((d + 3).saturating_sub(k))) << s;
            }
        }
    }
    hits
}

/// The distances of the symbols 0 to 15 (0: none).
fn recent(ring: &[u32; 4]) -> [u32; 16] {
    let (a, b) = (ring[0], ring[1]);
    let less = |d: u32, n: u32| d.saturating_sub(n);
    [a, b, ring[2], ring[3], less(a, 1), a + 1, less(a, 2), a + 2, less(a, 3), a + 3, less(b, 1), b + 1, less(b, 2), b + 2, less(b, 3), b + 3]
}

/// What a change is worked out in.
#[derive(Default)]
pub struct Work {
    uses: Vec<Use>,
    rings: Vec<[u32; 4]>,
    touched: Vec<(u8, u8)>,
    pub tables: Tables,
    pub seen: Seen,
}

impl Work {
    /// The bits of a tree's quick code, and whether it is the one from smoothed counts.
    fn quick(&mut self, h: &Histogram, kind: usize) -> (u32, bool) {
        let alphabet = h.counts.len();
        let x = self.seen.get(h.key(kind, alphabet), || {
            let (bits, smoothed) = self.tables.quick(&h.counts, alphabet);
            bits << 1 | u32::from(smoothed)
        });
        (x >> 1, x & 1 == 1)
    }
}

/// The blocks of the commands and the distances by where they start in the page.
trait Blocked {
    fn command_block(&self, p: u32) -> u16;
    fn distance_block(&self, p: u32) -> u16;
}

impl Blocked for Places {
    fn command_block(&self, p: u32) -> u16 {
        self.command_block[p as usize]
    }
    fn distance_block(&self, p: u32) -> u16 {
        self.distance_block[p as usize]
    }
}

/// Looked up in the lists: for a few of them.
impl Blocked for Coding {
    fn command_block(&self, p: u32) -> u16 {
        block_at(&self.command_blocks, p)
    }
    fn distance_block(&self, p: u32) -> u16 {
        block_at(&self.distance_blocks, p)
    }
}

/// The parts of `from..to` in one block each, with its place in the list.
fn block_parts(blocks: &[(u32, u8)], from: usize, to: usize) -> impl Iterator<Item = (usize, std::ops::Range<usize>)> {
    (block_at(blocks, from as u32) as usize..blocks.len()).map_while(move |k| {
        let start = from.max(blocks[k].0 as usize);
        (start < to).then(|| (k, start..blocks.get(k + 1).map_or(to, |b| to.min(b.0 as usize))))
    })
}

fn block_at(blocks: &[(u32, u8)], p: u32) -> u16 {
    if blocks.len() == 1 { 0 } else { blocks.partition_point(|b| b.0 <= p) as u16 - 1 }
}

/// The insert-only command after the last copy: its type, its insert code.
type Tail = Option<(u8, usize)>;

/// The symbols of one command and its copy, from `pos` on with `ring`; returns the ring after.
#[expect(clippy::too_many_arguments)]
#[inline(always)]
fn command_uses(places: &impl Blocked, c: &Coding, x: &Copy, pos: u32, ring: &[u32; 4], more: bool, mut each: impl FnMut(Use), extra: &mut i32) -> [u32; 4] {
    let sign = if more { 1 } else { -1 };
    let insert = insert_code(x.at - pos);
    let said = if x.distance == 0 { u32::from(x.word.len) } else { x.len };
    let copy = copy_code(said);
    let (d, _, bits) = if x.distance == 0 { long_distance_symbol(x.at + 1 + x.word.id, c.postfix, c.direct) } else { distance_symbol(x.distance, ring, c.postfix, c.direct) };
    let s = command_symbol(insert, copy, d == 0);
    *extra += sign * (INSERT[insert].1 + COPY[copy].1) as i32;
    let block = places.command_block(pos);
    each(Use { kind: 1, tree: c.command_blocks[block as usize].1, block, symbol: s as u16, entry: 0, more });
    if s >= 128 {
        *extra += sign * bits as i32;
        let block = places.distance_block(x.at);
        let entry = c.distance_blocks[block as usize].1 as usize * 4 + (said as usize - 2).min(3);
        each(Use { kind: 2, tree: c.distance_map[entry], block, symbol: d as u16, entry: entry as u16, more });
    }
    if x.distance != 0 && d != 0 { [x.distance, ring[0], ring[1], ring[2]] } else { *ring }
}

fn literal_uses(places: &Places, data: &[u8], from: u32, to: u32, more: bool, uses: &mut Vec<Use>) {
    for p in from as usize..to as usize {
        uses.push(Use { kind: 0, tree: places.literal_tree[p], block: places.literal_block[p], symbol: u16::from(data[p]), entry: places.literal_entry[p], more });
    }
}

/// The insert-only command at the end of the page of `c`, `end` bytes long.
fn tail(c: &Coding, end: u32) -> Tail {
    let pos = c.copies.last().map_or(0, Copy::end);
    (pos < end).then(|| (c.command_blocks[block_at(&c.command_blocks, pos) as usize].1, insert_code(end - pos)))
}

/// The distances the first copies may name without them having been used.
pub const FIRST_RING: [u32; 4] = [4, 11, 15, 16];

/// The last distances after `copies`, a page's first.
pub fn ring_after(copies: &[Copy]) -> [u32; 4] {
    let (mut ring, mut m) = ([0; 4], 0);
    for d in copies.iter().rev().map(|x| x.distance).filter(|&d| d != 0).chain(FIRST_RING) {
        if m == 0 || ring[m - 1] != d {
            ring[m] = d;
            m += 1;
            if m == 4 {
                break;
            }
        }
    }
    ring
}

impl Counts {
    fn count(&mut self, u: &Use) {
        self.trees[u.kind as usize][u.tree as usize].count(u.kind as usize, u.symbol as usize, u.more);
        let by = if u.more { 1 } else { u32::MAX };
        let b = &mut self.in_block[u.kind as usize][u.block as usize];
        *b = b.wrapping_add(by);
        if u.kind != 1 {
            let e = &mut self.in_entry[usize::from(u.kind == 2)][u.entry as usize];
            *e = e.wrapping_add(by);
        }
    }

    /// The insert-only command at the end more or less; its symbol is left to `measure_tree`.
    pub fn tail(&mut self, c: &Coding, end: u32, more: bool) {
        if let Some((_, insert)) = tail(c, end) {
            let (one, extra) = if more { (1, INSERT[insert].1) } else { (u32::MAX, INSERT[insert].1.wrapping_neg()) };
            self.extra = self.extra.wrapping_add(extra);
            let b = &mut self.in_block[1][block_at(&c.command_blocks, c.copies.last().map_or(0, Copy::end)) as usize];
            *b = b.wrapping_add(one);
        }
    }
}

/// The counts of one page made those of another.
pub struct Tally<'a> {
    pub n: Counts,
    /// the code lengths of the first
    pub lengths: &'a Lengths,
    /// the bits it has cost so far at those: about what it will have cost
    pub change: i32,
}

/// What a symbol that has no code yet is taken for in `Tally::change`: less than it will cost.
const UNUSED: i32 = 6;

impl Tally<'_> {
    fn count(&mut self, u: &Use) {
        self.n.count(u);
        let l = match self.lengths[u.kind as usize][u.tree as usize][u.symbol as usize] {
            0 => UNUSED,
            l => i32::from(l),
        };
        self.change += if u.more { l } else { -l };
    }

    /// The literals `from..to` of the page of `c` more or less.
    fn literals(&mut self, c: &Coding, data: &[u8], from: u32, to: u32, more: bool) {
        if from >= to {
            return;
        }
        let mut block = block_at(&c.literal_blocks, from);
        for p in from..to {
            while c.literal_blocks.get(block as usize + 1).is_some_and(|b| b.0 <= p) {
                block += 1;
            }
            let t = c.literal_blocks[block as usize].1 as usize;
            let entry = t * 64 + context_at(c.modes[t], data, p as usize) as usize;
            self.count(&Use { kind: 0, tree: c.literal_map[entry], block, symbol: u16::from(data[p as usize]), entry: entry as u16, more });
        }
    }

    /// The command of copy `k` of `c` alone, more or less, with `ring` before it; returns the ring
    /// after.
    fn command(&mut self, c: &Coding, k: usize, ring: &[u32; 4], more: bool) -> [u32; 4] {
        let pos = if k == 0 { 0 } else { c.copies[k - 1].end() };
        let mut extra = 0;
        let ring = command_uses(c, c, &c.copies[k], pos, ring, more, |u| self.count(&u), &mut extra);
        self.n.extra = self.n.extra.wrapping_add_signed(extra);
        self.change += extra;
        ring
    }

    /// The commands of the copies `of` of the page of `c` with their literals, more or less, and
    /// the literals after them if they are its `last`; `ring` as before.
    pub fn stretch(&mut self, c: &Coding, data: &[u8], of: std::ops::Range<usize>, last: bool, ring: &[u32; 4], more: bool) -> [u32; 4] {
        let mut ring = *ring;
        let mut pos = if of.start == 0 { 0 } else { c.copies[of.start - 1].end() };
        for k in of {
            self.literals(c, data, pos, c.copies[k].at, more);
            ring = self.command(c, k, &ring, more);
            pos = c.copies[k].end();
        }
        if last {
            self.literals(c, data, pos, data.len() as u32, more);
        }
        ring
    }

    /// From the counts of `old` to those of `new`, where copies `i..` of the one and `j..` of the
    /// other, `n` of them, are the same but for how far back they reach; `rings` as before the
    /// first in each, left as after the last.
    pub fn reached(&mut self, old: &Coding, new: &Coding, i: usize, j: usize, n: usize, rings: &mut [[u32; 4]; 2]) {
        for k in 0..n {
            let (a, b) = (&old.copies[i + k], &new.copies[j + k]);
            // a word is said by how far it is from the start of the page
            if a.distance == b.distance && (rings[0] == rings[1] || a.distance == 0) && (a.distance != 0 || a.at == b.at) {
                rings[0] = turned(&rings[0], a.distance);
                rings[1] = turned(&rings[1], b.distance);
            } else {
                rings[0] = self.command(old, i + k, &rings[0], false);
                rings[1] = self.command(new, j + k, &rings[1], true);
            }
        }
    }
}

impl State {
    /// `c` counted, ready to be changed.
    pub fn new(page: &Page, c: Coding, w: &mut Work) -> State {
        State::with(page, c, Codes::default(), w)
    }

    /// `new`, with the codes held for a coding like it.
    pub fn with(page: &Page, c: Coding, held: Codes, w: &mut Work) -> State {
        let places = Places::new(page, &c);
        let mut s = State::placed(page, c, places, held, w);
        let tail = s.last();
        for kind in 0..3 {
            s.lengths[kind].resize(s.n.trees[kind].len(), Vec::new());
            for t in 0..s.n.trees[kind].len() {
                s.keep_lengths(kind, t, tail, w);
            }
        }
        s
    }

    pub fn held(&self) -> &Codes {
        &self.held
    }

    /// Chooses codes with care for the trees that changed since theirs were.
    pub fn hold(&mut self, reach: Reach, w: &mut Work) {
        let tail = self.last();
        for kind in 0..3 {
            for t in 0..self.n.trees[kind].len() {
                if self.held[kind][t].stale {
                    self.held[kind][t] = self.with_tail(kind, t, tail, |h, held| held.choose(&h.counts, reach, &mut w.tables));
                    self.tree_bits[kind][t] = self.measure_tree(kind, t, tail, w);
                    self.keep_lengths(kind, t, tail, w);
                    self.held[kind][t].stale = false;
                }
            }
        }
        self.bits = self.total();
    }

    /// Counts the symbols by the entries of the maps, for `try_map`.
    pub fn know_entries(&mut self, page: &Page) {
        let alphabet = self.n.trees[2][0].counts.len();
        self.by_entry = [vec![0; self.c.literal_map.len() * 256], vec![0; self.c.distance_map.len() * alphabet]];
        let [literals, distances] = &mut self.by_entry;
        let (mut pos, mut ring, mut extra) = (0, FIRST_RING, 0);
        for x in self.c.copies.iter().map(Some).chain([None]) {
            let to = x.map_or(page.data.len(), |x| x.at as usize);
            for p in pos as usize..to {
                literals[self.places.literal_entry[p] as usize * 256 + page.data[p] as usize] += 1;
            }
            let Some(x) = x else { break };
            let count = |u: Use| {
                if u.kind == 2 {
                    distances[u.entry as usize * alphabet + u.symbol as usize] += 1;
                }
            };
            ring = command_uses(&self.places, &self.c, x, pos, &ring, true, count, &mut extra);
            pos = x.end();
        }
    }

    /// The entries in use of the literal (0) or the distance (1) map.
    pub fn entries(&self, k: usize) -> impl Iterator<Item = usize> {
        self.n.in_entry[k].iter().enumerate().filter(|&(_, &n)| n > 0).map(|(e, _)| e)
    }

    /// What the symbols of an entry cost in each tree at the code lengths now.
    pub fn entry_costs(&self, k: usize, entry: usize, out: &mut Vec<u32>) {
        let trees = &self.lengths[2 * k];
        let alphabet = self.n.trees[2 * k][0].counts.len();
        out.clear();
        out.resize(trees.len(), 0);
        for (s, &n) in self.by_entry[k][entry * alphabet..][..alphabet].iter().enumerate() {
            if n > 0 {
                for (o, l) in out.iter_mut().zip(trees) {
                    *o += u32::from(n) * if l[s] == 0 { 12 } else { u32::from(l[s]) };
                }
            }
        }
    }

    /// The uses of the entry's symbols moved from one tree to another.
    fn move_entry(&mut self, k: usize, entry: usize, from: u8, to: u8) {
        let kind = 2 * k;
        let alphabet = self.n.trees[kind][0].counts.len();
        for (s, &n) in self.by_entry[k][entry * alphabet..][..alphabet].iter().enumerate() {
            if n > 0 {
                let m = MARKS[kind][s].wrapping_mul(u64::from(n));
                let h = &mut self.n.trees[kind][from as usize];
                h.counts[s] -= u32::from(n);
                h.key = h.key.wrapping_sub(m);
                let h = &mut self.n.trees[kind][to as usize];
                h.counts[s] += u32::from(n);
                h.key = h.key.wrapping_add(m);
            }
        }
    }

    /// Tries other trees for entries of the literal (0) or the distance (1) map: (entry, tree), one
    /// past the last tree a new one. Like `try_edit`, after `know_entries`.
    pub fn try_map(&mut self, k: usize, new: &[(usize, u8)], w: &mut Work, accept: impl FnOnce(u32) -> bool) -> bool {
        let kind = 2 * k;
        let many = self.n.trees[kind].len();
        let most = new.iter().map(|x| x.1 as usize + 1).max().unwrap_or(0);
        while self.n.trees[kind].len() < most {
            let alphabet = self.n.trees[kind][0].counts.len();
            self.n.trees[kind].push(Histogram::new(alphabet));
            self.tree_bits[kind].push(0);
            self.lengths[kind].push(vec![0; alphabet]);
            self.held[kind].push(Held::default());
        }
        let map = |c: &mut Coding, e: usize, t: u8| std::mem::replace(if k == 0 { &mut c.literal_map[e] } else { &mut c.distance_map[e] }, t);
        let mut old: Vec<(usize, u8)> = Vec::with_capacity(new.len());
        w.touched.clear();
        for &(e, t) in new {
            let was = map(&mut self.c, e, t);
            old.push((e, was));
            if was != t {
                self.move_entry(k, e, was, t);
                for t in [was, t] {
                    if !w.touched.contains(&(kind as u8, t)) {
                        w.touched.push((kind as u8, t));
                    }
                }
            }
        }
        let touched = std::mem::take(&mut w.touched);
        let before = (self.bits, self.map_bits, self.used.clone());
        let old_bits: Vec<u32> = touched.iter().map(|&(_, t)| self.tree_bits[kind][t as usize]).collect();
        for &(_, t) in &touched {
            self.tree_bits[kind][t as usize] = self.measure_tree(kind, t as usize, None, w);
        }
        self.measure_map(k, w);
        self.bits = self.total();
        let kept = !touched.is_empty() && accept(self.bits);
        if kept {
            for &(_, t) in &touched {
                self.keep_lengths(kind, t as usize, None, w);
            }
            if k == 0 {
                for (t, &e) in self.places.literal_tree.iter_mut().zip(&self.places.literal_entry) {
                    *t = self.c.literal_map[e as usize];
                }
            }
        } else {
            for (&(_, t), &b) in touched.iter().zip(&old_bits) {
                self.tree_bits[kind][t as usize] = b;
            }
            for &(e, was) in old.iter().rev() {
                let t = map(&mut self.c, e, was);
                if t != was {
                    self.move_entry(k, e, t, was);
                }
            }
            (self.bits, self.map_bits, self.used) = before;
            self.n.trees[kind].truncate(many);
            self.tree_bits[kind].truncate(many);
            self.lengths[kind].truncate(many);
            self.held[kind].truncate(many);
        }
        w.touched = touched;
        kept
    }

    /// `placed`, with the counts known.
    pub fn known(page: &Page, c: Coding, n: Counts, held: Codes, w: &mut Work) -> State {
        let places = Places::new(page, &c);
        let mut rings = Vec::with_capacity(c.copies.len() + 1);
        rings.push(FIRST_RING);
        for (k, x) in c.copies.iter().enumerate() {
            rings.push(turned(&rings[k], x.distance));
        }
        State::measured(c, n, held, places, rings, page.data.len() as u32, w)
    }

    /// `c` counted, without its code lengths: enough for its bits.
    pub fn placed(page: &Page, c: Coding, places: Places, held: Codes, w: &mut Work) -> State {
        let n = page.data.len();
        let alphabet = distance_alphabet(c.postfix, c.direct);
        let clusters = |m: &[u8]| m.iter().max().map_or(1, |&x| x as usize + 1);
        let sizes = [(clusters(&c.literal_map), 256), (c.command_blocks.iter().map(|b| b.1 as usize + 1).max().unwrap(), MAX), (clusters(&c.distance_map), alphabet)];
        let mut counts = Counts {
            trees: sizes.map(|(k, a)| vec![Histogram::new(a); k]),
            in_block: [vec![0; c.literal_blocks.len()], vec![0; c.command_blocks.len()], vec![0; c.distance_blocks.len()]],
            in_entry: [vec![0; c.literal_map.len()], vec![0; c.distance_map.len()]],
            extra: 0,
        };
        let mut rings = Vec::with_capacity(c.copies.len() + 1);
        let (mut pos, mut ring, mut extra) = (0, FIRST_RING, 0);
        // counted without the trees' keys, which are quicker made at the end
        let Counts { trees, in_block, in_entry, .. } = &mut counts;
        let [literals, commands, distances] = trees;
        let one_block = in_block[0].len() == 1;
        for x in c.copies.iter().map(Some).chain([None]) {
            rings.push(ring);
            let run = pos as usize..x.map_or(n, |x| x.at as usize);
            if one_block {
                in_block[0][0] += run.len() as u32;
            } else {
                for &b in &places.literal_block[run.clone()] {
                    in_block[0][b as usize] += 1;
                }
            }
            for ((&b, &t), &e) in page.data[run.clone()].iter().zip(&places.literal_tree[run.clone()]).zip(&places.literal_entry[run]) {
                literals[t as usize].counts[b as usize] += 1;
                in_entry[0][e as usize] += 1;
            }
            if let Some(x) = x {
                let count = |u: Use| {
                    in_block[u.kind as usize][u.block as usize] += 1;
                    if u.kind == 1 {
                        commands[u.tree as usize].counts[u.symbol as usize] += 1;
                    } else {
                        distances[u.tree as usize].counts[u.symbol as usize] += 1;
                        in_entry[1][u.entry as usize] += 1;
                    }
                };
                ring = command_uses(&places, &c, x, pos, &ring, true, count, &mut extra);
                pos = x.end();
            }
        }
        for (kind, trees) in trees.iter_mut().enumerate() {
            for h in trees {
                h.set_key(kind);
            }
        }
        counts.extra = extra as u32;
        counts.tail(&c, n as u32, true);
        State::measured(c, counts, held, places, rings, n as u32, w)
    }

    /// `c` with its symbols counted: what is left is the codes' sizes. `places` and `rings` are
    /// for changes, and may be empty without them; the page ends at `end`.
    pub fn measured(c: Coding, n: Counts, mut held: Codes, places: Places, rings: Vec<[u32; 4]>, end: u32, w: &mut Work) -> State {
        let tail = tail(&c, end);
        for (held, trees) in held.iter_mut().zip(&n.trees) {
            held.resize_with(trees.len(), Held::default);
        }
        let mut s = State {
            bits: 0,
            held,
            by_entry: Default::default(),
            end,
            tree_bits: n.trees.each_ref().map(|t| vec![0; t.len()]),
            lengths: Default::default(),
            split_bits: [0; 3],
            map_bits: [0; 2],
            used: Default::default(),
            places,
            rings,
            n,
            c,
        };
        for kind in 0..3 {
            for t in 0..s.n.trees[kind].len() {
                s.tree_bits[kind][t] = s.measure_tree(kind, t, tail, w);
            }
        }
        for kind in 0..3 {
            s.split_bits[kind] = s.measure_split(kind, w);
        }
        for k in 0..2 {
            s.measure_map(k, w);
        }
        s.bits = s.total();
        s
    }

    /// The code lengths, for the changes: `new` doesn't work them out.
    pub fn know_lengths(&mut self, lengths: Lengths) {
        self.lengths = lengths;
    }

    /// The coding, its bits, its symbols' counts and the codes held for them.
    pub fn parts(self) -> (Coding, u32, Counts, Codes) {
        (self.c, self.bits, self.n, self.held)
    }

    /// The held codes made to suit the trees as they are, those too far off by now dropped.
    pub fn adopt(&mut self, w: &mut Work) {
        let tail = self.last();
        for kind in 0..3 {
            for t in 0..self.n.trees[kind].len() {
                let quick = self.with_tail(kind, t, tail, |h, _| w.quick(h, kind).0);
                if quick < self.tree_bits[kind][t] {
                    self.tree_bits[kind][t] = quick;
                    self.held[kind][t] = Held::default();
                }
                self.fit(kind, t, tail, w);
            }
        }
        self.bits = self.total();
    }

    fn tail(&self, pos: u32, end: u32) -> Tail {
        (pos < end).then(|| (self.c.command_blocks[self.places.command_block[pos as usize] as usize].1, insert_code(end - pos)))
    }

    fn apply(&mut self, uses: &[Use], back: bool) {
        for u in uses {
            self.n.count(&Use { more: u.more != back, ..*u });
            if u.kind != 1 {
                let alphabet = self.n.trees[u.kind as usize][0].counts.len();
                if let Some(n) = self.by_entry[usize::from(u.kind == 2)].get_mut(u.entry as usize * alphabet + u.symbol as usize) {
                    *n = n.wrapping_add(if u.more != back { 1 } else { u16::MAX });
                }
            }
        }
    }

    fn last(&self) -> Tail {
        tail(&self.c, self.end)
    }

    /// `with` a tree and its held code, the insert-only command counted as the cheapest of its
    /// symbols for as long as this takes.
    fn with_tail<T>(&mut self, kind: usize, t: usize, tail: Tail, with: impl FnOnce(&Histogram, &Held) -> T) -> T {
        let h = &mut self.n.trees[kind][t];
        let tail = tail.filter(|x| kind == 1 && x.0 as usize == t).map(|x| h.tail_symbol(x.1));
        if let Some(s) = tail {
            h.count(1, s, true);
        }
        let out = with(h, &self.held[kind][t]);
        if let Some(s) = tail {
            h.count(1, s, false);
        }
        out
    }

    fn measure_tree(&mut self, kind: usize, t: usize, tail: Tail, w: &mut Work) -> u32 {
        self.with_tail(kind, t, tail, |h, held| match held.fit(&h.counts, &mut w.tables) {
            Some((bits, None)) => bits,
            Some((bits, Some(_))) => bits.min(w.quick(h, kind).0),
            None => w.quick(h, kind).0,
        })
    }

    /// Makes a tree's held code suit it; false if it is measured by the quick one instead.
    fn fit(&mut self, kind: usize, t: usize, tail: Tail, w: &mut Work) -> bool {
        let fit = self.with_tail(kind, t, tail, |h, held| held.fit(&h.counts, &mut w.tables).filter(|x| x.1.is_none() || x.0 <= w.quick(h, kind).0));
        let held = &mut self.held[kind][t];
        held.stale = true;
        if let Some((_, Some(new))) = fit {
            *held = new;
            return true;
        }
        fit.is_some()
    }

    /// The lengths of the code a tree was measured by, and that code held.
    fn keep_lengths(&mut self, kind: usize, t: usize, tail: Tail, w: &mut Work) {
        if self.fit(kind, t, tail, w) {
            self.lengths[kind][t].clone_from(&self.held[kind][t].lengths);
        } else {
            let h = &self.n.trees[kind][t];
            self.lengths[kind][t] = Tables::lengths_of(&h.counts, w.quick(h, kind).1);
        }
    }

    fn split(&self, kind: usize) -> Split {
        let blocks = [&self.c.literal_blocks, &self.c.command_blocks, &self.c.distance_blocks][kind];
        let mut s = Split::default();
        for (b, &n) in blocks.iter().zip(&self.n.in_block[kind]) {
            s.add_many(b.1, n);
        }
        if s.types.is_empty() {
            s.types.push(0);
        }
        s
    }

    fn measure_split(&self, kind: usize, w: &mut Work) -> u32 {
        if self.n.in_block[kind].len() == 1 { number_bits(1) } else { split_bits(&mut w.tables, &self.split(kind), Care::Quick) }
    }

    /// The bits of the literal (0) or the distance (1) map, and its clusters in use.
    fn measure_map(&mut self, k: usize, w: &mut Work) {
        let (map, per, kind) = if k == 0 { (&self.c.literal_map, 64, 0) } else { (&self.c.distance_map, 4, 2) };
        let split = self.split(kind);
        let used: Vec<bool> = split.types.iter().flat_map(|&t| self.n.in_entry[k][t as usize * per..(t as usize + 1) * per].iter().map(|&n| n > 0)).collect();
        let mut out = Vec::new();
        sent_map(map, &split.types, per, &used, &mut self.used[k], &mut out);
        let trees = self.used[k].len();
        self.map_bits[k] = number_bits(trees) + if trees > 1 { w.seen.get(map_key(&out, trees, Care::Quick), || map_form(&mut w.tables, &out, trees, Care::Quick).0) } else { 0 };
    }

    fn total(&self) -> u32 {
        let trees = |kind: usize, used: &[u8]| -> u32 { used.iter().map(|&t| self.tree_bits[kind][t as usize]).sum() };
        // the command types in use: their trees go by the split
        let commands: u32 = if self.n.in_block[1].len() == 1 { self.tree_bits[1][self.c.command_blocks[0].1 as usize] } else { self.split(1).types.iter().map(|&t| self.tree_bits[1][t as usize]).sum() };
        let types = if self.n.in_block[0].len() == 1 { 1 } else { self.split(0).types.len() as u32 };
        HEADER + self.n.extra + self.split_bits.iter().sum::<u32>() + 2 + 4 + 2 * types + self.map_bits.iter().sum::<u32>() + trees(0, &self.used[0]) + commands + trees(2, &self.used[1])
    }

    /// The window of the page from the end of copy `from - 1` to the start of copy `to` parsed
    /// again (`Window::parse`) at the code lengths now.
    #[expect(clippy::too_many_arguments)]
    pub fn parse_again(&self, page: &Page, from: usize, to: usize, noise: (u32, u64), offers: &mut impl Offers, w: &mut Window, e: &mut Edit) {
        let copies = &self.c.copies;
        let start = if from == 0 { 0 } else { copies[from - 1].end() as usize };
        let end = copies.get(to).map_or(page.data.len(), |c| c.at as usize);
        (e.from, e.to) = (from, to);
        e.new.clear();
        let mut costs = std::mem::take(&mut w.costs);
        if let Some(own) = &mut w.own {
            own.uses.clear();
            let (mut pos, mut extra) = (start as u32, 0);
            for i in from..to {
                literal_uses(&self.places, &page.data, pos, copies[i].at, true, &mut own.uses);
                command_uses(&self.places, &self.c, &copies[i], pos, &self.rings[i], true, |u| own.uses.push(u), &mut extra);
                pos = copies[i].end();
            }
            literal_uses(&self.places, &page.data, pos, end as u32, true, &mut own.uses);
            own.set(&self.n.trees, &self.lengths);
        }
        costs.set(&self.c, &self.lengths, noise, w.own.as_ref());
        let view = View { page, c: &self.c, places: &self.places, costs: &costs };
        w.parse(&view, start..end, &self.rings[from], copies.get(to), offers, &mut e.new);
        w.costs = costs;
    }

    /// Tries an edit of the parse: makes it if `accept` takes the bits it leads to, else leaves
    /// everything as it was. A change whose symbols alone cost `margin` bits more at the code
    /// lengths now isn't measured.
    pub fn try_edit(&mut self, page: &Page, e: &Edit, margin: i32, w: &mut Work, accept: impl FnOnce(u32) -> bool) -> bool {
        let n = self.c.copies.len();
        let end = page.data.len() as u32;
        let from = if e.from == 0 { 0 } else { self.c.copies[e.from - 1].end() };
        w.uses.clear();
        w.rings.clear();
        let mut extra = 0;
        // the commands as they become, on to where the last distances are again as they were
        let (mut pos, mut ring) = (from, self.rings[e.from]);
        for x in &e.new {
            w.rings.push(ring);
            literal_uses(&self.places, &page.data, pos, x.at, true, &mut w.uses);
            ring = command_uses(&self.places, &self.c, x, pos, &ring, true, |u| w.uses.push(u), &mut extra);
            pos = x.end();
        }
        let mut k = e.to;
        while k < n && (k == e.to || ring != self.rings[k]) {
            let x = self.c.copies[k];
            w.rings.push(ring);
            literal_uses(&self.places, &page.data, pos, x.at, true, &mut w.uses);
            ring = command_uses(&self.places, &self.c, &x, pos, &ring, true, |u| w.uses.push(u), &mut extra);
            pos = x.end();
            k += 1;
        }
        let to_end = k == n;
        let old_last = if n == 0 { 0 } else { self.c.copies[n - 1].end() };
        let new_last = if to_end { pos } else { old_last };
        if to_end && e.to == n {
            literal_uses(&self.places, &page.data, pos, end, true, &mut w.uses);
        }
        // and as they were
        let mut pos = from;
        for i in e.from..k {
            let x = self.c.copies[i];
            literal_uses(&self.places, &page.data, pos, x.at, false, &mut w.uses);
            command_uses(&self.places, &self.c, &x, pos, &self.rings[i], false, |u| w.uses.push(u), &mut extra);
            pos = x.end();
        }
        if to_end && e.to == n {
            literal_uses(&self.places, &page.data, pos, end, false, &mut w.uses);
        }
        let (old_tail, tail) = (self.tail(old_last, end), self.tail(new_last, end));
        extra += tail.map_or(0, |t| INSERT[t.1].1 as i32) - old_tail.map_or(0, |t| INSERT[t.1].1 as i32);
        let mut guess = extra;
        for u in &w.uses {
            let l = i32::from(self.lengths[u.kind as usize][u.tree as usize][u.symbol as usize]);
            guess += if u.more { if l == 0 { 12 } else { l } } else { -l };
        }
        if guess > margin {
            return false;
        }
        self.apply(&w.uses, false);
        let move_tail = |s: &mut State, back: bool| {
            if old_last != new_last {
                for (at, more) in [(old_last, back), (new_last, !back)] {
                    if at < end {
                        let b = &mut s.n.in_block[1][s.places.command_block[at as usize] as usize];
                        *b = if more { *b + 1 } else { *b - 1 };
                    }
                }
            }
        };
        move_tail(self, false);
        w.touched.clear();
        for u in &w.uses {
            if !w.touched.contains(&(u.kind, u.tree)) {
                w.touched.push((u.kind, u.tree));
            }
        }
        for t in [old_tail, tail].into_iter().flatten() {
            if !w.touched.contains(&(1, t.0)) {
                w.touched.push((1, t.0));
            }
        }
        // the parts measured again; what they were, to go back to
        let before = (self.bits, self.n.extra, self.split_bits, self.map_bits, self.used.clone());
        self.n.extra = (self.n.extra as i32 + extra) as u32;
        let touched = std::mem::take(&mut w.touched);
        let mut old_bits = [0u32; 16];
        for (i, &(kind, t)) in touched.iter().enumerate() {
            let b = self.tree_bits[kind as usize][t as usize];
            if i < 16 {
                old_bits[i] = b;
            }
            self.tree_bits[kind as usize][t as usize] = self.measure_tree(kind as usize, t as usize, tail, w);
        }
        for kind in 0..3 {
            if self.n.in_block[kind].len() > 1 {
                self.split_bits[kind] = self.measure_split(kind, w);
            }
        }
        // a map is sent otherwise only if an entry came into use or went out of it
        for (k, kind) in [(0, 0), (1, 2)] {
            let turned = self.n.in_block[kind].len() > 1 || w.uses.iter().any(|u| u.kind == kind as u8 && self.n.in_entry[k][u.entry as usize] <= 1);
            if turned {
                self.measure_map(k, w);
            }
        }
        self.bits = self.total();
        let kept = touched.len() <= 16 && accept(self.bits);
        if kept {
            self.c.copies.splice(e.from..e.to, e.new.iter().copied());
            self.rings.splice(e.from..k, w.rings.iter().copied());
            if to_end {
                *self.rings.last_mut().unwrap() = ring;
            }
            for &(kind, t) in &touched {
                self.keep_lengths(kind as usize, t as usize, tail, w);
            }
        } else {
            for (i, &(kind, t)) in touched.iter().enumerate().take(16) {
                self.tree_bits[kind as usize][t as usize] = old_bits[i];
            }
            move_tail(self, true);
            self.apply(&w.uses, true);
            (self.bits, self.n.extra, self.split_bits, self.map_bits, self.used) = before;
        }
        w.touched = touched;
        kept
    }
}
