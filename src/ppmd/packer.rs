//! The sizes of a page's variants, each from where it first differs on.

use super::coder::Bits;
use super::model::{Model, Number};
use crate::recode::Copy;

/// A page's size, kept for the sizes of the pages made from it (Packer).
#[derive(Debug)]
pub struct Packed {
    pub(super) data: Vec<u8>,
    order: usize,
    pub bits: f64,
    /// the bits up to every STEP-th byte, counted from the page's end
    to_end: Vec<f64>,
    copies: std::sync::OnceLock<Vec<Copy>>,
}

/// The least bytes alike that `Packed::copies` finds.
const ALIKE: usize = 4;

impl Packed {
    pub fn data(&self) -> &[u8] {
        &self.data
    }

    /// The page's stretches that are as ones before them, each from the last place that starts alike:
    /// PPMd codes no copies, but guesses well inside them and badly where they end.
    pub fn copies(&self) -> &[Copy] {
        self.copies.get_or_init(|| {
            const BITS: u32 = 13;
            let d = &self.data;
            let hash = |i: usize| (u32::from_le_bytes(*d[i..].first_chunk().unwrap()).wrapping_mul(0x9e37_79b1) >> (32 - BITS)) as usize;
            // (a place + 1; 0: none)
            let mut last = vec![0u32; 1 << BITS];
            let mut out = Vec::new();
            let mut end = 0;
            for i in 0..(d.len() + 1).saturating_sub(ALIKE) {
                let from = std::mem::replace(&mut last[hash(i)], i as u32 + 1) as usize;
                if i < end || from == 0 {
                    continue;
                }
                let len = d[i..].iter().zip(&d[from - 1..]).take_while(|(x, y)| x == y).count();
                if len >= ALIKE {
                    out.push(Copy { at: i as u32, len: len as u32, distance: (i + 1 - from) as u32, ..Copy::default() });
                    end = i + len;
                }
            }
            out
        })
    }
}

const STEP: usize = 32;
/// The copies of the model a page keeps, evenly spread.
const COPIES: usize = 16;

/// The sizes of a page's many variants, each a change or a few from it: a variant takes the model
/// as it was before its first change, from the last of the page's copies there, and stops after its
/// last change when it is too big. About two fifths of the work of the whole page.
#[derive(Default)]
pub struct Packer {
    narrow: Variants<u16>,
    wide: Variants<u32>,
}

#[derive(Default)]
struct Variants<N: Number> {
    model: Model<N>,
    /// the bits up to each byte of the page being coded
    bits: Vec<f64>,
    base: Base<N>,
    /// the last variant's page, which becomes the base when another variant has it
    seen: Option<std::sync::Arc<Packed>>,
}

/// The page whose copies of the model are kept: `copies[..n]`, each with its place.
#[derive(Default)]
struct Base<N: Number> {
    data: Vec<u8>,
    order: usize,
    bits: Vec<f64>,
    copies: Vec<(usize, Model<N>)>,
    n: usize,
}

fn common_start(a: &[u8], b: &[u8]) -> usize {
    let n = a.len().min(b.len());
    let blocks = a.as_chunks::<64>().0.iter().zip(b.as_chunks::<64>().0).take_while(|(x, y)| x == y).count() * 64;
    blocks + a[blocks..n].iter().zip(&b[blocks..n]).take_while(|(x, y)| x == y).count()
}

impl Packer {
    /// The bits of `data`, or an estimate of them where they pass `limit`. `parent`: the page it is
    /// a variant of. The result depends on these alone, not on what was packed before.
    pub fn pack(&mut self, data: Vec<u8>, order: usize, parent: Option<&std::sync::Arc<Packed>>, limit: f64) -> Result<Packed, f64> {
        let sized = self.narrow.pack(&data, order, parent, limit);
        let sized = sized.unwrap_or_else(|| self.wide.pack(&data, order, parent, limit).expect("a page under 16 MB"));
        sized.map(|(bits, to_end)| Packed { data, order, bits, to_end, copies: Default::default() })
    }
}

