# The review, December 2026: what we learned and what to do next

The synthesis of [REVIEW_PLAN.md](../REVIEW_PLAN.md). The reports behind it:

| Report | Plan part | What it covers |
|---|---|---|
| [own_findings.md](own_findings.md) | A4, B1, B2 | Our checkpoints read offline: allocation across walks, noise, time |
| [packers_native.md](packers_native.md) | A1 | Crinkler, Shrinkler, upkr, oneKpaq, kkrunchy, ZX0/salvador, LZSA/apultra, Exomizer |
| [packers_web.md](packers_web.md) | A1 | Pakettic, Shader Minifier, Roadroller, shrinko8, Terser/UglifyJS, Closure, RegPack, bootstraps |
| [lit_ordering.md](lit_ordering.md) | A2 | Reordering data for compression |
| [lit_search.md](lit_search.md) | A3, A8 | ILS, VNS, memetic algorithms, the LAHC family, funnels; **E1 results**: our landscape from the checkpoints |
| [lit_allocation.md](lit_allocation.md) | A4, A8 | Effort across runs, adaptive operators, gray-box/linkage, statistics for comparing optimisers |
| [lit_compression.md](lit_compression.md) | A5, A6 | Brotli, optimal parsing, splitting, incremental costing, cheap estimates |
| [lit_rewriting.md](lit_rewriting.md) | A7 | E-graphs, superoptimisation, size-aware rewriting, a GLSL/WGSL rewrite catalogue |

The offline numbers come from the polish benchmark's checkpoints of 14 December: plain DLAS walks
from before the mid-walk polish. Today's walks may differ; item M1 below re-measures them.

## What the review found

1. **Our noise was underestimated.**
   - Two arms of 27 fresh builds differ by 17–20 bytes (one standard deviation) from walk sampling
     alone. That is about 4.8 bytes a build in a paired difference.
   - A resumed comparison is 1.9–2.75 bytes a build.
   - At 80% power, 27 builds detect only about 28 bytes in total (resumed, 20k more steps), 40
     (resumed, 150k more) or 70 (fresh).
   - So the "under ~10 bytes is no effect" rule was optimistic. Most "no gain" results of the
     second round of ten are *unresolved*, not zero, though even if real they are under a byte a
     build.
   - Of the kept results, the mid-walk polishes (21/3 builds) and the consistent start are solid.
     The relocations (27/21, 37 bytes over 60 builds) are not shown.
2. **The landscape is deep, separate funnels, fixed early, and differing mostly in the names.**
   - A walk's region is set by 25k steps: its own 25k state is the nearest to its 200k state in
     210 of 216 walks.
   - Choices, orders and flips stop changing between walks by 25k. Names keep moving to 200k, and
     two walks share about as little of their name assignments as two random orderings would.
   - There is no big valley: the best walk is no nearer the others than chance would put it.
   - Funnel hopping would take about 160 changed items, close to a restart, which lost. The gains
     left are *inside* a funnel, mostly in the names, and in better starts.
3. **Our walks are already ILS with "accept only if better" between polishes.** DLAS can't climb
   above the polished cost. The literature favours exactly that on deep funnels (Thomson & Ochoa
   2022). It gives no default for polish frequency or depth; those have to be measured.
4. **Depth beats breadth, and allocation tricks pay little.**
   - Doubling the steps gains about twice what doubling the walks gains.
   - Halving the walks matches 8×200k at half the CPU, but at equal *wall time* on 32 threads it
     gains about 1 byte a build (and only on 200k builds). The freed threads have nothing useful
     to do unless a walk can use more threads, which is what speculative costing (S6) would allow.
   - Learning-curve ranking, go-with-the-winners and bandit allocation add nothing on this
     light-tailed landscape. The literature agrees.
