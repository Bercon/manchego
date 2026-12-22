# The bootstrap

The intro Manchego writes is one `.cmd` file. Double-clicked, it starts PowerShell, which serves that very file to the browser as a Brotli-compressed page. `output.server` picks how:

| `output.server` | Header | Browsers | How |
|---|---|---|---|
| **`tcp`** (default) | 137 bytes (144 when the `.cmd` is over 8191) | Chrome, Edge | The file is an HTTP response. Its first line is both cmd's command and the HTTP status line. PowerShell sends it over a raw TCP socket. |
| `tcp_firefox` | 151 bytes | Chrome, Edge, Firefox | The same, with a status line that Firefox also accepts. |
| `http` | 201 bytes | any | The file is a Brotli stream. The command hides in its leading metadata block. PowerShell's HttpListener serves it. |

Compos usually run intros in Chrome or Edge: they are faster and support WebGPU better. So the default is the smallest header that works there. The TCP files also carry the Brotli stream without its empty metadata block, so they come out 64 bytes smaller than `http` (50 for `tcp_firefox`), give or take a byte. The search's sizes are those of the `.cmd` `output.server` picks. `<name>_safe.cmd` (`output.bootstrap: cmd_safe`) always uses the HttpListener header.

- [The TCP bootstrap](#the-tcp-bootstrap)
- [Comparing the methods](#comparing-the-methods)
- [The HttpListener bootstrap](#the-httplistener-bootstrap)
- [What the page must look like](#what-the-page-must-look-like)
- [Can we make it even smaller?](#can-we-make-it-even-smaller)
- [History](#history)

## The TCP bootstrap

When you double-click the file:

1. cmd reads the first line and runs it. The line starts PowerShell.
2. PowerShell listens on port 8 of the IPv6 loopback (`::1`) with a raw TCP socket and opens the default browser at `http:[::1]:8`.
3. The browser connects and sends its request. PowerShell has Windows send the `.cmd` file back, byte for byte, without reading the request, and then close its side of the connection.
4. The browser reads the file as an HTTP/1.0 response. The first line is the status line, the second the one header, `Content-Encoding:br`, and the empty line after it ends the headers. The body runs to the end of the connection, so it needs no `Content-Length`. The body is the Brotli stream, which the browser inflates.
5. PowerShell looks for a command called `Content-Encoding:br`, finds none and exits. That moment keeps the connection open while the browser reads.
6. cmd goes on at the file's last byte, which is no command, and exits.

### The layout

The 137 bytes in front of the page, as **cmd** and the **browser** each see them (CR is `\r`, LF is `\n`):

```
          line 1 (115 bytes and a CR)                 line 2 (19 and an LF)      LF   the rest
        ┌────────┬─────────────────────────────┬────┬─────────────────────┬────┬────┬─────────────────────────────┐
the file│ %http% │ powershell("... S*le ... 1; │ CR │ Content-Encoding:br │ LF │ LF │ NUL, the rest of the stream │
        └────────┴─────────────────────────────┴────┴─────────────────────┴────┴────┴─────────────────────────────┘
cmd      ╰─none─╯ ╰───── serves the file ─────╯ ╰──╯ ╰ a failing command ╯ ╰──╯ ╰── only the last byte is read ──╯
browser  ╰── the status line: HTTP/1.0 200 ───╯ ╰──╯ ╰──── the header ───╯ ╰─ end ─╯ ╰─────── the body, br ──────╯
```

- **`%http%` is cmd's and the browser's at once.** cmd replaces `%name%` with the variable `name`, and with nothing when no such variable is set. Chromium takes a response line as a status line when `http` (any case) starts within its first 4 bytes. A status line with no readable version or code is HTTP/1.0 200.
- **The command has to be line 1.** The Brotli stream holds NUL bytes. In a file with NULs, cmd reliably runs only the first line (see below). So the status line can't be a line of its own: it is the command line.
- **The CR is a line break to Chromium only.** cmd drops every CR, so its first line runs on through `Content-Encoding:br`. Chromium splits headers at a CR or an LF. Only the end of the headers must be two LFs.
- **Bare line breaks.** HTTP says CRLF; browsers accept a CR or an LF alone (Firefox only the LF).
- **The body is the stream without its empty metadata block.** The encoder's stream starts with an empty metadata block (byte `0x0C`), which the HttpListener layout needs and this one doesn't. Left out, the rest moves 7 bits down after the window bit, which saves the last byte about 7 times in 8 (the build decodes it to check). `output.bootstrap: none` writes that stream as `<name>.html.br`.

### Leaving cmd without `exit`

cmd must not run the compressed page. The usual way is `&exit`, 5 bytes, or 6 with the quote that has to close first. A NUL does it for less.

cmd reads a batch file up to 8191 bytes at a time. After running a line it goes back to the start of the next one. It finds that place by counting what follows the line, and the count stops at the first NUL:

```
next line = end of what cmd read − bytes from the line break to the first NUL
```

With the first NUL one byte after line 1 (the headers' last LF is in between), the next line starts 1 byte before the end of the file. cmd reads that byte, runs it as a command, prints that it isn't one, and reaches the end of the file. All 256 byte values were tried in code pages 437, 932, 1252 and 65001: none left a file behind or kept cmd waiting.

This has two conditions:

- **The file is at most 8191 bytes.** In a bigger one, the end of what cmd read is in the middle of the page, and cmd runs compressed bytes. A `>` among them creates a file, as it did in a test. The build uses the [144-byte header](#over-8191-bytes) there.
- **The body's first byte is a NUL**, at no cost in size. The plain stream starts with these bits:

  | Bits | Plain stream | In the `.cmd` |
  |---|---|---|
  | 0 | WBITS 0 (a 64 KB window) | the same |
  | 1 | ISLAST 1 | ISLAST 0 |
  | 2 | ISLASTEMPTY 0 | |
  | next 2 | MNIBBLES 0 (4 nibbles) | the same |
  | next 16 | MLEN − 1, the page's length | the same, rounded up to a multiple of 16 |
  | next 1 | | ISUNCOMPRESSED 0 |

  Both take 21 bits, so what follows stays in place. The first 8 bits are now 0. The stream says the page is up to 15 bytes longer than it is and that another block follows, and then it just ends. Chromium shows what it has decoded and doesn't mind. The build decodes the result to check that it gives exactly the page, and if zeros in the last byte's padding would add to the page, it tries other bits there. A page it can't do this for (more than one meta-block, or over 65,521 bytes) gets the 144-byte header.

### The command line

`␍` is a CR; the line breaks are LFs.

```
%http%powershell("$l=[Net.Sockets.TcpListener]::new('::1',8))|%% A*et|%% S*le '%~f0'$l.Start()(saps http:[::1]:8)1;␍Content-Encoding:br

<Brotli encoded data here, a NUL first>
```

PowerShell gets this:

```
($l=[Net.Sockets.TcpListener]::new('::1',8))|% A*et|% S*le 'C:\path\intro.cmd'$l.Start()(saps http:[::1]:8)1;Content-Encoding:br
```

It reads as if the listener accepted a connection before it was started. PowerShell works out every argument of a pipeline before it runs the pipeline, so the order is:

1. `($l=...)`, the pipeline's input: the listener is made.
2. `$l.Start()`, an argument: it listens.
3. `(saps http:[::1]:8)`, the next argument: the browser opens.
4. The pipeline runs: `AcceptSocket` waits for the browser, and `SendFile` sends the file.

Neither call returns anything, so each is a null argument, and null is what `SendFile` needs for the two buffers it could send before and after the file. The calls take the place of `$a $a ` (two unset variables) and need no statements of their own.

| Piece | Read by | What it does |
|---|---|---|
| `%http%` | cmd | An undefined variable: expands to nothing. For the browser, the start of the status line. |
| `powershell` | cmd | Starts Windows PowerShell. The rest of the line is its default parameter, the code to run. |
| `(` | PowerShell | cmd ends the program name at `(`, so no space is needed before the quote. |
| `"` | cmd | Protects the `\|`s, and spaces and `&` in the file's path. Never closed: cmd and PowerShell take the end of the line for its end. |
| `$l=[Net.Sockets.TcpListener]::new('::1',8))` | PowerShell | A listener on `[::1]:8`, kept in `$l`. PowerShell converts the string to an `IPAddress`. A raw socket needs no admin rights and no URL reservation, so any port works. Port 8 is one digit, unassigned, and on neither Chrome's nor Firefox's list of blocked ports. Listening on loopback only, it raises no firewall prompt. |
| `\|%% A*et` | cmd, then PowerShell | `%%` is a `%` in a batch file. `% name` is `ForEach-Object -MemberName`, which calls the method of that name on what comes down the pipe, and takes wildcards as long as one member matches. `A*et` is `AcceptSocket`: waits for the browser's connection and passes its socket on. |
| `\|%% S*le ` | PowerShell | `SendFile(fileName, preBuffer, postBuffer, flags)`, Windows' TransmitFile: the system reads the file and sends it, so PowerShell never loads its bytes. |
| `'%~f0'` | cmd, then PowerShell | cmd first replaces `%~f0` with the `.cmd`'s full path. The single quotes make it a PowerShell string, spaces and all. |
| `$l.Start()` | PowerShell | `preBuffer`, what to send before the file: null, nothing. Starts the listener [on the way](#the-command-line). An argument may be a method call on a variable, without parentheses around it. The closing `'` ends the path, so no space is needed in front. (With commas, all four would be one array, one argument.) |
| `(saps http:[::1]:8)` | PowerShell | `postBuffer`, what to send after the file: null as well. Opens the URL in the default browser. Browsers' URL parsers add the missing `//` after a special scheme such as `http:`. |
| `1;` | PowerShell | `TransmitFileOptions.Disconnect`: after the file, a FIN, the clean end of the response. Without it Windows resets the connection when PowerShell exits, and the browser's load fails. |
| `␍` | browser | Ends the status line. cmd drops it. |
| `Content-Encoding:br` | browser, then PowerShell | The one header. No space is needed after the colon. PowerShell runs it as a command after the page is sent, and prints that it doesn't exist. |
| (empty line) | browser | Ends the headers. |

### Over 8191 bytes

A bigger `.cmd` gets 144 bytes, with `&exit` and the header on a line of its own:

```
%http%powershell("$l=[Net.Sockets.TcpListener]::new('::1',8))|%% A*et|%% S*le '%~f0'$l.Start()(saps http:[::1]:8)1;x"&exit
Content-Encoding:br

<Brotli encoded data here>
```

`;x` is there for its delay alone: a command that doesn't exist, like `Content-Encoding:br` in the other header. Without it PowerShell exits as soon as the file is sent, and the browser can lose the page ([below](#comparing-the-methods)). `&exit` ends cmd before line 2. It also closes a prompt the intro was started from, which the 137-byte header doesn't.

### Firefox: `tcp_firefox`

Firefox is stricter about the status line, and the `tcp` file shows up in it as text:

- It must start with `HTTP/1.` and a digit. Anything else, `%http%` included, is an HTTP/0.9 response: no status line and no headers, so the whole file is shown as text.
- After the version it needs a space, a status code and another space (or the end of the line). With `%HTTP/1.%`, `%HTTP/1.0%` or `%HTTP/1.0 200%` + PowerShell, Firefox shows an empty page or waits forever.
- The `%` in front is fine, and a one-digit code works: `2` is enough.
- A CR alone is no line break to it, so the 137-byte layout doesn't work: all 9 intros tried failed to load.

So `tcp_firefox` is the 144-byte header with `%HTTP/1.0 2 %` for `%http%`: 151 bytes at any size. To cmd, that is still one undefined variable (a variable name may hold spaces, `/` and `.`). Chromium accepts it as well.

## Comparing the methods

The TCP bootstrap gives up some of what HttpListener did for it, for 64 (or 50) bytes. All three work in the browsers they target. `tcp` was tested in headless Chrome and Edge 159 and `tcp_firefox` in headless Firefox 162, on Windows 11, with the browser sent to the page by the test and not by `saps`. `http` is the bootstrap Manchego shipped before.

**What works the same:**

- **Running the file again.** PowerShell closes the connection first, which leaves `[::1]:8` in TIME_WAIT for a couple of minutes. Windows still lets a new listener take the port: three runs back to back each served the whole file.
- **No admin rights, no firewall prompt.** A raw socket can use any port without admin rights. HttpListener needs a port of 1024 or more and the `[::1]` host. Both listen on loopback only.
- **The port.** Port 8 is unassigned and nothing normally holds it, whereas 9999 is sometimes in use. Either way, a busy port fails the same way.
- **The requirements.** Both need IPv6 loopback, Windows PowerShell 5 (`::new()`; every Windows 10 and 11 has it), and one request from the browser.

**Where TCP is weaker:**

1. **The unread request can end in a reset.** PowerShell never reads the browser's request. When it exits with the request still unread, Windows can send a reset (RST) after the FIN, and on Windows a reset discards data that has arrived and not yet been read. The browser then tries again and finds nobody listening. This did happen: the earlier 156-byte header, which exits right after sending, lost 6 of 105 page loads in Chrome with nine browsers loading at once, and none of 45 with three. The command that doesn't exist at the end of today's headers keeps PowerShell and its socket around for some 60 to 450 ms more, and then none of 105 loads failed, for the 142-byte header of the time, its 149-byte one, and Firefox's alike. Today's 137-byte header lost none of 242 (134 in Chrome, 108 in Edge, 6 to 18 at once on a machine busy with other work), and Firefox's 151 bytes none of 30. It is a delay, not a cure: a machine slower than that can still lose the page. On the same busy machine the earlier 149-byte header lost 2 of 79, and 4 of 223 loads of the 144-byte one timed out, all 4 in one run, for a reason that wasn't found. HttpListener reads the request, so it can't happen there. **Fix:** read the request before sending. Nothing is left unread, so there is no reset, for about 26 bytes more. It assumes the request arrives in one piece, as it does on loopback.
2. **The first connection gets the page.** `AcceptSocket()` serves whichever connection comes first. A browser that opened a spare connection first and sent its request on another would get the page on the wrong one and wait forever. HttpListener answers only a complete request, so this can't happen there. Opening a URL from the command line hasn't triggered it in Chrome or Firefox, but nothing guarantees that. **Fix:** none that is cheap. Reading requests in a loop costs more than HttpListener's whole header.
3. **The HTTP isn't standard.** It is `%http%…` or `%HTTP/1.0 2 %…`: a byte of junk before `HTTP`, no version or a one-digit status, then a PowerShell command as the reason phrase. There is no `Content-Length`, lines end in a bare LF (or CR), and `tcp`'s Brotli stream has no end. Chrome, Edge and Firefox accept all of it because they are lenient, not because HTTP allows it. If a browser gets stricter, the TCP files break and the `http` one doesn't. **Fix:** `%HTTP/1.0 200 %` is a regular status line apart from the `%`, for 2 bytes more than `tcp_firefox`. The `%` itself can't go: cmd needs it.
4. **`tcp` counts on how cmd reads a file with NULs**, which isn't documented and was tested on Windows 11 alone. Where cmd did it differently, it would run bytes of the compressed page after serving it. `tcp_firefox` ends in `&exit` and doesn't depend on it.
5. **An apostrophe in the path** (`it's`) ends the PowerShell string too early, and nothing is served. This holds for `http` too.

| | `tcp` | `tcp_firefox` | `http` |
|---|---|---|---|
| Header | 137 B (144 B over 8191) | 151 B | 201 B |
| Page stream | without the empty metadata block (about 1 B less), its end left open | without the empty metadata block | whole, its first byte inside the header |
| Browsers | Chrome, Edge | Chrome, Edge, Firefox | any |
| HTTP | lenient browsers only | lenient browsers only | standard, from http.sys |
| Reads the request | no (a reset is possible) | no | yes |
| Serves | the first connection | the first connection | the first complete request |
| Port | 8 | 8 | 9999 |
| Started from a prompt | returns to it (closes it over 8191) | closes it | closes it |

Use `http` where the compo machine's browser is unknown, or where the extra bytes don't matter.

## The HttpListener bootstrap

`output.server: http`, Manchego's bootstrap before the TCP one. Every byte of the file is both a Windows batch file and a Brotli stream. When you double-click it:

1. cmd reads the first line and runs it. The line starts PowerShell.
2. PowerShell starts a web server on `http://[::1]:9999/` and opens the default browser there.
3. The browser asks for the page. PowerShell answers with the `.cmd` file itself, byte for byte, sent with `Content-Encoding: br`.
4. The browser's Brotli decoder skips the command line, because that line sits in a Brotli *metadata block*, which decoders ignore. The decoder then inflates the page.
5. PowerShell closes the response and exits, and cmd exits after it.

The header, the command line, costs 201 bytes. The rest of the file is the compressed page, with nothing in between. The page needs no length or offset, and the server needs no loop.

### The byte layout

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

### The command line

The PowerShell script, 201 bytes:

```
,cd.&powershell($h=[Net.HttpListener]@{}).Prefixes.Add(($u='http://[::1]:9999/'));$h.Start();saps $u;($r=$h.GetContext().Response).Headers.Add('Content-Encoding:br');$r.Close((gc '%~f0' -En 3),1)&exit
<Brotli encoded data here>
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

### Choosing the command's first letter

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

- **It fits the 64 KB window.** The HttpListener layout needs WBITS 16, and Manchego compresses every page with it. Manchego stops with an error on a bigger page.
- **It starts with an HTML tag the browser recognizes.** The response carries no `Content-Type`, so the browser sniffs the type from the first bytes. The [MIME sniffing standard](https://mimesniff.spec.whatwg.org/#identifying-a-resource-with-an-unknown-mime-type) lists the tags that make a page HTML: `<!DOCTYPE HTML`, `<HTML`, `<HEAD`, `<SCRIPT`, `<IFRAME`, `<H1`, `<DIV`, `<FONT`, `<TABLE`, `<A`, `<STYLE`, `<TITLE`, `<B`, `<BODY`, `<BR`, `<P` and `<!--`. Each must be followed by a space or `>`, case is ignored, and leading whitespace is allowed.
- **`<html>` is a good start.** `<html>\n`, with the line break, is a word in Brotli's built-in dictionary.

## Can we make it even smaller?

### The TCP header

Every character cut is a byte saved: there is no length to round to. Each character of the header was checked against the alternatives below. The tests ran in Chromium against the header with `saps` left out, or opening a stand-in for the browser, started from a path with spaces.

- **Already in the 137 bytes**, each against the longer spelling:
  - `%http%`: 6 bytes, the shortest junk that cmd drops silently and that Chromium reads as a status line;
  - a raw socket instead of HttpListener: no prefix URL, no response object and no `Content-Encoding` call, because the header is part of the file;
  - port 8 and `'::1'`, rather than `9999` and `[::1]`;
  - `saps http:[::1]:8`, without the `//`;
  - `|%% A*et` and `|%% S*le '%~f0'...`, rather than `.AcceptSocket()` and `.SendFile('%~f0',...)`, with the quote the `|`s need counted. The patterns are the shortest that match one member: `A*t` is also `AcceptTcpClient`, `S*e` also `SendBufferSize`;
  - one quote, not two, and no `&exit`: a NUL as the body's first byte ends cmd, and the CR puts that NUL one byte after line 1;
  - `S*le`, which has Windows read and send the file and then end the connection, rather than reading it with `gc`, `Send` and `Shutdown`;
  - `$l.Start()` and `(saps ...)` as the two null buffers, rather than `|%% *rt;saps ...;$l` before the pipeline and `$a $a ` in it: 5 bytes less;
  - not reading the request (see [above](#comparing-the-methods)).
- **Shorter, at a price** (not used):
  - **Port 80**, 1 byte: `::new('::1',80)` and `saps http:[::1]` drop the `:8` from the URL for one more digit. It works, but port 80 is often taken (IIS, XAMPP, Docker), and then the intro doesn't start.
  - **`http&` instead of `%http%`**, 1 byte: Chromium reads it as the same status line. But cmd runs `http`, which prints "'http' is not recognized" in the console, or runs HTTPie's `http` where that is installed.
  - **`'%0'` instead of `'%~f0'`**, 2 bytes: wrong when the file is started from a prompt without its extension, and in a path with two spaces in a row.
  - **`'%~0'` instead of `'%~f0'`**, 1 byte: right for a double-click and for any path, but the name as it was typed, so nothing is served when the file is started from a prompt without its extension.
  - **`"&exit` without `;x`**, 2 bytes less than the header with it: 7 of 105 page loads failed.
- **Work, but are longer** than the 137 bytes:
  - `$l|%% *rt` in parentheses for `$l.Start()` (138);
  - `saps` as the pipeline's last command, `...$l.Start()1 1|saps http:[::1]:8;` (138): a command's start-up runs before the pipeline's first object, so the browser opens in time;
  - digits for the buffers, `1 1 1` (140 with `*rt` and `saps` as statements): PowerShell makes a one-byte array of a digit. The byte in front, 1, is junk that Chromium skips. The byte after the file could be the stream's last one, when that is 0 to 9, which would save it in the file: never enough to make up for the header.
- **Don't work:**
  - the `Content-Encoding` header on line 2 behind the 137-byte layout, without the CR and the `;` (136 bytes): cmd then goes on 21 bytes before the end of the file and runs them. One intro of 9 got a stray file from a `>` in there;
  - `S*le '%~f0'` alone, without the buffers and the `Disconnect` flag (135 bytes, with `Start` and `saps` as statements): a reset (`ERR_CONNECTION_RESET`), and the load event never fires;
  - `S*le'%~f0'` and `%%A*et` without their spaces: each becomes one word;
  - `1␍Content-Encoding:br` without the `;`: one word, which is no `TransmitFileOptions`;
  - `new-object -p @{Start=saps http:[::1]:8}Net.Sockets.TcpListener ::1,8` (138 bytes with digits for the buffers): `-Property` does call methods, and needs no `$l`, but `Start` throws on the null that `saps` gives. `-p@{` without the space is an unknown parameter;
  - `powershell"` without the `(` or a space: cmd takes the quote and the code for the program's name;
  - `powers~1`, the 8.3 name: `powershell.exe` had none on the Windows 11 tried;
  - `''` or `0` for the buffer in front (PowerShell makes a one-byte array of them, a NUL sent first);
  - a number for the address: `::new(127,8)` is 127.0.0.0, which Windows won't bind ("The requested address is not valid in its context"). 127.1.0.0 (`383`) binds and saves the 2 quotes, but its URL, `127.1.0`, is 2 longer than `[::1]`;
  - `::new(8)`, `::Create(8)` and `[Net.Sockets.TcpListener]8`, shorter: they listen on every interface, which brings up a firewall prompt;
  - `new-object Net.Sockets.TcpListener ::1,8`: a byte longer;
  - a lone `%http` (cmd pairs it with the next `%` and drops everything in between);
  - `%~sf0` without quotes (needs 8.3 names on the volume where the path has spaces);
  - `saps` inside `Start(...)` or the constructor (as long or longer, and it opens the browser before PowerShell listens);
  - a NUL in the headers (Chromium rejects them);
  - the status line on a line of its own, or a line `&` (a syntax error, which would end cmd) in place of `&exit`: cmd can't reliably reach line 2 in a file with NULs;
  - `%http%` in Firefox, and `%HTTP/1.%`, `%HTTP/1.0%` or `%HTTP/1.0 200%` there.
- **Other methods**, none shorter than the raw socket:
  - Decoding the page in PowerShell: .NET Framework has no Brotli, and Deflate compresses worse.
  - Opening the file as a `file://` page that decodes itself: Chrome won't fetch a local file from `file://`, binary data inside HTML gets changed (NULs, line ends), and the decoding JavaScript alone costs more than this header.
  - The WOFF2 and PNG bootstraps: they are for `.html` entries, and their headers are bigger.
  - Other servers: a stock Windows has no netcat-like tool, and HttpListener costs 201 bytes.

### The HttpListener header

The header is 2 + 2 × byte1 + 1 bytes, and byte 1 has to start a silent command. At 201 bytes the 195-character script fills `cd.&`'s block exactly. The next step down needs a letter below `c`:

- **`break&` (199 bytes):** needs the script cut by 4 characters, to 191.
- **`X 2>nul&` with `b` (199 bytes):** needs it cut to 189.
- **Further down:** every 2 characters cut from the script save 2 bytes, as long as a silent prefix exists for the letter.

Cuts tested:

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

- **Wildcard method names**, as in the TCP header: `$h|%% *rt` for `$h.Start()`, `$h|%% G*xt|%% R*e` for `$h.GetContext().Response`. With the quotes the `|`s need, that is about 6 characters less, enough for `break&` and 199 bytes.
- **PowerShell 7 (`pwsh`)** is 6 characters shorter than `powershell`. It isn't on a stock Windows, so a compo machine may not have it. It also has no `-En Byte` (`-AsByteStream` instead), which eats into the saving.
- **Another server object or a shorter call chain.** Any API that listens on loopback without admin rights, and sets a response header in fewer characters than HttpListener, saves 2 bytes per 2 characters.
- **The stream side.** The compressed page starts byte-aligned after the metadata block, and that costs up to 7 bits compared with the bare stream. The cmd line has to come first, so this can't be avoided while the header is a metadata block. The TCP layout has no metadata block and saves those bits.

A NUL can go into the HttpListener layout's command line itself, which the TCP one can't have (it is a status line). After a NUL in a line, cmd appends whatever sits at file offset 8191 to the line, which is nothing in a file under 8191 bytes. So a NUL can stand in for `&exit` and the line break, 5 bytes. With it, `,break&` gives 199 bytes at once, and `,^powershell` (the caret is cmd's escape character; `^` is 94) gives 191 if 2 more characters can be cut from the script.

## History

* [Felid](https://demozoo.org/graphics/342293/) by Muhmac / Speckdrumm introduced the self-serving PowerShell + Brotli `.cmd`, as far as we know. A batch line starts PowerShell, which serves the file to the browser with `Content-Encoding: br`.

* [INCENDIUM](https://github.com/Bercon/incendium) by Bercon / HBC cut that header to 324 bytes, 40 less than in Felid.

* [WOFF2 bootstrap](https://gist.github.com/lifthrasiir/1c7f9c5a421ad39c1af19a9c4f060743) by Kang Seonghoon hides an HTML `onload` bootstrap in a Brotli metadata block at the start of the stream. A Brotli decoder skips a metadata block. So if the command line *is* a metadata block, the whole file is a valid stream. This means server can send the file as it is, and the offset, the length and the stream copy all go away.

* **Manchego** combines the self-serving PowerShell + Brotli `.cmd` and hiding the command line code into brotli metadata block with additional optimizations to bootrap code to get the overhead to 201 bytes, 123 less than in INCENDIUM.

* **Manchego** drops the HTTP server: PowerShell sends the file over a raw TCP socket, so the file itself is the HTTP response. Its first line is the batch command and the status line at once. No metadata block is needed, so neither is its length rounding, nor the stream's empty metadata block: 156 bytes for Chrome and Edge (163 with Firefox) against 201, and files about 45 bytes smaller.

* **Manchego** calls the socket's methods through the pipeline, by wildcard, and has cmd stop at a NUL instead of an `exit`: 142 bytes. The command that fails at the end also keeps PowerShell from exiting before the browser has read the page, which the 156 bytes sometimes did.

* **Manchego** starts the listener and opens the browser from inside `SendFile`'s arguments, in the places of its two null buffers: 137 bytes.
