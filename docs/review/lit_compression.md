# Literature review: the Brotli encoder, optimal parsing and cheap costs

What the literature and other encoders say about the quality-11 call that costs every candidate:
optimal LZ parsing with entropy costs, block splitting and context clustering, compression under
small edits, and cheap estimates of compressed size. December 2026. The experiments it proposes were run or closed in December 2026; [EXPERIMENTS.md](../EXPERIMENTS.md)
has the results. Research only: nothing here was run.

Which sources were read in full and which only from the abstract or the code is said with each.

## 1. Summary

- An exact incremental cost is a no-go with this encoder. After an edit at byte p only the match
  finder before about p−128 and the first Zopfli pass before about p−495 are the parent's; the
  later passes, the block split and the clustering use statistics of the whole page. At most about
  a fifth of a call is reusable on average: 1.1–1.2× at best, for a lot of engineering.
- Theory agrees: even the plain LZ77 phrase count of an edited string can't be kept up to date
  faster than about n^(2/3) per edit (Boneh, Golan & Kraus, SODA 2026); bit-optimal entropy-coded
  parsing is harder still.
- A same-streams speed-up is likely cheaper: every call writes about 1 MB just to set up the
  match finder's 512 KB bucket table (the pool zero-fills it, then the hasher fills it again) for a
  page of 4–15 KB. This is the memory-bandwidth problem that sank quality 9, in a smaller form.
- The encoder's parse costs literals with one order-0 histogram, while the stream codes them with
  64 contexts and clustered histograms; and it keeps the last pass, not the smallest. Both differ
  from Zopfli, LZMA and zstd practice and are the encoder changes most likely to give bytes.
- The block splitter samples with a fixed-seed generator over the whole symbol sequence, so any
  edit reshuffles its samples. Part of what the search "fits" may be this jitter. Measurable.
- rust-brotli runs 3 splitter iterations at quality 11 where Google's C encoder runs 10.
- Cheap estimators in the literature (sampling, phrase counts, NCD) are built to tell compressible
  data from incompressible within tens of percent; none aims at a few bits in 10 000. Drop the
  search for one, apart from one warm-started single pass, measured offline.

## 2. Sources

### 2.1 Brotli itself

