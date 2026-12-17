// Experiment G1: the encoder of enc.rs, line by line, one page per invocation.
// Every page has its own slice of `ar` (the arena) and of `outb` (word 0: the size in bits, then
// the stream). The layout is computed in `layout()`, and on the host in gpu.rs.

struct Params {
    npages: u32,
    flags: u32,      // bit 0: optimal parse; bits 8..15: passes
    maxn: u32,       // the longest page in the batch
    arena_words: u32,
    out_words: u32,
    write: u32,      // 0: the size only
    first: u32,      // the first page of this dispatch
    _p: u32,
}

@group(0) @binding(0) var<uniform> P: Params;
@group(0) @binding(1) var<storage, read> data: array<u32>;
@group(0) @binding(2) var<storage, read> info: array<u32>; // per page: word offset, length
@group(0) @binding(3) var<storage, read_write> ar: array<u32>;
@group(0) @binding(4) var<storage, read_write> outb: array<u32>;

const HBITS: u32 = 15u;
const HSIZE: u32 = 32768u;
const CHAIN: u32 = 32u;
const K: u32 = 6u;
const NICE: u32 = 128u;
const MAXCMP: u32 = 1024u;
const RELAX: u32 = 64u;
const MAXDIST: u32 = 65520u;
const NONE: u32 = 0xFFFFFFFFu;
const INF: u32 = 0xFFFFFFFFu;

var<private> INS_BASE: array<u32, 24> = array<u32, 24>(0u, 1u, 2u, 3u, 4u, 5u, 6u, 8u, 10u, 14u, 18u, 26u, 34u, 50u, 66u, 98u, 130u, 194u, 322u, 578u, 1090u, 2114u, 6210u, 22594u);
var<private> INS_EXTRA: array<u32, 24> = array<u32, 24>(0u, 0u, 0u, 0u, 0u, 0u, 1u, 1u, 2u, 2u, 3u, 3u, 4u, 4u, 5u, 5u, 6u, 7u, 8u, 9u, 10u, 12u, 14u, 24u);
var<private> COPY_BASE: array<u32, 24> = array<u32, 24>(2u, 3u, 4u, 5u, 6u, 7u, 8u, 9u, 10u, 12u, 14u, 18u, 22u, 30u, 38u, 54u, 70u, 102u, 134u, 198u, 326u, 582u, 1094u, 2118u);
var<private> COPY_EXTRA: array<u32, 24> = array<u32, 24>(0u, 0u, 0u, 0u, 0u, 0u, 0u, 0u, 1u, 1u, 2u, 2u, 3u, 3u, 4u, 4u, 5u, 5u, 6u, 7u, 8u, 9u, 10u, 24u);
var<private> CMD_BASE: array<u32, 9> = array<u32, 9>(128u, 192u, 384u, 256u, 320u, 512u, 448u, 576u, 640u);
var<private> STORAGE_ORDER: array<u32, 18> = array<u32, 18>(1u, 2u, 3u, 4u, 0u, 5u, 17u, 6u, 16u, 7u, 8u, 9u, 10u, 11u, 12u, 13u, 14u, 15u);
var<private> CL_BITS: array<u32, 6> = array<u32, 6>(2u, 4u, 3u, 2u, 2u, 4u);
var<private> CL_SYM: array<u32, 6> = array<u32, 6>(0u, 7u, 3u, 2u, 1u, 15u);

var<private> DB: u32;   // the page's first word in `data`
var<private> N: u32;    // the page's length
var<private> OB: u32;   // the page's first word in `outb`
var<private> BITPOS: u32;
var<private> NCMD: u32;

// the arena layout
var<private> O_HEAD: u32;
var<private> O_PREV: u32;
var<private> O_MATCH: u32;
var<private> O_COST: u32;
var<private> O_EDGE: u32;
var<private> O_LITLEN: u32;
var<private> O_C01: u32;
var<private> O_C23: u32;
var<private> O_CMDS: u32;
var<private> O_CL: u32;   // costs: literals 256, commands 704, distances 64
var<private> O_HL: u32;   // histograms, the same shape
var<private> O_DL: u32;   // depths, the same shape
var<private> O_KL: u32;   // codes, the same shape
var<private> O_SYM: u32;
var<private> O_W: u32;
var<private> O_IW: u32;
var<private> O_PAR: u32;
var<private> O_ND: u32;
var<private> O_SEQ: u32;
var<private> O_CLH: u32;  // 18 each: histogram, depths, header depths, codes
var<private> O_CLD: u32;
var<private> O_HDR: u32;
var<private> O_CLC: u32;

fn set_layout(page: u32) {
    let m = P.maxn;
    var o = page * P.arena_words;
    O_HEAD = o; o += HSIZE;
    O_PREV = o; o += m;
    O_MATCH = o; o += m * K;
    O_COST = o; o += m + 1u;
    O_EDGE = o; o += m + 1u;
    O_LITLEN = o; o += m + 1u;
    O_C01 = o; o += m + 1u;
    O_C23 = o; o += m + 1u;
    O_CMDS = o; o += 3u * (m + 1u);
    O_CL = o; o += 1024u;
    O_HL = o; o += 1024u;
    O_DL = o; o += 1024u;
    O_KL = o; o += 1024u;
    O_SYM = o; o += 704u;
    O_W = o; o += 704u;
    O_IW = o; o += 704u;
    O_PAR = o; o += 1408u;
    O_ND = o; o += 1408u;
    O_SEQ = o; o += 720u;
    O_CLH = o; o += 18u;
    O_CLD = o; o += 18u;
    O_HDR = o; o += 18u;
    O_CLC = o; o += 18u;
}

fn byte_at(i: u32) -> u32 {
    return (data[DB + (i >> 2u)] >> ((i & 3u) * 8u)) & 0xFFu;
}

