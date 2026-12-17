// Match finding and the quality-11 optimal parse: hash_to_binary_tree.rs (H10), literal_cost.rs,
// utf8_util.rs, backward_references/hq.rs. One thread runs one page; `data` is the page with zero
// padding after it, at ring-buffer position 0 (pages are one input block, see encode.cuh).
#pragma once
#include "common.cuh"
#include "dict.cuh"

struct EncParams {
    BrotliDistanceParams dist;
    u32 lgwin;
    u32 zopfli_passes;
    u32 zopfli_candidates;
    u32 refine_iterations;
    u32 splitter_rounds;
    u32 splitter_seed;
    u32 mode;  // 0 generic, 2 font (BrotliEncoderMode)
};

// A bump allocator over one page's slice of the arena.
struct Arena {
    u8* base;
    u64 size, used, peak;
    u32* err;
    u64* stats;  // per page: [0] arena peak, [1..] clocks of the stages (encode.cuh)
    template <class T> __device__ T* alloc(u64 n) {
        u64 at = (used + 15) & ~15ull;
        u64 bytes = n * sizeof(T);
        if (at + bytes > size) {
            flag_error(err, 1);
            at = 0;  // keep going on garbage; the page is flagged
            used = size;
            return (T*)base;
        }
        used = at + bytes;
        if (used > peak) peak = used;
        return (T*)(base + at);
    }
};

// ---- utf8_util.rs ----
__device__ __noinline__ static void parse_as_utf8(const u8* input, u64 size, u64* bytes_read, i32* symbol) {
    if ((input[0] & 0x80) == 0 && input[0] > 0) { *bytes_read = 1; *symbol = input[0]; return; }
    if (size > 1 && (input[0] & 0xe0) == 0xc0 && (input[1] & 0xc0) == 0x80) {
        i32 s = ((i32)(input[0] & 0x1f) << 6) | (i32)(input[1] & 0x3f);
        if (s > 0x7f) { *bytes_read = 2; *symbol = s; return; }
    }
    if (size > 2 && (input[0] & 0xf0) == 0xe0 && (input[1] & 0xc0) == 0x80 && (input[2] & 0xc0) == 0x80) {
        i32 s = ((i32)(input[0] & 0x0f) << 12) | ((i32)(input[1] & 0x3f) << 6) | (i32)(input[2] & 0x3f);
        if (s > 0x7ff) { *bytes_read = 3; *symbol = s; return; }
    }
    if (size > 3 && (input[0] & 0xf8) == 0xf0 && (input[1] & 0xc0) == 0x80 && (input[2] & 0xc0) == 0x80 &&
        (input[3] & 0xc0) == 0x80) {
        i32 s = ((i32)(input[0] & 0x07) << 18) | ((i32)(input[1] & 0x3f) << 12) | ((i32)(input[2] & 0x3f) << 6) |
                (i32)(input[3] & 0x3f);
        if (s > 0xffff && s <= 0x10ffff) { *bytes_read = 4; *symbol = s; return; }
    }
    *bytes_read = 1;
    *symbol = 0x110000 | (i32)input[0];
}
__device__ __noinline__ static bool is_mostly_utf8(const u8* data, u64 pos, u64 mask, u64 length, floatX min_fraction) {
    u64 size_utf8 = 0, i = 0;
    while (i < length) {
        u64 n; i32 sym;
        parse_as_utf8(data + ((pos + i) & mask), length - i, &n, &sym);
        i += n;
        if (sym < 0x110000) size_utf8 += n;
    }
    return (floatX)size_utf8 > min_fraction * (floatX)length;
}

