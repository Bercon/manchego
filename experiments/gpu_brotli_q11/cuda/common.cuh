// G2: rust-brotli 9.1.5 (vendor/brotli) quality 11 ported to CUDA. Shared types, tables and helpers.
// The Rust is ported function by function; names follow the Rust so the two can be read side by side.
#pragma once
#include <stdint.h>

typedef uint8_t u8;
typedef uint16_t u16;
typedef uint32_t u32;
typedef uint64_t u64;
typedef int32_t i32;
typedef int64_t i64;
typedef float floatX;  // rust-brotli without the float64 feature

// A Rust usize in C-like code ported by script (dict_match.cuh): the wrapping_* methods of the Rust.
struct W {
    u64 v;
    __device__ W() : v(0) {}
    __device__ W(u64 x) : v(x) {}
    __device__ operator u64() const { return v; }
    __device__ W wrapping_add(u64 o) const { return W(v + o); }
    __device__ W wrapping_sub(u64 o) const { return W(v - o); }
    __device__ W wrapping_mul(u64 o) const { return W(v * o); }
};
__device__ __forceinline__ W wmin(W a, W b) { return a.v < b.v ? a : b; }
__device__ __forceinline__ W wmax(W a, W b) { return a.v > b.v ? a : b; }

template <class T> __device__ __forceinline__ T min_(T a, T b) { return a < b ? a : b; }
template <class T> __device__ __forceinline__ T max_(T a, T b) { return a > b ? a : b; }

// Read-only tables, uploaded once by the host (src/tables.rs) from the vendored crate itself.
struct DictWord {
    u8 l, t;
    u16 i;
    __device__ u8 len() const { return l; }
    __device__ u8 transform() const { return t; }
    __device__ u16 idx() const { return i; }
};
struct Dict {
    const u8* size_bits_by_length;  // [25]
    const u32* offsets_by_length;   // [25]
    const u8* data;                 // [122784]
};
struct Tables {
    Dict dict;
    const u16* buckets;        // kStaticDictionaryBuckets [32768]
    const DictWord* words;     // kStaticDictionaryWords [31705]
    const floatX* log2;        // FastLog2(v) for v < LOG2_N, as the CPU encoder computes it
    const floatX* log2u16;     // FastLog2u16(v), v < 65536
    u32 log2_n;
};
__constant__ Tables g_tables;

// Set when a value falls outside the host tables (the page should be re-done on the CPU).
__device__ __forceinline__ void flag_error(u32* err, u32 bit) { if (err) atomicOr(err, bit); }

#ifndef G2_FAST_MATH
// Exact mode: the CPU's log2f, tabled on the host; past the table, the GPU's log2f (counted).
__device__ __forceinline__ floatX FastLog2(u64 v) {
    if (v < g_tables.log2_n) return g_tables.log2[v];
    return log2f((float)v);
}
#else
__device__ __forceinline__ floatX FastLog2(u64 v) {
    if (v < 256) return g_tables.log2[v];
    return __log2f((float)v);
}
#endif
__device__ __forceinline__ floatX FastLog2f64(u64 v) { return FastLog2(v); }
__device__ __forceinline__ floatX FastLog2u16(u16 v) { return g_tables.log2u16[v]; }

__device__ __forceinline__ u32 Log2FloorNonZero(u64 v) { return 63u ^ (u32)__clzll((long long)v); }

__device__ __forceinline__ u32 BROTLI_UNALIGNED_LOAD32(const u8* p) {
    return (u32)p[0] | ((u32)p[1] << 8) | ((u32)p[2] << 16) | ((u32)p[3] << 24);
}
__device__ __forceinline__ u64 BROTLI_UNALIGNED_LOAD64(const u8* p) {
    return (u64)BROTLI_UNALIGNED_LOAD32(p) | ((u64)BROTLI_UNALIGNED_LOAD32(p + 4) << 32);
}
__device__ __noinline__ static size_t FindMatchLengthWithLimit(const u8* s1, const u8* s2, size_t limit) {
    size_t i = 0;
    for (; i + 8 <= limit; i += 8) {
        u64 d = BROTLI_UNALIGNED_LOAD64(s1 + i) ^ BROTLI_UNALIGNED_LOAD64(s2 + i);
        if (d != 0) return i + (__ffsll((long long)d) - 1) / 8;
    }
    for (; i < limit; i++)
        if (s1[i] != s2[i]) return i;
    return limit;
}

