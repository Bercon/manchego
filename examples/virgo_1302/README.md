# VIRGO 1302

A 4 KB intro by Bercon / Half-Bit Cheese (HBC-00020), 1st in the Assembly 2020 4K intro
competition: two supermassive black holes, their accretion discs and the clouds around them, ray
marched through the black holes' gravity in WebGL 2 and lit by four lights through a 3D shadow map.
Music by dixan in SoundBox. Original repository: https://github.com/Bercon/VIRGO-1302

## Building

From `manchego/`:

```
cargo run --release -- examples/virgo_1302
```

## Converted from the 2020 version

The original's `build.py` minified each shader with `src/header.glsl` in front, cut the minified
header off all but one, and glued them together in the script. Changes for Manchego:

* **The header is `common.glsl`,** with `uniform sampler3D A` (the 3D texture every pass but the
  blur reads) moved there from the three shaders that each declared it.
* **The blur's samplers are `B` and `D`.** It reads 2D textures under the names the others use for
  3D ones (`A`, `C`), which one program can't have. The script asks for `D` instead of `C` when it
  sets the blur's second texture unit.
* **Each shader's output has its own name** (`shadowOut`, `mergeOut`, `renderOut`, `blurOut`),
  where the original's script prepended `out vec4 O` to each.
* **The script is readable:** `gl.CONSTANT` names, the pass function and the textures with names
  and comments. The original's variable names were the music player's (`wave`, `columns`,
  `instruments`, `mOscillators`), reused so that Closure Compiler would give them the same short
  names. `CODE_WEBGL_ALIASES` replaces the original's alias loop. That loop sorted the context's
  names before aliasing them, a hotfix for Chrome 86 changing the WebGL 2 order a week before the
  deadline, and needed a hand-written table (`webgl.csv`) of the aliases it gave.
* **The music starts on the first click** (`onclick = () => audio.play()`). The release played it
  at once, which browsers now block until the user interacts with the page.

## Credits

* Bercon (HBC): code, graphics
* dixan (MFX + SK): music

## Third-party code

* `src/intro.js`: the [SoundBox](https://github.com/mbitsnbites/soundbox) player by Marcus Geelnard (zlib/libpng), heavily minimized
* `src/common.glsl`: `J`, [Hash without Sine](https://www.shadertoy.com/view/4djSRW) by David Hoskins (MIT)

Full license texts: [../THIRD_PARTY.md](../THIRD_PARTY.md).
