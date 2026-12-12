# Knits & Sips

A 4 KB executable graphics entry by Bercon / Half-Bit Cheese for Revision 2023: one path traced
still image of a Polish pottery teapot, its lid, cups, a spoon, pouring tea and a piece of knitting.
The canvas stays black while 396 samples per pixel are traced (under 15 s on a GeForce 4090 per the
nfo), then the picture appears.

## Building

From `manchego/`:

```
cargo run --release -- examples/knits_n_sips
```

## Converted from the 2023 version

The original is in `TeapotTracer/src` (`main.glsl`, `comp.glsl`, `optimized.js`), built with Shader
Minifier, Closure Compiler and a PNG bootstrap. Changes for Manchego:

* **The shaders are separate parts with a `common` part.** `build.py` cut a shared header (everything
  up to the hash's closing `}`) off the minified `main.glsl` and glued it in front of both shaders;
  here that header is `common.glsl`, and the script writes `` `CODE_COMMON` + `` in front of each.
* **The camera is fixed in the source.** `main.glsl` orbits the camera with a `uniform vec3 X` for the
  editor; `build.py` swapped in the fixed `origin = vec3(-.399,-3.0709,.5419)` with line edits. The
  port has just the fixed line.
* **The script is readable:** `gl.CONSTANT` names that `opt.js.minify` turns into numbers, and
  `CODE_WEBGL_ALIASES` instead of the hardcoded `G[j[0]+j[6]]` loop and the `webgl.csv` rename
  table. The calls are bare inside `with (gl)` as in the release, each marked
  `/*@WEBGL*/.method(...)`, which the build writes as its alias or full name: about 14 bytes
  smaller than `gl.` in front of every call (100k-step searches, seeds 0-2: 3763, 3767, 3762
  against 3770, 3791, 3774). The build picks `j[2]+j[6]`, safe in Chrome and Firefox. The release's
  `j[0]+j[6]` loop works in Firefox too (the nfo recommends Firefox).
* **Everything else is the original:** the sample loop (`i` counts on from `TEXTURE_MAG_FILTER`, 10240,
  to 10640: 44 frames of nine samples), the opacity workaround for browser crashes, and the shaders,
  hash included. The sampler `A` is never looked up (it stays on texture unit 0), which Manchego now
  accepts.

## Checked

* Chrome: the finished canvas matches the release's `Knits_n_Sips.png` to a mean difference of
  0.0005 per channel (the tracer is deterministic per pixel, so it's practically the same picture).
* Firefox (headless): no shader or link errors, all 440 draws, and the picture is not black.

## Credits

* Bercon (HBC): code, graphics

## Third-party code

* `src/common.glsl`: `D`, [Hash without Sine](https://www.shadertoy.com/view/4djSRW) by David Hoskins (MIT)
* `src/scene.glsl`: `fBezier`, [Quadratic Bezier distance](https://www.shadertoy.com/view/ldj3Wh) by Inigo Quilez (MIT)

Full license texts: [../THIRD_PARTY.md](../THIRD_PARTY.md).
