//! Brotli's prefix codes (RFC 7932, 3.2-3.5): the lengths of a code from its symbols' counts, the
//! bits its description takes, and the description itself.

/// The most symbols an alphabet here has (insert-and-copy lengths: 704).
pub const MAX: usize = 704;

/// Bits written least significant first, as Brotli packs them.
#[derive(Clone, Debug, Default)]
pub struct Bits {
    pub bytes: Vec<u8>,
    pub len: usize,
}

impl Bits {
    pub fn put(&mut self, value: u64, n: u32) {
        for k in 0..n {
            if self.len & 7 == 0 {
                self.bytes.push(0);
            }
            self.bytes[self.len >> 3] |= ((value >> k & 1) as u8) << (self.len & 7);
            self.len += 1;
        }
    }
}

/// The code lengths of the Huffman code of `counts` with no code longer than `limit`, in `out`
/// (cleared first). One used symbol gets length 1; the caller knows it costs no bits.
pub fn huffman(counts: &[u32], limit: u8, out: &mut [u8]) {
    // the buffers on the stack no larger than the alphabet asks: most calls are for the 18 code
    // length symbols
    match counts.len() {
        0..=32 => huffman_within::<32, 64>(counts, limit, out),
        33..=256 => huffman_within::<256, 512>(counts, limit, out),
        _ => huffman_within::<MAX, { 2 * MAX }>(counts, limit, out),
    }
}

/// `huffman` for alphabets of up to `N` symbols (`M`: twice that).
fn huffman_within<const N: usize, const M: usize>(counts: &[u32], limit: u8, out: &mut [u8]) {
    out[..counts.len()].fill(0);
    // (count, symbol) by count, then the higher symbol first, as Google's encoder orders ties
    let mut leaves = [0u64; N];
    let mut n = 0;
    for (s, &c) in counts.iter().enumerate() {
        // written either way, kept if used: no branch to guess wrong
        leaves[n] = (c as u64) << 16 | (MAX - s) as u64;
        n += usize::from(c != 0);
    }
    let symbol = |l: u64| MAX - (l & 0xffff) as usize;
    if n == 0 {
        return;
    }
    if n == 1 {
        out[symbol(leaves[0])] = 1;
        return;
    }
    sort_leaves(&mut leaves[..n]);
    let mut weight = [u32::MAX; M];
    let mut parent = [0u16; M];
    let mut depth = [0u8; M];
    // small counts raised until the longest code fits
    let mut least = 1u32;
    loop {
        // two queues: the leaves in order, the inner nodes in the order they are made; past the
        // end of either is a weight no other reaches
        weight[..n].iter_mut().zip(&leaves[..n]).for_each(|(w, l)| *w = ((l >> 16) as u32).max(least));
        weight[n..2 * n].fill(u32::MAX);
        let (mut leaf, mut inner, mut made) = (0, n + 1, n + 1);
        while made < 2 * n {
            let mut take = || {
                let first = weight[leaf] <= weight[inner];
                let i = if first { leaf } else { inner };
                leaf += usize::from(first);
                inner += usize::from(!first);
                i
            };
            let (a, b) = (take(), take());
            weight[made] = weight[a] + weight[b];
            parent[a] = made as u16;
            parent[b] = made as u16;
            made += 1;
        }
        // the leaves' end is no node: under the root it adds nothing to the longest
        parent[n] = made as u16 - 1;
        depth[made - 1] = 0;
        let mut longest = 0;
        for i in (0..made - 1).rev() {
            depth[i] = depth[parent[i] as usize] + 1;
            longest = longest.max(depth[i]);
        }
        if longest <= limit {
            for i in 0..n {
                out[symbol(leaves[i])] = depth[i];
            }
            return;
        }
        least *= 2;
    }
}

