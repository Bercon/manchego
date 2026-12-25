//! The smallest prefix code for a histogram with its description: the code lengths and the way they
//! are said chosen together. With the code length code fixed, a code is a path over the alphabet
//! that uses up the code space exactly, each step a length said or a run of one repeated: found
//! by dynamic programming over (place, space used, last length), kept small by a bound from the
//! same paths with the space sold at a price instead. The code length code is searched.

use super::codes::{LENGTH_CODE, LENGTH_ORDER, repeats};
use std::collections::{HashMap, HashSet};

/// All of the code space, in the longest code's share.
const FULL: u32 = 1 << 15;

/// The bits of each code length symbol (0: not in use).
pub type Said = [u8; 18];

/// How many of the first lengths of a code length code are skipped.
pub fn skipped(q: &Said) -> usize {
    let zero = |k: usize| q[LENGTH_ORDER[k]] == 0;
    if zero(0) && zero(1) { if zero(2) { 3 } else { 2 } } else { 0 }
}

/// The bits of the description before the code lengths.
fn header(q: &Said) -> u32 {
    let end = (0..18).rev().find(|&k| q[LENGTH_ORDER[k]] != 0).unwrap() + 1;
    2 + (skipped(q)..end).map(|k| LENGTH_CODE[q[LENGTH_ORDER[k]] as usize].0).sum::<u32>()
}

/// The cheapest complete code length code for symbols used `counts` times, those of `fixed` given
/// (as symbol and bits).
#[cfg_attr(coverage_nightly, coverage(off))]
fn cheapest(counts: &[u32; 18], fixed: &[(usize, u8)]) -> Option<Said> {
    const BIG: u32 = 1 << 28;
    const FREE: u8 = 9;
    let mut must = [FREE; 18];
    for &(s, l) in fixed {
        must[s] = l;
    }
    let mut best = BIG;
    let mut out = None;
    // per place in the order and 32nd of the space used the bits << 3 | the length there: of equal ones
    // the shortest. Past 32 is what doesn't fit, never looked at
    let mut ways = [[0u32; 64]; 18];
    // how many are skipped: they are unused, and take no bits to say
    for skip in [0usize, 2, 3] {
        if LENGTH_ORDER[..skip].iter().any(|&s| counts[s] > 0 || must[s] % FREE > 0) {
            continue;
        }
        let mut cost = [BIG; 33];
        cost[0] = 0;
        for k in skip..18 {
            let s = LENGTH_ORDER[k];
            let mut next = [BIG << 3; 64];
            let from: &[u32; 32] = cost.first_chunk().unwrap();
            for l in 0..=5u8 {
                if must[s] != FREE && must[s] != l || l == 0 && counts[s] > 0 {
                    continue;
                }
                let bits = LENGTH_CODE[l as usize].0 + counts[s] * u32::from(l);
                let space = if l == 0 { 0 } else { 32usize >> l };
                let to: &mut [u32; 32] = next[space..].first_chunk_mut().unwrap();
                for (to, from) in to.iter_mut().zip(from) {
                    *to = (*to).min((from + bits) << 3 | u32::from(l));
                }
            }
            // (once all is used, nothing more is said)
            if counts[s] == 0 && must[s] % FREE == 0 {
                next[32] = next[32].min(cost[32] << 3);
            }
            for (cost, next) in cost.iter_mut().zip(&next) {
                *cost = next >> 3;
            }
            ways[k] = next;
        }
        if cost[32] < best {
            best = cost[32];
            let mut q = [0u8; 18];
            let mut used = 32;
            for k in (skip..18).rev() {
                let l = (ways[k][used] & 7) as u8;
                q[LENGTH_ORDER[k]] = l;
                used -= if l == 0 { 0 } else { 32usize >> l };
            }
            out = Some(q);
        }
    }
    out
}

struct Alphabet<'a> {
    counts: &'a [u32],
    /// sums of the counts before each place
    sums: Vec<u32>,
    /// unused symbols from each place on
    zeros: Vec<usize>,
    /// past the last used symbol, and past the last that may get a code
    last: usize,
    stop: usize,
    /// far from any used symbol, where a run of zeros only passes
    empty: Vec<bool>,
}

