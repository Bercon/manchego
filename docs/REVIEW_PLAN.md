# Review plan: the literature and our own findings

A plan for two reviews that need little CPU: what others have published or built that we haven't
read, and what our own measurements say once read together. Draft, December 2026.

**Done:** the reports and their synthesis, with the plan that follows from them, are in
[review/README.md](review/README.md). B2's timings and B3's re-measurements wait for a quiet machine.

## Where things stand

Read together, [EXPERIMENTS.md](EXPERIMENTS.md) says five things:

1. **The cost is exact or useless.** Every stand-in for a quality-11 call has failed: quality 9
   and 10 rank badly (0.24–0.62) and, under full load, cost as much as quality 11 (memory
   bandwidth); the heat credit predicts a move badly (0.24–0.51); heat-targeted and copy-linked
   moves cost as much per step as they save. Speed has to come from a cheaper *exact* cost, a
   surrogate that touches almost no memory, or more machines.
2. **The landscape is multi-funnel and the funnels don't mix.** Independent walks pay;
   recombination (path relinking, heat merges, elites) loses; kicks, restarts and two-move
   candidates lose on mature walks. Big steps take a walk out of its funnel and it doesn't come
   back.
3. **What pays is reaching the bottom of a funnel.** The consistent start (−136), the mid-walk
   polish (−192), costing in bits (−35) and the wide polish (−61 at 200k) all take the walk
   further down where it already is. Together the design is close to iterated local search with
   DLAS as the perturbation and the quick polish as the local search, or a variable neighbourhood
   search with the polish as its descent.
4. **Every neighbourhood we tried is exhausted at the end.** After the wide polish of a 200k walk
   no single, pair, group or relocation move improves. New gains need new *moves* (new spellings,
   bigger linked groups searched exhaustively) or a different encoder, not more of the same moves.
5. **The noise is large against what is left.** Two arms of 21 builds differ by up to ~12 bytes
   from the seed alone; most results of the second round of ten were inside that.

Several conclusions predate the bits cost, the consistent start, relocations and the mid-walk
polish, and were measured mostly on INCENDIUM: queue length, walks against length, DLAS history on
short builds, restarts, Zopfli settings, the 20k default. They may not hold for today's search.

## Part A: literature review

Each topic: what to read, the question it answers for us, and what would come out of it (an
experiment for FUTURE.md, a reason to drop one, or a reference). Ordered by expected value.

### A1. Packers and minifiers that search for compressibility (prior art closest to us)

Read the write-ups and source, not just the READMEs.

- **Crinkler** (Mentor & Blueberry): section/function reordering by search against its context
  model, its hash-size search, its "compression report" heat map. Question: what ordering and
  model-fitting search do they run, and how do they make each cost cheap?
- **Roadroller** (lifthrasiir): a JS packer that fits context-mixing parameters to one input by
  search. Question: its parameter search and the cost estimates it uses to avoid full encodes.
- **Shader Minifier** (Ctrl-Alt-Test), GLSL Shader Shrinker, Laturi, Squishy, kkrunchy,
  Cold, and js13k/js1k packers (RegPack, JSCrush, Packify, Terser's/UglifyJS's frequency-ordered
  name alphabet): renaming and spelling heuristics for compressibility. Question: any rule we lack
  (name alphabet by character frequency, context-aware naming), and whether any is exhaustive where
  we are random.
- **Closure Compiler** and Terser options aimed at gzip (aliasing, renaming for repetition).
- Demoscene forum threads and seminar talks on packing (pouet, Revision seminars, in4k).

Output: a table "technique / who does it / do we do it / tried?" appended to REFERENCES.md, and
FUTURE.md items for any gaps.

### A2. Ordering data for compression

The orders are a third of our moves; the start is chosen by simple sort rules.

- Lemire & Kaser, reordering rows for better compression (column stores), and the follow-ups.
- Pugh (1999) and Ernst et al. (1997) on compressing Java class files / wire code: reordering and
  splitting streams so LZ finds more.
