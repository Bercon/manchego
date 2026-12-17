//! The CPU reference encoder. Every step is integer arithmetic over flat arrays, written so that
//! `shader.wgsl` can follow it line by line and produce the same bits.

pub const HBITS: u32 = 15;
pub const HSIZE: usize = 1 << HBITS;
pub const CHAIN: u32 = 32; // hash chain steps per position
pub const K: usize = 6; // stored matches per position
pub const NICE: u32 = 128; // stop the chain walk at this length
pub const MAXCMP: u32 = 1024; // longest match measured
pub const RELAX: u32 = 64; // lengths relaxed one by one up to this, then only the full length
pub const MAXDIST: u32 = (1 << 16) - 16;
pub const NONE: u32 = 0xFFFF_FFFF;
pub const INF: u32 = 0xFFFF_FFFF;

pub const INS_BASE: [u32; 24] = [0, 1, 2, 3, 4, 5, 6, 8, 10, 14, 18, 26, 34, 50, 66, 98, 130, 194, 322, 578, 1090, 2114, 6210, 22594];
pub const INS_EXTRA: [u32; 24] = [0, 0, 0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 7, 8, 9, 10, 12, 14, 24];
pub const COPY_BASE: [u32; 24] = [2, 3, 4, 5, 6, 7, 8, 9, 10, 12, 14, 18, 22, 30, 38, 54, 70, 102, 134, 198, 326, 582, 1094, 2118];
pub const COPY_EXTRA: [u32; 24] = [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 7, 8, 9, 10, 24];
const CMD_BASE: [u32; 9] = [128, 192, 384, 256, 320, 512, 448, 576, 640];
const STORAGE_ORDER: [usize; 18] = [1, 2, 3, 4, 0, 5, 17, 6, 16, 7, 8, 9, 10, 11, 12, 13, 14, 15];
const CL_BITS: [u32; 6] = [2, 4, 3, 2, 2, 4];
const CL_SYM: [u32; 6] = [0, 7, 3, 2, 1, 15];

/// How a page is parsed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Params {
    /// false: greedy with a one-step lazy check; true: the optimal parse
    pub optimal: bool,
    /// passes of the optimal parse (the first with guessed costs)
    pub passes: u32,
}

impl Params {
    pub const GREEDY: Params = Params { optimal: false, passes: 1 };
    pub const OPTIMAL: Params = Params { optimal: true, passes: 3 };
    pub fn flags(self) -> u32 {
        (self.optimal as u32) | (self.passes << 8)
    }
}

pub fn log2_floor(x: u32) -> u32 {
    31 - x.leading_zeros()
}

/// log2(x) in 1/256 bits, the mantissa linearly interpolated. x >= 1.
pub fn log2q8(x: u32) -> u32 {
    let e = log2_floor(x);
    let f = if e >= 8 { (x >> (e - 8)) & 0xFF } else { (x << (8 - e)) & 0xFF };
    e * 256 + f
}

fn hash4(d: &[u8], i: usize) -> usize {
    let v = d[i] as u32 | (d[i + 1] as u32) << 8 | (d[i + 2] as u32) << 16 | (d[i + 3] as u32) << 24;
    (v.wrapping_mul(0x1E35_A7BD) >> (32 - HBITS)) as usize
}

fn match_len(d: &[u8], a: usize, b: usize, max: u32) -> u32 {
    let mut l = 0;
    while l < max && d[a + l as usize] == d[b + l as usize] {
        l += 1;
    }
    l
}

pub fn ins_code(n: u32) -> u32 {
    if n < 6 {
        n
    } else if n < 130 {
        let nb = log2_floor(n - 2) - 1;
        (nb << 1) + ((n - 2) >> nb) + 2
    } else if n < 2114 {
        log2_floor(n - 66) + 10
    } else if n < 6210 {
        21
    } else if n < 22594 {
        22
    } else {
        23
    }
}

