# G2: rust-brotli quality 11 on the GPU (plan)

G1 (README.md) built a subset encoder in WGSL: integer costs, one literal tree, no block splitting,
no dictionary. It was 10% bigger than q11 and ranked candidates badly (Spearman 0.19–0.68), so it is
no use to the search. G2 ports the encoder manchego actually runs, every stage, dictionary
included, so the GPU compresses **as well as** `compress::stream(page, mode, lgblock)` with the
default setting `p3_1000` (`Encoder::default()`: zopfli_passes 3, zopfli_candidates 5,
refine_iterations 1000, every experiment off).

## The goal: equal compression, not equal bytes

The GPU's streams need not be the CPU's. In GPU mode **every** compression is the GPU's: the
search, the polish and the written file. The search then fits the page to the GPU encoder's
decisions, just as it fits it to the CPU encoder's today (docs/BROTLI.md: the search, the polish
and the written file must use the same encoder). So:

- **Valid Brotli always.** Float costs only choose between valid encodings (which match, where a
  block splits, which histograms merge). The writer, Huffman codes and context maps are integer
  code. Every test stream is decoded by brotli-decompressor; any float→int conversion that feeds
  the format (block counts, lengths, depths) is clamped to its limits.
- **Equal compression on average.** On the corpus, the GPU's sizes have the same mean as q11's
  (within noise, target |mean difference| < 0.1%), and the GPU's sizes rank edits of one page like
  q11's (Spearman > 0.95). Rounding differences flip near-ties: noise of a few bytes either way, not
  a bias. Any *algorithmic* shortcut (a different match finder, a cheaper splitter) must pass the
  same check on its own.
- **Deterministic.** The same page gives the same bytes on every run on one GPU and driver: no
  float atomics, no reductions whose order depends on scheduling. The search needs this (a page's
  size must not change between two calls). Across GPUs or driver updates a page may compress to a
  few bytes more or less; a checkpoint resumed on another machine re-costs its pages.
- **The CPU path is unchanged.** Without GPU mode manchego is exactly what it is today.

What this buys over a bit-exact port:

1. **Parallel reductions in any fixed order.** Clustering's pair costs, the splitter's cost sums,
   the optimal parse's per-target minimum: warp reductions instead of one lane adding left to
   right. This is where most of phase 3's speed is.
2. **Hardware math:** `log2` (`MUFU.LG2`) instead of a 4 MB table of the CRT's `log2f`, fused
   multiply-add, fast division, f32 instead of f64 in literal costs and the distance-parameter
   search. Small gains: the time goes to memory latency, branches and serial dependencies.
3. **Freedom to restructure:** e.g. a parallel match finder instead of the sequential binary tree,
   as long as the size check passes.
4. **Simpler tests:** stage dumps compared with tolerances, and size statistics, instead of
   hunting the first differing bit.

## What has to be ported

The path a manchego call takes through `vendor/brotli` (rust-brotli 9.1.5, patched), and nothing
else: quality 11, lgwin 16, generic and font modes, lgblock 0 and 16–24 (the written file tries
them all), `use_dictionary` on, stride/prior/CDF detection off.

| # | Stage | Where (`vendor/brotli/src/enc/`) | Notes |
|---|---|---|---|
| 1 | Stream framing: WBITS 16, the empty metadata block that `stream` writes first (the bootstrap needs `0x0C`), input blocks of `1 << ComputeLgBlock` bytes (lgblock 0 → 16 at lgwin 16), metablock boundaries, the last empty block | `encode.rs` (`encode_data`, `WriteMetaBlockInternal`, `ComputeLgBlock`, ring buffer) | lgblock changes the streams through the input blocks: port the chunking exactly (integer code) |
| 2 | Match finding: H10, the binary-tree hasher (17-bit buckets, window 16), `BrotliFindAllMatchesH10` | `backward_references/hash_to_binary_tree.rs` | Sequential per page as written; a parallel replacement is a phase 3 option |
| 3 | Static dictionary matches: 122,784-byte dictionary, the word hash and its LUTs, the transform cut-offs | `static_dict.rs`, `static_dict_lut.rs`, `dictionary_hash.rs`, brotli-decompressor's dictionary | Read-only tables, uploaded once (~0.5 MB) |
| 4 | Literal costs: UTF-8 detection, the windowed histogram estimate | `literal_cost.rs` | f64 on the CPU; f32 on the GPU if the size check allows |
| 5 | The optimal parse: `ZopfliCostModel`, `StartPosQueue`, `UpdateNodes` with the distance-cache probe, 3 passes, 5 candidates, `ComputeShortestPathFromNodes`, `BrotliZopfliCreateCommands` | `backward_references/hq.rs` | Two thirds of a CPU call |
| 6 | Context mode: `ChooseContextMode` (UTF8 vs signed), font mode's NPOSTFIX 1 / NDIRECT 12 | `encode.rs` | |
| 7 | Distance parameters: the NPOSTFIX 0–3 × NDIRECT search | `metablock.rs` (`try_build_meta_block`, `ComputeDistanceCost`) | |
| 8 | Block splitting: literals, commands, distances; the seeded sampler (seed 7), 3 rounds, refine 1000 iterations, `FindBlocks`, `RemapBlockIds`, `BuildBlockHistograms` | `block_splitter.rs` | Iterative |
| 9 | Clustering: per block type 64 literal contexts, `BrotliHistogramCombine`, `BrotliHistogramBitCostDistance`, `BrotliHistogramRemap`, `BrotliHistogramReindex`, the context maps | `cluster.rs`, `histogram.rs`, `bit_cost.rs`, `metablock.rs` | |
| 10 | `BrotliOptimizeHistograms` (RLE-friendly counts), Huffman trees (depth-limited), canonical codes | `entropy_encode.rs` | Integer |
| 11 | Writing: `try_store_meta_block`, context maps (RLE + move-to-front), block switch codes, the complex/simple prefix code headers, commands and extra bits | `brotli_bit_stream.rs` | Integer |
| 12 | Fallbacks: `should_compress`, and the uncompressed metablock when the compressed one is bigger | `encode.rs` | |

