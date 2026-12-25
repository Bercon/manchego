//! How the model coded each byte of a page, for the report.

use super::coder::{Bits, Coder};
use super::model::Model;

/// How the model coded one byte of a page (`trace`).
#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    /// the bits of its escapes, and its own
    pub escape_bits: f32,
    pub own_bits: f32,
    /// how many bytes before it the model went by at first, and in the context that had it (0: by
    /// none, from the frequencies of all the bytes)
    pub tried: u8,
    pub found: u8,
    /// the contexts coded to not have it
    pub escapes: u8,
    /// what the first context has, likeliest first, at most 3: a byte and its probability
    pub guesses: Vec<(u8, f32)>,
}

impl Step {
    pub fn bits(&self) -> f32 {
        self.escape_bits + self.own_bits
    }
}

/// The intervals of one byte: the escapes' and its own.
struct Intervals {
    bits: Bits,
    /// (bits, start and size of a context with one symbol, out of 1 << 14)
    all: Vec<(f64, Option<(u32, u32)>)>,
}

impl Coder for Intervals {
    const STARTS: bool = false;
    fn code(&mut self, start: u32, size: u32, total: u32) {
        let before = self.bits.bits;
        self.bits.code(start, size, total);
        self.all.push((self.bits.bits - before, None));
    }
    fn code_binary(&mut self, start: u32, size: u32) {
        let before = self.bits.bits;
        self.bits.code_binary(start, size);
        self.all.push((self.bits.bits - before, Some((start, size))));
    }
}

/// How each byte of `data` is coded at this order, for the report. The bits add up to `bits`.
pub fn trace(data: &[u8], order: usize) -> Vec<Step> {
    let mut model = Model::<u32>::default();
    model.start(order);
    let mut coder = Intervals { bits: Bits::new(0.0), all: Vec::new() };
    data.iter()
        .map(|&b| {
            let (tried, found) = model.lengths(b);
            let (mut guesses, total) = model.symbols_of(model.min);
            coder.all.clear();
            model.code(Some(b), &mut coder);
            let (own, escapes) = coder.all.split_last().expect("a byte is coded");
            // a context with one symbol has its probability from elsewhere
            let one = coder.all[0].1.map(|(start, size)| if escapes.is_empty() { size } else { start });
            for g in &mut guesses {
                g.1 = one.map_or(g.1 / total, |p| p as f32 / (1 << 14) as f32);
            }
            guesses.sort_by(|a, b| b.1.total_cmp(&a.1));
            guesses.truncate(3);
            Step {
                escape_bits: escapes.iter().map(|e| e.0).sum::<f64>() as f32,
                own_bits: own.0 as f32,
                tried,
                found,
                escapes: escapes.len() as u8,
                guesses,
            }
        })
        .collect()
}
