//! Merging walks: a child state that takes each part (state::Part) two or more parent states
//! differ in from one of them (`--resume FILE --merge SPEC`, docs/FUTURE.md "Recombining walks").
//!
//! With the heat rule, a part comes from the parent whose own bytes for it are the cheapest in
//! its own heat map (heat::heat, the bits Brotli's parse spends per byte): a parent's bytes for a
//! part are those its page changes in when it takes that part from a parent that differs there.
//! The random rule takes each part from a parent at random, the plain recombination to compare
//! with. The child starts from the first parent, so a part none of the others differ in is its.

use crate::compress::Mode;
use crate::rng::Rng;
use crate::search::state::{Part, SearchState};
use crate::search::PageCost;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Rule {
    Heat,
    Random,
}

impl Rule {
    pub fn parse(s: &str) -> Option<Rule> {
        match s {
            "heat" => Some(Rule::Heat),
            "random" => Some(Rule::Random),
            _ => None,
        }
    }
}

/// A merge's outcome: the child, and per parent the parts taken from it (the first parent's
/// count includes the parts it kept by default).
pub struct Merged {
    pub child: SearchState,
    pub taken: Vec<usize>,
    pub parts: usize,
}

/// The parent's bits over the bytes of its page that `other` (the parent with a part changed)
/// differs in: the changed bytes when the lengths are equal, the changed range otherwise. None
/// when the part doesn't show in the page.
fn region_bits(page: &[u8], bits: &[f32], other: &[u8]) -> Option<f64> {
    let pre = page.iter().zip(other).take_while(|(a, b)| a == b).count();
    if pre == page.len() && pre == other.len() {
        return None;
    }
    let max_suf = page.len().min(other.len()) - pre;
    let suf = page.iter().rev().zip(other.iter().rev()).take(max_suf).take_while(|(a, b)| a == b).count();
    let (lo, hi) = (pre, page.len() - suf);
    let b = |i: usize| bits.get(i).copied().unwrap_or(0.0) as f64;
    Some(if page.len() == other.len() {
        (lo..hi).filter(|&i| page[i] != other[i]).map(b).sum()
    } else if hi > lo {
        (lo..hi).map(b).sum()
    } else {
        // a pure insertion into this parent's page: the bytes on each side
        (lo.saturating_sub(2)..(lo + 2).min(page.len())).map(b).sum()
    })
}

/// The child of `parents` (states of one search) by `rule`.
pub fn merge(parents: &[SearchState], cost: &PageCost, rule: Rule, seed: u64) -> Merged {
    let key = |p: &Part| format!("{p:?}");
    // per parent: the parts it differs from every other parent in
    let n = parents.len();
    let mut diff = vec![vec![Vec::<String>::new(); n]; n];
    let mut parts: Vec<Part> = Vec::new();
    for i in 0..n {
        for j in 0..n {
            if i != j {
                for p in parents[i].differences(&parents[j]) {
                    let k = key(&p);
                    if !parts.iter().any(|q| key(q) == k) {
                        parts.push(p);
                    }
                    diff[i][j].push(k);
                }
            }
        }
    }
    let pages: Vec<Vec<u8>> = parents.iter().map(|s| cost.page(&mut s.clone())).collect();
    let bits: Vec<Vec<f32>> = match rule {
        Rule::Heat => pages.iter().map(|p| crate::heat::heat(p, Mode::Generic).bits).collect(),
        Rule::Random => Vec::new(),
    };
    let mut rand = Rng::new(seed ^ 0x6d65_7267_6521);
    let mut child = parents[0].clone();
    let mut taken = vec![0; n];
    for p in &parts {
        let k = key(p);
        let from = match rule {
            Rule::Random => rand.below(n),
            Rule::Heat => {
                // each parent's bits for its own version of the part
                let score = |i: usize| -> Option<f64> {
                    let j = (0..n).find(|&j| j != i && diff[i][j].contains(&k))?;
                    let mut s = parents[i].clone();
                    s.adopt(&parents[j], p);
                    region_bits(&pages[i], &bits[i], &cost.page(&mut s))
                };
                let scores: Vec<Option<f64>> = (0..n).map(score).collect();
                (0..n).filter(|&i| scores[i].is_some()).min_by(|&a, &b| scores[a].partial_cmp(&scores[b]).unwrap()).unwrap_or(0)
            }
        };
        taken[from] += 1;
        if from != 0 && diff[0][from].contains(&k) {
            child.adopt(&parents[from], p);
        }
    }
    child.page_key = None;
    child.page = None;
    Merged { child, taken, parts: parts.len() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn region_bits_counts_the_changed_bytes() {
        let bits = [1.0, 2.0, 3.0, 4.0, 5.0];
        assert_eq!(region_bits(b"abcde", &bits, b"abcde"), None);
        // the same length: only the bytes that differ
        assert_eq!(region_bits(b"abcde", &bits, b"aXcYe"), Some(6.0));
        // another length: the changed range
        assert_eq!(region_bits(b"abcde", &bits, b"abXe"), Some(7.0));
        // an insertion: the bytes on each side
        assert_eq!(region_bits(b"abcde", &bits, b"abXcde"), Some(10.0));
    }
}