static const u32 kHashMul32 = 0x1e35a7bd;
static const u32 kInvalidMatch = 0x0fffffff;
#define BROTLI_NUM_DISTANCE_SHORT_CODES 16u
#define BROTLI_NUM_LITERAL_SYMBOLS 256
#define BROTLI_NUM_COMMAND_SYMBOLS 704
#define BROTLI_NUM_BLOCK_LEN_SYMBOLS 26
#define BROTLI_MAX_EFFECTIVE_DISTANCE_ALPHABET_SIZE 544
#define BROTLI_MAX_NPOSTFIX 3
#define BROTLI_MAX_NDIRECT 120
#define BROTLI_MAX_DISTANCE_BITS 24u
#define BROTLI_MAX_DISTANCE 0x3FFFFFC
#define BROTLI_WINDOW_GAP 16
#define BROTLI_MAX_STATIC_DICTIONARY_MATCH_LEN 37
#define kInfinity 1.7e38f

__constant__ u32 kInsBase[24] = {0, 1, 2, 3, 4, 5, 6, 8, 10, 14, 18, 26, 34, 50, 66, 98, 130, 194, 322, 578, 1090, 2114, 6210, 22594};
__constant__ u32 kInsExtra[24] = {0, 0, 0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 7, 8, 9, 10, 12, 14, 24};
__constant__ u32 kCopyBase[24] = {2, 3, 4, 5, 6, 7, 8, 9, 10, 12, 14, 18, 22, 30, 38, 54, 70, 102, 134, 198, 326, 582, 1094, 2118};
__constant__ u32 kCopyExtra[24] = {0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 7, 8, 9, 10, 24};
__constant__ u8 kDistanceCacheIndex[16] = {0, 1, 2, 3, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1};
__constant__ signed char kDistanceCacheOffset[16] = {0, 0, 0, 0, -1, 1, -2, 2, -3, 3, -1, 1, -2, 2, -3, 3};

// ---- command.rs ----
struct BrotliDistanceParams {
    u32 distance_postfix_bits;
    u32 num_direct_distance_codes;
    u32 alphabet_size;
    u64 max_distance;
};

struct Command {
    u32 insert_len_;
    u32 copy_len_;
    u32 dist_extra_;
    u16 cmd_prefix_;
    u16 dist_prefix_;
    __device__ u32 copy_len() const { return copy_len_ & 0x01ffffff; }
    __device__ u32 distance_context() const {
        u32 r = (u32)((i32)cmd_prefix_ >> 6);
        u32 c = (u32)((i32)cmd_prefix_ & 7);
        if ((r == 0 || r == 2 || r == 4 || r == 7) && c <= 2) return c;
        return 3;
    }
};

