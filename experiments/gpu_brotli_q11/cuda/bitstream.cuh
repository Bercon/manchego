// entropy_encode.rs (Huffman trees) and the parts of brotli_bit_stream.rs that quality 11 reaches.
#pragma once
#include "metablock.cuh"

// ---- entropy_encode.rs ----
struct HuffmanTree {
    u32 total_count_;
    int16_t index_left_;
    int16_t index_right_or_value_;
};
__device__ __forceinline__ HuffmanTree MakeTree(u32 c, int16_t l, int16_t r) { HuffmanTree t; t.total_count_ = c; t.index_left_ = l; t.index_right_or_value_ = r; return t; }

__device__ __noinline__ static bool BrotliSetDepth(i32 p0, HuffmanTree* pool, u8* depth, i32 max_depth) {
    i32 stack[16];
    for (int i = 0; i < 16; i++) stack[i] = 0;
    i32 level = 0, p = p0;
    stack[0] = -1;
    for (;;) {
        if (pool[p].index_left_ >= 0) {
            level++;
            if (level > max_depth) return false;
            stack[level] = pool[p].index_right_or_value_;
            p = pool[p].index_left_;
            continue;
        } else {
            depth[pool[p].index_right_or_value_] = (u8)level;
        }
        while (level >= 0 && stack[level] == -1) level--;
        if (level < 0) return true;
        p = stack[level];
        stack[level] = -1;
    }
}
__device__ __forceinline__ bool SortHuffmanCmp(const HuffmanTree& v0, const HuffmanTree& v1) {
    if (v0.total_count_ != v1.total_count_) return v0.total_count_ < v1.total_count_;
    return v0.index_right_or_value_ > v1.index_right_or_value_;
}
__device__ __noinline__ static void SortHuffmanTreeItems(HuffmanTree* items, u64 n) {
    const u64 gaps[6] = {132, 57, 23, 10, 4, 1};
    if (n < 13) {
        for (u64 i = 1; i < n; i++) {
            HuffmanTree tmp = items[i];
            u64 k = i, j = i - 1;
            while (SortHuffmanCmp(tmp, items[j])) {
                items[k] = items[j];
                k = j;
                if (j-- == 0) break;
            }
            items[k] = tmp;
        }
    } else {
        for (int g = n < 57 ? 2 : 0; g < 6; g++) {
            u64 gap = gaps[g];
            for (u64 i = gap; i < n; i++) {
                u64 j = i;
                HuffmanTree tmp = items[i];
                while (j >= gap && SortHuffmanCmp(tmp, items[j - gap])) {
                    items[j] = items[j - gap];
                    j -= gap;
                }
                items[j] = tmp;
            }
        }
    }
}
__device__ __noinline__ static void BrotliCreateHuffmanTree(const u32* data, u64 length, i32 tree_limit, HuffmanTree* tree, u8* depth) {
    HuffmanTree sentinel = MakeTree(0xffffffffu, -1, -1);
    u32 count_limit = 1;
    for (;;) {
        u64 n = 0;
        for (u64 i = length; i != 0;) {
            i--;
            if (data[i] != 0) {
                u32 count = max_(data[i], count_limit);
                tree[n++] = MakeTree(count, -1, (int16_t)i);
            }
        }
        if (n == 1) {
            depth[tree[0].index_right_or_value_] = 1;
            break;
        }
        SortHuffmanTreeItems(tree, n);
        tree[n] = sentinel;
        tree[n + 1] = sentinel;
        u64 i = 0, j = n + 1, k = n - 1;
        while (k != 0) {
            u64 left, right;
            if (tree[i].total_count_ <= tree[j].total_count_) { left = i; i++; } else { left = j; j++; }
            if (tree[i].total_count_ <= tree[j].total_count_) { right = i; i++; } else { right = j; j++; }
            u64 j_end = 2 * n - k;
            tree[j_end].total_count_ = tree[left].total_count_ + tree[right].total_count_;
            tree[j_end].index_left_ = (int16_t)left;
            tree[j_end].index_right_or_value_ = (int16_t)right;
            tree[j_end + 1] = sentinel;
            k--;
        }
        if (BrotliSetDepth((i32)(2 * n - 1), tree, depth, tree_limit)) break;
        count_limit *= 2;
    }
}
__device__ __noinline__ static void BrotliOptimizeHuffmanCountsForRle(u64 length, u32* counts, u8* good_for_rle) {
    u64 nonzero_count = 0;
    const u64 streak_limit = 1240;
    for (u64 i = 0; i < length; i++)
        if (counts[i] != 0) nonzero_count++;
    if (nonzero_count < 16) return;
    while (length != 0 && counts[length - 1] == 0) length--;
    if (length == 0) return;
    {
        u64 nonzeros = 0;
        u32 smallest_nonzero = 1u << 30;
        for (u64 i = 0; i < length; i++) {
            if (counts[i] != 0) {
                nonzeros++;
                if (smallest_nonzero > counts[i]) smallest_nonzero = counts[i];
            }
        }
        if (nonzeros < 5) return;
        if (smallest_nonzero < 4) {
            u64 zeros = length - nonzeros;
            if (zeros < 6) {
                for (u64 i = 1; i < length - 1; i++)
                    if (counts[i - 1] != 0 && counts[i] == 0 && counts[i + 1] != 0) counts[i] = 1;
            }
        }
        if (nonzeros < 28) return;
    }
    for (int i = 0; i < 704; i++) good_for_rle[i] = 0;
    {
        u32 symbol = counts[0];
        u64 step = 0;
        for (u64 i = 0; i <= length; i++) {
            if (i == length || counts[i] != symbol) {
                if ((symbol == 0 && step >= 5) || (symbol != 0 && step >= 7))
                    for (u64 k = 0; k < step; k++) good_for_rle[i - k - 1] = 1;
                step = 1;
                if (i != length) symbol = counts[i];
            } else {
                step++;
            }
        }
    }
    u64 stride = 0;
    u64 limit = (u64)((256u * (counts[0] + counts[1] + counts[2])) / 3u + 420u);
    u64 sum = 0;
    for (u64 i = 0; i <= length; i++) {
        if (i == length || good_for_rle[i] != 0 || (i != 0 && good_for_rle[i - 1] != 0) ||
            ((u64)(256u * counts[i]) - limit + streak_limit) >= 2 * streak_limit) {
            if (stride >= 4 || (stride >= 3 && sum == 0)) {
                u64 count = (sum + stride / 2) / stride;
                if (count == 0) count = 1;
                if (sum == 0) count = 0;
                for (u64 k = 0; k < stride; k++) counts[i - k - 1] = (u32)count;
            }
            stride = 0;
            sum = 0;
            if (i < length - 2) {
                limit = (u64)((256u * (counts[i] + counts[i + 1] + counts[i + 2])) / 3u + 420u);
            } else if (i < length) {
                limit = (u64)(256u * counts[i]);
            } else {
                limit = 0;
            }
        }
        stride++;
        if (i != length) {
            sum += counts[i];
            if (stride >= 4) limit = (256 * sum + stride / 2) / stride;
            if (stride == 4) limit += 120;
        }
    }
}
__device__ __noinline__ static void decide_over_rle_use(const u8* depth, u64 length, bool* nz, bool* z) {
    u64 total_reps_zero = 0, total_reps_non_zero = 0, count_reps_zero = 1, count_reps_non_zero = 1;
    for (u64 i = 0; i < length;) {
        u8 value = depth[i];
        u64 reps = 1;
        for (u64 k = i + 1; k < length && depth[k] == value; k++) reps++;
        if (reps >= 3 && value == 0) { total_reps_zero += reps; count_reps_zero++; }
        if (reps >= 4 && value != 0) { total_reps_non_zero += reps; count_reps_non_zero++; }
        i += reps;
    }
    *nz = total_reps_non_zero > count_reps_non_zero * 2;
    *z = total_reps_zero > count_reps_zero * 2;
}
__device__ __noinline__ static void Reverse(u8* v, u64 start, u64 end) {
    end--;
    while (start < end) {
        u8 t = v[start]; v[start] = v[end]; v[end] = t;
        start++;
        end--;
    }
}
__device__ __noinline__ static void WriteHuffmanTreeRepetitions(u8 previous_value, u8 value, u64 repetitions, u64* tree_size, u8* tree,
                                                   u8* extra) {
    if (previous_value != value) {
        tree[*tree_size] = value; extra[*tree_size] = 0; (*tree_size)++;
        repetitions--;
    }
    if (repetitions == 7) {
        tree[*tree_size] = value; extra[*tree_size] = 0; (*tree_size)++;
        repetitions--;
    }
    if (repetitions < 3) {
        for (u64 i = 0; i < repetitions; i++) { tree[*tree_size] = value; extra[*tree_size] = 0; (*tree_size)++; }
    } else {
        u64 start = *tree_size;
        repetitions -= 3;
        for (;;) {
            tree[*tree_size] = 16; extra[*tree_size] = (u8)(repetitions & 3); (*tree_size)++;
            repetitions >>= 2;
            if (repetitions == 0) break;
            repetitions--;
        }
        Reverse(tree, start, *tree_size);
        Reverse(extra, start, *tree_size);
    }
}
__device__ __noinline__ static void WriteHuffmanTreeRepetitionsZeros(u64 repetitions, u64* tree_size, u8* tree, u8* extra) {
    if (repetitions == 11) {
        tree[*tree_size] = 0; extra[*tree_size] = 0; (*tree_size)++;
        repetitions--;
    }
    if (repetitions < 3) {
        for (u64 i = 0; i < repetitions; i++) { tree[*tree_size] = 0; extra[*tree_size] = 0; (*tree_size)++; }
    } else {
        u64 start = *tree_size;
        repetitions -= 3;
        for (;;) {
            tree[*tree_size] = 17; extra[*tree_size] = (u8)(repetitions & 7); (*tree_size)++;
            repetitions >>= 3;
            if (repetitions == 0) break;
            repetitions--;
        }
        Reverse(tree, start, *tree_size);
        Reverse(extra, start, *tree_size);
    }
}
__device__ __noinline__ static void BrotliWriteHuffmanTree(const u8* depth, u64 length, u64* tree_size, u8* tree, u8* extra) {
    u8 previous_value = 8;
    bool use_rle_for_non_zero = false, use_rle_for_zero = false;
    u64 new_length = length;
    for (u64 i = 0; i < length; i++) {
        if (depth[length - i - 1] == 0) new_length--;
        else break;
    }
    if (length > 50) decide_over_rle_use(depth, new_length, &use_rle_for_non_zero, &use_rle_for_zero);
    for (u64 i = 0; i < new_length;) {
        u8 value = depth[i];
        u64 reps = 1;
        if ((value != 0 && use_rle_for_non_zero) || (value == 0 && use_rle_for_zero))
            for (u64 k = i + 1; k < new_length && depth[k] == value; k++) reps++;
        if (value == 0) {
            WriteHuffmanTreeRepetitionsZeros(reps, tree_size, tree, extra);
        } else {
            WriteHuffmanTreeRepetitions(previous_value, value, reps, tree_size, tree, extra);
            previous_value = value;
        }
        i += reps;
    }
}
__device__ __noinline__ static u16 BrotliReverseBits(u64 num_bits, u16 bits) {
    const u64 kLut[16] = {0x0, 0x8, 0x4, 0xc, 0x2, 0xa, 0x6, 0xe, 0x1, 0x9, 0x5, 0xd, 0x3, 0xb, 0x7, 0xf};
    u64 retval = kLut[bits & 0xf];
    for (u64 i = 4; i < num_bits; i += 4) {
        retval <<= 4;
        bits = (u16)(bits >> 4);
        retval |= kLut[bits & 0xf];
    }
    retval >>= ((0 - num_bits) & 3);
    return (u16)retval;
}
__device__ __noinline__ static void BrotliConvertBitDepthsToSymbols(const u8* depth, u64 len, u16* bits) {
    u16 bl_count[16], next_code[16];
    for (int i = 0; i < 16; i++) { bl_count[i] = 0; next_code[i] = 0; }
    i32 code = 0;
    for (u64 i = 0; i < len; i++) bl_count[depth[i]]++;
    bl_count[0] = 0;
    next_code[0] = 0;
    for (int i = 1; i < 16; i++) {
        code = (code + (i32)bl_count[i - 1]) << 1;
        next_code[i] = (u16)code;
    }
    for (u64 i = 0; i < len; i++)
        if (depth[i] != 0) bits[i] = BrotliReverseBits(depth[i], next_code[depth[i]]++);
}

