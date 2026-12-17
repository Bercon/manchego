// The metablock of quality 11: histogram.rs, bit_cost.rs, cluster.rs, block_splitter.rs and
// try_build_meta_block (metablock.rs).
#pragma once
#include "hq.cuh"

#define BROTLI_NUM_HISTOGRAM_DISTANCE_SYMBOLS 544

template <int N> struct Histogram {
    u32 data_[N];
    u64 total_count_;
    floatX bit_cost_;
};
typedef Histogram<256> HistogramLiteral;
typedef Histogram<704> HistogramCommand;
typedef Histogram<BROTLI_NUM_HISTOGRAM_DISTANCE_SYMBOLS> HistogramDistance;

template <int N> __device__ __forceinline__ void HistogramClear(Histogram<N>* h) {
    for (int i = 0; i < N; i++) h->data_[i] = 0;
    h->total_count_ = 0;
    h->bit_cost_ = 3.402e+38f;
}
template <int N> __device__ __forceinline__ void ClearHistograms(Histogram<N>* a, u64 length) {
    for (u64 i = 0; i < length; i++) HistogramClear(&a[i]);
}
template <int N> __device__ __forceinline__ void HistogramAddItem(Histogram<N>* h, u64 val) {
    h->data_[val]++;
    h->total_count_++;
}
template <int N, class T> __device__ __forceinline__ void HistogramAddVector(Histogram<N>* h, const T* p, u64 n) {
    h->total_count_ += n;
    for (u64 i = 0; i < n; i++) h->data_[(u64)p[i]]++;
}
template <int N> __device__ __forceinline__ void HistogramAddHistogram(Histogram<N>* h, const Histogram<N>* v) {
    h->total_count_ = h->total_count_ + v->total_count_;
    for (int i = 0; i < N; i++) h->data_[i] += v->data_[i];
}
template <int N> __device__ __forceinline__ void HistogramCopy(Histogram<N>* dst, const Histogram<N>* src) {
    for (int i = 0; i < N; i++) dst->data_[i] = src->data_[i];
    dst->total_count_ = src->total_count_;
    dst->bit_cost_ = src->bit_cost_;
}

// ---- bit_cost.rs ----
__device__ __noinline__ static floatX ShannonEntropy(const u32* population, u64 size, u64* sum_out) {
    u64 sum = 0;
    floatX retval = 0.0f;
    u64 at = 0;
    if ((size & 1) != 0 && size > 0) {
        u64 p = population[0];
        at = 1;
        sum += p;
        retval -= (floatX)p * FastLog2u16((u16)p);
    }
    u64 n = (size >> 1) << 1;
    // the Rust iterates over the first n entries of the remaining slice
    for (u64 k = 0; k < n; k++) {
        u64 p = population[at + k];
        sum += p;
        retval -= (floatX)p * FastLog2u16((u16)p);
    }
    if (sum != 0) retval += (floatX)sum * FastLog2(sum);
    *sum_out = sum;
    return retval;
}
__device__ __noinline__ static floatX BitsEntropy(const u32* population, u64 size) {
    u64 sum;
    floatX retval = ShannonEntropy(population, size, &sum);
    if (retval < (floatX)sum) retval = (floatX)sum;
    return retval;
}
// float -> usize as Rust casts it (saturating, NaN -> 0)
__device__ __forceinline__ u64 f2usize(floatX x) {
    if (!(x > 0.0f)) return 0;
    if (x >= 18446744073709551616.0f) return ~0ull;
    return (u64)x;
}
template <int N> __device__ __noinline__ static floatX BrotliPopulationCost(const Histogram<N>* histogram) {
    const floatX kOneSymbolHistogramCost = 12.0f, kTwoSymbolHistogramCost = 20.0f, kThreeSymbolHistogramCost = 28.0f,
                 kFourSymbolHistogramCost = 37.0f;
    const u64 data_size = N;
    int count = 0;
    u64 s[5] = {0, 0, 0, 0, 0};
    floatX bits = 0.0f;
    if (histogram->total_count_ == 0) return kOneSymbolHistogramCost;
    for (u64 i = 0; i < data_size; i++) {
        if (histogram->data_[i] > 0) {
            s[count] = i;
            count++;
            if (count > 4) break;
        }
    }
    if (count == 1) return kOneSymbolHistogramCost;
    if (count == 2) return kTwoSymbolHistogramCost + (floatX)histogram->total_count_;
    if (count == 3) {
        u32 h0 = histogram->data_[s[0]], h1 = histogram->data_[s[1]], h2 = histogram->data_[s[2]];
        u32 hm = max_(h0, max_(h1, h2));
        return kThreeSymbolHistogramCost + (floatX)(2u * (h0 + h1 + h2)) - (floatX)hm;
    }
    if (count == 4) {
        u32 histo[4];
        for (int i = 0; i < 4; i++) histo[i] = histogram->data_[s[i]];
        for (int i = 0; i < 4; i++)
            for (int j = i + 1; j < 4; j++)
                if (histo[j] > histo[i]) { u32 t = histo[j]; histo[j] = histo[i]; histo[i] = t; }
        u32 h23 = histo[2] + histo[3];
        u32 hm = max_(h23, histo[0]);
        return kFourSymbolHistogramCost + (floatX)(3u * h23) + (floatX)(2u * (histo[0] + histo[1])) - (floatX)hm;
    }
    u64 max_depth = 1;
    u32 depth_histo[18];
    for (int i = 0; i < 18; i++) depth_histo[i] = 0;
    floatX log2total = FastLog2(histogram->total_count_);
    u32 reps = 0;
    const u32* bins = histogram->data_;
    u64 i = 0;
    while (i < data_size) {
        if (i + 4 <= data_size && (bins[i] | bins[i + 1] | bins[i + 2] | bins[i + 3]) == 0) {
            reps += 4;
            i += 4;
            continue;
        }
        u32 histo = bins[i];
        i++;
        if (histo != 0) {
            if (reps != 0) {
                if (reps < 3) {
                    depth_histo[0] += reps;
                } else {
                    reps -= 2;
                    while (reps > 0) {
                        depth_histo[17]++;
                        bits += 3.0f;
                        reps >>= 3;
                    }
                }
                reps = 0;
            }
            floatX log2p = log2total - FastLog2u16((u16)histo);
            u64 depth = f2usize(log2p + 0.5f);
            bits += (floatX)histo * log2p;
            depth = min_(depth, (u64)15);
            max_depth = max_(depth, max_depth);
            depth_histo[depth]++;
        } else {
            reps++;
        }
    }
    bits += (floatX)(18 + 2 * max_depth);
    bits += BitsEntropy(depth_histo, 18);
    return bits;
}