fn log2_floor(x: u32) -> u32 {
    return firstLeadingBit(x);
}

fn log2q8(x: u32) -> u32 {
    let e = log2_floor(x);
    var f: u32;
    if (e >= 8u) { f = (x >> (e - 8u)) & 0xFFu; } else { f = (x << (8u - e)) & 0xFFu; }
    return e * 256u + f;
}

fn hash4(i: u32) -> u32 {
    let v = byte_at(i) | (byte_at(i + 1u) << 8u) | (byte_at(i + 2u) << 16u) | (byte_at(i + 3u) << 24u);
    return (v * 0x1E35A7BDu) >> (32u - HBITS);
}

fn match_len(a: u32, b: u32, mx: u32) -> u32 {
    var l = 0u;
    while (l < mx && byte_at(a + l) == byte_at(b + l)) {
        l += 1u;
    }
    return l;
}

fn ins_code(n: u32) -> u32 {
    if (n < 6u) { return n; }
    if (n < 130u) {
        let nb = log2_floor(n - 2u) - 1u;
        return (nb << 1u) + ((n - 2u) >> nb) + 2u;
    }
    if (n < 2114u) { return log2_floor(n - 66u) + 10u; }
    if (n < 6210u) { return 21u; }
    if (n < 22594u) { return 22u; }
    return 23u;
}

fn copy_code(n: u32) -> u32 {
    if (n < 10u) { return n - 2u; }
    if (n < 134u) {
        let nb = log2_floor(n - 6u) - 1u;
        return (nb << 1u) + ((n - 6u) >> nb) + 4u;
    }
    if (n < 2118u) { return log2_floor(n - 70u) + 12u; }
    return 23u;
}

fn cmd_sym(ic: u32, cc: u32, implicit: bool) -> u32 {
    let low = ((ic & 7u) << 3u) | (cc & 7u);
    if (implicit && ic < 8u && cc < 16u) {
        if (cc < 8u) { return low; }
        return low | 64u;
    }
    return CMD_BASE[(ic >> 3u) * 3u + (cc >> 3u)] | low;
}

// (code, extra bits, extra value)
fn dist_code(d: u32, c: vec4<u32>) -> vec3<u32> {
    for (var k = 0u; k < 4u; k++) {
        if (d == c[k]) { return vec3<u32>(k, 0u, 0u); }
    }
    for (var j = 4u; j < 16u; j++) {
        var base = c[1];
        if (j < 10u) { base = c[0]; }
        let k = (j - 4u) % 6u;
        let off = (k >> 1u) + 1u;
        var v = base + off;
        if ((k & 1u) == 0u) { v = base - off; }
        if (v == d) { return vec3<u32>(j, 0u, 0u); }
    }
    let x = d + 3u;
    let nb = log2_floor(x) - 1u;
    return vec3<u32>(16u + ((nb - 1u) << 1u) + ((x >> nb) & 1u), nb, x & ((1u << nb) - 1u));
}

fn push_cache(c: vec4<u32>, code: u32, d: u32) -> vec4<u32> {
    if (code != 0u) { return vec4<u32>(d, c[0], c[1], c[2]); }
    return c;
}

fn get_cache(i: u32) -> vec4<u32> {
    let a = ar[O_C01 + i];
    let b = ar[O_C23 + i];
    return vec4<u32>(a & 0xFFFFu, a >> 16u, b & 0xFFFFu, b >> 16u);
}

fn set_cache(i: u32, c: vec4<u32>) {
    ar[O_C01 + i] = c[0] | (c[1] << 16u);
    ar[O_C23 + i] = c[2] | (c[3] << 16u);
}

const CACHE0: vec4<u32> = vec4<u32>(4u, 11u, 15u, 16u);

fn build_chain() {
    for (var h = 0u; h < HSIZE; h++) { ar[O_HEAD + h] = NONE; }
    for (var i = 0u; i < N; i++) { ar[O_PREV + i] = NONE; }
    if (N >= 4u) {
        for (var i = 0u; i <= N - 4u; i++) {
            let h = hash4(i);
            ar[O_PREV + i] = ar[O_HEAD + h];
            ar[O_HEAD + h] = i;
        }
    }
}

fn find_matches(i: u32) {
    let out = O_MATCH + i * K;
    for (var k = 0u; k < K; k++) { ar[out + k] = 0u; }
    let mx = min(N - i, MAXCMP);
    if (mx < 4u) { return; }
    var best = 3u;
    var cnt = 0u;
    var p = ar[O_PREV + i];
    var depth = 0u;
    while (p != NONE && depth < CHAIN) {
        let dist = i - p;
        if (dist > MAXDIST) { break; }
        if (byte_at(p + best) == byte_at(i + best)) {
            let l = match_len(p, i, mx);
            if (l > best) {
                best = l;
                let e = (l << 16u) | dist;
                if (cnt < K) {
                    ar[out + cnt] = e;
                    cnt += 1u;
                } else {
                    ar[out + K - 1u] = e;
                }
                if (l >= NICE || l >= mx) { break; }
            }
        }
        p = ar[O_PREV + p];
        depth += 1u;
    }
}

fn costs_from(h: u32, o: u32, n: u32) {
    var total = 0u;
    for (var s = 0u; s < n; s++) { total += ar[h + s]; }
    let lt = log2q8(max(total, 1u));
    for (var s = 0u; s < n; s++) {
        let c = ar[h + s];
        if (c == 0u) { ar[o + s] = lt + 512u; } else { ar[o + s] = lt - log2q8(c); }
    }
}