/// Sorts the leaves, which come with their symbols in order: most counts are small and get their
/// places by counting.
fn sort_leaves(leaves: &mut [u64]) {
    const SMALL: usize = 32;
    let slot = |l: u64| ((l >> 16) as usize).min(SMALL);
    let mut to = [0u16; SMALL + 2];
    for &l in leaves.iter() {
        to[slot(l) + 1] += 1;
    }
    for k in 1..to.len() {
        to[k] += to[k - 1];
    }
    let large = to[SMALL] as usize;
    let mut sorted = [0u64; MAX];
    for &l in leaves.iter().rev() {
        let to = &mut to[slot(l)];
        sorted[*to as usize] = l;
        *to += 1;
    }
    leaves.copy_from_slice(&sorted[..leaves.len()]);
    leaves[large..].sort_unstable();
}

/// The codes of a set of lengths, bits reversed (Brotli writes a code's first bit first).
pub fn codes(lengths: &[u8]) -> Vec<u16> {
    let mut count = [0u32; 16];
    for &l in lengths {
        count[l as usize] += 1;
    }
    count[0] = 0;
    let mut next = [0u32; 17];
    for l in 1..16 {
        next[l + 1] = (next[l] + count[l]) << 1;
    }
    lengths
        .iter()
        .map(|&l| {
            if l == 0 {
                return 0;
            }
            let c = next[l as usize];
            next[l as usize] += 1;
            (c as u16).reverse_bits() >> (16 - l)
        })
        .collect()
}

/// The order the code length code's own lengths are sent in.
pub const LENGTH_ORDER: [usize; 18] = [1, 2, 3, 4, 0, 5, 17, 6, 16, 7, 8, 9, 10, 11, 12, 13, 14, 15];
/// The fixed code those lengths (0-5) are sent in: (bits, value).
const LENGTH_CODE: [(u32, u64); 6] = [(2, 0), (4, 7), (3, 3), (2, 2), (2, 1), (4, 15)];

/// The smallest n with 2^n >= size: the bits of a symbol in a simple code.
pub fn symbol_bits(alphabet: usize) -> u32 {
    usize::BITS - (alphabet - 1).leading_zeros()
}

/// A code's description, ready to be written.
#[derive(Clone, Debug, Default)]
enum Form {
    /// up to 4 symbols listed, in the order they are sent, and the tree of four
    #[default]
    None,
    Simple(Vec<u16>, bool),
    /// the code length code's lengths, how many of the first are skipped, and the code lengths
    /// as its symbols with their extra bits
    Complex([u8; 18], usize, Vec<(u8, u8)>),
}

/// Extends `tokens` (symbol, extra bits' value) with a run of `n` as repeat symbols: 16 (the last
/// length, base 4) or 17 (zeros, base 8), most significant digit first.
fn repeat(tokens: &mut Vec<(u8, u8)>, symbol: u8, n: usize) {
    let bits = if symbol == 16 { 2 } else { 3 };
    let start = tokens.len();
    let mut left = n - 3;
    loop {
        tokens.push((symbol, (left & ((1 << bits) - 1)) as u8));
        left >>= bits;
        if left == 0 {
            break;
        }
        left -= 1;
    }
    tokens[start..].reverse();
}

/// How many repeat symbols a run of `n` takes.
fn repeats(symbol: u8, n: usize) -> u32 {
    let bits = if symbol == 16 { 2 } else { 3 };
    let (mut left, mut k) = (n - 3, 1);
    while left >> bits != 0 {
        left = (left >> bits) - 1;
        k += 1;
    }
    k
}

/// Code lengths (an alphabet's, not all zero, up to the last that isn't) as runs of one length.
#[derive(Default)]
struct Runs {
    all: Vec<(u8, u16)>,
    /// those that may be sent with repeat symbols, less what is always written out
    long: Vec<(u8, u16)>,
    /// how often each length is written out in the rest
    short: [u32; 18],
}

impl Runs {
    fn set(&mut self, lengths: &[u8]) {
        let end = lengths.iter().rposition(|&l| l != 0).map_or(0, |e| e + 1);
        self.all.clear();
        self.all.resize(end, (0, 0));
        let (mut n, mut start) = (0, 0);
        for i in 1..=end {
            let ends = i == end || lengths[i] != lengths[i - 1];
            // written either way, kept at a run's end
            self.all[n] = (lengths[i - 1], (i - start) as u16);
            n += usize::from(ends);
            start = if ends { i } else { start };
        }
        self.all.truncate(n);
        self.long.clear();
        self.short = [0; 18];
        let mut last = 8;
        for &(v, n) in &self.all {
            let must = must(v, &mut last);
            let long = n - must >= 3;
            self.short[v as usize] += u32::from(if long { must } else { n });
            if long {
                self.long.push((v, n - must));
            }
        }
    }
}

