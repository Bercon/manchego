# The bootstrap

The intro Manchego writes is one `.cmd` file. Every byte of it is both a Windows batch file and a Brotli stream. When you double-click it:

1. cmd reads the first line and runs it. The line starts PowerShell.
2. PowerShell starts a web server on `http://[::1]:9999/` and opens the default browser there.
3. The browser asks for the page. PowerShell answers with the `.cmd` file itself, byte for byte, sent with `Content-Encoding: br`.
4. The browser's Brotli decoder skips the command line, because that line sits in a Brotli *metadata block*, which decoders ignore. The decoder then inflates the page.
5. PowerShell closes the response and exits, and cmd exits after it.

The header, the command line, costs 201 bytes. The rest of the file is the compressed page, with nothing in between. The page needs no length or offset, and the server needs no loop.

- [History](#history)
- [The byte layout](#the-byte-layout)
- [The command line](#the-command-line)
- [Choosing the command's first letter](#choosing-the-commands-first-letter)
- [The three headers](#the-three-headers)
- [What the page must look like](#what-the-page-must-look-like)
- [No bootstrap: `.html.br`](#no-bootstrap-htmlbr)
- [Making it smaller](#making-it-smaller)

## History

* [Felid](https://demozoo.org/graphics/342293/) by Muhmac / Speckdrumm introduced the self-serving PowerShell + Brotli `.cmd`, as far as we know. A batch line starts PowerShell, which serves the file to the browser with `Content-Encoding: br`.

* [INCENDIUM](https://github.com/Bercon/incendium) by Bercon / HBC cut that header to 324 bytes, 40 less than in Felid.

* [WOFF2 bootstrap](https://gist.github.com/lifthrasiir/1c7f9c5a421ad39c1af19a9c4f060743) by Kang Seonghoon hides an HTML `onload` bootstrap in a Brotli metadata block at the start of the stream. A Brotli decoder skips a metadata block. So if the command line *is* a metadata block, the whole file is a valid stream. This means server can send the file as it is, and the offset, the length and the stream copy all go away.

* **Manchego** combines the self-serving PowerShell + Brotli `.cmd` and hiding the command line code into brotli metadata block with additional optimizations to bootrap code to get the overhead to 201 bytes, 123 less than in INCENDIUM.

## The byte layout

A Brotli stream is read as bits, least significant bit first. It starts with the window size and then meta-blocks. A meta-block header that says "metadata" (MNIBBLES = 0) is followed by a length, padding to the next byte boundary and that many bytes, which the decoder skips. ([RFC 7932](https://www.rfc-editor.org/rfc/rfc7932), sections 9.1 and 9.2.)

Manchego compresses with a 64 KB window and asks the encoder to flush before the page. The flush writes an empty metadata block first, so every stream starts with the byte `0x0C`. The bootstrap replaces that byte with two bytes of its own, followed by the block body. The two bytes are the first two characters of the command line: the comma and the command's first letter, here `,` and `c`. The decoder reads them one bit at a time, starting from each byte's lowest bit:

| Read | Bits | Value | Field | Means |
|---|---|---|---|---|
| 1st | byte 0, bit 0 | 0 | WBITS | a 64 KB window |
| 2nd | byte 0, bit 1 | 0 | ISLAST | more meta-blocks follow |
| 3rd | byte 0, bits 2–3 | 1, 1 | MNIBBLES | a metadata block |
| 4th | byte 0, bit 4 | 0 | reserved | |
| 5th | byte 0, bits 5–6 | 1, 0 | MSKIPBYTES | the length takes one byte (8 bits) |
| 6th | byte 0, bit 7, then byte 1, bits 0–6 | 0, then `c` | MSKIPLEN − 1 | 2 × 99 = 198: skip 199 bytes |
| 7th | byte 1, bit 7 | 0 | padding | up to the byte boundary; why byte 1 must be ASCII |

`,` is `0x2C` and the encoder's `0x0C` differs from it only in bit 5. With MSKIPBYTES 0 the encoder's block has no length bytes and is empty. Setting bit 5 turns it into a block whose length is the next 8 bits.

So MSKIPLEN, the number of bytes the decoder skips, is 2 × byte1 + 1. With `c` (99) that is 199 bytes: bytes 2 to 200. The command line fills them exactly: none of the three headers needs any space padding (the build would pad with spaces if a script came out shorter). The last of those bytes, byte 200, is a line break. cmd reads a batch file one line at a time, so the line break ends the command line, and cmd runs `...&exit` as a complete command. Without it, the line would run on into the compressed bytes.

The same 201 bytes, as cmd and Brotli each see them:

```
            byte 0   byte 1          bytes 2 ... 199          byte 200      bytes 201 ...
          ┌────────┬────────┬───────────────────────────────┬──────────┬─────────────────────┐
the file  │   ,    │   c    │ d.&powershell(...)...,1)&exit │    \n    │ the compressed page │
          └────────┴────────┴───────────────────────────────┴──────────┴─────────────────────┘
cmd        ╰───────────────── one command line, run ──────────────────╯ ╰─── never read ────╯
            ',' skipped, `cd.&` does nothing, powershell(...) serves
            the file, `&exit` ends cmd before the next line


            byte 0   byte 1          bytes 2 ... 199          byte 200      bytes 201 ...
          ┌────────┬────────┬───────────────────────────────┬──────────┬─────────────────────┐
the file  │   ,    │   c    │ d.&powershell(...)...,1)&exit │    \n    │ the compressed page │
          └────────┴────────┴───────────────────────────────┴──────────┴─────────────────────┘
Brotli     ╰─── header ────╯ ╰──────── metadata body, skipped ────────╯ ╰─── meta-blocks ───╯
            window 16 bits,   2 × 'c' + 1 = 199 bytes                    the page
            a metadata block
```

The empty block ended on a byte boundary, so the rest of the encoder's stream (`stream[1..]`) follows the new block unchanged. The header is 2 + 2 × byte1 + 1 bytes, and the file is the header plus the stream, minus the one byte the header replaces.

Byte 0 has no other usable value. With WBITS 16 and MSKIPBYTES 1 it is `0x2C` or `0xAC`, and `0xAC` is not ASCII. MSKIPBYTES 2 or 3 gives `L` or `l`, which start no command, and means a length of at least 256. The other window sizes put a control byte (0-3 or 0-31) into the first line.

## The command line

The PowerShell script, 201 bytes:

```
,cd.&powershell($h=[Net.HttpListener]@{}).Prefixes.Add(($u='http://[::1]:9999/'));$h.Start();saps $u;($r=$h.GetContext().Response).Headers.Add('Content-Encoding:br');$r.Close((gc '%~f0' -En 3),1)&exit
```

Every piece, in order. cmd reads the line up to each `&`; PowerShell runs what follows `powershell`.

| Piece | Read by | What it does |
|---|---|---|
| `,` | cmd | A delimiter, so cmd skips it. It is also Brotli's byte 0. |
| `cd.` | cmd | Changes to the current folder: does nothing and prints nothing. Its `c` is the metadata block's length. |
| `&` | cmd | Runs the next command. |
| `powershell` | cmd | Starts Windows PowerShell. The rest of the line up to the next `&` is its default parameter, the code to run, so it needs no `-c`. The code has no `&`, `\|`, `<` or `>`, so cmd passes it on unquoted. |
| `(` | PowerShell | Opens the first expression. cmd ends the program name at `(`, so no space is needed before it. |
| `$h=[Net.HttpListener]@{}` | PowerShell | A new HttpListener, kept in `$h`. Casting an empty hashtable calls the default constructor. |
| `)` | PowerShell | An assignment in parentheses is also its value, so the listener can be used at once. |
| `.Prefixes.Add(` | PowerShell | Adds the address to listen on. |
| `($u='http://[::1]:9999/')` | PowerShell | The address, kept in `$u` for the browser. IPv6 loopback is the shortest host a non-admin HttpListener accepts; ports below 1024 need admin, and the trailing `/` is required. |
| `)` | PowerShell | Ends `Add`. |
| `;` | PowerShell | Ends the statement. |
| `$h.Start()` | PowerShell | Starts listening. |
| `;` | PowerShell | Ends the statement. |
| `saps $u` | PowerShell | Start-Process opens the address in the default browser. |
| `;` | PowerShell | Ends the statement. |
| `($r=$h.GetContext().Response)` | PowerShell | Waits for the browser's request, the first and only one, and keeps its response in `$r`. |
| `.Headers.Add('Content-Encoding:br')` | PowerShell | The header, as one `name:value` string, that makes the browser decode the Brotli stream. |
| `;` | PowerShell | Ends the statement. |
| `$r.Close(` | PowerShell | `Close(byte[], willBlock)` writes the bytes as the response body, with its length, and ends the response. |
| `(gc '%~f0' -En 3)` | cmd, then PowerShell | cmd first replaces `%~f0` with the `.cmd`'s full path, quoted so paths with spaces work. Get-Content then reads the file as bytes: `3` is `Byte` in Windows PowerShell's encoding enum. Without `-Raw`, the object array converts to the `byte[]` that `Close` takes. The browser gets the whole file, header and all, and the Brotli decoder skips the header. |
| `,1)` | PowerShell | `willBlock` true: the write finishes before PowerShell exits. |
| `&` | cmd | PowerShell has exited; runs the next command. |
| `exit` | cmd | Ends cmd, so it never reads the binary after the line. Started from a prompt, it closes that prompt as well. |

## Choosing the command's first letter

Byte 1 is the block length and also the first character of the command. Its value fixes the header size: 2 + 2 × byte1 + 1. The search tried all 128 values and ran every candidate prefix through cmd. "Silent" means the prefix prints nothing on stdout or stderr.

| Byte 1 | Block body | Usable? |
|---|---|---|
| space `,` `;` `=` tab `@` | ≤ 129 bytes | No: the script doesn't fit |
| uppercase letters | ≤ 181 bytes | No: the script doesn't fit (cmd ignores case, but the byte value is lower) |
| digits, other symbols | | No: they start no command |
| `c` with `cd.&` or `cls&` (4 characters) | 199 bytes | If the script S is at most 195 characters: a 201-byte header |
| `b` with `break&` (6 characters) | 197 bytes | If S ≤ 191: 199 bytes |
| any letter with `X 2>nul&` (8 characters) | 2 × letter + 1 | Yes: the header is S + 10, rounded up to odd |

Other silent prefixes are `if 1==1 ` (`i`), `call ` (`c`), `color&` (`c`) and `endlocal&` (`e`). A bare `X&` prints "'X' is not recognized". `if.==.`, `if"=="` and `if 1==1echo` fail.

A script of S characters fits behind a prefix P that starts with letter c when (len(P) − 1) + S + 1 ≤ 2 × c + 1. With the free-letter prefix `X 2>nul&`, every 2 characters cut from the script save 2 bytes. Starting with `powershell` puts `p` in byte 1, which fixes the header at 227 bytes however short the script is.

## What the page must look like

- **It fits the 64 KB window.** The layout needs WBITS 16. Manchego stops with an error on a bigger page.
- **It starts with an HTML tag the browser recognizes.** The response carries no `Content-Type`, so the browser sniffs the type from the first bytes. The [MIME sniffing standard](https://mimesniff.spec.whatwg.org/#identifying-a-resource-with-an-unknown-mime-type) lists the tags that make a page HTML: `<!DOCTYPE HTML`, `<HTML`, `<HEAD`, `<SCRIPT`, `<IFRAME`, `<H1`, `<DIV`, `<FONT`, `<TABLE`, `<A`, `<STYLE`, `<TITLE`, `<B`, `<BODY`, `<BR`, `<P` and `<!--`. Each must be followed by a space or `>`, case is ignored, and leading whitespace is allowed.
- **`<html>` is a good start.** `<html>\n`, with the line break, is a word in Brotli's built-in dictionary.

## Can we make it even smaller?

The header is 2 + 2 × byte1 + 1 bytes, and byte 1 has to start a silent command. At 201 bytes the 195-character script fills `cd.&`'s block exactly. The next step down needs a letter below `c`:

- **`break&` (199 bytes):** needs the script cut by 4 characters, to 191.
- **`X 2>nul&` with `b` (199 bytes):** needs it cut to 189.
- **Further down:** every 2 characters cut from the script save 2 bytes, as long as a silent prefix exists for the letter.

Cuts tested so far:

- **`c:&`** (switch to drive C:) is 1 shorter than `cd.&`, and silent. But it moves a calling prompt to C:, and it makes a relative `%0` useless. `c: X` ignores X silently, which may be worth exploring.
- **`gc %~sf0 -En 3`**, the 8.3 short path, needs no quotes and is 1 shorter than `'%~f0'`. Together with `,c:&` and `exit/b` it makes exactly 201 bytes, and it served Chrome from Explorer and from a prompt. It needs 8.3 names on the volume (`fsutil 8dot3name`) whenever the path has spaces or characters PowerShell parses.
- **Already in the 201 bytes**, each against the longer spelling:
  - `powershell(` with the code as the default parameter, no space and no quotes: saves `-c "..."` and its space;
  - `[Net.HttpListener]@{}`: shorter than `::new()`;
  - `[::1]`: shorter than `localhost` and `127.0.0.1`;
  - `saps $u`: shorter than `start` and `Start-Process`;
  - `Headers.Add('Content-Encoding:br')`: shorter than `AddHeader('Content-Encoding','br')`;
  - `gc ... -En 3` without `-Raw`: shorter than `-Encoding Byte -Raw`;
  - `$r.Close(bytes,1)`: shorter than writing to `OutputStream`;
  - one `GetContext()`: no loop skipping a favicon request;
  - `&exit`: shorter than `&exit/b`.
- **Don't work:**
  - `ii $u`: Invoke-Item takes its argument as a path and fails on a URL;
  - `127.1` or `0` as the host: HttpListener refuses them ("The parameter is incorrect");
  - `'%0'` (2 shorter): right only when Explorer starts the file, and unquoted `%0` breaks on paths with spaces.
- **Not shorter:**
  - reusing `$h.Prefixes` as the URL, rather than `$u`;
  - `gc'...'`;
  - the URL without its `/` (HttpListener refuses it);
  - `saps` first, with the URL assigned in its argument (`powershell;saps(` works, but costs what it saves);
  - `powershell,` and `powershell=` (PowerShell errors).

Ideas not yet tried:

- **PowerShell 7 (`pwsh`)** is 6 characters shorter than `powershell`. It isn't on a stock Windows, so a compo machine may not have it. It also has no `-En Byte` (`-AsByteStream` instead), which eats into the saving.
- **Another server object or a shorter call chain.** Any API that listens on loopback without admin rights, and sets a response header in fewer characters than HttpListener, saves 2 bytes per 2 characters.
- **The stream side.** The compressed page starts byte-aligned after the metadata block, and that costs up to 7 bits compared with the bare stream. The cmd line has to come first, so this can't be avoided while the header is a metadata block.
