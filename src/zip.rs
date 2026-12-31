//! `output.server: zip`: the `.cmd` is a ZIP file too. Windows' own tar.exe unpacks the page from it
//! to `.htm` beside it, and cmd opens that in the default browser (docs/BOOTSTRAP.md).

use crate::compress::{CMD_BUFFER, line_break_pair};
use crate::glsl::parse::Result;
use crate::ppmd;
use crate::search::optimizer::par_map;

/// The header with the page's name, up to the packed page: cmd's line ends in the CRC, whose first
/// byte is an LF (`short`).
pub const HEADER: usize = 48;
/// The header for any page: `exit/b` and the line's end come before the ZIP's part.
const HEADER_ANY: usize = 61;
/// The bytes of the packed page besides its code's bits, about: the parameters and the code's end.
const AROUND: f64 = 5.5;

pub fn crc32(data: &[u8]) -> u32 {
    static TABLE: std::sync::OnceLock<[u32; 256]> = std::sync::OnceLock::new();
    let table =
        TABLE.get_or_init(|| std::array::from_fn(|i| (0..8).fold(i as u32, |c, _| c >> 1 ^ if c & 1 == 1 { 0xEDB8_8320 } else { 0 })));
    !data.iter().fold(!0, |c, &b| c >> 8 ^ table[(c as u8 ^ b) as usize])
}

/// Whether the page's CRC ends cmd's line: 1 page in 256.
pub fn ends_line(page: &[u8]) -> bool {
    crc32(page) as u8 == b'\n'
}

/// The ZIP's part: the local file header, the name and the data. `rest`: its bytes after the `b` of
/// the method (whose second byte libarchive ignores), to the end of the date.
fn entry(page: &[u8], data: &[u8], rest: &[u8; 5]) -> Vec<u8> {
    let mut out = b"PK\x03\x040000b".to_vec();
    out.extend(rest);
    out.extend(crc32(page).to_le_bytes());
    out.extend((data.len() as u32).to_le_bytes());
    out.extend((page.len() as u32).to_le_bytes());
    out.extend(b"\x04\0\0\0.htm");
    out.extend(data);
    out
}

/// The short `.cmd`, if the page has one that cmd runs nothing else of.
///
/// After its line cmd goes back to the byte after the line break by counting what follows it, up to
/// the first NUL, from the end of what it read (compress::CMD_BUFFER). That is 5 bytes at most, 3 of
/// the CRC and 2 of the packed size, so it runs the file's last 5: they may be no command that does
/// something. A line break pair in the file or a file over 8191 bytes would have it run more.
fn short(page: &[u8], order: usize) -> Option<Vec<u8>> {
    if !ends_line(page) {
        return None;
    }
    let harmless = |file: &[u8]| !file[file.len() - 5..].iter().any(|b| b"&|<>\r\n%".contains(b));
    let data = ppmd::encode(page, order, harmless);
    let file = [b"PK00&tar x<%0&", &entry(page, &data, b"&.htm")[..]].concat();
    debug_assert_eq!(file.len(), HEADER + data.len());
    (harmless(&file) && file.len() <= CMD_BUFFER && !line_break_pair(&file)).then_some(file)
}

fn any(page: &[u8], order: usize) -> Vec<u8> {
    let data = ppmd::encode(page, order, |_| true);
    let file = [b"PK00&tar x<%0&.htm&exit/b\r\n", &entry(page, &data, b"\0\0\0\0\0")[..]].concat();
    debug_assert_eq!(file.len(), HEADER_ANY + data.len());
    file
}

/// The `.cmd` for the page, the smallest over the orders and both headers, and how many of its bytes
/// are the header. The orders that fit the short header may all pack the page badly.
pub fn cmd(page: &[u8]) -> Result<(Vec<u8>, usize)> {
    // (at one order the short header's file is always the smaller)
    let file = |o| short(page, o).map_or_else(|| (any(page, o), HEADER_ANY), |f| (f, HEADER));
    // (the short header's on a tie)
    ppmd::ORDERS.map(file).min_by_key(|(f, header)| (f.len(), *header)).ok_or_else(|| "zip: no order".into())
}

/// The page with the smallest `.cmd`, if that is under `size` bytes: its index and the `.cmd`'s size.
/// `pages` are with their costs, the cheapest first: past a cost of the smallest size so far, the
/// rest is left out. The same on any number of threads.
pub fn smallest(pages: &[(usize, &[u8])], mut size: usize, threads: usize) -> Option<(usize, usize)> {
    let mut found = None;
    let batch = threads.max(1);
    for (k, some) in pages.chunks(batch).enumerate() {
        if some[0].0.div_ceil(8) >= size {
            break;
        }
        let sizes = par_map(some, threads, |(_, page)| cmd(page).map_or(usize::MAX, |c| c.0.len()));
        for (i, (&(cost, _), now)) in some.iter().zip(sizes).enumerate() {
            if cost.div_ceil(8) >= size {
                return found;
            }
            if now < size {
                size = now;
                found = Some((k * batch + i, size));
            }
        }
    }
    found
}