// ---- brotli_bit_stream.rs ----
__device__ __forceinline__ void BrotliWriteBits(u32 n_bits, u64 bits, u64* pos, u8* array) {
    u64 p = *pos >> 3;
    u64 v = array[p];
    v |= bits << (*pos & 7);
    for (int b = 0; b < 8; b++) array[p + b] = (u8)(v >> (8 * b));
    *pos += n_bits;
}
__device__ __forceinline__ void JumpToByteBoundary(u64* storage_ix, u8* storage) {
    *storage_ix = (*storage_ix + 7) & ~7ull;
    storage[*storage_ix >> 3] = 0;
}
__device__ __noinline__ static void StoreHuffmanTreeOfHuffmanTreeToBitMask(i32 num_codes, const u8* code_length_bitdepth, u64* ix, u8* st) {
    const u8 kStorageOrder[18] = {1, 2, 3, 4, 0, 5, 17, 6, 16, 7, 8, 9, 10, 11, 12, 13, 14, 15};
    const u8 kSymbols[6] = {0, 7, 3, 2, 1, 15};
    const u8 kBitLengths[6] = {2, 4, 3, 2, 2, 4};
    u64 skip_some = 0, codes_to_store = 18;
    if (num_codes > 1) {
        while (codes_to_store > 0) {
            if (code_length_bitdepth[kStorageOrder[codes_to_store - 1]] != 0) break;
            codes_to_store--;
        }
    }
    if (code_length_bitdepth[kStorageOrder[0]] == 0 && code_length_bitdepth[kStorageOrder[1]] == 0) {
        skip_some = 2;
        if (code_length_bitdepth[kStorageOrder[2]] == 0) skip_some = 3;
    }
    BrotliWriteBits(2, skip_some, ix, st);
    for (u64 i = skip_some; i < codes_to_store; i++) {
        u64 l = code_length_bitdepth[kStorageOrder[i]];
        BrotliWriteBits(kBitLengths[l], kSymbols[l], ix, st);
    }
}
__device__ __noinline__ static void BrotliStoreHuffmanTree(const u8* depths, u64 num, HuffmanTree* tree, u64* ix, u8* st) {
    u8 huffman_tree[704], huffman_tree_extra_bits[704];
    u64 huffman_tree_size = 0;
    u8 code_length_bitdepth[18];
    u16 code_length_bitdepth_symbols[18];
    u32 huffman_tree_histogram[18];
    for (int i = 0; i < 18; i++) { code_length_bitdepth[i] = 0; code_length_bitdepth_symbols[i] = 0; huffman_tree_histogram[i] = 0; }
    i32 num_codes = 0;
    u64 code = 0;
    BrotliWriteHuffmanTree(depths, num, &huffman_tree_size, huffman_tree, huffman_tree_extra_bits);
    for (u64 i = 0; i < huffman_tree_size; i++) huffman_tree_histogram[huffman_tree[i]]++;
    for (u64 i = 0; i < 18; i++) {
        if (huffman_tree_histogram[i] != 0) {
            if (num_codes == 0) { code = i; num_codes = 1; }
            else if (num_codes == 1) { num_codes = 2; break; }
        }
    }
    BrotliCreateHuffmanTree(huffman_tree_histogram, 18, 5, tree, code_length_bitdepth);
    BrotliConvertBitDepthsToSymbols(code_length_bitdepth, 18, code_length_bitdepth_symbols);
    StoreHuffmanTreeOfHuffmanTreeToBitMask(num_codes, code_length_bitdepth, ix, st);
    if (num_codes == 1) code_length_bitdepth[code] = 0;
    for (u64 i = 0; i < huffman_tree_size; i++) {
        u64 s = huffman_tree[i];
        BrotliWriteBits(code_length_bitdepth[s], code_length_bitdepth_symbols[s], ix, st);
        if (s == 16) BrotliWriteBits(2, huffman_tree_extra_bits[i], ix, st);
        else if (s == 17) BrotliWriteBits(3, huffman_tree_extra_bits[i], ix, st);
    }
}
__device__ __noinline__ static void StoreSimpleHuffmanTree(const u8* depths, u64* symbols, u64 num_symbols, u64 max_bits, u64* ix, u8* st) {
    BrotliWriteBits(2, 1, ix, st);
    BrotliWriteBits(2, num_symbols - 1, ix, st);
    for (u64 i = 0; i < num_symbols; i++)
        for (u64 j = i + 1; j < num_symbols; j++)
            if (depths[symbols[j]] < depths[symbols[i]]) { u64 t = symbols[j]; symbols[j] = symbols[i]; symbols[i] = t; }
    for (u64 i = 0; i < num_symbols; i++) BrotliWriteBits((u32)max_bits, symbols[i], ix, st);
    if (num_symbols == 4) BrotliWriteBits(1, depths[symbols[0]] == 1 ? 1 : 0, ix, st);
}
__device__ __noinline__ static void BuildAndStoreHuffmanTree(const u32* histogram, u64 histogram_length, u64 alphabet_size, HuffmanTree* tree,
                                                u8* depth, u16* bits, u64* ix, u8* st) {
    u64 count = 0, s4[4] = {0, 0, 0, 0}, max_bits = 0;
    for (u64 i = 0; i < histogram_length; i++) {
        if (histogram[i] != 0) {
            if (count < 4) s4[count] = i;
            else if (count > 4) break;
            count++;
        }
    }
    for (u64 c = alphabet_size - 1; c != 0; c >>= 1) max_bits++;
    if (count <= 1) {
        BrotliWriteBits(4, 1, ix, st);
        BrotliWriteBits((u32)max_bits, s4[0], ix, st);
        depth[s4[0]] = 0;
        bits[s4[0]] = 0;
        return;
    }
    for (u64 i = 0; i < histogram_length; i++) depth[i] = 0;
    BrotliCreateHuffmanTree(histogram, histogram_length, 15, tree, depth);
    BrotliConvertBitDepthsToSymbols(depth, histogram_length, bits);
    if (count <= 4) StoreSimpleHuffmanTree(depth, s4, count, max_bits, ix, st);
    else BrotliStoreHuffmanTree(depth, histogram_length, tree, ix, st);
}