impl<N: Number> Variants<N> {
    /// Sets the model to a place before `data`'s first difference from the base, and gives the place.
    fn resume(&mut self, data: &[u8], order: usize) -> usize {
        let same = if self.base.order == order { common_start(&self.base.data, data) } else { 0 };
        self.bits.clear();
        let from = match self.base.copies[..self.base.n].iter().rev().find(|c| c.0 <= same) {
            Some((at, model)) if self.base.order == order => {
                self.model.copy(model);
                self.bits.extend_from_slice(&self.base.bits[..=*at]);
                *at
            }
            _ => {
                self.model.start(order);
                self.bits.push(0.0);
                0
            }
        };
        self.bits.reserve(data.len() + 1 - from);
        from
    }

    /// Makes a page the base; false if it is too big for the numbers.
    fn rebase(&mut self, data: &[u8], order: usize) -> bool {
        let from = self.resume(data, order);
        let b = &mut self.base;
        b.n = b.copies[..b.n].iter().take_while(|c| from > 0 && c.0 <= from).count();
        let every = (data.len() / COPIES).max(STEP);
        let mut coder = Bits::new(self.bits[from]);
        for (i, &c) in data.iter().enumerate().skip(from) {
            if i > from && i % every == 0 {
                if b.copies.len() == b.n {
                    b.copies.push((0, Model::default()));
                }
                b.copies[b.n].0 = i;
                b.copies[b.n].1.copy(&self.model);
                b.n += 1;
            }
            if self.model.full() {
                (b.n, b.order) = (0, 0);
                b.data.clear();
                return false;
            }
            self.model.code(Some(c), &mut coder);
            self.bits.push(coder.bits);
        }
        std::mem::swap(&mut b.bits, &mut self.bits);
        b.data.clear();
        b.data.extend_from_slice(data);
        b.order = order;
        true
    }

    /// Packer::pack's bits, and those to_end; None: a page too big for the numbers.
    #[allow(clippy::type_complexity)]
    fn pack(
        &mut self,
        data: &[u8],
        order: usize,
        parent: Option<&std::sync::Arc<Packed>>,
        limit: f64,
    ) -> Option<Result<(f64, Vec<f64>), f64>> {
        if data.len() as u32 + 8 > N::CONTEXTS {
            return None;
        }
        let parent = parent.filter(|p| p.order == order);
        if let Some(p) = parent.filter(|p| self.base.order != order || self.base.data != p.data) {
            // (a base costs more than a page, so one variant alone does without)
            if self.seen.as_ref().is_some_and(|s| std::sync::Arc::ptr_eq(s, p)) {
                if !self.rebase(&p.data, order) {
                    self.seen = None;
                    return None;
                }
            } else {
                self.seen = Some(p.clone());
            }
        }
        let from = self.resume(data, order);
        let n = data.len();
        // from here on the page is the parent's end
        let changed = parent.map_or(n, |p| {
            let most = n.min(p.data.len()) - common_start(&p.data, data);
            n - data.iter().rev().zip(p.data.iter().rev()).take(most).take_while(|(a, b)| a == b).count()
        });
        let mut coder = Bits::new(self.bits[from]);
        for (i, &c) in data.iter().enumerate().skip(from) {
            if i >= changed + STEP && (n - i).is_multiple_of(STEP) {
                let p = parent.expect("a common end");
                let estimate = p.bits + coder.bits - p.to_end[(n - i) / STEP];
                if estimate > limit {
                    return Some(Err(estimate));
                }
            }
            if self.model.full() {
                return None;
            }
            self.model.code(Some(c), &mut coder);
            self.bits.push(coder.bits);
        }
        let to_end = (0..=n / STEP).map(|k| self.bits[n - k * STEP]).collect();
        Some(Ok((coder.bits, to_end)))
    }
}
