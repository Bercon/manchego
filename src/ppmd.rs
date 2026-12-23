//! PPMd variant I (Ppmd8, ZIP method 98), the compressor of `output.server: zip`: what Windows'
//! own tar.exe (libarchive) unpacks. It predicts each byte from the up to `order` bytes before it,
//! with a model the decoder builds as well, so a page has one coding per order and an encoder has
//! next to nothing to choose: the search changes the page. `bits` is the size of a page, summed up
//! without coding it, and `encode` its stream.
//!
//! The model follows libarchive's archive_ppmd8.c (Dmitry Shkarin's PPMd var.I, Igor Pavlov's C
//! version, both public domain) step by step: every count and every rounding is part of the format.
//! Only the memory is other: the format's model has a fixed arena and starts over when that is
//! full. Here nothing is ever freed, and `encode` asks for an arena big enough for all of it.

const MAX_FREQ: u32 = 124;
const PERIOD_BITS: u32 = 7;
const EXP_ESCAPE: [u8; 16] = [25, 14, 9, 7, 5, 5, 4, 4, 4, 3, 3, 3, 2, 2, 2, 2];
const INIT_BIN_ESC: [u32; 8] = [0x3CDD, 0x1F3F, 0x59BF, 0x48F3, 0x64A1, 0x5ABC, 0x6632, 0x6051];
/// The orders the format has.
pub const ORDERS: std::ops::RangeInclusive<usize> = 2..=16;
/// A successor below it is a place in the text (0: none), else a context.
const CONTEXTS: u32 = 1 << 24;
const NONE: u32 = u32::MAX;

#[derive(Clone, Copy, Default)]
struct Symbol {
    symbol: u8,
    freq: u8,
    successor: u32,
}

/// A context: the symbols seen after the same few bytes, `last` + 1 of them from `stats` on, and
/// the context a byte shorter.
#[derive(Clone, Copy)]
struct Context {
    last: u8,
    flags: u8,
    total: u16,
    stats: u32,
    suffix: u32,
}

/// The estimate of an escape's frequency.
#[derive(Clone, Copy, Default)]
struct Escape {
    sum: u16,
    shift: u8,
    count: u8,
}

/// Takes the model's intervals: `start` and `size` out of `total`.
trait Coder {
    fn code(&mut self, start: u32, size: u32, total: u32);
    /// out of 1 << 14
    fn code_binary(&mut self, start: u32, size: u32);
}

/// The size alone, in bits.
struct Bits<'a> {
    log2: &'a [f32],
    bits: f64,
}

impl Bits<'_> {
    fn log(&self, x: u32) -> f32 {
        self.log2.get(x as usize).copied().unwrap_or_else(|| (x as f32).log2())
    }
}

impl Coder for Bits<'_> {
    #[inline]
    fn code(&mut self, _: u32, size: u32, total: u32) {
        self.bits += f64::from(self.log(total) - self.log(size));
    }
    #[inline]
    fn code_binary(&mut self, _: u32, size: u32) {
        self.bits += f64::from(14.0 - self.log(size));
    }
}

/// Subbotin's carryless range coder.
struct Range {
    low: u32,
    range: u32,
    out: Vec<u8>,
}

impl Range {
    fn normalize(&mut self) {
        loop {
            if self.low ^ self.low.wrapping_add(self.range) >= 1 << 24 {
                if self.range >= 1 << 15 {
                    return;
                }
                self.range = self.low.wrapping_neg() & ((1 << 15) - 1);
            }
            self.out.push((self.low >> 24) as u8);
            self.range <<= 8;
            self.low <<= 8;
        }
    }
}

impl Coder for Range {
    fn code(&mut self, start: u32, size: u32, total: u32) {
        self.range /= total;
        self.low = self.low.wrapping_add(start * self.range);
        self.range *= size;
        self.normalize();
    }
    fn code_binary(&mut self, start: u32, size: u32) {
        self.range >>= 14;
        self.low = self.low.wrapping_add(start * self.range);
        self.range *= size;
        self.normalize();
    }
}