// ---- cluster.rs ----
struct HistogramPair {
    u32 idx1, idx2;
    floatX cost_combo, cost_diff;
};
__device__ __forceinline__ floatX ClusterCostDiff(u64 size_a, u64 size_b) {
    u64 size_c = size_a + size_b;
    return (floatX)size_a * FastLog2(size_a) + (floatX)size_b * FastLog2(size_b) - (floatX)size_c * FastLog2(size_c);
}
__device__ __forceinline__ bool HistogramPairIsLess(const HistogramPair& p1, const HistogramPair& p2) {
    if (p1.cost_diff != p2.cost_diff) return p1.cost_diff > p2.cost_diff;
    return (p1.idx2 - p1.idx1) > (p2.idx2 - p2.idx1);
}
template <int N>
__device__ __noinline__ static void BrotliCompareAndPushToQueue(const Histogram<N>* out, const u32* cluster_size, u32 idx1, u32 idx2,
                                                   u64 max_num_pairs, HistogramPair* pairs, u64* num_pairs,
                                                   Histogram<N>* combo) {
    bool is_good_pair = false;
    HistogramPair p = {0, 0, 0.0f, 0.0f};
    if (idx1 == idx2) return;
    if (idx2 < idx1) { u32 t = idx2; idx2 = idx1; idx1 = t; }
    p.idx1 = idx1;
    p.idx2 = idx2;
    p.cost_diff = 0.5f * ClusterCostDiff(cluster_size[idx1], cluster_size[idx2]);
    p.cost_diff -= out[idx1].bit_cost_;
    p.cost_diff -= out[idx2].bit_cost_;
    if (out[idx1].total_count_ == 0) {
        p.cost_combo = out[idx2].bit_cost_;
        is_good_pair = true;
    } else if (out[idx2].total_count_ == 0) {
        p.cost_combo = out[idx1].bit_cost_;
        is_good_pair = true;
    } else {
        floatX threshold = *num_pairs == 0 ? 1e38f : fmaxf(pairs[0].cost_diff, 0.0f);
        HistogramCopy(combo, &out[idx1]);
        HistogramAddHistogram(combo, &out[idx2]);
        floatX cost_combo = BrotliPopulationCost(combo);
        if (cost_combo < threshold - p.cost_diff) {
            p.cost_combo = cost_combo;
            is_good_pair = true;
        }
    }
    if (is_good_pair) {
        p.cost_diff += p.cost_combo;
        if (*num_pairs > 0 && HistogramPairIsLess(pairs[0], p)) {
            if (*num_pairs < max_num_pairs) {
                pairs[*num_pairs] = pairs[0];
                (*num_pairs)++;
            }
            pairs[0] = p;
        } else if (*num_pairs < max_num_pairs) {
            pairs[*num_pairs] = p;
            (*num_pairs)++;
        }
    }
}
template <int N>
__device__ __noinline__ static u64 BrotliHistogramCombine(Histogram<N>* out, u32* cluster_size, u32* symbols, u32* clusters,
                                             HistogramPair* pairs, u64 num_clusters, u64 symbols_size, u64 max_clusters,
                                             u64 max_num_pairs, Histogram<N>* combo) {
    floatX cost_diff_threshold = 0.0f;
    u64 min_cluster_size = 1;
    u64 num_pairs = 0;
    for (u64 idx1 = 0; idx1 < num_clusters; idx1++)
        for (u64 idx2 = idx1 + 1; idx2 < num_clusters; idx2++)
            BrotliCompareAndPushToQueue(out, cluster_size, clusters[idx1], clusters[idx2], max_num_pairs, pairs, &num_pairs,
                                        combo);
    while (num_clusters > min_cluster_size) {
        if (pairs[0].cost_diff >= cost_diff_threshold) {
            cost_diff_threshold = 1e38f;
            min_cluster_size = max_clusters;
            continue;
        }
        u32 best_idx1 = pairs[0].idx1, best_idx2 = pairs[0].idx2;
        HistogramAddHistogram(&out[best_idx1], &out[best_idx2]);
        out[best_idx1].bit_cost_ = pairs[0].cost_combo;
        cluster_size[best_idx1] += cluster_size[best_idx2];
        for (u64 i = 0; i < symbols_size; i++)
            if (symbols[i] == best_idx2) symbols[i] = best_idx1;
        for (u64 i = 0; i < num_clusters; i++) {
            if (clusters[i] == best_idx2) {
                for (u64 off = 0; off < num_clusters - i - 1; off++) clusters[i + off] = clusters[i + 1 + off];
                break;
            }
        }
        num_clusters--;
        u64 copy_to_idx = 0;
        for (u64 i = 0; i < num_pairs; i++) {
            HistogramPair p = pairs[i];
            if (p.idx1 == best_idx1 || p.idx2 == best_idx1 || p.idx1 == best_idx2 || p.idx2 == best_idx2) continue;
            if (HistogramPairIsLess(pairs[0], p)) {
                HistogramPair front = pairs[0];
                pairs[0] = p;
                pairs[copy_to_idx] = front;
            } else {
                pairs[copy_to_idx] = p;
            }
            copy_to_idx++;
        }
        num_pairs = copy_to_idx;
        for (u64 i = 0; i < num_clusters; i++)
            BrotliCompareAndPushToQueue(out, cluster_size, best_idx1, clusters[i], max_num_pairs, pairs, &num_pairs, combo);
    }
    return num_clusters;
}
template <int N>
__device__ __noinline__ static floatX BrotliHistogramBitCostDistance(const Histogram<N>* histogram, const Histogram<N>* candidate,
                                                        Histogram<N>* tmp) {
    if (histogram->total_count_ == 0) return 0.0f;
    HistogramCopy(tmp, histogram);
    HistogramAddHistogram(tmp, candidate);
    return BrotliPopulationCost(tmp) - candidate->bit_cost_;
}
template <int N>
__device__ __noinline__ static void BrotliHistogramRemap(const Histogram<N>* inp, u64 in_size, const u32* clusters, u64 num_clusters,
                                            Histogram<N>* out, u32* symbols, Histogram<N>* tmp) {
    for (u64 i = 0; i < in_size; i++) {
        u32 best_out = i == 0 ? symbols[0] : symbols[i - 1];
        floatX best_bits = BrotliHistogramBitCostDistance(&inp[i], &out[best_out], tmp);
        for (u64 j = 0; j < num_clusters; j++) {
            floatX cur_bits = BrotliHistogramBitCostDistance(&inp[i], &out[clusters[j]], tmp);
            if (cur_bits < best_bits) {
                best_bits = cur_bits;
                best_out = clusters[j];
            }
        }
        symbols[i] = best_out;
    }
    for (u64 i = 0; i < num_clusters; i++) HistogramClear(&out[clusters[i]]);
    for (u64 i = 0; i < in_size; i++) HistogramAddHistogram(&out[symbols[i]], &inp[i]);
}
template <int N>
__device__ __noinline__ static u64 HistogramReindex(Arena& ar, Histogram<N>* out, u32* symbols, u64 length) {
    const u32 kInvalidIndex = 0xffffffffu;
    u64 mark = ar.used;
    u32* new_index = ar.alloc<u32>(length);
    for (u64 i = 0; i < length; i++) new_index[i] = kInvalidIndex;
    u32 next_index = 0;
    for (u64 i = 0; i < length; i++)
        if (new_index[symbols[i]] == kInvalidIndex) new_index[symbols[i]] = next_index++;
    Histogram<N>* tmp = ar.alloc<Histogram<N>>(next_index);
    next_index = 0;
    for (u64 i = 0; i < length; i++) {
        if (new_index[symbols[i]] == next_index) {
            HistogramCopy(&tmp[next_index], &out[symbols[i]]);
            next_index++;
        }
        symbols[i] = new_index[symbols[i]];
    }
    for (u32 i = 0; i < next_index; i++) HistogramCopy(&out[i], &tmp[i]);
    ar.used = mark;
    return next_index;
}
template <int N>
__device__ __noinline__ static void ClusterHistograms(Arena& ar, const Histogram<N>* inp, u64 in_size, u64 max_histograms,
                                         Histogram<N>* out, u64* out_size, u32* histogram_symbols) {
    u64 mark = ar.used;
    u32* cluster_size = ar.alloc<u32>(in_size);
    u32* clusters = ar.alloc<u32>(in_size);
    u64 num_clusters = 0;
    const u64 max_input_histograms = 64;
    u64 pairs_capacity = max_input_histograms * max_input_histograms / 2;
    Histogram<N>* combo = ar.alloc<Histogram<N>>(1);
    // the largest the pair queue can get (copied over when it grows, as on the CPU)
    u64 max_pairs_total = max_(pairs_capacity + 1, min_(64 * in_size, (in_size / 2) * in_size) + 1);
    u64 cap = pairs_capacity + 1;
    while (cap < max_pairs_total) cap *= 2;
    HistogramPair* pairs = ar.alloc<HistogramPair>(cap);
    for (u64 i = 0; i < cap; i++) pairs[i] = HistogramPair{0, 0, 0.0f, 0.0f};
    for (u64 i = 0; i < in_size; i++) cluster_size[i] = 1;
    for (u64 i = 0; i < in_size; i++) {
        HistogramCopy(&out[i], &inp[i]);
        out[i].bit_cost_ = BrotliPopulationCost(&inp[i]);
        histogram_symbols[i] = (u32)i;
    }
    for (u64 i = 0; i < in_size; i += max_input_histograms) {
        u64 num_to_combine = min_(in_size - i, max_input_histograms);
        for (u64 j = 0; j < num_to_combine; j++) clusters[num_clusters + j] = (u32)(i + j);
        u64 num_new = BrotliHistogramCombine(out, cluster_size, histogram_symbols + i, clusters + num_clusters, pairs,
                                             num_to_combine, num_to_combine, max_histograms, pairs_capacity, combo);
        num_clusters += num_new;
    }
    {
        u64 max_num_pairs = min_(64 * num_clusters, (num_clusters / 2) * num_clusters);
        num_clusters = BrotliHistogramCombine(out, cluster_size, histogram_symbols, clusters, pairs, num_clusters, in_size,
                                              max_histograms, max_num_pairs, combo);
    }
    BrotliHistogramRemap(inp, in_size, clusters, num_clusters, out, histogram_symbols, combo);
    ar.used = mark;
    *out_size = HistogramReindex(ar, out, histogram_symbols, in_size);
}

