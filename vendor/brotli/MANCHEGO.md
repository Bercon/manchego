# rust-brotli 9.1.5, patched for manchego

Dropbox's rust-brotli 9.1.5 from crates.io ("BSD-3-Clause AND MIT", see the LICENSE files), used
through `[patch.crates-io]` in manchego's Cargo.toml. Removed: `src/bin` and the bin, example,
test and bench targets in Cargo.toml. Everything else is the crate as published, except the speed
changes below (the same streams) and these
`BrotliEncoderParams` fields, three of them constants made parameters (their defaults are the stock
values, so the default streams are byte-identical to the crate's):

| Field | Stock | Where |
|---|---|---|
| `zopfli_passes` | 2 | quality 11's optimal parse passes (`backward_references/hq.rs`) |
| `zopfli_candidates` | 5 | quality 11's match candidates per position (`MaxZopfliCandidates`, `hq.rs`) |
| `refine_iterations` | 100 | the block splitter's minimum refining iterations (`kMinItersForRefining`, `block_splitter.rs`) |
| `splitter_rounds` | 3 | the block splitter's rounds of `FindBlocks` at quality 11 and below (`block_splitter.rs`; Google's C encoder: 10) |
| `splitter_seed` | 7 | the seed of the block splitter's random samples (`InitialEntropyCodes`, `RefineEntropyCodes`) |
| `zopfli_damping` | 0 | the Zopfli passes after the first take (damping × old + new) / (damping + 1) of the costs (`ZopfliCostModel::damp`, `hq.rs`) |
| `context_literal_costs` | false | the Zopfli passes after the first cost literals by the previous pass's metablock: the clustered histogram of each byte's block type and context (`manchego_experiments.rs`, through a hook from `encode.rs`) |
| `context_map_search` | 0 | rounds of an exact local search of the literal context map before the metablock is written (`manchego_experiments.rs`, from `WriteMetaBlockInternal`) |

The last five are manchego's encoder experiments, off by default (manchego's docs/EXPERIMENTS.md).

Why, and what they gain: [docs/BROTLI.md](../../docs/BROTLI.md).

## Faster, same streams

Changes for speed only: every stream is the crate's byte for byte. The first rows (up to the
clearing) were checked against the unchanged crate on 1188 streams (the example pages and random
edits of them, both modes, three encoder settings, quality 10 and 11, windows of 16 and 22 bits) and
take about 20% off a quality-11 call on the example pages, 14-17% off a build. The rows after it
halve what was left: about 53% off a full call on 4K pages and 45% on 1K pages, and 54% off one
stopped after the first pass (below). They were checked against the encoder before them with the
10,998 streams of `brotli_probe streams` on 47 pages.

| Change | Where |
|---|---|
| The optimal parse probes the 16 distance-cache distances once per distinct distance cache at a position, not once per start candidate: about half the candidates share one. The hits are replayed with each candidate's own cost, in the same order | `UpdateNodes`, `ProbeDistanceCache` (`hq.rs`) |
| A start candidate is written once, in its sorted place in the queue, instead of built on the stack, copied in and swapped back (a store-forwarding stall per position) | `StartPosQueue::push_slot` (`hq.rs`) |
| The common prefix of two byte strings is found eight bytes at a time | `FindMatchLengthWithLimit` (`static_dict.rs`) |
| No redundant clearing (the same streams, no measurable time). The H10 bucket table remembers the buckets a call set and puts back only those, so it is handed back to the allocator all "invalid" and manchego's pool hands it out again so: neither the pool's zeroing nor the fill of 2^17 buckets (1 MB of writes a call). The H10 forest, the matches and the Zopfli nodes, which the encoder writes before it reads, are asked without zeroing (`manchego::Want`). A pooled call on INCENDIUM's page writes 1.6 MB instead of 3.8, on kornell_box's 0.4 instead of 2.0 (`brotli_probe alloc`). An allocator that ignores the hints (stock's) gets the old behaviour. Checked: the 3276 streams of `brotli_probe streams` (14 pages, 12 edits each, both modes, three settings, quality 10 and 11, windows 16 and 22) are the same as before, and `compress::tests::skipped_clearing_is_not_needed` fills the unzeroed buffers with garbage and checks the table is clean when freed | `H10Buckets` (`hash_to_binary_tree.rs`), `try_create_hq_zopfli_backward_references` (`hq.rs`), `manchego.rs`; the pool in manchego's `compress.rs` |
| The search for short matches walks a chain of the positions with the same two bytes instead of looking at each of the last 63 | `PairChains` (`hq.rs`) |
| Of a distance cache's 16 probes only those are made that can give a longer copy: the two bytes that would end it are compared at all 16 distances first, in four loads | `ProbesWithPair` (`hq.rs`) |
| The nodes' costs are an array of their own, and a parse's command costs are tables by copy length: the shortest useful copy is searched, and a copy's lengths are costed, eight at a time | `ComputeMinimumCopyLength`, `Offer::lengths`, `LengthCosts` (`hq.rs`) |
| A node keeps its path's last four distances, instead of a walk back over the path's commands for them | `DistanceCacheAt` (`hq.rs`) |
| A position where no copy can be long enough is left at once; the codes of insert lengths and match distances aren't worked out twice; no dictionary search for words longer than any | `UpdateNodes`, `FindAllMatchesH10` (`hq.rs`) |
| A histogram's cost looks for the bins in use sixteen at a time and skips the empty ones | `BrotliPopulationCost` (`bit_cost.rs`) |
| The splitter's random samples are added straight to their histogram; the literal costs keep a logarithm that rarely changes | `RefineEntropyCodes` (`block_splitter.rs`), `EstimateBitCostsForLiteralsUTF8` (`literal_cost.rs`) |

## Measuring

`src/enc/manchego.rs` holds what manchego measures in the encoder, off unless a thread turns it
on: counts of the bytes the encoder fills itself (the H10 bucket table, the Zopfli nodes), which
`compress::alloc_stats` adds to what the pool hands out (`brotli_probe alloc`); and the hints the
encoder gives its allocator (`Want`), with a test mode that poisons what it asked unzeroed.

## Stopping early

`manchego::stop_begin(bound)` before a call and `stop_end()` after it turn on an early stop for
that thread's next call. After the first Zopfli pass (`BrotliCreateHqZopfliBackwardReferences`,
`hq.rs`) the shortest path's cost is added up; when the call's sum passes the bound, the
remaining passes are skipped and `WriteMetaBlockInternal` (`encode.rs`) stores the metablock
uncompressed. `stop_end` returns the pass-1 estimate and whether the call stopped: manchego
counts a stopped page as rejected and never uses its stream. With no bound (the default, and
every call of the written file) the streams are the crate's byte for byte, checked with
`brotli_probe streams`. `ZopfliIterate` returns the path's cost besides its commands.