/// Units of 12 bytes to a block size, as the format's arena has them (for the memory it takes).
fn block_units(units: usize) -> usize {
    match units {
        0..=4 => units,
        5..=12 => units.next_multiple_of(2),
        13..=24 => units.div_ceil(3) * 3,
        _ => units.next_multiple_of(4),
    }
}

/// The tables that never change.
struct Tables {
    /// the class of a number of symbols, or of a frequency
    class: [u8; 260],
    log2: Vec<f32>,
    binary: [[u16; 64]; 25],
    escapes: [[Escape; 32]; 24],
}

fn tables() -> &'static Tables {
    static TABLES: std::sync::OnceLock<Tables> = std::sync::OnceLock::new();
    TABLES.get_or_init(|| {
        let mut class = [0u8; 260];
        let (mut m, mut k) = (5u32, 1);
        for (i, c) in class.iter_mut().enumerate() {
            if i < 5 {
                *c = i as u8;
                continue;
            }
            *c = m as u8;
            k -= 1;
            if k == 0 {
                m += 1;
                k = m - 4;
            }
        }
        let mut binary = [[0u16; 64]; 25];
        let mut i = 0;
        for (m, row) in binary.iter_mut().enumerate() {
            while usize::from(class[i]) == m {
                i += 1;
            }
            for (k, v) in row.iter_mut().enumerate() {
                *v = ((1 << 14) - INIT_BIN_ESC[k % 8] / (i as u32 + 1)) as u16;
            }
        }
        let mut escapes = [[Escape::default(); 32]; 24];
        let mut i = 0;
        for (m, row) in escapes.iter_mut().enumerate() {
            while usize::from(class[i + 3]) == m + 3 {
                i += 1;
            }
            let shift = (PERIOD_BITS - 4) as u8;
            row.fill(Escape { sum: ((2 * i + 5) << shift) as u16, shift, count: 7 });
        }
        let log2 = (0..8192).map(|x| (x as f32).log2()).collect();
        Tables { class, log2, binary, escapes }
    })
}

/// The model. Kept from page to page for its memory (`start` clears it).
pub struct Model {
    text: Vec<u8>,
    symbols: Vec<Symbol>,
    contexts: Vec<Context>,
    escapes: [[Escape; 32]; 24],
    binary: [[u16; 64]; 25],
    /// the context the next byte is looked for in, and the longest one
    min: u32,
    max: u32,
    /// the symbol just coded (in `symbols`)
    found: u32,
    order: u32,
    order_fall: u32,
    init_esc: u32,
    prev_success: u32,
    run_length: i32,
    init_run: i32,
    /// the bytes excluded by an escape, marked with the number of the coded byte
    masked: [u32; 256],
    mark: u32,
    /// the arena's 12-byte units used, had none been freed
    units: usize,
}

impl Default for Model {
    fn default() -> Model {
        Model {
            text: Vec::new(),
            symbols: Vec::new(),
            contexts: Vec::new(),
            escapes: [[Escape::default(); 32]; 24],
            binary: [[0; 64]; 25],
            min: 0,
            max: 0,
            found: 0,
            order: 0,
            order_fall: 0,
            init_esc: 0,
            prev_success: 0,
            run_length: 0,
            init_run: 0,
            masked: [0; 256],
            mark: 0,
            units: 0,
        }
    }
}

impl Model {
    fn start(&mut self, order: usize) {
        let t = tables();
        self.text.clear();
        // (place 0 is no place)
        self.text.push(0);
        self.symbols.clear();
        self.symbols.extend((0..=255).map(|symbol| Symbol { symbol, freq: 1, successor: 0 }));
        self.contexts.clear();
        self.contexts.push(Context { last: 255, flags: 0, total: 257, stats: 0, suffix: NONE });
        self.escapes = t.escapes;
        self.binary = t.binary;
        (self.min, self.max, self.found) = (0, 0, 0);
        self.order = order as u32;
        self.order_fall = self.order;
        self.init_run = -(order.min(12) as i32) - 1;
        self.run_length = self.init_run;
        self.prev_success = 0;
        self.init_esc = 0;
        self.masked = [0; 256];
        self.mark = 0;
        self.units = 129;
    }