// ---- block_splitter.rs ----
struct BlockSplit {
    u64 num_types;
    u64 num_blocks;
    u8* types;
    u32* lengths;
};

__device__ __forceinline__ u32 MyRand(u32* seed) {
    *seed = *seed * 16807u;
    if (*seed == 0) *seed = 1;
    return *seed;
}
template <int N, class T>
__device__ __noinline__ static void InitialEntropyCodes(const T* data, u64 length, u64 stride, u64 num_histograms, Histogram<N>* histograms,
                                           u32 seed) {
    u64 block_length = length / num_histograms;
    ClearHistograms(histograms, num_histograms);
    for (u64 i = 0; i < num_histograms; i++) {
        u64 pos = length * i / num_histograms;
        if (i != 0) pos += (u64)MyRand(&seed) % block_length;
        if (pos + stride >= length) pos = length - stride - 1;
        HistogramAddVector(&histograms[i], data + pos, stride);
    }
}
template <int N, class T>
__device__ __noinline__ static void RandomSample(u32* seed, const T* data, u64 length, u64 stride, Histogram<N>* sample) {
    u64 pos;
    if (stride >= length) {
        pos = 0;
        stride = length;
    } else {
        pos = (u64)MyRand(seed) % (length - stride + 1);
    }
    HistogramAddVector(sample, data + pos, stride);
}
template <int N, class T>
__device__ __noinline__ static void RefineEntropyCodes(const T* data, u64 length, u64 stride, u64 num_histograms, Histogram<N>* histograms,
                                          u64 min_iters, u32 seed, Histogram<N>* sample) {
    u64 iters = 2 * length / stride + min_iters;
    iters = (iters + num_histograms - 1) / num_histograms * num_histograms;
    // The CPU samples into a cleared histogram and adds it on; adding the sample straight in gives
    // the same counts without two passes over the whole alphabet per iteration.
    (void)sample;
    for (u64 iter = 0; iter < iters; iter++) RandomSample(&seed, data, length, stride, &histograms[iter % num_histograms]);
}
__device__ __forceinline__ floatX BitCost(u64 count) { return count == 0 ? -2.0f : FastLog2(count); }

