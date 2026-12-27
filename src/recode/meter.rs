//! A coding's exact size and its stream, all of it counted anew.

use super::codes::{Bits, Care, Code, Tables};
use super::maps::{clusters, map_form, map_symbols, move_to_front, tidy};
use super::symbols::{BLOCK, COPY, FIRST_RING, INSERT, copy_code, distance_alphabet, distance_context, insert_code, turned};
use super::tally::{HEADER, Histogram, Seen, Split, Switches, map_key, number_bits, put_number, sent_map, split_bits};
use super::{Coding, Copy, Page};

/// The symbols of a coding, counted.
#[derive(Default)]
struct Counted {
    literals: Vec<Histogram>,
    commands: Vec<Histogram>,
    distances: Vec<Histogram>,
    literal_split: Split,
    command_split: Split,
    distance_split: Split,
    /// the maps as sent: unused contexts as the one before, clusters in order of first use
    literal_map: Vec<u8>,
    distance_map: Vec<u8>,
    /// the clusters' numbers as sent, and back
    literal_trees: Vec<u8>,
    distance_trees: Vec<u8>,
    extra: u32,
    /// the insert-only command at the end, as (command type, symbol)
    tail: Option<(usize, usize)>,
    used_literal: Vec<bool>,
    used_distance: Vec<bool>,
}

impl Counted {
    /// The counts of the commands' and the distances' trees in use.
    fn told_trees(&self) -> impl Iterator<Item = &[u32]> {
        self.commands.iter().chain(&self.distances).map(|h| &h.counts[..]).filter(|n| n.iter().any(|&n| n > 0))
    }
}

/// What the symbols of a stream cost, in bits.
pub struct Costs {
    /// per page position the literal's, 0 in a copy
    pub literals: Vec<u8>,
    /// per copy: the insert-and-copy symbol, the distance symbol, the extra bits
    pub copies: Vec<(u32, u32, u32)>,
}

/// Measures codings from scratch, and writes them.
#[derive(Default)]
pub struct Meter {
    counted: Counted,
    tables: Tables,
    seen: Seen,
    pub care: Care,
}

/// The type at each place of a page, walked forwards.
struct Walker<'a> {
    blocks: &'a [(u32, u8)],
    k: usize,
}

impl Walker<'_> {
    fn at(&mut self, pos: u32) -> u8 {
        while self.k + 1 < self.blocks.len() && self.blocks[self.k + 1].0 <= pos {
            self.k += 1;
        }
        self.blocks[self.k].1
    }
}

impl Meter {
    /// One with the best codes, as the written file has them.
    pub fn best() -> Meter {
        Meter::with(Care::Best)
    }

    pub fn with(care: Care) -> Meter {
        Meter { care, ..Meter::default() }
    }

    /// Counts the symbols of `c`.
    fn tally(&mut self, page: &Page, c: &Coding) {
        let n = &mut self.counted;
        let alphabet = distance_alphabet(c.postfix, c.direct);
        let sized = |h: &mut Vec<Histogram>, k: usize, size: usize| {
            for x in h.iter_mut().take(k) {
                if x.counts.len() == size { x.clear() } else { *x = Histogram::new(size) }
            }
            while h.len() < k {
                h.push(Histogram::new(size));
            }
        };
        sized(&mut n.literals, clusters(&c.literal_map), 256);
        sized(&mut n.commands, c.command_types(), 704);
        sized(&mut n.distances, clusters(&c.distance_map), alphabet);
        n.literal_split.clear();
        n.command_split.clear();
        n.distance_split.clear();
        n.used_literal.clear();
        n.used_literal.resize(c.modes.len() * 64, false);
        n.used_distance.clear();
        n.used_distance.resize(c.distance_map.len(), false);
        n.extra = 0;
        n.tail = None;
        let mut literal_at = Walker { blocks: &c.literal_blocks, k: 0 };
        let mut command_at = Walker { blocks: &c.command_blocks, k: 0 };
        let mut distance_at = Walker { blocks: &c.distance_blocks, k: 0 };
        let mut ring = FIRST_RING;
        let mut pos = 0u32;
        let end = page.data.len() as u32;
        let mut k = 0;
        while pos < end {
            let copy = c.copies.get(k);
            k += 1;
            let to = copy.map_or(end, |x| x.at);
            // the literals
            for p in pos..to {
                let t = literal_at.at(p) as usize;
                let sent = n.literal_split.add(t as u8);
                let ctx = page.contexts[c.modes[t] as usize][p as usize] as usize;
                n.used_literal[sent * 64 + ctx] = true;
                n.literals[c.literal_map[t * 64 + ctx] as usize].count(0, page.data[p as usize] as usize, true);
            }
            let insert = insert_code(to - pos);
            n.extra += INSERT[insert].1;
            let command = command_at.at(pos) as usize;
            n.command_split.add(command as u8);
            let Some(x) = copy else {
                n.tail = Some((command, insert));
                break;
            };
            let said = x.said();
            let copy_code = copy_code(said);
            n.extra += COPY[copy_code].1;
            let (s, distance) = x.symbols(c, &ring, insert, copy_code);
            n.commands[command].count(1, s, true);
            if let Some((d, _, bits)) = distance {
                let t = distance_at.at(x.at) as usize;
                let sent = n.distance_split.add(t as u8);
                let ctx = distance_context(said);
                n.used_distance[sent * 4 + ctx] = true;
                n.distances[c.distance_map[t * 4 + ctx] as usize].count(2, d, true);
                n.extra += bits;
            }
            ring = turned(&ring, x.distance);
            pos = x.end();
        }
        if let Some((t, insert)) = n.tail {
            let s = n.commands[t].tail_symbol(insert);
            n.commands[t].count(1, s, true);
            n.tail = Some((t, s));
        }
        for s in [&mut n.literal_split, &mut n.command_split, &mut n.distance_split] {
            if s.blocks.is_empty() {
                s.types.push(0);
            }
        }
    }

