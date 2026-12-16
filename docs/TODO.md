# TODO

The work that follows from the [review](review/README.md), so nothing is forgotten. Each item has
an id used in commits, settings and benchmark arms. **Code** says whether the capability to run the
test exists; **Result** is filled in when it has run, and the item then moves to
[EXPERIMENTS.md](EXPERIMENTS.md) (measured) or into the code's defaults (kept).

Every capability is off by default: with default settings the pages stay byte for byte the same.
U = untimed (sizes, counts, rank correlations: can run beside other benchmarks), T = timed (needs a
quiet machine).

## How to decide (M3)

Paired arms. Report the best walk's total, the mean walk's total and the sign split. A win needs at
least 19 of 27 untied builds (p ≈ 0.05) or about two standard deviations in total: about 28 bytes
over 27 builds resumed for 20k steps, 40 resumed for 150k, 70 fresh. Under that a result is
*unresolved*. Blocks of the seven 4K intros, up to four; the 1K intros only for start and encoder
changes. Speed changes at equal wall time.

## Method

| id | what | kind | code | result |
|---|---|---|---|---|
| M1 | Fresh fine-grained checkpoints of today's search: 27×200k every 12.5k, 27×20k every 2.5k, with each walk's current state as well as its best; re-run the offline analyses (own_findings, allocation policies, the landscape study) on them | T, ~8 h | | |
| M2 | A/A calibration: the same code twice from the 50k checkpoints for 20k steps, different seeds and the same seeds | T, ~2 h | | |
| M4 | A benchmark runner for arms (fresh or resumed, per-walk costs, the M3 statistics) | — | | |

## Speed

| id | what | kind | code | result |
|---|---|---|---|---|
| S1a | Count the bytes a Brotli call writes (allocations, fills) | U | | |
| S1 | No redundant clearing in a Brotli call: the pool's zero-fill and the H10 bucket table; reset only the buckets used. Same streams | T | | |
| S2a | Probe: a Zopfli cost model fitted to a state, one pass per candidate; rank correlation and size against three passes on random moves from checkpoints | U | | |
| S2 | The fixed model in the search, refitted at each mid-walk polish, in the cache key, stored with the walk | T | | |
| S3 | Profile core_critical (3.6× slower per step than highway_4k) | T | | |
| S4 | Build settings: `target-cpu=native`, PGO, fat LTO, mimalloc | T | | |
| S5 | Faster mid-walk polish: don't-look bits (moves on parts the quarter changed first) | T | | |
| S6a | Exact acceptance counts of the walks | U | | |
| S6 | Speculative costing: k candidates of one parent, the rest dropped after an acceptance | T | | |
| S7 | Adaptive stop: end when the best gained under θ in the last doubling | T / offline on M1 | | |
| G1 | GPU Brotli encoder prototype (wgpu): one page per thread or workgroup, valid streams, throughput and size against rust-brotli | T | | |

## Bytes

| id | what | kind | code | result |
|---|---|---|---|---|
| N1 | Shader name alphabet: by the page's character frequency; lower-case two-letter names before upper case | U then T | | |
| N2 | The alphabet in the state: a move swapping a used letter with an unused one, also in the quick polish | T | | |
| E1 | Encoder: splitter rounds 3 against 10 | U | | |
| E2 | Encoder: keep the smallest Zopfli pass, not the last; optionally damped cost updates | U | | |
| E3 | Encoder: the spread over the block splitter's random seed | U | | |
| E4 | Encoder: literal costs from the coder's own contexts | U | | |
| E5 | Encoder: local search of the literal context map | U | | |
| E6 | Encoder: census of identical state after a move (closes incremental costing) | U | | |
| P1 | Mid-walk polishes: 8 and 16 parts; a one-round polish; polish on stagnation | T | | |
| P1s | A slack of δ bits above the polished cost (8-bit arm only); polish the current state instead of the best | T | | |
| P2 | Mildest ascent out of the final optimum: the least-worsening moves, each quick-polished (diagnostic on the 27 final pages) | U | | |
| P3 | The wide polish part way on long builds | T | | |
| R1 | Argument flips of `min`, `max`, `dot` as choices; then `*.5` / `/2.` | T | | |
| O1 | Consistent-start sort rules: "most shared statements first"; one declaration order across shaders | U (`--steps 1`) then T | | |
| L1 | Exhaustive search of small name-group neighbourhoods in the wide polish | T | | |

## Later, from the reports

- A Weibull fit of the best of n walks per example (what more machines would give), on M1's data.
- The copy-graph component count over the parts two walks differ in (would reopen crossover).
- Valley profiles from a polished state (lit_search E6), only if P2 finds better pages.
- Several arrivals per position in the Zopfli parse; a peephole pass after the parse (packers_native 6–7).
- Shader Minifier's rewrites as per-site choices: reassignment merging, declaration grouping, `for` init/increment (packers_web E8).
- Metablock boundaries at the page's region boundaries (packers_native 5).