/// The cost of a page in bits at its best order, its `.cmd`'s with the short header.
pub fn bits_cost(page: &[u8]) -> usize {
    cost_of_bits(ppmd::ORDERS.map(|o| ppmd::bits(page, o)).fold(f64::INFINITY, f64::min))
}

/// The cost of a page of this many bits (ppmd::Packed).
pub fn cost_of_bits(bits: f64) -> usize {
    (bits + FIXED) as usize
}

/// Whether a `.cmd` of `size` bytes is what a page of this cost gets: with the short header, at a good
/// order.
pub fn fits_cost(size: usize, cost: usize) -> bool {
    size <= cost / 8 + 3
}

/// The bits of a cost besides the page's own.
pub const FIXED: f64 = (HEADER as f64 + AROUND) * 8.0;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compress::test_pages;

    #[test]
    fn crc_of_the_check_string() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    /// Both headers are as long as said, the short one's line ends in the CRC with nothing harmful
    /// in the file's last 5 bytes, and the size is the cost's, about.
    #[test]
    fn headers_and_sizes() {
        for page in test_pages() {
            let mut ended = page.clone();
            let mut n = 0u32;
            while !ends_line(&ended) {
                ended = [&page[..], format!("<!{n}>").as_bytes()].concat();
                n += 1;
            }
            for p in [&page, &ended] {
                let (file, header) = cmd(p).unwrap();
                let line = file.iter().position(|&b| b == b'\n').unwrap();
                assert_eq!(header, if ends_line(p) { HEADER } else { HEADER_ANY });
                assert_eq!(line, if header == HEADER { 28 } else { 26 }, "{:?}", &file[..header]);
                assert!(file[header - 4..].starts_with(b".htm"));
                let over = file.len() as f64 - (header - HEADER) as f64 - bits_cost(p) as f64 / 8.0;
                assert!((-1.5..2.5).contains(&over), "{over}");
                if header == HEADER {
                    assert!(!file[file.len() - 5..].iter().any(|b| b"&|<>\r\n%".contains(b)));
                }
            }
        }
    }

    /// When none of the good orders fits the short header, a poor one that does isn't taken for it.
    #[test]
    fn a_poor_order_does_not_win() {
        let mut rand = crate::rng::Rng::new(1);
        let words: Vec<[u8; 12]> = (0..200).map(|_| std::array::from_fn(|_| b'0' + rand.below(42) as u8)).collect();
        let page: Vec<u8> = (0..1200).flat_map(|_| words[rand.below(200)]).collect();
        let pages = (0u32..100_000).map(|n| [&page[..], n.to_string().as_bytes()].concat()).filter(|p| ends_line(p));
        let poor = |p: &Vec<u8>| {
            let least = ppmd::ORDERS.filter_map(|o| short(p, o)).map(|f| f.len()).min();
            least.is_some_and(|n| !fits_cost(n, bits_cost(p) + 8 * (HEADER_ANY - HEADER)))
        };
        let page = pages.into_iter().find(poor).expect("a page that only a poor order fits");
        let (file, header) = cmd(&page).unwrap();
        assert_eq!(header, HEADER_ANY);
        assert!(fits_cost(file.len() - (HEADER_ANY - HEADER), bits_cost(&page)));
    }

    /// The smallest file of pages near each other in cost, and none if all are bigger.
    #[test]
    fn the_smallest_file() {
        let mut pages: Vec<(usize, Vec<u8>)> = test_pages().into_iter().map(|p| (bits_cost(&p), p)).collect();
        pages.sort();
        let sizes: Vec<usize> = pages.iter().map(|p| cmd(&p.1).unwrap().0.len()).collect();
        let least = *sizes.iter().min().unwrap();
        let pages: Vec<(usize, &[u8])> = pages.iter().map(|p| (p.0, &p.1[..])).collect();
        let (i, size) = smallest(&pages, usize::MAX, 1).unwrap();
        assert_eq!((sizes[i], size), (least, least));
        assert_eq!(smallest(&pages, least, 1), None);
        for threads in [2, 3, 16] {
            assert_eq!(smallest(&pages, usize::MAX, threads), Some((i, size)));
        }
    }
}