impl Alphabet<'_> {
    fn new(counts: &[u32]) -> Alphabet<'_> {
        let last = counts.iter().rposition(|&c| c != 0).map_or(0, |l| l + 1);
        let stop = (last + 5).min(counts.len());
        let mut sums = vec![0];
        for &c in &counts[..stop] {
            sums.push(sums.last().unwrap() + c);
        }
        let mut zeros = vec![0; stop + 1];
        for i in (0..stop).rev() {
            zeros[i] = if counts[i] == 0 { zeros[i + 1] + 1 } else { 0 };
        }
        let mut empty = vec![false; stop + 1];
        let mut before = 0;
        for i in 0..stop {
            empty[i] = before > 3 && zeros[i] > 3 && before % 64 != 10;
            before = if counts[i] == 0 { before + 1 } else { 0 };
        }
        Alphabet { counts, sums, zeros, last, stop, empty }
    }
}

/// The run lengths of zeros worth trying where `z` could follow: nearly all, or full repeats.
fn zero_runs(z: usize) -> impl Iterator<Item = usize> {
    [10, 74].into_iter().filter(move |&n| n + 3 < z).chain(z.saturating_sub(3).max(3)..=z)
}

/// The most symbols a repeat of a length is tried for: three repeat symbols' worth.
const RUN: usize = 86;

/// A cost for each last length.
#[derive(Clone, Copy)]
#[repr(align(64))]
struct Lasts([f32; 16]);

impl Lasts {
    const NONE: Lasts = Lasts([f32::INFINITY; 16]);
    #[inline(always)]
    #[cfg_attr(coverage_nightly, coverage(off))]
    fn of(f: impl Fn(usize) -> f32) -> Lasts {
        let mut out = Lasts::NONE;
        for (l, x) in out.0.iter_mut().enumerate() {
            *x = f(l);
        }
        out
    }
    /// The least of each.
    #[inline(always)]
    #[cfg_attr(coverage_nightly, coverage(off))]
    fn min(self, x: Lasts) -> Lasts {
        Lasts::of(|l| if x.0[l] < self.0[l] { x.0[l] } else { self.0[l] })
    }
    #[inline(always)]
    #[cfg_attr(coverage_nightly, coverage(off))]
    fn plus(self, x: f32) -> Lasts {
        Lasts::of(|l| self.0[l] + x)
    }
}

/// The least cost from each place on, by what came before (the last length; said, or repeated by 16
/// or 17), where the code space has a price.
struct Bound {
    price: f32,
    /// per place, those of each kind
    rest: Vec<[Lasts; 3]>,
}

impl Bound {
    #[cfg_attr(coverage_nightly, coverage(off))]
    fn new(a: &Alphabet, q: &Said, price: f32) -> Bound {
        let mut rest = vec![[Lasts::NONE; 3]; a.stop + 1];
        let space: [f32; 16] = std::array::from_fn(|l| price / (1u32 << l) as f32);
        // the bits to say each length, if it may be
        let says = Lasts::of(|l| if l > 0 && q[l] > 0 { f32::from(q[l]) } else { f32::INFINITY });
        // per place the cost from there on where a repeat ends there, and the symbols up to it are of
        // the last length; the least of those of four places from there on, and of sixteen
        let mut ends = vec![[Lasts::NONE; 3]; a.stop + 1 + RUN + 16];
        for i in (0..=a.stop).rev() {
            if !a.empty[i] {
                let end = if i >= a.last { 0.0 } else { f32::INFINITY };
                let mut x = Lasts([end; 16]);
                let mut zeros = Lasts::NONE;
                if i < a.stop {
                    let c = a.counts[i] as f32;
                    let next = rest[i + 1][0];
                    let said = Lasts::of(|l| says.0[l] + c * l as f32 + space[l] + next.0[l]);
                    x = x.min(Lasts([said.0.into_iter().fold(f32::INFINITY, f32::min); 16]));
                    if a.counts[i] == 0 {
                        if q[0] > 0 {
                            x = x.min(next.plus(f32::from(q[0])));
                        }
                        if q[17] > 0 && a.zeros[i] >= 3 {
                            for n in zero_runs(a.zeros[i]) {
                                zeros = zeros.min(rest[i + n][2].plus((repeats(17, n) * (u32::from(q[17]) + 3)) as f32));
                            }
                        }
                    }
                }
                let (sum, at) = (a.sums[i] as f32, i as f32);
                let each = Lasts::of(|l| sum * l as f32 + at * space[l]);
                let mut same = Lasts::NONE;
                if q[16] > 0 {
                    // as many symbols as one, two and three repeat symbols say
                    let near = ends[i + 3][1];
                    let far = ends[i + 7][2];
                    let farther = ends[i + 23][2].min(ends[i + 39][2]).min(ends[i + 55][2]).min(ends[i + 71][2]);
                    let one = f32::from(q[16]) + 2.0;
                    let least = near.plus(one).min(far.plus(2.0 * one)).min(farther.plus(3.0 * one));
                    same = Lasts::of(|l| least.0[l] - each.0[l]);
                }
                let other = x.min(zeros);
                rest[i] = [other.min(same), other, x.min(same)];
                ends[i][0] = Lasts::of(|l| other.0[l] + each.0[l]);
            }
            ends[i][1] = ends[i][0].min(ends[i + 1][0]).min(ends[i + 2][0]).min(ends[i + 3][0]);
            ends[i][2] = ends[i][1].min(ends[i + 4][1]).min(ends[i + 8][1]).min(ends[i + 12][1]);
        }
        Bound { price, rest }
    }
    /// No code costs less, without the header.
    fn all(&self) -> f32 {
        self.rest[0][0].0[8] - self.price
    }
    fn from(&self, i: usize, last: usize, kind: usize, used: u32) -> f32 {
        self.rest[i][kind].0[last] - self.price * ((FULL - used) as f32 / FULL as f32)
    }
}