    #[inline]
    fn ctx(&self, c: u32) -> &Context {
        &self.contexts[c as usize]
    }

    #[inline]
    fn sym(&mut self, s: u32) -> &mut Symbol {
        &mut self.symbols[s as usize]
    }

    /// The place of a symbol the context has.
    #[inline]
    fn find(&self, c: u32, symbol: u8) -> u32 {
        let mut s = self.ctx(c).stats;
        while self.symbols[s as usize].symbol != symbol {
            s += 1;
        }
        s
    }

    /// Codes a byte, or with None the end of the page: escapes out of every context.
    fn code(&mut self, symbol: Option<u8>, coder: &mut impl Coder) {
        let c = *self.ctx(self.min);
        self.mark += 1;
        if c.last != 0 {
            let (first, n) = (c.stats as usize, usize::from(c.last) + 1);
            let total = u32::from(c.total);
            let stats = &self.symbols[first..first + n];
            if Some(stats[0].symbol) == symbol {
                coder.code(0, stats[0].freq.into(), total);
                self.found = c.stats;
                self.update_first();
                return;
            }
            self.prev_success = 0;
            let mut sum = u32::from(stats[0].freq);
            for (i, s) in stats.iter().enumerate().skip(1) {
                if Some(s.symbol) == symbol {
                    coder.code(sum, s.freq.into(), total);
                    self.found = (first + i) as u32;
                    self.update_other();
                    return;
                }
                sum += u32::from(s.freq);
            }
            coder.code(sum, total - sum, total);
            for s in stats {
                self.masked[usize::from(s.symbol)] = self.mark;
            }
        } else {
            let s = self.symbols[c.stats as usize];
            let class = usize::from(tables().class[usize::from(s.freq) - 1]);
            let many = match self.ctx(c.suffix).last {
                0 => 0,
                1 => 2,
                2..=10 => 4,
                _ => 6,
            };
            let at = many + self.prev_success + u32::from(c.flags) + (self.run_length >> 26 & 0x20) as u32;
            let p = &mut self.binary[class][at as usize];
            let prob = u32::from(*p);
            let mean = (prob + (1 << (PERIOD_BITS - 2))) >> PERIOD_BITS;
            if Some(s.symbol) == symbol {
                *p = (prob + (1 << PERIOD_BITS) - mean) as u16;
                coder.code_binary(0, prob);
                self.found = c.stats;
                self.sym(c.stats).freq += u8::from(s.freq < 196);
                self.prev_success = 1;
                self.run_length += 1;
                self.next_context();
                return;
            }
            *p = (prob - mean) as u16;
            self.init_esc = u32::from(EXP_ESCAPE[((prob - mean) >> 10) as usize]);
            coder.code_binary(prob, (1 << 14) - prob);
            self.masked[usize::from(s.symbol)] = self.mark;
            self.prev_success = 0;
        }
        loop {
            let masked = self.ctx(self.min).last;
            loop {
                self.order_fall += 1;
                let up = self.ctx(self.min).suffix;
                if up == NONE {
                    return;
                }
                self.min = up;
                if self.ctx(up).last != masked {
                    break;
                }
            }
            let c = *self.ctx(self.min);
            // the escape's frequency, by how such contexts escaped before
            let mut slot = None;
            let mut escape = 1;
            if c.last != 255 {
                let n = u32::from(c.last);
                let i = usize::from(tables().class[n as usize + 2]) - 3;
                let j = usize::from(u32::from(c.total) > 11 * (n + 1)) + 2 * usize::from(2 * n < u32::from(self.ctx(c.suffix).last) + u32::from(masked)) + usize::from(c.flags);
                let e = &mut self.escapes[i][j];
                let r = e.sum >> e.shift;
                e.sum = e.sum.wrapping_sub(r);
                escape = u32::from(r.max(1));
                slot = Some((i, j));
            }
            let first = c.stats as usize;
            let (mut sum, mut found) = (0, None);
            for (i, s) in self.symbols[first..first + usize::from(c.last) + 1].iter().enumerate() {
                if self.masked[usize::from(s.symbol)] == self.mark {
                    continue;
                }
                if Some(s.symbol) == symbol {
                    found = Some((i, sum, u32::from(s.freq)));
                }
                sum += u32::from(s.freq);
            }
            if let Some((i, low, freq)) = found {
                coder.code(low, freq, sum + escape);
                if let Some((a, b)) = slot {
                    let e = &mut self.escapes[a][b];
                    if u32::from(e.shift) < PERIOD_BITS {
                        e.count = e.count.wrapping_sub(1);
                        if e.count == 0 {
                            e.sum <<= 1;
                            e.count = (3u32 << e.shift) as u8;
                            e.shift += 1;
                        }
                    }
                }
                self.found = (first + i) as u32;
                self.add_to_found();
                self.run_length = self.init_run;
                self.update_model();
                self.min = self.max;
                return;
            }
            coder.code(sum, escape, sum + escape);
            if let Some((a, b)) = slot {
                let e = &mut self.escapes[a][b];
                e.sum = e.sum.wrapping_add((sum + escape) as u16);
            }
            for i in first..first + usize::from(c.last) + 1 {
                self.masked[usize::from(self.symbols[i].symbol)] = self.mark;
            }
        }
    }