**Alakuijala, J., Farruggia, A., Ferragina, P., Kliuchnikov, E., Obryk, R., Szabadka, Z. &
Vandevenne, L. (2018/2019). Brotli: a general-purpose data compressor. *ACM Transactions on
Information Systems* 37(1), article 4. doi:[10.1145/3231935](https://doi.org/10.1145/3231935);
[Google Research page](https://research.google/pubs/brotli-a-general-purpose-data-compressor/).**
- Access: abstract only. The ACM full text returned 403 and no open copy was found. Index entries
  tag it with "NP-completeness" and "Lempel-Ziv parsing", so it likely discusses the hardness of
  minimum-entropy parsing; unconfirmed.
- Mechanism (from the abstract): the first full description of the format, an analysis of the
  encoder's main algorithmic blocks, and a list of open algorithmic problems.
- Implication: worth reading in full (library or author copy) for the open-problems section and
  any measurement of the zopfli passes, splitter and clustering at quality 11.
- Status: new to REFERENCES.md.

**Alakuijala, J. & Szabadka, Z. (2016). RFC 7932, Brotli compressed data format.
[rfc-editor.org/rfc/rfc7932](https://www.rfc-editor.org/rfc/rfc7932).**
- Mechanism: a metablock carries up to 256 block types for each of literals, commands and
  distances, a literal context mode *per literal block type* (LSB6, MSB6, UTF8, signed), and
  literal and distance context maps.
- Implication: the encoder sets one context mode for every literal block type
  (`vendor/brotli/src/enc/metablock.rs:263`). A page that is HTML, GLSL and JavaScript could in
  principle use a different mode per block type. rust-brotli also has `BROTLI_FORCE_*_PRIOR` modes
  (`encode.rs:1481`) that force one mode for the whole stream.
- Status: already cited. "Literal context modelling off" was tried (EXPERIMENTS.md, Brotli
  encoder); forcing each prior and a mode per block type are new.

**Google brotli, C encoder, changes since rust-brotli's base.
[CHANGELOG.md](https://github.com/google/brotli/blob/master/CHANGELOG.md).**
- Evidence: 1.0.9 (2020) was a re-release; 1.1.0 (2023) and 1.2.0 (2025) list only "faster
  encoding", smaller stack frames, prepared dictionaries and static tables. The one 2023 speed
  commit found touches the hasher choice for qualities 5–9. Nothing changes quality 11's ratio.
- From the C source ([block_splitter_inc.h](https://github.com/google/brotli/blob/master/c/enc/block_splitter_inc.h)):
  `iters = quality < HQ_ZOPFLIFICATION_QUALITY ? 3 : 10`, so 10 `FindBlocks` iterations at
  quality 11. rust-brotli has `if params.quality <= 11 { 3 } else { 10 }`
  (`block_splitter.rs:753`): 3 at quality 11. The C hq parse runs 2 passes with an order-0
  literal histogram, as rust-brotli does ([backward_references_hq.c](https://github.com/google/brotli/blob/master/c/enc/backward_references_hq.c)).
- Implication: no upstream encoder gain to port. The iteration count may explain part of the 3% of
  pages where rust-brotli and C differ (BROTLI.md).
- Status: BROTLI.md says raised "splitter iterations" change no stream; whether that was this
  constant or `kIterMulForRefining` isn't recorded. Check (experiment E3).

**Alakuijala, J. & Vandevenne, L. (2013). Data compression using Zopfli; Zopfli source
([squeeze.c](https://github.com/google/zopfli/blob/master/src/zopfli/squeeze.c),
[deflate.c](https://github.com/google/zopfli/blob/master/src/zopfli/deflate.c)).**
- Access: source read.
- Mechanism: each iteration is a shortest path with costs from the previous iteration's
  statistics; each result's real block size is measured and **the best is kept**, not the last.
  When the size stops changing (after iteration 5) the statistics are randomised and later
  iterations blend the new statistics with half the previous ones. After optimal parsing it
  re-splits the LZ77 stream into blocks and keeps the new split only if smaller.
- Implication: Brotli's hq parse keeps the last pass without measuring it
  (`hq.rs:1622`). A keep-the-smallest-pass encoder can't be worse than the current one on any
  page, costs one metablock build per extra pass (about 12–19% of a call each), and changes
  streams. Randomised restarts of the statistics are a second idea of the same kind.
- Status: more passes (4, 8) were tried and gained nothing (EXPERIMENTS.md); keep-best and
  randomised statistics are new.

### 2.2 Optimal and bit-optimal LZ77 parsing with adaptive costs

**Ferragina, P., Nitto, I. & Venturini, R. (2013). On the bit-complexity of Lempel-Ziv
compression. *SIAM J. Computing* 42(4). [arXiv:0802.0835](https://arxiv.org/abs/0802.0835).**
- Access: abstract.
- Mechanism: bit-optimal parsing as a shortest path over the LZ77 graph for a fixed, known
  codeword-length function, in efficient time and optimal space; greedy can be worse by a
  non-constant factor.
- Implication: this is exactly what each Brotli Zopfli pass computes for its own fixed cost model.
  It doesn't cover costs that depend on the parse (Huffman codes built from it), which is
  Brotli's real problem.
- Status: already done in kind (the Zopfli passes).

**Farruggia, A., Ferragina, P., Frangioni, A. & Venturini, R. (2019). Bicriteria data
compression. *SIAM J. Computing* 48(5). [arXiv:1307.3872](https://arxiv.org/abs/1307.3872).**
- Access: abstract. Two of its authors are on the Brotli paper.
- Mechanism: shortest compressed file under a decompression-time budget, by Lagrangian
  relaxation over a parse graph.
- Implication: none for size alone; the time budget is irrelevant to an intro.
- Status: not applicable.

**Kosolobov, D. (2018). Relations between greedy and bit-optimal LZ77 encodings. *STACS 2018*.
[arXiv:1707.09789](https://arxiv.org/abs/1707.09789).**
- Access: abstract. Tight bounds on how far greedy can be from bit-optimal with variable-length
  phrase codes. Theory only; no implication for us beyond "the parse matters".
- Status: not applicable.

**Charles Bloom, optimal parsing posts: [LZ optimal parse with A* (2011)](https://cbloomrants.blogspot.com/2011/12/12-17-11-lz-optimal-parse-with-star.html),
[LZA new optimal parse (2015)](https://cbloomrants.blogspot.com/2015/01/01-23-15-lza-new-optimal-parse.html),
[LZ minmatchlen and parse (2012)](https://cbloomrants.blogspot.com/2012/09/09-11-12-lz-minmatchlen-and-parse.html).**
- Access: read the 2011 and 2015 posts.
- Mechanism: the truly optimal LZH parse is uncomputable; practical parsers go forward keeping
  the cheapest *arrivals* at each position (one, or the four cheapest so a costlier path that
  carries a useful repeat offset survives), flush every ~256 bytes and update statistics there.
  He also suggests seeding the parse with several representative code-length sets and keeping
  the best.
- Evidence: four arrivals against one: 1–10% smaller on structured binary data, 0.1% on enwik8.
- Implication: Brotli's Zopfli keeps one node per position but up to 5 start candidates
  (`zopfli_candidates`); 8 gained nothing (EXPERIMENTS.md). Several seed models and keeping the
  best is the same idea as Zopfli's keep-best, above.
- Status: candidates tried; seeding with several models new (folded into E5).

**zstd's optimal parser, `btultra`/`btultra2`
([zstd_opt.c](https://github.com/facebook/zstd/blob/dev/lib/compress/zstd_opt.c)).**
- Access: source read.
- Mechanism: prices are fixed-point integers (1/256 bit); statistics adapt *during* the parse
  (each committed sequence updates them) and carry from block to block; `btultra2` parses the
  first block twice, the first time only to collect statistics. Its own comment: about 0.5% on the
  first block for about twice the time.
- Implication: two points. (1) A causal model (costs at i from the parse of the bytes before i)
  makes the parse's prefix independent of the suffix, which is what an incremental cost needs;
  Brotli's global per-pass model is the opposite. (2) Integer prices make "the same path plus a
  constant" exactly comparable, which floating costs (`floatX` is f32 here,
  `vendor/brotli/src/enc/util.rs:10`) do not.
- Status: new; enters the analysis in section 3.

**LZMA's optimal parser, `GetOptimum` in [LzmaEnc.c](https://github.com/jljusten/LZMA-SDK/blob/master/C/LzmaEnc.c).**
- Access: source read.
- Mechanism: a forward pass over up to 4096 positions (`kNumOpts`) storing per node the price,
  coder state and four repeat distances, then a backward trace; prices are integers in 1/16 bit;
  distance prices are refreshed every 128 matches, align prices every 16, so costs adapt causally.
- Implication: same as zstd: causal, integer, windowed. A parse decided window by window could be
  re-run from the window containing the edit. Brotli's format, though, needs static prefix codes
  per block, so only the *parse's cost model* could be causal; the final size still depends on the
  whole histogram.
- Status: new.

**Parse-dependent entropy costs are hard.** Searches found hardness for close variants (optimal
LZ-End: Bannai, Funakoshi, Kurita, Nakashima, Seto & Uno, [CPM 2023](https://arxiv.org/abs/2302.02586);
zero-order entropy parsing with bounded phrases, [arXiv:1911.02889](https://arxiv.org/abs/1911.02889),
heuristic only). I couldn't confirm a published NP-hardness proof for minimum-entropy LZ77 with
Huffman-coded phrases; the Brotli paper may hold one. Implication: iterating a cost model
(Zopfli, Brotli, zstd) is the practice for a reason; there is no exact algorithm to adopt.

### 2.3 Block splitting and context clustering

**Brotli's splitter and clustering (`block_splitter.rs`, `cluster.rs`, `metablock.rs`).** Read.
- Mechanism: per symbol stream (literals, commands, distances), seed histograms at
  random-offset positions (`MyRand`, seed 7, `block_splitter.rs:128–160`), refine with
  `kIterMulForRefining·length/stride + refine_iterations` random samples (`:198`), then 3 rounds
  of a Viterbi-like `FindBlocks` with a fixed block-switch cost, then pairwise greedy merging of
  block histograms by `BrotliPopulationCost`, an estimate of a histogram's coded size
  (`cluster.rs:102`). Literal histograms per (block type × 64 contexts) are then clustered to at
  most 256 (`metablock.rs:303`). The distance code parameters are searched first (`:193`).
- Implication: (1) every input to the split is global, and the random sample positions are
  taken modulo the symbol count, so an edit that adds or removes one command moves every sample:
  the split, and so the cost, gets a pseudo-random component per candidate. (2) Merging is
  greedy on an estimated cost, so the context map is not optimal even for the parse it is given.
- Status: refine iterations already raised (1000); the sampling jitter is new (E6).

**Ferragina, P., Nitto, I. & Venturini, R. (2011). On optimally partitioning a text to improve
its compression. *Algorithmica* 61. [arXiv:0906.4692](https://arxiv.org/abs/0906.4692).**
- Access: abstract.
- Mechanism: a (1+ε)-optimal partition into independently compressed parts in near-linear time,
  for compressors bounded by k-th order entropy, by shortest path over a pruned DAG of candidate
  parts.
- Implication: an exact-cost DP over block boundaries is feasible at our sizes (a few thousand
  symbols, a handful of blocks); a few hundred thousand cost evaluations of a histogram each.
  Gains are bounded by what block switching costs on 4 KB pages, probably small.
- Status: new; part of the "own encoder" item in FUTURE.md.

**Forchhammer, S., Wu, X. & Andersen, J. D. (2004). Optimal context quantization in lossless
compression of image data sequences. *IEEE Trans. Image Processing* 13(4).
doi:[10.1109/TIP.2003.822613](https://doi.org/10.1109/TIP.2003.822613).**
- Access: abstract.
- Mechanism: the optimal mapping of contexts to conditioning states by dynamic programming, exact
  for binary alphabets; the optimum serves as a lower bound to judge heuristics.
- Implication: Brotli's context clustering is the same problem for 256-symbol alphabets, where
  there is no exact DP. On our pages (about 64 literal contexts × 1–4 block types, a few clusters)
  a local search with the *exact* stream cost (move one context to another cluster, re-cost the
  histograms and the context map) is cheap and doesn't need the parse.
- Status: new (E7).

### 2.4 Compression under small edits

**Boneh, I., Golan, S. & Kraus, M. (2026). The complexity of dynamic LZ77 is Θ̃(n^(2/3)).
*SODA 2026*. [arXiv:2502.12000](https://arxiv.org/abs/2502.12000).**
- Access: abstract.
- Mechanism and evidence: a structure keeps the LZ77 factorisation under substitutions, insertions
  and deletions in Õ(n^(2/3)) per edit; any O(n^(2/3−ε)) algorithm would refute SETH, even for
  substitutions only and even if only the *number* of phrases is kept.
- Implication: even greedy LZ77's phrase count can't be maintained cheaply under one edit. For
  pages of 10^4 bytes, n^(2/3) ≈ 460 with large constants, which is no faster than recomputing.
  Bit-optimal parsing with entropy codes is harder. No exact incremental algorithm exists to adopt.
- Status: new; closes "exact incremental cost" from the theory side.

**Akagi, T., Funakoshi, M. & Inenaga, S. (2023). Sensitivity of string compressors and
repetitiveness measures. *Information and Computation* (2023).
[arXiv:2107.08615](https://arxiv.org/abs/2107.08615).** Follow-ups:
[arXiv:2506.22778](https://arxiv.org/abs/2506.22778), [arXiv:2602.19649](https://arxiv.org/abs/2602.19649).
- Access: abstracts.
- Mechanism and evidence: one edit can at most double the number of LZ77 phrases (tight); k edits
  at most triple it.
- Implication: worst-case bounds, far looser than what our moves do (a few bits). They say the
  *size* is stable, not that the *parse* is: a stable size with a reshuffled parse is what we see
  (the heat credit failed because the parse around a move changes, EXPERIMENTS.md).
- Status: background only.

**Nishimoto, T., I, T., Inenaga, S., Bannai, H. & Takeda, M. (2016/2020). Dynamic index and LZ
factorization in compressed space. [arXiv:1605.09558](https://arxiv.org/abs/1605.09558).**
- Access: abstract. Dynamic compressed indexes (signature encodings) that support edits and LZ77
  factorisation. Useful for match finding over an edited text; our match finding is at most 18% of
  a call and rebuilt from scratch in microseconds per KB. Status: not applicable.

Delta encoders (VCDIFF, zstd `--patch-from`) and grammar recompression (Jeż) re-encode a new
version against an old one; they say nothing about re-costing an optimal parse. Not applicable.

### 2.5 Cheap estimates of compressed size and screening

**Harnik, D., Kat, R., Margalit, O., Sotnikov, D. & Traeger, A. (2013). To zip or not to zip:
effective resource usage for real-time compression. *FAST 2013*.
[usenix.org](https://www.usenix.org/conference/fast13/technical-sessions/presentation/harnik).**
- Access: abstract and a third-party summary. Samples up to about 2 KB per buffer and simple
  indicators against thresholds to decide whether zlib is worth running; saves up to 35% CPU while
  keeping savings within 2%.
- Implication: a yes/no filter at a granularity of percent. Our moves differ by bits in 10^4.
- Status: not applicable.

**Raskhodnikova, S., Ron, D., Rubinfeld, R. & Smith, A. (2013). Sublinear algorithms for
approximating string compressibility. *Algorithmica* 65(3). [arXiv:0706.1084](https://arxiv.org/abs/0706.1084).**
- Access: abstract. Approximating LZ77 compressibility in sublinear time is tied to estimating a
  distribution's support size; approximations are multiplicative. Status: not applicable for the
  same reason.

**Cilibrasi, R. & Vitányi, P. (2005). Clustering by compression. *IEEE Trans. Information
Theory* 51(4).** Normalised compression distance uses a real compressor; its approximations
trade exactness for speed at the level of whole-file similarity. Not a per-move estimator.

**Multi-fidelity and surrogate-assisted optimisation:** Forrester, A. I. J., Sóbester, A. &
Keane, A. J. (2007). Multi-fidelity optimization via surrogate modelling. *Proc. R. Soc. A* 463;
Jin, Y. (2011). Surrogate-assisted evolutionary computation: recent advances and future
challenges. *Swarm and Evolutionary Computation* 1(2).
- Mechanism: a cheap model screens, the expensive one verifies; worthwhile when the cheap model's
  cost ratio is small and its ranking good enough among the candidates that matter.
- Implication: our own screen (quality 9) had a usable rank correlation (0.49–0.62) and the right
  idea, and failed only on cost under load (EXPERIMENTS.md). The rule is simple: with a screen at
  cost c (fraction of a call) ranking N candidates, the step costs N·c + 1 calls; it pays only
  when the chance that the best of N improves rises faster than N·c + 1. At c = 0.3 and the
  measured correlations, N = 2–4 promised 1.3–1.6× in isolation; any new screen has to hold its
  cost ratio *at 32 threads*.
- Status: tried and failed with quality 9 (EXPERIMENTS.md); a warm-started single pass is new
  (E8).

### 2.6 Our own measurements read against the above

- Stronger settings of the same encoder give 0–2 bytes on searched pages and ~9 bytes a page on
  unsearched ones (best of 465 settings per page; BROTLI.md). Within the present family of
  heuristics there is almost no headroom, and the search fits the page to the encoder.
- More passes (4, 8) and more candidates (8) gain nothing: the parse converges in about three
  passes *for its order-0 literal model*. Iterating to a fixed point of the same model won't help;
  a different model might.
- Rank correlation of one quality-11 pass against the full call: 0.33–0.40 (EXPERIMENTS.md). That
  pass starts from the static model; a pass from the parent's final model is a different, untested
  estimator.

## 3. Incremental exact costing in our encoder

### What a quality-11 call does, and what each part depends on

One call on a page of n bytes (one metablock; the page is under the 64 KB window):

| Stage | Share of a call | Code | Depends on |
|---|---:|---|---|
| Literal cost estimate | small | `literal_cost.rs:49–176` | bytes within ±495 of each position (UTF-8 path, `window_half` at `:56`); a position term for the first 2000 bytes (`:168`); one global UTF-8 test (`is_mostly_utf8`) |
| Match finding (H10 binary tree) | ≤ 18% | `hq.rs:1508–1597`, `hash_to_binary_tree.rs:463–560` | inserting position j re-roots the tree and rewrites nodes of earlier positions, comparing up to 128 bytes ahead (`max_comp_len`, `:483`); reported match lengths run to the end of the match |
| Zopfli pass 1 | ≈ 22% (of the 66% for three passes) | `hq.rs:1622–1665`, model `:240`, DP `:1332` | static command and distance costs (`FastLog2`) and the local literal costs |
| Zopfli passes 2, 3 | ≈ 44% | model `hq.rs:1251–1330` | histograms of the *whole* previous pass's commands and literals; f32 costs |
| Distance parameters, block split, clustering | 12–19% | `metablock.rs:193–350`, `block_splitter.rs` | the whole command list; random sample positions modulo the symbol count |
| Bitstream, allocation | ≈ 2% | | everything |

### What is identical after an edit at byte p

Assume a substitution or insertion whose first changed byte is p (a move's changed bytes are
usually a few bytes in one place; the census in E2 measures this).

- **Literal costs:** identical for i < p − 495. Insertions or deletions also shift everything after
  p, and the "first 2000 bytes" term breaks the shift, so no reuse after p.
- **Match finder:** the tree updates for j < p − 128 are identical; the match *lists* for those j
  are identical except the longest match where it crosses p (shortened, distance unchanged). For
  the DP edges ending at or before p the lists are equivalent. To resume at p' = p − 128 one needs
  the tree as it was at p', which the parent's call has since overwritten: either a snapshot (the
  forest is 8n bytes, but the bucket table is 512 KB) or an undo log of every bucket and forest
  write (about n × tree depth entries).
- **Pass 1:** the DP nodes and the start-position queue for k ≤ p − 495 are identical (fixed model,
  local literal costs). After p everything is recomputed. A Viterbi path usually re-merges with the
  parent's some distance after the edit, but node costs differ by a non-constant amount in f32,
  so "the same decisions" can't be proven without computing them.
- **Passes 2 and 3:** the model is built from the whole previous pass. Any changed count changes
  `log2(sum)` and so every symbol's cost; every node cost after position 0 differs. Nothing is
  reusable bit for bit. The decisions before p are often the same, but checking that costs a full
  pass.
- **Metablock:** recomputed in full.

### Speed-up estimate

Assumptions: the edit position is uniform over the page; a page of n = 4 000–10 000 bytes; shares
as measured (match finding 18%, each of three passes 22%); restoring the parent's state is free.
The reusable share of a stage that is identical up to p − c is on average (1 − c/n)²/2.

| Stage | c | Reusable share (n = 4 000 / 10 000) | Saving of a call |
|---|---:|---:|---:|
| Match finding | 128 | 0.47 / 0.49 | 8.4% / 8.8% |
| Pass 1 | 495 | 0.38 / 0.45 | 8.4% / 9.9% |
| Literal costs | 495 | as pass 1 | < 1% |
| Passes 2–3, metablock | whole page | 0 | 0 |

Total: about 17–19% of a call, a speed-up of 1.20–1.23× at best. Restoring the hasher (a 512 KB
bucket table per parent, or an undo log) and keeping a parent's state per walk eat into it, and
at 32 threads the copies cost memory bandwidth, the resource that is already short. A realistic
figure is 1.1–1.15×, for one to two weeks of delicate vendor work that has to keep the streams
byte for byte. **No-go**, unless the census (E2) finds moves concentrated near the end of the page.

### An encoder built to be incremental

An encoder of our own could make the parse causal: costs at position i from the statistics of the
parse before i (zstd, LZMA), integer prices, windows of a few hundred bytes decided one after
another (Bloom's flushes). Then the parse before the window holding p is the parent's, and on
average half the parse (and half the match finding) is reused: about 1.5× on a call. The block
split and clustering stay global (12–19%). Unknowns: whether a causal model's parse is as small
as three global passes (zstd's two-pass gain of ~0.5% says global statistics are worth something),
and whether the search can then fit pages to it as well. That is a research project, not an
experiment; it should wait for E5 (whether any other parse model gives bytes at all).

### What an encoder iterating to a fixed point, or searching context maps, might gain

- **The same model, iterated:** nothing. Passes 4 and 8 and refining 3000 gained nothing, on
  searched or unsearched pages.
- **A better model:** the parse costs literals by one order-0 histogram (`hq.rs:1251–1330`) while
  the stream codes them by 64 contexts of the two previous bytes, clustered, per block type. Since
  a literal's context is the page's own two previous bytes, not the parse's, context-aware
  literal costs fit the DP unchanged: one cost per position, as now. Iterating parse → split and
  clustering → literal costs → parse converges to a parse fitted to the real coder. On 4 KB pages
  of code and HTML, literals are much of the stream; a guess is 0.3–1% on unsearched pages (12–40
  bytes on a 4K intro), of which the search keeps some part. No source measures it for Brotli.
- **Keeping the smallest pass** (Zopfli): never worse for a given page; likely a few bytes on some
  pages; costs one metablock build per pass.
- **Exhaustive or exact context maps:** the clustering merges greedily on an estimated cost. A
  local search with the exact cost might take a few bytes per page (0–10). The 465-setting sweep
  (2 bytes on searched pages) suggests small.
- **Caveat for all of them:** the search fits the page to whatever encoder costs it, so gains on
  unsearched pages are an upper bound, and the search has to run on the new encoder (every call
  slower by the extra metablock builds) for the gain to show.

## 4. Proposed experiments

Ranked by expected bytes or speed per hour of work. The untimed ones can run single-threaded while
the benchmarks run; the timed ones need the machine.

### Untimed (counts, sizes, rank correlations)

**E1. Count the memory each call writes.** (1 h)
- Hypothesis: a call on a 4–15 KB page writes about 1–2 MB: the pool zero-fills every buffer
  (`src/compress.rs:255`), the H10 bucket table (2¹⁷ × 4 bytes) is then filled again with the
  invalid position (`hash_to_binary_tree.rs:82`, `:180`), and the matches array (32n bytes),
  ZopfliNodes and the splitter's per-context histograms are zeroed too.
- Test: sum `len × size_of::<T>()` in `Pool::alloc_cell` per call on the nine final pages.
- Expected: ≥ 1 MB a call, most of it independent of the page size.
- Falsifier: under 200 KB a call; then E9 is not worth doing.

**E2. Census of identical encoder state after a move.** (4–6 h; decides whether an incremental cost is worth building)
- Hypothesis: as in section 3: literal costs and pass 1 identical up to p − 495, match lists up to
  p − 128, passes 2–3 differ from the start, the split and clustering differ.
- Test: a vendor feature that dumps the literal costs, match lists, nodes of each pass and the
  final commands; for 1 000 random moves on the 50k checkpoints (seed 0, nine examples), record p,
  the length change and the first differing index of each. Also record where the final *command
  lists* first differ, and how far after p the pass-3 path re-merges with the parent's.
- Expected: reusable share 15–20% of a call.
- Falsifier: more than 40% reusable (for example moves concentrated near the page's end): then
  build the prefix-reuse prototype (T3).

**E3. The splitter's iterations at quality 11.** (1 h)
- Hypothesis: rust-brotli's 3 `FindBlocks` rounds against C's 10 (`block_splitter.rs:753`)
  account for some of the 3% of pages where the two differ.
- Test: check what "splitter iterations" meant in the 465-setting sweep; if not this constant,
  compress the 27 final and the 9 unsearched pages with 10.
- Expected: 0–3 bytes a page, mostly 0.
- Falsifier: no stream changes (then record it next to the sweep).

**E4. Keep the smallest pass.** (2–3 h)
- Hypothesis: for some pages the stream from pass 1 or 2 is smaller than from pass 3.
- Test: for each pass's parse build the metablock and stream; record the sizes on the 27 final
  pages, the 9 unsearched pages, and 1 000 random-move candidates.
- Expected: pass 3 smallest on most pages, a few bytes on a minority.
- Falsifier: pass 3 always smallest; then drop keep-best.

**E5. Literal costs from the coder's own contexts.** (1 day)
- Hypothesis: the parse is fitted to an order-0 literal model the stream doesn't use; costing
  each literal by its context's clustered histogram (from the previous pass's metablock) gives
  smaller streams.
- Test: a vendor option: after pass k build the metablock, set per-position literal costs
  −log2 p(byte | cluster of its block type and context), with the same missing-symbol rule as
  `SetCost`; run the next pass. Compare `--no-search` sizes of the nine examples (deterministic, no
  seed noise) and the 27 final pages re-compressed, at 2 and 3 passes.
- Expected: 0.3–1% smaller on unsearched pages.
- Falsifier: under 0.2% on unsearched pages: the order-0 model is good enough; close the "own
  encoder" item for the parse.

**E6. How much of a move's cost is splitter noise.** (half a day)
- Hypothesis: the splitter's random samples depend on the symbol count, so a move's cost carries
  a pseudo-random part, and the search partly selects pages that sample luckily.
- Test: make the splitter's seed a parameter; compress the 27 final and 9 unsearched pages with 16
  seeds; compare the spread on searched against unsearched pages, and the rank of the default seed
  on searched pages.
- Expected: a spread of several bytes; the default seed near the best on searched pages and
  middling on unsearched.
- Falsifier: a spread under 1 byte; then the jitter is negligible. If confirmed, test an encoder
  that keeps the best of K seeds (K × the split's 3–5% plus clustering), and expect the search's
  "fit" to the encoder to shrink.

**E7. Exact local search on the context map.** (1 day)
- Hypothesis: greedy merging on estimated costs (`cluster.rs:102`) leaves bytes in the literal
  context map.
- Test: on the 27 final pages, from Brotli's map, move single contexts between clusters (and to a
  new cluster) while the exact stream size falls; also force each literal prior
  (`BROTLI_FORCE_*_PRIOR`).
- Expected: 0–10 bytes a page.
- Falsifier: under 2 bytes a page in total; then the clustering is not worth replacing.

**E8. A warm-started single pass as a screen.** (1 day)
- Hypothesis: one Zopfli pass with the parent's final-pass cost model, sized by the resulting
  histograms' Huffman lengths (no split, no clustering), ranks moves far better than a pass from
  the static model (0.33–0.40) or quality 9 (0.49–0.62), at about 40% of a call.
- Test: on the checkpoints of seed 0, 2 400 random moves each (the quality-9 screen's set), the
  rank correlation with the real cost.
- Expected: 0.6–0.8.
- Falsifier: under 0.6; then drop the cheap-cost item from FUTURE.md. Above 0.75, go to T2.

**E9 (no more estimators).** No more literature search for estimators: the ones found aim at percent, not
bits. Optionally, add the change in distinct 4-grams to E8's table for completeness (an hour); a
rank correlation under 0.4 is expected, like the heat credit.

### Timed (when the machine is free)

**T1. No redundant clearing.** (half a day, same streams)
- Hypothesis: from E1, the zero-fill of buffers the encoder fully writes, and the 512 KB bucket
  table, cost a measurable share of a call at 32 threads.
- Test: let the pool hand out the H10 bucket table unfilled (the hasher fills it), and reset only
  the buckets a call touched (a list of keys, at most n entries) instead of filling 2¹⁷; check the
  1188-stream comparison; time a call at 8, 16 and 32 threads on kornell_box and a 4K intro.
- Expected: 3–10% off a call on 1K intros, less on 4K ones.
- Falsifier: under 2% at 32 threads.

**T2. A warm-pass screen in the walks.** Only if E8 ≥ 0.75 and T1 is in. N = 2–3, at equal time
from the 50k checkpoints. Expected: 1.2–1.4× the gain per second, or nothing if the screen's calls
contend for memory like quality 9's did.

**T3. Prefix reuse.** Only if E2 finds > 40% reusable. Expected ≤ 1.2×.

**T4. A new encoder in the search.** Whichever of E4, E5, E6 (best of K seeds) and E7 saves ≥ 0.5%
on unsearched pages: fresh 20k builds, three seeds, the nine examples, against today's encoder at
equal time. Expected: unknown; the search keeps part of an unsearched gain.

Order: E1 → T1 (speed, same streams); E2 (closes the incremental cost); E3, E4, E6 (an hour or two each, decide
the cheap encoder questions); E5 and E7 (a day each, the only routes to bytes from the encoder);
E8 last.

## 5. Lines for REFERENCES.md

Under "Compression and the page":

- Alakuijala, J., Farruggia, A., Ferragina, P., Kliuchnikov, E., Obryk, R., Szabadka, Z. &
  Vandevenne, L. (2019). Brotli: a general-purpose data compressor. *ACM Transactions on
  Information Systems* 37(1). doi:10.1145/3231935. The encoder's blocks and open problems (not yet
  read in full).
- Google. [brotli `block_splitter_inc.h`](https://github.com/google/brotli/blob/master/c/enc/block_splitter_inc.h).
  10 splitter rounds at quality 11 where rust-brotli runs 3.

New section "Parsing, splitting and editing":

- Ferragina, P., Nitto, I. & Venturini, R. (2013). On the bit-complexity of Lempel-Ziv
  compression. *SIAM Journal on Computing* 42(4). Bit-optimal parsing as a shortest path, what
  each Zopfli pass computes for its own costs.
- Ferragina, P., Nitto, I. & Venturini, R. (2011). On optimally partitioning a text to improve
  its compression. *Algorithmica* 61. Near-optimal block boundaries by shortest path.
- Forchhammer, S., Wu, X. & Andersen, J. D. (2004). Optimal context quantization in lossless
  compression of image data sequences. *IEEE Transactions on Image Processing* 13(4). Contexts to
  clusters, the problem Brotli's context map solves greedily.
- Bloom, C. (2015). [LZA new optimal parse](https://cbloomrants.blogspot.com/2015/01/01-23-15-lza-new-optimal-parse.html).
  Forward arrivals, flushes and statistics in a practical optimal parser.
- Facebook. [zstd `zstd_opt.c`](https://github.com/facebook/zstd/blob/dev/lib/compress/zstd_opt.c).
  Integer prices, statistics updated during the parse, `btultra2`'s statistics-only first pass.
- Pavlov, I. [LZMA SDK `LzmaEnc.c`](https://www.7-zip.org/sdk.html). A windowed optimal parse with
  causal integer prices.
- Boneh, I., Golan, S. & Kraus, M. (2026). The complexity of dynamic LZ77 is Θ̃(n^(2/3)).
  *SODA 2026*. arXiv:2502.12000. Why a one-move edit can't be re-costed exactly and cheaply.
- Akagi, T., Funakoshi, M. & Inenaga, S. (2023). Sensitivity of string compressors and
  repetitiveness measures. *Information and Computation* (2023). One edit at most doubles LZ77's
  phrases.

Under "Methods tried and dropped" (the quality-9 screen):

- Forrester, A. I. J., Sóbester, A. & Keane, A. J. (2007). Multi-fidelity optimization via
  surrogate modelling. *Proceedings of the Royal Society A* 463. Screening with a cheap cost.
- Harnik, D., Kat, R., Margalit, O., Sotnikov, D. & Traeger, A. (2013). To zip or not to zip:
  effective resource usage for real-time compression. *FAST 2013*. Compressibility estimates
  coarse enough to skip incompressible data, far from the bits a move changes.