/// The step that led to a node: what is said there, for how many symbols.
#[derive(Clone, Copy)]
struct Node {
    cost: u32,
    from: u32,
    said: u8,
    many: u16,
}

/// The keys are few and far between.
#[derive(Default)]
struct Mixed(u64);
impl std::hash::Hasher for Mixed {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, _: &[u8]) {
        unreachable!("u32 keys only")
    }
    fn write_u32(&mut self, v: u32) {
        self.0 = u64::from(v).wrapping_mul(0x9e37_79b9_7f4a_7c15).rotate_left(29);
    }
}

type Places = HashMap<u32, Node, std::hash::BuildHasherDefault<Mixed>>;

/// The bounds at a few prices, the best first.
fn bounds(a: &Alphabet, q: &Said, first: Bound, price: &mut f32) -> Vec<Bound> {
    let mut all = vec![first];
    let mut step = 1.15f32;
    while step > 1.01 {
        let at = all[0].price;
        let mut won = false;
        for p in [at * step, at / step] {
            let b = Bound::new(a, q, p);
            let better = b.all() > all[0].all();
            all.push(b);
            if better {
                let n = all.len() - 1;
                all.swap(0, n);
                won = true;
                break;
            }
        }
        if !won {
            step = step.sqrt();
        }
    }
    *price = all[0].price;
    all.sort_by(|x, y| y.all().total_cmp(&x.all()));
    all.truncate(4);
    all
}

/// With one length changed at a time, the most bits a code length code may cost over the cheapest
/// for the symbols as they are said now.
const NEAR: u32 = 12;

/// What rounding may do to a bound.
const LOOSE: f32 = 0.2;