    /// The bits of `c` that depend on how its copies say their distances: the blocks, the commands and
    /// the distances with their codes, and all extra bits. None if the distance map has other
    /// entries in use than `used`, which is left as those of `c`.
    pub fn told_bits(&mut self, page: &Page, c: &Coding, used: &mut Vec<bool>) -> Option<u32> {
        self.tally(page, c);
        if self.counted.used_distance != *used {
            let was = std::mem::replace(used, self.counted.used_distance.clone());
            if !was.is_empty() {
                *used = was;
                return None;
            }
        }
        let (n, tables, care) = (&self.counted, &mut self.tables, self.care);
        let splits: u32 = [&n.command_split, &n.distance_split].iter().map(|s| split_bits(tables, s, care)).sum();
        Some(n.extra + splits + n.told_trees().map(|h| tables.bits(h, h.len(), care)).sum::<u32>())
    }

    /// The code lengths of the commands' and the distances' trees, as last counted.
    pub fn told_lengths(&mut self) -> [Vec<Vec<u8>>; 2] {
        let (n, tables, care) = (&self.counted, &mut self.tables, self.care);
        [&n.commands, &n.distances].map(|trees| {
            let lengths = |h: &Histogram| tables.code(&h.counts, h.counts.len(), care).0.lengths;
            trees.iter().map(lengths).collect()
        })
    }

    /// Chooses the codes `told_bits` needs for these, all at once.
    pub fn know_told(&mut self, page: &Page, all: &[Coding]) {
        let mut counts = Vec::new();
        for c in all {
            self.tally(page, c);
            counts.extend(self.counted.told_trees().map(<[u32]>::to_vec));
        }
        self.tables.know(counts.iter().map(|n| (&n[..], n.len())));
    }

    /// Counts the symbols of `c` as they are sent.
    fn count(&mut self, page: &Page, c: &Coding) {
        self.tally(page, c);
        let n = &mut self.counted;
        let alphabet = distance_alphabet(c.postfix, c.direct);
        sent_map(&c.literal_map, &n.literal_split.types, 64, &n.used_literal, &mut n.literal_trees, &mut n.literal_map);
        sent_map(&c.distance_map, &n.distance_split.types, 4, &n.used_distance, &mut n.distance_trees, &mut n.distance_map);
        if self.care == Care::Best {
            tidy(&mut self.tables, &mut n.literal_map, &mut n.literal_trees, &n.used_literal);
            tidy(&mut self.tables, &mut n.distance_map, &mut n.distance_trees, &n.used_distance);
            // (the block switches' few codes aren't worth it)
            let trees = [
                (&n.literal_trees, &n.literals, 256),
                (&n.command_split.types, &n.commands, 704),
                (&n.distance_trees, &n.distances, alphabet),
            ];
            self.tables
                .know(trees.iter().flat_map(|&(trees, h, alphabet)| trees.iter().map(move |&t| (&h[t as usize].counts[..], alphabet))));
        }
    }

