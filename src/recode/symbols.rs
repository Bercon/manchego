//! What a command says as symbols of the three alphabets (RFC 7932): the length codes, the
//! insert-and-copy symbols, the literals' contexts, the distances' symbols.

use brotli::enc::histogram::{Context, ContextType};
use std::sync::LazyLock;

/// Insert length codes: the first length and the extra bits.
pub const INSERT: [(u32, u32); 24] = [
    (0, 0),
    (1, 0),
    (2, 0),
    (3, 0),
    (4, 0),
    (5, 0),
    (6, 1),
    (8, 1),
    (10, 2),
    (14, 2),
    (18, 3),
    (26, 3),
    (34, 4),
    (50, 4),
    (66, 5),
    (98, 5),
    (130, 6),
    (194, 7),
    (322, 8),
    (578, 9),
    (1090, 10),
    (2114, 12),
    (6210, 14),
    (22594, 24),
];
/// Copy length codes.
pub const COPY: [(u32, u32); 24] = [
    (2, 0),
    (3, 0),
    (4, 0),
    (5, 0),
    (6, 0),
    (7, 0),
    (8, 0),
    (9, 0),
    (10, 1),
    (12, 1),
    (14, 2),
    (18, 2),
    (22, 3),
    (30, 3),
    (38, 4),
    (54, 4),
    (70, 5),
    (102, 5),
    (134, 6),
    (198, 7),
    (326, 8),
    (582, 9),
    (1094, 10),
    (2118, 24),
];
/// Block length codes.
pub const BLOCK: [(u32, u32); 26] = [
    (1, 2),
    (5, 2),
    (9, 2),
    (13, 2),
    (17, 3),
    (25, 3),
    (33, 3),
    (41, 3),
    (49, 4),
    (65, 4),
    (81, 4),
    (97, 4),
    (113, 5),
    (145, 5),
    (177, 5),
    (209, 5),
    (241, 6),
    (305, 6),
    (369, 7),
    (497, 8),
    (753, 9),
    (1265, 10),
    (2289, 11),
    (4337, 12),
    (8433, 13),
    (16625, 24),
];

/// The code of `v` in a table of (first value, extra bits).
pub fn code_of(table: &[(u32, u32)], v: u32) -> usize {
    table.partition_point(|&(first, _)| first <= v) - 1
}

/// `code_of` for the insert and the copy lengths, the common ones looked up.
pub fn insert_code(v: u32) -> usize {
    static LOW: [u8; 256] = low_codes(&INSERT);
    LOW.get(v as usize).map_or_else(|| code_of(&INSERT, v), |&c| c as usize)
}

pub const COPY_CODES: [u8; 256] = low_codes(&COPY);

pub fn copy_code(v: u32) -> usize {
    static LOW: [u8; 256] = COPY_CODES;
    LOW.get(v as usize).map_or_else(|| code_of(&COPY, v), |&c| c as usize)
}

const fn low_codes(table: &[(u32, u32); 24]) -> [u8; 256] {
    let mut out = [0; 256];
    let mut v = 0;
    let mut c = 0;
    while v < 256 {
        while c + 1 < 24 && table[c + 1].0 <= v as u32 {
            c += 1;
        }
        out[v] = c as u8;
        v += 1;
    }
    out
}

/// The insert-and-copy symbol of two length codes; under 128 the distance is the last one, unsaid.
pub const fn command_symbol(insert: usize, copy: usize, last_distance: bool) -> usize {
    let low = (copy & 7) | (insert & 7) << 3;
    if last_distance && insert < 8 && copy < 16 {
        return if copy < 8 { low } else { low | 64 };
    }
    // the cells of RFC 7932 section 5, by the high bits of both codes
    let cell = [[2, 3, 6], [4, 5, 8], [7, 9, 10]][insert >> 3][copy >> 3];
    cell << 6 | low
}

/// The literal contexts of a mode (LSB6, MSB6, UTF8, signed).
pub fn context(mode: u8, p1: u8, p2: u8) -> u8 {
    let mode =
        [ContextType::CONTEXT_LSB6, ContextType::CONTEXT_MSB6, ContextType::CONTEXT_UTF8, ContextType::CONTEXT_SIGNED][mode as usize];
    Context(p1, p2, mode)
}

/// Per mode what the last byte says of a context, and what the one before that does.
static CONTEXT_PARTS: LazyLock<[([u8; 256], [u8; 256]); 4]> = LazyLock::new(|| {
    [0, 1, 2, 3].map(|mode| (std::array::from_fn(|b| context(mode, b as u8, 0)), std::array::from_fn(|b| context(mode, 0, b as u8))))
});