pub fn copy_code(n: u32) -> u32 {
    if n < 10 {
        n - 2
    } else if n < 134 {
        let nb = log2_floor(n - 6) - 1;
        (nb << 1) + ((n - 6) >> nb) + 4
    } else if n < 2118 {
        log2_floor(n - 70) + 12
    } else {
        23
    }
}

pub fn cmd_sym(ic: u32, cc: u32, implicit: bool) -> u32 {
    let low = ((ic & 7) << 3) | (cc & 7);
    if implicit && ic < 8 && cc < 16 {
        if cc < 8 { low } else { low | 64 }
    } else {
        CMD_BASE[((ic >> 3) * 3 + (cc >> 3)) as usize] | low
    }
}

/// The distance code for `d` given the cache (c[0] the last distance): (code, extra bits, extra value).
pub fn dist_code(d: u32, c: &[u32; 4]) -> (u32, u32, u32) {
    for k in 0..4 {
        if d == c[k] {
            return (k as u32, 0, 0);
        }
    }
    for j in 4..16u32 {
        let base = if j < 10 { c[0] } else { c[1] };
        let k = (j - 4) % 6;
        let off = (k >> 1) + 1;
        let v = if k & 1 == 0 { base.wrapping_sub(off) } else { base + off };
        if v == d {
            return (j, 0, 0);
        }
    }
    let x = d + 3;
    let nb = log2_floor(x) - 1;
    (16 + ((nb - 1) << 1) + ((x >> nb) & 1), nb, x & ((1 << nb) - 1))
}

fn push_cache(c: &mut [u32; 4], code: u32, d: u32) {
    if code != 0 {
        *c = [d, c[0], c[1], c[2]];
    }
}

pub const CACHE0: [u32; 4] = [4, 11, 15, 16];

/// The per-page working memory, as the GPU has it.
pub struct Scratch {
    pub head: Vec<u32>,
    pub prev: Vec<u32>,
    pub matches: Vec<u32>, // n * K, packed len << 16 | dist, 0 = none
    pub cost: Vec<u32>,
    pub edge: Vec<u32>,
    pub litlen: Vec<u32>,
    pub cache: Vec<[u32; 4]>,
    pub cmds: Vec<[u32; 3]>, // insert, copy, distance (copy 0: the last insert-only command)
}

impl Scratch {
    pub fn new() -> Scratch {
        Scratch { head: vec![], prev: vec![], matches: vec![], cost: vec![], edge: vec![], litlen: vec![], cache: vec![], cmds: vec![] }
    }
}

impl Default for Scratch {
    fn default() -> Self {
        Self::new()
    }
}

pub fn build_chain(d: &[u8], s: &mut Scratch) {
    let n = d.len();
    s.head.clear();
    s.head.resize(HSIZE, NONE);
    s.prev.clear();
    s.prev.resize(n, NONE);
    if n >= 4 {
        for i in 0..=n - 4 {
            let h = hash4(d, i);
            s.prev[i] = s.head[h];
            s.head[h] = i as u32;
        }
    }
}

/// The matches at i: lengths increasing, nearest first.
pub fn find_matches(d: &[u8], prev: &[u32], i: usize, out: &mut [u32]) {
    let n = d.len();
    for o in out.iter_mut().take(K) {
        *o = 0;
    }
    let max = ((n - i) as u32).min(MAXCMP);
    if max < 4 {
        return;
    }
    let mut best = 3u32;
    let mut cnt = 0usize;
    let mut p = prev[i];
    let mut depth = 0;
    while p != NONE && depth < CHAIN {
        let dist = i as u32 - p;
        if dist > MAXDIST {
            break;
        }
        if d[p as usize + best as usize] == d[i + best as usize] {
            let l = match_len(d, p as usize, i, max);
            if l > best {
                best = l;
                let e = (l << 16) | dist;
                if cnt < K {
                    out[cnt] = e;
                    cnt += 1;
                } else {
                    out[K - 1] = e;
                }
                if l >= NICE || l >= max {
                    break;
                }
            }
        }
        p = prev[p as usize];
        depth += 1;
    }
}

