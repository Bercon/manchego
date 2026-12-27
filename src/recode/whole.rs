//! The page parsed again as a whole at the code lengths, block types and maps of its coding. The last four
//! distances are part of what a way to a place is: many are kept to each, with different ones, where the
//! annealing's windows (`parse`) keep one. The parse there was is always among them, and a way that
//! gets to where it is, with the same last distances for fewer bits, takes its place: so what
//! comes out costs no more, and all the small gains along the page add up.

use super::parse::alike;
use super::search::Matches;
use super::state::{Lengths, Places};
use super::symbols::{
    COPY, FAR, FIRST_RING, INSERT, command_symbol, copy_code, distance_context, insert_code, long_distance_symbol, turned,
};
use super::{Care, Coding, Copy, Meter, Page, Word};
use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};

/// The ways kept to a place, and the bits one may be over the first of them.
const WAYS: usize = 64;
const OVER: i32 = 24;
/// The longest page parsed so: the time and the memory grow with it. And the most times it is, with each care.
const LONG: usize = 1 << 15;
const TIMES: usize = 4;
/// The copy lengths all tried; of longer ones only as far as a match goes, and one less.
const NEAR: u32 = 16;

/// The bits of a symbol not in use, which has no code: more than any way can make up for, and all
/// literals of the longest page at that still fit.
const NO_CODE: u32 = 1 << 12;

/// For keys that are numbers.
#[derive(Default)]
struct Mixed(u64);
impl Hasher for Mixed {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, _: &[u8]) {
        unreachable!("u64 keys only")
    }
    fn write_u64(&mut self, v: u64) {
        self.0 = v.wrapping_mul(0x9e37_79b9_7f4a_7c15).rotate_left(29);
    }
}
type Quick = BuildHasherDefault<Mixed>;

/// The last distances as one number: each is less than the longest page.
fn key(ring: &[u32; 4]) -> u64 {
    ring.iter().fold(0, |k, &d| k << 16 | u64::from(d))
}

/// A way to a place: what it costs, the last distances after it, the way it goes on from and its copy.
#[derive(Clone, Copy)]
struct Way {
    /// the cost less what the last distances may be worth further on: which are kept goes by it
    rank: i32,
    cost: u32,
    ring: [u32; 4],
    from: (u32, u32),
    copy: Copy,
    /// one of the parse there is, always kept: what comes out is no worse
    stays: bool,
}

/// The ways to one place, with different last distances.
#[derive(Default, Clone)]
struct Ways {
    all: Vec<Way>,
    /// none that ranks past this can be among those kept
    most: Option<i32>,
}

impl Ways {
    fn add(&mut self, way: Way) {
        if !way.stays && self.most.is_some_and(|m| way.rank > m) {
            return;
        }
        self.all.push(way);
        let most = way.rank + OVER;
        self.most = Some(self.most.map_or(most, |m| m.min(most)));
        if self.all.len() >= 4 * WAYS {
            self.thin();
        }
    }
    /// The first `WAYS` by rank, each with other last distances.
    fn thin(&mut self) {
        self.all.sort_by_key(|w| (w.rank, w.cost, w.ring, w.from));
        // another way there with the same last distances that costs less takes its place
        if let Some(i) = self.all.iter().position(|w| w.stays) {
            let ring = self.all[i].ring;
            if let Some(j) = self.all.iter().position(|w| w.ring == ring && w.cost < self.all[i].cost) {
                self.all[i].stays = false;
                self.all[j].stays = true;
            }
        }
        let mut met: HashSet<u64, Quick> = HashSet::default();
        let most = self.most.unwrap_or(i32::MAX);
        self.all.retain(|w| w.stays || w.rank <= most && met.len() < WAYS && met.insert(key(&w.ring)));
        if met.len() == WAYS {
            self.most = self.all.iter().rfind(|w| !w.stays).map(|w| w.rank);
        }
    }
}

/// The costs of a coding's symbols, held.
struct Held<'a> {
    c: &'a Coding,
    lengths: Lengths,
    places: Places,
    /// sums of the literals' bits before each place
    literals: Vec<u32>,
}

