//! PPMd variant I (Ppmd8, ZIP method 98), the compressor of `output.server: zip`: what Windows'
//! own tar.exe (libarchive) unpacks. It predicts each byte from the up to `order` bytes before it,
//! with a model the decoder builds as well, so a page has one coding per order and an encoder has
//! next to nothing to choose: the search changes the page. `bits` is the size of a page, summed up
//! without coding it, and `encode` its stream.
//!
//! The model follows libarchive's archive_ppmd8.c (Dmitry Shkarin's PPMd var.I, Igor Pavlov's C
//! version, both public domain) step by step: every count and every rounding is part of the format.
//! Only the memory is other: the format's model has a fixed arena and starts over when that is
//! full. `encode` asks for an arena big enough for all of it.
//!
//!   model   the model
//!   coder   what takes its intervals: a size, or the stream
//!   packer  the sizes of a page's variants, each from where it first differs on
//!   guess   about what a change to a page costs, from what it counts alone
//!   trace   how each byte was coded, for the report

mod coder;
mod guess;
mod model;
mod packer;
mod trace;

pub use guess::{guess, guess_page};
pub use packer::{Packed, Packer};
pub use trace::{Step, trace};

use coder::Range;
use model::Model;

/// The orders the format has.
pub const ORDERS: std::ops::RangeInclusive<usize> = 2..=16;

/// The bits of `data` at this order, with this thread's model.
pub fn bits(data: &[u8], order: usize) -> f64 {
    std::thread_local!(static MODEL: std::cell::RefCell<Model<u32>> = std::cell::RefCell::default());
    MODEL.with_borrow_mut(|m| m.bits(data, order))
}

/// The order with the fewest bits for `data`.
pub fn best_order(data: &[u8]) -> usize {
    ORDERS.min_by(|&a, &b| bits(data, a).total_cmp(&bits(data, b))).unwrap()
}

