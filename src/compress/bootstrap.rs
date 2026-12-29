//! The `.cmd`s a Brotli stream is served from, and what they need done to the stream. How each header
//! works, piece by piece, how cmd reads the file and what was tried: docs/BOOTSTRAP.md.

use super::stream_bits;
use crate::glsl::parse::Result;
use crate::recode;
use std::io::Write;

/// The command line `<name>_launch.cmd` is made of (launcher).
const LAUNCH: &str = "powershell($h=[Net.HttpListener]@{}).Prefixes.Add(($u='http://[::1]:9999/'));\
$h.Start();saps $u;($r=$h.GetContext().Response).Headers.Add('Content-Encoding:br');\
$r.KeepAlive=0;$r.Close((gc '%~f0' -En 3),1)&exit/b";

/// The HttpListener bootstrap's header, for a `.cmd` cmd stops in by itself (fits). The whole file is
/// the page's Brotli stream: `,^` is the head of a metadata block, and the rest of the line its body,
/// 2 * `^` + 1 bytes. cmd skips the comma, and `^p` is `p` to it.
///
/// It has no `&exit`: the NUL ends the command, and the batch. Without KeepAlive=0 Windows resets the
/// connection when PowerShell exits, and a browser that hasn't read the page by then loses it.
const HTTP: &str = ",^powershell(\"$h=[Net.HttpListener]@{}).Prefixes.Add(($u='http://[::1]:9999/'));$h.Start();saps $u;\
($r=$h|%% G*t|%% R*e)|%% Ad* Content-Encoding br;$r.KeepAlive=0;$r|%% Cl* (gc '%~f0'-En 3)1\0";
/// HTTP for any stream at any size: `&exit` ends cmd behind the line. `cd.` does nothing, and its `c`
/// makes the block long enough (the space before -En fills it).
const HTTP_EXIT: &str = ",cd.&powershell(\"$h=[Net.HttpListener]@{}).Prefixes.Add(($u='http://[::1]:9999/'));$h.Start();saps $u;\
($r=$h|%% G*t|%% R*e)|%% Ad* Content-Encoding br;$r.KeepAlive=0;$r|%% Cl* (gc '%~f0' -En 3)1\"&exit\n";

/// The TCP bootstrap's header for Chromium (Chrome, Edge), for a `.cmd` cmd stops in by itself (fits).
/// The file is an HTTP response as it is: line 1 is a status line and a header to the browser (a CR
/// is a line break to it, and nothing to cmd), and a command that can't exist to cmd. Line 2 sends the
/// file over a raw socket.
///
/// It has no `&exit`: the body has to start with a CR and a NUL (open_stream), which end the batch.
const TCP: &str = "http\rContent-Encoding:br\npowershell(\"$l=[Net.Sockets.TcpListener]::new('::1',8))|%% A*et|\
%% S*le '%~f0'$l.Start()(saps http:[::1]:8)3\n\n";
/// TCP for any stream at any size: `&exit` ends cmd before line 2. `%http%`, an undefined variable, is
/// nothing to cmd and still a status line to Chromium.
const TCP_EXIT: &str = "%http%powershell(\"$l=[Net.Sockets.TcpListener]::new('::1',8))|%% A*et|\
%% S*le '%~f0'$l.Start()(saps http:[::1]:8)3\"&exit\nContent-Encoding:br\n\n";
/// TCP for Firefox too, which wants a version and a status code, and takes no CR for a line break. To
/// cmd line 1 is a label. It needs TCP's body.
const TCP_FIREFOX: &str = ":HTTP/1.0 2\nContent-Encoding:br\npowershell(\"$l=[Net.Sockets.TcpListener]::new('::1',8))|%% A*et|\
%% S*le '%~f0'$l.Start()(saps http:[::1]:8)3\n\n";
/// TCP_EXIT for Firefox too: `%HTTP/1.0 2 %` is still an undefined variable to cmd. The space before
/// the last `%` ends the status code.
const TCP_FIREFOX_EXIT: &str = "%HTTP/1.0 2 %powershell(\"$l=[Net.Sockets.TcpListener]::new('::1',8))|%% A*et|\
%% S*le '%~f0'$l.Start()(saps http:[::1]:8)3\"&exit\nContent-Encoding:br\n\n";