// ---- literal_cost.rs ----
__device__ __forceinline__ u32 UTF8Position(u32 last, u32 c, u32 clamp) {
    if (c < 128) return 0;
    if (c >= 192) return min_(1u, clamp);
    if (last < 0xe0) return 0;
    return min_(2u, clamp);
}
__device__ __noinline__ static u32 DecideMultiByteStatsLevel(u64 pos, u64 len, u64 mask, const u8* data) {
    u32 counts[3] = {0, 0, 0};
    u32 max_utf8 = 1, last_c = 0;
    for (u64 i = 0; i < len; i++) {
        u32 c = data[(pos + i) & mask];
        counts[UTF8Position(last_c, c, 2)]++;
        last_c = c;
    }
    if (counts[2] < 500) max_utf8 = 1;
    if (counts[1] + counts[2] < 25) max_utf8 = 0;
    return max_utf8;
}
__device__ __noinline__ static void EstimateBitCostsForLiteralsUTF8(u64 pos, u64 len, u64 mask, const u8* data, floatX* cost) {
    u32 max_utf8 = DecideMultiByteStatsLevel(pos, len, mask, data);
    u32 histogram[3][256];
    for (int k = 0; k < 3; k++)
        for (int b = 0; b < 256; b++) histogram[k][b] = 0;
    const u64 window_half = 495;
    u64 in_window = min_(window_half, len);
    u32 in_window_utf8[3] = {0, 0, 0};
    {
        u32 last_c = 0, utf8_pos = 0;
        for (u64 i = 0; i < in_window; i++) {
            u32 c = data[(pos + i) & mask];
            histogram[utf8_pos][c]++;
            in_window_utf8[utf8_pos]++;
            utf8_pos = UTF8Position(last_c, c, max_utf8);
            last_c = c;
        }
    }
    for (u64 i = 0; i < len; i++) {
        if (i >= window_half) {
            u32 c = i < window_half + 1 ? 0 : data[(pos + i - window_half - 1) & mask];
            u32 last_c = i < window_half + 2 ? 0 : data[(pos + i - window_half - 2) & mask];
            u32 p2 = UTF8Position(last_c, c, max_utf8);
            histogram[p2][data[(pos + i - window_half) & mask]]--;
            in_window_utf8[p2]--;
        }
        if (i + window_half < len) {
            u32 c = data[(pos + i + window_half - 1) & mask];
            u32 last_c = data[(pos + i + window_half - 2) & mask];
            u32 p2 = UTF8Position(last_c, c, max_utf8);
            histogram[p2][data[(pos + i + window_half) & mask]]++;
            in_window_utf8[p2]++;
        }
        {
            u32 c = i < 1 ? 0 : data[(pos + i - 1) & mask];
            u32 last_c = i < 2 ? 0 : data[(pos + i - 2) & mask];
            u32 utf8_pos = UTF8Position(last_c, c, max_utf8);
            u64 masked_pos = (pos + i) & mask;
            u64 histo = histogram[utf8_pos][data[masked_pos]];
            if (histo == 0) histo = 1;
            double lit_cost = (double)FastLog2f64(in_window_utf8[utf8_pos]) - (double)FastLog2f64(histo);
            lit_cost += 0.02905;
            if (lit_cost < 1.0) {
                lit_cost *= 0.5;
                lit_cost += 0.5;
            }
            if (i < 2000) lit_cost += (0.7 - (double)(2000 - i) / 2000.0 * 0.35);
            cost[i] = (floatX)lit_cost;
        }
    }
}
__device__ __noinline__ static void BrotliEstimateBitCostsForLiterals(u64 pos, u64 len, u64 mask, const u8* data, floatX* cost) {
    if (is_mostly_utf8(data, pos, mask, len, 0.75f)) {
        EstimateBitCostsForLiteralsUTF8(pos, len, mask, data, cost);
        return;
    }
    u32 histogram[256];
    for (int b = 0; b < 256; b++) histogram[b] = 0;
    const u64 window_half = 2000;
    u64 in_window = min_(window_half, len);
    for (u64 i = 0; i < in_window; i++) histogram[data[(pos + i) & mask]]++;
    for (u64 i = 0; i < len; i++) {
        if (i >= window_half) {
            histogram[data[(pos + i - window_half) & mask]]--;
            in_window--;
        }
        if (i + window_half < len) {
            histogram[data[(pos + i + window_half) & mask]]++;
            in_window++;
        }
        u64 histo = histogram[data[(pos + i) & mask]];
        if (histo == 0) histo = 1;
        double lit_cost = (double)FastLog2f64(in_window) - (double)FastLog2f64(histo);
        lit_cost += 0.029;
        if (lit_cost < 1.0) {
            lit_cost *= 0.5;
            lit_cost += 0.5;
        }
        cost[i] = (floatX)lit_cost;
    }
}

// ---- hash_to_binary_tree.rs: H10 ----
#define H10_BUCKET_BITS 17
struct H10 {
    u64 window_mask_;
    u32 invalid_pos_;
    u32* buckets_;  // [1 << 17]
    u32* forest;    // [2 * num_nodes]
};
__device__ __forceinline__ u64 H10HashBytes(const u8* data) {
    u32 h = BROTLI_UNALIGNED_LOAD32(data) * kHashMul32;
    return h >> (32 - H10_BUCKET_BITS);
}
#define LeftChildIndexH10(h, pos) (2 * ((pos) & (h)->window_mask_))
#define RightChildIndexH10(h, pos) (2 * ((pos) & (h)->window_mask_) + 1)

__device__ __forceinline__ void BackwardMatchInit(u64* m, u64 dist, u64 len) {
    *m = (u64)(u32)dist | ((u64)(u32)(len << 5) << 32);
}
__device__ __forceinline__ void BackwardMatchInitDictionary(u64* m, u64 dist, u64 len, u64 len_code) {
    *m = (u64)(u32)dist | ((u64)(u32)((len << 5) | (len == len_code ? 0 : len_code)) << 32);
}
__device__ __forceinline__ u32 BMDistance(u64 m) { return (u32)m; }
__device__ __forceinline__ u64 BMLength(u64 m) { return (u64)((u32)(m >> 32) >> 5); }
__device__ __forceinline__ u64 BMLengthCode(u64 m) {
    u64 code = (u32)(m >> 32) & 31;
    return code != 0 ? code : BMLength(m);
}

