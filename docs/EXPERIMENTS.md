# Experiments

What was measured, what didn't pan out, and why the current design is what it is. Each entry has
enough to try it again. Sizes are `.cmd` bytes. Most search experiments ran on INCENDIUM, whose search
varies by about ±10 bytes with the seed, so a difference under that needs many seeds.

Ideas not tried yet are in [FUTURE.md](FUTURE.md). The settings of the search experiments of
December 2026 that were not kept (`experimental.walk_parts`, `polish_slack`, `speculative`,
`dont_look`, `name_cycles`, `opt.name_alphabet`, `opt.rewrites`, `opt.start_rules` and others) were
removed; each entry says what it did. Of the tools and files named here, `--merge` with
`tools/merge_bench.py` and the heat credit in `src/search/credit.rs` are gone too.

## What the measurements established

These shaped the search at Brotli's cost (`search.cost: brotli`), the only one until December 2026:
independent walks, a short queue, depth over breadth. [The search at the final
coding](#searching-at-the-final-coding-december-2026) keeps what they say about pages (many separate
funnels, a consistent start, nothing left for single changes at the end) and overturns what they say about
costs: a cheaper cost that is exact for a stream that exists does stand in for a quality-11 call, a
stronger encoder on the final file does pay, annealing beats DLAS, and many short walks are as good
as few deep ones.

- **Brotli is 90–94% of a candidate's time.** Printing, cloning and the rest are under 10%. Inside
  Brotli quality 11, the Zopfli shortest path is two thirds of a call and match finding at most
  18%; writing the bitstream and (pooled) allocation are 1% each. The C encoder isn't faster.
- **Cheaper Brotli can't stand in for the real cost.** Quality 9 or 10, or one mode at quality 11,
  rank candidates badly against the real cost (rank correlation 0.36–0.88).
- **Costing only the generic mode in the search** doubles the steps per second and gave smaller
  results. The written file tries both modes.
- **Costing only the generic mode in the polish too** gave the same pages on the nine examples
  (generic always won) in 20% less build time; the polish shares the search's cost cache.
- **A quarter to a third of the candidates are pages already costed,** mostly the parent's own
  page. A cache answers those, and a move that changes nothing is drawn again up to 3 times:
  16–25% more distinct pages per second, 8–11 bytes smaller on short builds.
- **The landscape is multi-funnel.** Ten independent searches end as far from each other as from
  the start, and a better one is no closer to the best. Along random walks, the cost's
  autocorrelation is 0.65 after one move, falling below 1/e after 20–30 moves. So independent
  searches pay and recombining them shouldn't.