template <int N, class T>
__device__ __noinline__ static u64 FindBlocks(const T* data, u64 length, floatX block_switch_bitcost, u64 num_histograms,
                                 const Histogram<N>* histograms, floatX* insert_cost, floatX* cost, u8* switch_signal,
                                 u8* block_id) {
    if (num_histograms == 0) return 0;
    const u64 data_size = N;
    u64 bitmaplen = (num_histograms + 7) >> 3;
    u64 num_blocks = 1;
    if (num_histograms <= 1) {
        for (u64 i = 0; i < length; i++) block_id[i] = 0;
        return 1;
    }
    for (u64 i = 0; i < data_size * num_histograms; i++) insert_cost[i] = 0.0f;
    for (u64 i = 0; i < num_histograms; i++) insert_cost[i] = FastLog2((u64)(u32)histograms[i].total_count_);
    for (u64 i = data_size; i != 0;) {
        i--;
        for (u64 j = 0; j < num_histograms; j++)
            insert_cost[i * num_histograms + j] = insert_cost[j] - BitCost(histograms[j].data_[i]);
    }
    for (u64 k = 0; k < bitmaplen * 8; k++) cost[k] = 0.0f;
    for (u64 i = 0; i < length * bitmaplen; i++) switch_signal[i] = 0;
    for (u64 byte_ix = 0; byte_ix < length; byte_ix++) {
        u64 ix = byte_ix * bitmaplen;
        u64 insert_cost_ix = (u64)data[byte_ix] * num_histograms;
        floatX min_cost = 1e38f;
        floatX block_switch_cost = block_switch_bitcost;
        for (u64 k = 0; k < num_histograms; k++) {
            cost[k] += insert_cost[insert_cost_ix + k];
            if (cost[k] < min_cost) {
                min_cost = cost[k];
                block_id[byte_ix] = (u8)k;
            }
        }
        if (byte_ix < 2000) block_switch_cost *= (0.77f + 0.07f * (floatX)byte_ix / 2000.0f);
        // update_cost_and_signal, lane by lane (the padding lanes are never read)
        for (u64 k = 0; k < num_histograms; k++) {
            floatX d = cost[k] - min_cost;
            if (d >= block_switch_cost) switch_signal[ix + (k >> 3)] |= (u8)(1u << (k & 7));
            cost[k] = fminf(d, block_switch_cost);
        }
    }
    {
        u64 byte_ix = length - 1;
        u64 ix = byte_ix * bitmaplen;
        u8 cur_id = block_id[byte_ix];
        while (byte_ix > 0) {
            u8 mask = (u8)(1u << (cur_id & 7));
            byte_ix--;
            ix -= bitmaplen;
            if ((switch_signal[ix + (cur_id >> 3)] & mask) != 0 && cur_id != block_id[byte_ix]) {
                cur_id = block_id[byte_ix];
                num_blocks++;
            }
            block_id[byte_ix] = cur_id;
        }
    }
    return num_blocks;
}
__device__ __noinline__ static u64 RemapBlockIds(u8* block_ids, u64 length, u16* new_id, u64 num_histograms) {
    const u16 kInvalidId = 256;
    u16 next_id = 0;
    for (u64 i = 0; i < num_histograms; i++) new_id[i] = kInvalidId;
    for (u64 i = 0; i < length; i++)
        if (new_id[block_ids[i]] == kInvalidId) new_id[block_ids[i]] = next_id++;
    for (u64 i = 0; i < length; i++) block_ids[i] = (u8)new_id[block_ids[i]];
    return next_id;
}
template <int N, class T>
__device__ __noinline__ static void BuildBlockHistograms(const T* data, u64 length, const u8* block_ids, u64 num_histograms,
                                            Histogram<N>* histograms) {
    ClearHistograms(histograms, num_histograms);
    for (u64 i = 0; i < length; i++) HistogramAddItem(&histograms[block_ids[i]], (u64)data[i]);
}
template <int N, class T>
__device__ __noinline__ static void ClusterBlocks(Arena& ar, const T* data, u64 length, u64 num_blocks, u8* block_ids, BlockSplit* split) {
    u64 mark = ar.used;
    u32* histogram_symbols = ar.alloc<u32>(num_blocks);
    u32* block_lengths = ar.alloc<u32>(num_blocks);
    for (u64 i = 0; i < num_blocks; i++) { histogram_symbols[i] = 0; block_lengths[i] = 0; }
    Histogram<N>* all_histograms = ar.alloc<Histogram<N>>(num_blocks);  // at most one cluster per block
    u32* cluster_size = ar.alloc<u32>(num_blocks);
    u64 all_histograms_size = 0, cluster_size_size = 0, num_clusters = 0;
    Histogram<N>* histograms = ar.alloc<Histogram<N>>(min_(num_blocks, (u64)64));
    Histogram<N>* combo = ar.alloc<Histogram<N>>(1);
    u64 max_num_pairs = 64 * 64 / 2;
    u64 pairs_capacity = max_num_pairs + 1;
    HistogramPair* pairs = ar.alloc<HistogramPair>(pairs_capacity);
    for (u64 i = 0; i < pairs_capacity; i++) pairs[i] = HistogramPair{0, 0, 0.0f, 0.0f};
    u64 pos = 0;
    const u32 kInvalidIndex = 0xffffffffu;
    u32 sizes[64], new_clusters[64], symbols[64], remap[64];
    for (int t = 0; t < 64; t++) { sizes[t] = 0; new_clusters[t] = 0; symbols[t] = 0; remap[t] = 0; }
    {
        u64 block_idx = 0;
        for (u64 i = 0; i < length; i++) {
            block_lengths[block_idx]++;
            if (i + 1 == length || block_ids[i] != block_ids[i + 1]) block_idx++;
        }
    }
    for (u64 i = 0; i < num_blocks; i += 64) {
        u64 num_to_combine = min_(num_blocks - i, (u64)64);
        for (u64 j = 0; j < num_to_combine; j++) {
            HistogramClear(&histograms[j]);
            for (u64 k = 0; k < block_lengths[i + j]; k++) HistogramAddItem(&histograms[j], (u64)data[pos++]);
            histograms[j].bit_cost_ = BrotliPopulationCost(&histograms[j]);
            new_clusters[j] = (u32)j;
            symbols[j] = (u32)j;
            sizes[j] = 1;
        }
        u64 num_new_clusters = BrotliHistogramCombine(histograms, sizes, symbols, new_clusters, pairs, num_to_combine,
                                                      num_to_combine, 64, max_num_pairs, combo);
        for (u64 j = 0; j < num_new_clusters; j++) {
            HistogramCopy(&all_histograms[all_histograms_size++], &histograms[new_clusters[j]]);
            cluster_size[cluster_size_size++] = sizes[new_clusters[j]];
            remap[new_clusters[j]] = (u32)j;
        }
        for (u64 j = 0; j < num_to_combine; j++) histogram_symbols[i + j] = (u32)num_clusters + remap[symbols[j]];
        num_clusters += num_new_clusters;
    }
    max_num_pairs = min_(64 * num_clusters, (num_clusters / 2) * num_clusters);
    if (pairs_capacity < max_num_pairs + 1) {
        pairs = ar.alloc<HistogramPair>(max_num_pairs + 1);  // a fresh zeroed cell, as on the CPU
        for (u64 i = 0; i < max_num_pairs + 1; i++) pairs[i] = HistogramPair{0, 0, 0.0f, 0.0f};
    }
    u32* clusters = ar.alloc<u32>(num_clusters);
    for (u64 i = 0; i < num_clusters; i++) clusters[i] = (u32)i;
    u64 num_final_clusters = BrotliHistogramCombine(all_histograms, cluster_size, histogram_symbols, clusters, pairs,
                                                    num_clusters, num_blocks, 256, max_num_pairs, combo);
    u32* new_index = ar.alloc<u32>(num_clusters);
    for (u64 i = 0; i < num_clusters; i++) new_index[i] = kInvalidIndex;
    pos = 0;
    {
        Histogram<N>* histo = ar.alloc<Histogram<N>>(1);
        Histogram<N>* tmp = ar.alloc<Histogram<N>>(1);
        u32 next_index = 0;
        for (u64 i = 0; i < num_blocks; i++) {
            HistogramClear(histo);
            for (u64 j = 0; j < block_lengths[i]; j++) HistogramAddItem(histo, (u64)data[pos++]);
            u32 best_out = i == 0 ? histogram_symbols[0] : histogram_symbols[i - 1];
            floatX best_bits = BrotliHistogramBitCostDistance(histo, &all_histograms[best_out], tmp);
            for (u64 j = 0; j < num_final_clusters; j++) {
                floatX cur_bits = BrotliHistogramBitCostDistance(histo, &all_histograms[clusters[j]], tmp);
                if (cur_bits < best_bits) {
                    best_bits = cur_bits;
                    best_out = clusters[j];
                }
            }
            histogram_symbols[i] = best_out;
            if (new_index[best_out] == kInvalidIndex) new_index[best_out] = next_index++;
        }
    }
    {
        u32 cur_length = 0;
        u64 block_idx = 0;
        u8 max_type = 0;
        for (u64 i = 0; i < num_blocks; i++) {
            cur_length += block_lengths[i];
            if (i + 1 == num_blocks || histogram_symbols[i] != histogram_symbols[i + 1]) {
                u8 id = (u8)new_index[histogram_symbols[i]];
                split->types[block_idx] = id;
                split->lengths[block_idx] = cur_length;
                max_type = max_(max_type, id);
                cur_length = 0;
                block_idx++;
            }
        }
        split->num_blocks = block_idx;
        split->num_types = (u64)max_type + 1;
    }
    ar.used = mark;
}
template <int N, class T>
__device__ __noinline__ static void SplitByteVector(Arena& ar, const T* data, u64 length, u64 literals_per_histogram, u64 max_histograms,
                                       u64 sampling_stride_length, floatX block_switch_cost, const EncParams& params,
                                       BlockSplit* split) {
    const u64 data_size = N;
    u64 num_histograms = length / literals_per_histogram + 1;
    if (num_histograms > max_histograms) num_histograms = max_histograms;
    // split's arrays are sized by the caller for `length` blocks
    if (length == 0) {
        split->num_types = 1;
        return;
    } else if (length < 128) {
        split->num_types = 1;
        split->types[split->num_blocks] = 0;
        split->lengths[split->num_blocks] = (u32)length;
        split->num_blocks++;
        return;
    }
    u64 mark = ar.used;
    Histogram<N>* histograms = ar.alloc<Histogram<N>>(num_histograms);
    Histogram<N>* sample = ar.alloc<Histogram<N>>(1);
    InitialEntropyCodes(data, length, sampling_stride_length, num_histograms, histograms, params.splitter_seed);
    RefineEntropyCodes(data, length, sampling_stride_length, num_histograms, histograms, params.refine_iterations,
                       params.splitter_seed, sample);
    u64 bitmaplen = (num_histograms + 7) >> 3;
    u8* block_ids = ar.alloc<u8>(length);
    floatX* insert_cost = ar.alloc<floatX>(data_size * num_histograms);
    floatX* cost = ar.alloc<floatX>(bitmaplen * 8);
    u8* switch_signal = ar.alloc<u8>(length * bitmaplen);
    u16* new_id = ar.alloc<u16>(num_histograms);
    u64 num_blocks = 0;
    for (u32 it = 0; it < params.splitter_rounds; it++) {
        num_blocks = FindBlocks(data, length, block_switch_cost, num_histograms, histograms, insert_cost, cost, switch_signal,
                                block_ids);
        num_histograms = RemapBlockIds(block_ids, length, new_id, num_histograms);
        BuildBlockHistograms(data, length, block_ids, num_histograms, histograms);
    }
    ClusterBlocks<N, T>(ar, data, length, num_blocks, block_ids, split);
    ar.used = mark;
}

