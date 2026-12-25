# TODO

Code quality work, from a review on 2026-12-25. Ideas for the packer itself are in [docs/FUTURE.md](docs/FUTURE.md).

## Tests

Line coverage is 92.5% (docs/INTERNALS.md, Tests, has the command; unit test code inside `src/` counts). The least covered files:

| File | Lines covered |
|---|---:|
| `src/bin/brotli_probe.rs` (a measuring tool) | 0% |
| `src/export/mod.rs` | 54% |
| `src/compress/pool.rs` | 65% |
| `src/search/optimizer.rs` | 75% |
| `src/compress/encoder.rs` | 80% |
| `src/build/search.rs` | 81% |
| `src/build/mod.rs` | 82% |
| `src/main.rs` | 82% |

- [ ] Export: no test records with a real browser (starting it, the video, the audio).
- [ ] JavaScript: no test runs `src/report/viewer.js` (1,330 lines) or `src/export/shim.js`.

## Code

- [ ] Split `files` in `src/report/data.rs` (241 lines): the calculation apart from writing `heat.md`, `lines.tsv` and `names.tsv`.
- [ ] Split `export` in `src/export/mod.rs` (181 lines): argument checks, executable graphics, audio and frames.
- [ ] Decide on formatting: it is done by hand, with no rustfmt config, and `cargo fmt` would change about 2,200 places. Keep it so, or add a config and a CI check.

## Comments

- [ ] Shorten the long explanations in `src/compress/bootstrap.rs` where `docs/BOOTSTRAP.md` covers the same.
- [ ] Rewrap the comment lines over 125 characters:
  - `src/project/config.rs:318`
  - `src/search/choices.rs:64`
  - `src/search/inlines.rs:481`
  - `src/search/mod.rs:1`
  - `src/search/optimizer.rs:516`
  - `src/search/polish.rs:3`
- [ ] Rewrap the comments left with short lines where links to `EXPERIMENTS.md` were removed, such as the one on `run_walk` in `src/search/optimizer.rs`.
