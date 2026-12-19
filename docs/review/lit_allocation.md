# Literature review: allocating runs, adaptive operators, linkage, and experiment statistics

How to share the build's effort across independent walks, whether adaptive operators or
linkage-based recombination would help, and how many builds an experiment needs. December 2026.
The experiments it proposes were run or closed in December 2026; [EXPERIMENTS.md](../EXPERIMENTS.md)
has the results. Research only:
no builds or benchmarks were run. The numbers in sections 1 and 3 come from a few seconds of
Python over checkpoint files that already exist:

- the polish benchmark's checkpoints, `build/polish_bench/checkpoints/{0,100,200}/<example>/step_*.json`:
  every walk's cost (in bits; divided by 8 here) at 25k..200k steps in steps of 25k, 8 walks,
  27 builds. Written by commit `e230123` of the old repository, so **before relocations and the
  mid-walk polish**. Today's walks have different trajectories; the policies below should be
  re-simulated on a fresh set (section 4, item 1).
- the prune benchmark's, `build/prune_bench/checkpoints/{keep,prune}/...`: the 50k states continued
  to 100k, 150k, 200k. In the `prune` arm walk i and walk i+4 are copies of the same 50k state on
  different seeds, which measures how much of a walk's future is fixed by its state.

## 1. Summary

1. **Breadth is worth half of depth at 200k.** Doubling the walks from 8 to 16 lowers the expected
   best by 48 bytes over 27 builds; doubling the steps from 100k to 200k by 102. At equal time 8×200k
   beats 16×100k by 54 bytes. The literature (run-time and solution-quality distributions,
   order statistics) predicts this when the per-run distribution has a light, bounded tail, which ours has.
2. **A walk's future is mostly decided by 50k.** Two copies of one 50k state end 2.2 bytes apart at
   200k on average; the state explains 77% of the variance among the better half of walks
   (intraclass correlation 0.77). This is why cloning the leaders (go-with-the-winners, population
   annealing, our pruning) gained about 1 byte per build: copies add almost no new spread.
3. **Successive-halving style starts are worth about 1 byte per build, and only on long builds.**
   Offline: 16 walks at 2 threads each to 25k, then the best 8 on to 175k, at equal time to 8×200k,
   is 28 bytes smaller over 27 builds (better on 25 of 27 in a leave-one-seed-out check). At a
   100k budget the same rule loses 27 bytes. Nothing is known at the default 20k.
4. **Ranking walks by their learning curve adds nothing over their current cost** (offline, 50k).
5. **An adaptive stop saves time on the 1K intros at no cost:** their best walk stops improving by
   50k. "Stop when the last doubling gained under 0.5 byte" loses 0.6 bytes over 27 builds.
6. **Adaptive operator selection and racing are not worth more work.** A meta-analysis of 25 ALNS
   implementations finds the adaptive layer worth 0.14% on average; our effects would be under the noise.
7. **Partition crossover needs a cost that splits into independent parts; Brotli's doesn't.** Close the
   recombination items, keep "exhaustive search of a linked group" as a move inside a funnel.
8. **Our noise is larger than the "10 bytes" rule assumes.** 27 fresh builds detect about 70 bytes in
   total (2.6 a build) at 80% power; 27 resumed builds about 30. Section 3.2 gives a protocol.

## 2. Sources

### 2.1 Allocating a budget across independent stochastic runs