/// The context of the place `p` of the page.
pub fn context_at(mode: u8, data: &[u8], p: usize) -> u8 {
    let (last, before) = &CONTEXT_PARTS[mode as usize];
    let byte = |back: usize| p.checked_sub(back).map_or(0, |q| data[q]) as usize;
    last[byte(1)] | before[byte(2)]
}

/// The context of each place of the page.
pub fn contexts(mode: u8, data: &[u8]) -> Vec<u8> {
    let (last, before) = &CONTEXT_PARTS[mode as usize];
    let mut out = Vec::with_capacity(data.len());
    out.extend(data.iter().take(1).map(|_| last[0]));
    out.extend(data.iter().take(data.len().min(2).saturating_sub(1)).map(|&b| last[b as usize]));
    out.extend(data[..data.len().max(1) - 1].windows(2).map(|w| last[w[1] as usize] | before[w[0] as usize]));
    out
}

/// The distance symbols' alphabet.
pub fn distance_alphabet(postfix: u32, direct: u32) -> usize {
    (16 + direct + (48 << postfix)) as usize
}

/// Which of a distance block type's four contexts a copy said to be this long has.
#[inline]
pub fn distance_context(said: u32) -> usize {
    (said as usize - 2).min(3)
}

/// The extra bits of a distance symbol.
pub fn distance_extra(symbol: usize, postfix: u32, direct: u32) -> u32 {
    (symbol as u32).checked_sub(16 + direct).map_or(0, |s| 1 + (s >> (postfix + 1)))
}

/// A distance's symbol and extra bits (value, count), with the last distances (newest first).
pub fn distance_symbol(d: u32, ring: &[u32; 4], postfix: u32, direct: u32) -> (usize, u32, u32) {
    // most are far from all four: told by one branch
    let by = |r: u32| d.wrapping_sub(r).wrapping_add(3) <= 6;
    if !(by(ring[0]) | by(ring[1]) | (d == ring[2]) | (d == ring[3])) {
        return long_distance_symbol(d, postfix, direct);
    }
    for (k, &r) in ring.iter().enumerate() {
        if d == r {
            return (k, 0, 0);
        }
    }
    // the last two distances, 3 less to 3 more
    for (base, r) in [(4, ring[0]), (10, ring[1])] {
        if let Some(k) = [4, 2, 0, 0, 1, 3, 5].get(d.wrapping_sub(r).wrapping_add(3) as usize) {
            return (base + k, 0, 0);
        }
    }
    long_distance_symbol(d, postfix, direct)
}

/// `Copy::name` of a distance said by its own symbol, though one for the last distances names it.
pub const FAR: u8 = 17;

/// `distance_symbol` with the symbol of a name (`Copy::name`) if that stands for the distance there. The
/// last one is always symbol 0: by any other it would count as a new one.
#[cold]
pub fn named_distance(d: u32, name: u8, ring: &[u32; 4], postfix: u32, direct: u32) -> (usize, u32, u32) {
    if d != ring[0] {
        if name == FAR {
            return long_distance_symbol(d, postfix, direct);
        }
        let symbol = usize::from(name) - 1;
        let stands = if symbol < 4 {
            ring[symbol] == d
        } else {
            ring[(symbol - 4) / 6].checked_add_signed([-1, 1, -2, 2, -3, 3][(symbol - 4) % 6]) == Some(d)
        };
        if stands {
            return (symbol, 0, 0);
        }
    }
    distance_symbol(d, ring, postfix, direct)
}

pub fn long_distance_symbol(d: u32, postfix: u32, direct: u32) -> (usize, u32, u32) {
    if d <= direct {
        return (15 + d as usize, 0, 0);
    }
    let v = d - 1 - direct;
    let low = v & ((1 << postfix) - 1);
    let x = (v >> postfix) + 4;
    let bits = x.ilog2() - 1;
    let high = 2 * (bits - 1) + (x >> bits & 1);
    ((16 + direct + (high << postfix | low)) as usize, x & ((1 << bits) - 1), bits)
}

/// The distances the first copies may name without them having been used.
pub const FIRST_RING: [u32; 4] = [4, 11, 15, 16];

/// The last distances after a copy from `d` back (0: a word).
pub fn turned(ring: &[u32; 4], d: u32) -> [u32; 4] {
    if d == 0 || d == ring[0] { *ring } else { [d, ring[0], ring[1], ring[2]] }
}
