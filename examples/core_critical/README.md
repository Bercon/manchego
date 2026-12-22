# Core Critical

4k intro by Half-Bit Cheese (HBC-00016). It placed 1st in the Assembly 2018 4k intro competition.

Pouet: https://www.pouet.net/prod.php?which=77372

## Building

From `manchego/`:

```
cargo run --release -- examples/core_critical
```

## Converted from the 2018 version

The 2018 version was built by `compile.py`:
1. Shader Minifier minified the shaders.
2. Closure Compiler minified the script, which had the WebGL calls already written as short aliases (`G.cF()`).
3. Text replacements put in `with(G)` and arrow functions.
4. jsexe packed the result into a 4096-byte PNG.

Manchego does all of that now. Changes:

* **The script is minified by the build** (`opt.js.minify`, Oxc) instead of Closure Compiler. It now uses the full WebGL method names and `gl.CONSTANTS`, and the build turns those into aliases and numbers. Manchego writes the alias loop at `CODE_WEBGL_ALIASES` and picks the letter index; the 2018 loop used 6. The calls are bare inside `with (gl)` as in 2018, each marked `/*@WEBGL*/.method(...)`, which the build writes as its alias or full name: about 11 bytes smaller than `gl.` in front of every call (100k-step searches, seeds 0-2: 3745, 3745, 3742 against 3750, 3757, 3758).
  * The 2018 aliases had a bug in today's Chrome: `ce`, meant for `compileShader`, now points at `clearDepth`, so no shader compiled.
* **The shaders and uniforms are template literals** (`` `CODE_SCENE` ``, `` `S` ``, ...), so the build fills in the minified shaders and the renamed uniforms.
* **The resolution comes from `parameters.yaml`** (`P_W`, `P_H`) instead of replacing every `1280` and `720` in the code.
* **The music starts on the first click** (`onclick = () => mMixBuf.play()`). In 2018 it started when the page opened, but browsers now block sound until the user interacts with the page.
* **New color mapping in `post.glsl`.** Fixed original not using proper linear to gamma mapping

## Credits

* Bercon (HBC): code, visuals
* Valtteri (HBC): music

The music, the song data in `src/intro.js`, is by Valtteri and all rights to it are reserved: it is not under the MIT license. See [../THIRD_PARTY.md](../THIRD_PARTY.md).

## Third-party code

* `src/intro.js`: the [SoundBox](https://github.com/mbitsnbites/soundbox) player by Marcus Geelnard (zlib/libpng), heavily minimized

Full license texts: [../THIRD_PARTY.md](../THIRD_PARTY.md).
