# Literature review: the search (A3, and the funnels of A8)

What the literature on iterated local search, VNS, memetic algorithms, the late-acceptance family,
funnels and local optima networks, neutrality, tabu search and expensive black-box search says
about the walks and their polishes. Part A3 of [REVIEW_PLAN.md](../REVIEW_PLAN.md). Research only:
nothing here was measured. December 2026.

Which sources were read in full and which only from the abstract is said with each one.

## 1. Summary

- Our walks already are iterated local search: the quick polish is the local search, a quarter of
  DLAS is the perturbation, and the next quarter starts from the polished best ("Better"
  acceptance). A walk resumed from polished states beat one polished only at the end by 52 bytes:
  in memetic terms, Lamarckian beat Baldwinian.
- Our DLAS can never accept a state above the cost it started from: its ceiling only falls
  (`Rule` in `src/search/optimizer.rs`). So after a polish the walk is held at or below the
  polished cost, and "accept a polished state only if better" is already true. The open
  acceptance question is the opposite one: whether a small slack above the polished cost helps.
- ILS (Lourenço et al.), QAP funnel studies (Thomson & Ochoa 2022; Ochoa & Herrmann 2018) and
  memetic theory (Sudholt) agree that the best polish frequency, perturbation size and
  acceptance depend on the problem; there is no default to copy. They have to be measured.
- What they predict for us: more polishes pay until a polish mostly finds nothing; "Better"
  acceptance suits deep funnels, an annealing-like slack suits shallow ones; big perturbations
  pay only where funnels merge under them, which our kicks and two-move candidates say they don't.
- The cheapest new evidence is a diagnostic from the checkpoints we have (distances between
  states, read from the JSON with no compression). Then: polishes every eighth, a slack after
  the polish, polishing on stagnation, and a "mildest ascent" step out of the final local optimum.
- Bayesian and surrogate optimisation over permutations do not fit: they are built for budgets of
  hundreds of evaluations of seconds or hours each; we make millions of millisecond ones.

## 2. Sources

Each: citation and link; the mechanism; the evidence; what it implies for Manchego; status.
"Read" means the full text was read; "abstract" means only the abstract or a secondary
description, so the claim is the authors' own summary.

### Iterated local search