fn initial_costs() {
    for (var s = 0u; s < 256u; s++) { ar[O_HL + s] = 0u; }
    for (var i = 0u; i < N; i++) {
        let b = byte_at(i);
        ar[O_HL + b] += 1u;
    }
    costs_from(O_HL, O_CL, 256u);
    for (var s = 0u; s < 704u; s++) { ar[O_CL + 256u + s] = log2q8(11u + s); }
    for (var s = 0u; s < 64u; s++) { ar[O_CL + 960u + s] = log2q8(20u + s); }
}

fn relax_match(i: u32, base: u32, ic: u32, cache: vec4<u32>, dd: u32, lo: u32, to: u32) {
    let dc = dist_code(dd, cache);
    let code = dc.x;
    let dcost = ar[O_CL + 960u + code] + dc.y * 256u;
    let nc = push_cache(cache, code, dd);
    var l = lo + 1u;
    while (l <= to) {
        let cc = copy_code(l);
        let sym = cmd_sym(ic, cc, code == 0u);
        var v = base + ar[O_CL + 256u + sym] + COPY_EXTRA[cc] * 256u;
        if (sym >= 128u) { v += dcost; }
        let t = i + l;
        if (v < ar[O_COST + t]) {
            ar[O_COST + t] = v;
            ar[O_EDGE + t] = (l << 16u) | dd;
            ar[O_LITLEN + t] = 0u;
            set_cache(t, nc);
        }
        if (l >= RELAX && l < to) { l = to; } else { l += 1u; }
    }
}

fn push_cmd(ins: u32, copy: u32, d: u32) {
    let o = O_CMDS + NCMD * 3u;
    ar[o] = ins;
    ar[o + 1u] = copy;
    ar[o + 2u] = d;
    NCMD += 1u;
}

fn optimal_parse() {
    for (var i = 0u; i <= N; i++) {
        ar[O_COST + i] = INF;
        ar[O_EDGE + i] = 0u;
        ar[O_LITLEN + i] = 0u;
        set_cache(i, CACHE0);
    }
    ar[O_COST] = 0u;
    for (var i = 0u; i < N; i++) {
        let ci = ar[O_COST + i];
        let cache = get_cache(i);
        let lc = ci + ar[O_CL + byte_at(i)];
        if (lc < ar[O_COST + i + 1u]) {
            ar[O_COST + i + 1u] = lc;
            ar[O_EDGE + i + 1u] = 0u;
            ar[O_LITLEN + i + 1u] = ar[O_LITLEN + i] + 1u;
            set_cache(i + 1u, cache);
        }
        let ic = ins_code(ar[O_LITLEN + i]);
        let base = ci + INS_EXTRA[ic] * 256u;
        let mx = min(N - i, MAXCMP);
        for (var k = 0u; k < 4u; k++) {
            let dd = cache[k];
            var dup = false;
            for (var q = 0u; q < k; q++) { if (cache[q] == dd) { dup = true; } }
            if (dd > i || dup) { continue; }
            let l = match_len(i - dd, i, mx);
            if (l >= 2u) {
                relax_match(i, base, ic, cache, dd, 1u, l);
            }
        }
        var prev_len = 3u;
        for (var k = 0u; k < K; k++) {
            let e = ar[O_MATCH + i * K + k];
            if (e == 0u) { break; }
            let l = e >> 16u;
            relax_match(i, base, ic, cache, e & 0xFFFFu, prev_len, l);
            prev_len = l;
        }
    }
    var j = N;
    while (j > 0u) {
        let e = ar[O_EDGE + j];
        var len = 1u;
        if (e != 0u) { len = e >> 16u; }
        j -= len;
        ar[O_LITLEN + j] = e;
    }
    NCMD = 0u;
    var i = 0u;
    var ins = 0u;
    while (i < N) {
        let e = ar[O_LITLEN + i];
        if (e == 0u) {
            ins += 1u;
            i += 1u;
        } else {
            push_cmd(ins, e >> 16u, e & 0xFFFFu);
            ins = 0u;
            i += e >> 16u;
        }
    }
    if (ins > 0u) { push_cmd(ins, 0u, 0u); }
}

// (len, dist)
fn best_at(i: u32, cache: vec4<u32>) -> vec2<u32> {
    let mx = min(N - i, MAXCMP);
    var bl = 0u;
    var bd = 0u;
    for (var k = 0u; k < K; k++) {
        let e = ar[O_MATCH + i * K + k];
        if (e == 0u) { break; }
        bl = e >> 16u;
        bd = e & 0xFFFFu;
    }
    for (var k = 0u; k < 4u; k++) {
        let dd = cache[k];
        if (dd <= i) {
            let l = match_len(i - dd, i, mx);
            if (l >= bl && l >= 2u) {
                bl = l;
                bd = dd;
            }
        }
    }
    return vec2<u32>(bl, bd);
}

fn greedy_parse() {
    NCMD = 0u;
    var cache = CACHE0;
    var i = 0u;
    var ins = 0u;
    while (i < N) {
        let b = best_at(i, cache);
        let l = b.x;
        let dd = b.y;
        var take = l >= 4u || (l >= 2u && dist_code(dd, cache).x < 4u && l >= 3u);
        if (take && i + 1u < N) {
            let b1 = best_at(i + 1u, cache);
            if (b1.x > l + 1u) { take = false; }
        }
        if (take) {
            push_cmd(ins, l, dd);
            cache = push_cache(cache, dist_code(dd, cache).x, dd);
            ins = 0u;
            i += l;
        } else {
            ins += 1u;
            i += 1u;
        }
    }
    if (ins > 0u) { push_cmd(ins, 0u, 0u); }
}

