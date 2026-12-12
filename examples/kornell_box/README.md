# Kornell Box

"I took part of Assembly 1k intro competition with a webgl entry and placed 3rd. That is 1024 bytes of html, javascript and webgl to create a raytracer. All light comes from the bright white sphere and bounces 5 times around the scene."

Source: https://ylilammi.com/posts/2013-10-03-kornell-box/

## Building

From `manchego/`:

```
cargo run --release -- examples/kornell_box
```

## Converted from the 2013 version

The 2013 version was packed with jsexe and hand-minified with Shader Minifier tricks. Changes for Manchego:

* **The shader is a template literal, `` `CODE_SCENE` ``,** filled in with the minified `scene.glsl`. Before, the minified shader was pasted into the script by hand as a string.
* **The uniform is named in a template literal (`` `F` ``),** so the build can rename it.
* **Method aliases use Manchego's alias loop, written at `CODE_WEBGL_ALIASES`,** and the build picks the letter index. The 2013 regex renamer hardcoded the short names. The calls are bare inside `with (g)` as in 2013, each marked `/*@WEBGL*/.method(...)`, which the build writes as its alias or full name: a byte or two smaller than `g.` in front of every call (100k-step searches, seeds 0-2: 923, 924, 921 against 923, 926, 923).
* **The GLSL keeps the 2013 assignments inside expressions** (`sphere=walls=-walls.zxy`, `fract(sin(seed += .7)*seed)`, `.0001 < (d=b-sqrt(det))`, the diffuse bounce `?:` with `walls=normalize(...)` inside it).
* `experimental-webgl` became `webgl`.

## Credits

* Bercon (HBC): code, visuals
