# PPMd

With [`output.server: zip`](SETTINGS.md#outputserver) the page is packed with PPMd (variant I, order 2
to 16) instead of [Brotli](BROTLI.md), as Windows' own `tar.exe` can unpack it from a ZIP file
([BOOTSTRAP.md](BOOTSTRAP.md#the-zip-bootstrap)). `src/ppmd/` is Manchego's own PPMd, and its streams
are what `tar.exe` expects bit for bit: the tests unpack every order and every example with it.

## How it compresses

PPMd has no copies and no dictionary. It guesses each byte from the few bytes before it, the
**context**, by what followed the same context earlier in the page. A byte costs the less the likelier
it was.

- **The longest context first.** PPMd looks at the longest run of bytes before this one that it has met
  before, up to the **order**. If that has never had this byte after it, it writes an **escape** and tries
  a shorter one, down to no context at all. Escapes cost bits too.
- **It learns as it goes,** and starts from nothing: the page's first bytes cost about 8 bits each, and
  a word's first use costs far more than its second.
- **A long repeat gets cheap, never free.** Each byte of it still costs a fraction of a bit, where Brotli
  copies the whole at one price. Many short, similar pieces are where PPMd wins.

There is nothing for an encoder to decide but the order, so the build tries all 15 and takes the best.
All other gains have to come from the page. That is what the search is for.

## The search

The walks of [`search.cost: coded`](SETTINGS.md#searchcost), with PPMd's exact size of a page as its
cost. A candidate is only counted from its first change on: each thread keeps 16 copies of the model along
the page the candidates are made from, and starts from the last one before the change. Past the last change
the rest is estimated from the parent's size, and the counting stops when that is clearly worse
([search.early_stop](SETTINGS.md#searchearly_stop)). The search ends by looking
for a page near the best one whose checksum gives the 48-byte header, and a `--no-search` build does the
same around its page. `search.cost`, `search.polish`, `search.mildest_ascent` and `brotli` change nothing
here, and the build warns when one is set. With `output.bootstrap: cmd_safe`, `brotli` is still read
for the backup, which is a Brotli page.

### The guess

What a change costs can be told well without coding the page (`src/ppmd/guess.rs`). For the page the
candidates are made from, each thread counts what followed every context of up to 3 bytes: how often each
byte, and how many different ones. What a context's bytes cost by such counts doesn't depend on their order.
So a change costs by the counts it takes away and adds, wherever in the page they are. Over random
renames the correlation with PPMd's own size is 0.94 to 0.97, for 2 to 9 µs each where the coding takes
several hundred. It is used three times:

- **A candidate guessed to be past the limit isn't coded** (the limit of
  [search.early_stop](SETTINGS.md#searchearly_stop)). That is a fifth to three fifths of them.
- **A quarter of the steps are renames picked by it:** 32 are drawn and the one guessed best is costed. Fewer
  where the author fixed names, by their share.
- **The polish leaves out renames** guessed to cost over 32 bits.

Another 15% of the steps rename together the names that stand at the same place in stretches alike in the page. Half of the rest
are drawn by what they cost PPMd at the start of the round, as Brotli's walks draw theirs ([INTERNALS.md](INTERNALS.md#the-walks-moves)).
The walks also start hotter than Brotli's, at 12 bits instead of 8.

## In the report

`<name>_report.html` shows PPMd's coding in place of Brotli's:

- **PPMd heat**: the bits each byte takes in the file, escapes included.
- **Guessed right**: the bytes that were PPMd's likeliest guess.
- **New after its context**: the bytes it had to escape for. The legend says what they cost, and how much
  of that is the escapes.
- **Context length**: how many of the bytes before it gave a byte away, with what each length costs in
  all. A token's tooltip lists its bytes: the bits, the context, and what PPMd guessed instead.
- **What followed** takes the place of the dictionary's search. Type some code and it lists every byte
  that comes after it in the page, how often, and what it costs there.

`data/heat.md` has the context lengths as a table, and `names.tsv` the share of each name's bytes that
weren't the likeliest guess (`missed_pct`). The costliest source lines, there and in the side panel, have
their bytes in two parts: missed and guessed.

A short search of INCENDIUM (12,809 bytes packed to 3768) shows where the bytes go: 63% of the page was
guessed right and takes 439 bytes. The 3359 bytes that were new after their context take 2667.

## What is cheap

- **Always the same byte after the same few bytes.** `vec3` is followed by `(` 85 times of 114 in
  INCENDIUM, for 0.4 bits each, and by `f` 6 times, for 4.5 bits each.
- **Few different spellings.** The same names, operand order and statement order everywhere. The search
  does this for what it may change, and the rest is yours.
- **Text once is expensive.** A string or a method name used a single time costs 4 to 6 bits a
  character, more than in Brotli if its dictionary has the text (`position`, `font-family:`, `text-align:center`).

Whether PPMd or Brotli wins depends on the page. At 1 KB the ZIP is 5 to 8% smaller, at 4 KB it is
close: build both and compare.
