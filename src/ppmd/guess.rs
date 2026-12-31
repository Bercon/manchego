//! What a change to a page would make its size, about, without coding it: the model with nothing but its
//! counts. What followed each context costs the same in any order, so a change costs by the counts it
//! changes, wherever in the page they are.

use super::Packed;
use crate::recode::shared;
use std::cell::RefCell;
use std::sync::{Arc, LazyLock};

/// The bytes of the longest contexts counted.
const LONGEST: usize = 3;
/// How much of a symbol's count goes to the escape.
const ESCAPE: f32 = 0.5;
/// The bits of a byte the page never had.
const NEW: f32 = 8.0;

/// A page's counts: per context how many bytes followed it and how many different ones, and per
/// context and byte how often. A context a byte shorter counts only what was new to a longer one, as PPMd
/// only asks it then.
struct Counts {
    contexts: Table,
    bytes: Table,
    /// log2 of n, and of n - ESCAPE
    log: &'static [f32],
    less: &'static [f32],
}

/// Counts by a hash of what they are of.
struct Table {
    /// the hash's high half, and the count; 0: free
    slots: Vec<u64>,
    used: usize,
    /// the slots a guess changed, as they were
    undo: Vec<(u32, u64)>,
}

impl Table {
    /// Of `size` slots, a power of two.
    fn new(size: usize) -> Table {
        Table { slots: vec![0; size], used: 0, undo: Vec::with_capacity(1 << 10) }
    }

    /// The slot of what has this hash, to be changed.
    #[inline]
    fn slot(&mut self, hash: u64) -> &mut u64 {
        let mask = self.slots.len() - 1;
        let tag = hash >> 32 | 1;
        let mut k = hash as usize & mask;
        loop {
            let was = self.slots[k];
            if was >> 32 == tag || was == 0 {
                self.undo.push((k as u32, was));
                if was == 0 {
                    self.slots[k] = tag << 32;
                    self.used += 1;
                }
                return &mut self.slots[k];
            }
            k = (k + 1) & mask;
        }
    }

    fn undo(&mut self) {
        while let Some((k, was)) = self.undo.pop() {
            self.slots[k as usize] = was;
            self.used -= usize::from(was == 0);
        }
    }

    /// Whether another byte's counts may find no free slot.
    fn full(&self) -> bool {
        self.used + LONGEST + 1 >= self.slots.len()
    }

    fn crowded(&self) -> bool {
        self.used > self.slots.len() / 4 * 3
    }
}

/// The last bytes in front of a place, the nearest the lowest.
fn window(data: &[u8], at: usize) -> u64 {
    data[at.saturating_sub(LONGEST)..at].iter().fold(0, |w, &b| w << 8 | u64::from(b))
}

/// `f` with the counts of a page: the last one's are kept, as a walk's next candidate is often made from the
/// same page.
fn with_counts<R>(page: &Arc<Packed>, f: impl FnOnce(&mut Counts) -> R) -> R {
    std::thread_local!(static LAST: RefCell<Option<(Arc<Packed>, Counts)>> = const { RefCell::new(None) });
    LAST.with_borrow_mut(|last| {
        // (the page kept here is no other's)
        if last.as_ref().is_none_or(|l| !Arc::ptr_eq(&l.0, page)) {
            *last = Some((page.clone(), Counts::new(page.data())));
        }
        f(&mut last.as_mut().unwrap().1)
    })
}

/// The longest page guessed at: its counts are of two bytes.
const MOST: usize = 0xffff;

/// What `page` is guessed to cost more in bits with these places changed: each its start, its bytes and those
/// in their place, in page order. None for a page too long or too different.
pub fn guess(page: &Arc<Packed>, changes: &[(usize, usize, &[u8])]) -> Option<f64> {
    let longer: usize = changes.iter().map(|c| c.2.len()).sum();
    (page.data().len() + longer <= MOST).then(|| with_counts(page, |c| c.guess(page.data(), changes))).flatten().map(f64::from)
}

