//! Where the page's compressed bits go: the written stream read back (recode::read), each byte
//! with the bits its symbols take in it. The prefix codes' own descriptions, the context maps and
//! the headers aren't in it.
//! - a literal: its code's length
//! - a copy or dictionary word: its insert-and-copy symbol, its distance symbol, and the extra
//!   bits of both, spread evenly over the bytes it makes.
//!
//! A page packed with PPMd (`output.server: zip`) has a `Trace` in its place: every byte is coded by
//! itself, and all the bits are the bytes'.

use crate::recode;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Literal,
    Copy,
    Dict,
}

/// A copy or a dictionary word in the stream.
#[derive(Clone, Debug, PartialEq)]
pub struct Ref {
    /// the page bytes it makes
    pub at: usize,
    pub len: usize,
    pub kind: Kind,
    /// a copy: how far back its source starts (the source is at - distance .. + len); a
    /// dictionary word: its distance code past the window
    pub distance: usize,
    /// its bits: the insert-and-copy symbol, the distance symbol, the extra bits (lengths and
    /// distance)
    pub parts: (u32, u32, u32),
    /// a dictionary word: its length, index among the words of that length and transform
    pub word: Option<(u8, u16, u8)>,
}

impl Ref {
    pub fn bits(&self) -> u32 {
        self.parts.0 + self.parts.1 + self.parts.2
    }
}

/// Per page byte: its bits and how it was coded.
#[derive(Clone, Debug)]
pub struct Heat {
    pub bits: Vec<f32>,
    pub kind: Vec<Kind>,
    /// every copy and dictionary word, in page order
    pub refs: Vec<Ref>,
    /// the stream's length
    pub stream_bytes: usize,
}

impl Heat {
    pub fn total_bits(&self) -> f64 {
        self.bits.iter().map(|&b| b as f64).sum()
    }
    /// Mean bits per byte over `lo..hi` (clamped to the page), 0 for an empty range.
    pub fn mean(&self, lo: usize, hi: usize) -> f64 {
        let (lo, hi) = (lo.min(self.bits.len()), hi.min(self.bits.len()));
        if hi <= lo { 0.0 } else { self.bits[lo..hi].iter().map(|&b| b as f64).sum::<f64>() / (hi - lo) as f64 }
    }
}

/// How PPMd codes a page in a ZIP .cmd.
#[derive(Clone, Debug)]
pub struct Trace {
    pub order: usize,
    /// one per page byte
    pub steps: Vec<crate::ppmd::Step>,
    /// the PPMd data's length: the steps' bits, 2 bytes of parameters and 4 or 5 to end it
    pub data_bytes: usize,
}

/// The trace of `page` at the order its PPMd `data` has.
pub fn trace(page: &[u8], data: &[u8]) -> Trace {
    let order = usize::from(data[0] & 15) + 1;
    Trace { order, steps: crate::ppmd::trace(page, order), data_bytes: data.len() }
}

/// The heat of `data` (compress::page_bytes) in its `stream`; None if the stream isn't of the
/// form ours have.
pub fn heat(data: &[u8], stream: &[u8]) -> Option<Heat> {
    let coding = recode::read(stream, data)?;
    let costs = recode::Meter::default().costs(&recode::Page::new(data), &coding);
    let mut bits: Vec<f32> = costs.literals.iter().map(|&b| f32::from(b)).collect();
    let mut kind = vec![Kind::Literal; data.len()];
    let refs = coding
        .copies
        .iter()
        .zip(&costs.copies)
        .map(|(c, &parts)| {
            let (at, len) = (c.at as usize, c.len as usize);
            let word = (c.distance == 0).then(|| c.word.parts());
            let r = Ref {
                at,
                len,
                kind: if word.is_some() { Kind::Dict } else { Kind::Copy },
                distance: if word.is_some() { (c.at + 1 + c.word.id) as usize } else { c.distance as usize },
                parts,
                word,
            };
            bits[at..at + len].fill(r.bits() as f32 / len as f32);
            kind[at..at + len].fill(r.kind);
            r
        })
        .collect();
    Some(Heat { bits, kind, refs, stream_bytes: stream.len() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compress::{self, Mode};

    /// The trace's bits are the PPMd data but its parameters and end.
    #[test]
    fn trace_is_the_zip_data() {
        for page in compress::test_pages() {
            let (cmd, header) = crate::zip::cmd(&page).unwrap();
            let t = trace(&page, &cmd[header..]);
            let bytes = t.steps.iter().map(|s| f64::from(s.bits())).sum::<f64>() / 8.0;
            assert!((4.0..9.0).contains(&(t.data_bytes as f64 - bytes)), "{bytes} of {}", t.data_bytes);
        }
    }

    #[test]
    fn heat_is_most_of_the_stream() {
        for page in compress::test_pages() {
            let stream = compress::stream(&page, Mode::Generic, 0);
            let h = heat(&page, &stream).unwrap();
            let bytes = h.total_bits() / 8.0;
            // the symbols only: below the stream, but most of it
            assert!(bytes < h.stream_bytes as f64 && bytes > h.stream_bytes as f64 * 0.7, "{bytes} of {}", h.stream_bytes);
            assert!(h.refs.iter().all(|r| r.kind != Kind::Copy || page[r.at..r.at + r.len] == page[r.at - r.distance..r.at - r.distance + r.len]));
        }
    }
}
