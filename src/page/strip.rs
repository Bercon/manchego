//! The JavaScript stripper, token by token without a parser: comments and whitespace go, line
//! breaks become `;` where needed, strings, template literals (where the shader code and uniform
//! names go) and regular expression literals stay as written. And the page's markup on one line.

use crate::glsl::parse::Result;

/// A character of a JavaScript identifier.
pub(super) fn is_word(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c == b'$'
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Ws,
    LineComment,
    BlockComment,
    Str,
    Number,
    Word,
    Punct,
    Template,
}

const PUNCT: &[&str] = &[
    ">>>=", "...", "===", "!==", "**=", "<<=", ">>=", ">>>", "?.", "??=", "&&=", "||=", "=>", "==", "!=", "<=", ">=", "&&", "||", "??",
    "++", "--", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "**", "<<", ">>", "{", "}", "(", ")", "[", "]", ";", ",", "<", ">", "+",
    "-", "*", "/", "%", "&", "|", "^", "!", "~", "?", ":", "=", ".", "@", "#",
];

fn punct_sorted() -> &'static [&'static str] {
    use std::sync::OnceLock;
    static P: OnceLock<Vec<&'static str>> = OnceLock::new();
    P.get_or_init(|| {
        let mut v = PUNCT.to_vec();
        v.sort_by_key(|p| std::cmp::Reverse(p.len())); // stable: equal lengths keep their order
        v
    })
}

fn is_js_word_start(c: u8) -> bool {
    c.is_ascii_alphabetic() || c == b'_' || c == b'$'
}

/// js_strip._TOKEN.match at pos: (kind, end).
fn match_token(s: &[u8], pos: usize) -> Option<(Kind, usize)> {
    let c = s[pos];
    if c.is_ascii_whitespace() || c == 0x0b {
        let mut e = pos;
        while e < s.len() && (s[e].is_ascii_whitespace() || s[e] == 0x0b) {
            e += 1;
        }
        return Some((Kind::Ws, e));
    }
    if s[pos..].starts_with(b"//") {
        let mut e = pos;
        while e < s.len() && s[e] != b'\n' {
            e += 1;
        }
        return Some((Kind::LineComment, e));
    }
    if s[pos..].starts_with(b"/*")
        && let Some(k) = find(&s[pos + 2..], b"*/")
    {
        return Some((Kind::BlockComment, pos + 2 + k + 2));
    }
    if c == b'"' || c == b'\'' {
        let mut e = pos + 1;
        while e < s.len() {
            match s[e] {
                b'\\' if e + 1 < s.len() => e += 2,
                b'\\' => break,
                b'\n' => break,
                x if x == c => return Some((Kind::Str, e + 1)),
                _ => e += 1,
            }
        }
        // unterminated: falls through to the other alternatives (none matches a quote)
    }
    if let Some(e) = match_number(s, pos) {
        return Some((Kind::Number, e));
    }
    if is_js_word_start(c) {
        let mut e = pos + 1;
        while e < s.len() && is_word(s[e]) {
            e += 1;
        }
        return Some((Kind::Word, e));
    }
    for p in punct_sorted() {
        if s[pos..].starts_with(p.as_bytes()) {
            return Some((Kind::Punct, pos + p.len()));
        }
    }
    None
}

fn find(h: &[u8], n: &[u8]) -> Option<usize> {
    h.windows(n.len()).position(|w| w == n)
}