/// How many of a run of `v` are always written out: a length other than zero is repeated only
/// once it was the last one sent.
fn must(v: u8, last: &mut u8) -> u16 {
    let must = u16::from(v != 0 && v != *last);
    *last = if v == 0 { *last } else { v };
    must
}

/// The cheapest form of a run of three or more at `cost` bits a symbol (without the extra bits):
/// how many are written out, the rest made by repeat symbols.
fn cut(v: u8, n: usize, cost: &[u32; 18]) -> usize {
    let (symbol, extra) = if v == 0 { (17, 3) } else { (16, 2) };
    let one = cost[v as usize];
    let (c, k) = (0..=(n - 3).min(2)).map(|k| (k as u32 * one + repeats(symbol, n - k) * (cost[symbol as usize] + extra), k)).min().unwrap();
    if c < n as u32 * one { k } else { n }
}

/// The runs as code length symbols, cut by `cost`.
fn tokenize(runs: &Runs, cost: &[u32; 18]) -> Vec<(u8, u8)> {
    let mut tokens = Vec::new();
    let mut last = 8;
    for &(v, n) in &runs.all {
        let must = must(v, &mut last) as usize;
        let rest = n as usize - must;
        let k = if rest >= 3 { cut(v, rest, cost) } else { rest };
        tokens.extend(std::iter::repeat_n((v, 0), must + k));
        if k < rest {
            repeat(&mut tokens, if v == 0 { 17 } else { 16 }, rest - k);
        }
    }
    tokens
}

/// The bits of the complex description with the runs cut by `cost`, and its code length code.
fn complex_bits(runs: &Runs, cost: &[u32; 18], lengths: &mut [u8; 18]) -> (u32, usize) {
    let mut counts = runs.short;
    for &(v, n) in &runs.long {
        let k = cut(v, n as usize, cost);
        counts[v as usize] += k as u32;
        if k < n as usize {
            let symbol = if v == 0 { 17 } else { 16 };
            counts[symbol as usize] += repeats(symbol, n as usize - k);
        }
    }
    let used = counts.iter().filter(|&&c| c != 0).count();
    huffman(&counts, 5, lengths);
    let mut bits = counts[16] * 2 + counts[17] * 3;
    if used == 1 {
        // its one symbol takes no bits, its length is free: 4 is among the cheapest to send; all
        // 18 lengths are sent, as they never add up to a full code
        for l in lengths.iter_mut().filter(|l| **l != 0) {
            *l = 4;
        }
    } else {
        bits += counts.iter().zip(lengths.iter()).map(|(&c, &l)| c * u32::from(l)).sum::<u32>();
    }
    let zero = |k: usize| lengths[LENGTH_ORDER[k]] == 0;
    let skip = if zero(0) && zero(1) { if zero(2) { 3 } else { 2 } } else { 0 };
    let end = if used == 1 { 18 } else { (0..18).rev().find(|&k| !zero(k)).unwrap() + 1 };
    bits += 2 + (skip..end).map(|k| LENGTH_CODE[lengths[LENGTH_ORDER[k]] as usize].0).sum::<u32>();
    (bits, skip)
}

