# Manchego settings

All of manchego's settings in one place: the keys of the project file (`manchego.yaml`), the sections of `parameters.yaml`, and the command-line options. Each entry says what the setting does, its default, what it changes in the output, and when to use it.

[manchego.template.yaml](../manchego.template.yaml) and [parameters.template.yaml](../parameters.template.yaml) list the same keys with their defaults; tests check them against the code. `manchego --help` lists the options. [INTERNALS.md](INTERNALS.md) explains the build these settings steer.

## Contents

- [How settings work](#how-settings-work)
- [Command line](#command-line): `PROJECT`, `--<setting>`, `--steps`, `--no-search`, `--polish`, `--no-polish`, `--seed`, `--walks`, `--queue`, `--threads`, `--clean`, `--quiet`, `--verbose`, `--debug`, `--checkpoints`, `--checkpoint-every`, `--resume`
- [Project and sources](#project-and-sources): `api`, `budget`, `parameters`, `html`, `js`, `shaders`
- [output](#output): `dir`, `name`, `title`, `bootstrap`, `server`
- [source](#source): `substituted_letters`, `names`, `webgl_context`, `js_pure_calls`
- [opt](#opt): `js.*`, `html.minify`, `skip_passes`, `skip_moves`, `keep_short_names`, `short_name_release`, `group_local_names`, `local_group_moves`, `clone_names`, `literal_spellings`, `spare_bytes`, `letter_moves`, `webgl_aliases`
- [brotli](#brotli): `zopfli_passes`, `zopfli_candidates`, `refine_iterations`; the experiments `splitter_rounds`, `splitter_seed`, `keep_best_pass`, `zopfli_damping`, `context_literal_costs`, `context_map_search`
- [search](#search): `cost`, `steps`, `seed`, `walks`, `queue`, `threads`, `polish`, `mildest_ascent`, `early_stop`
- [experimental](#experimental): `restart`, `strains`, `strain_share`, `mid_polish_letters`
- [export](#export): the `export` section, `--export`, `--video`, `--audio`, `--no-audio`, `--export-frames`, `--headed`, `--chrome`
- [parameters.yaml](#parametersyaml): `constants`, `tokens`
- [Index](#index)

## How settings work

**One file.** The project file says how one intro is built: its sources, what the build may assume and change, the encoder, the search and the export. Running `manchego` in its folder with no options builds it the way the author meant. A rebuild reads that file too.

**Overrides by path.** The command line overrides any key for one run by its path in the file: `--opt.js.minify true`, `--output.dir build2`, `--brotli.zopfli_passes 2`, `--export.fps 30`. The template says what each key holds:
- a list takes comma-separated items, written without brackets, and replaces the file's list (`--opt.skip_passes rename,dce`; an empty value is the empty list);
- a string takes the text as typed;
- anything else is read as YAML: a number, `true` or `false`.

Under `js`, `shaders` and `source.names` the keys are the project's own, so any name goes there (`--source.names.pressure A`). The search's keys also have short forms (`--steps`, `--seed`, `--walks`, `--queue`, `--threads`), and `--no-search` is `search.steps 0`.

**Strict.** The project file rejects an unknown key, a key given twice, a value of the wrong type, a WebGL alias setting with `api: webgpu`, a constant nothing uses and a token the sources don't have. The command line also rejects these:
- an unknown option, or a path the template doesn't have; the error lists the keys that are there;
- a section given without a key;
- an option or path given twice (a shortcut and its path count as one);
- an option that would change nothing: a search option with no search, `experimental.strains` without `experimental.restart`, `opt.short_name_release` without `opt.keep_short_names`, an export option without `--export`, `--video` or `--audio`.

A typo is an error, never a silent default.

**Determinism.** A build is a function of its inputs and its settings, `search.seed` among them. The thread count changes only the speed: candidates are taken in queue order. The default walk count follows the threads, so the rebuild command records the walks a run had.

**The rebuild command.** `<name>_report.html` records the command line, with the walks the run had (with `search.cost: brotli` it reruns the winning walk alone, `--seed K --walks 1`). It leaves out the project file (run it in the project's folder), `--output.dir`, the export, `--clean`, `--quiet`, `--verbose` and `--debug`. A rebuild with the same sources and that command gives the same file.

**Threads.** When `search.walks`, `search.queue` or `search.threads` is set (in the file or on the command line) and walks × queue isn't the machine's thread count, the build warns: some threads idle, or the walks share them. The defaults use every thread they can.

## Command line

```
manchego [PROJECT] [options]
```

### `PROJECT`

Default `manchego.yaml` in the current folder. The project file, or a folder holding one: `manchego examples/incendium`.

### `--<setting> VALUE`

Any key of the project file by its path, for this run (see [How settings work](#how-settings-work)). Recorded in the rebuild command, but `--output.dir` and `--export.*`.

### `--steps N`

Short for `--search.steps`: `20000`, `20k`, `1.5m`, or `inf` (until Ctrl+C).

### `--no-search`

Short for `--search.steps 0`: no search and no polish. Names are ranked by use, the source order is kept, and the build picks the WebGL alias choice whose page compresses smallest. Deterministic and quick. It is the fairest number for comparing two versions of the code or two settings of the passes, because it has no seed noise. The other search options are errors with it, and so are `experimental.*` and the search's `--debug` items.

### `--polish`, `--no-polish`

Short for `--search.polish wide` and `--search.polish quick`: the wide polish, or the quick one only ([search.polish](#searchpolish)). Only with [`search.cost: brotli`](#searchcost), where the polish is wide from 100k steps by default; the default search always ends with the wide polish. Errors with `--no-search`, and with each other.

### `--seed N`, `--walks N`, `--queue N`, `--threads N`

Short for `--search.seed`, `--search.walks`, `--search.queue`, `--search.threads` ([search](#search)).

### `--clean`

Off by default. Deletes everything in the output folder, but not the folder, before the build. `data/` is emptied rather than deleted, so an Explorer window open on it stays open. It refuses when the folder is a drive's root or holds the project file or one of its sources, so a mistyped `output.dir` can't delete the project. Without it, the build replaces its own files and `data/` but leaves anything else there, such as an old export.

### `--quiet` and `--verbose`

By default the console shows the search's start (walks, queue, threads, steps), a progress line with the best size so far and the time left, the output folder, the report as a `file:///` link (Ctrl+click in Windows Terminal or VS Code opens it) and the build's time and final size against the budget. Warnings always print.

The details go to `data/build.log`: each rewrite of the measured shader passes, the script compressor's choice, the annotations, the name groupings, every walk's size and the best walk's seed, the search and polish sizes, the cost cache and the files written. `--verbose` prints them on the console as well. `--quiet` leaves out the start, progress, folder and report lines, so a script sees only warnings and the last line; the tools use `--quiet --verbose` to read the details from the output.

### `--checkpoints DIR`, `--checkpoint-every N`, `--resume FILE`

For developing the search and the polish, not for normal builds. `--checkpoints DIR` writes the search's states to `DIR/step_<N>.json`, and `--resume FILE` starts from a checkpoint instead of the search's start. What a checkpoint holds depends on [`search.cost`](#searchcost):
- **`coded`** (the default): the best state after each round of walks and at the end. `--checkpoint-every` changes nothing, and the build warns. A resume starts from the best of the checkpoint's walks.
- **`brotli`**: every walk's best state at the end of the walks, and with `--checkpoint-every N` (`25k`) also every N steps. Each walk's current state (DLAS's, which drifts on ties between improvements) is saved beside its best, with its cost (`current`); a resume uses the best, and checkpoints without `current` (older ones) load as before. Walk i goes on from the checkpoint's walk i.

With `--steps 0` a resume has no walks, only the polish.

A matured state is a quick start for trying a feature that works on such states, such as a final polish: one long build with checkpoints, and then each try takes only the time of the feature. It shows what a feature does to a matured state, not how fast the search would reach it.

A checkpoint holds a state as its difference from the search's start. The start depends on the project, its settings and the code, so resume with the same ones. The build checks that each walk costs what it cost when saved, and refuses a checkpoint that doesn't. With `cost: brotli` the polish alone of a build's last checkpoint gives that build's page again. The rebuild command of a resumed build includes `--resume`.

### `--debug LIST`

For measuring the search, not for normal builds. Comma-separated:
- `moves`: each move kind's statistics at the end of the search (tries, acceptances, improvements);
- `profile`: times each step of the candidates (clone, mutate, print, page, cache, Brotli or PPMd) and prints the profile;
- `history`: writes `data/history.csv`, the search's best and current cost over steps and seconds, for plotting and for `tools/search_bench.py`. `data/search.svg` plots the same for every searched build;
- `no-cost-cache`: compresses every candidate, also pages already costed. The cache returns exactly Brotli's sizes (keyed by a 128-bit hash of the page), so the search is the same without it, only slower. For checking the cache.
- `walks`: prints every walk's final cost in bits (its best, before the polish) on a line `Walk costs (bits): ...`, and its steps on a line `Walk steps: ...`, also with `--quiet`. With `search.cost: coded` each line has one number, for the whole search with its polish. For `tools/arms_bench.py`, which runs paired arms of an experiment (fresh or resumed builds, blocks of seeds) and reports the best walk's total, the mean walk's total and the sign split against a baseline arm.

## Project and sources

Paths in the project file are relative to it.

### `api`

`webgl1` (default), `webgl2` or `webgpu`. Sets three things:
- the shading language: GLSL ES 1.00, GLSL ES 3.00 or WGSL;
- the WebGL context names the aliases are checked against;
- whether the shaders get a `#version 300 es` line.

A `webgl1` project whose shaders declare `in` / `out` variables stops with an error that says to set `webgl2`. With `webgpu`, `opt.webgl_aliases` must stay at its default and the aliases are off.

### `budget`

Default `4096`, more than 0. The size in bytes the entry (`.cmd` or `.html.br`) is checked against. The build prints `OK` or how many bytes over; being over is not an error. Set it to the competition's limit (1024 for a 1K intro).

### `parameters`

Optional, no default. The path of `parameters.yaml`, which holds the values that go into the intro ([below](#parametersyaml)). `<name>_report.html` links a value in the page to its entry there. Without it there are no constants and no tokens.

### `html`

Required. The page. `CODE_<PART>` marks where the script part goes: `CODE_MAIN` for `js: {main: ...}`. It must start with a tag a browser recognizes as HTML (`<html>`, `<body>`, `<p>`, `<script>`, ...): the `.cmd` serves the page without a Content-Type, and anything else shows as plain text.

### `js`

Required. The script, as `part: file`; one part for now (`main: src/intro.js`). Part names are lowercase letters, digits and `_`. Markers in the script:
- `CODE_<PART>` (`CODE_SCENE`, `CODE_POST`) marks where each shader part goes, inside a template literal; a marker for an empty part may be left out;
- `CODE_WEBGL_ALIASES` marks where the alias loop goes;
- a `$name` inside a template literal names a module-scope shader declaration and is renamed with it.

As in a shader, `/*@INCLUDE "file"*/` is replaced with that file's text, the path relative to the including file. Use it for nested code, such as an AudioWorklet's source inside a template literal. The included files keep their `/*@DEBUG*/` blocks for the script's own pass, and the report links their code to them.

### `shaders`

Required. The shader parts, in order, as `part: file`:
- `common` is optional: code shared by every shader, which goes in front of each other part, once in the page;
- every other part is a fragment shader (WGSL: a shader module), and there must be at least one.

Part names are lowercase letters, digits and `_`; the part `post` fills `CODE_POST`. In a shader file, `/*@INCLUDE "file"*/` is replaced with that file's text, the path relative to the including file.

All parts are minified as one program: a function in `common` is kept once and gets the same name everywhere.

## output

### `output.dir`

Default `build`. The output folder. The build writes these files:
- `<name>.cmd` (or `<name>.html.br`);
- `<name>_uncompressed.html` and `<name>_report.html`;
- `<name>_safe.cmd` with `bootstrap: cmd_safe`;
- `<name>_launch.cmd` beside a `<name>.html.br`;
- `data/`, which it rewrites whole (emptied first, not deleted, so an Explorer window open on it stays open).

[INTERNALS.md](INTERNALS.md#outputs) describes each file. `--output.dir DIR` writes one run elsewhere, for example to compare two settings side by side.

### `output.name`

Default `intro`. The file name without `.cmd`; no `/` or `\`.

### `output.title`

Default empty: the same as `output.name`. The intro's name as people read it, with spaces, capitals and punctuation (`Knits & Sips`), for the report's heading and its browser tab. The file names keep using `output.name`.

### `output.bootstrap`

Default `cmd`. The entry. The `.cmd` is the compressed page behind a short command, which [`output.server`](#outputserver) picks. Double-clicked it closes its console by itself. Started from a cmd prompt, a header that ends in `exit` closes that window too (`http`'s, and the TCP ones over 8191 bytes). The search's sizes are always the `.cmd`'s.

- **`cmd`**: the self-extracting `<name>.cmd`.
- **`cmd_safe`**: also `<name>_safe.cmd`, a backup of the same page behind the 317-byte header of [`output.server: safe`](#outputserver), whatever `output.server` is. It works in any browser, from any folder and with port 9999 taken, and it returns to the console it was started from. It is 182 bytes bigger than the `tcp` entry, so the build warns if it is over the budget. A build without it deletes an old `_safe.cmd`, which would no longer match.
- **`none`**: the entry is `<name>.html.br`, the Brotli stream with no command line (so not with `output.server: zip`). Its empty leading metadata block is left out and the rest moved 7 bits down, which saves the last byte 7 times in 8 (the build decodes it to check). Use it when the compo's rules allow the compressed page itself as the entry, served with `Content-Encoding: br`: it is about 135 bytes smaller than the `.cmd`. The budget is checked against it, and a build deletes the other kind of entry left from an earlier one. Beside it the build writes `<name>_launch.cmd`, which serves the `.br` the way the `.cmd` serves itself, with `Content-Type: text/html` added, so it runs without a web server; it is not part of the entry or the budget. The search's sizes stay the `.cmd`'s, which differ from the `.br`'s by a constant (give or take that last byte).

### `output.server`

Default `tcp`. How the `.cmd` gets its page to the browser, and with `zip` also what compresses it. [BOOTSTRAP.md](BOOTSTRAP.md#comparing-the-methods) explains each method and compares how robust they are.

- **`tcp`**: 135 bytes, or 142 when the `.cmd` is over 8191 bytes. Chrome and Edge. The file is an HTTP response as well as a batch file, and PowerShell sends it over a raw TCP socket on `[::1]:8` with `SendFile`. The Brotli stream goes without its empty metadata block, about a byte less. The console shows an error line, which is harmless. Firefox shows the file as text.
- **`tcp_firefox`**: 142 bytes, or 149 when the `.cmd` is over 8191 bytes. Chrome, Edge and Firefox. The same, with a status line (`:HTTP/1.0 2`) that Firefox accepts too.
- **`http`**: 201 bytes, any browser. HttpListener on `http://[::1]:9999/` serves the file, with the command hidden in the Brotli stream's leading metadata block. The HTTP is standard, the server reads the request, and it answers only a complete one. About 65 bytes more than `tcp`.
- **`safe`**: 317 bytes, any browser. For a file that should keep working for years, or on any machine: [nothing in it](BOOTSTRAP.md#the-safe-bootstrap) relies on undocumented behaviour or on browsers being lenient. HttpListener serves the page on `http://localhost:9999/`, or the next free port if that is taken, with its type and character set. Folders with an apostrophe or square brackets in their path work too, and it returns to the console it was started from. 182 bytes more than `tcp`.
- **`zip`**: 48 bytes, any browser. No server and no PowerShell: the `.cmd` is a ZIP file too, Windows' own `tar.exe` unpacks the page from it to `.htm` in the same folder, and the default browser opens that. The page is packed with [PPMd](PPMD.md) instead of Brotli, and the search and the report go by that. `search.cost`, `search.polish`, `search.mildest_ascent` and `brotli` change nothing (the build warns; `brotli` still serves the backup of `cmd_safe`). It leaves `.htm` behind, needs a folder it can write to and Windows 11's `tar.exe`, and [more](BOOTSTRAP.md#the-zip-bootstrap). The header is 61 bytes when the `.cmd` is over 8191 bytes, or when no page near the best has a checksum that suits the short one.

Compos usually run intros in Chrome or Edge, which are faster and support WebGPU better. Pick `tcp_firefox` when the intro must also run in Firefox, `http` when the compo machine's browser is unknown, and `safe` when the bytes don't matter. `zip` is the smallest at 1 KB. At 4 KB try both `tcp` and `zip` for the release, if the compo allows a file written beside the intro.

## source

What the build may assume about the intro's code. Getting one wrong breaks the intro.

### `source.substituted_letters`

Default `""`. Single letters the script replaces in the shader text before compiling it. For example, INCENDIUM's `ZWXYQ` with ``code.replaceAll(`ZWXYQ`[k], value)`` fills in buffer names, sizes and the music data. Effects:

- a letter may stand undeclared in the shaders, as a name of its own;
- no generated name contains one of the letters, so the replacement can't hit a renamed variable;
- the build stops if a letter ends up inside a longer word of the output, keywords and builtins included (`gl_FragColor` rules out `F`, `C` and others);
- statements that use a letter keep their place in the search.

Use it only when the script edits the shader text this way. Each letter costs the name space one letter.

### `source.names`

Default: none. Shader and script names picked by hand, as `source name: name`, for example `{pressure: A, global_id: g}`. In the shaders, every module-scope name, local and struct field with that source name gets it, and the rest are named around them. In the script, a variable (or an assigned undeclared global) with that source name is renamed as `/*@NAME*/` would rename it; an entry only the script has is fine.

The same can be written in the sources with the [annotations](ANNOTATIONS.md#name-and-keep) `/*@NAME x*/`, or `/*@KEEP*/` to keep the name as written, right after the name. The script takes both, with or without `opt.js.minify`: `counter /*@NAME Q*/` renames the variable (declared, or an undeclared global the script assigns) to `Q`, and `name /*@KEEP*/` keeps its name. Either way Oxc's mangler leaves the name alone and the search doesn't rename it.

These are errors:
- a name picked both here and with an annotation;
- an entry that neither the shaders nor the script has;
- in the script, a name already in use, or a variable written as a shorthand property (`{device}`).

Use it to pin a name the script needs (a uniform it looks up by a string that is not a template literal), or to carry over names found by an earlier search. Pinned names shrink the search space, so a short search can do better with good pins; on INCENDIUM, removing the old packer's hand-picked names cost 3 bytes at 50 000 steps.

### `source.webgl_context`

Default `g`. The script's variable holding the WebGL context. Its method calls are the ones that get aliases. Must be a JavaScript name.

### `source.js_pure_calls`

Default: none. Functions and methods that only read, by name: `js_pure_calls: [mix, getMappedRange]`.

The search reorders the script's independent statements (the `statements` move), and a call normally stops that. A call may write any property or captured variable, so nothing that reads or writes one moves past it. A call named here only reads, as the built-in ones do:
- `Math.*`, `String.fromCharCode`, `parseInt` and the like read nothing;
- methods named `create...`, `getUniformLocation`, `getAttribLocation`, `getBindGroupLayout`, `getPreferredCanvasFormat`, `getContext` and `now` only read.

A name matches a function (`mix(a,b)`) and a method of any object (`o.mix(a,b)`). Naming one that writes breaks the page: the statements around it may then run in another order.

## opt

What the build may change to make the intro smaller. None of it can break the intro.

### `opt.js.minify`

Default `false`. Runs Oxc on the script: constant folding, dead code removal, shorter statements, one-letter names for every variable (top level included), and `gl.CONSTANT` becomes its number. Without it the script is kept as written, stripped of comments and whitespace; a WebGPU script's flag constants (`GPUBufferUsage.STORAGE`) still become numbers.

Use it for a readable script. Leave it off for a hand-minified one: Oxc's output is not always smaller after Brotli. On INCENDIUM's hand-minified script it cost 4.5 bytes on average. It also changes which script names the search may rename: without it, top-level variables keep their names, since the HTML may name them (`onclick="f()"`).

### `opt.js.compress_variants`

Default `true`. With `minify`, the build minifies the script with four of Oxc's option sets:
- Oxc's smallest;
- without `join_vars` (`var a=1;var b=2` stays two declarations);
- without `sequences` (`a();b()` stays two statements);
- without either.

It keeps the one whose script compresses smallest (Brotli, the script alone, before the search) and prints the sizes when they differ. Commas are smaller as text, but Brotli sometimes matches the statements better apart. On a tie Oxc's smallest wins. With `false`, the build always uses Oxc's smallest.

### `opt.js.rename_globals`

Default `true`. The search's `js_names` move also renames the undeclared globals the script assigns (`u = device.createBuffer(...)` at the top, with no `var`). Neither Oxc nor the search would rename them otherwise: to both they look like the browser's globals (`Math`). Two globals never share a name; a function's variable may share a global's name where the function doesn't use the global.

A global keeps its name where:
- the page's event handlers name it (`onclick="go()"`);
- it is written as a shorthand property (`{u}`);
- it is marked `/*@KEEP*/`.

The browser's globals are never renamed: those the script only reads (`Math`), and the properties of `window` the script assigns, which the browser reads by name. Those include every `on...` event handler (`onclick = start`, the click to start), `name`, `location`, `status` and the rest of window's properties (`WINDOW_PROPERTIES` in `src/js.rs`).

Turn it off to keep every global's name as written.

### `opt.js.drop_top_level_vars`

Default `true`. The script's top-level `var`, `let` and `const` lose their keyword: `var a=1,b=2` becomes `a=1,b=2`. The variables become globals (properties of `window`) that `rename_globals` renames, and the keywords' bytes are saved. It runs after Oxc (with `minify`), on the script as it goes into the page.
- Only top-level statements: a function's locals keep their declarations. A global is slower than a local in hot code (a per-sample audio loop): every access is a property lookup on `window`.
- A name without a value stays declared, since reading an undeclared global throws: `var a=1,b` becomes `var b;a=1`.
- `for(var i=0;...)` and `for(var k in o)` lose the `var`; a `let` in a loop header (a new binding per iteration) stays. Destructuring stays as written.
- Top-level `let` and `const` are faster than globals in hot code; turn this off for a script that loops over top-level variables.

### `opt.html.minify`

Default `false`. Squeezes the markup outside the script: spaces go after `:` `;` `,` `{` `>` and before `;` `{` `}` `<`. Use it when the HTML or CSS was written readably.

### `opt.skip_passes`

Default: no pass skipped. The shader passes not run, as a list: `skip_passes: [reuse, float-loops]`. The passes rewrite the parsed shader tree before the search, in this order. The ones marked *measured* try each candidate rewrite, greedily, and keep it only if the compressed page gets smaller.

| Pass | What it does |
|---|---|
| `dce` | folds constants; drops dead branches and loops, code after `return`, unused locals, and everything no `main` (entry point) reaches |
| `inline` | inlines functions called once: as an expression, as statements, or through `out` parameters |
| `simplify` | typed rewrites (GLSL has no implicit conversions): zero terms, literal chains, literal vector arithmetic, swizzle constructors, exact builtins, `if (c) return a; return b;` to `?:`, single-use locals, constant calls, `x = x + e` to `x += e`; repeated with `dce` until nothing changes |
| `inline-multi` | *measured*: inlines a function called from several places |
| `inline-locals` | *measured*: substitutes a local used several times |
| `reuse` | a dead local takes over a later local of the same type, saving declarations |
| `float-loops` | *measured*: makes an `int` loop counter a `float`, so `float(i)` becomes `i` (WGSL: `var i=0` becomes `var i=0.`, `f32(i)` becomes `i`, and `i++` becomes `i+=1`, since `++` takes only integers) |
| `rename` | short names, chosen by the search |

Without `rename` the shader names stay as written, and the name moves (`module_names`, `local_names`, `fields`) are off.

All passes are on by default because they usually help. Skip one when it makes the file bigger: a shorter page can compress worse.
- On INCENDIUM, `simplify`, `inline-locals` and `float-loops` each take about 70 bytes off the page but land within the seed spread of the file size.
- `dce` made it 1.5 bytes bigger on average.
- `inline`, `inline-multi` and `reuse` changed nothing ([EXPERIMENTS.md](EXPERIMENTS.md#shader-and-script-passes)).

Skip `rename` to reproduce another packer's naming, or to read the minified output with its source names. Compare with `--no-search` first, then with several seeds.

### `opt.skip_moves`

Default: every move on. The search changes one thing at a time and keeps the change if the acceptance rule allows it. This setting lists the move kinds it doesn't make: `skip_moves: [fields, js_names]`.
- A kind alone is off in every language.
- `glsl.kind`, `wgsl.kind` or `js.kind` turns it off in that language only. With `skip_moves: [js.statements]`, the shaders' statements still move but the script's don't.
- The language must have such moves (`js.swizzles` and `wgsl.commas` are errors), and `glsl` / `wgsl` must be the shaders' language.

Each move kind is drawn with a fixed weight (relative, they are not normalized here). The default search draws only some of its steps so; the others are renames the page asks for and moves of the polish ([INTERNALS.md](INTERNALS.md#the-walks-moves)).

After the walks a greedy polish makes the move kinds that are on:
- the quick one tries every single flip of operand order, alternatives, comma bodies, swizzle letters and alias choice, and every letter trade;
- the wide one ([search.polish](#searchpolish)) then also every pair swap of the names and orders (`module_names`, `local_names`, `fields`, `js_names`, `decls`, `statements`) and every relocation (a declaration to another place, a script variable to another name, a local to another name group).

The kinds are the same in every language: `statements` moves a shader's statement runs and the script's alike, and each place is as likely, whichever language it is in. The build finds the script's places (`src/js_sites.rs`) in the minified script. They are groups like the author's `/*@REORDER*/` and `/*@ALTERNATIVE*/` groups, but each moves with its own kind.

| Key | Weight | What it changes |
|---|---|---|
| `decls` | 0.15 | the order of module-scope declarations (each still declared before use); the script's runs of function declarations |
| `module_names` | 0.35 | the ranking of module-scope names: the i-th symbol takes the i-th free short name; functions may share a name through overloading |
| `local_names` | 0.25 | each function's local names; in the script, a variable takes the letter of another variable (where their scopes allow), of a clone partner (with `clone_names`) or of a shader name, or a letter no variable has |
| `fields` | 0.05 | struct field names |
| `statements` | 0.20 | the order inside runs of independent statements (the script's too, with its comma-separated expressions and a declaration's declarators), and the members of `/*@REORDER*/` groups |
| `choices` | 0.10 | which alternative prints: `(a /*\| b */)`, `/*@ALTERNATIVE*/`, literal spellings, an integral constructor argument as an int or a float, WGSL's optional condition parentheses, WGSL's `if` returns or `select`; the script's numbers with an exponent (`1e3` / `1000`) and string quotes (`'a'` / `"a"` / `` `a` ``) |
| `operands` | 0 | the operand order of commutative operators (`a*b` / `b*a`, `a<b` / `b>a`; GLSL `^^`, GLSL ES 3.00 and WGSL also `&`, `\|`, `^`; a GLSL ES 1.00 loop condition keeps its order; in the script also `==`, `===`, `!=`, `!==` and `+` of two numbers, when neither operand writes); never drawn by its weight, as the random search did worse with it, but flipped by the polish and by the walks' moves of the polish |
| `commas` | 0.03 | comma bodies (`{a;b;}` / `a,b;`), in the script also `a(),b()` / `a();b()`; none in WGSL |
| `swizzles` | 0.01 | swizzle letter sets (`xyzw` / `rgba` / `stpq`; WGSL `xyzw` / `rgba`) |
| `js_names` | 0.25 | the script's variable names, together with the shader's |
| `aliases` | 0.02 | the WebGL alias letter choice, among the most promising |
| `page` | 0.15 | the page's and script's `/*@REORDER*/` and `/*@ALTERNATIVE*/` groups |
| `keys` | 0.10 | the script's object literal key order (`{size:n,usage:136}` / `{usage:136,size:n}`) |
| `letters` | `letter_moves` | two of the shaders' one-letter names trade letters everywhere ([opt.letter_moves](#optletter_moves)); off with `letter_moves` 0 |
| `inlines` | 0.10 | a shader local used twice or more prints as its name or as its value, one use or all of them; undeclared where no name is left. Only where the value is the local's to the bit |
| `copies` | | a name becomes the one it is compared with where a copy of the page's coding ends, so the copy goes on; 3 in 8 of the [renames the page asks for](INTERNALS.md#the-walks-moves). Only in the default search |
| `clusters` | | names copied from one another get another name together; 15% of the walks' steps. Only in the default search |
| `short_names` | `short_name_release` | releases a name `keep_short_names` keeps, or gives it back; drawn only with `short_name_release` above 0, as that share of all the moves |

With `module_names`, `local_names`, `fields` or `js_names` off, `copies` and `clusters` leave those names alone too. A module-scope or local name can still change to make room for another, and `letters` still trades the letters of all shader names.

A move kind in the list is off for good: with `swizzles` off the swizzles print as written, and with `commas` off there are no comma bodies. Turn a move off when it costs bytes on average at the step counts you use: each move kind makes the space larger, and a larger space needs more steps. On INCENDIUM at 50 000 steps:
- turning on `fields` cost 11.5 bytes, and `js_names` 10 (with the search of December 2026 `fields` pays in long searches: [EXPERIMENTS.md](EXPERIMENTS.md#freer-names-on-incendium-december-2026));
- `operands` saved 1;
- `commas` changed nothing ([EXPERIMENTS.md](EXPERIMENTS.md#shader-and-script-passes)).

### `opt.keep_short_names`

Default `false`. Names that are one letter long as written keep their letter:
- in the shaders: module-scope names, locals (when all locals of a group are one letter and the letter is free) and struct fields. The longer names avoid those letters.
- in the script: its one-letter variables. With `opt.js.minify` Oxc's mangler leaves them alone and gives their letters to no other variable; the `js_names` move doesn't rename them.

`short_name_release` makes this a soft rule.

Use it when the source already uses one-letter names chosen with care, typically a hand-minified or previously packed shader. It shrinks the name space, so a short search finds good names sooner. On INCENDIUM turning it off cost about 33 bytes at 50 000 steps, the largest single effect in the 2026-12-08 ablation: the page was the same length, but the search's naming of the `advect` shader compressed worse. Longer searches don't make up for it: 47 bytes at 500 000 steps ([EXPERIMENTS.md](EXPERIMENTS.md#freer-names-on-incendium-december-2026)).

### `opt.short_name_release`

Default `0`. With `keep_short_names`: the share of the search's moves (0 up to, not including, 1) that release one of the kept one-letter names to the search, or give a released one its letter back. A released shader name is ranked like any other. A released script variable can be swapped like any other, and gets its letter back only where the letter is free in its scopes. At `0.01` one move in a hundred is such a move: the search starts from the author's names and drops one only when the acceptance rule takes the change.

Use it when the hand-picked names are good but probably not all of them are best. On INCENDIUM `0.1`, with the `fields` move on as well, was 7 to 8 bytes smaller than `0.01` without it in searches of 500 000 steps and more ([EXPERIMENTS.md](EXPERIMENTS.md#freer-names-on-incendium-december-2026)); `0.3` was no better. It's an error without `keep_short_names`.

### `opt.group_local_names`

Default `false`. Names locals by role: the k-th local of a given source name shares one name in every function, and the search's `local_names` move splits and merges these groups. When it is on, the build costs the grouped and the ungrouped starting names and starts from whichever is smaller (hand-written names tend to be roles; machine-made ones may not be).

Use it when several functions use the same local names for the same purpose (`p`, `d`, `col`): equal names in equal places repeat, and repeats compress. It helps INCENDIUM by about 44 bytes and costs highway_4k and knits_n_sips about 25 each, so measure it per intro.

### `opt.local_group_moves`

Default unset: 0.5 with `group_local_names`, 0 without. The share of the search's local name moves (0 to 1) that split a local group or move one local to another group; the other moves trade two groups' names.

It is the soft form of the groupings the build starts from: by source name with `group_local_names`, by clones with `clone_names`. At 0.1 the groups hold most of the time and are broken up only now and then; at 0 they never change. Without `group_local_names` the clone groups stay fixed unless this is above 0.

How the shares measured: [EXPERIMENTS.md](EXPERIMENTS.md#names).

### `opt.clone_names`

Default `true`. Groups locals by where the code repeats, without the compressor ([EXPERIMENTS.md](EXPERIMENTS.md#names)):
- the shaders are printed with the searched locals masked;
- equal runs of tokens link the locals at the same places;
- linked locals share a name.

One-letter (with `keep_short_names`), pinned and kept names stay out of it. Without search the clone grouping is used as it is. With search it is one of the starting candidates, and restarts (`experimental.restart`) regroup: every other fresh restart and the first strain of each round try another random clustering.

Use it unless a measurement says otherwise: on INCENDIUM with scrambled local names it beat the hand naming (3987.6 against 3995.0 after 20 000 steps, five seeds).

### `opt.literal_spellings`

Default `true`. A float literal with an exponent may also print without it (`1e-4` or `.0001`), and the search chooses between them as a `choices` move. Turn it off to keep every literal spelled as the printer writes it, for example when comparing with another minifier.

### `opt.spare_bytes`

Default `true`. After a search at the final coding, puts spaces between tokens and the zeros of `.5` and `1.` into the page where they make it smaller: a copy that would end there runs on. The page's markup, scripts and shaders keep their tokens. It took 1.0 bytes a page off for 2.5% more processor time (27 builds of 20k steps).

### `opt.letter_moves`

Default `0.1`; `0` turns it off. The weight of the `letters` move kind (as in the [table](#optskip_moves); `choices` is 0.1). The search's names are ranks: the i-th symbol takes the i-th free short name, so the ranks alone never change which letters appear (the default search's walks go on with [a name of its own](INTERNALS.md#the-search-step-by-step) for each symbol). With this above 0 the state also holds a permutation of the one-letter names, and a `letters` move picks a letter the shaders print and trades it with another: with an unused letter every name with the first letter gets the second (Pakettic's rename), with a used one the two trade in every scope at once. The quick polish (also the mid-walk ones) then tries every such trade: about 52 for each letter in use. Letters a fixed name keeps (`source.names`, `/*@NAME*/`, `keep_short_names`) stay out. The script's names keep their own letters.

Checkpoints save the permutation; one saved without it loads as no permutation.

At `0.1`, on fresh 20k builds of the nine examples (six seeds), 215 bytes smaller over 54 builds (41 smaller, 11 bigger) at 51% more build time. Against the default at 30k steps, which takes about as long, 86 bytes smaller (33 smaller, 20 bigger, p 0.10) at 8% more time. Its walks are no better than those at 30k steps: the gain is in the polish's letter trades. On 200k builds (resumed from 100k checkpoints, three seeds) 73 bytes smaller over 27 builds (20 smaller, 6 bigger) at 9% more time, and 49 smaller than the default given that time in steps (18 smaller, 9 bigger; the mean walk 45 smaller, 22 to 4, p 0.001) ([EXPERIMENTS.md](EXPERIMENTS.md#names)).

### `opt.webgl_aliases`

WebGL method aliases, TeapotTracer's `for(j in g)g[j[0]+j[6]]=g[j]`, written where the script has `CODE_WEBGL_ALIASES`. The build scores every choice of letter indices by the bytes its renamed calls save, compresses the most promising, and keeps the smallest page, which may be no aliases at all. The search keeps switching between the promising choices (the `aliases` move). Not for WebGPU: there each key must stay at its default.

- **`mode`**, default `chrome_firefox`. Which methods may get an alias. The loop gives each key to the last property with it in the browser's for-in order, and browsers enumerate in different orders.
  - `off`: no aliases; the marker is removed.
  - `unique`: only methods whose key no other WebGL property has; works in any order, fewer methods qualify.
  - `chrome`: the method wins in Chrome's order (TeapotTracer's rule). Firefox fails on the shared keys.
  - `chrome_firefox`: the method wins in both Chrome's and Firefox's order.
  - `chrome_firefox_safari`: in all three.

  Pick the widest mode the intro must run in. A competition that judges in Chrome only can use `chrome`.

  Inside `with (context)` the calls are written `/*@WEBGL*/.method(...)` and come out bare ([WRITING_INTROS.md](WRITING_INTROS.md#webgl-aliases)). Then no alias may be a keyword, and the script's names are kept off the context's properties and the loop's keys. The name search keeps its own names off them, and the build skips any letter choice whose keys include a name the search doesn't rename.
- **`letters`**, default `2`. Letters in an alias: `2`, `3`, or `auto`, which tries both and keeps the smaller page. Three letters let more methods have a key of their own, but every call is a letter longer.
- **`loop_var`**, default `j`. The loop's variable, a global the loop leaves the last name in. Change it if the script uses `j`.
- **`candidates`**, default `6`. How many letter choices the build keeps per group (two or three letters, starting at the first letter or not), best by the estimate, before compressing each. The search switches between all of them. More candidates can make the unsearched page smaller: with `letters: auto` and `candidates: 100`, knits_n_sips lost 18 bytes and core_critical and highway_4k 2 each. But in a 50 000-step search on knits_n_sips the search never left the 2-letter choice it started with, so the searched size didn't change ([EXPERIMENTS.md](EXPERIMENTS.md#names)).

`--opt.webgl_aliases.mode off` shows what the aliases are worth without editing the project.

## brotli

The effort of Brotli's quality 11. One setting serves every Brotli call of a build: the shader passes' measurements, the search's start, the streams that its first coding and the written file's are made from, and with `search.cost: brotli` each candidate and the polish. The written file also tries its streams with 4 rounds of `context_map_search` and keeps the smallest. The encoder is rust-brotli 9.1.5 with three of its constants made parameters (`vendor/brotli/MANCHEGO.md`). The defaults search harder than the crate's own (2, 5 and 100, which give its streams byte for byte). The decoder is the browser's, so any setting stays valid.

- **`zopfli_passes`**, default `3` (stock 2), at least 1. The optimal parse's passes, each with costs from the one before.
- **`zopfli_candidates`**, default `5`, at least 1. The match candidates per position the optimal parse weighs.
- **`refine_iterations`**, default `1000` (stock 100). The block splitter's minimum iterations refining its starting histograms.

**Encoder experiments**, off by default: measured with `brotli_probe sizes` on fixed pages first ([EXPERIMENTS.md](EXPERIMENTS.md#brotli-encoder)), and usable in a build to see whether a gain holds in the search. Each is slower per step, some much slower:

- **`splitter_rounds`**, default `3` (Google's C encoder: 10), at least 1. The block splitter's rounds.
- **`splitter_seed`**, default `7`. The seed of the block splitter's random samples.
- **`keep_best_pass`**, default `false`. The smallest stream over 1 to `zopfli_passes` passes instead of the last pass's: a stream per pass count, so that many times the time.
- **`zopfli_damping`**, default `0`. The passes after the first take (damping × the previous pass's costs + the new) / (damping + 1); `3` is Shrinkler's blend.
- **`context_literal_costs`**, default `false`. The passes after the first cost each literal by the clustered histogram of its block type and context in the previous pass's metablock, as the stream codes it, instead of one order-0 histogram. A metablock built per pass.
- **`context_map_search`**, default `0`. Rounds of an exact local search of the literal context map: single (block type, context) entries move to another cluster or a new one while the metablock as written gets smaller. Many metablock writes per stream, so about three times a build's time with `search.cost: brotli`. The written file tries 4 rounds when this is 0.

Higher values are slower and may compress better. Measured with the search at Brotli's cost, the defaults beat stock on five of the nine examples. They made the `--no-search` builds 58 bytes smaller in total, and cost about 20–25% more time per step ([BROTLI.md](BROTLI.md#past-quality-11)). `--brotli.zopfli_passes 2 --brotli.refine_iterations 100` gives stock rust-brotli. The build prints the setting when it is not the default.

## search

The build runs the passes, then the search: many walks at once, in rounds, each round from the best pages of the one before, with a polish before the first and after the last ([INTERNALS.md](INTERNALS.md#4-size-search)). It writes the smallest page.

Ctrl+C during the search stops every walk; the build then polishes and writes the best state so far, with a warning that the command doesn't give that page again. A second Ctrl+C quits at once.

### `search.cost`

Default `coded`. What a candidate page costs (with [`output.server: zip`](#outputserver) always its bits [packed with PPMd](PPMD.md#the-search)):

- `coded`: the bits of its final coding. The written file isn't the stream Brotli's own encoder makes but a smaller one, looked for at the end ([BROTLI.md](BROTLI.md#the-written-files-own-coding)). Each state of the search keeps the coding of its page, and a candidate's is its parent's, carried over. That is several times faster than a Brotli call and closer to the written file.
- `brotli`: a Brotli call at quality 11 per candidate, the search of earlier versions: independent DLAS walks (diversified late acceptance search, history 5), as in [pakettic](https://github.com/vsariola/pakettic), then the polish of the smallest. The written file still gets its final coding.

[EXPERIMENTS.md](EXPERIMENTS.md#searching-at-the-final-coding-december-2026) compares the two, and [Search algorithms](EXPERIMENTS.md#search-algorithms) covers what was tried and removed. The settings below marked *brotli only* change nothing with `coded`; the build warns when one is set.

### `search.steps`

Default `20k`. A walk's steps in all its rounds (a step is one candidate taken): `20000`, `20k`, `1.5m`, or `inf`, until Ctrl+C. `0` is no search (`--no-search`). The walks run at once, so the time is about that of one walk: on 32 threads about 2 000 steps a second for a 4K intro, 5 000 for a 1K one (with `cost: brotli`, a few hundred).

Use a few thousand for a quick look while working on the intro, the default for a good build, and more for the release. Command line: `--steps`.

### `search.seed`

Default `0`. The base seed: every walk has a seed of its own, made from it. The same seed, inputs and settings give the same file. Command line: `--seed`.

### `search.walks`

Default unset: one a thread (threads / [queue](#searchqueue)). The walks at once in a round. More walks find a smaller page and take more machine time. The count changes the result, so the rebuild command records it, and a machine with fewer threads gives the same page, only later. Command line: `--walks`.

With `cost: brotli` the walks are independent: walk i runs on seed + i with its own `queue` candidates in flight and threads / walks threads, the smallest result wins, and the build prints every walk's size. A walk gives the same page alone as among others, so there the rebuild command is the winning walk alone (`--seed K --walks 1`), a fraction of the cost on any machine.

### `search.queue`

Default `auto`. A walk's candidates in flight. Each candidate is a mutation of the walk's state when it was queued, and candidates are taken in queue order. A longer queue keeps more threads busy but mutates staler states. Changes the result. Command line: `--queue`.

With `cost: coded`, `auto` is `1`: a walk a thread. Fewer and longer walks at queue 8 end level at the same time.

With `cost: brotli`, queue 4 beats 8 and 32 per step, and 1 is about the same as 4 ([EXPERIMENTS.md](EXPERIMENTS.md#what-the-measurements-established)). There `auto` is `8` for a build of 50k steps or fewer, and its walks make 1.85 times the steps asked plus 15k (52k for 20k; at most 10 times): with the default walks (threads / queue) that is half as many walks, each deeper, in about the time of the queue-4 build (over the examples together; one page can take from about 0.8 to 1.6 times as long). The build prints when it chose this; `--queue 4` gives the queue-4 build. On fresh builds of the nine examples (three seeds), `auto` came to 241 bytes smaller in total than `--queue 4` at 5k steps in 1.06× the time, 117 smaller at 20k and level at 50k (12 smaller), both in 0.99×; at 200k steps the same trade lost 74 bytes, and the checkpoints put the crossing at about 50–60k steps ([EXPERIMENTS.md](EXPERIMENTS.md#re-measured-on-todays-search-december-2026)). The other settings that follow the steps (the wide polish, the mildest ascent's moves) go by the steps asked, not the walks' own. A resumed build (`--resume`) keeps queue 4, as its checkpoint's walks were made with.

### `search.threads`

Default unset: all hardware threads. The worker threads, shared out among the walks. Changes the speed, not the result; the default `walks` follows it, and the rebuild command records the walks it ran. Command line: `--threads`.

### `search.polish`

*brotli only*: the search at the final coding always ends with the wide polish, which takes it a few seconds. Default `auto`: `wide` when the walks make 100k steps or more (or `inf`), else `quick`; the build log says when it chose `wide`. The polish after the walks:
- `quick`: the smallest walk's end, with every single change (operand order, alternatives, comma bodies, swizzle letters, alias choice) until none helps.
- `wide`: after that, also every pair swap of the names and orders and every relocation ([opt.skip_moves](#optskip_moves)). It does this on the three smallest walks and keeps the smallest. A 20 000-step walk tries only a few of these moves from where it ends.

On the nine examples at the default steps (seed 0), `wide` came to 111 bytes smaller in total (28 545 against 28 656), at 790 s of build time against 563 s. Its time depends on the size of the page and not on the steps, up to about another 20 000-step search, so `auto` leaves it out of shorter builds. On longer ones it is cheaper and still pays: resumed from checkpoints of 200k-step builds (three seeds), it beat spending its time on more steps at every step tried, by 61 bytes in total over the 27 builds at 200k, for about 12 s each ([EXPERIMENTS.md](EXPERIMENTS.md#the-final-polish)). Command line: `--polish` (`wide`), `--no-polish` (`quick`).

### `search.mildest_ascent`

*brotli only*. Default unset: 10 after the quick polish, 20 after the wide one; `0` turns it off. After the polish, a step uphill and down again. The polish ends where no single change helps. Of the single changes its last round tried, the 10 (or 20) that worsen the page least are each made alone, and each is followed by the quick polish: first with the changed part held, then everything. The smallest result is kept when it beats the polish; otherwise the polish's page stays. It is deterministic, so the rebuild command gives the same page.

From the polished 200k-step builds of the nine examples (three seeds) it took 29 bytes off the 27 pages: smaller on 9, the same on 18, bigger on none, at about a fifth more polish time. On fresh 20k builds (three seeds) it took off 5 bytes (smaller on 8, bigger on 1) at 6% more build time. With the wide polish 20 moves are the default: on 54 polished 200k pages (two sets of checkpoints, three seeds each) they took 19 bytes more off than 10 (smaller on 10, bigger on none) for about 5 s more a build, under 1% of a 200k build ([EXPERIMENTS.md](EXPERIMENTS.md#the-final-polish)). The build log lists the moves and their costs.

### `search.early_stop`

*brotli only*, and with [`output.server: zip`](#outputserver), whose PPMd coding of a candidate stops once it has passed the last change and is this many bits above the limit. Default `8`; `0` turns it off. A candidate's Brotli call stops after the first of its three parse passes when the cost it predicts is this many bits above what the walk would accept (in the polish, above the best so far). The prediction is the parent's cost plus the difference of the two pages' pass-1 estimates. A stopped candidate is rejected, as it almost always would be anyway, and the walk goes on to the next.

It changes the result, slightly: a few accepted moves are lost, about 1 in 100 early in a build and under 1 in 1000 later. On fresh 10k builds of seven examples (two seeds), 8 bits took 28% off the build time, 16 bits 20% and 24 bits 15%, and at the same steps every margin's pages were as small as without it (the differences within the noise). The polish and the mildest ascent stop candidates too ([EXPERIMENTS.md](EXPERIMENTS.md#build-speed)). Command line: `--search.early_stop N`.

## experimental

Search features that are off by default: promising, but not proven to pay. They work within each walk, and only with [`search.cost: brotli`](#searchcost). [EXPERIMENTS.md](EXPERIMENTS.md#search-algorithms) describes how they did, beside the features that lost.

### `experimental.restart`, `experimental.strains`, `experimental.strain_share`

Off by default (`0`). Restarts within each walk: a search episode ends when its best hasn't improved for `restart` steps, the next starts afresh from the start state, and the best of all episodes wins.

With `strains: S`, each round after the first searches S strains of the best state so far, each with a different random share of its linked parts randomized (per shader declaration and page group). `strain_share` (above 0, at most 1) fixes that share; at 0 it is 1/S. `strains` needs `restart`.

`restart: 4000, strains: 3` helped INCENDIUM at 30 s builds. `seed: 1, restart: 8000, strains: 3` at 300 000 steps gave its best result in the days of one long search.

### `experimental.mid_polish_letters`

Default `all`. The letter swaps ([opt.letter_moves](#optletter_moves)) that the quick polishes between a walk's parts try: `all`, `unused` (only swaps with a letter no name uses), `last` (all of them, but only in the last of the three polishes) or `none`. The swaps are a large part of a short build's time; the final polish always tries all of them. Changes the result.

## export

`--export DIR`, `--video FILE` and `--audio FILE.wav` record the built intro after the build, in Chrome or Edge, a frame at a time on a virtual clock. The project's `export` section holds its settings, each overridable by path (`--export.duration 30`). Without one of the three outputs there is no export, and any other export option or override is an error. [How the recording works](#how-the-recording-works) explains the clock and its limits.

### How the recording works

The recording is deterministic: the same build gives the same frames byte for byte. A script put in front of the page gives it a virtual clock. `performance.now`, `Date.now`, `setTimeout` / `setInterval`, an `<audio>`'s or an `AudioContext`'s `currentTime` and CSS animations follow it; `requestAnimationFrame` only queues, and frame k runs the queue once at `k / fps` seconds after the start; `Math.random` is seeded; each frame waits for the GPU (WebGPU queues included) before its screenshot. The clock stands still until the audio starts (`start: audio`, it waits up to 5 minutes for the intro to generate it) or from the click on (`start: click`, for intros without audio). Nothing is paced: an intro that counts frames instead of reading the clock runs at the fps it is given.

The audio, taken from the `<audio>` element's source or the `AudioBuffer` played, is kept whole; the video ends at `duration` (the audio's length when not set), black or silent at the end if the intro is. For `type: executable_graphics` the page runs until it stops asking for frames (or for `duration`) and one PNG, `<name>.png`, is written.

The video is H.264 (CRF 16, yuv420p) with AAC 320k (FLAC in `.mkv`). At 1920x1080 an export runs at about 15 to 30 frames a second. Ctrl+C ends an export early with what it has.

**Clock precision.** Browsers don't give a page exact time, and an intro that reads a coarse clock moves in steps. By default the virtual clock is rounded the way Chrome rounds it, so the export moves the way the intro does in Chrome; `firefox` rounds as Firefox does, `exact` not at all. Measured on Windows at 48 kHz, not cross-origin isolated:

| Clock | Chrome | Firefox |
|---|---|---|
| `performance.now()`, the frame time | 0.1 ms steps | 1 ms steps |
| `Date.now()` | whole ms | whole ms |
| `<audio>.currentTime` | whole µs, moving even between tasks | moves about every 40 ms |
| `AudioContext.currentTime` | blocks of 128 frames (2.67 ms), seen as the audio device takes them, 10 ms at a time: from frame to frame 8 or 10.67 ms or nothing | the same |

So an intro timed by an `AudioContext` judders at 60 fps and up in a real browser, and in the export; INCENDIUM reads `performance.now()` for that reason. The rounding is a function of the virtual time, so an export stays deterministic with any setting.

**Limits.** Speech synthesis (`speechSynthesis.speak`, as in fluid_dynamics_101) is not recorded: the system's speech engine plays it straight to the sound card, past the browser. The export is a faithful, repeatable rendering, not the real thing: for the authentic result (real timing, the browser's own audio, speech), capture the intro running in the browser with a screen recorder such as OBS Studio.

### The `export` section

- **`type`**, default `intro`. `intro` records frames and the audio. `executable_graphics` runs the page until it stops asking for frames (or for `duration`) and writes one PNG, `<name>.png`.
- **`fps`**, default `60`, above 0 and at most 1000. Frames per second of virtual time. The intro is not paced to it: an intro that counts frames instead of reading the clock runs at this rate.
- **`duration`**, no default. Seconds recorded; without it, the audio's length. The audio stays whole; the video ends at the duration. For executable graphics, the longest it renders before the picture is taken.
- **`width`**, **`height`**, defaults `1920` and `1080`, 1 to 16384. The viewport in CSS pixels at device scale 1.
- **`start`**, default `audio`. When the clock starts: `audio`, when the intro starts its audio (it waits up to 5 minutes for the intro to generate it), or `click`, at the click, for intros without audio.
- **`clock`**, default `chrome`. How precise the clocks the intro reads are. Use the browser the intro will be shown in, so the export moves as the intro does there.
  - `chrome` and `firefox` round the clocks as those browsers do on Windows: `performance.now` in 0.1 ms or 1 ms steps, an `<audio>`'s time in 1 µs or about 40 ms steps, an `AudioContext`'s in 128-frame blocks seen 10 ms at a time.
  - `exact` doesn't round.

### `--export DIR`

PNG frames and `audio.wav` into DIR (intro), or `<name>.png` (executable graphics).

### `--video FILE`

A video, `.mp4`, `.mov` or `.mkv`, through the `ffmpeg` on the PATH: H.264 (CRF 16, yuv420p) with AAC 320k (FLAC in `.mkv`). Without `--export` the audio is also written beside it as a `.wav` of the same name.

### `--audio FILE.wav`

The audio written here, instead of `DIR/audio.wav` or beside the video. Alone, only the audio: the export ends once the intro has made it, without rendering a frame (INCENDIUM's 349.5 s in 4 s). `--export.duration`, `--export.fps`, `--export.width` and `--export.height` are errors then.

### `--no-audio`

No audio written and none in the video. Without a duration the audio is still taken, for its length.

### `--export-frames LIST`

With `--export DIR`: only these frames as PNGs, `30,60,2.5s`, by number from 0 or by time (the frame shown at 2.5 s). Every frame up to the last still runs, so simulations come out exactly as in a full export; no audio or video is written. An error with `--export.duration`, since the last frame asked for ends the run. For checking a few moments while developing.

### `--headed`

A visible browser window instead of a headless one.

### `--chrome PATH`

The browser to use, Chrome or Edge. Default: the `CHROME` environment variable, then Chrome or Edge where installed.

## parameters.yaml

The values that go into the intro: sizes, tuning numbers, the music data. They are kept apart from how it is built. Paths are relative to this file, and every section is optional.

### `constants`

Named numbers for the token expressions, in order. Each is one of:

- a number: `W: 1920`;
- an expression of earlier constants with `+ - * /` and parentheses: `H: W * 9 / 16`;
- a value read from a shader file, `{file, define}`: its `#define`, or failing that a `const` with a number literal (`const float N = 3.;` in GLSL, `const N = 3;` or `const N: f32 = 3.;` in WGSL; a literal's suffix is dropped). `define` names it and defaults to the constant's name.

Every constant must be used by a token or another constant. Reading from a shader file keeps one source of truth: the shader's `#define INTRO_LEN` also sizes the script's audio buffer.

### `tokens`

Text replaced in the shader parts and in the script, wherever it occurs, longest token first. Each value is one of:
- an expression (as in `constants`);
- `{expr, integer: true}`, where a fractional value is an error;
- `{text}`, put in as written.

An expression's value is written as its language writes the number:
- in GLSL, as a float (`1920.`, `(-.25)`);
- in WGSL and in the script, as JavaScript writes it (`1920`, `.5`), which WGSL reads as an abstract int or float.

Each token must occur in the shaders or the script, not necessarily both. The markup gets no tokens. In the shaders, tokens are filled in before parsing, so the passes fold them like any literal. A `P_[A-Z0-9_]+` left in the script after templating is an error, which catches typos.

One token has one value. When the shaders and the script need different values, give them different tokens (`P_W_GLSL`, `P_W_JS`). A token is replaced everywhere it occurs, so pick names that occur only where they should, such as Feenikslintu's `TIME_STEP` rather than the `u.d` its original build replaced.

## Index

| Setting | Default | Section |
|---|---|---|
| `PROJECT` | `manchego.yaml` | [Command line](#project) |
| `--<setting> VALUE` | | [Command line](#--setting-value) |
| `--clean`, `--quiet`, `--verbose` | off | [Command line](#--clean) |
| `--debug moves,profile,history,no-cost-cache,walks` | off | [Command line](#--debug-list) |
| `--checkpoints`, `--checkpoint-every`, `--resume` | off | [Command line](#--checkpoints-dir---checkpoint-every-n---resume-file) |
| `-h` / `--help` | | prints the usage |
| `api` | `webgl1` | [Project and sources](#api) |
| `budget` | `4096` | [Project and sources](#budget) |
| `parameters` | none | [Project and sources](#parameters) |
| `html`, `js`, `shaders` | required | [Project and sources](#html) |
| `output.dir`, `.name`, `.title`, `.bootstrap`, `.server` | `build`, `intro`, empty, `cmd`, `tcp` | [output](#output) |
| `source.substituted_letters` | `""` | [source](#sourcesubstituted_letters) |
| `source.names` | none | [source](#sourcenames) |
| `source.webgl_context` | `g` | [source](#sourcewebgl_context) |
| `source.js_pure_calls` | none | [source](#sourcejs_pure_calls) |
| `opt.js.minify` | `false` | [opt](#optjsminify) |
| `opt.js.compress_variants`, `.rename_globals`, `.drop_top_level_vars` | `true` | [opt](#optjscompress_variants) |
| `opt.html.minify` | `false` | [opt](#opthtmlminify) |
| `opt.skip_passes`, `opt.skip_moves` | `[]` | [opt](#optskip_passes) |
| `opt.keep_short_names`, `opt.short_name_release` | `false`, `0` | [opt](#optkeep_short_names) |
| `opt.group_local_names`, `opt.local_group_moves` | `false`, unset | [opt](#optgroup_local_names) |
| `opt.clone_names`, `opt.literal_spellings` | `true` | [opt](#optclone_names) |
| `opt.spare_bytes` | `true` | [opt](#optspare_bytes) |
| `opt.letter_moves` | `0.1` | [opt](#optletter_moves) |
| `opt.webgl_aliases.mode`, `.letters`, `.loop_var`, `.candidates` | `chrome_firefox`, `2`, `j`, `6` | [opt](#optwebgl_aliases) |
| `brotli.zopfli_passes`, `.zopfli_candidates`, `.refine_iterations` | `3`, `5`, `1000` | [brotli](#brotli) |
| `brotli.splitter_rounds`, `.splitter_seed`, `.keep_best_pass`, `.zopfli_damping`, `.context_literal_costs`, `.context_map_search` | `3`, `7`, `false`, `0`, `false`, `0` | [brotli](#brotli) |
| `search.cost` | `coded` | [search](#searchcost) |
| `search.steps` (`--steps`, `--no-search`) | `20k` | [search](#searchsteps) |
| `search.seed` (`--seed`) | `0` | [search](#searchseed) |
| `search.walks` (`--walks`) | threads / queue | [search](#searchwalks) |
| `search.queue` (`--queue`) | `auto` | [search](#searchqueue) |
| `search.threads` (`--threads`) | all | [search](#searchthreads) |
| `search.polish` (`--polish`, `--no-polish`) | `auto` | [search](#searchpolish) |
| `search.mildest_ascent` | `10`, `20` with the wide polish | [search](#searchmildest_ascent) |
| `search.early_stop` | `8` | [search](#searchearly_stop) |
| `experimental.restart`, `.strains`, `.strain_share` | off | [experimental](#experimentalrestart-experimentalstrains-experimentalstrain_share) |
| `experimental.mid_polish_letters` | `all` | [experimental](#experimentalmid_polish_letters) |
| `export.type`, `.fps`, `.duration`, `.width`, `.height`, `.start`, `.clock` | `intro`, `60`, audio length, `1920`, `1080`, `audio`, `chrome` | [export](#the-export-section) |
| `--export`, `--video`, `--audio`, `--no-audio` | off | [export](#--export-dir) |
| `--export-frames`, `--headed`, `--chrome` | off | [export](#--export-frames-list) |
| `constants`, `tokens` | none | [parameters.yaml](#parametersyaml) |