pub fn find_all_matches(d: &[u8], s: &mut Scratch) {
    let n = d.len();
    s.matches.clear();
    s.matches.resize(n * K, 0);
    for i in 0..n {
        let (prev, m) = (&s.prev, &mut s.matches[i * K..i * K + K]);
        find_matches(d, prev, i, m);
    }
}

/// Costs in 1/256 bit: literals, commands, distances.
pub struct Costs {
    pub lit: [u32; 256],
    pub cmd: [u32; 704],
    pub dist: [u32; 64],
}

fn costs_from(h: &[u32], out: &mut [u32]) {
    let total: u32 = h.iter().sum::<u32>().max(1);
    let lt = log2q8(total);
    for (o, &c) in out.iter_mut().zip(h) {
        *o = if c == 0 { lt + 512 } else { lt - log2q8(c) };
    }
}

pub fn initial_costs(d: &[u8]) -> Costs {
    let mut h = [0u32; 256];
    for &b in d {
        h[b as usize] += 1;
    }
    let mut c = Costs { lit: [0; 256], cmd: [0; 704], dist: [0; 64] };
    costs_from(&h, &mut c.lit);
    for (i, v) in c.cmd.iter_mut().enumerate() {
        *v = log2q8(11 + i as u32);
    }
    for (i, v) in c.dist.iter_mut().enumerate() {
        *v = log2q8(20 + i as u32);
    }
    c
}

/// The optimal parse with the given costs, into s.cmds.
pub fn optimal_parse(d: &[u8], s: &mut Scratch, c: &Costs) {
    let n = d.len();
    s.cost.clear();
    s.cost.resize(n + 1, INF);
    s.edge.clear();
    s.edge.resize(n + 1, 0);
    s.litlen.clear();
    s.litlen.resize(n + 1, 0);
    s.cache.clear();
    s.cache.resize(n + 1, CACHE0);
    s.cost[0] = 0;
    for i in 0..n {
        let ci = s.cost[i];
        let cache = s.cache[i];
        // a literal
        let lc = ci + c.lit[d[i] as usize];
        if lc < s.cost[i + 1] {
            s.cost[i + 1] = lc;
            s.edge[i + 1] = 0;
            s.litlen[i + 1] = s.litlen[i] + 1;
            s.cache[i + 1] = cache;
        }
        let ic = ins_code(s.litlen[i]);
        let base = ci + INS_EXTRA[ic as usize] * 256;
        let max = ((n - i) as u32).min(MAXCMP);
        // the cached distances
        for k in 0..4 {
            let dd = cache[k];
            if dd as usize > i || (k > 0 && cache[..k].contains(&dd)) {
                continue;
            }
            let l = match_len(d, i - dd as usize, i, max);
            if l >= 2 {
                relax_match(s, c, i, base, ic, &cache, dd, 1, l);
            }
        }
        // the hash matches
        let mut prev_len = 3;
        for k in 0..K {
            let e = s.matches[i * K + k];
            if e == 0 {
                break;
            }
            let l = e >> 16;
            relax_match(s, c, i, base, ic, &cache, e & 0xFFFF, prev_len, l);
            prev_len = l;
        }
    }
    // the path, backwards into litlen as forward edges (path nodes only)
    let mut j = n;
    while j > 0 {
        let e = s.edge[j];
        let len = if e == 0 { 1 } else { e >> 16 } as usize;
        j -= len;
        s.litlen[j] = e;
    }
    s.cmds.clear();
    let mut i = 0;
    let mut ins = 0;
    while i < n {
        let e = s.litlen[i];
        if e == 0 {
            ins += 1;
            i += 1;
        } else {
            s.cmds.push([ins, e >> 16, e & 0xFFFF]);
            ins = 0;
            i += (e >> 16) as usize;
        }
    }
    if ins > 0 {
        s.cmds.push([ins, 0, 0]);
    }
}