__device__ __noinline__ static u64 StoreAndFindMatchesH10(H10* h, const u8* data, u64 cur_ix, u64 ring_buffer_mask, u64 max_length,
                                             u64 max_backward, u64* best_len, u64* matches, u64 matches_cap) {
    u64 matches_offset = 0;
    u64 cur_ix_masked = cur_ix & ring_buffer_mask;
    u64 max_comp_len = min_(max_length, (u64)128);
    bool should_reroot_tree = max_length >= 128;
    u64 key = H10HashBytes(data + cur_ix_masked);
    u32* forest = h->forest;
    u64 prev_ix = h->buckets_[key];
    u64 node_left = LeftChildIndexH10(h, cur_ix);
    u64 node_right = RightChildIndexH10(h, cur_ix);
    u64 best_len_left = 0, best_len_right = 0;
    u64 depth_remaining = 64;
    if (should_reroot_tree) h->buckets_[key] = (u32)cur_ix;
    for (;;) {
        u64 backward = cur_ix - prev_ix;
        u64 prev_ix_masked = prev_ix & ring_buffer_mask;
        if (backward == 0 || backward > max_backward || depth_remaining == 0) {
            if (should_reroot_tree) {
                forest[node_left] = h->invalid_pos_;
                forest[node_right] = h->invalid_pos_;
            }
            break;
        }
        u64 cur_len = min_(best_len_left, best_len_right);
        u64 len = cur_len + FindMatchLengthWithLimit(data + cur_ix_masked + cur_len, data + prev_ix_masked + cur_len,
                                                     max_length - cur_len);
        if (matches_offset != matches_cap && len > *best_len) {
            *best_len = len;
            BackwardMatchInit(&matches[matches_offset], backward, len);
            matches_offset++;
        }
        if (len >= max_comp_len) {
            if (should_reroot_tree) {
                forest[node_left] = forest[LeftChildIndexH10(h, prev_ix)];
                forest[node_right] = forest[RightChildIndexH10(h, prev_ix)];
            }
            break;
        }
        if (data[cur_ix_masked + len] > data[prev_ix_masked + len]) {
            best_len_left = len;
            if (should_reroot_tree) forest[node_left] = (u32)prev_ix;
            node_left = RightChildIndexH10(h, prev_ix);
            prev_ix = forest[node_left];
        } else {
            best_len_right = len;
            if (should_reroot_tree) forest[node_right] = (u32)prev_ix;
            node_right = LeftChildIndexH10(h, prev_ix);
            prev_ix = forest[node_right];
        }
        depth_remaining--;
    }
    return matches_offset;
}
__device__ __forceinline__ void H10Store(H10* h, const u8* data, u64 mask, u64 ix) {
    u64 max_backward = h->window_mask_ - 16 + 1;
    u64 best = 0;
    StoreAndFindMatchesH10(h, data, ix, mask, 128, max_backward, &best, nullptr, 0);
}
__device__ __noinline__ static void H10StoreRange(H10* h, const u8* data, u64 mask, u64 ix_start, u64 ix_end) {
    u64 i = ix_start, j = ix_start;
    if (ix_start + 63 <= ix_end) i = ix_end - 63;
    if (ix_start + 512 <= i) {
        for (; j < i; j += 8) H10Store(h, data, mask, j);
    }
    for (; i < ix_end; i++) H10Store(h, data, mask, i);
}

// ---- hq.rs ----
struct ZopfliNode {
    u32 length;
    u32 distance;
    u32 dcode_insert_length;
    union { floatX cost; u32 next; u32 shortcut; } u;
    u8 tag;  // which member of u is set (Rust's Union1 enum)
};
#define TAG_COST 0
#define TAG_NEXT 1
#define TAG_SHORTCUT 2
__device__ __forceinline__ floatX NodeCost(const ZopfliNode& n) { return n.tag == TAG_COST ? n.u.cost : 0.0f; }
__device__ __forceinline__ u32 NodeNext(const ZopfliNode& n) { return n.tag == TAG_NEXT ? n.u.next : 0; }
__device__ __forceinline__ u32 NodeShortcut(const ZopfliNode& n) { return n.tag == TAG_SHORTCUT ? n.u.shortcut : 0; }
__device__ __forceinline__ void SetCostU(ZopfliNode& n, floatX c) { n.u.cost = c; n.tag = TAG_COST; }
__device__ __forceinline__ void SetNextU(ZopfliNode& n, u32 x) { n.u.next = x; n.tag = TAG_NEXT; }
__device__ __forceinline__ void SetShortcutU(ZopfliNode& n, u32 x) { n.u.shortcut = x; n.tag = TAG_SHORTCUT; }
__device__ __forceinline__ u32 NodeCopyLength(const ZopfliNode& n) { return n.length & 0x01ffffff; }
__device__ __forceinline__ u32 NodeCopyDistance(const ZopfliNode& n) { return n.distance; }
__device__ __forceinline__ u32 NodeLengthCode(const ZopfliNode& n) { return NodeCopyLength(n) + 9 - (n.length >> 25); }
__device__ __forceinline__ u32 NodeDistanceCode(const ZopfliNode& n) {
    u32 short_code = n.dcode_insert_length >> 27;
    return short_code == 0 ? NodeCopyDistance(n) + 16 - 1 : short_code - 1;
}
__device__ __forceinline__ u32 NodeCommandLength(const ZopfliNode& n) {
    return NodeCopyLength(n) + (n.dcode_insert_length & 0x07ffffff);
}
__device__ __noinline__ static void BrotliInitZopfliNodes(ZopfliNode* a, u64 length) {
    for (u64 i = 0; i < length; i++) {
        a[i].length = 1;
        a[i].distance = 0;
        a[i].dcode_insert_length = 0;
        SetCostU(a[i], kInfinity);
    }
}

#define MAX_ZOPFLI_LEN_Q11 325

