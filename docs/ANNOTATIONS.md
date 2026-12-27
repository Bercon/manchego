# Annotations

Annotations are comments of the form `/*@NAME*/` that tell Manchego something about the code next to them: which statements may trade places, which spellings to choose between, what to call a name. Other tools call such comments *magic comments*, *markers*, *tags*, *pragmas* or *directives*; in Manchego they are all annotations. The form is the one JavaScript minifiers use for theirs (Terser's and Rollup's `/*@__PURE__*/`).

| Annotation | Where | What it does |
|---|---|---|
| [`/*@REORDER*/` `/*@AND*/` `/*@END_REORDER*/`](#reorder) | page, script, shaders | The members may come in any order; the search keeps the one that compresses best. |
| [`/*@ALTERNATIVE*/` `/*@OR*/` `/*@END_ALTERNATIVE*/`](#alternative) | page, script, shaders | One member is printed; the search picks which. |
| [`/*@NAME x*/`](#name-and-keep) | script, shaders | The name just before it becomes `x`. |
| [`/*@KEEP*/`](#name-and-keep) | script, shaders | The name just before it stays as written. |
| [`/*@WEBGL*/`](#webgl) | script | A call on the WebGL context inside `with (context)`. |
| [`/*@WEBGL_BUFFER_DATA*/`](#webgl-calls) | script | The `bufferData` of a triangle over the whole screen; the search picks its corners and usage. [Not safe for every page](#when-webgl_buffer_data-is-safe). |
| [`/*@WEBGL_VERTEX_ATTRIB_POINTER*/`](#webgl-calls) | script | Its `vertexAttribPointer`; the search picks `normalized` and the stride. |
| [`/*@WEBGL_GET_EXTENSION name*/`](#webgl-calls) | script | `getExtension`; the search picks the name's upper and lower case. |
| [`/*@INCLUDE "file"*/`](#include) | script, shader files | The file's text in its place. |
| [`/*@DEBUG*/` `/*@END_DEBUG*/`](#debug-and-drop) | script, shader files | Kept only in `data/debug.html`. |
| [`/*@DROP*/` `/*@END_DROP*/`](#debug-and-drop) | script, shader files | Always dropped. |

Also covered below: the [alternative comment](#alternative-comments) `/*| ... */` in the shaders.

## The rules

- **Upper case only.** `/*@` followed by another upper case word is an error, which catches typos (`/*@END_REODER*/`), and so is a known word in lower case (`/*@reorder*/`).
- **Other `/*@...*/` comments stay**, so `/*@__PURE__*/` and the like reach the minifier untouched.
- **Nothing is checked.** The author vouches that the members of a `REORDER` are independent and that the members of an `ALTERNATIVE` do the same thing, and that a triangle's corners may move ([`WEBGL_BUFFER_DATA`](#when-webgl_buffer_data-is-safe)). Test the page.

## REORDER

```js
/*@REORDER*/
c.width = W; /*@AND*/
c.height = H; /*@END_REORDER*/
```

An `/*@AND*/` ends the member before it, and `/*@END_REORDER*/` ends the last one. The members may trade places, and the search keeps whichever order compresses best. Groups go anywhere a comment may (CSS included) and nest: a `REORDER`'s member may be an `ALTERNATIVE`, and the other way round.

- **Page (HTML and CSS)**: a member is the text between the annotations, trimmed, and the members are joined without a separator, so give each CSS declaration its own `;`:
  ```html
  <div style="top:0;
  /*@REORDER*/
  color:#fff; /*@AND*/
  font-size:9vh; /*@END_REORDER*/
  left:0">
  ```
- **Script**: the members are statements, so the annotations sit between statements. A member's own `;` comes off, and the members get one between them. The minifier (Oxc) never moves code across an annotation; a group in dead code that the minifier drops is an error.
- **Shaders**: inside a function, a group is either
  - of whole statements, with each annotation after a `;`, `{` or `}`. The members trade places whole, on top of the statements the search already finds independent by itself.
  - or of terms, with each member starting with its operator: `+ a /*@AND*/` in a sum of `+` and `-`, or `* a /*@AND*/` in a product.

  A group between declarations is dropped, since the search orders declarations itself. A group's annotations must be at the same brace depth.

## ALTERNATIVE

```js
/*@ALTERNATIVE*/
B.style.opacity = 7 - .5 * t; /*@OR*/
B.style.opacity = 7 - t / 2; /*@END_ALTERNATIVE*/
```

One member is printed: the search tries each one and keeps whichever compresses best. In the page and the script, a member is what it is in a [`REORDER`](#reorder).

In the script a group may also stand inside an expression: `x = /*@ALTERNATIVE*/ t / 2 /*@OR*/ .5 * t /*@END_ALTERNATIVE*/;`. With `opt.js.minify` the minifier then minifies each member as an expression of its own, and puts parentheses around it where the code around needs them (`2 * (a + b)`). A group counts as inside an expression when its first marker comes right after `=`, `(`, `[`, `,`, `?`, an operator or a keyword such as `return`; anywhere else it is a statement group.

In the shaders an `ALTERNATIVE` is one of three kinds:

- **Statements**, anywhere in a function body. The chosen member's statements are printed in place, without braces. The names a member declares are its own (two members may each declare `var w`), and the code around the group may not declare them again. Members that are each one statement, alike but for its value (`var w = a; /*@OR*/ var w = b;`, `p = a; /*@OR*/ p = b;`, `return a; /*@OR*/ return b;`), become `var w = (a /*| b */);`, so the code after the group can use `w`.
- **Expressions**: `f(x, /*@ALTERNATIVE*/ a, /*@OR*/ b, /*@END_ALTERNATIVE*/ y)`, each member ending in the same `,` or none. It becomes the alternative comment `(a /*| b */)`. The members hold no comments and no other annotations.
- **Functions**, between declarations: each member is one whole function, all with the same header (attributes, name, parameters and result as written). They become one function whose body is the alternative of their bodies.

A function holding a statement alternative is never inlined, and neither is a function called in one.

### Alternative comments

In the shaders (GLSL and WGSL), an expression may also carry its alternatives directly, each in a `/*| ... */` comment right after it:

```glsl
float h = (e /*| e*1. */);
col *= x * x /*| pow2(x) */;
```

The search picks whichever compresses best. The source as written uses the first one, so other tools compile it unchanged. Each comment holds exactly one expression. The comments end the whole expression before them, so put it in parentheses when it is part of a larger one.

## NAME and KEEP

An annotation right after a name picks that name:

```glsl
float heat /*@NAME H*/;
float x /*@KEEP*/;
```

```js
let counter /*@NAME Q*/ = 0, device /*@KEEP*/;
```

- **`/*@NAME x*/`** gives every name written `heat` the name `H`, in every shader. The name is letters, digits and `_`.
- **`/*@KEEP*/`** keeps the name as written. A short name stays out of everyone else's way; a long one is never renamed.

The annotation names the identifier just before it, so it must follow a name. One annotation is enough: it covers every place the name is written.

- **Shaders**: module-scope names, locals and struct fields. The script's `$name`s follow the shader names. Locals written with the same name in one function (two loops' `i`) may keep it in both.
- **Script**: a declared variable, or an undeclared global the script assigns. It is renamed before anything else, and neither Oxc's mangler nor the search renames it afterwards. This works with and without `opt.js.minify`.
- **Page markup** has no variables, so an annotation there is an error.

Errors:
- the same name annotated twice, differently;
- a name already in use;
- a variable written as a shorthand property (`{device}`).

`source.names` in the project file does the same as `/*@NAME*/` without touching the source, and a name picked in both places is an error. See [SETTINGS.md](SETTINGS.md#sourcenames).

## WEBGL

With `CODE_WEBGL_ALIASES;` in the script, the build renames the context's method calls to short aliases (`g.bindBuffer` → `g.bf`). Inside `with (g)`, mark each call on the context with `/*@WEBGL*/` in place of `g`:

```js
with (g) {
  /*@WEBGL*/.bindBuffer(34962, /*@WEBGL*/.createBuffer());
}
```

The page has the call bare: `bf(34962,cB())`, or the full name where the method gets no alias. The method follows right after the annotation, starting with its `.`; the annotation takes nothing inside it. See the [WebGL aliases](WRITING_INTROS.md#webgl-aliases).

## WebGL calls

Some WebGL calls do the same with other arguments, and one of them may compress better. Each of these annotations stands for such a call, the whole of it, and the search picks the arguments. A comment beside it tells the reader what it becomes:

```js
/*@WEBGL_GET_EXTENSION OES_texture_float*/ // Variants of g.getExtension('OES_texture_float')
/*@WEBGL_BUFFER_DATA*/ // Variants of g.bufferData(34962, new Float32Array([1, 1, 1, -3, -3, 1]), 35044)
/*@WEBGL_VERTEX_ATTRIB_POINTER*/ // Variants of g.vertexAttribPointer(0, 2, 5126, 0, 0, 0)
```

| Annotation | The call as written without a search | What the search may change |
|---|---|---|
| `WEBGL_BUFFER_DATA` | `g.bufferData(34962,new Float32Array([1,1,1,-3,-3,1]),35044)` | The corners: any triangle that covers the screen, its numbers whole and at most 3 (`1,1,-3,1,1,-3`). The usage, a hint: 35040, 35044 or 35048, and WebGL 2's six more. |
| `WEBGL_VERTEX_ATTRIB_POINTER` | `g.vertexAttribPointer(0,2,5126,0,0,0)` | `normalized`, which does nothing with floats: `0` to `5`, `!0`, `!1` or `5126`. The stride: `0` or `8`, the size of two packed floats. |
| `WEBGL_GET_EXTENSION name` | ``g.getExtension(`name`)`` | The name's case, which WebGL ignores: as written, `oes_texture_float` or `Oes_texture_float`. |

- **The context** is `source.webgl_context`; inside `with (g)` the call comes out bare, as with [`/*@WEBGL*/`](#webgl). The method gets its alias like any other.
- **No `;` is needed** after it. It may also stand in an expression: `x = /*@WEBGL_GET_EXTENSION name*/`.
- **Writing the call out is an error.** Where the script calls `bufferData` with such a triangle, `vertexAttribPointer` with these arguments or `getExtension` with a name in quotes, plainly or with `/*@WEBGL*/`, the build stops and names the annotation. Calls with other data, other attributes or a name in a variable are written as usual and stay as they are, and so do calls in a `DEBUG` block. To keep a triangle as it is, see [below](#when-webgl_buffer_data-is-safe).

In every other call only a boolean's spelling may change (`depthMask(0)` or `depthMask(!1)`), as in the rest of the script.

### When WEBGL_BUFFER_DATA is safe

The search moves the triangle's corners and changes their order, so the picture may depend only on the area it covers, the whole screen. **Manchego doesn't check this; by writing the annotation you vouch for it:**

- **Vertex shader:** its only input is the corner, a `vec4`, and all it does is pass it on: `attribute vec4 p;void main(){gl_Position=p;}`. No varyings, no scaling, no `gl_VertexID`.
- **Winding:** no `gl.enable(gl.CULL_FACE)`, and no `gl_FrontFacing` in the fragment shaders. The corners may run either way round.
- **Drawing:** only whole triangles of all three corners, `gl.drawArrays(gl.TRIANGLES, 0, 3)`. No lines or points.
- **The buffer:** nothing else reads it or writes to it (`bufferSubData`, a second attribute, transform feedback).

`gl_FragCoord` is fine: it doesn't depend on the corners. The other two annotations are safe wherever the call they stand for is the one you want.

If any of these doesn't hold, write the call yourself, with the numbers in a variable. The build then leaves it as it is:

```js
corners = [1, 1, 1, -3, -3, 1];
g.bufferData(34962, new Float32Array(corners), 35044);
```

## INCLUDE

```glsl
/*@INCLUDE "scene.glsl"*/
```

In a shader file (GLSL or WGSL) or the script, the annotation is replaced with that file's text before anything else reads the source. A shader part can then be one file that pulls in the others, and a script can keep nested code, such as an AudioWorklet's source inside a template literal, in a file of its own.

- The path is in double quotes, relative to the including file.
- Included files may include others; a file that includes itself, directly or through others, is an error.
- In shaders, a file's `DEBUG` and `DROP` blocks are dropped before its includes are read. In the script the includes go in first, and the blocks are resolved afterwards.
- The included files are project files: `--clean` refuses an output folder that holds one.

## DEBUG and DROP

```js
/*@DEBUG*/
if (!g.getShaderParameter(s, 35713)) throw g.getShaderInfoLog(s);
/*@END_DEBUG*/
```

- **`/*@DEBUG*/` ... `/*@END_DEBUG*/`** is kept only in `data/debug.html`: shader compile errors, time overrides, pixel hashes. In a shader file it is always dropped.
- **`/*@DROP*/` ... `/*@END_DROP*/`** is always dropped: code only your own tools use.

They are cut out of the text before anything parses it, so a block may hold anything, even half a statement, and blocks nest. A marker alone on its line takes the line with it. They work in the script and the shader files, not in the markup.

Placeholders such as `CODE_WEBGL_ALIASES;` and `CODE_MAIN` are plain words in the script, not comments; [WRITING_INTROS.md](WRITING_INTROS.md#placeholders) explains them.
