//! The changes `improve` tries: annealing over the parse, the block types and the context maps,
//! each candidate's stream measured in exact bits.

use super::follow::DICTIONARY;
use super::state::{Edit, State, Window, Work};
use super::{Blocks, Care, Coding, Copy, Meter, Page, Word};
use crate::rng::Rng;
use crate::search::optimizer::par_map;

/// How long `improve` looks.
#[derive(Clone, Copy, Debug)]
pub struct Effort {
    /// annealings at once, the best few of which each round goes on from
    pub chains: usize,
    /// changes each of them tries in all
    pub steps: usize,
}

impl Default for Effort {
    fn default() -> Effort {
        Effort { chains: 16, steps: 200_000 }
    }
}

impl Effort {
    /// For a build whose walks made this many steps: a fraction of the search's time, and a second
    /// or so without a search.
    pub fn after(steps: usize) -> Effort {
        Effort { steps: (20 * steps).clamp(20_000, 1_000_000), ..Effort::default() }
    }
}

/// The rounds of `improve`: after each, every chain goes on from one of the best quarter's ends,
/// at half the temperature.
const ROUNDS: usize = 4;
/// The temperature in bits, from the first step of a round to its last.
const HEAT: (f64, f64) = (2.0, 0.2);
/// One step in this many parses a window again; of the others one in MAPS changes the block types
/// or the context maps, and the rest make one small change of the parse.
const WINDOWS: usize = 3;
const MAPS: usize = 100;
/// The most copies of a window, and its most bytes.
const WINDOW: (usize, usize) = (12, 400);
/// The most bits a symbol's cost is off by in a window's parse.
const NOISE: usize = 8;
/// A small change whose symbols cost this many bits more at the code lengths it starts from isn't
/// measured; a window's.
const MARGIN: (i32, i32) = (2, 8);

/// What could be copied at each position.
pub struct Matches {
    /// (distance, longest length)
    pub copies: Vec<Vec<(u32, u32)>>,
    /// (page bytes, word)
    pub words: Vec<Vec<(u32, Word)>>,
}

impl Matches {
    fn new(data: &[u8]) -> Matches {
        let n = data.len();
        let mut copies: Vec<Vec<(u32, u32)>> = vec![Vec::new(); n];
        for d in 1..n {
            let mut len = 0u32;
            for p in (d..n).rev() {
                len = if data[p] == data[p - d] { len + 1 } else { 0 };
                if len >= 2 {
                    copies[p].push((d as u32, len));
                }
            }
        }
        // the nearest few, and the longest
        for m in &mut copies {
            if m.len() > 32 {
                let near: Vec<(u32, u32)> = m[..8].to_vec();
                m.sort_by_key(|&(d, l)| (std::cmp::Reverse(l), d));
                m.truncate(24);
                m.extend(near);
            }
            m.sort_unstable();
            m.dedup();
        }
        let words = (0..n)
            .map(|p| {
                let mut w = Vec::new();
                DICTIONARY.find(&data[p..], &mut w);
                w
            })
            .collect();
        Matches { copies, words }
    }
}

/// The length of the match at `p` from `d` back.
fn match_len(data: &[u8], p: usize, d: usize) -> usize {
    if d == 0 || d > p {
        return 0;
    }
    data[p..].iter().zip(&data[p - d..]).take_while(|(a, b)| a == b).count()
}