__device__ __noinline__ static void BrotliZopfliCreateCommands(u64 num_bytes, u64 block_start, u64 max_backward_limit,
                                                  const ZopfliNode* nodes, i32* dist_cache, u64* last_insert_len,
                                                  const EncParams& params, Command* commands, u64* num_literals) {
    u64 pos = 0;
    u32 offset = NodeNext(nodes[0]);
    u64 i = 0;
    const u64 gap = 0;
    while (offset != ~0u) {
        const ZopfliNode& next = nodes[pos + offset];
        u64 copy_length = NodeCopyLength(next);
        u64 insert_length = next.dcode_insert_length & 0x07ffffff;
        pos += insert_length;
        offset = NodeNext(next);
        if (i == 0) {
            insert_length += *last_insert_len;
            *last_insert_len = 0;
        }
        u64 distance = NodeCopyDistance(next);
        u64 len_code = NodeLengthCode(next);
        u64 max_distance = min_(block_start + pos, max_backward_limit);
        bool is_dictionary = distance > max_distance + gap;
        u64 dist_code = NodeDistanceCode(next);
        CommandInit(&commands[i], params.dist, insert_length, copy_length, len_code, dist_code);
        if (!is_dictionary && dist_code > 0) {
            dist_cache[3] = dist_cache[2];
            dist_cache[2] = dist_cache[1];
            dist_cache[1] = dist_cache[0];
            dist_cache[0] = (i32)distance;
        }
        *num_literals += insert_length;
        pos += copy_length;
        i++;
    }
    *last_insert_len += num_bytes - pos;
}

struct ZopfliCostModel {
    floatX cost_cmd_[BROTLI_NUM_COMMAND_SYMBOLS];
    floatX* cost_dist_;
    u32 distance_histogram_size;
    floatX* literal_costs_;
    floatX min_cost_cmd_;
    u64 num_bytes_;
};
struct PosData {
    u64 pos;
    i32 distance_cache[4];
    floatX costdiff;
    floatX cost;
};
struct StartPosQueue {
    PosData q_[8];
    u64 idx_;
};

__device__ __noinline__ static void ZopfliCostModelInit(ZopfliCostModel* m, Arena& ar, const BrotliDistanceParams& dist, u64 num_bytes) {
    m->num_bytes_ = num_bytes;
    m->literal_costs_ = ar.alloc<floatX>(num_bytes + 2);
    m->cost_dist_ = ar.alloc<floatX>(dist.alphabet_size == 0 ? 1 : num_bytes + dist.alphabet_size);
    for (int i = 0; i < BROTLI_NUM_COMMAND_SYMBOLS; i++) m->cost_cmd_[i] = 0.0f;
    m->min_cost_cmd_ = 0.0f;
    m->distance_histogram_size = min_(dist.alphabet_size, (u32)BROTLI_MAX_EFFECTIVE_DISTANCE_ALPHABET_SIZE);
}
__device__ __noinline__ static void SetFromLiteralCosts(ZopfliCostModel* m, u64 position, const u8* rb, u64 mask) {
    floatX* literal_costs = m->literal_costs_;
    floatX literal_carry = 0.0f;
    u64 num_bytes = m->num_bytes_;
    BrotliEstimateBitCostsForLiterals(position, num_bytes, mask, rb, literal_costs + 1);
    literal_costs[0] = 0.0f;
    for (u64 i = 0; i < num_bytes; i++) {
        literal_carry = literal_carry + literal_costs[i + 1];
        literal_costs[i + 1] = literal_costs[i] + literal_carry;
        literal_carry -= literal_costs[i + 1] - literal_costs[i];
    }
    for (int i = 0; i < BROTLI_NUM_COMMAND_SYMBOLS; i++) m->cost_cmd_[i] = FastLog2(11 + (u64)i);
    for (u32 i = 0; i < m->distance_histogram_size; i++) m->cost_dist_[i] = FastLog2(20 + (u64)i);
    m->min_cost_cmd_ = FastLog2(11);
}
__device__ __forceinline__ floatX GetLiteralCosts(const ZopfliCostModel* m, u64 from, u64 to) {
    return m->literal_costs_[to] - m->literal_costs_[from];
}

__device__ __noinline__ static u32 ComputeDistanceShortcut(u64 block_start, u64 pos, u64 max_backward, u64 gap, const ZopfliNode* nodes) {
    u64 clen = NodeCopyLength(nodes[pos]);
    u64 ilen = nodes[pos].dcode_insert_length & 0x07ffffff;
    u64 dist = NodeCopyDistance(nodes[pos]);
    if (pos == 0) return 0;
    if (dist + clen <= block_start + pos + gap && dist <= max_backward + gap && NodeDistanceCode(nodes[pos]) > 0)
        return (u32)pos;
    return NodeShortcut(nodes[pos - clen - ilen]);
}
__device__ __noinline__ static void ComputeDistanceCache(u64 pos, const i32* starting_dist_cache, const ZopfliNode* nodes, i32* dist_cache) {
    int idx = 0;
    u64 p = NodeShortcut(nodes[pos]);
    while (idx < 4 && p > 0) {
        u64 ilen = nodes[p].dcode_insert_length & 0x07ffffff;
        u64 clen = NodeCopyLength(nodes[p]);
        u64 dist = NodeCopyDistance(nodes[p]);
        dist_cache[idx++] = (i32)dist;
        p = NodeShortcut(nodes[p - clen - ilen]);
    }
    for (; idx < 4; idx++) dist_cache[idx] = *starting_dist_cache++;
}
__device__ __forceinline__ u64 QueueSize(const StartPosQueue* q) { return min_(q->idx_, (u64)8); }
__device__ __noinline__ static PosData* QueuePushSlot(StartPosQueue* q, floatX costdiff) {
    u64 base = ~q->idx_ & 7;
    q->idx_++;
    u64 len = QueueSize(q);
    u64 at = 0;
    while (at + 1 < len && costdiff > q->q_[(base + at + 1) & 7].costdiff) {
        q->q_[(base + at) & 7] = q->q_[(base + at + 1) & 7];
        at++;
    }
    return &q->q_[(base + at) & 7];
}
__device__ __forceinline__ const PosData* QueueAt(const StartPosQueue* q, u64 k) { return &q->q_[(k - q->idx_) & 7]; }

