//! The several ways a command may say the same copy (`Copy::name`), chosen for the smallest codes: a
//! distance that more than one symbol names, and the last distance as symbol 0 instead of by the
//! command.

use super::codes::Care;
use super::symbols::{FAR, FIRST_RING, copy_code, distance_context, insert_code, turned};
use super::{Coding, Copy, Meter, Page};
use std::collections::BTreeMap;

/// A copy's command as said.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Way {
    /// `Copy::name`
    pub name: u8,
    command: u16,
    /// the symbol and its extra bits; None if the command says that it is the last one
    distance: Option<(u16, u32)>,
}

/// How a copy may be said, and the codes that takes.
struct Told {
    ways: Vec<Way>,
    /// the way now
    now: usize,
    /// the block types of the command and the distance, and the distance's context
    command_type: u8,
    distance_type: u8,
    context: u8,
}

impl Told {
    fn way(&self) -> &Way {
        &self.ways[self.now]
    }
}

/// The names that make a difference to a copy that starts its command `insert` bytes before it, each
/// with what it says: the first is no name.
pub fn ways(c: &Coding, x: &Copy, ring: &[u32; 4], insert: u32) -> Vec<Way> {
    let mut out: Vec<Way> = Vec::new();
    for name in 0..=if x.distance == 0 { 0 } else { FAR } {
        let (command, distance) = Copy { name, ..*x }.symbols(c, ring, insert_code(insert), copy_code(x.said()));
        let way = Way { name, command: command as u16, distance: distance.map(|d| (d.0 as u16, d.2)) };
        if out.iter().all(|o| (o.command, o.distance) != (way.command, way.distance)) {
            out.push(way);
        }
    }
    out
}

/// The type at a place of the page.
fn type_at(blocks: &[(u32, u8)], p: u32) -> u8 {
    blocks[blocks.partition_point(|b| b.0 <= p) - 1].1
}

/// The copies of `c`, said as they are.
fn told(c: &Coding) -> Vec<Told> {
    let (mut ring, mut pos) = (FIRST_RING, 0);
    let one = |x: &Copy| {
        let ways = ways(c, x, &ring, x.at - pos);
        let (command, distance) = x.symbols(c, &ring, insert_code(x.at - pos), copy_code(x.said()));
        let says = |w: &Way| w.command == command as u16 && w.distance.map(|d| d.0) == distance.map(|d| d.0 as u16);
        let t = Told {
            now: ways.iter().position(says).unwrap(),
            ways,
            command_type: type_at(&c.command_blocks, pos),
            distance_type: type_at(&c.distance_blocks, x.at),
            context: distance_context(x.said()) as u8,
        };
        ring = turned(&ring, x.distance);
        pos = x.end();
        t
    };
    c.copies.iter().map(one).collect()
}

/// The bits a symbol new in use adds to a code's description, about, and one no longer in use takes
/// off it.
const DESCRIBED: i32 = 4;

