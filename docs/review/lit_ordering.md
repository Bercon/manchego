# Ordering data to compress better: a literature review

What others have published on arranging data so that an LZ-family or entropy coder compresses it
better, what each used as a stand-in for compressed size, and what carries over to the orders
Manchego searches. December 2026. The experiments it proposes were run or closed in December 2026; [EXPERIMENTS.md](../EXPERIMENTS.md)
has the results. Research only: no builds were run for it.

## 1. Summary

- Every source optimises a cheap proxy for compressed size (runs, Hamming distance, shared
  k-grams, log-gaps, overlaps) because the real compressor is too expensive at millions of items.
  Our orders have 2–20 items, so the real quality-11 cost is affordable for a start, and the
  proxies' machinery (TSP codes, recursive bisection, label propagation) has nothing to offer here.
- Most of the published gain comes from bringing similar items within the compressor's window
  (gzip 32 KB). Our window (64 KB) holds the whole page, so adjacency only buys cheaper distances
  and repeated junctions. Expect a few bytes, not percent.
- Two findings carry over. A simple sort with one shared key is a strong baseline that clever
  orders rarely beat by much (Lemire et al.; Johnson et al.; CSS sorting), which our consistent
  start already is. And grouping by kind, then by similarity, is what packers do (Pugh, 7-Zip, lld).
- New and cheap: a name alphabet ordered by the page's character frequencies (Terser), which the
  search can't reach today; a frequency-first sort rule for statement runs; declarations sorted by
  one rule across shaders. Ranked experiments are in section 3.

## 2. Sources

Each entry: citation, mechanism (the proxy and the algorithm), measured result, relevance, status.
"Status" refers to [EXPERIMENTS.md](../EXPERIMENTS.md) and [FUTURE.md](../FUTURE.md).

### Why the published gains shrink at our size

Three things decide how an order changes a Brotli stream of 1–4 KB:

1. **Reach.** With a 16-bit window every earlier byte is reachable, so unlike gzip on a tar file,
   no repeat is lost by being far away. Trendafilov et al. (below) saw no gain on collections whose
   files were larger than gzip's window; the converse holds here: we are always inside it.
2. **Distance bits.** RFC 7932 codes a distance either as one of 16 short codes (the last four
   distances and small offsets of the last two) or with extra bits that grow with log2 of the
   distance. A copy 60 bytes back costs a few bits less than one 2000 bytes back; a copy at a
   recently used distance costs almost nothing. So "similar things adjacent" and "repeats at the
   same offset" (parallel structure) are worth bits per copy.
3. **Junctions.** Reordering changes only the bytes across item boundaries: which item follows
   which. A copy can run through a junction only if the same two items are adjacent, in the same
   order, elsewhere. That is the "same order everywhere" effect the consistent start exploits, and
   the two-byte literal context sees it too.

So the proxies that model a window (Gorder, Hoag et al.) or gaps (BP, LLP) don't apply directly;
the ones that model repeated adjacency (run counts, junction k-grams, overlaps) do.

### 2.1 Row and column reordering in tables