/// Relaxes lengths (from, to] (one by one up to RELAX, then only `to`) at distance dd.
#[allow(clippy::too_many_arguments)]
fn relax_match(s: &mut Scratch, c: &Costs, i: usize, base: u32, ic: u32, cache: &[u32; 4], dd: u32, from: u32, to: u32) {
    let (code, nb, _) = dist_code(dd, cache);
    let dcost = c.dist[code as usize] + nb * 256;
    let mut nc = *cache;
    push_cache(&mut nc, code, dd);
    let mut l = from + 1;
    while l <= to {
        let cc = copy_code(l);
        let sym = cmd_sym(ic, cc, code == 0);
        let mut v = base + c.cmd[sym as usize] + COPY_EXTRA[cc as usize] * 256;
        if sym >= 128 {
            v += dcost;
        }
        let t = i + l as usize;
        if v < s.cost[t] {
            s.cost[t] = v;
            s.edge[t] = (l << 16) | dd;
            s.litlen[t] = 0;
            s.cache[t] = nc;
        }
        l = if l >= RELAX && l < to { to } else { l + 1 };
    }
}

/// Greedy with a one-step lazy check, into s.cmds.
pub fn greedy_parse(d: &[u8], s: &mut Scratch) {
    let n = d.len();
    s.cmds.clear();
    let mut cache = CACHE0;
    let mut i = 0;
    let mut ins = 0;
    while i < n {
        let (l, dd) = best_at(d, s, i, &cache);
        let mut take = l >= 4 || (l >= 2 && dist_code(dd, &cache).0 < 4 && l >= 3);
        if take && i + 1 < n {
            let (l1, _) = best_at(d, s, i + 1, &cache);
            if l1 > l + 1 {
                take = false;
            }
        }
        if take {
            s.cmds.push([ins, l, dd]);
            let (code, _, _) = dist_code(dd, &cache);
            push_cache(&mut cache, code, dd);
            ins = 0;
            i += l as usize;
        } else {
            ins += 1;
            i += 1;
        }
    }
    if ins > 0 {
        s.cmds.push([ins, 0, 0]);
    }
}

/// The longest match at i (hash or cache; a cache match wins ties): (len, dist), len 0 if none.
fn best_at(d: &[u8], s: &Scratch, i: usize, cache: &[u32; 4]) -> (u32, u32) {
    let n = d.len();
    let max = ((n - i) as u32).min(MAXCMP);
    let mut bl = 0;
    let mut bd = 0;
    for k in 0..K {
        let e = s.matches[i * K + k];
        if e == 0 {
            break;
        }
        bl = e >> 16;
        bd = e & 0xFFFF;
    }
    for &dd in cache {
        if dd as usize <= i {
            let l = match_len(d, i - dd as usize, i, max);
            if l >= bl && l >= 2 {
                bl = l;
                bd = dd;
            }
        }
    }
    (bl, bd)
}