    /// The exact bits of the stream `c` gives.
    pub fn bits(&mut self, page: &Page, c: &Coding) -> u32 {
        self.count(page, c);
        let (n, tables, seen, care) = (&self.counted, &mut self.tables, &mut self.seen, self.care);
        let mut bits = HEADER + n.extra + 2 + 4 + 2 * n.literal_split.types.len() as u32;
        for s in [&n.literal_split, &n.command_split, &n.distance_split] {
            bits += split_bits(tables, s, care);
        }
        for (map, trees) in [(&n.literal_map, &n.literal_trees), (&n.distance_map, &n.distance_trees)] {
            bits += number_bits(trees.len());
            if trees.len() > 1 {
                bits += seen.get(map_key(map, trees.len(), care), || map_form(tables, map, trees.len(), care).0);
            }
        }
        let alphabet = distance_alphabet(c.postfix, c.direct);
        for (kind, trees, h, alphabet) in [
            (0, &n.literal_trees, &n.literals, 256),
            (1, &n.command_split.types, &n.commands, 704),
            (2, &n.distance_trees, &n.distances, alphabet),
        ] {
            for &t in trees {
                let h = &h[t as usize];
                bits += seen.get(h.key(kind, alphabet) ^ (care as u64) << 62, || tables.bits(&h.counts, alphabet, care));
            }
        }
        bits
    }

    /// The code lengths of `c`'s trees, by their numbers in `c`: literals, commands, distances.
    pub fn lengths(&mut self, page: &Page, c: &Coding) -> [Vec<Vec<u8>>; 3] {
        self.count(page, c);
        let (n, tables, care) = (&self.counted, &mut self.tables, self.care);
        [&n.literals, &n.commands, &n.distances]
            .map(|trees| trees.iter().map(|h| tables.code(&h.counts, h.counts.len(), care).0.lengths).collect())
    }

    /// The bits of the symbols of `c`'s stream.
    pub fn costs(&mut self, page: &Page, c: &Coding) -> Costs {
        self.count(page, c);
        let (n, tables, care) = (&self.counted, &mut self.tables, self.care);
        let alphabet = distance_alphabet(c.postfix, c.direct);
        let mut lengths =
            |h: &[Histogram], alphabet: usize| h.iter().map(|h| tables.code(&h.counts, alphabet, care).0.lengths).collect::<Vec<_>>();
        let (literals, commands, distances) = (lengths(&n.literals, 256), lengths(&n.commands, 704), lengths(&n.distances, alphabet));
        let mut out = Costs { literals: vec![0; page.data.len()], copies: Vec::with_capacity(c.copies.len()) };
        let mut at = [&c.literal_blocks, &c.command_blocks, &c.distance_blocks].map(|blocks| Walker { blocks, k: 0 });
        let mut ring = FIRST_RING;
        let mut pos = 0u32;
        for to in c.copies.iter().map(Some).chain([None]) {
            for p in pos..to.map_or(page.data.len() as u32, |x| x.at) {
                let t = at[0].at(p) as usize;
                let cluster = c.literal_map[t * 64 + page.contexts[c.modes[t] as usize][p as usize] as usize];
                out.literals[p as usize] = literals[cluster as usize][page.data[p as usize] as usize];
            }
            let Some(x) = to else { break };
            let said = x.said();
            let (insert, copy) = (insert_code(x.at - pos), copy_code(said));
            let (s, distance) = x.symbols(c, &ring, insert, copy);
            let mut parts = (u32::from(commands[at[1].at(pos) as usize][s]), 0, INSERT[insert].1 + COPY[copy].1);
            if let Some((d, _, bits)) = distance {
                let cluster = c.distance_map[at[2].at(x.at) as usize * 4 + distance_context(said)];
                parts.1 = u32::from(distances[cluster as usize][d]);
                parts.2 += bits;
            }
            out.copies.push(parts);
            ring = turned(&ring, x.distance);
            pos = x.end();
        }
        out
    }