fn huff_depths(cnt: u32, n: u32, limit: u32, depth: u32) {
    var m = 0u;
    for (var s = 0u; s < n; s++) {
        ar[depth + s] = 0u;
        if (ar[cnt + s] > 0u) {
            ar[O_SYM + m] = s;
            m += 1u;
        }
    }
    if (m <= 1u) { return; }
    var fl = 1u;
    loop {
        for (var j = 0u; j < m; j++) { ar[O_W + j] = max(ar[cnt + ar[O_SYM + j]], fl); }
        for (var j = 1u; j < m; j++) {
            let ws = ar[O_W + j];
            let ss = ar[O_SYM + j];
            var k = j;
            loop {
                if (k == 0u) { break; }
                let wk = ar[O_W + k - 1u];
                let sk = ar[O_SYM + k - 1u];
                if (!(wk > ws || (wk == ws && sk > ss))) { break; }
                ar[O_W + k] = wk;
                ar[O_SYM + k] = sk;
                k -= 1u;
            }
            ar[O_W + k] = ws;
            ar[O_SYM + k] = ss;
        }
        var li = 0u;
        var ii = 0u;
        for (var k = 0u; k < m - 1u; k++) {
            var sum = 0u;
            for (var p = 0u; p < 2u; p++) {
                var pick: u32;
                if (li < m && (ii >= k || ar[O_W + li] <= ar[O_IW + ii])) {
                    pick = li;
                    sum += ar[O_W + li];
                    li += 1u;
                } else {
                    pick = m + ii;
                    sum += ar[O_IW + ii];
                    ii += 1u;
                }
                ar[O_PAR + pick] = m + k;
            }
            ar[O_IW + k] = sum;
        }
        let root = 2u * m - 2u;
        ar[O_ND + root] = 0u;
        var maxd = 0u;
        var x = root;
        while (x > 0u) {
            x -= 1u;
            let dx = ar[O_ND + ar[O_PAR + x]] + 1u;
            ar[O_ND + x] = dx;
            maxd = max(maxd, dx);
        }
        if (maxd <= limit) {
            for (var j = 0u; j < m; j++) { ar[depth + ar[O_SYM + j]] = ar[O_ND + j]; }
            return;
        }
        fl *= 2u;
    }
}

fn canonical(depth: u32, n: u32, code: u32) {
    var bl: array<u32, 16>;
    for (var b = 0u; b < 16u; b++) { bl[b] = 0u; }
    for (var s = 0u; s < n; s++) { bl[ar[depth + s]] += 1u; }
    bl[0] = 0u;
    var next: array<u32, 16>;
    next[0] = 0u;
    var c = 0u;
    for (var b = 1u; b < 16u; b++) {
        c = (c + bl[b - 1u]) << 1u;
        next[b] = c;
    }
    for (var s = 0u; s < n; s++) {
        let d = ar[depth + s];
        if (d > 0u) {
            let v = next[d];
            next[d] += 1u;
            ar[code + s] = reverseBits(v) >> (32u - d);
        } else {
            ar[code + s] = 0u;
        }
    }
}

fn put(nbits: u32, v: u32) {
    if (nbits == 0u) { return; }
    if (P.write != 0u) {
        let w = OB + 1u + (BITPOS >> 5u);
        let o = BITPOS & 31u;
        if (o == 0u) { outb[w] = v; } else { outb[w] |= v << o; }
        if (o + nbits > 32u) { outb[w + 1u] = v >> (32u - o); }
    }
    BITPOS += nbits;
}

fn seq_reverse(a: u32, b: u32) {
    var i = a;
    var j = b;
    while (i + 1u < j) {
        j -= 1u;
        let t = ar[O_SEQ + i];
        ar[O_SEQ + i] = ar[O_SEQ + j];
        ar[O_SEQ + j] = t;
        i += 1u;
    }
}

