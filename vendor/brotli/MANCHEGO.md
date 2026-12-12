# rust-brotli 9.1.5, patched for manchego

Dropbox's rust-brotli 9.1.5 from crates.io ("BSD-3-Clause AND MIT", see the LICENSE files), used
through `[patch.crates-io]` in manchego's Cargo.toml. Removed: `src/bin` and the bin, example,
test and bench targets in Cargo.toml. Everything else is the crate as published, except three
`BrotliEncoderParams` fields that were constants (their defaults are the stock values, so the
default streams are byte-identical to the crate's):

| Field | Stock | Where |
|---|---|---|
| `zopfli_passes` | 2 | quality 11's optimal parse passes (`backward_references/hq.rs`) |
| `zopfli_candidates` | 5 | quality 11's match candidates per position (`MaxZopfliCandidates`, `hq.rs`) |
| `refine_iterations` | 100 | the block splitter's minimum refining iterations (`kMinItersForRefining`, `block_splitter.rs`) |

Why, and what they gain: [docs/BROTLI.md](../../docs/BROTLI.md).
