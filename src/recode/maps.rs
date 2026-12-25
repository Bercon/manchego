//! Context maps: the bits one takes, and the smallest of those that say the same.

use super::codes::{Care, Tables};
use crate::rng::Rng;

/// The number of clusters a context map names.
pub fn clusters(map: &[u8]) -> usize {
    map.iter().max().map_or(1, |&x| x as usize + 1)
}

/// A context map's symbols: runs of zeros up to 2^most long as one symbol with extra bits.
pub fn map_symbols(map: &[u8], most: u32) -> Vec<(usize, u32, u32)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < map.len() {
        if map[i] != 0 {
            out.push((map[i] as usize + most as usize, 0, 0));
            i += 1;
            continue;
        }
        let mut n = 1u32;
        while i + (n as usize) < map.len() && map[i + n as usize] == 0 {
            n += 1;
        }
        i += n as usize;
        while n > 0 {
            if most == 0 {
                out.push((0, 0, 0));
                n -= 1;
            } else {
                let k = n.ilog2().min(most);
                let run = n.min((2 << k) - 1);
                out.push((k as usize, run - (1 << k), k));
                n -= run;
            }
        }
    }
    out
}

pub fn move_to_front(map: &[u8]) -> Vec<u8> {
    let mut order: [u8; 256] = std::array::from_fn(|k| k as u8);
    map.iter()
        .map(|&v| {
            let k = order.iter().position(|&x| x == v).unwrap();
            order[..=k].rotate_right(1);
            k as u8
        })
        .collect()
}

/// A context map's bits over its quickly chosen code's least for its form to be measured with care.
const FORMS: u32 = 20;

/// The bits of a map (after move-to-front, if it is) besides its symbols' code, and their counts.
fn form(map: &[u8], trees: usize, most: u32) -> (u32, Vec<u32>) {
    let mut counts = vec![0u32; trees + most as usize];
    let mut rest = 2 + if most > 0 { 4 } else { 0 };
    for (s, _, extra) in map_symbols(map, most) {
        counts[s] += 1;
        rest += extra;
    }
    (rest, counts)
}

/// A way to send a context map: its bits, all but the code's, and the counts that is for.
struct Way {
    bits: u32,
    front: bool,
    most: u32,
    rest: u32,
    counts: Vec<u32>,
}

/// The ways to send a context map of `trees` clusters, in bits of the quick codes.
fn ways(tables: &mut Tables, map: &[u8], trees: usize) -> Vec<Way> {
    let mtf = move_to_front(map);
    let mut ways = Vec::new();
    for (front, m) in [(true, mtf.as_slice()), (false, map)] {
        let longest = m.split(|&v| v != 0).map(<[u8]>::len).max().unwrap_or(0) as u32;
        for most in 0..=if longest == 0 { 0 } else { longest.ilog2() } {
            let (rest, counts) = form(m, trees, most);
            ways.push(Way { bits: rest + tables.bits(&counts, counts.len(), Care::Quick), front, most, rest, counts });
        }
    }
    ways
}

/// Those of the ways that better codes may make the smallest.
fn near(ways: &[Way]) -> impl Iterator<Item = &Way> {
    let least = ways.iter().map(|w| w.bits).min().unwrap();
    ways.iter().filter(move |w| w.bits <= least + FORMS)
}

/// How a context map of `trees` clusters is sent: the bits, whether move-to-front, the zero runs.
pub fn map_form(tables: &mut Tables, map: &[u8], trees: usize, care: Care) -> (u32, bool, u32) {
    let ways = ways(tables, map, trees);
    // (the first of the least)
    let least = if care == Care::Quick {
        ways.iter().map(|w| (w.bits, w.front, w.most)).min_by_key(|w| w.0)
    } else {
        near(&ways).map(|w| (w.rest + tables.bits(&w.counts, w.counts.len(), care), w.front, w.most)).min_by_key(|w| w.0)
    };
    least.unwrap()
}

/// Chooses the best codes `map_form` needs for these maps, all at once.
fn know_forms<'a>(tables: &mut Tables, maps: impl Iterator<Item = &'a [u8]>, trees: usize) {
    let all: Vec<Vec<Way>> = maps.map(|map| ways(tables, map, trees)).collect();
    tables.know(all.iter().flat_map(|w| near(w)).map(|w| (&w.counts[..], w.counts.len())));
}

/// The changes `tidy` tries, and its temperature in bits from the first to the last.
const TRIES: usize = 20_000;
const HEAT: (f64, f64) = (3.0, 0.3);