__device__ __forceinline__ u16 GetInsertLengthCode(u64 insertlen) {
    if (insertlen < 6) return (u16)insertlen;
    if (insertlen < 130) {
        u32 nbits = Log2FloorNonZero(insertlen - 2) - 1;
        return (u16)(((u64)(nbits << 1)) + ((insertlen - 2) >> nbits) + 2);
    }
    if (insertlen < 2114) return (u16)(Log2FloorNonZero(insertlen - 66) + 10);
    if (insertlen < 6210) return 21;
    if (insertlen < 22594) return 22;
    return 23;
}
__device__ __forceinline__ u16 GetCopyLengthCode(u64 copylen) {
    if (copylen < 10) return (u16)(copylen - 2);
    if (copylen < 134) {
        u32 nbits = Log2FloorNonZero(copylen - 6) - 1;
        return (u16)(((u64)(nbits << 1)) + ((copylen - 6) >> nbits) + 4);
    }
    if (copylen < 2118) return (u16)(Log2FloorNonZero(copylen - 70) + 12);
    return 23;
}
__device__ __forceinline__ u16 combine_length_codes(u16 inscode, u16 copycode, bool use_last_distance) {
    u16 bits64 = (u16)(((u32)copycode & 7u) | (((u32)inscode & 7u) << 3));
    if (use_last_distance && inscode < 8 && copycode < 16) {
        return copycode < 8 ? bits64 : (u16)(bits64 | 64);
    }
    i32 sub_offset = 2 * (((i32)copycode >> 3) + 3 * ((i32)inscode >> 3));
    i32 offset = (sub_offset << 5) + 0x40 + ((0x520d40 >> sub_offset) & 0xc0);
    return (u16)((i32)(u16)offset | (i32)bits64);
}
__device__ __forceinline__ u16 get_length_code(u64 insertlen, u64 copylen, bool use_last_distance) {
    return combine_length_codes(GetInsertLengthCode(insertlen), GetCopyLengthCode(copylen), use_last_distance);
}
__device__ __forceinline__ void PrefixEncodeCopyDistance(u64 distance_code, u64 num_direct_codes, u64 postfix_bits,
                                                         u16* code, u32* extra_bits) {
    if (distance_code < BROTLI_NUM_DISTANCE_SHORT_CODES + num_direct_codes) {
        *code = (u16)distance_code;
        *extra_bits = 0;
    } else {
        u64 dist = (1ull << (postfix_bits + 2)) + (distance_code - BROTLI_NUM_DISTANCE_SHORT_CODES - num_direct_codes);
        u64 bucket = (u64)(Log2FloorNonZero(dist) - 1);
        u64 postfix_mask = (u64)((1u << postfix_bits) - 1);
        u64 postfix = dist & postfix_mask;
        u64 prefix = (dist >> bucket) & 1;
        u64 offset = (2 + prefix) << bucket;
        u64 nbits = bucket - postfix_bits;
        *code = (u16)((nbits << 10) |
                      ((BROTLI_NUM_DISTANCE_SHORT_CODES + num_direct_codes + ((2 * (nbits - 1) + prefix) << postfix_bits)) + postfix));
        *extra_bits = (u32)((dist - offset) >> postfix_bits);
    }
}
__device__ __forceinline__ void CommandInit(Command* c, const BrotliDistanceParams& dist, u64 insertlen, u64 copylen,
                                            u64 copylen_code, u64 distance_code) {
    c->insert_len_ = (u32)insertlen;
    signed char delta = (signed char)((i32)copylen_code - (i32)copylen);
    c->copy_len_ = (u32)copylen | ((u32)(u8)delta << 25);
    PrefixEncodeCopyDistance(distance_code, dist.num_direct_distance_codes, dist.distance_postfix_bits, &c->dist_prefix_,
                             &c->dist_extra_);
    c->cmd_prefix_ = get_length_code(insertlen, copylen_code, (c->dist_prefix_ & 0x3ff) == 0);
}
__device__ __forceinline__ void CommandInitInsert(Command* c, u64 insertlen) {
    c->insert_len_ = (u32)insertlen;
    c->copy_len_ = 4u << 25;
    c->dist_extra_ = 0;
    c->dist_prefix_ = (1u << 10) | BROTLI_NUM_DISTANCE_SHORT_CODES;
    c->cmd_prefix_ = get_length_code(insertlen, 4, false);
}
__device__ __forceinline__ u32 CommandRestoreDistanceCode(const Command* c, const BrotliDistanceParams& dist) {
    if ((i32)(c->dist_prefix_ & 0x3ff) < (i32)BROTLI_NUM_DISTANCE_SHORT_CODES + (i32)dist.num_direct_distance_codes)
        return c->dist_prefix_ & 0x3ff;
    u32 dcode = c->dist_prefix_ & 0x3ff;
    u32 nbits = c->dist_prefix_ >> 10;
    u32 extra = c->dist_extra_;
    u32 postfix_mask = (1u << dist.distance_postfix_bits) - 1;
    u32 hcode = (dcode - dist.num_direct_distance_codes - BROTLI_NUM_DISTANCE_SHORT_CODES) >> dist.distance_postfix_bits;
    u32 lcode = (dcode - dist.num_direct_distance_codes - BROTLI_NUM_DISTANCE_SHORT_CODES) & postfix_mask;
    u32 offset = ((2 + (hcode & 1)) << nbits) - 4;
    return ((offset + extra) << dist.distance_postfix_bits) + lcode + dist.num_direct_distance_codes +
           BROTLI_NUM_DISTANCE_SHORT_CODES;
}
__device__ __noinline__ static void RecomputeDistancePrefixes(Command* cmds, u64 num_commands, u32 num_direct_distance_codes,
                                                 u32 distance_postfix_bits, const BrotliDistanceParams& dist) {
    if (num_direct_distance_codes == 0 && distance_postfix_bits == 0) return;
    for (u64 i = 0; i < num_commands; i++) {
        Command* cmd = &cmds[i];
        if (cmd->copy_len() != 0 && cmd->cmd_prefix_ >= 128) {
            PrefixEncodeCopyDistance(CommandRestoreDistanceCode(cmd, dist), num_direct_distance_codes, distance_postfix_bits,
                                     &cmd->dist_prefix_, &cmd->dist_extra_);
        }
    }
}
