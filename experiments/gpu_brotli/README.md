# G1: a Brotli encoder on the GPU (experiment)

Can a GPU cost the search's candidate pages faster than the CPU? The search compresses thousands of
slightly different pages (4â€“15 KB raw, 1â€“4 KB compressed) per second with rust-brotli quality 11;
Brotli is 90â€“94% of its time, and 32 CPU threads take roughly 1â€“3 ms per call each. This crate is a
standalone prototype (not a dependency of manchego, its own `[workspace]` and lock file): an encoder
for a subset of Brotli, written twice, once in Rust (the reference) and once in WGSL (wgpu, Vulkan or
DX12, no CUDA), producing the same streams bit for bit.

## The Brotli subset

One stream, one metablock (RFC 7932):

- Stream header WBITS = 16 (one bit `0`), so distances up to 65520, pages under 64 KB.
- One last metablock: ISLAST, MNIBBLES = 4, MLEN âˆ’ 1 in 16 bits.
- One block type for literals, commands and distances (no block splitting), NPOSTFIX = 0,
  NDIRECT = 0, literal context mode LSB6 but one literal tree (no context map, so no context
  modelling at first: the 2-byte context q11 uses is a later stage).
- Three prefix codes: literals (256), insert-and-copy (704), distances (64). Up to four used
  symbols: a simple code; else a complex code, code lengths run-length coded with 16/17 the way the
  C encoder does (`WriteHuffmanTreeRepetitions`), the code-length code limited to 5 bits, the
  symbol codes to 15 bits.
- Commands use the distance cache: the 16 short codes (last four distances, last and second-last
  Â±1..3), the implicit "last distance" of insert-and-copy codes 0â€“127, and explicit codes 16+.
- The last command may be insert-only (its copy length is never read).
- No static dictionary references (q11 uses them a little on these pages; a later stage).

## The parse

Integer (fixed-point) arithmetic only, so the GPU and the CPU take the same decisions:

1. **Match finding:** a hash chain over 4-byte hashes (15-bit head table, chain depth limit, the
   matches of increasing length nearest first, up to K per position, packed `len << 16 | dist`).
   The chain is built sequentially; the per-position search is independent per position.
2. **Greedy/lazy parse** (milestone 1): the longest match (or a cache match), one-step lazy check.
3. **Optimal parse** (the target): a Zopfli-like forward shortest path over positions. A node holds
   the cost (in 1/256 bit), the incoming edge, the literal run length and the distance cache along
   the best path. Edges: a literal; each cached distance (lengths 2+); each hash match (lengths from
   the previous match's length + 1, up to 64, plus the full length when longer). Costs come from
   the previous pass's histograms (âˆ’log2 of the frequency, fixed point), the first pass from the
   page's byte histogram and fixed command/distance guesses, like Brotli's Zopfli. A few passes.
4. **Emission:** histograms, depth-limited Huffman codes (two-queue Huffman over the symbols sorted
   by (count, symbol), counts floored at a doubling limit until the depth fits, like Brotli),
   canonical codes, then the bits. A cost-only mode computes the exact size without writing.

## GPU mapping

- Stage A, **one page per invocation**: the WGSL is a line-by-line transliteration of the Rust
  reference, each page with its own slices of large storage buffers (head table 128 KB, chain,
  matches, DP nodes, commands, Huffman scratch, output: about 1 MB for a 15 KB page). Simple and
  bit-exact by construction, but one lane per page: a GPU of 170 SMs needs tens of thousands of
  pages in flight to be busy, and each lane is far slower than a CPU core on branchy code.
- Stage B, **parallel match finding**: the match search runs one invocation per (page, position),
  which fills the GPU; the chain building, the parse and the emission stay one thread per page.
  Several dispatches per batch, which also keeps each dispatch short (no driver timeouts).
- Stage C, **one workgroup per page** (`parse_wg`): the DP is sequential over positions but the
  edges out of one position go to distinct targets, so lane `l % 32` owns target `i + l` and relaxes
  every candidate for it in the sequential order: the one-thread result exactly, two barriers per
  position. The path, histograms and costs between passes stay on one lane.
- Stage D, **the nodes in workgroup memory** (`parse_sh`): a 2048-node ring (targets are at most
  1024 ahead) and the cost tables in 44 KB of workgroup memory. Faster per position, but only a few
  workgroups fit per SM: 6x slower overall. Kept for the record.
- Stage E, **several pages per workgroup** (`parse_mp`, `LP` lanes per page, a pipeline override
  constant): the barriers are shared, more pages are in flight. 8 lanes per page is best. The batch
  is sorted by length on the host so that a workgroup's pages end together.

Memory: per page buffers are sized from the longest page in the batch; batches are split to stay
under the adapter's storage buffer limits.

## What is measured

`cargo run --release --bin bench`: a batch of N pages (the snapshot pages in `tests/snapshots` and
random single-byte or small edits of them):
- GPU pages/s, cost-only (exact sizes in bits, no stream) and with streams read back;
- the CPU reference's pages/s, one thread;
- rust-brotli q11 (vendor/brotli: generic mode, lgwin 16, Zopfli passes 3, candidates 5,
  refine 1000, as manchego sets it) pages/s on one thread, and its sizes;
- the prototype's total size against q11's.

Other CPU benchmarks run on this machine while this was written, so CPU timings are indicative.

## Milestones

1. This plan.
2. CPU reference encoder + round-trip tests with brotli-decompressor (snapshot pages, random edits).
3. GPU greedy: WGSL, the same streams as the CPU reference, decoded in tests.
4. GPU optimal parse.
5. Benchmark.

## Results

Every GPU mode gives the CPU reference's streams bit for bit (`tests/gpu.rs`: 211 pages, greedy and
optimal, decoded by brotli-decompressor; `tests/cpu.rs`: 311 pages and tiny inputs).