__device__ __noinline__ static void SplitBlock(Arena& ar, const Command* cmds, u64 num_commands, const u8* data, u64 pos, u64 mask,
                                  const EncParams& params, BlockSplit* literal_split, BlockSplit* insert_and_copy_split,
                                  BlockSplit* dist_split) {
    {
        u64 literals_count = 0;
        for (u64 i = 0; i < num_commands; i++) literals_count += cmds[i].insert_len_;
        u64 mark = ar.used;
        u8* literals = ar.alloc<u8>(literals_count + 1);
        u64 p = 0, from_pos = pos & mask;
        for (u64 i = 0; i < num_commands; i++) {
            u64 insert_len = cmds[i].insert_len_;
            for (u64 k = 0; k < insert_len; k++) literals[p + k] = data[(from_pos + k) & mask];
            p += insert_len;
            from_pos = (from_pos + insert_len + cmds[i].copy_len()) & mask;
        }
        SplitByteVector<256, u8>(ar, literals, literals_count, 544, 100, 70, 28.1f, params, literal_split);
        ar.used = mark;
    }
    {
        u64 mark = ar.used;
        u16* codes = ar.alloc<u16>(num_commands + 1);
        for (u64 i = 0; i < num_commands; i++) codes[i] = cmds[i].cmd_prefix_;
        SplitByteVector<704, u16>(ar, codes, num_commands, 530, 50, 40, 13.5f, params, insert_and_copy_split);
        ar.used = mark;
    }
    {
        u64 mark = ar.used;
        u16* prefixes = ar.alloc<u16>(num_commands + 1);
        u64 j = 0;
        for (u64 i = 0; i < num_commands; i++)
            if (cmds[i].copy_len() != 0 && cmds[i].cmd_prefix_ >= 128) prefixes[j++] = cmds[i].dist_prefix_ & 0x3ff;
        SplitByteVector<BROTLI_NUM_HISTOGRAM_DISTANCE_SYMBOLS, u16>(ar, prefixes, j, 544, 50, 40, 14.6f, params, dist_split);
        ar.used = mark;
    }
}

