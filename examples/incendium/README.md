# INCENDIUM

A 4 KB intro shown in the Revision 2025 4K intro competition and placed 3rd. It is a 3D fluid
simulation of fire and smoke, ray marched with baked volumetric lighting. Everything (the
simulation, the rendering and the music) runs in WebGPU compute shaders. The simulation uses a
multigrid pressure solver with red-black Gauss-Seidel iterations, and the glow is a box blur run
twice. Original sources: https://github.com/Bercon/incendium

## Building

From `manchego/`:

```
cargo run --release -- examples/incendium
```

- **Browser:** the page needs WebGPU, so Chrome, Edge or another recent Chromium browser.
- **GPU:** the simulation runs at 1920x1080 on a 256^3 grid. It uses about 2.3 GB of video memory
  and needs a fast GPU for 60 Hz. Being a simulation, it looks right only when played from the
  start at full speed.

## Templating

The script builds some shaders from templates at runtime. Manchego has two features for this.

**`$name` in the script.** The blur reads one buffer and writes another, so the script fills
them in by name:

```js
`$velocity_out$smoke_out$tmp$smoke_out`[i]
```

Each `$name` is a WGSL module-scope name:
- It counts as used, so dce keeps it.
- It is named before every other name, so it gets one letter. Indexing the string by character
  depends on that.
- It is renamed in the script together with the shaders.

**Substituted letters.** `source.substituted_letters: ZWXYQ` lists the letters the script replaces with
`replaceAll` in the shader text before compiling it:
- The blur's buffers, size and stride.
- The multigrid level's offsets, sizes and parity. `restrict`, `solve` and `interpolate` are
  compiled once per level and parity.
- `Z`: in every part, any `Z` still left becomes the music data, as `array(Z)`. `music.wgsl`
  synthesizes from it, and `advect.wgsl` uses the melody to time its emitter.

Those letters are never used in generated names. In the shaders, a bare substituted letter is a
name of unknown type that the passes leave alone. The build fails if one of the letters shows up
in any other word.

Every part's entry point gets the same short name, because the script creates its pipelines
without an `entryPoint`.

## Converted from the Revision version

The original packer was based on [Pakettic](https://github.com/vsariola/pakettic). It shuffled rows marked with magic comments (Manchego's [annotations](../../docs/ANNOTATIONS.md)) and tried
the alternatives it was given, with no WGSL parser. For Manchego:

- **The `$` signs are gone from the WGSL** (`$smoke_out[k]` → `smoke_out[k]`). The script keeps
  them, as described above.
- **The `P_*` parameters are tokens** (`tokens` in `parameters.yaml`, one set for the shaders and
  the script). `P_MUSIC_DATA` and `P_PRESENTATION_FORMAT` are text tokens (`{text: ...}`). The
  note counts and the music data are copied from what the original's `build.py` computed from
  `music.json`.
- **The shaders are the original's, 1-to-1:** only the annotations' spelling changed
  (`// #or` → `/*@OR*/`). Every shader `ALTERNATIVE` is there as written: the one-line ones
  (`render.wgsl`, `advect.wgsl`, `composite.wgsl`), `add_smoke`'s `if`/`return` or `select`, and
  `divergence`'s three whole versions, an alternative between declarations.

## Credits

* Bercon (HBC): code, visuals
* pestis (Brainlez Coders!): music

## Third-party code

* `src/wgsl/common.wgsl`: `D`, [Hash without Sine](https://www.shadertoy.com/view/4djSRW) by David Hoskins (MIT)

Full license texts: [../THIRD_PARTY.md](../THIRD_PARTY.md).
