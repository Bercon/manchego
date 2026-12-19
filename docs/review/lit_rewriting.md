# Literature review: more spellings (equality saturation, superoptimisation, size-aware rewriting)

Whether the alternatives written by hand today could be generated, and how. December 2026.
The experiments it proposes were run or closed in December 2026; [EXPERIMENTS.md](../EXPERIMENTS.md)
has the results. Research only: no builds were run. The
site counts below come from grepping the `--no-search` snapshot pages in `tests/snapshots/`.

## 1. Summary

- No extraction method in the e-graph literature handles a cost like ours. Exact methods (ILP,
  treewidth dynamic programming) need a cost that adds up over nodes. The non-linear ones either
  need a differentiable surrogate (SmoothE) or run simulated annealing over e-class choices with an
  external tool as the cost (E-morphic). That second one is what Manchego already does with hidden
  `Choice` nodes and DLAS.
- So the advice is not to build an e-graph. Apply a small set of exact rules once to the written
  tree and make each match a choice, hidden like the existing print choices. Then let the walks
  and polishes decide.
- Library learning (babble, Stitch, DreamCoder) uses compression as the objective and rewrites to
  expose shared structure. Its lesson for us: generate an alternative only where it makes text that
  already occurs elsewhere in the page.
- Code-size work (outlining, merging, `#define`-style abstraction) removes repeats that a compressor
  already removes. That matches EXPERIMENTS.md (`#define` aliases 18–37 bytes worse, nesting 5
  worse) and Ctrl-Alt-Test's account of Shader Minifier.
- The best first experiment is cheap: argument flips of `min`, `max`, `dot` and `distance` (about
  250 sites in seven examples), done like operand flips: in the polish and the consistent start,
  not in the walks. It needs no new tree nodes, so the existing 200k checkpoints still load.

## 2. Sources

Status: **read** means I fetched and read the primary text or the project's own documentation.
**abstract** means only the abstract or a listing. **known** means a standard paper cited from
earlier reading and not fetched again in this review.

### E-graphs and extraction