__constant__ u32 kBlockLengthPrefixOffset[26] = {1, 5, 9, 13, 17, 25, 33, 41, 49, 65, 81, 97, 113,
                                                 145, 177, 209, 241, 305, 369, 497, 753, 1265, 2289, 4337, 8433, 16625};
__constant__ u32 kBlockLengthPrefixNbits[26] = {2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 6, 6, 7, 8, 9, 10, 11, 12, 13, 24};

struct BlockTypeCodeCalculator { u64 last_type, second_last_type; };
struct BlockSplitCode {
    BlockTypeCodeCalculator calc;
    u8 type_depths[258];
    u16 type_bits[258];
    u8 length_depths[26];
    u16 length_bits[26];
};
struct BlockEncoder {
    u64 histogram_length_, num_block_types_;
    const u8* block_types_;
    const u32* block_lengths_;
    u64 num_blocks_;
    BlockSplitCode code;
    u64 block_ix_, block_len_, entropy_ix_;
    u8* depths_;
    u16* bits_;
};
__device__ __noinline__ static void BlockEncoderInit(BlockEncoder* e, u64 histogram_length, const BlockSplit& s) {
    e->histogram_length_ = histogram_length;
    e->num_block_types_ = s.num_types;
    e->block_types_ = s.types;
    e->block_lengths_ = s.lengths;
    e->num_blocks_ = s.num_blocks;
    e->code.calc.last_type = 1;
    e->code.calc.second_last_type = 0;
    for (int i = 0; i < 258; i++) { e->code.type_depths[i] = 0; e->code.type_bits[i] = 0; }
    for (int i = 0; i < 26; i++) { e->code.length_depths[i] = 0; e->code.length_bits[i] = 0; }
    e->block_ix_ = 0;
    e->block_len_ = s.num_blocks != 0 ? s.lengths[0] : 0;
    e->entropy_ix_ = 0;
}
__device__ __forceinline__ u64 NextBlockTypeCode(BlockTypeCodeCalculator* c, u8 type_) {
    u64 type_code = (u64)type_ == c->last_type + 1 ? 1 : ((u64)type_ == c->second_last_type ? 0 : (u64)type_ + 2);
    c->second_last_type = c->last_type;
    c->last_type = type_;
    return type_code;
}
__device__ __noinline__ static u32 BlockLengthPrefixCode(u32 len) {
    u32 code = len >= 177 ? (len >= 753 ? 20 : 14) : (len >= 41 ? 7 : 0);
    while (code < 25 && len >= kBlockLengthPrefixOffset[code + 1]) code++;
    return code;
}
__device__ __noinline__ static void StoreVarLenUint8(u64 n, u64* ix, u8* st) {
    if (n == 0) {
        BrotliWriteBits(1, 0, ix, st);
    } else {
        u32 nbits = Log2FloorNonZero(n);
        BrotliWriteBits(1, 1, ix, st);
        BrotliWriteBits(3, nbits, ix, st);
        BrotliWriteBits(nbits, n - (1ull << nbits), ix, st);
    }
}
__device__ __noinline__ static void StoreBlockSwitch(BlockSplitCode* code, u32 block_len, u8 block_type, bool is_first_block, u64* ix, u8* st) {
    u64 typecode = NextBlockTypeCode(&code->calc, block_type);
    if (!is_first_block) BrotliWriteBits(code->type_depths[typecode], code->type_bits[typecode], ix, st);
    u32 lencode = BlockLengthPrefixCode(block_len);
    BrotliWriteBits(code->length_depths[lencode], code->length_bits[lencode], ix, st);
    BrotliWriteBits(kBlockLengthPrefixNbits[lencode], block_len - kBlockLengthPrefixOffset[lencode], ix, st);
}
__device__ __noinline__ static void BuildAndStoreBlockSplitCode(const u8* types, const u32* lengths, u64 num_blocks, u64 num_types,
                                                   HuffmanTree* tree, BlockSplitCode* code, u64* ix, u8* st) {
    u32 type_histo[258], length_histo[26];
    for (int i = 0; i < 258; i++) type_histo[i] = 0;
    for (int i = 0; i < 26; i++) length_histo[i] = 0;
    BlockTypeCodeCalculator calc = {1, 0};
    for (u64 i = 0; i < num_blocks; i++) {
        u64 type_code = NextBlockTypeCode(&calc, types[i]);
        if (i != 0) type_histo[type_code]++;
        length_histo[BlockLengthPrefixCode(lengths[i])]++;
    }
    StoreVarLenUint8(num_types - 1, ix, st);
    if (num_types > 1) {
        BuildAndStoreHuffmanTree(type_histo, num_types + 2, num_types + 2, tree, code->type_depths, code->type_bits, ix, st);
        BuildAndStoreHuffmanTree(length_histo, 26, 26, tree, code->length_depths, code->length_bits, ix, st);
        StoreBlockSwitch(code, lengths[0], types[0], true, ix, st);
    }
}
__device__ __noinline__ static void StoreTrivialContextMap(u64 num_types, u64 context_bits, HuffmanTree* tree, u64* ix, u8* st) {
    StoreVarLenUint8(num_types - 1, ix, st);
    if (num_types > 1) {
        u64 repeat_code = context_bits - 1;
        u64 repeat_bits = (u64)((1u << repeat_code) - 1);
        u64 alphabet_size = num_types + repeat_code;
        u32 histogram[272];
        u8 depths[272];
        u16 bits[272];
        for (int i = 0; i < 272; i++) { histogram[i] = 0; depths[i] = 0; bits[i] = 0; }
        BrotliWriteBits(1, 1, ix, st);
        BrotliWriteBits(4, repeat_code - 1, ix, st);
        histogram[repeat_code] = (u32)num_types;
        histogram[0] = 1;
        for (u64 i = context_bits; i < alphabet_size; i++) histogram[i] = 1;
        BuildAndStoreHuffmanTree(histogram, alphabet_size, alphabet_size, tree, depths, bits, ix, st);
        for (u64 i = 0; i < num_types; i++) {
            u64 code = i == 0 ? 0 : i + context_bits - 1;
            BrotliWriteBits(depths[code], bits[code], ix, st);
            BrotliWriteBits(depths[repeat_code], bits[repeat_code], ix, st);
            BrotliWriteBits((u32)repeat_code, repeat_bits, ix, st);
        }
        BrotliWriteBits(1, 1, ix, st);
    }
}
__device__ __noinline__ static void MoveToFrontTransform(const u32* v_in, u64 v_size, u32* v_out) {
    u8 mtf[256];
    for (int i = 0; i < 256; i++) mtf[i] = 0;
    if (v_size == 0) return;
    u32 max_value = v_in[0];
    for (u64 i = 1; i < v_size; i++)
        if (v_in[i] > max_value) max_value = v_in[i];
    for (u64 i = 0; i <= max_value; i++) mtf[i] = (u8)i;
    u64 mtf_size = (u64)max_value + 1;
    for (u64 i = 0; i < v_size; i++) {
        u8 value = (u8)v_in[i];
        u64 index = 0;
        while (index < mtf_size && mtf[index] != value) index++;
        v_out[i] = (u32)index;
        u8 val = mtf[index];
        for (u64 k = index; k != 0; k--) mtf[k] = mtf[k - 1];
        mtf[0] = val;
    }
}
__device__ __noinline__ static void RunLengthCodeZeros(u64 in_size, u32* v, u64* out_size, u32* max_run_length_prefix) {
    u32 max_reps = 0;
    for (u64 i = 0; i < in_size;) {
        u32 reps = 0;
        while (i < in_size && v[i] != 0) i++;
        while (i < in_size && v[i] == 0) { reps++; i++; }
        max_reps = max_(reps, max_reps);
    }
    u32 max_prefix = max_reps > 0 ? Log2FloorNonZero(max_reps) : 0;
    max_prefix = min_(max_prefix, *max_run_length_prefix);
    *max_run_length_prefix = max_prefix;
    *out_size = 0;
    for (u64 i = 0; i < in_size;) {
        if (v[i] != 0) {
            v[*out_size] = v[i] + *max_run_length_prefix;
            i++;
            (*out_size)++;
        } else {
            u32 reps = 1;
            for (u64 k = i + 1; k < in_size && v[k] == 0; k++) reps++;
            i += reps;
            while (reps != 0) {
                if (reps < (2u << max_prefix)) {
                    u32 run_length_prefix = Log2FloorNonZero(reps);
                    u32 extra_bits = reps - (1u << run_length_prefix);
                    v[*out_size] = run_length_prefix + (extra_bits << 9);
                    (*out_size)++;
                    break;
                } else {
                    u32 extra_bits = (1u << max_prefix) - 1;
                    v[*out_size] = max_prefix + (extra_bits << 9);
                    reps -= (2u << max_prefix) - 1;
                    (*out_size)++;
                }
            }
        }
    }
}
__device__ __noinline__ static void EncodeContextMap(Arena& ar, const u32* context_map, u64 context_map_size, u64 num_clusters,
                                        HuffmanTree* tree, u64* ix, u8* st) {
    u32 max_run_length_prefix = 6;
    u64 num_rle_symbols = 0;
    const u32 kSymbolMask = (1u << 9) - 1;
    u8 depths[272];
    u16 bits[272];
    u32 histogram[272];
    for (int i = 0; i < 272; i++) { depths[i] = 0; bits[i] = 0; histogram[i] = 0; }
    StoreVarLenUint8(num_clusters - 1, ix, st);
    if (num_clusters == 1) return;
    u64 mark = ar.used;
    u32* rle_symbols = ar.alloc<u32>(context_map_size);
    MoveToFrontTransform(context_map, context_map_size, rle_symbols);
    RunLengthCodeZeros(context_map_size, rle_symbols, &num_rle_symbols, &max_run_length_prefix);
    for (u64 i = 0; i < num_rle_symbols; i++) histogram[rle_symbols[i] & kSymbolMask]++;
    bool use_rle = max_run_length_prefix > 0;
    BrotliWriteBits(1, use_rle ? 1 : 0, ix, st);
    if (use_rle) BrotliWriteBits(4, max_run_length_prefix - 1, ix, st);
    BuildAndStoreHuffmanTree(histogram, num_clusters + max_run_length_prefix, num_clusters + max_run_length_prefix, tree,
                             depths, bits, ix, st);
    for (u64 i = 0; i < num_rle_symbols; i++) {
        u32 rle_symbol = rle_symbols[i] & kSymbolMask;
        u32 extra_bits_val = rle_symbols[i] >> 9;
        BrotliWriteBits(depths[rle_symbol], bits[rle_symbol], ix, st);
        if (rle_symbol > 0 && rle_symbol <= max_run_length_prefix) BrotliWriteBits(rle_symbol, extra_bits_val, ix, st);
    }
    BrotliWriteBits(1, 1, ix, st);
    ar.used = mark;
}
template <int N>
__device__ __noinline__ static void BuildAndStoreEntropyCodes(Arena& ar, BlockEncoder* e, const Histogram<N>* histograms, u64 histograms_size,
                                                 u64 alphabet_size, HuffmanTree* tree, u64* ix, u8* st) {
    u64 table_size = histograms_size * e->histogram_length_;
    e->depths_ = ar.alloc<u8>(table_size + 1);
    e->bits_ = ar.alloc<u16>(table_size + 1);
    for (u64 i = 0; i < table_size; i++) { e->depths_[i] = 0; e->bits_[i] = 0; }
    for (u64 i = 0; i < histograms_size; i++) {
        u64 o = i * e->histogram_length_;
        BuildAndStoreHuffmanTree(histograms[i].data_, e->histogram_length_, alphabet_size, tree, e->depths_ + o, e->bits_ + o, ix, st);
    }
}
__device__ __noinline__ static void StoreSymbol(BlockEncoder* e, u64 symbol, u64* ix, u8* st) {
    if (e->block_len_ == 0) {
        u64 block_ix = ++e->block_ix_;
        u32 block_len = e->block_lengths_[block_ix];
        u8 block_type = e->block_types_[block_ix];
        e->block_len_ = block_len;
        e->entropy_ix_ = (u64)block_type * e->histogram_length_;
        StoreBlockSwitch(&e->code, block_len, block_type, false, ix, st);
    }
    e->block_len_--;
    u64 i = e->entropy_ix_ + symbol;
    BrotliWriteBits(e->depths_[i], e->bits_[i], ix, st);
}
__device__ __noinline__ static void StoreSymbolWithContext(BlockEncoder* e, u64 symbol, u64 context, const u32* context_map, u64* ix, u8* st,
                                              u64 context_bits) {
    if (e->block_len_ == 0) {
        u64 block_ix = ++e->block_ix_;
        u32 block_len = e->block_lengths_[block_ix];
        u8 block_type = e->block_types_[block_ix];
        e->block_len_ = block_len;
        e->entropy_ix_ = (u64)block_type << context_bits;
        StoreBlockSwitch(&e->code, block_len, block_type, false, ix, st);
    }
    e->block_len_--;
    u64 histo_ix = context_map[e->entropy_ix_ + context];
    u64 i = histo_ix * e->histogram_length_ + symbol;
    BrotliWriteBits(e->depths_[i], e->bits_[i], ix, st);
}
__device__ __forceinline__ u32 CommandCopyLenCode(const Command& c) {
    u32 modifier = c.copy_len_ >> 25;
    i32 delta = (i32)(signed char)(u8)(modifier | ((modifier & 0x40) << 1));
    return (u32)((i32)(c.copy_len_ & 0x01ffffff) + delta);
}
__device__ __noinline__ static void StoreCommandExtra(const Command& cmd, u64* ix, u8* st) {
    u32 copylen_code = CommandCopyLenCode(cmd);
    u16 inscode = GetInsertLengthCode(cmd.insert_len_);
    u16 copycode = GetCopyLengthCode(copylen_code);
    u32 insnumextra = kInsExtra[inscode];
    u64 insextraval = (u64)(cmd.insert_len_ - kInsBase[inscode]);
    u64 copyextraval = (u64)(copylen_code - kCopyBase[copycode]);
    u64 bits = (copyextraval << insnumextra) | insextraval;
    BrotliWriteBits(insnumextra + kCopyExtra[copycode], bits, ix, st);
}
__device__ __noinline__ static void BrotliEncodeMlen(u32 length, u64* bits, u32* numbits, u32* nibblesbits) {
    u32 lg = length == 1 ? 1 : Log2FloorNonZero(length - 1) + 1;
    u32 mnibbles = (lg < 16 ? 16 : lg + 3) / 4;
    *nibblesbits = mnibbles - 4;
    *numbits = mnibbles * 4;
    *bits = length - 1;
}
__device__ __noinline__ static void StoreCompressedMetaBlockHeader(bool is_final_block, u64 length, u64* ix, u8* st) {
    u64 lenbits;
    u32 nlenbits, nibblesbits;
    BrotliWriteBits(1, is_final_block ? 1 : 0, ix, st);
    if (is_final_block) BrotliWriteBits(1, 0, ix, st);
    BrotliEncodeMlen((u32)length, &lenbits, &nlenbits, &nibblesbits);
    BrotliWriteBits(2, nibblesbits, ix, st);
    BrotliWriteBits(nlenbits, lenbits, ix, st);
    if (!is_final_block) BrotliWriteBits(1, 0, ix, st);
}
__device__ __noinline__ static void StoreUncompressedMetaBlock(bool is_final_block, const u8* input, u64 position, u64 mask, u64 len, u64* ix,
                                                  u8* st) {
    u64 lenbits;
    u32 nlenbits, nibblesbits;
    BrotliWriteBits(1, 0, ix, st);
    BrotliEncodeMlen((u32)len, &lenbits, &nlenbits, &nibblesbits);
    BrotliWriteBits(2, nibblesbits, ix, st);
    BrotliWriteBits(nlenbits, lenbits, ix, st);
    BrotliWriteBits(1, 1, ix, st);
    JumpToByteBoundary(ix, st);
    u64 dst = *ix >> 3;
    for (u64 i = 0; i < len; i++) st[dst + i] = input[(position + i) & mask];
    *ix += len << 3;
    st[*ix >> 3] = 0;  // BrotliWriteBitsPrepareStorage
    if (is_final_block) {
        BrotliWriteBits(1, 1, ix, st);
        BrotliWriteBits(1, 1, ix, st);
        JumpToByteBoundary(ix, st);
    }
}