/// The edit that puts `x` into the parse, without copy `gone` if given: what `x` overlaps gives
/// way (a copy keeps the part outside `x` if two bytes or more are left of it, a dictionary word
/// goes).
fn place(copies: &[Copy], x: Copy, gone: Option<usize>, e: &mut Edit) {
    e.from = copies.partition_point(|c| c.end() <= x.at);
    e.to = copies.partition_point(|c| c.at < x.end()).max(e.from);
    if let Some(g) = gone {
        e.from = e.from.min(g);
        e.to = e.to.max(g + 1);
    }
    e.new.clear();
    let kept = |i: usize| (Some(i) != gone).then(|| copies[i]);
    for c in (e.from..e.to).filter_map(kept) {
        if c.end() <= x.at {
            e.new.push(c);
        } else if c.at < x.at && c.distance != 0 && x.at - c.at >= 2 {
            e.new.push(Copy { len: x.at - c.at, ..c });
        }
    }
    e.new.push(x);
    for c in (e.from..e.to).filter_map(kept) {
        if c.at >= x.end() {
            e.new.push(c);
        } else if c.end() > x.end() && c.distance != 0 && c.end() - x.end() >= 2 {
            e.new.push(Copy { at: x.end(), len: c.end() - x.end(), ..c });
        }
    }
}

/// A small length, mostly 1.
fn few(rand: &mut Rng) -> u32 {
    1 + rand.next_u64().trailing_zeros().min(6)
}

struct Moves<'a> {
    page: &'a Page,
    matches: &'a Matches,
    rand: Rng,
}