// ---- histogram.rs: contexts ----
#define CONTEXT_LSB6 0
#define CONTEXT_MSB6 1
#define CONTEXT_UTF8 2
#define CONTEXT_SIGNED 3
__constant__ u8 g_utf8_ctx[512];
__constant__ u8 g_signed3_ctx[256];
__device__ __forceinline__ u8 Context(u8 p1, u8 p2, u32 mode) {
    switch (mode) {
        case CONTEXT_SIGNED: return (u8)(((i32)g_signed3_ctx[p1] << 3) + (i32)g_signed3_ctx[p2]);
        case CONTEXT_UTF8: return (u8)((i32)g_utf8_ctx[p1] | (i32)g_utf8_ctx[(i32)p2 + 256]);
        case CONTEXT_MSB6: return (u8)(p1 >> 2);
        default: return (u8)(p1 & 0x3f);
    }
}
struct BlockSplitIterator {
    const BlockSplit* split_;
    u64 idx_, type_, length_;
    __device__ void init(const BlockSplit* s) {
        split_ = s;
        idx_ = 0;
        type_ = 0;
        length_ = s->num_blocks > 0 ? s->lengths[0] : 0;
    }
    __device__ void next() {
        if (length_ == 0) {
            idx_++;
            type_ = split_->types[idx_];
            length_ = split_->lengths[idx_];
        }
        length_--;
    }
};
__device__ __noinline__ static void BuildHistogramsWithContext(const Command* cmds, u64 num_commands, const BlockSplit* literal_split,
                                                  const BlockSplit* insert_and_copy_split, const BlockSplit* dist_split,
                                                  const u8* rb, u64 start_pos, u64 mask, u8 prev_byte, u8 prev_byte2,
                                                  u32 context_mode, HistogramLiteral* literal_histograms,
                                                  HistogramCommand* insert_and_copy_histograms,
                                                  HistogramDistance* copy_dist_histograms) {
    u64 pos = start_pos;
    BlockSplitIterator literal_it, insert_and_copy_it, dist_it;
    literal_it.init(literal_split);
    insert_and_copy_it.init(insert_and_copy_split);
    dist_it.init(dist_split);
    for (u64 i = 0; i < num_commands; i++) {
        const Command& cmd = cmds[i];
        insert_and_copy_it.next();
        HistogramAddItem(&insert_and_copy_histograms[insert_and_copy_it.type_], cmd.cmd_prefix_);
        for (u64 j = cmd.insert_len_; j != 0; j--) {
            literal_it.next();
            u64 context = (literal_it.type_ << 6) + Context(prev_byte, prev_byte2, context_mode);
            HistogramAddItem(&literal_histograms[context], rb[pos & mask]);
            prev_byte2 = prev_byte;
            prev_byte = rb[pos & mask];
            pos++;
        }
        pos += cmd.copy_len();
        if (cmd.copy_len() != 0) {
            prev_byte2 = rb[(pos - 2) & mask];
            prev_byte = rb[(pos - 1) & mask];
            if (cmd.cmd_prefix_ >= 128) {
                dist_it.next();
                u64 context = (dist_it.type_ << 2) + cmd.distance_context();
                HistogramAddItem(&copy_dist_histograms[context], cmd.dist_prefix_ & 0x3ff);
            }
        }
    }
}