    /// 4 more for the symbol found, its context rescaled when that is too many.
    fn add_to_found(&mut self) {
        self.contexts[self.min as usize].total += 4;
        let found = self.found;
        let s = self.sym(found);
        s.freq += 4;
        if u32::from(s.freq) > MAX_FREQ {
            self.rescale();
        }
    }

    fn update_first(&mut self) {
        let success = 2 * u32::from(self.symbols[self.found as usize].freq) >= u32::from(self.ctx(self.min).total);
        self.prev_success = success.into();
        self.run_length += i32::from(success);
        self.add_to_found();
        self.next_context();
    }

    fn update_other(&mut self) {
        let f = self.found as usize;
        self.symbols[f].freq += 4;
        self.contexts[self.min as usize].total += 4;
        if self.symbols[f].freq > self.symbols[f - 1].freq {
            self.symbols.swap(f, f - 1);
            self.found -= 1;
            if u32::from(self.symbols[f - 1].freq) > MAX_FREQ {
                self.rescale();
            }
        }
        self.next_context();
    }

    fn next_context(&mut self) {
        let next = self.symbols[self.found as usize].successor;
        if self.order_fall == 0 && next >= CONTEXTS {
            self.max = next - CONTEXTS;
        } else {
            self.update_model();
        }
        self.min = self.max;
    }

    fn rescale(&mut self) {
        let c = *self.ctx(self.min);
        let first = c.stats as usize;
        let n = usize::from(c.last) + 1;
        let adder = u32::from(self.order_fall != 0);
        let stats = &mut self.symbols[first..first + n];
        // the symbol found to the front
        stats[..=self.found as usize - first].rotate_right(1);
        let mut escape = u32::from(c.total).wrapping_sub(u32::from(stats[0].freq));
        let halved = |f: u32| ((f + adder) >> 1) as u8;
        stats[0].freq = halved(u32::from(stats[0].freq) + 4);
        let mut sum = u32::from(stats[0].freq);
        for i in 1..n {
            escape = escape.wrapping_sub(stats[i].freq.into());
            stats[i].freq = halved(stats[i].freq.into());
            sum += u32::from(stats[i].freq);
            let mut k = i;
            let s = stats[i];
            while k > 0 && s.freq > stats[k - 1].freq {
                stats[k] = stats[k - 1];
                k -= 1;
            }
            stats[k] = s;
        }
        let gone = stats.iter().rev().take_while(|s| s.freq == 0).count();
        let mut flags = c.flags;
        if gone > 0 {
            escape = escape.wrapping_add(gone as u32);
            let left = n - gone;
            let high = 0x08 * u8::from(stats[..left].iter().any(|s| s.symbol >= 0x40));
            let ctx = &mut self.contexts[self.min as usize];
            ctx.last = (left - 1) as u8;
            if left == 1 {
                let f = (2 * u32::from(stats[0].freq) + escape - 1) / escape;
                stats[0].freq = f.min(MAX_FREQ / 3) as u8;
                ctx.flags = (flags & 0x10) + high;
                self.found = c.stats;
                return;
            }
            flags = (flags & !0x08) | high;
        }
        let ctx = &mut self.contexts[self.min as usize];
        ctx.total = (sum + escape - (escape >> 1)) as u16;
        ctx.flags = flags | 0x04;
        self.found = c.stats;
    }

