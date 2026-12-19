# Review: size-coding packers outside the web

What the native packers search and how they cost it, and what carries over to Manchego: Crinkler, Shrinkler, kkrunchy,
Squishy, oneKpaq, upkr, Ferris's C64 packer, and the optimal-parse LZ packers for 8-bit machines
(ZX0, salvador, LZSA, apultra/aPLib, Exomizer). Source read from GitHub clones (December 2026); the
write-ups where they exist. The experiments it proposes were run or closed in December 2026; [EXPERIMENTS.md](../EXPERIMENTS.md)
has the results. Research only: nothing here was built or
run.

## 1. Summary

- **No packer costs a changed input incrementally and exactly.** Crinkler's section reordering, the
  closest thing to our orders, recompresses the whole input for every try. What it does differently
  is cost the try with a *relaxed model*: the context models and weights fitted once and held fixed
  during the reorder, and an ideal hash table with no collisions. The models are fitted again after
  the reorder, and the real hash table is chosen last.
- **The transferable form of that for us is a cost model fitted once per epoch.** Two thirds of a
  quality-11 call is three Zopfli passes, and passes 2 and 3 only refit the cost model to the parse
  before. A walk could fit the model once (say at each mid-walk polish) and cost candidates with one
  pass from it. That is up to ~1.8× the candidates per second, *if* pages fitted to that encoder
  compress as well. It is the top experiment below.
- **Every serious LZ packer iterates parse ↔ costs and guards the iteration.** Exomizer stops when
  the size stops falling and keeps the best pass; Shrinkler keeps the best iteration and blends the
  new statistics 1:3 into the old. Brotli runs a fixed number of passes, keeps the last, and does not
  blend. "More passes no better" in EXPERIMENTS.md fits a parse that oscillates rather than converges.
- **Their parse costs come from the coder's own model; Brotli's don't.** upkr and Ferris's packer
  carry the adaptive state in every arrival; Shrinkler uses per-context counts. Brotli's Zopfli costs
  literals order-0 (one histogram for the whole input), though the stream codes them by the two bytes
  before. A context-aware literal cost is a small change to the vendored encoder.
- **More exhaustive parsing gains little; better costs gain more.** salvador is within 0.02% of
  ZX0's exact parse. Our Zopfli candidates 8 gave nothing either. Multiple arrivals (cbloom's LZA,
  upkr, apultra) are the one parse change worth a probe, for Brotli's distance cache.
