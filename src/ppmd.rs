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

const MAX_FREQ: u32 = 124;
const PERIOD_BITS: u32 = 7;
const EXP_ESCAPE: [u8; 16] = [25, 14, 9, 7, 5, 5, 4, 4, 4, 3, 3, 3, 2, 2, 2, 2];
const INIT_BIN_ESC: [u32; 8] = [0x3CDD, 0x1F3F, 0x59BF, 0x48F3, 0x64A1, 0x5ABC, 0x6632, 0x6051];
/// The orders the format has.
pub const ORDERS: std::ops::RangeInclusive<usize> = 2..=16;
const NONE: u32 = u32::MAX;
/// A symbol's place with it: the one symbol of the context of that number, kept in the context
/// itself; without: a place in `symbols`.
const ONE: u32 = 1 << 31;

/// The numbers in the model: two bytes for the pages of intros, whose models then fit the caches,
/// four for any page.
pub trait Number: Copy + Default + Eq {
    /// a successor from here on is a context, below it a place in the text (0: none)
    const CONTEXTS: u32;
    /// the contexts there may be, and the pairs of symbols
    const MOST: u32;
    fn of(n: u32) -> Self;
    fn get(self) -> u32;
}

impl Number for u16 {
    const CONTEXTS: u32 = 1 << 14;
    const MOST: u32 = (1 << 16) - (1 << 14) - 64;
    #[inline]
    fn of(n: u32) -> u16 {
        n as u16
    }
    #[inline]
    fn get(self) -> u32 {
        self.into()
    }
}

impl Number for u32 {
    const CONTEXTS: u32 = 1 << 24;
    const MOST: u32 = 1 << 30;
    #[inline]
    fn of(n: u32) -> u32 {
        n
    }
    #[inline]
    fn get(self) -> u32 {
        self
    }
}

#[derive(Clone, Copy, Default)]
struct Symbol<N> {
    symbol: u8,
    freq: u8,
    successor: N,
}

