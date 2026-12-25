//! The GLSL tokenizer and literals; the token type and the number helpers serve WGSL's too.

use super::Result;
use super::words::OPS;
use crate::glsl::ast::Literal;
use crate::glsl::dec::Dec;

pub(super) fn line_count(s: &str) -> usize {
    s.bytes().filter(|&c| c == b'\n').count()
}

/// The line of a byte position, from 1.
pub fn line_of(source: &str, pos: usize) -> usize {
    line_count(&source[..pos.min(source.len())]) + 1
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Ident,
    Float,
    Int,
    Op,
    Alt,
    Eof,
}

#[derive(Clone, Debug)]
pub struct Tok {
    pub kind: Kind,
    pub text: String,
    pub pos: usize,
}

/// The number of bytes from i on that f takes.
pub fn count(b: &[u8], i: usize, f: impl Fn(u8) -> bool) -> usize {
    b[i.min(b.len())..].iter().take_while(|&&c| f(c)).count()
}

fn digits_at(b: &[u8], i: usize) -> usize {
    count(b, i, |c| c.is_ascii_digit())
}

/// Length of a decimal exponent (`[eE][+-]?\d+`) at i, or 0; letters: `eE`, or a hex float's `pP`.
pub fn exponent(b: &[u8], i: usize, letters: &[u8]) -> usize {
    if i < b.len() && letters.contains(&b[i]) {
        let s = if i + 1 < b.len() && (b[i + 1] == b'+' || b[i + 1] == b'-') { 2 } else { 1 };
        let d = digits_at(b, i + s);
        if d > 0 {
            return s + d;
        }
    }
    0
}

pub fn tokenize(source: &str) -> Result<Vec<Tok>> {
    let b = source.as_bytes();
    let mut toks = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let c = source[i..].chars().next().unwrap();
        if c.is_whitespace() {
            i += c.len_utf8();
            continue;
        }
        let (kind, len) = if source[i..].starts_with("/*|") {
            match source[i + 3..].find("*/") {
                Some(k) => (Kind::Alt, 3 + k + 2),
                None => (Kind::Op, 1),
            }
        } else if c.is_ascii_digit() || (c == '.' && i + 1 < b.len() && b[i + 1].is_ascii_digit()) {
            // float: \d+\.\d*(exp)? | \.\d+(exp)? | \d+exp ; else int: 0x.. | \d+
            let d = digits_at(b, i);
            if d > 0 && i + d < b.len() && b[i + d] == b'.' {
                let f = digits_at(b, i + d + 1);
                let e = exponent(b, i + d + 1 + f, b"eE");
                (Kind::Float, d + 1 + f + e)
            } else if d == 0 {
                let f = digits_at(b, i + 1);
                let e = exponent(b, i + 1 + f, b"eE");
                (Kind::Float, 1 + f + e)
            } else if exponent(b, i + d, b"eE") > 0 {
                (Kind::Float, d + exponent(b, i + d, b"eE"))
            } else if b[i] == b'0' && i + 2 < b.len() && (b[i + 1] == b'x' || b[i + 1] == b'X') && b[i + 2].is_ascii_hexdigit() {
                let h = b[i + 2..].iter().take_while(|c| c.is_ascii_hexdigit()).count();
                (Kind::Int, 2 + h)
            } else {
                (Kind::Int, d)
            }
        } else if c.is_ascii_alphabetic() || c == '_' {
            let n = b[i..].iter().take_while(|c| c.is_ascii_alphanumeric() || **c == b'_').count();
            (Kind::Ident, n)
        } else if let Some(op) = OPS.iter().find(|op| source[i..].starts_with(**op)) {
            (Kind::Op, op.len())
        } else {
            return Err(format!("GLSL: unexpected character {c:?} at line {}", line_of(source, i)));
        };
        // suffixes: an int's u (uint), a float's f (dropped by parse_literal)
        let len = match kind {
            Kind::Int if i + len < b.len() && (b[i + len] == b'u' || b[i + len] == b'U') => len + 1,
            Kind::Float if i + len < b.len() && (b[i + len] == b'f' || b[i + len] == b'F') => len + 1,
            _ => len,
        };
        toks.push(Tok { kind, text: source[i..i + len].to_string(), pos: i });
        i += len;
    }
    toks.push(Tok { kind: Kind::Eof, text: String::new(), pos: b.len() });
    Ok(toks)
}

/// A literal token. A uint (`1u`, `0x1Fu`) keeps its text in hex_text like a hex int, which the
/// printer writes as it is and the folds leave alone; an octal int is read as its decimal value; a
/// float's `f` suffix is dropped.
pub(super) fn parse_literal(tok: &Tok) -> Result<Literal> {
    if tok.kind == Kind::Int {
        let full = tok.text.as_str();
        let unsigned = full.ends_with(['u', 'U']);
        let t = full.trim_end_matches(['u', 'U']);
        if t.len() > 2 && (t.starts_with("0x") || t.starts_with("0X")) {
            let v = num_bigint::BigUint::parse_bytes(&t.as_bytes()[2..], 16).unwrap();
            return Ok(Literal { value: Dec::from_biguint(v), is_float: false, hex_text: Some(full.to_string()) });
        }
        let v = if t.len() > 1 && t.starts_with('0') {
            match num_bigint::BigUint::parse_bytes(&t.as_bytes()[1..], 8) {
                Some(v) => Dec::from_biguint(v),
                None => return Err(format!("GLSL: bad octal literal {t:?}")),
            }
        } else {
            Dec::parse(t).unwrap()
        };
        let hex_text = unsigned.then(|| format!("{}u", v.int_string()));
        return Ok(Literal { value: v, is_float: false, hex_text });
    }
    let t = tok.text.trim_end_matches(['f', 'F']);
    Ok(Literal { value: Dec::parse(t).unwrap(), is_float: true, hex_text: None })
}