/// What another page is guessed to cost more than `page`, in bits.
pub fn guess_page(page: &Arc<Packed>, other: &[u8]) -> Option<f64> {
    let old = page.data();
    let mut changes: Vec<(usize, usize, &[u8])> = Vec::new();
    let (mut a, mut b) = (0, 0);
    for (x, y, n) in shared(old, other).into_iter().chain([(old.len() as u32, other.len() as u32, 0)]) {
        let (x, y) = (x as usize, y as usize);
        if x > a || y > b {
            changes.push((a, x - a, &other[b..y]));
        }
        (a, b) = (x + n as usize, y + n as usize);
    }
    guess(page, &changes)
}

impl Counts {
    fn new(data: &[u8]) -> Counts {
        static LOG: LazyLock<Vec<f32>> = LazyLock::new(|| (0..1 << 16).map(|x| (x as f32).log2()).collect());
        static LESS: LazyLock<Vec<f32>> = LazyLock::new(|| (0..1 << 16).map(|x| (x as f32 - ESCAPE).log2()).collect());
        let mut size = data.len().next_power_of_two().max(256);
        loop {
            let mut c = Counts { contexts: Table::new(size), bytes: Table::new(2 * size), log: &LOG, less: &LESS };
            let mut w = 0;
            let fits = data.iter().enumerate().all(|(i, &b)| {
                c.count(w, i.min(LONGEST), b, true);
                w = w << 8 | u64::from(b);
                c.contexts.undo.clear();
                c.bytes.undo.clear();
                !c.contexts.crowded() && !c.bytes.crowded()
            });
            if fits {
                return c;
            }
            size *= 2;
        }
    }

    /// Counts a byte after a context of `order` bytes, or takes it out; the bits that makes more.
    fn count(&mut self, window: u64, order: usize, b: u8, add: bool) -> f32 {
        let mut bits = 0.0;
        for order in (0..=order).rev() {
            let context = ((window & ((1 << (8 * order)) - 1)) << 4 | order as u64 | 8).wrapping_mul(0x9e37_79b9_7f4a_7c15);
            let context = context ^ context >> 29;
            let of_byte = (context ^ (u64::from(b) + 1) << 7).wrapping_mul(0xd6e8_feb8_6659_fd93);
            let (c, s) = (self.contexts.slot(context), self.bytes.slot(of_byte ^ of_byte >> 32));
            if !add {
                *c -= 1;
                *s -= 1;
            }
            // (without this one)
            let count = *s as u32;
            if !add && count == 0 {
                *c -= 1 << 16;
            }
            let (all, kinds) = (*c as u16, (*c >> 16) as u16);
            if all > 0 {
                let part = if count == 0 { self.log[usize::from(kinds)] + ESCAPE.log2() } else { self.less[count as usize] };
                bits += self.log[usize::from(all)] - part;
            }
            if add {
                *c += 1 + (u64::from(count == 0) << 16);
                *s += 1;
            }
            if count > 0 {
                return if add { bits } else { -bits };
            }
        }
        bits += NEW;
        if add { bits } else { -bits }
    }

    /// What the page `data`, whose counts these are, costs more in bits with these places changed: each its
    /// start, its bytes and those in their place, in page order.
    fn guess(&mut self, data: &[u8], changes: &[(usize, usize, &[u8])]) -> Option<f32> {
        let mut bits = Some(0.0);
        'all: for add in [false, true] {
            // where the page is counted up to, and the bytes in front of it
            let (mut done, mut w) = (0, 0);
            for (k, &(at, len, new)) in changes.iter().enumerate() {
                if done < at {
                    w = window(data, at);
                }
                let now = if add { new } else { &data[at..at + len] };
                // the bytes after it have it in their contexts
                let end = (at + len + LONGEST).min(changes.get(k + 1).map_or(data.len(), |c| c.0));
                for (p, &b) in (at..).zip(now.iter().chain(&data[at + len..end])) {
                    if self.contexts.full() || self.bytes.full() {
                        bits = None;
                        break 'all;
                    }
                    bits = bits.map(|x| x + self.count(w, LONGEST.min(p), b, add));
                    w = w << 8 | u64::from(b);
                }
                done = end;
            }
        }
        self.contexts.undo();
        self.bytes.undo();
        bits
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compress::test_pages;
    use crate::ppmd::Packer;
    use crate::rng::Rng;

