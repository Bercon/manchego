//! The GLSL ES preprocessor (preprocess) and the comment stripper.

use super::Result;
use super::tokens::{Kind, Tok, line_count, parse_literal, tokenize};
use std::collections::HashMap;

/// `//` comments dropped, block comments become their newlines (or a space); keep_alternatives:
/// `/*| */` comments stay, on one line.
pub fn strip_comments(source: &str, keep_alternatives: bool) -> String {
    let b = source.as_bytes();
    let mut out = String::with_capacity(source.len());
    let mut i = 0;
    let mut copied = 0;
    while i + 1 < b.len() {
        if b[i] == b'/' && b[i + 1] == b'/' {
            out.push_str(&source[copied..i]);
            let end = source[i..].find('\n').map_or(b.len(), |k| i + k);
            i = end;
            copied = i;
        } else if b[i] == b'/' && b[i + 1] == b'*' {
            let Some(k) = source[i + 2..].find("*/") else {
                // no closing */: the text stays
                i += 1;
                continue;
            };
            out.push_str(&source[copied..i]);
            let end = i + 2 + k + 2;
            let comment = &source[i..end];
            if keep_alternatives && comment.starts_with("/*|") {
                out.push_str(&comment.split('\n').collect::<Vec<_>>().join(" "));
            } else {
                let n = line_count(comment);
                if n > 0 {
                    out.push_str(&"\n".repeat(n));
                } else {
                    out.push(' ');
                }
            }
            i = end;
            copied = i;
        } else {
            i += 1;
        }
    }
    out.push_str(&source[copied..]);
    out
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// A macro: its parameters (None for an object-like one) and its body.
type Macro = (Option<Vec<String>>, String);

/// The GLSL ES preprocessor: `#define` (object- and function-like), `#undef`, `#if` / `#ifdef` /
/// `#ifndef` / `#elif` / `#else` / `#endif` (with `defined`), `\` line continuations. `#version`
/// is dropped (the page writes it, api.rs), and so are `#pragma` and `#line`. GL_ES and
/// GL_FRAGMENT_PRECISION_HIGH are defined. Comments go, except alternative expressions, whose text
/// is expanded too. Each line keeps its place, so error messages give the source's line numbers.
pub fn preprocess(source: &str) -> Result<String> {
    let source = strip_comments(source, true);
    // \ continuations: the joined line, then empty lines for the ones joined
    let mut lines: Vec<String> = Vec::new();
    let mut pending: Option<(String, usize)> = None;
    for line in source.split('\n') {
        let (mut text, joined) = pending.take().unwrap_or_default();
        text.push_str(line.strip_suffix('\r').unwrap_or(line));
        if let Some(t) = text.strip_suffix('\\') {
            pending = Some((t.to_string(), joined + 1));
            continue;
        }
        lines.push(text);
        lines.extend(std::iter::repeat_n(String::new(), joined));
    }
    if let Some((text, joined)) = pending {
        lines.push(text);
        lines.extend(std::iter::repeat_n(String::new(), joined.saturating_sub(1)));
    }
    // the predefined macros (__VERSION__ when the source has a #version line)
    let mut macros: HashMap<String, Macro> =
        [("GL_ES", "1"), ("GL_FRAGMENT_PRECISION_HIGH", "1")].iter().map(|(k, v)| (k.to_string(), (None, v.to_string()))).collect();
    // per #if: (the enclosing lines are kept, a branch was taken, this branch is kept)
    let mut conds: Vec<(bool, bool, bool)> = Vec::new();
    let mut out: Vec<String> = Vec::new();
    for (n, line) in lines.iter().enumerate() {
        let err = |msg: &str| Err(format!("GLSL line {}: {msg}", n + 1));
        let active = conds.last().is_none_or(|c| c.2);
        let s = line.trim();
        let Some(rest) = s.strip_prefix('#') else {
            out.push(if active { expand(line, &macros)? } else { String::new() });
            continue;
        };
        out.push(String::new());
        let rest = rest.trim_start();
        let word_len = rest.find(|c: char| !c.is_ascii_alphanumeric() && c != '_').unwrap_or(rest.len());
        let (directive, args) = (&rest[..word_len], rest[word_len..].trim());
        match directive {
            "if" | "ifdef" | "ifndef" => {
                let keep = active
                    && match directive {
                        "if" => eval_condition(args, &macros).map_err(|e| format!("GLSL line {}: {e}", n + 1))?,
                        "ifdef" => macros.contains_key(args),
                        _ => !macros.contains_key(args),
                    };
                conds.push((active, keep, keep));
            }
            "elif" => {
                let Some(&(outer, taken, _)) = conds.last() else { return err("#elif without #if") };
                let keep = outer && !taken && eval_condition(args, &macros).map_err(|e| format!("GLSL line {}: {e}", n + 1))?;
                *conds.last_mut().unwrap() = (outer, taken || keep, keep);
            }
            "else" => {
                let Some(&(outer, taken, _)) = conds.last() else { return err("#else without #if") };
                *conds.last_mut().unwrap() = (outer, true, outer && !taken);
            }
            "endif" => {
                if conds.pop().is_none() {
                    return err("#endif without #if");
                }
            }
            _ if !active => {}
            "version" => {
                let v = args.split_whitespace().next().unwrap_or("100");
                macros.insert("__VERSION__".to_string(), (None, v.to_string()));
            }
            "pragma" | "line" | "" => {}
            "define" => {
                let name_len = args.find(|c: char| !is_word_char(c)).unwrap_or(args.len());
                let name = &args[..name_len];
                if name.is_empty() || name.starts_with(|c: char| c.is_ascii_digit()) || word_len == rest.len() {
                    return err("#define needs a name");
                }
                let tail = &args[name_len..];
                let m = match tail.strip_prefix('(') {
                    Some(t) => {
                        let Some(close) = t.find(')') else { return err("#define: no ')'") };
                        let params: Vec<String> = t[..close].split(',').map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).collect();
                        (Some(params), t[close + 1..].trim().to_string())
                    }
                    None => (None, tail.trim().to_string()),
                };
                macros.insert(name.to_string(), m);
            }
            "undef" => {
                macros.remove(args);
            }
            "error" => return err(&format!("#error {args}")),
            _ => return err(&format!("unsupported directive {s:?}")),
        }
    }
    if !conds.is_empty() {
        return Err("GLSL: #if without #endif".to_string());
    }
    Ok(out.join("\n"))
}

