# Feenikslintu

A 4 KB executable graphics entry by Bercon (Half-Bit Cheese), shown in the Revision 2025 4K
executable graphics competition. A phoenix ("feenikslintu" in Finnish) made of fire and smoke. It
uses the INCENDIUM engine (`examples/incendium/`): the 3D fluid simulation, the baked lighting and
the ray march, all in WebGPU compute shaders. Here it runs six simulations one after another (the
head, the left wing, the right wing, the tail, the body, then the environment over all of them),
keeps each in its own buffer and ray marches the six together into one image.
Original sources: https://github.com/Bercon/feenikslintu (the same files are in
`incendium/executable_graphics/` at the top of this repository).

## Building

From `manchego/`:

```
cargo run --release -- examples/feenikslintu
```

- **Browser:** the page needs WebGPU, so Chrome, Edge or another recent Chromium browser.
- **GPU:** the grid is 384^3, and the script asks for 14 buffers of 384^3 vec4f (about 0.9 GB
  each). The original asked for an RTX 4080 class GPU.

## Converted from the Revision version

- **The magic comments** are Manchego [annotations](../../docs/ANNOTATIONS.md) (`// #reorder` → `/*@REORDER*/`, and so on);
  the groups and alternatives are the original's.
- **`u.d` is `TIME_STEP`** in `advect.wgsl`, a token for the time step (`.02`). The uniform has
  only `u.t`; the original's `build.py` replaced the text `u.d`, and a token named `TIME_STEP`
  can't match anything in the script by accident.
- **`device` and `layout` are `/*@KEEP*/`**, as in INCENDIUM: the script writes `{device, ...}`
  and `{layout, ...}` as shorthand properties.

## Credits

* Bercon (HBC): code, visuals

## Third-party code

* `src/wgsl/common.wgsl`: `D`, [Hash without Sine](https://www.shadertoy.com/view/4djSRW) by David Hoskins (MIT)

Full license texts: [../THIRD_PARTY.md](../THIRD_PARTY.md).
