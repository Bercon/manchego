//! The changes `improve` tries: annealing over the parse, the block types and the context maps,
//! each candidate's stream measured in exact bits.

use super::finest::Reach;
use super::follow::DICTIONARY;
use super::state::{Edit, Own, State, Window, Work};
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
        Effort { chains: 8, steps: 600_000 }
    }
}

impl Effort {
    /// For a build whose walks made this many steps: a fraction of the search's time, and a second
    /// or so without a search.
    pub fn after(steps: usize) -> Effort {
        Effort { steps: (60 * steps).clamp(60_000, 3_000_000), ..Effort::default() }
    }
}

/// The rounds of `improve`: after each, every chain goes on from one of the best quarter's ends,
/// at half the temperature.
const ROUNDS: usize = 4;
/// The temperature in bits, from the first step of a round to its last.
const HEAT: (f64, f64) = (2.0, 0.2);
/// One step in this many parses a window again; of the others one in BORROWED (after the first
/// round) says a stretch as another chain's end of the round before did, one in MAPS changes a
/// context map, one in BLOCKS the block types, and the rest make one small change of the parse.
const WINDOWS: usize = 16;
const BORROWED: usize = 3;
const MAPS: usize = 20;
const BLOCKS: usize = 200;
/// The most copies of a window, and its most bytes.
const WINDOW: (usize, usize) = (12, 400);
/// The most bits a symbol's cost is off by in a window's parse.
const NOISE: usize = 8;
/// A small change whose symbols cost this many bits more at the code lengths it starts from isn't
/// measured; a window's; a context map's.
const MARGIN: (i32, i32, i32) = (2, 8, 12);

/// The trees' codes are chosen with care every so many steps, and held in between.
const HOLD: usize = 2_000;

