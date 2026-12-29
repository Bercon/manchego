//! What the report's (i) says of the .cmd's bootstrap: its command line, explained.

use super::{StatInfo, binary_text};
use crate::compress::Bootstrap;

/// The bootstrap of `cmd`, its first `header` bytes, written for `server`.
pub fn bootstrap_info(server: Bootstrap, cmd: &[u8], header: usize) -> StatInfo {
    // a TCP header's lone CR is a line break to the browser, and here
    // (the ZIP's: cmd's line, then the rest of the header as an editor shows binary)
    let line = if server == Bootstrap::Zip {
        let end = cmd.iter().position(|&b| b == b'\n').unwrap_or(header);
        let shown = |b: &[u8]| binary_text(b);
        let words: Vec<String> = cmd[..end].split(|&b| b == b' ').map(shown).collect();
        format!("{}\n{}", words.join(" "), shown(&cmd[(end + 1).min(header)..header]))
    } else {
        String::from_utf8_lossy(&cmd[..header]).trim_end_matches('\0').trim_end().replace('\r', "\n")
    };
    let text = match server {
        Bootstrap::Http => format!(
            "The .cmd's first line, run by cmd when the file is opened. The whole file is one Brotli stream.\n\
             - A Brotli stream may start with a metadata block that decoders skip: this line is one.\n\
             - Its first character is `,`, which cmd ignores. The second, `{0}`, is the block's length, the other {1} bytes. {3}.\n\
             - PowerShell listens on http://[::1]:9999/, opens the browser there and answers with this very file, sent with Content-Encoding: br. `|% G*t`, `|% R*e`, `|% Ad*` and `|% Cl*` call GetContext, take its Response and call AddHeader and Close (`%%` is a `%` in a batch file). `KeepAlive=0` ends the connection after the page: otherwise Windows would reset it when PowerShell exits.\n\
             - {2}\n\
             - The browser's Brotli decoder skips the metadata block and inflates the page.",
            char::from(cmd[1]),
            header - 2,
            if line.contains("&exit") {
                "`&exit` ends cmd before the compressed page."
            } else {
                "The line ends in a NUL, and the compressed page has no CR LF or LF CR, which ends cmd there: no `exit` is needed."
            },
            if cmd[1] == b'^' { "To cmd it is the escape character, and `^p` is `p`" } else { "`cd.` does nothing" },
        ),
        Bootstrap::Safe => format!(
            "The .cmd's one line of text, run by cmd when the file is opened. Nothing in it relies on undocumented behaviour.\n\
             - `set` hands the file's path to PowerShell in an environment variable, where no character of it needs quoting. `-nop` skips the user's PowerShell profile.\n\
             - PowerShell's HttpListener listens on http://localhost:9999/, or the next free port, and opens the default browser there.\n\
             - It answers the browser's request with this file without its first {header} bytes: the compressed page, sent as text/html with Content-Encoding: br.\n\
             - `exit/b` ends the batch file before the compressed page, and returns to the console it was started from.\n\
             - `output.server: tcp` takes 135 bytes instead of {header}."
        ),
        Bootstrap::Zip => format!(
            "The .cmd is a ZIP file as well, and cmd runs its first line when it is opened.\n\
             - `PK00` makes tar.exe look for a ZIP in it, and is no command: cmd prints an error and goes on.\n\
             - Windows' own `tar x` unpacks the one file in this very file, the page packed with PPMd, to `.htm` beside it.\n\
             - `PK` and the bytes after it are the ZIP's header of that file. `b` in it is the compression method, 98: PPMd.\n\
             - `.htm` opens the page in the default browser.\n\
             - {}",
            if header == crate::zip::HEADER {
                "cmd's line ends in the page's CRC, whose first byte is a line break: the build looked for a page that has such a CRC."
            } else {
                "`exit/b` and a line break end cmd's part before the ZIP's, for a page whose CRC doesn't do it: 13 bytes more."
            }
        ),
        tcp => {
            let exits = line.contains("&exit");
            let first = line.split("powershell").next().unwrap_or("");
            let lines = if exits {
                format!(
                    "cmd runs the first line. `{first}` is an undefined variable to cmd, which expands it to nothing; the browser reads the line as the HTTP status line, and the next one, `Content-Encoding:br`, as the response's one header."
                )
            } else if let Some((label, _)) = first.split_once('\n').filter(|(l, _)| l.starts_with(':')) {
                format!(
                    "`{label}` is the HTTP status line to the browser and a label to cmd, which skips it. `Content-Encoding:br` is the response's one header, and to cmd a command that can't exist: it prints an error and goes on."
                )
            } else {
                "`http` is the HTTP status line to the browser and `Content-Encoding:br` the response's one header. The line break between them is a lone CR, which cmd drops: `httpContent-Encoding:br` is a command that can't exist, so cmd prints an error and goes on.".to_string()
            };
            let end = if exits {
                "`&exit` ends cmd before the second line."
            } else {
                "The compressed page has a NUL near its start and no CR LF or LF CR further on, which ends cmd there: no `exit` is needed."
            };
            let browsers =
                if tcp == Bootstrap::Tcp { "\n- Chrome and Edge only: `output.server: tcp_firefox` works in Firefox too." } else { "" };
            format!(
                "The .cmd's first lines: the file is an HTTP response as well as a batch file.\n\
                 - {lines}\n\
                 - PowerShell listens on [::1]:8 with a raw TCP socket, opens the browser there and sends this very file, then ends the connection and waits for the browser to do the same (the `3`). `|% A*et` and `|% S*le` call AcceptSocket and SendFile (`%%` is a `%` in a batch file).\n\
                 - An empty line ends the headers.\n\
                 - {end}\n\
                 - The browser's Brotli decoder inflates the rest: the stream without its leading empty metadata block.{browsers}"
            )
        }
    };
    StatInfo {
        title: format!("The bootstrap: {header} B"),
        text,
        code: line,
        // a few lines of what follows: the compressed page, to the end of the file
        tail: binary_text(&cmd[header..(header + 180).min(cmd.len())]),
    }
}