    /// The contexts for what follows the symbol found, in `c` and the shorter ones without any yet.
    /// `s1`: the symbol's place in the first shorter one, if known.
    fn create_successors(&mut self, skip: bool, mut s1: Option<u32>, mut c: u32) -> u32 {
        let found = self.symbols[self.found as usize];
        let branch = found.successor;
        let mut places = [0u32; 17];
        let mut n = 0;
        if !skip {
            places[0] = self.found;
            n = 1;
        }
        while self.ctx(c).suffix != NONE {
            c = self.ctx(c).suffix;
            let s = if let Some(s) = s1.take() {
                s
            } else if self.ctx(c).last != 0 {
                let s = self.find(c, found.symbol);
                if u32::from(self.symbols[s as usize].freq) < MAX_FREQ - 9 {
                    self.sym(s).freq += 1;
                    self.contexts[c as usize].total += 1;
                }
                s
            } else {
                let s = self.ctx(c).stats;
                let single = self.ctx(self.ctx(c).suffix).last == 0;
                let f = &mut self.sym(s).freq;
                *f += u8::from(single && *f < 24);
                s
            };
            let successor = self.symbols[s as usize].successor;
            if successor != branch {
                c = successor - CONTEXTS;
                if n == 0 {
                    return c;
                }
                break;
            }
            places[n] = s;
            n += 1;
        }
        let symbol = self.text[branch as usize];
        let flags = 0x10 * u8::from(found.symbol >= 0x40) + 0x08 * u8::from(symbol >= 0x40);
        let ctx = *self.ctx(c);
        let freq = if ctx.last == 0 {
            self.symbols[ctx.stats as usize].freq
        } else {
            let cf = u32::from(self.symbols[self.find(c, symbol) as usize].freq) - 1;
            let s0 = u32::from(ctx.total) - u32::from(ctx.last) - cf;
            (1 + if 2 * cf <= s0 { u32::from(5 * cf > s0) } else { (cf + 2 * s0 - 3) / s0 }) as u8
        };
        for &place in places[..n].iter().rev() {
            let stats = self.symbols.len() as u32;
            self.symbols.push(Symbol { symbol, freq, successor: branch + 1 });
            let new = self.contexts.len() as u32;
            self.contexts.push(Context { last: 0, flags, total: 0, stats, suffix: c });
            self.units += 1;
            self.sym(place).successor = CONTEXTS + new;
            c = new;
        }
        c
    }

    /// The symbol found is new here: its successor is the text, in the shorter contexts too up to
    /// the first that knows it.
    fn reduce_order(&mut self, mut s1: Option<u32>, mut c: u32) -> u32 {
        let c1 = c;
        let branch = self.text.len() as u32;
        let (found, symbol) = (self.found, self.symbols[self.found as usize].symbol);
        self.sym(found).successor = branch;
        self.order_fall += 1;
        let s = loop {
            let s;
            if let Some(known) = s1.take() {
                c = self.ctx(c).suffix;
                s = known;
            } else {
                if self.ctx(c).suffix == NONE {
                    return c;
                }
                c = self.ctx(c).suffix;
                if self.ctx(c).last != 0 {
                    s = self.find(c, symbol);
                    if u32::from(self.symbols[s as usize].freq) < MAX_FREQ - 9 {
                        self.sym(s).freq += 2;
                        self.contexts[c as usize].total += 2;
                    }
                } else {
                    s = self.ctx(c).stats;
                    let f = &mut self.sym(s).freq;
                    *f += u8::from(*f < 32);
                }
            }
            if self.symbols[s as usize].successor != 0 {
                break s;
            }
            self.sym(s).successor = branch;
            self.order_fall += 1;
        };
        if self.symbols[s as usize].successor <= branch {
            self.found = s;
            let next = self.create_successors(false, None, c);
            self.sym(s).successor = CONTEXTS + next;
            self.found = found;
        }
        let next = self.symbols[s as usize].successor;
        if self.order_fall == 1 && c1 == self.max {
            self.sym(found).successor = next;
            self.text.pop();
        }
        next - CONTEXTS
    }