/// The best code under `limit` bits with this code length code: its bits, its steps.
fn path(a: &Alphabet, q: &Said, bounds: &[Bound], limit: u32) -> Option<(u32, Vec<(u8, u16)>)> {
    let head = header(q);
    let mut at: Vec<Places> = vec![Places::default(); a.stop + 1];
    let key = |last: usize, kind: usize, used: u32| (last as u32) << 20 | (kind as u32) << 18 | used;
    at[0].insert(key(8, 0, 0), Node { cost: head, from: 0, said: 0, many: 0 });
    let mut limit = limit;
    let mut end: Option<(usize, u32)> = None;
    let mut nodes: Vec<(u32, Node)> = Vec::new();
    for i in 0..=a.stop {
        nodes.clear();
        nodes.extend(at[i].iter().map(|(&k, &n)| (k, n)));
        for &(k, n) in &nodes {
            let (last, kind, used) = ((k >> 20) as usize, (k >> 18 & 3) as usize, k & 0x3ffff);
            if used == FULL {
                // (of equal ones the same in any order of the nodes, here and in `go`)
                if i >= a.last && (n.cost < limit || n.cost == limit && end.is_some_and(|e| e > (i, k) && e.0 == i)) {
                    limit = n.cost;
                    end = Some((i, k));
                }
                continue;
            }
            if i == a.stop {
                continue;
            }
            let mut go = |to: usize, last: usize, kind: usize, used: u32, cost: u32, said: u8, many: usize| {
                if used > FULL || cost >= limit {
                    return;
                }
                let most = (limit - 1 - cost) as f32 + LOOSE;
                if bounds.iter().any(|b| b.from(to, last, kind, used) > most) {
                    return;
                }
                let node = Node { cost, from: k, said, many: many as u16 };
                at[to]
                    .entry(key(last, kind, used))
                    .and_modify(|x| {
                        if (cost, k, said, node.many) < (x.cost, x.from, x.said, x.many) {
                            *x = node
                        }
                    })
                    .or_insert(node);
            };
            let c = a.counts[i];
            for (l, &said) in q[..16].iter().enumerate().skip(1) {
                if said > 0 {
                    go(i + 1, l, 0, used + (FULL >> l), n.cost + u32::from(said) + c * l as u32, l as u8, 1);
                }
            }
            if c == 0 && q[0] > 0 {
                go(i + 1, last, 0, used, n.cost + u32::from(q[0]), 0, 1);
            }
            if kind != 2 && q[17] > 0 && a.zeros[i] >= 3 {
                for m in zero_runs(a.zeros[i]) {
                    go(i + m, last, 2, used, n.cost + repeats(17, m) * (u32::from(q[17]) + 3), 17, m);
                }
            }
            if kind != 1 && q[16] > 0 {
                for m in 3..=RUN.min(a.stop - i).min(((FULL - used) >> (15 - last)) as usize) {
                    go(
                        i + m,
                        last,
                        1,
                        used + (FULL >> last) * m as u32,
                        n.cost + repeats(16, m) * (u32::from(q[16]) + 2) + (a.sums[i + m] - a.sums[i]) * last as u32,
                        16,
                        m,
                    );
                }
            }
        }
    }
    let (mut i, mut k) = end?;
    let mut steps = Vec::new();
    while i > 0 {
        let n = at[i][&k];
        steps.push((n.said, n.many));
        i -= n.many as usize;
        k = n.from;
    }
    steps.reverse();
    Some((limit, steps))
}

/// The code length symbols' uses in a path.
pub fn uses(steps: &[(u8, u16)]) -> [u32; 18] {
    let mut out = [0; 18];
    for &(s, n) in steps {
        out[s as usize] += if s < 16 { 1 } else { repeats(s, n as usize) };
    }
    out
}

/// A code with its description.
pub struct Found {
    pub lengths: Vec<u8>,
    /// the code length code's lengths
    pub said: Said,
    /// what is said with it: a length, or 16 or 17 and how many symbols that repeats for
    pub steps: Vec<(u8, u16)>,
    pub bits: u32,
}

/// How many of the code length code's lengths `finest` changes at a time.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    /// it stays the cheapest for the start's description (some 0.3 ms a tree)
    None,
    One,
    /// (some 0.1 s)
    Two,
}