impl Moves<'_> {
    /// A distance worth trying for a copy after `k` others: one lately used, or close to it.
    fn recent(&mut self, copies: &[Copy], k: usize) -> u32 {
        let mut back = self.rand.below(5) + 1;
        let mut i = k;
        while i > 0 {
            i -= 1;
            if copies[i].distance != 0 {
                back -= 1;
                if back == 0 {
                    let d = copies[i].distance;
                    return if self.rand.below(3) == 0 { (d + self.rand.below(7) as u32).saturating_sub(3) } else { d };
                }
            }
        }
        0
    }

    /// A few copies parsed again; false if they come out as they were.
    fn window(&mut self, now: &State, window: &mut Window, e: &mut Edit) -> bool {
        let copies = &now.c.copies;
        let n = copies.len();
        if n == 0 {
            return false;
        }
        let from = self.rand.below(n);
        let to = (from + 1 + self.rand.below(WINDOW.0)).min(n);
        let start = if from == 0 { 0 } else { copies[from - 1].end() as usize };
        let end = copies.get(to).map_or(self.page.data.len(), |c| c.at as usize);
        if end - start > WINDOW.1 {
            return false;
        }
        let noise = self.rand.below(NOISE + 1) as u32;
        now.parse_again(self.page, from, to, (noise, self.rand.next_u64()), &mut { self.matches }, window, e);
        copies[from..to] != e.new[..]
    }

    /// A random change of the parse; false if it came to nothing.
    fn parse(&mut self, copies: &[Copy], e: &mut Edit) -> bool {
        let data = &self.page.data;
        let end = data.len() as u32;
        let n = copies.len();
        if n == 0 {
            return false;
        }
        let i = self.rand.below(n);
        let x = copies[i];
        let far = |c: &Copy| match_len(data, c.at as usize, c.distance as usize) as u32;
        // whether the `k` bytes before `c` match too
        let back = |c: &Copy, k: u32| c.distance != 0 && c.at >= c.distance + k && (1..=k).all(|b| data[(c.at - b) as usize] == data[(c.at - b - c.distance) as usize]);
        let set = |e: &mut Edit, from: usize, to: usize, new: &[Copy]| {
            (e.from, e.to) = (from, to);
            e.new.clear();
            e.new.extend_from_slice(new);
        };
        match self.rand.below(16) {
            // the copy spelled out
            0 | 1 => set(e, i, i + 1, &[]),
            // gone, the copy before as far as it goes
            2 => {
                let Some(p) = i.checked_sub(1).map(|k| copies[k]) else { return false };
                let len = far(&p).min(copies.get(i + 1).map_or(end, |q| q.at) - p.at);
                if p.distance == 0 || len <= p.len {
                    return false;
                }
                place(copies, Copy { len, ..p }, Some(i), e);
                // `p` itself is overlapped by its longer self
                e.new.retain(|c| c.at != p.at || c.len == len);
            }
            // another distance
            3..=5 => {
                let m = &self.matches.copies[x.at as usize];
                let d = if m.is_empty() || self.rand.below(2) == 0 { self.recent(copies, i) } else { m[self.rand.below(m.len())].0 };
                let most = match_len(data, x.at as usize, d as usize) as u32;
                if d == x.distance || most < 2 {
                    return false;
                }
                let len = if self.rand.below(2) == 0 { most.min(x.len) } else { most };
                place(copies, Copy { at: x.at, len, distance: d, word: Word::default() }, Some(i), e);
            }
            // the end earlier: the next copy starts earlier if it can, else literals
            6..=8 => {
                let k = few(&mut self.rand);
                if x.distance == 0 || x.len < 2 + k {
                    return false;
                }
                let short = Copy { len: x.len - k, ..x };
                match copies.get(i + 1) {
                    Some(q) if q.at == x.end() && back(q, k) => set(e, i, i + 2, &[short, Copy { at: q.at - k, len: q.len + k, ..*q }]),
                    _ => set(e, i, i + 1, &[short]),
                }
            }
            // the end later
            9 | 10 => {
                let most = far(&x);
                if x.distance == 0 || most <= x.len {
                    return false;
                }
                let len = if self.rand.below(2) == 0 { most } else { (x.len + few(&mut self.rand)).min(most) };
                place(copies, Copy { len, ..x }, Some(i), e);
            }
            // the start earlier
            11 => {
                let k = few(&mut self.rand);
                if !back(&x, k) {
                    return false;
                }
                place(copies, Copy { at: x.at - k, len: x.len + k, ..x }, Some(i), e);
            }
            // the start later: the copy before goes on if it can, else literals
            12 => {
                let k = few(&mut self.rand);
                if x.distance == 0 || x.len < 2 + k {
                    return false;
                }
                let short = Copy { at: x.at + k, len: x.len - k, ..x };
                match i.checked_sub(1).map(|b| copies[b]) {
                    Some(p) if p.end() == x.at && p.distance != 0 && far(&p) >= p.len + k => set(e, i - 1, i + 1, &[Copy { len: p.len + k, ..p }, short]),
                    _ => set(e, i, i + 1, &[short]),
                }
            }
            // a copy somewhere
            _ => {
                let p = self.rand.below(data.len());
                let words = &self.matches.words[p];
                if !words.is_empty() && self.rand.below(4) == 0 {
                    let (len, word) = words[self.rand.below(words.len())];
                    place(copies, Copy { at: p as u32, len, distance: 0, word }, None, e);
                    return true;
                }
                let k = copies.partition_point(|y| y.at < p as u32);
                let m = &self.matches.copies[p];
                let (d, most) = if m.is_empty() || self.rand.below(3) == 0 {
                    let d = self.recent(copies, k);
                    (d, match_len(data, p, d as usize) as u32)
                } else {
                    m[self.rand.below(m.len())]
                };
                if most < 2 {
                    return false;
                }
                let to_next = copies.get(k).map_or(end, |q| q.at) - p as u32;
                let len = match self.rand.below(4) {
                    0 => 2 + self.rand.below(most as usize - 1) as u32,
                    1 if to_next >= 2 => most.min(to_next),
                    _ => most,
                };
                place(copies, Copy { at: p as u32, len, distance: d, word: Word::default() }, None, e);
            }
        }
        true
    }
}

/// The block types or the context maps changed at random; false if it came to nothing.
fn change_types(c: &mut Coding, end: usize, rand: &mut Rng) -> bool {
    if rand.below(2) == 0 { change_blocks(c, end, rand) } else { change_maps(c, rand) }
}