/// The word at i (a maximal run of word characters starting with a letter or _), as its end.
fn word_end(c: &[char], i: usize) -> Option<usize> {
    if !(c[i].is_ascii_alphabetic() || c[i] == '_') || (i > 0 && is_word_char(c[i - 1])) {
        return None;
    }
    Some((i..c.len()).find(|&k| !is_word_char(c[k])).unwrap_or(c.len()))
}

/// The arguments of a call whose '(' is at open, split at the top-level commas, and the index
/// after its ')'; None when it isn't closed.
fn macro_args(c: &[char], open: usize) -> Option<(Vec<String>, usize)> {
    let mut depth = 0;
    let mut args = vec![String::new()];
    for (k, &ch) in c.iter().enumerate().skip(open) {
        match ch {
            '(' => {
                depth += 1;
                if depth == 1 {
                    continue;
                }
            }
            ')' => {
                depth -= 1;
                if depth == 0 {
                    let args = if args.len() == 1 && args[0].trim().is_empty() {
                        vec![]
                    } else {
                        args.iter().map(|a| a.trim().to_string()).collect()
                    };
                    return Some((args, k + 1));
                }
            }
            ',' if depth == 1 => {
                args.push(String::new());
                continue;
            }
            _ => {}
        }
        args.last_mut().unwrap().push(ch);
    }
    None
}

/// The line with the macros expanded (again in the result, until nothing changes).
fn expand(line: &str, macros: &HashMap<String, Macro>) -> Result<String> {
    if macros.is_empty() {
        return Ok(line.to_string());
    }
    let mut text = line.to_string();
    for _ in 0..32 {
        let c: Vec<char> = text.chars().collect();
        let mut new = String::with_capacity(text.len());
        let mut i = 0;
        while i < c.len() {
            let Some(end) = word_end(&c, i) else {
                new.push(c[i]);
                i += 1;
                continue;
            };
            let word: String = c[i..end].iter().collect();
            match macros.get(&word) {
                Some((None, body)) => {
                    new.push_str(body);
                    i = end;
                }
                Some((Some(params), body)) => {
                    let open = (end..c.len()).find(|&k| !c[k].is_whitespace());
                    let Some((args, after)) = open.filter(|&k| c[k] == '(').and_then(|k| macro_args(&c, k)) else {
                        new.push_str(&word);
                        i = end;
                        continue;
                    };
                    if args.len() != params.len() {
                        return Err(format!("GLSL: macro {word} takes {} arguments", params.len()));
                    }
                    let b: Vec<char> = body.chars().collect();
                    let mut j = 0;
                    new.push(' ');
                    while j < b.len() {
                        match word_end(&b, j) {
                            Some(e) => {
                                let w: String = b[j..e].iter().collect();
                                match params.iter().position(|p| *p == w) {
                                    Some(k) => new.push_str(&format!("({})", args[k])),
                                    None => new.push_str(&w),
                                }
                                j = e;
                            }
                            None => {
                                new.push(b[j]);
                                j += 1;
                            }
                        }
                    }
                    new.push(' ');
                    i = after;
                }
                None => {
                    new.push_str(&word);
                    i = end;
                }
            }
        }
        if new == text {
            return Ok(text);
        }
        text = new;
    }
    Err("GLSL: recursive #define".to_string())
}