- **Tate, R., Stepp, M., Tatlock, Z. & Lerner, S. (2009). Equality saturation: a new approach to
  optimization. *POPL 2009*.** [doi:10.1145/1480881.1480915](https://doi.org/10.1145/1480881.1480915).
  *Mechanism:* apply rewrites without destroying the original, so all equivalent forms sit in one
  e-graph, then extract the best with a pseudo-Boolean solver (Peggy). *Relevance:* the founding
  idea. Their extraction assumes a cost that adds up over nodes. *Status:* known.
- **Willsey, M., Nandi, C., Wang, Y. R., Flatt, O., Tatlock, Z. & Panchekha, P. (2021). egg: fast
  and extensible equality saturation. *POPL 2021*.** [arXiv:2004.03082](https://arxiv.org/abs/2004.03082).
  *Mechanism:* rebuilding (deferred congruence closure) and e-class analyses make saturation fast.
  Extraction is greedy bottom-up under a local cost, with an optional ILP extractor.
  *Relevance:* the analyses are like our type and effect checks on a rule's match. The greedy
  extractor is useless for a compressed-size cost. *Status:* known.
- **Zhang, Y., Wang, Y. R., Flatt, O., Cao, D., Zucker, P., Rosenthal, E., Tatlock, Z. & Willsey, M.
  (2023). Better together: unifying Datalog and equality saturation (egglog). *PLDI 2023*.**
  [arXiv:2304.04332](https://arxiv.org/abs/2304.04332). *Mechanism:* e-graphs as a Datalog
  database, so rules can depend on analyses such as types. *Relevance:* only if a rule catalogue
  grows large. We need one-step, type-guarded rules, which a plain tree walk does. *Status:* known.
- **Yang, Y., Phothilimthana, P. M., Wang, Y. R., Willsey, M., Roy, S. & Pienaar, J. (2021).
  Equality saturation for tensor graph superoptimization (Tensat). *MLSys 2021*.**
  [arXiv:2101.01332](https://arxiv.org/abs/2101.01332). *Mechanism:* ILP extraction with sharing
  (each e-node counted once), with cycle constraints. *Relevance:* the standard "DAG cost"
  extractor. Our cost is not even a DAG sum. *Status:* known.
- **Zhang, Y. (2023). The e-graph extraction problem is NP-complete.**
  [effect.systems note](https://effect.systems/blog/egraph-extraction.html). *Mechanism:* a
  reduction from minimum set cover, even with uniform node costs. It credits Stepp's thesis with an
  earlier NP-completeness proof. *Relevance:* exact extraction is out even for additive costs.
  *Status:* read.
- **Goharshady, A. K., Lam, C. K. & Parreaux, L. (2024). Fast and optimal extraction for sparse
  equality graphs. *OOPSLA 2024*.** [doi:10.1145/3689801](https://doi.org/10.1145/3689801)
  ([author page](https://cse.hkust.edu.hk/~parreaux/publication/oopsla24a/)); also Sun, G., Zhang, Y.
  & Ni, H. (2024). E-graphs as circuits, and optimal extraction via treewidth.
  [arXiv:2408.17042](https://arxiv.org/abs/2408.17042). *Mechanism:* dynamic programming over a
  tree decomposition, optimal when the e-graph has low treewidth. *Relevance:* needs a cost that
  decomposes. Ours doesn't. *Status:* abstract (the ACM page refused the fetch).
- **Cai, Y., Yang, K., Deng, C., Yu, C. & Zhang, Z. (2025). SmoothE: differentiable e-graph
  extraction. *ASPLOS 2025*.** [PDF](https://www.csl.cornell.edu/~zhiruz/pdfs/smoothe-asplos2025.pdf).
  *Mechanism:* relaxes each e-class's choice to probabilities and optimises by gradient descent on
  a GPU. It supports non-linear, including learned, cost models. *Relevance:* it is the only
  non-linear extractor, but it needs a differentiable cost. Our experiments rule out every
  surrogate tried so far: quality 9 ranks moves at 0.49–0.62, the heat credit at 0.24–0.51
  ([EXPERIMENTS.md](../EXPERIMENTS.md)). *Status:* abstract and secondary summaries.
- **Yin, J., Song, Z., Chen, C., Cai, Y., Zhang, Z. & Yu, C. (2025). e-boost: boosted e-graph
  extraction with adaptive heuristics and exact solving. *ICCAD 2025*.**
  [arXiv:2508.13020](https://arxiv.org/abs/2508.13020). *Mechanism:* a parallel greedy DAG-cost
  pass, pruning, then a warm-started ILP. *Relevance:* none for a non-additive cost. It shows the
  field's direction: hybrid heuristic plus exact solving for additive costs. *Status:* abstract.
- **Chen, C., Hu, G., Yu, C., Ma, Y. & Zhang, H. (2025). E-morphic: scalable equality saturation
  for structural exploration in logic synthesis. *DAC 2025*.**
  [arXiv:2504.11574](https://arxiv.org/abs/2504.11574). *Mechanism:* simulated annealing over the
  e-node chosen in each e-class. The quality mode costs each candidate by running ABC's
  technology mapping on the whole extracted circuit, which is non-local, external and slow; a
  GNN estimate is the fast mode. *Relevance:* the closest published analogue of our setting: a
  black-box whole-program cost and a local search over per-class choices. It confirms that the
  design we already have is the state of the art for such costs. *Status:* read (the method
  section, HTML).
- [extraction-gym](https://github.com/egraphs-good/extraction-gym): the community benchmark of
  extractors (greedy, ILP, DAG). Useful only to see that every extractor in it assumes node costs.
  *Status:* known.

### Rule inference and floating point

- **Nandi, C., Willsey, M., Zhu, A., Wang, Y. R., Saiki, B., Anderson, A., Schulz, A., Grossman, D.
  & Tatlock, Z. (2021). Rewrite rule inference using equality saturation (Ruler). *OOPSLA 2021*.**
  [arXiv:2108.10436](https://arxiv.org/abs/2108.10436); and Pal, A. et al. (2023). Equality
  saturation theory exploration à la carte (Enumo). *OOPSLA 2023*.
  [doi:10.1145/3622834](https://doi.org/10.1145/3622834). *Mechanism:* enumerate small terms,
  find candidate identities by evaluating them on sample inputs, then keep a small sound subset.
  *Relevance:* a way to grow our GLSL/WGSL builtin catalogue offline. Evaluate candidates in
  `f32` on edge cases (±0, NaN, denormals) and keep only bit-exact identities. *Status:* known.
- **Panchekha, P., Sanchez-Stern, A., Wilcox, J. R. & Tatlock, Z. (2015). Automatically improving
  accuracy for floating point expressions (Herbie). *PLDI 2015*.**
  [doi:10.1145/2737924.2737959](https://doi.org/10.1145/2737924.2737959). *Mechanism:* e-graph
  rewriting of real-number identities, scored by measured floating-point error. *Relevance:* a
  warning. Reassociation and distribution are identities over the reals, not over floats. Rules
  must be split into bit-exact ones and relaxed ones; INCENDIUM's hand-written alternatives are
  mostly relaxed. *Status:* known.

### Superoptimisation

- **Massalin, H. (1987). Superoptimizer: a look at the smallest program. *ASPLOS II*.**
  [doi:10.1145/36177.36194](https://doi.org/10.1145/36177.36194). *Mechanism:* exhaustive
  enumeration of the shortest instruction sequence, with a fast probabilistic equivalence test.
  *Relevance:* "shortest" there is raw length. For us that is the wrong cost: shorter code often
  compresses worse (EXPERIMENTS.md, Shader and script passes). *Status:* known.
- **Joshi, R., Nelson, G. & Randall, K. (2002). Denali: a goal-directed superoptimizer. *PLDI
  2002*.** [doi:10.1145/512529.512566](https://doi.org/10.1145/512529.512566). *Mechanism:* the
  first e-graph superoptimiser: saturate with axioms, then a SAT solver finds the shortest
  schedule. *Relevance:* historical. It shows e-graphs used for size, with a solver for
  extraction. *Status:* known.
- **Schkufza, E., Sharma, R. & Aiken, A. (2013). Stochastic superoptimization. *ASPLOS 2013*.**
  (already in REFERENCES.md). *Mechanism:* MCMC over programs with a cost that adds correctness
  (test cases) to performance. *Relevance:* the closest search shape to ours. Its moves can change
  semantics and rely on testing and verification afterwards; ours are valid by construction, which
  we should keep. *Status:* known.
- **Sasnauskas, R., Chen, Y., Collingbourne, P., Ketema, J., Lup, G., Taneja, J. & Regehr, J. (2017).
  Souper: a synthesizing superoptimizer.** [arXiv:1711.04422](https://arxiv.org/abs/1711.04422).
  *Mechanism:* harvests small LLVM IR fragments and synthesises shorter equivalents with an SMT
  solver; the results become peephole rules. *Relevance:* the "harvest, then mine rules" workflow
  is a way to find rewrites in our examples. *Status:* known.
- **Cabrera Arteaga, J., Donde, S., Gu, J., Floros, O., Satabin, L., Baudry, B. & Monperrus, M.
  (2020). Superoptimization of WebAssembly bytecode.**
  [arXiv:2002.10213](https://arxiv.org/abs/2002.10213). Souper applied to Wasm code size. A small
  gain on raw size; compressed size is not the target. *Status:* abstract.

### Size-oriented compilation and compression-aware code

- **Fraser, C. W., Myers, E. W. & Wendt, A. L. (1984). Analyzing and compressing assembly code.
  *SIGPLAN Symposium on Compiler Construction*.**
  [doi:10.1145/502874.502886](https://doi.org/10.1145/502874.502886). *Mechanism:* procedural
  abstraction, which uses a suffix tree to find repeats and outlines them. *Relevance:* outlining
  is the `#define` / shared-function idea, and the compressor already does it for free. *Status:*
  known.
- **Debray, S. K., Evans, W., Muth, R. & De Sutter, B. (2000). Compiler techniques for code
  compaction. *TOPLAS* 22(2).** [doi:10.1145/349214.349233](https://doi.org/10.1145/349214.349233).
  *Mechanism:* whole-program redundancy elimination, abstraction and outlining for raw size.
  *Relevance:* as above. *Status:* known.
- **Drinić, M., Kirovski, D. & Vo, H. (2003). Code optimization for code compression. *CGO 2003*.**
  [program](https://cgo-conference.github.io/cgo2003/fpcgo.pdf). *Mechanism:* reorders x86
  instructions to make a PPM compressor's predictions better. *Relevance:* the nearest published
  ancestor of semantics-preserving reordering for compressed size, which is what our statement
  runs and operand flips are. *Status:* abstract (listing).
- **Chabbi, M., Lin, J. & Barik, R. (2021). An experience with code-size optimization for
  production iOS mobile applications. *CGO 2021*.**
  [doi:10.1109/CGO51591.2021.9370306](https://doi.org/10.1109/CGO51591.2021.9370306).
  *Mechanism:* whole-program repeated machine outlining, 23% smaller code. *Relevance:* I could not
  fetch the preprint, so it is unverified whether it reports compressed (download) size. I found no
  primary study of outlining against compressed size. *Status:* abstract.
- **Rocha, R. C. O., Petoumenos, P., Wang, Z., Cole, M. & Leather, H. (2019). Function merging by
  sequence alignment. *CGO 2019*.** [doi:10.1109/CGO.2019.8661174](https://doi.org/10.1109/CGO.2019.8661174).
  *Mechanism:* aligns two functions' instructions and merges them with selects on the differences.
  *Relevance:* the alignment is like our clone detection. Merging itself is abstraction, which
  compression already gives. *Status:* known.
- **Trofin, M., Qian, Y., Brevdo, E., Lin, Z., Choromanski, K. & Li, D. (2021). MLGO: a machine
  learning guided compiler optimizations framework.** [arXiv:2101.04808](https://arxiv.org/abs/2101.04808).
  *Mechanism:* an RL policy for inlining decisions, trained on native size. *Relevance:* low.
  `inline-multi` measures each decision with the real cost, which a learned policy only
  approximates. *Status:* known.
- LLVM MachineOutliner (Paquette, J., LLVM Developers' Meeting 2016, "Reducing code size using
  outlining", [devmtg 2016-11](https://llvm.org/devmtg/2016-11/)). The same idea as procedural
  abstraction. *Status:* known.

### Compression as the objective

- **Cao, D., Kunkel, R., Nandi, C., Willsey, M., Tatlock, Z. & Polikarpova, N. (2023). babble:
  learning better abstractions with e-graphs and anti-unification. *POPL 2023*.**
  [arXiv:2212.04596](https://arxiv.org/abs/2212.04596). *Mechanism:* saturates a corpus with
  domain rewrites, then anti-unifies e-classes to find patterns that are shared modulo the theory.
  It picks the abstractions that make the corpus smallest. *Relevance:* the only work found that
  uses rewrites to make code *more alike* for a compression objective. Our version is to generate
  only the alternatives that make a k-token run equal to one elsewhere, and leave the choice to
  Brotli. *Status:* abstract.
- **Bowers, M. et al. (2023). Top-down synthesis for library learning (Stitch). *POPL 2023*.**
  [arXiv:2211.16605](https://arxiv.org/abs/2211.16605); **Ellis, K. et al. (2021). DreamCoder.
  *PLDI 2021*.** [arXiv:2006.08381](https://arxiv.org/abs/2006.08381). Abstraction learning that
  minimises corpus description length. *Relevance:* the objective is MDL, not an LZ compressor,
  and their output is abstractions, which our `#define` result says don't pay after Brotli.
  *Status:* abstract / known.

### The scene

- **Shader Minifier, [TRANSFORMATIONS.md](https://github.com/laurentlb/shader-minifier/blob/master/TRANSFORMATIONS.md).**
  *Mechanism:* always-on rewrites: reassociation (`x-(y-z)` to `x-y+z`), `distance(a,b)` to
  `length(a-b)`, augmented assignment, comma sequences, ternaries, constructor and swizzle rules,
  `3.14159265` to `acos(-1.)`, declaration merging and grouping, variable reuse. It says itself
  that augmented operators and the comma operator may not help after compression. *Relevance:*
  the main catalogue of GLSL rewrites. Manchego already does most of them, either always or as a
  choice; the rest are in the table below. *Status:* read.
- **Ctrl-Alt-Test (2025; by Shader Minifier's author, Laurent Le Brun, as far as I can tell). [15 years of shader minification](https://www.ctrl-alt-test.fr/2025/15-years-of-shader-minification).**
  Macros that replace keywords sometimes made the Crinkler output bigger than the unminified
  code, and the advice is "do not replace code with macros". Fewer distinct identifiers is the
  main lever, and renaming is a letter and bigram frequency heuristic. *Relevance:* it
  independently confirms our `#define` result. *Status:* read.
- **Shadertoy unofficial blog, [usual tricks in Shadertoy/GLSL](https://shadertoyunofficial.wordpress.com/2016/07/21/usual-tricks-in-shadertoyglsl/).**
  Raw-size golf tricks: `x*x` for `pow(x,2.)`, `exp2(x)` for `pow(2.,x)`, `v*=0.` to zero, implicit
  scalar broadcast, `mat2(z,-z.y,z.x)*w` for complex products, `acos(-1.)`. *Relevance:* candidate
  rules. Several are not bit-exact, or are undefined for some inputs (`pow` of a negative base).
  *Status:* read.
- **Crinkler** (Christensen, A. S. & Stubbe, R. L. H.), `/ORDERTRIES`: tries section orders against
  the compressor's estimate ([crinkler on scene.org](https://files.scene.org/view/resources/in4k/crinkler11a.zip)).
  The oldest compressor-in-the-loop reordering in the scene. *Status:* changelog only.
- WGSL minifiers ([miniray](https://hugodaniel.com/posts/miniray/),
  [wgsl-minifier](https://docs.rs/wgsl-minifier)): renaming and whitespace only. I found no WGSL
  golf catalogue. *Status:* abstract.

## 3. The rewrite catalogue

**Exact** means the same bits on every input. **Spec** means equal by the GLSL/WGSL specification's
definition (implementations follow it but may round differently). **Relaxed** means equal over the
reals only, so it needs an opt-in. Sites are counts in the nine `--no-search` snapshot pages.
"Why it might compress better" names the mechanism: a **repeat** of a substring already in the
page, a static **dictionary** word, or **alignment** with code elsewhere.

| # | Rule (both directions as a choice) | Lang | Exactness | Sites | Why it might compress better | Status against EXPERIMENTS.md |
|---|---|---|---|---|---|---|
| 1 | `min(a,b)` / `min(b,a)`, also `max`, `dot`, `distance` | GLSL, WGSL | exact (min/max: NaN and ±0 aside) | min 57, max 65, dot 85 | alignment: the same argument first everywhere, as operand flips do | new; operand flips of binaries are kept and paid in the consistent start (−136 over 27) |
| 2 | `x*.5` / `x/2.` (any power of two, float operands only) | GLSL, WGSL | exact | `*.5` 42, `.5*` 20, `/2` 24 | repeat: `/2.` or `*.5` whichever the page already has; INCENDIUM's script writes this alternative by hand | new as a shader rule |
| 3 | `distance(a,b)` / `length(a-b)` | both | spec | 0 `distance`, `length` up to 27 a page | repeat of `length(`; `distance` is probably a dictionary word (check in the report's dictionary search) | new (Shader Minifier always rewrites to `length`) |
| 4 | `clamp(x,a,b)` / `min(max(x,a),b)` | both | spec | 33 | repeat of `min(` / `max(` where those dominate; longer, so it pays only where it aligns | new |
| 5 | `a-b` / `-b+a` | both | exact | many | repeat of `+a` or `-b` runs; usually 1 byte longer | new; an example from the question |
| 6 | `x+=e` / `x=x+e` (and the other compound operators) | both | exact | many | alignment with `x=x*` forms or with a statement elsewhere; Shader Minifier says compound assignment is negligible after compression | today `simplify` always compounds (simplify.rs:783); a choice is untested |
| 7 | `if(c)return a;return b;` / `return c?a:b;` (GLSL) | GLSL | exact | few per page | alignment with `if(` / `return` patterns | today always `?:` (simplify.rs:556); WGSL already has this as a choice (`select`, state.rs:2399) |
| 8 | `i++` / `++i` / `i+=1` as statements and loop updates | both | exact | every loop | repeat of `++)` or `+=1` | new |
| 9 | `x*x` from `pow(x,2.)` when `x` is a name | both | spec (defines `x<0`, which `pow` leaves undefined) | `pow` 27 | repeat of `x*x`, drops `pow(` | new; only this direction is safe |
| 10 | `!(a<b)` / `a>=b` and the inverted ternary `a<b?x:y` / `a>=b?y:x` | both | exact but for NaN | few | alignment of the branches with other code | new |
| 11 | WGSL `var` / `let` for a local never written again | WGSL | exact | 170 `var` in INCENDIUM | `var ` repeats everywhere; `let` repeats the script's `let` | new; probably all `var` wins, so it is low |
| 12 | WGSL `vec3f` / `vec3<f32>`, and `var a:T=e` / `var a=e` (concrete `e`) | WGSL | exact | many | repeat of `<f32>` in `array<f32>`, `ptr<...>` | listed in FUTURE.md (Features: type spellings) |
| 13 | `x=f(x,a);x=f(x,b);` / `x=f(f(x,a),b);` | both | exact if pure | few | the shorter form; it lost as an always-on rewrite | **rejected always-on** (5 bytes worse); as a choice untested |
| 14 | `PI*2.` / one folded literal | both | relaxed (rounding) | few | the literal repeated compresses better | **rejected always-on**; as a choice untested |
| 15 | `x-(y-z)` / `x-y+z`; sums and products reassociated in general | both | relaxed | many | alignment of term order with other code | **rejected** (no gain) for `x-(y-z)`; `#reorder` terms exist for authors |
| 16 | factor or distribute a constant: `a*k-b*k` / `(a-b)*k`; `x/R*2.-1.` / `x/(R/2.)-1.` | both | relaxed | INCENDIUM's hand alternatives (advect.wgsl:9–11, 93–95; render.wgsl:27–29, 48–50) | removes a token or aligns with a constant used elsewhere | new; this is what authors write by hand today |
| 17 | `mix(a,b,t)` / `a+(b-a)*t`; `normalize(v)` / `v/length(v)`; `inversesqrt(x)` / `1./sqrt(x)`; `exp2(x)` / `pow(2.,x)` | both | relaxed | mix 86, normalize 67 | repeats of the expanded form; INCENDIUM's composite.wgsl:11–13 is a mix alternative | new; relaxed only |
| 18 | `#define` aliases for builtins | GLSL | exact | – | – | **rejected** (18–37 bytes worse); keep out |
| 19 | inlining a shared function, or the opposite (outlining) | both | exact | – | – | **rejected** (hash: 7 worse); `inline-multi` decides greedily |
| 20 | JS: `a*.5` / `a/2`, `x**2` / `x*x`, `!0` / `true` | JS | exact (`**2` aside: same value in JS) | a few per script | repeats; Oxc picks one fixed form | new; the script has the quote and number-spelling choices already (js_sites.rs:28) |

Rules 1, 2 and 3 (and 9) are bit-exact or spec-exact and cheap to type-check. 13 and 14 are the
rejected always-on rewrites, which a choice may still win where they pay. 15–17 need a
`relaxed` setting and a look at the rendered output.

## 4. Design sketch: generated alternatives in the state

**Where.** In `SearchState::new`, through `add_print_choices` (src/search/state.rs:2459, called
at state.rs:364), before the literal spellings (state.rs:2521, and 2463 for WGSL). That is after
every pass, so `dce`, `inline` and `simplify` never see the alternatives, exactly as with today's
hidden choices. It is also before the `Resolver` (state.rs:375), so the names in a generated option
are resolved and renamed like any others. `add_select_returns` (state.rs:2399–2455) is the model:
deep-copy the operands (`Module::deep_copy`, ast.rs:262), build the alternative, and wrap it as
`Node::Choice { options: [written, generated], hidden: true }`.

**Two representations.**
- *In-place flips* for argument order (rule 1): no new nodes. A list `a.arg_flips` beside
  `a.operands` (state.rs:534), filled like `swappable_binaries` (state.rs:1758): the named
  builtins with two pure arguments (`Effects::pure`), and a `flip_args` like `flip_operands`
  (state.rs:1745). Add it to `part_nodes` (state.rs:699), and add a `SavedNode::Call { args }` to
  the checkpoints (checkpoint.rs:40, 85, 124). The node count doesn't change, so the 200k
  checkpoints still load (checkpoint.rs:114 refuses another tree size).
- *Hidden choices* for every other rule. They land in `a.choices` (state.rs:521) automatically, the
  polish tries them (`Move::Choice`, polish.rs:66–72), and checkpoints already save them
  (checkpoint.rs:85). They change the tree size, so they need a setting that is off by default
  until measured, or old checkpoints are refused.

**How many.** Each choice adds one polish move a round, and the quick polish now runs after every
quarter of each walk. Dilution matters more. The walks draw uniformly over `a.choices`
(state.rs:1291), so 200 generated choices would make the author's 20 drawn ten times less often.
So, as with operands (weight 0, state.rs:197–198): polish and consistent start only at first. Give
the generated choices a `MoveKind` of their own so the walks' weight can be tested separately.
Cap them by a filter, not by a number: generate an alternative only if its printed text with names
masked makes a run of 6 tokens that occurs elsewhere in the page. That is the clone detector's
masked runs (`search::clones`) and babble's "rewrite to expose sharing". The unfiltered set is the
control arm.

**Validity.**
- Rules match only on the written tree, not inside another choice's options, and generated options
  are not rewritten again: one step, no saturation.
- Types come from `ScopedTypes` (types.rs:343). Rule 2 applies only to float operands: integer
  `i/2` is not `i*.5`. WGSL literals must stay concrete where a choice would make an expression
  abstract (`tree::wgsl_concrete`, tree.rs:348).
- Operands must be pure where a rule changes evaluation order or count (`Effects`). For rules 1 and
  5 that is the same test operand flips use.
- `GLSL ES 1.00` loop conditions keep their form (the `loop_conds` rule in state.rs:1772).
- The printed program is re-parsed and must give the same tree, as now. The `--no-search` page is
  unchanged because `options[0]` is the written form, so the snapshot tests hold.
- A project setting next to `literal_spellings` (project.rs:276), for example
  `opt.rewrites: [arg_flips, halves, distance, clamp]`, plus `relaxed` for rules 15–17, default
  `[]` until measured.

**Consistent start.** Extend `op_groups` (polish.rs:231) to argument flips: for each first-argument
text of `min`/`max`/`dot`, one group move puts it first everywhere and one puts it second. The same
pattern applies to rule 2: every `*.5` as `/2.`, and the reverse, as one group move.

**Smallest first experiment.** Rule 1 as in-place flips, in the polish and the consistent start
only. About 40–60 lines plus a checkpoint variant and a test in `pass_tests`/`state` tests.

## 5. Proposed experiments, ranked by expected bytes per hour of work

Every test: `--steps 1` builds of the nine examples first. Those run the consistent start and the
quick polish deterministically, so there is no seed noise (the `--no-search` page cannot change,
since option 0 is the written form). Then fresh 20k builds × three seeds × nine examples against
the same commit without the change. Where the node count is unchanged, also `--resume` from the
200k checkpoints with `--steps 0 --polish`. Counts as an effect only above about 10–20 bytes in
total over the 27 builds, winning on clearly more builds than it loses.

1. **Argument flips of `min`, `max`, `dot`, `distance` (rule 1).**
   *Hypothesis:* like operand flips, the same argument on the same side everywhere makes repeats
   longer. *Test:* as above, with the group moves on and off. *Expected:* 10–40 bytes over 27
   builds. Operand flips have more sites, and their group moves gave 136. *Cost:* 2–3 h of code,
   plus build time. *Falsifier:* under 10 bytes in total at 20k and no gain at all on the 200k
   checkpoints.
2. **Powers of two as multiply or divide (rule 2), with its group move.**
   *Hypothesis:* the page has both `*.5` and `/2` and a consistent one wins. *Expected:* 5–25 bytes.
   *Cost:* 2–3 h (typing). *Falsifier:* the `--steps 1` builds choose the written form everywhere,
   or under 10 bytes at 20k.
3. **Spec-equal builtin spellings as hidden choices (rules 3, 4, 9), unfiltered against filtered
   by 6-token matches.** *Hypothesis:* longer forms pay only where they align. The filter keeps
   the polish cheap and loses nothing. *Expected:* 0–15 bytes. Its main value is to test the
   filter for everything after it. *Cost:* 4–6 h. *Falsifier:* neither arm beats the noise, or the
   filtered arm loses to the unfiltered one.
4. **The always-on simplifications as choices (rules 6, 7, 8).** *Hypothesis:* `simplify` takes
   the shorter form everywhere, and on INCENDIUM the shorter code compressed worse (simplify about
   70 bytes shorter, within the spread). *Expected:* 0–20 bytes, mostly on hand-written WGSL.
   *Cost:* 3–4 h (statement choices like `select`). *Falsifier:* the polish keeps the simplified
   form on more than 95% of the sites.
5. **The rejected rewrites as choices (rules 13, 14).** *Hypothesis:* they lost as always-on
   rewrites because they lose on most sites, not on all. *Expected:* 0–10. *Cost:* 2–3 h.
   *Falsifier:* no site picks them at 20k.
6. **Relaxed rules behind `opt.rewrites: relaxed` (15–17), on INCENDIUM and feenikslintu first.**
   *Hypothesis:* the author's hand alternatives are this kind, and they pay. *Expected:* unknown,
   maybe 10–30 on the hand-written WGSL intros. *Cost:* 6–10 h, plus checking pixels against
   `data/ref_debug.html`. *Falsifier:* no gain on the two intros with hand alternatives.
7. **Offline rule mining (Ruler/Souper style):** enumerate small GLSL/WGSL builtin terms and keep
   identities that are bit-exact in `f32`. *Expected:* new rules, not bytes. *Cost:* days.
   Only if 1–3 pay.

Not proposed: full equality saturation, ILP or treewidth extraction, a differentiable or learned
surrogate cost (they need costs we don't have; see the summary), and outlining or `#define`
abstraction (rejected, and the literature agrees).

## 6. Lines to add to REFERENCES.md

Under a new heading "Equivalent spellings":

```markdown
## Equivalent spellings

- Tate, R., Stepp, M., Tatlock, Z. & Lerner, S. (2009). Equality saturation: a new approach to
  optimization. *POPL 2009*. Every equivalent form kept in one e-graph, the best extracted.
- Willsey, M. et al. (2021). egg: fast and extensible equality saturation. *POPL 2021*.
  arXiv:2004.03082. Its extraction assumes a cost per node; ours is the whole page's Brotli size.
- Zhang, Y. (2023). [The e-graph extraction problem is NP-complete](https://effect.systems/blog/egraph-extraction.html).
  Exact extraction is out even for costs that add up.
- Cai, Y., Yang, K., Deng, C., Yu, C. & Zhang, Z. (2025). SmoothE: differentiable e-graph
  extraction. *ASPLOS 2025*. Non-linear costs, but only differentiable ones.
- Chen, C., Hu, G., Yu, C., Ma, Y. & Zhang, H. (2025). E-morphic: scalable equality saturation for
  structural exploration in logic synthesis. *DAC 2025*. arXiv:2504.11574. Simulated annealing
  over each e-class's choice, costed by an external tool on the whole circuit: our hidden choices
  and walks.
- Cao, D. et al. (2023). babble: learning better abstractions with e-graphs and anti-unification.
  *POPL 2023*. arXiv:2212.04596. Rewrites that make code alike, for a compression objective: generate
  alternatives that repeat text elsewhere.
- Nandi, C. et al. (2021). Rewrite rule inference using equality saturation. *OOPSLA 2021*.
  arXiv:2108.10436. A way to mine bit-exact builtin identities for the catalogue.
- Panchekha, P. et al. (2015). Automatically improving accuracy for floating point expressions.
  *PLDI 2015*. Identities over the reals change floats: why rewrites are split into exact and relaxed.
- Massalin, H. (1987). Superoptimizer: a look at the smallest program. *ASPLOS II*. Shortest code,
  which for us is the wrong cost.
- Joshi, R., Nelson, G. & Randall, K. (2002). Denali: a goal-directed superoptimizer. *PLDI 2002*.
  The first e-graph superoptimiser.
- Sasnauskas, R. et al. (2017). Souper: a synthesizing superoptimizer. arXiv:1711.04422. Harvesting
  fragments and mining rewrites from them.
- Drinić, M., Kirovski, D. & Vo, H. (2003). Code optimization for code compression. *CGO 2003*.
  Instructions reordered for a compressor: the ancestor of our statement and operand orders.
- Fraser, C. W., Myers, E. W. & Wendt, A. L. (1984). Analyzing and compressing assembly code.
  *SIGPLAN Symposium on Compiler Construction*. Procedural abstraction, which Brotli already does
  for us (the `#define` result).
- Laurent Le Brun. [Shader Minifier's transformations](https://github.com/laurentlb/shader-minifier/blob/master/TRANSFORMATIONS.md)
  and [15 years of shader minification](https://www.ctrl-alt-test.fr/2025/15-years-of-shader-minification)
  (2025). The scene's catalogue of GLSL rewrites; macros made Crinkler's output bigger.
- [Usual tricks in Shadertoy/GLSL](https://shadertoyunofficial.wordpress.com/2016/07/21/usual-tricks-in-shadertoyglsl/).
  Golf spellings, many of them not bit-exact.
```

Check the Shader Minifier author's name spelling before adding it. The Ctrl-Alt-Test post doesn't
give a byline in the text I fetched.