**Cicirello, V. A. & Smith, S. F. (2005). The max k-armed bandit: a new model of exploration applied
to search heuristic selection. *AAAI 2005*, 1355–1361.**
[CMU record](https://ri.cmu.edu/?p=9239), [dblp](https://dblp.uni-trier.de/rec/conf/aaai/CicirelloS05.html).
(Read through the abstract and later papers' summaries; full text not opened.)
- Mechanism: k arms (heuristics, or restarts of them); each pull gives a sample; the objective is the
  single best sample over the whole budget, not the sum. Assuming extreme-value (Gumbel) payoffs,
  the optimal allocation gives the apparently best arm trials at a rate growing double-exponentially;
  in practice a Boltzmann choice with an exponentially falling temperature.
- Evidence: scheduling (RCPSP/max), choosing among dispatching heuristics for restarts.
- For Manchego: the right objective (best single page), but its arms are cheap, short, repeated
  pulls. Our "pulls" are 8 long walks that can't be restarted cheaply. It applies to the
  *choice between configurations* (encoder settings, start variants), not between walks.
- Status: the idea behind "racing configurations" and the old portfolio mode; both gained little
  ([EXPERIMENTS.md](../EXPERIMENTS.md), Search algorithms, last row; Tuning settings per intro).

**Streeter, M. J. & Smith, S. F. (2006). A simple distribution-free approach to the max k-armed
bandit problem. *CP 2006*, LNCS 4204, 560–574.**
[PDF](https://www.cs.ubc.ca/~hutter/EARG.shtml/earg/papers06/mstreeter_cp_2006.pdf),
[doi:10.1007/11889205_40](https://link.springer.com/doi/10.1007/11889205_40).
Also Streeter & Smith (2006), *An asymptotically optimal algorithm for the max k-armed bandit
problem*, AAAI 2006 ([CMU](https://www.ri.cmu.edu/publications/an-asymptotically-optimal-algorithm-for-the-max-k-armed-bandit-problem)).
- Mechanism: Threshold Ascent. Keep a threshold so that a fixed number s of the samples seen so far
  exceed it; pick the arm with the highest upper confidence bound on the *probability of exceeding the
  threshold*; raise the threshold as samples come in. No distribution assumed.
- For Manchego: the useful idea is crediting an option by how often it beats a high quantile, not by
  its mean. Applied to walks at checkpoints, it is the same as ranking by current cost (we have one
  sample per walk). Applied to choosing among a few build settings across many builds, it would be a
  good racing rule, but the effects there are a byte or two.
- Status: new as a rule; the question it answers (which configuration) was asked by racing and
  per-intro tuning and answered "little".

**Carpentier, A. & Valko, M. (2014). Extreme bandits. *NeurIPS 2014*.**
[PDF](https://www.math.uni-potsdam.de/~carpentier/Publications/carpentier2014extreme.pdf).
Follow-ups: Achab et al. (2017), *Max K-armed bandit: on the ExtremeHunter algorithm and beyond*,
[arXiv:1707.08820](https://arxiv.org/abs/1707.08820); *Efficient algorithms for extreme bandits*
(QoMax), AISTATS 2022, [arXiv:2203.10883](https://arxiv.org/abs/2203.10883) (authors not checked).
- Mechanism: extreme bandits with second-order Pareto tails; regret against the best arm's
  expected maximum. The theory pays when tails are *heavy*: then one arm's maximum dominates.
- For Manchego: our final costs per walk have a light, bounded tail (section 3.1: each doubling of
  the number of walks gains less than the previous one, 84 → 72 → 59 → 48 bytes over 27 builds).
  With light tails the best arm's lead is small and the bandit machinery buys little. This is the
  theoretical reason the racing and portfolio experiments gave little.
- Status: new (explains old results).

**Golden, B. L. & Alt, F. B. (1979). Interval estimation of a global optimum for large combinatorial
problems. *Naval Research Logistics Quarterly* 26(1), 69–77.**
[doi:10.1002/nav.3800260108](https://doi.org/10.1002/nav.3800260108). Also Ovacik, Rajagopalan &
Uzsoy (2000), *Integrating interval estimates of global optima and local search methods*, Journal of
Heuristics 6. (Abstracts only.)
- Mechanism: the best of n independent heuristic results follows a three-parameter Weibull for a
  minimisation with a bound; fit it to estimate the unreachable optimum and how much more runs would give.
- For Manchego: fit per example a Weibull to the 24 walks' 200k costs (three seeds pooled) to
  predict E[best of n] for any n, and the gap to the fitted bound. That gives "what would 64 walks
  on four machines give" without running them, the question FUTURE.md asks for multi-machine builds.
- Status: new; offline (section 3.1 has the empirical version up to n = 24).

**Jamieson, K. & Talwalkar, A. (2016). Non-stochastic best arm identification and hyperparameter
optimization. *AISTATS 2016*, PMLR 51:240–248.**
[PMLR](https://proceedings.mlr.press/v51/jamieson16.html), [arXiv:1502.07943](https://arxiv.org/abs/1502.07943).
Successive halving originally from Karnin, Koren & Somekh (2013), *Almost optimal exploration in
multi-armed bandits*, ICML 2013.
**Li, L., Jamieson, K., DeSalvo, G., Rostamizadeh, A. & Talwalkar, A. (2018). Hyperband: a novel
bandit-based approach to hyperparameter optimization. *JMLR* 18(185), 1–52.**
[JMLR](https://jmlr.org/papers/v18/16-558.html).
- Mechanism: n runs get a budget each; after each round the worse half stops and the survivors get
  double. Hyperband hedges over n (many short against few long) because it doesn't know how early a
  run's rank becomes reliable. Guarantees need only that each run's curve converges; no model.
- Evidence: an order of magnitude over random search in hyperparameter tuning, where runs
  are independent trainings and a run's rank settles early.
- For Manchego: successive halving is "many walks at first, then the best". Two differences matter.
  (1) Our runs are not paused and resumed one at a time: 32 threads are split into fixed blocks, and a
  walk's speed is its threads (queue). Halving 16 walks at queue 2 to 8 at queue 4 keeps every thread
  busy; halving 8 to 4 would need queue 8, which costs stale candidates (EXPERIMENTS.md: queue 8
  was 8 bytes worse than 4 at 80k). (2) Hyperband's hedge is exactly our breadth-vs-depth question,
  and our data answers it: rank is reliable from 50k (0.78) and breadth gains little (summary 1).
  Simulated in section 3.1: one halving at 25k is worth about 1 byte per build at 200k, negative at 100k.
- Status: pruning *without* more walks tried and failed (EXPERIMENTS.md, "Pruning the walks to their
  best half"); the version with 16 cheap early walks is new, simulated here.

**Domhan, T., Springenberg, J. T. & Hutter, F. (2015). Speeding up automatic hyperparameter
optimization of deep neural networks by extrapolation of learning curves. *IJCAI 2015*, 3460–3467.**
[IJCAI](https://ijcai.org/proceedings/2015/487).
- Mechanism: fit a weighted ensemble of parametric curve families (power law, log, Weibull, ...) to a
  run's partial curve by MCMC; stop it when the probability it will beat the best so far is small.
- Evidence: about 2× faster tuning on CIFAR-10/100 and MNIST.
- For Manchego: two uses. (a) Rank walks by extrapolated final cost rather than current cost. Tested
  offline: at 50k, ranking by `cost(50k) − λ·(cost(25k) − cost(50k))` for λ = 0.5, 1, 2 had the same
  regret as λ = 0 (4.5–5.0 bytes over 27 builds when keeping 4 of 8). No gain: walks that improve fast
  are not the ones that end best, beyond what their cost says. (b) Predict the gain of the next
  doubling of steps for the whole build, to stop early (section 3.1: on the 1K intros the next doubling
  is 0). The build's own gain per doubling predicts the next one only roughly (correlation 0.61,
  residual 2.9 bytes against a spread of 3.1), so use it as a stop rule only where it is ~0.
- Status: (a) new, offline, no gain; (b) new, offline, small time saving.

**György, A. & Kocsis, L. (2011). Efficient multi-start strategies for local search algorithms.
*JAIR* 41, 407–444.** [arXiv:1401.3894](https://arxiv.org/abs/1401.3894).
- Mechanism: many local-search instances; at each round give a step to every instance that could be
  the best for some value of an unknown convergence-rate constant (the instances on the
  convex hull of "steps used / value reached"), and start a new instance now and then. The
  best-of-all gets at most a quadratic slowdown against starting in the right basin; empirically logarithmic.
- For Manchego: the principled version of "many walks, then the best", including when to add a
  walk. Its assumption (each instance converges at a known *form* of rate) fits our walks: gains per
  doubling fall by about 0.74 each doubling. But its benefit comes from the ability to give steps
  to instances one at a time, which our fixed thread blocks don't have.
- Status: new; simulable on the trajectories only at 25k granularity (too coarse for its
  step-by-step allocation). Lower priority than plain halving.

**Aldous, D. & Vazirani, U. (1994). "Go with the winners" algorithms. *FOCS 1994*, 492–501.**
[PDF](https://www.cs.berkeley.edu/~vazirani/pubs/winners.pdf), doi:10.1109/SFCS.1994.365742.
Dimitriou, T. & Impagliazzo, R. (1998). Go-with-the-winners algorithms for graph bisection. *SODA 1998*,
510–520 (not opened).
- Mechanism: B particles each take random steps; at fixed stages, particles that did badly are
  removed and replaced by copies of survivors. Finding the deepest leaf of a tree needs a number of
  particles polynomial in depth times a tree parameter κ measuring how unbalanced the good subtrees are.
- For Manchego: GWW pays when *descendants of one state spread widely*, so cloning a good state
  samples many futures. The prune benchmark measured that spread: copies of a 50k state end 2.2 bytes
  apart at 200k against 4.4 bytes between different states of the better half. Little spread, so
  little to gain from cloning late. Cloning *early* (before 25k, where rank correlation is 0.62)
  might spread more; unmeasured.
- Status: tried and failed in the 50k form (prune benchmark, ~1 byte a build; copies of a partly
  randomized best walk, "Polishing the best walk", fell 40–240 bytes behind). Early cloning is new.

**Machta, J. (2010). Population annealing with weighted averages. *Phys. Rev. E* 82, 026704.**
[arXiv:1006.0252](https://arxiv.org/abs/1006.0252). Origin: Hukushima & Iba (2003).
- Mechanism: a population cooled through a temperature schedule, resampled at each step in
  proportion to Boltzmann weights; parallel like independent runs, diversity like parallel tempering.
- For Manchego: GWW with an annealing schedule. Two parts already lost: annealing to DLAS, and
  resampling (cloning) to independence. No reason to expect the combination to win.
- Status: not pursued; covered by "Simulated annealing", "Parallel tempering" and the pruning entry
  of EXPERIMENTS.md.

**Hoos, H. H. & Stützle, T. (2004). *Stochastic Local Search*, ch. 4 (run-time and solution-quality
distributions).** Already in REFERENCES.md.
**Gomes, C. P., Selman, B., Crato, N. & Kautz, H. (2000). Heavy-tailed phenomena in satisfiability and
constraint satisfaction problems. *J. Automated Reasoning* 24, 67–100.**
[PDF](https://www.cs.cornell.edu/gomes/pdf/2000_gomes_jar_phenomena.pdf).
**Luby, Sinclair & Zuckerman (1993)**, already in REFERENCES.md.
**Shylo, O. V., Middelkoop, T. & Pardalos, P. M. (2011). Restart strategies in optimization: parallel
and serial cases. *Parallel Computing* 37(1), 60–68.** doi:10.1016/j.parco.2010.08.004 (not opened).
**Truchet, C., Richoux, F. & Codognet, P. (2013). Prediction of parallel speed-ups for Las Vegas
algorithms. *ICPP 2013*, 160–169.** [arXiv:1212.4287](https://arxiv.org/abs/1212.4287).
- Mechanism: restarts and parallel independent runs pay in proportion to how heavy the left tail of
  the time-to-target distribution is: heavy tails (Gomes) make rapid restarts and many parallel runs
  superlinear; an exponential distribution makes them exactly linear; a distribution with a long
  initial delay (a run must first descend) makes restarts harmful. Truchet et al. predict the speedup
  of n parallel runs from the sequential run-time distribution as the expectation of its minimum
  (first order statistic); Shylo et al. show the best restart cutoff differs for the parallel case.
- For Manchego: we have no target, but the same order statistics hold for the cost at a fixed
  time (Hoos & Stützle's solution-quality distribution). Our walks need a long descent and keep
  improving at 200k (3.8 bytes a doubling for the best), the case where restarts hurt; and the tail
  is light, where many runs help sublinearly. Both match the measurements (restarts 8–17 bytes worse,
  depth beats breadth). Truchet's method is directly usable: section 3.1's E[best of n] table predicts
  what more machines give.
- Status: restarts tried and failed (EXPERIMENTS.md, "Restarts and strains"); the order-statistics
  prediction is new and done offline below. FUTURE.md's "Restarts at long budgets" can be closed: the
  theory gives no reason to expect them to pay where walks still improve.

**Huberman, B. A., Lukose, R. M. & Hogg, T. (1997). An economics approach to hard computational
problems. *Science* 275, 51–54.** doi:10.1126/science.275.5296.51 (abstract only).
**Gomes, C. P. & Selman, B. (2001). Algorithm portfolios. *Artificial Intelligence* 126, 43–62**
(from memory; not opened).
- Mechanism: run several algorithms (or copies) in parallel and take the first or best; choose the
  mix that trades mean against variance, like a financial portfolio. A mix of a high-variance and a
  low-mean algorithm can beat both.
- For Manchego: our 8 walks are a portfolio of one algorithm on 8 seeds. A mixed portfolio (some walks
  on a different setting, e.g. a second encoder setting or different move weights) pays only if the
  other setting's distribution has more mass below our best. Every alternative setting measured so far
  is worse in mean and no more spread.
- Status: tried ("Walks on different encoder settings" skipped in FUTURE.md; portfolio mode
  removed, EXPERIMENTS.md "Tuning settings per intro").

**Echevarrieta, J., Arza, E., Pérez, A. & Ceberio, J. (2025). A review on single-problem multi-attempt
heuristic optimization.** [arXiv:2509.26321](https://arxiv.org/abs/2509.26321) (abstract read).
- A survey of exactly our setting: one instance, a budget large against one evaluation, many
  attempts differing in algorithm, parameters, start or stopping. Taxonomy: algorithm selection,
  tuning, multi-start, resource allocation. Worth reading in full for anything missed here.
- Status: new; reading list.

### 2.2 Adaptive operator selection and hyper-heuristics

**Fialho, Á., Da Costa, L., Schoenauer, M. & Sebag, M. (2008). Extreme value based adaptive operator
selection. *PPSN X*, LNCS 5199, 175–184.** [HAL](https://hal.archives-ouvertes.fr/inria-00287355v1),
doi:10.1007/978-3-540-87700-4_18. Also Fialho et al. (2010), *Analyzing bandit-based adaptive
operator selection mechanisms*, Annals of Mathematics and AI 60 (from memory; not opened).
- Mechanism: an operator's credit is the *best* improvement it made in a sliding window, not the
  mean; selection by adaptive pursuit or a dynamic multi-armed bandit (UCB with a change detector).
  The point: rare large improvements matter more than frequent small ones.
- For Manchego: our adaptive weights used recent *acceptance*, which rewards neutral moves and moves
  that improve often and little. Extreme credit would reward the moves the "move weights for mature
  walks" measurement found rare but needed ("the rarely improving kinds still find the improvements
  the others can't"). But the fixed reweighting toward frequent improvers changed nothing (−4 bytes
  over 21 builds), so weights are flat near the optimum; a bandit that moves weights can at best
  find a point on that flat plateau.
- Status: adaptive weights tried and failed (EXPERIMENTS.md); extreme credit is new but expected ≤ 1
  byte per build. Not recommended before the cheaper items.

**Turkeš, R., Sörensen, K. & Hvattum, L. M. (2021). Meta-analysis of metaheuristics: quantifying the
effect of adaptiveness in adaptive large neighborhood search. *EJOR* 292(2), 423–442.**
doi:10.1016/j.ejor.2020.10.045, [working paper](https://ideas.repec.org/p/ant/wpaper/2019002.html).
- Evidence: 25 ALNS implementations from 63 studies; the adaptive operator layer improves the
  objective by 0.14% on average (95% CI 0.07–0.22%, working-paper figure), and the authors recommend
  it only in specific situations given its complexity.
- For Manchego: 0.14% of a 4 KB page is about 5 bytes per build, the order of our seed noise, and
  that is the gain against *random* operator choice; we already have tuned fixed weights. Strong
  independent evidence that AOS is not where bytes are.
- Status: closes adaptive operator selection.

**Cowling, P., Kendall, G. & Soubeiga, E. (2001). A hyperheuristic approach to scheduling a sales
summit. *PATAT 2000*, LNCS 2079** (choice function); **Drake, J. H., Kheiri, A., Özcan, E. & Burke,
E. K. (2020). Recent advances in selection hyper-heuristics. *EJOR* 285(2)** (both from memory; not opened).
- Mechanism: a choice function scores each low-level heuristic by its recent own performance, its
  performance after the previous heuristic (pairs), and time since last used; select the best or by
  roulette. Move acceptance is separate (and LAHC is a standard one in this literature).
- For Manchego: the "after the previous heuristic" term is the one thing not tried: whether a move kind
  pays more right after another kind (a name move after a statement swap). Our per-step candidates are
  independent draws, so any such effect would need the walk to remember its last accepted move. No
  evidence suggests it is large.
- Status: new, low priority.

### 2.3 Gray-box optimisation, partition crossover, GOMEA, linkage, LNS (closing FUTURE items)

**Whitley, D., Hains, D. & Howe, A. (2009). Tunneling between optima: partition crossover for the
traveling salesman problem. *GECCO 2009*, 915–922.** doi:10.1145/1569901.1570026. Journal version:
Tinós, R., Whitley, D. & Ochoa, G. (2020), *A new generalized partition crossover for the TSP:
tunneling between local optima*, Evolutionary Computation 28(2), 255–288.
**Tinós, Whitley & Chicano (2015)** and **Whitley, Chicano & Goldman (2016)**, already in REFERENCES.md.
**Ochoa, G., Chicano, F., Tinós, R. & Whitley, D. (2015). Tunnelling crossover networks. *GECCO 2015*,
449–456.** [PDF](https://www.cs.stir.ac.uk/~goc/papers/px-networksGECCO15.pdf).
- Mechanism: take the union of two parents; the variables (edges) where they differ form a
  *recombination graph*; for an objective that is a sum of subfunctions (TSP edges, k-bounded
  pseudo-Boolean), each connected component of that graph contributes to the cost independently of the
  others, so choosing each component from the better parent gives the best of 2^q children exactly, in
  one pass. Two local optima give children that are local optima 95% of the time for the TSP, and the
  operator *tunnels between funnels* (Ochoa et al.).
- The condition that makes it work: an exact additive decomposition and at least two components.
  Our heat merge was the same move without the condition: it credited each part by its bytes' heat,
  treating Brotli's cost as additive over parts. It isn't: a part's cost depends on which earlier bytes
  it can copy, and two walks differ in 21–66 parts that copy from each other and from shared text. The
  merge benchmark's children started 17–40 bytes above their parents, which is what breaking the
  decomposition assumption looks like. Variants that keep the guarantee exist only for decomposable
  costs; none apply to an LZ cost.
- One cheap check would reopen it: build the copy graph between the parts two walks differ in (the
  metablock callback gives every copy) and count connected components. If two good walks' differing
  parts typically form ≥ 3 components with no copies between them, an *exact* partition crossover
  (cost each of the 2^q combinations with real compressions; q ≤ 10 is ≤ 1024 calls) can never be
  worse than the better parent. If it's one component (expected: local names are one part, shared
  everywhere), close the item for good.
- Status: tried and failed as heat merges (EXPERIMENTS.md, "Merging walks by heat"); recommend moving
  "Gray-box linkage" for crossover to EXPERIMENTS.md as not pursued, unless the component count says
  otherwise.

**GOMEA / LTGA (Thierens 2010; Thierens & Bosman 2011; Bosman, Luong & Thierens 2016)**, already in
REFERENCES.md (from memory; not re-read).
- Mechanism: a population; a linkage model (a tree of variable groups learned from mutual information
  in the population, or given); each solution in turn copies one linked group from a random donor and
  keeps it if not worse.
- For Manchego: GOMEA's mixing is a population method: donors from other funnels give the same
  failure as merges. With donors from *one* walk's own recent history it becomes a group move inside a
  funnel. Its linkage model needs a population of related states we don't keep.
- Status: not pursued; same reason as partition crossover.

**Shaw (1998); Ropke & Pisinger (2006)**, already in REFERENCES.md.
- Mechanism: destroy a related group of variables (related by distance, time, or similarity) and
  repair it optimally or greedily; ALNS chooses among destroy/repair pairs adaptively.
- For Manchego: unlike crossover, LNS stays in its funnel: it changes a small linked group of *one*
  state and accepts only if better. That is the shape of what pays (what the experiments found: going
  further down where the walk already is), and the wide polish leaves single, pair and group moves
  exhausted after the wide polish, so a *larger exhaustively searched* group is the natural next
  neighbourhood. The copy graph (as above) gives the relatedness: groups of 2–4 parts with the most
  copies between them, every combination of their options costed (a few hundred compressions per group).
  It belongs at the end, in the wide polish, where time is already spent on exhaustive neighbourhoods.
  The adaptive layer of ALNS is not needed (Turkeš et al.).
- Status: FUTURE.md item "Large neighbourhood search on linked groups" stays open and gains a concrete
  form. Copy-linked *random* moves were tried and removed ("Copy-linked moves"), but those were
  single random draws inside the walks, not exhaustive search at the end.

### 2.4 Statistics for comparing stochastic optimisers with few paired runs

**Campelo, F. & Takahashi, F. (2019). Sample size estimation for power and accuracy in the experimental
comparison of algorithms. *Journal of Heuristics* 25(2), 305–338.**
[arXiv:1808.02997](https://arxiv.org/abs/1808.02997). Extended to many algorithms by Campelo & Wanner (2020).
- Mechanism: choose the number of instances for a target power and minimal effect, and the number of
  runs per instance so each instance's estimated difference has a fixed standard error; allocate runs
  where an instance is noisy.
- For Manchego: our "instance" is an example, our "run" a seed. The per-example noise differs by a
  factor of six (section 3.2: kornell_box 0.7 bytes, virgo_1302 and feenikslintu 4), so seeds are better
  spent on the noisy 4K intros than spread evenly, and the 1K intros can be dropped from search
  experiments: they are flat after 50k and add noise-free zeros.
- Status: new; the protocol below follows it.

**Benavoli, A., Corani, G., Demšar, J. & Zaffalon, M. (2017). Time for a change: a tutorial for
comparing multiple classifiers through Bayesian analysis. *JMLR* 18(77), 1–36.**
[JMLR](https://www.jmlr.org/papers/v18/16-305.html).
Also Corani et al., *Statistical comparison of classifiers through Bayesian hierarchical modelling*,
[arXiv:1609.08905](https://arxiv.org/abs/1609.08905).
- Mechanism: the Bayesian signed-rank test with a region of practical equivalence (ROPE) gives
  posterior probabilities of "A better", "equivalent" and "B better"; a hierarchical model pools
  examples while keeping per-example noise.
- For Manchego: our current rule ("a total under about 10 bytes is no effect") is a ROPE without the
  posterior. Stating a ROPE per build (say ±1 byte) and stopping when the posterior mass in one of the
  three regions passes 0.9 turns the rule into a decision that also says when "no effect" is
  established, which the frequentist tests cannot.
- Status: new.

**Birattari, M., Stützle, T., Paquete, L. & Varrentrapp, K. (2002). A racing algorithm for configuring
metaheuristics. *GECCO 2002*, 11–18.** [PDF](https://cs.ubc.ca/labs/algorithms/Courses/CPSC536H-10/Materials/BirEtAl02.pdf).
irace (López-Ibáñez et al. 2016), already in REFERENCES.md.
- Mechanism: evaluate candidates instance by instance, drop those significantly worse by a Friedman
  test; iterated racing samples new candidates near the survivors.
- For Manchego: racing saves runs when candidates differ by much more than the noise. Ours differ by
  0.5–2 bytes a build with a σ of 2–5 (section 3.2), so a race needs ~50–200 builds per survivor, and
  past racing found the plain search best. Use the elimination idea only inside the sequential protocol
  below, with two arms.
- Status: tried (EXPERIMENTS.md, "Racing search configurations"); FUTURE.md's "Tuning by racing" can
  be closed.

**Common random numbers** (Law & Kelton, *Simulation Modeling and Analysis*, any edition; standard
simulation technique, not re-read).
- Mechanism: run both arms on the same random stream so their noise cancels in the difference.
- For Manchego: resuming both arms from the same checkpoint is already blocking on the state. Using
  the same walk seeds in both arms helps only until the first different accepted move, after which DLAS
  trajectories decorrelate; for changes that touch every step it gives little. The polish-only
  experiments (`--steps 0 --polish`) are deterministic and noise-free given the state: there the only
  noise is which states were sampled, and identical pages ("the same 27 pages") are an exact null.
- Status: partly done (resume); an A/A run (below) would measure what same seeds buy.

## 3. Offline policies and an experiment protocol

### 3.1 Results on the existing checkpoints, and policies to simulate

Notation: a build is (example, seed); each has walks w = 0..7 with cost c(w, s) in bytes at checkpoint
steps s ∈ {25k, 50k, ..., 200k}. The three seeds of one example start from the same consistent start,
so their 24 walks are independent draws from one distribution and can be pooled (resampled) per
example. Totals are over 27 builds (pooled results × 3). Assumption for equal-time policies (from
EXPERIMENTS.md, "queues of 1, 2 and 4 are even per step"): a walk on 32/n threads at queue 32/n
makes steps at (32/n)/4 of the rate of a walk at queue 4, with the same cost per step.

**Measured (no policy):**

| | 25k | 50k | 100k | 200k |
|---|---|---|---|---|
| Sum of best-of-8 (27 builds) | 85,965 | 85,778 | 85,640 | 85,538 |
| Gain from the previous column | | 187 | 138 | 102 |
| Rank correlation of walks with 200k | 0.62 | 0.78 | 0.88 | 1 |

Expected best of n walks (resampled from the 24 per example, summed over 27 builds):

| n | 1 | 2 | 4 | 8 | 16 | 24 |
|---|---|---|---|---|---|---|
| 50k | 85,992 | 85,911 | 85,844 | 85,788 | 85,745 | 85,725 |
| 200k | 85,754 | 85,670 | 85,602 | 85,544 | 85,496 | 85,471 |

- Breadth: 8 → 16 walks at 200k is −48; depth: 100k → 200k is −102. Equal time: 8×200k 85,543,
  16×100k 85,597. **Depth wins by 54 bytes.**
- Spread of walks at 200k: sd 5.2 bytes within a build, the best 8.0 below the mean walk.
- Continuation noise (prune benchmark): two copies of a 50k state at 200k: sd of a copy 2.4 bytes, sd
  between states (better half) 4.4, intraclass correlation 0.88 at 100k, 0.80 at 150k, 0.77 at 200k.
- Selection regret, keeping the best m of 8 at step s (bytes over 27 builds lost against the best of
  all 8 at 200k; in brackets the builds where the eventual winner was cut): at 25k m = 4: 5.1 (2);
  m = 2: 24.9 (8); at 50k m = 4: 4.0 (1), m = 2: 15.9 (6); at 100k m = 2: 4.0 (1).
- Gain of the best walk per doubling, per build: 6.9, 5.1, 3.8 bytes (25→50k, 50→100k, 100→200k),
  ratio about 0.74 a doubling. kornell_box and fluid_dynamics_101 gain 0–0.6 after 50k.

**Policies.** Each is specified so it can be re-run on new checkpoints (`tools/` script reading the
JSON files; Monte Carlo over subsets where a policy needs more walks than one build has).

P0. *Baseline*: best of 8 walks at B (B = 100k, 200k).

P1. *Halving with more early walks* (successive halving, one round). Draw n0 walks from the example's
pool (n0 = 16, or 24 as a stand-in for "more"); phase 1 runs all to step t at rate (32/n0)/4; keep the
8 with the lowest c(w, t); phase 2 runs them at rate 1 to step S = B − t·(4·n0/32 − 1); result
min over kept of c(w, S). Equal time to P0 by construction.
Results (4000 draws per example; Δ against P0, negative is better):

| B | n0 | t | S | Δ (27 builds) |
|---|---|---|---|---|
| 200k | 16 | 25k | 175k | **−28** |
| 200k | 16 | 50k | 150k | −14 |
| 200k | 24 | 25k | 150k | −35 |
| 200k | 24 | 50k | 100k | +31 |
| 100k | 16 | 25k | 75k | +27 |
| 100k | 24 | 25k | 50k | +86 |

Leave-one-seed-out check of the first row (pool = the 16 walks of two seeds, compared with the mean of
those two builds' own best-of-8): −10.8, −4.4, −11.7 over 9 builds each, better on 25 of 27 builds,
never worse on more than 2. So: about 1 byte per build at 200k, and a loss at 100k; at the default 20k
it can't be judged from 25k checkpoints. 32 early walks at queue 1 need a pool of 32+ and fresh data.

P2. *Halving with copies* (GWW / pruning). As P1 with n0 = 8, keep 4 at t and run each twice. A copy's
outcome is modelled as c(w, S) + ε with ε ~ N(0, σc²), σc from the prune pairs (1.5 at 100k, 2.4 at
200k). Already measured live: about 1 byte per build; the model predicts the same, since
E[min of two copies] − E[one copy] = −σc/√π ≈ −0.56·σc ≈ −1.3 bytes at 200k for the best walk.

P3. *Learning-curve ranking*: as P1/P2 but rank by c(w, t) − λ·(c(w, t/2) − c(w, t)). Tested at t = 50k,
keep 4 of 8: regret 4.6, 4.9, 4.5, 5.0 for λ = 0, 0.5, 1, 2. **No gain; drop.**

P4. *Adaptive stop* (time, not bytes). At t = 50k and 100k, stop the build if the best-of-8 gained under
θ since t/2; result c at the stop. Over 27 builds:

| θ (bytes) | loss (bytes) | share of steps run | stopped |
|---|---|---|---|
| 0.5 | 0.6 | 0.87 | fluid ×3, kornell ×3 |
| 1 | 5.0 | 0.81 | fluid ×3, kornell ×3, knits ×1 |
| 2 | 13.4 | 0.78 | + feenikslintu, incendium |

θ = 0.5 is free; the time saved is only on the 1K intros (their 200k builds take 90–110 s, the 4K ones
600–2000 s), so the saving is small in wall time. Worth having for `--steps` budgets above 50k.

P5. *MetaMax-like allocation* (György & Kocsis). Needs per-walk allocation finer than 25k and walks
whose threads can be reassigned one at a time; not simulable on this data; skip unless the halving
of P1 is built and pays.

P6. *More machines* (order statistics, Truchet et al.). E[best of n] at 200k from the table: 16 walks
−48, 24 walks −73 over 27 builds against 8; extrapolating the halving per doubling (×0.82), 32 walks
about −87, 64 about −120 (4.4 bytes a build for 8× the hardware). A Weibull fit per example would make
this firmer (Golden & Alt). Depth on one machine (200k → 400k, by the ratio 0.74: about −75) costs 2×
the time and gives as much as 4× the machines.

### 3.2 Protocol for experiments

**Noise estimates from existing data** (bytes per build):

| Comparison | σ of one arm's result | σd of a paired difference |
|---|---|---|
| Fresh builds, final page after quick polish, 200k | 3.4 | ≈ 4.8 |
| Fresh builds, best-of-8 walk, 200k (resampled) | 2.7 | ≈ 3.8 |
| Resumed from the same 50k states, best-of-8 at 200k (keep vs original continuation) | | 2.75 |
| Resumed from 50k for 20k steps (inferred: the relocation measurement repeated gave −18 and −6 over 21 builds) | | ≈ 1.9 |

Per example the noise differs widely: sd of the best-of-8 at 200k is 0.7 (kornell_box), 1.4
(fluid_dynamics_101), 1.5–2.7 (knits_n_sips, incendium, newton_protocol, highway_4k), 3–4
(core_critical, feenikslintu, virgo_1302).

**Sample size.** For a paired comparison over n builds, two-sided α = 0.05, power 0.8:
n = ((1.96 + 0.84)·σd / δ)², δ the effect per build. Equivalently the smallest detectable effect with
n = 27 is δ = 2.8·σd/√27 = 0.54·σd per build.

| σd | δ = 0.37 (10 bytes over 27) | δ = 1 | δ = 2 | detectable total at n = 27 |
|---|---|---|---|---|
| 1.9 (resumed, 20k more steps) | 206 builds | 28 | 7 | ≈ 28 bytes |
| 2.75 (resumed, 150k more steps) | 432 | 59 | 15 | ≈ 40 bytes |
| 4.8 (fresh builds) | 1,320 | 181 | 45 | ≈ 70 bytes |

So a 10-byte total over 27 builds cannot be told from zero by any design we can afford; the old rule
"a total under about 10 bytes is no effect" should read "a total under ~25 (resumed) or ~50 (fresh)
bytes is unresolved". Most "no gain" entries of the second round of ten were within that band; they
are unresolved rather than shown to be zero, but even if real they are under a byte a build.

**Protocol.**

1. *Endpoint.* The final page in bits (not bytes) per build; secondary endpoint, the mean over the 8
   walks of their final cost, which halves the noise of a paired difference (σ of one walk's
   continuation 2.9, so mean of 8 paired walk differences ≈ 1.5 against 2.75 for the best) and so needs
   about a third of the builds. Use the secondary only to screen; decide on the primary.
2. *Design.* Paired: both arms resumed from the same checkpoints, same walk seeds. Leave out
   kornell_box and fluid_dynamics_101 from search experiments (σ under 1.5, no gains after 50k), and
   spend the freed time on extra seeds of the three noisiest 4K intros. Blocks of 7 builds (one seed of
   the seven 4K intros).
3. *Test.* After each block: the paired totals, a Wilcoxon signed-rank p-value, and the sign count. For a
   sign test on 27 untied builds, 19 wins is p ≈ 0.05 two-sided, 20 is p ≈ 0.02; "clearly more builds"
   should mean at least that. Optionally the Bayesian signed-rank test with ROPE ±1 byte per build
   (Benavoli et al.), reporting P(better), P(equivalent), P(worse).
4. *Stopping.* Up to 4 blocks (28 builds). Stop for success when the cumulative z of the mean paired
   difference passes O'Brien–Fleming bounds for 4 looks (4.05, 2.86, 2.34, 2.02); stop for futility after
   2 blocks if the mean difference is on the wrong side; otherwise the result after 4 blocks is "unresolved,
   under 1 byte a build" and the change is kept only if it is simpler or faster.
5. *Calibration.* Once, an A/A run: the same code twice on different seeds and on the same seeds, 2 blocks
   each, from the 50k checkpoints for 20k steps. It measures σd directly for the design used most, and
   whether same seeds reduce it (CRN).
6. *Speed changes* are compared at equal wall time, by the walks' checkpoints, as the mature-walk
   experiments already do.

## 4. Proposed live experiments, by expected bytes per hour

Machine hours are rough: a 200k build of the nine examples on one seed takes about 2–3 hours, a fresh
20k round of 27 builds about an hour.

1. **A fresh checkpoint set of today's search, at fine resolution** (27 builds of 200k with
   checkpoints every 12.5k, and 27 builds of 20k every 2.5k; ~8 h). Bytes: none directly, but every
   policy above can then be re-simulated on walks with mid-walk polishes and relocations, and the 20k
   default can be judged at all. Highest value per hour because it decides items 2 and 4 offline.
2. **The A/A calibration** (section 3.2, step 5; ~2 h). Fixes the noise figures and the decision rule for
   every later experiment.
3. **Exhaustive search of linked groups in the wide polish** (LNS, section 2.3): copy-linked groups of 2–4
   parts, every combination costed. Expected 0–2 bytes per 4K build at 200k, where every current
   neighbourhood is exhausted; first measured with `--steps 0 --polish` from 200k checkpoints
   (deterministic, ~3 h), and the component-count diagnostic for partition crossover comes free with it.
4. **16 early walks, halved at 25k, on 200k builds** (policy P1). Expected ≈ 1 byte per build (28 over 27)
   if item 1 confirms it on today's walks; needs code to re-split threads mid-build; ~9 h to measure
   with the protocol. Only for long builds; at 100k it loses.
5. **Adaptive stop at θ = 0.5 byte per doubling** (P4): no bytes, saves the 1K intros' long-budget time.
   Cheap to build; verify on item 1's data rather than live.
6. **Extreme-value credit for move weights** (Fialho et al.): expected under 1 byte per build (Turkeš et
   al.; our flat weight results). Last.

Not proposed: population annealing, restarts at long budgets, racing/irace, portfolio of settings,
learning-curve ranking, partition crossover and GOMEA (unless item 3's component count says the copy
graph splits).

## 5. Lines for REFERENCES.md

Under "The search":

- Cicirello, V. A. & Smith, S. F. (2005). The max k-armed bandit: a new model of exploration applied
  to search heuristic selection. *AAAI 2005*. Allocating trials to maximise the single best result,
  our objective.
- Streeter, M. J. & Smith, S. F. (2006). A simple distribution-free approach to the max k-armed bandit
  problem. *CP 2006*. Threshold Ascent: credit by beating a high quantile, not by the mean.
- Carpentier, A. & Valko, M. (2014). Extreme bandits. *NeurIPS 2014*. Why picking the best arm pays
  little when, as here, the results have a light tail.
- Jamieson, K. & Talwalkar, A. (2016). Non-stochastic best arm identification and hyperparameter
  optimization. *AISTATS 2016*. Successive halving: many walks at first, then the best.
- Li, L., Jamieson, K., DeSalvo, G., Rostamizadeh, A. & Talwalkar, A. (2018). Hyperband. *JMLR* 18(185).
  Hedging between many short and few long runs.
- Domhan, T., Springenberg, J. T. & Hutter, F. (2015). Speeding up automatic hyperparameter
  optimization of deep neural networks by extrapolation of learning curves. *IJCAI 2015*. Ranking runs
  by their extrapolated end; for our walks no better than their current cost.
- György, A. & Kocsis, L. (2011). Efficient multi-start strategies for local search algorithms. *JAIR*
  41. Giving steps to the walks that could still be the best.
- Aldous, D. & Vazirani, U. (1994). "Go with the winners" algorithms. *FOCS 1994*. Cloning the leaders;
  pays only when copies of one state spread, which ours barely do after 50k steps.
- Golden, B. L. & Alt, F. B. (1979). Interval estimation of a global optimum for large combinatorial
  problems. *Naval Research Logistics Quarterly* 26(1). A Weibull fit to the best of runs: what more
  walks or machines would give.
- Gomes, C. P., Selman, B., Crato, N. & Kautz, H. (2000). Heavy-tailed phenomena in satisfiability and
  constraint satisfaction problems. *Journal of Automated Reasoning* 24. When restarts pay: heavy tails,
  which our walks don't have.
- Truchet, C., Richoux, F. & Codognet, P. (2013). Prediction of parallel speed-ups for Las Vegas
  algorithms. *ICPP 2013*. Parallel runs predicted from one run's distribution by order statistics.
- Echevarrieta, J., Arza, E., Pérez, A. & Ceberio, J. (2025). A review on single-problem multi-attempt
  heuristic optimization. arXiv:2509.26321. A survey of our setting: one instance, many attempts.

Under "Linkage, recombination and large neighbourhoods":

- Whitley, D., Hains, D. & Howe, A. (2009). Tunneling between optima: partition crossover for the
  traveling salesman problem. *GECCO 2009*. Recombination that crosses funnels, exact only for a cost
  that splits into independent parts; Brotli's doesn't.
- Ochoa, G., Chicano, F., Tinós, R. & Whitley, D. (2015). Tunnelling crossover networks. *GECCO 2015*.
  Local optima networks under partition crossover.
- Turkeš, R., Sörensen, K. & Hvattum, L. M. (2021). Meta-analysis of metaheuristics: quantifying the
  effect of adaptiveness in adaptive large neighborhood search. *European Journal of Operational
  Research* 292(2). The adaptive layer is worth about 0.14%: why adaptive move weights aren't pursued.

Under "Methods tried and dropped":

- Fialho, Á., Da Costa, L., Schoenauer, M. & Sebag, M. (2008). Extreme value based adaptive operator
  selection. *PPSN X*. Move weights credited by the best improvement rather than acceptance.
- Machta, J. (2010). Population annealing with weighted averages. *Physical Review E* 82. Annealing
  with cloning; both halves lost here separately.

Under "Tuning and measuring":

- Birattari, M., Stützle, T., Paquete, L. & Varrentrapp, K. (2002). A racing algorithm for configuring
  metaheuristics. *GECCO 2002*. F-race: dropping settings by a Friedman test over instances.
- Campelo, F. & Takahashi, F. (2019). Sample size estimation for power and accuracy in the experimental
  comparison of algorithms. *Journal of Heuristics* 25(2). How many builds and seeds an effect needs.
- Benavoli, A., Corani, G., Demšar, J. & Zaffalon, M. (2017). Time for a change: a tutorial for comparing
  multiple classifiers through Bayesian analysis. *JMLR* 18(77). The Bayesian signed-rank test with a
  region of practical equivalence: "no effect" as a result.