/// A context: the symbols seen after the same few bytes, `last` + 1 of them, and the context a
/// byte shorter (0: none, as it is the one without a shorter). `total` and `stats`: the
/// frequencies' sum with the escape's and the pair of `symbols` they start at; of a context with
/// one symbol that itself, its frequency in the high byte, and its successor.
#[derive(Clone, Copy)]
struct Context<N> {
    last: u8,
    flags: u8,
    total: u16,
    stats: N,
    suffix: N,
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
    /// whether it reads `start`: the sum of what comes before is work
    const STARTS: bool;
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
    const STARTS: bool = false;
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
    const STARTS: bool = true;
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
pub struct Model<N> {
    text: Vec<u8>,
    /// blocks of 2, 4, 8... symbols, the first 256 the shortest context's
    symbols: Vec<Symbol<N>>,
    /// the blocks not in use any more, by the logarithm of their size: the pair the last one starts
    /// at (0: none), and in its first successor the one before it
    free: [N; 9],
    contexts: Vec<Context<N>>,
    /// each byte's place in the shortest context, which has all of them, and the sum of their
    /// frequencies: most of what there is to look through
    places: [u8; 256],
    sum: u32,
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

impl<N: Number> Default for Model<N> {
    fn default() -> Model<N> {
        Model {
            text: Vec::new(),
            symbols: Vec::new(),
            free: [N::default(); 9],
            contexts: Vec::new(),
            places: [0; 256],
            sum: 0,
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

impl<N: Number> Model<N> {
    /// Becomes a copy of `m`, in the memory it has.
    fn copy(&mut self, m: &Model<N>) {
        self.text.clone_from(&m.text);
        self.symbols.clone_from(&m.symbols);
        self.contexts.clone_from(&m.contexts);
        (self.free, self.escapes, self.binary, self.masked) = (m.free, m.escapes, m.binary, m.masked);
        (self.min, self.max, self.found, self.order, self.order_fall) = (m.min, m.max, m.found, m.order, m.order_fall);
        (self.init_esc, self.prev_success, self.run_length, self.init_run) = (m.init_esc, m.prev_success, m.run_length, m.init_run);
        (self.mark, self.units, self.places, self.sum) = (m.mark, m.units, m.places, m.sum);
    }

    fn start(&mut self, order: usize) {
        let t = tables();
        self.text.clear();
        // (place 0 is no place)
        self.text.push(0);
        self.symbols.clear();
        self.symbols.extend((0..=255).map(|symbol| Symbol { symbol, freq: 1, successor: N::of(0) }));
        self.free = [N::of(0); 9];
        self.contexts.clear();
        self.contexts.push(Context { last: 255, flags: 0, total: 257, stats: N::of(0), suffix: N::of(0) });
        self.places = std::array::from_fn(|i| i as u8);
        self.sum = 256;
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

    /// Whether the numbers may not do for another byte.
    #[inline]
    fn full(&self) -> bool {
        self.contexts.len() as u32 > N::MOST || self.symbols.len() as u32 / 2 > N::MOST || self.text.len() as u32 + 2 > N::CONTEXTS
    }

    #[inline]
    fn ctx(&self, c: u32) -> &Context<N> {
        &self.contexts[c as usize]
    }

    /// The context a byte shorter, or NONE.
    #[inline]
    fn up(&self, c: u32) -> u32 {
        if c == 0 { NONE } else { self.ctx(c).suffix.get() }
    }

    #[inline]
    fn sym(&self, s: u32) -> Symbol<N> {
        if s & ONE == 0 {
            return self.symbols[s as usize];
        }
        let c = self.ctx(s & !ONE);
        Symbol { symbol: c.total as u8, freq: (c.total >> 8) as u8, successor: c.stats }
    }

    #[inline]
    fn set_successor(&mut self, s: u32, to: u32) {
        if s & ONE == 0 {
            self.symbols[s as usize].successor = N::of(to);
        } else {
            self.contexts[(s & !ONE) as usize].stats = N::of(to);
        }
    }

    /// More for the one symbol of a context.
    #[inline]
    fn add_to_one(&mut self, c: u32, freq: bool) {
        self.contexts[c as usize].total += u16::from(freq) << 8;
    }

    /// The place of a symbol that a context of several has.
    #[inline]
    fn find(&self, c: u32, symbol: u8) -> u32 {
        if c == 0 {
            return self.places[usize::from(symbol)].into();
        }
        let c = self.ctx(c);
        let first = c.stats.get() as usize * 2;
        let all = &self.symbols[first..first + usize::from(c.last) + 1];
        (first + all.iter().position(|s| s.symbol == symbol).expect("a symbol of the longer context")) as u32
    }

    /// More for a symbol of a context of several.
    #[inline]
    fn add(&mut self, c: u32, s: u32, freq: u8) {
        self.symbols[s as usize].freq += freq;
        self.contexts[c as usize].total += u16::from(freq);
        if c == 0 {
            self.sum += u32::from(freq);
        }
    }

    /// The symbol at `s` of context `c` trades places with the one before it.
    #[inline]
    fn forward(&mut self, c: u32, s: usize) {
        self.symbols.swap(s, s - 1);
        if c == 0 {
            self.places.swap(self.symbols[s].symbol.into(), self.symbols[s - 1].symbol.into());
        }
    }

    /// A block for `size` symbols, a power of two.
    fn block(&mut self, size: usize) -> usize {
        let k = size.trailing_zeros() as usize;
        let at = self.free[k].get() as usize * 2;
        if at != 0 {
            self.free[k] = self.symbols[at].successor;
            return at;
        }
        let at = self.symbols.len();
        self.symbols.resize(at + size, Symbol::default());
        at
    }

    /// Codes a byte, or with None the end of the page: escapes out of every context.
    fn code<C: Coder>(&mut self, symbol: Option<u8>, coder: &mut C) {
        let c = *self.ctx(self.min);
        self.mark += 1;
        if c.last != 0 {
            let (first, n) = (c.stats.get() as usize * 2, usize::from(c.last) + 1);
            let total = u32::from(c.total);
            let stats = &self.symbols[first..first + n];
            if Some(stats[0].symbol) == symbol {
                coder.code(0, stats[0].freq.into(), total);
                self.found = first as u32;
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
            let one = self.min | ONE;
            let s = self.sym(one);
            let class = usize::from(tables().class[usize::from(s.freq) - 1]);
            let many = match self.ctx(c.suffix.get()).last {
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
                self.found = one;
                self.add_to_one(self.min, s.freq < 196);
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
            let longer = self.min;
            let masked = self.ctx(longer).last;
            loop {
                self.order_fall += 1;
                let up = self.up(self.min);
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
                let j = usize::from(u32::from(c.total) > 11 * (n + 1)) + 2 * usize::from(2 * n < u32::from(self.ctx(c.suffix.get()).last) + u32::from(masked)) + usize::from(c.flags);
                let e = &mut self.escapes[i][j];
                let r = e.sum >> e.shift;
                e.sum = e.sum.wrapping_sub(r);
                escape = u32::from(r.max(1));
                slot = Some((i, j));
            }
            let first = c.stats.get() as usize * 2;
            let (mut sum, mut found) = (0, None);
            if !C::STARTS && self.min == 0 {
                // all the bytes but the longer context's
                let place = |s: u8| usize::from(self.places[usize::from(s)]);
                let freq = |s: u8| u32::from(self.symbols[place(s)].freq);
                let l = self.ctx(longer);
                let at = l.stats.get() as usize * 2;
                sum = self.sum - if l.last == 0 { freq(l.total as u8) } else { self.symbols[at..at + usize::from(l.last) + 1].iter().map(|s| freq(s.symbol)).sum() };
                if let Some(s) = symbol {
                    coder.code(0, freq(s), sum + escape);
                    self.found = place(s) as u32;
                    self.add_to_found();
                    self.run_length = self.init_run;
                    self.update_model();
                    self.min = self.max;
                    return;
                }
            }
            let stats = &self.symbols[first..first + usize::from(c.last) + 1];
            for (i, s) in stats.iter().enumerate() {
                // (without a branch on what is masked, which no processor predicts)
                let new = self.masked[usize::from(s.symbol)] != self.mark;
                if C::STARTS && new && Some(s.symbol) == symbol {
                    found = Some((i, sum, u32::from(s.freq)));
                }
                sum += u32::from(s.freq) & u32::from(new).wrapping_neg();
            }
            if let (false, Some(symbol)) = (C::STARTS, symbol) {
                found = stats.iter().position(|s| s.symbol == symbol).map(|i| (i, 0, u32::from(stats[i].freq)));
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
        self.add(self.min, self.found, 4);
        if u32::from(self.symbols[self.found as usize].freq) > MAX_FREQ {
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
        self.add(self.min, self.found, 4);
        if self.symbols[f].freq > self.symbols[f - 1].freq {
            self.forward(self.min, f);
            self.found -= 1;
            if u32::from(self.symbols[f - 1].freq) > MAX_FREQ {
                self.rescale();
            }
        }
        self.next_context();
    }

    fn next_context(&mut self) {
        let next = self.sym(self.found).successor.get();
        if self.order_fall == 0 && next >= N::CONTEXTS {
            self.max = next - N::CONTEXTS;
        } else {
            self.update_model();
        }
        self.min = self.max;
    }

    fn rescale(&mut self) {
        let c = *self.ctx(self.min);
        let first = c.stats.get() as usize * 2;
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
        if self.min == 0 {
            for (i, s) in stats.iter().enumerate() {
                self.places[usize::from(s.symbol)] = i as u8;
            }
            self.sum = sum;
        }
        // (never in the shortest context: order_fall isn't 0 there)
        let gone = stats.iter().rev().take_while(|s| s.freq == 0).count();
        let mut flags = c.flags;
        if gone > 0 {
            escape = escape.wrapping_add(gone as u32);
            let left = n - gone;
            let high = 0x08 * u8::from(stats[..left].iter().any(|s| s.symbol >= 0x40));
            let ctx = &mut self.contexts[self.min as usize];
            ctx.last = (left - 1) as u8;
            if left == 1 {
                let s = stats[0];
                let f = (2 * u32::from(s.freq)).div_ceil(escape);
                ctx.total = u16::from(s.symbol) | (f.min(MAX_FREQ / 3) as u16) << 8;
                ctx.stats = s.successor;
                ctx.flags = (flags & 0x10) + high;
                self.found = self.min | ONE;
                return;
            }
            flags = (flags & !0x08) | high;
        }
        let ctx = &mut self.contexts[self.min as usize];
        ctx.total = (sum + escape - (escape >> 1)) as u16;
        ctx.flags = flags | 0x04;
        self.found = first as u32;
    }

    /// The contexts for what follows the symbol found, in `c` and the shorter ones without any yet.
    /// `s1`: the symbol's place in the first shorter one, if known.
    fn create_successors(&mut self, skip: bool, mut s1: Option<u32>, mut c: u32) -> u32 {
        let found = self.sym(self.found);
        let branch = found.successor.get();
        let mut places = [0u32; 17];
        let mut n = 0;
        if !skip {
            places[0] = self.found;
            n = 1;
        }
        while c != 0 {
            c = self.ctx(c).suffix.get();
            let s = if let Some(s) = s1.take() {
                s
            } else if self.ctx(c).last != 0 {
                let s = self.find(c, found.symbol);
                if u32::from(self.symbols[s as usize].freq) < MAX_FREQ - 9 {
                    self.add(c, s, 1);
                }
                s
            } else {
                // (a context of one symbol has a shorter one)
                let single = self.ctx(self.ctx(c).suffix.get()).last == 0;
                self.add_to_one(c, single && self.ctx(c).total >> 8 < 24);
                c | ONE
            };
            let successor = self.sym(s).successor.get();
            if successor != branch {
                c = successor - N::CONTEXTS;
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
            (ctx.total >> 8) as u8
        } else {
            let cf = u32::from(self.symbols[self.find(c, symbol) as usize].freq) - 1;
            let s0 = u32::from(ctx.total) - u32::from(ctx.last) - cf;
            (1 + if 2 * cf <= s0 { u32::from(5 * cf > s0) } else { (cf + 2 * s0 - 3) / s0 }) as u8
        };
        for &place in places[..n].iter().rev() {
            let new = self.contexts.len() as u32;
            self.contexts.push(Context { last: 0, flags, total: u16::from(symbol) | u16::from(freq) << 8, stats: N::of(branch + 1), suffix: N::of(c) });
            self.units += 1;
            self.set_successor(place, N::CONTEXTS + new);
            c = new;
        }
        c
    }

    /// The symbol found is new here: its successor is the text, in the shorter contexts too up to
    /// the first that knows it.
    fn reduce_order(&mut self, mut s1: Option<u32>, mut c: u32) -> u32 {
        let c1 = c;
        let branch = self.text.len() as u32;
        let (found, symbol) = (self.found, self.sym(self.found).symbol);
        self.set_successor(found, branch);
        self.order_fall += 1;
        let s = loop {
            if c == 0 {
                return c;
            }
            c = self.ctx(c).suffix.get();
            let s = if let Some(known) = s1.take() {
                known
            } else if self.ctx(c).last != 0 {
                let s = self.find(c, symbol);
                if u32::from(self.symbols[s as usize].freq) < MAX_FREQ - 9 {
                    self.add(c, s, 2);
                }
                s
            } else {
                self.add_to_one(c, self.ctx(c).total >> 8 < 32);
                c | ONE
            };
            if self.sym(s).successor.get() != 0 {
                break s;
            }
            self.set_successor(s, branch);
            self.order_fall += 1;
        };
        if self.sym(s).successor.get() <= branch {
            self.found = s;
            let next = self.create_successors(false, None, c);
            self.set_successor(s, N::CONTEXTS + next);
            self.found = found;
        }
        let next = self.sym(s).successor.get();
        if self.order_fall == 1 && c1 == self.max {
            self.set_successor(found, next);
            self.text.pop();
        }
        next - N::CONTEXTS
    }

    /// The model after a byte: the symbol found counts in the next shorter context as well, and the
    /// longer contexts that didn't have it get it.
    fn update_model(&mut self) {
        let found = self.sym(self.found);
        let freq = u32::from(found.freq);
        let mut s = None;
        if freq < MAX_FREQ / 4 && self.min != 0 {
            let up = self.ctx(self.min).suffix.get();
            let c = *self.ctx(up);
            if c.last == 0 {
                self.add_to_one(up, c.total >> 8 < 32);
                s = Some(up | ONE);
            } else {
                let mut at = self.find(up, found.symbol) as usize;
                if at != c.stats.get() as usize * 2 && self.symbols[at].freq >= self.symbols[at - 1].freq {
                    self.forward(up, at);
                    at -= 1;
                }
                if u32::from(self.symbols[at].freq) < MAX_FREQ - 9 {
                    self.add(up, at as u32, 2);
                }
                s = Some(at as u32);
            }
        }
        let mut c = self.max;
        let known = found.successor.get();
        if self.order_fall == 0 && known != 0 {
            let next = self.create_successors(true, s, self.min);
            self.set_successor(self.found, N::CONTEXTS + next);
            self.max = next;
            return;
        }
        self.text.push(found.symbol);
        let mut successor = self.text.len() as u32;
        let next = if known == 0 {
            self.reduce_order(s, self.min)
        } else if known < N::CONTEXTS {
            self.create_successors(false, s, self.min)
        } else {
            known - N::CONTEXTS
        };
        self.order_fall -= 1;
        if self.order_fall == 0 {
            successor = N::CONTEXTS + next;
            if self.max != self.min {
                self.text.pop();
            }
        }
        // (of a context of one symbol the format takes that for its total too)
        let min = *self.ctx(self.min);
        let ns = u32::from(min.last);
        let s0 = u32::from(min.total).wrapping_sub(ns).wrapping_sub(freq);
        let flag = 0x08 * u8::from(found.symbol >= 0x40);
        while c != self.min {
            let mut x = *self.ctx(c);
            let n = usize::from(x.last) + 1;
            let mut at = x.stats.get() as usize * 2;
            if n == 1 {
                self.units += 1;
                at = self.block(2);
                let old = x.total >> 8;
                let f = if u32::from(old) < MAX_FREQ / 4 - 1 { old << 1 } else { (MAX_FREQ - 4) as u16 };
                self.symbols[at] = Symbol { symbol: x.total as u8, freq: f as u8, successor: x.stats };
                x.stats = N::of(at as u32 / 2);
                x.total = f + self.init_esc as u16 + u16::from(ns > 2);
            } else {
                // room for one more
                if n.is_power_of_two() {
                    let from = at;
                    at = self.block(2 * n);
                    self.symbols.copy_within(from..from + n, at);
                    let k = n.trailing_zeros() as usize;
                    self.symbols[from].successor = self.free[k];
                    self.free[k] = N::of(from as u32 / 2);
                    x.stats = N::of(at as u32 / 2);
                }
                if n % 2 == 0 && block_units(n / 2) != block_units(n / 2 + 1) {
                    self.units += block_units(n / 2 + 1);
                }
                x.total = x.total.wrapping_add(u16::from(3 * (n as u32 - 1) + 1 < ns));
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
            self.symbols[at + n] = Symbol { symbol: found.symbol, freq: cf as u8, successor: N::of(successor) };
            x.flags |= flag;
            x.last = n as u8;
            self.contexts[c as usize] = x;
            c = x.suffix.get();
        }
        self.max = next;
        self.min = next;
    }

    /// The length of the context the next byte is coded in first, and of the one that has it.
    fn lengths(&self, symbol: u8) -> (u8, u8) {
        let mut chain = vec![self.min];
        while let Some(&c) = chain.last().filter(|&&c| c != 0) {
            chain.push(self.up(c));
        }
        let longest = chain.len() - 1;
        let at = chain.iter().position(|&c| self.symbols_of(c).0.iter().any(|s| s.0 == symbol)).expect("the shortest has all");
        (longest as u8, (longest - at) as u8)
    }

    /// A context's symbols with their frequencies, and the total with the escape's.
    fn symbols_of(&self, c: u32) -> (Vec<(u8, f32)>, f32) {
        let ctx = self.ctx(c);
        if ctx.last == 0 {
            return (vec![(ctx.total as u8, 1.0)], 1.0);
        }
        let first = ctx.stats.get() as usize * 2;
        let all = self.symbols[first..first + usize::from(ctx.last) + 1].iter().map(|s| (s.symbol, s.freq.into())).collect();
        (all, ctx.total.into())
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
    std::thread_local!(static MODEL: std::cell::RefCell<Model<u32>> = std::cell::RefCell::default());
    MODEL.with_borrow_mut(|m| m.bits(data, order))
}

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
struct Intervals<'a> {
    bits: Bits<'a>,
    /// (bits, start and size of a context with one symbol, out of 1 << 14)
    all: Vec<(f64, Option<(u32, u32)>)>,
}

impl Coder for Intervals<'_> {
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
    let mut coder = Intervals { bits: Bits { log2: &tables().log2, bits: 0.0 }, all: Vec::new() };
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
            Step { escape_bits: escapes.iter().map(|e| e.0).sum::<f64>() as f32, own_bits: own.0 as f32, tried, found, escapes: escapes.len() as u8, guesses }
        })
        .collect()
}

/// A page's size, kept for the sizes of the pages made from it (Packer).
#[derive(Debug)]
pub struct Packed {
    data: Vec<u8>,
    order: usize,
    pub bits: f64,
    /// the bits up to every STEP-th byte, counted from the page's end
    to_end: Vec<f64>,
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
        sized.map(|(bits, to_end)| Packed { data, order, bits, to_end })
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
        let mut coder = Bits { log2: &tables().log2, bits: self.bits[from] };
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
    fn pack(&mut self, data: &[u8], order: usize, parent: Option<&std::sync::Arc<Packed>>, limit: f64) -> Option<Result<(f64, Vec<f64>), f64>> {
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
        let mut coder = Bits { log2: &tables().log2, bits: self.bits[from] };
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
    let megabytes = (model.units * 12).div_ceil((1 << 20) / 8 * 7 - 4096).max(model.text.len().div_ceil((1 << 20) / 8 - 4096)).clamp(1, 256);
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
        fn time<N: Number>(p: &[u8]) -> f64 {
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
                std::process::Command::new(r"C:\Windows\System32\tar.exe").arg("x").stdin(file).current_dir(&at).stderr(std::process::Stdio::null()).status().unwrap();
                assert!(std::fs::read(at.join("p")).unwrap() == *page, "page {i}, order {order}");
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