/// The header with nothing but documented behaviour in it (Bootstrap::Safe): one batch line in front
/// of a whole Brotli stream. `-Skip` has the header's own length.
const SAFE: &str = "set \"f=%~f0\"&powershell -nop \"do{$h=[Net.HttpListener]@{};\
$h.Prefixes.Add(($u='http://localhost:'+(9999+$i++)+'/'));$h.Start()}until($?);start $u;\
$r=$h.GetContext().Response;$r.ContentType='text/html;charset=utf-8';$r.AddHeader('Content-Encoding','br');\
$r.KeepAlive=0;$r.Close((gc -lit $env:f -En Byte|select -Skip 332),1)\"&exit/b\r\n";

/// The bytes of a batch file cmd reads at a time. In a bigger file, or behind a line break pair
/// (line_break_pair), it loses its place at the NUL and runs a part of the compressed page.
pub const CMD_BUFFER: usize = 8191;

/// Whether the bytes hold a CR LF or a LF CR. Any two bytes of a compressed page may be one: about 1
/// page of 4 KB in 8 has one.
pub fn line_break_pair(bytes: &[u8]) -> bool {
    bytes.windows(2).any(|w| w == b"\r\n" || w == b"\n\r")
}

/// How the `.cmd` serves itself (`output.server`). `output.bootstrap: cmd_safe` also writes
/// `<name>_safe.cmd`, which is Safe's, whatever this is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Bootstrap {
    /// TCP, Chromium only: the 135-byte header, or the 142-byte one over 8191 bytes
    #[default]
    Tcp,
    /// TCP, Chromium and Firefox: the 142-byte header, or the 149-byte one over 8191 bytes
    TcpFirefox,
    /// HttpListener, the command in the stream's metadata block, any browser: the 191-byte header, or
    /// the 201-byte one over 8191 bytes
    Http,
    /// HttpListener with SAFE in front of the stream, 332 bytes: any browser, any path, and only
    /// what is documented
    Safe,
    /// no server: a ZIP file that unpacks itself, 48 bytes, the page packed with PPMd instead of
    /// Brotli (crate::zip)
    Zip,
}

impl Bootstrap {
    pub fn parse(s: &str) -> Option<Bootstrap> {
        match s {
            "tcp" => Some(Bootstrap::Tcp),
            "tcp_firefox" => Some(Bootstrap::TcpFirefox),
            "http" => Some(Bootstrap::Http),
            "safe" => Some(Bootstrap::Safe),
            "zip" => Some(Bootstrap::Zip),
            _ => None,
        }
    }

    /// The headers: the one for a stream that stops cmd by itself (fits), and the one for any.
    fn headers(self) -> Option<(&'static str, &'static str)> {
        match self {
            Bootstrap::Safe | Bootstrap::Zip => None,
            Bootstrap::Http => Some((HTTP, HTTP_EXIT)),
            Bootstrap::Tcp => Some((TCP, TCP_EXIT)),
            Bootstrap::TcpFirefox => Some((TCP_FIREFOX, TCP_FIREFOX_EXIT)),
        }
    }

    /// The `.cmd`, and how many of its bytes are the header in front of the compressed page. Http: the
    /// header, a metadata block, in place of the stream's empty one, its first byte. TCP: the header,
    /// then the stream without that block (the browser reads the body as a bare Brotli stream). Safe:
    /// the header, then that same bare stream.
    pub fn write(self, stream: &[u8]) -> Result<(Vec<u8>, usize)> {
        let (header, body) = match self.headers() {
            _ if self == Bootstrap::Zip => return Err("a ZIP .cmd has no Brotli stream".into()),
            _ if self == Bootstrap::Http && stream.first() != Some(&0x0C) => {
                return Err("output.server http: the stream doesn't start with WBITS 16 and an empty metadata block".into());
            }
            None => (SAFE, plain_stream(stream)),
            Some((short, any)) => match self.fits(stream) {
                Some(body) => (short, body),
                None if self == Bootstrap::Http => (any, stream[1..].to_vec()),
                None => (any, plain_stream(stream)),
            },
        };
        Ok(([header.as_bytes(), &body].concat(), header.len()))
    }