// ---- metablock.rs ----
__device__ __forceinline__ u32 BROTLI_DISTANCE_ALPHABET_SIZE(u32 NPOSTFIX, u32 NDIRECT, u32 MAXNBITS) {
    return 16 + NDIRECT + (MAXNBITS << (NPOSTFIX + 1));
}
__device__ __noinline__ static void BrotliInitDistanceParams(BrotliDistanceParams* d, u32 npostfix, u32 ndirect) {
    d->distance_postfix_bits = npostfix;
    d->num_direct_distance_codes = ndirect;
    d->alphabet_size = BROTLI_DISTANCE_ALPHABET_SIZE(npostfix, ndirect, BROTLI_MAX_DISTANCE_BITS);
    d->max_distance = ndirect + (1u << (BROTLI_MAX_DISTANCE_BITS + npostfix + 2)) - (1u << (npostfix + 2));
}
__device__ __noinline__ static bool ComputeDistanceCost(const Command* cmds, u64 num_commands, const BrotliDistanceParams& orig,
                                           const BrotliDistanceParams& np, HistogramDistance* histo, double* cost) {
    bool equal_params = orig.distance_postfix_bits == np.distance_postfix_bits &&
                        orig.num_direct_distance_codes == np.num_direct_distance_codes;
    u16 dist_prefix = 0;
    u32 dist_extra = 0;
    double extra_bits = 0.0;
    HistogramClear(histo);
    for (u64 i = 0; i < num_commands; i++) {
        const Command& cmd = cmds[i];
        if (cmd.copy_len() != 0 && cmd.cmd_prefix_ >= 128) {
            if (equal_params) {
                dist_prefix = cmd.dist_prefix_;
            } else {
                u32 distance = CommandRestoreDistanceCode(&cmd, orig);
                if (distance > (u32)np.max_distance) return false;
                PrefixEncodeCopyDistance(distance, np.num_direct_distance_codes, np.distance_postfix_bits, &dist_prefix,
                                         &dist_extra);
            }
            HistogramAddItem(histo, dist_prefix & 0x3ff);
            extra_bits += (double)(dist_prefix >> 10);
        }
    }
    *cost = (double)BrotliPopulationCost(histo) + extra_bits;
    return true;
}

struct MetaBlockSplit {
    BlockSplit literal_split, command_split, distance_split;
    u32* literal_context_map;
    u64 literal_context_map_size;
    u32* distance_context_map;
    u64 distance_context_map_size;
    HistogramLiteral* literal_histograms;
    u64 literal_histograms_size;
    HistogramCommand* command_histograms;
    u64 command_histograms_size;
    HistogramDistance* distance_histograms;
    u64 distance_histograms_size;
};

