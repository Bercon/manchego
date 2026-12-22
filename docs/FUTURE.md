# Future work

Ideas not tried yet, or tried only partly. What was tried, kept or not, is in
[EXPERIMENTS.md](EXPERIMENTS.md); an idea moves there once it is measured.

Each is decided on evidence that beats the noise, as
[EXPERIMENTS.md](EXPERIMENTS.md#comparing-builds) describes: paired arms with
`tools/arms_bench.py`, at equal time where speed is in question, resumed from checkpoints where
the change is to the walks' later steps. `tools/checkpoint_builds.sh` writes fresh checkpoints, and
`--resume` starts from them ([SETTINGS.md](SETTINGS.md#--checkpoints-dir---checkpoint-every-n---resume-file)).

## What is left to gain

Read from the saved builds of December 2026, bytes a page on average over the nine examples:

- **More search gives little.** The default 20k build is 19 bytes (0.6%) above the smallest page
  any build has made, a 200k build 8 bytes. Going further needs new spellings or a better encoder.
- **What speed is worth.** Twice the steps save 3–5 bytes, so a search 1.25 times as fast saves
  1–1.5 bytes in the same time.
- **The 4K intros still improve at 200k steps;** the two 1K intros gain only 0–2 bytes after 20k.

## Next steps

The most promising first, by expected gain against the work and the risk. "Measured" gains come from
a prototype or saved builds, the others are estimates.

| # | Step | Expected gain | Work |
|---:|---|---|---|
| 1 | [Exact code tables in the written file](#1-exact-code-tables-in-the-written-file) | 5 bytes a page, measured | a day |
| 2 | [The rest of the written file](#2-the-rest-of-the-written-file) | unknown; 79–198 bytes a page are overhead | days |
| 3 | [Mid-walk polishes on long builds](#3-mid-walk-polishes-on-long-builds) | unknown, long builds only | one constant, 10 h of builds |
| 4 | [The early stop's margin](#4-the-early-stops-margin) | 6–8% less time, or up to 2 bytes a page back | a setting, about 3 h of builds |
| 5 | [More mildest ascent](#5-more-mildest-ascent) | about 0.3 bytes a page, wide polish only | a setting, about 1 h of builds |
| 6 | [Cheaper distance-cache probes](#6-cheaper-distance-cache-probes) | about 10% less time, the same pages | days |
| 7 | [New spellings as choices](#7-new-spellings-as-choices) | 0–1 bytes a page, more on hand-written WGSL | days, rule by rule |
| 8 | [Reusing the unchanged start of the page](#8-reusing-the-unchanged-start-of-the-page) | at most 1.2–1.3 times as fast, the same pages | 1–2 weeks |
| 9 | [Linked names moved together](#9-linked-names-moved-together) | unknown | days |

### 1. Exact code tables in the written file

Before Brotli builds its Huffman codes, the encoder smooths each histogram with one fixed rule so
that the code's description gets shorter (`BrotliOptimizeHistograms`). It never checks that this paid.
Instead, change one symbol's count at a time (to a neighbour's, double, half, one more or less,
zero), then runs of 2–10 symbols to one count; rebuild the code each time and keep what makes the
description and the coded symbols smaller together, counted in exact bits.

A prototype on finished pages, against today's written file (both modes, every block size and the
context map search):

| Pages | Bytes | Smaller / bigger |
|---|---:|---|
| 27 default 20k builds | −143 | 27 / 0 |
| 27 final 200k pages | −126 | 27 / 0 |
| 9 unsearched pages | −115 | 9 / 0 |

Each page gets 1–9 bytes smaller (3–20 unsearched), about what doubling the steps saves, for about a
second a build. The streams of the 200k pages decode to the same pages in the Rust, C and Node
decoders. A stronger encoder run only on the final file gained 0–1 byte before
([EXPERIMENTS.md](EXPERIMENTS.md#what-the-measurements-established)), but that raised the limits of the
parse, not of the tables.

It belongs in the written file only. As the polish's cost, resumed from the 200k checkpoints of four
intros, it changed their pages by −1, −1, −1 and +1 bytes at 2.3–4.5 times the build time.

*To do:* the search in the vendored encoder, on for the written file; a test that every stream
decodes; new snapshot sizes.

### 2. The rest of the written file

A stream is 79 (kornell_box), 172 (highway_4k) or 198 bytes (INCENDIUM) longer than its symbols'
entropy, 5–11% of the page. Most of that is the description of its codes, and step 1 takes about 5
bytes of it. The written file is made once, so it can try things far too slow for the search and
keep the smallest:

- **The tables with the clusters:** merge two block types' or contexts' codes, or split one, when the
  exact size falls with the tables of step 1. The context map search counts today's tables, and only
  for literals; commands and distances have clusters too.
- **The parse with the final codes:** a copy written as literals, taken from another distance (one of
  the last four is the cheapest), or its end moved by a byte into the next copy; then the tables
  again, until nothing helps.
- **More streams to start from:** encoder settings chosen per page. The best of 465 settings saved 94
  bytes on ten unsearched pages against 49 for the best single one, but 2 on 11 searched pages, so this
  is mostly for short builds and `--no-search`.

*Decide* with `brotli_probe` on the same pages as step 1, each part alone; there is no seed noise. Stop
if the first part gives under a byte a page. An encoder of our own for the search as well pays only if
it is faster than today's.

### 3. Mid-walk polishes on long builds

A walk is polished after every quarter of its steps, whatever its length (`WALK_PARTS`): every 13k
steps in a default 20k build, but only every 50k in a 200k one. The mid-walk polishes are the largest
gain the search has had (−192 bytes over 27 builds at 20k). More of them gained nothing at equal time
there, where the parts are already short; at 200k it was never measured. The wide polish beat
equal-time steps at 50k, 100k and 150k steps by 132, 79 and 74 bytes over 27 builds, so walks of that
age still have something for a polish to find.

*Decide* at 200k steps on the nine examples and three seeds: 4 parts, 16 parts, and 4 parts with the
steps that take the same time. If 16 win, set the length of a part (about 12.5k steps) instead of the
number.

### 4. The early stop's margin

`search.early_stop` is 8 bits, the smallest margin tried, and the fastest. Two questions are open:

- **Is a smaller margin faster at the same size?** Read from the saved pass-1 estimates:

  | Margin | Mature walks: stopped, acceptances lost | Fresh walks: stopped, acceptances lost |
  |---:|---|---|
  | 8 bits | 50%, 0.7% | 43%, 1.6% |
  | 4 | 60%, 2.5% | 52%, 3.5% |
  | 0 | 74%, 25% | 64%, 16% |

  4 bits should take 6–8% off a build; 0 loses too much.
- **Does the stop pay at 20k at all?** The same 27 default builds before and after it came out 49 bytes
  bigger (9 smaller, 3 the same, 15 bigger, p 0.11) in 0.73× the time, part of which is other
  speed-ups. More steps in the time saved would win back about as much, so it may gain nothing there.
  The sweep that chose 8 bits used 14 builds of 10k steps.

*Decide* with `--search.early_stop` 0, 4 and 8 at 20k steps on 54 builds an arm (27 can't show an effect
of this size), with the steps set so that the arms take the same time.

### 5. More mildest ascent

After the wide polish, the 20 changes that worsen the page least are each made and polished again. On
54 polished 200k pages the first 10 took 54 bytes off and all 20 took 75, and moves 16–20 improved the
page as often as moves 6–10, so 20 is not the end. Two things to try:

- 40 moves (`--search.mildest_ascent 40`, about 10 s more a build);
- the ascent again from the page it improved, until it finds nothing.

*Decide* with `--steps 0 --polish` from the 200k checkpoints, three seeds.

### 6. Cheaper distance-cache probes

At every position, Brotli's optimal parse tries the last distances of each path that could start there:
about 36 probes for 2.25 different distance caches. That is a third of every pass, or 20–22% of all
Brotli time. 46% of the probes repeat what an earlier pass asked of the same position with the same
cache. Remembering those, dropping the repeats within a position and comparing several distances at
once could take about 10% off a build.

*Decide* on time alone: `brotli_probe streams` must give the same streams.

### 7. New spellings as choices

After the wide polish no single change helps any more, so a page gets smaller only through spellings
the search doesn't have. The passes now pick one form everywhere; offered as hidden choices, the
polish would pick per place ([review/lit_rewriting.md](review/lit_rewriting.md)). In order:

- **Increments and compound assignments:** `i++` / `++i` / `i+=1`, `x+=e` / `x=x+e`; then
  `if(c)return a;return b;` / `return c?a:b;` and `a-b` / `-b+a`.
- **WGSL types:** `vec3f` / `vec3<f32>`, `var a:T=e` / `var a=e`, `var` / `let`.
- **Builtins equal by the specification:** `distance(a,b)` / `length(a-b)`, `clamp` / `min(max())`,
  `pow(x,2.)` / `x*x`.
- **Rewrites that round differently,** only when the author allows them: `mix` and `normalize`
  written out, a common factor taken out or multiplied in, float literals with fewer digits. INCENDIUM's
  hand-written alternatives are of this kind.

Expect little from each: flipped arguments and halves (`x*.5` / `x/2.`) as choices everywhere gave −59
bytes over 54 builds, no better than their time in steps. So offer a spelling only where it makes a run
of 6 tokens that the page already has. Try each rule with `--steps 1` builds (no seed noise) before any
long ones.

### 8. Reusing the unchanged start of the page

A candidate differs from its parent only from its first changed byte on. In the walks and polishes that
is on average 35–45% into the page: about 4% in for the script's names, 21–40% for the shaders' names
and letters, 46–74% for alternatives. Matches and the first Zopfli pass before that byte could be taken
from the parent. [EXPERIMENTS.md](EXPERIMENTS.md#rejected-without-measuring) rejected this at 17–19% of
a call, before the early stop. Now that about half the calls end after pass 1, matches and pass 1 are
about 60% of Brotli's time on the 4K intros, and 18–26% of all Brotli time could be reused.

That is the ceiling, and it needs delicate changes in the vendored encoder, so step 6 comes first.
*Decide* as step 6: the same streams, less time.

### 9. Linked names moved together

The walks end up differing mostly in their names, about as much as random orders would
([review/lit_search.md](review/lit_search.md#the-landscape-measured-from-the-checkpoints)), and no swap
of two names helps at the end. Bigger moves on names that belong together:

- **Every order of a small group** (large neighbourhood search): 2–4 names whose bytes are copied from
  each other, all assignments tried in the wide polish. Rotations of any three neighbouring names found
  nothing, so the choice of the group is what matters.
- **A clone cluster as a move:** the search starts from a clone grouping but can't move a whole
  cluster at once.
- **Clone links beyond locals:** links to globals, fields and the script's names are found but have
  no place in the state.

## Smaller or less certain

Also the most promising first:

- **Cheaper letter swaps.** Without them in the mid-walk polishes
  (`experimental.mid_polish_letters none`) 20k builds take 11% less time at the same size within the
  noise ([EXPERIMENTS.md](EXPERIMENTS.md#search-algorithms)). That is worth about half a byte a build;
  seeing it takes about 430 builds an arm, 17 hours.
- **The wide polish part way.** Instead of the quick one at the first mid-walk polish past half the
  steps: −24 bytes over 21 builds at 26% more time, which more steps would also give. Try it only if
  step 3 shows that long walks want more polish.
- **Walks from several machines.** 64 walks instead of 8 would save about 4–7 bytes a 200k build, estimated
  from how far apart its walks end. Each machine can build on its own `--seed` today; missing is a wide polish that takes
  the best three walks from several checkpoints.
- **More consistent spellings at the start.** The consistent start makes operand order and the order of
  independent statements the same everywhere. Others that may pay only when made everywhere at once, each
  measured with `--steps 1` builds first:
  - *Shared preambles:* the statements several functions or shaders begin with, first and in one order.
    Sorting a run's most repeated statements first changed only INCENDIUM.
  - *Field order:* the fields of structs and uniform blocks in one order wherever they appear.
  - *Names:* one name for every loop counter where scopes allow, and for locals with the same
    initializer in different functions.
  - *Terms:* the terms of a `/*@REORDER*/` sum or product by the same rule as statements.
  - *Page order:* the shaders that share the most code next to each other.
- **Two-letter names in lower case.** Once `a`–`z` are taken, the next names are `A`–`Z`. Four intros use
  12–25 of those, up to 243 times. A lower-case pair the page already has may cost less than a rare
  capital; the search can't try it.
- **A schedule over the steps:** several moves per candidate and more walks at first, then single moves.
  Annealing lost to DLAS, and two moves per candidate gained nothing on mature walks.
- **Polish rounds that know what a kept move changes.** Each round costs every move again to keep a few.
  Costing only the moves that nearly improved lost depth; the most such rounds can save is about 6%.
- **Other hidden similarity:** operand order, statement order and alternatives also hide repeated code
  from the clone detector. The same approach (a canonical form, then align the copies) would apply.
- **A cheap screen with a small hash table.** Quality 9 ranks moves well enough (rank correlation
  0.49–0.62), but its hash table of megabytes makes it as slow as quality 11 on 32 threads. It would need
  bucket and block sizes for pages of a few KB. No estimator in the literature works at the bits a move
  changes ([review/lit_compression.md](review/lit_compression.md)).
- **The GPU for the wide polish.** The CUDA port of quality 11 on the `gpu-brotli` branch gives the same
  streams at about the speed of all 32 CPU threads, but only in batches of thousands of pages. That could
  double the wide polish's speed, not the walks', which need an answer every few pages.

## Features

Not about size or speed, in no order:

- **Several top-level script parts,** like the shaders. One part plus `/*@INCLUDE*/` works today; a
  split needs minifying, the name search and the aliases across the parts, then splitting again,
  which Oxc's sequences and joined declarations make unreliable.
- **WebGPU:** extension syntax, `entryPoint` names in the script, type inference (typed folds,
  `reuse` of untyped `var`s).
- **GLSL:** uniform blocks, arrays of structs, non-literal array sizes, structs inside functions.
- **The costliest source lines:** use the heat map to tell the author which parts of the source cost
  the most.
- **A smaller bootstrap:** the cuts and ideas are in [BOOTSTRAP.md](BOOTSTRAP.md#can-we-make-it-even-smaller).