/// (?:0[xXbBoO][0-9a-fA-F_]+|(?:\d[\d_]*\.?[\d_]*|\.\d[\d_]*)(?:[eE][+-]?\d+)?)n?
fn match_number(s: &[u8], pos: usize) -> Option<usize> {
    let at = |i: usize| s.get(i).copied().unwrap_or(0);
    let mut e;
    if at(pos) == b'0'
        && matches!(at(pos + 1), b'x' | b'X' | b'b' | b'B' | b'o' | b'O')
        && (at(pos + 2).is_ascii_hexdigit() || at(pos + 2) == b'_')
    {
        e = pos + 2;
        while at(e).is_ascii_hexdigit() || at(e) == b'_' {
            e += 1;
        }
    } else {
        if at(pos).is_ascii_digit() {
            e = pos + 1;
            while at(e).is_ascii_digit() || at(e) == b'_' {
                e += 1;
            }
            if at(e) == b'.' {
                e += 1;
            }
            while at(e).is_ascii_digit() || at(e) == b'_' {
                e += 1;
            }
        } else if at(pos) == b'.' && at(pos + 1).is_ascii_digit() {
            e = pos + 2;
            while at(e).is_ascii_digit() || at(e) == b'_' {
                e += 1;
            }
        } else {
            return None;
        }
        if matches!(at(e), b'e' | b'E') {
            let mut k = e + 1;
            if matches!(at(k), b'+' | b'-') {
                k += 1;
            }
            if at(k).is_ascii_digit() {
                while at(k).is_ascii_digit() {
                    k += 1;
                }
                e = k;
            }
        }
    }
    if at(e) == b'n' {
        e += 1;
    }
    Some(e)
}

fn template_end(s: &[u8], pos: usize) -> Result<usize> {
    let mut k = pos + 1;
    while k < s.len() {
        let c = s[k];
        if c == b'\\' {
            k += 2;
            continue;
        }
        if c == b'`' {
            return Ok(k + 1);
        }
        if s[k..].starts_with(b"${") {
            k += 2;
            let mut depth = 1;
            while depth > 0 {
                if k >= s.len() {
                    return Err("JS strip: unterminated ${ in a template literal".into());
                }
                let c = s[k];
                if c == b'`' {
                    k = template_end(s, k)?;
                    continue;
                }
                if c == b'\'' || c == b'"' {
                    k = match_token(s, k).ok_or("JS strip: unterminated string")?.1;
                    continue;
                }
                match c {
                    b'{' => depth += 1,
                    b'}' => depth -= 1,
                    _ => {}
                }
                k += 1;
            }
            continue;
        }
        k += 1;
    }
    Err("JS strip: unterminated template literal".into())
}

struct Tok<'a> {
    kind: Kind,
    text: &'a str,
    newline: bool,
}

const EXPR_KEYWORDS: &[&str] =
    &["return", "typeof", "instanceof", "in", "of", "new", "delete", "void", "throw", "case", "do", "else", "yield", "await"];
const RESTRICTED: &[&str] = &["return", "break", "continue", "throw", "yield"];
const HEADER_KEYWORDS: &[&str] = &["for", "if", "while", "with", "catch", "switch"];
const BLOCK_KEYWORDS: &[&str] = &["else", "do", "try", "finally"];
const CONTINUING_WORDS: &[&str] = &["in", "instanceof", "of", "else", "catch", "finally"];