/// Depth-limited Huffman code lengths (Brotli's way: counts floored at a doubling limit until the
/// depth fits), two-queue merge over symbols sorted by (weight, symbol).
pub fn huff_depths(counts: &[u32], limit: u32, depth: &mut [u32]) {
    let n = counts.len();
    for v in depth.iter_mut().take(n) {
        *v = 0;
    }
    let mut sym: Vec<u32> = (0..n as u32).filter(|&s| counts[s as usize] > 0).collect();
    let m = sym.len();
    if m <= 1 {
        return;
    }
    let mut w = vec![0u32; m];
    let mut iw = vec![0u32; m];
    let mut parent = vec![0u32; 2 * m];
    let mut nd = vec![0u32; 2 * m];
    let mut floor = 1u32;
    loop {
        // insertion sort by (weight, symbol)
        for j in 0..m {
            w[j] = counts[sym[j] as usize].max(floor);
        }
        for j in 1..m {
            let (ws, ss) = (w[j], sym[j]);
            let mut k = j;
            while k > 0 && (w[k - 1] > ws || (w[k - 1] == ws && sym[k - 1] > ss)) {
                w[k] = w[k - 1];
                sym[k] = sym[k - 1];
                k -= 1;
            }
            w[k] = ws;
            sym[k] = ss;
        }
        let (mut li, mut ii) = (0usize, 0usize);
        for k in 0..m - 1 {
            let mut pick = [0u32; 2];
            let mut pw = [0u32; 2];
            for p in 0..2 {
                if li < m && (ii >= k || w[li] <= iw[ii]) {
                    pick[p] = li as u32;
                    pw[p] = w[li];
                    li += 1;
                } else {
                    pick[p] = (m + ii) as u32;
                    pw[p] = iw[ii];
                    ii += 1;
                }
            }
            iw[k] = pw[0] + pw[1];
            parent[pick[0] as usize] = (m + k) as u32;
            parent[pick[1] as usize] = (m + k) as u32;
        }
        let root = 2 * m - 2;
        nd[root] = 0;
        let mut maxd = 0;
        for x in (0..root).rev() {
            nd[x] = nd[parent[x] as usize] + 1;
            maxd = maxd.max(nd[x]);
        }
        if maxd <= limit {
            for j in 0..m {
                depth[sym[j] as usize] = nd[j];
            }
            return;
        }
        floor *= 2;
    }
}

/// Canonical codes, bits reversed for LSB-first writing.
pub fn canonical(depth: &[u32], code: &mut [u32]) {
    let mut bl = [0u32; 16];
    for &d in depth {
        bl[d as usize] += 1;
    }
    bl[0] = 0;
    let mut next = [0u32; 16];
    let mut c = 0;
    for b in 1..16 {
        c = (c + bl[b - 1]) << 1;
        next[b] = c;
    }
    for (s, &d) in depth.iter().enumerate() {
        if d > 0 {
            let v = next[d as usize];
            next[d as usize] += 1;
            code[s] = v.reverse_bits() >> (32 - d);
        } else {
            code[s] = 0;
        }
    }
}

/// The bit writer: LSB first into u32 words; count-only when `write` is false.
pub struct Bits {
    pub words: Vec<u32>,
    pub pos: u32,
    pub write: bool,
}

impl Bits {
    pub fn put(&mut self, nbits: u32, v: u32) {
        if nbits == 0 {
            return;
        }
        if self.write {
            let w = (self.pos >> 5) as usize;
            let o = self.pos & 31;
            while self.words.len() < w + 2 {
                self.words.push(0);
            }
            self.words[w] |= v << o;
            if o + nbits > 32 {
                self.words[w + 1] |= v >> (32 - o);
            }
        }
        self.pos += nbits;
    }
    pub fn bytes(&self) -> Vec<u8> {
        let n = self.pos.div_ceil(8) as usize;
        let mut out: Vec<u8> = self.words.iter().flat_map(|w| w.to_le_bytes()).collect();
        out.resize(n, 0);
        out
    }
}