__device__ __noinline__ static void EvaluateNode(u64 block_start, u64 pos, u64 max_backward_limit, u64 gap, const i32* starting_dist_cache,
                                    const ZopfliCostModel* model, StartPosQueue* queue, ZopfliNode* nodes) {
    floatX node_cost = NodeCost(nodes[pos]);
    SetShortcutU(nodes[pos], ComputeDistanceShortcut(block_start, pos, max_backward_limit, gap, nodes));
    if (node_cost <= GetLiteralCosts(model, 0, pos)) {
        floatX costdiff = node_cost - GetLiteralCosts(model, 0, pos);
        PosData* slot = QueuePushSlot(queue, costdiff);
        slot->pos = pos;
        slot->cost = node_cost;
        slot->costdiff = costdiff;
        ComputeDistanceCache(pos, starting_dist_cache, nodes, slot->distance_cache);
    }
}
__device__ __noinline__ static u64 ComputeMinimumCopyLength(floatX start_cost, const ZopfliNode* nodes, u64 num_bytes, u64 pos) {
    floatX min_cost = start_cost;
    u64 len = 2, next_len_bucket = 4, next_len_offset = 10;
    while (pos + len <= num_bytes && NodeCost(nodes[pos + len]) <= min_cost) {
        len++;
        if (len == next_len_offset) {
            min_cost += 1.0f;
            next_len_offset += next_len_bucket;
            next_len_bucket *= 2;
        }
    }
    return len;
}
__device__ __forceinline__ void UpdateZopfliNode(ZopfliNode* nodes, u64 pos, u64 start_pos, u64 len, u64 len_code, u64 dist,
                                                 u64 short_code, floatX cost) {
    ZopfliNode& next = nodes[pos + len];
    next.length = (u32)(len | ((len + 9 - len_code) << 25));
    next.distance = (u32)dist;
    next.dcode_insert_length = (u32)(pos - start_pos) | (u32)(short_code << 27);
    SetCostU(next, cost);
}

struct ProbeHit { u8 j; u32 backward; u32 len; };
struct Probes {
    i32 caches[8][4];
    u32 ranges[8][2];
    ProbeHit hits[8 * 16];
};

__device__ __noinline__ static u64 ProbeDistanceCache(const u8* rb, u64 mask, u64 cur_ix, u64 max_distance, u64 max_len, u64 best_len,
                                         const i32* distance_cache, ProbeHit* hits) {
    u64 cur_ix_masked = cur_ix & mask;
    u64 num_hits = 0;
    if (best_len >= max_len) return 0;
    u8 continuation = rb[cur_ix_masked + best_len];
    if (cur_ix_masked + best_len > mask) return 0;
    for (int j = 0; j < 16; j++) {
        u64 backward = (u64)(i64)(distance_cache[kDistanceCacheIndex[j] & 3] + (i32)kDistanceCacheOffset[j]);
        u64 prev_ix = cur_ix - backward;
        if (backward > max_distance || prev_ix >= cur_ix) continue;
        prev_ix &= mask;
        if (prev_ix + best_len > mask || continuation != rb[prev_ix + best_len]) continue;
        u64 len = FindMatchLengthWithLimit(rb + prev_ix, rb + cur_ix_masked, max_len);
        if (len > best_len) {
            hits[num_hits].j = (u8)j;
            hits[num_hits].backward = (u32)backward;
            hits[num_hits].len = (u32)len;
            num_hits++;
            best_len = len;
            if (j == 15) break;
            if (best_len >= max_len) break;
            continuation = rb[cur_ix_masked + best_len];
            if (cur_ix_masked + best_len > mask) break;
        }
    }
    return num_hits;
}