/// After every so many steps comes a trial: a change of the trees or block types and up to TRIAL
/// steps to make up for it.
const TRIALS: usize = 4_000;
const TRIAL: usize = 2_000;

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
    /// the copies of the codings the chains ended the round before with
    others: &'a [Vec<Copy>],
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

    /// A stretch that another coding says otherwise, said as that does; false if there is none near
    /// a random place.
    fn borrow(&mut self, now: &State, e: &mut Edit) -> bool {
        if self.others.is_empty() || now.c.copies.is_empty() {
            return false;
        }
        let (a, b) = (&now.c.copies[..], &self.others[self.rand.below(self.others.len())][..]);
        let mut i = self.rand.below(a.len());
        let mut j = b.partition_point(|c| c.at < a[i].at);
        let most = i + 64;
        while i < a.len().min(most) && j < b.len() && a[i] == b[j] {
            (i, j) = (i + 1, j + 1);
        }
        let at = |c: &[Copy], k: usize| c.get(k).map_or(u32::MAX, |c| c.at);
        let end = |c: &[Copy], k: usize| if k == 0 { 0 } else { c[k - 1].end() };
        // back and on to where no copy of either goes across
        while i > 0 && end(a, i) > at(b, j) || j > 0 && end(b, j) > at(a, i) {
            if end(a, i) > at(b, j) { i -= 1 } else { j -= 1 }
        }
        let (mut to, mut until) = (i, j);
        for _ in 0..few(&mut self.rand) {
            if at(a, to) <= at(b, until) { to += 1 } else { until += 1 }
        }
        (to, until) = (to.min(a.len()), until.min(b.len()));
        while end(a, to) > at(b, until) || end(b, until) > at(a, to) {
            if end(a, to) > at(b, until) { until += 1 } else { to += 1 }
        }
        if a[i..to] == b[j..until] || to + until > i + j + 40 {
            return false;
        }
        (e.from, e.to) = (i, to);
        e.new.clear();
        e.new.extend_from_slice(&b[j..until]);
        true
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

/// What a change of the map costs at the code lengths now.
fn map_guess(now: &State, k: usize, new: &[(usize, u8)], costs: &mut Vec<u32>) -> i32 {
    let map = if k == 0 { &now.c.literal_map } else { &now.c.distance_map };
    let mut sum = 0;
    for &(e, t) in new {
        now.entry_costs(k, e, costs);
        // a new tree isn't known
        sum += costs.get(t as usize).map_or(0, |&c| c as i32 - costs[map[e] as usize] as i32);
    }
    sum
}

/// A tree none of the `entries` in use has, or a new one.
fn empty_tree(map: &[u8], entries: &[usize]) -> usize {
    (0..=u8::MAX).find(|&t| entries.iter().all(|&e| map[e] != t)).map_or(usize::MAX, usize::from)
}

/// A change of a context map, for `State::try_map`: which map, and in `new` its entries' new trees. None if
/// it came to nothing.
fn change_map(now: &State, rand: &mut Rng, costs: &mut Vec<u32>, new: &mut Vec<(usize, u8)>) -> Option<usize> {
    let k = usize::from(rand.below(8) == 0);
    let map = if k == 0 { &now.c.literal_map } else { &now.c.distance_map };
    let entries: Vec<usize> = now.entries(k).collect();
    if entries.len() < 2 {
        return None;
    }
    let trees = *map.iter().max().unwrap() as usize + 1;
    new.clear();
    let e = entries[rand.below(entries.len())];
    let empty = empty_tree(map, &entries);
    match rand.below(32) {
        // two trees one
        0 => {
            let (a, b) = (map[e], map[entries[rand.below(entries.len())]]);
            if a == b {
                return None;
            }
            new.extend(entries.iter().filter(|&&e| map[e] == a).map(|&e| (e, b)));
        }
        // a tree's entries parted at random
        1 if empty < 250 => {
            let a = map[e];
            let half = rand.next_u64();
            new.extend(entries.iter().filter(|&&e| map[e] == a).enumerate().filter(|(i, _)| half >> (i & 63) & 1 == 1).map(|(_, &e)| (e, empty as u8)));
        }
        // to a tree of its own
        2 | 3 if empty < 250 => new.push((e, empty as u8)),
        // two trade places
        4..=7 => {
            let f = entries[rand.below(entries.len())];
            if map[e] == map[f] {
                return None;
            }
            new.extend([(e, map[f]), (f, map[e])]);
        }
        // to any other
        8..=11 => {
            let t = rand.below(trees) as u8;
            if t == map[e] {
                return None;
            }
            new.push((e, t));
        }
        // one or a few to where their symbols cost least, another than now
        x => {
            for _ in 0..if x < 16 { 1 + rand.below(3) } else { 1 } {
                let e = entries[rand.below(entries.len())];
                if new.iter().any(|n| n.0 == e) {
                    continue;
                }
                now.entry_costs(k, e, costs);
                let best = (0..costs.len()).filter(|&t| t != map[e] as usize && t != empty).min_by_key(|&t| costs[t] + rand.below(16) as u32);
                new.extend(best.map(|t| (e, t as u8)));
            }
        }
    }
    (!new.is_empty()).then_some(k)
}

/// The smallest coding found from `starts`. The same whatever the number of threads.
pub fn improve(page: &Page, starts: &[Coding], e: Effort) -> Coding {
    let starts: Vec<(usize, Coding)> = starts.iter().map(|c| (0, c.clone())).collect();
    improve_any(std::slice::from_ref(page), &starts, e).2
}

/// `improve` over several pages at once: `starts` are codings, each of the page of its number. The
/// page that gets the smallest coding, its bits and the coding. The first round tries every page
/// and each next one goes on with what is smallest, so it takes as long as one page.
pub fn improve_any(pages: &[Page], starts: &[(usize, Coding)], e: Effort) -> (usize, u32, Coding) {
    let matches: Vec<Matches> = pages.iter().map(|p| Matches::new(&p.data)).collect();
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let mut chains: Vec<Chain> = (0..e.chains).map(|k| Chain { round: 0, number: k, from: starts[k % starts.len()].clone() }).collect();
    let mut best: Option<(u32, (usize, Coding))> = None;
    // per page the parses of the round before's ends, which its chains borrow from
    let mut others: Vec<Vec<Vec<Copy>>> = vec![Vec::new(); pages.len()];
    for round in 1..=ROUNDS {
        let mut ends = par_map(&chains, threads, |c| {
            let page = c.from.0;
            let (bits, coding) = anneal(&pages[page], &matches[page], &others[page], c, e.steps / ROUNDS);
            (bits, (page, coding))
        });
        ends.sort_by_key(|x| x.0);
        let top = (ends.len() / 4).max(1);
        others.iter_mut().for_each(Vec::clear);
        ends.iter().for_each(|x| others[x.1.0].push(x.1.1.copies.clone()));
        for (k, c) in chains.iter_mut().enumerate() {
            *c = Chain { round, number: k, from: ends[k % top].1.clone() };
        }
        if best.as_ref().is_none_or(|b| ends[0].0 < b.0) {
            best = Some(ends.swap_remove(0));
        }
    }
    let (bits, (page, coding)) = best.unwrap();
    (page, bits, coding)
}

/// The bits the codes chosen closely may be over the written ones.
const CLOSE: u32 = 16;
/// The changes `another` tries.
const TRIES: usize = 20_000;

/// The stream of a coding of the page near `from`: the first of those small changes of its parse
/// lead to, none of more than `limit` bits, that is `wanted`. A change moves or alters every bit
/// after it, so for what the bytes happen to be, each stream is a new draw. None if none is.
pub fn another(page: &Page, from: &Coding, limit: u32, wanted: impl Fn(&[u8]) -> bool) -> Option<Vec<u8>> {
    let matches = Matches::new(&page.data);
    let mut moves = Moves { page, matches: &matches, rand: Rng::new(0xa707), others: &[] };
    let (mut m, mut w, mut edit, mut window) = (Meter::best(), Work::default(), Edit::default(), Window::default());
    // the codes as written take a tenth of a second, those chosen closely a few milliseconds for a
    // few bits more: enough to tell the codings that can't fit
    let mut close = Meter { care: Care::Close, ..Meter::default() };
    let most = limit + CLOSE;
    let mut now = State::new(page, from.clone(), &mut w);
    // (the state's bits are those of the quick codes, a little more than the stream's)
    let limit = limit.max(now.bits);
    for _ in 0..TRIES {
        let (changed, margin) = if moves.rand.below(WINDOWS) == 0 { (moves.window(&now, &mut window, &mut edit), MARGIN.1) } else { (moves.parse(&now.c.copies, &mut edit), MARGIN.0) };
        if changed && now.try_edit(page, &edit, margin, &mut w, |bits| bits <= limit) && close.bits(page, &now.c) <= most {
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
    /// a page's number and the coding of it to start from
    from: (usize, Coding),
}

/// An annealing under way.
struct Walk<'a> {
    page: &'a Page,
    moves: Moves<'a>,
    now: State,
    /// the smallest coding met, and its bits
    best: Coding,
    least: u32,
    w: Work,
    edit: Edit,
    window: Window,
    next: Coding,
    costs: Vec<u32>,
    new: Vec<(usize, u8)>,
}

/// The smallest coding one annealing meets, and its bits with codes chosen closely.
fn anneal(page: &Page, matches: &Matches, others: &[Vec<Copy>], chain: &Chain, steps: usize) -> (u32, Coding) {
    let mut w = Work::default();
    let moves = Moves { page, matches, rand: Rng::new(0x5eed + (chain.round << 16 | chain.number) as u64), others };
    let mut now = State::new(page, chain.from.1.clone(), &mut w);
    now.know_entries(page);
    let mut window = Window::default();
    window.own = Some(Own::default());
    let (best, next) = (now.c.clone(), now.c.clone());
    let mut walk = Walk { page, moves, now, best, least: u32::MAX, w, edit: Edit::default(), window, next, costs: Vec::new(), new: Vec::new() };
    walk.hold(Reach::One);
    let hot = HEAT.0 * 0.5f64.powi(chain.round as i32);
    let (mut s, mut trials) = (0, 0);
    while s < steps {
        let t = hot * (HEAT.1 / HEAT.0).powf(s as f64 / steps as f64);
        for _ in 0..HOLD {
            walk.step(t);
        }
        s += HOLD;
        if s / TRIALS > trials {
            trials = s / TRIALS;
            s += walk.trial(t);
        }
        walk.hold(Reach::None);
    }
    (Meter { care: Care::Close, ..Meter::default() }.bits(page, &walk.best), walk.best)
}

impl Walk<'_> {
    /// Codes chosen with care for the trees as they are.
    fn hold(&mut self, reach: Reach) {
        self.now.hold(reach, &mut self.w);
        self.seen();
    }

    fn seen(&mut self) {
        if self.now.bits < self.least {
            self.best.clone_from(&self.now.c);
            self.least = self.now.bits;
        }
    }

    /// The most bits a change may lead to at the temperature `t`.
    fn bound(&mut self, t: f64) -> f64 {
        f64::from(self.now.bits) - t * self.moves.rand.f64().max(1e-300).ln()
    }

    /// One small change, made if the bits it leads to are taken at the temperature `t`.
    fn step(&mut self, t: f64) {
        let bound = self.bound(t);
        let accept = |bits: u32| f64::from(bits) <= bound;
        let Walk { page, moves, now, w, edit, .. } = self;
        let done = if moves.rand.below(WINDOWS) == 0 {
            moves.window(now, &mut self.window, edit) && now.try_edit(page, edit, MARGIN.1, w, accept)
        } else if !moves.others.is_empty() && moves.rand.below(BORROWED) == 0 {
            moves.borrow(now, edit) && now.try_edit(page, edit, MARGIN.1, w, accept)
        } else if moves.rand.below(MAPS) == 0 {
            change_map(now, &mut moves.rand, &mut self.costs, &mut self.new)
                .is_some_and(|k| map_guess(now, k, &self.new, &mut self.costs) <= MARGIN.2 && now.try_map(k, &self.new, w, accept))
        } else if moves.rand.below(BLOCKS) != 0 {
            moves.parse(&now.c.copies, edit) && now.try_edit(page, edit, MARGIN.0, w, accept)
        } else {
            self.next.clone_from(&now.c);
            change_blocks(&mut self.next, page.data.len(), &mut moves.rand) && self.become_next(accept)
        };
        if done {
            #[cfg(test)]
            assert_eq!(self.now.bits, State::with(self.page, self.now.c.clone(), self.now.held().clone(), &mut self.w).bits);
            self.seen();
        }
    }

    /// The coding `next`, if `accept` takes its bits.
    fn become_next(&mut self, accept: impl Fn(u32) -> bool) -> bool {
        let then = State::with(self.page, self.next.clone(), self.now.held().clone(), &mut self.w);
        let taken = accept(then.bits);
        if taken {
            self.now = then;
            self.now.know_entries(self.page);
        }
        taken
    }

    /// Changes the trees or the block types whatever it costs, and goes on from there: the parse
    /// and the maps take some steps to suit them. All of it is undone if the bits then aren't taken
    /// at the temperature `t`. Returns the steps made.
    fn trial(&mut self, t: f64) -> usize {
        let bound = self.bound(t);
        let before = self.now.clone();
        if !self.change_structure() {
            return 0;
        }
        // the maps first, which matter the most to a new tree
        for _ in 0..TRIAL / 10 {
            let bits = self.now.bits;
            if let Some(k) = change_map(&self.now, &mut self.moves.rand, &mut self.costs, &mut self.new) {
                self.now.try_map(k, &self.new, &mut self.w, |b| b <= bits);
            }
        }
        let over = |now: &State| f64::from(now.bits) - bound;
        let first = over(&self.now);
        let mut s = 0;
        // (one that got rid of little of its cost in the first quarter won't make it)
        while s < TRIAL && (s != TRIAL / 4 || over(&self.now) <= (first * 0.6).max(8.0)) {
            self.step(t / 2.0);
            s += 1;
        }
        self.hold(Reach::None);
        if over(&self.now) > 0.0 {
            self.now = before;
        }
        s
    }

    /// Two trees made one, one parted, a stretch given a block type of its own, or a block gone.
    fn change_structure(&mut self) -> bool {
        let Walk { page, moves: Moves { rand, .. }, now, w, new, next, .. } = self;
        let kind = rand.below(3);
        if kind < 2 {
            let k = usize::from(rand.below(5) == 0);
            let map = if k == 0 { &now.c.literal_map } else { &now.c.distance_map };
            let entries: Vec<usize> = now.entries(k).collect();
            let from = map[entries[rand.below(entries.len())]];
            let of = entries.iter().copied().filter(|&e| map[e] == from);
            new.clear();
            if kind == 0 {
                let to = map[entries[rand.below(entries.len())]];
                new.extend(of.map(|e| (e, to)));
            } else {
                let (half, to) = (rand.next_u64(), empty_tree(map, &entries));
                if to > 250 {
                    return false;
                }
                new.extend(of.enumerate().filter(|(i, _)| half >> (i & 63) & 1 == 1).map(|(_, e)| (e, to as u8)));
            }
            return !new.is_empty() && now.try_map(k, new, w, |_| true);
        }
        next.clone_from(&now.c);
        stretch_of_its_own(next, page.data.len() as u32, rand) && self.become_next(|_| true)
    }
}

/// A block gone, or a stretch of the page given a block type of its own.
fn stretch_of_its_own(c: &mut Coding, end: u32, rand: &mut Rng) -> bool {
    // the literals' as often as the other two
    let which = rand.below(4).saturating_sub(1);
    let (types, blocks) = match which {
        0 => (c.modes.len(), &mut c.literal_blocks),
        1 => (c.command_blocks.iter().map(|b| b.1 as usize + 1).max().unwrap(), &mut c.command_blocks),
        _ => (c.distance_map.len() / 4, &mut c.distance_blocks),
    };
    if blocks.len() > 1 && rand.below(3) == 0 {
        blocks.remove(1 + rand.below(blocks.len() - 1));
        return true;
    }
    let (a, b) = (rand.below(end as usize) as u32, rand.below(end as usize) as u32);
    let (from, to) = (a.min(b), if rand.below(3) == 0 { end } else { a.max(b) });
    if types >= 250 || to - from < end / 50 {
        return false;
    }
    let at = |p: u32| blocks[blocks.partition_point(|x| x.0 <= p) - 1].1;
    let (was, after) = (at(from), at(to.min(end - 1)));
    let mut new: Blocks = blocks.iter().copied().filter(|x| x.0 < from || x.0 > to).collect();
    new.push((from, types as u8));
    if to < end {
        new.push((to, after));
    }
    new.sort_unstable();
    *blocks = new;
    let was = was as usize;
    match which {
        0 => {
            c.modes.push(c.modes[was]);
            c.literal_map.extend_from_within(was * 64..(was + 1) * 64);
        }
        2 => c.distance_map.extend_from_within(was * 4..(was + 1) * 4),
        _ => {}
    }
    true
}
