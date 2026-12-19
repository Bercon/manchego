# Newton Protocol

A 4 KB intro by Bercon / Half-Bit Cheese (HBC-00017) for Revision 2019: 50 balls in a box,
simulated and path traced on the GPU in WebGL 2, with music made in soundbox.

## Building

From `manchego/`:

```
cargo run --release -- examples/newton_protocol
```

## Converted from the 2019 version

The original is in `balls/` (`particles.c`, `main.c`, `blur.c`, `post2.c`, `webgl_final.js`,
`player_min2.js`), built by `compile.py` with Shader Minifier, Closure Compiler and jsexe. Changes
for Manchego:

* **The shaders follow the release, except for one later fix.**
  The one fix it takes from `main.c` is that the first glossy hit's material no longer goes
  into the tint. It goes only into the albedo output, which the second blur multiplies in, so the
  blur smooths the lighting and the texture stays sharp. The release multiplied that material in
  twice: once in the lighting and again with the albedo.
* **Each shader's outputs have their own names** (`outPosition`, `outLight`, `outBlur`, ...): the
  shaders are minified as one program, where a module name exists once. The search renames them.
* **The shared uniforms are `common.glsl`.** `compile.py` cut `uniform vec2 X;uniform sampler2D A`
  off each minified shader and the script glued it back, so each shader went on with `,B;` and so on.
  Here common declares all eleven samplers, once in the page.
* **The script is readable:** `gl.CONSTANT` names that `opt.js.minify` turns into numbers, the pass
  function and the frame with names, and `CODE_WEBGL_ALIASES` instead of the hardcoded
  `G[i[0]+i[6]]` loop. The calls are bare inside `with (gl)` as in the release, each marked
  `/*@WEBGL*/.method(...)`, which the build writes as its alias or full name.
  The sampler names are one string of `$name`s, `` `$A$B$C$D$E$F$G$H$I$J$x`[i] `` in place of the
  release's `"ABCDEFGHIJx"[i]`: the build gives each sampler one letter and writes the string with
  them, `` `abcdefghijk`[i] ``.
* **The release no longer runs in Chrome.** Its loop made the aliases in Chrome's 2019 order. In
  Chrome 156's WebGL 2 order `j[0]+j[6]` gives `ge` to `getInternalformatParameter`, so its first
  call, `ge("EXT_color_buffer_float")`, throws. Manchego checks the aliases against the recorded
  WebGL 2 orders. The project uses `opt.webgl_aliases.mode: chrome_firefox_safari`, which came out the
  same size as `chrome_firefox`.
* **The music starts on the first click, and `performance.now()` from that click is the clock.**
  The release played the music at once, which browsers now block until the user interacts with the
  page. It also took the time from `audio.currentTime`, which moves in steps of the audio callback
  (about 10 ms), so at high frame rates frames repeat a time and with it the path tracer's noise:
  the six frames the post averages then hold the same blotches for a few frames before they jump.
  The 2019 capture rendered to disk with exactly 1/60 s a frame and had none of that.
* **The second blur runs again.** It draws this frame's lighting while sampling this frame's albedo.
  The release drew into the scene's framebuffer, which has the albedo attached, and today's WebGL 2
  calls that a feedback loop and skips the draw (INVALID_OPERATION every frame), even with that
  draw buffer turned off. So in the release as browsers run it now, the vertical blur and the
  albedo multiply never happen, and the picture is noisy. The port draws the second blur into six
  framebuffers of their own (9-14), each with only one frame's lighting texture attached. That
  also leaves no draw buffer without a shader output. It costs about 20 bytes.

## Credits

* Bercon (HBC): code, graphics
* dixan (MFX + SK): music

## Third-party code

* `src/intro.js`: the [SoundBox](https://github.com/mbitsnbites/soundbox) player by Marcus Geelnard (zlib/libpng), heavily minimized
* `src/scene.glsl`: `hash23`, [Hash without Sine](https://www.shadertoy.com/view/4djSRW) by David Hoskins (MIT)

Full license texts: [../THIRD_PARTY.md](../THIRD_PARTY.md).
