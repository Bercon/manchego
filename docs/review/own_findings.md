# Our own data, read again

Parts A4 (offline), B1 and B2 of [REVIEW_PLAN.md](../REVIEW_PLAN.md). Everything here is computed
from data already on disk: the polish benchmark's checkpoints (commit e230123: 200k-step builds,
three seeds, the nine examples, eight walks each, every walk's best cost every 25k steps), its
results.csv, and the counts EXPERIMENTS.md reports. These walks predate relocations and the
mid-walk polish, so the numbers describe walks without polishes; the method carries over, the
figures may not. Scripts: the session scratchpad (`a4/alloc.py`, `a4/noise.py`).

## Summary

1. **Seed noise is about twice what the experiment protocol assumes.** The difference between two
   arms of 27 fresh builds (best of eight walks) has a standard deviation of 17 bytes at 25k and
   20 at 200k, from walk sampling alone and before the polish's own noise. "Under ~10 bytes is no
   effect" should be "under ~40 bytes is not yet an effect" for 27 builds.
2. **The mean of the eight walks is a less noisy metric:** 11–12 bytes for the same difference.
   Reporting it beside the best walk would let half as many builds decide.
3. **Of the kept results, the mid-walk polishes and the consistent start are solid; relocations
   are not shown.** 37 bytes over 60 builds is about 1.4 standard deviations and a 27/21 sign
   split (p = 0.47).
4. **Successive halving matches eight full walks at half the CPU.** Eight walks to 50k, the best
   four to 100k, the best two to 200k, ends at 85,542 bytes over 27 builds, against 85,538 for all
   eight to 200k. That uses 800k walk-steps instead of 1,600k. At the same 800k, eight walks of
   100k end at 85,640, so halving is 98 bytes better.
5. **The halving pays on wall time only if the surviving walks can use the freed threads.** Today
   a walk at queue 4 keeps 4 threads busy, and longer queues lose to stale candidates. Mature
   walks accept few candidates (1–5% at or below the current cost; see B2). So a walk could cost
   several candidates of the *same* parent at once and drop the rest after an acceptance. That
   gives queue-1 search with more threads, at a waste of roughly p(k−1)/(1+p(k−1)): about 10% at
   k = 4 and 20–30% at k = 8.
6. **At equal walk-steps, fewer, longer walks win throughout:** 1×200k beats 2×100k (by 18 bytes),
   2×200k beats 4×100k (30), and 4×200k beats 8×100k (43). This agrees with "depth beats breadth".
7. **core_critical builds 3.6 times slower per step than highway_4k** (98 against 356 steps a
   second per walk at 200k; 35 minutes a build), while one Brotli call is only about 1.5 times
   slower. This is unexplained; profile it when the CPU is free.

## A4. Allocating steps across walks (offline)

Expected best of k walks at length L, summed over the 27 builds (bytes; for k < 8, the mean over
every subset of k of the eight walks):

| k \ L | 25k | 50k | 75k | 100k | 125k | 150k | 175k | 200k |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| 1 | 86,149 | 85,992 | 85,909 | 85,855 | 85,817 | 85,790 | 85,770 | 85,753 |
| 2 | 86,073 | 85,909 | 85,826 | 85,771 | 85,732 | 85,706 | 85,686 | 85,669 |
| 4 | 86,014 | 85,839 | 85,758 | 85,699 | 85,659 | 85,634 | 85,616 | 85,597 |
| 8 | 85,965 | 85,778 | 85,700 | 85,640 | 85,597 | 85,574 | 85,559 | 85,538 |

- The mean walk gains 5.8 bytes a build from 25k to 50k, 5.1 from 50k to 100k, and 3.8 from 100k
  to 200k. The best of eight is 8.0 bytes a build below the mean walk at 200k.
- The rank correlation of a walk's cost at t with its cost at 200k is 0.62 at 25k, 0.78 at 50k,
  0.88 at 100k and 0.95 at 150k, as FUTURE.md has it.
- **Pruning without using the freed steps loses little once the walks are 75–100k old.** Keeping
  the best 2 at 100k costs 4 bytes over 27 builds (one build worse). Keeping the best 4 at 50k
  costs 4 bytes. Keeping the best 1 at 25k costs 48 bytes (12 builds worse).
- **Successive halving.** The schedule 8→50k, 4→100k, 2→200k ends at 85,542 bytes, the same as
  8×200k (85,538) for half the walk-steps. 4×200k (85,597) and 8×100k (85,640) use the same
  budget. The prune benchmark found about 1 byte a build when the freed threads went to *new
  copies* of the survivors. The question is what else the freed threads can buy.