impl Held<'_> {
    fn new<'a>(page: &Page, c: &'a Coding, lengths: Lengths) -> Held<'a> {
        let mut held = Held { c, lengths, places: Places::new(page, c), literals: vec![0] };
        let mut sum = 0;
        for (&t, &b) in held.places.literal_tree.iter().zip(&page.data) {
            sum += match held.lengths[0][t as usize][b as usize] {
                0 => NO_CODE,
                l => l.into(),
            };
            held.literals.push(sum);
        }
        held
    }
    fn of(&self, kind: usize, t: u8, s: usize) -> u32 {
        match self.lengths[kind][t as usize][s] {
            0 => NO_CODE,
            l => l.into(),
        }
    }
    fn command(&self, pos: usize, s: usize) -> u32 {
        self.of(1, self.c.command_blocks[self.places.command_block[pos] as usize].1, s)
    }
    /// A distance symbol of a copy at `p` that says `said`.
    fn distance(&self, p: usize, said: u32, s: usize) -> u32 {
        let t = self.c.distance_blocks[self.places.distance_block[p] as usize].1 as usize;
        self.of(2, self.c.distance_map[t * 4 + distance_context(said)], s)
    }
    fn tail(&self, pos: usize, end: usize) -> u32 {
        if pos == end {
            return 0;
        }
        let insert = insert_code((end - pos) as u32);
        let symbols = (0..8).flat_map(|copy| [command_symbol(insert, copy, true), command_symbol(insert, copy, false)]);
        INSERT[insert].1 + symbols.map(|s| self.command(pos, s)).min().unwrap()
    }
}

/// The distances of the symbols 0 to 15.
fn recent(ring: &[u32; 4], s: usize) -> u32 {
    if s < 4 { ring[s] } else { ring[(s - 4) / 6].saturating_add_signed([-1, 1, -2, 2, -3, 3][(s - 4) % 6]) }
}

/// The coding parsed again as a whole, at its own codes: once those are chosen anew it may be again, until
/// that makes it no smaller. A long page is left as it is.
pub fn parse_whole(page: &Page, c: &mut Coding) {
    if page.data.len() > LONG {
        return;
    }
    let matches = Matches::new(&page.data);
    // (the best codes take their time: they are for the last bits)
    for care in [Care::Close, Care::Best] {
        let mut m = Meter::with(care);
        let mut bits = m.bits(page, c);
        for _ in 0..TIMES {
            let then = again(page, &matches, c, m.lengths(page, c));
            let b = m.bits(page, &then);
            if b >= bits {
                break;
            }
            (bits, *c) = (b, then);
        }
    }
}