- File ordering in archives (tar / 7-Zip's sort by type and name), similarity-based ordering for
  dedup, read reordering in genomic compressors, graph ordering for compression (Boldi & Vigna,
  layered label propagation).
- Shortest common superstring / TSP formulations of "put similar things near each other".

Question: better *starts* for the orders (a TSP over pairwise similarity of statements, functions
and shaders), which is the open "page order" and "shared preambles" items in FUTURE.md. Output: a
start heuristic to measure with `--no-search` builds.

### A3. Iterated local search, VNS and memetic algorithms

Our best change was turning walks into ILS. The literature on ILS and VNS has studied what we tune
by hand.

- Lourenço, Martin & Stützle, ILS: acceptance criteria between local optima (better, random walk,
  restart), perturbation strength. We tested kicks (perturbation) but not the acceptance criterion
  *between polished states*.
- Mladenović & Hansen (1997), Hansen et al. on VNS / VND / general VNS: neighbourhood order,
  when to return to the first neighbourhood.
- Memetic algorithms: Lamarckian vs Baldwinian local search, how often to apply local search
  (Krasnogor & Smith; Ishibuchi et al. on the balance of local and global search).
- Step counting hill climbing (Bykov & Petrovic 2016), a cheaper LAHC relative.

Questions: how many polishes per walk (FUTURE: "more mid-walk polishes"), polish the best or the
current state, accept a polished state only if better than the last one, and a schedule of
neighbourhoods (wide polish part way). Output: a short ranked list of ILS/VNS variants to run on
fresh 20k builds.

### A4. Allocating effort across independent runs

We have 8 walks and fixed lengths; pruning gave ~1 byte a build.

- Max k-armed bandit (Cicirello & Smith 2005; Streeter & Smith 2006): allocate trials to maximise
  the best single result, which is our objective.
- Successive halving and Hyperband (Jamieson & Talwalkar 2016; Li et al. 2017), and learning-curve
  extrapolation for early stopping.
- Go with the winners (Aldous & Vazirani 1994), population annealing.
- Run-time distributions and restart theory (Hoos & Stützle; Luby et al., already cited):
  heavy tails, optimal walk count for a time budget.

Question: given our own run-time data (the polish benchmark's checkpoints hold 8 walks × 8
checkpoints × 27 builds), what allocation would have maximised the final best? This can be
answered offline from existing checkpoints, without new builds. Output: a yes/no on "many walks
at first" with a number attached.

### A5. Optimal LZ parsing and the Brotli encoder

For "our own encoder" and any exact-but-cheaper cost.

- Alakuijala et al. (2018), *Brotli: a general-purpose data compressor*, ACM TOIS. Not in
  REFERENCES.md yet.
- Ferragina, Nitto & Venturini, bit-optimal LZ77 parsing; the zstd `btultra2` two-pass parse;
  LZMA's optimal parser; Charles Bloom's and Fabian Giesen's notes on optimal parsing with adaptive
  costs.
- Block splitting and context clustering (Brotli's splitter, entropy-coded segmentation, the
  `zopfli` block splitter).

Questions: how much of a quality-11 call is reusable across a one-move edit (the first Zopfli
pass's DP before the changed byte is identical only if its cost model is local; the later passes
use whole-stream statistics); what an exact incremental cost would save; whether an encoder that
iterates to a fixed point would find smaller streams *and* still be fittable by the search.
Output: a go/no-go on incremental DP, with the measured share of identical DP state.

### A6. Fast estimates of compressed size

Every surrogate so far failed on rank or on memory. Worth one targeted search for estimators that
allocate nothing:

- Entropy of new k-grams / copies against a fixed dictionary of the parent page; LZ78/LZ77 phrase
  counts; compression distance approximations (NCD literature); sketch-based compressibility.
- Multi-fidelity and surrogate-assisted optimisation (screen-then-verify) for the decision rule
  once a surrogate exists.

Question: is there any estimator with rank correlation above ~0.6 at under ~5% of a call and no
per-call allocation? If the literature has nothing, drop the "cheap cost" item from FUTURE.md.

### A7. More spellings: equality saturation and superoptimisation

The moves are exhausted; new spellings are the open way down.

- Willsey et al. (2021), egg / equality saturation; e-graph extraction with non-additive costs.
- STOKE (already cited) and code-golf superoptimisers.

Question: could an e-graph generate the alternatives the author writes by hand today (`x*x` vs
`sq(x)`, `a-b` vs `-b+a`, `mix` vs explicit forms), each one a choice in the state? Output: a
sketch of a pass that adds generated `#alternative`s, with a small hand test of a few rewrite
rules on one example.

### A8. Lower priority

- Gray-box optimisation, partition crossover, GOMEA: read only to close the item. Recombination and
  copy-linked moves both failed; unless the reading shows a variant that keeps a funnel intact,
  move "gray-box linkage" to EXPERIMENTS.md as "not pursued" with the reason.
- GPU LZ77 (nvcomp, CULZSS): only optimal-parse work matters to us; most GPU LZ is greedy.
- Adaptive operator selection (Fialho et al.): adaptive weights already lost; read for a reason it
  might work with credit per *improvement depth* rather than acceptance.

## Part B: review of our own work

### B1. Re-read the experiments as one dataset

- Collect every experiment's per-build numbers that still exist (benchmark outputs, logs) into one
  table: date, code version, examples, seeds, steps, result per build.
- Re-test the near-noise results with a paired test (sign test / Wilcoxon over builds), and
  estimate the seed noise per example from the existing checkpoints, so the "~10 bytes is no
  effect" rule becomes a per-example noise figure and a sample size for a given effect.
- Flag the results measured before the bits cost, the consistent start, relocations or the
  mid-walk polish, and on INCENDIUM alone: these are the candidates for re-measurement (B3).

### B2. Where the time goes in today's build

From existing logs where they have it, otherwise one profiled build of each example when the
benchmarks finish:

- Shares of a 20k and a 200k build: shader passes, consistent start, walks, mid-walk polishes,
  the walks' tail, the wide polish, the written file.
- Throughput against thread count (8/16/24/32): is quality 11 itself memory-bound at 32 threads,
  like quality 9 was? If SMT threads add little, fewer walks with more steps each may be free.
- Build-config wins to check (no search change, same streams): `target-cpu=native`, fat LTO with
  one codegen unit for release builds only, PGO on a quality-11 workload, a different allocator.
  The comment in Cargo.toml says thin LTO was the same speed; native CPU and PGO aren't recorded.

### B3. Re-measure the old conclusions on today's search

Cheap to queue once the CPU is free; listed here to decide which deserve it:

- Walks against length with mid-walk polishes (depth beat breadth before walks became ILS).
- Queue length 2/4/8 with the mid-walk polish.
- Zopfli passes and refining at today's 20k and 200k defaults (measured at 20k long ago).
- The 20k default itself: bytes per second of build time at 10k/20k/40k now that each quarter
  ends in a polish.
- highway_4k bigger at 20k than at 200k (open item in FUTURE.md).

### B4. Tidy FUTURE.md

- Move the dead items to EXPERIMENTS.md with their reasons (gray-box linkage if A8 agrees,
  restarts at long budgets, tuning by racing unless A4 says otherwise).
- Merge "a schedule over the steps", "more mid-walk polishes" and the A3 output into one ILS/VNS
  section.
- Re-rank the short-term plan by the outcomes of A and B.

## Order of work

While the benchmarks run (no timed work):

1. A1, A4 (offline from checkpoints), A3, B1. These most likely change what we do next.
2. A2, A5, A7.
3. A6, A8, B4.

When the CPU is free: B2's timings, then the B3 re-measurements and whatever A produced.

Each reading ends with one line in REFERENCES.md (what it is useful for here) and, where it
suggests a test, an item in FUTURE.md with the question it answers.
