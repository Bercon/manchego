// The kernel: one thread compresses one page as manchego's `compress::stream_with` does on the CPU
// (FLUSH on empty input, then the whole page as one input block and one final metablock).
#pragma once
#include "bitstream.cuh"

// encode.rs should_compress
__device__ __noinline__ static bool should_compress(const u8* data, u64 mask, u64 last_flush_pos, u64 bytes, u64 num_literals,
                                       u64 num_commands) {
    const u32 K_SAMPLE_RATE = 13;
    const floatX K_MIN_ENTROPY = 7.92f;
    if (num_commands < (bytes >> 8) + 2 && (floatX)num_literals > 0.99f * (floatX)bytes) {
        u32 literal_histo[256];
        for (int i = 0; i < 256; i++) literal_histo[i] = 0;
        floatX bit_cost_threshold = (floatX)bytes * K_MIN_ENTROPY / (floatX)K_SAMPLE_RATE;
        u64 t = (bytes + K_SAMPLE_RATE - 1) / K_SAMPLE_RATE;
        u32 pos = (u32)last_flush_pos;
        for (u64 i = 0; i < t; i++) {
            literal_histo[data[pos & mask]]++;
            pos += K_SAMPLE_RATE;
        }
        if (BitsEntropy(literal_histo, 256) > bit_cost_threshold) return false;
    }
    return true;
}

// metablock.rs BrotliOptimizeHistograms
__device__ __noinline__ static void OptimizeHistograms(u64 num_distance_codes, MetaBlockSplit* mb) {
    u8 good_for_rle[704];
    for (u64 i = 0; i < mb->literal_histograms_size; i++)
        BrotliOptimizeHuffmanCountsForRle(256, mb->literal_histograms[i].data_, good_for_rle);
    for (u64 i = 0; i < mb->command_histograms_size; i++)
        BrotliOptimizeHuffmanCountsForRle(704, mb->command_histograms[i].data_, good_for_rle);
    for (u64 i = 0; i < mb->distance_histograms_size; i++)
        BrotliOptimizeHuffmanCountsForRle(num_distance_codes, mb->distance_histograms[i].data_, good_for_rle);
}

struct JobParams {
    u32 zopfli_passes, zopfli_candidates, refine_iterations, splitter_rounds, splitter_seed, lgwin;
};