__device__ __noinline__ static u64 UpdateNodes(u64 num_bytes, u64 block_start, u64 pos, const u8* rb, u64 mask, const EncParams& params,
                                  u64 max_backward_limit, const i32* starting_dist_cache, u64 num_matches, const u64* matches,
                                  const ZopfliCostModel* model, StartPosQueue* queue, Probes* probes, ZopfliNode* nodes) {
    u64 cur_ix = block_start + pos;
    u64 max_distance = min_(cur_ix, max_backward_limit);
    u64 max_len = num_bytes - pos;
    u64 max_zopfli_len = MAX_ZOPFLI_LEN_Q11;
    u64 result = 0;
    const u64 gap = 0;
    EvaluateNode(block_start, pos, max_backward_limit, gap, starting_dist_cache, model, queue, nodes);
    u64 min_len;
    {
        const PosData* posdata = QueueAt(queue, 0);
        floatX min_cost = posdata->cost + model->min_cost_cmd_ + GetLiteralCosts(model, posdata->pos, pos);
        min_len = ComputeMinimumCopyLength(min_cost, nodes, num_bytes, pos);
    }
    u64 num_caches = 0, num_hits = 0;
    u64 kmax = min_((u64)params.zopfli_candidates, QueueSize(queue));
    for (u64 k = 0; k < kmax; k++) {
        const PosData* posdata = QueueAt(queue, k);
        u64 start = posdata->pos;
        u16 inscode = GetInsertLengthCode(pos - start);
        floatX start_costdiff = posdata->costdiff;
        floatX base_cost = start_costdiff + (floatX)kInsExtra[inscode] + GetLiteralCosts(model, 0, pos);
        u64 hits_from, hits_to;
        int found = -1;
        for (u64 q = 0; q < num_caches; q++) {
            const i32* c = probes->caches[q];
            if (c[0] == posdata->distance_cache[0] && c[1] == posdata->distance_cache[1] &&
                c[2] == posdata->distance_cache[2] && c[3] == posdata->distance_cache[3]) {
                found = (int)q;
                break;
            }
        }
        if (found >= 0) {
            hits_from = probes->ranges[found][0];
            hits_to = probes->ranges[found][1];
        } else {
            u64 from = num_hits;
            num_hits += ProbeDistanceCache(rb, mask, cur_ix, max_distance, max_len, min_len - 1, posdata->distance_cache,
                                           &probes->hits[num_hits]);
            if (num_caches < 8) {
                for (int t = 0; t < 4; t++) probes->caches[num_caches][t] = posdata->distance_cache[t];
                probes->ranges[num_caches][0] = (u32)from;
                probes->ranges[num_caches][1] = (u32)num_hits;
                num_caches++;
            }
            hits_from = from;
            hits_to = num_hits;
        }
        u64 best_len = min_len - 1;
        for (u64 h = hits_from; h < hits_to; h++) {
            u64 j = probes->hits[h].j, backward = probes->hits[h].backward, len = probes->hits[h].len;
            floatX dist_cost = base_cost + model->cost_dist_[j];
            for (u64 l = best_len + 1; l <= len; l++) {
                u16 copycode = GetCopyLengthCode(l);
                u16 cmdcode = combine_length_codes(inscode, copycode, j == 0);
                floatX cost = (cmdcode < 128 ? base_cost : dist_cost) + (floatX)kCopyExtra[copycode] + model->cost_cmd_[cmdcode];
                if (cost < NodeCost(nodes[pos + l])) {
                    UpdateZopfliNode(nodes, pos, start, l, l, backward, j + 1, cost);
                    result = max_(result, l);
                }
                best_len = l;
            }
        }
        if (k >= 2) continue;
        u64 len = min_len;
        for (u64 j = 0; j < num_matches; j++) {
            u64 m = matches[j];
            u64 dist = BMDistance(m);
            bool is_dictionary_match = dist > max_distance + gap;
            u64 dist_code = dist + 16 - 1;
            u16 dist_symbol = 0;
            u32 distextra = 0;
            PrefixEncodeCopyDistance(dist_code, params.dist.num_direct_distance_codes, params.dist.distance_postfix_bits,
                                     &dist_symbol, &distextra);
            u32 distnumextra = (u32)dist_symbol >> 10;
            floatX dist_cost = base_cost + (floatX)distnumextra + model->cost_dist_[dist_symbol & 0x3ff];
            u64 max_match_len = BMLength(m);
            if (len < max_match_len && (is_dictionary_match || max_match_len > max_zopfli_len)) len = max_match_len;
            for (; len <= max_match_len; len++) {
                u64 len_code = is_dictionary_match ? BMLengthCode(m) : len;
                u16 copycode = GetCopyLengthCode(len_code);
                u16 cmdcode = combine_length_codes(inscode, copycode, false);
                floatX cost = dist_cost + (floatX)kCopyExtra[copycode] + model->cost_cmd_[cmdcode];
                const ZopfliNode& nd = nodes[pos + len];
                if (nd.tag == TAG_COST && cost < nd.u.cost) {
                    UpdateZopfliNode(nodes, pos, start, len, len_code, dist, 0, cost);
                    result = max_(result, len);
                }
            }
        }
    }
    return result;
}

__device__ __noinline__ static u64 ComputeShortestPathFromNodes(u64 num_bytes, ZopfliNode* nodes) {
    u64 index = num_bytes, num_commands = 0;
    while ((nodes[index].dcode_insert_length & 0x07ffffff) == 0 && nodes[index].length == 1) index--;
    SetNextU(nodes[index], ~0u);
    while (index != 0) {
        u64 len = NodeCommandLength(nodes[index]);
        index -= len;
        SetNextU(nodes[index], (u32)len);
        num_commands++;
    }
    return num_commands;
}