    /// The `.cmd`'s bits for a stream of `stream_bits` (stream_bits): Http drops the stream's
    /// first byte for its header, TCP drops its empty metadata block's 7 bits and has 3 more where it
    /// starts with a CR and a NUL (open_stream). A written TCP file is a byte bigger than this where
    /// zeros of the page's last symbol run into that byte.
    pub fn bits(self, stream_bits: usize) -> usize {
        let Some((short, any)) = self.headers() else { return SAFE.len() * 8 + stream_bits - 7 };
        let (dropped, more) = if self == Bootstrap::Http { (8, 0) } else { (7, 3) };
        let body = stream_bits - dropped;
        if short.len() + (body + more).div_ceil(8) <= CMD_BUFFER { short.len() * 8 + body + more } else { any.len() * 8 + body }
    }

    /// For a page whose stream the short header doesn't fit, as for its line break pair: a stream
    /// of a coding near `coding` that it does, the `.cmd` as small as this stream's bits would have it
    /// (or a byte or so more, if there is none). None: the stream will do, or nothing helps. `meter`:
    /// the one that wrote it.
    pub(super) fn refit(self, stream: &[u8], page: &recode::Page, coding: &recode::Coding, meter: &mut recode::Meter) -> Option<Vec<u8>> {
        let (short, any) = self.headers()?;
        let bits = stream_bits(stream);
        let cost = self.bits(bits);
        if cost > CMD_BUFFER * 8 || self.fits(stream).is_some() {
            return None;
        }
        let size = cost.div_ceil(8);
        (size..size + any.len() - short.len()).find_map(|size| {
            let wanted = |s: &[u8]| {
                self.fits(s).is_some_and(|body| {
                    let served = if self == Bootstrap::Http { decode(s) } else { decode_open(&body) };
                    short.len() + body.len() <= size && served.is_some_and(|v| v == page.data)
                })
            };
            recode::another(page, coding, meter, (size * 8 - (cost - bits)) as u32, wanted)
        })
    }

    /// The body for the header without `&exit`, if cmd stops by itself in the file they make: it reads
    /// the file whole, and no line break pair in the page ends a read early.
    fn fits(self, stream: &[u8]) -> Option<Vec<u8>> {
        let (short, _) = self.headers()?;
        let body = match self {
            Bootstrap::Http => stream.get(1..).filter(|body| stream[0] == 0x0C && !line_break_pair(body)).map(<[u8]>::to_vec),
            _ => open_stream(stream),
        };
        body.filter(|body| short.len() + body.len() <= CMD_BUFFER)
    }
}

static BOOTSTRAP: std::sync::RwLock<Bootstrap> = std::sync::RwLock::new(Bootstrap::Tcp);

/// The process's bootstrap (main sets it from the project file): the search's sizes are its `.cmd`'s.
pub fn set_bootstrap(b: Bootstrap) {
    *BOOTSTRAP.write().unwrap() = b;
}

/// The bootstrap in use: Tcp unless set_bootstrap set another.
pub fn bootstrap_in_use() -> Bootstrap {
    *BOOTSTRAP.read().unwrap()
}

/// The stream as a plain `.br` file, for a compo that takes the compressed page with no bootstrap:
/// the empty metadata block left out. That block takes the first byte's last 7 bits (and the
/// byte boundary after it), so what follows moves 7 bits down: the WBITS bit stays, the rest
/// shifts in after it. That saves the last byte when its padding has a spare bit (7 times in 8).
/// The shift is checked by decoding; a stream it doesn't fit (a byte-aligned block further on)
/// is kept whole, metadata block and all.
pub fn plain_stream(stream: &[u8]) -> Vec<u8> {
    let Some(mut out) = shift_stream(stream) else { return stream.to_vec() };
    // the last byte holds only the input's last bit: a 0 there is padding (the decode checks it)
    if out.len() > 1 && out.last() == Some(&0) {
        out.pop();
    }
    match (decode(&out), decode(stream)) {
        (Some(a), Some(b)) if a == b && out.len() < stream.len() => out,
        _ => stream.to_vec(),
    }
}

