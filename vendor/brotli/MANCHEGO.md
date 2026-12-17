# rust-brotli 9.1.5, patched for manchego

Dropbox's rust-brotli 9.1.5 from crates.io ("BSD-3-Clause AND MIT", see the LICENSE files), used
through `[patch.crates-io]` in manchego's Cargo.toml. Removed: `src/bin` and the bin, example,
test and bench targets in Cargo.toml. Everything else is the crate as published, except the speed
changes below (the same streams) and three
`BrotliEncoderParams` fields that were constants (their defaults are the stock values, so the
default streams are byte-identical to the crate's):

| Field | Stock | Where |
|---|---|---|
| `zopfli_passes` | 2 | quality 11's optimal parse passes (`backward_references/hq.rs`) |
| `zopfli_candidates` | 5 | quality 11's match candidates per position (`MaxZopfliCandidates`, `hq.rs`) |
| `refine_iterations` | 100 | the block splitter's minimum refining iterations (`kMinItersForRefining`, `block_splitter.rs`) |

Why, and what they gain: [docs/BROTLI.md](../../docs/BROTLI.md).

## Faster, same streams

Changes for speed only: every stream is the crate's byte for byte. Checked against the unchanged
crate on 1188 streams (the example pages and random edits of them, both modes, three encoder
settings, quality 10 and 11, windows of 16 and 22 bits). Together they take about 20% off a
quality-11 call on the example pages, 14-17% off a build.

| Change | Where |
|---|---|
| The optimal parse probes the 16 distance-cache distances once per distinct distance cache at a position, not once per start candidate: about half the candidates share one. The hits are replayed with each candidate's own cost, in the same order | `UpdateNodes`, `ProbeDistanceCache` (`hq.rs`) |
| A start candidate is written once, in its sorted place in the queue, instead of built on the stack, copied in and swapped back (a store-forwarding stall per position) | `StartPosQueue::push_slot` (`hq.rs`) |
| The common prefix of two byte strings is found eight bytes at a time | `FindMatchLengthWithLimit` (`static_dict.rs`) |
| Runs of empty histogram bins are counted four at a time | `BrotliPopulationCost` (`bit_cost.rs`) |

## Measuring

`src/enc/manchego.rs` holds what manchego measures in the encoder, off unless a thread turns it
on: counts of the bytes the encoder fills itself (the H10 bucket table, the Zopfli nodes), which
`compress::alloc_stats` adds to what the pool hands out (`brotli_probe alloc`).
