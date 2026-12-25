//! The cheapest parse of a window of a page at given symbol costs, found by dynamic programming
//! over its places.

use super::codes::MAX;
use super::search::Matches;
use super::state::{Lengths, Places, Trees, Use};
use super::symbols::{
    COPY, COPY_CODES, INSERT, command_symbol, copy_code, distance_alphabet, distance_context, distance_extra, insert_code,
    long_distance_symbol, turned,
};
use super::tally::MARKS;
use super::{Coding, Copy, Page, Word};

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
            out[insert][k] = (
                command_symbol(insert, copy, false) as u16,
                (INSERT[insert].1 + COPY[copy].1) as u16,
                command_symbol(insert, copy, true) as u16,
            );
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
            self.said
                .push(std::array::from_fn(|insert| Near(COMMANDS[insert].map(|(s, extra, _)| costs[s as usize] + u32::from(extra) * 16))));
            self.unsaid
                .push(std::array::from_fn(|insert| Near(COMMANDS[insert].map(|(_, extra, s)| costs[s as usize] + u32::from(extra) * 16))));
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
    pub uses: Vec<Use>,
}

/// The 1/16 bits that a new symbol adds to a code's description.
const SAID: u32 = 3 * 16;

impl Own {
    /// The symbols `self.uses` taken out of the trees.
    pub fn set(&mut self, trees: &Trees, lengths: &Lengths) {
        for (fresh, lengths) in self.fresh.iter_mut().zip(lengths) {
            fresh.clear();
            fresh.extend(lengths.iter().map(|l| u32::from(l.iter().copied().fold(3, u8::max)) * 16 + SAID));
        }
        self.more.clear();
        self.uses.sort_unstable_by_key(|u| (u.kind, u.tree, u.symbol));
        for same in self.uses.chunk_by(|a, b| (a.kind, a.tree, a.symbol) == (b.kind, b.tree, b.symbol)) {
            let u = same[0];
            let (kind, t, s) = (u.kind as usize, u.tree as usize, u.symbol as usize);
            let n = trees[kind][t].counts[s];
            let left = n.saturating_sub(same.len() as u32);
            let more = if left == 0 {
                self.fresh[kind][t].saturating_sub(u32::from(lengths[kind][t][s]) * 16)
            } else {
                ((n as f32 / left as f32).log2() * 16.0) as u32
            };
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
    pub costs: Costs,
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
#[cfg_attr(coverage_nightly, coverage(off))]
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
#[cfg_attr(coverage_nightly, coverage(off))]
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
    pub fn parse(
        &mut self,
        v: &View,
        window: std::ops::Range<usize>,
        ring: &[u32; 4],
        after: Option<&Copy>,
        offers: &mut impl Offers,
        out: &mut Vec<Copy>,
    ) {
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
        let distances_at = |k: usize| {
            &costs.distances[c.distance_blocks[places.distance_block[start + k] as usize].1 as usize * costs.alphabet..][..costs.alphabet]
        };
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
                            (
                                least
                                    + to
                                    + costs.commands[h.kind][command_symbol(insert, copy, short)]
                                    + (INSERT[insert].1 + COPY[copy].1) * 16,
                                from | hit.distance,
                            )
                        });
                    }
                }
            }
            // the same for a length code past those
            let via_far = |copy: usize| {
                let mut best = (u32::MAX, 0);
                for h in heads {
                    let insert = insert_code((k - h.at) as u32);
                    let cost = (h.key + literals[k] as i32) as u32
                        + costs.commands[h.kind][command_symbol(insert, copy, false)]
                        + (INSERT[insert].1 + COPY[copy].1) * 16;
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
                    let (by, from) =
                        if said < NEAR { (via.cost.0[said], via.way.0[said]) } else { via_far(copy_code(u32::from(word.len))) };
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
                let said = x.said();
                let (d, _, _) = x.distance_symbol(c, &ring);
                let insert = insert_code((n - s) as u32);
                let symbol = command_symbol(insert, copy_code(said), d == 0);
                all += costs.commands[kind_at(s)][symbol] + INSERT[insert].1 * 16;
                if symbol >= 128 {
                    all += distances_at(n)[d].0[distance_context(said)] - distance_extra(d, c.postfix, c.direct) * 16;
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
    [
        a,
        b,
        ring[2],
        ring[3],
        less(a, 1),
        a + 1,
        less(a, 2),
        a + 2,
        less(a, 3),
        a + 3,
        less(b, 1),
        b + 1,
        less(b, 2),
        b + 2,
        less(b, 3),
        b + 3,
    ]
}