- **Stale candidates cost about 22 bytes.** At 80k steps, a queue of 32 averaged 3988 on INCENDIUM,
  a queue of 8 3974 and a queue of 4 3966. Queues of 1, 2 and 4 are even per step. On today's
  search a longer queue with fewer walks pays at the same machine: see [Re-measured on today's
  search](#re-measured-on-todays-search-december-2026).
- **Depth beats breadth.** At queue 4, a walk's mean by steps: 10k 3985, 20k 3977, 40k 3971, 80k
  3966, still improving. At the same machine time, one 80k walk (mean 3966) beat the best of eight
  10k walks (3976–3979), and 8 walks of 40k (3971) beat 16 of 20k (3977).
- **What pays is reaching the bottom of a walk's funnel.** The consistent start (−136 bytes), the
  mid-walk polishes (−192), costing in bits (−35), the wide polish (−61 at 200k) and the mildest
  ascent (−29) all take a walk further down where it already is; kicks, restarts, recombination
  and two-move candidates, which leave the funnel, lost. The walks are iterated local search: DLAS
  as the perturbation, the quick polish as the local search, accepting only better polished states.
- **The funnels are deep, separate, set early and differ mostly in the names.** A walk's own 25k
  state is the nearest to its 200k state in 210 of 216 walks; choices, orders and flips stop
  changing between walks by 25k, while names keep moving to 200k; two walks share about as little
  of their name assignments as random orderings would, and the best walk is no nearer the others
  than chance (no big valley).
- **At the end every neighbourhood tried is exhausted.** After the wide polish of a 200k walk no
  single, pair, group or relocation move improves. New gains need new moves (new spellings,
  searched letters, larger exhaustive groups) or a different encoder.
- **The cost is exact or useless.** No stand-in for a quality-11 call has ranked candidates well
  enough (quality 9 and 10, the heat credit, a fixed Zopfli model at 0.12–0.72), and after an edit
  at most 17–19% of a call could be reused ([review/lit_compression.md](review/lit_compression.md)).
- **The search fits the page to the encoder that costs it.** A stronger encoder run only on the
  final file gains 0–1 byte on a searched page ([BROTLI.md](BROTLI.md)).

### At the final coding

The written file is a coding of our own, and the search costs its candidates by it
([BROTLI.md](BROTLI.md#the-written-files-own-coding)). What the experiments on it, from [the first
twenty](#twenty-experiments-on-the-coded-pages-december-2026) on, say about what pays:

- **Choices the state can't express** hide the largest gains: letting the names reach every legal naming gave more than
  all else together.
- **Moves that ask the page pay.** Its coding says where a copy ends and what a literal costs. A guess from that,
  made 32 times for each candidate costed, beats drawing at random.
- **One good end and a long final stage** beat several ends and several turns, at 20k steps.
- **Gains don't add up.** What helps by 1–3 bytes alone is often worth nothing beside the rest. Measure on the merged code.
- **Steps are the bar.** 36k steps take 1.66 times the time of 20k and save about 7 bytes on a 4 KB page. What costs time has to beat that, in
  the same builds: several ideas looked better than steps until they were compared so.
- **Fixed starts promise too much.** Walks from one start, and the final stage from the encoder's stream, showed three times and more what whole builds gave.
- **Another guess, crossover, a better final stage and freer sharing of names** gave [nothing over steps](#what-was-left-on-the-list-29-december-2026).
- **A setting is chosen on the search of its day.** The author's names, and drawing moves by their cost in the ZIP's walks, [measured the other way round](#what-was-left-after-the-guess-31-december-2026) once the search
  had changed. Measure again what lost to something that is gone.

## Comparing builds

The seed noise is larger than most of what is left to gain, so every comparison is paired: the
arms build the same examples on the same seeds (or resume the same checkpoints), one after
another, with `tools/arms_bench.py`. `tools/checkpoint_builds.sh` writes fresh checkpoints, and `--resume`
starts from them ([SETTINGS.md](SETTINGS.md#--checkpoints-dir---checkpoint-every-n---resume-file)). It reports per arm the final pages' total, the best walk's
and the mean walk's (before the polish), and against a baseline the paired difference and the
sign split of the builds with its p-value.

- **The noise, measured.** The same code on other seeds (from the 50k checkpoints for 20k steps,
  the seven 4K intros, three seeds) came out +2 bytes over 21 builds (10 smaller, 1 the same, 10
  bigger), with a paired difference of 6.9 bytes a build (at most 21). Read offline from the
  checkpoints, two arms of 27 fresh builds differ by 17–20 bytes (one standard deviation) on the
  best walk and 11–12 on the mean of the eight walks.
- **What counts.** A result needs about two standard deviations in total or a clear sign split
  (19 of 27 untied builds is p ≈ 0.05): about 60 bytes over 21 resumed 20k builds, 70 over 27
  fresh ones. Under that it is unresolved, not zero; add seeds (four times the builds halve the
  effect that shows). Most "no effect" results before December 2026 used a 10-byte rule and are
  unresolved rather than zero, though even if real they are under a byte a build.
- **Blocks.** A seed is a block of the seven 4K intros; the two 1K intros only for start, name
  and encoder changes, where they move.
- **At equal time.** A change that costs time is compared with the default given that time in
  steps (`--arm base25k="--steps 25k"`): at 20k steps, 25k steps alone are 133 bytes smaller over
  54 fresh builds.
- **Old conclusions.** Several were measured before costing in bits, the consistent start,
  relocations and the mid-walk polish, and mostly on INCENDIUM. The queue length, walks against
  their length, the Zopfli settings and the 20k default were measured again on today's search
  (below); the DLAS history on short builds and restarts were not.

### Re-measured on today's search (December 2026)

Fresh builds of the nine examples on seeds 0, 100 and 200 (27 per arm), against the default of the
time (8 walks at queue 4, 20k steps: 85,528 bytes in 2,674 s):

| Arm | Bytes | Smaller / same / bigger | p | Time |
|---|---|---|---|---|
| 10k steps | +165 | 4 / 3 / 20 | 0.002 | 0.75× |
| 40k steps | −87 | 16 / 4 / 7 | 0.09 | 1.50× |
| 16 walks at queue 2, 10k steps | +51 (mean walk +97, p 0.002) | 12 / 1 / 14 | 0.85 | 1.46× |
| 4 walks at queue 8, 40k steps | +7 (mean walk −103, p 0.02) | 14 / 0 / 13 | 1.0 | 0.78× |
| 4 walks at queue 8, 50k steps | −35 (mean walk −169, 24 / 0 / 3, p < 0.001) | 13 / 5 / 9 | 0.52 | 0.91× |
| Stock Brotli settings (Zopfli passes 2, refining 100) | +225 | 7 / 1 / 19 | 0.03 | 0.77× |

- **The 20k default holds.** Halving the steps costs 165 bytes for a quarter of the time;
  doubling them saves 87 for half as much again.
- **Fewer, longer walks at queue 8 match the default in 22% less time,** with better walks.
  At about the same time, 10k steps were 165 bytes bigger. At 50k steps (a later run of the same
  27 builds against the same default) they were 35 bytes smaller in 9% less time, with the walks'
  mean before the polish 169 bytes smaller on 24 of the 27. A queue of 8 keeps a walk's 8 threads
  busy, at some staleness; 4 walks of 40k are deeper than 8 of 20k.
- **At 200k the default holds, so it stays.** 4 walks at queue 8 for 400k steps against the
  default's 200k (the same 27 builds, with the early stop; 11,495 s against 11,398, the time
  matched on two examples beforehand) were 74 bytes bigger (7 smaller, 5 the same, 15 bigger,
  p 0.13), though the walks' mean before the polish was 44 smaller (15 / 12, p 0.70). The four
  walks' best are no better than the eight's: the wide polish picks its three from fewer walks,
  and at 200k a walk's depth no longer makes up for that. Queue 8 wins only on short builds.
- **Where depth stops beating breadth, read from the checkpoints:** about 50–60k steps. From
  the 8 walks of each of 27 fresh builds (20k and 200k, three seeds, the nine examples), the best
  of the 8 walks at L steps against the best of 4 of them (every subset of 4, averaged) at 2L,
  the same machine time: 4 at 2L are smaller by 125–285 bytes up to L = 50k, then by only 61–90
  from 62.5k to 100k, as the walks flatten. The mean of the best 3, which the wide polish takes,
  narrows the same way (−88 to −135 up to 50k, −24 to −39 from 62.5k). These are walks at queue
  4; real queue-8 builds came out about 70–90 bytes worse than this stand-in at both lengths
  measured (−48 on the best walk at 20k, +48 at 200k, where it predicts about −130 and −20), so
  the two cross where it shows about −75: between 50k and 62.5k steps of the default.
- **So `search.queue` is `auto` by default:** queue 8 with half the walks, each making more steps
  than asked (2.5 times at first, refitted below), for builds of 50k steps or fewer; queue 4 above
  that. Checked at 2.5 times on fresh builds (the same 27), against `--queue 4` at the same
  `--steps`:

  | Steps | Bytes | Smaller / same / bigger | p | Mean walk | Time |
  |---|---|---|---|---|---|
  | 20k | −77 (85,500 against 85,577) | 13 / 2 / 12 | 1.0 | −129 (22 / 5, p 0.002) | 0.96× |
  | 50k | −57 (85,405 against 85,462) | 12 / 4 / 11 | 1.0 | −99 (20 / 7, p 0.02) | 1.13× |

  Smaller in total at both, with the walks better on most builds, though the final pages split
  evenly. At 20k the time matched (the small examples slower, up to 1.26×, the big ones faster);
  at 50k the deeper walks took 1.13× on the whole. Queue 4's own gain from 20k to 50k (115 bytes for 2.5 times the steps) puts 13% more time
  at about 15–20 bytes, so auto still comes out ahead at equal time there.
- **The steps that take queue 4's time are a line, not a multiple:** 1.85 × steps + 15k a walk. A
  build's time is a part that grows with the steps and a part that grows only with the walks
  (their polishes): over the nine examples 908 s + 52.4 s per 1k steps for 8 walks at queue 4, and
  469 s + 28.2 s for 4 at queue 8 (three seeds; fitted to the 20k and 50k builds above). Builds of
  2k and 5k on another seed agreed: 17.4k and 23.9k steps a walk took queue 4's time, where the
  line says 18.7k and 24.3k. At most 10 times the steps asked, so `--steps 1` still hardly
  searches. Checked on fresh builds of three seeds it wasn't fitted to (400, 500, 600; 27 builds
  per arm), against `--queue 4`:

  | Steps | Steps a walk | Bytes | Smaller / same / bigger | p | Mean walk | Time |
  |---|---|---|---|---|---|---|
  | 5k | 24.3k | −241 (84,380 against 84,621) | 24 / 0 / 3 | < 0.001 | −325 (26 / 1) | 1.06× |
  | 20k | 52k | −117 (84,271 against 84,388) | 17 / 3 / 7 | 0.06 | −210 (24 / 3) | 0.99× |
  | 50k | 107.5k | −12 (84,198 against 84,210) | 13 / 0 / 14 | 1.0 | −125 (19 / 8) | 0.99× |

  The shorter the build, the more it gains; at 50k the two are level, as the checkpoints
  predicted, so the switch there costs nothing either way. The time matches in total, not for each
  page: small pages take longer (fluid_dynamics_101 1.61× at 5k, 1.15× at 50k), those with long
  polishes less (newton_protocol 0.82× and 0.92×).
- **A queue of 2 with 16 walks lost:** slower than its steps suggest (the walks' polishes and tail
  multiply with the walks) and worse walks.
- **The Zopfli defaults hold:** stock settings lose 225 bytes, more than fewer steps at the same
  time.

### Searching at the final coding (December 2026)

The written file is no longer the encoder's stream but a smaller coding of the page
([Brotli encoder](#brotli-encoder), [BROTLI.md](BROTLI.md#the-written-files-own-coding)). The search
now costs its candidates by it (`search.cost: coded`, the default): a state keeps its page's coding, and a
candidate's cost is the exact size of its parent's coding carried over to its page. It is the largest gain
in these notes. Fresh builds of the nine examples on three seeds, 27 a row, against the version before both (the
encoder's stream searched and written):

| Search | Steps | Bytes, 27 builds | Against the first | Smaller on | Build time |
|---|---:|---:|---:|---:|---:|
| Brotli's cost, the version before | 20k | 84,335 | | | 1,935 s |
| The final coding (the default) | 20k | 82,393 | −1,942 (−72 a page) | 27 | 356 s |
| The final coding | 100k | 82,103 | −2,232 (−83 a page) | 27 | 1,224 s |

The default build is smaller by 15–108 bytes a page, and 100k steps beat 20k on 26 of the 27. Builds of 200k
steps by the old search (the same seeds, 11,398 s) came to about 83,974 bytes, so a default build now is 59 bytes a
page smaller than those, in a thirtieth of the time. (They were made with the `http` bootstrap; 45 bytes each
are taken off for the default one.) Longer builds level off: before the ordering rule below, seed 0 gave 27,350 bytes
over the nine at 200k steps against 27,359 at 100k. Most of the gain is the search's: written
with the final coding, a page searched at Brotli's cost is only about 5 bytes smaller.

**An ordering rule it needed.** The first version's pages were invalid in 17 of 49 WebGL builds
(all 7 of virgo_1302's): a declaration's relocation could put `precision highp float;` or `precision highp
sampler3D;` behind what it is for, and Chrome then refuses the shader. The hole was older, but only the wide polish
made that move, and seldom to that effect; the new walks make it all the time. The rule is in the declarations' dependencies now
(`keep_precisions` in `state.rs`), with a test, and `tools/shader_check.py` compiles built pages in Chrome. The
table above is of builds with the rule. The sums below are from before it, on both sides of each comparison.

How it got its shape. Sums over six 4K intros (highway_4k, virgo_1302, core_critical, incendium,
knits_n_sips, newton_protocol) in bits, one seed; two runs of one setting differ by up to about 100:

- **The start hardly matters.** The coded walks end at the same size from the consistent start,
  from 300-step Brotli walks and from 12.5k-step ones, so the walks don't use Brotli's cost at all.
- **Annealing in rounds, one walk a thread,** each round from the best 8 ends of the one before and at half
  its temperature, from 8 bits down to 0.5 in the first. The numbers hardly matter:

  | Changed | Bits | As it is |
  |---|---:|---:|
  | 8 rounds, each at three quarters of the temperature, 10k steps | 178,756 | 178,706 |
  | from 16 bits, 20k steps, seed 0 | 178,361 | 178,492 |
  | the same, seed 100 | 178,368 | 178,329 |
  | the best 2 ends, 20k steps | 178,489 | 178,492 |
  | the best 16 ends, 20k steps | 178,492 | 178,492 |
  | four groups of walks that mix only in the last round, 20k steps, seed 100 | 178,369 | 178,329 |

  In the prototype, on four of the pages at 10k steps, a start at 4 bits or at 64 was worse.
- **Nor do they at 100k steps,** where longer builds level off (seed 0): 177,660 bits as it is; 177,660 with eight
  groups of walks that never mix; 177,885 from 32 bits; 177,636 with 8 rounds, each at 0.7 of the temperature.
- **Many short walks and few long ones are level:** 32 walks of 20k steps at queue 1 and 4 of 160k at
  queue 8 are 11 bits apart over four pages.
- **The polish is cheap now.** The wide polish takes 1–9 s instead of about a 20k search, and took 61 bits a
  page off 10k-step walks. So it comes both first and last.
- **The polish's moves in the walks** (single changes and wide moves, 15% each): 178,706 against
  178,816 without. Kept, though it is within the noise.
- **The mildest ascent, repeated until it finds nothing** (20 moves a time): 0–7 bits a page for 3–12 s.
  Not kept; the same time in steps gives far more.
- **A second pass when carrying a coding over** and **stopping it early** when the candidate is clearly
  worse: 0–1 bit for a third to a half of the time, and no gain. Not kept.
- **Recoding the best states between the rounds,** and **changing block types and context maps in the
  walks:** no gain. The final stage does those.
- **Changing the coding where a move left the page as it was** (a quarter of the candidates): 3 stretches parsed
  again instead of 10 end level (178,428 against 178,492), 30 to 100 were no better.
- **Twice the steps still pay:** 178,706 bits at 10k, 178,492 at 20k and 178,115 at 40k, so the last doubling is
  worth 8 bytes a page.
- **The final stage's effort:** 200k steps a chain take 73.5 bytes a page off the encoder's stream of six
  such pages, 400k 75.7 and 1M 77.8. A build gave it 20 times the walks' steps, up to 1M (now more: see [below](#twenty-experiments-on-the-coded-pages-december-2026)).
- **Other distance parameters** (NPOSTFIX 0–3 with NDIRECT 0–15 of each) never make the finished
  coding smaller on seven pages. Another context mode for the literals, its maps annealed again, saves 4 bits on
  one page and costs up to 1,278 on the others.

### Twenty experiments on the coded pages (December 2026)

Twenty ideas for smaller Brotli pages, and what came up on the way: the final stage, the names, the passes'
choices and the finish. Builds of the nine examples on three seeds, 27 a row, against the version before
(1d79f0e). A gain is the mean over the pages with its standard error.

| Build | Steps | Bytes a page | Smaller / same / bigger | Processor time |
|---|---:|---:|---|---:|
| All that was kept | 20k | −57.4 ±5.9 | 27 / 0 / 0 | 0.87× |
| The same on seeds 300, 400 and 500, which nothing was chosen on | 20k | −58.8 ±6.1 | 27 / 0 / 0 | 0.85× |
| All that was kept | 100k | −61.8 ±6.7 | 27 / 0 / 0 | 0.91× |

100k steps now save 14.7 bytes a page over 20k (18 on the 4 KB intros), 27 of 27 smaller. Chrome compiles the shaders of all 54 pages of
the first and the last row. **The clock doesn't follow the processor time:** alone on 32 threads a default build takes longer than before
(core_critical 17.6 s for 15.9, feenikslintu 21.1 for 17.8, virgo_1302 23.3 for 16.2), as the final stage had eight chains
and so used eight threads; since then it has 24 ([Build speed](#build-speed)).

One after another on the merged code at 20k steps: the encoder −13.5 ±1.4, the names −40.1 ±5.5 on top of it, the
passes −3.4 ±1.1 on top of both, the annotated groups −1.2 ±0.6.

**The final stage (kept).** Measured on 27 fixed codings, so without the search's noise, each on top of the ones before:

| Change | Bytes a page |
|---|---:|
| Code lengths and their description chosen together, by a shortest path (`finest`) | −5.8 |
| Careful codes held while the counts change (`held`) | −2.6 |
| Codes merged or parted, block types added, with 2,000 steps to make up for it | −2.0 |
| Eight chains of 60 times the walks' steps (up to 3M) instead of 16 of 20 times (up to 1M), with smaller moves | about −2 |
| Chains take stretches of the parse from each other | −1.3 |
| Contexts clustered anew | −0.7 |
| A stretch parsed at what its symbols cost without it | −0.6 |
| The maps' free entries and code numbers for the smallest maps | −0.4 |

**The names (kept).** Each measured on whole builds before the merge:
- **Each symbol on its own name,** any one its scopes allow: −25.9 ±4.1. The rankings had never reached most legal
  namings: a function's locals always got the first letters its module names left. Uses of capitals fell to a third or less on
  some intros (newton_protocol 126 to 50, knits_n_sips 60 to 7), so two-letter names were not built.
- **Renames where a copy breaks off:** −7.1 ±1.3. 20–24% of the copies' ends are at two names that differ. Such a
  rename improves the page 2–7 times as often as a random one. As a quarter of the steps instead of a tenth: −5.3.
- **Renames screened by a guess:** 32 drawn, the one guessed cheapest costed, −3.6 ±1.4 on top. The guess takes 0.3 µs and
  its correlation with the cost is 0.72–0.80. 100 draws, other temperatures and other shares were level.
- **Names copied from each other renamed together:** −3.0 ±1.1, the best of three settings on the same seeds.

**The passes and the page (kept),** on top of the encoder and the names:
- **A shader local or its value, chosen at each use** (the `inlines` move): −2.3 ±1.1, and −6.0 ±1.1 without the names.
- **Spare spaces and zeros** (`opt.spare_bytes`): −1.0 ±0.3 for 2.5% more time.
- **Counts by difference** in `follow`, and walks of one thread that cost their candidates themselves: the same pages,
  0.93–0.98× the processor time.
- **Members of `/*@REORDER*/` groups moved, not only traded,** also in the polish: 29 bytes over the six builds of the two
  examples that have such groups. The same for ordinary statement runs: 2.2 ±1.0 bytes a page bigger.

**What lost, or gained nothing:**
- **Held codes in the page search too:** −2.0 ±1.2 with the encoder alone, −0.4 ±1.2 at 1.07× the time with the names in.
  Taken out again. The walks' own costs were 12 bits lower with them, but the written pages were the same size.
- **Several ends finished,** polish and final stage in turns, and parts taken from the other ends: −1.7 ±0.7 together on the old
  code. On the merged one, from the same ends: the best 2 ends +0.4 ±0.3 and the best 8 +1.5 ±0.5 against the best alone, two
  turns +0.2 ±0.3 and four +1.1 ±0.3 against one, the parts 0.0 ±0.2. One long final stage does it better. Not measured on the
  merged code at 100k steps; on the old code all three together gained 1.9 ±0.7 there.
- **Walks from all groupings of the local names:** −0.9 ±0.9 at 1.10× the time, on the old code.
- **All orders of small groups of linked names in the polish:** −0.4 ±0.4 for 8,600 assignments a page. The polish leaves
  them near their best.
- **A second move in a fifth of the candidates:** +2.6 ±0.8. **Weights from the moves' statistics:** level.
- **A candidate given up early:** +3.8 ±1.4, for no time saved.
- **Equivalent spellings as choices.** As single edits on nine finished pages: argument flips 5 smaller of 155, halves 1
  of 36, `i++` 2 of 199, braces 2 of 162, split declarations 1 of 166, quotes 1 of 260, line breaks 0 of 5,486.
- **In the final stage:** a smoothed cost, starts from the encoder's own stream, moves of NPOSTFIX and NDIRECT, and rare symbols
  removed (perhaps half a byte).
- **The starts, taken away:** without the clone names +4.5 ±1.4, without the consistent start +6.1 ±2.2 (at 5k steps).

**Bugs found on the way:**
- **One seed could give two pages** (since 1.0.0): the script variables' partners were summed in a hash map's order, another
  one in each process. So "the same page" in comparisons from before December 2026 is off by a few bytes now and then.
- **Two uniforms could get one name** in the script (`e` to `r`, then `r` to `a`). All the fluid_dynamics_101 builds looked at
  had it, hidden by a sampler whose value is 0.
- **WGSL:** a local could be replaced by its value past a write through a pointer or a `textureStore`. No example was affected.

### Moves by their odds, the page's end and the finish (25 December 2026)

The steps that were next in [FUTURE.md](FUTURE.md), and what a look for others found. Fresh builds of the nine examples at 20k steps
unless said, a gain the mean a page with its standard error, "confirmed" on seeds nothing was chosen on.

**All that was kept, together,** against the code before, on three seeds nothing was chosen on: −2.7 ±1.4 bytes a page (27 builds: 15 smaller, 1 the same, 11 bigger)
at 0.91× the processor time. highway_4k came out 16 smaller, newton_protocol 10 and virgo_1302 5; core_critical 2, feenikslintu 3, incendium 3 and knits_n_sips 2 bigger.

**Kept:**

| Change | Bytes a page | Builds | Processor time |
|---|---:|---|---:|
| Moves drawn by what each cost at the start of the round (`search/odds.rs`) | −2.1 ±0.9 | 54, half of them confirming | 0.93× |
| The page's end as the cheapest word of the dictionary (`ending.rs`) | −1.7 ±0.3 | 27 confirming: 21 / 4 / 2 | 1.03× |
| Top-level `var x,y;` without a value dropped where nothing reads them first; `x=x;` dropped in shaders | −4.5 ±1.7 on the four examples that have them | 10 confirming: 7 / 0 / 3 | 0.98× |
| Four changes in the carrying of a coding and the final stage | 0, the same bytes | 9 | 0.91× |

- **What a move costs lasts.** On highway_4k the costs of all moves that are no renames, at a state and 5,000 steps later, have rank correlation
  0.81. Drawn by them a move improves the page 6.5% of the time against 0.7% at random. Walks from one start promised about 6 bytes, whole
  builds gave 2. Fresher odds, more draws by them, other weights and renames among them were level.
- **`</script>` alone costs 28 bits,** as a word with a far transform. `}`, a line break, `</script>` and a line break is one near the
  dictionary's start. Words that go on with an unfinished `<script ` do too: the browser drops it.
- **A top-level variable is as fast without its `var`.** A loop of 30 million rounds over three variables and an array in Chrome (medians of 5): 594 ms with top-level
  `var`s, 593 without the keyword, 572 with `let`, 390 with a function's locals. So only a function's own declarations matter for speed, and those are never dropped.
- **The script's clean-ups don't pay everywhere.** On those three seeds they took 13 bytes off highway_4k and 6 off newton_protocol, did nothing for
  virgo_1302 (+1) and made core_critical 6 bigger, on every seed: −2.8 on the four together.
- **Which of Oxc's option sets is picked matters more than what it is picked for.** Without the `var`s core_critical went to the statements without
  commas and grew by 19–24 bytes on three seeds, so a set without `sequences` has to be 4 bytes smaller to be picked.

**What lost, or gained nothing:**
- **Orders, flips and choices the copies ask for:** not built. Offline, 2–17% of the statement, declaration, operand and choice moves take one of the
  page's copies further, and they improve it no more often than random ones. The exceptions are operands and choices at the first round's
  heat (13% against 4%, 39% against 13%), about four such moves a page.
- **A mini parse as a guess for all moves:** rank correlation 0.86–0.93 with the cost, but 87–98% of a candidate's time.
- **Turns at the end** (a coding by the final stage, then a cool round of walks from it, three times): −8.1 ±2.3 at 1.71× the time, but −0.2 ±1.0 against 36k
  steps, which take as long (17 builds). Not measured at 100k steps, where more steps give less.
- **Crossover** (a fifth of the steps take names or declarations from another end) with clusters at 3% of the steps: −3.4 ±1.7 on the seeds
  tried first, −1.0 ±2.0 on another (9 builds). Unresolved.
- **More steps,** the bar for all of these, on the code before: 40k −6.3 ±1.4 at 1.88×, 60k −9.0 ±2.4 at 2.65× (12 builds each).
- **A longer final stage:** 8 chains of 1.8M steps for 24 of 600k gave −1.1 ±0.3 on 27 fixed ends and −0.3 ±0.2 on others, at twice the clock. Three times the steps
  gave −1.9 ±0.4. From the encoder's stream the gains look far larger than from a search's end.
- **The finish at 100k steps** (18 builds from the same ends): twice the final stage −1.0 ±0.25, about what the time gives in steps; polish and final
  stage in turns −0.4 ±1.0; the best 8 ends −0.4 ±0.6.
- **Several starts** (15 with other clone names and shuffled ranks beside the consistent one, the best 8 polished and gone on from):
  −1.7 ±1.2 at 1.36× the time (12 / 1 / 14), no better than steps. Kept apart to the end they lose on 4 KB pages. kornell_box alone was 8–12
  bytes smaller in all five variants, on one seed. A start's end of the first round tells its final size (correlation 0.76–0.92), its size before the polish hardly.
- **Rules for the start** (offline, the median of 12 random starts, polished): runs with the most shared statements first, and declarations in one order,
  no change; annotated terms and statements by the statements' rules, the same on feenikslintu and 30 bits bigger on incendium. Page groups swapped in the
  consistent start: −24, −51 and −9 bits on three pages, but the standard start itself went +111, −44 and −42. Unresolved. No two structs share fields.
- **Calls of small functions as a choice:** a call replaced by the body on eight finished pages was bigger every time, by 15 bits at best and mostly 100–150.
- **Repeated expressions as locals the search may declare:** −1.0 ±1.8 (7 builds). Declaring one costs 29–107 bits.
- **`_` and `$` as names:** +0.9 ±1.4 (18 builds). Pages use 9–34 of the 52 letters.
- **Hidden clones:** two repeated subtrees in all nine pages differ by operand order alone, about ten pairs of statements by theirs.
- **Rare symbols removed in the final stage:** −0.6 ±0.4 bytes on 27 fixed pages at the better of two rates, nearly all from one of the three seeds. Unresolved.
- **Rewrites tried on finished pages:** a repeated expression as a local (0 of 290 smaller), the script in an event handler, another first tag, a phrase
  packer for the shaders (2–8 bytes saved, before an unpacker of 40), other loop forms, `<` as `<=`, more spellings of a number, the arguments' order.
  `()=>` as `n=>` promised a byte and gave knits_n_sips +10 on two seeds.

- **Renames left out by a guess** (32 bits over what would be accepted), with 23k steps for the time saved: −1.0 ±1.1 at 0.97× (27 builds). After 12 builds it
  was −3.6 ±1.5. The guess loses about 5% of the blind renames that would have been accepted. With clusters at 3% of the steps too, for 25k steps: 2.3 ±1.0
  bigger than without (27 builds), so the costly clusters earn their time.
- **Oxc's option set picked by short searches** (each set polished, the best two a round of walks): −1.8 ±1.5 at 1.27× the time (21 builds, against the code
  before the `var`s were dropped), all of it on highway_4k and newton_protocol. More steps give more for that time.

**Decided against: the search picking the shaders' numbers.** A float literal could print as another number within a share of its value, where that made the page
smaller. 18 builds, at the same time:

| Tolerance | Bytes a page | knits_n_sips | highway_4k | newton_protocol | The other six |
|---:|---:|---:|---:|---:|---:|
| 1% | −4.9 ±2.8 | −32 | −9 | −9 | +1 |
| 2% | −6.4 ±4.5 | −55 | −6 | +1 | 0 |

- It can break an intro: a rate multiplied by the time drifts out of sync, a hash turns into another. Nothing in the build can tell, and which numbers change
  depends on the seed. The pictures were not compared.
- How exact a number has to be is the author's to say, one number at a time where it matters, by writing it that short. That is the same in every build. knits_n_sips
  shows what it can be worth.

### The ends chosen by a short final stage (25 December 2026)

A walk's cost is 23–32 bytes above the written size on a 4 KB page, by an amount that varies by 2–4 bytes, as much as close ends do. So the search
picks among its ends half blindly. Rank correlation of a cost with the final size, over the 32 ends of a round at 20k steps (one seed):

| Ends of | Cost | highway_4k | newton_protocol |
|---|---|---:|---:|
| Round 1 | the walk's | 0.80 | 0.71 |
| Round 4 | the walk's | 0.29 | 0.55 |
| Round 4 | after a final stage of 8 chains of 48k steps | 0.55 | 0.81 |

**Kept from 200k steps:** all 32 ends of a round get a short final stage (4 chains of 96k steps, after the last round 8 of 192k), and the best 8 by that go
on with the codings it found. Against the code before, the mean a page with its standard error:

| Build | Steps | Bytes a page | Smaller / same / bigger | Processor time |
|---|---:|---:|---|---:|
| The seven 4K intros, two seeds | 200k | −3.5 ±0.8 | 11 / 2 / 1 | 1.23× |
| The same, twice the steps instead | 400k | −4.5 ±1.1 | 10 / 0 / 4 | 1.90× |
| The two 1 KB intros, three seeds | 200k | −0.8 ±0.6 | 3 / 2 / 1 | 1.33× |
| The seven 4K intros, one seed | 2M | −4.4 ±2.1 | 6 / 0 / 1 | 1.01× |
| The same, four times the effort | 2M | −3.9 ±1.5 | 6 / 0 / 1 | 1.06× |

At 2M one page (core_critical, −16) gives half of the gain; the other six are −2.5 on average. Whether more effort helps there is unresolved.

**Not in shorter builds,** where steps give more. At 20k, 27 builds a row on the nine examples:

| Variant | Bytes a page | Processor time |
|---|---:|---:|
| The best 16 ends between the rounds (2 chains of 24k), all 32 after the last (4 of 48k) | −2.4 ±0.7 | 1.40× |
| The same on three other seeds | −1.7 ±0.9 | 1.39× |
| 30k steps instead, on those seeds | −3.8 ±1.4 | 1.42× |
| After the last round alone | −1.1 ±0.6 | 1.23× |
| Between the rounds alone | −0.3 ±0.7 | 1.19× |

**What steps give:** the seven 4K intros were 3,573 bytes on average at 20k, 3,549 at 200k, 3,545 at 400k and 3,537 at 2M (one seed; 3,533 with this).

### The steps from the ideas list (26–27 December 2026)

Fresh builds of the nine examples at 20k steps, paired by seed; a gain is the mean a page with its standard error. Chosen on seeds 0, 100 and 200,
"confirmed" on seeds nothing was chosen on. The bar is a gain of twice its error that also beats the same time in steps: on the code before, 30k
steps gave −3.65 ±0.85 for 1.42× the time, and nothing on the two 1 KB intros.

**Kept:**

| Change | Bytes a page, confirmed | Smaller / same / bigger | Processor time |
|---|---:|---|---:|
| WebGL arguments that may be others for the same result, as choices | −2.5 ±1.0 | 13 / 9 / 5 | 0.995× |
| The same coding said in fewer bits | −0.33 ±0.09 | 9 / 18 / 0 | 1.003× |
| Eight starts for pages up to 2 KB, the two 1 KB intros | −5.4 ±1.1 | 15 / 1 / 0 | 1.08× |
| The argument choices also for calls with a bare call among them (`with`), the two 1 KB intros, on the merged code | −1.4 ±0.7 | 7 / 3 / 2 | 1.00× |
| A last polish by the written size | −4.7 ±0.8 | 24 / 0 / 3 | 1.14× |
| Spare bytes compared with the page without them | −1.3 ±0.4 | 10 / 8 / 1 | 1.01× |
| The markup written the way that makes the page smallest, on top of it | −1.0 ±0.5 | 6 / 12 / 1 | 1.05× |
| The whole page parsed again after the final stage, on the code with all of the above | −1.7 ±0.2 | 41 / 13 / 0 | 1.02× |
| Script variables that are never live together may share a name, on the code with all of the above | −3.9 ±1.3 | 31 / 10 / 13 | 1.02× |

The first three took the 54 builds of six seeds from 160,328 to 160,068 bytes. The last three together, against the code with the first four on three fresh seeds: −5.7 ±0.8 at 1.18×, 26 of
27 pages smaller; −2.5 ±1.0 on the 1 KB intros, −6.6 ±0.9 on the 4 KB ones.

All of it together against the code before, six fresh seeds, one build at a time:

| Build | All | 1 KB | 4 KB | Smaller / same / bigger | Processor time |
|---|---:|---:|---:|---|---:|
| **The merged code, 20k steps** | **−17.1 ±1.4** | −13.1 ±2.3 | −18.2 ±1.7 | 52 / 1 / 1 | 1.26× |
| The code before, 30k steps | −4.5 ±0.8 | −0.5 ±0.7 | −5.7 ±0.9 | 36 / 6 / 12 | 1.41× |

core_critical −37.5, virgo_1302 −23.8, highway_4k −20.3, kornell_box −20.2, knits_n_sips −17.5, incendium −11.8, feenikslintu −11.5, fluid_dynamics_101 −6.0, newton_protocol −5.0.

- **Arguments:** the extension's name in another case gives as much as the triangle's corners (13–17 bits each on some pages); `bufferData`'s usage and
  `normalized` 1–6. By example: knits_n_sips −9.5, newton_protocol −9.0, virgo_1302 −6.5, core_critical −5.3, highway_4k and the 1 KB intros 0. Not
  worth having: strips and fans for `drawArrays`, corners up to 9, names all in capitals. First the build found the calls itself, where the script proved them safe; now the author
  marks each with an annotation, since a change like the corners' should show in the source. The choices are the same.
- **The coding said otherwise:** distances by any symbol that names them give nearly all of it (3–4 bits a page); block types by few symbols and a longer last block
  hardly occur. Only the written stream has them: in the walks they just change the course. As moves of the final stage −0.6 ±2.0 bits; other dictionary words
  0.9 bits at best; a context mode for each literal type +0.6 ±1.9 bits.
- **Starts:** kornell_box −8.9 ±1.0 and fluid_dynamics_101 −1.9 ±0.6, at 100k steps −7.9 ±1.7 together. The walks don't get from one set of swizzle letters to another, and three starts that
  differ by it alone give kornell_box all of its gain. 32 starts, polished ones and starts kept apart for longer are no better. The `minimal`
  template gets +1.4 ±0.3. **4 KB pages lose:** +2.8 ±1.1 with three starts, +4.6 ±2.1 with eight at 100k. Nothing was measured between 0.9 and 3.3 KB.

- **The last polish** against as much time in steps (24k), six fresh seeds: −2.1 ±0.6, on the 4 KB intros −2.8 ±0.8, on the 1 KB ones level (+0.4 ±0.4). At 100k steps −3.7 ±1.1 for 1.04×, there level with
  130k steps. The changes that help aren't those the quick coding likes best: 64 of 107 lay past the first 32, so 128 are tried a round. The short final stage has to be cool, 0.5 bits at the start, and it ends only after two
  rounds that find nothing. 256 a round gave no more for the time.
- **Spare bytes** had come to gain nothing: put in by the coding carried over, they were never compared with the page without. Over all 73 pairs −1.3 ±0.3. A page may still end 2 bytes bigger, as the final stage
  comes after.
- **The markup:** kornell_box −3.0 ±0.6 and incendium −2.0 ±0.7, the others hardly change; over all 73 pairs −0.8 ±0.2. In headless Chrome all 32 pages it changed have the same elements, computed styles and boxes as without
  it. Left out: styles a script assigns whole, a gain on one of 12 pages.
- **The whole-page parse:** −2.1 ±0.2 on the 4 KB intros, 1 of 12 of the 1 KB ones a byte smaller; −1.7 ±0.2 also on the code before the last polish, so the two don't overlap. With the codes, block types and maps held, the parse of a finished 4 KB
  page was 17.8 bits from the best with 256 ways kept to each place; 64 ways are 0–6 bits behind that. Ten times the final stage's steps save 23 ±4 bits.
- **Script variables that share a name:** the pages differ more than the seeds do. On six fresh seeds core_critical −20.0 ±3.7, virgo_1302 −8.8 ±3.6, feenikslintu −6.7 ±2.6, highway_4k −5.8 ±2.1, kornell_box −1.8 ±1.4, fluid_dynamics_101
  −1.5 ±0.7, incendium has none to share, but knits_n_sips +3.8 ±1.6 and newton_protocol +6.2 ±4.3. On six other seeds before, those two were bigger too (+3.7 and +6.0) and the mean was −4.7 ±1.4. Why they lose isn't known: keeping the names apart
  in the first polish and in half the walks helped the others more than them. The frames of the seven WebGL pages are the same to one level of 255, and feenikslintu makes the same WebGPU calls.

**Lost:**

- **Orders and comma forms inside `with`:** −1.3 ±1.9, then +1.9 ±1.7 on the three 4 KB intros that get new places. WebGL calls write the heap, so the runs stay short.
- **Shader locals joined and parted between the rounds** (`reuse` as a choice): −0.5 ±0.7 over six seeds at 1.03×, no more than the same time in steps.
- **A letter emptied in one move:** +0.4 ±1.0 as 3% of the moves, +1.0 ±0.9 as 10%. No letter can be emptied wholly: on every page looked at some of its names have no other.
- **Two near copies made one in one move:** +0.7 ±1.1 as 1% of the candidates, +0.8 ±0.9 as 4%. The 1 KB pages have no pair to make alike, and no finished 4 KB page got smaller by one.
  In mid-walk they beat today's clusters 94 bits to 15 per 1,000 candidates when the guess picks the best of 16, but clusters picked so do as well, and whole builds gained nothing.
- **Clusters picked as the best of 16 by the guess:** −0.3 ±0.9. The two 1 KB intros alone looked good, −1.3 ±0.5, but on six fresh seeds it was −0.4 ±0.8.
- **Three to six names of one function changed at once,** searched by the guess alone and costed once, as 10% of the moves: −0.6 ±1.1. On finished pages it finds changes no single
  rename does, 1–8 bits on up to five of nine pages, but the best blocks by the guess mostly cost 10–60 bits: its error is larger than what there is to save.
- **A guess fitted as the walk goes:** not built. On the second half of recorded walks its correlation with the cost is 0.79 with ten weights fitted on what the walk costs anyway, against 0.78 for
  the fixed one, as the guess has already picked those candidates. Random renames costed only for the fit give 0.84, and 0.85 with twenty weights, for an eighth more candidates. Not tried in a
  build: of 32 random renames the one those ten weights pick costs 9.8 bits, today's pick 15.7 and the cheapest 1.7.
- **The shader passes raced:** whole builds with one pass skipped. Skipping costs 6.3 bytes on average on seed 0 (18 of the 45 pairs of page and pass give another file at all). The two best, chosen on
  three seeds, gave −0.7 ±2.7 on three others, so always taking each page's best program is worth −0.15 bytes a page. core_critical without `simplify` is the likeliest, −5.3 over six
  seeds, three of which chose it. Not measured: two passes skipped, one close call decided otherwise, long builds.
- **Turns in builds of 100k steps** (three times the final stage on the best 8 ends, then a cool round of 12.5k steps): +3.6 ±2.3 against 130k steps on three 4 KB intros and three seeds, though
  they take 1.15× its time. Steps still pay there: 130k gave −9.7 ±2.3 against 100k on seed 0. The short final stages between the rounds, which builds have from 200k steps, are level with 130k steps
  (0.0 ±1.7) for 1.20× the time, so their limit stays. Crossover at this length is [further down](#what-was-left-on-the-list-29-december-2026).
- **Walks from codings of other shapes** (eight, with half to twice the literal trees or one to three command types): −2.1 ±1.6 on four 4 KB intros at about 1.11×, no more than steps give for the time. Of the
  best 96 ends of the first round 69 have the page's own number of trees, 25 fewer, 2 more, and none more command types.
- **Short final stages between the rounds of a 1 KB page from 100k steps on,** as builds have from 200k: −0.9 ±0.5 on twelve fresh seeds against 199k steps, which take as much time. It looked like −1.6 ±0.7 before the
  last polish came in. They cost what 100k steps do, so shorter builds can't afford them.
- **Shader locals as one variable of the module:** 27–56 locals qualify on each of the five 4 KB WebGL intros and before the search they save 14–47 bytes, after it nothing: +11.7 ±2.5 as a pass and +1.0 ±1.1 as a choice between the rounds
  (seeds 0 and 100). A type said again is nearly free, while the new declaration and a name taken in every function that uses it aren't.
- **Components of vectors in another order:** not built. Half a bit a page over the legal orders of 27 finished pages, 5 bits at best. If `dot`, `length`, `normalize` and `reflect` may take vectors permuted alike 2 bits, nearly all on
  knits_n_sips.
- **Page groups swapped in the consistent start:** +4.4 ±1.6 on 18 builds (seeds 0 and 100), though the start itself is 46 ±11 bits smaller.
- **A final stage that aims** its changes at the places or the kinds that were taken lately: +0.1 to +2.5 bits a page, 27 pages. The changes that can be aimed take a tenth of its time and make a tenth of its gains.

**Bugs found on the way:**

- **Statements could trade places though one read what the other wrote,** where the script reached a variable by something else than its name: `with(o){a=1;b=o.a}`,
  `a=1;b=window.a`, `arguments[0]`, `eval`; an array's elements in `new Float32Array(a)`, `[...a]`, `String(a)` or a template; an element's id after `document.write`. No example was affected:
  their pages are byte for byte the same.
- **WGSL:** `reuse` could give a local's place to another while a pointer still read it. No example was affected.
- **The coding's bits counted along a walk could be too few:** a context map wasn't measured again when one change brought an entry into use by several symbols at once. The written file was right, but
  a walk could keep a change for bits it didn't save. All 54 pages of six seeds are the same with it put right.

### What was left on the list (29 December 2026)

Fresh builds of the nine examples at 20k steps, paired by seed; a gain is the mean a page with its standard error. Chosen on seeds 0, 100 and 200,
"confirmed" on 1000, 1100 and 1200. Several ideas were measured at once, four builds at a time, so processor times are rough. The bar, over those six
seeds: 24k steps gave +0.9 ±0.9 bytes a page for 1.11× the time and 30k −1.8 ±0.9 for 1.31×.

**A guess fitted to the page, or to many pages (lost).** The guess that picks one rename of 32 got fitted weights in place of its fixed ones, in whole builds at 20k steps. It got sixteen features
(the literals by their codes and by their trees' entropy, copies broken inside, near an edge and at an end, copies joined, the new literals, symbols new to a tree, names and spots changed). Bytes a page
against the default, smaller / same / bigger:

| Weights | Builds | Bytes a page | S / s / b |
|---|---|---|---|
| fitted once a round by least squares on 2,048 random renames of the states it starts from | 9 (seed 0) | +6.3 ±1.3 | 0 / 0 / 9 |
| fixed, by least squares over the other eight examples | 9 (seed 0) | +5.0 ±1.4 | 1 / 1 / 7 |
| once a round, costly renames counted less, those the guess knows nothing of taken as 20 bits | 27 | +4.0 ±1.3 | 7 / 0 / 20 |
| fixed, the same way | 27 | +1.9 ±1.0 | 7 / 4 / 16 |
| fixed, fitted (logistic) to the odds that a walk takes the rename and its bits change | 27 | +2.9 ±0.9 | 6 / 2 / 19 |

- Seeds 0, 100 and 200; the first two were stopped after seed 0. As none was smaller there, nothing went on to the confirming seeds. More steps on the same 27 builds: 24k +0.0 ±1.1, 30k −2.6 ±1.2.
- Processor time 0.95–1.0× the default's, the fit's own renames counted (1.3% of the candidates). The arms ran at other times than the default on a loaded machine, so that is rough.
- Fixed weights were always fitted without the example they were used on, on renames from seed 5000. The way they are fitted was picked by the average over all nine, though.
- **The pick's average cost misleads.** Offline (nine examples, four rounds, judged on states 800 and 1,600 steps into a walk) the correlation goes from 0.77 to 0.80 fitted a round and 0.79 fixed, and the pick's cost from 19.7 bits to 14.8
  and 13.6. But 34–36% of those picks then cost exactly nothing, where today's do 12%, and those that save bits fall from 2.6% to 1.3% and 1.1%. They are mostly renames the guess knows nothing of, which it takes as 4 bits, while a
  fitted guess seldom says so little of the others.
- With 20 bits for those, 2.3% (a round) and 2.6% (fixed) of the picks save bits, no more than today's. The weights fitted to the odds get 3.7%, and 8.0% that a walk would take where today's get 5.0%, and whole builds were still bigger. Why isn't known.
- Not tried: the guess as it is with a smaller share of chance in the draw (offline 3.4% of the picks save bits at a quarter of it, but other temperatures were level in builds before), a guess drawn from by its odds instead of the best of 32,
  weights that change with the walk's heat, and builds of 100k steps.

**WGSL locals without a type in `reuse` (lost).** A strict inference said which type each `var x = e;` has (`1` an `i32`, `1.` an `f32`, `vec3(1,2.,3)` a `vec3<f32>`, none where a rule isn't certain), and a dead local
gave its place to a later one of the same type, which saves its `var`. It finds one such pair in feenikslintu and one in incendium; the other seven pages are the same.

- On those two: −1.2 ±4.5 bytes a page on the seeds to choose on (3 smaller, 3 bigger), **+6.2 ±2.4** on the confirming ones (1 smaller, 5 bigger). Over all six seeds feenikslintu −1.8 ±4.1, incendium +6.8 ±2.6, at 1.01× the processor time.
- Without a search +1 and −4 bytes, so the size before the search doesn't tell. Why it loses wasn't measured; probably `var` is cheap, repeated so often, and one name ties what the search could name apart.
- The values computed in Chrome are the same with and without it. A small shader of nothing but such locals got 19 bytes smaller (778 to 759), unsearched, so it may pay on a page with many.
- Each pair as a choice of the search [lost too](#the-zip-walks-starts-settings-and-shared-locals-31-december-2026).

- **Styles a script assigns whole** (`c.style='position:fixed;left:0;top:0'`), written otherwise as the last step writes the markup: the order, case and spaces of the declarations and the `;` at the end.
  Only for an element that the markup has by its id and the script never sets, only where nothing uses the assignment's value, and only if the script does nothing else with a style than to set or read one property of it.
  Of the nine examples feenikslintu and incendium have such a style (the `minimal` template, too), so only these two can change. On all six seeds (0, 100, 200, 1000, 1100, 1200; 20k steps) 3 of their 12 pages
  did: 4, 8 and 11 bits smaller by the step's own count, −0.17 ±0.11 bytes a page (2 smaller, 10 the same, 0 bigger). On the seeds to choose on nothing changed; on the three to confirm on −0.33 ±0.21 (2 / 4 / 0).
  Under two standard errors, and spread over the nine examples under 0.1 bytes a page, for about 175 more lines, tests included, that must be right about what a script does. Processor time 1.00×. Lost.
  Not tried: `style.cssText=` and markup in the script's strings (no example has either), elements that the script makes (`createElement`), the string's quotes, and changing the style during the search.

**Script names shared only where that pays (lost).**

- **A few walks that never share names, to the end on their own:** 8 of the 32 walks form a line of their own from the first round on, get the polish and the last polish by themselves, and the page
  written smaller is kept. −0.07 ±0.92 bytes a page at 1.21× the processor time (27 builds of 20k steps, seeds 0, 100 and 200, 10 / 9 / 8 smaller, same, bigger), where 30k steps gave −2.59 ±1.20 at 1.33×. Of the 24 pages with names
  to share, the line of its own won one (knits_n_sips, by 34 bits); on the others it ended 26 to 225 bits behind. By page: knits_n_sips −3, −5, +5, newton_protocol +5, −3, −3, core_critical −6, +7, −6. With the end chosen before the last
  polish, by the walks' cost, it takes no more time (0.97×) but gives +0.11 ±0.90 (9 / 10 / 8). With 16 of the 32 walks and that choice +2.41 ±1.24 at 0.98× (9 / 4 / 14), perhaps as too few walks are left that share
  (core_critical −5, +16, +10). 16 walks with both ends finished: −1.8 ±2.1 at 1.30× on seed 0 alone, the eight pages with names to share, then stopped.
- **The names the two pages end with, parted:** newton_protocol ends with 5–6 of 125 possible pairs sharing a name, knits_n_sips with 2–3 of 8. Every other name for each variable that shares, the 16 cheapest with a short final stage
  each: the best parting costs 12 bits in the median, and of 98 variables on 12 finished pages 3 save anything, 1 bit each. On those two pages it is 3 of 38, and 5 more cost nothing. All names parted, then both
  polishes again, against the end it came from: newton_protocol −1, +30 and +37 bits, knits_n_sips −4, 0 and −2, core_critical +92, virgo_1302 +60, highway_4k +117, kornell_box +23, fluid_dynamics_101 +5, feenikslintu −13 (seeds 0, 100 and 200
  for the first two, 0 for the others). That is under a byte on the two pages for a polish more, so no move or step was built from it.
- **The best second end given both polishes too,** the control: smaller on 4 of the same 12 pages, by up to 69 bits. An end that shares does as well as a second try as one that doesn't.
- **The loss itself doesn't show here:** with no names shared at all newton_protocol and knits_n_sips are −2.0 ±1.7 bytes on seeds 0, 100 and 200, +1.3 ±2.7 on 1000, 1100 and 1200, −0.3 ±1.6 over the 12 builds
  (7 / 1 / 4). So the 4–6 bytes measured before can't be told from the seeds' noise.

- Not measured: the walks of their own on seeds 1000, 1100 and 1200, as none passed the choice, and longer builds.

**A better final stage, and rare symbols removed in it (lost).**

- **Three changes inside the final stage, at the same time as today's,** fresh builds of the nine examples on seeds 0, 100 and 200 (27 pairs; the first three changes and all three start from the same end of the walks as
  the default). Each paid for its time with fewer steps:

  | Change | Bytes a page | Smaller / same / bigger | Processor time |
  |---|---:|---|---:|
  | The whole page parsed again at the end of rounds 1 to 3, the time from the last round | +0.56 ±0.53 | 8 / 7 / 12 | 0.99× |
  | Trees merged or parted, or a block type changed, with the maps and the parse made anew at once | +0.59 ±0.68 | 10 / 4 / 13 | 1.00× |
  | Rare symbols removed, the costliest first | +1.00 ±0.59 | 9 / 5 / 13 | 1.00× |
  | All three | +0.48 ±0.72 | 11 / 1 / 15 | 1.02× |
  | 24k steps of the search | +0.04 ±1.13 | 11 / 2 / 14 | 1.12× |
  | 30k steps of the search | −2.59 ±1.20 | 16 / 1 / 10 | 1.33× |

  Not confirmed on other seeds, as none was smaller. Before that, on the ends of the walks of 14 builds (the seven 4 KB intros, seeds 100 and 200; the stage's first part alone),
  in bits a page. The same stage on other random numbers: +5.1 ±4.3. 1.3 times its steps: −3.9 ±4.6 at 1.18×.
  - *The whole page parsed between the rounds:* −0.3 ±3.7 with 16 ways on the best 6 ends, −2.5 ±3.4 with 64 ways on the best 2, both with a shorter last round (1.03× and 1.09×).
    A parse makes four of five ends smaller, by 26–31 bits when it is made. The likely reason nothing is left is that the parse after the last round saves the same bits anyway.
  - *The parse at once:* each context goes to the tree where its symbols cost least and windows all along the page are parsed again, twice, then 500 small steps instead of 2,000.
    More of these trials are taken (15% for 9%) and each saves more, but the stage ends where it did: −2.3 ±4.4 with 78% of the steps, −1.6 ±4.4 at 1.29× with all of them. The page parsed as one window
    +7.6 ±5.8, the maps alone made anew +10.1 ±6.5. With the parse of `whole` in each trial the stage takes 4.5 times as long (two pages).
  - *Rare symbols:* of four symbols used once or twice the one that takes the most bits goes, and the copies around its uses are parsed again without it. As one step in 100
    −1.9 ±4.9, in 200 +9.5 ±3.9, only symbols used once −6.2 ±5.4 (the one built).
  - The seven pages of seed 0 tried first had promised 17 to 24 bits for the parse at once: all arms there, 1.3 times the steps too, were compared with one unlucky run of
    the stage. A probe of it needs its own noise measured, 16 bits a page between two runs.
- Not measured: more steps of the final stage in whole builds (on the fixed ends only), the three at 100k steps, the whole-page parse inside a round rather than at its end.

**Pages between 0.9 and 2.7 KB (the limit for eight starts stays at 2 KB).** The examples have none between 0.9 and 3.3 KB, so ten more intros were made: three written for it and seven cut down, 878, 1009, 1216, 1527,
1844, 1876, 1889, 2320, 2619 and 2630 bytes, in WebGL 1, WebGL 2 and WebGPU. The limit counts the whole `.cmd` of the page the search starts from, by its first coding, before the polish and the walks; what is written
is 5–7% smaller. Eight starts gain up to about 1 KB, are level from there to 2 KB and tend to lose above. Eight starts against one, all six seeds:

| Pages | Bytes a page | The confirming seeds | Smaller / same / bigger | Processor time |
|---|---:|---:|---|---:|
| kornell_box (802) | −10.8 ±1.4 | −9.0 ±2.1 | 6 / 0 / 0 | 1.19× |
| fluid_dynamics_101 (885) | −3.7 ±0.7 | −2.7 ±1.2 | 6 / 0 / 0 | 1.03× |
| 878 and 1009 bytes | −1.8 ±1.0 | −2.7 ±1.1 | 7 / 1 / 4 | 1.07× |
| Five of 1.2–1.9 KB | −0.7 ±0.9 | −2.5 ±1.1 | 16 / 3 / 11 | 1.02× |
| Three of 2.3–2.6 KB | +1.9 ±1.0 | +2.3 ±1.8 | 6 / 1 / 11 | 1.11× |

- **Against 22k steps from one start:** +0.5 ±0.8 on the five and +1.5 ±1.1 on the three. At 100k steps the five got −1.1 ±0.9 at 1.02× (two seeds). A limit of 1 KB would do about as well and save 2% of the time there.
- **The other defaults hold.** A screen on eight of the pages, two seeds, one start in every arm: 16 walks at queue 2 with 40k steps +0.2 ±0.9 at 1.32×, 64 walks of 10k steps +1.4 ±1.2 at 0.90×, no last polish +3.2 ±0.7
  at 0.89× (none of 16 smaller), no sharing of names between script variables that are never live together +1.4 ±1.6, and 22k steps, for scale, +1.1 ±1.2 at 1.06×.
- **Not tried:** other numbers of starts, more WebGPU pages (the one, of 1.5 KB, got −4.7 ±0.9, but −2.0 ±1.4 against 22k steps), and the other defaults at 100k steps.

**Walks that take from each other's ends, crossover (lost).** From the second round on, a fifth of the steps took something from another of the ends the round started from: in two of three such steps 1–16 names that lie
next to each other in the shaders and the script, each by a chain, else the order of some declarations. Bytes a page against the default:

| Steps | Pages and seeds | Builds | Bytes a page | Smaller / same / bigger | Processor time |
|---|---|---:|---:|---|---:|
| 20k | nine examples, the choosing seeds | 27 | +0.5 ±0.9 | 12 / 1 / 14 | 0.98× |
| 20k | nine examples, the confirming seeds | 27 | +1.9 ±1.2 | 9 / 5 / 13 | 1.00× |
| 100k | the seven 4 KB intros, the choosing seeds | 21 | −1.1 ±1.6 | 12 / 2 / 7 | 1.03× |
| 100k | the seven 4 KB intros, the confirming seeds | 21 | 0.0 ±1.4 | 7 / 2 / 12 | 1.03× |

- **At 20k steps** the −3.4 ±1.7 and −1.0 ±2.0 measured first, on older code and with another version of the move, didn't show again.
- **At 100k steps** it is −0.5 ±1.1 over all 42, and −1.0 ±1.1 against 103k steps, which take the same time. A gain of up to about 2.5 bytes a page isn't ruled out.
- **Not tried:** other shares than a fifth, names or declarations alone, the names to take picked by the guess, statements and choices taken too, 200k steps and more.

### The guess for PPMd (31 December 2026)

The ZIP's walks costed every candidate and drew their renames blindly. Now a guess from the page's counts ([PPMD.md](PPMD.md#the-guess)) picks renames
and leaves out candidates that are too big. Fresh builds of the nine examples, paired by seed: bytes a page with the standard error, smaller / same / bigger, and the processor time.

| | Seeds | Builds | Bytes a page | S / s / b | Processor time |
|---|---|---:|---:|---|---:|
| **The guess, 20k steps** | confirming (1000, 1100, 1200) | 27 | **−6.8 ±1.6** | 20 / 3 / 4 | 0.81× |
| 30k steps without it | confirming | 27 | −2.7 ±1.2 | 16 / 3 / 8 | 1.41× |
| The guess, 30k steps, by the search's cost | confirming | 27 | −10.0 ±1.7 | | 1.13× |
| The guess, 20k steps | choosing (0, 100, 200) | 27 | −8.1 ±1.9 | 17 / 5 / 5 | 0.81× |
| 30k steps without it | choosing | 27 | −4.5 ±1.2 | 19 / 7 / 1 | 1.41× |
| The guess, 100k steps, against 100k without | 1000, 1100 | 18 | −5.1 ±1.2 | 13 / 3 / 2 | 0.80× |

- **By page,** over the confirming seeds: newton_protocol −19, highway_4k −14, virgo_1302 −11, knits_n_sips −11, feenikslintu −5, core_critical −3, and
  incendium, kornell_box and fluid_dynamics_101 within 1 byte or so.
- **It tells far more than Brotli's guess does:** correlation with the cost 0.94–0.97 on random renames, where that one's is 0.72–0.80. Contexts of up to 4 bytes instead of 3
  are a little better (0.95–0.97), no better in builds and slower.
- **Leaving out by it** is where the time comes from: 18–63% of random moves are guessed past the limit, and up to 5% of those a walk would take are among them. On the two
  WebGPU pages −1.3 ±5.9 with it and −4.3 ±5.0 without at 1.3 times the time.
- **A quarter of the steps as picked renames, not half as with Brotli:** level over all pages by the search's cost (−8.2 and −7.4), but on the two WebGPU pages −9.7 ±6.1 against −1.3 ±5.9, and faster.
- **The freer names alone,** in short searches before the guess, made feenikslintu and incendium 10–32 bytes bigger. That was with their project files' [settings of the time](#what-was-left-after-the-guess-31-december-2026).
- **Moves by their odds** (`search::odds`), as Brotli's walks draw them, lost: on the WebGPU pages +9.0 ±2.7 with them, −1.3 ±5.9 without (6 builds each). With those pages' names set free [it won](#what-was-left-after-the-guess-31-december-2026). **Clusters** stay: without them 5 bytes more there with the odds, 3 without.
- **The best of 3 or 4 moves of any kind, by the guess of their printed pages:** on seed 0 −2.6 ±7.0 and −3.2 ±6.4 at 1.39× and 1.74×, where the same without was −6.7 ±5.0 at 1.11×.
- The shares were chosen mostly on the two WebGPU pages at 20k steps. More draws, other limits in the polish and 900k steps were [measured after](#what-was-left-after-the-guess-31-december-2026).
- **Found on the way and fixed:** in 3 of about 400 builds, with and without the guess, the file was about 250 bytes bigger than the search's cost (core_critical each time). The best PPMd orders' files
  had a line break pair or an ending that the short header can't take, and `zip::cmd` then took any order that fits: order 3 in the one looked at. Now it takes the smallest file over both headers, and the
  search looks for another page near it when its own file is bigger than its cost. The build of seed 1200 at 30k steps went from 3767 to 3536 bytes. On seed 1000 at 5k steps three of the nine pages are 1 byte
  smaller and none bigger, as the last pages are now compared by their files. The row of 30k steps with the guess is from before, so its bytes are the search's.

### What was left after the guess (31 December 2026)

Fresh builds, paired by seed: chosen on seeds 0, 100 and 200, confirmed on 1000, 1100 and 1200; 20k steps where nothing else is said.

**The WebGPU examples' names set free (kept).** Their project files had `keep_short_names`, `short_name_release: 0.01`, `group_local_names` and `skip_moves: [fields, aliases]`, which had
[paid on an older search](#freer-names-on-incendium-december-2026). Bytes a page of feenikslintu and incendium against those settings:

| Without | ZIP | Brotli | Builds each |
|---|---:|---:|---:|
| `keep_short_names` | −73.0 ±3.9 | −9.2 ±5.7 | 6 |
| and `group_local_names` | −72.5 ±3.2 | −12.8 ±5.5 | 6 |
| `keep_short_names`, `skip_moves: fields` | −74.0 ±4.0 | −8.8 ±4.6 | 6 |
| **all of them** | −73.5 ±4.0 | −15.2 ±4.7 | 6 |
| **all of them, the confirming seeds** | **−78.8 ±3.0** | **−6.3 ±2.3** | 6 |
| all of them, 100k steps, seeds 1000 and 1100 | −47.3 ±4.0 | +0.5 ±4.6 | 4 |

- **The author's names no longer help.** The walks that give names one by one find better ones, with Brotli as good ones at 100k steps. Processor time 1.00–1.04×.
- **The ZIP's walks started from the rankings' names too (lost).** With the old settings, half the walks of the first two rounds kept to the rankings: −30.3 ±2.8 on the two pages (12 of 12 smaller), −31.2 ±4.4 on the confirming seeds. But the
  WebGL pages were level at 20k steps and +2.1 ±0.6 at 100k (none of 10 smaller), Brotli's +3.4 ±1.6 (9 builds of 3 pages), and with the names set free it gives +2.5 ±1.8. All walks from the rankings and the names
  given from the second, third or fourth round on: −4.7 ±3.0, −2.5 ±3.1 and −0.3 ±3.3 over the nine pages, the WebGL ones bigger. Names never given: −3.2 ±2.4 on the two.

**Moves by what they cost, in the ZIP's walks too (kept).** `search::odds` had lost on the two WebGPU pages with their old settings. With their names set free, bytes a page over the nine examples:

| | Seeds | Builds | Bytes a page | Smaller / same / bigger | Processor time |
|---|---|---:|---:|---|---:|
| **By their cost** | choosing | 27 | **−2.7 ±0.9** | 16 / 5 / 6 | 1.15× |
| and half the steps renames picked by the guess, not a quarter | choosing | 27 | −3.0 ±0.8 | 19 / 4 / 4 | 1.38× |
| those renames alone | choosing | 27 | −0.7 ±0.8 | 13 / 3 / 11 | 1.27× |
| **By their cost** | confirming | 27 | **−2.0 ±0.7** | 15 / 5 / 7 | 1.15× |
| 24k steps without, the bar | confirming | 27 | −0.6 ±0.5 | 14 / 6 / 7 | 1.17× |
| **By their cost, 100k steps,** the seven 4 KB intros | 1000, 1100 | 14 | **−2.4 ±0.7** | 11 / 1 / 2 | 1.12× |
- **By page,** over all six seeds: virgo_1302 −7, knits_n_sips −6, core_critical and highway_4k −5, feenikslintu +3, and the others within 2 bytes.

**The settings of PPMd's guess, and orders picked by it (lost).** The nine examples, 27 builds each, with the old settings of the two WebGPU pages:

| | Bytes a page | Smaller / same / bigger | Processor time |
|---|---:|---|---:|
| 24k steps, the bar | −1.9 ±0.8 | 15 / 4 / 8 | 1.17× |
| 64 renames drawn, not 32 | +0.5 ±0.8 | 11 / 3 / 13 | 1.12× |
| 100 renames drawn | −0.4 ±0.8 | 9 / 11 / 7 | 1.25× |
| The polish's limit at 16 or 64 bits, not 32 | 0 | 0 / 27 / 0 | 1.00× |
| Each move of declarations or statements the best of 8 by the guess | +0.4 ±0.8 | 11 / 2 / 14 | 1.18× |
| the best of 16 | +0.1 ±0.8 | 13 / 5 / 9 | 1.30× |

- The orders' guess was of the printed page. Without printing it they would take less time, but they aren't smaller at the same steps either, so that wasn't built.

**PPMd's guess at 900k steps (still pays).** Five 4 KB WebGL intros on seed 1000 (highway_4k, core_critical, newton_protocol, virgo_1302, knits_n_sips), with the guess and without: −8.0 ±2.0 bytes a page, all 5 smaller, in 0.72× the
processor time. The build without it was from before the ZIP header's last fix, so the walks' own cost is the fairer figure: −6.7 bytes a page, also 5 of 5.

**A shorter `http` header (nothing found).** `$h|%% S*t` starts the listener in one character less than `$h.Start()`, but the next header down needs two, and cmd prints an error there. Among the types of the assemblies PowerShell 5.1 loads
by itself, only HttpListener and TcpListener are network listeners by their names.

### The ZIP walks' starts, settings and shared locals (31 December 2026)

Fresh builds, paired by seed, at 20k steps; chosen on seeds 0, 100 and 200, confirmed on 1000 and up.

**Several starts for small ZIP pages (lost).** Brotli's search starts a page under 2 KB from eight unlike starts, the ZIP's from one. The same starts in the ZIP's search, on the two 1 KB examples and the ten intros made for
[the limit of the eight starts](#what-was-left-on-the-list-29-december-2026), 0.75 to 2.6 KB as a ZIP. Bytes a page against one start:

| | Pages | Builds | Bytes a page | Smaller / same / bigger | Processor time |
|---|---|---:|---:|---|---:|
| 24k steps, the bar | 12 | 36 | −0.7 ±0.2 | 18 / 12 / 6 | 1.17× |
| 4 starts | 12 | 36 | +0.4 ±0.3 | 12 / 11 / 13 | 1.02× |
| 8 starts | 12 | 36 | +0.2 ±0.4 | 11 / 14 / 11 | 1.02× |
| 16 starts | 12 | 36 | +0.7 ±0.5 | 15 / 6 / 15 | 1.03× |
| 32 starts | 12 | 36 | +0.7 ±0.5 | 14 / 7 / 15 | 1.05× |
| 8 starts, the confirming seeds | 5 of up to 1.2 KB | 30 | −0.4 ±0.2 | 12 / 12 / 6 | 1.00× |
| 16 starts, the confirming seeds | 5 of up to 1.2 KB | 30 | −0.4 ±0.3 | 12 / 11 / 7 | 1.00× |

- Only fluid_dynamics_101 gains, −1.5 ±0.6 with eight on six confirming seeds. kornell_box, which gains most with Brotli, gets +0.2 ±0.3. The two of 2.6 KB got 5 and 6 bytes bigger with 16.
- Not tried: seven unlike starts given the greedy polish that the first one gets.

**WGSL locals that share a place, as the search likes (lost).** [Merged always](#what-was-left-on-the-list-29-december-2026), two locals of one type of which the first is dead made pages bigger. Now the search could give both one name, and the second then
printed as `a=e;` instead of `var a=e;`. A walk through the function in its printed order turned down every state where the first was still in use. Feenikslintu has four such pairs, incendium one; the start shares none. Bytes a page on seeds 0 to 500:

| | Page | Builds | Bytes a page | Smaller / same / bigger | Processor time |
|---|---|---:|---:|---|---:|
| ZIP | feenikslintu | 6 | +2.2 ±0.9 | 1 / 0 / 5 | 1.12× |
| ZIP | incendium | 6 | +1.3 ±1.0 | 1 / 2 / 3 | 1.10× |
| Brotli | feenikslintu | 6 | +5.2 ±1.8 | 0 / 0 / 6 | 1.00× |
| Brotli | incendium | 6 | +0.5 ±5.6 | 4 / 0 / 2 | 1.05× |

- By their count of `var `, incendium ends with a pair shared in all 6 ZIP builds and 5 of 6 with Brotli, feenikslintu in 5 of 6 as a ZIP and in none with Brotli. So a `var ` less is taken where it is cheaper, but it saves
  next to nothing, and the walks seem to end elsewhere because of it. Why feenikslintu gets bigger with Brotli, where nothing is shared, wasn't looked into.
- The seven WebGL pages can't change. None won on the choosing seeds, so nothing went on to confirming ones.

**The walks' own settings (a hotter start kept).** They were chosen with Brotli's cost. The nine examples as ZIP, bytes a page against a first round from 8 to 0.5 bits (each later round at half the one before):

| | Seeds | Builds | Bytes a page | Smaller / same / bigger | Processor time |
|---|---|---:|---:|---|---:|
| 24k steps, the bar | choosing | 27 | −0.3 ±0.5 | 14 / 6 / 7 | 1.16× |
| from 16 bits | choosing | 27 | −1.5 ±0.7 | 18 / 3 / 6 | 1.12× |
| from 4 bits | choosing | 27 | +3.0 ±0.7 | 4 / 5 / 18 | 0.92× |
| to 1 bit | choosing | 27 | −0.5 ±0.5 | 10 / 8 / 9 | 1.05× |
| to 0.25 bits | choosing | 27 | +0.7 ±0.6 | 5 / 6 / 16 | 0.97× |
| from 16 to 1 bit | choosing | 27 | −0.8 ±0.6 | 12 / 8 / 7 | 1.18× |
| from 4 to 0.25 bits | choosing | 27 | +3.7 ±0.8 | 4 / 3 / 20 | 0.90× |
| 24k steps, the bar | 1000 to 1500 | 54 | −0.7 ±0.4 | 28 / 9 / 17 | 1.16× |
| **from 12 bits** | 1000 to 1500 | 54 | **−1.6 ±0.4** | 33 / 9 / 12 | 1.07× |
| from 16 bits | 1000 to 1500 | 54 | −1.3 ±0.4 | 31 / 9 / 14 | 1.12× |
| from 32 bits | 1000 to 1500 | 54 | +0.5 ±0.4 | 22 / 6 / 26 | 1.27× |
| 24k steps, the bar | 2000 to 2300 | 36 | −0.7 ±0.4 | 17 / 9 / 10 | 1.16× |
| **from 12 bits** | 2000 to 2300 | 36 | **−1.1 ±0.5** | 24 / 3 / 9 | 1.07× |
| 120k steps, the bar at 100k | 1000 to 1200 | 27 | +0.1 ±0.5 | 8 / 6 / 13 | 1.19× |
| **from 12 bits, 100k steps** | 1000 to 1200 | 27 | **−0.8 ±0.5** | 14 / 3 / 10 | 1.07× |
| from 16 bits, 100k steps | 1000 to 1200 | 27 | 0.0 ±0.7 | 12 / 5 / 10 | 1.13× |

- 12 bits was first tried on the seeds 1000 to 1500, so 2000 to 2300 are its confirming ones. At 100k steps the gain is within the noise.
- **The rest are level or lose,** each on the 27 choosing builds: the polish's single changes as 30% of the moves instead of 15% +1.0 ±0.5, its wide moves as 30% +0.2 ±0.6 and as none +0.6 ±0.6, both at 5% +0.4 ±0.6 and none of
  either +0.6 ±0.6; a move's odds falling twice as sharply with its cost (`TEMPER` 4) +0.1 ±0.6 and half as sharply (16) +0.2 ±0.6; `HIDDEN` at 8 instead of 16 +0.6 ±0.6; three quarters of the other moves drawn by
  their cost instead of half +0.1 ±0.6, and all of them +0.5 ±0.5.

## Search algorithms

Measured on the search at Brotli's cost (`search.cost: brotli`).

### What a candidate costs

- **Costing in bits** (the stream's bits, the top of its last byte left out, instead of its bytes).
  - Kept. Fewer candidates tie with the current state, so fewer moves are neutral. At 20k steps on the nine
    examples: 12 bytes smaller on seed 0 and 23 on seed 100, at the same speed.
- **Screening candidates with quality 9** (a worker draws N moves, compresses each changed page at quality 9
  and costs only the cheapest at quality 11; on the checkpoints of seed 0 and the nine examples, 2400 random
  moves each).
  - Not kept. One at a time, quality 9 ranked moves with rank correlation 0.62 at 25k and 0.49 at 100k
    (quality 10: 0.39 and 0.24; one quality-11 pass: 0.33 and 0.40) for 30% of a quality-11 call's time, so
    N=2–4 promised 1.3–1.6× the gain per second. In the search it didn't: on all 32 threads a quality-9 call
    took as long as a quality-11 one (10 ms on highway_4k; 8.5 against 1.9 ms on kornell_box), since it
    clears a hash table of megabytes per call and the threads share the memory bandwidth. N=3 made 3.5× the
    Brotli calls per step and took 3× (highway_4k) to 14× (kornell_box) the time.
- **Several moves per compression, credited by heat** (`MANCHEGO_HEAT_CREDIT=FILE` with `--resume ...
  --steps 0`: on the 25k, 50k and 200k checkpoints of two seeds and the nine examples, 300 trials each of 2,
  4 and 8 random moves on separate parts taken over into one state; each move's change in the batch's heat
  map against its real cost alone).
  - Not built. The credit predicts a move's cost badly: rank correlation 0.24–0.41 in the batch, and only
    0.39–0.51 even from the move's own page. Of the moves it credits as improving, 1–2% improve (it finds
    about half of those that do). Keeping the moves with a negative credit and checking them with one more
    compression gained a third to a half of what single moves gain per compression. A byte's heat is its
    share of the parse as it is; a move changes the parse around it, which the old heat can't tell. The
    measurement (`src/search/credit.rs`) was then removed (221ed3d); git history has it.

### The acceptance rule

- **Late acceptance hill climbing** (history 500).
  - Never beat DLAS.
- **Simulated annealing** (temperature falling geometrically from 1 to 0.1 bytes).
  - Lost to DLAS.
- **Longer DLAS histories** (15, 30 instead of 5).
  - 2–13 bytes worse on short builds. The history stays at 5, the paper's and pakettic's value.
- **A longer DLAS history on mature walks** (10 instead of 5; from the 50k checkpoints for 20k steps, three
  seeds, the seven 4K examples; stopped after 18 builds).
  - Not kept. 68,389 to 68,409 bytes over 18 builds (+20; smaller on 2, bigger on 12). As on short builds,
    the history stays at 5.
- **Fewer neutral moves** (an equal-cost candidate accepted with probability 1, 0.5 or 0.1, from a generator
  of its own so the moves stay the seed's; from the 50k checkpoints for 50k steps on three seeds and the
  nine examples, the quick polish).
  - Not kept. The walks' best before the polish: 85,665 bytes accepting every tie, 85,675 at 0.5 and 85,682
    at 0.1 (bigger on 13 and 11 builds, smaller on 6 and 5). After the polish 0.5 was 14 smaller and 0.1 17
    bigger, within the noise. Costs in bits already leave few ties, and the ones left are how a walk drifts
    across plateaus.

### Chains, walks and restarts

- **Several chains sharing one queue**, with the worse half **migrating** to the best now and then, or with
  **path-relinking merges** of the parts another chain differs in.
  - 3–5 bytes worse on short builds: the chains split the steps. At 200k steps, 11 bytes better than one
    chain at queue 32, but that gain was the shorter queue per chain, which walks at queue 4 give directly.
- **Parallel tempering**: chains from tight to loose acceptance that swap states.
  - DLAS ladders 10 bytes worse. Two annealing chains 3.5 better on short INCENDIUM builds, but worse on a
    slower-improving intro. Didn't stack with kicks. Needs chains that talk to each other, so it doesn't fit
    walks.
- **One search with a shorter queue** (`search.queue: 12` at 32 threads, one walk).
  - Intro-dependent (9 bytes better on newton_protocol, 8 worse on virgo_1302) at twice the time: it leaves
    cores idle. Walks replaced it.
- **Racing search configurations** (10 configurations, 8 examples, 300k steps, successive halving).
  - The plain search won and was the fastest.
- **Speculative costing** (`experimental.speculative 8 --walks 4`: each walk keeps 8 candidates of its
  current state in flight, half the walks; fresh 20k builds, three seeds).
  - Not kept. +61 bytes (13/1/13) at 12% less time.
- **Elite archive** (keep the K best distinct pages, polish each).
  - Even at best, worse at equal time: the elites sit in separate funnels of similar depth.
- **Polishing the best walk** (in rounds: walk 0 continues the best, the others start from partly randomized
  copies of it).
  - The copies fell 40–240 bytes behind and didn't recover. The 2–3 byte gain came from walk 0 continuing.
    Can't be rebuilt as one walk.
- **Pruning the walks to their best half** (`tools/prune_bench.py`: at the polish benchmark's 50k-step
  checkpoints, the best 4 of the 8 walks each continue twice, on different seeds, against all 8 continuing;
  150k more steps, the quick polish, three seeds, the nine examples).
  - Not kept. Summed over the 27 builds, the best walk was 39 bytes smaller at 100k steps, 33 at 150k and 23
    at 200k: the lead shrinks as the walks mature. The final pages were only 4 bytes smaller (smaller on 9,
    equal on 7, bigger on 11), within what the polish adds as noise. About 1 byte per build at best, against
    61 for the wide polish at 200k.
- **Restarts and strains** (`experimental.restart`, `strains`, `strain_share`): a stalled search restarts
  from scratch, or from the best with a share of it randomized.
  - Best on short INCENDIUM builds with the old packer's limited moves (−4). With every pass and move on,
    they stall after the first episode: 8–10 bytes worse on INCENDIUM at 500k steps, 8–17 on the 4 KB
    examples at 300k. Within 40k-step walks they rarely fire. Kept as an experimental setting.
- **Kicks** (`experimental.kick_after`, `kick_moves`): a stalled search continues from its best after a few
  random moves.
  - 3 bytes better on short INCENDIUM builds, harmful when kicking often. Even with plain search at 500k
    steps, at 1.6× the time. Removed from the code (see git history), as they gained nothing on mature walks
    either (below).
- **Merging walks by heat** (`--merge`, `--merge-rule heat|random`: a child starts as a copy of the first
  parent and takes each part the parents differ in from the parent whose bytes for it cost least in its own
  heat map, or from one at random; from the 50k and 100k checkpoints on three seeds and the nine examples,
  children of the best 2 and the best 4 walks and parents 0–3 each continued for 50k steps on two seeds,
  with a `tools/merge_bench.py`).
  - Not kept. Children start 17–40 bytes above their parents and don't catch up: after 50k steps the best
    parent's walks total 85,626 (from 50k) and 85,565 (from 100k), against 85,746 and 85,735 for the heat
    child of the best two, 85,786 and 85,739 for the random one, and more for children of four. Against the
    best parent the heat child of two was smaller on 8 and 5 of 27 builds (4.5 and 6.3 bytes bigger on
    average); heat beat random by about 1 byte a build. Two walks differ in only 21–66 parts (all local
    names are one part), so a merge swaps whole orders and name sets between funnels. `--merge` and its
    benchmark were then removed (221ed3d); git history has them.

### The moves

- **Adaptive move weights** (scaled by recent acceptance).
  - Worse than fixed weights.
- **Uniform moves** (pakettic's rule: every swap and option equally likely, no name moves).
  - Even on INCENDIUM, much worse where names matter.
- **Heat-targeted moves** (`experimental.heat_target`): a statement or name move is the one of K whose
  changed bytes are most expensive in Brotli's parse.
  - Costs 35–45% of the steps; 26–30 bytes worse on short builds of a still-improving intro. 10 bytes better
    on INCENDIUM at 1M steps (4 of 5 seeds) at twice the time per step. Removed from the code (see git
    history), as they gained nothing on mature walks either (below).
- **The experimental features on mature walks** (from the 100k checkpoints of seeds 0 and 100 and the nine
  examples: plain steps, kicks after 5000 steps, heat-targeted moves of 4 and copy-linked moves of 4;
  compared at equal time by the walks' checkpoints every 2k steps, the best walk in whole bytes).
  - None kept on. Over 80–115 s each, plain steps gave 57,083 bytes over 18 builds, kicks 57,094 (bigger on
    8, never smaller) and heat-targeted moves 57,080 (4 smaller, 3 bigger). Copy-linked moves over 35–47 s:
    57,090 against 57,094 for plain (5 smaller, 3 bigger). Within the noise or worse; on these walks the
    heat-targeted and linked moves cost about as much per step as plain ones. All three were then removed
    from the code; git history has them.
- **Copy-linked moves** (`experimental.link_moves`): a second move where the first one's bytes are copied
  from or to.
  - Roughly even at equal time (two seeds). Large K costs 3–5× per step. Removed from the code (see git
    history), as it gained nothing on mature walks either (above).
- **Relocations in the walks** (a move in an order, the declarations, a statement run, the module names'
  ranking, the fields or a script reorder group, moves one item to another's place half the time instead of
  swapping two; three measurements: from the 50k checkpoints for 20k steps, three seeds, the seven 4K
  examples, the walks' best, twice with different random draws; and fresh 20k builds of the nine examples on
  two seeds).
  - Kept, a small gain. Resumed: 79,982 to 79,964 (−18; smaller on 12, bigger on 4), and again 79,976 (−6; 7
    and 7). Fresh: 57,246 to 57,233 (−13; smaller on 8, bigger on 10, ±19 bytes a build either way).
    Together 37 bytes smaller over 60 builds (27 smaller, 21 bigger), about half a byte a build, at the same
    speed per step. In the polish the same relocations add nothing ([below](#the-final-polish)). The first
    measurement alone overstated it: two arms of 21 resumed builds differ by up to ~12 bytes from seed noise
    alone.
- **Move weights for mature walks** (from the move statistics of 5k steps resumed at the 100k checkpoints of
  six examples: improvements per try were 0.58% for script names, 0.53% commas, 0.49% choices, 0.34% local
  names, 0.15% module names, 0.08% statements and 0.025% declarations, none for the alias key, swizzle set
  and object keys; weights moved towards the frequent improvers: declarations 0.15 to 0.05, module names
  0.35 to 0.25, statements 0.2 to 0.1, choices 0.1 to 0.2, script names 0.25 to 0.35, local names 0.25 to
  0.3, commas 0.03 to 0.06, object keys 0.1 to 0.03; from the 50k checkpoints for 20k steps, three seeds,
  the seven 4K examples).
  - Not kept. 79,982 to 79,978 bytes (−4; smaller on 8, the same on 7, bigger on 6). The rarely improving
    kinds still find the improvements the others can't; a fixed reweighting changes nothing at this
    maturity.
- **Relocations of local name groups** (on top of the relocations in the walks: the local-name move that
  swaps two groups sharing a function moves one to the other's place half the time, the groups between shift
  their names; from the 50k checkpoints for 20k steps, three seeds, the seven 4K examples).
  - Not kept. 79,976 to 79,977 bytes (+1; smaller on 7, the same on 6, bigger on 8).
- **Two moves in a candidate** (a fifth of the walks' candidates make a second random move; on top of the
  relocations in the walks, from the 50k checkpoints for 20k steps, three seeds, the seven 4K examples).
  - Not kept. 79,976 to 79,980 bytes (+4; smaller on 8, the same on 4, bigger on 9). Like the kicks (above),
    a mature walk gains nothing from bigger steps.
- **Near swaps in the walks** (half the swaps of the module names' ranking, the fields and a statement run
  take the second place 1–3 from the first instead of anywhere; without the relocations, from the 50k
  checkpoints for 20k steps, three seeds, the seven 4K examples).
  - Not kept. 79,982 to 79,977 bytes (−5; smaller on 7, the same on 8, bigger on 6), within the noise.

### The start

- **A consistent start** (before the walks, a greedy descent over group moves only: every flip that puts one
  operand text on the same side of one operator family everywhere, `x*.5` and `.5*y` both becoming `x*.5`,
  `y*.5`; and every statement run sorted by one rule shared across functions and shaders: by text, by text
  descending, by the order a text first appears, by the order it last appears. 20k builds of the nine
  examples on three seeds, with and without).
  - Kept, always on. 85,961 to 85,825 bytes (−136; 16 smaller, 2 the same, 9 bigger). The start itself is
    7–27 bytes smaller; virgo_1302 keeps 20–23 bytes of it after the search on every seed, and feenikslintu,
    knits_n_sips and incendium 3–12. The 1K intros lose 1–3 bytes and core_critical up to 11 on two seeds.
    As group moves in the polish of mature walks (25k and 200k checkpoints) they found nothing: the walks
    had already aligned whatever pays one change at a time. The pass takes a few seconds on a 4K intro (4–6
    rounds of 70–100 moves).
- **Choice and comma group moves in the consistent start** (every `/*@ALTERNATIVE*/` with the same option
  texts set to the same option at once, one move per option; all comma bodies on or all off; `--steps 1`
  builds of the seven 4K examples).
  - Not kept. The start was 1 byte smaller on highway_4k and the same on the other six, though highway_4k
    has a group of 19 choices with the same options and virgo_1302 one of 10. The walks and the polish
    already set them one at a time.

### The mid-walk polishes

- **Walks resumed from polished states** (every walk of the 50k checkpoints quick-polished before its 20k
  more steps, against the same walks resumed as they were; three seeds, the seven 4K examples, the final
  page after the quick polish).
  - Led to the mid-walk polish (below). 79,935 to 79,883 bytes (−52; smaller on 12, the same on 5, bigger on
    4), no example bigger in total, at 2.5% more time. The walks' best before the final polish was 67 bytes
    smaller.
- **A mid-walk polish, once** (each walk quick-polishes its best at half its steps and goes on from it on a
  new seed with a fresh acceptance history; fresh 20k builds, the nine examples, three seeds, on top of the
  relocations).
  - Replaced by a polish every quarter (below). 85,830 to 85,729 bytes (−101; smaller on 17, the same on 6,
    bigger on 4; virgo_1302 −27, newton_protocol −21, knits_n_sips −16, feenikslintu −14, incendium −13;
    every example the same or smaller), at 12% more time: a walk's quick polish runs on its own share of the
    threads. Unlike the kicks and restarts (above), it doesn't leave the walk's funnel: it takes the walk to
    the bottom of it for the single changes, which random moves rarely reach, and the walk goes on from
    there.
- **A mid-walk polish every quarter** (after each quarter of a walk's steps, the quick polish of its best
  and on from it; fresh 20k builds, the nine examples, three seeds).
  - Kept, always on. 85,729 to 85,638 bytes against one polish at half the steps (−91; smaller on 14, the
    same on 4, bigger on 9) at 14% more time; against no mid-walk polish 85,830 to 85,638 (−192; smaller on
    21, the same on 3, bigger on 3; knits_n_sips −57, core_critical −31, newton_protocol −30, virgo_1302
    −28) at 28% more time, far more than 28% more steps give at 20k. On fresh 200k builds (the nine
    examples, five seeds) against no mid-walk polish 142,214 to 142,137 bytes (−77; smaller on 24, the same
    on 11, bigger on 10; core_critical −27, highway_4k −23, knits_n_sips −23, newton_protocol −18,
    feenikslintu +17) at no measurable time cost (3% less in total, within the noise of single builds). More
    parts and the wide polish part way: below.
- **More mid-walk polishes** (`experimental.walk_parts` 8 and 16 instead of 4; 8 with one polish round,
  `mid_polish_rounds 1`; fresh 20k builds, the nine examples).
  - Not kept: no gain at equal time. Against 4 parts at 20k (three seeds): 16 parts −94 bytes (19/2/6) at
    23% more time, 8 parts −67 at 9% more, 8 parts with one round +5 at 14% less. But 4 parts at 25k steps,
    the same time as 16 parts, are as good: over 81 builds (nine seeds) 16 parts against 25k steps −16
    (44/7/30, p 0.13), on the six seeds after the first three +64; 8 parts against 25k steps +1. At 20k the
    walks still gain from steps (25k against 20k −133 over 54 builds, 31/12/11), and 30k gains no more than
    25k (−129).
- **A polish when the best stalls** (`experimental.stagnation_polish 1000`: also a quick polish when a
  walk's best hasn't improved for 1000 steps; fresh 20k builds, three seeds).
  - Not kept. −53 bytes (14/5/8, p 0.29) at 13% more time, less than the same time in steps.
- **A slack after the mid-walk polish, or polishing the current state** (`experimental.polish_slack 8`: the
  acceptance history refilled 8 bits above the polished cost; `polish_current`: the polish of the walk's
  current state instead of its best; from the 50k checkpoints for 20k steps, three seeds, the seven 4K
  intros).
  - Not kept. Slack ±0 (9/4/8), current +9 (10/0/11).
- **Focused polish rounds** (after a round of the quick polish that keeps moves, cost only the moves that
  came within 32 or 64 bits of improving when last costed, until such a round keeps nothing, then a full
  round again; fresh 20k builds, the nine examples, three seeds).
  - Not kept: no better than fewer steps. Within 32 bits: −2 bytes (9/11/7, p 0.80) at 9% less time; within
    64 bits +20 (7/10/10) at 8% less; with 4 walks at queue 8 and 50k steps, 64 bits +52 against the same
    without, at 5% less time. The walks' mean before the final polish was 23–27 bytes worse (p 0.05–0.09):
    the moves that only improve after others are kept are skipped until the next full round. On
    core_critical moves within 32 bits were 14% of the moves and 52% of the improvements, within 64 bits 30%
    and 64%.
- **Fewer letter swaps in the mid-walk polishes** (`experimental.mid_polish_letters`: only swaps with unused
  letters, all swaps but only in the last of the three polishes, or none; fresh 20k builds, the nine
  examples, seeds 400, 500, 600).
  - Unresolved, off by default. All save time at no size difference the 27 builds can show: unused −15 bytes
    (±53 at 95%; 14/3/10) at 6% less time, last +8 (±49; 13/3/11) at 8% less, none −5 (±62; 10/5/12) at 11%
    less. The mean walk is 16–28 bytes worse in each (not significant). What the saved time buys spent on
    steps isn't measured; it would be about 10–15 bytes.
- **The wide polish part way** (`experimental.mid_polish_wide half`: the wide polish instead of the quick
  one at the first mid-walk polish past half the steps; from the 100k checkpoints for 100k steps, three
  seeds, the seven 4K intros).
  - Unresolved. 79,650 to 79,626 (−24; 8/8/5, p 0.58) at 26% more time; the mean walk −31 (16/1/4, p 0.012).
    feenikslintu −32, incendium +18.
- **Don't-look bits in the mid-walk polishes** (`experimental.dont_look`: the moves on parts changed since
  the walk's last polish first; fresh 20k builds, three seeds).
  - Not kept. +10 bytes (6/12/9) at 2% less time.

### The final polish

- **Polishing the three best walks** (the polish with pair swaps and relocations, of each walk's end).
  - Kept. On the same search results the nine examples are 30 bytes smaller than with the best walk polished
    alone (feenikslintu's second walk polishes 21 bytes below the first's). The polish costs up to three
    times the time, so it is part of the wide polish (`--polish`; by default from 100k steps).
- **The wide polish against equal-time extra steps** (`tools/polish_bench.py`: checkpoints of 200k-step
  builds, three seeds, the nine examples; each resumed with the quick polish, the wide polish, or the steps
  the walks make in the wide polish's extra time).
  - Kept, by default from 100k steps (`search.polish: auto`). The wide polish beat the extra steps at every
    maturity, in total over the 27 builds by 230 bytes at 25k steps, 132 at 50k, 79 at 100k, 74 at 150k and
    61 at 200k; it lost on 1–3 of the 27 at each step. It is cheaper on matured states: 22 s on average at
    25k, 12 s at 200k (about 6 300 and 3 300 steps). The gain is mostly on the 4K intros (feenikslintu 26–59
    bytes over the three seeds at every step); the 1K ones gain nothing.
- **A cheaper wide polish: only the hottest share of its pair moves** (each round costs all single moves and
  the share of pair swaps and relocations with the hottest changed bytes, optimizer::changed_heat; from the
  polish benchmark's 50k and 200k checkpoints, seeds 0 and 100, the nine examples, shares 1, ¼, 1/10 and
  1/20 against the quick polish).
  - Not kept. Of the wide polish's gain over the quick one (111 bytes at 50k, 47 at 200k over 18 builds), a
    quarter of the pair moves kept 92% and 72%, a tenth 72% and 34%, a twentieth 56% and 23%, for 30%, 17%
    and 13% of the candidates (about 0.3 ms each on 32 threads). The hottest twentieth is still 2–3 s on a
    4K intro, against the target of under a second for half the gain that would let it replace the quick
    polish on short builds; and on mature walks the heat ranks the improving moves worse (the hottest
    quarter held 69% of the gain at 50k, 58% at 200k), where 12 s of the full wide polish beats spending it
    on steps. Kept as it is.
- **The wide polish of every walk** (8 instead of the best 3; `--steps 0 --polish` from the polish
  benchmark's 200k checkpoints, three seeds, the nine examples; stopped after 14 builds).
  - Not kept. 1 byte smaller over 14 builds (highway_4k), the rest the same, at 2.8 times the polish's time
    (474 s against 170). The best three walks hold the polish's winner.
- **The wide polish's three walks chosen after a quick polish** (every walk quick-polished first, then the
  best three by that wide-polished; 200k checkpoints, three seeds, the nine examples).
  - Not kept. 1 byte smaller over 27 builds (highway_4k), the rest the same, at 1.25 times the time. The
    walks' own ranking already picks the right three.
- **Statement and name relocations in the wide polish** (a statement of a run to another place in it, the
  ones between shift; a module name's rank to another place, the names between shift; `--steps 0 --polish`
  from the 200k checkpoints, three seeds, the nine examples).
  - Not kept. The same 27 pages as without. Most statement runs are pairs (all twelve on INCENDIUM), the
    longest 3–6 statements, and the walks and pair swaps have already ordered them. The ~150 rank
    relocations per round (13 module names on INCENDIUM) shift many names at once and never improved.
- **Relocations in the script's reorder groups in the polish** (a member of a `/*@REORDER*/` page group or a
  reorder group the build found in the script, 4–12 members on five examples, to another place, the ones
  between shift; 200k checkpoints, three seeds, the nine examples).
  - Not kept. The same 27 pages. On core_critical's 50k checkpoint relocations improve in the early rounds
    (3–15 a round), but a swap or flip that improves more is always kept first and leaves them no gain, and
    once the swaps converge no relocation improves: the same polish, step by step.
- **Pairs of choice and comma changes in the wide polish** (every two `/*@ALTERNATIVE*/` or comma-body
  changes at once, a few thousand more moves a round; 200k checkpoints, three seeds, the nine examples).
  - Not kept. 4 bytes smaller over 27 builds (knits_n_sips −3 and core_critical −1 on one seed, the other 25
    the same) at 5% more polish time: within the noise the plan counts as no effect, though it never made a
    page bigger.
- **Mildest ascent out of the final optimum** (after the polish, its 10 least-worsening single changes, each
  made alone and polished again, the smallest kept when it beats the polish).
  - Kept, on by default (`search.mildest_ascent`). `--steps 0 --polish` from the 200k checkpoints (three
    seeds, the nine examples): 85,453 to 85,424 (−29; smaller on 9, the same on 18, bigger on none, p 0.004)
    at 21% more polish time (376 to 454 s over 27 builds); virgo_1302 −14, incendium −6. As the end of fresh
    20k builds (three seeds): −5 (8/18/1, p 0.04) at 6% more time. A step uphill and down again reaches the
    neighbouring optima the polish's single changes can't.
- **20 moves in the mildest ascent instead of 10** (polish only from the 200k checkpoints of today's search
  and of the polish benchmark, three seeds each, the nine examples, letter moves on).
  - Kept after the wide polish. −19 bytes over 54 pages (10 smaller, 44 the same, none bigger, p 0.002) for
    about 5 s more a build: under 1% of a 200k build, about 20% of a 20k one, so the quick polish keeps 10.
- **Exhaustive name rotations in the wide polish** (`experimental.name_cycles 8`: both rotations of every
  three module names within 8 ranks and of three local name groups sharing a function; from the 200k
  checkpoints).
  - Not kept. The same 27 pages, at 10% more polish time.
## Rejected without measuring

- **A persistent archive between builds:** start a build from the last build's best state, so a long
  search continues across edits of the intro. Rejected to keep builds repeatable and predictable: a
  build depends only on its sources and settings, and its rebuild command gives the same file.
- **Gray-box linkage, partition crossover, GOMEA:** exact only when the cost splits into
  independent parts, which Brotli's doesn't, and our merges and copy-linked moves lost
  ([review/lit_allocation.md](review/lit_allocation.md)). Worth reopening only if a count of the
  copy graph's components over the parts two walks differ in says the cost splits.
- **Restarts at long budgets, tuning by racing, go-with-the-winners, learning-curve ranking:** our
  walks' results are light-tailed and a walk's region is fixed by 25k steps, where these pay
  little ([review/lit_allocation.md](review/lit_allocation.md)). Simulated on the checkpoints, 16
  early walks halved to 8 at 25k gain about a byte a build at equal wall time.
- **Walks on different encoder settings:** fresh builds on other encoder settings found none
  better than the default (Zopfli passes 3, refining 1000), so a mix of settings across the walks
  has nothing better to mix in.
- **An exact incremental cost:** after an edit at byte p, only match finding before p−128 and the
  first Zopfli pass before p−495 are reusable, at most 17–19% of a call (≤1.2×)
  ([review/lit_compression.md](review/lit_compression.md)).

## Tuning settings per intro

A tuner raced setting values over paired seeds and stored the winners for later builds; a portfolio
mode ran many searches and continued the best. Both were removed:

- Builds with the tuned values gained 43 bytes over nine intros against plain builds, 33 of them on
  core_critical, within the seed spread elsewhere.
- Values raced alone didn't add up: on knits_n_sips the chosen values together lost 16 of the bytes
  they gained separately.
- The portfolio alone gained nothing over one long search.
- The one consistent finding, Zopfli passes 3 with refining 1000, became the default encoder.

## Names

| Experiment | Result |
|---|---|
| **Freeing every kept one-letter name** (`opt.keep_short_names: false`) on INCENDIUM | 40 bytes worse at 1M steps. Releasing one now and then (`opt.short_name_release: 0.01`) was 11 better, on 5 of 5 seeds. |
| **Clone-guided release**: a released name's locals join their clone partner's group | ±5 against a spread of 10, about what releasing more often gives alone. |
| **Regrouping clones at restarts** (a seeded clustering per episode) | No measurable effect: the gain from clone naming is in the start. |
| **`opt.local_group_moves`** 0, 0.05, 0.15 and 0.3 on INCENDIUM | All worse than 0.5. Fixed groups (0) 12 bytes worse. |
| **`opt.group_local_names` on by default** | highway_4k 12–16 bytes worse at every share. Stays per intro. |
| **Splittable clone groups** (`opt.local_group_moves` with `opt.clone_names`) | core_critical 9–12 bytes better, newton_protocol 5–7 worse. Off by default. |
| **Restoring scrambled names without the compressor** (INCENDIUM's 80 one-letter locals scrambled: 100–125 bytes worse) | Names in order of first use: 28 bytes worse than the hand naming after a search. A distinct k-gram count as the cost: as good as clones from a lucky start, but depends on the start. **Clones** (masked 6-token runs, agglomerative clustering) beat the hand naming by 13 bytes unsearched and 7 searched: this became `opt.clone_names`. Runs of 4, 8 and 10 tokens were worse than 6. |
| **`opt.clone_names` without search, chosen by page size** (the starts the search picks from, by source name, per function and by clones, each page compressed; the nine examples and minimal, `--no-search`) | The clone grouping was the smallest or tied on all ten, so nothing changed; not kept. Against no clone grouping it is 0–72 bytes smaller (core_critical 72, newton_protocol 41, highway_4k 23, virgo_1302 15, knits_n_sips 1), never bigger: the 16 bytes knits_n_sips once lost are gone. |
| **Leaving the script's names out of the search state** | The same page as `opt.skip_moves: [js_names]`. |
| **WebGL aliases: 100 letter candidates** (`opt.webgl_aliases.candidates: 100`) instead of 6 | Up to 18 bytes smaller unsearched (knits_n_sips), nothing searched: switching the whole alias set is always rejected. |
| **Three-letter aliases** (`opt.webgl_aliases.letters: 3` or `auto`) | Never won: core_critical 25 bytes worse, highway_4k 8. |
| **Only aliases no other property has** (`opt.webgl_aliases.mode: unique`) | core_critical about 55 bytes worse than `chrome_firefox`. |
| **Letters as part of the search state** (`opt.letter_moves 0.1`: the shader names' one-letter alphabet searched, a move trading two letters and the quick polish's letter swaps; fresh 20k builds, the nine examples, six seeds; then 200k builds) | **Kept, on by default.** On 200k builds (resumed from the 100k checkpoints of today's search for 100k steps, the nine examples, three seeds) −73 bytes over 27 builds (20/1/6, p 0.009) at 9% more time, and −49 against the default given 110k steps (18/0/9, p 0.12; the mean walk −45, 22/1/4, p 0.001); the extra 10k steps alone gave −24. On fresh 20k builds: against 20k steps −215 bytes over 54 builds (41/2/11, p < 0.001) at 51% more time; against 30k steps (40% more time) −86 (33/1/20, p 0.10), still at 8% more time. The walks' mean is 27 worse than at 30k steps: the gain is in the polishes' letter swaps. From the 50k checkpoints for 20k steps −13 (12/1/8) at 39% more time. kornell_box and fluid_dynamics_101 gain most (11–17 bytes each over three seeds). |
| **The names' alphabet by letter frequency** (`opt.name_alphabet frequency`: the letters the page uses most first) | Not kept. +7 bytes over 27 fresh 20k builds (15/0/12); `--steps 1` −10 on the ten examples. |

**INCENDIUM's settings one at a time** (at Brotli's cost, 50k steps where known): without `keep_short_names` 33 bytes
bigger (8 December 2026), the page as long but the `advect` shader's names compressing worse; with the `fields` move 11.5 bigger and with
`js_names` 10; without the old packer's hand-picked names 3 bigger; without the `operands` move 1 bigger; comma bodies and
the `inline`, `inline-multi` and `reuse` passes changed nothing; `dce` 1.5 bigger on average, and `opt.js.minify` on the
hand-minified script 4.5. `group_local_names` was worth about 44 bytes there, and cost highway_4k and knits_n_sips about 25 each.

**The first letter of the WebGL aliases free** instead of always `j[0]` (10-second searches): kornell_box 944 to 939 bytes and minimal
726 to 717; core_critical and highway_4k within the noise.

### Freer names on INCENDIUM (December 2026)

Measured on an older search. On the one that gives names one by one [it is the other way round](#what-was-left-after-the-guess-31-december-2026).

INCENDIUM's project file held the search back: `keep_short_names` with `short_name_release: 0.01`
kept its 53 one-letter names, `skip_moves: [fields, aliases]` its struct fields, and
`group_local_names` ties locals of one source name. Whole `.cmd` files of long searches on 32 threads,
several numbers are seeds 0, 100 and 200, all but the settings named as in the project file (`aliases` has no
effect on WebGPU):

| Settings | `tcp`, 500k steps, 4 min | `tcp`, 2.7M, 20 min | `zip`, 900k, 9 min | `zip`, 2M, 19 min |
|---|---|---|---|---|
| the project file's | 3768, 3769, 3762 | 3754, 3753 | 3756, 3765 | 3760 |
| **fields free, release 0.1** | **3752, 3764, 3761** | **3745, 3746** | **3759, 3756** | |
| fields free, release 0.3 | 3757, 3760, 3758 | | | |
| release 0.1 | 3762 | | | |
| fields free | 3763 | | 3763 | |
| no `group_local_names` | 3795 | | | |
| no `keep_short_names` | 3815 | | | |
| none of the three (the defaults) | 3830 | 3814 | 3855 | 3855 |

- **Without the limits the page is 60 to 100 bytes bigger, and time doesn't close the gap.** Five times
  the steps took 16 bytes off with Brotli, and twice the steps none with PPMd. The author's names are a start the search
  doesn't find by itself: freeing them all is the dearest single change (47 bytes), ungrouping the locals
  the next (27).
- **Loosened, not lifted, they are better.** Struct fields free and ten times the releases was smaller on
  each of five Brotli pairs, by 7 bytes on average at 500k steps and 8 at 2.7M, at 5 to 12% more time. 0.1
  and 0.3 are the same.
- **At the default 20k steps**, seeds 0, 100, 200 and 300, it is 3 bytes bigger on average with Brotli (0,
  +10, +1, +2) and 10 smaller as a ZIP (−13, −6, −8, −15). A ZIP's long searches gain nothing sure from
  it (+3 and −9).
- **Brotli wins on INCENDIUM after long searches**, 3745 to 3756 bytes, the best of each.

## Shader and script passes

Measured and left out:

- Nesting `x=f(x,a);x=f(x,b);` into `x=f(f(x,a),b)`: 5 bytes worse.
- Reassociating `x-(y-z)`: no gain.
- `#define` aliases for builtins (GLSL Shader Shrinker): 18–37 bytes worse each. Repeated names are
  nearly free already.
- Inlining a shared hash function: 7 bytes worse.
- Operand flips in the random search: the polish does them better.
- Folding `PI*2` into a new literal: one long literal repeated compresses better than several.
- On INCENDIUM's hand-written shaders, the simplify, inline-locals and float-loops passes each take
  about 70 bytes off the page and land within the seed spread: the shorter code compresses worse.
  Inlining, reuse and comma bodies change nothing there.
- Dropping the script's top-level `var`/`let`/`const` keywords (`opt.js.drop_top_level_vars`) cost highway_4k about 15 bytes at Brotli's
  cost. At the final coding, with the names without a value dropped too, it takes 7 off.
- The context's name in front of every WebGL call against bare calls inside `with`: the prefix costs
  1–20 bytes, so six examples use `with`.
- Argument flips (`min`, `max`, `dot`, `distance` arguments in either order) and halves (`x*.5` /
  `x/2.`) as choices (`opt.rewrites arg_flips,halves`): fresh 20k builds, six seeds, −59
  bytes over 54 (25/5/24, p 1.0; −76 on the first three seeds, +17 on the next three) at 5% more
  time; flips alone from the 50k checkpoints −17 (8/3/10). Not kept.
- **Equivalent spellings as hidden choices** of the consistent start and the polish (December
  2026, not kept): `i++` / `i+=1`; `x+=e` / `x=x+e` / `x=e+x` (and `-`, `*`, `/`); `?:` / `if` in
  returns and assignments; `a-b` / `-b+a`; WGSL `var a:T=e` / `var a=e`, `var` / `let`, `vec3f` /
  `vec3<f32>` / `vec3`; `distance` / `length`, `clamp` / `min(max())` / `saturate`, `pow(x,2.)` /
  `x*x`; argument flips; halves; and, rounding differently, `mix`, `normalize` and `inversesqrt`
  written out and a common factor taken out. Each rule was offered everywhere and only where the
  form makes a 6-token run the page already has, with a group move per form.
  - **On finished pages nothing helps.** On the 24 pages of the 200k checkpoints (eight examples,
    three seeds) after the wide polish and the mildest ascent, none of the 4,808 other forms made
    alone gives a smaller page. With the group moves and the quick polish, every rule gains 0
    bits but halves in matching runs (39 bits, two INCENDIUM pages), halves everywhere (2 bits)
    and flips (1 bit).
  - **In the whole polish** (all the exact rules, flips and halves on from the checkpoint's load):
    0 bytes over 15 pages (3/10/2).
  - **From the consistent start** (`--steps 1`, nine examples) the pages differ by the path taken:
    all the exact rules +21 bytes, flips and halves too +40. The best, compound assignments in
    matching runs, −22 bytes, is core_critical alone (−26), and gains nothing on its 200k pages.
  - `++i` as a statement was at least 21 bits bigger at every place costed.
- The consistent start's statements with the most repeated first (`opt.start_rules shared_first`):
  −14 bytes over 27 fresh builds, on incendium only (2/24/1). `decl_order` never changes a
  page.

## Brotli encoder

- **The defaults** (`zopfli_passes` 3 and `refine_iterations` 1000 instead of stock's 2 and 100), measured with the
  search at Brotli's cost: 45 bytes smaller over the ten examples at 20k steps, on every seed, at 1.26× the time.
  INCENDIUM at equal time 6.9 bytes smaller on average (5 of 8 seeds). They won the settings race on five of nine
  examples, and the `--no-search` builds were 58 bytes smaller in total. The gain isn't even: knits_n_sips and
  core_critical 25–32 bytes smaller, virgo_1302 15 bigger, highway_4k 7 and kornell_box 3. Measured again:
  [above](#re-measured-on-todays-search-december-2026).
- **rust-brotli against Google's C encoder:** the same stream on about 97% of pages, a few bytes either way on the rest.
- **A per-thread pool of the encoder's buffers** took 9% off a call at 32 threads (allocator contention).
- **Inside a call,** beside the shares [above](#what-the-measurements-established): histogram clustering 9–16%, block
  splitting 3%.
- **Parameters:** block size, NPOSTFIX/NDIRECT, a size hint, literal context modelling off, every
  window from 16 bits up: none gives a smaller stream for our pages.
- **15 quality-11 limits raised, 465 settings per page:** 2 bytes on 11 searched pages, 94 on 10
  unsearched ones. Tree depth, compare length, splitter iterations and histogram limits change no
  stream at all.
- **Encoder settings swept on the finished page** (125 settings: Zopfli passes 1–5, candidates 3–8, refining
  50–3000, both modes and every block size; the 27 final pages of the polish benchmark's 200k checkpoints
  after the wide polish): no setting beat the default on any page. The nearest, refining 3000, was 26 bytes
  bigger in total; stronger ones were bigger still. A searched page is fitted to its encoder. Not built.
- **Zopfli candidates 8** (`brotli.zopfli_candidates`): no better per step than passes 3 with refining 1000,
  and 20% fewer steps.
- **More Zopfli passes** (4, 8): no better than 3, at 1.5–3.6× the time.
- **A fork reusing matches over the unchanged prefix:** not done. Match finding is at most 18% of a
  call, so it would save 5–9%.
- **Encoder settings on fixed pages** (December 2026: the nine unsearched pages and the 27 final
  pages of the 200k checkpoints): splitter rounds 10 instead of 3
  and keeping the best Zopfli pass change nothing on the final pages; Zopfli damping (1, 3) and
  context-aware literal costs make the 27 final pages 390–880 bytes bigger in total; the default splitter
  seed (7) is the smallest of 17 on every page. **A local search of the literal context map** is 9 bytes smaller on the 27 final pages (smaller on 9, bigger on none) and 17 on the
  unsearched ones, but triples a build's time as the search's cost. **Kept for the written file
  alone:** it tries its streams with 4 rounds as well and keeps the smallest, at no measurable time
  (on 2k-step searches of the nine examples the same pages, 3 bytes smaller in total; the nine
  unsearched builds 21 bytes smaller, none bigger). The six settings stay in the code, off for the
  search (`brotli:` in [SETTINGS.md](SETTINGS.md#brotli)).
- **Closed probes of the encoder** (December 2026, on the 27 final pages of 200k builds and the nine
  unsearched ones): the other literal context modes (LSB6, MSB6, signed) forced instead of UTF8 make
  0 of the 27 smaller; 1–3 match candidates in the first Zopfli pass instead of 5 make pages bigger; the
  page as two metablocks is bigger on all 36.
- **A coding of our own for the written file** (`src/recode/`, [BROTLI.md](BROTLI.md#the-written-files-own-coding)):
  kept. It takes the encoder's smallest stream apart into its choices (the parse, the block types, the
  context maps, the prefix codes) and anneals them, every change measured in the stream's exact bits.
  Against the file as it was written before (both modes, every block size, the context map search), on
  saved pages, every stream decoded:

  | Pages | Bytes | A page | The codes alone |
  |---|---:|---:|---:|
  | 27 default 20k builds | −1257 | −46.6 | −197 |
  | 27 final 200k pages | −1250 | −46.3 | −158 |
  | 9 unsearched pages | −622 | −69.1 | −134 |

  None is bigger. *The codes alone* is each code's symbol counts smoothed for the smallest description
  and symbols together, where the encoder smooths by one fixed rule. The rest comes from choosing
  the parse, the types and the maps together with the codes they lead to.
- **No redundant clearing in a call** (resetting only the H10 buckets a call used instead of
  filling the whole 512 KB table, and no pool zero-fill of buffers the encoder overwrites): the
  same streams, 3.8 to 1.6 MB written a call on incendium, but no measurable time (1.005 of the
  time, 2k steps from the 50k checkpoints). Kept, as it changes no stream
  ([BROTLI.md](BROTLI.md), vendor/brotli/MANCHEGO.md).
- **A smaller H10 bucket table** (2^14 or 2^12 buckets instead of 2^17, 512 KB, for pages of a
  few KB): the same streams down to 2^10 (`brotli_probe streams`, 2574 streams; 2^8 changes
  newton_protocol's, as the tree depth limit starts to bind), but no measurable time: 0.991 and
  0.999 of the time (2k steps from the 50k checkpoints, eight examples, the median of 3; a
  single example varies 1–2% between runs). The table's cache misses are not what a call waits
  on. Not kept.
- **Stopping a rejected candidate after a Zopfli pass** (measured offline, not built): each
  candidate's estimate after each pass (the shortest path's cost), predicted as its parent's cost
  plus the difference of their estimates, against DLAS's threshold. 2k-step walks of 8 examples
  resumed from the 50k checkpoints (83k candidates) and fresh 2k-step walks of 6 (75k). Pass 1
  predicts as well as pass 2 or 3. The real cost is mostly above the prediction (median +50 to
  +64 bits, a long upper tail) and rarely far below it (0.1% of candidates: 12 bits mature, 52
  fresh), so scaling the difference doesn't help. Stopping after pass 1 when the prediction is
  above the threshold by a margin:

  | Margin | Mature: stopped, accepted lost | Fresh: stopped, accepted lost |
  |---:|---|---|
  | 8 bits | 50%, 33 of 4151 (3 of 114 improvements) | 40%, 197 of 8956 (15 of 544) |
  | 16 | 36%, 4 (none) | 29%, 82 (5) |
  | 32 | 21%, none | 16%, 19 (1) |

  A stopped call skips passes 2 and 3 and everything after the parse, about 60% of a call (the
  shares under [What the measurements established](#what-the-measurements-established)), so a margin of 16 would take about
  20% off the walks' Brotli time, 32 about 10–12%. Without lost acceptances a walk takes the same
  steps, so its pages stay the same; mature walks at 32 bits lost none.
  - *Most losses came from stale pairs.* A state polished or resumed keeps the estimate and cost
    of an earlier page, so its children were predicted from further away (1% of the mature
    candidates, 16% of the fresh; the lower tail 26 and 124 bits instead of 12 and 36). With
    the parent's own pair (its cost equal to the walk's current cost), a margin of 16 bits stops
    35% of mature candidates losing 1 acceptance of 4151, 24 bits 27% losing none; on the fresh
    walks' first 2k steps 16 bits stops 25% losing 28 of 8956 (2 improvements), 24 bits 19%
    losing 9 (2), 32 bits 14% losing 2. The step counts restart after each mid-walk polish;
    the losses are not in the first steps of a walk.
  - *A margin growing with the estimate's change* (16 bits plus 0.2 of its size) halved the
    fresh walks' losses at 16 bits (14) for 5% fewer stops, and changed nothing on mature walks:
    bigger changes are predicted worse only early on.
- **A fixed Zopfli cost model** (one pass from a model fitted to the walk's state instead of three,
  fitted at each mid-walk polish): ranks 100 moves of 3 walks at Spearman 0.12–0.72 against the
  real cost on the seven 4K intros (below 0.4 on five), at half the time. Not benchmarked in the walks.

- **A Brotli encoder on the GPU** (December 2026, a crate of its own on the `gpu-brotli` branch):
  our subset of Brotli encoding in WGSL compute, bit-exact with a CPU reference, runs the optimal
  parse at 30–53k pages a second on an RTX 5090. Its streams are about 10% bigger than quality 11's
  and rank moves poorly against it (Spearman 0.19–0.68). A port of quality 11 itself to CUDA gives
  the CPU's streams byte for byte at about 2k pages a second; an encoder as good as quality 11 on
  the GPU would run at about what 32 CPU threads do.

## Build speed

- **Threads outside the search:** a `--steps 1` build of the nine examples takes 17.4 s in total
  instead of 35.6 s, 1.5–2.7 s less on each 4K intro, with the same pages.
  - *The shader passes:* most of their time was `wgsl_concrete`, which walked the whole module for
    every expression it checked; gathered once per rewrite, INCENDIUM's passes take 0.4 s instead
    of 2.1 s.
  - *Compressed at once:* the script compressor's four variants, the WebGL alias candidates, the
    local name starts and the written file's streams: 1.0–1.2 s less on the WebGL examples.
  - *The consistent start and the polish:* `threads` improving moves are costed at once on the
    current state and the first that improves is kept, a batch per kept move; the same moves are
    kept as one at a time (byte-identical pages). Confirming them as a chain (each batch state with
    the moves before it made) was slower: most improving moves are dropped once another is kept,
    and 32 compressions at once take about 2.5 times as long each as one.
  - *A stale page key fixed:* a move tried and undone left the state's page key at the undone
    page, so a walk starting there took its first unchanged moves for changes. On the nine
    examples at 10k steps only CORE CRITICAL changed (3858 to 3852 bytes, another walk won).
- **The final stage on more threads** (December 2026): default builds alone on 32 threads take 17% less time, core_critical
  18.4 s for 21.0, virgo_1302 20.4 for 27.0, feenikslintu 22.0 for 25.7, newton_protocol 15.1 for 18.2. The pages of 27
  builds come to the same total. The processor time is 1.11×, so with 8 threads or fewer a build takes longer than before.
  - *24 chains of half the length* instead of eight. On 27 fixed codings, against eight chains (positive is bigger):

    | Chains | Length of each | Bytes a page | Time alone |
    |---:|---:|---:|---:|
    | 32 | 1/4 | +1.1 ±0.3 | |
    | 16 | 1/2 | +0.3 ±0.3 | 0.53× |
    | 16 | 2/3 | +0.3 ±0.3 | 0.71× |
    | 32 | 5/12 | +0.3 ±0.3 | 0.61× |
    | **24** | **1/2** | **−0.1 ±0.3** | **0.59×** |
    | 32 | 1/2 | 0.0 ±0.2 | 0.80× |

    At the effort of a 100k build 24 were level too, 0.0 ±0.2. More rounds of shorter chains (8 of 32) were worse, +1.7 ±0.4.
  - *A stream's codes chosen at once,* the same bytes: writing virgo_1302's stream took 0.3 s instead of 3.7.
  - *A redraw goes back to the found coding* when a change leads over the limit. It used to drift to codings that can't fit:
    one virgo_1302 gave up after 7 s and took the longer header. Two of 27 builds are smaller, none bigger.
  - *Didn't pay:* redraws side by side. Each thread had to choose the same codes again, and builds took longer.
- **The tests with mimalloc too** (December 2026), as the program has it: `cargo test --release` takes 1 minute instead of 15 with the
  final stage's 24 chains. With the system allocator the builds of 26 tests at once mostly waited for memory, 226 s before those chains.
- **The mid-walk polishes on all the search's threads** instead of the walk's own 4 (the walk's
  threads are idle meanwhile, so the polishing walk takes more of the machine): 10% less time over
  18 builds at 20k steps (the nine examples, two seeds), core_critical and highway_4k 17–18%, the
  1K intros unchanged, every page byte-identical (the polish keeps the same moves on any number of
  threads). The walks' polishes take from 5 to 100 s (each round costs all of about 1,300 moves
  again, and a polish takes up to about 20 rounds), and a build waits for its slowest walk: on 4
  threads a 25k build of core_critical kept 21 of 32 threads busy. Lending only the threads of the
  walks already done saved little, since the slow polishes come before any walk is done; 2, 4 and
  8 times the walk's threads saved 11%, 15% and 24% on core_critical at 25k steps.
- **core_critical's slow walks were a defect of the benchmarks' build.** That build (with the
  experiments off) slowed down along a walk on core_critical alone, from 12 s to 45 s per 5k steps
  over the first 30k, so its 200k builds took 2.5× highway_4k's time. Today's build walks at a
  steady 20 s per 5k steps (1.36× highway_4k, as its page's Brotli calls are), and its checkpoints
  are as fast. Its pages were unaffected; only the timings of the checkpointed builds were.
- **Early stop: a rejected candidate's Brotli call stops after Zopfli pass 1**
  ([search.early_stop](SETTINGS.md#searchearly_stop), measured offline under
  [Brotli encoder](#brotli-encoder)). Each state keeps its pass-1 estimate and cost; a candidate is
  predicted as its parent's cost plus the difference of their estimates, and stopped when that is
  above the walk's threshold (the larger of DLAS's max and the current cost; in the polish and the
  mildest ascent, the best) by the margin. A stopped page is cached as stopped, and answers a
  later lookup only when its estimate is above that lookup's bound too, so a page's cost doesn't
  depend on the cache. Fresh 10k builds of seven examples, seeds 0 and 100, 14 builds an arm:

  | Margin | Build time | Final page vs off (smaller / larger) | Mean walk vs off |
  |---:|---:|---|---|
  | off | 1262 s | 53 316 bytes | |
  | 24 bits | 1074 s (0.85) | −8 (8 / 4) | −3.7 |
  | 16 bits | 1007 s (0.80) | −29 (9 / 5) | −13.8 |
  | 8 bits | 903 s (0.72) | −12 (7 / 6) | −14.8 |

  At the same steps no margin made the pages bigger (none of the differences significant), so the
  fastest wins at equal time: **8 bits is the default.** It loses about 1% of a fresh walk's
  acceptances and under 0.1% of a mature one's (offline, above). On highway_4k resumed from 50k
  for 2k steps, stopping in the walks alone saved 4% of the build (10% of calls stopped), in the
  polish too 21% (53%), and caching stopped pages 28% (the cache hits back to 16%).
- **Brotli calls in half the time, the same streams** (December 2026, the vendored encoder): a stopped
  call takes 54% less time and a full one 53% on the 4K intros, 55% and 46% on the 1K. INCENDIUM's went from
  5.0 to 2.2 ms stopped and from 13.0 to 5.7 ms full. What changed is listed in
  [vendor/brotli/MANCHEGO.md](../vendor/brotli/MANCHEGO.md). Checked with 10,998 streams of 47 pages and
  2,106 of nine others. Before it, a call on a 4K intro was 24% match finding, 39% the first Zopfli pass, 28%
  passes 2 and 3 and 9% the rest (16, 22, 26 and 36% on a 1K).
  - *Didn't help:* removing histogram pairs without branches, prefetching, and remembering
    the distance-cache probes from pass to pass (4% at most).
  - *Not built:* taking the first pass over the unchanged start of a page from the parent. A candidate
    shares 41–46% of a 4K page with its parent, which would take about 16% off the Brotli time there and
    nothing on a 1K. The search at the final coding (below) made it pointless.
- **A candidate's page made 8 times as fast** (December 2026; INCENDIUM, 4 threads, the median of 3):
  0.832 to 0.105 ms, the same pages. At Brotli's costs this was under a tenth of a candidate; at the final
  coding it was half.

  | Step | Before | After | How |
  |---|---:|---:|---|
  | clone the parent | 0.163 | 0.002 | the tree in chunks of 64 nodes, shared until written to |
  | apply the names | 0.151 | 0.014 | names as numbers, scopes as bit sets; not written into the tree |
  | print the shaders | 0.420 | 0.038 | each declaration's text kept with holes for the names, only changed ones printed again |
  | assemble the page | 0.077 | 0.036 | the template cut up once, written straight into one string |
  | bytes and key | 0.017 | 0.007 | one pass for both 64-bit hashes |

  Checked with 1,500 random moves on three settings of each of the ten examples, against the tree printed
  as before; a shorter run is the test `pages_from_kept_texts`.
- **Carrying a coding over 2.5 times as fast** (December 2026, in thread cycles over recorded calls of real walks:
  2.4–2.6 times on the 4K intros, 2.1 on kornell_box; changing one 2.2–2.5), the same codings bit for bit.
  Most of it is the parse of the edited windows: costs laid out so that 16 copy lengths are tried in a few vector
  instructions, matches compared 8 bytes at a time, and a bit table that turns away the 9 places in 10
  where no dictionary word starts. The rest is Huffman code lengths without unpredictable branches and cost tables
  kept with the parent.
  - *Didn't pay:* a memo of the places without a word by their first 8 bytes, and aligned cost rows.
  - *Not tried:* counting a child's symbols from its parent's histograms, perhaps 10%; relaxing the paths that share
    their last distances together, about 5%.
- **Build settings** (2k steps from the 50k checkpoints, the median of 3, the same pages):
  mimalloc 0.955 of the time, now the default allocator; PGO 0.958, `target-cpu=native` 0.983,
  fat LTO 0.996, each against the system allocator.
- **PGO and `target-cpu=native` on top of mimalloc** (2k steps from today's 50k checkpoints, seed 0,
  the eight examples whose checkpoints fit, the median of 3, the same pages in every arm):
  `target-cpu=native` 0.981 of the time, PGO 0.969, both 0.961, each faster on all eight.
  **`target-cpu=native` is now the default** (.cargo/config.toml): Manchego is shipped as source
  and built where it runs; binaries for other machines would need a generic target. PGO is not:
  it needs a training run with an instrumented build, which was 20–50 times slower on 32
  threads (1k steps of core_critical took 26 minutes), for about 3% less time.

## Packaging

- **A separate script line before the stream**, with the payload offset and length baked in: 323
  bytes. The metadata-block bootstrap is 201 ([BOOTSTRAP.md](BOOTSTRAP.md)).
- **lifthrasiir's WOFF2 polyglot:** about 250 bytes bigger.
- **A self-fetching deflate page:** Chrome blocks `fetch` of `file://`, and deflate is 500+ bytes
  bigger.
- **A drag'n'drop HTML page decompressing itself.** A loader reads the page's own text after a
  `<plaintext>` tag back as bytes and decompresses them with `DecompressionStream`. It needs a
  `latin1` charset with a 32-byte table for the windows-1252 remaps, and escapes for NUL and CR
  (8–40 bytes). With `deflate-raw` it works in Chrome, but costs 550–675 bytes more than the `.cmd`
  on the 4 KB intros (kornell_box 1166 against 929, core_critical 4295 against 3736). Chrome 156 has
  no Brotli in `DecompressionStream`. With Brotli it would still cost about 190 bytes more, maybe
  100 with the loader golfed. It would run on any OS.

### A ZIP packed with PPMd (December 2026)

`output.server: zip` ([BOOTSTRAP.md](BOOTSTRAP.md#the-zip-bootstrap)) has a header 87 bytes shorter
than `tcp`'s, but PPMd in place of Brotli. A page has one PPMd coding per order, so only the page can
be made to fit it. The search does that with the walks of `search.cost: coded` at PPMd's exact size,
summed up from the model's probabilities (`src/ppmd/`).

Whole `.cmd` files of long searches at seed 0 on 32 threads, with about the same time for both:

| | `tcp` | steps, time | `zip` | steps, time | difference |
|---|---|---|---|---|---|
| minimal | 621 | 500k, 58 s | 574 | 900k, 46 s | −47 |
| kornell_box | 831 | 500k, 77 s | 771 | 900k, 81 s | −60 |
| fluid_dynamics_101 | 895 | 500k, 67 s | 851 | 900k, 96 s | −44 |
| knits_n_sips | 3538 | 1.23M, 512 s | 3354 | 900k, 465 s | −184 |
| core_critical | 3645 | 1.06M, 430 s | 3604 | 900k, 449 s | −41 |
| virgo_1302 | 3675 | 970k, 352 s | 3653 | 900k, 381 s | −22 |
| newton_protocol | 3588 | 1.06M, 331 s | 3588 | 900k, 347 s | 0 |
| incendium | 3754 | 2.7M, 1133 s | 3760 | 2M, 1154 s | +6 |
| highway_4k | 3421 | 3.2M, 1079 s | 3435 | 2.8M, 1139 s | +14 |
| feenikslintu | 3697 | 2.5M, 1188 s | 3760 | 2M, 1142 s | +63 |
| **total** | **27665** | | **27350** | | **−315** |

- **Small intros gain 5 to 8%:** the header's 87 bytes are more than PPMd loses. They need no long
  search: kornell_box is 771 at 3k steps too.
- **At 4 KB it depends on the intro:** three smaller, one the same, three bigger. Without knits_n_sips
  the other six are 20 bytes bigger in total. For a final entry, try both.
- **Brotli's search gains more from time.** From 500k steps to about 20 minutes, incendium,
  highway_4k and feenikslintu lost 14, 9 and 19 bytes; the ZIPs, from 900k steps, went +4, −6 and −2.
- **At 20k steps** the totals were 27,915 and 27,546.

**A candidate costs only what changed.** PPMd's model depends on all the bytes before, so each thread
keeps 16 copies of the model along the page the candidates are made from. A candidate starts from the
last copy before its first change, which is exact. The change can't be left out at the other end, as
the model after it is another one, but the cost of the bytes after the last change hardly differs. So
there the size is estimated from the parent's, and the coding stops when that is `search.early_stop`
bits above the limit. Over 4000 random moves on each of a few examples the first change is at 35 to
41% of the page on average and the last at 64 to 69%, and the stop lost 0 to 1.3% of the moves the
walk would have taken. Stopping inside a change lost many more. With smaller numbers in the model, a
table of places for the context of all 256 bytes and no branch in the escapes' sums, 20k steps of
incendium went from 38 to 42 s to 14 s, and of highway_4k from 32 s to 10 s.

**The walks' settings.** Seven 4 KB examples, the sum of their final bits, and the time of all seven:

| | steps | bits | time |
|---|---|---|---|
| annealing, 32 walks, queue 1 (the default) | 55k | 202,318 | 210 s |
| 16 walks, queue 2 | 100k | 202,217 | 223 s |
| 8 walks, queue 4 | 160k | 202,221 | 205 s |
| 8 walks, queue 4, the late acceptance of `search.cost: brotli` | 160k | 202,352 | 216 s |

Another seed moved such a sum by 29 bits. Other temperatures (4 and 16 bits at the start in
place of 8, 1 at the end in place of 0.5), 1 or 8 rounds in place of 4, and 2 states kept in place of 8 were within 160 bits of the
default at 40k steps. In long runs the default won, all ten examples:

| | steps | bytes | time |
|---|---|---|---|
| annealing, 32 walks, queue 1 (the default) | 900k | 27,354 | 55 min |
| 8 walks, queue 4, two seeds | 3M | 27,374 and 27,374 | 61 min |
| 8 walks, queue 4, late acceptance | 3M | 27,474 | 54 min |

So the defaults stay, and `zip` has no setting for the late acceptance walks.

**Nothing else Windows unpacks is better.** The ten pages without a search, packed: Brotli's final
coding 27,356 bytes, PPMd 28,058, LZMA 29,353, Deflate 30,242, zstd 30,366, LZX (CAB) 30,842, BZip2
31,696. PPMd's other variant, H, of 7z and RAR files, is 91 bytes bigger than the ZIP's in total. A
context mixing decoder in JavaScript would take an estimated 40 to 220 bytes off a page, less than the
300 to 400 it would need itself.

## Diagnostics

- **Random walks and independent elites:** established the multi-funnel landscape above.
- **The heat study:** random moves scored by how expensive their changed bytes are in Brotli's parse.
  Statement and local name moves on expensive bytes are 2–4× more often harmless (within 2 bytes),
  but not more often improving. Led to heat-targeted moves.

- **The review's benchmarks** (17–19 December 2026, `tools/queue_run.sh` and `tools/arms_bench.py`;
  the noise is under [Comparing builds](#comparing-builds)):
  - *Build settings:* under [Build speed](#build-speed).
  - *core_critical's time* (`--debug profile`, 4k steps from the 100k checkpoint): 1.46× the
    time a candidate of highway_4k takes (Brotli 92% of both), while a fresh 200k build took
    2.5× as long (1490 s against 575). Explained under [Build speed](#build-speed): the
    benchmarks' build slowed down along a walk, and the mid-walk polishes ran on a walk's own
    threads.
  - *Fresh checkpoints of today's search* (`tools/checkpoint_builds.sh`): 27 builds of 200k
    (every 12.5k) and 27 of 20k (every 2.5k), each walk's current state beside its best, for
    re-reading the analyses below on walks with mid-walk polishes.

### The checkpoints read offline (December 2026)

The polish benchmark's checkpoints of 14 December (200k-step builds, three seeds, the nine
examples, eight walks each, every walk's best cost every 25k steps) read without compressing. The
walks predate relocations and the mid-walk polish: the method carries over, the figures may not.
[review/lit_allocation.md](review/lit_allocation.md) simulates allocation policies on the same
data and [review/lit_search.md](review/lit_search.md#the-landscape-measured-from-the-checkpoints) measures the landscape.

**Allocating steps across walks.** The expected best of k walks at length L, summed over the 27
builds (bytes; for k < 8 the mean over every subset of k of the eight walks):

| k \ L | 25k | 50k | 75k | 100k | 125k | 150k | 175k | 200k |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| 1 | 86,149 | 85,992 | 85,909 | 85,855 | 85,817 | 85,790 | 85,770 | 85,753 |
| 2 | 86,073 | 85,909 | 85,826 | 85,771 | 85,732 | 85,706 | 85,686 | 85,669 |
| 4 | 86,014 | 85,839 | 85,758 | 85,699 | 85,659 | 85,634 | 85,616 | 85,597 |
| 8 | 85,965 | 85,778 | 85,700 | 85,640 | 85,597 | 85,574 | 85,559 | 85,538 |

- At equal walk-steps fewer, longer walks win throughout: 1×200k beats 2×100k by 18 bytes,
  2×200k beats 4×100k by 30 and 4×200k beats 8×100k by 43.
- The mean walk gains 5.8 bytes a build from 25k to 50k, 5.1 from 50k to 100k and 3.8 from 100k to
  200k; the best of eight is 8.0 below the mean walk at 200k. The rank correlation of a walk's cost
  with its cost at 200k is 0.62 at 25k, 0.78 at 50k, 0.88 at 100k and 0.95 at 150k.
- Pruning loses little once the walks are 75–100k old: the best 2 kept at 100k cost 4 bytes over
  27 builds, the best 4 at 50k 4 bytes, the best 1 at 25k 48.
- Successive halving (8 walks to 50k, the best 4 to 100k, the best 2 to 200k) ends at 85,542, the
  same as 8×200k (85,538) at half the walk-steps. It pays on wall time only if the survivors can
  use the freed threads: at equal wall time on 32 threads it is about 1 byte a build. Speculative
  costing, the way to give a walk more threads, lost (above).

**The noise per example.** The standard deviation of a build's result (best of eight walks),
bootstrapped from the 24 walks of each example's three seeds:

| example | 25k | 200k |
|---|---:|---:|
| kornell_box | 0.6 | 0.6 |
| fluid_dynamics_101 | 1.3 | 1.4 |
| highway_4k | 1.9 | 2.3 |
| core_critical | 1.7 | 3.1 |
| newton_protocol | 1.7 | 2.7 |
| virgo_1302 | 1.6 | 4.0 |
| knits_n_sips | 2.8 | 1.6 |
| feenikslintu | 3.5 | 3.8 |
| incendium | 4.0 | 2.6 |

Summed over the nine examples a set of builds has 7–8 bytes, three seeds 12–14, and the
difference of two arms of 27 builds 17 (25k) to 20 (200k); on the mean of the eight walks 11–12.

**Earlier results by sign test** (the build counts the entries above report, ties left out):

| experiment | smaller | bigger | p | total | verdict |
|---|---:|---:|---:|---:|---|
| mid-walk polish every quarter against none | 21 | 3 | 0.0003 | −192 | solid |
| mid-walk polish once against none | 17 | 4 | 0.007 | −101 | solid |
| every quarter against once at half | 14 | 9 | 0.41 | −91 | the total strong, the counts weak |
| consistent start | 16 | 9 | 0.23 | −136 | the total strong, carried by a few examples (virgo_1302) |
| relocations in the walks (60 builds) | 27 | 21 | 0.47 | −37 | not shown; harmless to keep |
| DLAS history 10 | 2 | 12 | 0.013 | +20 | the rejection holds |
| neutral ties at 0.5 / 0.1 | 6 / 5 | 13 / 11 | 0.17 / 0.21 | +10 / +17 | no effect either way |
| move weights, near swaps, two moves | 8/7/8 | 6/6/9 | ≥ 0.79 | ±5 | no effect |

**Where a 200k build's time goes** (before the mid-walk polishes, which add 28% at 20k):

| example | build | the walks | steps/s a walk | quick polish | wide polish |
|---|---:|---:|---:|---:|---:|
| kornell_box | 109 s | 108 s | 1,848 | 0.2 s | 0.4 s |
| fluid_dynamics_101 | 90 s | 63 s | 3,194 | 3.2 s | 3.4 s |
| highway_4k | 564 s | 561 s | 356 | 2.4 s | 11.3 s |
| core_critical | 2,097 s | 2,048 s | 98 | 2.8 s | 9.2 s |
| newton_protocol | 552 s | 539 s | 371 | 2.4 s | 7.4 s |
| virgo_1302 | 660 s | 646 s | 310 | 2.5 s | 16.0 s |
| knits_n_sips | 603 s | 587 s | 340 | 3.1 s | 7.2 s |
| feenikslintu | 798 s | 772 s | 259 | 2.5 s | 48.9 s |
| incendium | 1,056 s | 964 s | 208 | 3.3 s | 30.9 s |

The walks are 95–99% of a 200k build. core_critical's walks ran 3.6× slower per step than
highway_4k's with a page only about 1.5× slower to compress; the profile of today's search (above)
puts its candidates at 1.46× and the rest of the difference outside the walks' steps.

### Today's checkpoints read offline (December 2026)

The same analyses on the fresh checkpoints of today's search (27 builds of 200k, every 12.5k,
walks with mid-walk polishes and relocations, before letter moves):

- **Fewer, longer walks win by more:** at equal walk-steps 1×200k beats 2×100k by 16 bytes over 27
  builds, 2×200k beats 4×100k by 46 and 4×200k beats 8×100k by 61 (18, 30 and 43 before).
- **Pruning and halving pay less:** a walk's early cost predicts its end worse (rank correlation
  0.52 at 25k, 0.69 at 50k, 0.88 at 100k), so keeping the best 4 at 50k costs 27 bytes, and halving
  8 walks at 50k and 4 at 100k ends 35 bytes above all eight run to 200k.
- **The mean walk gains more late:** 6.0 bytes a build from 25k to 50k, 7.3 from 50k to 100k and
  4.6 from 100k to 200k; the best of eight is 10.5 below the mean walk at 200k.
- **The noise is larger:** the difference of two arms of 27 fresh 200k builds has a standard
  deviation of 29 bytes (20 before), 19 at 25k.
- **The landscape is the same:** two walks are about 160 items apart at every checkpoint, a walk's
  own 25k state is the nearest to its 200k state in 206 of 216 walks, and the best walk is the most
  central in 1 of 27 builds.

**core_critical's speed.** Resumed from today's 100k checkpoints (4k steps, no polish), a candidate
costs 1.54× highway_4k's (1.22× the Brotli calls, each 1.26× as long), and a walk makes 1.5–1.7×
fewer steps a second at 8 to 32 threads; both lose about a quarter of a walk's speed from 8 to 32
threads. In the benchmarks' full 200k builds its walks were 2.5× slower per step (88 s per 12.5k
steps against 35): a defect of that experiment build, explained under [Build speed](#build-speed).

**Acceptance on mature walks** (resumed from the 100k checkpoints, `--debug moves`, 4k steps):
0.5–6% of the candidates per move kind are at or below the current cost, up to 14% for the
script's names.
