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
   After a search, three quarters of the steps come before the [last polish](INTERNALS.md#the-search-step-by-step) and
   the last quarter on the page as written.
3. **Parses the whole page again** (`whole`) at the codes, block types and maps of the best coding, as long as that makes it
   smaller. The last four distances have short symbols, so the best way on from a place depends on how it was
   reached: up to 64 ways are kept to each place, with different last distances. The changes keep one, and so miss
   copies that cost a bit more now and make a later distance short. Not for pages over 32 KB, nor
   for searches under 5,000 steps.
4. **Writes** the stream, each code's lengths and their description chosen together by a shortest path
   (`finest`), the context maps' free entries and code numbers for the smallest maps (`maps`), and decodes it to
   check that it is the page. Where the format has several ways to say the same thing, it takes the ones that
   leave the smallest codes:
   - *Distances.* One of the last four distances, or one near the last two, has a short symbol, and often a second
     one or the distance's own; and the last distance is said by the command or by symbol 0. `ways` changes
     these a copy or a group of copies at a time, as long as the stream gets smaller.
   - *Block types.* The type before the last and the next after the last have symbols of their own beside each
     type's (`tally`). Two types that take turns then need one symbol, which takes no bits.
   - *The last block's length* may be any that isn't less than it is, so it takes another block's symbol if that is smaller.

It takes a few seconds at the end of a build. Any Brotli decoder reads the stream.

**In the search** a candidate page differs from its parent in a few places, so its parent's coding is
carried over to it: the edited stretches are parsed again, and the counts, codes and size brought up to
date (`recode/follow.rs`). That takes under a millisecond where a Brotli call takes 2–6, and it is the size of
a stream that exists, much nearer to the written file's than the encoder's own.

## Past quality 11

`vendor/brotli` is rust-brotli with three constants of quality 11 made parameters (`brotli:` in the project
file), worth raising for one small page:

| Setting | Stock | Manchego's default | What it does |
|---|---:|---:|---|
| `zopfli_passes` | 2 | 3 | Passes of the optimal parse, each with costs from the one before |
| `zopfli_candidates` | 5 | 5 | Match candidates per position the optimal parse weighs |
| `refine_iterations` | 100 | 1000 | Minimum iterations refining the block splitter's histograms |

`--brotli.zopfli_passes 2 --brotli.refine_iterations 100` gives stock rust-brotli's streams byte for
byte (`compress::encoder::tests::encoder_settings` checks it).

The default search uses the encoder for its start and for the streams the codings are made from. With
[`search.cost: brotli`](SETTINGS.md#searchcost) every candidate is compressed with it, at full strength: cheaper
settings rank candidates badly against the real cost.

The written file also tries its streams with 4 rounds of a local search of the literal context map
(`context_map_search`), at about a second a build.

Values above these take longer and make no smaller pages. The encoder's other parameters (block size,
`NPOSTFIX` and `NDIRECT`, the size hint, the window) give no smaller stream for pages of this size.

## What is cheap

Brotli's traits worth knowing when writing an intro:
- Repeated strings of 4 or more bytes are cheap, more so at one of the last four copy distances
  (similar statements next to each other).
- Literals are coded by the two bytes before them.
- Words in Brotli's built-in dictionary (English, HTML, JavaScript) are cheap the first time.
  `<html>\n` is one, which is why the page gets a line break after `<html>`.
- One long literal repeated beats several different short ones.

## Encoder experiments

All off by default: the splitter's rounds
(`splitter_rounds`) and seed (`splitter_seed`), keeping the smallest pass's stream (`keep_best_pass`),
damped cost updates between passes (`zopfli_damping`), literal costs from the coder's own contexts
(`context_literal_costs`) and an exact local search of the literal context map
(`context_map_search`) ([SETTINGS.md](SETTINGS.md#brotli)). `brotli_probe sizes` compresses fixed pages
with any of them, and `tools/encoder_probe.py` runs the experiments on the examples' unsearched pages and
the final pages of checkpoints.
