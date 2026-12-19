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

1. **A context map search for the written file.** Of the encoder settings measured on fixed pages
   only the literal context map's local search (`brotli.context_map_search`) gained: 9 bytes on the
   27 final pages, none bigger, but at three times a build's time as the search's cost. Today the
   written file uses the search's encoder setting; trying the search on the written file's streams
   only would keep the 9 bytes for a second or two a build.
2. **Letter moves at 200k against equal time** (Names, below).
3. **Re-measure old conclusions on today's search.** Measured before costing in bits, the
   consistent start, relocations and the mid-walk polishes, and mostly on INCENDIUM: walks against
   their length (fewer, longer walks won before the walks had polishes), the queue length 2/4/8,
   the Zopfli passes and refining at 20k and 200k, and the 20k default itself (bytes per second of
   build at 10k, 20k and 40k now that each quarter ends in a polish). The fresh checkpoints of
   December 2026 also allow re-reading the allocation and landscape analyses
   ([EXPERIMENTS.md](EXPERIMENTS.md#the-checkpoints-read-offline-december-2026)) on walks with
   polishes.
4. **core_critical's long builds** (Build speed, below).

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
- **More of the mildest ascent:** more than 10 moves, or ascents of two moves.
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

- **The shader names' letters.** Letters in the state with letter-swap moves (`opt.letter_moves`)
  were 215 bytes smaller over 54 fresh 20k builds at 51% more time, and 86 smaller than 30k steps
  at 8% more (p 0.10). Next, a 200k check against equal time. Its polish (about 52 swaps per used
  letter) is the cost, so cheaper letter swaps would help.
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
- **`clone_names` without search:** knits_n_sips's `--no-search` build grows 16 bytes with it, since
  there is no cost to check the start against.

## Brotli

- **Encoder settings chosen per page.** The best of 465 settings per page saved 94 bytes on
  unsearched pages, against 49 for the best single setting. A search that also picks the encoder
  setting would fit the page and the encoder to each other.
- **Our own encoder for one small page:** iterate the optimal parse to a fixed point, search block
  splits and context maps instead of the greedy splitter, try both literal context modes and the
  dictionary transforms by cost. Pays only if the search can use it too.

## Build speed

- **core_critical's long builds:** a candidate costs only 1.46× highway_4k's, but a fresh 200k
  build takes 2.5× as long: profile its polishes.
- **The polish rounds and the walks' tail** are what is left outside the walks' own steps: the
  polish's rounds (each costs every move, already about 22 threads busy) and the walks' tail (the
  slowest walk takes 1–5% longer than the average; giving its threads to the others would change
  what they do).
- **PGO and `target-cpu=native` with mimalloc:** 4.2% and 1.7% on top of the system allocator,
  untested on top of mimalloc.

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
