//! A coding with its symbols counted, so that a change of the parse costs only what it touches.

use super::codes::{MAX, Tables};
use super::finest::Reach;
use super::held::{Codes, Fit, Held};
use super::maps::{clusters, map_form};
use super::parse::{Offers, View, Window};
use super::symbols::{COPY, FIRST_RING, INSERT, context_at, copy_code, distance_alphabet, distance_context, insert_code, turned};
use super::tally::{HEADER, Histogram, MARKS, Seen, Split, map_key, number_bits, sent_map, split_bits};
use super::{Care, Coding, Copy, Page};

/// The copies `from..to` of a parse made way for `new`.
#[derive(Clone, Debug, Default)]
pub struct Edit {
    pub from: usize,
    pub to: usize,
    pub new: Vec<Copy>,
}

/// One use of a symbol more or less.
#[derive(Clone, Copy, Debug)]
pub struct Use {
    pub kind: u8,
    pub tree: u8,
    /// the block it is in, by place in the coding's list
    block: u16,
    pub symbol: u16,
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
    pub literal_tree: Vec<u8>,
    pub command_block: Vec<u16>,
    pub distance_block: Vec<u16>,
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
        Places {
            literal_block,
            literal_entry,
            literal_tree,
            command_block: block_at(&c.command_blocks),
            distance_block: block_at(&c.distance_blocks),
        }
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

/// The code lengths of a coding's trees: literals, commands, distances.
pub type Lengths = [Vec<Vec<u8>>; 3];
/// The counts of their symbols.
pub type Trees = [Vec<Histogram>; 3];

/// The quick codes' lengths of the trees.
pub fn lengths(trees: &Trees, w: &mut Work) -> Lengths {
    let mut kind = 0;
    trees.each_ref().map(|trees| {
        kind += 1;
        trees.iter().map(|h| Tables::lengths_of(&h.counts, w.quick(h, kind - 1).1)).collect()
    })
}

/// What a change is worked out in.
#[derive(Default)]
pub struct Work {
    uses: Vec<Use>,
    rings: Vec<[u32; 4]>,
    touched: Vec<(u8, u8)>,
    /// per tree how its held code fitted when it was last measured, if it was measured by that code
    fits: [Vec<Option<Fit>>; 3],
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
fn command_uses(
    places: &impl Blocked,
    c: &Coding,
    x: &Copy,
    pos: u32,
    ring: &[u32; 4],
    more: bool,
    mut each: impl FnMut(Use),
    extra: &mut i32,
) -> [u32; 4] {
    let sign = if more { 1 } else { -1 };
    let insert = insert_code(x.at - pos);
    let said = x.said();
    let copy = copy_code(said);
    let (s, distance) = x.symbols(c, ring, insert, copy);
    *extra += sign * (INSERT[insert].1 + COPY[copy].1) as i32;
    let block = places.command_block(pos);
    each(Use { kind: 1, tree: c.command_blocks[block as usize].1, block, symbol: s as u16, entry: 0, more });
    if let Some((d, _, bits)) = distance {
        *extra += sign * bits as i32;
        let block = places.distance_block(x.at);
        let entry = c.distance_blocks[block as usize].1 as usize * 4 + distance_context(said);
        each(Use { kind: 2, tree: c.distance_map[entry], block, symbol: d as u16, entry: entry as u16, more });
    }
    turned(ring, x.distance)
}

fn literal_uses(places: &Places, data: &[u8], from: u32, to: u32, more: bool, uses: &mut Vec<Use>) {
    for p in from as usize..to as usize {
        uses.push(Use {
            kind: 0,
            tree: places.literal_tree[p],
            block: places.literal_block[p],
            symbol: u16::from(data[p]),
            entry: places.literal_entry[p],
            more,
        });
    }
}

/// The insert-only command at the end of the page of `c`, `end` bytes long.
fn tail(c: &Coding, end: u32) -> Tail {
    let pos = c.copies.last().map_or(0, Copy::end);
    (pos < end).then(|| (c.command_blocks[block_at(&c.command_blocks, pos) as usize].1, insert_code(end - pos)))
}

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
        self.extra = self.extra.wrapping_add_signed(extra);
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

