//! The page as a Brotli stream (rust-brotli, quality 11, window 16 bits, both encoder modes, the
//! smaller wins) behind a cmd / PowerShell bootstrap, and what it costs there.
//!
//!   encoder    the encoder's setting, one stream
//!   pool       its memory, kept from call to call
//!   bootstrap  the `.cmd`s, and the stream as they need it

mod bootstrap;
mod encoder;
mod pool;

pub use bootstrap::{Bootstrap, CMD_BUFFER, bootstrap_in_use, launcher, line_break_pair, plain_stream, set_bootstrap};
pub use encoder::{Encoder, MODES, Mode, set_encoder, stream, stream_q, stream_with};
pub use pool::{AllocStats, alloc_stats};

use crate::glsl::parse::Result;
use crate::recode;
use encoder::encoder;

/// The bytes compressed: `<html>` gets a line break (`<html>\n` is a static dictionary word).
pub fn page_bytes(html: &str) -> Vec<u8> {
    into_page_bytes(html.to_string())
}

/// `page_bytes` of a page the caller is done with.
pub fn into_page_bytes(mut html: String) -> Vec<u8> {
    if bootstrap_in_use() == Bootstrap::Zip {
        // (a file called .htm needs no tag to be a page)
        if html.starts_with("<html>") {
            html.drain(.."<html>".len());
        }
        return html.into_bytes();
    }
    let mut from = 0;
    // (a character is found much faster than a string)
    while let Some(k) = html[from..].find('<') {
        from += k + 1;
        if html[from..].starts_with("html>") {
            from += "html>".len();
            html.insert(from, '\n');
        }
    }
    html.into_bytes()
}

/// The rounds of the literal context map's local search the written file also tries: 9 bytes off
/// the 27 final pages of 200k builds, none bigger, but three times a build's time as the search's
/// cost, so the written file's alone.
const WRITTEN_CONTEXT_MAP_SEARCH: usize = 4;

/// The smallest stream the encoder makes of `data` over both modes and the block sizes (its own
/// choice, 0, and 16 to 24), each with the search's encoder setting and with the context map
/// searched as well: a few dozen streams of one page.
pub fn smallest_stream(data: &[u8]) -> Vec<u8> {
    let lgblocks: Vec<i32> = std::iter::once(0).chain(16..=24).collect();
    let base = encoder();
    let mut encoders = vec![base];
    if base.context_map_search == 0 {
        encoders.push(Encoder { context_map_search: WRITTEN_CONTEXT_MAP_SEARCH, ..base });
    }
    // the streams at once, the first with the smallest entry in this order (the search's setting first)
    let mut tries: Vec<(Encoder, Mode, i32)> = Vec::new();
    for &e in &encoders {
        for &m in &MODES {
            tries.extend(lgblocks.iter().map(|&lb| (e, m, lb)));
        }
    }
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let streams = crate::search::optimizer::par_map(&tries, threads, |&(e, mode, lb)| stream_with(data, mode, lb, e));
    streams.into_iter().min_by_key(|s| stream_bits(s)).unwrap()
}

/// The final stage's steps from which its coding is parsed again as a whole, those after a search of 5,000
/// (`Effort::parts`): that takes a few seconds, too long for a build without a search.
const PARSED_WHOLE: usize = 37_500;

/// The written file's stream: the smallest the encoder makes, then made smaller by the search of
/// its parse, block types, maps and codes (recode) for `effort`, which starts from `coding` if the
/// size search ended with one. Only a stream that decodes to the page and is smaller replaces the
/// encoder's. If it is for a `.cmd` of `server`'s, it is one that the short header fits (refit).
pub fn compress_page(html: &str, server: Option<Bootstrap>, coding: Option<&recode::Coding>, effort: recode::Effort) -> Result<Vec<u8>> {
    let data = page_bytes(html);
    if data.len() > 1 << 16 {
        return Err("meta bootstrap: the page is over the 64 KB Brotli window it uses".into());
    }
    let stream = smallest_stream(&data);
    let page = recode::Page::new(&data);
    let coding = match coding {
        Some(c) if c.fits(&page) => Some(c.clone()),
        _ => recode::read(&stream, &data),
    };
    let Some(coding) = coding.filter(|_| data.len() <= recode::LONGEST) else { return Ok(stream) };
    let mut coding = recode::improve(&page, &[coding], effort);
    if effort.steps >= PARSED_WHOLE {
        recode::parse_whole(&page, &mut coding);
    }
    let mut meter = recode::Meter::best();
    recode::settle(&page, &mut coding, &mut meter);
    let better = meter.stream(&page, &coding);
    if bootstrap::decode(&better).is_none_or(|v| v != data) {
        return Err("the written file's own encoder (recode) made a stream that isn't the page: a bug".into());
    }
    let stream = if better.len() < stream.len() { better } else { stream };
    Ok(server.and_then(|b| b.refit(&stream, &page, &coding, &mut meter)).unwrap_or(stream))
}