fn write_prefix_code(cnt: u32, n: u32, abits: u32, depth: u32, code: u32) {
    huff_depths(cnt, n, 15u, depth);
    var used: array<u32, 4>;
    var nused = 0u;
    for (var s = 0u; s < n; s++) {
        if (ar[cnt + s] > 0u) {
            if (nused < 4u) { used[nused] = s; }
            nused += 1u;
        }
    }
    if (nused <= 4u) {
        let ns = max(nused, 1u);
        if (nused == 0u) { used[0] = 0u; }
        put(2u, 1u);
        put(2u, ns - 1u);
        for (var j = 1u; j < ns; j++) {
            var k = j;
            while (k > 0u && ar[depth + used[k - 1u]] > ar[depth + used[k]]) {
                let t = used[k - 1u];
                used[k - 1u] = used[k];
                used[k] = t;
                k -= 1u;
            }
        }
        for (var j = 0u; j < ns; j++) { put(abits, used[j]); }
        if (ns == 4u) {
            var b = 0u;
            if (ar[depth + used[0]] == 1u) { b = 1u; }
            put(1u, b);
        }
        canonical(depth, n, code);
        return;
    }
    var last = n;
    while (ar[depth + last - 1u] == 0u) { last -= 1u; }
    var ns = 0u;
    var prev_v = 8u;
    var i = 0u;
    while (i < last) {
        let v = ar[depth + i];
        var reps = 1u;
        while (i + reps < last && ar[depth + i + reps] == v) { reps += 1u; }
        i += reps;
        var r = reps;
        if (v == 0u) {
            if (r == 11u) {
                ar[O_SEQ + ns] = 0u; ns += 1u;
                r -= 1u;
            }
            if (r < 3u) {
                for (var q = 0u; q < r; q++) { ar[O_SEQ + ns] = 0u; ns += 1u; }
            } else {
                let start = ns;
                r -= 3u;
                loop {
                    ar[O_SEQ + ns] = 17u | ((r & 7u) << 8u); ns += 1u;
                    r >>= 3u;
                    if (r == 0u) { break; }
                    r -= 1u;
                }
                seq_reverse(start, ns);
            }
        } else {
            if (prev_v != v) {
                ar[O_SEQ + ns] = v; ns += 1u;
                r -= 1u;
            }
            if (r == 7u) {
                ar[O_SEQ + ns] = v; ns += 1u;
                r -= 1u;
            }
            if (r < 3u) {
                for (var q = 0u; q < r; q++) { ar[O_SEQ + ns] = v; ns += 1u; }
            } else {
                let start = ns;
                r -= 3u;
                loop {
                    ar[O_SEQ + ns] = 16u | ((r & 3u) << 8u); ns += 1u;
                    r >>= 2u;
                    if (r == 0u) { break; }
                    r -= 1u;
                }
                seq_reverse(start, ns);
            }
            prev_v = v;
        }
    }
    for (var s = 0u; s < 18u; s++) { ar[O_CLH + s] = 0u; }
    for (var q = 0u; q < ns; q++) { ar[O_CLH + (ar[O_SEQ + q] & 0xFFu)] += 1u; }
    huff_depths(O_CLH, 18u, 5u, O_CLD);
    var num_codes = 0u;
    for (var s = 0u; s < 18u; s++) {
        ar[O_HDR + s] = ar[O_CLD + s];
        if (ar[O_CLH + s] > 0u) { num_codes += 1u; }
    }
    if (num_codes == 1u) {
        for (var s = 0u; s < 18u; s++) { if (ar[O_CLH + s] > 0u) { ar[O_HDR + s] = 1u; } }
    }
    var to_store = 18u;
    if (num_codes > 1u) {
        while (ar[O_HDR + STORAGE_ORDER[to_store - 1u]] == 0u) { to_store -= 1u; }
    }
    var skip = 0u;
    if (ar[O_HDR + STORAGE_ORDER[0]] == 0u && ar[O_HDR + STORAGE_ORDER[1]] == 0u) {
        skip = 2u;
        if (ar[O_HDR + STORAGE_ORDER[2]] == 0u) { skip = 3u; }
    }
    put(2u, skip);
    for (var q = skip; q < to_store; q++) {
        let l = ar[O_HDR + STORAGE_ORDER[q]];
        put(CL_BITS[l], CL_SYM[l]);
    }
    canonical(O_CLD, 18u, O_CLC);
    for (var q = 0u; q < ns; q++) {
        let e = ar[O_SEQ + q];
        let s = e & 0xFFu;
        put(ar[O_CLD + s], ar[O_CLC + s]);
        if (s == 16u) { put(2u, e >> 8u); } else if (s == 17u) { put(3u, e >> 8u); }
    }
    canonical(depth, n, code);
}

fn histograms() {
    for (var s = 0u; s < 1024u; s++) { ar[O_HL + s] = 0u; }
    var cache = CACHE0;
    var pos = 0u;
    for (var c = 0u; c < NCMD; c++) {
        let ins = ar[O_CMDS + c * 3u];
        let copy = ar[O_CMDS + c * 3u + 1u];
        let dd = ar[O_CMDS + c * 3u + 2u];
        for (var q = 0u; q < ins; q++) {
            let b = byte_at(pos + q);
            ar[O_HL + b] += 1u;
        }
        pos += ins;
        let ic = ins_code(ins);
        if (copy == 0u) {
            ar[O_HL + 256u + cmd_sym(ic, 0u, true)] += 1u;
            continue;
        }
        let code = dist_code(dd, cache).x;
        let sym = cmd_sym(ic, copy_code(copy), code == 0u);
        ar[O_HL + 256u + sym] += 1u;
        if (sym >= 128u) { ar[O_HL + 960u + code] += 1u; }
        cache = push_cache(cache, code, dd);
        pos += copy;
    }
}

fn emit() {
    histograms();
    BITPOS = 0u;
    put(1u, 0u);
    put(1u, 1u);
    put(1u, 0u);
    put(2u, 0u);
    put(16u, N - 1u);
    put(3u, 0u);
    put(6u, 0u);
    put(2u, 0u);
    put(2u, 0u);
    write_prefix_code(O_HL, 256u, 8u, O_DL, O_KL);
    write_prefix_code(O_HL + 256u, 704u, 10u, O_DL + 256u, O_KL + 256u);
    write_prefix_code(O_HL + 960u, 64u, 6u, O_DL + 960u, O_KL + 960u);
    var cache = CACHE0;
    var pos = 0u;
    for (var c = 0u; c < NCMD; c++) {
        let ins = ar[O_CMDS + c * 3u];
        let copy = ar[O_CMDS + c * 3u + 1u];
        let dd = ar[O_CMDS + c * 3u + 2u];
        let ic = ins_code(ins);
        let last = copy == 0u;
        var dc = vec3<u32>(0u, 0u, 0u);
        var cc = 0u;
        if (!last) {
            dc = dist_code(dd, cache);
            cc = copy_code(copy);
        }
        let sym = cmd_sym(ic, cc, dc.x == 0u);
        put(ar[O_DL + 256u + sym], ar[O_KL + 256u + sym]);
        put(INS_EXTRA[ic], ins - INS_BASE[ic]);
        if (!last) { put(COPY_EXTRA[cc], copy - COPY_BASE[cc]); }
        for (var q = 0u; q < ins; q++) {
            let b = byte_at(pos + q);
            put(ar[O_DL + b], ar[O_KL + b]);
        }
        pos += ins;
        if (last) { break; }
        if (sym >= 128u) {
            put(ar[O_DL + 960u + dc.x], ar[O_KL + 960u + dc.x]);
            put(dc.y, dc.z);
        }
        cache = push_cache(cache, dc.x, dd);
        pos += copy;
    }
    outb[OB] = BITPOS;
}

fn begin(page: u32) {
    DB = info[page * 2u];
    N = info[page * 2u + 1u];
    OB = (page - P.first) * P.out_words;
    set_layout(page - P.first);
}

