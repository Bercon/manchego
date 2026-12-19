# Review: web, shader and fantasy-console packers

Packers and minifiers for JavaScript, shaders and fantasy consoles that aim at a compressed size, what each searches or rewrites, and what carries
over to Manchego. December 2026. The experiments it proposes were run or closed in December 2026; [EXPERIMENTS.md](../EXPERIMENTS.md)
has the results. Research only: nothing was built or run.

Sources read in full: Pakettic's `optimize.py`, `main.py` and `printer.py` (vsariola/pakettic
`480f033`, 1.4.2, 2026-09-12); Roadroller's `index.mjs` and `deflate.mjs` (`442caa4`); Shader
Minifier's `renamer.fs`, `namemodel.fs`, `TRANSFORMATIONS.md` and README (`7b61419`,
2026-12-12); shrinko8's `pico_rename.py` and `pico_minify.py` (`c5e9977`, 2026-11-25); RegPack's
`shapeShifter.js` (`a710c19`, 5.0.4). Terser's `scope.js` and Closure Compiler's `RenameVars` /
`ShadowVariables` were read through web fetches and mirrors. Read only through pages or summaries:
GLSL Shader Shrinker (README), Packify, JSCrush, pnginator, js13k guides. Not read: yosshin's
"PC 4K Intro minify tips" (the PDF couldn't be converted to text here), Laturi's source (a macOS exe
packer, out of scope like Crinkler), and the 1.5.0 pull request of Shader Minifier that changed its
function renaming (release notes only).

## 1. Summary

- **One real gap: the letters themselves.** Every renamer read here chooses *which* letters the
  names use: Terser/UglifyJS, Shader Minifier and shrinko8 order the alphabet by how often each
  character appears in the rest of the code; Pakettic lets a variable take *any* of the 26 lower-case
  letters; Shader Minifier picks each name by an n-gram model of the text around its uses. Manchego's
  shader names are a ranking onto a fixed alphabet `a`–`z`, `A`–`Z` (the i-th symbol takes the first
  free name): the search moves which symbol gets which letter, never which letters are used.
- The evidence that letters matter is in our own data: keeping INCENDIUM's hand-picked one-letter
  names beats freeing them by 40 bytes at 1M steps (EXPERIMENTS.md, Names). The 4K examples use
  19–26 different upper-case one-letter names (feenikslintu, INCENDIUM), letters that are rare
  elsewhere in the page; shrinko8 drops upper case altogether when it aims at compressed size.
- Everything else in these tools Manchego already does, does better (exact cost, search instead of
  fixed rules), or tried and dropped (#define aliases, nesting reassignments, uniform moves, LAHC,
  annealing, a cheaper cost). Roadroller, RegPack, JSCrush and Packify target a different decoder
  and carry nothing over for the search; no bootstrap read here beats the 201-byte header.
- Proposed, by bytes per hour: (1) a frequency-ordered alphabet as the start, (2) lower-case
  two-letter names before upper case, (3) the alphabet as part of the searched state (a letter-swap
  move), then smaller spelling choices from Pakettic and Shader Minifier. Nothing here speeds the
  cost up.

## 2. Per tool

### Pakettic (vsariola) — Manchego's model

Links: [repository](https://github.com/vsariola/pakettic),
[changelog](https://github.com/vsariola/pakettic/blob/main/CHANGELOG.md).

**Mechanism.** The Lua cart is parsed to a tree; an initial minification renames every name to
`z, y, x, …` (base-26 from `z` down, skipping reserved words). The search (`optimize.py`) is DLAS
(history 5, margin 0), LAHC (history 500) or annealing (1 → 0.1), over a queue of `-q 12`
candidates costed in parallel processes. Each candidate is the parent with **one mutation drawn
uniformly from the list of every possible mutation in the tree** (`rand.choice(mutations)`). The
cost is the whole cart compressed by Zopfli at `-z0` by default (1 iteration, no block splitting;
the changelog says "nearly as good as -z2 but much faster"), and the written cart uses the same
level. The mutations, all of them:

| Mutation | Manchego |
|---|---|
| comparison flip `a<b` → `b>a` (all six) | yes (polish; JS sites) |
| swap the right operands of two links of a left-leaning `+`/`-` or `*`/`/` chain (`a+b-c` → `a-c+b`); swap the leftmost operand with the right one for `+ * & \| ~` | only operand flips of one operator; chains only with a `#reorder` term annotation |
| `a*a` ↔ `a^2` (when both sides are equal) | by hand (`#alternative`) |
| fold a binary op of two integer literals | always, in the passes (no choice) |
| swap alternative 0 with alternative i of a `--\|` group | yes |
| swap two statements of a `--{ }` group (no dependency analysis) | yes, with dependency analysis, and found automatically |
| one-line `load'…'` vs `function()…end` | no analogue |
| `for a,b,1` ↔ `for a,b` | no analogue (`i++` / `i+=1` / `++i` is the nearest) |
| all strings in single or double quotes (one global toggle) | per string (JS sites), no global move |
| hexadecimal ↔ decimal integers (one global toggle) | exponent spellings only |
| **rename: names a and b trade places everywhere, where b is any of the 26 lower-case letters, used or not** | **no: a ranking onto the first free names** |
| the same for `goto` labels | — |
| swap two data chunks (PNG-like carts) | page order is a FUTURE.md item |

Not in Pakettic: dependency analysis, consistent start, polish, walks, local name scopes,
overloading, clones, heat. Its `--target-size` stops at a size.

**What transfers.** Already done or tried: DLAS with history 5 (EXPERIMENTS: longer histories
worse), LAHC and annealing (lost), the uniform choice of mutation (EXPERIMENTS: "Uniform moves",
much worse where names matter), the queue (Manchego's 4 with walks, measured), a cheap compressor
level in the search (EXPERIMENTS: quality 9/10 rank badly; BROTLI.md: stock passes 2 and refining
100 against 3/1000, 6.9 bytes worse at equal time on INCENDIUM). **New:** renaming to *any* letter,
including one not used yet (section 3, E3); global toggles (quotes) as group moves; automatic chain
reorders where they are exact (E6).

### Roadroller (lifthrasiir)

Links: [repository](https://github.com/lifthrasiir/roadroller),
[wiki: Preparation](https://github.com/lifthrasiir/roadroller/wiki/Preparation).

**Mechanism.** A JS packer whose decoder ships with the page: logistic context mixing of up to 12
sparse byte-context models (orders up to 9) with a bytewise rANS coder, the compressed data as
6-bit characters on the first line and a decoder fitted to the input on the second, both meant to
go through DEFLATE afterwards. Preparation for JS tokenizes, strips whitespace, models strings
separately, and replaces the most common identifiers and keywords by unused bytes
("abbreviations", ranked by `length × (count − 1)`; the number used is a searched parameter; a
greedy set cover decides where spaces must go). `Packer.optimize` searches the *model*, not the
code: each scalar parameter (`modelRecipBaseCount`, `modelMaxCount`, `numAbbreviations`,
`precision`, `recipLearningRate`) by a five-point bracketing search, one after another; the context
selectors by annealing (temperature × 0.99 per step, acceptance `exp(Δ/6T)`). **Cost:** the model's
exact code length (the sum of −log₂ p, no stream written) plus an estimate of the second line's
DEFLATE size by a one-pass greedy/lazy LZ77 with Huffman counts (`deflate.mjs`, "roughly zlib -5"),
plus 35 bytes and a correction for 7-bit characters.

**What transfers.** Little. The decoder is fixed for us (the browser's Brotli), so there is no
model to fit; Manchego already sweeps the encoder's own settings (EXPERIMENTS: Brotli encoder).
Costing without writing the stream saves only the 1% Brotli spends writing. The DEFLATE estimate is
a surrogate of the kind that failed (EXPERIMENTS: quality 9 screening). The abbreviation step is a
dictionary transform, which with a fixed Brotli decoder would need a decoder in the page (see
JSCrush). Its advice to put everything in one script and recompress with ADVZIP/ECT is already
Manchego's shape (one page, the strongest encoder settings found). Status: not applicable.

### Shader Minifier (laurentlb, Ctrl-Alt-Test)

Links: [repository](https://github.com/laurentlb/Shader_Minifier),
[transformations](https://github.com/laurentlb/Shader_Minifier/blob/master/TRANSFORMATIONS.md),
[releases](https://github.com/laurentlb/shader-minifier/releases).

**Mechanism.** Fixed rewrites, then renaming; no search. Its compression tests use Crinkler's
`ApproximateModels4k` (a context-mixing estimate), not an LZ coder.

Renaming (`renamer.fs`, `namemodel.fs`):
- First every identifier becomes a unique placeholder; then the printed text (all shaders, joined)
  gives **character counts, and the name list is the 53 letters `a–z A–Z _` sorted by how often each
  appears in the rest of the text**, then two-letter names.
- **Context renaming** (one shader, and since 1.3.3 several): each identifier, in declaration
  order, takes the one-letter name, among *all* still available, that an order-3 n-gram model of
  the text predicts best: the bits of each use's character and of up to 3 characters after it,
  with the model's estimate mixed from contexts of 0–3 characters (`p ← (m+p)/(n+1)`). The model is
  updated after each choice. Ties go to the alphabetically first name. Struct fields have one
  namespace.
- Older strategies kept in the code: first available name (frequency), and *bijective* renaming
  (same source name → same new name, so identical code in different files stays identical).
- **Shadowing:** on entering a function, names of outer symbols the body doesn't use become
  available, so locals reuse global names.
- **Overloading:** a function takes the name of an earlier function with other signatures whenever
  one exists (chosen by the model), so few function names are used. 1.5.0 changed the function
  renaming and reported 80–100 bytes on an 8K intro after compression.

Rewrites relevant to us: commutative reorder `x*(y*z)` → `y*z*x`, sums re-associated;
comma bodies (with a note that they don't always shrink the compressed size); consistent swizzle
set; merge adjacent declarations of one type; *group* declarations (hoist `int c;` to the first
`int` declaration of the block, `--move-declarations`); augmented operators ("negligible impact on
the size after compression"); reassignment merging (`d=min(d,a);d=min(d,b);` → `min(min(d,a),b)`);
variable reuse; `while` → `for` and moving the statement before a loop into its init or the last
statement of its body into its increment; vector constructor simplifications; inlining.

**What transfers.** Done: shadowing (a function's locals take names its body's module references
don't hold), overloading, consistent swizzles, comma bodies (a choice, not a rule), merged adjacent
declarations, variable reuse, inlining measured by compressed size. Tried and dropped: nesting
reassignments as a fixed rule (EXPERIMENTS: "Nesting `x=f(x,a);x=f(x,b);`: 5 bytes worse"),
reassociation (`x-(y-z)`: no gain). The n-gram idea was tried for a different purpose (EXPERIMENTS,
Names: "a distinct k-gram count as the cost" to restore scrambled names: as good as clones from a
lucky start, start-dependent). **New:** the frequency-ordered alphabet (E1), choosing letters at
all (E3), a predictability model to pick each name's letter as a start (E7), and as per-site
choices instead of rules: reassignment merging, declaration grouping, the `for` init/increment
moves (E8).

### GLSL Shader Shrinker (Dean Edis)

Link: [repository](https://github.com/deanthecoder/GLSLShaderShrinker).

**Mechanism.** Fixed rewrites, no search, no compressor in the loop. "GOLF" options: combine
consecutive and single-use assignments, compound operators, rename to single characters "keeping
some original letters", `#define` aliases for common builtins (`smoothstep` → `S`), inlining.

**What transfers.** `#define` aliases: tried, 18–37 bytes worse each (EXPERIMENTS, Shader and script
passes). Initial letters of the source name as the new name: a weak start heuristic; Manchego keeps
the author's one-letter names (`keep_short_names`) and groups locals by source name, which covers
the consistency it gives. Status: done or tried.

### shrinko8 (thisismypassport, PICO-8 / Picotron)

Link: [repository](https://github.com/thisismypassport/shrinko8).

**Mechanism.** Fixed minification with a "focus": tokens, characters or compressed size
(`--focus-compressed`). shrinko8 also has its own PICO-8 compressor (an optimal-ish LZ77 parse
with move-to-front literals), since PICO-8's decoder is fixed but the encoder isn't. Renaming
(`pico_rename.py`):
- **Alphabet:** characters counted over all non-identifier tokens; the identifier characters sorted
  by that count, then the rest. Under `--focus-compressed` the allowed characters are **lower-case
  letters, digits and `_` only: no upper case**, so after the 26 letters come two-letter lower-case
  names. A comment says hard-coding the character set helped more than going by the counts alone.
- **Assignment:** names in alphabet order; each name goes to *as many* compatible locals as possible
  (most-used first), then one global and one member. Locals go first because that "seems to usually
  increase compression".
- Avoids names starting with `b`/`x` where they follow a `0` (they would need a space).
- Under `--focus-compressed`, if/while short forms are either all used or all not used (a
  consistent spelling, like our consistent start).

**What transfers.** Name reuse across locals and consistency: done (first free name per function,
source-name groups, clones; the consistent start). **New:** no upper case, or upper case only after
the lower-case two-letter names (E2); the frequency alphabet (E1).

### Terser / UglifyJS

Link: [`lib/scope.js`](https://github.com/terser/terser/blob/master/lib/scope.js).

**Mechanism.** `base54`: the leading characters `a–z A–Z $ _` and the digits are each sorted by
their count in the printed output, counting the output with +1 and the names about to be mangled
with −1 (`compute_char_frequency`); names are generated in that order. Variables take names in the
order the mangler collects them (scope order), not by use count. No compressor in the loop.
[Oxc's mangler](https://docs.rs/crate/oxc_mangler/latest/source/src/base54.rs) (which Manchego runs
first) uses a static alphabet ordered by character frequency in a corpus (`e`, `t`, `n`, …) and
assigns slots greedily by scope liveness.

**What transfers.** Manchego's script names start from Oxc's and the search may give a variable any
name (`JsRename`, an index into all short names), so the script side already chooses letters. The
shader side doesn't (E1, E3).

### Closure Compiler

Links: [compilation levels](https://developers.google.com/closure/compiler/docs/compilation_levels),
`RenameVars` and `ShadowVariables` (read through
[mirrors](https://www.javatips.net/api/google-closure-compiler-master/src/com/google/javascript/jscomp/ShadowVariables.java);
the file is no longer in the current repository's tree).

**Mechanism.** `RenameVars` assigns the shortest names to the most-referenced variables (ties by
order of appearance). `ShadowVariables` lets a local shadow an outer variable's name "only if this
increases the number of occurrences" of that name, so fewer distinct names appear. `AliasStrings`
notes in its source that gzip prefers strings *not* aliased (repeats within the window are cheap),
the same finding as our `#define` aliases and "one long literal repeated".

**What transfers.** All done in kind: locals ranked by use at the start, shadowing, no aliasing.

### RegPack (Siorki), JSCrush (Aivo Paas), Packify (Ben Alman)

Links: [RegPack](https://github.com/Siorki/RegPack), [JSCrush](http://www.iteral.com/jscrush/),
[Packify](https://github.com/cowboy/javascript-packify).

**Mechanism.** Self-extracting dictionary packers for js1k: repeated substrings are replaced by
unused characters, greedily by gain (RegPack's crusher weighs gain, length and copies), and a short
loop (`for(...)with(_.split(c))_=join(pop())`, or RegPack's regular-expression character class)
expands them. RegPack's preprocessing: **method hashing** for 2D, WebGL and Audio contexts with ten
hash families (`w[x]`, `w[x]+w[y]`, `w[x]+w.length`, `w[x]+w[w.length-1]`, `w[0]+w[x]+[w[y]]`,
`w.substr(x,3)`, …), each scored by the bytes it saves on non-colliding names, the best kept per
context; WebGL constants replaced by their values; properties held in variables (`p='name';o[p]`);
**renaming one-letter variables to letters already used by keywords**, so the code uses fewer
distinct characters; quotes chosen to minimise escapes; `with(Math)`; the init code moved into the
`setInterval` loop. RegPack also has a "thermal viewer" of the compressed bytes.

**What transfers.** The dictionary packers are pointless behind Brotli: the page would be compressed
twice, and Brotli finds the repeats itself. Done: WebGL method aliases (one family, `j[A]+j[B]`,
from TeapotTracer, every letter pair scored and the best compressed; three letters tried and never
won, EXPERIMENTS, Names), WebGL constants as numbers, the heat view. The other hash families give
longer names (`w[x]+w.length` ends in digits) or the same names as ours; low value. RegPack's
"letters already used by keywords" is the same idea as the frequency alphabet (E1).

### js13k zip tricks, pnginator and other bootstraps

Links: [Roadroller wiki](https://github.com/lifthrasiir/roadroller/wiki/Preparation) (ADVZIP
`-z -4 -i 99`, ECT `-z -9`, run both for ~10 bytes more), [subzey's js13k notes on
DEFLATE](https://gist.github.com/subzey/b18c482922cd17693d65) (fewer distinct characters, one quote
style, repeats close together, one file), [js13kGames resources](https://js13kgames.github.io/resources),
[pnginator](https://gist.github.com/gasman/2560551) (JS in a PNG read back through a canvas),
[lifthrasiir's WOFF2 Brotli bootstrap](https://gist.github.com/lifthrasiir/1c7f9c5a421ad39c1af19a9c4f060743).

**What transfers.** The rules ("fewer distinct characters", "one quote style", "repeat, don't
factor out") agree with what Manchego measured or does: the consistent start, no aliases, the
frequency alphabet (E1) and a global quote move (E5) are their search-friendly versions.
Recompressors are Manchego's raised encoder limits and its sweep of modes and block sizes. The PNG
and WOFF2 bootstraps and `DecompressionStream` loaders were measured or are larger than the 201-byte
header (EXPERIMENTS, Packaging). Status: done or not applicable.

### Brotli-served and recent web intros

[Felid](https://demozoo.org/graphics/342293/) (Speckdrumm) and
[INCENDIUM](https://github.com/Bercon/incendium) are already in BOOTSTRAP.md's history. The
Assembly 2023 1K [Memories from Pasila Woods](https://files.scene.org/view/parties/2023/assembly_summer23/1k/memories-from-pasila-woods_by_qma.zip)
used the Brotli trick credited to p01 (2022) with a small Node server. No other public packer for
Brotli-served WebGL/WebGPU intros turned up in searches of GitHub, pouet and scene.org; the newest
public one found is Manchego itself.

## 2b. Techniques

| Technique | Who does it | Manchego does it? | Tried? |
|---|---|---|---|
| Search over semantics-preserving spellings, compressor as the cost | Pakettic | yes | — |
| DLAS / LAHC / annealing as acceptance | Pakettic | DLAS | LAHC, annealing lost (EXPERIMENTS, Search) |
| One mutation drawn uniformly over all sites | Pakettic | no (weighted kinds) | yes, worse ("Uniform moves") |
| Cheap compressor level during the search | Pakettic (`-z0`) | no | yes: quality 9/10 rank badly; stock Brotli limits lose at equal time |
| **A name may take any letter, used or not** | Pakettic, Shader Minifier | script: yes; shaders: no (first free name) | no — E3 |
| **Alphabet ordered by character frequency** | Terser, UglifyJS, Shader Minifier, shrinko8, Oxc (static) | no (`a–z A–Z`) | no — E1 |
| **No upper case before two-letter lower case** | shrinko8 (`--focus-compressed`) | no | no — E2 |
| Name chosen by an n-gram model of its uses | Shader Minifier | no | related: k-gram count to restore names (EXPERIMENTS, Names) — E7 |
| Most-used symbols get the first names | Closure, shrinko8 | yes (start ranks by use; search) | — |
| Locals shadow unused outer names | Shader Minifier, Closure | yes | — |
| Aggressive function overloading | Shader Minifier | yes | — |
| Same source name → same new name across shaders | Shader Minifier (bijective) | yes (groups by source name; common part) | — |
| One name for as many locals as possible | shrinko8 | yes in effect (first free per function, groups) | — |
| Keep the source's initial letter | GLSL Shader Shrinker | partly (`keep_short_names`) | freeing kept letters: 40 bytes worse |
| Letters already used by keywords | RegPack | no | — E1 covers it |
| Comparison and commutative flips | Pakettic, Shader Minifier | yes (polish, JS sites) | in the walks: worse than in the polish |
| Re-associating `+ -` / `* /` chains | Pakettic | only `#reorder` terms | `x-(y-z)`: no gain — E6 for exact types |
| `a*a` ↔ `a^2` generated alternative | Pakettic | by hand | — see [lit_rewriting.md](lit_rewriting.md) |
| Constant folding | all | always | folding `PI*2` into a new literal worse — fold-or-not choice untested |
| Quote style, one global choice | Pakettic, RegPack, subzey's rules | per string | — E5 |
| Hex ↔ decimal | Pakettic | exponent forms only | — |
| Comma bodies | Shader Minifier (rule) | a choice | group move in the start: no gain |
| Consistent swizzle set | Shader Minifier | a global choice | — |
| Merge adjacent declarations | Shader Minifier, GLSL Shader Shrinker | always | — |
| Group (hoist) declarations of one type | Shader Minifier | no | — E8 |
| Reassignment merging | Shader Minifier, GLSL Shader Shrinker | no | as a rule: 5 bytes worse — E8 as a choice |
| `for` init/increment absorbing statements | Shader Minifier | not found | — E8 |
| Augmented operators | Shader Minifier, GLSL Shader Shrinker | always | — |
| Inlining by compressed size | Shader Minifier (rule) | `inline-multi`, measured | — |
| Variable reuse | Shader Minifier | `reuse` | — |
| `#define` aliases | GLSL Shader Shrinker | no | 18–37 bytes worse |
| String / keyword aliasing | Closure (`AliasStrings`), Roadroller (abbreviations) | no | Closure notes gzip prefers no aliasing |
| WebGL method hashing | RegPack (10 families), TeapotTracer | one family, every letter pair | 3 letters, unique mode: worse |
| GL constants as numbers | RegPack | yes | — |
| `with(Math)` | RegPack | `with` for the context only | — low value |
| Dictionary self-extractor | JSCrush, RegPack, Packify | no | not applicable behind Brotli |
| Fitting a context-mixing model per input | Roadroller | no | decoder fixed; encoder settings swept |
| Cost as model entropy, no stream written | Roadroller | no | writing is 1% of a call |
| Surrogate DEFLATE estimate | Roadroller | no | surrogates failed (quality 9, heat credit) |
| Heat / thermal view of compressed bytes | RegPack, gzthermal | yes (report) | heat-targeted moves: removed |
| Recompressing with several strategies, keep the best | ADVZIP, ECT | both modes, all block sizes, raised limits | per-page settings: FUTURE |
| One file, no per-file overhead | js13k | yes | — |
| PNG / WOFF2 / `DecompressionStream` bootstraps | pnginator, lifthrasiir, js1k | `.cmd` metadata block | WOFF2 +250, `DecompressionStream` +190 at best |

## 3. Proposed experiments

Ranked by expected bytes per hour of work. Each start heuristic is first measured with
`--no-search` builds (deterministic, no seed noise), then fresh 20k-step builds of the nine examples
on three seeds (27 builds), as in FUTURE.md's short-term plan: a total under about 10 bytes is no
effect, and a result needs more builds won than lost.

**E1. A frequency-ordered alphabet for the shader names.** *Hypothesis:* names drawn from letters
that are already common on the page (in keywords, builtins, swizzles, the script) are cheaper as
literals and make more matches than `a, b, c, …`; every renamer read here does this. *How:* in
`short_names()` / `names_for()` (`src/glsl/program.rs`), build the single letters (and the first
character of longer names) per build, sorted by their count in the page printed with renamed names
left out (Terser's +1/−1 counting), ties alphabetical; the search's moves are unchanged. Keep the
script's names as they are (they already take any letter). *Expected:* a few bytes per 4K example,
maybe 20–50 over 27 builds; nothing on the 1K examples, which use few names. *Cost:* 1–2 hours plus
the builds. *Falsified by:* `--no-search` pages no smaller in total and the 27-build total within
±10 bytes. Caveat from shrinko8's source: counting alone helped less than a fixed lower-case set.

**E2. Lower-case two-letter names before upper case.** *Hypothesis:* upper-case letters appear
almost nowhere else in the page (feenikslintu and INCENDIUM use 26 and 19 of them as one-letter
names, 270–280 uses each), so as literals they may cost more than a second lower-case letter that
matches. *How:* three alphabets in the same harness as E1: `a–z` then `aa…` with no upper case
(shrinko8), upper case after the two-letter names, and upper case ordered by its count on the page
(E1). *Expected:* only the examples with more than ~26 module names change (feenikslintu, INCENDIUM,
newton_protocol, knits_n_sips); 0–20 bytes each. *Cost:* 1 hour on top of E1. *Falsified by:* the
same rule as E1, per variant.

**E3. The alphabet in the searched state.** *Hypothesis:* the best letters depend on the page and
on each other, which no fixed order captures; Pakettic's rename to any letter is the move
Manchego's shaders lack. *How:* add a permutation of the 52 one-letter names (`letters`) to
`SearchState`; `apply_names` maps name index n < 52 through it. A new move kind swaps two entries
with at least one among the letters in use: with an unused letter this renames every symbol holding
the used one (Pakettic's move); with two used letters it trades them in every scope at once, which
rank moves can't. Add it to the quick polish as single moves (52 × used letters). Start from E1's
or E2's order, whichever won. Test from the 50k checkpoints for 20k steps (seven 4K examples, three
seeds), then fresh 20k builds. *Expected:* more than E1 if letters matter as much as the
`keep_short_names` result suggests (40 bytes on INCENDIUM at 1M steps); likely 0–10 bytes per 4K
example. *Cost:* 4–8 hours (state, checkpoint format, polish, tests). *Falsified by:* no gain over
E1's start at equal steps; the move's acceptance rate near zero after the start.

**E4. Pinned letters as the start.** Cheap variant to read E3's result against: a build where
`keep_short_names` keeps the author's letters but the rest follow E1. Only INCENDIUM and the hand-
named examples change. 0.5 hours. Falsified by no difference from E1.

**E5. A global quote move in the consistent start.** *Hypothesis:* one quote style everywhere
(Pakettic's toggle, subzey's and RegPack's rules) repeats more than per-string choices the walks
set one at a time. *How:* a group move in the consistent start: every script string with no quote
inside it set to `'`, then `"`, then `` ` ``. *Expected:* 0–3 bytes; the pages have few strings
outside the shaders, and the alternatives group moves in the start found nothing (EXPERIMENTS).
*Cost:* 1 hour. *Falsified by:* `--no-search` pages unchanged.

**E6. Automatic chain reorders where exact.** *Hypothesis:* Pakettic's swap of the right operands
of two links in a `+`/`-` or `*`/`/` chain gives orders the operand flips can't (`a+b-c` →
`a-c+b`). *How:* for integer and boolean chains in GLSL/WGSL and integer-only JS chains (where
reordering is exact), turn each chain of three or more terms into a found `#reorder` term group, like
the author's; floats stay with the annotation. *Expected:* small: intros compute mostly in floats.
*Cost:* 3–4 hours. *Falsified by:* few such chains on the nine examples (count them first, no
build needed), or no change at 20k.

**E7. A predictability model to choose each name's letter in the start.** Shader Minifier's
order-3 n-gram model picks, symbol by symbol, the letter whose uses and the 3 characters after them
are most predictable. Only meaningful once E3 makes letters part of the state; then a `--no-search`
comparison against E1's start, and 20k builds if the start is smaller. *Expected:* a few bytes at
best: starts matter (the consistent start, clones) but the k-gram cost for names was start-
dependent (EXPERIMENTS, Names). *Cost:* 4–6 hours. *Falsified by:* the start no smaller than E1's.

**E8. Shader Minifier's rewrites as choices.** Reassignment merging (`d=min(d,a);d=min(d,b);` →
`d=min(min(d,a),b);`), declaration grouping, and moving a statement into a `for` loop's init or
increment, each as a hidden Choice per site rather than a rule, as the comma bodies and int
constructor arguments already are. The fixed nesting rule lost 5 bytes, which says the choice is
site-dependent, not that it never pays. *Expected:* a few bytes per 4K example. *Cost:* 4–8 hours
(the printer, the tree's Choice nodes, parse-back checks). *Falsified by:* the polish leaving every
new choice at its original option on the 27 pages.

**Not proposed:** other WebGL hash families (longer names), dictionary self-extractors, Roadroller's
model search, its DEFLATE estimate as a surrogate, the PNG bootstraps. None of the tools read here
has a cheaper exact cost or a speed idea Manchego hasn't measured: Pakettic's speed comes from a
weak compressor setting that it also writes with, which BROTLI.md measured against.

## 4. Lines for REFERENCES.md

Under "Earlier packers":

```
- Le Brun, L. et al. [Shader Minifier](https://github.com/laurentlb/Shader_Minifier). A GLSL/HLSL
  minifier for 4K and 64K intros: fixed rewrites, function overloading, names that shadow unused
  globals, a name alphabet ordered by character frequency and each name chosen by an order-3 n-gram
  model of its uses. Source of the alphabet and letter-choice experiments.
- Edis, D. [GLSL Shader Shrinker](https://github.com/deanthecoder/GLSLShaderShrinker). Fixed GLSL
  rewrites, including the `#define` aliases that cost bytes after Brotli.
- thisismypassport. [shrinko8](https://github.com/thisismypassport/shrinko8). A PICO-8 minifier
  with a compressed-size focus: lower-case-only names in order of character frequency, each name
  given to as many locals as possible, short forms used all or none.
- Kang, S. (lifthrasiir) (2021). [Roadroller](https://github.com/lifthrasiir/roadroller). A JS
  packer with a context-mixing decoder fitted to the input by bracketing and annealing, costed by
  the model's code length. Not applicable to a fixed decoder.
- Siorki. [RegPack](https://github.com/Siorki/RegPack). A js1k dictionary packer: WebGL/2D method
  hashing with ten hash families, renaming to letters already used by keywords.
- Paas, A. [JSCrush](http://www.iteral.com/jscrush/) and Alman, B. [Packify](https://github.com/cowboy/javascript-packify).
  Self-extracting dictionary packers; pointless behind Brotli.
```

Under "Related optimisers" (or a new "Name mangling" heading):

```
- Terser / UglifyJS. [base54](https://github.com/terser/terser/blob/master/lib/scope.js): mangled
  names from an alphabet sorted by the characters' frequency in the rest of the output.
- Google. Closure Compiler `RenameVars` and `ShadowVariables`: shortest names to the most-referenced
  variables; a local shadows an outer name only if that adds uses of it.
```

Under "Compression and the page":

```
- subzey. [Notes on DEFLATE for js13k](https://gist.github.com/subzey/b18c482922cd17693d65):
  fewer distinct characters, one quote style, repeats close together.
- Westcott, M. (Gasman). [pnginator](https://gist.github.com/gasman/2560551). JS in a PNG read
  back through a canvas: the older self-extracting route for browser intros.
```