    /// The bits of all of a page by its counts.
    fn total(data: &[u8]) -> f32 {
        let mut c = Counts::new(data);
        // (its bytes taken out one after another)
        (0..data.len()).map(|i| -c.count(window(data, i), LONGEST.min(i), data[i], false)).sum()
    }

    /// A change's guess is the difference of the two pages' whole counts, whatever was guessed before it.
    #[test]
    fn a_guess_is_the_counts_difference() {
        let mut rand = Rng::new(3);
        for page in test_pages() {
            let mut counts = Counts::new(&page);
            let whole = total(&page);
            for _ in 0..40 {
                let mut at: Vec<usize> = (0..1 + rand.below(6)).map(|_| 8 + rand.below(page.len() - 20)).collect();
                at.sort_unstable();
                at.dedup_by(|b, a| *b < *a + 5);
                let news: Vec<&[u8]> = at.iter().map(|_| &page[rand.below(page.len() - 6)..][..rand.below(6)]).collect();
                let changes: Vec<(usize, usize, &[u8])> = at.iter().zip(&news).map(|(&at, new)| (at, rand.below(5), *new)).collect();
                let mut other = page.clone();
                for &(at, len, new) in changes.iter().rev() {
                    other.splice(at..at + len, new.iter().copied());
                }
                let (guess, real) = (counts.guess(&page, &changes).unwrap(), total(&other) - whole);
                assert!((guess - real).abs() < 0.5 + 1e-5 * whole, "{guess} for {real}");
            }
        }
    }

    /// A page too different for the counts' room has no guess, and the next one is as it was.
    #[test]
    fn no_guess_for_too_much_new() {
        let page = &test_pages()[0][..];
        let mut counts = Counts::new(page);
        let change: [(usize, usize, &[u8]); 1] = [(20, 3, b"abc")];
        let before = counts.guess(page, &change);
        let mut rand = Rng::new(3);
        let noise: Vec<u8> = (0..60_000).map(|_| rand.below(256) as u8).collect();
        assert_eq!(counts.guess(page, &[(20, 0, &noise)]), None);
        assert!(before.is_some() && counts.guess(page, &change) == before);
    }

    /// Another page's guess goes with what PPMd makes it cost.
    #[test]
    fn guesses_go_with_the_cost() {
        let mut rand = Rng::new(3);
        for page in test_pages() {
            let order = crate::ppmd::best_order(&page);
            let packed = Arc::new(Packer::default().pack(page.clone(), order, None, f64::INFINITY).unwrap());
            assert_eq!(guess_page(&packed, &page), Some(0.0));
            let tried: Vec<(f64, f64)> = (0..200)
                .map(|_| {
                    let mut d = page.clone();
                    for _ in 0..1 + rand.below(4) {
                        let (i, from) = (rand.below(d.len() - 8), rand.below(d.len() - 8));
                        let new = d[from..from + rand.below(8)].to_vec();
                        d.splice(i..i + rand.below(8), new);
                    }
                    (guess_page(&packed, &d).unwrap(), crate::ppmd::bits(&d, order) - packed.bits)
                })
                .collect();
            let mean = |f: &dyn Fn(&(f64, f64)) -> f64| tried.iter().map(f).sum::<f64>() / tried.len() as f64;
            let (a, b) = (mean(&|t| t.0), mean(&|t| t.1));
            let both = mean(&|t| (t.0 - a) * (t.1 - b));
            let r = both / (mean(&|t| (t.0 - a).powi(2)) * mean(&|t| (t.1 - b).powi(2))).sqrt();
            assert!(r > 0.85, "{r} for a page of {} bytes", page.len());
        }
    }
}