/// The bits to describe a code with these lengths (complete, or one symbol) in an alphabet of
/// `alphabet` symbols. The description itself goes to `form` if given.
fn describe(lengths: &[u8], alphabet: usize, runs: &mut Runs, form: Option<&mut Form>) -> u32 {
    let mut listed = [0u16; 4];
    let mut n = 0;
    for (s, &l) in lengths.iter().enumerate() {
        if l != 0 {
            if n < 4 {
                listed[n] = s as u16;
            }
            n += 1;
        }
    }
    let mut simple = u32::MAX;
    if n <= 4 {
        let n = n.max(1);
        simple = 4 + n as u32 * symbol_bits(alphabet) + u32::from(n == 4);
    }
    let mut best = u32::MAX;
    let mut best_code = [0u8; 18];
    let mut best_skip = 0;
    let mut best_tokens = Vec::new();
    if n > 1 {
        // the runs are cut by the cost of the code length symbols, and those by the cut
        let mut cost = [4u32; 18];
        cost[16] = 3;
        cost[17] = 3;
        runs.set(lengths);
        for _ in 0..3 {
            let mut code = [0u8; 18];
            let (bits, skip) = complex_bits(runs, &cost, &mut code);
            if bits >= best {
                break;
            }
            best = bits;
            if form.is_some() {
                (best_code, best_skip) = (code, skip);
                best_tokens = tokenize(runs, &cost);
            }
            for (c, &l) in cost.iter_mut().zip(&code) {
                *c = if l == 0 { 6 } else { u32::from(l) };
            }
        }
    }
    let bits = simple.min(best);
    if let Some(form) = form {
        *form = if simple <= best {
            let n = n.max(1);
            let mut order = listed[..n].to_vec();
            order.sort_by_key(|&s| (lengths[s as usize], s));
            Form::Simple(order, n == 4 && lengths.contains(&3))
        } else {
            Form::Complex(best_code, best_skip, best_tokens)
        };
    }
    bits
}

/// A chosen prefix code.
#[derive(Clone, Debug, Default)]
pub struct Code {
    pub lengths: Vec<u8>,
    codes: Vec<u16>,
    form: Form,
    single: bool,
    alphabet: usize,
}

impl Code {
    pub fn new(lengths: &[u8], alphabet: usize) -> Code {
        let mut form = Form::None;
        describe(lengths, alphabet, &mut Runs::default(), Some(&mut form));
        let single = lengths.iter().filter(|&&l| l != 0).count() <= 1;
        Code { lengths: lengths.to_vec(), codes: codes(lengths), form, single, alphabet }
    }
    pub fn put(&self, out: &mut Bits, symbol: usize) {
        if !self.single {
            debug_assert!(self.lengths[symbol] != 0, "symbol {symbol} has no code");
            out.put(u64::from(self.codes[symbol]), u32::from(self.lengths[symbol]));
        }
    }
    /// The description.
    pub fn write(&self, out: &mut Bits) {
        match &self.form {
            Form::None => unreachable!("a code always has a description"),
            Form::Simple(symbols, uneven) => {
                out.put(1, 2);
                out.put(symbols.len() as u64 - 1, 2);
                for &s in symbols {
                    out.put(u64::from(s), symbol_bits(self.alphabet));
                }
                if symbols.len() == 4 {
                    out.put(u64::from(*uneven), 1);
                }
            }
            Form::Complex(code, skip, tokens) => {
                out.put(*skip as u64, 2);
                let used = code.iter().filter(|&&l| l != 0).count();
                let end = if used == 1 { 18 } else { (0..18).rev().find(|&k| code[LENGTH_ORDER[k]] != 0).unwrap() + 1 };
                for k in *skip..end {
                    let (n, v) = LENGTH_CODE[code[LENGTH_ORDER[k]] as usize];
                    out.put(v, n);
                }
                let values = codes(code);
                for &(s, extra) in tokens {
                    if used > 1 {
                        out.put(u64::from(values[s as usize]), u32::from(code[s as usize]));
                    }
                    match s {
                        16 => out.put(u64::from(extra), 2),
                        17 => out.put(u64::from(extra), 3),
                        _ => {}
                    }
                }
            }
        }
    }
}

/// Buffers `Tables` reuses.
#[derive(Default)]
pub struct Tables {
    runs: Runs,
}

fn symbols_bits(real: &[u32], lengths: &[u8]) -> u32 {
    real.iter().zip(lengths).map(|(&c, &l)| c * u32::from(l)).sum()
}

impl Tables {
    /// The bits of the code built from `counts` for symbols used `real` times: description and
    /// symbols.
    fn total(&mut self, real: &[u32], counts: &[u32], alphabet: usize, lengths: &mut [u8]) -> u32 {
        huffman(counts, 15, lengths);
        let used = lengths[..counts.len()].iter().filter(|&&l| l != 0).count();
        let d = describe(&lengths[..counts.len()], alphabet, &mut self.runs, None);
        if used <= 1 { d } else { d + symbols_bits(real, lengths) }
    }

