# Brotli

The page is compressed by rust-brotli 9.1.5 (Dropbox's port of Google's encoder) at quality 11,
with a 16-bit window, which the [bootstrap](BOOTSTRAP.md) needs. That stream is only a start: the
written file is [a coding of our own](#the-written-files-own-coding), about 47 bytes smaller on a
searched page, and by default the search costs its candidates by that coding too
([search.cost](SETTINGS.md#searchcost)).

## The written file's own coding

A Brotli stream is a list of choices: which bytes are copied and from where, where the block types
change, which contexts share a code, and the codes themselves. The format leaves them all to the
encoder, and quality 11 makes them one after another, each from an estimate of the next. For one page of
4 KB there is time to make them together. `src/recode/`:

1. **Reads** the smallest stream the encoder makes (both modes, every block size, each also with the
   literal context map searched) back into its choices.
2. **Changes** them, at random and annealed: a stretch of the page parsed again by what each symbol
   costs now, a copy moved, cut, taken from another distance or written as literals, a block type's
   border moved, types split and joined, a context given another code. Each change is measured by the
   size of the stream it gives, the codes' own descriptions included.
   - *24 chains* run at once, in four rounds. Each round goes on from the best ends of the one before, and the
     chains take stretches of the parse from each other.
   - *Held codes.* A code chosen with care takes too long to choose for every change, and one chosen in no time
     is a few bits off, more or fewer as it happens. So the careful ones are held while their counts change
     a little, and chosen again every 2,000 steps.
   - *Trials.* Now and then codes are merged or parted, or a block type added, whatever it costs, with up to
     2,000 steps to make up for it. Otherwise their number would stay what the encoder chose.
3. **Writes** the stream, each code's lengths and their description chosen together by a shortest path
   (`finest`), the context maps' free entries and code numbers for the smallest maps (`maps`), and decodes it to
   check that it is the page.

It takes a few seconds at the end of a build. Any Brotli decoder reads the stream.

**In the search** a candidate page differs from its parent in a few places, so its parent's coding is
carried over to it: the edited stretches are parsed again, and the counts, codes and size brought up to
date (`recode/follow.rs`). That takes under a millisecond where a Brotli call takes 2–6, and it is the size of
a stream that exists, much nearer to the written file's than the encoder's own.

## Past quality 11

What follows was measured before the written file had a coding of its own, with the search at Brotli's cost
(`search.cost: brotli`). The default search uses the encoder only for its start.

Quality 11 is Brotli's maximum, but three of its limits are constants that are worth raising for
one small page. `vendor/brotli` is rust-brotli with those three made parameters (`brotli:` in the
project file):

| Setting | Stock | Manchego's default | What it does |
|---|---:|---:|---|
| `zopfli_passes` | 2 | 3 | Passes of the optimal parse, each with costs from the one before |
| `zopfli_candidates` | 5 | 5 | Match candidates per position the optimal parse weighs |
| `refine_iterations` | 100 | 1000 | Minimum iterations refining the block splitter's histograms |

`--brotli.zopfli_passes 2 --brotli.refine_iterations 100` gives stock rust-brotli's streams byte for
byte (`compress::encoder::tests::encoder_settings` checks it).

**Why these values:**
- At 20k steps on every example, the default saved 45 bytes over the ten examples, on every seed,
  at 1.26× the time. On INCENDIUM at equal time it was 6.9 bytes smaller on average (5 of 8 seeds).
  It won the settings race on five of nine examples.
- The gain isn't even: knits_n_sips and core_critical gain 25–32 bytes, while virgo_1302 (+15),
  highway_4k (+7) and kornell_box (+3) lose. A project can set stock values.
- More passes (4, 8) and more candidates (8) cost 1.5–3.6× the time for no more gain.

**The search, the polish and the written file use the same setting.** The search at Brotli's cost fits
the page to the encoder's decisions. Run a stronger encoder on the final file alone and nearly every setting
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
- **Brotli is 90–94% of the time of the search at Brotli's cost.** Inside a quality-11 call: the Zopfli shortest path about
  two thirds, match finding at most 18%, histogram clustering 9–16%, block splitting 3%, writing the
  bitstream and allocation 1% each. A per-thread pool of the encoder's buffers took 9% off a call at
  32 threads (allocator contention). Changes that keep the streams byte for byte took
  about 20% more off a call, and later ones half of the rest
  ([vendor/brotli/MANCHEGO.md](../vendor/brotli/MANCHEGO.md)).
- **Cheaper settings rank candidates badly** against the real cost (rank correlation 0.36–0.88 for
  quality 9, 10, or one mode at 11), so `search.cost: brotli` compresses every candidate at full strength.

## What is cheap

Brotli's traits worth knowing when writing an intro:
- Repeated strings of 4 or more bytes are cheap, more so at one of the last four copy distances
  (similar statements next to each other).
- Literals are coded by the two bytes before them.
- Words in Brotli's built-in dictionary (English, HTML, JavaScript) are cheap the first time.
  `<html>\n` is one, which is why the page gets a line break after `<html>`.
- One long literal repeated beats several different short ones.

## Encoder experiments

From the review of December 2026, all off by default: the splitter's rounds
(`splitter_rounds`) and seed (`splitter_seed`), keeping the smallest pass's stream (`keep_best_pass`),
damped cost updates between passes (`zopfli_damping`), literal costs from the coder's own contexts
(`context_literal_costs`) and an exact local search of the literal context map
(`context_map_search`) ([SETTINGS.md](SETTINGS.md#brotli)). `brotli_probe sizes` compresses fixed pages
with any of them, and `tools/encoder_probe.py` runs the experiments on the examples' unsearched pages and
the final pages of checkpoints.

The GPU prototype is in [EXPERIMENTS.md](EXPERIMENTS.md#brotli-encoder).
