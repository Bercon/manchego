//! The model: contexts of up to `order` bytes, what followed them how often, and how each byte
//! changes that.

use super::coder::{Bits, Coder};

const MAX_FREQ: u32 = 124;
const PERIOD_BITS: u32 = 7;
const EXP_ESCAPE: [u8; 16] = [25, 14, 9, 7, 5, 5, 4, 4, 4, 3, 3, 3, 2, 2, 2, 2];
const INIT_BIN_ESC: [u32; 8] = [0x3CDD, 0x1F3F, 0x59BF, 0x48F3, 0x64A1, 0x5ABC, 0x6632, 0x6051];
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
        Tables { class, binary, escapes }
    })
}

/// The model. Kept from page to page for its memory (`start` clears it).
pub struct Model<N> {
    pub text: Vec<u8>,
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
    pub min: u32,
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
    pub units: usize,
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
    pub fn copy(&mut self, m: &Model<N>) {
        self.text.clone_from(&m.text);
        self.symbols.clone_from(&m.symbols);
        self.contexts.clone_from(&m.contexts);
        (self.free, self.escapes, self.binary, self.masked) = (m.free, m.escapes, m.binary, m.masked);
        (self.min, self.max, self.found, self.order, self.order_fall) = (m.min, m.max, m.found, m.order, m.order_fall);
        (self.init_esc, self.prev_success, self.run_length, self.init_run) = (m.init_esc, m.prev_success, m.run_length, m.init_run);
        (self.mark, self.units, self.places, self.sum) = (m.mark, m.units, m.places, m.sum);
    }

    pub fn start(&mut self, order: usize) {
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
    pub fn full(&self) -> bool {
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
    pub fn code<C: Coder>(&mut self, symbol: Option<u8>, coder: &mut C) {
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
                let j = usize::from(u32::from(c.total) > 11 * (n + 1))
                    + 2 * usize::from(2 * n < u32::from(self.ctx(c.suffix.get()).last) + u32::from(masked))
                    + usize::from(c.flags);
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
                sum = self.sum
                    - if l.last == 0 {
                        freq(l.total as u8)
                    } else {
                        self.symbols[at..at + usize::from(l.last) + 1].iter().map(|s| freq(s.symbol)).sum()
                    };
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
            self.contexts.push(Context {
                last: 0,
                flags,
                total: u16::from(symbol) | u16::from(freq) << 8,
                stats: N::of(branch + 1),
                suffix: N::of(c),
            });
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
                cf = 4
                    + u32::from(cf > 9u32.wrapping_mul(sf))
                    + u32::from(cf > 12u32.wrapping_mul(sf))
                    + u32::from(cf > 15u32.wrapping_mul(sf));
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
    pub fn lengths(&self, symbol: u8) -> (u8, u8) {
        let mut chain = vec![self.min];
        while let Some(&c) = chain.last().filter(|&&c| c != 0) {
            chain.push(self.up(c));
        }
        let longest = chain.len() - 1;
        let at = chain.iter().position(|&c| self.symbols_of(c).0.iter().any(|s| s.0 == symbol)).expect("the shortest has all");
        (longest as u8, (longest - at) as u8)
    }

    /// A context's symbols with their frequencies, and the total with the escape's.
    pub fn symbols_of(&self, c: u32) -> (Vec<(u8, f32)>, f32) {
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
        let mut bits = Bits::new(0.0);
        for &b in data {
            self.code(Some(b), &mut bits);
        }
        bits.bits
    }
}