    /// The insert-only command at the end more or less; its symbol is left to `measure_tree`.
    pub fn tail(&mut self, c: &Coding, end: u32, more: bool) {
        if let Some((_, insert)) = tail(c, end) {
            let (one, extra) = if more { (1, INSERT[insert].1) } else { (u32::MAX, INSERT[insert].1.wrapping_neg()) };
            self.extra = self.extra.wrapping_add(extra);
            let b = &mut self.in_block[1][block_at(&c.command_blocks, c.copies.last().map_or(0, Copy::end)) as usize];
            *b = b.wrapping_add(one);
        }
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
    /// `c` counted, without its code lengths: enough for its bits.
    pub fn counted(page: &Page, c: Coding, w: &mut Work) -> State {
        let places = Places::new(page, &c);
        State::placed(page, c, places, Codes::default(), w)
    }

    /// `c` counted, ready to be changed.
    pub fn new(page: &Page, c: Coding, w: &mut Work) -> State {
        State::with(page, c, Codes::default(), w)
    }

    /// `new`, with the codes held for a coding like it.
    pub fn with(page: &Page, c: Coding, held: Codes, w: &mut Work) -> State {
        let places = Places::new(page, &c);
        let mut s = State::placed(page, c, places, held, w);
        for kind in 0..3 {
            s.lengths[kind].resize(s.n.trees[kind].len(), Vec::new());
            for t in 0..s.n.trees[kind].len() {
                s.keep_lengths(kind, t, w);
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
                    self.keep_lengths(kind, t, w);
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
        let map =
            |c: &mut Coding, e: usize, t: u8| std::mem::replace(if k == 0 { &mut c.literal_map[e] } else { &mut c.distance_map[e] }, t);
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
                self.keep_lengths(kind, t as usize, w);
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

    /// `counted`, with the counts known.
    pub fn known(page: &Page, c: Coding, n: Counts, w: &mut Work) -> State {
        let places = Places::new(page, &c);
        let mut rings = Vec::with_capacity(c.copies.len() + 1);
        rings.push(FIRST_RING);
        for (k, x) in c.copies.iter().enumerate() {
            rings.push(turned(&rings[k], x.distance));
        }
        State::measured(c, n, Codes::default(), places, rings, page.data.len() as u32, w)
    }

    /// `counted`, with the places known.
    pub fn placed(page: &Page, c: Coding, places: Places, held: Codes, w: &mut Work) -> State {
        let n = page.data.len();
        let alphabet = distance_alphabet(c.postfix, c.direct);
        let sizes = [(clusters(&c.literal_map), 256), (c.command_types(), MAX), (clusters(&c.distance_map), alphabet)];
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

    /// The coding, its bits and its symbols' counts.
    pub fn parts(self) -> (Coding, u32, Counts) {
        (self.c, self.bits, self.n)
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
        let (bits, fit) = self.with_tail(kind, t, tail, |h, held| match held.fit(&h.counts, &mut w.tables) {
            Some((bits, None)) => (bits, Some((bits, None))),
            fit => {
                let quick = w.quick(h, kind).0;
                fit.filter(|x| x.0 <= quick).map_or((quick, None), |x| (x.0, Some(x)))
            }
        });
        let fits = &mut w.fits[kind];
        if fits.len() <= t {
            fits.resize_with(t + 1, || None);
        }
        fits[t] = fit;
        bits
    }

    /// The lengths of the code a tree was measured by just now, and that code held.
    fn keep_lengths(&mut self, kind: usize, t: usize, w: &mut Work) {
        let fit = w.fits[kind][t].take();
        let (h, held) = (&self.n.trees[kind][t], &mut self.held[kind][t]);
        held.stale = true;
        let Some((_, new)) = fit else {
            self.lengths[kind][t] = Tables::lengths_of(&h.counts, w.quick(h, kind).1);
            return;
        };
        if let Some(new) = new {
            *held = new;
        }
        self.lengths[kind][t].clone_from(&held.lengths);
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
        let (map, per, kind) = (self.c.map(k), [64, 4][k], 2 * k);
        let split = self.split(kind);
        let used: Vec<bool> =
            split.types.iter().flat_map(|&t| self.n.in_entry[k][t as usize * per..(t as usize + 1) * per].iter().map(|&n| n > 0)).collect();
        let mut out = Vec::new();
        sent_map(map, &split.types, per, &used, &mut self.used[k], &mut out);
        let trees = self.used[k].len();
        self.map_bits[k] = number_bits(trees)
            + if trees > 1 {
                w.seen.get(map_key(&out, trees, Care::Quick), || map_form(&mut w.tables, &out, trees, Care::Quick).0)
            } else {
                0
            };
    }

    fn total(&self) -> u32 {
        let trees = |kind: usize, used: &[u8]| -> u32 { used.iter().map(|&t| self.tree_bits[kind][t as usize]).sum() };
        // the command types in use: their trees go by the split
        let commands: u32 = if self.n.in_block[1].len() == 1 {
            self.tree_bits[1][self.c.command_blocks[0].1 as usize]
        } else {
            self.split(1).types.iter().map(|&t| self.tree_bits[1][t as usize]).sum()
        };
        let types = if self.n.in_block[0].len() == 1 { 1 } else { self.split(0).types.len() as u32 };
        HEADER
            + self.n.extra
            + self.split_bits.iter().sum::<u32>()
            + 2
            + 4
            + 2 * types
            + self.map_bits.iter().sum::<u32>()
            + trees(0, &self.used[0])
            + commands
            + trees(2, &self.used[1])
    }

    /// The window of the page from the end of copy `from - 1` to the start of copy `to` parsed
    /// again (`Window::parse`) at the code lengths now.
    #[expect(clippy::too_many_arguments)]
    pub fn parse_again(
        &self,
        page: &Page,
        from: usize,
        to: usize,
        noise: (u32, u64),
        offers: &mut impl Offers,
        w: &mut Window,
        e: &mut Edit,
    ) {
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
        // a map is sent otherwise only if an entry came into use, by one symbol or several, or went out of it
        for (k, kind) in [(0, 0), (1, 2)] {
            let came = |entry: u16| w.uses.iter().filter(|u| u.more && u.kind == kind as u8 && u.entry == entry).count();
            let changed = |u: &Use| {
                let n = self.n.in_entry[k][u.entry as usize] as usize;
                n <= 1 || n <= w.uses.len() && n <= came(u.entry)
            };
            let turned = self.n.in_block[kind].len() > 1 || w.uses.iter().any(|u| u.kind == kind as u8 && changed(u));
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
                self.keep_lengths(kind as usize, t as usize, w);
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

#[cfg(test)]
mod tests {
    use super::*;

    /// An edit that brings an entry of the literals' map into use by several symbols at once, and its cluster with it.
    #[test]
    fn an_entry_used_several_times_at_once_is_counted() {
        // (by the byte before: the second copy's literals are the only ones after a b, three of them, and an
        // edit of it alone changes no other entry that is used less than twice)
        let page = Page::new(b"aababababaa");
        let mut c = Coding::plain();
        c.modes[0] = 0;
        let copy = |at, len| Copy { at, len, distance: 2, ..Copy::default() };
        c.copies = vec![copy(3, 2), copy(5, 5)];
        c.literal_map[usize::from(b'b' & 63)] = 1;
        let mut w = Work::default();
        let mut now = State::new(&page, c, &mut w);
        for new in [vec![], vec![copy(5, 5)]] {
            let edit = Edit { from: 1, to: now.c.copies.len(), new };
            assert!(now.try_edit(&page, &edit, i32::MAX, &mut w, |_| true));
            let fresh = State::new(&page, now.c.clone(), &mut w);
            assert_eq!(fresh.used[0].len(), 3 - now.c.copies.len());
            assert_eq!((now.bits, now.map_bits, &now.used), (fresh.bits, fresh.map_bits, &fresh.used));
        }
    }
}