**Lourenço, H. R., Martin, O. C. & Stützle, T. (2002/2003). Iterated local search.** *Handbook of
Metaheuristics*. Preprint [arXiv:math/0102188](https://arxiv.org/abs/math/0102188); revised
edition 2019, [doi:10.1007/978-3-319-91086-4_5](https://doi.org/10.1007/978-3-319-91086-4_5).
Read (2001 preprint).

- Mechanism: local search, then repeat: perturb, local search, accept or not. Acceptance
  criteria: *Better* (continue from the new local optimum only if it is better), *RW* (always
  continue from the new one), *LSMC* (accept worse with probability exp(−Δ/T)), *Restart* (start
  afresh after a time without improvement).
- Evidence: on the TSP, Better beat RW, which beat random restart, by a wide margin on large
  instances (rl5915: 0.66% against 2.13% and 6.90% above the optimum). On the QAP the best
  perturbation size depended on the instance (from 3 items to 75% of them); with Better and too
  small a perturbation ILS lost to random restart, but RW or Restart with the same perturbation
  beat it. On the flow shop, a constant-temperature LSMC beat Better, with perturbations of only a
  few swaps. Rules of thumb: a perturbation must not be undone by the local search; "large
  perturbations are only useful if they can be accepted"; when diversification is needed, prefer
  many small accepted perturbations to one large one; the local search should be as strong as
  possible unless it costs disproportionately more; a stronger local search can be replaced by a
  faster one run more often (TSP: ILS ran 2–260 times as many local searches as random restart in
  the same time, because a small perturbation needs a short local search).
- For Manchego: our perturbation is a quarter of DLAS (5k steps at 20k), far bigger than the
  few-move perturbations that won on the TSP and flow shop, but it also searches. The chapter's
  speed argument (a local search after a small change is short) is why more, cheaper polishes
  might pay. Kicks were the "perturbation from the best" arm without a polish after them.
- Status: mid-walk polish done (−192, EXPERIMENTS.md "A mid-walk polish every quarter"). Kicks,
  restarts and strains tried and failed (EXPERIMENTS.md "Kicks", "Restarts and strains", and on
  mature walks). LSMC-like acceptance *between polishes* is new (experiment E3).

**Stützle, T. (2006). Iterated local search for the quadratic assignment problem.** *European
Journal of Operational Research* 174(3), 1519–1539.
[doi:10.1016/j.ejor.2005.01.066](https://doi.org/10.1016/j.ejor.2005.01.066). Abstract only.

- Mechanism and evidence (abstract): acceptance that allows moves to worse local optima, and
  population-based ILS, against stagnation on the QAP. The numbers above (from the handbook
  chapter) are from this line of work.
- For Manchego: the QAP is the closest classic problem to our orders (permutations whose cost
  depends on pairs of positions), and it is where "Better" lost most clearly.
- Status: new (E3).

**Thomson, S. L. & Ochoa, G. (2022). On funnel depths and acceptance criteria in stochastic local
search.** *GECCO 2022*. [doi:10.1145/3512290.3528831](https://doi.org/10.1145/3512290.3528831),
[PDF](https://storre.stir.ac.uk/bitstream/1893/34399/1/gecco%202022%20paper.pdf). Read.

- Mechanism: compressed monotonic local optima networks (CMLONs) of QAPLIB instances; funnel
  depth; ILS with better-or-equal, annealing-like and restart acceptance.
- Evidence: better-or-equal and annealing both beat restart (16 times the success rate on deep
  funnels, 2.3 times on shallow ones). Better-or-equal was best when the optimal funnel was deep;
  annealing-like acceptance was best when it was shallow. Funnel depth explained up to 96% of the
  variance in ILS run time.
- For Manchego: whether a slack above the polished cost helps depends on whether our funnels are
  deep (many improving polishes in a row) or shallow. Our data can tell: count, per walk, how
  many quarters end below the previous polished cost. Restarts lost here too, as for us.
- Status: restarts tried and failed (EXPERIMENTS.md "Restarts and strains"); the depth
  diagnostic is new (E1); annealing-like acceptance between polishes is new (E3). Simulated
  annealing *as the walk's rule* lost to DLAS (EXPERIMENTS.md), which is a different thing.

**Ochoa, G. & Herrmann, S. (2018). Perturbation strength and the global structure of QAP fitness
landscapes.** *PPSN XV*, LNCS 11102, 245–256.
[doi:10.1007/978-3-319-99259-4_20](https://doi.org/10.1007/978-3-319-99259-4_20),
[PDF](https://storre.stir.ac.uk/bitstream/1893/27951/1/perturbation-strength-global.pdf). Read
(conclusions).

- Evidence: on the QAP, perturbations of about 50% (sometimes 75%) of the solution worked best.
  With small perturbations the landscape seen by ILS has many funnels; as the perturbation grows,
  suboptimal funnels disappear and the optimal one grows. Uniform random instances keep many
  small funnels that do not merge at any strength.
- For Manchego: "multi-funnel" is a property of the landscape *and the perturbation*. Our kicks
  and two-move candidates are the stronger perturbations, and they lost: either our funnels are
  of the kind that don't merge, or the walk can't afford the polish a big perturbation needs.
  A valley profile (E6) separates the two.
- Status: bigger steps tried and failed (EXPERIMENTS.md "Kicks", "Two moves in a candidate");
  the profile is new.

**McMenemy, P., Veerapen, N. & Ochoa, G. (2018). How perturbation strength shapes the global
structure of TSP fitness landscapes.** *EvoCOP 2018*, LNCS 10782.
[doi:10.1007/978-3-319-77449-7_3](https://doi.org/10.1007/978-3-319-77449-7_3),
[PDF](https://www.storre.stir.ac.uk/bitstream/1893/26546/1/evocop2018perturbationstrength.pdf).
Abstract only.

- Evidence (abstract): for Chained-LK the effect of perturbation strength on the funnel structure
  differs by instance class; funnel measures predict success better than the number of local
  optima.
- Status: background for E1 and E6.

**Ruiz, R. & Stützle, T. (2007). A simple and effective iterated greedy algorithm for the
permutation flowshop scheduling problem.** *European Journal of Operational Research* 177(3),
2033–2049. [doi:10.1016/j.ejor.2005.12.009](https://doi.org/10.1016/j.ejor.2005.12.009).
Abstract and secondary descriptions only.

- Mechanism: remove d jobs and reinsert them greedily, local search, accept with a constant
  temperature. A strong permutation method with a small, structured perturbation (destroy and
  rebuild a few items optimally) rather than random moves.
- For Manchego: the "destroy and rebuild" is our open "large neighbourhood search on linked
  groups" (FUTURE.md): take a few related parts and try all their options exhaustively.
- Status: new as a perturbation; already listed in FUTURE.md as LNS.

### Variable neighbourhood search

**Hansen, P. & Mladenović, N. (2003). A tutorial on variable neighborhood search.** Les Cahiers du
GERAD G-2003-46. [PDF](https://www.gerad.ca/papers/G-2003-46.pdf). Read. Also Mladenović, N. &
Hansen, P. (1997), Variable neighborhood search, *Computers & Operations Research* 24(11)
[doi:10.1016/S0305-0548(97)00031-2](https://doi.org/10.1016/S0305-0548(97)00031-2); Hansen, P.,
Mladenović, N., Todosijević, R. & Hanafi, S. (2017), Variable neighborhood search: basics and
variants, *EURO Journal on Computational Optimization* 5(3)
[doi:10.1007/s13675-016-0075-x](https://doi.org/10.1007/s13675-016-0075-x) (abstract only).

- Mechanism: VND descends with neighbourhoods N1, N2, … in order, going back to N1 after every
  improvement; the usual order is by cost of the neighbourhood. Basic VNS shakes in N_k and
  descends; if the result is better it recentres and goes back to k = 1, otherwise k + 1. General
  VNS uses VND as its descent. *Skewed VNS* recentres on a worse solution if it is far away:
  accept x″ when f(x″) − α·ρ(x, x″) < f(x), ρ a distance, α chosen "as a fraction of the average
  slope" of cost against distance from short multistart runs. *Valley profiles*: from a local
  optimum, draw points at increasing distance, descend once from each, and plot the probability of
  returning to the same optimum, reaching a worse one, or a better one.
- Evidence: on weighted MAX-SAT, skewed VNS with shaking restricted to "mildest ascent"
  directions found the best solution on 23 of 25 instances, against 6 for basic VNS and 4 for VNS
  with the restricted shaking alone.
- For Manchego: our quick polish then wide polish is VND with two neighbourhoods, and the
  consistent start a third (group moves), run once. VND says to use the bigger neighbourhood inside
  the search, not only at the end: the wide polish part way (E7). Valley profiles are the cheap
  way to choose a perturbation size (E6). The mildest-ascent result suggests a way out of the
  final wide-polished optimum, where no single, pair or relocation move improves: take the
  least-worsening moves the last round already costed, and descend from each (E5). Skewed VNS
  needs a distance; our checkpoints give one (E1).
- Status: wide polish at the end done (EXPERIMENTS.md "The wide polish against equal-time extra
  steps"); wide polish part way untested (FUTURE.md "More mid-walk polishes"); mildest ascent and
  skewed acceptance new.

**Battiti, R. & Tecchiolli, G. (1994). The reactive tabu search.** *ORSA Journal on Computing*
6(2), 126–140. [doi:10.1287/ijoc.6.2.126](https://doi.org/10.1287/ijoc.6.2.126). Not read; cited
by the ILS chapter as adaptive perturbation (perturbation strength raised when the search
revisits states, lowered when it doesn't).

- For Manchego: an adaptive rule for the polish frequency or the slack, keyed to "the polish
  found nothing" (lengthen the quarter) and "the polish improved" (shorten it).
- Status: adaptive move weights lost (EXPERIMENTS.md), which is a different adaptation; adaptive
  polish frequency is new (part of E4).

### Memetic algorithms

**Sudholt, D. (2009). The impact of parametrization in memetic evolutionary algorithms.**
*Theoretical Computer Science* 410(26), 2511–2528.
[doi:10.1016/j.tcs.2009.03.003](https://doi.org/10.1016/j.tcs.2009.03.003). Survey chapter:
Sudholt, D. (2012), Parametrization and balancing local and global search, in *Handbook of
Memetic Algorithms*, [arXiv:1109.6441](https://arxiv.org/abs/1109.6441). Chapter read.

- Mechanism: local search frequency (every τ generations) and depth (at most δ improving steps).
- Evidence: proofs that for almost any fixed frequency or depth there are functions where a
  factor of 2 in the frequency, or a few steps in the depth, turns polynomial time into
  exponential. The chapter's survey: Hart (1994) found infrequent local search best with large
  populations; Ishibuchi et al. found the best neighbours-per-step k and local search probability
  p strongly negatively correlated, with k·p best between 1 and 10; frequency and depth must be
  set together.
- For Manchego: no default can be taken from the literature; "more polishes" has to be measured,
  and depth (a full polish to a local optimum, or one round) together with frequency.
- Status: four polishes kept; more parts and a shallower polish more often are new (E2).

**Ishibuchi, H., Yoshida, T. & Murata, T. (2003). Balance between genetic search and local search
in memetic algorithms for multiobjective permutation flowshop scheduling.** *IEEE Transactions on
Evolutionary Computation* 7(2), 204–223.
[doi:10.1109/TEVC.2003.810752](https://doi.org/10.1109/TEVC.2003.810752). Abstract and Sudholt's
summary only.

- Evidence: local search only from good individuals, a limited number of neighbours per step;
  performance depends on the balance, best with the product of neighbours examined and local
  search probability in a band.
- For Manchego: "polish only the good walks" is the wide polish's choice of three walks (kept);
  the k·p band supports trying shallower but more frequent polishes.
- Status: three-walk wide polish done; rest new (E2).

**Krasnogor, N. & Smith, J. (2005). A tutorial for competent memetic algorithms: model, taxonomy,
and design issues.** *IEEE Transactions on Evolutionary Computation* 9(5), 474–488.
[doi:10.1109/TEVC.2005.850260](https://doi.org/10.1109/TEVC.2005.850260). Abstract only.

- For Manchego: taxonomy and design checklist; nothing specific beyond Sudholt's survey.
- Status: reference only.

**Whitley, D., Gordon, V. S. & Mathias, K. (1994). Lamarckian evolution, the Baldwin effect and
function optimization.** *PPSN III*, LNCS 866, 6–15.
[doi:10.1007/3-540-58484-6_245](https://doi.org/10.1007/3-540-58484-6_245). Abstract only.

- Evidence (abstract): there are functions where Lamarckian search (continue from the improved
  state) converges to the same local optimum as no learning, while Baldwinian search (use the
  improved cost, keep the unimproved state) finds the global one; Lamarckian is faster.
- For Manchego: "walks resumed from polished states" (−52 against resuming the unpolished walks
  and polishing at the end) is our Lamarckian-against-Baldwinian test, and Lamarckian won. A
  Baldwinian walk would choose its next state by the polished cost of candidates, which costs a
  polish per candidate: out of reach.
- Status: done (EXPERIMENTS.md "Walks resumed from polished states").

### The late-acceptance family

**Namazi, M., Sanderson, C., Newton, M. A. H. & Sattar, A. (2018). Diversified late acceptance
search.** *AI 2018*. [arXiv:1806.09328](https://arxiv.org/abs/1806.09328). Read in part; already
cited.

- Mechanism: accept a candidate equal to the current cost or below the maximum of a short
  history of current costs; a history entry is raised only to the cost of an accepted state.
  Compared with LAHC and SCHC on TSP and QAP.
- A property worth writing down (from the paper's rule and our `Rule`): the maximum of the history
  never increases, so the walk never goes above the cost it started from, and the ceiling falls
  as the walk improves. DLAS is a falling-ceiling rule (like the great deluge) with a band of the
  last few current costs. After each mid-walk polish the history is fresh at the polished cost, so
  the next quarter can go no higher than the polished state. Our ILS acceptance is therefore
  "Better" by construction, and the walk can only leave a basin through neutral or improving
  paths.
- For Manchego: the only escape mechanism between polishes is neutrality and the moves outside
  the quick polish's neighbourhood (orders and names). A slack (history started a few bits above
  the polished cost) is the gentle form of LSMC acceptance (E3). Longer histories make the
  ceiling fall more slowly and lost (EXPERIMENTS.md), which is a different change.
- Status: in use.

**Burke, E. K. & Bykov, Y. (2017). The late acceptance hill-climbing heuristic.** *European
Journal of Operational Research* 258(1). Already cited. **Bykov, Y. & Petrovic, S. (2016). A step
counting hill climbing algorithm applied to university examination timetabling.** *Journal of
Scheduling* 19(4), 479–492.
[doi:10.1007/s10951-016-0469-x](https://doi.org/10.1007/s10951-016-0469-x) (open access). Abstract
only.

- Mechanism: SCHC keeps the current cost as the threshold for a fixed number of steps, then
  resets it. Evidence (abstract): best on most timetabling benchmarks against LAHC, SA and great
  deluge; its convergence time scales with its parameter, like LAHC's.
- For Manchego: DLAS beat LAHC and SCHC in Namazi et al. and LAHC lost here; SCHC is not expected
  to win. Its "threshold held for N steps" is, though, a natural form for the slack after a polish.
- Status: LAHC tried and failed (EXPERIMENTS.md); SCHC not worth a run alone.

**Dueck, G. & Scheuer, T. (1990). Threshold accepting.** *Journal of Computational Physics* 90(1),
161–175. [doi:10.1016/0021-9991(90)90201-B](https://doi.org/10.1016/0021-9991(90)90201-B).
**Dueck, G. (1993). New optimization heuristics: the great deluge algorithm and the
record-to-record travel.** *Journal of Computational Physics* 104(1), 86–92.
[doi:10.1006/jcph.1993.1010](https://doi.org/10.1006/jcph.1993.1010). Abstracts only.

- Mechanism: accept anything within a threshold (TA), anything below a falling water level
  (great deluge), anything within D of the best so far (record-to-record travel).
- For Manchego: record-to-record travel with D measured from the *polished* best is exactly the
  slack in E3; it differs from our failed annealing in that the band is anchored to the record and
  doesn't drift.
- Status: new (E3).

No study was found that combines a late-acceptance rule with a periodic full local search in the
way our walks do. The nearest are ILS with LSMC acceptance and the "ILS with short annealing as
the local search" mentioned in the ILS chapter.

### Funnels and local optima networks

**Doye, J. P. K., Miller, M. A. & Wales, D. J. (1999). The double-funnel energy landscape of the
38-atom Lennard-Jones cluster.** *Journal of Chemical Physics* 110, 6896–6906.
[arXiv:cond-mat/9808265](https://arxiv.org/abs/cond-mat/9808265). Abstract only. **Wales, D. J. &
Doye, J. P. K. (1997). Global optimization by basin-hopping and the lowest energy structures of
Lennard-Jones clusters containing up to 110 atoms.** *Journal of Physical Chemistry A* 101,
5111–5116. [arXiv:cond-mat/9803344](https://arxiv.org/abs/cond-mat/9803344). Abstract only.

- Mechanism: basin hopping is ILS on continuous landscapes (perturb, minimise, Metropolis
  acceptance). A double funnel traps it: once in the wrong funnel it stays.
- For Manchego: the origin of the word "funnel" and of the finding that a search seeded in one
  funnel stays there; independent walks are the standard answer.
- Status: independent walks are the design.

**Leary, R. H. (2000). Global optimization on funneling landscapes.** *Journal of Global
Optimization* 18, 367–383.
[doi:10.1023/A:1026500301312](https://doi.org/10.1023/A:1026500301312). Not read; secondary
sources describe its monotonic basin hopping (accept only improvements, i.e. ILS with Better) as
very effective on single-funnel landscapes and weak where there are several funnel bottoms.

- For Manchego: our walks are monotonic basin hoppers in this sense; within a funnel that is
  right, across funnels it needs many independent starts.
- Status: done in effect.

**Grosso, A., Locatelli, M. & Schoen, F. (2007). A population-based approach for hard global
optimization problems based on dissimilarity measures.** *Mathematical Programming* 110(2),
373–404. [doi:10.1007/s10107-006-0006-3](https://doi.org/10.1007/s10107-006-0006-3),
[preprint](https://optimization-online.org/2005/02/1056/). Abstract only.

- Mechanism: a population of monotonic basin hoppers whose members are replaced only by a better
  child that is *dissimilar enough*, so the population keeps several funnels.
- For Manchego: our walks keep their funnels by never interacting. Pruning to the best half, elite
  archives and merging all lost; a dissimilarity rule would protect funnels, not exploit them.
- Status: related experiments failed (EXPERIMENTS.md "Pruning", "Elite archive", "Merging walks
  by heat"). Not proposed.

**Ochoa, G., Tomassini, M., Vérel, S. & Darabos, C. (2008). A study of NK landscapes' basins and
local optima networks.** *GECCO 2008*.
[doi:10.1145/1389095.1389204](https://doi.org/10.1145/1389095.1389204). **Ochoa, G., Vérel, S.,
Daolio, F. & Tomassini, M. (2014). Local optima networks: a new model of combinatorial fitness
landscapes.** In *Recent Advances in the Theory and Application of Fitness Landscapes*.
[arXiv:1402.2959](https://arxiv.org/abs/1402.2959). **Vérel, S., Daolio, F., Ochoa, G. &
Tomassini, M. (2012). Local optima networks with escape edges.** *Artificial Evolution 2011*, LNCS
7401. [doi:10.1007/978-3-642-35533-2_5](https://doi.org/10.1007/978-3-642-35533-2_5). Abstracts
only.

- Mechanism: a graph whose nodes are local optima and whose edges are transitions between them;
  "escape edges" are defined by a controlled perturbation followed by hill climbing, which is an
  ILS step, so the network can be sampled from ILS runs.
- For Manchego: our polished states are local optima of the quick polish; consecutive polished
  states of a walk are an ILS trajectory, i.e. a sampled LON with escape-like edges.
- Status: new as a diagnostic (E1).

**Ochoa, G., Vérel, S. & Tomassini, M. (2010). First-improvement vs. best-improvement local optima
networks of NK landscapes.** *PPSN XI*, LNCS 6238, 104–113.
[arXiv:1207.4455](https://arxiv.org/abs/1207.4455). Abstract only.

- Evidence (abstract): the two pivoting rules give LONs with different connectivity and basins.
- For Manchego: our polishes are first-improvement (in batches of `threads`); a different pivot
  changes which local optimum is reached, not only how fast. Not worth a test by itself.
- Status: reference only.

**Ochoa, G. & Veerapen, N. (2018). Mapping the global structure of TSP fitness landscapes.**
*Journal of Heuristics* 24(3), 265–294.
[doi:10.1007/s10732-017-9334-0](https://doi.org/10.1007/s10732-017-9334-0). **Hains, D. R.,
Whitley, L. D. & Howe, A. E. (2011). Revisiting the big valley search space structure in the
TSP.** *Journal of the Operational Research Society* 62(2), 305–312.
[doi:10.1057/jors.2010.116](https://doi.org/10.1057/jors.2010.116). Abstracts only.

- Evidence (abstracts): the TSP's "big valley" (Boese et al., already cited) holds far from the
  optimum but breaks into several funnels near it, which is why ILS reaches good tours quickly and
  then stalls; structured instances show much neutrality.
- For Manchego: the same picture as ours: the start and early walk are a big valley (the
  consistent start helps every walk), the end is several funnels. It predicts that the funnel
  structure, and so the value of independent walks, grows with maturity.
- Status: our multi-funnel finding (EXPERIMENTS.md "The landscape is multi-funnel") agrees.

**Thomson, S. L., Ochoa, G., Vérel, S. & Veerapen, N. (2020). Inferring future landscapes:
sampling the local optima level.** *Evolutionary Computation* 28(4), 621–641.
[doi:10.1162/evco_a_00271](https://doi.org/10.1162/evco_a_00271),
[PDF](https://storre.stir.ac.uk/bitstream/1893/30883/1/ecj-manuscript.pdf). Abstract only.

- Evidence (abstract): LONs *sampled* by search runs predict search performance better than fully
  enumerated ones; combining an exploitative and an exploratory sampler is recommended.
- For Manchego: sampling our LON from the walks we already run is the right method, not an
  exhaustive one.
- Status: new (E1).

**Ochoa, G., Malan, K. M. & Blum, C. (2021). Search trajectory networks: a tool for analysing and
visualising the behaviour of metaheuristics.** *Applied Soft Computing* 109, 107492.
[doi:10.1016/j.asoc.2021.107492](https://doi.org/10.1016/j.asoc.2021.107492). Abstract only.

- Mechanism: a graph of the states a run visits (not only local optima), built from run logs
  with no extra sampling; several algorithms' trajectories on one plot.
- For Manchego: our checkpoints (8 walks × 8 steps × 27 builds) are such trajectories. Whether
  walks converge, cross or stay apart is a picture from data we have.
- Status: new (E1).

**Lunacek, M., Whitley, D. & Sutton, A. (2008). The impact of global structure on search.** *PPSN
X*. [doi:10.1007/978-3-540-87700-4_50](https://doi.org/10.1007/978-3-540-87700-4_50). Not read.
Double-funnel test functions and dispersion as a funnel measure; listed for completeness.

### Neutrality and plateaus

**Frank, J., Cheeseman, P. & Stutz, J. (1997). When gravity fails: local search topology.**
*Journal of Artificial Intelligence Research* 7, 249–281.
[arXiv:cs/9712101](https://arxiv.org/abs/cs/9712101). Abstract only.

- Evidence (abstract): in random SAT, plateaus with exits ("benches") are much larger than local
  minima, and some have very few exits.
- For Manchego: a walk that drifts along ties for thousands of steps may be on a bench with few
  exits; the quick polish tests every exit of the single moves at once, which is one reason it
  helps.
- Status: background.

**Barnett, L. (2001). Netcrawling: optimal evolutionary search with neutral networks.** *CEC
2001*, 30–37. [doi:10.1109/CEC.2001.934367](https://doi.org/10.1109/CEC.2001.934367). Not read;
described by later papers as a search that always accepts an equal-cost neighbour.
**Vérel, S., Collard, P. & Clergue, M. (2004). Scuba search: when selection meets innovation.**
*CEC 2004*. [arXiv:0707.0643](https://arxiv.org/abs/0707.0643). **Marmion, M.-E., Dhaenens, C.,
Jourdan, L., Liefooghe, A. & Vérel, S. (2011). The road to VEGAS: guiding the search over neutral
networks.** *GECCO 2011*. [arXiv:1207.4626](https://arxiv.org/abs/1207.4626). Abstracts only.

- Mechanism: on a plateau, prefer neutral neighbours that have more improving neighbours
  (Scuba), or steer neutral moves towards less-visited regions (VEGAS).
- For Manchego: we accept all ties (Netcrawler's rule); accepting them less often lost
  (EXPERIMENTS.md "Fewer neutral moves"), as the netcrawler result predicts. Scuba needs the
  neighbours' costs, a polish per neutral step: too dear. Costing in bits is our way of turning
  plateaus into slopes, and it paid (−35).
- Status: tie acceptance done; guiding neutral moves not proposed.

Reidys & Stadler (2002) is already cited for neutral networks.

### Tabu search

**Taillard, É. (1991). Robust taboo search for the quadratic assignment problem.** *Parallel
Computing* 17, 443–455.
[doi:10.1016/S0167-8191(05)80147-4](https://doi.org/10.1016/S0167-8191(05)80147-4). Not read.
**Watson, J.-P., Whitley, L. D. & Howe, A. E. (2005). Linking search space structure, run-time
dynamics, and problem difficulty: a step toward demystifying tabu search.** *JAIR* 24, 221–261.
[arXiv:1109.2346](https://arxiv.org/abs/1109.2346). Abstract only.

- Mechanism: best non-tabu move each step, even if worse; recent moves forbidden. Watson et al.
  find Taillard's tabu search on job shop behaves much like a random walk over the local optima
  near the current one, recommend the shortest tenure that avoids cycling, and find the start
  barely matters.
- For Manchego: tabu search needs the whole neighbourhood costed per step: thousands of
  compressions at 0.3–10 ms each. The only place we have that table for free is the last round of
  a polish. One tabu-like step from there is the mildest-ascent move of E5; a full tabu search is
  not affordable.
- Status: new only in the E5 form.

**Bentley, J. L. (1992). Fast algorithms for geometric traveling salesman problems.** *ORSA Journal
on Computing* 4(4), 387–411. [doi:10.1287/ijoc.4.4.387](https://doi.org/10.1287/ijoc.4.4.387). Not
read; source of "don't look bits", which the ILS chapter credits with most of ILS's speed: after a
perturbation only the moves near the changed parts are re-examined.

- For Manchego: the quick polish after a quarter re-costs every single move, though the quarter
  changed only some parts and most moves don't improve. Costing first the moves that changed
  parts touch, or that were near zero last time, would find the improvements sooner; certifying
  the local optimum still needs one full round. A speed item (E8).
- Status: new.

### Search with expensive evaluations

**Baptista, R. & Poloczek, M. (2018). Bayesian optimization of combinatorial structures.** *ICML
2018*. [arXiv:1806.08838](https://arxiv.org/abs/1806.08838). **Oh, C., Tomczak, J., Gavves, E. &
Welling, M. (2019). Combinatorial Bayesian optimization using the graph Cartesian product.**
*NeurIPS 2019*. [arXiv:1902.00448](https://arxiv.org/abs/1902.00448). **Deshwal, A., Belakaria,
S., Doppa, J. R. & Kim, D. H. (2022). Bayesian optimization over permutation spaces.** *AAAI 2022*.
[arXiv:2112.01049](https://arxiv.org/abs/2112.01049). **Zaefferer, M., Stork, J., Friese, M.,
Fischbach, A., Naujoks, B. & Bartz-Beielstein, T. (2014). Efficient global optimization for
combinatorial problems.** *GECCO 2014*.
[doi:10.1145/2576768.2598282](https://doi.org/10.1145/2576768.2598282). Abstracts only.

- Mechanism: a surrogate (sparse Bayesian regression, a graph kernel, a Mallows kernel on
  permutations, Kriging with a permutation distance) chooses each next evaluation.
- For Manchego: these are made for budgets of tens to hundreds of evaluations that take seconds
  to hours; fitting the model costs more than thousands of our compressions. A surrogate that
  ranks our moves would also have to beat quality 9's 0.49–0.62 rank correlation, which already
  didn't pay under load. They do not fit.
- Status: related surrogates tried and failed (EXPERIMENTS.md "Screening candidates with quality
  9", "Several moves per compression, credited by heat"). Not proposed.

## 3. Proposed experiments, ranked by expected bytes per hour of work

Two arms of 21 builds differ by up to ~12 bytes from seed noise alone, so a result under ~20 bytes
over 27 builds needs a second measurement. "Resumed" means from the polish benchmark's 50k
checkpoints for 20k steps on three seeds and the seven 4K examples (21 builds); "fresh" means 20k
builds of the nine examples on three seeds (27 builds). Expected effects are guesses from the
measured −101 (one polish) and −192 (four), not measurements.

**E1. The landscape from the checkpoints we have (no compression).** Hours of work: 3–4. CPU:
seconds.
- Hypothesis: the walks' states tell funnel depth and whether walks still move.
- Test: a Python script over the polish benchmark's checkpoint JSON (8 walks × 8 checkpoints ×
  27 builds; each state is its difference from the start: statement orders, choices, operand
  flips, name ranks, local groups, fields, script names). Per part kind: a distance (positions
  moved in an order, differing values elsewhere). Compute (a) how far each walk moves per 25k steps
  as it matures; (b) distances between walks at each checkpoint, and whether the best walk is
  nearer the others (a big valley) or not; (c) cost against distance to the build's best (the
  fitness-distance plot Skewed VNS uses to choose α); (d) which part kinds differ between walks
  (is the funnel in the names, the orders or the choices?).
- Expected: no bytes; decides E3 (deep or shallow), E6 (how far a perturbation must go) and which
  moves an LNS should group.
- Falsifier: if walks still move far between 150k and 200k, they are not at a funnel bottom and
  "longer walks" beats any end-game change.
- Done: see "E1 results" below.

**E2. More, and shallower, mid-walk polishes.** Work: 1 hour (the constant `WALK_PARTS`, and a
round limit on the polish). CPU: two to four fresh arms.
- Hypothesis: the gain per polish falls slowly; ILS and memetic practice favour many short local
  searches when the perturbation is small.
- Test: fresh builds with 8 parts and with 16 parts against 4; then 8 parts with the polish
  limited to one round (Ishibuchi's depth × frequency trade). Report bytes and time; where time
  grows, add an arm of 4 parts at the same time (more steps).
- Expected: 8 parts −15 to −50 bytes over 27 at about +10–15% time; 16 parts less again.
- Cost: low.
- Falsifier: 8 parts within ±12 bytes of 4 parts, or the gain no bigger than the same time
  spent on steps.

**E3. A slack after the polish (record-to-record travel between local optima).** Work: 1 hour (the
DLAS history after a mid-walk polish starts at the polished cost plus δ). CPU: resumed, then
fresh.
- Hypothesis: our DLAS cannot go above the polished cost, so a walk leaves a polished basin only
  through ties. A band of δ above the record (Dueck's record-to-record travel; LSMC acceptance;
  annealing acceptance on shallow QAP funnels) lets it out without the large jumps that failed.
- Test: δ = 8, 24 and 64 bits (1, 3 and 8 bytes), resumed; the best one fresh.
- Expected: uncertain sign; ±20 bytes. Thomson & Ochoa predict a gain only if our funnels are
  shallow. E1 says they are deep in their sense (walks keep their own region from 25k to 200k
  and still improve there), which predicts "Better" is right: E3 is demoted below E5, and only
  the smallest slack (8 bits) is worth an arm.
- Falsifier: every δ within the noise or worse; then "Better" is right for us and the acceptance
  question is closed.

**E4. Polish on stagnation.** Work: 2 hours. CPU: fresh.
- Hypothesis: a fixed quarter polishes some walks too late (stuck for thousands of steps) and
  some too early. Polishing when the walk's best hasn't improved for S steps, with the quarter as
  a cap, uses polishes where they pay (reactive search's idea).
- Test: S = 1000 and 3000 at 20k, every polish counted; against 4 and 8 fixed parts at the same
  number of polishes.
- Expected: −10 to −30 over 27 if E2 shows that more polishes pay; nothing otherwise.
- Falsifier: no better than E2's best fixed count at equal time.
- Run after E2.

**E5. Mildest ascent out of the final local optimum.** Work: 3 hours. CPU: about 270 quick
polishes for the diagnostic.
- Hypothesis: the final wide-polished page is a local optimum of every neighbourhood, but a
  nearby better one is reached through its least-worsening move (skewed VNS's "mildest ascent"
  shaking, which won 23 of 25 on weighted MAX-SAT). The last polish round has already costed every
  move, so the candidates are free.
- Test: on the 27 final pages of the 200k checkpoints after the wide polish, take the 10
  least-worsening single and pair moves; apply each and run the quick polish; count how often a
  better page results and by how much. Only if it helps, build it as an end stage.
- Expected: a few bytes on the 4K intros, nothing on the 1K ones; 0–20 over 27.
- Falsifier: none of the 270 descents improves.

**E6. Valley profiles from a polished state.** Work: 2 hours. CPU: about 1000 quick polishes.
- Hypothesis: there is a perturbation size where a quick polish usually leaves the basin and
  sometimes finds a better one; if it is small, an ILS with that perturbation could replace part
  of a DLAS quarter.
- Test: from the quick-polished 50k states of the seven 4K examples (one seed), k = 1, 2, 4, 8,
  16 and 32 random moves, then the quick polish, 20 samples each; record returning, worse and
  better (Hansen & Mladenović's valley profile).
- Expected: no bytes; tells whether a random-kick ILS (not proposed, see below) is worth building.
- Falsifier: P(better) under ~2% at every k: random perturbation plus polish can't compete with
  DLAS steps.
- After E1: two walks' ends differ in about 160 items (74 in the choices, orders, flips and
  declarations alone), and a walk's best jumps about 89 items each time it improves late. A
  perturbation that reaches another funnel would be a near-restart, which lost; so E6 is only
  about escaping the current basin, with k up to 16 moves, and the perturbation should be in the
  names (where walks differ and still move) rather than the choices and orders (fixed by 25k).

**E7. The wide polish part way on long builds (general VNS).** Work: 1 hour. CPU: high (200k
builds).
- Hypothesis: VND says to use the bigger neighbourhood inside the search. At 100k the wide polish
  beat equal steps by 79 bytes; walks resumed from polished states went further than unpolished
  ones (−52).
- Test: from the 100k checkpoints, every walk's best wide-polished on its share of threads, then
  100k more steps with the quick polishes, against the quick polish at 100k; the final wide
  polish in both.
- Expected: −20 to −60 over 27 at 200k for about 10% more time.
- Falsifier: the gain at 200k smaller than the same time spent as steps.

**E8. A faster mid-walk polish (don't-look bits).** Work: 4–6 hours. CPU: fresh, timed.
- Hypothesis: after a quarter most single moves are as they were at the last polish; costing
  first the moves on parts the quarter changed, and those that were within a few bits of zero,
  finds the improvements with fewer compressions. The certifying round stays.
- Test: the same pages (the polish is deterministic, so compare the pages and the time), then
  the time saved spent on steps.
- Expected: no bytes directly; 20–40% of the mid-walk polish's time, which was 28% of a 20k
  build.
- Falsifier: the pages differ (the order of first improvements changes the optimum, as Ochoa et
  al. 2010 warn) and are worse, or the time saved is under 10%.

**E9. Polish the current state instead of the best.** Work: 15 minutes. CPU: resumed.
- Hypothesis: RW against Better acceptance. Our current state is at most a few bytes above the
  best, so the difference should be small.
- Expected: within the noise. Worth running only alongside E3, as one more arm.

Not proposed: tabu search in the polish (a full neighbourhood per step), population basin hopping
with dissimilarity (protects funnels we already keep apart), guided neutral walks (a polish per
neutral step), Bayesian or surrogate search (made for small budgets), SCHC or other LAHC variants
as the walk's rule (DLAS already beat them in its paper and LAHC lost here), and a pure ILS of
random kicks with polishes until E6 says the perturbation can be small.

Order (after E1, below): when the CPU is free, E2, then E5's diagnostic, E7 and E4; E3 (8 bits
only) with E9 as a cheap side arm; E6 only if a random-kick ILS is still of interest.

## 4. Lines for REFERENCES.md

Under "The search":

```
- Lourenço, H. R., Martin, O. C. & Stützle, T. (2019). Iterated local search: framework and
  applications. In *Handbook of Metaheuristics*, 3rd ed. Preprint of the first edition:
  arXiv:math/0102188. Acceptance between local optima (better, random walk, LSMC, restart) and
  perturbation strength: what the mid-walk polishes made of our walks.
- Thomson, S. L. & Ochoa, G. (2022). On funnel depths and acceptance criteria in stochastic local
  search. *GECCO 2022*. Better-or-equal acceptance wins on deep funnels, annealing-like on
  shallow ones, restart on neither: the slack after a polish.
- Hansen, P. & Mladenović, N. (2003). A tutorial on variable neighborhood search. Les Cahiers du
  GERAD G-2003-46. Neighbourhood descent in order (quick, then wide polish), skewed VNS, and valley
  profiles for choosing a perturbation size.
- Sudholt, D. (2009). The impact of parametrization in memetic evolutionary algorithms.
  *Theoretical Computer Science* 410(26). How often and how deep to run local search has no
  default: the polish count is measured, not taken from the literature.
- Whitley, D., Gordon, V. S. & Mathias, K. (1994). Lamarckian evolution, the Baldwin effect and
  function optimization. *PPSN III*. Continuing from the polished state or only using its cost.
- Dueck, G. (1993). New optimization heuristics: the great deluge algorithm and the
  record-to-record travel. *Journal of Computational Physics* 104(1). A band above the record.
- Bykov, Y. & Petrovic, S. (2016). A step counting hill climbing algorithm applied to university
  examination timetabling. *Journal of Scheduling* 19(4). A simpler relative of LAHC.
- Bentley, J. L. (1992). Fast algorithms for geometric traveling salesman problems. *ORSA Journal
  on Computing* 4(4). Don't-look bits: after a small change, re-examine only the moves near it.
```

Under "The landscape":

```
- Ochoa, G. & Herrmann, S. (2018). Perturbation strength and the global structure of QAP fitness
  landscapes. *PPSN XV*. Funnels depend on the perturbation; on the QAP large ones merge them.
- Ochoa, G. & Veerapen, N. (2018). Mapping the global structure of TSP fitness landscapes.
  *Journal of Heuristics* 24(3). The big valley breaks into funnels near the optimum.
- Hains, D. R., Whitley, L. D. & Howe, A. E. (2011). Revisiting the big valley search space
  structure in the TSP. *Journal of the Operational Research Society* 62(2).
- Ochoa, G., Vérel, S., Daolio, F. & Tomassini, M. (2014). Local optima networks: a new model of
  combinatorial fitness landscapes. arXiv:1402.2959. Local optima as nodes, ILS steps as edges.
- Thomson, S. L., Ochoa, G., Vérel, S. & Veerapen, N. (2020). Inferring future landscapes:
  sampling the local optima level. *Evolutionary Computation* 28(4). Networks sampled from search
  runs predict performance: ours from the checkpoints.
- Ochoa, G., Malan, K. M. & Blum, C. (2021). Search trajectory networks. *Applied Soft Computing*
  109. Walks' trajectories as one graph, from run data.
- Doye, J. P. K., Miller, M. A. & Wales, D. J. (1999). The double-funnel energy landscape of the
  38-atom Lennard-Jones cluster. *Journal of Chemical Physics* 110. Where "funnel" comes from.
- Frank, J., Cheeseman, P. & Stutz, J. (1997). When gravity fails: local search topology. *JAIR*
  7. Plateaus with few exits.
```

Under "Methods tried and dropped" (or a new "Not pursued"):

```
- Grosso, A., Locatelli, M. & Schoen, F. (2007). A population-based approach for hard global
  optimization problems based on dissimilarity measures. *Mathematical Programming* 110(2).
  Basin hoppers kept apart by distance; our walks are apart already.
- Deshwal, A., Belakaria, S., Doppa, J. R. & Kim, D. H. (2022). Bayesian optimization over
  permutation spaces. *AAAI 2022*. For budgets of hundreds of slow evaluations, not millions of
  fast ones.
- Watson, J.-P., Whitley, L. D. & Howe, A. E. (2005). Linking search space structure, run-time
  dynamics, and problem difficulty: a step toward demystifying tabu search. *JAIR* 24. Tabu
  search costs a neighbourhood per step.
```

## E1 results

Measured on the polish benchmark's checkpoints (`S:/Projects/Git/manchego/build/polish_bench/
checkpoints`, read only): 3 seeds × 9 examples × 8 checkpoints (25k to 200k steps) × 8 walks, each
a walk's *best* state as its difference from the start. No compression: distances only. Scripts
and full output: `C:\Users\jerry\AppData\Local\Temp\claude\s\470840777153\scratchpad\e1\`
(`e1.py`, `e1b.py`, `e1c.py`; `out*.txt`). Runs in 4 s.

The checkpoints are dated 14 December, before the mid-walk polish (16 December): these are plain
DLAS walks of 200k steps with the relocations and bits cost of that date, not today's walks.

**Distance.** Items that differ, per part kind: a choice's option, an operand order, a comma
body, each position of a statement run, the declarations, the module names' ranking, the fields,
the script names and the page reorder groups that differs, each local in a different name group.
A permutation's Hamming distance overcounts a relocation (one move shifts many positions), so
the numbers are comparable to each other, not a count of moves. One approximation: for a
statement run changed in one state and not the other, the start's order isn't in the checkpoint;
it is taken to be sorted by id (45 077 such comparisons, 4 476 of them sorted, then counted as a
comma difference).

**1. The walks don't converge or diverge.** The mean distance between two walks of one build is
158 items at 25k and 160 at 200k, at every checkpoint between. On the 4K intros, 74 of these are
in the structure (choices, orders, flips, declarations, page groups) and stay 74 from 25k to 200k;
the rest are names (122 at 25k, 125 at 200k). The two 1K intros are nearly settled: walks differ
in 19 (fluid_dynamics_101) and 33 (kornell_box) items and their bests no longer change after
100k.

**2. Each walk stays in its own region from 25k.** A walk's 200k state is on average 116 items
from its own 25k state and 160 from the other walks' 200k states; of the 25k states of all eight
walks, its own is the nearest in 210 of 216 walks (all 24 on six of the nine examples). On the
structure kinds alone its own 25k state is nearest in 164 of 168 (4K intros), on the names alone
in 114 of 168: the structure is fixed by 25k, the names keep moving.

**3. The walks still improve late, in rare big steps.** The best moves 99 items from 25k to 50k
and 46 from 175k to 200k, while a walk's average gain per 25k falls from 5.8 to 0.6 bytes.
Between 150k and 200k, 283 of 648 25k intervals (44%) don't improve a walk's best at all; when it
improves, its best lands on average 89 items from the previous one. The walk drifts far on ties
between improvements (the checkpoint keeps only the best, so the drift itself isn't visible).
Late movement is mostly names: locals 43%, script names 27%, module names 13%, page groups 7%,
declarations 5%; choices, statements and flips together 5%.

**4. Funnels differ mostly in the names.** At 200k, the share of the between-walk distance: locals
37%, script names 17%, statements 13%, module names 9%, declarations 7%, page groups 7%, choices
6%. As a fraction of each kind's items, two walks differ in 92% of the module ranking, 88% of the
locals, 78% of the script names, 51% of the declarations and 10% of the page groups. For the names
that is about what two unrelated random permutations give: walks share no name assignment.

**5. No big valley among the ends.** Spearman correlation of cost with distance to the build's
best at 200k: 0.32 on average over all 63 states of a build (positive on 26 of 27 builds, largely
because early states are both worse and elsewhere), 0.20 among the eight ends only (negative on 8
of 27). The best walk is the most central of the eight in 3 builds of 27 and in the central half
in 11, as by chance; cost against centrality: 0.08. Structure alone or names alone give the same
(0.22 and 0.17 over all states; 0.02 and 0.08 among ends). The ends of one build are 4 to 25 bytes
apart (worst minus best).

**What it means.**

- Deep, separate funnels: every walk keeps improving inside the region it was in at 25k, and no
  region is nearer the best than another. In Thomson & Ochoa's terms this is the deep-funnel case,
  where better-or-equal acceptance beats an annealing-like one. E3 is demoted.
- The funnels are fixed early in the structure and differ most in the names, where walks share
  nothing. Choices and orders are settled by 25k; names are still being searched at 200k and
  are where a late perturbation, an LNS or a better polish could act (for example, the wide
  polish's name pair swaps part way, E7, or an exhaustive search of a few name groups).
- Hopping to another funnel would need a jump of ~160 items, about a restart, which lost. The
  multi-start design (independent walks, best of eight) is what this landscape asks for, and
  the gains are inside funnels: more polishes (E2), polishes part way (E7), and a way out of the
  final optimum (E5).
- Because a walk's region is fixed by 25k and the ends' ranking is not predicted by distance,
  this also explains why pruning at 50k gave about one byte a build: the funnels chosen early
  are kept, but which one ends best is hardly known then.
- Not measurable here: the copy-graph components (the checkpoints hold no copy data) and the
  neutral drift between improvements (only the best is saved). A checkpoint of the walk's
  *current* state every few thousand steps would show the drift.