/// The smallest code under `limit` bits, symbols and description, for symbols used `counts` times
/// (three or more of them); `start`: how often a good one's description uses each code length
/// symbol. The code length code changes as far as `reach` says, the rest of it as is cheapest then,
/// until no change helps.
pub fn finest(counts: &[u32], start: &[u32; 18], limit: u32, reach: Reach) -> Option<Found> {
    let a = Alphabet::new(counts);
    let mut price = a.sums[a.last] as f32 / std::f32::consts::LN_2;
    let mut best: Option<Found> = None;
    let mut limit = limit;
    let mut now = *start;
    let mut tried = HashSet::new();
    let mut attempt = |q: Said, limit: &mut u32, best: &mut Option<Found>| -> bool {
        // a quick no
        let head = header(&q) as f32;
        let first = Bound::new(&a, &q, price);
        if first.all() + head > *limit as f32 - 1.0 + LOOSE {
            return false;
        }
        let b = bounds(&a, &q, first, &mut price);
        if b[0].all() + head > *limit as f32 - 1.0 + LOOSE {
            return false;
        }
        // hardly over the bound most often: found quickest under a limit near it
        let mut near = 2;
        let found = loop {
            let low = ((b[0].all() + head).ceil() as u32 + near).min(*limit);
            let found = path(&a, &q, &b, low);
            if found.is_some() || low == *limit {
                break found;
            }
            near *= 2;
        };
        let Some((bits, steps)) = found else { return false };
        *limit = bits;
        let mut lengths = Vec::with_capacity(counts.len());
        let mut p = 8;
        for &(s, n) in &steps {
            let l = match s {
                16 => p,
                17 => 0,
                l => l,
            };
            if l != 0 {
                p = l;
            }
            lengths.extend(std::iter::repeat_n(l, n as usize));
        }
        lengths.resize(counts.len(), 0);
        *best = Some(Found { lengths, said: q, steps, bits });
        true
    };
    loop {
        // the code length codes near the best for the symbols now, by what they make of those
        let mut all: Vec<(u32, Said)> = Vec::new();
        let mut add = |fixed: &[(usize, u8)]| {
            let mut counts = now;
            for &(s, l) in fixed {
                if l == 0 {
                    counts[s] = 0;
                }
            }
            if let Some(q) = cheapest(&counts, fixed)
                && !tried.contains(&q)
            {
                tried.insert(q);
                // a symbol gone is taken to be made up for at a few bits each
                let bits = header(&q) + (0..18).map(|s| now[s] * if q[s] == 0 { 6 } else { u32::from(q[s]) }).sum::<u32>();
                all.push((bits, q));
            }
        };
        add(&[]);
        for s in 0..if reach == Reach::None { 0 } else { 18 } {
            for l in 0..=5u8 {
                add(&[(s, l)]);
                if reach == Reach::Two {
                    for t in 0..s {
                        for m in 0..=5u8 {
                            add(&[(s, l), (t, m)]);
                        }
                    }
                }
            }
        }
        all.sort_unstable();
        let least = all.first().map_or(0, |x| x.0);
        let far = if reach == Reach::Two { u32::MAX } else { least + NEAR };
        let won = all.iter().take_while(|x| x.0 <= far).position(|x| attempt(x.1, &mut limit, &mut best));
        let Some(won) = won else { return best };
        // those not tried yet may be next time
        for x in &all[won + 1..] {
            tried.remove(&x.1);
        }
        now = uses(&best.as_ref().unwrap().steps);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rng::Rng;

    /// Against every complete code of a small alphabet, each length said by itself: none is more than
    /// a bit smaller (the code length code is searched, not proven the best).
    #[test]
    fn no_code_is_much_smaller() {
        let mut rand = Rng::new(3);
        for _ in 0..8 {
            let counts: Vec<u32> = (0..7).map(|_| rand.below(3) as u32 * rand.below(12) as u32).collect();
            if counts.iter().filter(|&&c| c > 0).count() < 3 {
                continue;
            }
            let mut least = u32::MAX;
            // each symbol's length 0 to 6, in every combination
            for n in 0..7u32.pow(7) {
                let lengths: Vec<usize> = (0..7).map(|k| (n / 7u32.pow(k) % 7) as usize).collect();
                let space: u32 = lengths.iter().map(|&l| if l == 0 { 0 } else { 64 >> l }).sum();
                if space != 64 || lengths.iter().zip(&counts).any(|(&l, &c)| l == 0 && c > 0) {
                    continue;
                }
                let end = lengths.iter().rposition(|&l| l > 0).unwrap() + 1;
                let mut uses = [0; 18];
                for &l in &lengths[..end] {
                    uses[l] += 1;
                }
                // (all said out: what the repeats may only improve on)
                let Some(q) = cheapest(&uses, &[]) else { continue };
                let said: u32 = lengths[..end].iter().map(|&l| u32::from(q[l])).sum();
                least = least.min(header(&q) + said + lengths.iter().zip(&counts).map(|(&l, &c)| l as u32 * c).sum::<u32>());
            }
            let found = finest(&counts, &[1; 18], u32::MAX / 2, Reach::Two).unwrap();
            assert!(found.bits <= least + 1, "{counts:?}: {} bits, {least}", found.bits);
            // its bits are those of its parts, and it is complete
            let symbols: u32 = found.lengths.iter().zip(&counts).map(|(&l, &c)| u32::from(l) * c).sum();
            let said: u32 = uses(&found.steps).iter().zip(&found.said).map(|(&n, &l)| n * u32::from(l)).sum();
            let extra: u32 = found.steps.iter().map(|&(s, n)| if s < 16 { 0 } else { repeats(s, n as usize) * (u32::from(s) - 14) }).sum();
            assert_eq!(found.bits, header(&found.said) + said + extra + symbols);
            assert_eq!(found.lengths.iter().map(|&l| if l == 0 { 0 } else { FULL >> l }).sum::<u32>(), FULL);
        }
    }
}
