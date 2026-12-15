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
- **Several moves per compression.** Brotli is 90–94% of a candidate's time, and every candidate is
  one compression for one move. A candidate could carry several moves on separate parts of the
  page instead. The heat map gives each byte's cost in Brotli's parse, so each move's change can be
  read from its own bytes, and only the moves whose bytes got cheaper are kept, checked together
  by one more compression. Moves interact through copies (a change can make a copy elsewhere
  cheaper or dearer), so the credit is only an estimate; the check keeps the cost exact. First
  measure on checkpoints how well a move's credit in a batch predicts its cost alone. Early in the
  search, big batches would take the leaps; later, small ones or single moves.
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
- **Consistent spellings as the start.** Some choices compress better the same way everywhere, and
  that can be set before the search: commutative operands in one order across the code, so that
  `x*t*.5`, `x*.5` and `x*a*.5` all end in the same `*.5`; every loop counter the same name where
  scopes allow; the most common order of a repeated statement pair. The search could still undo
  each one. Check with `--no-search` builds (no seed noise) and short builds.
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
