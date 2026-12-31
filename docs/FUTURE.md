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
- **Another guess, crossover, a better final stage and freer sharing of names** gave nothing over steps in [the last round](EXPERIMENTS.md#what-was-left-on-the-list-29-december-2026). Its write-ups say what each left untried.
- **A setting is chosen on the search of its day.** The author's names, and drawing moves by their cost in the ZIP's walks, [measured the other way round](EXPERIMENTS.md#what-was-left-after-the-guess-31-december-2026) once the search
  had changed. Measure again what lost to something that is gone.

## What is left

- **The ZIP walks' own settings.** The temperature, the share of the polish's moves and how sharply a move's cost lowers its odds (`HEAT` and `POLISH_MOVES` in `src/search/coded.rs`, `TEMPER` in `src/search/odds.rs`) were chosen
  with Brotli's cost. Try others with PPMd's.
- **Several starts for small ZIP pages.** Brotli's search starts a page under 2 KB from eight; the ZIP's always from one. kornell_box and fluid_dynamics_101 would show it.
- **WGSL locals without a type as choices of the search.** Merged always, they made pages bigger. Let the search merge each pair or not.