/// The stream without its empty metadata block, the rest moved 7 bits down (plain_stream), in as
/// many bytes: the last one may be padding alone. None when it doesn't start with that block. Not
/// checked: it may not decode.
fn shift_stream(stream: &[u8]) -> Option<Vec<u8>> {
    if stream.first() != Some(&0x0C) {
        return None;
    }
    // bit k of the output is bit k + 7 of the input, but bit 0 (WBITS 16: a 0) stays
    let bits = stream.len() * 8;
    let get = |k: usize| k < bits && stream[k >> 3] >> (k & 7) & 1 == 1;
    let n = (bits - 7).div_ceil(8);
    let mut out = vec![0u8; n];
    for k in 1..bits - 7 {
        if get(k + 7) {
            out[k >> 3] |= 1 << (k & 7);
        }
    }
    Some(out)
}

/// The plain stream (plain_stream) with a CR and a NUL for its first bytes and no line break pair, 3
/// bits longer: the body the headers without `&exit` need. Only the bits up to the page's length are
/// new (the table in docs/BOOTSTRAP.md, The page's first bytes). They say that the page is longer
/// than it is, so the stream ends early, which browsers don't mind.
///
/// None when the page has more than one meta-block or its length can't round up (within 512 bytes of
/// 64 KB), when the stream wouldn't give exactly the page, or with a pair (pad_stream).
fn open_stream(stream: &[u8]) -> Option<Vec<u8>> {
    let page = decode(stream)?;
    let plain = shift_stream(stream)?;
    let head = u32::from_le_bytes([*plain.first()?, *plain.get(1)?, *plain.get(2)?, 0]);
    // from bit 0: WBITS, ISLAST, ISLASTEMPTY, MNIBBLES (2 bits), MLEN - 1 (16 bits)
    if head & 0x1F != 0b00010 || (head >> 5 & 0xFFFF) as usize + 1 != page.len() {
        return None;
    }
    let len = (head >> 5 & 0xFFFF).next_multiple_of(512);
    if len > 0xFFFF {
        return None;
    }
    // WBITS (4 bits), ISLAST 0, MNIBBLES 0 (2 bits), MLEN - 1 (16 bits), ISUNCOMPRESSED 0
    let head = 0b1101 | len << 7;
    let mut out = head.to_le_bytes()[..3].to_vec();
    // then the plain stream from its bit 21, at bit 24
    out.resize((plain.len() * 8 + 3).div_ceil(8), 0);
    for k in 21..plain.len() * 8 {
        out[(k + 3) >> 3] |= (plain[k >> 3] >> (k & 7) & 1) << ((k + 3) & 7);
    }
    // zeros at the end are padding, or bits of the page's last symbol: the decode tells
    let whole = out.len();
    while out.last() == Some(&0) {
        out.pop();
    }
    (out.len()..=whole).find_map(|n| {
        let mut out = out.clone();
        out.resize(n, 0);
        pad_stream(out, &page)
    })
}

/// A stream that ends early, with the first padding (the bits over the last byte's top 1) that gives
/// exactly the page and no line break pair: zeros, but where they would start one more symbol. None
/// when no padding does.
fn pad_stream(mut out: Vec<u8>, page: &[u8]) -> Option<Vec<u8>> {
    let end = out.len() - 1;
    if line_break_pair(&out[..end]) {
        return None;
    }
    let last = out[end];
    let free = last.leading_zeros();
    (0..1u32 << free).find_map(|pad| {
        out[end] = last | (pad << (8 - free)) as u8;
        (!line_break_pair(&out[end.saturating_sub(1)..]) && decode_open(&out).is_some_and(|v| v == page)).then(|| out.clone())
    })
}

