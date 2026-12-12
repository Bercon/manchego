# Fluid Dynamics 101

"This year I participated in the PC 1k intro category in the Assembly 2019 demoscene competition with my entry “Fluid Dynamics 101” and placed 3rd."

Source: https://ylilammi.com/posts/2019-10-20-fluid-dynamics-101/

## Building

From `manchego/`:

```
cargo run --release -- examples/fluid_dynamics_101
```

## Converted from the 2019 version

The 2019 version was built with Shader Minifier for the shader, Closure Compiler for the script, then jsexe to pack it into a self-unpacking PNG. Manchego does all of that now. Changes:

* **The shader is a template literal, `` `CODE_SCENE` ``,** filled in with the minified `scene.glsl` (formerly `formatted.c`). Before, the minified shader was pasted into the script by hand. The shader needed no changes.
* **The uniforms are named in template literals (`` `e` ``, `` `r` ``),** so the build can rename them.
* **The WebGL aliases are Manchego's** (`opt.webgl_aliases`, `source.webgl_context: p`). The 2019 intro had its own `for (r in p) p[r[0] + r[6]] = p[r]` loop with every call bare inside `with (p)`, whose short names depended on the browser's for-in order: it gives both `compileShader` and `clearDepth` the name `ce`, and current Chrome lists `clearDepth` last, so the 2019 intro no longer compiles its vertex shader and stays black. Now the calls stay bare inside `with (p)`, each marked `/*@WEBGL*/.method(...)`, and the build writes the loop where `CODE_WEBGL_ALIASES` is, picks the letters (`j[0]+j[6]` at the last measurement, as in 2019), and aliases only the methods whose key works in Chrome, Firefox and Safari (`mode: chrome_firefox_safari`); `compileShader` keeps its full name.
* The canvas no longer sits over a PNG, but the script still sets `position: fixed` and the size, as before.
* The shader that gets read aloud is now Manchego's minified version, so some of the single-letter names differ.

## Credits

* Bercon (HBC): code, graphics, speech(?)