fn tokens(source: &str) -> Result<Vec<Tok<'_>>> {
    let s = source.as_bytes();
    let mut out: Vec<Tok> = Vec::new();
    let (mut pos, mut newline) = (0, false);
    while pos < s.len() {
        if s[pos] == b'`' {
            let end = template_end(s, pos)?;
            out.push(Tok { kind: Kind::Template, text: &source[pos..end], newline });
            pos = end;
            newline = false;
            continue;
        }
        let Some((kind, end)) = match_token(s, pos) else {
            let line = source[..pos].matches('\n').count() + 1;
            return Err(format!("JS strip: unexpected character {:?} at line {line}", source[pos..].chars().next().unwrap()));
        };
        let text = &source[pos..end];
        pos = end;
        if matches!(kind, Kind::Ws | Kind::LineComment | Kind::BlockComment) {
            newline = newline || text.contains('\n') || kind == Kind::LineComment;
            continue;
        }
        if kind == Kind::Punct && (text == "/" || text == "/=") {
            let regex_here = match out.last() {
                None => true,
                Some(p) => {
                    (p.kind == Kind::Punct && !matches!(p.text, ")" | "]" | "}"))
                        || (p.kind == Kind::Word && EXPR_KEYWORDS.contains(&p.text))
                }
            };
            if regex_here {
                // a regular expression literal, kept verbatim (like a string): up to the closing
                // '/' outside a character class, then the flags
                let start = pos - text.len();
                let (mut i, mut class) = (start + 1, false);
                loop {
                    match s.get(i) {
                        None | Some(b'\n') => return Err("JS strip: unterminated regular expression literal".into()),
                        Some(b'\\') => i += 1,
                        Some(b'[') => class = true,
                        Some(b']') => class = false,
                        Some(b'/') if !class => break,
                        _ => {}
                    }
                    i += 1;
                }
                i += 1;
                while i < s.len() && s[i].is_ascii_alphabetic() {
                    i += 1;
                }
                out.push(Tok { kind: Kind::Str, text: &source[start..i], newline });
                pos = i;
                newline = false;
                continue;
            }
        }
        out.push(Tok { kind, text, newline });
        newline = false;
    }
    Ok(out)
}

/// A WebGPU script with the `entryPoint`s that are strings, alone or a `?:`'s, as the script names
/// the shaders' declarations: `entryPoint: 'march'` becomes `` entryPoint: `$march` ``, for the names in
/// `entries`. A script that can't be read here stays as it is.
pub fn name_entry_points(js: &str, entries: &[String]) -> String {
    let Ok(toks) = tokens(js) else { return js.to_string() };
    let inner = |t: &Tok| {
        let quoted = matches!(t.kind, Kind::Str | Kind::Template) && t.text.len() > 2 && !t.text.starts_with('/');
        quoted.then(|| t.text[1..t.text.len() - 1].to_string())
    };
    let mut found: Vec<(usize, usize, String)> = Vec::new();
    for (k, t) in toks.iter().enumerate() {
        let key = t.text == "entryPoint" || inner(t).is_some_and(|s| s == "entryPoint");
        if !key || !toks.get(k + 1).is_some_and(|n| matches!(n.text, ":" | "=")) {
            continue;
        }
        let mut depth = 0;
        for j in k + 2..toks.len() {
            let (t, before) = (&toks[j], &toks[j - 1]);
            match t.text {
                "(" | "[" | "{" => depth += 1,
                ")" | "]" | "}" => depth -= 1,
                _ => {}
            }
            let over = depth == 0 && matches!(t.text, "," | ";") || t.newline && ends_statement(before) && may_start_statement(t);
            if depth < 0 || over && j > k + 2 {
                break;
            }
            let whole = (j == k + 2 || matches!(before.text, "?" | ":"))
                && !toks.get(j + 1).is_some_and(|n| matches!(n.text, "+" | "." | "?." | "[" | "==" | "===" | "!=" | "!=="));
            if let Some(name) = inner(t).filter(|n| depth == 0 && whole && entries.contains(n)) {
                let at = t.text.as_ptr() as usize - js.as_ptr() as usize;
                found.push((at, at + t.text.len(), name));
            }
        }
    }
    let mut out = js.to_string();
    for (from, to, name) in found.into_iter().rev() {
        out.replace_range(from..to, &format!("`${name}`"));
    }
    out
}

