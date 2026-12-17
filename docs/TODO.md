# TODO

The work that follows from the [review](review/README.md), so nothing is forgotten. Each item has
an id used in commits, settings and benchmark arms. **How to run** gives the capability that exists
in the code; **First look** is what the implementer saw in a quick untimed check (not a result). When
an item has run properly it moves to [EXPERIMENTS.md](EXPERIMENTS.md) (measured) or into the
defaults (kept).

Every capability is off by default except S1 (the same streams, proven): with default settings the
pages are byte for byte those of commit 6a1140f (checked on `--no-search` builds of the nine
examples, fixed-seed 2k searches and resumed checkpoints). Settings are in
[SETTINGS.md](SETTINGS.md#experimental) and `manchego.template.yaml`.
U = untimed (sizes, counts, rank correlations: can run beside other benchmarks), T = timed (needs a
quiet machine).

Benchmarks run from the repository root. `CP` below is a checkpoint directory of the polish
benchmark (`../manchego/build/polish_bench/checkpoints`, `<seed>/<example>/step_<N>.json`); use
absolute `--output.dir` paths, which are otherwise relative to the example's folder.

## How to decide (M3)

Paired arms. Report the best walk's total, the mean walk's total and the sign split (arms_bench
prints all three). A win needs at least 19 of 27 untied builds (p ≈ 0.05) or about two standard
deviations in total: about 28 bytes over 27 builds resumed for 20k steps, 40 resumed for 150k, 70
fresh. Under that a result is *unresolved*. Blocks of the seven 4K intros (`--examples 4k`), up to
four seeds; the 1K intros only for start and encoder changes. Speed changes at equal wall time.

## Method

| id | what | how to run | first look |
|---|---|---|---|
| M1 | Fresh fine-grained checkpoints of today's search, with each walk's current state beside its best; re-run the offline analyses on them | `--checkpoints DIR --checkpoint-every 12500` on 200k builds (`--checkpoint-every 2500` at 20k); checkpoints now hold `current` | |
| M2 | A/A calibration: the same code twice, different and same seeds | `python tools/arms_bench.py --out target/arms/aa --arm a= --arm b= --resume-dir CP --at 50k --steps 20k --examples 4k --seeds 0,100,200` (and with different `--seed` offsets) | |
| M4 | Benchmark runner for arms | `tools/arms_bench.py` (`--arm NAME=ARGS`, fresh `--steps` or `--resume-dir/--at`, `--seeds`, `--examples 4k\|all\|list`, `--common`); `--debug walks` prints every walk's cost and steps | done |

## Speed

| id | what | how to run | first look |
|---|---|---|---|
| S1a | Bytes a Brotli call allocates, zeroes and fills | `target/release/brotli_probe alloc PAGE...` | 1.9–3.9 MB a call before S1 |
| S1 | No redundant clearing in a Brotli call (**on**, same streams) | time with `tools/build_variants.py time` against a build of 6a1140f | 3.8 → 1.6 MB (incendium), 2.0 → 0.4 MB (kornell_box) a call; untimed |
| S2a | Probe: one Zopfli pass from a fitted cost model against three passes | `brotli_probe fixed-model examples/EX CP/0/EX/step_200000.json --walks 3 --moves 100` | kornell_box: Spearman 0.51–0.88 (mean 0.74), −0.15% size, ~0.68 of the time: below the 0.95 the plan asked for |
| S2 | The fitted model in the walks | `--experimental.fixed_model_passes 1` | works; rebuild gives the same file |
| S3 | Profile core_critical (3.6× slower per step than highway_4k) | `--debug profile` on a resumed core_critical, quiet machine | |
| S4 | Build settings | `python tools/build_variants.py build --checkpoints CP/0`, then `time --checkpoints CP/0` | fat LTO measured even earlier (Cargo.toml) |
| S5 | Don't-look bits for the mid-walk polish (minimal: the full polish still certifies) | `--arm base= --arm dl="--experimental.dont_look true" --steps 20k` | not faster on a short young walk |
| S6a | Exact acceptance counts | `--resume CP/0/EX/step_100000.json --steps 4k --debug moves` | |
| S6 | Speculative costing: k candidates of one parent | `--arm base= --arm spec8="--experimental.speculative 8 --walks 4"`; at equal steps `--arm q1="--queue 1" --arm spec4="--experimental.speculative 4"` | same pages on 3 and 8 threads |
| S7 | Adaptive stop | `--arm base= --arm stop05="--experimental.adaptive_stop 0.5" --steps 200k --examples all`, or offline on M1 | |
| G1 | GPU Brotli encoder prototype | `cd experiments/gpu_brotli && cargo run --release --bin bench` ([README](../experiments/gpu_brotli/README.md)) | works, bit-exact with its CPU reference; 30–53k pages/s optimal parse; 10% bigger than q11, ranks moves at 0.19–0.68 against q11: no use to the search as it is |

## Bytes

| id | what | how to run | first look (`--steps 1`, ten examples, default 29,691) |
|---|---|---|---|
| N1 | Shader name alphabet | `--opt.name_alphabet frequency\|lower_first\|frequency_lower_first` | frequency −10, lower_first +24, both −3 |
| N2 | Letters in the state, letter-swap moves (polish is slow: ~52 swaps per used letter) | `--opt.letter_moves 0.1` | −111 (core_critical's `--steps 1` 160 s against 18 s) |
| E1–E5 | Encoder: splitter rounds, keep best pass / damping, splitter seed, context literal costs, context map search | `brotli:` settings `splitter_rounds`, `keep_best_pass`, `zopfli_damping`, `splitter_seed`, `context_literal_costs`, `context_map_search`; fixed pages: `python tools/encoder_probe.py OUT --checkpoints CP --step 200000`, or `brotli_probe sizes -e 'YAML' PAGE...` | on 4 pages: context map search −111 bits, keep best −16, damping and context costs bigger, rounds and seed no change |
| E6 | Census of encoder state shared after a move | `brotli_probe census examples/EX CP.json --moves 100` | kornell_box: match lists equal to 53% of the page, pass 1 56%, passes 2–3 36–38% |
| P1 | Mid-walk polishes: count, rounds, on stagnation | `--arm base= --arm parts8="--experimental.walk_parts 8" --arm parts16="--experimental.walk_parts 16" --arm parts8r1="--experimental.walk_parts 8 --experimental.mid_polish_rounds 1" --arm stag1k="--experimental.stagnation_polish 1000" --steps 20k` | |
| P1s | Slack after the polish; polish the current state | `--arm base= --arm slack8="--experimental.polish_slack 8" --arm current="--experimental.polish_current true" --resume-dir CP --at 50k --steps 20k` | |
| P2 | Mildest ascent out of the final optimum | `--arm base= --arm ma10="--experimental.mildest_ascent 10 --experimental.mildest_keep true" --resume-dir CP --at 200k --steps 0 --common "--polish" --examples all` | needed a tabu on the moved part; nothing better on two 200k pages |
| P3 | Wide polish part way | `--arm base= --arm wide_half="--experimental.mid_polish_wide half" --resume-dir CP --at 100k --steps 100k` | |
| R1 | Argument flips; `*.5` / `/2.` | `--opt.rewrites arg_flips`, `halves`, `arg_flips,halves` (halves adds nodes: old checkpoints don't load with it) | arg_flips −16, halves −8, both −26 |
| O1 | Start sort rules | `--opt.start_rules shared_first`, `decl_order` (measure with `--steps 1`, not `--no-search`) | shared_first −11 (incendium only); decl_order never kept |
| L1 | Exhaustive name neighbourhoods in the wide polish (window version: rotations of three module names within W ranks, three local groups sharing a function) | `--arm base= --arm cyc8="--experimental.name_cycles 8" --resume-dir CP --at 200k --steps 0 --common "--polish" --examples all` | highway_4k 200k: 3589 against 3591 |

All arms commands start with `python tools/arms_bench.py --out target/arms/<name>`.

## Next

1. When the machine is quiet: M2, then M1 (they set the noise and refresh the offline analyses).
2. Untimed now: the encoder probe over all checkpoints (E1–E5), S2a on the 4K intros, N1/N2/R1/O1
   as `--no-search`/`--steps 1` then 27-build arms.
3. Timed: S1 and S4, S3, then N2, P1, R1, P3, S6, S5, L1 by arms.

## Later, from the reports

- A Weibull fit of the best of n walks per example (what more machines would give), on M1's data.
- The copy-graph component count over the parts two walks differ in (would reopen crossover).
- Valley profiles from a polished state (lit_search E6), only if P2 finds better pages.
- Several arrivals per position in the Zopfli parse; a peephole pass after the parse (packers_native 6–7).
- Shader Minifier's rewrites as per-site choices: reassignment merging, declaration grouping, `for` init/increment (packers_web E8).
- Metablock boundaries at the page's region boundaries (packers_native 5).
- R1's later rules: spec-equal builtin spellings filtered by "creates an existing 6-token run" (lit_rewriting rules 3, 4, 9).
- L1 with copy-linked groups and groups of four; N1's reverse-alphabet control arm.
- S2 keeps model and real costs mixed in a walk's history and best cost (only reported numbers are affected).
