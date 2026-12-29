# Writing an intro

How Manchego reads an intro's sources, and what they may contain.

## The examples

Ten complete intros:
- `examples/minimal/`: the smallest setup.
- `examples/kornell_box/`: a 1 KB raytracer from 2013.
- `examples/fluid_dynamics_101/`: a 1 KB fluid simulation from 2019 that reads its own shader aloud.
- `examples/highway_4k/`: a 4 KB raymarcher with music from 2013, with a readable script that `opt.js.minify` minifies and a post-processing shader.
- `examples/core_critical/`: a 4 KB intro from 2018 with four shaders that share their uniforms through `common`, and resolution tokens.
- `examples/knits_n_sips/`: a 4 KB path traced still image from 2023: a 16 KB scene shader, a shared hash in `common`, and a readable script.
- `examples/newton_protocol/`: a 4 KB WebGL 2 intro from 2019 with music: physics, a path tracer, a blur and temporal anti-aliasing in four shaders with several render targets.
- `examples/virgo_1302/`: a 4 KB WebGL 2 intro from 2020 with music: two black holes ray marched through their gravity, lit through a 3D shadow map drawn layer by layer, with an output array and 2D and 3D samplers.
- `examples/incendium/`: a 4 KB WebGPU intro from 2025: a 3D fire simulation, its rendering and the music in twelve WGSL compute shaders, some templated by the script at run time.
- `examples/feenikslintu/`: a 4 KB WebGPU executable graphics entry from 2025 on INCENDIUM's engine: six fire simulations shaped by Bézier splines into a phoenix, ray marched together into one image.

The old intros were converted from jsexe and TeapotTracer's PNG packer; their READMEs list what changed.

## Conventions

### The page

**It starts with a tag a browser recognizes as HTML:** `<html>`, `<body>`, `<p>`, `<b>`, `<script>` and a few others. The `.cmd` serves the page without a Content-Type, so the browser guesses the type from the first bytes, and a page that starts with `<canvas` or with text is shown as plain text. `<name>_uncompressed.html` works either way, because there the file extension decides.

With `output.server: zip` the page is a `.htm` file, so it needs no such tag, and a leading `<html>` is left out.

`<html>` plus a line break is a word in Brotli's built-in dictionary, so its typically least bytes. Line break is added automatically. So you can write `<html><canvas>...` and it becomes `<html>\n<canvas>...`.

### Placeholders

Plain words that the build replaces:

- **`CODE_<PART>`** in the page marks where the script goes (`CODE_MAIN`; [several parts](SETTINGS.md#several-script-parts) each have a `<script>` element), and in the script, inside a template literal, where each shader part goes (`CODE_SCENE`) ([SETTINGS.md](SETTINGS.md#js)).
- **`CODE_WEBGL_ALIASES;`** in the script marks where the [alias loop](#webgl-aliases) goes.
- **`P_...` tokens** get their values from [`parameters.yaml`](SETTINGS.md#tokens). Any `P_[A-Z0-9_]+` left in the script after templating is an error, which catches typos.

### Annotations

Comments such as `/*@REORDER*/`, `/*@ALTERNATIVE*/`, `/*@NAME x*/`, `/*@INCLUDE "file"*/` and `/*@DEBUG*/` say what may be reordered or chosen, name things, put files together and keep debugging code out of the page. [ANNOTATIONS.md](ANNOTATIONS.md) has them all, with the rules for the page, the script and the shaders. Names can also be picked in the project file ([source.names](SETTINGS.md#sourcenames)).

### Shaders

Fragment shaders in GLSL ES 1.00 (WebGL 1) or GLSL ES 3.00 ([WebGL 2](#webgl-2)); for WGSL see [WebGPU](#webgpu).

- **Names.** A module-scope name may exist only once across the parts. Any part may declare uniforms; a uniform in `common` is shared by every shader. Each shader has its own `main` (all but the first are renamed internally).
- **Arrays.** Any variable, parameter, struct member or return type may be an array of a built-in type or a struct. The size is a constant integer expression: literals, `const int`s and `const uint`s (those of `common` too), operators, `int()` and `uint()`. It is printed as its value (`float a[N * 2]` as `float a[8]`), so the constant goes when nothing else uses it. A constant whose value is an alternative can't be in a size.
- **Structs** may be declared in functions. They are printed in front of the function, with a name of their own.
- **The preprocessor** handles `#define` (with parameters too), `#undef`, `#if` / `#ifdef` / `#ifndef` / `#elif` / `#else` / `#endif` with `defined`, and `\` line continuations; `GL_ES` is defined, `#pragma` and `#line` are dropped.
- **Prototypes** are dropped, and the functions put in an order that needs none.
- **Expressions** are full GLSL ES 1.00: assignments, compound assignments, `++` / `--` and the comma operator work inside expressions too (`a = b = c`, `sin(s += .7)`, `x * (t = t.zxyw)`, `v[i++]`). The passes treat them as writes: they never reorder, duplicate, inline or drop them in a way that changes the order of evaluation.
- **Literals** with an exponent may print without one: `1e-4` or `.0001`, a choice for the search, since runs of zeros may compress better. A float zero prints `0.` or `.0`, also a choice. WGSL's `if`, `while` and `switch` conditions may print with their optional parentheses, another choice.

### WebGL 2

GLSL ES 3.00 goes through the same parser, passes and search as GLSL ES 1.00 (it is the same language with more builtins and types). The differences:

- The shaders declare their outputs, `out vec4 O;` or `layout(location = 1) out vec4 V;` for several render targets (locations 0 to 7). Outputs are renamed like any other name, and writes to them are side effects, as with `gl_FragColor`. Each shader's outputs need their own names (`outLight`, `outBlur`), since the shaders are one program. An output array, `out vec4 O[2];`, takes locations 0 and up.
- `#version 300 es` must be the first line of a shader. The build writes it in front of `CODE_COMMON` when the script has that marker (common goes first in every shader), else in front of each shader's code. A `#version` line in the GLSL files is dropped, so they can stay valid on their own. The vertex shader in the script writes its own: `` `#version 300 es
in vec4 p;void main(){gl_Position=p;}` ``.
- The WebGL aliases are checked against the WebGL 2 context's names, which are more (232 in Chrome against 144), so a key may go to another method than with WebGL 1: with WebGL 2, Chrome's `j[0]+j[6]` gives `ge` to `getInternalformatParameter`, not `getExtension`.
- The rest of GLSL ES 3.00's syntax: arrays (`float a[3]`, `float[3] a`, `vec2 c[] = vec2[](...)`, `float[3](...)`, `a.length()`), `uint` literals (`7u`, `0x1Fu`, printed as written and never folded), `do ... while`, `switch` with `case` / `default` (dead code after a `break` is dropped up to the next label), a `for` declaring several variables (`for (float t = 0., i = 0.; ...)`), and `flat` / `smooth` / `centroid` on `in` / `out`. A float's `f` suffix is dropped and an octal literal is printed in decimal.
- Uniform blocks, `layout(std140) uniform Name { ... };`, with or without an instance name (which may be an array). The layouts are `std140`, `row_major` and `column_major`, the last two on members too; a default layout, `layout(std140) uniform;`, isn't parsed. A block stays with all its members even if no shader reads it, the members keep their order, and so do the blocks of a part: the buffers and the block indices don't change. [Below](#uniforms) is how the script names them.
- `in` variables (from a vertex shader) parse, but the script's vertex shader has none to give.
- A `webgl1` project whose shaders declare `in` / `out` variables or uniform blocks stops with an error that says to set `api: webgl2`.

### WebGPU

With `api: webgpu` the shaders are WGSL. `src/wgsl/` parses and prints it into the same tree as GLSL, so the passes, the search, the page and the compression serve both. The differences:

- **Parts** are shader modules: `common` (no entry point) and one part per module, with its `@compute`, `@vertex` and `@fragment` functions ([their names](#entry-points)). Other declarations' names can't start with `main`. Module-scope declarations may come in any order, and the search moves them freely.
- **The language**: all of WGSL: structs, `const` / `override` / `var<space, access>` / `alias`, attributes, `let` / `var` / `const`, `loop` / `continuing` / `break if`, `switch`, pointers (`&x`, `*p`, `p[i]` through a pointer), templated types and calls (`array<f32, 4>(...)`, `bitcast<u32>(x)`). `enable` / `requires` / `diagnostic` directives are kept as written, `const_assert` and `@must_use` are dropped. There is no preprocessor (the `/*@DEBUG*/` and `/*@DROP*/` blocks still work). Literals are printed shortest with their suffix kept (`1u`, `2i`). An attribute's arguments are literals (`@workgroup_size(8)`), a template's sizes literals or a constant's name, not expressions.
- **Extensions**: what `f16`, `clip_distances`, `dual_source_blending` (`@blend_src`), `primitive_index`, `subgroups` and `subgroup_size_control` add, and the language features `requires` can name: storage textures that are read, `buffer_view`, `immediate_address_space`, `linear_indexing`, `packed_4x8_integer_dot_product`, `pointer_composite_access`, `subgroup_id`, `swizzle_assignment`, `texture_and_sampler_let`, `texture_formats_tier1`, `unrestricted_pointer_parameters`. A name an extension adds after these is an error, `'x' is not declared`. The script asks for the feature (`requiredFeatures: ['subgroups']`). A `@diagnostic` filter on a statement or a block that silences its rule moves to the function's attributes, and one that makes it an error is dropped: neither changes what the shader does.
- **Names** avoid WGSL's keywords, its many reserved words, the predeclared types and builtins, `_`, `__` prefixes and the substituted letters.
- **The passes** are WGSL-aware:
  - *Types.* WGSL converts only abstract literals, so a literal is substituted only where its type stays the same (`256u` for a `u32` parameter), a call isn't replaced by an untyped literal, a parameter is never written, and only locals with declared, equal types merge in `reuse`.
  - *Side effects.* Writes through pointers, every module `var`, `textureStore`, atomics and barriers. Subgroup and quad calls count as one too, since their values depend on which invocations get to them.
  - *`simplify` adds* `*&x` → `x`, `(*p)[i]` → `p[i]`, `2.` → `2` where an abstract int converts, `vec3f(0.)` → `vec3f()` and `vec3f(x,1,2)` → `vec3(x,1,2)` where a concrete argument fixes the type.
  - *Typed folds*, constant calls and loop bounds from `break` run with WGSL's types (`vec3f`, `vec2i`, `mat2x3f`, `array<T,N>`, a `let` typed by its value): an abstract int takes the type it meets (`x*0` of an `f32`, `3./2` is 1.5), a fold keeps the element type (`vec3f(1,2,3).xy` → `vec2f(1,2)`), a constant argument to an `f32` parameter computes as an `f32`, and suffixed literals (`1u`, `2f`) and `f16` stay as written.
  - *`float-loops`* takes a counter used only in `f32(i)`, in its update and in comparisons with abstract int literals (`i<8`, which then reads 8 as an `f32`).
  - *Not run on WGSL:* comma bodies and assignments inside expressions (WGSL has none).
  - *No `?:`.* Where GLSL's `simplify` writes `return c ? a : b;`, the search may print `return select(b, a, c);` instead of the `if` (a choice, where a, b and c are pure and a and b have a concrete type).
- **The search** reorders statements that can't see each other: `&x` reads and writes `x`, and barriers, atomics, `*p`, pointer `let`s and substituted letters keep their statements in place (pointer parameters are separate roots, as WGSL's alias rules require). Operands of `&`, `|` and `^` swap too, and so do a loop condition's; with a matrix anywhere, `*` swaps only where the types show neither operand is a matrix (as in GLSL). An integral literal in a float constructor prints as `1` or `1.` (`vec3f(1, x, 2)`), a choice as GLSL's `vec3(1)` / `vec3(1.)` is.
- **No aliases**: the alias trick renames the methods of one object, found by a for-in over it in an order recorded per browser. WebGPU spreads its methods over many objects (adapter, device, queue, command encoder, pass encoder, buffer, canvas context), several of them made anew every frame, and an intro calls each method once or twice (INCENDIUM: 22 methods on 7 kinds of object, 3 calls at most), so each object would need a loop of its own that costs more than its renamed calls save. `opt.webgl_aliases` with `api: webgpu` is an error. With `opt.js.minify`, `GPUBufferUsage.*`, `GPUTextureUsage.*`, `GPUShaderStage.*`, `GPUMapMode.*` and `GPUColorWrite.*` become numbers.

### The script

The script is stripped token by token, without a parser: comments and whitespace go, line breaks become `;` where needed. Strings, template literals and regular expression literals stay as written.

[`opt.js.minify`](SETTINGS.md#optjsminify) runs Oxc on it: constant folding, dead code removal, shorter statements and one-letter names for every variable, top-level ones included (all script parts are minified as one script, so its globals are its own).

- It keeps every template literal without `${}` exactly as written, since those hold the markers and uniform names.
- It replaces `gl.CONSTANT` (the `source.webgl_context` variable) with the constant's value, so the source can stay readable. A WebGL constant the table doesn't know is an error.
- Variables the script doesn't declare (`onclick`, the alias loop's `j`) keep their names. The search renames those the script assigns ([opt.js.rename_globals](SETTINGS.md#optjsrename_globals)), which the top-level variables become too ([opt.js.drop_top_level_vars](SETTINGS.md#optjsdrop_top_level_vars)).
- Oxc compresses the script as a block, `{...}`, and the block comes off afterwards: Oxc keeps a script's top-level `let` and `const` (another script could read them), in a block it inlines constants like `const rowLen = 12027` as Closure Compiler did (VIRGO 1302's music player: 74 bytes).

### Names the script and the shaders share

#### Uniforms

Uniforms keep working after renaming because the script names them in template literals, `` g.getUniformLocation(p, `u_time`) ``. The build replaces `` `u_time` `` with the new name, so every uniform the shader uses must be written like that. A uniform the script never looks up, such as a sampler left on texture unit 0, needs nothing: it is renamed too, and nothing depends on its name.

The longer names of struct members, array elements and uniform blocks work the same, each name in them replaced: `` `lights[1].colour` ``, `` g.getUniformBlockIndex(p, `Scene`) ``, `` g.getUniformIndices(p, [`Scene.tint`]) `` (the block's name, not its instance's; without an instance the member alone, `` `tint` ``). The template literal must be the whole name, with its indices as numbers: `` `lights[${i}].colour` `` isn't replaced. A block that the script binds by number (blocks have the indices 0, 1, ...) needs no name.

#### `$name`

`$name` inside the script's template literals names a module-scope shader declaration (`` `$smoke_out` ``, or several in a row, `` `$velocity_out$smoke_out$tmp`[i] `` or `` `$A$B$C`[i] ``), in GLSL as in WGSL.

Each one counts as used (dce keeps it), gets a one-letter name before all other names, so a string of them can be indexed by character, and is replaced with its new name in the script (with `rename` skipped, with its name as written).

A GLSL uniform may also be named as a whole template literal, `` `u_time` `` (for `getUniformLocation`); WebGPU binds its resources by number, so WGSL has only the `$name` form.

#### Entry points

A WebGPU pipeline without an `entryPoint` takes its module's only function of the stage. That is the smallest: the build then prints every entry point under one short name, which no module-scope declaration has.

A module with several of one stage needs them named. `entryPoint: 'march'` (also `d.entryPoint = 'march'`, and either side of a `?:`) becomes the name the shader's `march` gets. Where the script puts the name together or keeps it elsewhere, write it as `` `$march` ``, as for any other declaration. Entry points in different modules may have one name, and then print alike. One the script doesn't name, beside another of its stage, is an error.

#### Overrides

A pipeline's `constants` set the shaders' `override`s by name. `constants: {STEPS: 64}` (also `{STEPS}`, `d.constants.STEPS = 64`, and either side of a `?:`) gets the name the shader's `STEPS` gets. Where the script keeps the constants elsewhere, name them `` `$STEPS` ``: `` c = {[`$STEPS`]: 64} ``. An override with an `@id` goes by its number, which stays.

### Substituted letters

A script can edit the shader text before it compiles it, replacing single letters with other text (`` code.replaceAll(`Z`, data) ``). `source.substituted_letters` lists those letters, so the packer keeps every one of them intact in its output:

- A substituted letter may appear in the shaders undeclared, as a name of its own. The passes treat it as a name of unknown type and leave it alone.
- No generated shader name contains one of the letters, so a `replaceAll` can't hit a renamed variable.
- The build stops if a letter shows up inside any longer word of the output, keywords and builtins included (`gl_FragColor` rules out `F` and `C`). So choose letters the shaders don't otherwise use.
- Statements that use a letter keep their place in the search. A function that uses one keeps its locals off every `$name`'s name, since the script may put a `$name` there.

It doesn't touch the script: template literals are never minified, so the script's `` `ZWXYQ` `` stays as written. INCENDIUM uses `ZWXYQ` to compile one shader several times with different values. `` `ZWXYQ`[k] `` is replaced with the blur's buffers (`$name`s), its size and stride, or a multigrid level's offsets and sizes. Any `Z` left over becomes the music data, `array(Z)`.

### WebGL aliases

Write `CODE_WEBGL_ALIASES;` where the alias loop should go (after `getContext`), and call every method by its full name:
```js
g = c.getContext(`webgl`);
CODE_WEBGL_ALIASES;
g.bindBuffer(34962, g.createBuffer());
```
The build writes the loop there, `for(j in g)g[j[0]+j[6]]=g[j]`, and renames the calls that are safe with it (`g.bf(...)`), or removes the marker when no aliases make the page smaller. Without the marker no calls are renamed, so a script may do its own renaming.

A script that does its own aliasing isn't checked: test it in each browser.

#### Inside `with`

Inside `with (g)`, mark each call on the context with [`/*@WEBGL*/`](ANNOTATIONS.md#webgl) in place of `g`, and the page has the call bare: `bf(34962,cB())`. An alias that is a keyword (`if`, `in`, `do`, ...) is not used for a bare call. Inside `with` every property of the context is in scope, and the loop gives one key to every property, not just the methods the script calls, so a letter choice where a script name equals one of its keys is left out.

The name search still renames the script's variables inside `with (context)` and keeps them off every property of the context and every key of the letter choices it switches between (a `with` on anything else still keeps every name as written).

fluid_dynamics_101, kornell_box, knits_n_sips, highway_4k, newton_protocol and core_critical use it: 1 to 20 bytes smaller than the context's name in front of every call.

#### Calls whose arguments may differ

Three calls most intros make are written as an annotation, and the search picks their arguments: the `bufferData` of the triangle over the screen, its `vertexAttribPointer`, and `getExtension`. Written out they are an error. See [WebGL calls](ANNOTATIONS.md#webgl-calls).

```js
g.bindBuffer(34962, g.createBuffer());
/*@WEBGL_BUFFER_DATA*/ // Variants of g.bufferData(34962, new Float32Array([1, 1, 1, -3, -3, 1]), 35044)
/*@WEBGL_VERTEX_ATTRIB_POINTER*/ // Variants of g.vertexAttribPointer(0, 2, 5126, 0, 0, 0)
```

`WEBGL_BUFFER_DATA` moves the triangle's corners, and the build doesn't check that the page allows it. It does when the vertex shader only does `gl_Position = p` and nothing uses `CULL_FACE` or `gl_FrontFacing`: see [when it is safe](ANNOTATIONS.md#when-webgl_buffer_data-is-safe), and how to keep a triangle as it is.

#### Browsers

The loop gives each alias to the last property with it in the browser's for-in order, and browsers enumerate in different orders: with index 9, `bindBuffer`, `bindTexture` and `blendColor` all get `br`, and Chrome gives it to `bindTexture`, Firefox to `blendColor`. [`opt.webgl_aliases.mode`](SETTINGS.md#optwebgl_aliases) picks which methods may be renamed: those that get their alias in the orders of the browsers it names (by default Chrome and Firefox), or with `unique` only those whose alias no other WebGL property has. Fewer qualify for `unique`, which can cost all that the aliases save.

The orders are `page::WEBGL1` (Chrome 158), `page::FIREFOX` (Firefox 161) and `page::SAFARI` (Safari 27) for WebGL 1, and `page::WEBGL2` (Chrome 156), `page::FIREFOX2` (Firefox 161) and `page::SAFARI2` (Safari 27) for WebGL 2, recorded with [tools/webgl_order.html](../tools/webgl_order.html), which records both: open it in a browser to record another one.

#### How the letters are chosen

The build reads which methods the script calls and how often (after the `DEBUG` and `DROP` blocks and minifying), then tries every set of increasing letter indices: 276 for two letters, 1330 for three, the first index included (`j[1]+j[6]` is allowed). Each set is scored by the bytes its renamed calls save under the mode. The best 6 starting with the first letter and the best 6 starting elsewhere are compressed with the page. Before the size search these become the search's alias choices, best first, and the search moves between them like any other choice. Leaving the aliases out is a choice only when it compresses best, because without the loop the minified script differs and so do its variables. With `--no-search` the smallest page wins.

The loop aliases the constants too (`COLOR_ATTACHMENT0`), and their for-in order isn't recorded. With a first index other than 0 a method's alias can be a constant's (constants start with a capital, methods don't), so such a method is never renamed.

`letters` sets the alias length: 2 (default) or 3, which lets more methods have an alias of their own but makes every call one byte longer. `auto` tries both. In the examples 3 letters never win.