/// The changes of the ways worth measuring, by what their symbols cost at these code lengths (per
/// command type, per distance cluster) the best first: each a list of (copy, way).
fn changes(c: &Coding, told: &[Told], commands: &[Vec<u8>], distances: &[Vec<u8>], most: usize) -> Vec<Vec<(usize, usize)>> {
    let lengths = |t: &Told, w: &Way| {
        let cluster = c.distance_map[usize::from(t.distance_type) * 4 + usize::from(t.context)];
        let command = (0, t.command_type, w.command, commands[usize::from(t.command_type)][usize::from(w.command)]);
        [Some(command), w.distance.map(|d| (1, cluster, d.0, distances[usize::from(cluster)][usize::from(d.0)]))]
    };
    let cost = |t: &Told, w: &Way| -> i32 {
        let symbols: i32 = lengths(t, w).iter().flatten().map(|x| if x.3 == 0 { 8 } else { i32::from(x.3) }).sum();
        symbols + w.distance.map_or(0, |d| d.1 as i32)
    };
    // how often each symbol is used, by any copy
    let mut uses: BTreeMap<(u8, u8, u16), i32> = BTreeMap::new();
    for t in told {
        for x in lengths(t, t.way()).into_iter().flatten() {
            *uses.entry((x.0, x.1, x.2)).or_default() += 1;
        }
    }
    // one copy's; those of all copies that say the same thing the same way; all that one symbol says,
    // each as it costs least without it
    let mut all: Vec<Vec<(usize, usize)>> = Vec::new();
    let mut alike: BTreeMap<_, Vec<(usize, usize)>> = BTreeMap::new();
    let mut without: BTreeMap<(u8, u8, u16), Vec<(usize, usize)>> = BTreeMap::new();
    for (i, t) in told.iter().enumerate() {
        let now = lengths(t, t.way()).map(|x| x.map(|x| (x.0, x.1, x.2)));
        let others = || (0..t.ways.len()).filter(|&k| k != t.now);
        for k in others() {
            all.push(vec![(i, k)]);
            let to = lengths(t, &t.ways[k]).map(|x| x.map(|x| (x.0, x.1, x.2)));
            alike.entry((now, to)).or_default().push((i, k));
        }
        for symbol in now.into_iter().flatten() {
            let has = |k: usize| lengths(t, &t.ways[k]).iter().flatten().any(|x| (x.0, x.1, x.2) == symbol);
            if let Some(k) = others().filter(|&k| !has(k)).min_by_key(|&k| cost(t, &t.ways[k])) {
                without.entry(symbol).or_default().push((i, k));
            }
        }
    }
    all.extend(alike.into_values().chain(without.into_values()).filter(|x| x.len() > 1));
    let guess = |change: &[(usize, usize)]| -> i32 {
        let mut turned: BTreeMap<(u8, u8, u16), i32> = BTreeMap::new();
        let mut sum = 0;
        for &(i, k) in change {
            let t = &told[i];
            sum += cost(t, &t.ways[k]) - cost(t, t.way());
            for (w, by) in [(t.way(), -1), (&t.ways[k], 1)] {
                for x in lengths(t, w).into_iter().flatten() {
                    *turned.entry((x.0, x.1, x.2)).or_default() += by;
                }
            }
        }
        for (symbol, by) in turned {
            let was = uses.get(&symbol).copied().unwrap_or(0);
            sum += DESCRIBED * (i32::from(was == 0 && by > 0) - i32::from(was > 0 && was + by == 0));
        }
        sum
    };
    let mut all: Vec<(i32, Vec<(usize, usize)>)> = all.into_iter().map(|x| (guess(&x), x)).collect();
    all.sort();
    all.dedup();
    all.truncate(most);
    all.into_iter().map(|x| x.1).collect()
}

/// The changes measured before the best is made.
const MEASURED: usize = 32;

/// Says the copies of `c` in other ways as long as that makes its stream smaller, the best of the
/// likeliest changes at a time. They are measured in codes chosen closely, and what they come to in
/// those of `m`: no coding gets bigger by them.
pub fn settle(page: &Page, c: &mut Coding, m: &mut Meter) {
    let mut close = Meter::with(Care::Close);
    let mut used = Vec::new();
    let mut bits = close.told_bits(page, c, &mut used).unwrap();
    let mut met = vec![c.clone()];
    loop {
        let now = met.last().unwrap();
        let told = told(now);
        let [commands, distances] = close.told_lengths();
        let mut best = None;
        for change in changes(now, &told, &commands, &distances, MEASURED) {
            let mut then = now.clone();
            change.iter().for_each(|&(i, k)| then.copies[i].name = told[i].ways[k].name);
            if let Some(b) = close.told_bits(page, &then, &mut used)
                && b < bits
            {
                (bits, best) = (b, Some(then));
            }
        }
        let Some(then) = best else { break };
        close.told_bits(page, &then, &mut used);
        met.push(then);
    }
    // the last few are the smallest, or as good as
    let last = met.len().saturating_sub(LAST).max(1);
    met.drain(1..last);
    m.know_told(page, &met);
    // (the first of the least: the coding as it was, if none is smaller)
    *c = met.into_iter().min_by_key(|x| m.told_bits(page, x, &mut used)).unwrap();
}

/// The last codings met that are measured by the best codes, besides the first.
const LAST: usize = 4;