/// `data` as a ZIP entry's PPMd data: two bytes of parameters (order, memory), then the code.
///
/// tar.exe asks for bytes ahead of the byte it decodes, 4 at first, and the file must have them all
/// until the page's last one. After that it reads zeros where the file ends, and takes what they
/// decode to for the end of the page if it is one. So the code's last 4 bytes are any value that
/// decodes to the end with zeros after it: `wanted` picks among those (the whole data), and the
/// first is taken if it wants none.
pub fn encode(data: &[u8], order: usize, wanted: impl Fn(&[u8]) -> bool) -> Vec<u8> {
    let mut model = Model::<u32>::default();
    model.start(order);
    let mut coder = Range { low: 0, range: u32::MAX, out: vec![0, 0] };
    for &b in data {
        model.code(Some(b), &mut coder);
    }
    let need = coder.out.len() + 4;
    model.code(None, &mut coder);
    // the model takes 7/8 of its memory, the text the rest
    let megabytes =
        (model.units * 12).div_ceil((1 << 20) / 8 * 7 - 4096).max(model.text.len().div_ceil((1 << 20) / 8 - 4096)).clamp(1, 256);
    let parameters = ((order - 1) | ((megabytes - 1) << 4)) as u16;
    coder.out[..2].copy_from_slice(&parameters.to_le_bytes());
    let (low, high) = (u64::from(coder.low), u64::from(coder.low) + u64::from(coder.range));
    let have = coder.out.len();
    // the bytes after `need` have to be zeros
    let zeros = 8 * (have + 4 - need).min(4);
    let step = 1u64 << zeros;
    let mut first = None;
    let mut value = low.next_multiple_of(step);
    let end = high.min(1 << 32);
    let mut all = coder.out.clone();
    let end_with = |all: &mut Vec<u8>, value: u64| {
        all.truncate(have);
        all.extend((value as u32).to_be_bytes());
        while all.len() > need && all.last() == Some(&0) {
            all.pop();
        }
    };
    for _ in 0..4096 {
        if value >= end {
            break;
        }
        end_with(&mut all, value);
        if wanted(&all) {
            return all;
        }
        first.get_or_insert_with(|| all.clone());
        // (all over the range, so that every byte that can change does)
        value += (((end - low) / 4096 / step) | 1) * step;
    }
    first.unwrap_or_else(|| {
        // no value with zeros at its end is the end: a byte or more longer
        let v = (0..32).rev().map(|b| low.next_multiple_of(1 << b)).find(|&v| v < end).unwrap_or(low);
        end_with(&mut all, v);
        all
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compress::test_pages;

    /// The bits summed up are the bytes written: the code, 2 bytes of parameters and 4 to end it.
    /// The coder has written all but the last 32 bits less its range, and that is 2^15 or more: at least
    /// the bits less 17, so 2.125 bytes under the sum.
    #[test]
    fn bits_are_the_bytes_written() {
        for p in test_pages() {
            for order in ORDERS {
                let n = encode(&p, order, |_| true).len() as f64;
                let b = bits(&p, order) / 8.0;
                assert!((b + 6.0 - 2.125..b + 9.0 + 0.002 * b).contains(&n), "order {order}: {n} bytes for {b}");
            }
        }
    }

    /// The size of a page costed over and over (`cargo test --release ppmd_timing -- --ignored --nocapture`).
    #[test]
    #[ignore = "a timing, not a check"]
    fn ppmd_timing() {
        fn time<N: model::Number>(p: &[u8]) -> f64 {
            let mut m = Model::<N>::default();
            let t = std::time::Instant::now();
            for _ in 0..300 {
                std::hint::black_box(m.bits(p, 10));
            }
            t.elapsed().as_secs_f64() / 0.3
        }
        for p in test_pages() {
            println!("{} bytes: {:.3} ms, {:.3} with the wide numbers", p.len(), time::<u16>(&p), time::<u32>(&p));
        }
    }

    /// The trace's bits are the page's, and what it says of a byte agrees with the page: a byte
    /// found after `found` bytes has followed them before. (It may have followed more of them: the
    /// model has a longer context only from the second time on.)
    #[test]
    fn trace_adds_up() {
        for p in test_pages() {
            let order = best_order(&p);
            let steps = trace(&p, order);
            assert_eq!(steps.len(), p.len());
            let sum: f64 = steps.iter().map(|s| f64::from(s.bits())).sum();
            assert!((sum - bits(&p, order)).abs() < 0.01, "{sum}");
            let followed = |i: usize, n: usize| (n..i).any(|j| p[j - n..=j] == p[i - n..=i]);
            for (i, s) in steps.iter().enumerate() {
                let (tried, found) = (usize::from(s.tried), usize::from(s.found));
                assert!(found <= tried && tried <= order && tried <= i);
                assert_eq!(s.escapes == 0, found == tried || s.escape_bits == 0.0, "{s:?}");
                assert!(found == 0 || followed(i, found), "byte {i}: {s:?}");
                assert!(!s.guesses.is_empty() && s.guesses.iter().all(|g| g.1 > 0.0 && g.1 < 1.0), "{s:?}");
            }
        }
    }

    /// A variant's size is the same from its page's copies of the model as from its start, and one
    /// that stops would have passed the limit, but for a few.
    #[test]
    fn variants_cost_the_same() {
        let mut rand = crate::rng::Rng::new(1);
        let (mut stops, mut wrong) = (0, 0);
        for page in test_pages() {
            let order = 2 + rand.below(15);
            let mut p = Packer::default();
            let mut now = std::sync::Arc::new(p.pack(page, order, None, f64::INFINITY).unwrap());
            for turn in 0..120 {
                let mut d = now.data.clone();
                for _ in 0..1 + rand.below(3) {
                    let (i, n) = (rand.below(d.len()), rand.below(12));
                    let j = (i + n).min(d.len());
                    let from = rand.below(d.len() - 12);
                    let new = d[from..from + rand.below(12)].to_vec();
                    d.splice(i..j, new);
                }
                let whole = bits(&d, order);
                let limit = now.bits + 20.0;
                match Packer::default().pack(d.clone(), order, Some(&now), limit) {
                    Ok(x) => assert_eq!(x.bits, whole),
                    Err(e) => {
                        assert!(e > limit);
                        stops += 1;
                        wrong += usize::from(whole <= limit - 8.0);
                    }
                }
                let again = Packer::default().pack(d.clone(), order, Some(&now), limit).map(|x| x.bits);
                assert_eq!(p.pack(d.clone(), order, Some(&now), limit).map(|x| x.bits), again);
                if turn % 5 == 4 {
                    now = std::sync::Arc::new(p.pack(d, order, Some(&now), f64::INFINITY).unwrap());
                    assert_eq!(now.bits, whole);
                }
            }
        }
        // (the edits here are wild; of the moves of a search under 1% are wrong at its margin, 8 bits)
        assert!(stops > 300 && wrong * 8 < stops, "{wrong} of {stops} stops were wrong");
    }

    /// Windows' own tar unpacks every order's stream to the page.
    #[test]
    #[cfg(windows)]
    fn tar_unpacks_every_order() {
        let dir = std::env::temp_dir().join(format!("manchego_ppmd_{}", std::process::id()));
        for (i, page) in test_pages().iter().enumerate() {
            for order in ORDERS {
                let data = encode(page, order, |_| true);
                let at = dir.join(format!("{i}_{order}"));
                std::fs::create_dir_all(&at).unwrap();
                let mut zip = b"PK\x03\x04\x14\0\0\0b\0\0\0\0\0".to_vec();
                zip.extend(crate::zip::crc32(page).to_le_bytes());
                zip.extend((data.len() as u32).to_le_bytes());
                zip.extend((page.len() as u32).to_le_bytes());
                zip.extend(b"\x01\0\0\0p");
                zip.extend(data);
                std::fs::write(at.join("zip"), zip).unwrap();
                let file = std::fs::File::open(at.join("zip")).unwrap();
                // (its exit code is 1: there is no central directory)
                std::process::Command::new(r"C:\Windows\System32\tar.exe")
                    .arg("x")
                    .stdin(file)
                    .current_dir(&at)
                    .stderr(std::process::Stdio::null())
                    .status()
                    .unwrap();
                assert!(std::fs::read(at.join("p")).unwrap() == *page, "page {i}, order {order}");
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