    /// The model after a byte: the symbol found counts in the next shorter context as well, and the
    /// longer contexts that didn't have it get it.
    fn update_model(&mut self) {
        let found = self.symbols[self.found as usize];
        let freq = u32::from(found.freq);
        let min = *self.ctx(self.min);
        let mut s = None;
        if freq < MAX_FREQ / 4 && min.suffix != NONE {
            let c = *self.ctx(min.suffix);
            if c.last == 0 {
                let f = &mut self.sym(c.stats).freq;
                *f += u8::from(*f < 32);
                s = Some(c.stats);
            } else {
                let mut at = self.find(min.suffix, found.symbol) as usize;
                if at != c.stats as usize && self.symbols[at].freq >= self.symbols[at - 1].freq {
                    self.symbols.swap(at, at - 1);
                    at -= 1;
                }
                if u32::from(self.symbols[at].freq) < MAX_FREQ - 9 {
                    self.symbols[at].freq += 2;
                    self.contexts[min.suffix as usize].total += 2;
                }
                s = Some(at as u32);
            }
        }
        let mut c = self.max;
        if self.order_fall == 0 && found.successor != 0 {
            let next = self.create_successors(true, s, self.min);
            let f = self.found;
            self.sym(f).successor = CONTEXTS + next;
            self.max = next;
            return;
        }
        self.text.push(found.symbol);
        let mut successor = self.text.len() as u32;
        let next = if found.successor == 0 {
            self.reduce_order(s, self.min)
        } else if found.successor < CONTEXTS {
            self.create_successors(false, s, self.min)
        } else {
            found.successor - CONTEXTS
        };
        self.order_fall -= 1;
        if self.order_fall == 0 {
            successor = CONTEXTS + next;
            if self.max != self.min {
                self.text.pop();
            }
        }
        // (a context of one symbol keeps that in the place of its total)
        let one = self.symbols[min.stats as usize];
        let total = if min.last == 0 { u32::from(one.symbol) | u32::from(one.freq) << 8 } else { self.ctx(self.min).total.into() };
        let ns = u32::from(min.last);
        let s0 = total.wrapping_sub(ns).wrapping_sub(freq);
        let flag = 0x08 * u8::from(found.symbol >= 0x40);
        while c != self.min {
            let mut x = *self.ctx(c);
            let n = usize::from(x.last) + 1;
            // room for one more: the symbols move when their number is a power of two
            if n.is_power_of_two() {
                let from = x.stats as usize;
                x.stats = self.symbols.len() as u32;
                self.symbols.extend_from_within(from..from + n);
                self.symbols.resize(x.stats as usize + 2 * n, Symbol::default());
            }
            if n > 1 {
                if n % 2 == 0 && block_units(n / 2) != block_units(n / 2 + 1) {
                    self.units += block_units(n / 2 + 1);
                }
                x.total = x.total.wrapping_add(u16::from(3 * (n as u32 - 1) + 1 < ns));
            } else {
                self.units += 1;
                let f = &mut self.sym(x.stats).freq;
                *f = if u32::from(*f) < MAX_FREQ / 4 - 1 { *f << 1 } else { (MAX_FREQ - 4) as u8 };
                x.total = u16::from(*f) + self.init_esc as u16 + u16::from(ns > 2);
            }
            let mut cf = 2 * freq * (u32::from(x.total) + 6);
            let sf = s0.wrapping_add(x.total.into());
            if cf < 6u32.wrapping_mul(sf) {
                cf = 1 + u32::from(cf > sf) + u32::from(cf >= 4u32.wrapping_mul(sf));
                x.total += 4;
            } else {
                cf = 4 + u32::from(cf > 9u32.wrapping_mul(sf)) + u32::from(cf > 12u32.wrapping_mul(sf)) + u32::from(cf > 15u32.wrapping_mul(sf));
                x.total = x.total.wrapping_add(cf as u16);
            }
            *self.sym(x.stats + n as u32) = Symbol { symbol: found.symbol, freq: cf as u8, successor };
            x.flags |= flag;
            x.last = n as u8;
            self.contexts[c as usize] = x;
            c = x.suffix;
        }
        self.max = next;
        self.min = next;
    }

