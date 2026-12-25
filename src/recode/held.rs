//! A code chosen with care, held while the counts of its tree change a little. A search measures
//! its changes by codes it can choose in no time, and those take a few bits more than the ones
//! written, more or fewer as it happens: what a change saves or costs by them is partly chance.
//! Chosen now and then with care (finest) and kept in between, a code is as good as the written
//! one, and the bits of a change by it are those of the change.

use super::codes::Tables;
use super::finest::{Reach, finest, uses};

/// A code: its lengths, the bits of its description and how often that uses each code length
/// symbol. Empty: none.
#[derive(Clone, Debug, Default)]
pub struct Held {
    pub lengths: Vec<u8>,
    said: u32,
    uses: [u32; 18],
    /// the symbols with a code and no use: their lengths make the description shorter
    spare: Vec<u16>,
    /// whether the tree has changed since the code was chosen
    pub stale: bool,
}

/// One for each literal, command and distance tree.
pub type Codes = [Vec<Held>; 3];

/// The most symbols `fit` gives a code to.
const NEW: u32 = 3;
/// The bits it takes the length of a symbol to cost in the description where neither neighbour has
/// the same.
const LENGTH: u32 = 3;

/// The bits of a held code for some counts, and the code made to suit them if that is another.
pub type Fit = (u32, Option<Held>);

impl Held {
    /// The smallest code found for a tree used `counts` times, from this one on.
    pub fn choose(&self, counts: &[u32], reach: Reach, tables: &mut Tables) -> Held {
        let held = || Held { stale: false, ..self.clone() };
        // the few codes for four symbols are all tried by the quick ones
        if counts.iter().filter(|&&n| n > 0).count() <= 4 {
            return Held::default();
        }
        let known = if self.lengths.len() == counts.len() { self.sum(counts) } else { (0, 1, 0) };
        let (most, start) = if known.1 == 0 { (known.0, self.uses) } else { tables.uses(counts) };
        let Some(f) = finest(counts, &start, most, reach) else { return if known.1 == 0 { held() } else { Held::default() } };
        let symbols: u32 = counts.iter().zip(&f.lengths).map(|(&n, &l)| n * u32::from(l)).sum();
        Held { said: f.bits - symbols, uses: uses(&f.steps), spare: spare(counts, &f.lengths), lengths: f.lengths, stale: false }
    }

    /// The bits of the code for these counts, how many symbols in use it has no code for, and how
    /// many codes it has for symbols that aren't.
    #[cfg_attr(coverage_nightly, coverage(off))]
    fn sum(&self, counts: &[u32]) -> (u32, u32, u32) {
        let (mut sum, mut missing, mut idle) = (self.said, 0, 0);
        for (&n, &l) in counts.iter().zip(&self.lengths) {
            sum += n * u32::from(l);
            missing += u32::from(l == 0 && n > 0);
            idle += u32::from(l > 0 && n == 0);
        }
        (sum, missing, idle)
    }

    /// The bits of the code for these counts, and the code made to suit them if that is another: a
    /// symbol new in use gets a code beside another's, and one no longer in use gives its place
    /// away. None if there is no code, or it is too far off.
    pub fn fit(&self, counts: &[u32], tables: &mut Tables) -> Option<Fit> {
        if self.lengths.len() != counts.len() {
            return None;
        }
        let (sum, missing, idle) = self.sum(counts);
        if missing == 0 && idle as usize <= self.spare.len() || missing > NEW {
            return (missing == 0).then_some((sum, None));
        }
        let mut lengths = self.lengths.clone();
        for s in 0..counts.len() {
            let l = lengths[s];
            if counts[s] == 0 && l > 1 && !self.spare.contains(&(s as u16)) {
                // the most used of its length takes both places
                let most = counts.iter().zip(&lengths).fold(0, |most, (&n, &x)| most.max(if x == l { n } else { 0 }));
                if most > 0
                    && let Some(x) = counts.iter().zip(&lengths).position(|(&n, &x)| n == most && x == l)
                {
                    (lengths[s], lengths[x]) = (0, l - 1);
                }
            }
        }
        for s in (0..counts.len()).filter(|&s| counts[s] > 0 && self.lengths[s] == 0) {
            // beside the least used symbol of some length: both one longer
            let mut least = [(u32::MAX, 0, 0); 16];
            for (x, &l) in lengths.iter().enumerate().filter(|x| *x.1 > 0) {
                least[l as usize] = least[l as usize].min((counts[x], x.abs_diff(s), x));
            }
            let near = |l: u8| s > 0 && lengths[s - 1] == l || lengths.get(s + 1) == Some(&l);
            let cost = |l: u8| least[l as usize - 1].0 + counts[s] * u32::from(l) + if near(l) { 0 } else { LENGTH };
            let l = (2..=15u8).filter(|&l| least[l as usize - 1].0 != u32::MAX).min_by_key(|&l| cost(l))?;
            lengths[least[l as usize - 1].2] = l;
            lengths[s] = l;
        }
        let said = tables.said(&lengths);
        let bits = said + counts.iter().zip(&lengths).map(|(&n, &l)| n * u32::from(l)).sum::<u32>();
        if missing == 0 && bits >= sum {
            return Some((sum, None));
        }
        Some((bits, Some(Held { spare: spare(counts, &lengths), lengths, said, uses: self.uses, stale: true })))
    }
}

fn spare(counts: &[u32], lengths: &[u8]) -> Vec<u16> {
    (0..counts.len()).filter(|&s| counts[s] == 0 && lengths[s] > 0).map(|s| s as u16).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rng::Rng;

    /// A held code stays complete, has a code for every symbol in use, and takes the bits it says.
    #[test]
    fn a_held_code_follows_its_counts() {
        let mut rand = Rng::new(5);
        let mut tables = Tables::default();
        let mut counts: Vec<u32> =
            (0..256).map(|_| if rand.below(3) == 0 { 1 + rand.below(40) as u32 / (1 + rand.below(9) as u32) } else { 0 }).collect();
        let mut held = Held::default().choose(&counts, Reach::One, &mut tables);
        let mut fitted = 0;
        for _ in 0..2_000 {
            let s = rand.below(256);
            counts[s] = if rand.below(2) == 0 { counts[s] + 1 } else { counts[s].saturating_sub(1) };
            let Some((bits, new)) = held.fit(&counts, &mut tables) else { panic!("one symbol more or less") };
            if let Some(new) = new {
                held = new;
                fitted += 1;
            }
            let symbols: u32 = counts.iter().zip(&held.lengths).map(|(&n, &l)| n * u32::from(l)).sum();
            assert_eq!(bits, symbols + tables.said(&held.lengths));
            assert!(counts.iter().zip(&held.lengths).all(|(&n, &l)| n == 0 || l > 0));
            assert_eq!(held.lengths.iter().filter(|&&l| l > 0).map(|&l| 1u32 << (15 - l)).sum::<u32>(), 1 << 15);
        }
        assert!(fitted > 50);
        let (bits, _) = held.fit(&counts, &mut tables).unwrap();
        let again = held.choose(&counts, Reach::None, &mut tables);
        assert!(again.fit(&counts, &mut tables).unwrap().0 <= bits);
    }
}
