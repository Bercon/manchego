# G1: a Brotli encoder on the GPU (experiment)

Can a GPU cost the search's candidate pages faster than the CPU? The search compresses thousands of
slightly different pages (4–15 KB raw, 1–4 KB compressed) per second with rust-brotli quality 11;
Brotli is 90–94% of its time, and 32 CPU threads take roughly 1–3 ms per call each. This crate is a
standalone prototype (not a dependency of manchego, its own `[workspace]` and lock file): an encoder
for a subset of Brotli, written twice, once in Rust (the reference) and once in WGSL (wgpu, Vulkan or
DX12, no CUDA), producing the same streams bit for bit.

## The Brotli subset

One stream, one metablock (RFC 7932):

- Stream header WBITS = 16 (one bit `0`), so distances up to 65520, pages under 64 KB.
- One last metablock: ISLAST, MNIBBLES = 4, MLEN − 1 in 16 bits.
- One block type for literals, commands and distances (no block splitting), NPOSTFIX = 0,
  NDIRECT = 0, literal context mode LSB6 but one literal tree (no context map, so no context
  modelling at first: the 2-byte context q11 uses is a later stage).
- Three prefix codes: literals (256), insert-and-copy (704), distances (64). Up to four used
  symbols: a simple code; else a complex code, code lengths run-length coded with 16/17 the way the
  C encoder does (`WriteHuffmanTreeRepetitions`), the code-length code limited to 5 bits, the
  symbol codes to 15 bits.
- Commands use the distance cache: the 16 short codes (last four distances, last and second-last
  ±1..3), the implicit "last distance" of insert-and-copy codes 0–127, and explicit codes 16+.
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
   the previous pass's histograms (−log2 of the frequency, fixed point), the first pass from the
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
- Stage C (if worth it), **one workgroup per page**: the DP relaxation is sequential over positions
  but its edges out of one position go to distinct targets, so a workgroup can relax them in
  parallel with a barrier per position; histograms and Huffman per page in shared memory.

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

(filled in as milestones land)
