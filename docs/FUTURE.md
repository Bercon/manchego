# Future work

Ideas not tried yet, or tried only partly. What was tried and didn't pan out is in
[EXPERIMENTS.md](EXPERIMENTS.md).

Most of these can be tried on matured states first: `tools/polish_bench.py` leaves checkpoints of
200k-step builds (three seeds, every 25k steps, eight walks each), and `--resume` starts from them
([SETTINGS.md](SETTINGS.md#--checkpoints-dir---checkpoint-every-n---resume-file)). A few full
builds then check that the result holds from the start.

## Search

- **Longer walks.** INCENDIUM's walks still improve at 80k steps (5–9 bytes per doubling), and a
  single long search hadn't plateaued at 500k. Where the plateau is at queue 4 is unmeasured.
- **Walks: many at first, then the best.** A walk that leads early mostly stays ahead. In the
  polish benchmark's checkpoints, a walk's rank at 25k steps agreed with its rank at 200k with a
  rank correlation of 0.62 (0.78 at 50k, 0.87 at 100k), and the final best walk was in the better
  half at 25k in 25 of 27 builds. Keeping only that half would have lost 0.2 bytes on average,
  while the best of eight walks ends 8 bytes below the average walk. So the threads could start
  more walks than they finish: 16 walks at 2 threads each, halved to 8 at 4 threads after 25–50k
  steps, or the worse half replaced by copies of the better half on new seeds. Copies of the best
  walk that were partly randomized fell far behind ([EXPERIMENTS.md](EXPERIMENTS.md)); plain copies
  on new seeds were tested at 50k steps: the best walk ended about 1 byte per build ahead at 200k,
  a lead that shrank with the steps, and the final pages were even ([EXPERIMENTS.md](EXPERIMENTS.md)).
  So pruning alone gives little; what is left to test is whether 16 cheap early walks find better
  funnels than 8. Depth still beats breadth at equal time, so the early walks must be cheap.
- **A schedule over the steps.** The search doesn't have to work the same way throughout: coarse
  and fast at first (several moves per candidate, more walks, below), then single moves. Annealing,
  a schedule on what is accepted, lost to DLAS; a schedule on what is tried hasn't been tested.
  Two moves per candidate on mature walks gained nothing ([EXPERIMENTS.md](EXPERIMENTS.md)).
- **More mid-walk polishes.** A quick polish after each quarter of a walk's steps took 192 bytes
  off 27 fresh 20k builds (one at half the steps 101). More parts, a polish every 25k steps on long
  builds, polishing the current state rather than the best, the wide polish part way on long
  builds, and the time against equal steps on 200k builds are untested.
- ~~**Gray-box linkage.**~~ Closed by the review ([review/lit_allocation.md](review/lit_allocation.md)):
  partition crossover and GOMEA are exact only when the cost splits into independent parts, which
  Brotli's doesn't, and our merges and copy-linked moves lost. Reopen only if a count of the copy
  graph's components over the parts two walks differ in says it splits.
- ~~**Recombining walks.**~~ Tried: a child that takes each part from the parent whose bytes for
  it are cheaper in its own heat map ends above its better parent on most builds, even after 50k
  more steps ([EXPERIMENTS.md](EXPERIMENTS.md)). Gray-box linkage and partition crossover would
  recombine the same funnels, so they wait for a reason to expect otherwise.
- **Large neighbourhood search on linked groups:** all options of a small group (two loop counters'
  names, a run of statements) tried exhaustively at once. The review's landscape study
  ([review/lit_search.md](review/lit_search.md#e1-results)) says the walks' funnels differ mostly
  in the names, which still move at 200k, so name groups first, in the wide polish.
- **A cheap cost to screen candidates.** The review found no estimator in the literature that
  works at the bits a move changes, and an exact incremental cost reuses at most 17–19% of a call
  ([review/lit_compression.md](review/lit_compression.md)). What is left: a Zopfli cost model fixed
  per walk segment with one pass per candidate (below, Build speed). Quality 9 ranks a move's cost well enough to screen
  (rank correlation 0.49–0.62), but at 32 threads it costs as much as quality 11: each call clears
  a hash table of megabytes, and the threads together are limited by memory bandwidth. A screen
  could pay only with a small hash table (a vendor patch for quality 9's bucket and block sizes,
  for pages of a few KB) or a cost that allocates nothing per call.
- **Other uses of the heat map:** order the wide polish's moves by the heat of the bytes they
  change, or leave out moves on cold bytes, to cut its time; tell the author which parts of the
  source cost the most.
- **Fewer neutral moves:** accept equal-size candidates only with a probability. The search costs
  bits now, so fewer candidates tie; whether the remaining ties should pass less often is untested.
- ~~**Restarts at long budgets.**~~ ~~**Tuning by racing.**~~ Closed by the review: our walks'
  results are light-tailed and a walk's region is fixed by 25k steps, where restarts, racing,
  go-with-the-winners and learning-curve ranking pay little ([review/lit_allocation.md](review/lit_allocation.md)).
- **A slack after the polish:** the walk's DLAS history after a mid-walk polish started a few bits
  above the polished cost (record-to-record travel between local optima). Today a walk can't go
  above the polished cost. The landscape is deep funnels, where "accept only if better" is
  expected to win (Thomson & Ochoa 2022), so only an 8-bit arm, beside the polish-count
  experiment.
- **Mildest ascent out of the final optimum:** the last polish round has costed every move; apply
  each of the least-worsening ones and quick-polish from it (skewed VNS). A diagnostic on the 27
  final pages first.

## Names

- **The shader names' letters.** Shader names map a ranking onto a fixed `a–z A–Z` alphabet, so
  the search can't change which letters appear; every renamer the review read chooses them
  ([review/packers_web.md](review/packers_web.md)). First a start ordered by the page's character
  frequency, and lower-case two-letter names before upper case (`--no-search`, then 27 builds); then
  the alphabet in the state with a move that swaps a used letter with an unused one (Pakettic's
  rename).
- **Generated alternatives** ([review/lit_rewriting.md](review/lit_rewriting.md)): one rewrite step,
  each match a hidden choice, no equality saturation. First argument flips of `min`, `max`, `dot`
  (about 200 sites, in place like operand flips), then `*.5` / `/2.`, then spec-equal builtin
  spellings offered only where they create a 6-token run that already occurs (babble).
- **Clone clusters as a move:** the search starts from a clone grouping but can't move a whole
  cluster at once.
- **Clone links beyond locals:** links to globals, fields and the script's names are found but have
  no place in the state; that needs a move giving a whole cluster one name.
- **Other hidden similarity:** operand order, statement order and alternatives also hide repeated
  code. The same approach (a canonical form, then align the copies) would apply.
- **More consistent spellings at the start.** The consistent start (INTERNALS.md) makes operand
  order and the order of independent statements the same everywhere. Other choices that may pay
  only when made the same way everywhere, each a group move for the same start pass, measured
  with `--no-search` builds (no seed noise) and then 20k builds on three seeds:
  - **Shared preambles:** the statements several functions or shaders begin with (a global ID
    turned into coordinates, a camera's vectors) first, in one order, wherever their dependencies
    allow; today a run is sorted only within itself.
  - **Declaration order across shaders:** uniforms, constants, structs and helper functions in the
    same order in every shader, and the script's matching calls (uniform lookups, buffer
    bindings) in that order too.
  - **Field order:** struct and uniform-block fields in one order wherever the same struct or
    block appears.
  - **Names:** one name for every loop counter where scopes allow, and the same local name for
    locals with the same initializer in different functions (`vec2 uv=...` everywhere).
  - ~~**Alternatives and swizzles:**~~ Tried for the alternatives: no gain in the start
    ([EXPERIMENTS.md](EXPERIMENTS.md)). Swizzle letters are already one global choice.
  - **Terms:** a `#reorder` sum or product's terms sorted by the same rule as statements.
  - ~~**Comma bodies:** all on or all off.~~ Tried: no gain in the start ([EXPERIMENTS.md](EXPERIMENTS.md)).
  - **Page order:** shaders that share the most code next to each other, so their repeats fall
    within the short copy distances.
- **`clone_names` without search:** knits_n_sips's `--no-search` build grows 16 bytes with it, since
  there is no cost to check the start against.

## Brotli

- **Encoder settings chosen per page.** The best of 465 settings per page saved 94 bytes on
  unsearched pages, against 49 for the best single setting. A search that also picks the encoder
  setting would fit the page and the encoder to each other.
- **Our own encoder for one small page:** iterate the optimal parse to a fixed point, search block
  splits and context maps instead of the greedy splitter, try both literal context modes and the
  dictionary transforms by cost. Pays only if the search can use it too.
- **Prefix match reuse in a fork:** matches before the first changed byte are the parent's. 5–9% per
  call at best. The review's analysis puts all reusable state at 17–19% of a call (≤1.2×): closed
  unless a census of identical encoder state finds more.
- **Encoder probes on fixed pages** ([review/lit_compression.md](review/lit_compression.md),
  [review/packers_native.md](review/packers_native.md)), each on the nine unsearched and the 27 final
  pages, deterministic: the splitter's 3 rounds against the C encoder's 10; keeping the best Zopfli
  pass instead of the last (Shrinkler, Exomizer); the spread over the splitter's random seed;
  literal costs from the coder's own contexts instead of order 0; a local search of the literal
  context map.
- **GPUs:** one page per GPU thread (the C encoder compiled with CUDA nearly unchanged, ~0.7 MB per
  compression). Unknowns: throughput of branchy code, bit-exactness of the `double` cost estimates,
  and a search that needs thousands of candidates at once. Brotli-G is no use: it is a decompression
  format. More CPUs across machines are the cheaper route, since walks are independent.

## Build speed

- **The polish rounds and the walks' tail** are what is left outside the walks' own steps (plan item 10).
- **No redundant clearing in a Brotli call:** each call writes about 1 MB of setup, half of it the
  512 KB H10 bucket table filled twice (the pool's zero-fill, then the hasher's). Resetting only the
  buckets a call used keeps the streams byte for byte.
- **A Zopfli cost model fixed per walk segment** (Crinkler's fixed models): fitted to the walk's
  best at each mid-walk polish, part of the cache key and stored with the walk; one pass per
  candidate instead of three, up to 1.8× the steps per second. An offline probe of its rank
  correlation and size against three passes comes first.
- **Speculative costing in a walk:** several candidates of the same parent at once, the rest
  dropped after an acceptance (about 1–6% of a mature walk's candidates), so a walk can use more
  threads without stale candidates. What a halving of the walks needs to pay in wall time.
- **core_critical is 3.6× slower per step than highway_4k** for a page only about 1.5× slower to
  compress. Profile it.
- **Build settings:** `target-cpu=native`, PGO, fat LTO for release builds, mimalloc.

## Features

- **Several top-level script parts,** like the shaders. One part plus `/*@INCLUDE*/` works today; a
  split needs minifying, the name search and the aliases across the parts, then splitting again,
  which Oxc's sequences and joined declarations make unreliable.
- **WebGPU:** extension syntax, `entryPoint` names in the script, type inference (typed folds,
  `reuse` of untyped `var`s), type-spelling choices (`vec3f` / `vec3<f32>`).
- **GLSL:** uniform blocks, arrays of structs, non-literal array sizes, structs inside functions.
- **A smaller bootstrap:** the cuts and ideas are in [BOOTSTRAP.md](BOOTSTRAP.md#can-we-make-it-even-smaller).
- **highway_4k is 25 bytes bigger** at the default 20k steps than at 200k. Worth a look, and a 200k
  run of all examples.

## Short term Speed & Compression improvement plan

The next experiments in order, the most promising per hour of work first. Each is decided on
evidence that beats the noise: a result counts when it holds in total over the 27 builds (three
seeds, the nine examples) and wins on clearly more builds than it loses. The review measured the
noise ([review/own_findings.md](review/own_findings.md), [review/lit_allocation.md](review/lit_allocation.md)):
a paired difference has a standard deviation of about 1.9 bytes a build when resumed for 20k steps,
2.75 resumed for 150k and 4.8 for fresh builds, so 27 builds detect about 28, 40 and 70 bytes in
total. A total under that is *unresolved*, not "no effect". Report the best walk's total, the mean
walk's total (about half the noise) and the sign split; a win needs at least 19 of 27 untied
builds (p ≈ 0.05) or about two standard deviations in total. Search changes are first tried on the
polish benchmark's checkpoints (`build/polish_bench`, `--resume`), at equal time where speed is in
question; only what survives gets a couple of full builds from the start.

1. ~~Finish the merge benchmark.~~ Measured: merged children end 4–9 bytes per build above their
   better parent after 50k more steps, and lose on 19–26 of 27 builds ([EXPERIMENTS.md](EXPERIMENTS.md)).
2. ~~Consistent spellings as the start.~~ Done: a greedy pass of group moves before the walks,
   136 bytes smaller over 27 builds at 20k ([EXPERIMENTS.md](EXPERIMENTS.md)). More group moves
   to try are under Names, above.
3. ~~Measure the heat credit, then several moves per compression.~~ Measured: the heat credit
   predicts a move's cost too badly for batches to pay ([EXPERIMENTS.md](EXPERIMENTS.md)).
4. ~~Screen candidates with a cheap cost.~~ Measured: under the search's full load a quality-9
   call takes as long as a quality-11 one, so screening three moves costs three times the time
   per step ([EXPERIMENTS.md](EXPERIMENTS.md)).
5. ~~Speed up the wide polish with the heat map.~~ Measured: costing only the hottest share of
   the pair moves keeps most of the gain at 50k (a quarter: 92%) but not at 200k (58–72%), and no
   share comes near a cheap polish for every build: a twentieth still takes 2–3 s for about half
   the gain ([EXPERIMENTS.md](EXPERIMENTS.md)). The wide polish stays as it is.
6. ~~The experimental features in long walks.~~ Measured: from the 100k checkpoints at equal
   time, kicks were 11 bytes worse over 18 builds and heat-targeted and copy-linked moves within
   the noise ([EXPERIMENTS.md](EXPERIMENTS.md)). All three are removed from the code.
7. ~~Fewer neutral moves.~~ Measured: accepting ties with probability 0.5 or 0.1 left the search
   10–17 bytes bigger over 27 builds ([EXPERIMENTS.md](EXPERIMENTS.md)).
8. ~~Walks on different encoder settings.~~ Skipped: earlier fresh builds on other encoder
   settings found none better than the default `p3_1000`, so this waits until a search change
   makes it worth asking again.
9. ~~Many walks at first, then the best.~~ Skipped: pruning to the better half gave about 1 byte
   per build ([EXPERIMENTS.md](EXPERIMENTS.md)).
10. ~~Threads outside the search.~~ Done: a `--steps 1` build of the nine examples takes 17.4 s in
    total instead of 35.6 s, 1.5–2.7 s less on each 4K intro, with the same pages (one: below).
    - **The shader passes:** most of their time was not threads but `wgsl_concrete`, which walked
      the whole module for every expression it checked; gathered once per rewrite, INCENDIUM's
      passes take 0.4 s instead of 2.1 s.
    - **Compressed at once:** the script compressor's four variants, the WebGL alias candidates,
      the local name starts and the written file's twenty streams (each a handful of independent
      pages): 1.0–1.2 s less on the WebGL examples.
    - **The consistent start and the polish:** after a round's costing, the improving moves were
      confirmed one compression at a time. Now `threads` of them are costed at once on the current
      state and the first that improves is kept, a batch per kept move; the same moves are kept as
      one at a time (byte-identical pages on the nine examples against a build that confirms them
      one at a time). Confirming them as a chain (each batch state with the moves before it made)
      was slower: most improving moves are dropped once another is kept, and 32 compressions at
      once take about 2.5 times as long each as one.
    - **A stale page key fixed:** a move tried and undone one at a time left the state's page key
      at the undone page, so a walk starting there took its first unchanged moves for changes. On
      the nine examples at 10k steps only CORE CRITICAL changed (3858 to 3852 bytes, another walk
      won).
    - **Left:** the polish's own rounds (each costs every move, already about 22 threads busy) and
      the walks' tail (the slowest walk takes 1–5% longer than the average; giving its threads to
      the others would change what they do).
11. ~~Encoder settings swept on the finished page.~~ Measured: on the 27 final pages (200k
    checkpoints, wide polish), none of 125 settings beat the default on any page
    ([EXPERIMENTS.md](EXPERIMENTS.md)).
12. ~~A second round of ten.~~ Measured on the polish benchmark's checkpoints (the polish ideas from
    200k with `--steps 0 --polish`, the walk ideas from 50k for 20k steps) and fresh 20k builds
    ([EXPERIMENTS.md](EXPERIMENTS.md)):
    - **Kept:** a quick polish after each quarter of every walk's steps, 192 bytes smaller over
      27 fresh builds at 28% more time; relocations as well as swaps in the walks' orders, about half a
      byte a build.
    - **No gain:** the wide polish of every walk, choosing its walks after a quick polish,
      relocations of statements, module names and script reorder groups in the polish, pairs of
      choice and comma changes in the polish, choice and comma group moves in the consistent
      start, move weights for mature walks, near swaps, relocations of local name groups, two
      moves per candidate, a longer DLAS history.
    - **The lesson:** the wide polish of a 200k walk is at a local optimum of every neighbourhood
      tried; what still pays is helping the walks themselves, and polishing them part way did.
      Two arms of 21 resumed builds differ by up to ~12 bytes from seed noise alone, so a single
      measurement of under ~20 bytes needs a second one.
13. **The review** ([review/README.md](review/README.md)). Literature, other packers and our own
    data read together. Its plan replaces the next items: first the A/A calibration and a fresh
    fine-grained checkpoint set of today's search; untimed probes now (the name alphabet, the
    encoder probes on fixed pages, the fixed-model probe, the bytes a Brotli call writes); then the
    speed items under Build speed and the byte items under Names, Search and Brotli.
