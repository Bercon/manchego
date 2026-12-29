# <img src="assets/logo/manchego-128.webp" width="48" height="42" alt=""> Manchego

A size-optimizing packer for WebGL 1, WebGL 2 and WebGPU intros. It takes an intro's HTML page, its JavaScript and its shaders and writes the smallest self-extracting file it can find: the page, compressed with Brotli or PPMd, behind a one-line Windows `.cmd` bootstrap. Made for 1 and 4 KB intros, where every byte counts and a few minutes (or hours) of search are well spent. This works in three stages:

1. **Minification.** Comments, whitespace and dead code are removed: unused functions and variables, branches that can never run, code after `return`. Constants are folded, functions called once are inlined, and the HTML, JavaScript and shaders are minified.
2. **Search the whole page against the compressor.** Shorter source isn't always smaller once compressed: a repeated pattern can cost less than a unique shorter one. So the remaining choices are made together across the HTML, the script and every shader, each measured by what the entire page compresses to:
   - The names of variables, functions and fields, shared between the script and the shaders
   - The order of declarations and of independent statements
   - Which functions and variables to inline when they're used more than once
   - Alternative ways to write an expression, swizzle letters and WebGL method aliases
3. **Report.** Each build writes `<name>_report.html`, which shows where the bytes go: the packed page coloured by the bits the compressor spends on each byte, what it copied or guessed, each piece linked back to your source files. It shows what compresses well and what is worth rewriting.

```mermaid
%%{init: {"theme": "base", "themeVariables": {"lineColor": "#8a8a8a", "dropShadow": "drop-shadow(0 2px 3px rgba(0,0,0,0.3))", "useGradient": false}, "flowchart": {"wrappingWidth": 400}}}%%
flowchart LR
    subgraph M["<b>Manchego</b>"]
        HMIN("<b>Simple minification</b>")
        JMIN("<b>Advanced minification</b>")
        SMIN("<b>Advanced minification</b>")
        OPT("<b>Unified optimization &amp;<br>compression</b>")
        HMIN & JMIN & SMIN --> OPT
    end
    HTML("<b>HTML</b>") --> HMIN
    JS("<b>JavaScript</b>") --> JMIN
    SH("<b>Shaders</b>") --> SMIN
    OPT --> OUT("<b>Compressed entry</b>")
    OPT --> REP("<b>Report</b>")

    classDef html fill:#e98044,fill-opacity:0.12,stroke:#d9662a,stroke-width:2px,rx:10px,ry:10px,color:#d9662a
    classDef js fill:#79c0ff,fill-opacity:0.12,stroke:#3b8fd9,stroke-width:2px,rx:10px,ry:10px,color:#3b8fd9
    classDef shader fill:#c3a6ff,fill-opacity:0.12,stroke:#9a7ae0,stroke-width:2px,rx:10px,ry:10px,color:#9a7ae0
    classDef core fill:#a87802,fill-opacity:0.12,stroke:#d19a00,stroke-width:2px,rx:10px,ry:10px,color:#d19a00
    classDef out fill:#9fcf8a,fill-opacity:0.12,stroke:#5fa84a,stroke-width:2px,rx:10px,ry:10px,color:#5fa84a
    class HTML,HMIN html
    class JS,JMIN js
    class SH,SMIN shader
    class OPT core
    class OUT,REP out
    style M fill:#a87802,fill-opacity:0.0,stroke:#d19a00,stroke-width:1px,color:#d19a00,rx:14px,ry:14px
```


## Getting started