/// The cheapest parse at the code `lengths` of those that the ways kept lead to.
fn again(page: &Page, matches: &Matches, c: &Coding, lengths: Lengths) -> Coding {
    let data = &page.data[..];
    let n = data.len();
    let held = Held::new(page, c, lengths);
    let literals = &held.literals[..];
    let mut ahead = Ahead::new(data, matches, &held);
    let mut ways = vec![Ways::default(); n + 1];
    ways[0].all.push(Way { rank: 0, cost: 0, ring: FIRST_RING, from: (0, 0), copy: Copy::default(), stays: true });
    // the ways copies start after, by their rank less the literals up to them
    let mut heads: Vec<Head> = Vec::new();
    let (mut via, mut by): (Vec<(i32, u32, usize)>, Vec<(i32, u32, u32)>) = Default::default();
    let mut worth: Vec<[i32; 4]> = Vec::new();
    // the parse there is: its next copy, and its way to where that one's literals start
    let (mut next, mut now) = (0, (0, 0));
    for k in 0..n {
        if !ways[k].all.is_empty() {
            ways[k].thin();
            ways[k].all.shrink_to_fit();
            heads.extend(ways[k].all.iter().enumerate().map(|(i, w)| Head {
                key: w.rank - literals[k] as i32,
                cost: w.cost as i32 - literals[k] as i32,
                from: (k as u32, i as u32),
                ring: w.ring,
            }));
            if let Some(i) = ways[k].all.iter().position(|w| w.stays) {
                now = (k as u32, i as u32);
            }
            heads.sort_by_key(|h| (h.key, h.cost, h.from));
            // the same last distances again only while the insert's length may matter: a few of each
            let mut met: HashMap<u64, u32, Quick> = HashMap::default();
            let mut left = 2 * WAYS;
            let most = heads[0].key + OVER;
            heads.retain(|h| {
                let many = met.entry(key(&h.ring)).or_default();
                *many += 1;
                let kept = h.from == now || *many <= 4 && left > 0 && h.key <= most && k as u32 - h.from.0 < 2000;
                left = left.saturating_sub(usize::from(kept));
                kept
            });
        }
        if let Some(x) = c.copies.get(next).filter(|x| x.at as usize == k) {
            next += 1;
            let from = ways[now.0 as usize].all[now.1 as usize];
            let (insert, copy) = (insert_code(k as u32 - now.0), copy_code(x.said()));
            let (s, d) = x.symbols(c, &from.ring, insert, copy);
            let cost = from.cost + literals[k] - literals[now.0 as usize]
                + held.command(now.0 as usize, s)
                + INSERT[insert].1
                + COPY[copy].1
                + d.map_or(0, |d| held.distance(k, x.said(), d.0) + d.2);
            let (to, ring) = (x.end() as usize, turned(&from.ring, x.distance));
            let rank = cost as i32 - ring.iter().map(|&d| ahead.worth(to, d)).sum::<i32>();
            ways[to].add(Way { rank, cost, ring, from: now, copy: *x, stays: true });
        }
        let (copies, words) = (matches.copies(k), matches.words(k));
        // by the symbols of the last distances
        for h in &heads {
            let insert = insert_code(k as u32 - h.from.0);
            let base = (h.cost + literals[k] as i32) as u32 + INSERT[insert].1;
            for s in 0..16 {
                let d = recent(&h.ring, s);
                // (the last one by another symbol would count as a new one)
                if d == 0 || d as usize > k || s > 0 && d == h.ring[0] {
                    continue;
                }
                let most = alike(&data[k..], &data[k - d as usize..], n - k) as u32;
                if most < 2 {
                    continue;
                }
                let ring = turned(&h.ring, d);
                for l in (2..=most.min(NEAR)).chain((most - 1).max(NEAR + 1)..=most) {
                    let copy = copy_code(l);
                    let said = held.command(h.from.0 as usize, command_symbol(insert, copy, false)) + held.distance(k, l, s);
                    let (mut cost, mut name) = (said, s as u8 + 1);
                    if s == 0 && insert < 8 && copy < 16 {
                        let unsaid = held.command(h.from.0 as usize, command_symbol(insert, copy, true));
                        if unsaid <= cost {
                            (cost, name) = (unsaid, 0);
                        }
                    }
                    let cost = cost + base + COPY[copy].1;
                    let to = k + l as usize;
                    if ways[to].most.is_some_and(|m| cost as i32 - 4 * WORTH > m) {
                        continue;
                    }
                    let rank = cost as i32 - ring.iter().map(|&d| ahead.worth(to, d)).sum::<i32>();
                    let x = Copy { at: k as u32, len: l, distance: d, word: Word::default(), name };
                    ways[to].add(Way { rank, cost, ring, from: h.from, copy: x, stays: false });
                }
            }
        }
        // by the distance's own symbol
        let longest = copies.iter().map(|m| m.1).max().unwrap_or(0);
        for l in 2..=longest {
            if l > NEAR && !copies.iter().any(|m| m.1 == l || m.1 == l + 1) {
                continue;
            }
            let (to, copy) = (k + l as usize, copy_code(l));
            after(&held, &heads, k, copy, &mut ahead, to, &mut via, &mut worth);
            let Some(first) = via.first().map(|x| x.0) else { continue };
            by.clear();
            by.extend(copies.iter().filter(|m| m.1 >= l && (l <= NEAR || m.1 <= l + 1)).filter_map(|&(d, _)| {
                let (s, _, extra) = long_distance_symbol(d, c.postfix, c.direct);
                let by = held.distance(k, l, s) + extra;
                (by < NO_CODE).then(|| (by as i32 - ahead.worth(to, d), by, d))
            }));
            by.sort_unstable();
            let to = &mut ways[to];
            for &(rank, by, d) in &by {
                if to.most.is_some_and(|m| first + rank > m) {
                    break;
                }
                let x = Copy { at: k as u32, len: l, distance: d, word: Word::default(), name: FAR };
                for (many, &(before, cost, h)) in via.iter().enumerate() {
                    if many > 4 * WAYS || to.most.is_some_and(|m| before + rank > m) {
                        break;
                    }
                    let ring = heads[h].ring;
                    if ring[0] != d {
                        let way = Way {
                            rank: before + rank,
                            cost: cost + by,
                            ring: turned(&ring, d),
                            from: heads[h].from,
                            copy: x,
                            stays: false,
                        };
                        to.add(way);
                    }
                }
            }
        }
        for &(len, word) in words {
            let to = k + len as usize;
            let (s, _, extra) = long_distance_symbol(k as u32 + 1 + word.id, c.postfix, c.direct);
            let by = held.distance(k, word.len.into(), s) + extra;
            if by >= NO_CODE {
                continue;
            }
            after(&held, &heads, k, copy_code(word.len.into()), &mut ahead, to, &mut via, &mut worth);
            let x = Copy { at: k as u32, len, distance: 0, word, name: 0 };
            for &(before, cost, h) in &via {
                let rank = before + by as i32 - worth[h][3];
                ways[to].add(Way { rank, cost: cost + by, ring: heads[h].ring, from: heads[h].from, copy: x, stays: false });
            }
        }
    }
    ways[n].thin();
    let ends = (0..=n).flat_map(|k| ways[k].all.iter().enumerate().map(move |(i, w)| (k, i, w.cost)));
    let (_, mut k, mut i) = ends.map(|(k, i, cost)| (cost + literals[n] - literals[k] + held.tail(k, n), k, i)).min().unwrap();
    let mut better = Coding { copies: Vec::new(), ..c.clone() };
    while k > 0 {
        let w = &ways[k].all[i];
        better.copies.push(w.copy);
        (k, i) = (w.from.0 as usize, w.from.1 as usize);
    }
    better.copies.reverse();
    better
}