    /// `best`'s bits, or `quick`'s.
    pub fn bits(&mut self, real: &[u32], alphabet: usize, exact: bool) -> u32 {
        if exact { self.best(real, alphabet).1 } else { self.quick(real, alphabet).0 }
    }

    /// A quick good code for `real` (the smaller of the plain Huffman code and one from smoothed
    /// counts): its bits, description and symbols, and whether it is the smoothed one.
    pub fn quick(&mut self, real: &[u32], alphabet: usize) -> (u32, bool) {
        let mut lengths = [0u8; MAX];
        let plain = self.total(real, real, alphabet, &mut lengths);
        let mut c = [0u32; MAX];
        let c = &mut c[..real.len()];
        c.copy_from_slice(real);
        smooth(c);
        // most often nothing to smooth
        if c == real {
            return (plain, false);
        }
        let smoothed = self.total(real, c, alphabet, &mut lengths);
        (plain.min(smoothed), smoothed < plain)
    }

    /// The lengths of `quick`'s code, by which of the two it is.
    pub fn lengths_of(real: &[u32], smoothed: bool) -> Vec<u8> {
        let mut out = vec![0; real.len()];
        if smoothed {
            let mut c = real.to_vec();
            smooth(&mut c);
            huffman(&c, 15, &mut out);
        } else {
            huffman(real, 15, &mut out);
        }
        out
    }

    /// A code for `real` whose description and symbols together are small: from the better of the
    /// two of `quick`, one symbol's count at a time (a neighbour's, double, half, one more or
    /// less, zero), then runs of 2 to 10 symbols given one count, whatever shortens the exact
    /// total, until nothing does. Returns the lengths and the total bits.
    pub fn best(&mut self, real: &[u32], alphabet: usize) -> (Vec<u8>, u32) {
        let len = real.len();
        let mut lengths = [0u8; MAX];
        let mut c = [0u32; MAX];
        c[..len].copy_from_slice(real);
        let mut best = self.total(real, real, alphabet, &mut lengths);
        let used = real.iter().filter(|&&x| x != 0).count();
        if used > 2 {
            let mut d = c;
            smooth(&mut d[..len]);
            let t = self.total(real, &d[..len], alphabet, &mut lengths);
            if t < best {
                (best, c) = (t, d);
            }
            loop {
                let before = best;
                for i in 0..len {
                    let was = c[i];
                    let near = |k: usize| if k < len { c[k] } else { 0 };
                    let (left, right) = (near(i.wrapping_sub(1)), near(i + 1));
                    // far from any used symbol nothing changes
                    if was == 0 && left == 0 && right == 0 {
                        continue;
                    }
                    let mut keep = was;
                    for v in [left, right, was * 2, was / 2, was + 1, was.saturating_sub(1), 0, 1] {
                        if v == was || (v == 0 && real[i] != 0) {
                            continue;
                        }
                        c[i] = v;
                        let t = self.total(real, &c[..len], alphabet, &mut lengths);
                        if t < best {
                            (best, keep) = (t, v);
                        }
                    }
                    c[i] = keep;
                }
                for run in 2..=10usize {
                    for i in 0..len.saturating_sub(run) {
                        if c[i..i + run].iter().all(|&v| v == c[i]) || real[i..i + run].iter().all(|&v| v == 0) {
                            continue;
                        }
                        let old = c;
                        let mut won = old;
                        let sum: u32 = c[i..i + run].iter().sum();
                        let most = *c[i..i + run].iter().max().unwrap();
                        for v in [c[i], c[i + run - 1], sum / run as u32, sum.div_ceil(run as u32), most] {
                            for fill in [false, true] {
                                let mut d = old;
                                for k in i..i + run {
                                    if real[k] != 0 {
                                        d[k] = v.max(1);
                                    } else if fill {
                                        d[k] = v;
                                    }
                                }
                                if d == old {
                                    continue;
                                }
                                let t = self.total(real, &d[..len], alphabet, &mut lengths);
                                if t < best {
                                    (best, won) = (t, d);
                                }
                            }
                        }
                        c = won;
                    }
                }
                if best == before {
                    break;
                }
            }
        }
        huffman(&c[..len], 15, &mut lengths);
        (lengths[..len].to_vec(), best)
    }
}