__device__ __noinline__ static u64 FindAllMatchesH10(H10* h, const u8* data, u64 mask, u64 cur_ix, u64 max_length, u64 max_backward,
                                        u64 gap, const EncParams& params, u64* matches, u64 matches_cap) {
    u64 matches_offset = 0;
    u64 cur_ix_masked = cur_ix & mask;
    u64 best_len = 1;
    const u64 short_match_max_backward = 64;  // quality 11
    u64 stop = cur_ix - short_match_max_backward;
    u32 dict_matches[BROTLI_MAX_STATIC_DICTIONARY_MATCH_LEN + 1];
    if (cur_ix < short_match_max_backward) stop = 0;
    for (u64 i = cur_ix - 1; i > stop && best_len <= 2; i--) {
        u64 prev_ix = i;
        u64 backward = cur_ix - prev_ix;
        if (backward > max_backward) break;
        prev_ix &= mask;
        if (data[cur_ix_masked] == data[prev_ix] && data[cur_ix_masked + 1] == data[prev_ix + 1]) {
            u64 len = FindMatchLengthWithLimit(data + prev_ix, data + cur_ix_masked, max_length);
            if (len > best_len) {
                best_len = len;
                BackwardMatchInit(&matches[matches_offset], backward, len);
                matches_offset++;
            }
        }
    }
    if (best_len < max_length) {
        matches_offset += StoreAndFindMatchesH10(h, data, cur_ix, mask, max_length, max_backward, &best_len,
                                                 matches + matches_offset, matches_cap - matches_offset);
    }
#pragma unroll 1
    for (int i = 0; i <= 37; i++) dict_matches[i] = kInvalidMatch;
    {
        u64 minlen = max_((u64)4, best_len + 1);
        if (BrotliFindAllStaticDictionaryMatches(data + cur_ix_masked, W(minlen), W(max_length), dict_matches) != 0) {
            u64 maxlen = min_((u64)37, max_length);
#pragma unroll 1
            for (u64 l = minlen; l <= maxlen; l++) {
                u32 dict_id = dict_matches[l];
                if (dict_id < kInvalidMatch) {
                    u64 distance = max_backward + gap + (dict_id >> 5) + 1;
                    if (distance <= params.dist.max_distance) {
                        BackwardMatchInitDictionary(&matches[matches_offset], distance, l, dict_id & 31);
                        matches_offset++;
                    }
                }
            }
        }
    }
    return matches_offset;
}

__device__ __noinline__ static void SetCost(const u32* histogram, u64 histogram_size, bool literal_histogram, floatX* cost) {
    u64 sum = 0;
    for (u64 i = 0; i < histogram_size; i++) sum += histogram[i];
    floatX log2sum = FastLog2(sum);
    u64 missing_symbol_sum = sum;
    if (!literal_histogram)
        for (u64 i = 0; i < histogram_size; i++)
            if (histogram[i] == 0) missing_symbol_sum++;
    floatX missing_symbol_cost = FastLog2f64(missing_symbol_sum) + 2.0f;
    for (u64 i = 0; i < histogram_size; i++) {
        if (histogram[i] == 0) {
            cost[i] = missing_symbol_cost;
        } else {
            cost[i] = log2sum - FastLog2(histogram[i]);
            if (cost[i] < 1.0f) cost[i] = 1.0f;
        }
    }
}
__device__ __noinline__ static void SetFromCommands(ZopfliCostModel* m, u64 position, const u8* rb, u64 mask, const Command* commands,
                                       u64 num_commands, u64 last_insert_len, u32* scratch /* 256+704+544 */) {
    u32* histogram_literal = scratch;
    u32* histogram_cmd = scratch + 256;
    u32* histogram_dist = scratch + 256 + 704;
    for (int i = 0; i < 256 + 704 + 544; i++) scratch[i] = 0;
    floatX cost_literal[256];
    u64 pos = position - last_insert_len;
    floatX min_cost_cmd = kInfinity;
    for (u64 i = 0; i < num_commands; i++) {
        u64 inslength = commands[i].insert_len_;
        u64 copylength = commands[i].copy_len();
        u64 distcode = commands[i].dist_prefix_ & 0x3ff;
        u64 cmdcode = commands[i].cmd_prefix_;
        histogram_cmd[cmdcode]++;
        if (cmdcode >= 128) histogram_dist[distcode]++;
        for (u64 j = 0; j < inslength; j++) histogram_literal[rb[(pos + j) & mask]]++;
        pos += inslength + copylength;
    }
    SetCost(histogram_literal, 256, true, cost_literal);
    SetCost(histogram_cmd, 704, false, m->cost_cmd_);
    SetCost(histogram_dist, m->distance_histogram_size, false, m->cost_dist_);
    for (int i = 0; i < 704; i++) min_cost_cmd = fminf(min_cost_cmd, m->cost_cmd_[i]);
    m->min_cost_cmd_ = min_cost_cmd;
    floatX* literal_costs = m->literal_costs_;
    floatX literal_carry = 0.0f;
    literal_costs[0] = 0.0f;
    for (u64 i = 0; i < m->num_bytes_; i++) {
        literal_carry += cost_literal[rb[(position + i) & mask]];
        literal_costs[i + 1] = literal_costs[i] + literal_carry;
        literal_carry -= literal_costs[i + 1] - literal_costs[i];
    }
}