/// Writes one prefix code's description; fills depth and code.
fn write_prefix_code(b: &mut Bits, counts: &[u32], alpha_bits: u32, depth: &mut [u32], code: &mut [u32]) {
    let n = counts.len();
    huff_depths(counts, 15, depth);
    let mut used = [0u32; 4];
    let mut nused = 0;
    for s in 0..n {
        if counts[s] > 0 {
            if nused < 4 {
                used[nused] = s as u32;
            }
            nused += 1;
        }
    }
    if nused <= 4 {
        let ns = nused.max(1);
        b.put(2, 1);
        b.put(2, ns as u32 - 1);
        // by (depth, symbol): used[] is by symbol already, so a stable sort by depth
        for j in 1..ns {
            let mut k = j;
            while k > 0 && depth[used[k - 1] as usize] > depth[used[k] as usize] {
                used.swap(k - 1, k);
                k -= 1;
            }
        }
        for &u in used.iter().take(ns) {
            b.put(alpha_bits, u);
        }
        if ns == 4 {
            b.put(1, (depth[used[0] as usize] == 1) as u32);
        }
        canonical(depth, code);
        return;
    }
    // the run-length coded code lengths
    let mut last = n;
    while depth[last - 1] == 0 {
        last -= 1;
    }
    let mut seq: Vec<u32> = Vec::with_capacity(last); // symbol | extra << 8
    let mut prev_v = 8;
    let mut i = 0;
    while i < last {
        let v = depth[i];
        let mut reps = 1;
        while i + reps < last && depth[i + reps] == v {
            reps += 1;
        }
        i += reps;
        let mut r = reps as u32;
        if v == 0 {
            if r == 11 {
                seq.push(0);
                r -= 1;
            }
            if r < 3 {
                for _ in 0..r {
                    seq.push(0);
                }
            } else {
                let start = seq.len();
                r -= 3;
                loop {
                    seq.push(17 | (r & 7) << 8);
                    r >>= 3;
                    if r == 0 {
                        break;
                    }
                    r -= 1;
                }
                seq[start..].reverse();
            }
        } else {
            if prev_v != v {
                seq.push(v);
                r -= 1;
            }
            if r == 7 {
                seq.push(v);
                r -= 1;
            }
            if r < 3 {
                for _ in 0..r {
                    seq.push(v);
                }
            } else {
                let start = seq.len();
                r -= 3;
                loop {
                    seq.push(16 | (r & 3) << 8);
                    r >>= 2;
                    if r == 0 {
                        break;
                    }
                    r -= 1;
                }
                seq[start..].reverse();
            }
            prev_v = v;
        }
    }
    let mut clh = [0u32; 18];
    for &e in &seq {
        clh[(e & 0xFF) as usize] += 1;
    }
    let mut cld = [0u32; 18];
    huff_depths(&clh, 5, &mut cld);
    let num_codes = clh.iter().filter(|&&c| c > 0).count();
    let mut hdr = cld;
    if num_codes == 1 {
        for s in 0..18 {
            if clh[s] > 0 {
                hdr[s] = 1;
            }
        }
    }
    let mut to_store = 18;
    if num_codes > 1 {
        while hdr[STORAGE_ORDER[to_store - 1]] == 0 {
            to_store -= 1;
        }
    }
    let mut skip = 0;
    if hdr[STORAGE_ORDER[0]] == 0 && hdr[STORAGE_ORDER[1]] == 0 {
        skip = 2;
        if hdr[STORAGE_ORDER[2]] == 0 {
            skip = 3;
        }
    }
    b.put(2, skip as u32);
    for &o in STORAGE_ORDER.iter().take(to_store).skip(skip) {
        let l = hdr[o] as usize;
        b.put(CL_BITS[l], CL_SYM[l]);
    }
    let mut clc = [0u32; 18];
    canonical(&cld, &mut clc);
    for &e in &seq {
        let s = (e & 0xFF) as usize;
        b.put(cld[s], clc[s]);
        if s == 16 {
            b.put(2, e >> 8);
        } else if s == 17 {
            b.put(3, e >> 8);
        }
    }
    canonical(depth, code);
}

/// Histograms of the commands in s.cmds: (literals, commands, distances).
pub fn histograms(d: &[u8], cmds: &[[u32; 3]]) -> ([u32; 256], [u32; 704], [u32; 64]) {
    let mut hl = [0u32; 256];
    let mut hc = [0u32; 704];
    let mut hd = [0u32; 64];
    let mut cache = CACHE0;
    let mut pos = 0usize;
    for c in cmds {
        let [ins, copy, dd] = *c;
        for &b in &d[pos..pos + ins as usize] {
            hl[b as usize] += 1;
        }
        pos += ins as usize;
        let ic = ins_code(ins);
        if copy == 0 {
            hc[cmd_sym(ic, 0, true) as usize] += 1;
            continue;
        }
        let (code, _, _) = dist_code(dd, &cache);
        let sym = cmd_sym(ic, copy_code(copy), code == 0);
        hc[sym as usize] += 1;
        if sym >= 128 {
            hd[code as usize] += 1;
        }
        push_cache(&mut cache, code, dd);
        pos += copy as usize;
    }
    (hl, hc, hd)
}