fn parse() {
    let passes = (P.flags >> 8u) & 0xFFu;
    if ((P.flags & 1u) == 0u) {
        greedy_parse();
    } else {
        initial_costs();
        for (var ps = 0u; ps < passes; ps++) {
            optimal_parse();
            if (ps + 1u < passes) {
                histograms();
                costs_from(O_HL, O_CL, 256u);
                costs_from(O_HL + 256u, O_CL + 256u, 704u);
                costs_from(O_HL + 960u, O_CL + 960u, 64u);
            }
        }
    }
}

// The whole encoder, one page per invocation.
@compute @workgroup_size(64)
fn encode_page(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= P.npages) { return; }
    begin(P.first + gid.x);
    build_chain();
    for (var i = 0u; i < N; i++) { find_matches(i); }
    parse();
    emit();
}

// Stage B: the same work in four dispatches, the match search one invocation per position.
@compute @workgroup_size(64)
fn chain_page(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= P.npages) { return; }
    begin(P.first + gid.x);
    build_chain();
}

@compute @workgroup_size(64)
fn match_pos(@builtin(global_invocation_id) gid: vec3<u32>) {
    // x: the position, y + 65535 z: the page
    let pg = gid.y + gid.z * 65535u;
    if (pg >= P.npages) { return; }
    begin(P.first + pg);
    if (gid.x >= N) { return; }
    find_matches(gid.x);
}

@compute @workgroup_size(64)
fn parse_page(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= P.npages) { return; }
    begin(P.first + gid.x);
    parse();
    // the command count for emit_page
    outb[OB] = NCMD;
}

@compute @workgroup_size(64)
fn emit_page(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= P.npages) { return; }
    begin(P.first + gid.x);
    NCMD = outb[OB];
    emit();
}

// Stage C: the optimal parse with one workgroup per page. Positions stay sequential, but the
// edges out of a position go to distinct targets: lane `l % 32` owns the target i + l and relaxes
// every candidate for it in the sequential order, so the result is the one-thread parse's.
const LANES: u32 = 32u;
var<workgroup> wN: u32;
var<workgroup> wml: array<u32, 4>;

fn relax_owned(lane: u32, stride: u32, i: u32, base: u32, ic: u32, cache: vec4<u32>, dd: u32, lo: u32, to: u32) {
    let dc = dist_code(dd, cache);
    let code = dc.x;
    let dcost = ar[O_CL + 960u + code] + dc.y * 256u;
    let nc = push_cache(cache, code, dd);
    // the sequential order visits lo+1 ..= upper one by one, then `to` if longer
    let upper = min(to, max(lo + 1u, RELAX));
    var l = lo + 1u + ((lane + stride - ((lo + 1u) % stride)) % stride);
    while (l <= upper) {
        relax_one(i, l, base, ic, code, dcost, nc, dd);
        l += stride;
    }
    if (to > upper && to % stride == lane) {
        relax_one(i, to, base, ic, code, dcost, nc, dd);
    }
}

fn relax_one(i: u32, t: u32, base: u32, ic: u32, code: u32, dcost: u32, nc: vec4<u32>, dd: u32) {
    let cc = copy_code(t);
    let sym = cmd_sym(ic, cc, code == 0u);
    var v = base + ar[O_CL + 256u + sym] + COPY_EXTRA[cc] * 256u;
    if (sym >= 128u) { v += dcost; }
    let tg = i + t;
    if (v < ar[O_COST + tg]) {
        ar[O_COST + tg] = v;
        ar[O_EDGE + tg] = (t << 16u) | dd;
        ar[O_LITLEN + tg] = 0u;
        set_cache(tg, nc);
    }
}

fn path_to_cmds() {
    var j = N;
    while (j > 0u) {
        let e = ar[O_EDGE + j];
        var len = 1u;
        if (e != 0u) { len = e >> 16u; }
        j -= len;
        ar[O_LITLEN + j] = e;
    }
    NCMD = 0u;
    var i = 0u;
    var ins = 0u;
    while (i < N) {
        let e = ar[O_LITLEN + i];
        if (e == 0u) {
            ins += 1u;
            i += 1u;
        } else {
            push_cmd(ins, e >> 16u, e & 0xFFFFu);
            ins = 0u;
            i += e >> 16u;
        }
    }
    if (ins > 0u) { push_cmd(ins, 0u, 0u); }
}

