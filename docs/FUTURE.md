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
- **Gray-box linkage.** Brotli's metablock callback already gives every copy (`compress::stream_logged`,
  `src/heat.rs`). Map the copied byte ranges back to the state's parts, weight each pair of parts by
  the copies between them, and use that as the linkage for partition crossover or GOMEA, or for
  moves that change linked parts together.
- **Recombining walks.** `SearchState::differences` and `adopt` give the parts two states differ in,
  and take them over. The landscape says recombination shouldn't pay, and path-relinking merges
  between chains were 3–5 bytes worse, but neither used the heat map. A merge could take each part
  from the parent whose bytes for it are cheaper in its own heat map, from two walks or from four.
  The child may start bigger than its parents; the test is whether, after another 10k steps for
  the child and for each parent, it beats them consistently. Checkpoints at 100k make it cheap.
- **Large neighbourhood search on linked groups:** all options of a small group (two loop counters'
  names, a run of statements) tried exhaustively at once.
- **A cheap cost to screen candidates.** Quality 9 or 10 ranked candidates too badly to replace
  quality 11 (rank correlation 0.36–0.88), but it could screen: draw several moves, rank them
  cheaply, and compress only the best at quality 11. Worth it only if the screening costs much less
  than the compressions it saves; measure at equal time.
- **Other uses of the heat map:** order the wide polish's moves by the heat of the bytes they
  change, or leave out moves on cold bytes, to cut its time; tell the author which parts of the
  source cost the most.
- **Fewer neutral moves:** accept equal-size candidates only with a probability. The search costs
  bits now, so fewer candidates tie; whether the remaining ties should pass less often is untested.
- **The experimental features at long budgets:** kicks, heat-targeted moves and copy-linked moves were
  measured mostly at 10 s or with one long search, not in walks of 100k+ steps. Restarts would need
  much longer episodes (around 100k) or a smaller strain share.
- **Tuning by racing** (irace) whichever search wins, with many seeds.

## Names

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
  - **Alternatives and swizzles:** every alternative with the same options set to the same
    option (`.xy` against `.rg`, an alternative spelling of a common expression), not one at a
    time.
  - **Terms:** a `#reorder` sum or product's terms sorted by the same rule as statements.
  - **Comma bodies:** all on or all off.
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
  call at best.
- **GPUs:** one page per GPU thread (the C encoder compiled with CUDA nearly unchanged, ~0.7 MB per
  compression). Unknowns: throughput of branchy code, bit-exactness of the `double` cost estimates,
  and a search that needs thousands of candidates at once. Brotli-G is no use: it is a decompression
  format. More CPUs across machines are the cheaper route, since walks are independent.

## Build speed

- **Use every thread outside the search.** The search keeps 93–97% of the threads busy, but a build
  spends about 2 s in the passes on one thread and about 3 s polishing with gaps (INCENDIUM and
  core_critical). Noticeable on short builds.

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
seeds, the nine examples) and wins on clearly more builds than it loses. Seed noise is a few bytes
per build, so a total under about 10 bytes is "no effect". Search changes are first tried on the
polish benchmark's checkpoints (`build/polish_bench`, `--resume`), at equal time where speed is in
question; only what survives gets a couple of full builds from the start.

1. **Finish the merge benchmark** (running: `tools/merge_bench.py`, from the 50k and 100k
   checkpoints). Merged children start 17–40 bytes above their parents, and the heat rule picked
   barely better than random. Keep recombination only if children end below their better parent
   on most builds after 50k steps; otherwise record it as tried and drop it with the other
   recombination ideas (gray-box linkage, partition crossover).
2. ~~Consistent spellings as the start.~~ Done: a greedy pass of group moves before the walks,
   136 bytes smaller over 27 builds at 20k ([EXPERIMENTS.md](EXPERIMENTS.md)). More group moves
   to try are under Names, above.
3. ~~Measure the heat credit, then several moves per compression.~~ Measured: the heat credit
   predicts a move's cost too badly for batches to pay ([EXPERIMENTS.md](EXPERIMENTS.md)).
4. **Screen candidates with a cheap cost** (Search, above). Draw several moves, rank them by
   quality 9 or 10 (or by the heat credit of item 3), and compress only the best at quality 11.
   Equal-time benchmark on the checkpoints; worth it only if it beats plain steps at 25k–100k.
5. ~~Speed up the wide polish with the heat map.~~ Measured: costing only the hottest share of
   the pair moves keeps most of the gain at 50k (a quarter: 92%) but not at 200k (58–72%), and no
   share comes near a cheap polish for every build: a twentieth still takes 2–3 s for about half
   the gain ([EXPERIMENTS.md](EXPERIMENTS.md)). The wide polish stays as it is.
6. **The experimental features in long walks.** Kicks, heat-targeted moves and copy-linked moves
   were judged on short builds or one long search. Resume the 100k checkpoints for 50k steps with
   each on, against plain steps at equal time. Cheap: no code to write.
7. **Fewer neutral moves.** With costs in bits fewer candidates tie; accept the remaining ties
   with probability 1, 0.5 and 0.1 from the 50k checkpoints. A setting and a short benchmark.
8. ~~Walks on different encoder settings.~~ Skipped: earlier fresh builds on other encoder
   settings found none better than the default `p3_1000`, so this waits until a search change
   makes it worth asking again.
9. ~~Many walks at first, then the best.~~ Skipped: pruning to the better half gave about 1 byte
   per build ([EXPERIMENTS.md](EXPERIMENTS.md)).
10. **Threads outside the search** (Build speed, above). About 5 s of a short build run mostly on
    one thread; it matters for `--steps 10k` builds, not for the size.
11. **Encoder settings swept on the finished page** (wide polish only). The best of 465 encoder
    settings saved only 2 bytes over 11 searched pages ([BROTLI.md](BROTLI.md)), since a page is
    fitted to its setting, but the sweep is nearly free where the wide polish runs: about 7.5 s of
    thread time, 0.25–0.5 s on 32 threads, in builds of several minutes. Any setting's stream
    decodes in the bootstrap, a different setting is kept only when its stream is smaller, and the
    report and rebuild command record it. First measure on the polish benchmark's 27 final pages
    which settings ever win; if a few cover the gains, sweep only those.
