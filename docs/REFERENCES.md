# References

Papers and specifications behind Manchego, each with what it is useful for here. What was tried is
in [EXPERIMENTS.md](EXPERIMENTS.md), what is left in [FUTURE.md](FUTURE.md).

## Earlier packers

- Sariola, V. (2022). [Pakettic](https://github.com/vsariola/pakettic). A packer for TIC-80 carts
  that searches for the code layout Zopfli compresses best: shuffled statements, alternatives,
  renamed variables, DLAS. The model for Manchego's search and its annotations.
- Ylilammi, J. (2025). The packer of [INCENDIUM](https://github.com/Bercon/incendium), based on
  Pakettic: Brotli instead of Zopfli, annotated rows of WGSL and JavaScript reordered and
  alternatives chosen, and the self-serving PowerShell `.cmd`. Manchego grew out of it.

## The search

- Kirkpatrick, S., Gelatt, C. D. & Vecchi, M. P. (1983). Optimization by simulated annealing.
  *Science* 220. The acceptance rule of the default search's walks, and of the final coding.
- Namazi, M., Sanderson, C., Newton, M. A. H. & Sattar, A. (2018). Diversified late acceptance
  search. *AI 2018*. arXiv:1806.09328. The acceptance rule of the walks at Brotli's cost.
- Burke, E. K. & Bykov, Y. (2017). The late acceptance hill-climbing heuristic. *European Journal
  of Operational Research* 258(1). The rule DLAS extends.
- Hoos, H. H. & Stützle, T. (2004). *Stochastic Local Search: Foundations and Applications*.
  Morgan Kaufmann. Run-time distributions: why independent walks pay on a rugged landscape.
- Luby, M., Sinclair, A. & Zuckerman, D. (1993). Optimal speedup of Las Vegas algorithms.
  *Information Processing Letters* 47. Restart schedules.

## The landscape

- Weinberger, E. (1990). Correlated and uncorrelated fitness landscapes and how to tell the
  difference. *Biological Cybernetics* 63. Autocorrelation length, measured along random walks.
- Jones, T. & Forrest, S. (1995). Fitness distance correlation as a measure of problem difficulty
  for genetic algorithms. *ICGA 1995*. Whether good states lie near the best.
- Boese, K. D., Kahng, A. B. & Muddu, S. (1994). A new adaptive multi-start technique for
  combinatorial global optimizations. *Operations Research Letters* 16(2). The big valley.
- Reidys, C. M. & Stadler, P. F. (2002). Combinatorial landscapes. *SIAM Review* 44(1). Neutral
  networks: the many moves that leave the size unchanged.

## Linkage, recombination and large neighbourhoods

- Whitley, D., Chicano, F. & Goldman, B. W. (2016). Gray box optimization for Mk Landscapes.
  *Evolutionary Computation* 24(3). Using the cost's known structure, here Brotli's copies.
- Tinós, R., Whitley, D. & Chicano, F. (2015). Partition crossover for pseudo-Boolean
  optimization. *FOGA 2015*. Recombining two states part by independent part.
- Thierens, D. (2010). The linkage tree genetic algorithm. *PPSN XI*.
- Thierens, D. & Bosman, P. A. N. (2011). Optimal mixing evolutionary algorithms. *GECCO 2011*.
  GOMEA: moving linked groups of variables together.
- Bosman, P. A. N., Luong, N. H. & Thierens, D. (2016). Expanding from discrete Cartesian to
  permutation gene-pool optimal mixing evolutionary algorithms. *GECCO 2016*. Orders as well as
  values.
- Goldman, B. W. & Punch, W. F. (2014). Parameter-less population pyramid. *GECCO 2014*.
- Shaw, P. (1998). Using constraint programming and local search methods to solve vehicle routing
  problems. *CP 1998*. Large neighbourhood search: every option of a small group tried at once.
- Ropke, S. & Pisinger, D. (2006). An adaptive large neighborhood search heuristic for the pickup
  and delivery problem with time windows. *Transportation Science* 40(4).

## Methods tried and dropped

- Earl, D. J. & Deem, M. W. (2005). Parallel tempering: theory, applications, and new
  perspectives. *Physical Chemistry Chemical Physics* 7.
- Lourenço, H. R., Martin, O. C. & Stützle, T. (2003). Iterated local search. In *Handbook of
  Metaheuristics*. Kicks.
- Glover, F., Laguna, M. & Martí, R. (2000). Fundamentals of scatter search and path relinking.
  *Control and Cybernetics* 29(3).
- Mouret, J.-B. & Clune, J. (2015). Illuminating search spaces by mapping elites.
  arXiv:1504.04909. Keeping good states that differ.

## Tuning and measuring

- López-Ibáñez, M., Dubois-Lacoste, J., Pérez Cáceres, L., Birattari, M. & Stützle, T. (2016).
  The irace package: iterated racing for automatic algorithm configuration. *Operations Research
  Perspectives* 3. Racing settings over seeds.
- Hansen, N., Auger, A., Ros, R., Mersmann, O., Tušar, T. & Brockhoff, D. (2021). COCO: a
  platform for comparing continuous optimizers in a black-box setting. *Optimization Methods and
  Software* 36(1). Expected running time to a target, as `tools/search_bench.py` reports it.

## Related optimisers

- Schkufza, E., Sharma, R. & Aiken, A. (2013). Stochastic superoptimization. *ASPLOS 2013*. MCMC
  search over programs for the shortest equivalent.

## Compression and the page

- Alakuijala, J. & Szabadka, Z. (2016). Brotli compressed data format. RFC 7932. The stream, its
  metadata blocks and the built-in dictionary.
- Alakuijala, J. & Vandevenne, L. (2013). Data compression using Zopfli. Google. The shortest-path
  parse the encoder's Zopfli passes run.
- WHATWG. MIME Sniffing Standard, "Identifying a resource with an unknown MIME type". The tags a
  page may start with.
- Muhmac / Speckdrumm. [Felid](https://demozoo.org/graphics/342293/). The first self-serving
  PowerShell + Brotli `.cmd` ([BOOTSTRAP.md](BOOTSTRAP.md)).
- Kang, S. (lifthrasiir). [WOFF2 bootstrap](https://gist.github.com/lifthrasiir/1c7f9c5a421ad39c1af19a9c4f060743).
  The command line hidden in a Brotli metadata block ([BOOTSTRAP.md](BOOTSTRAP.md)).

## Literature and packers reviewed in December 2026

A review read the literature and the other packers against what our experiments had found. Its
reports, each with its sources (which were read in full and which only from the abstract or the
code) and the experiments it proposed, whose results are in [EXPERIMENTS.md](EXPERIMENTS.md):

| Report | What it covers |
|---|---|
| [packers_native.md](review/packers_native.md) | Crinkler, Shrinkler, upkr, oneKpaq, kkrunchy, ZX0/salvador, LZSA/apultra, Exomizer |
| [packers_web.md](review/packers_web.md) | Pakettic, Shader Minifier, Roadroller, shrinko8, Terser/UglifyJS, Closure, RegPack, bootstraps |
| [lit_search.md](review/lit_search.md) | Iterated local search, VNS, memetic algorithms, the late-acceptance family, funnels; our landscape measured from the checkpoints |
| [lit_allocation.md](review/lit_allocation.md) | Effort across runs, adaptive operators, gray-box linkage, statistics for comparing optimisers |
| [lit_compression.md](review/lit_compression.md) | Brotli, optimal parsing, block splitting, incremental costing, cheap estimates |
| [lit_ordering.md](review/lit_ordering.md) | Reordering data for compression |
| [lit_rewriting.md](review/lit_rewriting.md) | E-graphs, superoptimisation, size-aware rewriting, a catalogue of GLSL and WGSL rewrites |

The sources most useful here:

Packers:

- Stubbe, R. L. H. (Mentor) & Christensen, A. S. (Blueberry). [Crinkler](https://github.com/runestubbe/Crinkler).
  Its section reordering costs every try with the models held fixed and an ideal hash table, and
  refits them afterwards: the model for a Zopfli cost model fixed per walk segment.
- Christensen, A. S. (Blueberry). [Shrinkler](https://github.com/askeksa/Shrinkler), and Lind, M.
  [Exomizer](https://bitbucket.org/magli143/exomizer/wiki). Parse iterations that keep the best and
  damp the cost updates, which Brotli's Zopfli passes don't.
- exoticorn. [upkr](https://github.com/exoticorn/upkr). A parse whose costs are the coder's own
  adaptive model; Brotli's parse costs literals with order 0.
- Saukas, E. [ZX0](https://github.com/einar-saukas/ZX0), and Marty, E. [salvador](https://github.com/emmanuel-marty/salvador).
  An exact optimal parse and a fast one within 0.02% of it: a more exhaustive parse adds little.
- Le Brun, L. et al. [Shader Minifier](https://github.com/laurentlb/Shader_Minifier). A name
  alphabet ordered by character frequency, each name chosen by an n-gram model of its uses, and the
  scene's catalogue of GLSL rewrites.
- thisismypassport. [shrinko8](https://github.com/thisismypassport/shrinko8). A minifier for
  compressed size: lower-case names only, in order of character frequency.
- Terser. [`lib/scope.js`](https://github.com/terser/terser/blob/master/lib/scope.js) (base54).
  Mangled names from an alphabet sorted by the output's character frequency.

Search and allocation:

- Lourenço, H. R., Martin, O. C. & Stützle, T. (2019). Iterated local search: framework and
  applications. In *Handbook of Metaheuristics*, 3rd ed. What the mid-walk polishes made of our
  walks: acceptance between local optima and perturbation strength.
- Thomson, S. L. & Ochoa, G. (2022). On funnel depths and acceptance criteria in stochastic local
  search. *GECCO 2022*. Better-or-equal acceptance wins on deep funnels.
- Hansen, P. & Mladenović, N. (2003). A tutorial on variable neighborhood search. Les Cahiers du
  GERAD G-2003-46. Neighbourhoods in order (quick, then wide polish), skewed VNS, valley profiles.
- Ochoa, G., Vérel, S., Daolio, F. & Tomassini, M. (2014). Local optima networks: a new model of
  combinatorial fitness landscapes. arXiv:1402.2959. The landscape study of our checkpoints.
- Bentley, J. L. (1992). Fast algorithms for geometric traveling salesman problems. *ORSA Journal on
  Computing* 4(4). Don't-look bits, for a faster mid-walk polish.
- Jamieson, K. & Talwalkar, A. (2016). Non-stochastic best arm identification and hyperparameter
  optimization. *AISTATS 2016*. Successive halving of the walks.
- Cicirello, V. A. & Smith, S. F. (2005). The max k-armed bandit. *AAAI 2005*. Allocating trials
  for the single best result, our objective.
- Turkeš, R., Sörensen, K. & Hvattum, L. M. (2021). Meta-analysis of metaheuristics: quantifying
  the effect of adaptiveness in adaptive large neighborhood search. *EJOR* 292(2). The adaptive
  layer is worth about 0.14%: why adaptive move weights aren't pursued.
- Campelo, F. & Takahashi, F. (2019). Sample size estimation for power and accuracy in the
  experimental comparison of algorithms. *Journal of Heuristics* 25(2). How many builds an effect
  needs.
- Benavoli, A., Corani, G., Demšar, J. & Zaffalon, M. (2017). Time for a change: a tutorial for
  comparing multiple classifiers through Bayesian analysis. *JMLR* 18(77). "No effect" as a result.

Compression:

- Alakuijala, J. et al. (2019). Brotli: a general-purpose data compressor. *ACM TOIS* 37(1).
  doi:10.1145/3231935. The encoder's design (read from its abstract only).
- Ferragina, P., Nitto, I. & Venturini, R. (2013). On the bit-complexity of Lempel-Ziv
  compression. *SIAM Journal on Computing* 42(4). Bit-optimal parsing, what each Zopfli pass does.
- Bloom, C. (2015). [LZA new optimal parse](https://cbloomrants.blogspot.com/2015/01/01-23-15-lza-new-optimal-parse.html).
  Several arrivals per position, the parse change worth a probe for Brotli's distance cache.
- Boneh, I., Golan, S. & Kraus, M. (2026). The complexity of dynamic LZ77 is Θ̃(n^(2/3)).
  *SODA 2026*. arXiv:2502.12000. Why a one-move edit can't be re-costed exactly and cheaply.

Ordering and spellings:

- Lemire, D., Kaser, O. & Gutarra, E. (2012). Reordering rows for better compression: beyond the
  lexicographic order. *ACM TODS* 37(3). arXiv:1207.2189. One shared sort key is a strong baseline:
  why the consistent start sorts by one rule.
- Hoag, E., Lee, K., Mestre, J. & Pupyrev, S. (2023). Optimizing function layout for mobile
  applications. arXiv:2211.09285. Function order for compressed size (lld `--bp-compression-sort`).
- Willsey, M. et al. (2021). egg: fast and extensible equality saturation. *POPL 2021*.
  arXiv:2004.03082. Extraction assumes a cost per node; ours is the whole page's size.
- Chen, C. et al. (2025). E-morphic: scalable equality saturation for structural exploration in
  logic synthesis. *DAC 2025*. arXiv:2504.11574. Annealing over each e-class's choice, costed on the
  whole circuit: our hidden choices and walks.
- Cao, D. et al. (2023). babble: learning better abstractions with e-graphs and anti-unification.
  *POPL 2023*. arXiv:2212.04596. Rewrites that make code alike: generated alternatives only where
  they repeat existing text.
