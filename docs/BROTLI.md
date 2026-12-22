# Brotli

The page is compressed by rust-brotli 9.1.5 (Dropbox's port of Google's encoder) at quality 11,
with a 16-bit window, which the [bootstrap](BOOTSTRAP.md) needs. The search costs every candidate
and the polish with the generic mode; the written file tries both modes and every block size, each
also with the literal context map searched (below), and keeps the smallest stream.

## Past quality 11

Quality 11 is Brotli's maximum, but three of its limits are constants that are worth raising for
one small page. `vendor/brotli` is rust-brotli with those three made parameters (`brotli:` in the
project file):

| Setting | Stock | Manchego's default | What it does |
|---|---:|---:|---|
| `zopfli_passes` | 2 | 3 | Passes of the optimal parse, each with costs from the one before |
| `zopfli_candidates` | 5 | 5 | Match candidates per position the optimal parse weighs |
| `refine_iterations` | 100 | 1000 | Minimum iterations refining the block splitter's histograms |

`--brotli.zopfli_passes 2 --brotli.refine_iterations 100` gives stock rust-brotli's streams byte for
byte (`compress::tests::encoder_settings` checks it).

**Why these values:**
- At 20k steps on every example, the default saved 45 bytes over the ten examples, on every seed,
  at 1.26× the time. On INCENDIUM at equal time it was 6.9 bytes smaller on average (5 of 8 seeds).
  It won the settings race on five of nine examples.
- The gain isn't even: knits_n_sips and core_critical gain 25–32 bytes, while virgo_1302 (+15),
  highway_4k (+7) and kornell_box (+3) lose. A project can set stock values.
- More passes (4, 8) and more candidates (8) cost 1.5–3.6× the time for no more gain.

**The search, the polish and the written file use the same setting.** The search fits the page to
the encoder's decisions. Run a stronger encoder on the final file alone and nearly every setting
makes a searched page bigger: the best of 465 settings saved 2 bytes on 11 searched pages, against
94 on unsearched ones. The one exception is the literal context map's local search, which changes
only how the metablock's contexts are clustered: on the 27 final pages of 200k builds it is 9 bytes
smaller and never bigger. The written file tries it (4 rounds) beside the search's setting, at about
a second a build; the search doesn't, where it triples the time.

## What else was measured

- **Nothing else helps:** block size, NPOSTFIX/NDIRECT, a size hint, literal context modelling off,
  or a larger window. Several raised limits (tree depth, compare length, splitter iterations,
  histogram counts) change no stream at all on these pages.
- **rust-brotli matches Google's C encoder:** the same stream on about 97% of pages, a few bytes either
  way on the rest. The C encoder isn't faster.
- **Brotli is 90–94% of the search's time.** Inside a quality-11 call: the Zopfli shortest path about
  two thirds, match finding at most 18%, histogram clustering 9–16%, block splitting 3%, writing the
  bitstream and allocation 1% each. A per-thread pool of the encoder's buffers took 9% off a call at
  32 threads (allocator contention). Changes that keep the streams byte for byte took
  about 20% more off a call ([vendor/brotli/MANCHEGO.md](../vendor/brotli/MANCHEGO.md)).
- **Cheaper settings rank candidates badly** against the real cost (rank correlation 0.36–0.88 for
  quality 9, 10, or one mode at 11), so every candidate is compressed at full strength.

Brotli's traits worth knowing when writing an intro:
- Repeated strings of 4 or more bytes are cheap, more so at one of the last four copy distances
  (similar statements next to each other).
- Literals are coded by the two bytes before them.
- Words in Brotli's built-in dictionary (English, HTML, JavaScript) are cheap the first time.
  `<html>\n` is one, which is why the page gets a line break after `<html>`.
- One long literal repeated beats several different short ones.

**Encoder experiments** (from the review of December 2026), all off by default: the splitter's rounds
(`splitter_rounds`) and seed (`splitter_seed`), keeping the smallest pass's stream (`keep_best_pass`),
damped cost updates between passes (`zopfli_damping`), literal costs from the coder's own contexts
(`context_literal_costs`) and an exact local search of the literal context map
(`context_map_search`) ([SETTINGS.md](SETTINGS.md#brotli)). `brotli_probe sizes` compresses fixed pages
with any of them, and `tools/encoder_probe.py` runs the experiments on the examples' unsearched pages and
the final pages of checkpoints.

Per-page encoder settings and our own encoder are in [FUTURE.md](FUTURE.md#2-the-rest-of-the-written-file); the GPU prototype is in [EXPERIMENTS.md](EXPERIMENTS.md#brotli-encoder).