/// The stream for the commands (or only its size in bits when `write` is false).
pub fn emit(d: &[u8], cmds: &[[u32; 3]], write: bool) -> Bits {
    let (hl, hc, hd) = histograms(d, cmds);
    let mut b = Bits { words: Vec::new(), pos: 0, write };
    b.put(1, 0); // WBITS 16
    b.put(1, 1); // ISLAST
    b.put(1, 0); // ISLASTEMPTY
    b.put(2, 0); // MNIBBLES 4
    b.put(16, d.len() as u32 - 1);
    b.put(3, 0); // NBLTYPESL, I, D = 1
    b.put(6, 0); // NPOSTFIX, NDIRECT
    b.put(2, 0); // literal context mode
    b.put(2, 0); // NTREESL, NTREESD = 1
    let mut dl = [0u32; 256];
    let mut cl = [0u32; 256];
    let mut dc = [0u32; 704];
    let mut cc_ = [0u32; 704];
    let mut dd_ = [0u32; 64];
    let mut cd = [0u32; 64];
    write_prefix_code(&mut b, &hl, 8, &mut dl, &mut cl);
    write_prefix_code(&mut b, &hc, 10, &mut dc, &mut cc_);
    write_prefix_code(&mut b, &hd, 6, &mut dd_, &mut cd);
    let mut cache = CACHE0;
    let mut pos = 0usize;
    for c in cmds {
        let [ins, copy, dd] = *c;
        let ic = ins_code(ins);
        let last = copy == 0;
        let (code, nb, extra) = if last { (0, 0, 0) } else { dist_code(dd, &cache) };
        let cc = if last { 0 } else { copy_code(copy) };
        let sym = cmd_sym(ic, cc, code == 0) as usize;
        b.put(dc[sym], cc_[sym]);
        b.put(INS_EXTRA[ic as usize], ins - INS_BASE[ic as usize]);
        if !last {
            b.put(COPY_EXTRA[cc as usize], copy - COPY_BASE[cc as usize]);
        }
        for &x in &d[pos..pos + ins as usize] {
            b.put(dl[x as usize], cl[x as usize]);
        }
        pos += ins as usize;
        if last {
            break;
        }
        if sym >= 128 {
            b.put(dd_[code as usize], cd[code as usize]);
            b.put(nb, extra);
        }
        push_cache(&mut cache, code, dd);
        pos += copy as usize;
    }
    b
}

/// The commands for a page.
pub fn parse(d: &[u8], p: Params, s: &mut Scratch) {
    build_chain(d, s);
    find_all_matches(d, s);
    if !p.optimal {
        greedy_parse(d, s);
        return;
    }
    let mut c = initial_costs(d);
    for pass in 0..p.passes {
        optimal_parse(d, s, &c);
        if pass + 1 < p.passes {
            let (hl, hc, hd) = histograms(d, &s.cmds);
            costs_from(&hl, &mut c.lit);
            costs_from(&hc, &mut c.cmd);
            costs_from(&hd, &mut c.dist);
        }
    }
}

/// A whole stream.
pub fn compress(d: &[u8], p: Params) -> Vec<u8> {
    let mut s = Scratch::new();
    parse(d, p, &mut s);
    emit(d, &s.cmds, true).bytes()
}

/// The size in bits only.
pub fn cost_bits(d: &[u8], p: Params, s: &mut Scratch) -> u32 {
    parse(d, p, s);
    emit(d, &s.cmds, false).pos + 0
}