- **What the freed threads could buy:**
  - Faster survivors: speculative costing of several candidates of one parent (A4 + B2 below).
  - Longer survivors in the same wall time.
  - On a machine with fewer cores, simply half the build time.

A rough wall-time estimate for 32 threads: the survivors get 8 then 16 threads at about 80% then
60% efficiency. Then the halving schedule takes the wall time of about 120k steps of today's walks
for the quality of 8×200k. That is about 40% less time at equal size, before the mid-walk polishes
are counted. This needs the acceptance measurement below and a real build to confirm.

## B1. Noise and the decision rule

Standard deviation of a build's result (best of eight walks), bootstrapped from the 24 walks of
each example's three seeds:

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

Summed over the nine examples, a set of builds has a standard deviation of 7–8 bytes. Over 27
builds (three seeds) it is 12–14. The difference of two arms of 27 builds has 17 (25k) to 20
(200k). For the mean of the eight walks instead of the best, the difference has 11–12. Resumed
arms that share their checkpoints are correlated and somewhat less noisy; the reported "up to
~12 bytes between two arms of 21 resumed builds" fits.

Sign tests on the build counts EXPERIMENTS.md reports (smaller / bigger, ties left out):

| experiment | smaller | bigger | p (two-sided) | total | verdict now |
|---|---:|---:|---:|---:|---|
| mid-walk polish every quarter vs none | 21 | 3 | 0.0003 | −192 | solid |
| mid-walk polish once vs none | 17 | 4 | 0.007 | −101 | solid |
| quarter vs half | 14 | 9 | 0.41 | −91 | total ~4.6 sd; counts weak, total strong |
| consistent start | 16 | 9 | 0.23 | −136 | total ~7 sd, carried by a few examples (virgo_1302) |
| relocations in the walks (60 builds) | 27 | 21 | 0.47 | −37 | not shown; harmless to keep |
| DLAS history 10 (worse) | 2 | 12 | 0.013 | +20 | rejection holds |
| neutral ties at 0.5 / 0.1 | 6 / 5 | 13 / 11 | 0.17 / 0.21 | +10 / +17 | no effect either way |
| move weights, near swaps, two moves | 8/7/8 | 6/6/9 | ≥ 0.79 | ±5 | no effect |

**Proposed protocol.**
- Report three numbers per arm: the total of the best walk, the total of the mean walk, and the
  sign split.
- Take the mean-walk total as the primary metric for changes to the walks themselves. Take the
  best walk for changes to the selection and the polish.
- An effect counts at about two standard deviations: ~35 bytes over 27 fresh builds on the best
  walk, ~23 on the mean walk.
- Under that, add seeds. Four more seeds halve the variance; the effect size needed falls with
  √builds.
- Resume both arms from the same checkpoints where possible, which pairs them.

## B2. Where the time goes (from the benchmark's records)

| example | 200k build | walks' own time | steps/s per walk | quick polish | wide polish |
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

(Before the mid-walk polishes, which add 28% at 20k.)

- **The walks are 95–99% of a 200k build.** Speed is the walks' steps; everything else is noise
  at this length.
- **core_critical is the outlier: 3.6× slower per step than highway_4k.** Its page is 11.7 KB
  raw against 9.3 KB, and a Brotli call took 21 ms against 14 ms in a loaded profile. That is 1.5×,
  not 3.6×. Its cache hit rate, the share of candidates with a changed script, and the hash
  table's behaviour on its page are the suspects. It alone is a third of the benchmark's machine
  time.
- **Acceptance on mature walks** (resumed from the 100k checkpoints, `--debug moves`, 4k steps):
  0.5–6% of candidates are at or below the current cost per move kind, and up to 14% for script
  names. DLAS also accepts some worse candidates under its history maximum, so the true rate is
  somewhat higher. The speculative costing in A4 needs this measured exactly: count the accepted
  candidates in `run`.
- **Build settings not yet measured** (no effect on the streams): `target-cpu=native`, PGO on a
  quality-11 workload, fat LTO with one codegen unit for release builds only, mimalloc. Each needs
  a quiet machine: a 1k-step resumed build of three examples, three repeats.

## For B3 (when the CPU is free)

1. Successive halving with speculative survivors, against today's eight walks at equal wall time:
   fresh 20k and resumed 200k. This is the top candidate for speed.
2. Is queue 1 speculative at k threads the same per step as queue 4? Is it faster? This is the
   building block of 1.
3. The core_critical profile.
4. Build-setting timings.
5. Re-measure walks against length *with* mid-walk polishes. The table above is without them.