/// An #if / #elif condition: `defined X` / `defined(X)`, then the macros, then any other name
/// is 0; integer arithmetic, comparisons and logic as in C.
fn eval_condition(args: &str, macros: &HashMap<String, Macro>) -> Result<bool> {
    let c: Vec<char> = args.chars().collect();
    let mut text = String::new();
    let mut i = 0;
    while i < c.len() {
        match word_end(&c, i) {
            Some(end) if c[i..end].iter().collect::<String>() == "defined" => {
                let mut k = end;
                while k < c.len() && c[k].is_whitespace() {
                    k += 1;
                }
                let paren = k < c.len() && c[k] == '(';
                if paren {
                    k += 1;
                    while k < c.len() && c[k].is_whitespace() {
                        k += 1;
                    }
                }
                let Some(e) = (k < c.len()).then(|| word_end(&c, k)).flatten() else { return Err("defined needs a name".to_string()) };
                let name: String = c[k..e].iter().collect();
                k = e;
                if paren {
                    while k < c.len() && c[k].is_whitespace() {
                        k += 1;
                    }
                    if k >= c.len() || c[k] != ')' {
                        return Err("defined( needs a ')'".to_string());
                    }
                    k += 1;
                }
                text.push_str(if macros.contains_key(&name) { " 1 " } else { " 0 " });
                i = k;
            }
            Some(end) => {
                text.extend(&c[i..end]);
                i = end;
            }
            None => {
                text.push(c[i]);
                i += 1;
            }
        }
    }
    let expanded = expand(&text, macros)?;
    let toks: Vec<Tok> = tokenize(&expanded)?.into_iter().filter(|t| t.kind != Kind::Eof).collect();
    let mut k = 0;
    let v = cond_expr(&toks, &mut k, 0)?;
    if k != toks.len() {
        return Err(format!("unexpected {:?} in a condition", toks[k].text));
    }
    Ok(v != 0)
}

/// Precedence climbing over i64 (the C preprocessor's operators).
fn cond_expr(t: &[Tok], k: &mut usize, min: u8) -> Result<i64> {
    let mut left = cond_unary(t, k)?;
    loop {
        let Some(tok) = t.get(*k) else { return Ok(left) };
        let lvl = match tok.text.as_str() {
            "||" => 1,
            "&&" => 2,
            "|" => 3,
            "^" => 4,
            "&" => 5,
            "==" | "!=" => 6,
            "<" | ">" | "<=" | ">=" => 7,
            "<<" | ">>" => 8,
            "+" | "-" => 9,
            "*" | "/" | "%" => 10,
            _ => return Ok(left),
        };
        if tok.kind != Kind::Op || lvl <= min {
            return Ok(left);
        }
        let op = tok.text.clone();
        *k += 1;
        let r = cond_expr(t, k, lvl)?;
        left = match op.as_str() {
            "||" => (left != 0 || r != 0) as i64,
            "&&" => (left != 0 && r != 0) as i64,
            "|" => left | r,
            "^" => left ^ r,
            "&" => left & r,
            "==" => (left == r) as i64,
            "!=" => (left != r) as i64,
            "<" => (left < r) as i64,
            ">" => (left > r) as i64,
            "<=" => (left <= r) as i64,
            ">=" => (left >= r) as i64,
            "<<" => left.wrapping_shl(r as u32),
            ">>" => left.wrapping_shr(r as u32),
            "+" => left.wrapping_add(r),
            "-" => left.wrapping_sub(r),
            "*" => left.wrapping_mul(r),
            _ if r == 0 => return Err("division by zero in a condition".to_string()),
            "/" => left.wrapping_div(r),
            _ => left.wrapping_rem(r),
        };
    }
}

fn cond_unary(t: &[Tok], k: &mut usize) -> Result<i64> {
    let Some(tok) = t.get(*k) else { return Err("a condition ends early".to_string()) };
    *k += 1;
    match (tok.kind, tok.text.as_str()) {
        (Kind::Op, "!") => Ok((cond_unary(t, k)? == 0) as i64),
        (Kind::Op, "~") => Ok(!cond_unary(t, k)?),
        (Kind::Op, "-") => Ok(cond_unary(t, k)?.wrapping_neg()),
        (Kind::Op, "+") => cond_unary(t, k),
        (Kind::Op, "(") => {
            let v = cond_expr(t, k, 0)?;
            if t.get(*k).is_none_or(|x| x.text != ")") {
                return Err("a condition needs a ')'".to_string());
            }
            *k += 1;
            Ok(v)
        }
        (Kind::Int, _) => parse_literal(tok)?.value.to_i128().map(|v| v as i64).ok_or_else(|| "a number too large".to_string()),
        // a name that is no macro
        (Kind::Ident, _) => Ok(0),
        _ => Err(format!("unexpected {:?} in a condition", tok.text)),
    }
}
