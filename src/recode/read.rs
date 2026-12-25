//! A Brotli stream's choices read back (RFC 7932).

use super::codes::{LENGTH_ORDER, codes, symbol_bits};
use super::dictionary::word_bytes;
use super::maps::clusters;
use super::symbols::{BLOCK, COPY, FAR, FIRST_RING, INSERT, context, copy_code, distance_alphabet, distance_context, insert_code, turned};
use super::{Blocks, Coding, Copy, Word};

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn get(&mut self, n: u32) -> Option<u32> {
        let mut v = 0;
        for k in 0..n {
            let b = *self.bytes.get(self.at >> 3)?;
            v |= u32::from(b >> (self.at & 7) & 1) << k;
            self.at += 1;
        }
        Some(v)
    }
    /// A number of types or trees.
    fn number(&mut self) -> Option<usize> {
        if self.get(1)? == 0 {
            return Some(1);
        }
        let n = self.get(3)?;
        Some((1 << n) + 1 + self.get(n)? as usize)
    }
}

/// A prefix code to read with: per length its codes' symbols.
struct Decoder {
    /// (length, reversed code) to symbol
    table: std::collections::HashMap<(u32, u16), usize>,
    single: Option<usize>,
}

impl Decoder {
    fn new(lengths: &[u8]) -> Decoder {
        let used: Vec<usize> = (0..lengths.len()).filter(|&s| lengths[s] != 0).collect();
        let values = codes(lengths);
        Decoder {
            single: (used.len() == 1).then(|| used[0]),
            table: used.iter().map(|&s| ((u32::from(lengths[s]), values[s]), s)).collect(),
        }
    }
    fn get(&self, r: &mut Reader) -> Option<usize> {
        if let Some(s) = self.single {
            return Some(s);
        }
        let mut code = 0u16;
        for n in 1..16 {
            code |= (r.get(1)? as u16) << (n - 1);
            if let Some(&s) = self.table.get(&(n, code)) {
                return Some(s);
            }
        }
        None
    }
    fn read(r: &mut Reader, alphabet: usize) -> Option<Decoder> {
        let skip = r.get(2)?;
        let mut lengths = vec![0u8; alphabet];
        if skip == 1 {
            let n = r.get(2)? as usize + 1;
            let mut symbols = Vec::new();
            for _ in 0..n {
                symbols.push(r.get(symbol_bits(alphabet))? as usize);
            }
            let uneven = n == 4 && r.get(1)? == 1;
            let form: &[u8] = match (n, uneven) {
                (1, _) => &[1],
                (2, _) => &[1, 1],
                (3, _) => &[1, 2, 2],
                (_, false) => &[2, 2, 2, 2],
                (_, true) => &[1, 2, 3, 3],
            };
            for (&s, &l) in symbols.iter().zip(form) {
                *lengths.get_mut(s)? = l;
            }
            return Some(Decoder::new(&lengths));
        }
        let mut of = [0u8; 18];
        let mut space = 32i32;
        for &k in &LENGTH_ORDER[skip as usize..] {
            // 00 0, 01 (read first bit first) 4, 10 3, 110 2, 1110 1, 1111 5
            let l = match r.get(2)? {
                0 => 0,
                1 => 4,
                2 => 3,
                _ if r.get(1)? == 0 => 2,
                _ if r.get(1)? == 0 => 1,
                _ => 5,
            };
            of[k] = l;
            if l != 0 {
                space -= 32 >> l;
                if space <= 0 {
                    break;
                }
            }
        }
        let code = Decoder::new(&of);
        let (mut k, mut space, mut last) = (0, 1i32 << 15, 8u8);
        let (mut run, mut run_of) = (0usize, 0u8);
        while space > 0 && k < alphabet {
            let s = code.get(r)? as u8;
            if s < 16 {
                (run, run_of) = (0, 0);
                lengths[k] = s;
                k += 1;
                if s != 0 {
                    last = s;
                    space -= 1 << (15 - s);
                }
                continue;
            }
            let bits = if s == 16 { 2 } else { 3 };
            if run_of != s {
                (run, run_of) = (0, s);
            }
            let before = run;
            if run > 0 {
                run = (run - 2) << bits;
            }
            run += r.get(bits)? as usize + 3;
            for _ in before..run {
                *lengths.get_mut(k)? = if s == 16 { last } else { 0 };
                k += 1;
                if s == 16 {
                    space -= 1 << (15 - last);
                }
            }
        }
        (space == 0).then(|| Decoder::new(&lengths))
    }
}

