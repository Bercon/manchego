# Future work

Ideas not tried yet, or tried only partly. What was tried, kept or not, is in
[EXPERIMENTS.md](EXPERIMENTS.md); an idea moves there once it is measured.

Each is decided on evidence that beats the noise, as
[EXPERIMENTS.md](EXPERIMENTS.md#comparing-builds) describes: paired arms with
`tools/arms_bench.py`, at equal time where speed is in question, resumed from checkpoints where
the change is to the walks' later steps. `tools/checkpoint_builds.sh` writes fresh checkpoints, and
`--resume` starts from them ([SETTINGS.md](SETTINGS.md#--checkpoints-dir---checkpoint-every-n---resume-file)).

## Where it stands

Since December 2026 the written file is a coding of our own, and the search costs its candidates by
it ([BROTLI.md](BROTLI.md#the-written-files-own-coding),
[EXPERIMENTS.md](EXPERIMENTS.md#searching-at-the-final-coding-december-2026)). That changes what is
worth trying:

- **Candidates are cheap.** A 4K build makes about 60,000 a second on 32 threads, over ten times as many as
  before, and doubling the steps from 20k still saves 8 bytes a page.
- **Long builds level off.** 100k steps save 11 bytes a page over 20k, but 200k only 1 more. At 100k three seeds
  end 2–12 bytes apart, the best of them 3 bytes a page under the average. So more of the same search gives little
  there: a long build needs moves or choices it doesn't have, or starts other than the one all its walks share.
- **Four fifths of a candidate is its coding:** carrying the parent's over is 56% of the time on INCENDIUM and
  changing it, where a move left the page as it was, 26%. Making the page is 18%.
- **Verdicts about the search are from Brotli's costs.** What lost because a candidate was slow or because the
  encoder answered a small change erratically may win now. The findings about pages still hold: the
  funnels are deep and separate, and differ mostly in the names.

## Next steps

The most promising first, by expected gain against the work and the risk.

| # | Step | Expected gain | Work |
|---:|---|---|---|
| 1 | [Linked names moved together](#1-linked-names-moved-together) | unknown, also on long builds | days |
| 2 | [Choices the passes make by Brotli's cost](#2-choices-the-passes-make-by-brotlis-cost) | unknown, more on unsearched code | days |
| 3 | [Other starts, other moves](#3-other-starts-other-moves) | unknown | hours each, builds of seconds |
| 4 | [Faster candidates](#4-faster-candidates) | 1–2 bytes a page at 20k steps, less on longer builds | days |

### 1. Linked names moved together

The walks end up differing mostly in their names, about as much as random orders would
([review/lit_search.md](review/lit_search.md#the-landscape-measured-from-the-checkpoints)), and no swap
of two names helps at the end. Bigger moves on names that belong together:

- **Every order of a small group** (large neighbourhood search): 2–4 names whose bytes are copied from
  each other, all assignments tried in the polish. Rotations of any three neighbouring names found
  nothing, so the choice of the group is what matters. The coding of the page says which names' bytes
  are copied from each other.
- **A clone cluster as a move:** the search starts from a clone grouping but can't move a whole
  cluster at once.
- **Clone links beyond locals:** links to globals, fields and the script's names are found but have
  no place in the state.

### 2. Choices the passes make by Brotli's cost

`inline-multi`, `inline-locals`, `float-loops`, the alias candidates and the script compressor's
variants are each decided once, before the search, by the size of an unsearched page at Brotli's own coding.
Costing them by the final coding is a small change; deciding a few of them again after the search,
each followed by a short search, is a bigger one.

### 3. Other starts, other moves

The numbers of the search (its rounds, temperatures, how many ends go on, separate groups of walks) make no
difference, at 20k steps or at 100k ([EXPERIMENTS.md](EXPERIMENTS.md#searching-at-the-final-coding-december-2026)).
What the walks start from and what they do was hardly tried at the new cost:

- **The start.** All walks share one. The choice among the first groupings of the local names, and the
  consistent start, are still made at Brotli's costs. Different groups of walks could take different ones.
- **What lost at Brotli's costs:** kicks, a schedule over the kinds of moves, walks pruned to their best half,
  two moves in a candidate, equivalent spellings as choices.

*Decide* on the nine examples and three seeds at 20k and 100k steps; on six 4K intros and one seed a
difference under about 100 bits in all is noise.

### 4. Faster candidates

Twice the speed is worth about 8 bytes a page at 20k steps and 1 at 100k, but what is left to speed up is small.
A candidate takes about 0.35 ms on a 4K intro, 0.26 of it carrying the coding over. By the profile:

- **Count a child's symbols from its parent's histograms** instead of all over again: perhaps 10% of a carry.
- **Relax together the paths that share their last distances** in the window's parse, which is still over half of
  a carry: about 5%.
- **Fewer moves that change nothing.** A quarter of the candidates leave the page as it was, and changing the
  coding instead costs more than a carry. That keeps the coding good, but how many such changes it takes
  isn't known.

*Decide* on time alone where the codings stay the same.

## Smaller or less certain

Also the most promising first:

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
- **Other hidden similarity:** operand order, statement order and alternatives also hide repeated code
  from the clone detector. The same approach (a canonical form, then align the copies) would apply.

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