/// A block's edge moved, a block given another type, or a new one.
fn change_blocks(c: &mut Coding, end: usize, rand: &mut Rng) -> bool {
    let which = rand.below(3);
    let place = |r: &mut Rng, c: &Coding| if r.below(2) == 0 || c.copies.is_empty() { r.below(end) as u32 } else { c.copies[r.below(c.copies.len())].end() };
    let types = match which {
        0 => c.modes.len(),
        1 => c.command_blocks.iter().map(|b| b.1 as usize + 1).max().unwrap(),
        _ => c.distance_map.len() / 4,
    };
    let at = place(rand, c);
    let other = place(rand, c);
    let near = (few(rand) * few(rand)) as i32 * if rand.below(2) == 0 { 1 } else { -1 };
    let blocks: &mut Blocks = match which {
        0 => &mut c.literal_blocks,
        1 => &mut c.command_blocks,
        _ => &mut c.distance_blocks,
    };
    let n = blocks.len();
    match rand.below(5) {
        0 if n > 1 => {
            blocks.remove(1 + rand.below(n - 1));
        }
        1 | 2 if n > 1 => {
            let k = 1 + rand.below(n - 1);
            let to = if rand.below(4) == 0 { at } else { blocks[k].0.saturating_add_signed(near) };
            if to <= blocks[k - 1].0 || blocks.get(k + 1).is_some_and(|b| to >= b.0) || to as usize >= end {
                return false;
            }
            blocks[k].0 = to;
        }
        3 if n > 1 && types > 1 => {
            let k = rand.below(n);
            blocks[k].1 = rand.below(types) as u8;
        }
        _ => {
            // from here to there, or to the block's end, another type
            let k = blocks.partition_point(|b| b.0 <= at) - 1;
            let was = blocks[k].1;
            let new = types < 255 && (types == 1 || rand.below(3) == 0);
            let t = if new { types as u8 } else { rand.below(types) as u8 };
            if t == was {
                return false;
            }
            let until = blocks.get(k + 1).map_or(end as u32, |b| b.0);
            if other > at && other < until {
                blocks.insert(k + 1, (other, was));
            }
            if at == blocks[k].0 {
                blocks[k].1 = t;
            } else {
                blocks.insert(k + 1, (at, t));
            }
            if new && which == 0 {
                c.modes.push(c.modes[was as usize]);
                c.literal_map.extend_from_within(was as usize * 64..(was as usize + 1) * 64);
            } else if new && which == 2 {
                c.distance_map.extend_from_within(was as usize * 4..(was as usize + 1) * 4);
                // a type that differs in nothing but its number helps nobody
                let clusters = *c.distance_map.iter().max().unwrap() + 1;
                let len = c.distance_map.len();
                let to = rand.below(clusters as usize + 1) as u8;
                c.distance_map[len - 4 + rand.below(4)] = to;
            }
        }
    }
    true
}

/// A context given another cluster, two clusters made one, or one split.
fn change_maps(c: &mut Coding, rand: &mut Rng) -> bool {
    let map = if rand.below(5) == 0 { &mut c.distance_map } else { &mut c.literal_map };
    let clusters = *map.iter().max().unwrap() as usize + 1;
    match rand.below(16) {
        0 if clusters > 1 => {
            let (a, b) = (rand.below(clusters) as u8, rand.below(clusters) as u8);
            if a == b {
                return false;
            }
            map.iter_mut().filter(|v| **v == a).for_each(|v| *v = b);
        }
        1 if clusters < 250 => {
            let a = rand.below(clusters) as u8;
            let half = rand.next_u64();
            for (k, v) in map.iter_mut().filter(|v| **v == a).enumerate() {
                if half >> (k & 63) & 1 == 1 {
                    *v = clusters as u8;
                }
            }
        }
        _ => {
            let to = rand.below(clusters + usize::from(clusters < 250)) as u8;
            for _ in 0..few(rand) {
                let k = rand.below(map.len());
                map[k] = to;
            }
        }
    }
    true
}

