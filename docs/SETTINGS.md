# Manchego settings

All of manchego's settings in one place: the keys of the project file (`manchego.yaml`), the sections of `parameters.yaml`, and the command-line options. Each entry says what the setting does, its default, what it changes in the output, and when to use it.

[manchego.template.yaml](../manchego.template.yaml) and [parameters.template.yaml](../parameters.template.yaml) list the same keys with their defaults; a test checks the first against the code. `manchego --help` lists the options. The README explains the build these settings steer.

## Contents

- [How settings work](#how-settings-work)
- [Command line](#command-line): `PROJECT`, `--<setting>`, `--steps`, `--no-search`, `--polish`, `--no-polish`, `--seed`, `--walks`, `--queue`, `--threads`, `--clean`, `--quiet`, `--verbose`, `--debug`, `--checkpoints`, `--resume`
- [Project and sources](#project-and-sources): `api`, `budget`, `parameters`, `html`, `js`, `shaders`
- [output](#output): `dir`, `name`, `title`, `bootstrap`
- [source](#source): `substituted_letters`, `names`, `webgl_context`, `js_pure_calls`
- [opt](#opt): `js.*`, `html.minify`, `skip_passes`, `skip_moves`, `keep_short_names`, `short_name_release`, `group_local_names`, `local_group_moves`, `clone_names`, `literal_spellings`, `webgl_aliases`
- [brotli](#brotli): `zopfli_passes`, `zopfli_candidates`, `refine_iterations`; the experiments `splitter_rounds`, `splitter_seed`, `keep_best_pass`, `zopfli_damping`, `context_literal_costs`, `context_map_search`
- [search](#search): `steps`, `seed`, `walks`, `queue`, `threads`, `polish`
- [experimental](#experimental): `restart`, `strains`, `strain_share`, `fixed_model_passes`, `walk_parts`, `mid_polish_rounds`, `stagnation_polish`, `stagnation_count`, `polish_slack`, `polish_current`, `adaptive_stop`, `adaptive_min`, `speculative`, `mid_polish_wide`, `dont_look`, `dont_look_bits`, `mildest_ascent`, `mildest_keep`, `name_cycles`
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

**The rebuild command.** `<name>_report.html` records the command line, which reruns the winning walk alone (`--seed K --walks 1`). It leaves out the project file (run it in the project's folder), `--output.dir`, the export, `--clean`, `--quiet`, `--verbose` and `--debug`. A rebuild with the same sources and that command gives the same file.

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

Short for `--search.polish wide` and `--search.polish quick`: the wide polish, or the quick one only ([search.polish](#searchpolish)). By default the polish is wide from 100k steps. Errors with `--no-search`, and with each other.

### `--seed N`, `--walks N`, `--queue N`, `--threads N`

Short for `--search.seed`, `--search.walks`, `--search.queue`, `--search.threads` ([search](#search)).

### `--clean`

Off by default. Deletes everything in the output folder, but not the folder, before the build. `data/` is emptied rather than deleted, so an Explorer window open on it stays open. It refuses when the folder is a drive's root or holds the project file or one of its sources, so a mistyped `output.dir` can't delete the project. Without it, the build replaces its own files and `data/` but leaves anything else there, such as an old export.

### `--quiet` and `--verbose`

By default the console shows the search's start (walks, queue, threads, steps), a progress line with the best size so far and the time left, the output folder, the report as a `file:///` link (Ctrl+click in Windows Terminal or VS Code opens it) and the build's time and final size against the budget. Warnings always print.

The details go to `data/build.log`: each rewrite of the measured shader passes, the script compressor's choice, the annotations, the name groupings, every walk's size and the best walk's seed, the search and polish sizes, the cost cache and the files written. `--verbose` prints them on the console as well. `--quiet` leaves out the start, progress, folder and report lines, so a script sees only warnings and the last line; the tools use `--quiet --verbose` to read the details from the output.

### `--checkpoints DIR`, `--checkpoint-every N`, `--resume FILE`

For developing the search and the polish, not for normal builds. `--checkpoints DIR` writes every walk's best state to `DIR/step_<N>.json` at the end of the walks, and with `--checkpoint-every N` (`25k`) also every N steps. Each walk's current state (DLAS's, which drifts on ties between improvements) is saved beside its best, with its cost (`current`); a resume uses the best, and checkpoints without `current` (older ones) load as before. `--resume FILE` starts the walks from a checkpoint's walks instead of the search's start (walk i from the checkpoint's walk i); with `--steps 0` there are no walks, only the polish of the checkpoint's walks.

A matured state is a quick start for trying a feature that works on such states, such as a final polish: one long build with checkpoints, and then each try takes only the time of the feature. It shows what a feature does to a matured state, not how fast the search would reach it.

A checkpoint holds a state as its difference from the search's start. The start depends on the project, its settings and the code, so resume with the same ones. The build checks that each walk costs what it cost when saved, and refuses a checkpoint that doesn't. The polish alone of a build's last checkpoint gives that build's page again. The rebuild command of a resumed build includes `--resume`.

### `--debug LIST`

For measuring the search, not for normal builds. Comma-separated:
- `moves`: each move kind's statistics at the end of each walk part (tries, candidates at or below the current cost, improvements, ties, and the exact DLAS acceptances, of them those worse than the current state), and the total acceptances;
- `profile`: times each step of the candidates (clone, mutate, print, page, cache, Brotli) and prints the profile;
- `history`: writes `data/history.csv`, the search's best and current cost over steps and seconds, for plotting and for `tools/search_bench.py`. `data/search.svg` plots the same for every searched build;
- `no-cost-cache`: compresses every candidate, also pages already costed. The cache returns exactly Brotli's sizes (keyed by a 128-bit hash of the page), so the search is the same without it, only slower. For checking the cache.
- `walks`: prints every walk's final cost in bits (its best, before the polish) on a line `Walk costs (bits): ...`, and its steps on a line `Walk steps: ...`, also with `--quiet`. For `tools/arms_bench.py`, which runs paired arms of an experiment (fresh or resumed builds, blocks of seeds) and reports the best walk's total, the mean walk's total and the sign split against a baseline arm ([TODO.md](TODO.md), M3).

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
- `<name>_safe.cmd` with `bootstrap: cmd_safe` or `cmd_safe_if`;
- `<name>_launch.cmd` beside a `<name>.html.br`;
- `data/`, which it rewrites whole (emptied first, not deleted, so an Explorer window open on it stays open).

[INTERNALS.md](INTERNALS.md#outputs) describes each file. `--output.dir DIR` writes one run elsewhere, for example to compare two settings side by side.

### `output.name`

Default `intro`. The file name without `.cmd`; no `/` or `\`.

### `output.title`

Default empty: the same as `output.name`. The intro's name as people read it, with spaces, capitals and punctuation (`Knits & Sips`), for the report's heading and its browser tab. The file names keep using `output.name`.

### `output.bootstrap`

Default `cmd`. The entry. The `.cmd` is the Brotli stream with a one-line command hidden in its first metadata block. The default header is 201 bytes and ends in `exit`: double-clicked it is all that's needed, but started from a cmd prompt it closes that window too. The search's sizes are always the default `.cmd`'s.

- **`cmd`**: the self-extracting `<name>.cmd`.
- **`cmd_safe`**, **`cmd_safe_if`**: also `<name>_safe.cmd`, the same stream behind a header that ends in `exit/b` and returns to the console it was started from. `cmd_safe` is 207 bytes (`,f 2>nul&powershell(...`). `cmd_safe_if` is 213 bytes (`,if 1==1 powershell ...`); it never runs a program named `f`, and it uses `localhost` instead of the IPv6 loopback. Use one when the party's compo machine starts entries from a console. A build without it deletes an old `_safe.cmd`, which would no longer match.
- **`none`**: the entry is `<name>.html.br`, the Brotli stream with no command line. Its empty leading metadata block is left out and the rest moved 7 bits down, which saves the last byte 7 times in 8 (the build decodes it to check). Use it when the compo's rules allow the compressed page itself as the entry, served with `Content-Encoding: br`: it is about 200 bytes smaller than the `.cmd`. The budget is checked against it, and a build deletes the other kind of entry left from an earlier one. Beside it the build writes `<name>_launch.cmd`, which serves the `.br` the way the `.cmd` serves itself, with `Content-Type: text/html` added, so it runs without a web server; it is not part of the entry or the budget. The search's sizes stay the `.cmd`'s, which differ from the `.br`'s by a constant (give or take that last byte).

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

Use it for a readable script. Leave it off for a hand-minified one: Oxc's output is not always smaller after Brotli. On INCENDIUM's hand-minified script it cost 4.5 bytes on average ([EXPERIMENTS.md](EXPERIMENTS.md)). It also changes which script names the search may rename: without it, top-level variables keep their names, since the HTML may name them (`onclick="f()"`).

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

Default: no pass skipped. The shader passes not run, as a list: `skip_passes: [reuse, float-loops]`. The passes rewrite the parsed shader tree before the search, in this order. Every printed program is parsed again and must give the same tree. The passes marked *measured* try each candidate rewrite and keep it only if the compressed page gets smaller.

| Pass | What it does |
|---|---|
| `dce` | folds constants; drops dead branches and loops, code after `return`, unused locals, and everything no `main` (entry point) reaches |
| `inline` | inlines functions called once: as an expression, as statements, or through `out` parameters |
| `simplify` | typed rewrites: zero terms, literal chains, literal vector arithmetic, swizzle constructors, exact builtins, `if (c) return a; return b;` to `?:`, single-use locals, constant calls, `x = x + e` to `x += e`; repeated with `dce` until nothing changes |
| `inline-multi` | *measured*: inlines a function called from several places |
| `inline-locals` | *measured*: substitutes a local used several times |
| `reuse` | a dead local takes over a later local of the same type, saving declarations |
| `float-loops` | *measured*: makes an `int` loop counter a `float`, so `float(i)` becomes `i` (WGSL: `var i=0.`, `f32(i)` becomes `i`, `i++` becomes `i+=1`) |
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

Each move kind is drawn with a fixed weight (relative, they are not normalized here). After the search a greedy polish tries every single flip of operand order, alternatives, comma bodies, swizzle letters and alias choice; the wide polish (from 100k steps, or `--polish`) then also every pair swap of the names and orders (`module_names`, `local_names`, `fields`, `js_names`, `decls`, `statements`) and every relocation (a declaration to another place, a script variable to another name, a local to another name group); it makes only the move kinds that are on.

The kinds are the same in every language: `statements` moves a shader's statement runs and the script's alike, and each place is as likely, whichever language it is in. The build finds the script's places (`src/js_sites.rs`) in the minified script. They are groups like the author's `/*@REORDER*/` and `/*@ALTERNATIVE*/` groups, but each moves with its own kind.

| Key | Weight | What it changes |
|---|---|---|
| `decls` | 0.15 | the order of module-scope declarations (each still declared before use); the script's runs of function declarations |
| `module_names` | 0.35 | the ranking of module-scope names: the i-th symbol takes the i-th free short name; functions may share a name through overloading |
| `local_names` | 0.25 | each function's local names; in the script, a variable takes the letter of another variable (where their scopes allow), of a clone partner (with `clone_names`) or of a shader name, or a letter no variable has |
| `fields` | 0.05 | struct field names |
| `statements` | 0.20 | the order inside runs of independent statements (the script's too, with its comma-separated expressions and a declaration's declarators), and the members of `/*@REORDER*/` groups |
| `choices` | 0.10 | which alternative prints: `(a /*\| b */)`, `/*@ALTERNATIVE*/`, literal spellings, an integral constructor argument as an int or a float, WGSL's optional condition parentheses, WGSL's `if` returns or `select`; the script's numbers with an exponent (`1e3` / `1000`) and string quotes (`'a'` / `"a"` / `` `a` ``) |
| `operands` | 0 | the operand order of commutative operators (`a*b` / `b*a`, `a<b` / `b>a`; GLSL `^^`, GLSL ES 3.00 and WGSL also `&`, `\|`, `^`; a GLSL ES 1.00 loop condition keeps its order; in the script also `==`, `===`, `!=`, `!==` and `+` of two numbers, when neither operand writes); never drawn by the random search, which did worse with it, but flipped by the polish |
| `commas` | 0.03 | comma bodies (`{a;b;}` / `a,b;`), in the script also `a(),b()` / `a();b()`; none in WGSL |
| `swizzles` | 0.01 | swizzle letter sets (`xyzw` / `rgba` / `stpq`; WGSL `xyzw` / `rgba`) |
| `js_names` | 0.25 | the script's variable names, together with the shader's |
| `aliases` | 0.02 | the WebGL alias letter choice, among the most promising |
| `page` | 0.15 | the page's and script's `/*@REORDER*/` and `/*@ALTERNATIVE*/` groups |
| `keys` | 0.10 | the script's object literal key order (`{size:n,usage:136}` / `{usage:136,size:n}`) |
| `letters` | `letter_moves` | two of the shaders' one-letter names trade letters everywhere ([opt.letter_moves](#optletter_moves)); off unless `letter_moves` is above 0 |
| `short_names` | `short_name_release` | releases a name `keep_short_names` keeps, or gives it back; drawn only with `short_name_release` above 0, as that share of all the moves |

A move kind in the list is off for good: with `swizzles` off the swizzles print as written, and with `commas` off there are no comma bodies. Turn a move off when it costs bytes on average at the step counts you use: each move kind makes the space larger, and a larger space needs more steps. On INCENDIUM at 50 000 steps:
- turning on `fields` cost 11.5 bytes, and `js_names` 10;
- `operands` saved 1;
- `commas` changed nothing ([EXPERIMENTS.md](EXPERIMENTS.md#shader-and-script-passes)).

### `opt.keep_short_names`

Default `false`. Names that are one letter long as written keep their letter:
- in the shaders: module-scope names, locals (when all locals of a group are one letter and the letter is free) and struct fields. The longer names avoid those letters.
- in the script: its one-letter variables. With `opt.js.minify` Oxc's mangler leaves them alone and gives their letters to no other variable; the `js_names` move doesn't rename them.

`short_name_release` makes this a soft rule.

Use it when the source already uses one-letter names chosen with care, typically a hand-minified or previously packed shader. It shrinks the name space, so a short search finds good names sooner. On INCENDIUM turning it off cost about 33 bytes at 50 000 steps, the largest single effect in the 2026-12-08 ablation: the page was the same length, but the search's naming of the `advect` shader compressed worse. With much longer searches the gap narrows.

### `opt.short_name_release`

Default `0`. With `keep_short_names`: the share of the search's moves (0 up to, not including, 1) that release one of the kept one-letter names to the search, or give a released one its letter back. A released shader name is ranked like any other. A released script variable can be swapped like any other, and gets its letter back only where the letter is free in its scopes. At `0.01` one move in a hundred is such a move: the search starts from the author's names and drops one only when the acceptance rule takes the change.

Use it when the hand-picked names are good but probably not all of them are best. It's an error without `keep_short_names`.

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

### `opt.name_alphabet`

Default `default`. An experiment ([TODO.md](TODO.md), N1): the order in which the shader names take their letters. The search ranks the symbols; the i-th free short name of this order is what a rank gets.
- `default`: `a–z A–Z`, then two letters (the first in that order, the second `a–z A–Z 0–9`), then three.
- `frequency`: the one-letter names, and the first letters of the longer ones, ordered by how often each letter appears on the page, most first (ties in `a–z A–Z` order). The page is counted as Terser counts: printed with every name the search gives left out (the shaders' renamed names and the script's variables), the WebGL methods without aliases. The build log prints the order.
- `lower_first`: as shrinko8 does: the lower-case letters, then the two-character names without an upper-case letter, then the upper-case letters and the rest.
- `frequency_lower_first`: both.

The script's names keep their own letters. The measured passes (`inline-multi`, ...) cost their pages with the default order. A checkpoint resumes only with the order it was saved with (its pages cost otherwise).

### `opt.letter_moves`

Default `0` (off). An experiment ([TODO.md](TODO.md), N2): the weight of the `letters` move kind (as in the [table](#optskip_moves); `choices` is 0.1). The search's names are ranks: the i-th symbol takes the i-th free short name, so the ranks alone never change which letters appear. With this above 0 the state also holds a permutation of the one-letter names, and a `letters` move picks a letter the shaders print and trades it with another: with an unused letter every name with the first letter gets the second (Pakettic's rename), with a used one the two trade in every scope at once. The quick polish (also the mid-walk ones) then tries every such trade: about 52 for each letter in use. Letters a fixed name keeps (`source.names`, `/*@NAME*/`, `keep_short_names`) stay out. The script's names keep their own letters.

Checkpoints save the permutation; one saved without it loads as no permutation.

### `opt.rewrites`

Default `[]`. An experiment ([TODO.md](TODO.md), R1): rewrites of the shaders that give the same value, which the search may choose site by site, as a list: `rewrites: [arg_flips]`.
- `halves`: a float (scalar or vector; in GLSL also a matrix) times a power of two from 2^-12 to 2^12 may print divided by its inverse, and the other way round (`x*.5`, `.5*x` / `x/2.`; `x/4.` / `x*.25`). A power of two changes only the exponent, so both give the same value. Each such expression is a hidden choice like the literal spellings: a `choices` move in the walks, a single change in the polish, and in the consistent start two group moves, every one rewritten and every one as written. The choices add nodes to the tree, so a checkpoint saved without `halves` doesn't load with it, and the other way round.
- `arg_flips`: `min`, `max`, `dot` and `distance` with their two arguments either way round (`min(a,b)` / `min(b,a)`), where both arguments have one type the build knows and no side effects. The same bits either way (`min` and `max` aside from NaN and the sign of a zero, which GLSL and WGSL leave to the implementation anyway). The flips are made in place, so the tree is the same and checkpoints still load. The walks draw them as `choices` moves, the polish tries each, and the consistent start tries group moves: every call of one builtin flipped at once, and for each argument written in two or more calls of one builtin, the flips that put it first everywhere and those that put it second.

The `--no-search` page is the same with any of them: the start is the code as written. Compare with `--steps 1` builds, which make the consistent start and the quick polish.

### `opt.start_rules`

Default `[]`. An experiment ([TODO.md](TODO.md), O1): more group moves for the consistent start, the greedy descent before the walks that makes a spelling or an order the same everywhere at once (operand flips, statement runs sorted by text or by where a text first or last appears). The start keeps a group move only if the page gets smaller. As a list: `start_rules: [shared_first, decl_order]`.
- `shared_first`: two more sorts of the statement runs, the statements repeated most elsewhere in the shaders first (ties by where the text first appears): by how often the statement's whole text appears, and by how many of its runs of 6 tokens do.
- `decl_order`: every part's declarations in one order, so the shaders' heads repeat each other: declared before use, the smallest key first among those ready, by kind (variables, structs, functions) and then by the printed text, or by the text alone. Precision statements keep their places.

Without a search there is no consistent start: compare with `--steps 1` builds.

### `opt.webgl_aliases`

WebGL method aliases, TeapotTracer's `for(j in g)g[j[0]+j[6]]=g[j]`, written where the script has `CODE_WEBGL_ALIASES`. The build scores every choice of letter indices by the bytes its renamed calls save, compresses the most promising, and keeps the smallest page, which may be no aliases at all. The search keeps switching between the promising choices (the `aliases` move). Not for WebGPU: there each key must stay at its default.

- **`mode`**, default `chrome_firefox`. Which methods may get an alias. The loop gives each key to the last property with it in the browser's for-in order, and browsers enumerate in different orders.
  - `off`: no aliases; the marker is removed.
  - `unique`: only methods whose key no other WebGL property has; works in any order, fewer methods qualify.
  - `chrome`: the method wins in Chrome's order (TeapotTracer's rule). Firefox fails on the shared keys.
  - `chrome_firefox`: the method wins in both Chrome's and Firefox's order.
  - `chrome_firefox_safari`: in all three.

  Pick the widest mode the intro must run in. A competition that judges in Chrome only can use `chrome`.

  Inside `with (context)` the calls are written `/*@WEBGL*/.method(...)` and come out bare ([WRITING_INTROS.md](WRITING_INTROS.md#conventions), WebGL aliases). Then no alias may be a keyword, and the script's names are kept off the context's properties and the loop's keys. The name search keeps its own names off them, and the build skips any letter choice whose keys include a name the search doesn't rename.
- **`letters`**, default `2`. Letters in an alias: `2`, `3`, or `auto`, which tries both and keeps the smaller page. Three letters let more methods have a key of their own, but every call is a letter longer.
- **`loop_var`**, default `j`. The loop's variable, a global the loop leaves the last name in. Change it if the script uses `j`.
- **`candidates`**, default `6`. How many letter choices the build keeps per group (two or three letters, starting at the first letter or not), best by the estimate, before compressing each. The search switches between all of them. More candidates can make the unsearched page smaller: with `letters: auto` and `candidates: 100`, knits_n_sips lost 18 bytes and core_critical and highway_4k 2 each. But in a 50 000-step search on knits_n_sips the search never left the 2-letter choice it started with, so the searched size didn't change ([EXPERIMENTS.md](EXPERIMENTS.md#names)).

`--opt.webgl_aliases.mode off` shows what the aliases are worth without editing the project.

## brotli

The effort of Brotli's quality 11. The same setting serves the search's costs, the polish and the written file, so the search fits the page to the encoder that writes it. The encoder is rust-brotli 9.1.5 with three of its constants made parameters (`vendor/brotli/MANCHEGO.md`). The defaults search harder than the crate's own (2, 5 and 100, which give its streams byte for byte). The decoder is the browser's, so any setting stays valid.

- **`zopfli_passes`**, default `3` (stock 2), at least 1. The optimal parse's passes, each with costs from the one before.
- **`zopfli_candidates`**, default `5`, at least 1. The match candidates per position the optimal parse weighs.
- **`refine_iterations`**, default `1000` (stock 100). The block splitter's minimum iterations refining its starting histograms.

**Encoder experiments**, off by default: measured with `brotli_probe sizes` on fixed pages first ([TODO.md](TODO.md) E1�E5), and usable in a build to see whether a gain holds in the search. Each is slower per step, some much slower:

- **`splitter_rounds`**, default `3` (Google's C encoder: 10), at least 1. The block splitter's rounds.
- **`splitter_seed`**, default `7`. The seed of the block splitter's random samples.
- **`keep_best_pass`**, default `false`. The smallest stream over 1 to `zopfli_passes` passes instead of the last pass's: a stream per pass count, so that many times the time.
- **`zopfli_damping`**, default `0`. The passes after the first take (damping � the previous pass's costs + the new) / (damping + 1); `3` is Shrinkler's blend.
- **`context_literal_costs`**, default `false`. The passes after the first cost each literal by the clustered histogram of its block type and context in the previous pass's metablock, as the stream codes it, instead of one order-0 histogram. A metablock built per pass.
- **`context_map_search`**, default `0`. Rounds of an exact local search of the literal context map: single (block type, context) entries move to another cluster or a new one while the metablock as written gets smaller. Many metablock writes per stream.

Higher values are slower per step and may compress better. The defaults beat stock on five of the nine examples. They made the `--no-search` builds 58 bytes smaller in total, and cost about 20–25% more time per step ([BROTLI.md](BROTLI.md)). `--brotli.zopfli_passes 2 --brotli.refine_iterations 100` gives stock rust-brotli. The build prints the setting when it is not the default.

## search

The build runs the passes, then the search: independent walks at once, each from the same start on a seed of its own, then the polish of the smallest (with the wide polish, of the three smallest). It writes the smallest polished page. Each walk is DLAS (diversified late acceptance search, history 5), as in [pakettic](https://github.com/vsariola/pakettic). [EXPERIMENTS.md](EXPERIMENTS.md#search-algorithms) covers what was tried and removed (LAHC, annealing, chains, tempering, adaptive and uniform moves, and more).

Ctrl+C during the search stops every walk; the build then polishes and writes the best state so far, with a warning that the command doesn't give that page again. A second Ctrl+C quits at once.

### `search.steps`

Default `20k`. A walk's steps (a step is one candidate taken): `20000`, `20k`, `1.5m`, or `inf`, until Ctrl+C. `0` is no search (`--no-search`). The walks run at once, so the time is about that of one walk: from about 2 000 steps/s per walk for a 4K intro to tens of thousands for the minimal example.

Use a few thousand for a quick look while working on the intro, the default for a good build, and millions for the release. Depth pays: on INCENDIUM one walk of 80 000 steps averaged 3966 bytes, while the best of eight walks of 10 000 came to 3976–3979 ([EXPERIMENTS.md](EXPERIMENTS.md)). Command line: `--steps`.

### `search.seed`

Default `0`. The base seed: walk i searches on seed + i. The same seed, inputs and settings give the same file. Command line: `--seed`.

### `search.walks`

Default unset: threads / queue (8 on 32 threads), at least 1. The searches run at once:
- walk i runs on seed + i;
- each walk has its own `queue` candidates in flight, and threads / walks threads;
- the smallest result wins, and the build prints every walk's size.

A walk gives the same page alone as among others. So the report's rebuild command is the winning walk alone (`--seed K --walks 1`), which rebuilds the page at a fraction of the cost on any machine. `walks: 1` is one search on `seed`. Command line: `--walks`.

### `search.queue`

Default `4`. A walk's candidates in flight. Each candidate is a mutation of the walk's state when it was queued, and candidates are taken in queue order. A longer queue keeps more threads busy but mutates staler states. Per step, queue 4 beats 8 and 32, and 1 is about the same as 4 ([EXPERIMENTS.md](EXPERIMENTS.md)). Changes the result. Command line: `--queue`.

### `search.threads`

Default unset: all hardware threads. The worker threads, shared out among the walks. Changes the speed, not the result; the default `walks` follows it, and the rebuild command records the walks it ran. Command line: `--threads`.

### `search.polish`

Default `auto`: `wide` when the walks make 100k steps or more (or `inf`), else `quick`; the build log says when it chose `wide`. The polish after the walks:
- `quick`: the smallest walk's end, with every single change (operand order, alternatives, comma bodies, swizzle letters, alias choice) until none helps.
- `wide`: after that, also every pair swap of the names and orders and every relocation ([opt.skip_moves](#optskip_moves)). It does this on the three smallest walks and keeps the smallest. A 20 000-step walk tries only a few of these moves from where it ends.

On the nine examples at the default steps (seed 0), `wide` came to 111 bytes smaller in total (28 545 against 28 656), at 790 s of build time against 563 s. Its time depends on the size of the page and not on the steps, up to about another 20 000-step search, so `auto` leaves it out of shorter builds. On longer ones it is cheaper and still pays: resumed from checkpoints of 200k-step builds (three seeds), it beat spending its time on more steps at every step tried, by 61 bytes in total over the 27 builds at 200k, for about 12 s each ([EXPERIMENTS.md](EXPERIMENTS.md)). Command line: `--polish` (`wide`), `--no-polish` (`quick`).

## experimental

Search features that are off by default: promising, but not proven to pay. They work within each walk. [EXPERIMENTS.md](EXPERIMENTS.md#search-algorithms) describes how they did, beside the features that lost.

### `experimental.restart`, `experimental.strains`, `experimental.strain_share`

Off by default (`0`). Restarts within each walk: a search episode ends when its best hasn't improved for `restart` steps, the next starts afresh from the start state, and the best of all episodes wins.

With `strains: S`, each round after the first searches S strains of the best state so far, each with a different random share of its linked parts randomized (per shader declaration and page group). `strain_share` (above 0, at most 1) fixes that share; at 0 it is 1/S. `strains` needs `restart`.

`restart: 4000, strains: 3` helped INCENDIUM at 30 s builds. `seed: 1, restart: 8000, strains: 3` at 300 000 steps gave its best result in the days of one long search.

The settings below are the capabilities of the experiments in [TODO.md](TODO.md) (the item id in brackets), for `tools/arms_bench.py`'s arms. Each is off by default (or at today's value), so the pages stay byte for byte the same without them; each is an error where it would change nothing.

### `experimental.fixed_model_passes` (S2)

Off by default (`0`). At each of a walk's quick polishes (after its first quarter of steps, and each later one), the walk fits a Zopfli cost model to its polished best: what each literal byte, command symbol and distance symbol cost in the parse of the encoder's last pass. Until the next polish the walk costs candidates with this many Zopfli passes from that model, instead of the encoder's own passes (`brotli.zopfli_passes`) from its literal estimate. One pass is cheaper than three, and the model fits pages near the one it was fitted to; how well it ranks moves is what `brotli_probe fixed-model` measures. The model is part of the cost cache's key, and checkpoints store each walk's model, so a resume costs the walks as they were costed. After the walks each walk's best is costed again with the encoder, and the choice of the walk, the polish and the written file use the encoder as always. Not with `--no-search`.
### `experimental.walk_parts`, `.mid_polish_rounds`, `.stagnation_polish`, `.stagnation_count` (P1)

The mid-walk polishes. A walk runs in `walk_parts` parts (default `4`): after each part but the last it quick-polishes its best and goes on from the polished state with a fresh acceptance history. `1` is a walk without mid-walk polishes; 8 or 16 polish more often.

- `mid_polish_rounds` (default `0`: until none helps): at most this many rounds in each mid-walk polish; `1` is a one-round (depth-limited) polish. The final polish is unchanged.
- `stagnation_polish: S` (default `0`, off): a part also ends, and the polish runs, when the walk's best hasn't improved for S steps; a part still ends after its share of the steps (steps / `walk_parts`) at the latest.
- `stagnation_count: true` (with `stagnation_polish`): parts end only on stagnation, and `walk_parts` counts them instead: at most `walk_parts` - 1 polishes, the last part runs to the end.

Errors: `walk_parts` 0; these with `experimental.restart` (whose walks have no parts); `stagnation_count` without `stagnation_polish` or with `walk_parts: 1`; `mid_polish_rounds` without mid-walk polishes.

Arms: `python tools/arms_bench.py --out target/arms/p1 --arm base= --arm parts8="--experimental.walk_parts 8" --arm parts16="--experimental.walk_parts 16" --arm parts8r1="--experimental.walk_parts 8 --experimental.mid_polish_rounds 1" --steps 20k`, and polish on stagnation `--arm stag1k="--experimental.stagnation_polish 1000"`, `--arm stag3k="--experimental.stagnation_polish 3000"`.

### `experimental.polish_slack`, `.polish_current` (P1s)

- `polish_slack: δ` (default `0`): after a mid-walk polish, the walk's DLAS history starts δ bits above the polished cost instead of at it, so the walk may accept states up to δ bits worse than the polished one and so climb out of its basin (record-to-record travel between local optima). The walk's best is still the smallest it has seen.
- `polish_current: true`: the mid-walk polish polishes the walk's current state (where DLAS is, which may be a few bits above its best and elsewhere on a plateau) instead of its best, and the walk goes on from that.

Both need mid-walk polishes. Arms, resumed: `python tools/arms_bench.py --out target/arms/p1s --arm base= --arm slack8="--experimental.polish_slack 8" --arm current="--experimental.polish_current true" --resume-dir ../manchego/build/polish_bench/checkpoints --at 50k --steps 20k`.

### `experimental.adaptive_stop`, `.adaptive_min` (S7)

`adaptive_stop: θ` (bytes, default `0`: off) ends the walks early when they have stopped gaining: at step `adaptive_min` (default `50000`) and at every doubling after it (2×, 4×, ...), every walk records its best and waits for the others; when the best of all walks gained under θ bytes since half that step, all walks end there, and the build polishes and writes as usual. The build prints the step. All walks decide on the same numbers at the same step, so the build is deterministic; but the decision needs all the walks, so the report's rebuild command is then the whole build, not the winning walk alone. It also works with `--steps inf`.

`adaptive_min` alone is an error. Arms (the time saved shows in the wall column, the cost in the final column): `python tools/arms_bench.py --out target/arms/s7 --arm base= --arm stop05="--experimental.adaptive_stop 0.5" --steps 200k --examples all`; offline, the same rule on M1's checkpoints.

### `experimental.speculative` (S6)

`speculative: k` (default `0`: off, `search.queue` as usual) lets one walk use k threads without stale candidates. The walk keeps k candidates in flight, all mutations of its current state, and takes them in queue order. When it accepts one, the candidates still in flight were made from the state before; it drops them (they are costed, but their results are thrown away) and queues k new ones of the new current state. So every candidate taken is a mutation of the current state, as at queue 1, and with few acceptances (about 1–6% on mature walks) little is wasted: about p(k−1) of the work at acceptance rate p. The seeds still come from one generator in queue order, so a seed gives the same walk on any threads. `--debug moves` prints how many were dropped.

`search.queue` with it is an error. The default `walks` still follows `search.queue` (threads / 4), so set `--walks` for the threads each walk should have (threads / walks); the warning about busy threads counts walks × k. Arms at equal wall time (a timed experiment): `python tools/arms_bench.py --out target/arms/s6 --arm base= --arm spec8="--experimental.speculative 8 --walks 4" --resume-dir ../manchego/build/polish_bench/checkpoints --at 50k --steps 20k` (more steps for the speculative arm to compare at equal time); queue 1 against it at equal steps: `--arm q1="--queue 1" --arm spec4="--experimental.speculative 4"`.

### `experimental.mid_polish_wide` (P3)

Default `none`. Which mid-walk polishes are the wide polish ([search.polish](#searchpolish): also every pair swap and relocation) instead of the quick one: `half`, the first mid-walk polish at or after half the steps (with 4 parts, the second); `every`, all of them. On the walk's own threads, so each takes several times the quick polish's time; meant for long builds, where the walks still move in the names. Needs mid-walk polishes. Arms: `python tools/arms_bench.py --out target/arms/p3 --arm base= --arm wide_half="--experimental.mid_polish_wide half" --resume-dir ../manchego/build/polish_bench/checkpoints --at 100k --steps 100k` (both with the final wide polish, the default from 100k steps).

### `experimental.dont_look`, `.dont_look_bits` (S5)

`dont_look: true` makes the mid-walk polishes after a walk's first one faster with don't-look bits. Each polish remembers its state and, for every move of its last round, how far above the polished cost it came. The next polish first descends over only the single changes that are new, on parts that changed since (an operand, choice or comma body that differs, the swizzle set, the alias choice, a page group), or that came within `dont_look_bits` bits (default `16`) of improving last time; then the full polish runs as usual and certifies the result, so the end is a local optimum of the same moves. It may be another optimum than without (the improvements come in another order), so the pages differ; the question is whether the time saved, spent on steps, pays. `dont_look_bits` alone is an error, and so is `dont_look` without mid-walk polishes.

Arms (timed: the gain is time): `python tools/arms_bench.py --out target/arms/s5 --arm base= --arm dl="--experimental.dont_look true" --steps 20k`, then with the time saved spent on steps.

### `experimental.mildest_ascent`, `.mildest_keep` (P2)

`mildest_ascent: K` (default `0`: off) is a diagnostic of the final optimum: after the final polish, of the moves its last round costed (the single changes, and with the wide polish the pair swaps and relocations too), the K that make the page least worse are each made alone and quick-polished: first with the part the move changed held (else the polish would mostly just undo it), then the whole quick polish. The build prints a line `Mildest ascent: K least-worsening moves from C bits, each quick-polished: B better (the best at ±D bits), S back at the same cost, W worse`, and `data/build.log` has each move. `mildest_keep: true` keeps the smallest of them when it beats the polished page (an end stage); without it the page is the polished one. `mildest_keep` alone is an error.

Run on matured states, deterministic (untimed): `python tools/arms_bench.py --out target/arms/p2 --arm base= --arm ma10="--experimental.mildest_ascent 10 --experimental.mildest_keep true" --resume-dir ../manchego/build/polish_bench/checkpoints --at 200k --steps 0 --common "--polish" --examples all` (the final-page column shows what keeping gains; the diagnostic lines are in results.csv's notes column).

### `experimental.name_cycles` (L1)

`name_cycles: W` (default `0`: off; else at least 3) adds small exhaustive neighbourhoods of the names to the wide polish (the final one, and the mid-walk ones of `mid_polish_wide`): for every three places i < j < k of the module names' ranking with k − i < W, and of the local name groups whose three share a function, both rotations (i takes j's place, j k's, k i's, and backwards). With the pair swaps the wide polish already has, every assignment of the three's names among themselves is costed at once. The walks end in funnels that differ mostly in the names, and the wide polish's pair swaps are its only name neighbourhood. The moves grow as the ranking × W², so W of 6–10 keeps a round to a few times the pair swaps'. Needs a wide polish (`search.polish` wide or auto at 100k steps or more, or `mid_polish_wide`). Not done: triples of module names linked by the functions that use them or by copies (the window stands in for that), and groups of four.

Deterministic from matured states (untimed): `python tools/arms_bench.py --out target/arms/l1 --arm base= --arm cyc8="--experimental.name_cycles 8" --resume-dir ../manchego/build/polish_bench/checkpoints --at 200k --steps 0 --common "--polish" --examples all`; then on 200k builds.

## export

`--export DIR`, `--video FILE` and `--audio FILE.wav` record the built intro after the build, in Chrome or Edge, a frame at a time on a virtual clock. The recording is deterministic. The project's `export` section holds its settings, each overridable by path (`--export.duration 30`). Without one of the three outputs there is no export, and any other export option or override is an error. [How the recording works](#how-the-recording-works) explains the clock and its limits.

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
| `output.dir`, `.name`, `.title`, `.bootstrap` | `build`, `intro`, empty, `cmd` | [output](#output) |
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
| `opt.name_alphabet` | `default` | [opt](#optname_alphabet) |
| `opt.letter_moves` | `0` | [opt](#optletter_moves) |
| `opt.rewrites` | `[]` | [opt](#optrewrites) |
| `opt.start_rules` | `[]` | [opt](#optstart_rules) |
| `opt.webgl_aliases.mode`, `.letters`, `.loop_var`, `.candidates` | `chrome_firefox`, `2`, `j`, `6` | [opt](#optwebgl_aliases) |
| `brotli.zopfli_passes`, `.zopfli_candidates`, `.refine_iterations` | `3`, `5`, `1000` | [brotli](#brotli) |
| `brotli.splitter_rounds`, `.splitter_seed`, `.keep_best_pass`, `.zopfli_damping`, `.context_literal_costs`, `.context_map_search` | `3`, `7`, `false`, `0`, `false`, `0` | [brotli](#brotli) |
| `search.steps` (`--steps`, `--no-search`) | `20k` | [search](#searchsteps) |
| `search.seed` (`--seed`) | `0` | [search](#searchseed) |
| `search.walks` (`--walks`) | threads / queue | [search](#searchwalks) |
| `search.queue` (`--queue`) | `4` | [search](#searchqueue) |
| `search.threads` (`--threads`) | all | [search](#searchthreads) |
| `search.polish` (`--polish`, `--no-polish`) | `auto` | [search](#searchpolish) |
| `experimental.restart`, `.strains`, `.strain_share` | off | [experimental](#experimentalrestart-experimentalstrains-experimentalstrain_share) |
| `experimental.fixed_model_passes` | off | [experimental](#experimentalfixed_model_passes-s2) |
| `experimental.walk_parts`, `.mid_polish_rounds`, `.stagnation_polish`, `.stagnation_count` | `4`, `0`, `0`, `false` | [experimental](#experimentalwalk_parts-mid_polish_rounds-stagnation_polish-stagnation_count-p1) |
| `experimental.polish_slack`, `.polish_current` | `0`, `false` | [experimental](#experimentalpolish_slack-polish_current-p1s) |
| `experimental.adaptive_stop`, `.adaptive_min` | `0`, `50000` | [experimental](#experimentaladaptive_stop-adaptive_min-s7) |
| `experimental.speculative` | `0` | [experimental](#experimentalspeculative-s6) |
| `experimental.mid_polish_wide` | `none` | [experimental](#experimentalmid_polish_wide-p3) |
| `experimental.dont_look`, `.dont_look_bits` | `false`, `16` | [experimental](#experimentaldont_look-dont_look_bits-s5) |
| `experimental.mildest_ascent`, `.mildest_keep` | `0`, `false` | [experimental](#experimentalmildest_ascent-mildest_keep-p2) |
| `experimental.name_cycles` | `0` | [experimental](#experimentalname_cycles-l1) |
| `export.type`, `.fps`, `.duration`, `.width`, `.height`, `.start`, `.clock` | `intro`, `60`, audio length, `1920`, `1080`, `audio`, `chrome` | [export](#the-export-section) |
| `--export`, `--video`, `--audio`, `--no-audio` | off | [export](#--export-dir) |
| `--export-frames`, `--headed`, `--chrome` | off | [export](#--export-frames-list) |
| `constants`, `tokens` | none | [parameters.yaml](#parametersyaml) |