__device__ __noinline__ static void StoreMetaBlock(Arena& ar, const u8* input, u64 start_pos, u64 length, u64 mask, u8 prev_byte, u8 prev_byte2,
                                      bool is_last, const EncParams& params, u32 literal_context_mode, const Command* commands,
                                      u64 n_commands, MetaBlockSplit* mb, u64* ix, u8* st) {
    u64 pos = start_pos;
    u64 num_distance_symbols = params.dist.alphabet_size;
    u64 num_effective_distance_symbols = num_distance_symbols;
    const BrotliDistanceParams& dist = params.dist;
    StoreCompressedMetaBlockHeader(is_last, length, ix, st);
    HuffmanTree* tree = ar.alloc<HuffmanTree>(2 * BROTLI_NUM_COMMAND_SYMBOLS + 1);
    BlockEncoder* encs = ar.alloc<BlockEncoder>(3);
    BlockEncoder* literal_enc = &encs[0];
    BlockEncoder* command_enc = &encs[1];
    BlockEncoder* distance_enc = &encs[2];
    BlockEncoderInit(literal_enc, BROTLI_NUM_LITERAL_SYMBOLS, mb->literal_split);
    BlockEncoderInit(command_enc, BROTLI_NUM_COMMAND_SYMBOLS, mb->command_split);
    BlockEncoderInit(distance_enc, num_effective_distance_symbols, mb->distance_split);
    BuildAndStoreBlockSplitCode(literal_enc->block_types_, literal_enc->block_lengths_, literal_enc->num_blocks_,
                                literal_enc->num_block_types_, tree, &literal_enc->code, ix, st);
    BuildAndStoreBlockSplitCode(command_enc->block_types_, command_enc->block_lengths_, command_enc->num_blocks_,
                                command_enc->num_block_types_, tree, &command_enc->code, ix, st);
    BuildAndStoreBlockSplitCode(distance_enc->block_types_, distance_enc->block_lengths_, distance_enc->num_blocks_,
                                distance_enc->num_block_types_, tree, &distance_enc->code, ix, st);
    BrotliWriteBits(2, dist.distance_postfix_bits, ix, st);
    BrotliWriteBits(4, dist.num_direct_distance_codes >> dist.distance_postfix_bits, ix, st);
    for (u64 i = 0; i < mb->literal_split.num_types; i++) BrotliWriteBits(2, literal_context_mode, ix, st);
    if (mb->literal_context_map_size == 0)
        StoreTrivialContextMap(mb->literal_histograms_size, 6, tree, ix, st);
    else
        EncodeContextMap(ar, mb->literal_context_map, mb->literal_context_map_size, mb->literal_histograms_size, tree, ix, st);
    if (mb->distance_context_map_size == 0)
        StoreTrivialContextMap(mb->distance_histograms_size, 2, tree, ix, st);
    else
        EncodeContextMap(ar, mb->distance_context_map, mb->distance_context_map_size, mb->distance_histograms_size, tree, ix, st);
    BuildAndStoreEntropyCodes(ar, literal_enc, mb->literal_histograms, mb->literal_histograms_size, BROTLI_NUM_LITERAL_SYMBOLS,
                              tree, ix, st);
    BuildAndStoreEntropyCodes(ar, command_enc, mb->command_histograms, mb->command_histograms_size, BROTLI_NUM_COMMAND_SYMBOLS,
                              tree, ix, st);
    BuildAndStoreEntropyCodes(ar, distance_enc, mb->distance_histograms, mb->distance_histograms_size, num_distance_symbols, tree,
                              ix, st);
    for (u64 i = 0; i < n_commands; i++) {
        const Command& cmd = commands[i];
        StoreSymbol(command_enc, cmd.cmd_prefix_, ix, st);
        StoreCommandExtra(cmd, ix, st);
        if (mb->literal_context_map_size == 0) {
            for (u64 j = cmd.insert_len_; j != 0; j--) {
                StoreSymbol(literal_enc, input[pos & mask], ix, st);
                pos++;
            }
        } else {
            for (u64 j = cmd.insert_len_; j != 0; j--) {
                u64 context = Context(prev_byte, prev_byte2, literal_context_mode);
                u8 literal = input[pos & mask];
                StoreSymbolWithContext(literal_enc, literal, context, mb->literal_context_map, ix, st, 6);
                prev_byte2 = prev_byte;
                prev_byte = literal;
                pos++;
            }
        }
        pos += cmd.copy_len();
        if (cmd.copy_len() != 0) {
            prev_byte2 = input[(pos - 2) & mask];
            prev_byte = input[(pos - 1) & mask];
            if (cmd.cmd_prefix_ >= 128) {
                u64 dist_code = cmd.dist_prefix_ & 0x3ff;
                u32 distnumextra = (u32)cmd.dist_prefix_ >> 10;
                u64 distextra = cmd.dist_extra_;
                if (mb->distance_context_map_size == 0)
                    StoreSymbol(distance_enc, dist_code, ix, st);
                else
                    StoreSymbolWithContext(distance_enc, dist_code, cmd.distance_context(), mb->distance_context_map, ix, st, 2);
                BrotliWriteBits(distnumextra, distextra, ix, st);
            }
        }
    }
    if (is_last) JumpToByteBoundary(ix, st);
}