- **Already ours, or tried:** fractional-bit costing, the heat report (ours goes further than
  Crinkler's), multi-start steepest descent (the polish), a beam of elite model sets (elites lost),
  persistent reuse between builds (rejected for repeatability), the final encoder-setting sweep.

## 2. Per packer

### Crinkler (Mentor/TBC and Blueberry/Loonies)

Links: [source](https://github.com/runestubbe/Crinkler) (`source/Compressor`,
`source/Crinkler/EmpiricalHunkSorter.cpp`), [manual](https://github.com/runestubbe/Crinkler/blob/master/doc/manual.txt),
xoofx's [Crinkler secrets](https://code4k.blogspot.com/2010/12/crinkler-secrets-4k-intro-executable.html) (2010),
[in4k wiki](https://in4k.github.io/wiki/crinkler).

**Coder.** A linker and context-mixing compressor in one. The models are sparse contexts over the 8
bytes before (a model is one mask byte), each a pair of 8-bit counters in a hash table without
collision handling. The models are mixed with weights 2^w. Code and data are separate parts, each
with its own models, and the counters are reset between them. A 1K mode (`/TINYHEADER`) has a
simpler model.

**Model search** (`ApproximateModels4k`, `OptimizeWeights`). The masks are visited once in
bit-reversed order (0x00, 0x80, 0x40, 0xC0, …), coarse contexts first. Each is added if the size
including its one-byte cost improves; after an add, every other model is tried for removal. The
weights are tuned by coordinate descent (±1 on one model's weight, cycling until a full round
improves nothing). `COMPMODE:VERYSLOW` keeps a beam of 3 model sets instead of 1 ("5–10× slower,
typically a few bytes better").

**How a model change is costed** (`CompressionState`, `CompressionStateEvaluator`). This is the
cheap exact cost. For the fixed input, every one of the 256 models is run once: for every bit, its
two counter values, packed as 16-bit floats in packages of 64 bits. Only packages the model has
seen before are stored. The evaluator keeps the weighted sums of every package. Changing one weight
adds the difference times that model's packages and recomputes those packages' bit costs: SSE, a
polynomial log2, the 4 lanes summed. So a weight or model change costs O(packages the model touches),
in parallel, exactly for the model. This works because the *input is fixed* and the model is a
linear mix of independent counters.

**Section reordering** (`EmpiricalHunkSorter::SortHunkList`, `/ORDERTRIES`). It starts from a
heuristic order: initialized before uninitialized, code before data, then by alignment and size,
ties by content (`HeuristicHunkSorter`). The search is first-improvement hill climbing: `srand(1)`,
then 1–2 random permutes per try. Each permute moves a run of 1–2 consecutive sections to another
place in the same part. Only a strictly smaller size is accepted, otherwise the old order is
restored. Trailing sections stay pinned. Each try relinks and costs the whole image with
`EvaluateSize4k`, which:
- keeps the models and weights of the initial estimate fixed (they are re-estimated once after the
  reorder, `EstimateModels(..., reestimate=true)`);
- costs with an *ideal* model: a hash table sized to the input (next power of two of 1.5× the
  bytes), which resolves every context exactly, so there are no collisions;
- runs the 8 bit positions of each part in parallel.

The real hash table is chosen last (`OptimizeHashsize`, `/HASHTRIES`): N table sizes, each the
previous prime pair below, all compressed in parallel with precomputed context hashes
(`ComputeHashBits`), and the smallest kept. The build prints "bytes lost to hashing", the gap
between the ideal and the real size. The 2.0 changelog: "Optimized section reordering. About 3-4x
speedup" and "Consistent size between model estimation and reordering". xoofx puts the reordering
at about 100 bytes and calls it the most time-consuming option. Hash tries save "a couple of bytes".

**Other mechanisms.**
- *1K mode* (`Evaluate1K`): one pass over the precomputed model counts costs every combination of
  boost factor and two base probabilities at once. The model set is a greedy bit flip, all flips in
  parallel, best taken.
- *Reuse files* (`/REUSE`): models, section order and hash size from the last build, kept only if
  smaller.
- *Transforms*: `/TRANSFORM:CALLS` (relative calls made absolute), and `/TRUNCATEFLOATS`, which
  rounds float constants (lossy, the author's choice).
- *The compression report*: bits per byte as colour over a disassembly, with labels.

**Relevance to Manchego.**
- *The fixed-model cost* is the main lesson. Crinkler doesn't make the cost of a reorder cheap by
  incremental computation. It makes it cheap by *not refitting the encoder* during the search, and
  refits afterwards. Our analogue is the Zopfli cost model: passes 2–3 of a quality-11 call refit it
  to the candidate's own parse (experiment 1).
- *The incremental weight evaluator* needs a fixed input, and our candidates change the input, so it
  doesn't transfer to page moves. It does transfer to encoder-side decisions over a fixed parse in
  our own encoder: block splits, context maps and clusters are sums of histogram costs, so changing
  one of them can be costed by updating the histograms it touches.
- *The hash table sized to the input* is the same lesson as our quality-9 screen, which failed
  because each call clears megabytes. Our quality-11 call also fills the 2^17-entry H10 bucket array
  (512 KB) on every call (`hash_to_binary_tree.rs`, `Prepare` and `try_new`), whatever the page size
  (experiment 4).
- *Their order search is weaker than ours* (strict hill climbing, no polish), but its move is a run
  of 1–2 consecutive sections. Ours relocate one item (experiment 8).

**Status.**
- Fractional-bit costing: done ("Costing in bits").
- Report: done, and more (`heat.rs`, the report).
- Reuse between builds: rejected ("Rejected without measuring: a persistent archive").
- Beam of model sets: the nearest of ours is the elite archive, which lost ("Elite archive").
- Final hash-size search: our analogue, the encoder setting swept on the finished page, found
  nothing ("Encoder settings swept on the finished page").
- Fixed-model costing, block relocations and float truncation: new.

### Shrinkler (Blueberry)

Links: [source](https://github.com/askeksa/Shrinkler) (`cruncher/Pack.h`, `LZParser.h`,
`CountingCoder.h`), [Pouet](https://www.pouet.net/prod.php?which=64851).

**Coder.** LZ with a repeated offset, every bit coded by an adaptive binary range coder with
contexts (literal bits by the byte so far and position parity, numbers by bit trees).

**Parse** (`LZParser`). A "local optimal parse": for each position it keeps the best edge *per
last offset* (a cuckoo hash keyed by offset), so the repeated offset's state is part of the DP state.
Edges are reference-counted and capped (`--references`, 100 000 by default); when full, the worst
root edge is dropped. `length_margin` also tries matches up to that much shorter than each reported
one. `skip_length` takes a very long match outright. Matches come from a suffix array.

**Iterations** (`packData`). Each iteration:
- parses with static costs from the previous iteration's symbol counts per context
  (`SizeMeasuringCoder`);
- encodes the result with the real adaptive coder for its exact size, and keeps the best iteration
  so far;
- counts the new parse's symbols and *blends* them into the old counts, `(3·old + new)/4`, before the
  next parse.

The default preset is 3 iterations.

**Relevance.** Brotli quality 11 has the same structure (passes with costs from the parse before),
without either guard: `BrotliCreateHqZopfliBackwardReferences` (`hq.rs`) runs exactly
`zopfli_passes`, uses the last pass, and rebuilds the costs from the last pass alone. The per-offset
edges are the multiple-arrivals idea (experiment 6).

**Status.** The blend and keep-best are new for our encoder. More passes (4, 8) were tried as they
are and gained nothing ("Brotli encoder: More Zopfli passes"). That is consistent with an undamped
iteration that oscillates, which nobody has checked (experiment 2).

### upkr (exoticorn)

Links: [source](https://github.com/exoticorn/upkr) (`src/parsing_packer.rs`, `src/heatmap.rs`).

**Coder.** Shrinkler's format, roughly, on rANS/rABS with adaptive bit contexts.

**Parse.** Forward arrivals: up to `max_arrivals` per position (0–128 by level). Each arrival carries
the full `CoderState`, so every arrival is costed *exactly* under the adaptive model along its own
path (`CostCounter` sums −log2 p). Arrivals are sorted by cost, distinct last offsets first, and
pruned by a cost window (`max_cost_delta` 16 bits, `max_offset_cost_delta` 0–8 bits). The candidates
per position are:
- the match finder's matches;
- the nearest earlier occurrences of the byte ("near matches");
- the arrival's own last offset, always.

A match of `greedy_size` or more ends the position's search. There are no iterations: the costs are
exact, so there is nothing to refit. The heat map spreads a literal's cost over the matches that
later copy it.

**Relevance.** It is the clearest case of parse costs that are the coder's own. Brotli's are
not: order-0 literals, and one histogram per alphabet for the whole metablock though the stream may
split blocks (experiment 3). Spreading a literal's cost over its copies is an idea for our heat map
as an author aid, not for moves (the heat credit failed, "Several moves per compression, credited by
heat").

**Status.** New (experiments 3 and 6).

### Ferris's C64 4K packer (Admiral P4kbar) and Squishy (Logicoma)

Links: [C64 4k intro packer deep dive](https://yupferris.github.io/blog/2020/08/31/c64-4k-intro-packer-deep-dive.html)
(2020). Squishy, Logicoma's 64K packer, has no public source; the [slides](https://docs.google.com/presentation/d/1R5rUtGlJdMhkZoLYLzVKF4iV__APYYpxRoowaX8_anQ)
came back as a PDF whose text the fetch could not read. What is here about Squishy comes from the blog
post only.

**Mechanism.**
- *Coder.* LZ packets coded bit by bit with adaptive rABS (8-bit probabilities, a 16-bit state).
- *Parse.* Forward arrivals after cbloom's LZA: up to 16 per position, each with a copy of the whole
  model state (~4.5 KB), so the costs are exact, at up to ~740 MB of memory.
- *Profiles.* 16 / 2 / 1 arrivals, the last two with greedy acceptance of long matches.
- *apv1* (the earlier packer) alternated optimal parse and encoding-table search, and converged in
  2–3 iterations.
- *Tuning.* The coder parameters (initial probabilities, adaptation rate, field widths) were tuned by
  brute force on intro data.
- *Squishy's second stage* (its own decompressor): an arithmetic coder with 12-bit probabilities,
  an initial prediction found by brute force.

**Relevance.** The same lessons as upkr. Brute-forcing coder parameters needs a decoder we choose,
and ours is fixed.

**Status.** Nothing new beyond experiments 3 and 6.

### kkrunchy (ryg/Farbrausch)

Links: [x86 code compression in kkrunchy](https://fgiesen.wordpress.com/2011/01/24/x86-code-compression-in-kkrunchy/) (2011),
[kkrunchy page](https://www.farbrausch.de/~fg/kkrunchy/) (not fetched).

**Mechanism.**
- *Coder.* Version 1 was LZ77 with an arithmetic coder; version 2 is PAQ7-style context mixing:
  about 9 normal and sparse models, a long-match model, an APM/SSE stage, small hash tables. The post
  does not describe a parser.
- *The x86 filter* is a reversible transform of the data, not a search. It disassembles the code
  and splits it into streams by field: opcodes with ModR/M, jump offsets, call offsets, displacements
  by base register. It makes relative call targets absolute (about 10% alone) and codes calls through
  a 255-entry cache of call targets (70–80% hits).
- *Gains.* All the preprocessing gives about 20%. ryg didn't reorder instructions: block boundaries
  aren't known, and it would change the program.

**Relevance.** Splitting into streams and making copies identical are what our consistent start and
page order do with spellings: repeated code comes out the same and similar text sits together. A
fixed decoder rules out a transform that needs an inverse.

**Status.**
- Consistent spellings: done ("A consistent start").
- Page order and shared preambles: open in FUTURE.md (Names, "More consistent spellings at the start").
- Nothing new.

### oneKpaq (TS/TDA)

Links: [source](https://github.com/temisu/oneKpaq) (`BlockCodec.cpp`, `StreamCodec.cpp`).

**Mechanism.**
- *Coder.* Context mixing in the Crinkler/PAQ style.
- *Precomputed probabilities.* For a block, the probabilities of every candidate model at every bit
  are computed once (`CalculateAllProbabilities`), so a model set is costed by summing over the
  precomputed map: the same fixed-input trick as Crinkler.
- *Model search* (`IterateModels`). Steepest descent: every neighbour (add a model at one of 7
  weights, change a weight, remove, swap a model) is costed in parallel and the best is taken, until
  none improves. It is multi-started from 7 seed weight patterns (and 4 random retries at the highest
  complexity).
- *Block splits.* In multi-block mode, every way of merging adjacent input blocks (2^(n−1)) is
  costed, with each distinct contiguous segment costed only once (a map keyed by start and length),
  and all 16 shifts are tried.
- *Cache file.* Stores the chosen header to skip the search on rebuild.

**Relevance.** Steepest descent over the whole neighbourhood in parallel is our polish. The
exhaustive segmentation with memoised segments is the right shape for metablock boundaries in our
own encoder: for a fixed parse, a segment's entropy-coded size is independent of the others except
the distance cache (experiment 5).

**Status.**
- Steepest descent: done (the polish).
- Cache file: rejected (persistent archive).
- Segment DP: new.

### ZX0 and salvador (Einar Saukas; Emmanuel Marty)

Links: [ZX0](https://github.com/einar-saukas/ZX0) (`src/optimize.c`), [salvador](https://github.com/emmanuel-marty/salvador).

**Mechanism.** ZX0's format has static codes (Elias gamma, one repeated offset), and `optimize()`
is an *exact* optimal parse over the state (position, last offset). For every position and every
offset up to the window, it keeps the best block ending in a literal run and the best ending in a
match. That is O(n · window), affordable because the inputs are small. salvador produces the same
format with forward arrivals and a suffix-array match finder, "within 0.02% on average" of ZX0's
output and orders of magnitude faster. It then runs `salvador_reduce_commands`, a peephole pass:
merge matches, turn a match plus a one-byte repeat match into literals when that is no bigger. The
pass is repeated until nothing changes (at most 20).

**Relevance.** It measures what an exact parse is worth over a good approximate one: almost
nothing. Brotli's Zopfli is already a near-exact shortest path. What it gets wrong is its cost model
(above), not the search over parses. Our "Zopfli candidates 8" found the same.

**Status.** The parse breadth was tried ("Zopfli candidates 8"). The reduce pass is new, low
(experiment 7).

### LZSA and apultra/aPLib (Emmanuel Marty)

Links: [LZSA](https://github.com/emmanuel-marty/lzsa), [apultra](https://github.com/emmanuel-marty/apultra)
(`src/shrink.c`).

**Mechanism** (apultra's).
- *Arrivals.* Forward arrivals per position (`NARRIVALS_PER_POSITION_SMALL` or `_MAX`), each with
  its repeated offset and whether it follows a literal, which the aPLib format's costs depend on.
- *Forward rep insertion.* `apultra_insert_forward_match` looks ahead for places where an arrival's
  repeated offset will match and inserts those matches as candidates there. The match finder
  wouldn't report them, since a nearer occurrence exists.
- *Extra short matches.* 2- and 3-byte matches are supplemented from a byte-pair chain.
- *Reduce.* After the parse, `apultra_reduce_commands`, repeated until nothing changes (at most 20).

LZSA's v2 parser is the same design.

**Relevance.** Forward rep insertion is the part Brotli lacks most. Brotli's Zopfli probes the
16-entry distance cache at every position (the vendored `ProbeDistanceCache`), but only for the
distance caches of the 5 start candidates, each a single best path. So a copy at an older distance,
which would become cheap if an earlier choice put it in the cache, is never considered.

**Status.** New, inside experiment 6.

### Exomizer (Magnus Lind)

Links: [source mirror](https://github.com/bitshifters/exomizer) (`exomizer2/src/exo_helper.c`
`do_compress`, `optimal.c`), [official wiki](https://bitbucket.org/magli143/exomizer/wiki).

**Mechanism.** Alternating optimisation:
1. Optimise the encoding tables (the bit widths of the length and offset buckets, an exact DP in
   `optimal.c`): from all candidate matches on the first pass, from the chosen parse after that.
2. Run the optimal parse under those tables.
3. Repeat until the size stops falling or the exported table string is unchanged, and keep the best
   parse.

`-p` caps the passes (default 65535, so in practice it runs to the fixed point). `-e` imports a
table to skip the search.

**Relevance.** The same lesson as Shrinkler: iterate to a fixed point and keep the best. In our
terms, the "tables" are Brotli's Huffman codes, which the writer derives from the parse; the Zopfli
passes are the alternation.

**Status.** As Shrinkler (experiment 2).

### Not reviewed in depth

- **nrv2b** (UCL, Oberhumer) and **aPLib's** own packer: the formats are covered by apultra and
  salvador's parsers; their reference packers are greedy or lazy with a bounded optimum. Not read.
- **Packfire** (Rebels and Neural, Atari ST): [Pouet](https://www.pouet.net/prod.php?which=15278).
  LZMA-based with a "tiny" mode. No source or write-up found.
- **"Cold"**: no Windows 4K packer of that name could be identified on Pouet or by search. Left out
  rather than guessed.

## 3. Proposed experiments, by expected bytes or speed per hour of work

All are for when the CPU is free. The noise rule of FUTURE.md applies: a total under ~10 bytes over
27 builds is no effect, and a resumed result under ~20 bytes needs a second measurement.

### 1. A cost model fitted once per epoch (Crinkler's fixed models)

**Hypothesis.** Passes 2–3 of a quality-11 call refit the Zopfli cost model to the candidate's own
parse. A candidate differs from the walk's state by one move, so a model fitted to that state (from
its 3-pass commands, `set_from_commands`) is nearly the candidate's converged model. One pass from it
costs the candidate almost as well. Two thirds of a call is Zopfli, three passes of about a third
each, so one pass is ~0.55 of a call: up to ~1.8× the steps per second.

**The encoder must stay a function of the page.** The model must not be the parent's own, which
would make the cost depend on the path and break the cost cache and the rebuild. So the model is
fixed per walk per epoch:
- fitted to the walk's best at each mid-walk polish (Crinkler re-estimates after the reorder);
- in the cache key with the page;
- stored with the walk, so the rebuild gives the same file.

The written file then tries this encoder's stream as well as the stock ones, which is valid for any
decoder.

**How to test.**
1. *Offline probe* (minutes of CPU). On the polish benchmark's 50k and 200k checkpoints:
   - fit the model to each walk's best and cost 2000 random moves both ways;
   - report the mean size difference, the rank correlation and the time per call.
2. *If the probe passes,* fresh 20k-step builds over the nine examples and three seeds *at equal
   time* against today's encoder.
3. *A variant:* two passes from the fixed model (~1.3×).

**Vendor work.** `BrotliCreateHqZopfliBackwardReferences` takes an optional starting
`ZopfliCostModel` and a pass count. About a day with the search side.

**Expected.** At 20k steps the walks still gain ~6–8 bytes per doubling (EXPERIMENTS.md, "Depth
beats breadth"). 1.8× steps at equal time is worth roughly 5–7 bytes per build, ~100–150 over 27
builds, if the fixed-model encoder is no worse.

**Falsified if** the probe shows the one-pass size more than ~0.2% above three passes on the states
themselves, or a rank correlation under ~0.95; or if the fresh builds are not smaller at equal time.
Passes 3 against 2 were worth 45 bytes over ten examples (BROTLI.md), so the encoder's strength
matters and this can lose.

### 2. A guarded pass iteration: keep the best pass, blend the costs (Shrinkler, Exomizer)

**Hypothesis.** Brotli's passes don't converge on our pages: each pass's costs come only from the
pass before, and the last pass is kept even if bigger. Blending the counts (Shrinkler's 3:1) or
keeping the best pass by its model cost would make passes 3+ pay.

**How to test.**
1. *Offline probe* (seconds). On the 27 final pages and a few hundred random edits of each, the real
   stream size after each pass count 1–8. Count the pages where the size is not monotone in the
   passes, and by how much the best pass beats the last.
2. *If the probe shows oscillation,* a vendor flag for the blend (histograms kept between passes,
   mixed 3:1), then fresh 20k builds, nine examples × three seeds. Keeping the best by real size
   would need the metablock built per pass (~+30% per pass); by the Zopfli model's own path cost
   (`nodes[n].cost`) it is free but approximate.

**Cost.** Probe 1–2 hours; patch half a day.

**Expected.** Unknown; 0–10 bytes per build. **Falsified if** the sizes are monotone in the passes on
nearly all pages.

### 3. Context-aware literal costs in the Zopfli model (upkr, Shrinkler, LZMA)

**Hypothesis.** The stream codes a literal by the two bytes before it, through the context map and
clusters. Zopfli costs it by one order-0 histogram for the whole input (`set_from_commands`) or a
sliding-window estimate (`BrotliEstimateBitCostsForLiterals`). The parse therefore misjudges literal
runs against copies. A literal's context is fixed by the data, whatever the parse, so its cost is
still one number per position: the model's `literal_costs_` array can hold −log2 p(byte | its
context's cluster) without changing the DP. The clusters can come from the previous pass's commands,
in the context mode the encoder chooses (`heat.rs` already rebuilds these costs from a stream).

**How to test.**
1. `--no-search` builds of the nine examples (no seed noise) with and without.
2. If smaller, fresh 20k builds on three seeds.

**Cost.** A day.

**Expected.** Unknown. Literals are a large share of a 1–4 KB page's bits, so a better literal cost
could change many parse decisions. **Falsified if** the unsearched pages are not smaller.

### 4. Size the H10 hash to the page (Crinkler's tiny hash); byte-identical speed

**Hypothesis.** Every quality-11 call fills 2^17 H10 buckets (512 KB) and then touches a few thousand
of them. At 32 threads that is 16 MB of writes per round of calls, through the shared memory
bandwidth that sank the quality-9 screen. Clearing only the buckets the call used (a list of touched
indices, cleared after the call) gives the same streams.

**How to test.** Profile one build for the share of `Prepare` and `H10Buckets::try_new`. Then patch,
check byte-identity on the 1188-stream test of `vendor/brotli/MANCHEGO.md`, and time a 20k build of
two examples at 8 and 32 threads.

**Cost.** 2–3 hours. **Expected.** 1–5% per call, more at 32 threads if memory-bound. It also lowers the bar for reviving a small-table quality-9 screen (FUTURE.md).
**Falsified if** the fill is under 1% of a call at 32 threads.

### 5. Metablock boundaries at region boundaries (oneKpaq's segment search, Crinkler's parts)

**Hypothesis.** A new metablock (fresh Huffman codes) where the page changes language (HTML, script,
GLSL) may pay for its header on 4K pages: Crinkler gives code and data their own models, and resetting its counters between them gains 2–4% (xoofx).

**How to test.** Offline, on the 27 final pages: compress with a forced flush at each subset of the
region boundaries (a handful of boundaries, so every subset), quality 11 generic.

**Cost.** 1–2 hours. **Expected.** Probably nothing at 1–4 KB: the header costs tens of bytes, and
Brotli's block splitting already switches histograms within a metablock. **Falsified if** no subset
beats one metablock on any page; then drop the boundary part of FUTURE "Our own encoder".

### 6. Multiple arrivals per position in the Zopfli parse (cbloom LZA, upkr, apultra)

**Hypothesis.** Brotli keeps one best path per position, so the distance cache along it is whatever
that path left. Keeping 2–4 arrivals with different last distances, and inserting the copies their
caches would make cheap (apultra's forward rep insertion), finds parses that use the cache better.
cbloom measured 4 arrivals against 1 at ~2.7% on one file, with adaptive statistics.

**How to test.** A prototype parse in the vendored `hq.rs` behind a flag; the 27 final pages and the
unsearched pages, size and time; only then builds.

**Cost.** 2–4 days. **Expected.** Small (a fraction of a percent), since Brotli's costs are static
within a pass and the 5 start candidates already carry their own caches; ~N× the Zopfli time.
Ranked low unless experiment 1 frees time.

### 7. A peephole pass after the parse with the real code lengths (salvador, apultra, LZSA)

**Hypothesis.** Once the Huffman codes are built, some commands are mispriced: a short copy that
would be cheaper as literals under the real context-coded literal costs, or two copies that would be
cheaper merged. Re-pricing each command under the real code lengths and repeating until nothing
changes shrinks the stream; the codes must then be rebuilt.

**How to test.** Offline on the 27 final pages.

**Cost.** 1–2 days. **Expected.** Small, overlapping with experiments 2 and 3. Do it only as part of
our own encoder.

### 8. Relocating runs of 2–3 items in the orders (Crinkler's permute)

**Hypothesis.** Crinkler's move takes a run of consecutive sections, which keeps an adjacent pair
together. Our relocations move one item.

**How to test.** Resumed from the 50k checkpoints for 20k steps, three seeds, the seven 4K examples,
as for the relocations.

**Cost.** 1–2 hours. **Expected.** Within the noise: single relocations gained half a byte per build
in the walks and nothing in the polish ("Relocations in the walks"; "Statement and name relocations
in the wide polish"). Most statement runs are pairs. Cheap enough to close.

### 9. Lossy float literals the author allows (Crinkler's `/TRUNCATEFLOATS`)

**Hypothesis.** Many shader constants (`.5773`, `1.618034`) tolerate fewer digits. An annotation
giving a literal a tolerance would let the search choose among its shorter spellings, as choices.
This is a new kind of spelling, which is where the remaining gains are.

**How to test.** A hand trial on one 4K example: shorten the constants by hand, then a `--no-search`
build and fresh 20k builds.

**Cost.** Annotation and move half a day, after the hand trial. **Expected.** Depends on the intro;
only bytes the author chooses to give up. Lossy by design, so opt-in only.

## 4. Lines for REFERENCES.md

Under "Earlier packers":

- Stubbe, R. L. H. (Mentor) & Christensen, A. S. (Blueberry). [Crinkler](https://github.com/runestubbe/Crinkler).
  The Windows 1K/4K linker and context-mixing compressor. Its section reordering costs every try
  with the models held fixed and an ideal hash table, refits them afterwards, and picks the real
  hash table last: the model for costing with a fixed encoder.
- Christensen, A. S. (Blueberry). [Shrinkler](https://github.com/askeksa/Shrinkler). Amiga LZ with
  adaptive range coding; its parse iterations keep the best and blend new counts 1:3 into the old,
  the guard Brotli's Zopfli passes lack.
- Lind, M. [Exomizer](https://bitbucket.org/magli143/exomizer/wiki). Alternates optimal parse and
  encoding-table optimisation until the size stops falling, keeping the best.
- Saukas, E. [ZX0](https://github.com/einar-saukas/ZX0), and Marty, E. [salvador](https://github.com/emmanuel-marty/salvador).
  An exact optimal parse over (position, last offset), and a fast parser within 0.02% of it: an
  exact parse adds almost nothing over a good one.
- Marty, E. [apultra](https://github.com/emmanuel-marty/apultra) and [LZSA](https://github.com/emmanuel-marty/lzsa).
  Forward arrivals with repeated-offset matches inserted ahead, and a peephole pass repeated to a
  fixed point.
- exoticorn. [upkr](https://github.com/exoticorn/upkr). LZ with rANS whose parse arrivals carry the
  adaptive coder's state, so the parse's costs are the coder's own.
- Taylor, J. (ferris) (2020). [C64 4k intro packer deep dive](https://yupferris.github.io/blog/2020/08/31/c64-4k-intro-packer-deep-dive.html).
  Forward arrivals with exact adaptive costs, and coder parameters tuned by brute force; notes on Squishy.
- Suutari, T. (TS/TDA). [oneKpaq](https://github.com/temisu/oneKpaq). Context-mixing model search
  by steepest descent over precomputed per-bit probabilities, and an exhaustive block segmentation
  with memoised segments.
- Giesen, F. (ryg) (2011). [x86 code compression in kkrunchy](https://fgiesen.wordpress.com/2011/01/24/x86-code-compression-in-kkrunchy/).
  Split streams and reversible transforms that make repeats identical: the native form of our
  consistent spellings.
- Mutel, A. (xoofx) (2010). [Crinkler secrets, 4k intro executable compressor at its best](https://code4k.blogspot.com/2010/12/crinkler-secrets-4k-intro-executable.html).
  Crinkler's models, weights and model search explained, with sizes against PAQ8 and LZMA.

Under "Compression and the page":

- Bloom, C. (2015). [LZA new optimal parse](https://cbloomrants.blogspot.com/2015/01/01-23-15-lza-new-optimal-parse.html).
  Keeping N arrivals per position instead of one; the parse change worth a probe for Brotli's
  distance cache.