/// The smallest coding found from `starts`. The same whatever the number of threads.
pub fn improve(page: &Page, starts: &[Coding], e: Effort) -> Coding {
    let matches = Matches::new(&page.data);
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let mut chains: Vec<Chain> = (0..e.chains).map(|k| Chain { round: 0, number: k, from: starts[k % starts.len()].clone() }).collect();
    let mut best: Option<(u32, Coding)> = None;
    for round in 1..=ROUNDS {
        let mut ends = par_map(&chains, threads, |c| anneal(page, &matches, c, e.steps / ROUNDS));
        ends.sort_by_key(|x| x.0);
        let top = (ends.len() / 4).max(1);
        for (k, c) in chains.iter_mut().enumerate() {
            *c = Chain { round, number: k, from: ends[k % top].1.clone() };
        }
        if best.as_ref().is_none_or(|b| ends[0].0 < b.0) {
            best = Some(ends.swap_remove(0));
        }
    }
    best.unwrap().1
}

/// The changes `another` tries.
const TRIES: usize = 20_000;

/// The stream of a coding of the page near `from`: the first of those small changes of its parse
/// lead to, none of more than `limit` bits, that is `wanted`. A change moves or alters every bit
/// after it, so for what the bytes happen to be, each stream is a new draw. None if none is.
pub fn another(page: &Page, from: &Coding, limit: u32, wanted: impl Fn(&[u8]) -> bool) -> Option<Vec<u8>> {
    let matches = Matches::new(&page.data);
    let mut moves = Moves { page, matches: &matches, rand: Rng::new(0xa707) };
    let (mut m, mut w, mut edit, mut window) = (Meter::best(), Work::default(), Edit::default(), Window::default());
    let mut now = State::new(page, from.clone(), &mut w);
    // (the state's bits are those of the quick codes, a little more than the stream's)
    let limit = limit.max(now.bits);
    for _ in 0..TRIES {
        let (changed, margin) = if moves.rand.below(WINDOWS) == 0 { (moves.window(&now, &mut window, &mut edit), MARGIN.1) } else { (moves.parse(&now.c.copies, &mut edit), MARGIN.0) };
        if changed && now.try_edit(page, &edit, margin, &mut w, |bits| bits <= limit) {
            let stream = m.stream(page, &now.c);
            if wanted(&stream) {
                return Some(stream);
            }
        }
    }
    None
}

/// One annealing of `improve`.
struct Chain {
    round: usize,
    number: usize,
    from: Coding,
}

/// The smallest coding one annealing meets, and its bits with codes chosen closely.
fn anneal(page: &Page, matches: &Matches, chain: &Chain, steps: usize) -> (u32, Coding) {
    let mut m = Meter::default();
    let mut w = Work::default();
    let mut moves = Moves { page, matches, rand: Rng::new(0x5eed + (chain.round << 16 | chain.number) as u64) };
    let mut now = State::new(page, chain.from.clone(), &mut w);
    let (mut best, mut least) = (now.c.clone(), now.bits);
    let mut edit = Edit::default();
    let mut window = Window::default();
    let mut next = now.c.clone();
    let hot = HEAT.0 * 0.5f64.powi(chain.round as i32);
    for s in 0..steps {
        let t = hot * (HEAT.1 / HEAT.0).powf(s as f64 / steps as f64);
        let bound = f64::from(now.bits) - t * moves.rand.f64().max(1e-300).ln();
        let accept = |bits: u32| f64::from(bits) <= bound;
        if moves.rand.below(WINDOWS) == 0 {
            if !moves.window(&now, &mut window, &mut edit) || !now.try_edit(page, &edit, MARGIN.1, &mut w, accept) {
                continue;
            }
        } else if moves.rand.below(MAPS) != 0 {
            if !moves.parse(&now.c.copies, &mut edit) || !now.try_edit(page, &edit, MARGIN.0, &mut w, accept) {
                continue;
            }
        } else {
            next.clone_from(&now.c);
            if !change_types(&mut next, page.data.len(), &mut moves.rand) || !accept(m.bits(page, &next)) {
                continue;
            }
            now = State::new(page, next.clone(), &mut w);
        }
        #[cfg(test)]
        assert_eq!(now.bits, m.bits(page, &now.c), "step {s}");
        if now.bits < least {
            (best, least) = (now.c.clone(), now.bits);
        }
    }
    m.care = Care::Close;
    (m.bits(page, &best), best)
}