/// The block types of one symbol stream while it is read.
struct Types {
    many: usize,
    codes: Option<(Decoder, Decoder)>,
    left: u32,
    last: usize,
    before: usize,
}

impl Types {
    fn read(r: &mut Reader) -> Option<Types> {
        let many = r.number()?;
        let mut t = Types { many, codes: None, left: u32::MAX, last: 0, before: 1 };
        if many > 1 {
            let codes = (Decoder::read(r, many + 2)?, Decoder::read(r, 26)?);
            t.left = Self::length(&codes.1, r)?;
            t.codes = Some(codes);
        }
        Some(t)
    }
    fn length(d: &Decoder, r: &mut Reader) -> Option<u32> {
        let (first, bits) = BLOCK[d.get(r)?];
        Some(first + r.get(bits)?)
    }
    /// The type of the next symbol, which starts at `pos`; notes in `blocks` where it changes.
    fn next(&mut self, r: &mut Reader, pos: usize, blocks: &mut Blocks) -> Option<usize> {
        if self.left == 0 {
            let codes = self.codes.as_ref()?;
            let t = match codes.0.get(r)? {
                0 => self.before,
                1 => (self.last + 1) % self.many,
                s => s - 2,
            };
            (self.before, self.last) = (self.last, t);
            self.left = Self::length(&codes.1, r)?;
        }
        self.left -= 1;
        if blocks.last().is_none_or(|b| b.1 as usize != self.last) {
            blocks.push((if blocks.is_empty() { 0 } else { pos as u32 }, self.last as u8));
        }
        Some(self.last)
    }
}

fn context_map(r: &mut Reader, size: usize) -> Option<Vec<u8>> {
    let trees = r.number()?;
    if trees == 1 {
        return Some(vec![0; size]);
    }
    let most = if r.get(1)? == 1 { r.get(4)? + 1 } else { 0 };
    let code = Decoder::read(r, trees + most as usize)?;
    let mut map = Vec::with_capacity(size);
    while map.len() < size {
        let s = code.get(r)?;
        if s == 0 {
            map.push(0);
        } else if s <= most as usize {
            let n = (1 << s) + r.get(s as u32)? as usize;
            map.resize(map.len() + n, 0);
        } else {
            map.push((s - most as usize) as u8);
        }
    }
    if r.get(1)? == 1 {
        let mut order: Vec<u8> = (0..=255).collect();
        for v in &mut map {
            let x = order.remove(*v as usize);
            order.insert(0, x);
            *v = x;
        }
    }
    (map.len() == size).then_some(map)
}

