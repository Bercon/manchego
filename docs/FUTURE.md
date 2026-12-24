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
it ([BROTLI.md](BROTLI.md#the-written-files-own-coding)). [Twenty
experiments](EXPERIMENTS.md#twenty-experiments-on-the-coded-pages-december-2026) on top of that took another 57 bytes a
page off. What they say about what is worth trying:

- **The names were the largest gain left,** and mostly because legal namings could not be reached. Look first for
  other choices the state can't express.
- **Moves that ask the page pay.** Its coding says where a copy ends and what a literal costs. A guess from that,
  made 32 times for each candidate costed, beats drawing at random.
- **One good end and a long final stage** beat several ends and several turns, at 20k steps.
- **Gains don't add up.** What helped the old code by 1–3 bytes was often worth nothing on the new. Measure on the merged code.

## Next steps

The most promising first, by expected gain against the work and the risk.

| # | Step | Expected gain | Work |
|---:|---|---|---|
| 1 | [Other moves guessed first](#1-other-moves-guessed-first) | a few bytes a page | days |
| 2 | [Orders the copies ask for](#2-orders-the-copies-ask-for) | unknown | days |
| 3 | [The finish of long builds](#3-the-finish-of-long-builds) | 1–2 bytes a page at 100k steps | hours, long builds |
| 4 | [The start](#4-the-start) | unknown | hours each |
| 5 | [Faster candidates](#5-faster-candidates) | a few bytes a page at 20k steps | days |

### 1. Other moves guessed first

Half the steps draw 32 renames and cost the one guessed best (`search::links`). Operands, statement orders and choices are
still drawn blindly. The same guess would do for them: the literals that change, the copies that break or join. The
guess credits copies that join now; it could credit new ones too.

### 2. Orders the copies ask for

A copy that ends at two different names proposes a rename. One that ends inside a statement run, or at an operator whose
operands stand the other way round, could propose the order that lets it go on.

### 3. The finish of long builds

Several ends finished, turns of polish and final stage, and parts taken from other ends lost at 20k steps on today's code, but
together gained 1.9 ±0.7 bytes a page at 100k on the code before. They are in the history (50ded55, 2e804d2 and 3f5d8fd),
each with its revert.

### 4. The start

The clone names and the consistent start are worth about 5 bytes a page, more than most changes of the search. These were never tried
one by one, each measured with `--steps 1` builds first:
- *Shared preambles:* the statements several functions or shaders begin with, first and in one order.
- *Field order:* the fields of structs and uniform blocks in one order wherever they appear.
- *Terms:* the terms of a `/*@REORDER*/` sum or product by the same rule as statements.
- *Page order:* the shaders that share the most code next to each other.
- *Several starts,* polished differently and chosen between late instead of after the first round. One start 39 bits smaller
  gave core_critical 6–8 bytes more on all three seeds.

### 5. Faster candidates

- **The final stage on all threads.** It has eight chains, so a default build on 32 threads waits for eight of them: virgo_1302
  takes 23 s, 9 of them in the walks. Two of the stage's three calls are also short but took 2 s each, mostly fixed cost.
- **Relax together the paths that share their last distances** in the window's parse: about 5% of a carry.
- **The polish's last round,** which only confirms that nothing helps any more, is about half of a polish.

*Decide* on time alone where the codings stay the same.

## Smaller or less certain

- **Calls of small functions as a choice,** like the locals: the call or its body at each use.
- **`_` and `$` as names.** Both are legal (`$` only in the script) and not used.
- **The guess for PPMd,** and the new moves in the ZIP's walks. They share the freer names: in short searches 23 bytes a
  page smaller, but feenikslintu and incendium 10–32 bigger.
- **Rare symbols removed in the final stage,** aimed at the costliest ones: perhaps half a byte.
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