You need [Rust](https://rustup.rs). Exporting video also needs Chrome or Edge, and [ffmpeg](https://ffmpeg.org) on the PATH.

Build Manchego and then the minimal example:
```
cargo run --release -- examples/minimal
```

This produces four main outputs to `examples/minimal/build/` (see them online: [run it](https://bercon.github.io/manchego/minimal/minimal_uncompressed.html), [its report](https://bercon.github.io/manchego/minimal/minimal_report.html)):
* `minimal.cmd` - The final entry, double-click it on Windows and the intro opens in the default browser.
* `minimal_uncompressed.html` - The page without compression and bootstrap. Drag'n'drop to browser.
* `minimal_report.html` - The uncompressed page with interactive visualizations showing how it is compressed.
* `data/*` - Debug pages, the intermediate files, the heat map as text, etc.

How the `.cmd` file works (details in [docs/BOOTSTRAP.md](docs/BOOTSTRAP.md)):
* Double-clicking it runs its first line in cmd, which starts PowerShell.
* PowerShell listens on a local port and opens the default browser there.
* It then sends the `.cmd` file itself, which is an HTTP response holding the Brotli-compressed page.
* The browser decompresses the page and displays it.

With `output.server: zip` the `.cmd` is a ZIP file as well: Windows' own `tar` unpacks the page from it to `.htm` beside it, and that opens in the default browser. See [Compression](#compression) for when that is smaller.

Optionally you can skip the bootstrapping and just get the `.html.br` file that can be served via web server or bundled launcher.

The `<name>_report.html` is an interactive view into how the compression works. You can see how many **bits** each character takes after compression, pretty print the minified output, map everything back to original source code, list the source lines that cost the most, search the Brotli dictionary or what PPMd has seen follow a text, and more! This is your number one tool when trying to find out what is eating all the bytes.

To configure how Manchego builds your intro, you'll need a `manchego.yaml` configuration file. [manchego.template.yaml](manchego.template.yaml) has most options explained. The `minimal` example has a simpler one that's enough to get started: [examples/minimal/manchego.yaml](examples/minimal/manchego.yaml).

Optionally, if you want basic templating of values that are used in multiple places, you can add `parameters.yaml`: Manchego replaces them in your sources at build time. See [parameters.template.yaml](parameters.template.yaml).

The search takes as long as you want:
* `--no-search`: seconds, while you work on the intro. Minifies the intro and compresses it, but doesn't search for the best names, order and so on.
* `--steps 20k` (the default): a good build in under half a minute.
* `--steps 200k` and up: the last bytes, for the release.

Manchego runs many searches in parallel, one a thread, and goes on from the best of them a few times. Ctrl+C stops it and writes the best so far. Put your release settings in the project file's `search:` section, and `manchego` alone rebuilds the same file. See [docs/SETTINGS.md](docs/SETTINGS.md) for more details.

Annotations, comments such as `/*@REORDER*/` or `/*@NAME x*/` (other tools call them magic comments, markers, tags or pragmas), tell Manchego what it may change: statements that may come in any order, alternatives to choose between, names to pick or keep. [docs/ANNOTATIONS.md](docs/ANNOTATIONS.md) lists every one.


## Compression

The page is compressed with Brotli, which browsers decode natively. Quality 11 is Brotli's maximum, and Manchego goes past it: it takes the encoder's stream apart and searches for a smaller way to say the same page, and the size search measures every candidate page that way. Details in [docs/BROTLI.md](docs/BROTLI.md).

`output.server: zip` packs the page with PPMd instead, which `tar.exe` in Windows 11 can unpack, and the search fits the page to that. PPMd packs a little worse, but the header is 48 bytes instead of 135. In the benchmarks the ZIP is 5 to 8% smaller for 1 KB intros, and about even for 4 KB ones, where it depends on the intro: build both for a release and keep the smaller. It writes the unpacked page beside the intro, so check that the compo allows that. Details in [docs/PPMD.md](docs/PPMD.md).


## Export

`--video intro.mp4` records the built intro in Chrome or Edge and encodes it with ffmpeg. `--export DIR` writes PNG frames and a WAV instead. Resolution, fps and duration are in the project's `export:` section ([docs/SETTINGS.md](docs/SETTINGS.md#export)).

The export doesn't run in real time. Each frame is rendered on a virtual clock, so the same build gives the same video every time, even when the intro is too heavy for real time. The audio clock is rounded as Chrome rounds it, but real playback still differs: frame pacing, audio latency, and speech synthesis, which isn't recorded at all. Use the export for previews. For the release video, capture the intro running in real time using tools such as [OBS Studio](https://obsproject.com).


## Results

The original productions¹ used various compression techniques. Manchego beats them all with its default build, which takes under 25 seconds on a Ryzen 9950X3D. Running longer helps: `--steps 100k`, about a minute, saves another 14 bytes on average on a 4 KB intro.

Every example is built by GitHub Actions on each change and published at **[bercon.github.io/manchego](https://bercon.github.io/manchego/)**: run the packed intros in your browser, open their reports, or download the `.cmd` files.

| Intro | Year | What it is | Bytes | Time | Try it |
|---|---|---|---:|---:|---|
| [Kornell&nbsp;Box](examples/kornell_box/) | 2013 | 1&nbsp;KB&nbsp;WebGL&nbsp;1&nbsp;cornell&nbsp;box | 1024&nbsp;→&nbsp;**800** | 8&nbsp;s | [Run](https://bercon.github.io/manchego/kornell_box/kornell_box_uncompressed.html)&nbsp;·&nbsp;[Report](https://bercon.github.io/manchego/kornell_box/kornell_box_report.html) |
| [Highway&nbsp;4k](examples/highway_4k/) | 2013 | 4&nbsp;KB&nbsp;WebGL&nbsp;1&nbsp;motorcycle&nbsp;race | 4096&nbsp;→&nbsp;**3334** | 15&nbsp;s | [Run](https://bercon.github.io/manchego/highway_4k/highway_4k_uncompressed.html)&nbsp;·&nbsp;[Report](https://bercon.github.io/manchego/highway_4k/highway_4k_report.html) |
| [Core&nbsp;Critical](examples/core_critical/) | 2018 | 4&nbsp;KB&nbsp;WebGL&nbsp;1&nbsp;space&nbsp;expedition | 4096&nbsp;→&nbsp;**3549** | 20&nbsp;s | [Run](https://bercon.github.io/manchego/core_critical/core_critical_uncompressed.html)&nbsp;·&nbsp;[Report](https://bercon.github.io/manchego/core_critical/core_critical_report.html) |
| [Newton&nbsp;Protocol](examples/newton_protocol/) | 2019 | 4&nbsp;KB&nbsp;WebGL&nbsp;2&nbsp;shiny&nbsp;spheres | 4096&nbsp;→&nbsp;**3508** | 17&nbsp;s | [Run](https://bercon.github.io/manchego/newton_protocol/newton_protocol_uncompressed.html)&nbsp;·&nbsp;[Report](https://bercon.github.io/manchego/newton_protocol/newton_protocol_report.html) |
| [Fluid&nbsp;Dynamics&nbsp;101](examples/fluid_dynamics_101/) | 2019 | 1&nbsp;KB&nbsp;WebGL&nbsp;1&nbsp;fluid&nbsp;sim | 1024&nbsp;→&nbsp;**883** | 7&nbsp;s | [Run](https://bercon.github.io/manchego/fluid_dynamics_101/fluid_dynamics_101_uncompressed.html)&nbsp;·&nbsp;[Report](https://bercon.github.io/manchego/fluid_dynamics_101/fluid_dynamics_101_report.html) |
| [VIRGO&nbsp;1302](examples/virgo_1302/) | 2020 | 4&nbsp;KB&nbsp;WebGL&nbsp;2&nbsp;twin&nbsp;black&nbsp;holes | 4096&nbsp;→&nbsp;**3637** | 18&nbsp;s | [Run](https://bercon.github.io/manchego/virgo_1302/virgo_1302_uncompressed.html)&nbsp;·&nbsp;[Report](https://bercon.github.io/manchego/virgo_1302/virgo_1302_report.html) |
| [Knits&nbsp;&amp;&nbsp;Sips](examples/knits_n_sips/) | 2023 | 4&nbsp;KB&nbsp;WebGL&nbsp;1&nbsp;teapot&nbsp;still | 4095&nbsp;→&nbsp;**3462** | 16&nbsp;s | [Run](https://bercon.github.io/manchego/knits_n_sips/knits_n_sips_uncompressed.html)&nbsp;·&nbsp;[Report](https://bercon.github.io/manchego/knits_n_sips/knits_n_sips_report.html) |
| [Feenikslintu](examples/feenikslintu/) | 2025 | 4&nbsp;KB&nbsp;WebGPU&nbsp;phoenix&nbsp;still | 4095&nbsp;→&nbsp;**3656** | 22&nbsp;s | [Run](https://bercon.github.io/manchego/feenikslintu/feenikslintu_uncompressed.html)&nbsp;·&nbsp;[Report](https://bercon.github.io/manchego/feenikslintu/feenikslintu_report.html) |
| [INCENDIUM](examples/incendium/) | 2025 | 4&nbsp;KB&nbsp;WebGPU&nbsp;smoke&nbsp;&amp;&nbsp;fire&nbsp;sim | 4093&nbsp;→&nbsp;**3732** | 21&nbsp;s | [Run](https://bercon.github.io/manchego/incendium/incendium_uncompressed.html)&nbsp;·&nbsp;[Report](https://bercon.github.io/manchego/incendium/incendium_report.html) |

¹ Many originals no longer run in modern browsers and have been fixed. The fixes cost more bytes than the original hacks, so if anything they handicap Manchego.

## Limits

- Fragment shaders only (GLSL ES 1.00 or 3.00), as an optional `common` part and one part per shader: no vertex shaders beyond the script's own one-liner. GLSL ES 3.00's `layout` takes only `location`, and on a uniform block `std140`, `row_major` and `column_major` (no default `layout(std140) uniform;`). An array's size is an integer expression of literals and `const int`s, not of `gl_MaxDrawBuffers` and the like. Not parsed: `invariant`, `#extension`.
- With matrices in a shader, the search swaps the operands of `*` only where it knows both aren't matrices.
- A `for` condition keeps its operand order (`i<8`, never `8>i`): GLSL ES 1.00 allows only `index op constant` there, and Firefox rejects the swapped form ("'for' : Invalid condition") while Chrome accepts it.
- WebGPU: extension syntax isn't parsed (directives such as `enable f16;` are kept as written, and `f16` types and `1h` literals parse), no `entryPoint` names in the script (all entry points share one generated name), `var x = e;` without a type doesn't merge in `reuse`, no type-spelling choice (`vec3f` / `vec3<f32>` print as written). The build doesn't validate the WGSL; test the page in a browser with WebGPU.
- The `.cmd` bootstrap is for Windows (cmd with PowerShell, or with `tar.exe` for `zip`). `<name>_uncompressed.html` is the plain page for other platforms.
- The default `.cmd` (`output.server: tcp`) runs in Chrome and Edge. `tcp_firefox` adds Firefox for 7 bytes, `http` and `zip` work in any browser, and `safe` relies on nothing undocumented, for 182 bytes. `zip` needs Windows 11 and a folder it can write to ([BOOTSTRAP.md](docs/BOOTSTRAP.md#comparing-the-methods)).


## Documentation

* [docs/SETTINGS.md](docs/SETTINGS.md): every setting and command-line option.
* [docs/ANNOTATIONS.md](docs/ANNOTATIONS.md): the annotations in the sources.
* [docs/WRITING_INTROS.md](docs/WRITING_INTROS.md): what the sources may contain, per API, and the conventions Manchego relies on.
* [docs/INTERNALS.md](docs/INTERNALS.md): the build step by step, its outputs, the report, the code and the tests.
* [docs/BOOTSTRAP.md](docs/BOOTSTRAP.md), [docs/BROTLI.md](docs/BROTLI.md) and [docs/PPMD.md](docs/PPMD.md): the `.cmd` file and its two compressors.
* [docs/EXPERIMENTS.md](docs/EXPERIMENTS.md): what was measured and didn't pan out. [docs/FUTURE.md](docs/FUTURE.md): what's left to try.
* [docs/REFERENCES.md](docs/REFERENCES.md): the papers and specifications behind it.


## License

MIT, see [LICENSE](LICENSE). The vendored Brotli encoder in `vendor/brotli/` keeps its own BSD-3-Clause and MIT licenses. Some examples include code by others (hash functions, a distance function and music players) under the MIT or zlib/libpng license: each example's README lists it, and [examples/THIRD_PARTY.md](examples/THIRD_PARTY.md) has the full license texts. The music in Core Critical and Highway 4k is not under any license: all rights are reserved by its authors.


## AI disclosure

Manchego was built entirely with agentic coding with human prompting and reviewing. Examples used are old productions that are 100% human written, excluding the minimal example.

<br>
<br>

<p align="center">
  <img src="assets/logo/manchego-256.webp" width="96" height="84" alt="">
</p>

