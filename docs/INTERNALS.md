# How Manchego works

The build step by step, what it writes, the report, the code and the tests.

- [The build](#the-build): [sources](#1-sources), [one program](#2-one-program), [shader passes](#3-shader-passes), [size search](#4-size-search), [page](#5-page), [compression and bootstrap](#6-compression-and-bootstrap)
- [Outputs](#outputs)
- [The report](#the-report)
- [Code](#code)
- [Tests](#tests)

## The build

### 1. Sources

The project file (`manchego.yaml`, [SETTINGS.md](SETTINGS.md)) names the page, the script (one part, or several) and the shader parts. Each shader part is assembled from its files: `/*@DEBUG*/` and `/*@DROP*/` blocks are dropped and the tokens of `parameters.yaml` are filled in.

### 2. One program

The intro's shaders are minified as a single program: an optional `common` part (code shared by all shaders, which goes in the page once) and one part per fragment shader (WGSL: per shader module), named in the project file (for example `scene`, `music`, `post`). Shared functions are kept once and get the same short name in every shader.

### 3. Shader passes

The passes rewrite the parsed tree (`src/glsl/`). WGSL is parsed into the same tree by `src/wgsl/`; [WRITING_INTROS.md](WRITING_INTROS.md#webgpu) says what differs. In order: `dce`, `inline`, `simplify`, `inline-multi`, `inline-locals`, `reuse`, `float-loops` and `rename`. [opt.skip_passes](SETTINGS.md#optskip_passes) lists what each does.

`simplify` and `dce` are repeated until nothing changes. `inline-multi`, `inline-locals` and `float-loops` are greedy: every candidate is measured, and kept where the compressed page gets smaller. `rename` gives short names, which the search below chooses.

Every printed program is parsed again and must give the same tree.

### 4. Size search

`src/search/` looks for the page that compresses smallest.

#### The choices

All of them are valid by construction:

- **Module-scope names:** their ranking. The i-th symbol takes the first free short name; functions may share a name through overloading.
- **Local names and struct fields:** each function's locals, and the field names. With `clone_names` the locals may start grouped by [where the code repeats](#names-from-clones).
- **Declarations:** their order (declare before use).
- **Statements:** the order inside runs of independent ones.
- **Alternatives:** which one of an expression or of statements to print (`(x*x /*| sq(x) */)`, `/*@ALTERNATIVE*/`).
- **Comma bodies and swizzle letters:** `xyzw` / `rgba` / `stpq`. WGSL has no comma bodies, and `xyzw` / `rgba`.
- **Letters:** which ones the shaders' one-letter names use. Two letters trade places everywhere (`opt.letter_moves`).
- **WebGL arguments:** values that a call takes alike ([below](#webgl-arguments)).
- **Object keys:** their order in the script's object literals.
- **Script variables:** their names, [together with the shader's](#the-scripts-names).
- **WebGL aliases:** the choice of letters, among the most promising ([Page](#5-page)).

[opt.skip_moves](SETTINGS.md#optskip_moves) has the full table of moves and turns each of them off.

#### WebGL arguments

The [annotations of WebGL calls](ANNOTATIONS.md#webgl-calls) stand for a call whose arguments may be others for the same result. `page/webgl_calls.rs` writes the call, on the context or bare inside `with`, with one more argument, `WEBGL_ANNOTATED`, that marks it until the names are given (`drop_webgl_with`). It also refuses such a call written out. `js_sites/webgl_arguments.rs` makes a choice of each argument of a marked call.

Unmarked calls on the context get one kind of choice: a literal that WebIDL converts to a boolean (`depthMask`, `colorMask`, `sampleCoverage`, the `transpose` of `uniformMatrix*fv`, `normalized`) may be `0` or `!1`, `1` or `!0`. The context is a variable the script sets once, from the one `getContext` for WebGL, and uses only as `g.name` and `with(g)`.

#### Names from clones

With [`clone_names`](SETTINGS.md#optclone_names) the locals are also grouped by where the code repeats, found without the compressor (`search::clones`). The program is printed with the searched locals masked, equal runs of 6 tokens link the locals at the same places, and linked locals are clustered into groups that share a name.

The search starts from the smallest of the groupings (by source name, per function, by clones). Its restarts (`experimental.restart`) try other clusterings, each with a seed of its own.

#### The script's names

Two names trade places everywhere, or two variables trade names where their scopes allow it. The search starts from the script's own names (Oxc's when `opt.js.minify` is on).

Oxc's semantic analysis finds the variables, which names are off limits (globals the script uses, keywords) and which variables must not share a name: their scopes nest, and they may be live together. Two that never are, a buffer used up before the first program is made, say, may have one name (`js_live.rs`). Only `var`s, parameters no inner function names, and globals are looked at. A function passed or stored may run at any call or later, so what it reads stays live, and the liveness has to hold in every order the search may give the statements. A script with `try`, `switch`, `this`, `arguments`, `window`, classes, `async` or patterns shares nothing. These keep their names:

- variables named in a shorthand property (`{a}`);
- all of them in a script with `eval`, or a `with` on anything but the WebGL context;
- without `opt.js.minify`, top-level variables, since the HTML may name them (`onclick="f()"`).

`opt.skip_moves: [js_names]` turns the renaming off.

#### The cost

A candidate costs the bits of its final coding (`search.cost: coded`, `src/search/coded.rs`). The written file is a coding of our own of the page ([BROTLI.md](BROTLI.md#the-written-files-own-coding)), so the search looks for a page and its coding together.

- **Carried over.** Each state keeps its page's coding. A candidate's page differs from its parent's in a few places: the copies outside them stay, the edited stretches are parsed again by what each symbol costs in the parent, and the exact size of the new stream is the cost. That takes under a millisecond.
- **Better codings on the way.** A move that leaves the page as it was parses a few random stretches again instead, so the coding improves while the page does.

With `output.server: zip` the cost is the page's bits packed with [PPMd](PPMD.md), which has one coding of a page per order and so nothing to carry over. `src/ppmd/` counts them from the candidate's first change on, and not at all for a candidate [guessed](PPMD.md#the-guess) to be too big.

#### The search, step by step

1. **The consistent start.** First a greedy descent over group moves only: flips that put one operand on the same side of an operator everywhere (`x*.5`, `y*.5` rather than `x*.5`, `.5*y`), and sorts of every run of independent statements by one rule shared across functions and shaders. Repeated code then comes out the same, which walks that change one part at a time rarely reach.
2. **Names of their own.** The rankings give each symbol the first free name, so two locals of a function never share one and a function's locals always take the first letters its module names leave. From here on each symbol has a name of its own (`search::given`), any one its scopes allow: two symbols conflict only where one would hide a use of the other. A symbol takes a name that is in use by a chain: the ones in its way take its old name, and so on, which always ends in valid names.
3. **The polish** greedily tries single changes and wide moves until none helps:
   - every single flip of operand order, alternatives, comma bodies, swizzle letters and alias choice, and every letter trade;
   - every pair swap of the rankings and orders (module names, local name groups, fields, the script's names, declarations, statements in a run);
   - every relocation (a declaration moved to another place, a script variable given another name, and with `local_group_moves` a local moved to another name group or to one of its own).
4. **The walks** anneal, one a thread, each on a seed of its own: a candidate that costs more than the current state is taken with a chance that falls with the difference and with the temperature. They come in rounds. Each goes on from the best few ends of the one before, at a lower temperature. The first round of a small page, up to 2 KB packed, has eight starts instead of one: beside the polished one, seven with other clone groups, shuffled ranks, declarations and statements in another order and another set of swizzle letters, each made consistent (`SearchState::start_over`). A start decides which valley the walks end in, above all by the letters the swizzles share with the names. From 200k steps, the ends of each round get a short final stage first ([the written file's own coding](BROTLI.md#the-written-files-own-coding)): the best by that go on, with the codings it found. A walk's cost is a little above what the written file will be, by an amount that varies as much as close ends do. Every other walk keeps apart the script variables that may share a name only because they are never live together, as does the polish before; from the last round on all may share.
5. **The polish** again, after the last round.
6. **The last polish** (`search::last`) goes by the size the page would be written at. The best state's coding gets three quarters of the final stage. Then every single change of the polish, the consistent start's flips of one operand everywhere and all the script's joins (`,` or `;`) at once are costed as in the walks, but only to pick the 128 likeliest. Each of those gets a final stage of its own, a short and cool one (`recode::touch_up`), and its size with codes chosen closely. They come 32 at a time, and the best of each 32 is kept if it makes the page smaller. It ends after two rounds in a row that find nothing.
7. **Spare bytes** (`src/spare.rs`, `opt.spare_bytes`). On the page the search found, a space between two tokens or the zero of `.5` and `1.` is put in wherever the coding gets smaller by it: a copy runs on, or a literal costs less. The page is only taken if its markup, its parsed scripts and its shaders' tokens are the same, and if it is smaller than the page without these bytes, the coding of both improved as long. Then the page's end (`src/ending.rs`): the dictionary has words with `</script>` in them that also hold a script's last `}` or `)()`, a semicolon, line breaks or the start of a tag that never ends. The one that makes the page smallest takes the place of the plain end. Last the markup (`src/markup.rs`): tags and attributes in other cases, attributes in another order, in quotes or after a line break, and a `style`'s declarations in another order or with a space more, as long as a browser makes the same elements of it. It leaves alone what a browser or a script can tell apart: text, values, the page's first tag's name, the order of declarations where one property is given twice or stands for another, and all of it where a script reads the markup back (`innerHTML`, `getAttribute`, `cssText`).

A seed and a number of walks give the same page on any number of threads.

#### The walks' moves

- **Orders.** A move in an order (the declarations, the statements of a run, the module names' ranking, the fields, a script reorder group) makes two places trade, or half the time moves one to the other's place and shifts the ones between. Some of the moves are drawn from the polish's.
- **Renames the page asks for** (`search::links`). The coding says where each copy ends, and often it ends at two names that differ. Half the steps draw 32 renames, guess from the parent's coding what each costs (its literals, the copies it breaks and joins), and cost the one guessed best. Another 15% rename names that are copied from each other together. The ZIP's walks do the same with a guess of their own ([PPMD.md](PPMD.md#the-guess)), for a quarter of the steps, and stretches alike in the page in place of copies.
- **Moves by what they cost** (`search::odds`). Each round of walks starts with every change that is no rename (orders, operands, choices, commas, locals given way: up to a few thousand) costed on each state the round starts from. Half of the steps that aren't such renames draw from these, a move that costs 8 bits more a third as often. What a move costs changes little over a round. The ZIP's walks don't: it makes their WebGPU pages bigger.
- **A local or its value** (`search::inlines`). Each use of a shader local used twice or more prints its name or its value, where the two are the same to the bit. The declaration goes when no use prints the name.

#### The search at Brotli's cost

With `search.cost: brotli` each candidate is compressed with Brotli quality 11, in the generic mode only.

- **Costs** are the `.cmd`'s bits without the zero bits that pad the stream's last byte, cached by a 128-bit hash of the page (`--debug no-cost-cache` goes without; the build prints the hit rate). A call stops after its first parse pass when its predicted cost is clearly above what the walk would accept ([search.early_stop](SETTINGS.md#searchearly_stop)).
- **Walks** are DLAS (diversified late acceptance search), independent, walk i on seed `search.seed` + i, each with its own queue and threads. Worker threads cost a queue of candidates, and results come back in queue order, so a seed always gives the same search. A move that changes nothing visible is drawn again from the same seeded generator, up to 3 times. After each quarter of its steps a walk quick-polishes its best and goes on from it.
- **The polish** is quick (single changes, on the smallest walk) or wide (all of the above, on the three smallest; from 100k steps, [search.polish](SETTINGS.md#searchpolish)). Then the changes that worsen the page least are each made and polished again ([search.mildest_ascent](SETTINGS.md#searchmildest_ascent)).

### 5. Page

`src/page/` and `src/js.rs`:

- **The script.** Its `DEBUG` and `DROP` blocks are resolved. With `opt.js.minify: true` Oxc then compresses it and renames its variables, top level included, and `gl.CONSTANT` (WebGPU: `GPUBufferUsage.STORAGE` and the other flag constants) becomes its number. Without it the script is kept as written, except that a WebGPU script's flag constants still become numbers. Either way the top-level `var`, `let` and `const` then lose their keyword (`opt.js.drop_top_level_vars`, a function's locals keep theirs).
- **Several script parts** ([SETTINGS.md](SETTINGS.md#several-script-parts)) are joined with a marker between them (`page::PART`), a `debugger` statement while Oxc has the script. Oxc doesn't join or move statements across it, no run of statements or declarations goes over it, and for the liveness of variables it is a place where any waiting callback may run. Once the names are given, the script is cut there and each part goes in its element.
- **The shaders.** The minified ones go in place of their markers, and comments and whitespace are stripped (a token-level stripper that leaves template literals alone).
- **WebGL aliases.** The context's methods get short aliases (not for WebGPU) with TeapotTracer's trick, `for(j in g)g[j[A]+j[B]]=g[j]`, written where the script has `CODE_WEBGL_ALIASES` ([how the letters are chosen](WRITING_INTROS.md#webgl-aliases)).

### 6. Compression and bootstrap

- **The stream.** The page is compressed with Brotli at quality 11, with a 64 KB window, in both encoder modes and all block sizes. The smallest stream, or the coding the search ended with, is then made smaller by changing its parse, block types, context maps and codes (`src/recode/`, [BROTLI.md](BROTLI.md#the-written-files-own-coding)), and decoded to check that it is the page.
- **The encoder** is rust-brotli 9.1.5 with a small patch (`vendor/brotli`, through `[patch.crates-io]`): three limits of quality 11's search that are constants in the crate are parameters, [`brotli:`](SETTINGS.md#brotli) in the project file, beside a few experiments that are off by default. [BROTLI.md](BROTLI.md#past-quality-11) has the defaults.
- **The bootstrap** is `output.server`'s ([BOOTSTRAP.md](BOOTSTRAP.md)). The search's sizes are its `.cmd`'s (`compress::Bootstrap`, set for the process like the encoder setting).
- **The first bytes.** The usual headers of `tcp` (135 bytes) and `tcp_firefox` (142) have no `exit`: `open_stream` rewrites the stream's first bits so that it [ends the batch file](BOOTSTRAP.md#leaving-cmd-without-exit). That of `http` (191) has a NUL of its own and leaves the stream as it is. None of the three takes a stream with a CR LF or LF CR in it, and `compress_page` then has the encoder write the page as another stream of the same size (`Bootstrap::refit`, `recode::another`: small changes of the parse until no pair is left).
- **Other entries.** `output.bootstrap: cmd_safe` also writes `<name>_safe.cmd`, and `none` writes the bare stream as `<name>.html.br` instead of the `.cmd` ([output.bootstrap](SETTINGS.md#outputbootstrap)).

## Outputs

In the project's `output.dir` (`--clean` empties it first, and refuses when it holds a file of the project):

| File | |
|---|---|
| `<name>.cmd` | the intro: the page, packed with Brotli or PPMd, behind the bootstrap; its size is checked against `budget`. Started from a console, it closes that console if its header ends in `exit` (those of `tcp`, `tcp_firefox` and `http` over 8191 bytes) |
| `<name>.html.br` | instead of the `.cmd`, with `output.bootstrap: none`: the Brotli stream alone, for a compo that serves the compressed page itself (with `Content-Encoding: br`); its size is checked against `budget`. A build writes one of the two and deletes the other |
| `<name>_launch.cmd` | beside the `.html.br`: double-click it to watch the intro without a web server. It is a batch file with the command of [the safe bootstrap](BOOTSTRAP.md#the-safe-bootstrap), which serves the `.br` beside it and opens the browser. It finds the `.br` by its own name, so rename the two together. If something fails, its console stays open with the message. Not part of the entry or the budget |
| `<name>_safe.cmd` | with `output.bootstrap: cmd_safe`: the same page behind the header of `output.server: safe`, which returns to the console it was started from (a build without it deletes an old one) |
| `<name>_uncompressed.html` | the minified page, byte for byte what is compressed and the `.cmd` unpacks to: one line, plus the line break after `<html>` (`<html>` and a line break is a word in Brotli's built-in dictionary; a ZIP's page has no `<html>`) |
| `<name>_report.html` | the packed page to read and explore, in one offline file: pretty printed (the viewer's own line breaks and indents, apart from the page's own whitespace, which is marked) or raw, syntax coloured per region (markup, script, each shader part), each short name with the name it had in the source (shader names, the script's variables, uniforms, WebGL methods behind their aliases; show the short ones, the source's or both), a find box, the sizes, and a tooltip on every byte. See below |
| `data/` | everything else, rewritten whole by each build (the rows below); the build and `--clean` empty the folder rather than delete it, so an Explorer window open on it stays open |
| `data/heat.md`, `lines.tsv`, `names.tsv` | the report's heat map and source map as text, for grep or for an AI asked what takes the space: `heat.md` has the totals, the packed bytes per region and per source file (with what comes from no source line and the stream's own headers and codes, so they add up to the packed page), and the 50 costliest source lines and names; `lines.tsv` every source line with its bytes (file, line, bytes, its two parts: in literals and copied, or with PPMd missed and guessed; the page bytes, the text); `names.tsv` the page's tokens grouped by text and original name, costliest first (uses, stream bytes, bits per use, the share Brotli codes as literals, the file:lines they come from) |
| `data/debug.html` | the page with the script's `/*@DEBUG*/` blocks kept |
| `data/ref_debug.html` | the debug page with the shaders only parsed and printed (no passes): a reference for checking that the passes keep every pixel |
| `data/<part>.glsl` … | per shader part the assembled source (`<part>.glsl`), the final code readable with original names in comments (`<part>.pretty.glsl`) and as in the page (`<part>.min.glsl`); `.wgsl` for WebGPU; the templated script (of several script parts, each as `<part>.js`) |
| `data/search.svg` | the size over the search's steps (searched builds) |
| `data/history.csv` | with `--debug history`: the search's best and current cost over steps and seconds |
| `data/build.log` | what the build found and decided: passes, walks, sizes, files ([`--verbose`](SETTINGS.md#--quiet-and---verbose) prints it) |

## The report

`<name>_report.html` is the packed page and what is known about its bytes, with the project's files.

### The window

It holds 1 to 3 panes side by side (keys `1` to `3`); by default three: the page, the page raw in the heat (narrower: 2/5, 1/5, 2/5 of the width) and *Source: follows the selection*.

- **What a pane shows:** the page (pretty or raw, coloured by syntax, by the heat or plain), one of the project's files with line numbers, or *Source: follows the selection*, the file the selection comes from (with buttons for the other files it reaches).
- **Widths:** drag the bars between the side panel and the panes, or between two panes, to resize them. A double click gives back the default widths, and the widths are saved with the rest of the view.
- **The side panel:** the menu button (☰, key `m`) hides or shows it.
- **On a narrow screen** (a phone, up to 760 px) the report shows one pane, the side panel is a drawer that the menu button opens, the build's numbers and buttons are at the top of the drawer, and a tap on a token shows its tooltip.

A click selects a token and a drag a range, in the page or in a file, and every pane marks the selection and scrolls to it: select code in the page and the file, line and tokens it came from light up; select a line in a file and you see what it became. A weaker, dashed mark is an approximate link.

### The heat

The heat is the bits the written stream spends on each byte (`heat.rs`), with the copies and dictionary words as layers.

- **In a heat pane** the tooltip says how Brotli coded the bytes whether those layers are on or not: a copy's source, a dictionary reference's word and transform, and each one's bits split into its command symbol, distance symbol and extra bits; for a token coded otherwise, the dictionary words that could have coded it. Every tooltip in the page gives the source's name.
- **In a file,** *Heat* colours each token by the bits per byte of what it became, puts each line's cost (bytes of the stream) in a gutter and dims the tokens that aren't in the page: the `@ALTERNATIVE` branches not chosen, dead code, parentheses the passes dropped.
- **With `output.server: zip`** the heat is PPMd's (`heat::trace`, which codes the page once more and keeps every byte's prediction), and the layers and the side panel's search say how PPMd got to each byte: [PPMD.md](PPMD.md#in-the-report).

**Brotli's dictionary** is in the report too (its 13,504 words and 121 transforms, 150 KB). The side panel's search tells whether one dictionary reference can code a text, and how: every word and transform (a prefix, a suffix, upper case, bytes cut off) that give it, and the words that contain it; a click finds the word in the page.

### Links to the source

The links (`map.rs`) come from matching tokens, not from tracking them through the compiler. Each region of the page is aligned with a readable print of the same code (the shaders with their names restored, the readable script), and that print is matched with the source files by **seed and extend**:

1. Runs of three tokens anchor a match where they occur in the sources (preferring the one that goes on from the previous match and the part's own files).
2. Matches grow while the tokens agree.
3. Tokens found once in the sources match where they are.
4. What's left between two matches in the same file is spread over the source tokens between them (approximate).

So reordered declarations and statements and inlined functions keep their links. Numbers compare by value and strings by their contents. A value put in for a token (`1920` for `P_W`, the music string) also links to its entry in `parameters.yaml` and to the constants it names. The examples' tests check that at least 90% of every page's code links to a file (they have 93% to 100%).

### The costliest source lines

The side panel lists the source lines by what they cost in the packed page (`lines.rs`): the bytes, the line's text, and a bar whose bright part is literals and whose faded part is copies and dictionary words (with PPMd, the bytes it missed and those it guessed). A click selects what the line became and shows the line in its file. `data/heat.md` has the same list.

Each token of the page counts once: on the line its link leads to, or on none. A token of several bytes counts whole on that line, and a value from `parameters.yaml` counts where the code uses it, not on its entry. Under the list is what comes from no line, per region (whitespace, generated code such as the alias loop, tokens without a match; a click selects them in the page), and the stream's headers and codes. All of it adds up to the packed page's size in the header.

A cheap line may have paid for others: the first use of a text is spelled out, and later ones copy it.

### The source's names

The names come from aligning each region's tokens with a print of the same code that keeps the source's names: the shaders printed with their names restored, and the script as the build makes it but minified without renaming (Oxc's mangler off), without the alias loop and with the methods' full names (each script part with its own element). Where the two print the same tokens they are zipped, otherwise a weighted longest common subsequence pairs them. The shader parts are found in the page by building it once more with a marker character around each part's code.

### The project in the report

The report holds every file the build read (`manchego.yaml`, `parameters.yaml`, the markup, the script, the shader files and templates), the command line that matters to a rebuild (without the project file, the output folder and the export's options), the packer's version and the project's commit (`<hash>-dirty` with changes not committed, counted as `git describe --dirty` does).

*Export project* downloads them as `<name>-project.zip`, with `REBUILD.txt` holding the command, so a report served on the web is enough to rebuild the intro.

### Its data

`report/mod.rs` writes the page, its tokens (each with a kind, a region and the soft whitespace the pretty print puts before it), its regions, the header's sizes and layers. A layer says something about byte ranges of the page, as one of four kinds the viewer draws:

- `names`: the source's name of a span, shown as a box after it or in its place.
- `spans`: labelled ranges that may overlap, as a tint, stronger where more of them cover a byte, every label in the tooltip. The find box is one: Enter and Shift+Enter, or its arrows, step through its matches, each becoming the selection.
- `bytes`: a value per byte, as a heat map with a legend.
- `contexts`: PPMd's prediction of each byte.

A new visualization adds a layer with `Report::add_layer`; only a new way of drawing needs a new entry in `viewer.js`'s `LAYER_KINDS`.

The data is written compactly: tokens as lengths (they cover the text in order), the heat to two decimals (three below 1), the viewer's script minified by Oxc (`js::minify_plain`). INCENDIUM's report is about 830 KB, the dictionary included, and 740 KB for a ZIP, which has no use for the dictionary.

## Code

| Module | |
|---|---|
| `src/main.rs` | the command line |
| `src/log.rs` | the build log (`data/build.log`) |
| `src/build/` | the build, all in memory: the passes and the start state (`mod`), the search and the polish (`search`), the pages, the `.cmd` and the report (`output`) |
| `src/annotations/` | the annotations in the page (`mod`), the script (`script`) and the shaders (`shader`) |
| `src/api.rs` | WebGL 1, WebGL 2 or WebGPU: the shading language, the context names for the aliases and the shaders' version line |
| `src/project/` | the project file (`config`, `mod`), the command line's `--key value` settings (`overrides`), `parameters.yaml` and its expressions (`values`), source assembly (`sources`) |
| `src/glsl/` | `parse/` (the preprocessor, the tokenizer, the lists of words, the parser), `print` (minimal and pretty, alternatives, print choices), `ast` (arena tree), `tree` (what the passes share: replacing nodes, functions and their blocks), `resolve` (scopes, overloads), `types`, `effects`, `dec` (exact decimals for folds); the passes `dce`, `inline`, `fold`, `simplify/` (its rewrites by what they change: `locals`, `loops`, `calls`, `assign`, `wgsl`), `reuse`; `minify` runs them and the greedy passes |
| `src/wgsl/` | WGSL `parse`, `print` (WGSL's parenthesis rules, `f(a<b,c>d)` kept from reading as a template), `names` (keywords, reserved words, predeclared names) and the WGSL tests |
| `src/search/` | `state` (the searched state), `analysis` (what is fixed about the program), `runs` (the independent statement runs), `choices` (the print choices), `moves` (the kinds of moves and their keys), `mutate` (the random moves), `pairs` (the polish's wide moves), `edits` (the moves' changes in the tree), `names` (the short names, as numbers), `printed` (the declarations' texts with holes for the names, kept from candidate to candidate), `clones` (clone naming), `coded` (the search at the final coding), `given` (each symbol's own name), `links` (the renames the page's copies ask for, and the guess of a rename's cost), `odds` (the other moves drawn by what they cost), `last` (the last polish), `inlines` (a local or its value), `optimizer` (the walks, each over its own thread pool), `polish`, `checkpoint` (walk states saved and resumed), `profile` (`--debug profile`) |
| `src/page/` | the page's assembly (`mod`), the page with places for the searched names and code (`template`), JavaScript stripping (`strip`), WebGL aliases (`aliases`) and the browsers' property orders (`orders`) |
| `src/js.rs`, `src/webgl_constants.rs`, `src/webgpu_constants.rs` | the script minifier (Oxc), the WebGL constant table and the WebGPU flag constants |
| `src/js_assigned.rs` | which of the script's variables always have a value before they are read, so that their declaration may go |
| `src/js_live.rs` | which of the script's variables are never live together, so that they may have one name |
| `src/js_sites.rs` | the places in the minified script the search may change: statement runs, operands, commas, literals, object keys; in `js_sites/`, the arguments of WebGL calls that may be others |
| `src/page/webgl_calls.rs` | the annotations that stand for a WebGL call, and the error for such a call written out |
| `src/compress/` | the page's bytes, its costs and the written stream (`mod`); rust-brotli driven directly, byte-identical to the stock writer, and its setting `brotli:` (`encoder`); a per-thread pool of the encoder's tables that skips the clearing the encoder doesn't need (`pool`); the `.cmd`s (`bootstrap`) |
| `src/recode/` | the written file's own coding: a stream read into its choices (`read`), the symbols a command is sent as (`symbols`), the static dictionary (`dictionary`), its exact size and the stream (`meter`, `tally`, `codes`), the smallest codes with their descriptions (`finest`), codes held while the counts change (`held`), the context maps (`maps`), the cheapest parse of a window (`parse`), the changes that make it smaller (`state`, `search`), the page parsed again as a whole at the end (`whole`), and a coding carried over to an edited page (`follow`) |
| `src/spare.rs` | the spaces and zeros put into the found page |
| `src/ending.rs` | the found page's end as a word of the dictionary |
| `vendor/brotli` | rust-brotli 9.1.5 with more encoder parameters, and faster for the same streams (`vendor/brotli/MANCHEGO.md`) |
| `src/ppmd/` | PPMd variant I, the compressor of `output.server: zip`: the model (`model`), a page's size at an order or its stream (`coder`), the size of a variant of a page from its first change on (`packer`), a guess of it from counts alone (`guess`), and how each byte was coded, for the report (`trace`) |
| `src/zip.rs` | the ZIP `.cmd`: its two headers, the CRC, and the cost of a page in one |
| `src/heat.rs` | the bits the written stream spends on each byte of the page, read from the stream |
| `src/plot.rs` | `data/search.svg` |
| `src/report/` | `<name>_report.html`: the page cut into tokens per region (`lex`), the pretty print's soft whitespace (`layout`), the source's names by aligning the page with a print that keeps them (`align`), which source token each page token came from (`map`: seed and extend, `links`), what each source line costs (`lines`), the heat's layers (`layers`), the bootstrap explained (`bootstrap`), the build's report (`intro`), its heat and links as text for `data/` (`data`); the viewer is `viewer.html` / `.css` / `.js`, put in the file with the data |
| `src/export/` | `--export` / `--video`: the clock script put in front of the page (`shim.js`), Chrome DevTools over a WebSocket (`cdp`), the browser, a local server for the page and the audio, ffmpeg |
| `tests/examples.rs` | every example built end to end (below) |
| `tests/zip.rs` | the same for `output.server: zip`: every example's `.cmd` unpacked by Windows' `tar.exe` to exactly its page |
| `tools/process_examples.py` | builds every example but `minimal` with its own search settings and gathers each `.cmd`, report and uncompressed page into `build/site/` with `index.html` and `index.json`; times and sizes go to `build/process_examples/timings.csv`. Steps `clean`, `build`, `gather` can run alone; it refuses to run with uncommitted changes (`--force`). `--walks 4` gives a smaller machine the files of a 32-thread one at the default settings. `.github/workflows/build_and_deploy.yml` runs it on each push to `main` and publishes `build/site/` on GitHub Pages |
| `src/bin/brotli_probe.rs` | measurements of the encoder on fixed pages for encoder changes (`cargo run --release --bin brotli_probe`): `alloc`, the bytes a call allocates, zeroes and fills; `streams`, a digest of 3276 streams of a fixed corpus, for showing that an encoder change keeps every stream; `sizes`, pages compressed with chosen encoder settings; `recode`, the written file's last stage on each page's smallest stream; `follow`, codings carried over to edited pages against the encoder's own streams |
| `tools/encoder_probe.py` | the encoder settings on the examples' unsearched pages and the final pages of checkpoints, through `brotli_probe sizes` |
| `tools/search_bench.py` | the search benchmark: K seeds per configuration at equal steps, one walk each (`--steps`, for all or per configuration), one CSV row per run; prints mean, sd, min, the hit rate and expected time to a target size, and paired differences between configurations |
| `tools/shader_check.py` | runs built pages in headless Chrome and prints the errors of their WebGL and WebGPU shaders; a folder checks every build under it |
| `tools/arms_bench.py` | paired builds of experiment arms, fresh or resumed from checkpoints: the totals, the paired differences and the sign split against a baseline |
| `tools/polish_bench.py`, `tools/prune_bench.py` | the wide polish against the same time in steps; the walks pruned to their best half (both for `search.cost: brotli`) |
| `tools/bench.py` | what the benchmarks share: the examples, step counts, a timed build, the results file a rerun goes on from |
| `tools/checkpoint_builds.sh`, `tools/queue_run.sh` | fresh builds with checkpoints for `--resume`; a restartable queue of benchmark commands |
| `tools/webgl_order.html` | records a browser's WebGL property orders for the aliases |
| `tools/make_logos.py` | the logo's smaller sizes |

Dependencies: `brotli` (rust-brotli), `num-bigint` / `num-traits` / `num-integer` (exact literal folding), `serde` / `serde-saphyr` (the project file), `serde_json` (the project file's untyped values, DevTools and the report), `brotli-decompressor` (the dictionary and its transforms, for the report), `oxc` (the script minifier), `tungstenite` and `base64` (DevTools, for exporting), `ctrlc` (stopping a search early), `mimalloc` (the allocator; `--no-default-features` leaves it out). The tests also use `naga` (wgpu's shader compiler) to validate WGSL.

### Building for other machines

`cargo build --release` builds Manchego for your own CPU (`target-cpu=native` in [.cargo/config.toml](../.cargo/config.toml)), so the binary may not run on other machines. To build one that will, set `RUSTFLAGS="-C target-cpu=x86-64-v2"`.

## Tests

`cargo test --release` runs everything in about a minute:
- **The examples** (`tests/examples.rs`): every example built with `--no-search` must give its page in `tests/snapshots/` byte for byte, and its `.cmd` size; so must a short, deterministic search of `minimal`. Short searches with annotations, uniform moves, moves turned off and names kept, and on two more examples, must succeed and never come out bigger. After a change meant to change the output, `MANCHEGO_BLESS=1 cargo test --release --test examples` rewrites the snapshots: check the diff.
- **The parser** (`src/glsl/parse_tests.rs`): the preprocessor, the tokenizer, the parser and the resolver, as tables of source and print or error.
- **The pictures** (`src/glsl/pixel_tests.rs`): shaders drawn in a headless Chrome or Edge as written, after the passes and after random moves of the search, with the script's lookups renamed: the pixels must be the same.
- **The passes** (`src/glsl/pass_tests.rs`): `dce`, `simplify`, `inline`, `reuse` and the greedy passes' rewrites one rule at a time, as tables of statements and result. `PROBE_IN=cases.txt PROBE_PASSES=dce,simplify cargo test --lib probe_cases -- --nocapture` prints rows for new cases (`parse_tests::probe` and `wgsl::tests::probe` do the same for the parsers); check each before adding it.
- **The program** (`tests/cli.rs`): the command line run on copies of `minimal`: what it refuses, the files each kind of build writes and takes away, `--clean`, checkpoints and `--resume`.
- **The export** (`src/export/mod.rs`): its checks, its server and the frames it writes, against a DevTools that isn't a browser.
- **In a browser** (`src/export/browser_tests.rs`, `src/report/viewer_tests.rs`, `src/build/parts_tests.rs`): a small intro recorded as frames, audio and video, the export's shim, the report's viewer clicked through, and a page of several script parts that does the same as written, unsearched and searched. They need Chrome or Edge (and ffmpeg for the video), and check nothing where there is none.
- Unit tests next to the code: the search state, the page, the stripper, annotations, the project file, types, compression.
- **No shaders:** the tests compare pages but don't compile their shaders. After a change to the passes or the search's moves, run `tools/shader_check.py` on searched builds.

CI also runs the tests with integer overflow and debug assertions checked, which a release build leaves out: set `CARGO_PROFILE_RELEASE_OVERFLOW_CHECKS=true` and `CARGO_PROFILE_RELEASE_DEBUG_ASSERTIONS=true` for the same. `cargo audit` checks `Cargo.lock` against the known security advisories there. CI's Rust version is `RUST` in [build_and_deploy.yml](../.github/workflows/build_and_deploy.yml), the same as `rust-version` in Cargo.toml: change both together.

`cargo clippy --release --all-targets -- -D warnings` must be clean too (CI runs it before the tests). Cargo.toml's `[lints]` adds to the defaults: no `unsafe` code, no leftover `dbg!` / `todo!`, and the pedantic lints that catch wasted work or dead parameters (redundant clones, needless collects, `&mut` never used mutably, `Result` that can't fail, `self` never used) rather than style. `git config core.hooksPath .githooks`, once per clone, runs it and the format check below before every push ([.githooks/pre-push](../.githooks/pre-push)); `git push --no-verify` skips it.

`cargo fmt` formats the code, in the style [rustfmt.toml](../rustfmt.toml) sets: lines up to 140 characters. It leaves comments' line breaks alone; keep them within 100. CI fails on code that isn't formatted (`cargo fmt --all -- --check`). If that check fails right after `cargo fmt`, run it once more: a comment's alignment can take two passes.

A commit that only formats code goes into [.git-blame-ignore-revs](../.git-blame-ignore-revs), and `git blame` looks past it. GitHub reads the file by itself; a clone needs `git config blame.ignoreRevsFile .git-blame-ignore-revs` once.

Coverage of all of it, in about 14 minutes on 32 threads ([cargo-llvm-cov](https://github.com/taiki-e/cargo-llvm-cov)):
```
RUSTC_BOOTSTRAP=1 cargo llvm-cov --release
```
`--lib --test cli` after it leaves out the example builds. In PowerShell, set `$env:RUSTC_BOOTSTRAP=1` first, and remove it after. It lets the stable compiler take `coverage(off)`, which the innermost loops of `src/recode/` have (`cfg(coverage_nightly)`, which other builds don't set): a counter in every iteration keeps the compiler from making SIMD of them, and one test then takes minutes instead of seconds. Without it the same command works, but takes hours. Give a new loop of that kind the attribute too.

The WGSL tests (`src/wgsl/tests.rs`) round-trip WGSL, run the passes on small programs and on INCENDIUM, and validate every output with naga, including INCENDIUM templated as its script does and after random search moves. naga doesn't take storage pointer parameters yet (`unrestricted_pointer_parameters`, which browsers have), so that one validation error is allowed.
