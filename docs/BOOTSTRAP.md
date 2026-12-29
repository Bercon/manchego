# The bootstrap

The intro Manchego writes is one `.cmd` file. Double-clicked, it starts PowerShell, which serves that very file to the browser as a Brotli-compressed page, or, with `zip`, has Windows' `tar.exe` unpack the page from it. `output.server` picks how:

| `output.server` | Header | Browsers | How |
|---|---|---|---|
| **`tcp`** (default) | 135 bytes ([142](#when-the-page-doesnt-fit) over 8191 bytes) | Chrome, Edge | The file is an HTTP response as well as a batch file. PowerShell sends it over a raw TCP socket. |
| `tcp_firefox` | 142 bytes ([149](#when-the-page-doesnt-fit) over 8191 bytes) | Chrome, Edge, Firefox | The same, with a status line that Firefox also accepts. |
| `http` | 191 bytes ([201](#when-the-page-doesnt-fit) over 8191 bytes) | any | The file is a Brotli stream. The command hides in its leading metadata block. PowerShell's HttpListener serves it. |
| `safe` | 332 bytes | any | One plain batch line in front of the Brotli stream. PowerShell's HttpListener serves what follows the line. [Nothing in it is undocumented](#the-safe-bootstrap). |
| `zip` | 48 bytes ([61](#the-zip-bootstrap) over 8191 bytes) | any | No server. The file is also a ZIP file: Windows' `tar.exe` unpacks the page to `.htm`, which the default browser opens. Packed with [PPMd](PPMD.md) instead of Brotli. |

Compos usually run intros in Chrome or Edge: they are faster and support WebGPU better. So the default is the smallest header that works there. The TCP files also carry the Brotli stream without its empty metadata block, so they come out about 55 bytes smaller than `http` (48 for `tcp_firefox`). The search's sizes are those of the `.cmd` `output.server` picks. `output.bootstrap: cmd_safe` also writes `<name>_safe.cmd`, a backup with the header of `safe`, whichever one the entry has.

- [The TCP bootstrap](#the-tcp-bootstrap)
- [Comparing the methods](#comparing-the-methods)
- [The HttpListener bootstrap](#the-httplistener-bootstrap)
- [The safe bootstrap](#the-safe-bootstrap)
- [The ZIP bootstrap](#the-zip-bootstrap)
- [What the page must look like](#what-the-page-must-look-like)
- [Can we make it even smaller?](#can-we-make-it-even-smaller)
- [History](#history)

## The TCP bootstrap

When you double-click the file:

1. cmd runs line 1, `httpContent-Encoding:br`. No program can have that name, so cmd prints an error and goes on.
2. cmd runs line 2, which starts PowerShell.
3. PowerShell listens on port 8 of the IPv6 loopback (`::1`) with a raw TCP socket and opens the default browser at `http:[::1]:8`.
4. The browser connects and sends its request. PowerShell has Windows send the `.cmd` file back, byte for byte, without reading the request, and then close its side of the connection.
5. The browser reads the file as an HTTP/1.0 response. `http` is the status line and `Content-Encoding:br` the one header. It ignores the line with the command, and the empty line after it ends the headers. The body runs to the end of the connection, so it needs no `Content-Length`. The body is the Brotli stream, which the browser inflates.
6. The browser closes its side. PowerShell has waited for that, and exits.
7. cmd comes to the page's first bytes, a CR and a NUL, which end the batch file for it.

### The layout

The 135 bytes in front of the page, as **cmd** and the **browser** each see them (CR is `\r`, LF is `\n`):

```
          line 1 (24 bytes and an LF)            line 2 (108 and an LF)          LF     the page
        ┌──────┬────┬─────────────────────┬────┬────────────────────────────┬────┬────┬─────────────────────────────┐
the file│ http │ CR │ Content-Encoding:br │ LF │ powershell("... S*le ... 3 │ LF │ LF │ CR, NUL, the rest of the br │
        └──────┴────┴─────────────────────┴────┴────────────────────────────┴────┴────┴─────────────────────────────┘
cmd      ╰──────── a failing command ────╯ ╰──╯ ╰──── serves the file ─────╯ ╰──╯ ╰──╯ ╰ the end ╯
browser  ╰200 ╯ ╰──╯ ╰──── the header ───╯ ╰──╯ ╰──── a line to ignore ────╯ ╰─ end ─╯ ╰─────── the body, br ──────╯
```

- **`http` alone is a status line.** Chromium takes a response line as one when `http` (any case) starts within its first 4 bytes. A status line with no readable version or code is HTTP/1.0 200.
- **The CR is a line break to Chromium only.** cmd drops every CR, so `http` and the header are one word to it. The `:` in it can't be in a file name, so cmd never finds a program to run, whereas `http` on a line of its own would start HTTPie's `http` where that is installed. The error it prints is "The filename, directory name, or volume label syntax is incorrect."
- **Bare line breaks.** HTTP says CRLF; browsers accept a CR or an LF alone (Firefox only the LF). Only the end of the headers must be two LFs in Chromium.
- **The command sits among the headers.** With the `:`s in it, it looks like one more header with a strange name, and the browsers ignore it.
- **The body is the stream without its empty metadata block.** The encoder's stream starts with an empty metadata block (byte `0x0C`), which the HttpListener layout needs and this one doesn't. Left out, the rest moves 7 bits down after the window bit, which saves the last byte about 7 times in 8 (the build decodes it to check). `output.bootstrap: none` writes that stream as `<name>.html.br`. The `.cmd`'s own copy [starts differently](#the-pages-first-bytes), for 3 bits more.

### Leaving cmd without `exit`

cmd must not run the compressed page. The usual way is `&exit`, 5 bytes, or 6 with the quote that has to close first. A NUL does it for less, but it takes knowing how cmd finds its way through a file. None of this is documented; it was found by trying, on Windows 11.

cmd reads the file again for each line, from where that line starts. A read ends at the first of these:

- 8191 bytes on,
- the end of the file,
- **right after the first line break pair**, a CR LF or a LF CR.

After running the line, cmd goes back to the start of the next one. It finds that place by counting what follows the line in what it has read, and the count stops at the first NUL:

```
next line = end of the read − bytes from the line break to the first NUL, or to the end of the read
```

Without a NUL in what was read, that is the byte after the line break, as it should be. With one, cmd lands too far on, in the middle of the page. If the NUL comes before any line break, the count is 0 and cmd goes on at the end of the read.

In the `.cmd`, the headers' last LF and the page's first byte, a CR, are the first pair:

| cmd reads from | The read ends | It runs | It goes on at |
|---|---|---|---|
| line 1 | after the pair | `httpContent-Encoding:br` | line 2 |
| line 2 | after the pair | the command | the empty line |
| the empty line | after the pair | nothing | the CR |
| the CR | at the end of the file | nothing: a CR it drops, then a NUL | the end of the file |

So no NUL is in what cmd reads until it is done with the command, and then the NUL sends it to the end of the file. This has three conditions:

- **The file is at most 8191 bytes.** In a bigger one, a read ends in the middle of the page, and cmd goes on there. A `>` among the compressed bytes creates a file, as it did in a test.
- **No CR LF or LF CR further on in the page.** It would end the last read early, and cmd would go on right behind it. Any two bytes of a compressed page may be such a pair: about 1 page of 4 KB in 8 has one, until the build [writes it differently](#keeping-line-break-pairs-out).
- **The page starts with a CR and a NUL.**

The build checks all three for every file, and a page that fails one gets [another header](#when-the-page-doesnt-fit). With an `echo` in PowerShell's place, cmd got through 84 built files (the ten examples and 32 pages that had a pair, each for `tcp` and `tcp_firefox`) without running a part of the page.

### Keeping line break pairs out

A page can be written as very many Brotli streams of the same size, and which bytes come out is chance. So where the page's stream has a pair, the build looks for one that hasn't (`recode::another`): it makes small changes to the copies the stream is made of, as the search for the smallest stream does, and takes the first result that has no pair and makes the `.cmd` no bigger. A change moves or alters every bit after it, so each is a new draw, with odds of about 7 in 8.

Of 210 test pages of over 6 KB before compression, 32 had a pair. All 32 got another stream, none of them bigger than the first. If there were none as small, one up to 6 bytes bigger would do, which is still smaller than with the 142-byte header.

### The page's first bytes

The build rewrites the stream's first bits, up to the page's length, and leaves the rest as it is:

| Bits | Plain stream | In the `.cmd` |
|---|---|---|
| WBITS | 0 (a 64 KB window) | 1, 0, 1, 1 (8 MB) |
| ISLAST | 1 | 0 |
| ISLASTEMPTY | 0 | |
| MNIBBLES | 00 (4 nibbles) | the same |
| MLEN − 1, 16 bits | the page's length | the same, rounded up to a multiple of 512 |
| ISUNCOMPRESSED | | 0 |

That is 24 bits instead of 21, and the first 16 are a CR (`0x0D`) and a NUL. The window may be bigger than the page needs; a decoder takes only the memory the page fills. The stream says the page is up to 511 bytes longer than it is and that another block follows, and then it just ends. The browsers show what they have decoded and don't mind. The build decodes the result to check that it gives exactly the page. If zeros in the last byte's padding would add to the page, it tries other bits there.

### The command line

`␍` is a CR; the line breaks are LFs.

```
http␍Content-Encoding:br
powershell("$l=[Net.Sockets.TcpListener]::new('::1',8))|%% A*et|%% S*le '%~f0'$l.Start()(saps http:[::1]:8)3

<Brotli encoded data here, a CR and a NUL first>
```

PowerShell gets this:

```
($l=[Net.Sockets.TcpListener]::new('::1',8))|% A*et|% S*le 'C:\path\intro.cmd'$l.Start()(saps http:[::1]:8)3
```

It reads as if the listener accepted a connection before it was started. PowerShell works out every argument of a pipeline before it runs the pipeline, so the order is:

1. `($l=...)`, the pipeline's input: the listener is made.
2. `$l.Start()`, an argument: it listens.
3. `(saps http:[::1]:8)`, the next argument: the browser opens.
4. The pipeline runs: `AcceptSocket` waits for the browser, and `SendFile` sends the file.

Neither call returns anything, so each is a null argument, and null is what `SendFile` needs for the two buffers it could send before and after the file. The calls take the place of `$a $a ` (two unset variables) and need no statements of their own.

| Piece | Read by | What it does |
|---|---|---|
| `http` | browser | The status line. |
| `␍` | browser | Ends the status line. cmd drops it. |
| `Content-Encoding:br` | browser | The one header. No space is needed after the colon. With `http` in front, a command to cmd that can't exist. |
| `powershell` | cmd | Starts Windows PowerShell. The rest of the line is its default parameter, the code to run. |
| `(` | PowerShell | cmd ends the program name at `(`, so no space is needed before the quote. |
| `"` | cmd | Protects the `\|`s, and spaces and `&` in the file's path. Never closed: cmd and PowerShell take the end of the line for its end. |
| `$l=[Net.Sockets.TcpListener]::new('::1',8))` | PowerShell | A listener on `[::1]:8`, kept in `$l`. PowerShell converts the string to an `IPAddress`. A raw socket needs no admin rights and no URL reservation, so any port works. Port 8 is one digit, unassigned, and on neither Chrome's nor Firefox's list of blocked ports. Listening on loopback only, it raises no firewall prompt. |
| `\|%% A*et` | cmd, then PowerShell | `%%` is a `%` in a batch file. `% name` is `ForEach-Object -MemberName`, which calls the method of that name on what comes down the pipe, and takes wildcards as long as one member matches. `A*et` is `AcceptSocket`: waits for the browser's connection and passes its socket on. |
| `\|%% S*le ` | PowerShell | `SendFile(fileName, preBuffer, postBuffer, flags)`, Windows' TransmitFile: the system reads the file and sends it, so PowerShell never loads its bytes. |
| `'%~f0'` | cmd, then PowerShell | cmd first replaces `%~f0` with the `.cmd`'s full path. The single quotes make it a PowerShell string, spaces and all. |
| `$l.Start()` | PowerShell | `preBuffer`, what to send before the file: null, nothing. Starts the listener [on the way](#the-command-line). An argument may be a method call on a variable, without parentheses around it. The closing `'` ends the path, so no space is needed in front. (With commas, all four would be one array, one argument.) |
| `(saps http:[::1]:8)` | PowerShell | `postBuffer`, what to send after the file: null as well. Opens the URL in the default browser. Browsers' URL parsers add the missing `//` after a special scheme such as `http:`. |
| `3` | PowerShell | `TransmitFileOptions`: `Disconnect` (1) and `ReuseSocket` (2). After the file, a FIN, the clean end of the response; without it Windows resets the connection when PowerShell exits, and the browser's load fails. With `ReuseSocket`, `SendFile` returns only when the browser has closed its side as well, so PowerShell can't exit too early. |
| (empty line) | browser | Ends the headers. |

### When the page doesn't fit

All ten examples get the 135 bytes. A page doesn't fit when the `.cmd` would be over 8191 bytes, when it is within 512 bytes of 64 KB before compression, or in the unlikely case that no stream without a line break pair is found. Its header then has an `&exit`:

| Header | When | `tcp` | `tcp_firefox` | `http` |
|---|---|---|---|---|
| the usual | at most 8191 bytes, no pair | 135 | 142 | 191 |
| with `&exit` | always | 142 | 149 | [201](#any-page-of-any-size) |

The 64 KB condition is that of the TCP headers alone. `tcp`'s 142 bytes, for any page of any size:

```
%http%powershell("$l=[Net.Sockets.TcpListener]::new('::1',8))|%% A*et|%% S*le '%~f0'$l.Start()(saps http:[::1]:8)3"&exit
Content-Encoding:br

<Brotli encoded data here>
```

Line 1 is cmd's command and the browser's status line at once. cmd replaces `%name%` with the variable `name`, and with nothing when no such variable is set, so it sees no `http`. `&exit` ends cmd before line 2. It also closes a prompt the intro was started from, which the shorter headers don't. The page is the plain stream.

### Firefox: `tcp_firefox`

Firefox is stricter about the status line, and the `tcp` file shows up in it as text:

- It must start with `HTTP/1.` and a digit. Anything else, `http` alone included, is an HTTP/0.9 response: no status line and no headers, so the whole file is shown as text.
- After the version it needs a space, a status code and then another space or the end of the line. With `%HTTP/1.%`, `%HTTP/1.0%` or `%HTTP/1.0 200%` + PowerShell, Firefox shows an empty page or waits forever.
- One character in front is fine (`%` and `:` were tried), and a one-digit code works: `2` is enough.
- A CR alone is no line break to it.

So the status line gets a line of its own, 142 bytes:

```
:HTTP/1.0 2
Content-Encoding:br
powershell("$l=[Net.Sockets.TcpListener]::new('::1',8))|%% A*et|%% S*le '%~f0'$l.Start()(saps http:[::1]:8)3

<Brotli encoded data here, a CR and a NUL first>
```

To cmd, a line that starts with `:` is a label, which it skips. `Content-Encoding:br` on line 2 fails like line 1 of the `tcp` file. The rest is the same as there, and so are the conditions. The header for the other pages is the one with `&exit` and `%HTTP/1.0 2 %` for `%http%`, 149 bytes: to cmd that is still one undefined variable (a variable name may hold spaces, `/` and `.`). Chromium accepts both as well.

## Comparing the methods

The TCP bootstrap gives up some of what HttpListener does, for 55 (or 48) bytes. All of them work in the browsers they target. `tcp` was tested in headless Chrome and Edge 159 and `tcp_firefox` in those and in headless Firefox 162, on Windows 11, with the browser sent to the page by the test and not by `saps`. A real double-click was tried by hand for one intro: the `tcp` file with Chrome as the default browser and the `tcp_firefox` file with Firefox.

**What works the same:**

- **Running the file again.** PowerShell closes the connection first, which leaves `[::1]:8` in TIME_WAIT for a couple of minutes. Windows still lets a new listener take the port: three runs back to back each served the whole file.
- **No admin rights, no firewall prompt.** A raw socket can use any port without admin rights. HttpListener needs a port of 1024 or more and the `[::1]` host. Both listen on loopback only.
- **The port.** Port 8 is unassigned and nothing normally holds it, whereas 9999 is sometimes in use. Either way, a busy port fails the same way.
- **The requirements.** Both need IPv6 loopback, Windows PowerShell 5 (`::new()`; every Windows 10 and 11 has it), and one request from the browser.

**Where TCP is weaker:**

1. **PowerShell never reads the request.** If it exits with the request unread or still on its way, Windows can reset the connection, and on Windows a reset discards data that has arrived and not yet been read. The browser then tries again and finds nobody listening. The headers of 156, 142 and 137 bytes before this one did lose pages that way: 6 of 105 loads in Chrome with nine browsers loading at once for the 156 bytes. The other two held PowerShell up for a moment with a command that doesn't exist, which is a delay, not a cure: a client that sends its request a second late got nothing from them. `ReuseSocket` in the flag `3` is the cure, at no cost in bytes: `SendFile` returns only when the browser has closed its side, and the same client gets the whole file from every header here. The five headers lost none of 330 loads (132 each in Chrome and Edge, 66 in Firefox, 18 at once), files over 8191 bytes included. The price: if a browser never closed the connection, PowerShell and its console window would stay open. That hasn't been seen.
2. **The first connection gets the page.** `AcceptSocket()` serves whichever connection comes first. A browser that opened a spare connection first and sent its request on another would get the page on the wrong one and wait forever. HttpListener answers only a complete request, so this can't happen there. Opening a URL from the command line hasn't triggered it in Chrome or Firefox, but nothing guarantees that. **Fix:** none that is cheap. Reading requests in a loop costs more than HttpListener's whole header.
3. **The HTTP isn't standard.** The status line is `http` or `:HTTP/1.0 2`: no version and no code, or a byte of junk in front and a one-digit code. A PowerShell command sits among the headers, there is no `Content-Length`, lines end in a bare LF (or CR), and the Brotli stream has no end. Chrome, Edge and Firefox accept all of it because they are lenient, not because HTTP allows it. If a browser gets stricter, the TCP files break and the `http` one doesn't. **Fix:** `:HTTP/1.0 200 ` is a regular status line apart from the `:`, for 3 bytes more than `tcp_firefox`.
4. **They count on [how cmd reads a file](#leaving-cmd-without-exit)**, which isn't documented and was tested on Windows 11 alone. Where cmd did it differently, it might not reach the command, or run bytes of the compressed page after serving it. `http` counts on it too. The headers with `&exit` don't, and neither does `safe`.
5. **An apostrophe in the path** (`it's`) ends the PowerShell string too early, and nothing is served. This holds for `http` too, but not for [`safe`](#the-safe-bootstrap).

| | `tcp` | `tcp_firefox` | `http` |
|---|---|---|---|
| Header | 135 B (142 B over 8191 bytes) | 142 B (149 B over 8191 bytes) | 191 B (201 B over 8191 bytes) |
| Page stream | without the empty metadata block (about 1 B less), its end left open | the same | whole, its first byte inside the header |
| Browsers | Chrome, Edge | Chrome, Edge, Firefox | any |
| HTTP | lenient browsers only | lenient browsers only | standard, from http.sys |
| Reads the request | no, but waits for the browser to close | the same | yes |
| Serves | the first connection | the first connection | the first complete request |
| Port | 8 | 8 | 9999 |
| Console | prints an error | prints an error | silent |
| Started from a prompt | returns to it (closes it with `&exit`) | returns to it (closes it with `&exit`) | returns to it (closes it with `&exit`) |

Use `http` where the compo machine's browser is unknown. Use [`safe`](#the-safe-bootstrap) where the extra bytes don't matter, or for a file that should still run in years.

## The HttpListener bootstrap

`output.server: http`. Every byte of the file is both a Windows batch file and a Brotli stream. When you double-click it:

1. cmd runs the first line, which starts PowerShell.
2. PowerShell starts a web server on `http://[::1]:9999/` and opens the default browser there.
3. The browser asks for the page. PowerShell answers with the `.cmd` file itself, byte for byte, sent with `Content-Encoding: br`.
4. The browser's Brotli decoder skips the command line, because that line sits in a Brotli *metadata block*, which decoders ignore. The decoder then inflates the page.
5. PowerShell closes the response and the connection, and exits. The NUL at the end of the line has sent cmd to the end of the file, so cmd ends too.

The header, the command line, costs 191 bytes. The rest of the file is the compressed page, with nothing in between. The page needs no length or offset, and the server needs no loop.

### The byte layout

A Brotli stream is read as bits, least significant bit first. It starts with the window size and then meta-blocks. A meta-block header that says "metadata" (MNIBBLES = 0) is followed by a length, padding to the next byte boundary and that many bytes, which the decoder skips. ([RFC 7932](https://www.rfc-editor.org/rfc/rfc7932), sections 9.1 and 9.2.)

Manchego compresses with a 64 KB window and asks the encoder to flush before the page. The flush writes an empty metadata block first, so every stream starts with the byte `0x0C`. The bootstrap replaces that byte with two bytes of its own, followed by the block body. The two bytes are the first two characters of the command line, `,` and `^`. The decoder reads them one bit at a time, starting from each byte's lowest bit:

| Read | Bits | Value | Field | Means |
|---|---|---|---|---|
| 1st | byte 0, bit 0 | 0 | WBITS | a 64 KB window |
| 2nd | byte 0, bit 1 | 0 | ISLAST | more meta-blocks follow |
| 3rd | byte 0, bits 2–3 | 1, 1 | MNIBBLES | a metadata block |
| 4th | byte 0, bit 4 | 0 | reserved | |
| 5th | byte 0, bits 5–6 | 1, 0 | MSKIPBYTES | the length takes one byte (8 bits) |
| 6th | byte 0, bit 7, then byte 1, bits 0–6 | 0, then `^` | MSKIPLEN − 1 | 2 × 94 = 188: skip 189 bytes |
| 7th | byte 1, bit 7 | 0 | padding | up to the byte boundary; why byte 1 must be ASCII |

`,` is `0x2C` and the encoder's `0x0C` differs from it only in bit 5. With MSKIPBYTES 0 the encoder's block has no length bytes and is empty. Setting bit 5 turns it into a block whose length is the next 8 bits.

So MSKIPLEN, the number of bytes the decoder skips, is 2 × byte1 + 1. With `^` (94) that is 189 bytes: bytes 2 to 190. The rest of the line and the NUL fill them exactly.

The same 191 bytes, as cmd and Brotli each see them:

```
            byte 0   byte 1            bytes 2 ... 189            byte 190      bytes 191 ...
          ┌────────┬────────┬───────────────────────────────────┬──────────┬─────────────────────┐
the file  │   ,    │   ^    │ powershell("...'%~f0'-En 3)1      │   NUL    │ the compressed page │
          └────────┴────────┴───────────────────────────────────┴──────────┴─────────────────────┘
cmd        ╰──────────────── one command line, run ────────────╯ ╰──────── never run ───────────╯
            ',' skipped, `^p` is `p`: powershell(...) serves the file

Brotli     ╰─── header ────╯ ╰────────── metadata body, skipped ─────────╯ ╰─── meta-blocks ───╯
            window 16 bits,   2 × '^' + 1 = 189 bytes                        the page
            a metadata block
```

The empty block ended on a byte boundary, so the rest of the encoder's stream (`stream[1..]`) follows the new block unchanged. The header is 2 + 2 × byte1 + 1 bytes, and the file is the header plus the stream, minus the one byte the header replaces.

Byte 0 has no other usable value. With WBITS 16 and MSKIPBYTES 1 it is `0x2C` or `0xAC`, and `0xAC` is not ASCII. MSKIPBYTES 2 or 3 gives `L` or `l`, which start no command, and means a length of at least 256. The other window sizes put a control byte (0-3 or 0-31) into the first line.

### The command line

The PowerShell script, 191 bytes (`␀` is a NUL):

```
,^powershell("$h=[Net.HttpListener]@{}).Prefixes.Add(($u='http://[::1]:9999/'));$h.Start();saps $u;($r=$h|%% G*t|%% R*e)|%% Ad* Content-Encoding br;$r.KeepAlive=0;$r|%% Cl* (gc '%~f0'-En 3)1␀<Brotli encoded data here>
```

Every piece, in order. PowerShell runs what follows `powershell`.

| Piece | Read by | What it does |
|---|---|---|
| `,` | cmd | A delimiter, so cmd skips it. It is also Brotli's byte 0. |
| `^` | cmd | The escape character: `^p` is `p`. It is the metadata block's length. |
| `powershell` | cmd | Starts Windows PowerShell. The rest of the line is its default parameter, the code to run, so it needs no `-c`. |
| `(` | PowerShell | Opens the first expression. cmd ends the program name at `(`, so no space is needed before the quote. |
| `"` | cmd | Protects the `\|`s, and spaces and `&` in the file's path. Never closed: cmd and PowerShell take the end of the line for its end. |
| `$h=[Net.HttpListener]@{}` | PowerShell | A new HttpListener, kept in `$h`. Casting an empty hashtable calls the default constructor. |
| `)` | PowerShell | An assignment in parentheses is also its value, so the listener can be used at once. |
| `.Prefixes.Add(` | PowerShell | Adds the address to listen on. |
| `($u='http://[::1]:9999/')` | PowerShell | The address, kept in `$u` for the browser. IPv6 loopback is the shortest host a non-admin HttpListener accepts; ports below 1024 need admin, and the trailing `/` is required. |
| `);` | PowerShell | Ends `Add` and the statement. |
| `$h.Start();` | PowerShell | Starts listening. |
| `saps $u;` | PowerShell | Start-Process opens the address in the default browser. |
| `($r=$h\|%% G*t\|%% R*e)` | cmd, then PowerShell | `%%` is a `%` in a batch file. `% name` is `ForEach-Object -MemberName`, which [calls the method or reads the property](#the-command-line) of that name and takes wildcards. `G*t` is `GetContext`, which waits for the browser's request, the first and only one. `R*e` is its `Response`, kept in `$r`. |
| `\|%% Ad* Content-Encoding br;` | PowerShell | `AddHeader('Content-Encoding','br')`: makes the browser decode the Brotli stream. As a command's arguments, the two need no quotes. |
| `$r.KeepAlive=0;` | PowerShell | Has the connection end after the page. [Without it](#the-end-of-the-connection) the browser may lose the page. |
| `$r\|%% Cl* ` | PowerShell | `Close(byte[], willBlock)` writes the bytes as the response body, with its length, and ends the response. |
| `(gc '%~f0'-En 3)` | cmd, then PowerShell | cmd first replaces `%~f0` with the `.cmd`'s full path, quoted so paths with spaces work; the closing quote ends the argument, so no space is needed before `-En`. Get-Content then reads the file as bytes: `3` is `Byte` in Windows PowerShell's encoding enum. Without `-Raw`, the object array converts to the `byte[]` that `Close` takes. The browser gets the whole file, header and all, and the Brotli decoder skips the header. |
| `1` | PowerShell | `willBlock` true: the write finishes before PowerShell exits. |
| `␀` | cmd | Ends the command, and [the batch file](#leaving-cmd-without-exit). |

The NUL comes before any line break. So cmd counts no bytes behind the line and goes on at the end of its read, which is the end of the file under [the first two conditions of the TCP header](#leaving-cmd-without-exit): the file is at most 8191 bytes, and the page has no CR LF or LF CR. The build [keeps such pairs out](#keeping-line-break-pairs-out) of the page here as well.

### The end of the connection

HTTP keeps a connection open for the next request. PowerShell exits with this one still open, and Windows then resets it, which discards what has arrived in the browser and not yet been read. A client that reads a third of a second late or more gets nothing then, and so may a browser on a busy machine. With `KeepAlive=0` the response says `Connection: close` and Windows ends the connection behind the page, as the `3` does for `tcp`. A client then gets the whole file 3 seconds after PowerShell has exited.

### Any page of any size

A page that doesn't fit gets 201 bytes:

```
,cd.&powershell("$h=[Net.HttpListener]@{}).Prefixes.Add(($u='http://[::1]:9999/'));$h.Start();saps $u;($r=$h|%% G*t|%% R*e)|%% Ad* Content-Encoding br;$r.KeepAlive=0;$r|%% Cl* (gc '%~f0' -En 3)1"&exit
<Brotli encoded data here>
```

The quote closes, so that cmd sees the `&`, and `exit` ends cmd before it gets to the page. It also closes a prompt the intro was started from. The line break is the metadata block's last byte. `cd.` changes to the current folder: it does nothing and prints nothing, and its `c` (99) makes the block 199 bytes.

### Tested

On Windows 11 without admin rights, with `echo` in the place of `saps`: a client got the whole file from both headers, from folders with spaces, `&`, `%`, `^`, `!`, `$`, a backtick and Japanese letters in their names, started as Explorer does it and from a prompt by name with and without the extension, by a relative path and by a full one, with a request 2 seconds late, with the answer read 3 seconds late and with an unused connection opened first. Headless Chrome and Edge 159 and Firefox showed the page whole in 90 of 90 loads, up to 13 KB, with the browser sent there by the test. Not tested: a real double-click, and `saps` opening the default browser.

Nothing is served from a folder with an apostrophe or square brackets in its path. [`safe`](#the-safe-bootstrap) works there.

### Choosing the command's first letter

Byte 1 is the block length and also the first character of the command. Its value fixes the header size: 2 + 2 × byte1 + 1. The code from `powershell` on is S = 188 characters.

| Byte 1 | Header | Usable? |
|---|---|---|
| digits, uppercase letters, most symbols | ≤ 187 bytes | No: the script doesn't fit |
| `]` with `]&` | 189 bytes | If S ≤ 185, or 186 with the NUL as the page's first byte. cmd prints an error |
| **`^`**, cmd's escape character: `^p` is `p` | 191 bytes | Yes: 1 + 1 + S and the NUL fill it exactly |
| `b` with `b&` | 199 bytes | Yes, with `"&exit` and a line break, but cmd prints an error, and a `b.cmd` would start itself over and over |
| **`c`** with `cd.&` | 201 bytes | Yes, with `"&exit` and a line break, silent |

Other silent prefixes are `break&` (`b`), `if 1==1 ` (`i`), `call ` (`c`), `color&` (`c`), `endlocal&` (`e`) and any letter with `X 2>nul&`. A bare `X&` prints "'X' is not recognized". `if.==.`, `if"=="` and `if 1==1echo` fail. Every 2 characters cut from the script save 2 bytes.

## The safe bootstrap

`output.server: safe`, 332 bytes: 197 more than `tcp`. The other headers save bytes on tricks: a file that is a batch file and something else at once, HTTP that browsers only put up with, cmd's undocumented way of reading a file. A Windows or browser update may end any of them. This one is for a file that should keep working, and it uses only what Microsoft documents and what the HTTP, Brotli and MIME standards say.

```
set "f=%~f0"&powershell -nop "do{$h=[Net.HttpListener]@{};$h.Prefixes.Add(($u='http://localhost:'+(9999+$i++)+'/'));$h.Start()}until($?);start $u;$r=$h.GetContext().Response;$r.ContentType='text/html;charset=utf-8';$r.AddHeader('Content-Encoding','br');$r.KeepAlive=0;$r.Close((gc -lit $env:f -En Byte|select -Skip 332),1)"&exit/b
<Brotli encoded data here>
```

It is one batch line, ended by a CR LF, that serves the file from byte 332 on and leaves. cmd never gets to the page. The page is a complete Brotli stream, the one in `<name>.html.br`, and http.sys writes the HTTP around it. Chrome, Edge and Firefox all ask for `br` on `localhost` themselves (`Accept-Encoding`), so they get only what they asked for.

A header with only documented features takes 229 bytes. The other 103 are for machines that aren't like the one it was made on:

| Part | Bytes | Without it |
|---|---|---|
| `do{...}until($?)` and a port that counts up from 9999 | 24 | when another program has the port, the browser shows that program's page |
| `set "f=%~f0"`, `-lit $env:f` | 18 | nothing is served from a folder with an apostrophe or square brackets in its path (`it's`, `demo [2026]`) |
| `$r.ContentType='text/html;charset=utf-8'` | 41 | the browser guesses the type, and the character set of a page with letters outside ASCII |
| `$r.KeepAlive=0` | 15 | a browser that is slow to read [loses the page](#the-end-of-the-connection) when PowerShell exits |
| `-nop` | 5 | the user's PowerShell profile runs first, and may be slow or print something |

**Tested** on Windows 11 without admin rights: 90 of 90 loads whole in Chrome and Edge 159 and Firefox 162, with the browser sent there by the test. A client in the browser's place also got the page exactly from folders with apostrophes, brackets, `&`, `%`, `!`, `$` and Japanese letters in their names, started from another folder, with port 9999 taken on `0.0.0.0`, `127.0.0.1`, `::1` or `::`, from three intros started at once, with a request 2 seconds late, with the answer read 3 seconds late, and for a page of 60 KB. A console it is started from goes on afterwards. Not tested: a real double-click.

**What it still needs**: Windows PowerShell 5 that may run scripts from the command line (a locked-down company PC may not allow it), and a default browser. It answers one request, like the others, so reloading the page fails.

`output.bootstrap: cmd_safe` gives both: the entry with `output.server`'s header, and `<name>_safe.cmd` with this one.

## The ZIP bootstrap

`output.server: zip`: the `.cmd` is also a ZIP file. Windows' own `tar.exe` unpacks the page from it to a file called `.htm`, and cmd opens that in the default browser. No PowerShell, no server and no port.

```
PK00&tar x<%0&PK␃␄0000b&.htm[CRC32][packed size][size]␄␀␀␀.htm<the page, packed with PPMd>
```

- libarchive, which `tar.exe` is built on, takes `PK00` for the start of a ZIP and looks ahead for the first file's header, `PK␃␄`. cmd runs `tar` from in between, and `.htm` from the header's date field. `b` is the compression method, 98, PPMd.
- **The CRC's first byte has to be an LF**, to end cmd's line. 1 page in 256 has such a CRC, so the search ends by trying small changes to its best page until some do, and a `--no-search` build does the same to its one page. That costs a few bits (2 on `kornell_box` and `incendium`).
- **cmd also runs the file's last 5 bytes**, as it goes back to the line's end by counting up to a NUL. The build makes sure they hold none of `&|<>%` and no line break. It has a choice there: many values end the PPMd code. The file may have no line break pair and be 8191 bytes at most, for the same reason as [the TCP one](#when-the-page-doesnt-fit).
- **Any other page gets 61 bytes**: `PK00&tar x<%0&.htm&exit/b`, a line break, and then the ZIP's part. That is one over 8191 bytes, or one with so little to change that no page near it has the CRC. All ten examples get the 48 bytes, searched or not.
- The page needs no tag to be taken for HTML, as the file is called `.htm`, so a leading `<html>` is left out.

The file is 5 to 8% smaller than `tcp`'s for the examples of 1 KB or less. At 4 KB it depends on the intro: after equally long searches, three of the seven are smaller, one is the same size and three are bigger, by −184 to +63 bytes. For a final entry, try both.

What speaks against it:

- **It leaves `.htm` beside the intro.** Deleting it after a wait of 9 seconds takes 24 bytes more, and loses the page in a browser that starts slower. Unpacking to the temp folder takes 9 more.
- **It needs a folder it can write to, and a recent `tar.exe`.** `tar x<%0` works in version 3.8.9, and going by the source from 3.6.2 on. `tar xf %0` is a byte longer and works in older ones. PPMd in a ZIP needs 3.4.0. Windows 11 has a recent enough one, and a double-click opens the intro there.
- **A compo's rules may not allow unpacking to disk.**
- **It fails when started from a prompt without its extension**, like `'%~0'`.
- **It relies on undocumented behaviour**, as `tcp` does: libarchive's search for the header, and how cmd reads its file.

## What the page must look like

- **It fits the 64 KB window.** The HttpListener layout needs WBITS 16, and Manchego compresses every page with it. Manchego stops with an error on a bigger page.
- **It starts with an HTML tag the browser recognizes.** The response carries no `Content-Type` (but for `safe`), so the browser sniffs the type from the first bytes. The [MIME sniffing standard](https://mimesniff.spec.whatwg.org/#identifying-a-resource-with-an-unknown-mime-type) lists the tags that make a page HTML: `<!DOCTYPE HTML`, `<HTML`, `<HEAD`, `<SCRIPT`, `<IFRAME`, `<H1`, `<DIV`, `<FONT`, `<TABLE`, `<A`, `<STYLE`, `<TITLE`, `<B`, `<BODY`, `<BR`, `<P` and `<!--`. Each must be followed by a space or `>`, case is ignored, and leading whitespace is allowed.
- **`<html>` is a good start.** `<html>\n`, with the line break, is a word in Brotli's built-in dictionary.

## Can we make it even smaller?

### The TCP header

Every character cut is a byte saved: there is no length to round to. Each character of the header was checked against the alternatives below. The tests ran in Chromium against the header with `saps` left out, or opening a stand-in for the browser, started from a path with spaces.

- **Already in the 135 bytes**, each against the longer spelling:
  - `http`, a CR and the header as one word that cmd can't run: 1 byte less than `%http%` in front of the command and `;`, a CR and the header behind it, and it can't start a program called `http`;
  - a raw socket instead of HttpListener: no prefix URL, no response object and no `Content-Encoding` call, because the header is part of the file;
  - port 8 and `'::1'`, rather than `9999` and `[::1]`;
  - `saps http:[::1]:8`, without the `//`;
  - `|%% A*et` and `|%% S*le '%~f0'...`, rather than `.AcceptSocket()` and `.SendFile('%~f0',...)`, with the quote the `|`s need counted. The patterns are the shortest that match one member: `A*t` is also `AcceptTcpClient`, `S*e` also `SendBufferSize`. All 730,858 patterns of up to 4 characters were tried;
  - one quote, not two, and no `&exit`: a CR and a NUL as the page's first bytes end cmd;
  - an LF between the header and the command, rather than a CR and `&`: 1 byte less, for 3 bits more in the page;
  - `S*le`, which has Windows read and send the file and then end the connection, rather than reading it with `gc`, `Send` and `Shutdown`;
  - `$l.Start()` and `(saps ...)` as the two null buffers, rather than `|%% *rt;saps ...;$l` before the pipeline and `$a $a ` in it: 5 bytes less;
  - `3`, rather than `1` and a command that fails to hold PowerShell up: 2 bytes less where that command isn't the header line.
- **Shorter, at a price** (not used):
  - **`'%~0'` instead of `'%~f0'`**, 1 byte: right for a double-click and for any path, but the name as it was typed, so nothing is served when the file is started from a prompt without its extension.
  - **`"'%0'` instead of `'%~f0'`**, 1 byte, and 2 in the headers with `&exit`, whose own quote can go: the same price. A double-click puts quotes around `%0`, and the extra quote makes them close and reopen the outer one, so the path stays inside.
  - **Port 80**, 1 byte: `::new('::1',80)` and `saps http:[::1]` drop the `:8` from the URL for one more digit. It works, but port 80 is often taken (IIS, XAMPP, Docker), and then the intro doesn't start.
  - **The command at the end of the file**, 134 bytes: `http␍Content-Encoding:br`, two LFs, the page as a complete stream, then the command. The browser ignores what follows a finished Brotli stream. cmd jumps from line 1 straight to the command if the page's first NUL is exactly 107 bytes in and the page has no pair. It took 70 to 1,900 variants of a page to find one that has it, and for one page 4,852 weren't enough. A byte off either way and nothing is served, and a page of up to 2048 bytes can't have it. With an LF in front (135 bytes) the NUL may come later, but cmd then runs a line of compressed bytes. That form worked for `feenikslintu`, 20 of 20 loads in Chrome and in Edge.
  - **`S*le(ls)`**, 3 bytes: the intro must be alone in its folder.
- **A byte more, but silent**: `:http␍Content-Encoding:br`, LF, the command (136 bytes). Line 1 is a label, so cmd prints no error. Fetched whole by a raw client, not tried in a browser.
- **Work, but aren't shorter** than the 135 bytes:
  - a CR and `&` in place of the LF after `br` (136), with the page starting with a NUL alone: its bytes are 3 bits off those of the 135-byte file, so it was the header for pages with a line break pair, until the build kept those out. cmd runs the file's last byte as a command, which did no harm with any of the 256 values;
  - `%http%powershell(...)1;␍Content-Encoding:br` (137, the header before this one), and `%http␍Content-Encoding:br␍&powershell(...)3` (137);
  - `%http%powershell(...)3` with the header on line 2 (136): cmd then goes on 21 bytes before the end of the file and runs them. One intro of 9 got a stray file from a `>` in there;
  - `383` for the address and `127.1.0` in the URL (135): saves the 2 quotes, but its URL is 2 longer than `[::1]`. No address and URL together are shorter;
  - `(saps ...)$l.Start()`, the buffers swapped (135): opens the browser before PowerShell listens;
  - `$l|%% *rt` in parentheses for `$l.Start()`, or `saps` as the pipeline's last command: 1 longer each;
  - digits for the buffers, `1 1 3`: PowerShell makes a one-byte array of a digit. The byte in front, 1, is junk that Chromium skips. The byte after the file could be the stream's last one, when that is 0 to 9, which would save it in the file: never enough to make up for the header;
  - the header line inside the URL, as the user name or the path: 1 longer or more.
- **Don't work:**
  - `S*le '%~f0'` alone, without the buffers and the `Disconnect` flag: a reset (`ERR_CONNECTION_RESET`), and the load event never fires;
  - `S*le'%~f0'` and `%%A*et` without their spaces: each becomes one word;
  - `new-object -p @{Start=saps http:[::1]:8}Net.Sockets.TcpListener ::1,8`: `-Property` does call methods, and needs no `$l`, but `Start` throws on the null that `saps` gives. `-p@{` without the space is an unknown parameter;
  - `[Net.Sockets.TcpListener]('::1',8)`, `@(...)`, `-as` or a string or hashtable cast to it: no conversion exists. `].new(` instead of `]::new(`: a type has no such method;
  - `powershell"` without the `(` or a space: cmd takes the quote and the code for the program's name;
  - `powershell "$l=...|...` without the parentheses: `$l` is still null when the arguments are worked out;
  - `powers~1`, the 8.3 name: `powershell.exe` had none on the Windows 11 tried;
  - `''` or `0` for the buffer in front (PowerShell makes a one-byte array of them, a NUL sent first);
  - other numbers for the address: `::new(127,8)` is 127.0.0.0, which Windows won't bind ("The requested address is not valid in its context");
  - other hosts in the URL: `[::]` and `0` give `ERR_ADDRESS_INVALID`, `127` and `1` don't connect;
  - `saps` without the `http:`: Windows makes no web address of `[::1]:8`;
  - `::new(8)`, `::Create(8)` and `[Net.Sockets.TcpListener]8`, shorter: they listen on every interface, which brings up a firewall prompt;
  - a lone `%http` in front of the command (cmd pairs it with the next `%` and drops everything in between);
  - `%~sf0` without quotes (needs 8.3 names on the volume where the path has spaces);
  - `saps` inside `Start(...)` or the constructor (as long or longer, and it opens the browser before PowerShell listens). Chrome gives up on a closed loopback port within 80 ms, so it can't wait for the listener;
  - a NUL in the headers, `http` at offset 5 or later, or any end of the headers but LF LF and LF CR LF (Chromium rejects them);
  - anything but spaces after `br` in the header;
  - leaving out the FIN: the load event never fires, however complete the Brotli stream is;
  - `http` alone in Firefox, and `%HTTP/1.%`, `%HTTP/1.0%` or `%HTTP/1.0 200%` there.
- **A machine search** found nothing shorter without one of the prices above. It took every deletion of up to 6 characters in a row, every pair of deletions and every replacement of 2 to 4 characters by one byte in the 135 bytes, and 260,160 headers put together from the known pieces. Models of cmd and of the browser and PowerShell's own parser judged them, so it is a strong hint and no proof, and it only knows this design: TcpListener, AcceptSocket, SendFile and `saps`.
- **Other methods**, none shorter than the raw socket but for [the ZIP file](#the-zip-bootstrap):
  - Decoding the page in PowerShell: .NET Framework has no Brotli, and Deflate compresses worse.
  - Opening the file as a `file://` page that decodes itself: Chrome won't fetch a local file from `file://`, binary data inside HTML gets changed (NULs, line ends), its `DecompressionStream` has no Brotli, and the decoding JavaScript alone costs more than this header.
  - The WOFF2 and PNG bootstraps: they are for `.html` entries, and their headers are bigger.
  - Other servers: a stock Windows has no netcat-like tool, HttpListener costs 191 bytes, and TcpListener is .NET Framework's only public type that ends up listening on a socket.

### The HttpListener header

The header is [2 + 2 × byte1 + 1 bytes](#choosing-the-commands-first-letter). The next step down, 189 bytes with `]`, needs 2 characters less in the script, with the NUL as the first byte of the page. A page can start with one at no cost: a stream that says it goes on after the page's block (ISLAST 0) has the same 20 bits up to the page's data, and a length rounded up to a multiple of 32, plus 1, puts zeros in the first 8. The stream then has no end, as in the TCP files.

- **Already in the 191 bytes**, each against the longer spelling:
  - `powershell(` with the code as the default parameter, no space and one quote: saves `-c "..."` and its space;
  - `[Net.HttpListener]@{}`: shorter than `::new()`;
  - `[::1]`: shorter than `localhost` and `127.0.0.1`;
  - `saps $u`: shorter than `start` and `Start-Process`;
  - `$h|%% G*t|%% R*e`: 6 less than `$h.GetContext().Response`. `G*t` matches one member, and so do `R*e`, `Ad*` and `Cl*`;
  - `|%% Ad* Content-Encoding br` without quotes: shorter than `.Headers.Add('Content-Encoding:br')`;
  - `$r` rather than a script block, `|%%{$_|%% Ad* ...;$_|%% Cl* ...}`: 2 less;
  - `|%% Cl* (...)1`: 1 less than `.Close((...),1)`;
  - `'%~f0'-En` without a space;
  - `gc ... -En 3` without `-Raw`: shorter than `-Encoding Byte -Raw`;
  - one `GetContext()`: no loop skipping a favicon request;
  - a NUL instead of a quote, `&exit` and a line break.
- **Shorter, at a price** (not used):
  - **No `KeepAlive=0`**, 14 bytes: 177 with `,W&` in front. The connection is [reset](#the-end-of-the-connection) when PowerShell exits, and a slow browser loses the page. cmd also prints an error, and an intro called `w.cmd` would start itself over and over.
  - **`'%~0'` instead of `'%~f0'`**, 1 character: nothing is served when the file is started from a prompt without its extension.
  - **`saps($u='...')` before the address is added**, 1 character: it opens the browser before PowerShell listens there.
  - **`%~sf0`**, the 8.3 short path, without quotes: it needs 8.3 names on the volume (`fsutil 8dot3name`) whenever the path has spaces or characters PowerShell parses.
- **Don't work:**
  - `$h.Stop()` after the page, rather than `KeepAlive=0`: the connection is reset all the same;
  - `ii $u`: Invoke-Item takes its argument as a path and fails on a URL;
  - `127.1` or `0` as the host: HttpListener refuses them ("The parameter is incorrect");
  - 13, the number of `Content-Encoding` in .NET's header enums, as an index or in `Add` and `Set`: PowerShell takes it for the header name `13`;
  - `$h.Start()` or the call that adds the address as a second argument of `saps`, as the TCP header does with `SendFile`: `saps` refuses a null there.
- **Not shorter:**
  - reusing `$h.Prefixes` as the URL, rather than `$u`;
  - the URL without its `/` (HttpListener refuses it);
  - `BeginGetContext` with `$h.Start()` and `(saps $u)` as its two arguments, and `EndGetContext`;
  - `-ov r` rather than `($r=...)`: 1 longer;
  - another window size: its control byte needs a line of its own, 4 + S bytes;
  - `powershell,` and `powershell=` (PowerShell errors).

Ideas not yet tried:

- **PowerShell 7 (`pwsh`)** is 6 characters shorter than `powershell`. It isn't on a stock Windows, so a compo machine may not have it. It also has no `-En Byte` (`-AsByteStream` instead), which eats into the saving.
- **Another server object or a shorter call chain.** Any API that listens on loopback without admin rights, and sets a response header in fewer characters than HttpListener, saves 2 bytes per 2 characters.
- **The stream side.** The compressed page starts byte-aligned after the metadata block, and that costs up to 7 bits compared with the bare stream. The cmd line has to come first, so this can't be avoided while the header is a metadata block. The TCP layout has no metadata block and saves those bits.

## History

* [Felid](https://demozoo.org/graphics/342293/) by Muhmac / Speckdrumm introduced the self-serving PowerShell + Brotli `.cmd`, as far as we know. A batch line starts PowerShell, which serves the file to the browser with `Content-Encoding: br`.

* [INCENDIUM](https://github.com/Bercon/incendium) by Bercon / HBC cut that header to 324 bytes, 40 less than in Felid.

* [WOFF2 bootstrap](https://gist.github.com/lifthrasiir/1c7f9c5a421ad39c1af19a9c4f060743) by Kang Seonghoon hides an HTML `onload` bootstrap in a Brotli metadata block at the start of the stream. A Brotli decoder skips a metadata block. So if the command line *is* a metadata block, the whole file is a valid stream. This means the server can send the file as it is, and the offset, the length and the stream copy all go away.

* **Manchego** combines the self-serving PowerShell + Brotli `.cmd` and hiding the command line in a Brotli metadata block with additional optimizations to the bootstrap code to get the overhead to 201 bytes, 123 less than in INCENDIUM.

* **Manchego** drops the HTTP server: PowerShell sends the file over a raw TCP socket, so the file itself is the HTTP response. Its first line is the batch command and the status line at once. No metadata block is needed, so neither is its length rounding, nor the stream's empty metadata block: 156 bytes for Chrome and Edge (163 with Firefox) against 201, and files about 45 bytes smaller.

* **Manchego** calls the socket's methods through the pipeline, by wildcard, and has cmd stop at a NUL instead of an `exit`: 142 bytes. The command that fails at the end also keeps PowerShell from exiting before the browser has read the page, which the 156 bytes sometimes did.

* **Manchego** starts the listener and opens the browser from inside `SendFile`'s arguments, in the places of its two null buffers: 137 bytes.

* **Manchego** puts the HTTP header first, in a word cmd can't run, has cmd stop at a CR and a NUL that start the page, and lets `SendFile` itself wait for the browser: 135 bytes, and 142 with Firefox instead of 151. It no longer loses the page in a slow browser. The build keeps the CR LF and LF CR pairs out of the page that make cmd run a part of it, which the 142 and the 137 bytes didn't know about.

* **Manchego** adds a header with no tricks in it, for files that should last, 317 bytes, and later has it end its connection properly: 332 bytes.

* **Manchego** calls HttpListener's methods through the pipeline, by wildcard, and has cmd stop at a NUL: 191 bytes instead of 201. `KeepAlive=0` is among them, so a slow browser no longer loses the page.