__device__ __noinline__ static void AllocSplit(Arena& ar, BlockSplit* s, u64 n) {
    s->num_types = 0;
    s->num_blocks = 0;
    s->types = ar.alloc<u8>(n + 1);
    s->lengths = ar.alloc<u32>(n + 1);
}

// try_build_meta_block: params->dist may change (the distance parameter search).
__device__ __noinline__ static void BuildMetaBlock(Arena& ar, const u8* rb, u64 pos, u64 mask, EncParams* params, u8 prev_byte,
                                      u8 prev_byte2, Command* cmds, u64 num_commands, u32 literal_context_mode,
                                      MetaBlockSplit* mb) {
    const u64 kMaxNumberOfHistograms = 256;
    u32 ndirect_msb = 0;
    bool check_orig = true;
    {
        HistogramDistance* histo = ar.alloc<HistogramDistance>(1);
        double best_dist_cost = 1e99;
        BrotliDistanceParams orig = params->dist, np = params->dist;
        for (u32 npostfix = 0; npostfix < BROTLI_MAX_NPOSTFIX + 1; npostfix++) {
            while (ndirect_msb < 16) {
                u32 ndirect = ndirect_msb << npostfix;
                double dist_cost = 0.0;
                BrotliInitDistanceParams(&np, npostfix, ndirect);
                if (npostfix == orig.distance_postfix_bits && ndirect == orig.num_direct_distance_codes) check_orig = false;
                bool skip = !ComputeDistanceCost(cmds, num_commands, orig, np, histo, &dist_cost);
                if (skip || dist_cost > best_dist_cost) break;
                best_dist_cost = dist_cost;
                params->dist = np;
                ndirect_msb++;
            }
            ndirect_msb = ndirect_msb > 0 ? ndirect_msb - 1 : 0;
            ndirect_msb /= 2;
        }
        if (check_orig) {
            double dist_cost = 0.0;
            ComputeDistanceCost(cmds, num_commands, orig, orig, histo, &dist_cost);
            if (dist_cost < best_dist_cost) params->dist = orig;
        }
        // RecomputeDistancePrefixes (metablock.rs)
        if (!(orig.distance_postfix_bits == params->dist.distance_postfix_bits &&
              orig.num_direct_distance_codes == params->dist.num_direct_distance_codes)) {
            for (u64 i = 0; i < num_commands; i++) {
                Command* cmd = &cmds[i];
                if (cmd->copy_len() != 0 && cmd->cmd_prefix_ >= 128) {
                    u32 ret = CommandRestoreDistanceCode(cmd, orig);
                    PrefixEncodeCopyDistance(ret, params->dist.num_direct_distance_codes, params->dist.distance_postfix_bits,
                                             &cmd->dist_prefix_, &cmd->dist_extra_);
                }
            }
        }
    }
    u64 num_literals = 0;
    for (u64 i = 0; i < num_commands; i++) num_literals += cmds[i].insert_len_;
    AllocSplit(ar, &mb->literal_split, num_literals);
    AllocSplit(ar, &mb->command_split, num_commands);
    AllocSplit(ar, &mb->distance_split, num_commands);
    SplitBlock(ar, cmds, num_commands, rb, pos, mask, *params, &mb->literal_split, &mb->command_split, &mb->distance_split);

    u64 literal_histograms_size = mb->literal_split.num_types * 64;
    HistogramLiteral* literal_histograms = ar.alloc<HistogramLiteral>(literal_histograms_size);
    ClearHistograms(literal_histograms, literal_histograms_size);
    u64 distance_histograms_size = mb->distance_split.num_types << 2;
    HistogramDistance* distance_histograms = ar.alloc<HistogramDistance>(distance_histograms_size);
    ClearHistograms(distance_histograms, distance_histograms_size);
    // (the long-lived outputs are allocated after the temporaries are released, below)
    HistogramCommand* command_histograms_tmp = ar.alloc<HistogramCommand>(mb->command_split.num_types);
    ClearHistograms(command_histograms_tmp, mb->command_split.num_types);
    BuildHistogramsWithContext(cmds, num_commands, &mb->literal_split, &mb->command_split, &mb->distance_split, rb, pos, mask,
                               prev_byte, prev_byte2, literal_context_mode, literal_histograms, command_histograms_tmp,
                               distance_histograms);
    // outputs live past this function: place them at the end of the arena region used so far
    mb->command_histograms_size = mb->command_split.num_types;
    mb->command_histograms = command_histograms_tmp;
    mb->literal_context_map_size = mb->literal_split.num_types << 6;
    mb->literal_context_map = ar.alloc<u32>(mb->literal_context_map_size);
    mb->literal_histograms_size = mb->literal_context_map_size;
    mb->literal_histograms = ar.alloc<HistogramLiteral>(mb->literal_histograms_size);
    ClusterHistograms(ar, literal_histograms, literal_histograms_size, kMaxNumberOfHistograms, mb->literal_histograms,
                      &mb->literal_histograms_size, mb->literal_context_map);
    mb->distance_context_map_size = mb->distance_split.num_types << 2;
    mb->distance_context_map = ar.alloc<u32>(mb->distance_context_map_size);
    mb->distance_histograms_size = mb->distance_context_map_size;
    mb->distance_histograms = ar.alloc<HistogramDistance>(mb->distance_histograms_size);
    ClusterHistograms(ar, distance_histograms, mb->distance_context_map_size, kMaxNumberOfHistograms, mb->distance_histograms,
                      &mb->distance_histograms_size, mb->distance_context_map);
}
