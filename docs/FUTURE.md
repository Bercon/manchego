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

## What is left

- **The names of the ZIP's WebGPU pages.** Build feenikslintu and incendium with the freer names and without, now that
  [the guess for PPMd](EXPERIMENTS.md#the-guess-for-ppmd-31-december-2026) picks renames. If the freer names still lose, let the walks keep to the
  author's names there, or start some of them from those.
- **Orders of statements and declarations picked by PPMd's guess** without printing the page. Picked by the printed page they cost more than they gave.
- **The settings of PPMd's guess:** 100 renames drawn instead of 32 on all pages, other limits than 32 bits in the polish, and searches of 900k steps and more.
- **A shorter `http` header:** the ideas are in [BOOTSTRAP.md](BOOTSTRAP.md#the-httplistener-header).