    /// The bits of `data` at this order, without the stream's constant bytes.
    pub fn bits(&mut self, data: &[u8], order: usize) -> f64 {
        self.start(order);
        let mut bits = Bits { log2: &tables().log2, bits: 0.0 };
        for &b in data {
            self.code(Some(b), &mut bits);
        }
        bits.bits
    }
}

/// The bits of `data` at this order, with this thread's model.
pub fn bits(data: &[u8], order: usize) -> f64 {
    std::thread_local!(static MODEL: std::cell::RefCell<Model> = std::cell::RefCell::default());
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
    let mut model = Model::default();
    model.start(order);
    let mut coder = Range { low: 0, range: u32::MAX, out: vec![0, 0] };
    for &b in data {
        model.code(Some(b), &mut coder);
    }
    let need = coder.out.len() + 4;
    model.code(None, &mut coder);
    // the model takes 7/8 of its memory, the text the rest
    let megabytes = (model.units * 12).div_ceil((1 << 20) / 8 * 7 - 4096).max(model.text.len().div_ceil((1 << 20) / 8 - 4096)).clamp(1, 256);
    let parameters = (order - 1 | (megabytes - 1) << 4) as u16;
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
    for _ in 0..4096 {
        if value >= end {
            break;
        }
        all.truncate(have);
        all.extend((value as u32).to_be_bytes());
        while all.len() > need && all.last() == Some(&0) {
            all.pop();
        }
        if wanted(&all) {
            return all;
        }
        first.get_or_insert_with(|| all.clone());
        // (all over the range, so that every byte that can change does)
        value += (((end - low) / 4096 / step) | 1) * step;
    }
    first.unwrap_or_else(|| {
        // no value with zeros at its end is the end: a byte or more longer
        all.truncate(have);
        let v = (0..32).rev().map(|b| low.next_multiple_of(1 << b)).find(|&v| v < end).unwrap_or(low);
        all.extend((v as u32).to_be_bytes());
        while all.len() > need && all.last() == Some(&0) {
            all.pop();
        }
        all
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compress::test_pages;

    /// The bits summed up are the bytes written: the code, 2 bytes of parameters and 4 to end it.
    #[test]
    fn bits_are_the_bytes_written() {
        for p in test_pages() {
            for order in ORDERS {
                let n = encode(&p, order, |_| true).len() as f64;
                let b = bits(&p, order) / 8.0;
                assert!((b + 4.5..b + 9.0 + 0.002 * b).contains(&n), "order {order}: {n} bytes for {b}");
            }
        }
    }

    /// The size of a page costed over and over (`cargo test --release ppmd_timing -- --ignored --nocapture`).
    #[test]
    #[ignore = "a timing, not a check"]
    fn ppmd_timing() {
        for p in test_pages() {
            let t = std::time::Instant::now();
            for _ in 0..200 {
                std::hint::black_box(bits(&p, 10));
            }
            println!("{} bytes: {:.3} ms", p.len(), t.elapsed().as_secs_f64() * 5.0);
        }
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
                std::process::Command::new(r"C:\Windows\System32\tar.exe").arg("x").stdin(file).current_dir(&at).stderr(std::process::Stdio::null()).status().unwrap();
                assert!(std::fs::read(at.join("p")).unwrap() == *page, "page {i}, order {order}");
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
