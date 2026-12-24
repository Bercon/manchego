# How Manchego works

The build step by step, what it writes, the report, the code and the tests.

## The build

1. **Sources.** The project file (`manchego.yaml`, [SETTINGS.md](SETTINGS.md)) names the page, the script and the shader parts. Each shader part is assembled from its files: `/*@DEBUG*/` and `/*@DROP*/` blocks are dropped and the tokens of `parameters.yaml` are filled in.
2. **One program.** The intro's shaders are minified as a single program: an optional `common` part (code shared by all shaders, which goes in the page once) and one part per fragment shader (WGSL: per shader module), named in the project file (for example `scene`, `music`, `post`). Shared functions are kept once and get the same short name in every shader.
3. **Shader passes** on the parsed tree (`src/glsl/`; WGSL is parsed into the same tree by `src/wgsl/`, see WebGPU in [WRITING_INTROS.md](WRITING_INTROS.md#conventions) for what differs):

   | Pass | What it does |
   |---|---|
   | `dce` | folds constants, drops dead branches and loops, code after `return`, unused locals and everything no `main` reaches |
   | `inline` | inlines functions called once (as an expression, as statements, or through `out` parameters) |
   | `simplify` | typed rewrites (GLSL has no implicit conversions): zero terms, literal chains, literal vector arithmetic, swizzle constructors, exact builtins, `if (c) return a; return b;` to `?:`, single-use locals, constant calls, `x = x + e` to `x += e`, ... repeated with `dce` until nothing changes |
   | `inline-multi` | inlines a function called from several places where the compressed page gets smaller (greedy, every candidate measured) |
   | `inline-locals` | substitutes a local used several times where the compressed page gets smaller |
   | `reuse` | a dead local takes over a later local of the same type (fewer declarations) |
   | `float-loops` | makes an `int` loop counter a `float` where the compressed page gets smaller, so `float(i)` becomes `i` (WGSL: `var i=0` becomes `var i=0.`, `f32(i)` becomes `i`, and `i++` becomes `i+=1`, since `++` takes only integers) |
   | `rename` | short names, chosen by the search below |

   Every printed program is parsed again and must give the same tree.
4. **Size search** (`src/search/`). These are the choices it searches, all valid by construction:
   - the ranking of the module-scope names (the i-th symbol takes the first free short name; functions may share a name through overloading)
   - each function's local names and the struct field names. With `clone_names` the locals may start grouped by where the code repeats, found without the compressor (`search::clones`, [EXPERIMENTS.md](EXPERIMENTS.md#names)): the program is printed with the searched locals masked, equal runs of 6 tokens link the locals at the same places, and linked locals are clustered into groups that share a name. The search starts from the smallest of the groupings (by source name, per function, by clones), and its restarts try other clusterings, each with a seed of its own
   - the order of declarations (declare before use)
   - the order inside runs of independent statements
   - which alternative of an expression or of statements to print (`(x*x /*| sq(x) */)`, `/*@ALTERNATIVE*/`)
   - comma bodies and swizzle letters (`xyzw` / `rgba` / `stpq`; WGSL: no comma bodies, `xyzw` / `rgba`)
   - which letters the shaders' one-letter names use: two letters trade places everywhere (`opt.letter_moves`)
   - the key order of the script's object literals
   - the script's variable names, together with the shader's: two names trade places everywhere, or two variables trade names where their scopes allow it. It starts from the script's own names (Oxc's when `opt.js.minify` is on). Oxc's semantic analysis finds the variables, which names are off limits (globals the script uses, keywords) and which variables must not share a name (their scopes nest). Variables named in a shorthand property (`{a}`) keep their names, and a script with `eval`, or a `with` on anything but the WebGL context, keeps all of them. Without `opt.js.minify`, top-level variables keep their names too, since the HTML may name them (`onclick="f()"`). `opt.skip_moves: [js_names]` turns this off
   - the WebGL alias choice, among the most promising letter choices (see the aliases below)

   **The cost.** A candidate costs the bits of its final coding (`search.cost: coded`, `src/search/coded.rs`). The written file is a coding of our own of the page ([BROTLI.md](BROTLI.md#the-written-files-own-coding)), so the search looks for a page and its coding together.
   - *Carried over.* Each state keeps its page's coding. A candidate's page differs from its parent's in a few places: the copies outside them stay, the edited stretches are parsed again by what each symbol costs in the parent, and the exact size of the new stream is the cost. That takes under a millisecond.
   - *Names of their own.* The rankings give each symbol the first free name, so two locals of a function never share one
     and a function's locals always take the first letters its module names leave. From the coded search's start each symbol
     has a name of its own (`search::given`), any one its scopes allow: two symbols conflict only where one would hide a use
     of the other. A symbol takes a name that is in use by a chain: the ones in its way take its old name, and so on, which
     always ends in valid names.
   - *Renames the page asks for* (`search::links`). The coding says where each copy ends, and often it ends at two names
     that differ. Half the steps draw 32 renames, guess from the parent's coding what each costs (its literals, the copies
     it breaks and joins), and cost the one guessed best. Another 15% rename names that are copied from each other together.
   - *A local or its value* (`search::inlines`). Each use of a shader local used twice or more prints its name or its value,
     where the two are the same to the bit. The declaration goes when no use prints the name.
   - *Better codings on the way.* A move that leaves the page as it was parses a few random stretches again instead, so the coding improves while the page does.

   With `output.server: zip` the cost is the page's bits packed with [PPMd](PPMD.md), which has one coding of a page per order and so nothing to carry over. `src/ppmd.rs` counts them from the candidate's first change on.

   **The search.**
   - *The consistent start.* First a greedy descent over group moves only: flips that put one operand on the same side of an operator everywhere (`x*.5`, `y*.5` rather than `x*.5`, `.5*y`), and sorts of every run of independent statements by one rule shared across functions and shaders. Repeated code then comes out the same, which walks that change one part at a time rarely reach.
   - *The polish* greedily tries every single flip of operand order, alternatives, comma bodies, swizzle letters and alias choice, every letter trade, every pair swap of the rankings and orders (module names, local name groups, fields, the script's names, declarations, statements in a run) and every relocation (a declaration moved to another place, a script variable given another name, and with `local_group_moves` a local moved to another name group or to one of its own), until none helps. It comes before the first round and after the last.
   - *The walks* anneal, one a thread, each on a seed of its own: a candidate that costs more than the current state is taken with a chance that falls with the difference and with the temperature. They come in rounds. Each goes on from the best few ends of the one before, at a lower temperature.
   - *Moves.* A move in an order (the declarations, the statements of a run, the module names' ranking, the fields, a script reorder group) makes two places trade, or half the time moves one to the other's place and shifts the ones between. Some of the moves are drawn from the polish's.

   A seed and a number of walks give the same page on any number of threads.

   **The search at Brotli's cost** (`search.cost: brotli`) is the one of earlier versions: each candidate is compressed with Brotli quality 11, in the generic mode only.
   - *Costs* are the `.cmd`'s bits without the zero bits that pad the stream's last byte, cached by a 128-bit hash of the page (`--debug no-cost-cache` goes without; the build prints the hit rate). A call stops after its first parse pass when its predicted cost is clearly above what the walk would accept ([search.early_stop](SETTINGS.md#searchearly_stop)).
   - *Walks* are DLAS (diversified late acceptance search), independent, walk i on seed `search.seed` + i, each with its own queue and threads. Worker threads cost a queue of candidates, and results come back in queue order, so a seed always gives the same search. A move that changes nothing visible is drawn again from the same seeded generator, up to 3 times. After each quarter of its steps a walk quick-polishes its best and goes on from it.
   - *The polish* is quick (single changes, on the smallest walk) or wide (all of the above, on the three smallest; from 100k steps, [search.polish](SETTINGS.md#searchpolish)). Then the changes that worsen the page least are each made and polished again ([search.mildest_ascent](SETTINGS.md#searchmildest_ascent)).

   What each of these gained is in [EXPERIMENTS.md](EXPERIMENTS.md#search-algorithms).
   **Spare bytes** (`src/spare.rs`, `opt.spare_bytes`). On the page the search found, a space between two tokens or the zero of
   `.5` and `1.` is put in wherever the coding gets smaller by it: a copy runs on, or a literal costs less. The page is only taken
   if its markup, its parsed scripts and its shaders' tokens are the same.
5. **Page** (`src/page/`, `src/js.rs`).
   - The script's `DEBUG` and `DROP` blocks are resolved. With `opt.js.minify: true` Oxc then compresses the script and renames its variables, top level included, and `gl.CONSTANT` (WebGPU: `GPUBufferUsage.STORAGE` and the other flag constants) becomes its number. Without it the script is kept as written, except that a WebGPU script's flag constants still become numbers. Either way the top-level `var`, `let` and `const` then lose their keyword (`opt.js.drop_top_level_vars`, a function's locals keep theirs).
   - The minified shaders go in place of their markers, and comments and whitespace are stripped (a token-level stripper that leaves template literals alone).
   - WebGL methods get short aliases (not for WebGPU) with TeapotTracer's trick, `for(j in g)g[j[A]+j[B]]=g[j]`, written where the script has `CODE_WEBGL_ALIASES`. Every choice of letter indices is scored by the bytes its renamed calls save, the most promising are compressed, and the smallest page wins, which can be no aliases.
6. **Compression and bootstrap** (`src/compress.rs`).
   - The page is compressed with Brotli at quality 11, with a 64 KB window, in both encoder modes and all block sizes. The smallest stream, or the coding the search ended with, is then made smaller by changing its parse, block types, context maps and codes (`src/recode/`, [BROTLI.md](BROTLI.md#the-written-files-own-coding)), and decoded to check that it is the page.
   - The encoder is rust-brotli 9.1.5 with a small patch (`vendor/brotli`, through `[patch.crates-io]`): three limits of quality 11's search that are constants in the crate are parameters, `brotli:` in the project file, beside a few experiments that are off by default. The defaults search harder than the crate's own (passes 3 and refining 1000 against 2 and 100; `--brotli.zopfli_passes 2 --brotli.refine_iterations 100` gives its streams byte for byte): they won against stock on most examples, at 20–25% more time per step ([BROTLI.md](BROTLI.md)). The search at Brotli's cost and the written file use the same setting.
   - The `.cmd`'s bootstrap is `output.server`'s ([BOOTSTRAP.md](BOOTSTRAP.md)). The search's sizes are its `.cmd`'s (`compress::Bootstrap`, set for the process like the encoder setting).
   - `tcp` (default, 135 bytes) and `tcp_firefox` (142): the file is an HTTP response. It starts with a status line and `Content-Encoding:br`, which cmd fails to run or skips, then cmd's command, which the browser ignores, and an empty line, then the stream without its empty metadata block. These headers have no `exit`: `open_stream` rewrites the stream's first bits so that it starts with a CR and a NUL, which end the batch file. A CR LF or LF CR in the stream would make cmd run a part of it, so `open_stream` turns such a stream down (about 1 in 8 at 4 KB), and `compress_page` has the encoder write the page as another stream of the same size (`Bootstrap::refit`, `recode::another`: small changes of the parse until no pair is left). Over 8191 bytes the header is 142 and 149 bytes (`&exit`, the plain stream). PowerShell sends the file over a raw TCP socket on `[::1]:8` (`SendFile`, which then ends the connection and waits for the browser to do the same), after opening the browser there.
   - `http` (201 bytes): the stream starts with an empty metadata block, which decoders skip. The command line is hidden in it: the block's two header bytes are the command line's first two characters (`,` is ignored by cmd and the second character is the block length). PowerShell's HttpListener serves the file itself from byte 0 with `Content-Encoding: br` on `http://[::1]:9999/`.
   - `safe` (317 bytes): one batch line that ends in `exit/b`, then the plain stream. HttpListener serves the file without that line, on `http://localhost:9999/` or the next free port, as `text/html` in UTF-8. Nothing in it is undocumented, and any path works.
   - The headers of 142 (`tcp`), 149 and 201 bytes end in `exit`. Double-clicked that is all they need; started from a cmd prompt, `exit` closes that window too. `output.bootstrap: cmd_safe` also writes `<name>_safe.cmd` with the header of `safe`, which ends in `exit/b` and returns to the prompt.
   - No bootstrap: where the compo takes the compressed page itself as the entry, `output.bootstrap: none` writes `<name>.html.br` instead of the `.cmd`: the stream without its empty metadata block, the rest shifted 7 bits down after the window bit, which saves its last byte 7 times in 8 (checked by decoding it). It must be served with `Content-Encoding: br`. The budget is checked against it.

## Outputs

In the project's `output.dir` (`--clean` empties it first, and refuses when it holds a file of the project):

| File | |
|---|---|
| `<name>.cmd` | the intro: the page, packed with Brotli or PPMd, behind the bootstrap; its size is checked against `budget`. Started from a console, it closes that console if its header ends in `exit` (`http`, and the TCP ones over 8191 bytes) |
| `<name>.html.br` | instead of the `.cmd`, with `output.bootstrap: none`: the Brotli stream alone, for a compo that serves the compressed page itself (with `Content-Encoding: br`); its size is checked against `budget`. A build writes one of the two and deletes the other |
| `<name>_launch.cmd` | beside the `.html.br`: double-click it to watch the intro without a web server. It is the `.cmd`'s command line as a batch file that serves the `.br` with `Content-Encoding: br` and `Content-Type: text/html` and opens the browser. Not part of the entry or the budget |
| `<name>_safe.cmd` | with `output.bootstrap: cmd_safe`: the same page behind the header of `output.server: safe`, which returns to the console it was started from (a build without it deletes an old one) |
| `<name>_uncompressed.html` | the minified page, byte for byte what is compressed and the `.cmd` unpacks to: one line, plus the line break after `<html>` (`<html>` and a line break is a word in Brotli's built-in dictionary; a ZIP's page has no `<html>`) |
| `<name>_report.html` | the packed page to read and explore, in one offline file: pretty printed (the viewer's own line breaks and indents, apart from the page's own whitespace, which is marked) or raw, syntax coloured per region (markup, script, each shader part), each short name with the name it had in the source (shader names, the script's variables, uniforms, WebGL methods behind their aliases; show the short ones, the source's or both), a find box, the sizes, and a tooltip on every byte. See below |
| `data/` | everything else, rewritten whole by each build (the rows below); the build and `--clean` empty the folder rather than delete it, so an Explorer window open on it stays open |
| `data/heat.md`, `lines.tsv`, `names.tsv` | the report's heat map and source map as text, for grep or for an AI asked what takes the space: `heat.md` has the totals, the stream bytes per region and per source file, and the 50 costliest source lines and names; `lines.tsv` every source line with its bytes (file, line, bytes, text); `names.tsv` the page's tokens grouped by text and original name, costliest first (uses, stream bytes, bits per use, the share Brotli codes as literals, the file:lines they come from) |
| `data/debug.html` | the page with the script's `/*@DEBUG*/` blocks kept |
| `data/ref_debug.html` | the debug page with the shaders only parsed and printed (no passes): a reference for checking that the passes keep every pixel |
| `data/<part>.glsl` … | per shader part the assembled source (`<part>.glsl`), the final code readable with original names in comments (`<part>.pretty.glsl`) and as in the page (`<part>.min.glsl`); `.wgsl` for WebGPU; the templated script |
| `data/search.svg` | the size over the search's steps (searched builds) |
| `data/history.csv` | with `--debug history`: the search's best and current cost over steps and seconds |
| `data/build.log` | what the build found and decided: passes, walks, sizes, files ([`--verbose`](SETTINGS.md#--quiet-and---verbose) prints it) |

## The report

`<name>_report.html` is the packed page and what is known about its bytes, with the project's files. The window holds 1 to 3 panes side by side (keys `1` to `3`); by default three: the page, the page raw in the heat (narrower: 2/5, 1/5, 2/5 of the width) and *Source: follows the selection*. Drag the bars between the side panel and the panes, or between two panes, to resize them; a double click gives back the default widths, and the widths are saved with the rest of the view. The menu button (☰, key `m`) hides or shows the side panel. On a narrow screen (a phone, up to 760 px) the report shows one pane, the side panel is a drawer that the menu button opens, the build's numbers and buttons are at the top of the drawer, and a tap on a token shows its tooltip. Each shows the page (pretty or raw, coloured by syntax, by the heat or plain), one of the project's files with line numbers, or *Source: follows the selection*, the file the selection comes from (with buttons for the other files it reaches). A click selects a token and a drag a range, in the page or in a file, and every pane marks the selection and scrolls to it: select code in the page and the file, line and tokens it came from light up; select a line in a file and you see what it became. A weaker, dashed mark is an approximate link.

The heat is the bits the written stream spends on each byte (`heat.rs`), with the copies and dictionary words as layers. In a heat pane the tooltip says how Brotli coded the bytes whether those layers are on or not: a copy's source, a dictionary reference's word and transform, and each one's bits split into its command symbol, distance symbol and extra bits; for a token coded otherwise, the dictionary words that could have coded it. Every tooltip in the page gives the source's name. In a file, *Heat* colours each token by the bits per byte of what it became, puts each line's cost (bytes of the stream) in a gutter and dims the tokens that aren't in the page: the `@ALTERNATIVE` branches not chosen, dead code, parentheses the passes dropped.

With `output.server: zip` the heat is PPMd's (`heat::trace`, which codes the page once more and keeps every byte's prediction), and the layers and the side panel's search say how PPMd got to each byte: [PPMD.md](PPMD.md#in-the-report).

The links (`map.rs`) come from matching tokens, not from tracking them through the compiler: each region of the page is aligned with a readable print of the same code (the shaders with their names restored, the readable script), and that print is matched with the source files by **seed and extend**. Runs of three tokens anchor a match where they occur in the sources (preferring the one that goes on from the previous match and the part's own files), matches grow while the tokens agree, tokens found once in the sources match where they are, and what's left between two matches in the same file is spread over the source tokens between them (approximate). So reordered declarations and statements and inlined functions keep their links. Numbers compare by value and strings by their contents. A value put in for a token (`1920` for `P_W`, the music string) also links to its entry in `parameters.yaml` and to the constants it names. The examples' tests check that at least 90% of every page's code links to a file (93% to 100% today).

**Brotli's dictionary** is in the report too (its 13,504 words and 121 transforms, 150 KB). The side panel's search tells whether one dictionary reference can code a text, and how: every word and transform (a prefix, a suffix, upper case, bytes cut off) that give it, and the words that contain it; a click finds the word in the page.

The report is written compactly: tokens as lengths (they cover the text in order), the heat to two decimals (three below 1), the viewer's script minified by Oxc (`js::minify_plain`). INCENDIUM's is about 830 KB, the dictionary included, and 740 KB for a ZIP, which has no use for the dictionary.

**The project in the report.** The report holds every file the build read (`manchego.yaml`, `parameters.yaml`, the markup, the script, the shader files and templates), the command line that matters to a rebuild (without the project file, the output folder and the export's options), the packer's version and the project's commit (`<hash>-dirty` with changes not committed, counted as `git describe --dirty` does). *Export project* downloads them as `<name>-project.zip`, with `REBUILD.txt` holding the command, so a report served on the web is enough to rebuild the intro.

Its data (`report/mod.rs`) is the page, its tokens (each with a kind, a region and the soft whitespace the pretty print puts before it), its regions, the header's sizes and layers. A layer says something about byte ranges of the page, as one of four kinds the viewer draws: `names` (the source's name of a span, shown as a box after it or in its place), `spans` (labelled ranges that may overlap, as a tint, stronger where more of them cover a byte, every label in the tooltip; the find box is one: Enter and Shift+Enter, or its arrows, step through its matches, each becoming the selection) `bytes` (a value per byte, as a heat map with a legend) and `contexts` (PPMd's prediction of each byte). A new visualization adds a layer with `Report::add_layer`; only a new way of drawing needs a new entry in `viewer.js`'s `LAYER_KINDS`.

The names come from aligning each region's tokens with a print of the same code that keeps the source's names: the shaders printed with their names restored, and the script as the build makes it but minified without renaming (Oxc's mangler off), without the alias loop and with the methods' full names. Where the two print the same tokens they are zipped, otherwise a weighted longest common subsequence pairs them. The shader parts are found in the page by building it once more with a marker character around each part's code.

## Code

| Module | |
|---|---|
| `src/main.rs` | the command line |
| `src/log.rs` | the build log (`data/build.log`) |
| `src/build.rs` | the build: passes, search, polish, pages and `.cmd`, all in memory |
| `src/annotations.rs` | the annotations in the page, the script and the shaders |
| `src/api.rs` | WebGL 1, WebGL 2 or WebGPU: the shading language, the context names for the aliases and the shaders' version line |
| `src/project.rs` | the project file, source assembly, token expressions |
| `src/glsl/` | `parse`, `print` (minimal and pretty, alternatives, print choices), `ast` (arena tree), `resolve` (scopes, overloads), `types`, `effects`, `dec` (exact decimals for folds); the passes `dce`, `inline`, `fold`, `simplify`, `reuse`; `minify` runs them and the greedy passes |
| `src/wgsl/` | WGSL `parse`, `print` (WGSL's parenthesis rules, `f(a<b,c>d)` kept from reading as a template), `names` (keywords, reserved words, predeclared names) and the WGSL tests |
| `src/search/` | `state` (the searched choices), `names` (the short names, as numbers), `printed` (the declarations' texts with holes for the names, kept from candidate to candidate), `clones` (clone naming), `coded` (the search at the final coding), `given` (each symbol's own name), `links` (the renames the page's copies ask for, and the guess of a rename's cost), `inlines` (a local or its value), `optimizer` (the walks, each over its own thread pool), `polish`, `checkpoint` (walk states saved and resumed), `profile` (`--debug profile`) |
| `src/page/` | page templating (`mod`), JavaScript stripping (`strip`), WebGL aliases (`aliases`) and the browsers' property orders (`orders`) |
| `src/js.rs`, `src/webgl_constants.rs`, `src/webgpu_constants.rs` | the script minifier (Oxc), the WebGL constant table and the WebGPU flag constants |
| `src/js_sites.rs` | the places in the minified script the search may change: statement runs, operands, commas, literals, object keys |
| `src/compress.rs` | Brotli (rust-brotli, driven directly with a per-thread pool of the encoder's tables that skips the clearing the encoder doesn't need, byte-identical to the stock writer), the encoder setting (`brotli:`) and the bootstraps |
| `src/recode/` | the written file's own coding: a stream read into its choices (`read`), its exact size and the stream (`mod`, `codes`), the smallest codes with their descriptions (`finest`), codes held while the counts change (`held`), the context maps (`maps`), the changes that make it smaller (`state`, `search`), and a coding carried over to an edited page (`follow`) |
| `src/spare.rs` | the spaces and zeros put into the found page |
| `vendor/brotli` | rust-brotli 9.1.5 with more encoder parameters, and faster for the same streams (`vendor/brotli/MANCHEGO.md`) |
| `src/ppmd.rs` | PPMd variant I, the compressor of `output.server: zip`: a page's size at an order, for a variant of a page from its first change on (`Packer`), and its stream |
| `src/zip.rs` | the ZIP `.cmd`: its two headers, the CRC, and the cost of a page in one |
| `src/heat.rs` | the bits the written stream spends on each byte of the page, read from the stream, and its HTML view |
| `src/plot.rs` | `data/search.svg` |
| `src/report/` | `<name>_report.html`: the page cut into tokens per region (`lex`), the pretty print's soft whitespace (`layout`), the source's names by aligning the page with a print that keeps them (`align`), which source token each page token came from (`map`: seed and extend), the build's report (`intro`), its heat and links as text for `data/` (`data`); the viewer is `viewer.html` / `.css` / `.js`, put in the file with the data |
| `src/export/` | `--export` / `--video`: the clock script put in front of the page (`shim.js`), Chrome DevTools over a WebSocket (`cdp`), the browser, a local server for the page and the audio, ffmpeg |
| `tests/examples.rs` | every example built end to end (below) |
| `tests/zip.rs` | the same for `output.server: zip`: every example's `.cmd` unpacked by Windows' `tar.exe` to exactly its page |
| `tools/process_examples.py` | builds every example but `minimal` with its own search settings and gathers each `.cmd`, report and uncompressed page into `build/site/` with `index.html` and `index.json`; times and sizes go to `build/process_examples/timings.csv`. Steps `clean`, `build`, `gather` can run alone; it refuses to run with uncommitted changes (`--force`). `--walks 4` gives a smaller machine the files of a 32-thread one at the default settings. `.github/workflows/build_and_deploy.yml` runs it on each push to `main` and publishes `build/site/` on GitHub Pages |
| `src/bin/brotli_probe.rs` | measurements of the encoder on fixed pages for encoder changes (`cargo run --release --bin brotli_probe`): `alloc`, the bytes a call allocates, zeroes and fills; `streams`, a digest of 3276 streams of a fixed corpus, for showing that an encoder change keeps every stream; `sizes`, pages compressed with chosen encoder settings |
| `tools/encoder_probe.py` | the encoder settings on the examples' unsearched pages and the final pages of checkpoints, through `brotli_probe sizes` |
| `tools/search_bench.py` | the search benchmark: K seeds per configuration at equal steps, one walk each (`--steps`, or `-e` per configuration), one CSV row per run; prints mean, sd, min, the hit rate and expected time to a target size, and paired differences between configurations |
| `tools/shader_check.py` | runs built pages in headless Chrome and prints the errors of their WebGL and WebGPU shaders; a folder checks every build under it |
| `tools/arms_bench.py` | paired builds of experiment arms, fresh or resumed from checkpoints: the totals, the paired differences and the sign split against a baseline ([EXPERIMENTS.md](EXPERIMENTS.md#comparing-builds)) |
| `tools/polish_bench.py`, `tools/prune_bench.py` | the wide polish against the same time in steps; the walks pruned to their best half |
| `tools/checkpoint_builds.sh`, `tools/queue_run.sh` | fresh builds with checkpoints for `--resume`; a restartable queue of benchmark commands |
| `tools/webgl_order.html` | records a browser's WebGL property orders for the aliases |
| `tools/make_logos.py` | the logo's smaller sizes |

Dependencies: `brotli` (rust-brotli), `num-bigint` / `num-traits` / `num-integer` (exact literal folding), `serde` / `serde_yaml_ng` (the project file), `serde_json` (DevTools and the report), `brotli-decompressor` (the dictionary and its transforms, for the report), `oxc` (the script minifier), `tungstenite` and `base64` (DevTools, for exporting), `ctrlc` (stopping a search early), `mimalloc` (the allocator; `--no-default-features` leaves it out). The tests also use `naga` (wgpu's shader compiler) to validate WGSL.

### Building for other machines

`cargo build --release` builds Manchego for your own CPU (`target-cpu=native` in [.cargo/config.toml](../.cargo/config.toml)), so the binary may not run on other machines. To build one that will, set `RUSTFLAGS="-C target-cpu=x86-64-v2"`.

## Tests

`cargo test --release` runs everything in a few minutes:
- **The examples** (`tests/examples.rs`): every example built with `--no-search` must give its page in `tests/snapshots/` byte for byte, and its `.cmd` size; so must a short, deterministic search of `minimal`. Short searches with annotations, uniform moves, moves turned off and names kept, and on two more examples, must succeed and never come out bigger. After a change meant to change the output, `MANCHEGO_BLESS=1 cargo test --release --test examples` rewrites the snapshots: check the diff.
- **The parser** (`src/glsl/parse_tests.rs`): the preprocessor, the tokenizer, the parser and the resolver, as tables of source and print or error.
- **The passes** (`src/glsl/pass_tests.rs`): `dce`, `simplify`, `inline`, `reuse` and the greedy passes' rewrites one rule at a time, as tables of statements and result. `PROBE_IN=cases.txt PROBE_PASSES=dce,simplify cargo test --lib probe_cases -- --nocapture` prints rows for new cases (`parse_tests::probe` and `wgsl::tests::probe` do the same for the parsers); check each before adding it.
- Unit tests next to the code: the search state, the page, the stripper, annotations, the project file, types, compression.
- **No browser:** the tests compare pages but don't compile their shaders. After a change to the passes or the search's moves, run `tools/shader_check.py` on searched builds.

`cargo clippy --release --all-targets -- -D warnings` must be clean too (CI runs it before the tests). Cargo.toml's `[lints]` adds to the defaults: no `unsafe` code, no leftover `dbg!` / `todo!`, and the pedantic lints that catch wasted work or dead parameters (redundant clones, needless collects, `&mut` never used mutably, `Result` that can't fail, `self` never used) rather than style. `git config core.hooksPath .githooks`, once per clone, runs it before every push ([.githooks/pre-push](../.githooks/pre-push)); `git push --no-verify` skips it.

The WGSL tests (`src/wgsl/tests.rs`) round-trip WGSL, run the passes on small programs and on INCENDIUM, and validate every output with naga, including INCENDIUM templated as its script does and after random search moves. naga doesn't take storage pointer parameters yet (`unrestricted_pointer_parameters`, which browsers have), so that one validation error is allowed.
