# Future work

Ideas not tried yet, or tried only partly. What was tried and didn't pan out is in
[EXPERIMENTS.md](EXPERIMENTS.md).

## Search

- **Longer walks.** INCENDIUM's walks still improve at 80k steps (5–9 bytes per doubling), and a
  single long search hadn't plateaued at 500k. Where the plateau is at queue 4 is unmeasured.
- **Keep the best walks going while new ones start**, instead of fixed walks that all run the same
  steps.
- **Gray-box linkage.** Brotli's metablock callback already gives every copy (`compress::stream_logged`,
  `src/heat.rs`). Map the copied byte ranges back to the state's parts, weight each pair of parts by
  the copies between them, and use that as the linkage for partition crossover or GOMEA, or for
  moves that change linked parts together.
- **Recombining walks.** `SearchState::differences` and `adopt` give the parts two states differ in,
  and take them over. The landscape says recombination shouldn't pay, but it is untested across walks.
- **Large neighbourhood search on linked groups:** all options of a small group (two loop counters'
  names, a run of statements) tried exhaustively at once.
- **A finer objective as a tie-break,** such as the stream's exact bits, so equal-size moves aren't
  all neutral. Test at equal time.
- **Fewer neutral moves:** accept equal-size candidates only with a probability.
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
