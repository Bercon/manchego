# Future work

Ideas not tried yet, or tried only partly. What was tried, kept or not, is in
[EXPERIMENTS.md](EXPERIMENTS.md); an idea moves there once it is measured.

Each is decided on evidence that beats the noise, as
[EXPERIMENTS.md](EXPERIMENTS.md#comparing-builds) describes: paired arms with
`tools/arms_bench.py`, at equal time where speed is in question, resumed from checkpoints where
the change is to the walks' later steps. `tools/checkpoint_builds.sh` writes fresh checkpoints, and
`--resume` starts from them ([SETTINGS.md](SETTINGS.md#--checkpoints-dir---checkpoint-every-n---resume-file)).

## Where it stands

The written file is a coding of our own, and the search costs its candidates by it
([BROTLI.md](BROTLI.md#the-written-files-own-coding)). What [the experiments on
it](EXPERIMENTS.md#twenty-experiments-on-the-coded-pages-december-2026) say about what is worth trying:

- **Choices the state can't express** hide the largest gains: letting the names reach every legal naming gave more than
  all else together. Look for others first.
- **Moves that ask the page pay.** Its coding says where a copy ends and what a literal costs. A guess from that,
  made 32 times for each candidate costed, beats drawing at random.
- **One good end and a long final stage** beat several ends and several turns, at 20k steps.
- **Gains don't add up.** What helps by 1–3 bytes alone is often worth nothing beside the rest. Measure on the merged code.
- **Steps are the bar.** 36k steps take 1.66 times the time of 20k and save about 7 bytes on a 4 KB page. What costs time has to beat that, in
  the same builds: several ideas looked better than steps until they were compared so.
- **Fixed starts promise too much.** Walks from one start, and the final stage from the encoder's stream, showed three times and more what whole builds gave.

## Next steps

The most promising first, by expected gain against the work and the risk.

| # | Step | Expected gain | Work |
|---:|---|---|---|
| 1 | [A walk's cost nearer the final stage's](#1-a-walks-cost-nearer-the-final-stages) | unknown, perhaps the largest | days |
| 2 | [Many starts for 1 KB intros](#2-many-starts-for-1-kb-intros) | up to 10 bytes on some | hours |
| 3 | [Turns in long builds](#3-turns-in-long-builds) | a few bytes a page at 100k steps | hours, long builds |
| 4 | [Moves in a script with `with`](#4-moves-in-a-script-with-with) | unknown | hours |

### 1. A walk's cost nearer the final stage's

The coding a walk carries is 23–32 bytes above the written one on a 4 KB page, and that gap varies by 2–4 bytes, as much as the pages do. Among the 32
ends of one highway_4k build the walks' cost and the final size have rank correlation 0.23, 0.48 after the polish. So the search picks among its ends half blindly.

### 2. Many starts for 1 KB intros

The start is the same for every seed. From 16 to 32 different ones kornell_box came out 8–12 bytes smaller, on one seed; fluid_dynamics_101 didn't. A small page's
walks are cheap, so it can afford them. 4 KB pages can't.

### 3. Turns in long builds

A coding by the final stage, then a cool round of walks from it, several times. At 20k steps it is level with more steps. At 100k and up, where steps give less, it
isn't measured. The same goes for crossover: names and declarations taken from another walk's end.

### 4. Moves in a script with `with`

Every global of such a script counts as a property that may be the object's, which rules out most orders and operand flips. The script's own names, which the object
doesn't have, could be freed.

## Smaller or less certain

- **Shader locals as module variables:** `float a=e;` in several functions as `a=e;`, with `a` declared once. Before a search it takes 4–11 bytes off three
  examples. With one it isn't measured, nor is what it does to the shaders' speed.
- **Shader numbers printed as nearby ones,** within a tolerance the author sets: 30–60 bytes on knits_n_sips, about a byte on the others. It changes the picture,
  so it needs a comparison of the frames.
- **Page groups swapped in the consistent start:** a byte a page at most.
- **Script locals that are never live together under one name,** as `reuse` does for the shaders: 2–3 bytes on five examples.
- **The guess for PPMd,** and the new moves in the ZIP's walks. They share the freer names: in short searches 23 bytes a
  page smaller, but feenikslintu and incendium 10–32 bigger.
- **Rare symbols removed in the final stage,** aimed at the costliest ones: perhaps half a byte.

## Features

Not about size or speed, in no order:

- **Several top-level script parts,** like the shaders. One part plus `/*@INCLUDE*/` works today; a
  split needs minifying, the name search and the aliases across the parts, then splitting again,
  which Oxc's sequences and joined declarations make unreliable.
- **WebGPU:** extension syntax, `entryPoint` names in the script, `reuse` of untyped `var`s.
- **GLSL:** uniform blocks, arrays of structs, non-literal array sizes, structs inside functions.
- **The costliest source lines:** use the heat map to tell the author which parts of the source cost
  the most.
- **A smaller bootstrap:** the cuts and ideas are in [BOOTSTRAP.md](BOOTSTRAP.md#can-we-make-it-even-smaller).