**Size:** the optimal parse is 9.6–10.6% bigger than rust-brotli q11 (greedy 11–12%): one literal
code without context modelling, no block splitting, no dictionary, simpler costs. On the snapshot
pages: 31242 bytes against q11's 28459 (`examples/sizes.rs`).

**Speed** (`cargo run --release --bin bench`, RTX 5090 over Vulkan, 16384 pages a batch, cost-only
/ with streams read back, including upload and read back):

| | mixed pages (7.1 KB avg) | edits of incendium (12.5 KB) |
|---|---:|---:|
| GPU optimal, one page per invocation | 19.6k / 16.1k | 18.2k / 14.3k |
| GPU optimal, split (match search per position) | 23.4k / 19.0k | 19.1k / 20.8k |
| GPU optimal, parse one workgroup per page | 40.6k / 30.1k | 18.4k / 17.7k |
| GPU optimal, parse 4 pages per workgroup | **52.9k / 39.6k** | **30.5k / 24.7k** |
| GPU greedy, best mode | 137k / 68k | 58k / 28k |
| CPU reference optimal, 1 thread* | 370 | 163 |
| rust-brotli q11, 1 thread* | 77 | 53 |

\* CPU timings are indicative only: other CPU benchmarks ran on this machine (32 threads busy),
so one thread here is 3–6x slower than unloaded (manchego measures q11 at 1–3 ms a call).

Where the GPU time goes (incendium edits, optimal, 4 pages per workgroup, stages timed apart):
chain 0.086 s, match search 0.014 s, parse 0.342 s, emit 0.013 s for 16384 pages. The parse is the
sequential part: ~2–4 µs per position per page, latency-bound (barriers, dependent global loads),
so throughput is pages in flight / per-page latency. Fewer pages in a batch run at the same
per-page latency: a batch must hold thousands of pages (~1 MB of arena each) to be worth it.

**Ranking:** the prototype's sizes rank random edits poorly against q11's (Spearman 0.19–0.68 for
the optimal parse over 150 edits of each larger page, `examples/rank.rs`), like the cheaper
rust-brotli settings did (0.36–0.88). Without context modelling and q11's exact costs, it is no
stand-in for q11 in the search, not even as a screen.

## What blocks, what remains

- **WGSL:** no 64-bit integers (costs are u32 in 1/256 bit, fine for pages under 64 KB), reserved
  words (`layout`, `from`, `pass`, `active`), storage bindings limited to 2 GB (batches split into
  chunks, each with its own arena, dispatched together; at most 20 GB of arenas at once). No
  dispatch came near the Windows GPU timeout (the longest ~0.6 s).
- **Not done:** context modelling (2-byte literal contexts, context maps, clustering), block
  splitting, the static dictionary, q11's start-position queue and float costs. Each adds work per
  page that is sequential or needs histograms per block; clustering and splitting are iterative.
- **Faster:** the chain build is sequential per page (0.04–0.09 s per batch; a parallel build by
  sorting hashes would remove it); the parse could keep its cost tables in workgroup memory without
  the ring; a page per subgroup with subgroup operations instead of workgroup barriers.

## Judgement

The GPU runs this subset encoder's optimal parse at ~30–50k pages/s, roughly 100–200 loaded CPU
threads of the same algorithm, or (unloaded) maybe 50–80. A q11-equivalent would do several times
the work: context modelling and its clustering, block splitting, a costlier Zopfli; and it would
not be bit-exact with rust-brotli (q11 uses floating-point costs), so the written file would still
need q11 on the CPU. Estimated at 3–5x slower than this prototype, a GPU q11 lands around 6–15k
pages/s, about what the 32 CPU threads already do (10–30k pages/s at 1–3 ms a call), after months
of work, and only for batches of thousands of candidates. Not worth pursuing for the search; more
CPU (other machines) remains the cheaper route.
