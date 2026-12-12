# Highway 4k

4k intro by Half-Bit Cheese. It placed 1st in the Assembly 2013 4k intro competition.

Source: https://ylilammi.com/posts/2013-10-03-highway-4k/

## Building

From `manchego/`:

```
cargo run --release -- examples/highway_4k
```

## Converted from the 2013 version

The 2013 version was built in three steps:
1. A Java tool replaced `gl.CONSTANTS` with numbers and `gl.` method calls with short names.
2. Closure Compiler minified the script, with the minified shaders pasted in as strings by hand (Shader Minifier).
3. jsexe packed the result into a 4096-byte PNG.

Manchego does all of that now. Changes:

* **The script is minified by the build** (Oxc, `opt.js.minify`) instead of Closure Compiler. Both give the same size within a few bytes here. The build also replaces `gl.CONSTANTS` with their numbers, so the source keeps the names.
* **The shaders are template literals, `` `CODE_SCENE` `` and `` `CODE_POST` ``**, filled in with the minified `scene.glsl` and `post.glsl` (formerly `fshader.c` and `fpost.c`). The uniforms are named in template literals (`` `X` ``, `` `S` ``) so the build can rename them.
* **Method aliases use Manchego's alias loop, written at `CODE_WEBGL_ALIASES`.** The 2013 version used a `match(/^..|[A-Z]/g)` renamer and wrapped the WebGL code in `with (gl)`. The `with (gl)` is back, around the WebGL setup and the frame, with each call on the context marked `/*@WEBGL*/.method(...)`: the build writes it bare, as its alias or full name, and the name search still renames the variables inside it (it keeps them off the context's properties and the loop's keys). About 3 bytes smaller than `gl.` in front of every call (100k-step searches, seeds 0-2: 3595, 3596, 3601 against 3600, 3599, 3601).
* **The music starts on the first click** (`onclick = () => audio.play()`). In 2013 it started when the page opened, but browsers now block sound until the user interacts with the page. Until then the intro shows its first frame, which is black.
* **The shading function `S()` is now `shade()`**, because the post shader's uniform is also called `S` and Manchego minifies both shaders as one program. The build renames both anyway.
* **`var c1 = c2 = 0`** made `c2` a global by accident; both are declared now.
* `experimental-webgl` became `webgl`.

## Credits

* Bercon (HBC): code, visuals
* King Thrill (Tekotuotanto): music

The music, the song data in `src/intro.js`, is by King Thrill and all rights to it are reserved: it is not under the MIT license. See [../THIRD_PARTY.md](../THIRD_PARTY.md).

## Third-party code

* `src/intro.js`: the Sonant Live player (js-sonant) by Marcus Geelnard (zlib/libpng), heavily minimized

Full license texts: [../THIRD_PARTY.md](../THIRD_PARTY.md).
