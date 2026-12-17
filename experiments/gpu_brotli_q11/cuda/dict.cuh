// static_dict.rs: the helpers of BrotliFindAllStaticDictionaryMatches (dict_match.cuh, generated).
#pragma once
#include "common.cuh"

#define kDictNumBits 15
#define kDictHashMul32 0x1e35a7bdu
static const u8 kUppercaseFirst = 10;
__constant__ u8 kOmitLastNTransforms[10] = {0, 12, 27, 23, 42, 63, 56, 48, 59, 64};

__device__ __forceinline__ u32 Hash(const u8* data) {
    u32 h = BROTLI_UNALIGNED_LOAD32(data) * kDictHashMul32;
    return h >> (32 - kDictNumBits);
}

__device__ __forceinline__ void AddMatch(W distance, W len, W len_code, u32* matches) {
    u32 match_ = (u32)((distance.v << 5) + len_code.v);
    matches[len.v] = min_(matches[len.v], match_);
}

__device__ __forceinline__ W DictMatchLength(const Dict& dictionary, const u8* data, W id, W len, W maxlen) {
    u64 offset = (u64)dictionary.offsets_by_length[len.v] + len.v * id.v;
    return W(FindMatchLengthWithLimit(dictionary.data + offset, data, min_(len.v, maxlen.v)));
}

__device__ __noinline__ static int IsMatch(const Dict& dictionary, DictWord w, const u8* data, W max_length) {
    if ((u64)w.l > max_length.v) return 0;
    u64 offset = (u64)dictionary.offsets_by_length[w.l] + (u64)w.len() * (u64)w.idx();
    const u8* dict = dictionary.data + offset;
    if (w.transform() == 0) {
        return FindMatchLengthWithLimit(dict, data, w.l) == w.l ? 1 : 0;
    } else if (w.transform() == 10) {
        if (dict[0] >= 'a' && dict[0] <= 'z' && ((dict[0] ^ 32) == data[0]) &&
            FindMatchLengthWithLimit(dict + 1, data + 1, (u32)w.len() - 1) == (u32)w.len() - 1)
            return 1;
        return 0;
    } else {
        for (u32 i = 0; i < w.len(); i++) {
            if (dict[i] >= 'a' && dict[i] <= 'z') {
                if ((dict[i] ^ 32) != data[i]) return 0;
            } else if (dict[i] != data[i]) {
                return 0;
            }
        }
        return 1;
    }
}

#define dictionary g_tables.dict
#define kStaticDictionaryBuckets g_tables.buckets
#define kStaticDictionaryWords g_tables.words
#include "dict_match.cuh"
#undef dictionary
#undef kStaticDictionaryBuckets
#undef kStaticDictionaryWords
