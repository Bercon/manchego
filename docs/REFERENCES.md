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

- Namazi, M., Sanderson, C., Newton, M. A. H. & Sattar, A. (2018). Diversified late acceptance
  search. *AI 2018*. arXiv:1806.09328. The acceptance rule of every walk.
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

- Kirkpatrick, S., Gelatt, C. D. & Vecchi, M. P. (1983). Optimization by simulated annealing.
  *Science* 220.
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