Out of scope (never reached by manchego's calls): qualities below 10, `compress_fragment*`, H2–H9,
`prior_eval`, `find_stride`, `context_map_entropy`, `weights`, large windows, catable/appendable,
the experiments E1–E5 (`manchego_experiments.rs`) and the census/model hooks.

## Language: CUDA C++ (wgpu now possible, still second)

Without bit-exactness WGSL's float rules (2.5 ULP division, uncontrolled FMA fusion) no longer
block anything, so both are workable. The choice is about porting effort, tooling and reach:

| | CUDA C++ (nvcc, host in Rust via `cudarc`) | WGSL / wgpu |
|---|---|---|
| Porting ~12k lines of Rust with trees, queues, slices of structs | Pointers, structs, templates: close to line by line | Flat arrays and indices everywhere, as in G1; no pointers into storage in general |
| 64-bit ints, f64 | Native | Optional features (`SHADER_INT64`, `SHADER_F64`); not needed once f64 goes |
| Warp-level work (phase 3) | Shuffles, votes, cooperative groups, shared memory sized at launch | Subgroups (newer wgpu), fixed workgroup memory |
| Profiling and debugging | Nsight Compute / Systems, `printf`, compute-sanitizer | Little |
| Build and run | CUDA Toolkit to build (not installed here yet); ship PTX, users need only the driver | Nothing to install; G1's wgpu host code reused |
| Runs on | NVIDIA only | Any GPU (Vulkan, DX12, Metal) |

**Decision: CUDA C++** for G2. The port is large and stage 5 and phase 3 live or die by profiling;
CUDA makes both far easier, and the search machine has an RTX 5090. Portability is a later
question: if GPU mode proves worth it and other vendors matter, the kernels (by then a known
algorithm with known data layouts) can be ported to WGSL, which no longer needs to match anything
bit for bit. Built with normal optimisation (`-O3`, FMA allowed); `--use_fast_math` only if the
size check passes with it.

## How we know it works

1. **Stage dumps on the CPU.** `vendor/brotli/src/enc/manchego.rs` already records a census of a
   q11 call (literal costs, match lists, each pass's nodes and commands). Extend it to dump per
   call: literal costs, H10's matches per position, each Zopfli pass's commands, the distance
   params, the block splits, the context maps, the Huffman depths, the stream. `brotli_probe dump`
   writes them for a corpus.
2. **The same dumps from the GPU**, compared by a Rust test: integer stages (framing, matches,
   dictionary matches) exactly; float stages with a tolerance, and the *commands* of a pass
   reported as a share of positions that differ (a real bug shows as a large share, rounding as
   a handful of near-ties).
3. **Corpus:** `tests/snapshots` pages, the examples' unsearched and final pages, random single-byte
   and small edits of each (the G1 generator), tiny and degenerate inputs (empty, one byte, all one
   byte, 64 KB − 1, random bytes that trigger the uncompressed fallback), both modes, lgblock 0 and
   16–24.
4. **Acceptance:** every stream decodes; mean size within 0.1% of the CPU's; Spearman > 0.95
   against the CPU's sizes over the edits of each page; two runs give identical bytes.
5. **The real test:** searches of the examples in GPU mode end no bigger than CPU-mode searches at
   equal steps (several seeds; the search's noise is larger than the encoder's).

While a stage is being brought up, the GPU port can be compiled with exact float flags
(`-fmad=false -prec-div=true`) and the CRT `log2f` table, so its dump equals the CPU's exactly and
real bugs aren't hidden in rounding noise. The fast settings come after the stage is correct.

## Phases

### Phase 0: toolchain (days)

- Install the CUDA Toolkit 12.8 or newer (Blackwell `sm_120`; nvcc uses the MSVC host compiler from
  the VS Build Tools Rust already uses).
- New crate `experiments/gpu_brotli_q11` (own `[workspace]`, like G1): `build.rs` runs nvcc on
  `cuda/*.cu` into PTX; host code with `cudarc`; the corpus generator and the decoder test shared
  with G1.
- Exit: a trivial kernel round-trips a batch of pages; the debug build's exact float mode checked
  against the CPU on a few expressions.

### Phase 1: the port, one page per thread (weeks; the bulk of the work)

One thread owns a page and its arena. Port in the order the stream needs them, each checked by its
stage dump before the next:

1. Bit writer, framing, empty metadata block, uncompressed metablock, `encode_data` chunking by
   lgblock (stages 1, 12). Test: decodes; equal to the CPU's when both store uncompressed.
2. H10 hasher and `FindAllMatchesH10` (2). Test: match lists, exact.
3. Static dictionary lookups (3). Test: dictionary matches, exact.
4. Literal costs (4).
5. Zopfli: cost model, queue, nodes, 3 passes, commands (5).
6. Context mode, distance params (6, 7).
7. Block splitter (8).
8. Clustering, context maps, `BrotliOptimizeHistograms`, Huffman (9, 10).
9. Metablock store (11). Test: whole streams decode; then the corpus acceptance.

Arena per page, sized for 64 KB pages: H10 buckets 2^17 × 4 B and forest 2 × 2^16 × 4 B (1 MB),
Zopfli nodes (1 MB), commands, histograms (256 × 4 B × 64 contexts × block types: the largest
item in clustering), splitter scratch, output: about 3–4 MB a page, so ~6–8k pages in flight in
32 GB. Smaller pages get smaller arenas (sized per batch from the longest page, as in G1).

Exit: the corpus acceptance passes. Measure pages/s (expected slow: a whole q11 call runs serially
on one lane, and a GPU lane is far slower than a CPU core on branchy code).

### Phase 2: GPU mode in manchego (days)

- A batch API: pages in, sizes (and streams) out.
- A manchego feature `gpu` (off by default) and a project/command-line switch: in GPU mode every
  compression goes to the GPU (search, polish, the written file's 20 streams). The CPU encoder is
  not called.
- The search must hand the GPU thousands of candidates at once to keep it busy: the polish rounds
  and batched confirmations already cost many moves at once; the walks may need to batch steps
  across walks (one GPU batch per round of all walks).
- Acceptance test 5 (searches of the examples, GPU against CPU mode).

### Phase 3: speed (open-ended, after a go/no-go on phase 1's numbers)

Order by the CPU profile (Zopfli 2/3, matching ≤18%, clustering 9–16%, splitting 3%). Each change
re-runs the corpus acceptance:

1. **Zopfli on a warp per page:** G1's stages C/E showed the forward DP parallelises over the
   targets of a position; lanes take (start candidate × match) pairs, a warp min-reduction per
   target (fixed order, deterministic).
2. **Clustering:** pair costs as warp reductions over the 256 symbols.
3. **Block splitter:** per-symbol cost tables per block type in parallel.
4. **Match finding:** overlap H10 with other pages' stages (a stage per kernel, CUDA graphs), or
   replace it with a parallel finder (per-position search over a sorted suffix/hash index) if the
   size check holds.
5. Memory: u16 positions (pages < 64 KB), shared memory for the cost model tables, smaller arenas
   for more pages in flight.

## Risks

- **Speed.** G1's estimate puts a GPU q11 at 3–5x G1's work, ~6–15k pages/s, about what the 32 CPU
  threads already do (10–30k/s). Inexact floats make phase 3's parallel reductions possible, which
  is the best hope of a multiple; still unproven. Decide after phase 1.
- **Batch size.** The GPU only pays with thousands of pages per batch; the search's walks are
  sequential per walk. If phase 2 cannot batch enough, the GPU idles.
- **Bias, not noise.** A shortcut that is slightly worse on every page is invisible in one stream
  and costly over a search. The mean-size check on the corpus, and acceptance test 5, catch it.
- **Drift.** Later changes in `vendor/brotli` (new encoder experiments) are not on the GPU until
  ported; GPU mode runs the default setting only, and refuses others.

## Milestones

1. This plan.
2. Phase 0: toolchain, crate skeleton.
3. Stage dumps in vendor/brotli and `brotli_probe dump` (CPU only).
4. Phase 1 stages 1–4 (framing, matches, dictionary, literal costs).
5. Phase 1 stage 5 (Zopfli), then 6–9: the first complete streams.
6. Corpus acceptance; pages/s measured; go/no-go for phase 3.
7. Phase 2: GPU mode in manchego, the example searches against CPU mode.
8. Phase 3 by profile.