@compute @workgroup_size(32)
fn parse_wg(@builtin(workgroup_id) wid: vec3<u32>, @builtin(local_invocation_index) lane: u32) {
    let pg = wid.x + wid.y * 65535u;
    if (pg >= P.npages) { return; }
    begin(P.first + pg);
    if (lane == 0u) { wN = N; }
    let n = workgroupUniformLoad(&wN);
    if ((P.flags & 1u) == 0u) {
        if (lane == 0u) {
            greedy_parse();
            outb[OB] = NCMD;
        }
        return;
    }
    let passes = (P.flags >> 8u) & 0xFFu;
    if (lane == 0u) { initial_costs(); }
    for (var ps = 0u; ps < passes; ps++) {
        for (var i = lane; i <= n; i += LANES) {
            ar[O_COST + i] = INF;
            ar[O_EDGE + i] = 0u;
            ar[O_LITLEN + i] = 0u;
            set_cache(i, CACHE0);
        }
        storageBarrier();
        workgroupBarrier();
        if (lane == 0u) { ar[O_COST] = 0u; }
        storageBarrier();
        workgroupBarrier();
        for (var i = 0u; i < n; i++) {
            let ci = ar[O_COST + i];
            let cache = get_cache(i);
            let mx = min(n - i, MAXCMP);
            if (lane < 4u) {
                let dd = cache[lane];
                var dup = false;
                for (var q = 0u; q < lane; q++) { if (cache[q] == dd) { dup = true; } }
                var l = 0u;
                if (dd <= i && !dup) { l = match_len(i - dd, i, mx); }
                wml[lane] = l;
            }
            workgroupBarrier();
            if (lane == 1u) {
                let lc = ci + ar[O_CL + byte_at(i)];
                if (lc < ar[O_COST + i + 1u]) {
                    ar[O_COST + i + 1u] = lc;
                    ar[O_EDGE + i + 1u] = 0u;
                    ar[O_LITLEN + i + 1u] = ar[O_LITLEN + i] + 1u;
                    set_cache(i + 1u, cache);
                }
            }
            let ic = ins_code(ar[O_LITLEN + i]);
            let base = ci + INS_EXTRA[ic] * 256u;
            for (var k = 0u; k < 4u; k++) {
                let l = wml[k];
                if (l >= 2u) { relax_owned(lane, LANES, i, base, ic, cache, cache[k], 1u, l); }
            }
            var prev_len = 3u;
            for (var k = 0u; k < K; k++) {
                let e = ar[O_MATCH + i * K + k];
                if (e == 0u) { break; }
                let l = e >> 16u;
                relax_owned(lane, LANES, i, base, ic, cache, e & 0xFFFFu, prev_len, l);
                prev_len = l;
            }
            storageBarrier();
            workgroupBarrier();
        }
        if (lane == 0u) {
            path_to_cmds();
            if (ps + 1u < passes) {
                histograms();
                costs_from(O_HL, O_CL, 256u);
                costs_from(O_HL + 256u, O_CL + 256u, 704u);
                costs_from(O_HL + 960u, O_CL + 960u, 64u);
            }
        }
        storageBarrier();
        workgroupBarrier();
    }
    if (lane == 0u) { outb[OB] = NCMD; }
}

// Stage D: as parse_wg, the nodes in a ring in workgroup memory (targets are at most MAXCMP
// ahead) and the costs in workgroup memory; only the edges go to the arena, for the path.
const RING: u32 = 2048u;
const RMASK: u32 = 2047u;
var<workgroup> rc: array<u32, 2048>;
var<workgroup> re: array<u32, 2048>;
var<workgroup> rl: array<u32, 2048>;
var<workgroup> r01: array<u32, 2048>;
var<workgroup> r23: array<u32, 2048>;
var<workgroup> wcost: array<u32, 1024>;

fn relax_one_sh(i: u32, t: u32, base: u32, ic: u32, code: u32, dcost: u32, nc: vec4<u32>, dd: u32) {
    let cc = copy_code(t);
    let sym = cmd_sym(ic, cc, code == 0u);
    var v = base + wcost[256u + sym] + COPY_EXTRA[cc] * 256u;
    if (sym >= 128u) { v += dcost; }
    let s = (i + t) & RMASK;
    if (v < rc[s]) {
        rc[s] = v;
        re[s] = (t << 16u) | dd;
        rl[s] = 0u;
        r01[s] = nc[0] | (nc[1] << 16u);
        r23[s] = nc[2] | (nc[3] << 16u);
    }
}

fn relax_owned_sh(lane: u32, i: u32, base: u32, ic: u32, cache: vec4<u32>, dd: u32, lo: u32, to: u32) {
    let dc = dist_code(dd, cache);
    let code = dc.x;
    let dcost = wcost[960u + code] + dc.y * 256u;
    let nc = push_cache(cache, code, dd);
    let upper = min(to, max(lo + 1u, RELAX));
    var l = lo + 1u + ((lane + LANES - ((lo + 1u) % LANES)) % LANES);
    while (l <= upper) {
        relax_one_sh(i, l, base, ic, code, dcost, nc, dd);
        l += LANES;
    }
    if (to > upper && to % LANES == lane) {
        relax_one_sh(i, to, base, ic, code, dcost, nc, dd);
    }
}

@compute @workgroup_size(32)
fn parse_sh(@builtin(workgroup_id) wid: vec3<u32>, @builtin(local_invocation_index) lane: u32) {
    let pg = wid.x + wid.y * 65535u;
    if (pg >= P.npages) { return; }
    begin(P.first + pg);
    if (lane == 0u) { wN = N; }
    let n = workgroupUniformLoad(&wN);
    if ((P.flags & 1u) == 0u) {
        if (lane == 0u) {
            greedy_parse();
            outb[OB] = NCMD;
        }
        return;
    }
    let passes = (P.flags >> 8u) & 0xFFu;
    if (lane == 0u) { initial_costs(); }
    for (var ps = 0u; ps < passes; ps++) {
        storageBarrier();
        workgroupBarrier();
        for (var k = lane; k < 1024u; k += LANES) { wcost[k] = ar[O_CL + k]; }
        for (var k = lane; k < RING; k += LANES) {
            rc[k] = INF;
            re[k] = 0u;
            rl[k] = 0u;
            r01[k] = CACHE0[0] | (CACHE0[1] << 16u);
            r23[k] = CACHE0[2] | (CACHE0[3] << 16u);
        }
        workgroupBarrier();
        if (lane == 0u) { rc[0] = 0u; }
        workgroupBarrier();
        for (var i = 0u; i < n; i++) {
            let s = i & RMASK;
            let ci = rc[s];
            let a = r01[s];
            let b = r23[s];
            let cache = vec4<u32>(a & 0xFFFFu, a >> 16u, b & 0xFFFFu, b >> 16u);
            let litlen = rl[s];
            if (lane == 2u) {
                ar[O_EDGE + i] = re[s];
                let t = i + MAXCMP;
                if (t <= n) { rc[t & RMASK] = INF; }
            }
            let mx = min(n - i, MAXCMP);
            if (lane < 4u) {
                let dd = cache[lane];
                var dup = false;
                for (var q = 0u; q < lane; q++) { if (cache[q] == dd) { dup = true; } }
                var l = 0u;
                if (dd <= i && !dup) { l = match_len(i - dd, i, mx); }
                wml[lane] = l;
            }
            workgroupBarrier();
            if (lane == 1u) {
                let lc = ci + wcost[byte_at(i)];
                let s1 = (i + 1u) & RMASK;
                if (lc < rc[s1]) {
                    rc[s1] = lc;
                    re[s1] = 0u;
                    rl[s1] = litlen + 1u;
                    r01[s1] = a;
                    r23[s1] = b;
                }
            }
            let ic = ins_code(litlen);
            let base = ci + INS_EXTRA[ic] * 256u;
            for (var k = 0u; k < 4u; k++) {
                let l = wml[k];
                if (l >= 2u) { relax_owned_sh(lane, i, base, ic, cache, cache[k], 1u, l); }
            }
            var prev_len = 3u;
            for (var k = 0u; k < K; k++) {
                let e = ar[O_MATCH + i * K + k];
                if (e == 0u) { break; }
                let l = e >> 16u;
                relax_owned_sh(lane, i, base, ic, cache, e & 0xFFFFu, prev_len, l);
                prev_len = l;
            }
            workgroupBarrier();
        }
        if (lane == 0u) {
            ar[O_EDGE + n] = re[n & RMASK];
            path_to_cmds();
            if (ps + 1u < passes) {
                histograms();
                costs_from(O_HL, O_CL, 256u);
                costs_from(O_HL + 256u, O_CL + 256u, 704u);
                costs_from(O_HL + 960u, O_CL + 960u, 64u);
            }
        }
    }
    if (lane == 0u) { outb[OB] = NCMD; }
}