/// The heads by the rank of a copy of this length code after them that ends at `to`, without its
/// distance: (that, cost, head). `worth`: what each of a head's last distances is worth there.
#[expect(clippy::too_many_arguments)]
fn after(
    held: &Held,
    heads: &[Head],
    k: usize,
    copy: usize,
    ahead: &mut Ahead,
    to: usize,
    out: &mut Vec<(i32, u32, usize)>,
    worth: &mut Vec<[i32; 4]>,
) {
    out.clear();
    worth.clear();
    for (i, h) in heads.iter().enumerate() {
        let insert = insert_code(k as u32 - h.from.0);
        let command = held.command(h.from.0 as usize, command_symbol(insert, copy, false));
        let w = h.ring.map(|d| ahead.worth(to, d));
        worth.push(w);
        if command < NO_CODE {
            let cost = (h.cost + held.literals[k] as i32) as u32 + command + INSERT[insert].1 + COPY[copy].1;
            out.push((cost as i32 - w[0] - w[1] - w[2], cost, i));
        }
    }
    out.sort_unstable();
}

/// A way copies are tried after: its rank and its cost less the literals up to its end.
struct Head {
    key: i32,
    cost: i32,
    from: (u32, u32),
    ring: [u32; 4],
}

/// What it saves at a place to have a distance among the last ones: for the next copy alone, against the
/// cheapest rest of the page without last distances.
struct Ahead<'a> {
    data: &'a [u8],
    held: &'a Held<'a>,
    /// per place the bits from there on, where a copy ends there
    rest: Vec<u32>,
    known: HashMap<u64, i32, Quick>,
}

/// The part of what a last distance saves at the next copy that counts, and the most it is taken to be worth.
const PART: i32 = 2;
const WORTH: i32 = 8;

/// How far on the next copy is looked for.
const AHEAD: usize = 40;