/// A map that is sent in fewer bits and says the same: entries no symbol goes through (not `used`)
/// may name any tree, and the trees may have any numbers (`trees`: the coding's tree of each).
pub fn tidy(tables: &mut Tables, map: &mut Vec<u8>, trees: &mut Vec<u8>, used: &[bool]) {
    let many = trees.len();
    if many < 2 {
        return;
    }
    // the stretches of free entries
    let mut free: Vec<(usize, usize)> = Vec::new();
    for (k, _) in used[..map.len()].iter().enumerate().filter(|x| !x.1) {
        match free.last_mut() {
            Some(f) if f.1 == k => f.1 = k + 1,
            _ => free.push((k, k + 1)),
        }
    }
    let mut rand = Rng::new(0x7a);
    let (least, mut front, mut most) = map_form(tables, map, many, Care::Quick);
    // the map now and its bits, the trees in the order of their numbers
    let (mut now, mut bits, mut order) = (map.clone(), least, trees.clone());
    // the smallest by the quick codes, to be measured with the best ones
    let mut few: Vec<(u32, Vec<u8>, Vec<u8>)> = Vec::new();
    for t in 0..TRIES {
        let mut next = now.clone();
        let (mut f, mut m, mut swapped) = (front, most, None);
        match rand.below(8) {
            0 => {
                f = rand.below(2) == 0;
                m = rand.below(7) as u32;
            }
            1 | 2 => {
                let (a, b) = (rand.below(many), rand.below(many));
                next.iter_mut().for_each(|v| {
                    *v = if *v as usize == a {
                        b as u8
                    } else if *v as usize == b {
                        a as u8
                    } else {
                        *v
                    }
                });
                swapped = Some((a, b));
            }
            x if !free.is_empty() => {
                // up to somewhere in it as before the stretch, then as after it; or another tree
                let (a, b) = free[rand.below(free.len())];
                let left = if a > 0 { next[a - 1] } else { next[b % next.len()] };
                let right = if b < next.len() { next[b] } else { left };
                let cut = a + rand.below(b - a + 1);
                next[a..cut].fill(left);
                next[cut..b].fill(right);
                if x == 3 {
                    next[cut.min(b - 1)..b].fill(rand.below(many) as u8);
                }
            }
            _ => continue,
        }
        let (rest, counts) = if f { form(&move_to_front(&next), many, m) } else { form(&next, many, m) };
        let then = rest + tables.bits(&counts, counts.len(), Care::Quick);
        let heat = HEAT.0 * (HEAT.1 / HEAT.0).powf(t as f64 / TRIES as f64);
        if f64::from(then) > f64::from(bits) - heat * rand.f64().max(1e-300).ln() {
            continue;
        }
        (now, bits, front, most) = (next, then, f, m);
        if let Some((a, b)) = swapped {
            order.swap(a, b);
        }
        if (few.len() < CLOSE || bits < few.last().unwrap().0) && few.iter().all(|x| x.1 != now) {
            few.push((bits, now.clone(), order.clone()));
            few.sort_by_key(|x| x.0);
            few.truncate(CLOSE);
        }
    }
    know_forms(tables, few.iter().map(|x| &x.1[..]).chain([&map[..]]), many);
    let mut best = (map_form(tables, map, many, Care::Best).0, map.clone(), trees.clone());
    for (_, map, order) in few {
        let bits = map_form(tables, &map, many, Care::Best).0;
        if bits < best.0 {
            best = (bits, map, order);
        }
    }
    (*map, *trees) = (best.1, best.2);
}

/// How many of the smallest maps by the quick codes `tidy` measures with the best.
const CLOSE: usize = 6;

#[cfg(test)]
mod tests {
    use super::*;

    /// Every entry in use keeps its tree, in no more bits.
    #[test]
    fn a_tidy_map_says_the_same() {
        let mut rand = Rng::new(3);
        for entries in [4, 64, 192] {
            for many in [2, 5, 9] {
                let mut map: Vec<u8> = (0..entries).map(|k| if k < many { k as u8 } else { rand.below(many) as u8 }).collect();
                let used: Vec<bool> = (0..entries).map(|_| rand.below(3) > 0).collect();
                let mut trees: Vec<u8> = (0..many as u8).collect();
                let was = map.clone();
                let mut tables = Tables::default();
                let bits = map_form(&mut tables, &map, many, Care::Best).0;
                tidy(&mut tables, &mut map, &mut trees, &used);
                assert!(map_form(&mut tables, &map, many, Care::Best).0 <= bits);
                for k in (0..entries).filter(|&k| used[k]) {
                    assert_eq!(trees[map[k] as usize], was[k]);
                }
            }
        }
    }
}
