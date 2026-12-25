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

The most promising first, by expected gain against the risk.

| # | Step | Expected gain |
|---:|---|---|
| 1 | [A walk's cost nearer the final stage's](#1-a-walks-cost-nearer-the-final-stages) | unknown, perhaps the largest |
| 2 | [Many starts for 1 KB intros](#2-many-starts-for-1-kb-intros) | up to 10 bytes on some |
| 3 | [Turns in long builds](#3-turns-in-long-builds) | a few bytes a page at 100k steps |
| 4 | [Moves in a script with `with`](#4-moves-in-a-script-with-with) | unknown |
| 5 | [What the format still allows](#5-what-the-format-still-allows) | about half a byte a page, a byte on some |

### 1. A walk's cost nearer the final stage's

The coding a walk carries is 23–32 bytes above the written one on a 4 KB page, and that gap varies by 2–4 bytes, as much as the pages do. Among the 32
ends of one highway_4k build the walks' cost and the final size have rank correlation 0.23, 0.48 after the polish. So the search picks among its ends half blindly.

### 2. Many starts for 1 KB intros

The start is the same for every seed. From 16 to 32 different ones kornell_box came out 8–12 bytes smaller, on one seed; fluid_dynamics_101 didn't. A small page's
walks are cheap, so it can afford them. 4 KB pages can't, or can they? Lets say we run 10min, what is best use of that time to come out with the smallest intro when Brotli encoded (which is super fast I think?).

### 3. Turns in long builds

A coding by the final stage, then a cool round of walks from it, several times. At 20k steps it is level with more steps. At 100k and up, where steps give less, it
isn't measured. The same goes for crossover: names and declarations taken from another walk's end.

### 4. Moves in a script with `with`

Every global of such a script counts as a property that may be the object's, which rules out most orders and operand flips. The script's own names, which the object
doesn't have, could be freed.

### 5. What the format still allows

The final stage chooses the parse, the block types, the context maps and the codes, but where the format has several ways to say the same thing it
mostly takes a fixed one. Bits saved on 26 finished pages, their codings otherwise unchanged:

| Step | Freedom | Now | Measured |
|---|---|---|---|
| A | A switch back to the block type before the last is symbol 0, also where it is the next type; the next type after the last is type 0 (`Split::symbols`) | the next type is always symbol 1, so two types that take turns need two symbols, a bit a switch | 4–5 bits on the 10 pages with three blocks or more, 0 on the rest |
| B | The last block may say it is longer than it is, with a length code another block has | its exact length | 4 bits on 5 pages |
| C | The last distance said as distance symbol 0 instead of by the command; a distance that several symbols name (`distance_symbol`) | the first that fits | 3.4 bits a page, 0–13, changed one copy at a time |
| D | A dictionary word of the same bytes made from another length, or with a larger number whose symbol is in use; words of 2 and 3 bytes | the smallest number, 4 bytes and up | not measured |
| E | A context mode of its own for each literal block type | the encoder's, copied to new types | not measured (one mode for the whole page never paid) |

A and B together, annealed again, kept just those 4–8 bits: cheaper switches led to no more blocks. Their streams decode with Google's decoder.

The plan:

1. **A and B,** in `Split::symbols`, which the walks, the final stage and the writer share; the writer also has to count the last block by the length it says. Tests:
   random splits of 2–5 types written, read back and decoded, never bigger than before; a page with such a stream opened in Chrome and Firefox.
2. **C as a last pass** over the finished coding: rare symbols first, each change measured with the best codes. As moves of the final stage only if the pass gives
   2 bits a page or more, since every `Copy` would have to say its symbols. A distance equal to the last one has to stay symbol 0, or the last distances change.
3. **D offline first:** all words of each place in `Matches` instead of the cheapest, on fixed codings. Kept if the final stage takes them on more than a few pages.
4. **E as a trial** (`change_structure`): a type is given another mode and its contexts clustered anew, with the usual steps to make up for it.
5. **Each measured** with `brotli_probe recode` on the same 27 finished pages, in bits, as a byte hides most of it, then together on fresh builds of the nine
   examples on three seeds. Kept if no page of the fixed ones is bigger for A–C, or the mean gain is over twice its error for D and E, at 1.02× the time or less.

## Smaller or less certain

- **Shader locals as module variables:** `float a=e;` in several functions as `a=e;`, with `a` declared once. Before a search it takes 4–11 bytes off three
  examples. With one it isn't measured, nor is what it does to the shaders' speed.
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