/// The bits of a stream, about: its bytes but the zero bits at the top of the last one, which
/// hold the padding (and any zero bits the stream ends in). At least one bit of the last byte
/// counts, so the bits round up to the stream's bytes.
pub fn stream_bits(stream: &[u8]) -> usize {
    stream.len() * 8 - stream.last().map_or(0, |b| (b.leading_zeros() as usize).min(7))
}

/// The cost of a page whose stream has this many bits (bits_cost).
pub fn cost_of_bits(bits: usize) -> usize {
    bootstrap_in_use().bits(bits)
}

/// The cost of page bytes in bits (bytes_cost, finer): the .cmd's bits (the bootstrap in use),
/// its last byte's padding left out, the smallest over the modes. bytes_cost is its bits rounded
/// up to bytes.
pub fn bits_cost(data: &[u8], modes: &[Mode]) -> usize {
    if bootstrap_in_use() == Bootstrap::Zip {
        return crate::zip::bits_cost(data);
    }
    let bits = modes.iter().map(|&m| stream_bits(&stream(data, m, 0))).min().unwrap();
    bootstrap_in_use().bits(bits)
}

/// bits_cost of one mode with an early stop (brotli::enc::manchego::stop_begin), and the first
/// pass of the optimal parse's estimate (bits): the cost is None when the estimate is above
/// `bound`. With an infinite bound the cost is bits_cost's.
pub fn bits_cost_bounded(data: &[u8], mode: Mode, bound: f64) -> (Option<usize>, f64) {
    brotli::enc::manchego::stop_begin(bound);
    let s = stream(data, mode, 0);
    let (pass1, stopped) = brotli::enc::manchego::stop_end();
    ((!stopped).then(|| bootstrap_in_use().bits(stream_bits(&s))), pass1)
}

/// The cost of a page: the size of the .cmd (the bootstrap in use), the smallest over the modes.
pub fn cost(html: &str, modes: &[Mode]) -> usize {
    bytes_cost(&page_bytes(html), modes)
}

/// The cost of page bytes (page_bytes): the size of the .cmd (the bootstrap in use), the smallest
/// over the modes.
pub fn bytes_cost(data: &[u8], modes: &[Mode]) -> usize {
    bits_cost(data, modes).div_ceil(8)
}

/// The example pages (tests/snapshots: a size line, then the page).
#[cfg(test)]
pub fn test_pages() -> Vec<Vec<u8>> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots");
    let mut out: Vec<Vec<u8>> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| {
            let b = std::fs::read(e.unwrap().path()).unwrap();
            b[b.iter().position(|&c| c == b'\n').unwrap() + 1..].to_vec()
        })
        .collect();
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::test_pages as pages;
    use super::*;

    /// The bits cost rounds up to the bytes cost: the uncounted bits are zeros at the top of the
    /// last byte.
    #[test]
    fn bits_cost_is_the_bytes_cost_finer() {
        for p in pages() {
            assert_eq!(bits_cost(&p, &MODES).div_ceil(8), bytes_cost(&p, &MODES));
            assert_eq!(
                bytes_cost(&p, &MODES),
                MODES.iter().map(|&m| cost_of_bits(stream_bits(&stream(&p, m, 0))).div_ceil(8)).min().unwrap()
            );
            let s = stream(&p, Mode::Generic, 0);
            let bits = stream_bits(&s);
            assert!(bits > (s.len() - 1) * 8 && bits <= s.len() * 8);
            assert_eq!(*s.last().unwrap() as u16 >> (bits - (s.len() - 1) * 8), 0);
        }
    }
}