/// What a whole stream decodes to.
pub(super) fn decode(stream: &[u8]) -> Option<Vec<u8>> {
    let mut v = Vec::new();
    brotli::BrotliDecompress(&mut &stream[..], &mut v).ok().map(|_| v)
}

/// What a browser gets of a stream that may end early: decoded as far as it goes. None where the
/// decoder finds an error, not just an early end.
fn decode_open(stream: &[u8]) -> Option<Vec<u8>> {
    // the writer keeps back what its buffer has no room for when the stream ends early, so the
    // buffer is bigger than a meta-block of 4 nibbles (64 KB)
    let mut w = brotli::DecompressorWriter::new(Vec::new(), 1 << 17);
    w.write_all(stream).ok()?;
    Some(w.into_inner().unwrap_or_else(|v| v))
}

/// `<name>_launch.cmd`, written beside a `<name>.html.br`: LAUNCH as a plain batch file that
/// serves the `.br` next to it (not itself) with Content-Encoding: br and Content-Type: text/html, so
/// the stream can be watched without a web server. Not part of the entry and not counted against the budget.
pub fn launcher(br_name: &str) -> String {
    let file = format!("%~dp0{}", br_name.replace('\'', "''"));
    let line = LAUNCH.replace("'%~f0'", &format!("'{file}'"));
    // the .cmd leaves the type to the browser's sniffing; a launcher has bytes to spare
    let line = line.replace("Headers.Add('Content-Encoding:br');", "Headers.Add('Content-Encoding:br');$r.ContentType='text/html';");
    assert!(line.contains("ContentType"), "LAUNCH sets Content-Encoding");
    assert!(line.contains(&file), "LAUNCH reads '%~f0'");
    format!(
        "@echo off
rem Serves {br_name} on http://[::1]:9999/ with Content-Encoding: br and opens the browser there.
{line}
"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compress::{Mode, compress_page, page_bytes, stream, test_pages as pages};

    #[test]
    fn launcher_serves_the_br_beside_it() {
        let l = launcher("it's.html.br");
        assert!(l.starts_with(
            "@echo off
"
        ));
        assert!(l.contains("powershell($h=[Net.HttpListener]"));
        assert!(l.contains("(gc '%~dp0it''s.html.br' -En 3)"));
        assert!(!l.contains("%~f0") && !l.contains(",f 2>nul"));
        assert!(l.contains("$r.ContentType='text/html'") && l.contains("$r.KeepAlive=0"));
        assert!(l.trim_end().ends_with("exit/b"));
    }

    /// The headers' sizes, and each bootstrap's .cmd is the size its cost says, or a byte more where
    /// the stream ends in zeros that stream_bits takes for padding: the stream behind its header,
    /// decoding to the page.
    #[test]
    fn bootstraps_are_their_costs() {
        let sizes = [(TCP, 135), (TCP_EXIT, 142), (TCP_FIREFOX, 142), (TCP_FIREFOX_EXIT, 149), (HTTP, 191), (HTTP_EXIT, 201), (SAFE, 332)];
        for (h, size) in sizes {
            assert_eq!(h.len(), size, "{h}");
        }
        for b in [Bootstrap::Tcp, Bootstrap::TcpFirefox, Bootstrap::Http, Bootstrap::Safe] {
            let mut exact = 0;
            for p in pages() {
                let s = stream(&p, Mode::Generic, 0);
                let (cmd, n) = b.write(&s).unwrap();
                let (short, open) = match b {
                    Bootstrap::Http => (HTTP.len(), false),
                    Bootstrap::Safe => (SAFE.len(), false),
                    Bootstrap::Zip => unreachable!(),
                    Bootstrap::Tcp => (TCP.len(), n != TCP_EXIT.len()),
                    Bootstrap::TcpFirefox => (TCP_FIREFOX.len(), n != TCP_FIREFOX_EXIT.len()),
                };
                let dropped = if b == Bootstrap::Http { 8 } else { 7 };
                let bits = if n == short { b.bits(stream_bits(&s)) } else { n * 8 + stream_bits(&s) - dropped };
                let over = cmd.len() - bits.div_ceil(8);
                assert!(over <= 1, "{b:?}: {over}");
                exact += (n == short && over == 0) as usize;
                // Http: the metadata block's body is the script, so the whole file is the stream
                let body = if b == Bootstrap::Http { &cmd[..] } else { &cmd[n..] };
                assert!(decode_open(body).unwrap() == p, "{b:?}");
                assert_eq!(brotli::BrotliDecompress(&mut &body[..], &mut Vec::new()).is_ok(), !open, "{b:?}: the end of the stream");
            }
            assert!(exact > 0, "{b:?}");
        }
    }

    /// The safe header is one line cmd leaves at its end, skips exactly itself, and serves the page as
    /// the plain .br file has it.
    #[test]
    fn safe_header_skips_itself() {
        assert!(SAFE.is_ascii() && SAFE.ends_with("&exit/b\r\n") && SAFE.lines().count() == 1);
        assert!(SAFE.contains(&format!("-Skip {})", SAFE.len())));
        for p in pages() {
            let s = stream(&p, Mode::Generic, 0);
            let (cmd, n) = Bootstrap::Safe.write(&s).unwrap();
            assert!(cmd[..n] == *SAFE.as_bytes() && cmd[n..] == plain_stream(&s));
        }
    }

    /// The HttpListener headers are one metadata block each, to their last byte, of a stream with a
    /// 64 KB window: what follows is where the next block starts. The block's length is in the second
    /// byte, so the command and it go together.
    #[test]
    fn http_headers_are_metadata_blocks() {
        for h in [HTTP, HTTP_EXIT] {
            let b = h.as_bytes();
            assert!(h.is_ascii() && b[0] == b',' && b.len() == 2 + 2 * b[1] as usize + 1, "{h}");
            // an empty last block behind it
            assert_eq!(decode(&[b, &[3]].concat()).unwrap(), b"");
        }
        let code = |h: &'static str, end| h[h.find("powershell").unwrap()..].strip_suffix(end).unwrap().replace("' -En", "'-En");
        assert_eq!(code(HTTP, "\0"), code(HTTP_EXIT, "\"&exit\n"));
        assert!(Bootstrap::Http.write(&[0x1B, 0]).is_err());
    }

    /// cmd's rules for a `.cmd` (docs/BOOTSTRAP.md): `&exit` ends line 1, or the file is one read and
    /// its only line break pair is the header's last LF and the body's first CR, with a NUL behind it.
    /// The HttpListener header has the NUL itself, and no line break anywhere before it.
    fn cmd_stops(cmd: &[u8], n: usize) {
        let header = std::str::from_utf8(&cmd[..n]).unwrap();
        if header == HTTP {
            assert!(cmd.len() <= CMD_BUFFER && !line_break_pair(cmd), "{}", cmd.len());
            assert_eq!(cmd.iter().position(|b| b"\0\r\n".contains(b)), Some(n - 1));
            return;
        }
        if header == HTTP_EXIT {
            return;
        }
        assert!(!header.contains('\0') && header.ends_with("\n\n"), "{header}");
        if header.lines().next().unwrap().ends_with("&exit") {
            return;
        }
        assert!(header == TCP || header == TCP_FIREFOX, "{header}");
        assert!(cmd.len() <= CMD_BUFFER, "{}", cmd.len());
        assert!(!line_break_pair(&cmd[..n]) && !line_break_pair(&cmd[n..]), "a pair");
        assert_eq!(cmd[n..n + 2], *b"\r\0");
    }

    /// The Brotli stream the browser gets of a `.cmd` with a header of n bytes: with HttpListener the
    /// whole file is.
    fn served(b: Bootstrap, cmd: &[u8], n: usize) -> &[u8] {
        if b == Bootstrap::Http { cmd } else { &cmd[n..] }
    }

    /// Every header the build writes is one cmd stops behind, whatever the page: some thousand streams
    /// of about 4 KB, of which 1 in 8 has a line break pair.
    #[test]
    fn cmd_stops_behind_every_header() {
        assert!(HTTP_EXIT.ends_with("\"&exit\n") && HTTP_EXIT.lines().count() == 1);
        let mut headers = std::collections::BTreeMap::new();
        for len in 5000..6000 {
            let page = noise(len, 23, "();function(");
            let s = stream(&page[..len], Mode::Generic, 0);
            for b in [Bootstrap::Tcp, Bootstrap::TcpFirefox, Bootstrap::Http] {
                let (cmd, n) = b.write(&s).unwrap();
                cmd_stops(&cmd, n);
                assert!(decode_open(served(b, &cmd, n)).unwrap() == page[..len], "{b:?} {len}");
                *headers.entry((b as usize, n)).or_insert(0) += 1;
            }
        }
        println!("{headers:?}");
        for (key, least) in [((0, 135), 800), ((0, 142), 50), ((1, 142), 800), ((1, 149), 50), ((2, 191), 800), ((2, 201), 50)] {
            assert!(headers.get(&key).is_some_and(|&n| n >= least), "{key:?}: {headers:?}");
        }
    }

    /// A page whose stream has a line break pair gets another as small without one: the short header
    /// for all of some 200 pages, 1 in 7 of which had a pair.
    #[test]
    fn pairs_are_avoided() {
        let pages: Vec<Vec<u8>> = pages().into_iter().filter(|p| p.len() > 6000).collect();
        let pages: Vec<Vec<u8>> =
            pages.iter().flat_map(|p| (0..30).map(move |k| [&p[..], format!("<!--{k}-->").as_bytes()].concat())).collect();
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
        let pairs = crate::search::optimizer::par_map(&pages, threads, |data| {
            let page = recode::Page::new(data);
            let coding = recode::read(&stream(data, Mode::Generic, 0), data).unwrap();
            let first = recode::Meter::best().stream(&page, &coding);
            let mut pairs = 0;
            for b in [Bootstrap::Tcp, Bootstrap::TcpFirefox, Bootstrap::Http] {
                let short = b.headers().unwrap().0;
                let had = b.fits(&first).is_none();
                let better = b.refit(&first, &page, &coding, &mut recode::Meter::best());
                assert_eq!(better.is_some(), had);
                let (cmd, n) = b.write(better.as_ref().unwrap_or(&first)).unwrap();
                cmd_stops(&cmd, n);
                assert_eq!(n, short.len());
                let size = b.bits(stream_bits(&first)).div_ceil(8);
                assert!(cmd.len() <= size + usize::from(!had), "{} for {size}", cmd.len());
                assert!(decode_open(served(b, &cmd, n)).unwrap() == *data);
                pairs += usize::from(had);
            }
            pairs
        });
        let (pairs, pages) = (pairs.iter().sum::<usize>(), pages.len());
        println!("{pairs} of {pages} pages' three files with a pair");
        assert!(pairs > 20, "{pairs}");
    }

    /// The written files of the example pages are ones cmd stops in.
    #[test]
    fn written_pages_stop_cmd() {
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
        crate::search::optimizer::par_map(&pages(), threads, |p| {
            let html = String::from_utf8(p.clone()).unwrap().replace("<html>\n", "<html>");
            for b in [Bootstrap::Tcp, Bootstrap::TcpFirefox, Bootstrap::Http] {
                let (cmd, n) = b.write(&compress_page(&html, Some(b), None, recode::Effort { chains: 2, steps: 1_000 }).unwrap()).unwrap();
                cmd_stops(&cmd, n);
                assert_eq!(n, b.headers().unwrap().0.len());
                assert!(decode_open(served(b, &cmd, n)).unwrap() == page_bytes(&html));
            }
        });
    }

    /// Random base-64 digits, about 6 bits each, with `every` such digits before each `then`.
    fn noise(len: usize, every: usize, then: &str) -> Vec<u8> {
        let mut x = 1u32;
        let mut page = b"<html><script>".to_vec();
        while page.len() < len {
            for _ in 0..every {
                x = x.wrapping_mul(1664525).wrapping_add(1013904223);
                page.push(b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"[(x >> 26) as usize]);
            }
            page.extend(then.bytes());
        }
        page
    }

    /// Over CMD_BUFFER bytes the headers are the ones with `&exit`, and the cost says so.
    #[test]
    fn big_files_exit() {
        let mut sizes = [0, 0];
        for len in (14800..=16000).step_by(30) {
            let mut page = noise(len, 23, "();function(");
            page.extend(b"();function(){}</script>");
            let s = stream(&page, Mode::Generic, 0);
            for (b, short, any) in [(Bootstrap::Tcp, TCP, TCP_EXIT), (Bootstrap::TcpFirefox, TCP_FIREFOX, TCP_FIREFOX_EXIT)] {
                let (cmd, n) = b.write(&s).unwrap();
                cmd_stops(&cmd, n);
                let bits = b.bits(stream_bits(&s));
                let big = bits != short.len() * 8 + stream_bits(&s) - 4;
                assert_eq!(big, short.len() + (stream_bits(&s) - 4).div_ceil(8) > CMD_BUFFER, "{len}");
                if big {
                    assert_eq!((n, bits), (any.len(), any.len() * 8 + stream_bits(&s) - 7), "{len}");
                }
                sizes[big as usize] += 1;
            }
            let (cmd, n) = Bootstrap::Http.write(&s).unwrap();
            cmd_stops(&cmd, n);
            let bits = Bootstrap::Http.bits(stream_bits(&s));
            let big = HTTP.len() + s.len() - 1 > CMD_BUFFER;
            assert_eq!(bits, if big { HTTP_EXIT.len() } else { HTTP.len() } * 8 + stream_bits(&s) - 8, "{len}");
            assert!(if big { n == HTTP_EXIT.len() } else { n == HTTP.len() || line_break_pair(&s[1..]) }, "{len}");
        }
        assert!(sizes[0] > 0 && sizes[1] > 0, "both headers: {sizes:?}");
    }

    /// The free bits after the page's last symbol: noise is one insert, and with zeros there the copy
    /// after it, which MLEN cuts off, would add to the page. A length MLEN can't round up from keeps
    /// the stream whole, behind the header with `&exit`, however small the file.
    #[test]
    fn open_streams_give_the_page_or_none() {
        let mut found = 0;
        for (len, digits) in (1000..1040).zip(noise(40 * 1040, 1, "").chunks(1040)) {
            let page = [b"<html><script>", &digits[14..len]].concat();
            let s = stream(&page, Mode::Generic, 0);
            let plain = shift_stream(&s).unwrap();
            let Some(open) = open_stream(&s) else { continue };
            assert!(open.starts_with(b"\r\0") && open.len() <= plain.len() + 1 && !line_break_pair(&open), "{len}");
            assert!(decode_open(&open).unwrap() == page, "{len}");
            found += 1;
        }
        assert!(found > 35, "but for line break pairs, all 40: {found}");
        let mut page = noise(65530, 1, "requestAnimationFrame(");
        page.truncate(65530);
        let s = stream(&page, Mode::Generic, 0);
        assert!(open_stream(&s).is_none());
        let (cmd, n) = Bootstrap::Tcp.write(&s).unwrap();
        assert!(n == TCP_EXIT.len() && cmd.len() < CMD_BUFFER, "{n} {}", cmd.len());
        let mut out = Vec::new();
        brotli::BrotliDecompress(&mut &cmd[n..], &mut out).unwrap();
        assert!(out == page);
    }

    /// The plain .br: decodes to the page, at most the stream's size, mostly a byte smaller.
    #[test]
    fn plain_streams_decode_to_the_page() {
        let mut smaller = 0;
        let pages = pages();
        for p in &pages {
            let s = stream(p, Mode::Generic, 0);
            let plain = plain_stream(&s);
            let mut out = Vec::new();
            brotli::BrotliDecompress(&mut &plain[..], &mut out).unwrap();
            assert!(out == *p);
            assert!(plain.len() <= s.len());
            smaller += (plain.len() < s.len()) as usize;
        }
        assert!(smaller > 0, "no page's plain stream is smaller");
    }
}