__device__ __noinline__ static u64 ZopfliIterate(u64 num_bytes, u64 position, const u8* rb, u64 mask, const EncParams& params,
                                    u64 max_backward_limit, u64 gap, const i32* dist_cache, const ZopfliCostModel* model,
                                    const u32* num_matches, const u64* matches, ZopfliNode* nodes, Probes* probes) {
    u64 max_zopfli_len = MAX_ZOPFLI_LEN_Q11;
    StartPosQueue queue;
    u64 cur_match_pos = 0;
    nodes[0].length = 0;
    SetCostU(nodes[0], 0.0f);
    queue.idx_ = 0;
    for (int k = 0; k < 8; k++) {
        queue.q_[k].pos = 0;
        for (int t = 0; t < 4; t++) queue.q_[k].distance_cache[t] = 0;
        queue.q_[k].costdiff = 0.0f;
        queue.q_[k].cost = 0.0f;
    }
    for (u64 i = 0; i + 3 < num_bytes; i++) {
        u64 skip = UpdateNodes(num_bytes, position, i, rb, mask, params, max_backward_limit, dist_cache, num_matches[i],
                               matches + cur_match_pos, model, &queue, probes, nodes);
        if (skip < 16384) skip = 0;
        cur_match_pos += num_matches[i];
        if (num_matches[i] == 1 && BMLength(matches[cur_match_pos - 1]) > max_zopfli_len)
            skip = max_(BMLength(matches[cur_match_pos - 1]), skip);
        if (skip > 1) {
            skip--;
            while (skip != 0) {
                i++;
                if (i + 3 >= num_bytes) break;
                EvaluateNode(position, i, max_backward_limit, gap, dist_cache, model, &queue, nodes);
                cur_match_pos += num_matches[i];
                skip--;
            }
        }
    }
    return ComputeShortestPathFromNodes(num_bytes, nodes);
}

// try_create_hq_zopfli_backward_references, for a fresh encoder (no commands yet) on one block at
// position 0. dist_cache holds the encoder's distance cache and is updated as on the CPU.
__device__ __noinline__ static void CreateHqZopfliBackwardReferences(Arena& ar, u64 num_bytes, u64 position, const u8* rb, u64 mask,
                                                        const EncParams& params, H10* hasher, i32* dist_cache,
                                                        u64* last_insert_len, Command* commands, u64* num_commands,
                                                        u64* num_literals) {
    u64 max_backward_limit = (1ull << params.lgwin) - 16;
    u64 matches_size = num_bytes * 4 + 256;
    u32* num_matches = ar.alloc<u32>(num_bytes + 1);
    u64* matches = ar.alloc<u64>(matches_size);
    const u64 STORE_LOOKAHEAD_H_10 = 128;
    u64 store_end = num_bytes >= STORE_LOOKAHEAD_H_10 ? position + num_bytes - STORE_LOOKAHEAD_H_10 + 1 : position;
    u64 cur_match_pos = 0;
    i32 orig_dist_cache[4];
    const u64 gap = 0;
    for (u64 i = 0; i + 4 - 1 < num_bytes; i++) {
        u64 pos = position + i;
        u64 max_distance = min_(pos, max_backward_limit);
        u64 max_length = num_bytes - i;
        if (matches_size < cur_match_pos + 128) {
            flag_error(ar.err, 2);  // the CPU grows the array; never seen on pages
            *num_commands = 0;
            *last_insert_len += num_bytes;
            return;
        }
        u64 num_found = FindAllMatchesH10(hasher, rb, mask, pos, max_length, max_distance, gap, params,
                                          matches + cur_match_pos, matches_size - cur_match_pos);
        u64 cur_match_end = cur_match_pos + num_found;
        num_matches[i] = (u32)num_found;
        if (num_found > 0) {
            u64 match_len = BMLength(matches[cur_match_end - 1]);
            if (match_len > 325) {
                u64 skip = match_len - 1;
                matches[cur_match_pos] = matches[cur_match_end - 1];
                cur_match_pos++;
                num_matches[i] = 1;
                H10StoreRange(hasher, rb, mask, pos + 1, min_(pos + match_len, store_end));
                for (u64 t = i + 1; t < i + 1 + skip && t < num_bytes; t++) num_matches[t] = 0;
                i += skip;
            } else {
                cur_match_pos = cur_match_end;
            }
        }
    }
    if (ar.stats) ar.stats[2] = clock64();
    u64 orig_num_literals = *num_literals;
    u64 orig_last_insert_len = *last_insert_len;
    for (int t = 0; t < 4; t++) orig_dist_cache[t] = dist_cache[t];
    u64 orig_num_commands = *num_commands;
    u64 node_count = num_bytes + 1;
    ZopfliNode* nodes = ar.alloc<ZopfliNode>(node_count);
    ZopfliCostModel* model = ar.alloc<ZopfliCostModel>(1);
    ZopfliCostModelInit(model, ar, params.dist, num_bytes);
    Probes* probes = ar.alloc<Probes>(1);
    u32* scratch = ar.alloc<u32>(256 + 704 + 544);
    for (u32 i = 0; i < params.zopfli_passes; i++) {
        BrotliInitZopfliNodes(nodes, node_count);
        if (i == 0) {
            SetFromLiteralCosts(model, position, rb, mask);
        } else {
            SetFromCommands(model, position, rb, mask, commands, *num_commands - orig_num_commands, orig_last_insert_len,
                            scratch);
        }
        *num_commands = orig_num_commands;
        *num_literals = orig_num_literals;
        *last_insert_len = orig_last_insert_len;
        for (int t = 0; t < 4; t++) dist_cache[t] = orig_dist_cache[t];
        *num_commands += ZopfliIterate(num_bytes, position, rb, mask, params, max_backward_limit, gap, dist_cache, model,
                                       num_matches, matches, nodes, probes);
        BrotliZopfliCreateCommands(num_bytes, position, max_backward_limit, nodes, dist_cache, last_insert_len, params,
                                   commands, num_literals);
    }
}