// Stage E: as parse_wg, several pages per workgroup of 32, LP lanes each (lane l % LP owns the
// target i + l of its page). More pages in flight for the same barriers.
override LP: u32 = 8u;
var<workgroup> wnmax: u32;
var<workgroup> wn: array<u32, 32>;
var<workgroup> wml2: array<u32, 128>;

@compute @workgroup_size(32)
fn parse_mp(@builtin(workgroup_id) wid: vec3<u32>, @builtin(local_invocation_index) lane: u32) {
    let ppw = 32u / LP;
    let sub = lane / LP;
    let pl = lane % LP;
    let pg = (wid.x + wid.y * 65535u) * ppw + sub;
    var n = 0u;
    let live = pg < P.npages;
    if (live) {
        begin(P.first + pg);
        n = N;
    }
    if (pl == 0u) { wn[sub] = n; }
    workgroupBarrier();
    if (lane == 0u) {
        var m = 0u;
        for (var q = 0u; q < ppw; q++) { m = max(m, wn[q]); }
        wnmax = m;
    }
    let nmax = workgroupUniformLoad(&wnmax);
    if ((P.flags & 1u) == 0u) {
        if (live && pl == 0u) {
            greedy_parse();
            outb[OB] = NCMD;
        }
        return;
    }
    let passes = (P.flags >> 8u) & 0xFFu;
    if (live && pl == 0u) { initial_costs(); }
    for (var ps = 0u; ps < passes; ps++) {
        if (live) {
            for (var i = pl; i <= n; i += LP) {
                ar[O_COST + i] = INF;
                ar[O_EDGE + i] = 0u;
                ar[O_LITLEN + i] = 0u;
                set_cache(i, CACHE0);
            }
        }
        storageBarrier();
        workgroupBarrier();
        if (live && pl == 0u) { ar[O_COST] = 0u; }
        storageBarrier();
        workgroupBarrier();
        for (var i = 0u; i < nmax; i++) {
            let on = i < n;
            var ci = 0u;
            var cache = CACHE0;
            if (on) {
                ci = ar[O_COST + i];
                cache = get_cache(i);
                for (var c = pl; c < 4u; c += LP) {
                    let mx = min(n - i, MAXCMP);
                    let dd = cache[c];
                    var dup = false;
                    for (var q = 0u; q < c; q++) { if (cache[q] == dd) { dup = true; } }
                    var l = 0u;
                    if (dd <= i && !dup) { l = match_len(i - dd, i, mx); }
                    wml2[sub * 4u + c] = l;
                }
            }
            workgroupBarrier();
            if (on) {
                if (pl == 1u % LP) {
                    let lc = ci + ar[O_CL + byte_at(i)];
                    if (lc < ar[O_COST + i + 1u]) {
                        ar[O_COST + i + 1u] = lc;
                        ar[O_EDGE + i + 1u] = 0u;
                        ar[O_LITLEN + i + 1u] = ar[O_LITLEN + i] + 1u;
                        set_cache(i + 1u, cache);
                    }
                }
                let ic = ins_code(ar[O_LITLEN + i]);
                let base = ci + INS_EXTRA[ic] * 256u;
                for (var k = 0u; k < 4u; k++) {
                    let l = wml2[sub * 4u + k];
                    if (l >= 2u) { relax_owned(pl, LP, i, base, ic, cache, cache[k], 1u, l); }
                }
                var prev_len = 3u;
                for (var k = 0u; k < K; k++) {
                    let e = ar[O_MATCH + i * K + k];
                    if (e == 0u) { break; }
                    let l = e >> 16u;
                    relax_owned(pl, LP, i, base, ic, cache, e & 0xFFFFu, prev_len, l);
                    prev_len = l;
                }
            }
            storageBarrier();
            workgroupBarrier();
        }
        if (live && pl == 0u) {
            path_to_cmds();
            if (ps + 1u < passes) {
                histograms();
                costs_from(O_HL, O_CL, 256u);
                costs_from(O_HL + 256u, O_CL + 256u, 704u);
                costs_from(O_HL + 960u, O_CL + 960u, 64u);
            }
        }
        storageBarrier();
        workgroupBarrier();
    }
    if (live && pl == 0u) { outb[OB] = NCMD; }
}