// err bits: 1 arena full, 2 match array full, 4 output too long, 8 unsupported parameters.
extern "C" __global__ void g2_encode(const u8* input, const u64* in_off, const u32* in_len, const u8* modes, u32 n_jobs,
                                     JobParams jp, u8* arena_base, const u64* arena_off, u8* out, u64 out_stride, u32* out_len,
                                     u32* errs, u64* stats) {
    u32 job = blockIdx.x * blockDim.x + threadIdx.x;
    if (job >= n_jobs) return;
    errs[job] = 0;
    Arena ar;
    ar.base = arena_base + arena_off[job];
    ar.size = arena_off[job + 1] - arena_off[job];
    ar.used = 0;
    ar.peak = 0;
    ar.err = &errs[job];
    ar.stats = stats + 8ull * job;
    for (int i = 0; i < 8; i++) ar.stats[i] = 0;
    ar.stats[1] = clock64();
    const u64 n = in_len[job];
    u8* st = out + (u64)job * out_stride;
    if (jp.lgwin != 16) {
        flag_error(ar.err, 8);
        out_len[job] = 0;
        return;
    }
    // FLUSH with no input: WBITS for lgwin 16 (one 0 bit), then an empty metadata block, byte aligned.
    st[0] = 0x0C;
    u8* storage = st + 1;
    for (int i = 0; i < 16; i++) storage[i] = 0;
    u64 ix = 0;
    if (n == 0) {
        BrotliWriteBits(1, 1, &ix, storage);
        BrotliWriteBits(1, 1, &ix, storage);
        JumpToByteBoundary(&ix, storage);
        out_len[job] = 1 + (u32)(ix >> 3);
        return;
    }
    // The ring buffer: the page at position 0 with zeros after it.
    const u64 mask = (1ull << 17) - 1;
    u8* rb = ar.alloc<u8>(n + 64);
    for (u64 i = 0; i < n; i++) rb[i] = input[in_off[job] + i];
    for (u64 i = n; i < n + 64; i++) rb[i] = 0;

    EncParams params;
    params.lgwin = jp.lgwin;
    params.zopfli_passes = jp.zopfli_passes;
    params.zopfli_candidates = jp.zopfli_candidates;
    params.refine_iterations = jp.refine_iterations;
    params.splitter_rounds = jp.splitter_rounds;
    params.splitter_seed = jp.splitter_seed;
    params.mode = modes[job];  // 0 generic, 2 font
    if (params.mode == 2) BrotliInitDistanceParams(&params.dist, 1, 12);
    else BrotliInitDistanceParams(&params.dist, 0, 0);

    u32 literal_context_mode = is_mostly_utf8(rb, 0, mask, n, 0.75f) ? CONTEXT_UTF8 : CONTEXT_SIGNED;

    u64 max_commands = n / 2 + 8;
    Command* commands = ar.alloc<Command>(max_commands);
    u64 num_commands = 0, num_literals = 0, last_insert_len = 0;
    i32 dist_cache[4] = {4, 11, 15, 16};
    {
        u64 mark = ar.used;
        H10 hasher;
        hasher.window_mask_ = (1ull << params.lgwin) - 1;
        hasher.invalid_pos_ = 0u - (u32)hasher.window_mask_;
        hasher.buckets_ = ar.alloc<u32>(1u << H10_BUCKET_BITS);
        for (u32 i = 0; i < (1u << H10_BUCKET_BITS); i++) hasher.buckets_[i] = hasher.invalid_pos_;
        u64 num_nodes = min_(n, 1ull << params.lgwin);
        hasher.forest = ar.alloc<u32>(2 * num_nodes);
        for (u64 i = 0; i < 2 * num_nodes; i++) hasher.forest[i] = 0xA5A5A5A5u;
        ar.stats[7] = clock64();  // hasher filled
        CreateHqZopfliBackwardReferences(ar, n, 0, rb, mask, params, &hasher, dist_cache, &last_insert_len, commands,
                                         &num_commands, &num_literals);
        ar.used = mark;
    }
    if (last_insert_len > 0) {
        CommandInitInsert(&commands[num_commands++], last_insert_len);
        num_literals += last_insert_len;
        last_insert_len = 0;
    }
    if (num_commands > max_commands) flag_error(ar.err, 1);

    ar.stats[3] = clock64();
    // WriteMetaBlockInternal, is_last, at last_flush_pos 0 with storage_ix 0 (the flush left no bits).
    if (!should_compress(rb, mask, 0, n, num_literals, num_commands)) {
        StoreUncompressedMetaBlock(true, rb, 0, mask, n, &ix, storage);
    } else {
        EncParams block_params = params;
        MetaBlockSplit mb;
        BuildMetaBlock(ar, rb, 0, mask, &block_params, 0, 0, commands, num_commands, literal_context_mode, &mb);
        u64 num_effective_dist_codes = min_((u64)block_params.dist.alphabet_size, (u64)BROTLI_NUM_HISTOGRAM_DISTANCE_SYMBOLS);
        OptimizeHistograms(num_effective_dist_codes, &mb);
        ar.stats[4] = clock64();
        // the CPU's storage is 2 * bytes + 503; past that the stream would be thrown away anyway
        StoreMetaBlock(ar, rb, 0, n, mask, 0, 0, true, block_params, literal_context_mode, commands, num_commands, &mb, &ix,
                       storage);
        if (n + 4 < (ix >> 3)) {
            for (int i = 0; i < 16; i++) storage[i] = 0;
            ix = 0;
            StoreUncompressedMetaBlock(true, rb, 0, mask, n, &ix, storage);
        }
    }
    ar.stats[5] = clock64();
    ar.stats[0] = ar.peak;
    if (1 + (ix >> 3) > out_stride) flag_error(ar.err, 4);
    out_len[job] = 1 + (u32)(ix >> 3);
}