/// Counts evened out so that neighbours get equal code lengths (BrotliOptimizeHuffmanCountsForRle
/// of Google's encoder): stretches of close counts given their mean.
fn smooth(counts: &mut [u32]) {
    let used = counts.iter().filter(|&&c| c != 0).count();
    if used < 16 {
        return;
    }
    let len = counts.iter().rposition(|&c| c != 0).map_or(0, |e| e + 1);
    if len == 0 {
        return;
    }
    let counts = &mut counts[..len];
    let least = counts.iter().copied().filter(|&c| c != 0).min().unwrap();
    if least < 4 && len - used < 6 {
        for i in 1..len.saturating_sub(1) {
            if counts[i - 1] != 0 && counts[i] == 0 && counts[i + 1] != 0 {
                counts[i] = 1;
            }
        }
    }
    if used < 28 {
        return;
    }
    // stretches already good for the repeat symbols are left alone
    let mut good = [false; MAX];
    let mut i = 0;
    while i < len {
        let mut n = 1;
        while i + n < len && counts[i + n] == counts[i] {
            n += 1;
        }
        if (counts[i] == 0 && n >= 5) || (counts[i] != 0 && n >= 7) {
            good[i..i + n].fill(true);
        }
        i += n;
    }
    let limit = |a: usize, counts: &[u32]| (256 * (counts[a] as usize + counts[a + 1] as usize + counts[a + 2] as usize)) / 3 + 420;
    let mut stride = 0usize;
    let mut sum = 0usize;
    let mut lim = if len > 2 { limit(0, counts) } else { 0 };
    for i in 0..=len {
        if i == len || good[i] || (i != 0 && good[i - 1]) || (256 * counts[i] as usize).wrapping_sub(lim).wrapping_add(1240) >= 2 * 1240 {
            if stride >= 4 || (stride >= 3 && sum == 0) {
                let mut mean = (sum + stride / 2) / stride;
                if mean == 0 {
                    mean = 1;
                }
                if sum == 0 {
                    mean = 0;
                }
                for k in 0..stride {
                    counts[i - k - 1] = mean as u32;
                }
            }
            stride = 0;
            sum = 0;
            lim = if i + 2 < len {
                limit(i, counts)
            } else if i < len {
                256 * counts[i] as usize
            } else {
                0
            };
        }
        stride += 1;
        if i != len {
            sum += counts[i] as usize;
            if stride >= 4 {
                lim = (256 * sum + stride / 2) / stride;
            }
            if stride == 4 {
                lim += 120;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn huffman_is_complete_and_limited() {
        let mut counts = [0u32; 40];
        let (mut a, mut b) = (1u32, 1u32);
        for c in &mut counts[..30] {
            *c = a;
            (a, b) = (b, a + b);
        }
        for limit in [15u8, 5] {
            let n = if limit == 5 { 18 } else { 40 };
            let mut l = [0u8; 40];
            huffman(&counts[..n], limit, &mut l);
            assert!(l.iter().all(|&x| x <= limit));
            assert_eq!(l.iter().filter(|&&x| x != 0).map(|&x| 1u32 << (15 - x)).sum::<u32>(), 1 << 15);
        }
    }

    #[test]
    fn repeat_symbols_make_the_run() {
        for (symbol, bits) in [(16u8, 2u32), (17, 3)] {
            for n in 3..400 {
                let mut t = Vec::new();
                repeat(&mut t, symbol, n);
                assert_eq!(t.len() as u32, repeats(symbol, n));
                // as a decoder adds them up
                let mut total = 0usize;
                for &(_, e) in &t {
                    total = if total == 0 { 0 } else { (total - 2) << bits };
                    total += e as usize + 3;
                }
                assert_eq!(total, n, "{symbol} {n}");
            }
        }
    }
}