/// A WebGPU script with the keys of its pipelines' `constants` that are among `overrides` as the script
/// names the shaders' declarations, `$K`: `constants: {K: 3}` becomes `constants: {$K: 3}`, and also
/// `constants.K = 3` and `constants['K']`. A script that can't be read here stays as it is.
pub fn name_overrides(js: &str, overrides: &[String]) -> String {
    let Ok(toks) = tokens(js) else { return js.to_string() };
    // the word, or what a string holds
    let inner = |t: &Tok| match t.kind {
        Kind::Str if t.text.len() > 2 => t.text[1..t.text.len() - 1].to_string(),
        _ => t.text.to_string(),
    };
    let text = |k: usize| toks.get(k).map_or("", |t| t.text);
    let known = |k: usize| toks.get(k).filter(|t| matches!(t.kind, Kind::Word | Kind::Str)).map(inner).filter(|n| overrides.contains(n));
    let mut found: Vec<(usize, String)> = Vec::new();
    for (k, t) in toks.iter().enumerate() {
        if !matches!(t.kind, Kind::Word | Kind::Str) || inner(t) != "constants" {
            continue;
        }
        match text(k + 1) {
            "." | "?." => found.extend(known(k + 2).map(|n| (k + 2, format!("${n}")))),
            "[" if text(k + 3) == "]" => found.extend(known(k + 2).map(|n| (k + 2, format!("`${n}`")))),
            // the objects of the value: `{..}`, `c?{..}:{..}`
            ":" | "=" => {
                let mut open: Vec<&str> = Vec::new();
                for j in k + 2..toks.len() {
                    let t = &toks[j];
                    if open.is_empty() && j > k + 2 && (matches!(t.text, "," | ";") || t.newline && ends_statement(&toks[j - 1])) {
                        break;
                    }
                    match t.text {
                        "(" | "[" | "{" => open.push(t.text),
                        ")" | "]" | "}" if open.pop().is_none() => break,
                        _ => {}
                    }
                    let key = open == ["{"] && matches!(toks[j - 1].text, "{" | ",");
                    if let Some(name) = known(j).filter(|_| key) {
                        match text(j + 1) {
                            ":" => found.push((j, format!("${name}"))),
                            "," | "}" if t.kind == Kind::Word => found.push((j, format!("${name}:{name}"))),
                            _ => {}
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let mut out = js.to_string();
    for (k, new) in found.into_iter().rev() {
        let at = toks[k].text.as_ptr() as usize - js.as_ptr() as usize;
        out.replace_range(at..at + toks[k].text.len(), &new);
    }
    out
}

/// The `names` the script has as `$name` outside its template literals too (name_overrides).
pub fn dollar_words(js: &str, names: &[String]) -> Vec<String> {
    let toks = tokens(js).unwrap_or_default();
    let has = |n: &&String| toks.iter().any(|t| t.kind == Kind::Word && t.text.strip_prefix('$') == Some(n));
    names.iter().filter(has).cloned().collect()
}

fn ends_statement(t: &Tok) -> bool {
    matches!(t.kind, Kind::Word | Kind::Number | Kind::Str | Kind::Template) || matches!(t.text, ")" | "]" | "}" | "++" | "--")
}

fn may_start_statement(t: &Tok) -> bool {
    matches!(t.kind, Kind::Word | Kind::Number | Kind::Str) || matches!(t.text, "{" | "!" | "~")
}

/// Would `a` directly followed by `b` tokenize differently? (re.finditer over a + b)
fn merges(a: &str, b: &str) -> bool {
    let (la, fb) = (a.as_bytes()[a.len() - 1], b.as_bytes()[0]);
    if matches!(la, b'`' | b'\'' | b'"') || matches!(fb, b'`' | b'\'' | b'"') {
        return false;
    }
    // regular expression literals (the only tokens besides comments that start with '/' and
    // contain more than an operator): before one only a '/' merges (a comment), after one a word
    // character would extend its flags
    let regex = |t: &str| t.len() > 2 && t.starts_with('/') && !t.starts_with("/=") && t[1..].contains('/');
    if regex(b) {
        return la == b'/';
    }
    if regex(a) {
        return fb.is_ascii_alphanumeric() || fb == b'_' || fb == b'$';
    }
    let ab = format!("{a}{b}");
    let s = ab.as_bytes();
    let mut toks: Vec<(usize, usize)> = Vec::new();
    let mut pos = 0;
    while pos < s.len() {
        match match_token(s, pos) {
            Some((_, end)) => {
                toks.push((pos, end));
                pos = end;
            }
            None => pos += 1,
        }
    }
    toks.len() != 2 || toks[0] != (0, a.len())
}

/// One line: every line break becomes nothing or a `;` (js_strip.strip). Annotation markers
/// (`/*@g.i@*/`) stay: they go through as words (`$MKg_i$`), as the name holes do.
pub fn strip(source: &str) -> Result<String> {
    if source.contains("/*@") {
        // spaced, so a marker never becomes part of a name next to it
        let words = source.replace("/*@", " $MK").replace("@*/", "$ ");
        let words = words
            .split("$MK")
            .enumerate()
            .map(|(k, p)| if k == 0 { p.to_string() } else { p.replacen('.', "_", 1) })
            .collect::<Vec<_>>()
            .join("$MK");
        let out = strip_tokens(&words)?;
        let mut back = String::with_capacity(out.len());
        let mut rest = out.as_str();
        while let Some(k) = rest.find("$MK") {
            back.push_str(&rest[..k]);
            let end = rest[k + 3..].find('$').ok_or("JS strip: unfinished annotation marker")? + k + 3;
            back.push_str(&format!("/*@{}@*/", rest[k + 3..end].replacen('_', ".", 1)));
            rest = &rest[end + 1..];
        }
        back.push_str(rest);
        return Ok(back);
    }
    strip_tokens(source)
}

fn strip_tokens(source: &str) -> Result<String> {
    let toks = tokens(source)?;
    let mut header_close = vec![false; toks.len()];
    let mut block_close = vec![false; toks.len()];
    let mut parens: Vec<bool> = Vec::new();
    let mut braces: Vec<bool> = Vec::new();
    for k in 0..toks.len() {
        let t = &toks[k];
        if t.kind != Kind::Punct {
            continue;
        }
        let prev = if k > 0 { Some(&toks[k - 1]) } else { None };
        match t.text {
            "(" => parens.push(prev.is_some_and(|p| p.kind == Kind::Word && HEADER_KEYWORDS.contains(&p.text))),
            ")" => {
                if parens.pop().ok_or("JS strip: unbalanced )")? {
                    header_close[k] = true;
                }
            }
            "{" => braces.push(prev.is_some_and(|p| header_close[k - 1] || (p.kind == Kind::Word && BLOCK_KEYWORDS.contains(&p.text)))),
            "}" if braces.pop().ok_or("JS strip: unbalanced }")? => {
                block_close[k] = true;
            }
            _ => {}
        }
    }
    // annotation markers (strip's `$MK..$` words) are transparent: the line break rules look
    // at the token before them, and a line break before or after a marker gives one `;` at most
    let is_mark = |t: &Tok| t.kind == Kind::Word && t.text.starts_with("$MK");
    let mut out = String::with_capacity(source.len());
    let mut prev: Option<usize> = None;
    let mut newline = false;
    let mut separated = false;
    for (k, t) in toks.iter().enumerate() {
        newline |= t.newline;
        if let Some(j) = prev {
            let p = &toks[j];
            // a marker starts a statement when what follows it does
            let starts = toks[k..].iter().find(|x| !is_mark(x)).is_some_and(may_start_statement);
            let asi = newline && ((ends_statement(p) && starts) || matches!(t.text, "++" | "--") || RESTRICTED.contains(&p.text));
            if asi && !separated && !header_close[j] && !block_close[j] && !(t.kind == Kind::Word && CONTINUING_WORDS.contains(&t.text)) {
                out.push(';');
                separated = true;
            } else if !is_mark(t) && !is_mark(&toks[k - 1]) && merges(p.text, t.text) {
                out.push(' ');
            } else if !is_mark(t) && is_mark(&toks[k - 1]) && !separated && merges(p.text, t.text) {
                // the marker comes out of the page: keep the words apart
                out.push(' ');
            }
        }
        out.push_str(t.text);
        if !is_mark(t) {
            prev = Some(k);
            newline = false;
            separated = false;
        }
    }
    Ok(out)
}

/// The HTML outside the scripts with the spaces CSS and markup don't need gone: after `:` `;` `,`
/// `{` `>` and before `;` `{` `}` `<` (manchego.yaml "opt.html.minify"). Text loses them there too
/// ("a, b" becomes "a,b").
pub fn squeeze_html(text: &str) -> String {
    let b = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b' ' || b[i] == b'\t' {
            let mut e = i;
            while e < b.len() && (b[e] == b' ' || b[e] == b'\t') {
                e += 1;
            }
            let before = out.as_bytes().last().copied();
            let after = b.get(e).copied();
            let drop = before.is_none_or(|c| b":;,{>".contains(&c)) || after.is_none_or(|c| b";{}<".contains(&c));
            if !drop {
                out.push(' ');
            }
            i = e;
            continue;
        }
        let ch = text[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// The page on one line: every `<script>` element's code stripped, the other line breaks dropped;
/// html_minify: squeeze_html outside the scripts.
pub fn strip_page(html: &str, html_minify: bool) -> Result<String> {
    let markup = |t: &str| {
        let t = t.replace('\n', "");
        if html_minify { squeeze_html(&t) } else { t }
    };
    let mut out = String::with_capacity(html.len());
    let mut pos = 0;
    loop {
        let Some(k) = html[pos..].find("<script>") else {
            out.push_str(&markup(&html[pos..]));
            return Ok(out);
        };
        let start = pos + k + "<script>".len();
        let end = html[start..].find("</script>").map_or(html.len(), |k| start + k);
        out.push_str(&markup(&html[pos..start]));
        out.push_str(&strip(&html[start..end])?);
        pos = end;
    }
}

#[cfg(test)]
mod tests {
    use super::{name_entry_points, name_overrides, strip, strip_page};

    #[test]
    fn entry_points_are_named() {
        let entries = ["vs", "fs", "vs2"].map(String::from);
        for (js, want) in [
            ("{module, entryPoint: 'vs'}", "{module, entryPoint: `$vs`}"),
            ("{\"entryPoint\":`fs`,a:'fs'}", "{\"entryPoint\":`$fs`,a:'fs'}"),
            ("d.entryPoint = \"vs2\"\nx='vs'", "d.entryPoint = `$vs2`\nx='vs'"),
            ("{entryPoint:k=='vs'?'vs':i?'fs':'vs2',b:'vs'}", "{entryPoint:k=='vs'?`$vs`:i?`$fs`:`$vs2`,b:'vs'}"),
            // put together, another's, already named, in a comment, compared
            ("{entryPoint:'vs'+i}", "{entryPoint:'vs'+i}"),
            ("{entryPoint:f('vs')}", "{entryPoint:f('vs')}"),
            ("{entryPoint:'main'}", "{entryPoint:'main'}"),
            ("{entryPoint:`$vs`}", "{entryPoint:`$vs`}"),
            ("a//entryPoint:'vs'\n", "a//entryPoint:'vs'\n"),
            ("a.entryPoint=='vs'", "a.entryPoint=='vs'"),
        ] {
            assert_eq!(name_entry_points(js, &entries), want);
        }
    }

    #[test]
    fn overrides_are_named() {
        let overrides = ["K", "size"].map(String::from);
        for (js, want) in [
            ("{module, constants: {K: 3, x: 1, size: K}}", "{module, constants: {$K: 3, x: 1, $size: K}}"),
            ("{constants:{'K':3,size}}", "{constants:{$K:3,$size:size}}"),
            ("{\"constants\":i?{K:1}:{K:2},K:3}", "{\"constants\":i?{$K:1}:{$K:2},K:3}"),
            ("d.constants = {K: f({K: 1}, K)}\nx={K:1}", "d.constants = {$K: f({K: 1}, K)}\nx={K:1}"),
            ("d.constants.K=2;constants['size']=3", "d.constants.$K=2;constants[`$size`]=3"),
            ("{constants:{[`$K`]:1}}", "{constants:{[`$K`]:1}}"),
            ("{constants:c,K:1}", "{constants:c,K:1}"),
            ("a//constants:{K:1}\n", "a//constants:{K:1}\n"),
        ] {
            assert_eq!(name_overrides(js, &overrides), want);
        }
    }

    #[test]
    fn strips() {
        // (script, one line or the error)
        let cases = [
            ("a=1\nb=2", "a=1;b=2"),
            ("a = 1 /* c */ + 2 // x\nb", "a=1+2;b"),
            ("x=`a ${ {b:1}.b + '}' + `n${c}` } d`", "x=`a ${ {b:1}.b + '}' + `n${c}` } d`"),
            (r#"x='a\'b' + "c""#, r#"x='a\'b'+"c""#),
            (r"r=/a[/]b\//g.test(s)", r"r=/a[/]b\//g.test(s)"),
            ("a=b/c/d", "a=b/c/d"),
            ("a = b + +c - -d", "a=b+ +c- -d"),
            ("let x = y in z", "let x=y in z"),
            ("if(a)\nb()\nfor(;;){\n}\nx", "if(a)b();for(;;){}x"),
            ("do{\na()\n}while(b)", "do{a()}while(b)"),
            ("return\nx", "return;x"),
            ("a\n++b", "a;++b"),
            ("x=a\n.b", "x=a.b"),
            ("x=1e3+.5+0x1F", "x=1e3+.5+0x1F"),
            // markers are transparent to the line breaks: one `;` at most, and only where needed
            ("a=1;/*@0.1@*/\nb=2", "a=1;/*@0.1@*/b=2"),
            ("a=1 /*@0.1@*/\nb=2", "a=1/*@0.1@*/;b=2"),
            ("a=1\n/*@0.0@*/\nb=2 /*@0.1@*/", "a=1;/*@0.0@*/b=2/*@0.1@*/"),
            ("if(a){\n/*@0.0@*/b()\n/*@0.1@*/c()\n/*@0.2@*/}\nd", "if(a){/*@0.0@*/b();/*@0.1@*/c()/*@0.2@*/}d"),
            ("return /*@0.0@*/ x", "return/*@0.0@*/ x"),
            ("x=`a${b", "error: JS strip: unterminated ${ in a template literal"),
            ("x=`ab", "error: JS strip: unterminated template literal"),
            ("r=/ab\n/", "error: JS strip: unterminated regular expression literal"),
            ("a=1\n¤", "error: JS strip: unexpected character '¤' at line 2"),
            ("a)", "error: JS strip: unbalanced )"),
            ("a}", "error: JS strip: unbalanced }"),
        ];
        let failed: Vec<String> = cases
            .iter()
            .filter_map(|(src, want)| {
                let got = strip(src).unwrap_or_else(|e| format!("error: {e}"));
                (got != *want).then(|| format!("{src:?}\n   got  {got:?}\n   want {want:?}"))
            })
            .collect();
        assert!(failed.is_empty(), "\n{}", failed.join("\n"));
    }

    #[test]
    fn strips_pages() {
        let page = "<p style=\"a: b; c\" >x , y</p>\n<script>\na=1\nb=2\n</script>";
        assert_eq!(strip_page(page, true).unwrap(), "<p style=\"a:b;c\" >x ,y</p><script>a=1;b=2</script>");
        assert_eq!(strip_page(page, false).unwrap(), "<p style=\"a: b; c\" >x , y</p><script>a=1;b=2</script>");
        assert_eq!(strip_page("<script>a=1\nb", false).unwrap(), "<script>a=1;b");
    }
}