    /// The stream `c` gives.
    pub fn stream(&mut self, page: &Page, c: &Coding) -> Vec<u8> {
        self.count(page, c);
        let (n, care) = (&self.counted, self.care);
        let mut out = Bits::default();
        // the window, the empty metadata block's header, to the next byte
        out.put(0x0c, 8);
        let len = page.data.len();
        let nibbles = if len <= 1 << 16 { 4 } else { 5 };
        out.put(1, 1);
        out.put(0, 1);
        out.put(nibbles - 4, 2);
        out.put(len as u64 - 1, nibbles as u32 * 4);
        // the block types
        struct Sent {
            /// with the codes of the types and the lengths
            switches: Option<(Switches, Code, Code)>,
            left: u32,
            k: usize,
        }
        let tables = &mut self.tables;
        let mut sent = [&n.literal_split, &n.command_split, &n.distance_split].map(|s| {
            let many = s.types.len();
            put_number(&mut out, many);
            let mut switches = None;
            let left = s.blocks.first().map_or(0, |b| b.1);
            if many > 1 {
                let x = s.switches(tables, care);
                let t = tables.code(&x.type_counts, many + 2, care).0;
                let l = tables.code(&x.length_counts, 26, care).0;
                t.write(&mut out);
                l.write(&mut out);
                l.put(&mut out, x.lengths[0]);
                let (first, bits) = BLOCK[x.lengths[0]];
                out.put(u64::from(left - first), bits);
                switches = Some((x, t, l));
            }
            Sent { switches, left, k: 0 }
        });
        let splits = [&n.literal_split, &n.command_split, &n.distance_split];
        // before a symbol of a stream: its block's switch where one ends; its type as sent
        let mut next = |out: &mut Bits, which: usize| -> usize {
            let s = &mut sent[which];
            if s.left == 0 {
                s.k += 1;
                let (x, t, l) = s.switches.as_ref().unwrap();
                s.left = if s.k + 1 == x.lengths.len() { x.said } else { splits[which].blocks[s.k].1 };
                t.put(out, x.types[s.k - 1]);
                l.put(out, x.lengths[s.k]);
                let (first, bits) = BLOCK[x.lengths[s.k]];
                out.put(u64::from(s.left - first), bits);
            }
            s.left -= 1;
            splits[which].blocks[s.k].0 as usize
        };
        out.put(u64::from(c.postfix), 2);
        out.put(u64::from(c.direct >> c.postfix), 4);
        for &t in &n.literal_split.types {
            out.put(u64::from(c.modes[t as usize]), 2);
        }
        for (map, trees) in [(&n.literal_map, &n.literal_trees), (&n.distance_map, &n.distance_trees)] {
            put_number(&mut out, trees.len());
            if trees.len() > 1 {
                let (_, front, most) = map_form(tables, map, trees.len(), care);
                out.put(u64::from(most > 0), 1);
                if most > 0 {
                    out.put(u64::from(most) - 1, 4);
                }
                let symbols = if front { map_symbols(&move_to_front(map), most) } else { map_symbols(map, most) };
                let alphabet = trees.len() + most as usize;
                let mut counts = vec![0u32; alphabet];
                for s in &symbols {
                    counts[s.0] += 1;
                }
                let code = tables.code(&counts, alphabet, care).0;
                code.write(&mut out);
                for &(s, extra, bits) in &symbols {
                    code.put(&mut out, s);
                    out.put(u64::from(extra), bits);
                }
                out.put(u64::from(front), 1);
            }
        }
        let alphabet = distance_alphabet(c.postfix, c.direct);
        let mut write = |trees: &[u8], h: &[Histogram], alphabet: usize| -> Vec<Code> {
            trees
                .iter()
                .map(|&t| {
                    let code = tables.code(&h[t as usize].counts, alphabet, care).0;
                    code.write(&mut out);
                    code
                })
                .collect()
        };
        let literals = write(&n.literal_trees, &n.literals, 256);
        let commands = write(&n.command_split.types, &n.commands, 704);
        let distances = write(&n.distance_trees, &n.distances, alphabet);
        // the commands
        let mut ring = FIRST_RING;
        let mut pos = 0u32;
        let mut k = 0;
        while (pos as usize) < len {
            let copy = c.copies.get(k);
            k += 1;
            let to = copy.map_or(len as u32, |x| x.at);
            let insert = insert_code(to - pos);
            let t = next(&mut out, 1);
            let insert_extra = (u64::from(to - pos - INSERT[insert].0), INSERT[insert].1);
            let mut distance = None;
            match copy {
                None => {
                    commands[t].put(&mut out, n.tail.unwrap().1);
                    out.put(insert_extra.0, insert_extra.1);
                }
                Some(x) => {
                    let said = x.said();
                    let code = copy_code(said);
                    let (s, d) = x.symbols(c, &ring, insert, code);
                    commands[t].put(&mut out, s);
                    out.put(insert_extra.0, insert_extra.1);
                    out.put(u64::from(said - COPY[code].0), COPY[code].1);
                    distance = d.map(|d| (d, distance_context(said)));
                    ring = turned(&ring, x.distance);
                }
            }
            for p in pos..to {
                let t = next(&mut out, 0);
                let mode = c.modes[n.literal_split.types[t] as usize] as usize;
                let tree = n.literal_map[t * 64 + page.contexts[mode][p as usize] as usize] as usize;
                literals[tree].put(&mut out, page.data[p as usize] as usize);
            }
            if let Some(((d, extra, bits), ctx)) = distance {
                let t = next(&mut out, 2);
                distances[n.distance_map[t * 4 + ctx] as usize].put(&mut out, d);
                out.put(u64::from(extra), bits);
            }
            pos = copy.map_or(len as u32, Copy::end);
        }
        out.bytes
    }
}