impl<'a> Ahead<'a> {
    fn new(data: &'a [u8], matches: &Matches, held: &'a Held<'a>) -> Ahead<'a> {
        let literals = &held.literals[..];
        let n = data.len();
        let mut rest = vec![0; n + 1];
        // per place and copy length code the least from the copy's distance on
        let mut copy_from = vec![[u32::MAX; 24]; n];
        for p in (0..n).rev() {
            for &(d, most) in matches.copies(p) {
                let (s, _, extra) = long_distance_symbol(d, held.c.postfix, held.c.direct);
                for l in 2..=most {
                    let copy = copy_code(l);
                    let x = held.distance(p, l, s) + extra + COPY[copy].1 + rest[p + l as usize];
                    copy_from[p][copy] = copy_from[p][copy].min(x);
                }
            }
            rest[p] = literals[n] - literals[p] + held.tail(p, n);
            for q in p..n.min(p + 2 * AHEAD) {
                let insert = insert_code((q - p) as u32);
                for (copy, &x) in copy_from[q].iter().enumerate().filter(|x| *x.1 != u32::MAX) {
                    let all = literals[q] - literals[p] + held.command(p, command_symbol(insert, copy, false)) + INSERT[insert].1 + x;
                    rest[p] = rest[p].min(all);
                }
            }
        }
        Ahead { data, held, rest, known: HashMap::default() }
    }

    fn worth(&mut self, p: usize, d: u32) -> i32 {
        if d == 0 {
            return 0;
        }
        if let Some(&w) = self.known.get(&((p as u64) << 32 | u64::from(d))) {
            return w;
        }
        let (n, back) = (self.data.len(), d as usize);
        let mut best = self.rest[p];
        let mut q = p.max(back);
        while q + 1 < n.min(p + AHEAD) {
            if self.data[q] != self.data[q - back] || self.data[q + 1] != self.data[q + 1 - back] {
                q += 1;
                continue;
            }
            let long = alike(&self.data[q..], &self.data[q - back..], n - q);
            let insert = insert_code((q - p) as u32);
            let least = (0..4).map(|s| self.held.distance(q, long as u32, s)).min().unwrap();
            for l in 2..=long {
                let copy = copy_code(l as u32);
                let command = self.held.command(p, command_symbol(insert, copy, false));
                let all =
                    self.held.literals[q] - self.held.literals[p] + command + INSERT[insert].1 + COPY[copy].1 + least + self.rest[q + l];
                best = best.min(all);
            }
            q += long;
        }
        let w = ((self.rest[p] - best) as i32 / PART).min(WORTH);
        self.known.insert((p as u64) << 32 | u64::from(d), w);
        w
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compress::{self, Mode};
    use crate::recode::{Effort, improve, read};

    /// The bits of the symbols of `x`, a coding with the blocks and maps of the one held.
    fn bits(held: &Held, x: &Coding, end: usize) -> u32 {
        let (mut ring, mut pos, mut sum) = (FIRST_RING, 0, 0);
        for y in &x.copies {
            let (at, said) = (y.at as usize, y.said());
            let (insert, copy) = (insert_code(y.at - pos as u32), copy_code(said));
            let (s, d) = y.symbols(x, &ring, insert, copy);
            sum += held.literals[at] - held.literals[pos] + held.command(pos, s) + INSERT[insert].1 + COPY[copy].1;
            sum += d.map_or(0, |d| held.distance(at, said, d.0) + d.2);
            ring = turned(&ring, y.distance);
            pos = y.end() as usize;
        }
        sum + held.literals[end] - held.literals[pos] + held.tail(pos, end)
    }

    /// The encoder's codings, one with blocks and maps of several types, and a searched one: no more bits at the
    /// held codes, no bigger with new ones, and the same page.
    #[test]
    fn a_page_parsed_again_is_no_bigger() {
        let pages = compress::test_pages();
        let small = pages.iter().min_by_key(|p| p.len()).unwrap();
        for (data, searched) in [(&pages[0], false), (small, false), (small, true)] {
            let page = Page::new(data);
            let mut c = read(&compress::stream(data, Mode::Generic, 0), data).unwrap();
            if searched {
                c = improve(&page, &[c], Effort { chains: 2, steps: 8_000 });
            } else {
                let n = data.len() as u32;
                c.literal_blocks.truncate(1);
                c.command_blocks.truncate(1);
                c.distance_blocks.truncate(1);
                c.add_type(0, 0);
                c.add_type(2, 0);
                c.literal_blocks.push((n / 2, c.modes.len() as u8 - 1));
                c.command_blocks.push((n / 3, 1));
                c.distance_blocks.push((n / 2, (c.distance_map.len() / 4) as u8 - 1));
                c.distance_map[1] ^= 1;
            }
            let mut m = Meter::with(Care::Close);
            let lengths = m.lengths(&page, &c);
            let held = Held::new(&page, &c, lengths.clone());
            let then = again(&page, &Matches::new(data), &c, lengths);
            let (was, now) = (bits(&held, &c, data.len()), bits(&held, &then, data.len()));
            assert!(then.fits(&page) && now <= was && (searched || now < was), "{was} {now}");
            let mut best = Meter::best();
            let before = best.bits(&page, &c);
            parse_whole(&page, &mut c);
            let stream = best.stream(&page, &c);
            assert!(best.bits(&page, &c) <= before && stream.len() == best.bits(&page, &c).div_ceil(8) as usize);
            let mut out = Vec::new();
            brotli::BrotliDecompress(&mut &stream[..], &mut out).unwrap();
            assert!(out == *data);
        }
    }
}
