# Future work

Ideas not tried yet, or tried only partly. What was tried, kept or not, is in
[EXPERIMENTS.md](EXPERIMENTS.md); an idea moves there once it is measured.

Each is decided on evidence that beats the noise, as
[EXPERIMENTS.md](EXPERIMENTS.md#comparing-builds) describes: paired arms with
`tools/arms_bench.py`, at equal time where speed is in question, resumed from checkpoints where
the change is to the walks' later steps. `tools/checkpoint_builds.sh` writes fresh checkpoints, and
`--resume` starts from them ([SETTINGS.md](SETTINGS.md#--checkpoints-dir---checkpoint-every-n---resume-file)).

## Next

In order, the most promising per hour of work first:

1. **4 walks at queue 8 as the default.** Fresh 20k-equivalent builds: at 40k steps they matched
   the default's bytes in 22% less time, at 50k they were 35 bytes smaller in 9% less time, with
   much better walks ([EXPERIMENTS.md](EXPERIMENTS.md#re-measured-on-todays-search-december-2026)).
   Unmeasured at 200k, where `--steps` would mean longer builds. Also 2 walks at queue 16.

## Search

- **Longer walks.** INCENDIUM's walks still improve at 80k steps (5–9 bytes per doubling), and a
  single long search hadn't plateaued at 500k. Where the plateau is at queue 4 is unmeasured.
- **A schedule over the steps.** The search doesn't have to work the same way throughout: coarse
  and fast at first (several moves per candidate, more walks), then single moves. Annealing, a
  schedule on what is accepted, lost to DLAS; a schedule on what is tried hasn't been tested. Two
  moves per candidate on mature walks gained nothing.
- **The wide polish part way.** The wide polish instead of the quick one at the first mid-walk
  polish past half the steps was −24 bytes over 21 builds resumed from 100k at 26% more time, with
  a better mean walk (−31, p = 0.012): unresolved, and its code was removed. Worth measuring again
  against equal time on more seeds.
- **Large neighbourhood search on linked groups:** all options of a small group (two loop counters'
  names, a run of statements) tried exhaustively at once. The walks' funnels differ mostly in the
  names, which still move at 200k
  ([review/lit_search.md](review/lit_search.md#the-landscape-measured-from-the-checkpoints)), so
  name groups first, in the wide polish. Exhaustive rotations of three names found nothing.
- **More of the mildest ascent:** more than 20 moves after the wide polish, or ascents of two moves.
- **A cheap screen with a small hash table.** Quality 9 ranks a move's cost well enough to screen
  (rank correlation 0.49–0.62), but at 32 threads it costs as much as quality 11: each call clears
  a hash table of megabytes, and the threads together are limited by memory bandwidth. A screen
  could pay only with a small hash table (a vendor patch for quality 9's bucket and block sizes,
  for pages of a few KB). No estimator in the literature works at the bits a move changes
  ([review/lit_compression.md](review/lit_compression.md)).
- **Other uses of the heat map:** order the wide polish's moves by the heat of the bytes they
  change, or leave out moves on cold bytes, to cut its time; tell the author which parts of the
  source cost the most.

## Names

- **Cheaper letter swaps.** Letter moves are on by default; their cost is the quick polish's
  letter swaps (about 52 per letter in use), 51% more time at 20k steps and 9% at 200k. Trying only
  the swaps with unused letters, or only in some of the mid-walk polishes, would cut it.
- **Spec-equal builtin spellings** ([review/lit_rewriting.md](review/lit_rewriting.md)), offered as
  hidden choices only where they create a 6-token run that already occurs (babble's filter).
  Argument flips and halves offered everywhere gained nothing.
- **Clone clusters as a move:** the search starts from a clone grouping but can't move a whole
  cluster at once.
- **Clone links beyond locals:** links to globals, fields and the script's names are found but have
  no place in the state; that needs a move giving a whole cluster one name.
- **Other hidden similarity:** operand order, statement order and alternatives also hide repeated
  code. The same approach (a canonical form, then align the copies) would apply.
- **More consistent spellings at the start.** The consistent start (INTERNALS.md) makes operand
  order and the order of independent statements the same everywhere. Other choices that may pay
  only when made the same way everywhere, each a group move for the same start pass, measured
  with `--steps 1` builds (no seed noise; `--no-search` skips the start) and then 20k builds on
  three seeds:
  - **Shared preambles:** the statements several functions or shaders begin with (a global ID
    turned into coordinates, a camera's vectors) first, in one order, wherever their dependencies
    allow. Sorting a run's most repeated statements first changed only INCENDIUM.
  - **Declaration order across shaders:** uniforms, constants, structs and helper functions in the
    same order in every shader, and the script's matching calls (uniform lookups, buffer
    bindings) in that order too.
  - **Field order:** struct and uniform-block fields in one order wherever the same struct or
    block appears.
  - **Names:** one name for every loop counter where scopes allow, and the same local name for
    locals with the same initializer in different functions (`vec2 uv=...` everywhere).
  - **Terms:** a `#reorder` sum or product's terms sorted by the same rule as statements.
  - **Page order:** shaders that share the most code next to each other, so their repeats fall
    within the short copy distances.

## Brotli

- **Encoder settings chosen per page.** The best of 465 settings per page saved 94 bytes on
  unsearched pages, against 49 for the best single setting. A search that also picks the encoder
  setting would fit the page and the encoder to each other.
- **Our own encoder for one small page:** iterate the optimal parse to a fixed point, search block
  splits and context maps instead of the greedy splitter, try both literal context modes and the
  dictionary transforms by cost. Pays only if the search can use it too.

## Build speed

- **The polish rounds and the walks' tail.** The mid-walk polishes run on all the search's threads,
  but a round still costs every move again to keep a few. Costing only the moves that nearly
  improved lost the walks' depth ([EXPERIMENTS.md](EXPERIMENTS.md#search-algorithms), focused
  polish rounds); a cheaper round would need to know which moves a kept one changes. The walking
  itself can't use more threads than its queue.

- **Stop rejected candidates after Zopfli pass 1** ([EXPERIMENTS.md](EXPERIMENTS.md#brotli-encoder)):
  the encoder takes a bound and stops after pass 1 when the estimate is above it; the worker
  gives the parent's cost and pass-1 estimate and DLAS's threshold (the larger of its max and
  the current cost) at submit plus a margin, and a stopped candidate is rejected and not cached.
  Every state costed (also by the polish, and from the cache) keeps its own pair, and a
  candidate whose parent has none is not stopped. 20–24 bits: about 16–19% off the walks' Brotli
  time, with an acceptance lost about once in 1000 early in a build and almost never later. A
  fixed-seed build shows whether the pages change; if they do, paired builds at equal time. The
  polish keeps only improvements, so a tighter bound may stop more there.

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
