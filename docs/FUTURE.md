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
| 1 | [Many starts for 1 KB intros](#1-many-starts-for-1-kb-intros) | up to 10 bytes on some |
| 2 | [Turns in long builds](#2-turns-in-long-builds) | a few bytes a page at 100k steps |
| 3 | [Moves in a script with `with`](#3-moves-in-a-script-with-with) | unknown |
| 4 | [What the format still allows](#4-what-the-format-still-allows) | about half a byte a page, a byte on some |

### 1. Many starts for 1 KB intros

The start is the same for every seed. From 16 to 32 different ones kornell_box came out 8–12 bytes smaller, on one seed; fluid_dynamics_101 didn't. A small page's
walks are cheap, so it can afford them. 4 KB pages can't, or can they? Lets say we run 10min, what is best use of that time to come out with the smallest intro when Brotli encoded (which is super fast I think?).

### 2. Turns in long builds

A coding by the final stage, then a cool round of walks from it, several times. At 20k steps it is level with more steps. At 100k and up, where steps give less, it
isn't measured. The same goes for crossover: names and declarations taken from another walk's end.

### 3. Moves in a script with `with`

Every global of such a script counts as a property that may be the object's, which rules out most orders and operand flips. The script's own names, which the object
doesn't have, could be freed.

### 4. What the format still allows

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

## More ideas

Twelve that leave the author's source and what the intro does as they are: other choices by the build, the search and the encoder, no annotations to write and no rounding. The most promising
first, by expected gain against the risk. The gains are guesses. What is said to be measured was measured on the finished pages of one 20k build of each of the nine examples: each
edited page got a short final stage, and its size is the written stream's exact bits. No whole build has tried any of them, and gains on fixed pages have promised too much before.

| # | Idea | Expected gain |
|---:|---|---|
| 1 | [A last polish by the written size](#a-last-polish-by-the-written-size) | 1–2 bytes a page |
| 2 | [The shader passes raced in the first round](#the-shader-passes-raced-in-the-first-round) | a few bytes, perhaps more on some |
| 3 | [Fewer names in each other's way](#fewer-names-in-each-others-way) | a few bytes, 12 at most |
| 4 | [Many renames at once, led by the guess](#many-renames-at-once-led-by-the-guess) | 1–4 bytes |
| 5 | [Two near copies made one in one move](#two-near-copies-made-one-in-one-move) | 1–4 bytes |
| 6 | [Arguments that don't matter](#arguments-that-dont-matter) | half a byte a page, 3 on some |
| 7 | [Walks from codings of other shapes](#walks-from-codings-of-other-shapes) | 0–3 bytes |
| 8 | [A guess that learns from the walk](#a-guess-that-learns-from-the-walk) | 0–3 bytes, or the same in less time |
| 9 | [A final stage that aims](#a-final-stage-that-aims) | 0–2 bytes, or the same in less time |
| 10 | [Markup and joins written otherwise](#markup-and-joins-written-otherwise) | half a byte a page, 1–2 on some |
| 11 | [How far the final stage is from the best](#how-far-the-final-stage-is-from-the-best) | 0–2 bytes, or knowing when to stop |
| 12 | [Components in another order](#components-in-another-order) | mostly nothing, 2 bytes at most |

### A last polish by the written size

The walks and the polish cost a page with codes chosen in no time. On the nine pages those are about 80 to 260 bits over the written ones, and the difference isn't the same for every page: an edit that looked 44 bits smaller
was 8 bigger once written. So near the end, moves are kept or turned down partly by chance. Measured: after everything the build does, one more valid change (a rename, or statements of the script joined by
`,` or `;`) still saves 1–18 bits on eight of the nine pages, 8 on average. On three of them it is all the script's joins at once.

After the final stage, cost every rename, flip, choice and join by `follow`, give the best hundred or so a short final stage with the best codes, keep the best, and repeat until none helps. The polish and the
final stage in turns gained nothing, but there the polish still went by the quick codes. The nine probes took under a minute together. Compare with the same time in steps.

### The shader passes raced in the first round

`inline-multi`, `inline-locals`, `float-loops`, `reuse` and `simplify` decide before the search, on a page whose names and orders are still poor, and the walks can't undo most of it. On
INCENDIUM three of them each take about 70 bytes off the page and none, beyond the noise, off the file. So start the first round from several programs (a pass skipped, or its close calls decided the other way) and
let the rounds keep the best ends, as they do now for one program. An end of the first round tells its final size well (correlation 0.76–0.92). The same for Oxc's
option sets was within the noise at 20k steps, for 1.27× the time. So try it at 100k and more, where steps give less.

### Fewer names in each other's way

Measured: all uses of one letter written as another, whether the scopes allow it or not. The best such merge saves 8–95 bits a page, over 50 on seven of the nine. Almost all of them
are names that conflict; of the few merges that are valid, the best save 18 and 7 bits on two pages. So the conflicts cost bytes, and two things would lift some:

- **`reuse` as a move.** Two locals of one type that are never live together may share one declaration. The pass decides that once, before the search; as a choice for each pair, like
  `inlines`, the search could join and part them.
- **A letter emptied in one move:** each symbol that has it gets the best other letter its scopes allow. One at a time the first renames only cost, as the letter's code is paid for until
  its last use is gone.

### Many renames at once, led by the guess

A guess takes 0.3 µs and a costed candidate about a thousand times that, but the walks use the guess for one rename at a time. It could lead a small search of its own: take the names of one function away, give them back
one by one as the guess likes best, change them a few hundred times by the guess alone, and only then cost the page. Two random moves at once and rotations of three names lost, but nothing chose those. The guess
adds up less well the more names change, so start with 3 to 6. Measured: two locals of a function trading names, which is always valid, save 13 bits at best on feenikslintu and at most 2 on the
others, so the larger changes have to bring the gain.

### Two near copies made one in one move

Two statements alike but for names, operand order and swizzle letters become one long copy only when all of it is changed, and each change alone may cost bits. Pick two stretches with the same tokens
once names are masked (`search::clones` finds them), and make one like the other in every way the scopes allow, as one candidate. Renames for one
copy and for a cluster of names both paid, and this is the next larger step. Its share has to be small: clusters are costly too.

### Arguments that don't matter

WebGL takes several values where the result is the same: `bufferData`'s usage (35040, 35044 or 35048), the corners of a triangle that covers the screen, and `0` for `false`, which Oxc writes as `!1`. Measured on
the seven WebGL pages: `!1` as `0` saves 23 bits on highway_4k (the one page that has it, where `!` is rare), another triangle 11 on knits_n_sips and 1–5 on five others, another usage 1–4. Small, but sure: a table of such arguments,
each a hidden choice like the number spellings. The build has to see that the triangle's corners are only used as the position, and that the shaders don't read it for anything else.

### Walks from codings of other shapes

All walks start from one coding, and they never change its block types and context maps; the final stage does, once the page is fitted to them (from 200k steps also a short one between the rounds). Changing them during the walks gained nothing. Not tried: walks
that each start from a coding of another shape (few literal trees or many, one command type or three), made by short final stages that are held to it. The first round's ends then say which shape suits the
page, for no more steps than now.

### A guess that learns from the walk

The guess that picks one rename of 32 has fixed prices for a copy that breaks or joins, and a correlation of 0.72–0.80 with the cost. But each candidate costed is also a measurement of the guess. A few
weights (literals, copies broken, copies joined, length, how often the name is used) fitted as the walk goes would suit the page and the stage of the search. First offline: record guesses and
costs of real walks, fit on the first half and test on the second. Under 0.85 it isn't worth building.

### A final stage that aims

Its changes are drawn at random over the page. The page search gained by drawing moves by what they cost: 6.5% of them then improved the page, against 0.7%. The final stage could keep count of where changes were taken lately and what kind they were, and
draw more of those. Three times its steps save 1.9 bytes, so that is about what can be had, or the same size in a third of the time.

### Markup and joins written otherwise

The search doesn't touch the case of tags and attributes, the order and spaces of CSS declarations, or the script's joins all at once. Measured, the best change on each page: `ID=` for `id=` 8 bits on core_critical, a space in
the CSS or another order of it 2–4 on three pages, all the script's joins as `,` 14, 8 and 8 on three. The joins one by one are in the search already, so all of them, or all of one function, would be a group move of the polish.

### How far the final stage is from the best

Nobody knows what is left after it. With the codes, block types and maps held, the best parse is a shortest path, but the last four distances are part of
the state, and `parse` keeps one way to each place. Keeping several with different last distances gives a better parse, or shows that there is none. A lower bound on one page would tell whether to
work on the final stage at all.

### Components in another order

Which component of a local vector holds what is as free as its name, where every use is by component. Measured without asking whether it is allowed: one variable's letters traded save 15 and 18 bits on two pages and
6 or less on the other seven, and the constructors would have to change as well. Sums over components (`dot`, `length`) may round differently in another order, so vectors in those stay as they are.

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