**Lemire, D., Kaser, O. & Gutarra, E. (2012). Reordering rows for better compression: beyond the
lexicographic order. *ACM TODS* 37(3).** [arXiv:1207.2189](https://arxiv.org/abs/1207.2189)
- Mechanism: proxy is RunCount, the number of runs of equal values summed over columns (a TSP under
  Hamming distance, NP-hard). Compared lexicographic sort, Gray-code orders, Frequent-Component
  (values ordered by frequency), Vortex (their new Gray-like order favouring frequent values),
  Multiple Lists (a scalable nearest-neighbour tour over several sorted copies) and classic TSP
  construction heuristics with 1-reinsertion improvement.
- Measured: against lexicographic sort, run counts 1.02–1.24× lower on synthetic tables; on real
  data compression up to 1.96× (Weather, LZO, Multiple Lists) and 3.04× (USCensus2000, RLE, Vortex),
  but Vortex made Weather worse and nothing helped SSB. Peephole improvement of the tours gained
  under 1%. Lexicographic sorting was 5–7× faster than the alternatives. For lexicographic sort,
  columns in increasing cardinality order did better.
- Relevance: the lesson is that one shared sort key is a strong baseline and the better orders are
  data-dependent and sometimes worse. Frequent-Component maps onto "the statements most functions
  share first" (shared preambles).
- Status: the shared sort is done (consistent start, −136 over 27 builds). A frequency-first rule
  is new (E2).

**Johnson, D., Krishnan, S., Chhugani, J., Kumar, S. & Venkatasubramanian, S. (2004). Compressing
large boolean matrices using reordering techniques. *VLDB 2004*, 13–23.**
[PDF](https://mail.vldb.org/archives/website/2004/protected/eProceedings/contents/pdf/RS1P1.PDF)
- Mechanism: columns as points in Hamming space; the order is a TSP tour minimising the summed
  Hamming distance between neighbours (equivalently the run count). Nearest neighbour, 2-opt and
  3-opt (Johnson–McGeoch codes) on 50-nearest-neighbour candidate lists, with instance partitioning
  and sampling to avoid N² distances.
- Measured: runs 34–58% fewer and compressed size 15–38% smaller than the identity order on three
  data sets. On these instances 3-opt was never more than 7% better than nearest neighbour and
  Lin–Kernighan added little.
- Relevance: a greedy nearest-neighbour tour gets most of the benefit; heavy TSP search isn't worth
  it. The paper also notes Buchsbaum et al. used the real compressor's pairwise gain as the TSP
  weight, which fits small instances like ours.
- Status: new as a start for page-level orders (E5), but expected small (see "reach" above).

**Buchsbaum, A. L., Fowler, G. S. & Giancarlo, R. (2003). Improving table compression with
combinatorial optimization. *JACM* 50(6). Extended abstract SODA 2002.**
[arXiv:cs/0203018](https://arxiv.org/abs/cs/0203018)
- Mechanism: partition and permute a table's columns so that compressing groups of columns
  together pays; edge weights are the actual compressor's gain from compressing two columns
  together; the permutation is a TSP tour (Zhang's branch and bound, 3-opt), then a dynamic program
  partitions the order.
- Measured: reordering adds up to 20% over partitioning alone (5% on one file, 20% on CYTOB).
- Relevance: the precedent for using the real compressor as the pairwise weight when items are
  few (under 1000 here, under 20 for us).
- Status: new (E5).

### 2.2 Code and wire formats

**Pugh, W. (1999). Compressing Java class files. *PLDI 1999*, 247–258.**
[HTML](https://www.cs.umd.edu/~pugh/java/latex2html/pack/)
- Mechanism: not reordering for similarity but restructuring: split names (package once), flatten
  attributes, write a preorder traversal with references, and split the data into separate streams
  by kind (opcodes, register numbers, constants, string lengths apart from string characters);
  repeats become move-to-front indices. Mixing lengths with characters "hurts compression", so they
  go in different streams.
- Measured: 1/2 to 1/5 of the size of the compressed jar.
- Relevance: separating kinds is not available to us, since the page has to stay valid code, except
  where the language allows any order: module-scope declarations (WGSL: any order; GLSL: declare
  before use). "All uniforms together, then constants, then functions" is the nearest analogue.
- Status: new as a sort rule by kind for declarations (E3).

**Ernst, J., Evans, W., Fraser, C. W., Lucco, S. & Proebsting, T. A. (1997). Code compression.
*PLDI 1997*, 358–365.** [doi:10.1145/258915.258947](https://doi.org/10.1145/258915.258947)
- I could not read the full text (the online PDF is a scanned image). From the abstract and the
  secondary sources: the "wire" format splits code into an operator stream and per-operator literal
  operand streams, and finds tree patterns with operands as wildcards; it is about a fifth of the
  size of SPARC code, and the interpretable BRISC format is about 30% larger than wire.
- Relevance: the same as Pugh: grouping by kind; nothing about orders of independent items.
- Status: no experiment of its own.

**Hoag, E., Lee, K., Mestre, J. & Pupyrev, S. (2023). Optimizing function layout for mobile
applications. LCTES 2023 (venue per the LLVM talk; not confirmed from the paper page).**
[arXiv:2211.09285](https://arxiv.org/abs/2211.09285); in lld as `--bp-compression-sort`
([commit](https://github.com/llvm/llvm-project/pull/125559)).
- Mechanism: each instruction is hashed (opcode and operands, pointers by their targets); a function
  is its set of hashes; each hash shared by two or more functions is a utility vertex. The order is
  found by recursive balanced bisection (Kernighan–Lin style swaps by move gain, 20 iterations,
  depth up to 16) minimising a log-gap cost over the utility vertices. Their proxy: compressed size
  follows the number of distinct k-mers per sliding window (Pearson above 0.95 at k = 8 and a
  64 KB window).
- Measured: `.text` 1.8–5.2% smaller compressed, whole apps 1.3–1.9%, against the compiler's order;
  a random order was 5–10% worse than the compiler's; the earlier greedy similarity order gave
  1.3–3.5%. Bisection takes seconds where greedy took 10–15 minutes.
- Relevance: the closest modern work (code order for LZ size), but its proxy is about the window,
  which never binds for us. The distinct-k-gram count inside a whole page changes with the order
  only at junctions, which is the part worth measuring (E4).
- Status: the k-gram idea was tried for names (a distinct k-gram count as the cost was "as good as
  clones from a lucky start, but depends on the start", EXPERIMENTS.md, Names). For orders: new (E4).

**Cromwell, R. (2009). GWT's function clusterer: ordering JavaScript functions for gzip.** Blog
posts [TSP and compression](https://timepedia.blogspot.com/2009/11/traveling-salesman-problem-and.html);
GWT [commit](https://gwt.googlesource.com/gwt/+/6b2986d76951a402ed8e8f555dbf2a93ed5be568).
- Mechanism: in obfuscated output, functions are sorted by size and then chained greedily, each next
  function the one with the smallest edit distance to the last; later an asymmetric "LZDIST" (how
  many pieces of the output so far are needed to build the next function) chosen within a 32 KB
  window.
- Measured: on GWT Showcase, gzip −9 64,401 to 61,409 bytes with the Levenshtein order (−4.6%);
  with 7-Zip deflate 61,500 to 58,536 (Levenshtein) and 57,923 (LZDIST). One application.
- Relevance: the only shipped minifier we found that reorders code for compression. The LZDIST
  idea (cost of the next item given everything before it) is the right proxy for us, and the real
  Brotli call is its exact form.
- Status: new as the start for page-level and script reorder groups (E5).

**Terser / UglifyJS name alphabet.** [terser/lib/scope.js](https://github.com/terser/terser/blob/master/lib/scope.js)
- Mechanism: before mangling, count the characters of the printed output minus the names to be
  mangled, then order the name alphabet by that frequency (letters, then digits), so short names
  use the letters the rest of the code uses most.
- Measured: no published number found.
- Relevance: Manchego's module and local names take the first free name in a fixed `a–z, A–Z`
  order (`glsl::program::short_names`); the search permutes which symbol gets which name, but never
  which letters are used. The alphabet is outside the search space, so even a small gain would not
  be found by the walks. ([packers_web.md](packers_web.md) reviews Terser itself.)
- Status: new (E1).

### 2.3 File and archive ordering, delta compression, dictionaries

**Trendafilov, D., Memon, N. & Suel, T. (2004). Compressing file collections with a TSP-based
approach. Tech. report, Polytechnic University.**
[PDF](https://research.engineering.nyu.edu/~suel/papers/hp.pdf)
- Mechanism: a directed graph whose edge weights are the gain from delta-compressing one file
  against another (exact, or estimated from shingle samples); a greedy TSP heuristic (take the best
  remaining edge unless it makes a branching or a cycle); `tar` in that order, then gzip or bzip2.
- Measured: tar+gzip ratio 5.70 to 6.94, 6.14 to 6.93, 6.46 to 7.28 and 6.39 to 6.78 on four web
  collections; no change on two whose average file (37–42 KB) exceeds gzip's 32 KB window; bzip2
  gains 1–8%.
- Relevance: shows that the gain is about reach. Inside the window, order mattered little.
- Status: new only as a page-order start (E5), expected small.

**Ouyang, Z., Memon, N., Suel, T. & Trendafilov, D. (2002). Cluster-based delta compression of a
collection of files. *WISE 2002*.** [PDF](https://research.engineering.nyu.edu/~suel/papers/cluster.pdf)
- Mechanism: optimal single-reference delta encoding of a collection is a maximum branching on the
  graph of pairwise delta gains; clustering (shingles/minhash) prunes the graph.
- Relevance: an analogue for which shader should come first as everyone's reference; at our size
  every earlier shader is a reference anyway (Brotli copies from anything before).
- Status: no experiment of its own.

**7-Zip solid archives.** [7-Zip `-m` switch](https://7-zip.opensource.jp/chm/cmdline/switches/method.htm),
[FAQ](https://7-zip.org/faq.html)
- Mechanism: in a solid archive, files sorted by extension, then by name (`-mqs`; the default before
  15.06, now off; name order is the default).
- Measured: no official number; "a better compression ratio in some cases".
- Relevance: "by kind, then by name" is the same two-key sort as Pugh's grouping; for us, a
  declaration order by kind then text (E3).

**Liao, K., Petri, M., Moffat, A. & Wirth, A. (2016). Effective construction of relative
Lempel-Ziv dictionaries. *WWW 2016*, 807–816.**
[Abstract](https://people.eng.unimelb.edu.au/ammoffat/abstracts/lpmw16www.html); zstd's
`dictBuilder/cover.c` and `fastcover.c` follow the same idea (segments scored by the summed
frequency of their k-mers, a k-mer's score zeroed once covered).
- Mechanism: dictionary construction as a covering problem: pick the segments whose k-mers are most
  frequent in the collection.
- Measured: up to 27% better than the CARE pruning method at the same construction time.
- Relevance: related work only. In a page that fits the window, the first occurrence of every
  shared string costs literals whatever the order; a "dictionary first" order changes which copy is
  the literal one, not how many there are. Brotli's static dictionary is the one dictionary we have,
  and choosing spellings that hit it is a different topic.
- Status: no experiment.

### 2.4 Graph and index ordering

**Boldi, P., Rosa, M., Santini, M. & Vigna, S. (2011). Layered label propagation: a multiresolution
coordinate-free ordering for compressing social networks. *WWW 2011*, 587–596.**
[arXiv:1011.5425](https://arxiv.org/abs/1011.5425)
- Mechanism: label propagation clusterings at several resolutions (γ values), combined into one
  order; proxy: locality and similarity of adjacency lists for the WebGraph (BV) codes, which code a
  list as gaps and copies from a recent list.
- Measured: "major" improvements over earlier orders; reorders graphs of over 600 million nodes in
  a few hours on one machine.
- Relevance: BV's "copy from one of the last few lists" resembles Brotli's last-distance codes, so
  ordering similar lists next to each other is the shared idea. The machinery is for huge graphs.
- Status: not applicable beyond the idea already in E5.

**Dhulipala, L., Kabiljo, I., Karrer, B., Ottaviano, G., Pupyrev, S. & Shalita, A. (2016).
Compressing graphs and indexes with recursive graph bisection. *KDD 2016*, 1535–1544.**
[arXiv:1602.08820](https://arxiv.org/abs/1602.08820). Reproduced by Mackenzie, J., Mallia, A.,
Petri, M., Culpepper, J. S. & Suel, T. (2019). *ECIR 2019*.
[PDF](https://research.engineering.nyu.edu/~suel/papers/bp-ecir19.pdf)
- Mechanism: proxy LogGap, the log of the gaps between consecutive neighbours in each query's list
  (the bits of delta coding; NP-hard). Recursive balanced bisection with Kernighan–Lin swaps by move
  gain, 20 iterations, depth log n − 5.
- Measured: bits per edge on BV, e.g. LiveJournal 10.73 against LLP 11.12 and minhash 15.07;
  Twitter 11.62 against minhash 14.76; inverted indexes about 15–22% smaller than the next best
  (Gov2 with BIC 23% smaller than URL order). 3 minutes to 2.5 hours on 32 cores.
- Relevance: gap coding has no counterpart in Brotli at our size; the method became the basis of
  Hoag et al.'s code order, above.
- Status: not applicable.

**Chierichetti, F., Kumar, R., Lattanzi, S., Mitzenmacher, M., Panconesi, A. & Raghavan, P.
(2009). On compressing social networks. *KDD 2009*.**
[PDF](https://www.eecs.harvard.edu/~michaelm/postscripts/kdd2009.pdf) (not read in full; from the
BP paper's description)
- Mechanism: shingle ordering: each vertex gets a minhash of its neighbour set and vertices are
  sorted by it, so similar neighbourhoods end up together.
- Relevance: "sort by a fingerprint of content" is a cheap similarity order: for statements, sort by
  the minhash of their token k-grams. Our clone detection (masked 6-token runs) already finds the
  similar pieces more precisely.
- Status: similarity by k-token runs is done for names (`opt.clone_names`, EXPERIMENTS.md, Names);
  for orders it reduces to E2/E3.

**Wei, H., Yu, J. X., Lu, C. & Lin, X. (2016). Speedup graph processing by graph ordering.
*SIGMOD 2016*.** [doi:10.1145/2882903.2915220](https://doi.org/10.1145/2882903.2915220)
(not read in full; from secondary sources)
- Mechanism: Gorder maximises the summed pairwise score (shared in-neighbours plus edges) over all
  pairs within a window of w positions; greedy, 1/(2w)-approximate; NP-hard.
- Relevance: the one formal "similar things within w positions" objective. With Brotli's four last
  distances, w is about 4 items; for cache locality, not size.
- Status: no experiment; it would be the weight of E5 if a proxy were needed.

### 2.5 Document reordering for inverted indexes

**Blandford, D. & Blelloch, G. (2002). Index compression through document reordering. *DCC 2002*,
342–351.** **Shieh, W.-Y., Chen, T.-F., Shann, J. J.-J. & Chung, C.-P. (2003). Inverted file
compression through document identifier reassignment. *Information Processing and Management*
39(1), 117–131.** **Silvestri, F. (2007). Sorting out the document identifier assignment problem.
*ECIR 2007*, 101–112.** [doi:10.1007/978-3-540-71496-5_12](https://doi.org/10.1007/978-3-540-71496-5_12)
- I read only abstracts and citing papers. Blandford & Blelloch cluster documents by similarity
  (recursive partitioning of a similarity graph); Shieh et al. use a TSP heuristic over a document
  similarity graph; Silvestri shows that simply sorting by URL gets up to 40% better compression on
  six million documents, in about 90 seconds.
- Relevance: the URL sort is the index world's version of Lemire's lesson: one natural shared key
  gets most of what clustering and TSP get. The proxy (d-gaps) doesn't exist in Brotli at our size.
- Status: supports the consistent start (done); no experiment of its own.

### 2.6 Read reordering in genomic compressors

**Hach, F., Numanagić, I., Alkan, C. & Sahinalp, S. C. (2012). SCALCE: boosting sequence
compression algorithms using locally consistent encoding. *Bioinformatics* 28(23), 3051–3057.**
[PMC3509486](https://pmc.ncbi.nlm.nih.gov/articles/PMC3509486)
**Chandak, S., Tatwawadi, K., Ochoa, I., Hernaez, M. & Weissman, T. (2019). SPRING: a
next-generation compressor for FASTQ data. *Bioinformatics* 35(15).**
[PMC6662292](https://pmc.ncbi.nlm.nih.gov/articles/PMC6662292) (HARC, its read reorderer, is
Chandak et al., *Bioinformatics* 2018.)
- Mechanism: SCALCE buckets reads by their longest "core" substring (locally consistent parsing, an
  approximation to set cover), so overlapping reads land together before gzip or bzip2. HARC/SPRING
  index reads by hashed substrings and greedily chain each read to one that overlaps it, i.e. a
  greedy superstring walk, then code each read against the previous one.
- Measured: SCALCE up to 3.34× better than gzip on unordered FASTQ (from the abstract); SPRING
  1.3–1.8× better than the next tool on NovaSeq data.
- Relevance: the gain comes from reads being short pieces of one long text (huge overlaps) and from
  windows far smaller than the data. Statements are not overlapping pieces of one text. The "core
  substring as bucket key" idea is the same as sorting by a shared fingerprint.
- Status: no experiment of its own.

### 2.7 Shortest common superstring

**Blum, A., Jiang, T., Li, M., Tromp, J. & Yannakakis, M. (1994). Linear approximation of shortest
superstrings. *JACM* 41(4).** Greedy (merge the pair with the largest overlap) is a 4-approximation;
Kaplan & Shafrir (2005) 3.5; Englert, Matsakis & Veselý (2022) about 3.425
([arXiv:2111.03968](https://arxiv.org/abs/2111.03968)); Tarhio and Ukkonen's conjecture that
greedy is a 2-approximation is open (a 2026 preprint claims a counterexample; not checked).
- Relevance: the exact model of "items whose ends overlap merge into one copy". Our items can't
  overlap, only be adjacent, so it reduces to the junction effect: an order whose junctions repeat
  junctions elsewhere. The greedy-merge rule suggests "chain items whose pairing already occurs
  elsewhere in the page", which is what the first-appearance sort rule approximates.
- Status: covered by the consistent start; E4 measures the junction proxy.

### 2.8 CSS, JSON and source order for gzip/brotli

**CSS declaration sorting.** [css-declaration-sorter](https://github.com/Siilwyn/css-declaration-sorter)
(aims to reduce gzip size); Stefanov, S. [CSS sorting for gzip](https://www.phpied.com/?p=803);
clean-css level 2 `restructureRules` (moves rules, off by default).
- Mechanism: sort the properties inside each rule alphabetically, the same everywhere.
- Measured: about 1.5% smaller gzip for stylesheets over 10 KB, slightly bigger for smaller ones
  (Stefanov); 37.59 to 37.54 kB with postcss-sorting on one large file (Frain, *Enduring CSS*).
- Relevance: the same rule as our consistent start, with the same small-file caveat: the 1K intros
  lose 1–3 bytes from the consistent start (EXPERIMENTS.md).
- Status: done (consistent start). Nothing found for JSON key order or for Brotli specifically.

### 2.9 Hardness

No paper was found on the complexity of ordering items to minimise an LZ77 parse. The neighbours
are NP-hard: run-count row ordering (TSP), MLogGapA (Dhulipala et al.), Gorder, alphabet orders for
BWT runs (Bentley & Gibney) and Lyndon factors (Gibney & Thankachan). With 2–20 items per order and
an exact cost of a few milliseconds, exhaustive or greedy search with the real cost is affordable,
so the hardness doesn't matter to us.

## 3. Proposed experiments

Ranked by expected bytes per hour of work. All follow the rules of the time: a result counts when it
holds over 27 fresh builds (nine examples, three seeds) and wins on clearly more builds than it
loses; under ~10 bytes in total is no effect, under ~20 needs a second measurement.

**About the deterministic first step.** `--no-search` builds skip the consistent start and have no
statement runs (`SearchState::new(.., search = false, ..)`), so they measure only what the start
state itself sets, such as names. Group moves for the consistent start are measured with
`--steps 1` builds, as the choice and comma group moves were: the consistent start's greedy descent
uses the real cost and its result is the same on every seed. Each experiment below says which.

**E1. A name alphabet ordered by the page's character frequency.** (New; Terser.)
- Hypothesis: short names built from the letters the rest of the page uses most (`e`, `t`, `o`,
  `r`, … from `vec`, `float`, `return`, `texture`) are cheaper in Brotli's literal contexts and
  form repeated k-grams with keywords, and the search can't find this, since it permutes which
  symbol gets which name but never changes the alphabet.
- Test: count the characters of the page with the renamed names masked (as Terser does), order
  `LETTERS` by count (ties a–z), use it for module and local names (`short_names`, `names_for`).
  `--no-search` builds of the nine examples with each alphabet: fixed `a–z`, frequency order, and
  its reverse as a control. If the start is smaller, 27 fresh 20k builds. A variant worth one more
  run: the alphabet as a global choice among 3–4 candidates, set in the consistent start.
- Expected: 0–15 bytes per 4K intro unsearched; part of it should survive the search, since no move
  can reach it. Kept one-letter names (`keep_short_names`) and the script's own names limit it.
- Cost: 1–2 hours plus minutes of builds.
- Falsifier: the frequency alphabet not smaller than `a–z` unsearched on at least six of nine
  examples, or the reverse order as good as the frequency order (then letters don't matter).

**E2. A frequency-first sort rule for statement runs ("shared preambles", Frequent-Component).**
(New; Lemire et al.)
- Hypothesis: statements whose text appears in many runs (the same coordinate setup in several
  functions or shaders) put first in every run make longer copies across functions than an
  alphabetical or first-appearance order.
- Test: two more rules in `polish::sort_runs`: by the number of runs containing the text, most
  first, ties by first appearance; and the same with ties by text. They join the group moves of the
  consistent start, so the greedy keeps them only if the cost falls. `--steps 1` builds of the nine
  examples with and without (the log says which rule the start kept); then 27 fresh 20k builds.
- Expected: 0–10 bytes in total. Runs are short (mostly pairs, the longest 3–6), and the existing
  rules already capture much of it; virgo_1302 kept 20–23 bytes from the existing rules.
- Cost: under an hour of code.
- Falsifier: the new rule never chosen in the `--steps 1` builds, or chosen but the 20k totals within
  the noise.

**E3. Declarations sorted by one rule in every shader, by kind and then text.** (FUTURE.md
"Declaration order across shaders"; Pugh's streams by kind, 7-Zip's sort by type.)
- Hypothesis: uniforms, constants, structs and helpers in the same order in every shader, grouped by
  kind, make the shaders' heads repeat each other at one distance (parallel structure: copies at a
  repeated distance cost almost nothing).
- Test: a group move per rule over all parts: a topological order (declare before use; WGSL any
  order) taking the smallest key first among the declarations that are ready, the keys being
  (kind, text), text alone, and first appearance across parts. Kahn's algorithm with a priority
  queue; the walks' declaration moves are unchanged. `--steps 1` builds, then 27 fresh 20k builds.
  Feenikslintu (WGSL, many shader modules) is the likeliest to gain.
- Expected: 0–15 bytes, mostly on multi-shader 4K intros. Declaration moves improve least often in
  mature walks (0.025% of tries, EXPERIMENTS.md, move weights), which says the walks rarely improve
  declaration orders one swap at a time, so a start may matter more here than for statements.
- Cost: 2–4 hours (the dependency order exists in `SearchState`).
- Falsifier: no rule kept by the start on any multi-shader example.

**E4. Measure a junction proxy before building any proxy-guided order.** (New; Hoag et al.'s
k-mer proxy, the superstring model.)
- Hypothesis: for moves in orders only, the change in the number of distinct k-grams (k = 4–8)
  spanning item boundaries ranks the moves' real costs with rank correlation above 0.6, at almost
  no cost and no allocation.
- Test: on the `--steps 1` states of the nine examples, 500 random order moves each (statements,
  declarations, reorder groups, relocations included), the proxy against the real cost of each
  move. Seconds of CPU per example. Write the numbers to EXPERIMENTS.md either way.
- Expected: weak. The heat credit ranked moves at 0.24–0.51 and quality 9 at 0.49–0.62, and the
  k-gram count as a names cost depended on the start. Hoag's 0.95 compares whole layouts over
  megabytes, not single moves on a page inside the window.
- Cost: 2–3 hours.
- Falsifier: rank correlation under 0.5. Then the literature's proxies are out for our orders, and
  the "cheap cost" item loses its last order-specific candidate.

**E5. Best-insertion or exhaustive starts for the page-level and script reorder groups.**
(New; Buchsbaum et al.'s real-compressor weights, GWT's LZDIST greedy, Trendafilov et al.'s TSP;
FUTURE.md "Page order".)
- Hypothesis: the author's order of a `/*@REORDER*/` group (4–12 members on five examples) is an
  arbitrary start; the order that is best for the whole page puts the walks in a better funnel.
- Test: before the walks, for each such group: with up to 6 members, cost every permutation (720
  pages, under a second at 32 threads); with more, build the order by cheapest insertion, each
  insertion costed by the real compression of the whole page (about n²/2 calls). `--steps 1` builds
  for the start size, then 27 fresh 20k builds. If the shaders' page order is not yet a choice,
  this experiment is where it would become one.
- Expected: a few bytes at most. The walks already swap and relocate these groups, and the wide
  polish found no relocation that pays at 200k. The page fits the window, so adjacency buys only
  distance bits (2.1 above); the published gains were from reach.
- Cost: 3–4 hours.
- Falsifier: start under 3 bytes smaller on the five examples with groups, or the 20k builds within
  the noise.

**E6. A `#reorder` sum's or product's terms sorted by the statements' rule.** (FUTURE.md "Terms";
Lemire's sort; CSS declaration sorting.)
- Hypothesis and test as E2, for the terms of reorderable sums and products: a group move per rule
  in the consistent start, `--steps 1`, then 27 fresh builds.
- Expected: 0–5 bytes; few examples have such terms, and operand flips already make the operands
  consistent.
- Cost: 1–2 hours.
- Falsifier: never kept by the start.

**Not proposed:**
- TSP codes (2-opt, Lin–Kernighan), recursive bisection, label propagation, minhash orders. They
  replace the compressor with a proxy at millions of items; with tens of items the real cost is
  cheaper than building the proxy, and Johnson et al. found nearest neighbour within 7% of 3-opt
  even where it mattered.
- Field order: one struct is declared once per program (in `common` when shared), so a consistent
  field order has little to align. Try it only if E3 gains.
- "Dictionary first" orders (shared code first as a dictionary): inside the window the number of
  first occurrences doesn't depend on the order.

## 4. Lines for REFERENCES.md

A new section, "Ordering for compression", in the file's style:

```markdown
## Ordering for compression

- Lemire, D., Kaser, O. & Gutarra, E. (2012). Reordering rows for better compression: beyond the
  lexicographic order. *ACM Transactions on Database Systems* 37(3). arXiv:1207.2189. One shared
  sort key is a strong baseline; the better orders depend on the data. Why the consistent start
  sorts by one rule.
- Johnson, D., Krishnan, S., Chhugani, J., Kumar, S. & Venkatasubramanian, S. (2004). Compressing
  large boolean matrices using reordering techniques. *VLDB 2004*. Order as a TSP over Hamming
  distance; nearest neighbour within 7% of 3-opt.
- Buchsbaum, A. L., Fowler, G. S. & Giancarlo, R. (2003). Improving table compression with
  combinatorial optimization. *Journal of the ACM* 50(6). A TSP whose weights are the real
  compressor's gain on pairs, for a few items.
- Pugh, W. (1999). Compressing Java class files. *PLDI 1999*. Separate streams by kind: the nearest
  thing a page can do is order its declarations by kind.
- Ernst, J., Evans, W., Fraser, C. W., Lucco, S. & Proebsting, T. A. (1997). Code compression.
  *PLDI 1997*. Operator and operand streams.
- Hoag, E., Lee, K., Mestre, J. & Pupyrev, S. (2023). Optimizing function layout for mobile
  applications. *LCTES 2023*. arXiv:2211.09285. Function order for compressed size by recursive
  bisection over shared instruction hashes (lld `--bp-compression-sort`).
- Cromwell, R. (2009). [The traveling salesman problem and compression](https://timepedia.blogspot.com/2009/11/traveling-salesman-problem-and.html).
  GWT's greedy order of JavaScript functions by edit distance for gzip.
- Trendafilov, D., Memon, N. & Suel, T. (2004). Compressing file collections with a TSP-based
  approach. Polytechnic University. File order for tar+gzip helps only within gzip's window.
- Dhulipala, L., Kabiljo, I., Karrer, B., Ottaviano, G., Pupyrev, S. & Shalita, A. (2016).
  Compressing graphs and indexes with recursive graph bisection. *KDD 2016*. arXiv:1602.08820.
- Boldi, P., Rosa, M., Santini, M. & Vigna, S. (2011). Layered label propagation: a multiresolution
  coordinate-free ordering for compressing social networks. *WWW 2011*. arXiv:1011.5425.
- Silvestri, F. (2007). Sorting out the document identifier assignment problem. *ECIR 2007*. Sorting
  by URL gets most of what clustering gets.
- Hach, F., Numanagić, I., Alkan, C. & Sahinalp, S. C. (2012). SCALCE: boosting sequence
  compression algorithms using locally consistent encoding. *Bioinformatics* 28(23). Reads bucketed
  by a shared core substring.
- Blum, A., Jiang, T., Li, M., Tromp, J. & Yannakakis, M. (1994). Linear approximation of shortest
  superstrings. *Journal of the ACM* 41(4). Greedy merging by overlap.
- Terser. [`lib/scope.js`](https://github.com/terser/terser/blob/master/lib/scope.js). Short names
  from an alphabet ordered by the output's character frequency.
```

Reviewed here and not worth a line: Ouyang et al. (2002), Liao et al. (2016) and zstd's COVER,
Chierichetti et al. (2009), Wei et al. (2016), the document-reordering papers other than
Silvestri's, SPRING/HARC, 7-Zip's `-mqs` and the CSS sorters (section 2 has their links).
