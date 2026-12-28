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

What the last round of experiments left open, the most promising first. The gains are guesses, and leads from finished pages have promised three times and more what whole builds gave.

| # | Step | Expected gain |
|---:|---|---|
| 1 | [Shared script names where they pay](#shared-script-names-where-they-pay) | 4–6 bytes on two of nine pages |
| 2 | [A longer final stage, or a better one](#a-longer-final-stage-or-a-better-one) | up to 3 bytes a page |
| 3 | [A guess that knows more](#a-guess-that-knows-more) | 0–3 bytes, or the same in less time |
| 4 | [Walks that share what they found](#walks-that-share-what-they-found) | a few bytes a page at 100k steps |
| 5 | [Between 1 KB and 4 KB](#between-1-kb-and-4-kb) | unknown |

### Shared script names where they pay

Script variables that are never live together may share a name. That takes 20 bytes off core_critical, but newton_protocol and knits_n_sips end 4–6 bytes bigger with it than without. So a search with more choices ends worse there, and the
walks that keep the names apart in all rounds but the last don't save it. Not tried: a few walks that never share and come to the end on their own, with the smaller page written; or a look at which shared
names those two pages end with, and what parting them saves.

### A longer final stage, or a better one

Ten times the steps of the final stage save another 23 bits a page, on 25 of 27 finished pages, so it doesn't end at the best coding. Parsing the whole page again takes part of that. What is left is in the block types, the context maps and the
codes, which change together with the parse. Its aimed changes, more steps with fewer windows and other shapes to start from gave nothing. Not tried: the whole-page parse inside the stage, on the ends of its rounds, with
the time taken from the last of them; and trees merged or parted with the parse made anew at once instead of in small steps.

### A guess that knows more

The guess picks one rename of 32. Its pick costs 15.7 bits on average, where the cheapest of the 32 costs 1.7. Ten weights fitted to random renames of the page at hand pick one of 9.8. Fitted on what the walk costs anyway they are no better than
the fixed ones, so a fit needs renames costed for it alone, about an eighth more candidates. Not tried in a build: the weights fitted once a round on a few hundred random renames, or fixed ones fitted over many pages.

### Walks that share what they found

All walks of a round start from the best ends of the one before, whole. Names and declarations of one end put into another (crossover) are unresolved at the default 20k steps: 3.4 ±1.7 bytes smaller on some seeds, 1.0 ±2.0
on another. Not tried: more seeds, and builds of 100k steps and more. Merging walks part by part lost on the older search, where the children started 17–40 bytes behind. Turns of the final stage and cool walks lost too, so steps are what it has to beat.

### Between 1 KB and 4 KB

Pages up to 2 KB get eight starts, larger ones one. The examples have none between 0.9 and 3.3 KB, so the limit is a guess. An example of 2 KB or two would tell, and also whether the settings
chosen on the nine examples hold for others.

## Smaller or less certain

- **The guess for PPMd,** and the new moves in the ZIP's walks. They share the freer names: in short searches 23 bytes a
  page smaller, but feenikslintu and incendium 10–32 bigger.
- **Rare symbols removed in the final stage,** aimed at the costliest ones: perhaps half a byte.
- **Styles that a script assigns whole,** written otherwise as the markup is: 4 bits on one of 12 pages.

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