5. **No cheap exact cost exists, and no cheap estimate is good enough; the work is in the encoder
   call itself.**
   - After an edit at byte p, only match finding before p−128 and Zopfli pass 1 before p−495 are
     reusable: at most 17–19% of a call (≤1.2×). Theory (dynamic LZ77, SODA 2026) agrees.
   - Published estimators work at the level of percents, not bits.
   - Two encoder-side ideas remain:
     - A Zopfli cost model fitted once per walk segment, then one pass per candidate (Crinkler
       holds its models fixed while it reorders), up to ~1.8× the steps per second.
     - Removing redundant memory writes: each call writes about 1 MB, 512 KB of it a hash table,
       filled twice.
6. **The encoder has slack we never measured, and it can be tested without seed noise.**
   - Brotli keeps the *last* Zopfli pass, not the best, and doesn't damp its cost updates.
     Shrinkler and Exomizer keep the best pass, and Shrinkler damps its cost updates.
   - It costs literals with an order-0 histogram, though the stream codes them by context.
   - rust-brotli runs 3 splitter rounds where Google's C encoder runs 10.
   - The splitter's random sampling may add noise the search "fits".
   - The context map is merged greedily.
   - All of these can be measured on unsearched pages and the 27 final pages, deterministically.
7. **The shader names' letters are a gap that two reviews found independently.**
   - Every renamer read (Terser, UglifyJS, Shader Minifier, shrinko8, RegPack, Pakettic) chooses
     which letters to use. Ours maps a ranking onto a fixed `a–z A–Z` alphabet, so the search can
     never change which letters appear.
   - feenikslintu and INCENDIUM spend about 270–280 uses on upper-case letters that are rare
     elsewhere on the page.
   - Since names are also where the funnels differ, this is the most promising new move.
8. **New spellings: one rewrite step as choices, not equality saturation.**
   - E-graph extraction can't use a cost like ours. E-morphic (DAC 2025), the closest published
     design, is what our hidden choices plus walks already do.
   - The first rewrites to try are argument flips of `min`, `max` and `dot` (about 200 sites).
   - babble's idea applies: offer a rewrite only where it creates a run that already occurs.
9. **Ordering literature: our consistent start is already the right baseline.** One shared sort
   key gets most of the gain. Better ideas are a "most shared statements first" rule and one
   declaration order across shaders. Expect a few bytes.

## The plan

Ranked within each group by expected value per hour. **U** = untimed (sizes, counts, rank
correlations; can run while other benchmarks use the machine). **T** = timed (needs a quiet machine).

### Method first (cheap, makes every later result trustworthy)

- **M1 (T, ~8 h machine).** A fresh fine-grained checkpoint set from today's search: 27 builds of
  200k with checkpoints every 12.5k, and 27 of 20k every 2.5k. Also checkpoint each walk's
  *current* state, so the drift on ties shows. Re-run own_findings, the allocation policies and E1
  on it.
- **M2 (T, ~2 h).** An A/A calibration: the same code twice, from the 50k checkpoints for 20k steps,
  with different and with the same seeds. It measures the noise of the paired design directly.
- **M3 (docs, now).** The decision protocol:
  - paired arms;
  - report the best-walk total, the mean-walk total and the sign split;
  - a result needs at least 19 of 27 untied builds (p ≈ 0.05) or about 2 standard deviations in
    total;
  - blocks of the seven 4K intros, up to 4 blocks;
  - leave the 1K intros out of search experiments.

### Speed

- **S1 (U then T, ½–1 day).** Remove redundant clearing in the encoder call: the pool's zero-fill
  of buffers the encoder writes anyway, and the 512 KB H10 bucket table. Reset only the buckets a
  call used. Gives identical streams. First count the bytes written per call (U), then time it.
  Expected 3–10% on the 1K intros, less on the 4K ones. It also lowers the memory bandwidth used,
  which limits all 32 threads.
- **S2 (U probe, then T; ~1 day + probe).** A cost model fixed per walk segment, one Zopfli pass
  per candidate. The model is fitted to the walk's best at each mid-walk polish, kept in the cache
  key, and stored with the walk, so a rebuild gives the same file. Up to 1.8× the steps per
  second. The probe on the checkpoints passes if the rank correlation is at least 0.95 against
  three passes and the size is within 0.2%; a warm-started screen needs 0.6–0.75. It merges
  packers_native item 1 and lit_compression E8.