/// The choices of `stream`, which must decode to `data`: the empty metadata block, then one
/// compressed metablock. None for any other stream.
pub fn read(stream: &[u8], data: &[u8]) -> Option<Coding> {
    if stream.first() != Some(&0x0c) || data.is_empty() {
        return None;
    }
    let mut r = Reader { bytes: stream, at: 8 };
    let last = r.get(1)? == 1;
    if last && r.get(1)? == 1 {
        return None;
    }
    let nibbles = r.get(2)? + 4;
    if nibbles == 7 || r.get(nibbles * 4)? as usize + 1 != data.len() || (!last && r.get(1)? == 1) {
        return None;
    }
    let mut types = [Types::read(&mut r)?, Types::read(&mut r)?, Types::read(&mut r)?];
    let postfix = r.get(2)?;
    let direct = r.get(4)? << postfix;
    let mut modes = Vec::new();
    for _ in 0..types[0].many {
        modes.push(r.get(2)? as u8);
    }
    let literal_map = context_map(&mut r, 64 * types[0].many)?;
    let distance_map = context_map(&mut r, 4 * types[2].many)?;
    let alphabet = distance_alphabet(postfix, direct);
    let mut some = |n: usize, alphabet: usize| (0..n).map(|_| Decoder::read(&mut r, alphabet)).collect::<Option<Vec<_>>>();
    let literals = some(clusters(&literal_map), 256)?;
    let commands = some(types[1].many, 704)?;
    let distances = some(clusters(&distance_map), alphabet)?;
    let mut blocks: [Blocks; 3] = Default::default();
    let mut copies = Vec::new();
    let plain = Coding { postfix, direct, ..Coding::plain() };
    // the last distances, and those of the coding
    let (mut ring, mut last) = (FIRST_RING, FIRST_RING);
    let mut pos = 0usize;
    while pos < data.len() {
        let t = types[1].next(&mut r, pos, &mut blocks[1])?;
        let s = commands[t].get(&mut r)?;
        // the cell's high bits of the insert and the copy code
        let (i, c) = [(0, 0), (0, 1), (0, 0), (0, 1), (1, 0), (1, 1), (0, 2), (2, 0), (1, 2), (2, 1), (2, 2)][s >> 6];
        let (insert, copy) = (INSERT[i << 3 | (s >> 3 & 7)], COPY[c << 3 | (s & 7)]);
        let inserted = insert.0 + r.get(insert.1)?;
        let len = copy.0 + r.get(copy.1)?;
        for _ in 0..inserted {
            let t = types[0].next(&mut r, pos, &mut blocks[0])?;
            let ctx = context(modes[t], if pos > 0 { data[pos - 1] } else { 0 }, if pos > 1 { data[pos - 2] } else { 0 });
            let b = literals[literal_map[t * 64 + ctx as usize] as usize].get(&mut r)?;
            if data.get(pos).copied() != Some(b as u8) {
                return None;
            }
            pos += 1;
        }
        if pos >= data.len() {
            break;
        }
        let d = if s < 128 {
            0
        } else {
            let t = types[2].next(&mut r, pos, &mut blocks[2])?;
            distances[distance_map[t * 4 + distance_context(len)] as usize].get(&mut r)? as u32
        };
        let distance = match d {
            0..=3 => ring[d as usize],
            4..=15 => {
                let off = [-1i32, 1, -2, 2, -3, 3][(d as usize - 4) % 6];
                ring[(d as usize - 4) / 6].checked_add_signed(off)?
            }
            _ if d < 16 + direct => d - 15,
            _ => {
                let v = d - 16 - direct;
                let (high, low) = (v >> postfix, v & ((1 << postfix) - 1));
                let bits = 1 + (high >> 1);
                let offset = ((2 + (high & 1)) << bits) - 4;
                ((offset + r.get(bits)?) << postfix) + low + direct + 1
            }
        };
        let at = pos as u32;
        if distance as usize > pos {
            let word = Word { len: u8::try_from(len).ok()?, id: distance - at - 1 };
            let bytes = word_bytes(word)?;
            if !data[pos..].starts_with(&bytes) {
                return None;
            }
            pos += bytes.len();
            copies.push(Copy { at, len: bytes.len() as u32, distance: 0, word, name: 0 });
        } else {
            if d != 0 {
                ring = [distance, ring[0], ring[1], ring[2]];
            }
            for _ in 0..len {
                if data.get(pos)? != data.get(pos - distance as usize)? {
                    return None;
                }
                pos += 1;
            }
            let mut copy = Copy { at, len, distance, word: Word::default(), name: 0 };
            // by another symbol than the first that names it, if the coding can say that: a stream may have
            // the last distance as a new one, which makes its last distances others than the coding's
            let symbols = |x: &Copy| {
                let (s, distance) = x.symbols(&plain, &last, insert_code(inserted), copy_code(len));
                (s, distance.map(|x| x.0))
            };
            let named = Copy { name: if d < 16 { d as u8 + 1 } else { FAR }, ..copy };
            if s >= 128 && symbols(&named) != symbols(&copy) && symbols(&named) == (s, Some(d as usize)) {
                copy = named;
            }
            last = turned(&last, distance);
            copies.push(copy);
        }
    }
    let [mut literal_blocks, command_blocks, mut distance_blocks] = blocks;
    for b in [&mut literal_blocks, &mut distance_blocks] {
        if b.is_empty() {
            b.push((0, 0));
        }
    }
    (pos == data.len()).then_some(Coding {
        postfix,
        direct,
        copies,
        literal_blocks,
        command_blocks,
        distance_blocks,
        modes,
        literal_map,
        distance_map,
    })
}