- **S3 (T, 1 h).** Profile core_critical: it is 3.6× slower per step than highway_4k for a page
  only 1.5× slower to compress. Its builds are a third of the benchmark's machine time.
- **S4 (T, 1 h).** Build settings: `target-cpu=native`, PGO, fat LTO for release builds only,
  mimalloc. Identical streams.
- **S5 (T, 4–6 h).** A faster mid-walk polish with don't-look bits: cost first the moves on parts
  the last quarter changed. The mid-walk polishes are 28% of a 20k build.
- **S6 (U count, then T).** Speculative costing in a walk: several candidates of the same parent,
  dropped after an acceptance. It needs the exact acceptance rate on mature walks (about 1–6% at
  or below the current cost). It lets a walk use more threads without stale candidates, which is
  what any halving schedule needs to pay on wall time.
- **S7 (offline on M1).** An adaptive stop when the best gained under 0.5 byte in the last
  doubling: free on the 1K intros at long budgets.

### Bytes, cheapest first

- **N1 (U, 1–3 h).** The shader name alphabet: ordered by the page's character frequency, and
  lower-case two-letter names before upper case. Test with `--no-search`, then 27 builds.
- **N2 (T, 4–8 h).** The alphabet in the searched state: a move that swaps a used letter with an
  unused one (Pakettic's rename), also in the quick polish.
- **E-enc (U, 1 h to 1 day each).** Encoder probes on the 9 unsearched and 27 final pages (whose
  results must then hold in the search):
  - splitter rounds 3 against 10;
  - keep the best pass;
  - the splitter seed's spread;
  - context-aware literal costs;
  - local search of the context map.
- **P1 (T, 1 h code).** More mid-walk polishes: 8 and 16 parts, and a one-round polish. Then a
  polish on stagnation.
- **P2 (U diagnostic, 3 h).** Mildest ascent out of the final optimum: from the 27 final pages,
  each of the 10 least-worsening moves the last polish costed, then a quick polish.
- **P3 (T, 1 h code, long builds).** The wide polish part way on 200k builds, with its name pair
  swaps where the walks still move.
- **R1 (T, 2–3 h).** Argument flips of `min`, `max` and `dot` as choices, done in place like
  operand flips, so the checkpoints still load. Then `*.5` against `/2.`, and spec-equal builtin
  spellings filtered by babble's "creates an existing 6-token run".
- **O1 (U, ~1 h each).** Ordering starts: "most shared statements first" for runs, one
  declaration order across shaders. Measure with `--steps 1` builds, not `--no-search`, which skips
  the consistent start.
- **L1 (T, ~3 h).** Exhaustive search of small name-group neighbourhoods in the wide polish
  (large neighbourhood search where the funnels differ).

### Closed by the review

- **Gray-box linkage, partition crossover, GOMEA.** These are exact only when the cost splits into
  independent parts, which Brotli's doesn't, and the merges lost. Reopen only if a copy-graph
  component count says otherwise.
- **Adaptive or extreme-value move weights.** The adaptive layer is worth about 0.14% in a
  meta-analysis of 25 ALNS implementations, and our fixed weights won.
- **Restarts at long budgets, tuning by racing, learning-curve ranking, go-with-the-winners.** Our
  landscape is light-tailed and a walk's future is set by 50k.
- **An exact incremental cost (≤1.2×), and a further search for cheap estimators.** Only S2
  remains of the cheap-cost line.
- **A slack after the polish.** Demoted rather than closed: deep funnels favour "accept only if
  better". Keep only the 8-bit arm, as a side arm of P1.

## Order of work

1. Now, untimed:
   - write M3 into FUTURE.md;
   - S1's byte count and the S2 probe;
   - N1;
   - the E-enc probes;
   - the S6 acceptance count;
   - P2's diagnostic;
   - O1's `--steps 1` builds.
2. When the machine is free: M2, then M1. They decide the rest.
3. Then by the U results: S1, S2, S4, S3, then N2, P1, R1, P3, S5, L1.
