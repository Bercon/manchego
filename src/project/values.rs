//! The values of parameters.yaml: its constants and tokens, the expressions in them and how numbers
//! are written in the shaders.

use super::config::Parameters;
use super::sources::read_text;
use crate::api::Api;
use crate::glsl::parse::Result;
use crate::page::{js_number, shader_define};
use serde_yaml_ng::Value as Yaml;
use std::path::{Path, PathBuf};

/// parameters.yaml's constants, and its tokens as each language writes them.
pub(super) struct Values {
    pub constants: Vec<(String, f64)>,
    /// the files constants read a #define from
    pub constant_files: Vec<PathBuf>,
    /// the tokens as the shader parts and the script get them, longest first
    pub shader_tokens: Vec<(String, String)>,
    pub js_tokens: Vec<(String, String)>,
}

impl Values {
    /// Reads parameters.yaml (None: no values); its {file} paths are relative to it.
    pub fn load(parameters: Option<&Path>, root: &Path, api: Api) -> Result<Values> {
        let mut constants_root = root.to_path_buf();
        let mut values = Parameters::default();
        if let Some(path) = parameters {
            let text = read_text(path)?;
            if !text.trim().is_empty() {
                values = serde_yaml_ng::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
            }
            constants_root = path.parent().unwrap_or(root).to_path_buf();
        }
        let mut constant_files = Vec::new();
        let mut constants: Vec<(String, f64)> = Vec::new();
        // the constants the token and constant expressions name
        let mut named: Vec<String> = Vec::new();
        for (name, v) in &values.constants.0 {
            let what = format!("constants.{name}");
            let x = match v {
                Yaml::Number(n) => n.as_f64().ok_or(format!("{what}: not a number"))?,
                Yaml::String(e) => {
                    named.extend(names_in(e).into_iter().map(String::from));
                    eval(e, &constants).map_err(|e| format!("{what}: {e}"))?
                }
                Yaml::Mapping(m) => {
                    keys(m, &what, &["file", "define"])?;
                    let f = m.get("file").and_then(|f| f.as_str()).ok_or(format!("{what}.file: a path"))?;
                    let d = match m.get("define") {
                        Some(d) => d.as_str().ok_or(format!("{what}.define: a name"))?,
                        None => name,
                    };
                    let path = constants_root.join(f);
                    let text = shader_define(&read_text(&path)?, d)?;
                    if !constant_files.contains(&path) {
                        constant_files.push(path);
                    }
                    text.parse().map_err(|_| format!("{what}: #define {d} {text}: not a number"))?
                }
                _ => return Err(format!("{what}: a number, an expression or {{file, define}}")),
            };
            constants.push((name.clone(), x));
        }
        // one set of tokens, each written as its language writes the value
        let mut tokens = |glsl: bool| -> Result<Vec<(String, String)>> {
            let mut out: Vec<(String, String)> = Vec::new();
            for (name, v) in &values.tokens.0 {
                let what = format!("tokens.{name}");
                let value = match token_value(&what, v)? {
                    TokenValue::Text(t) => t,
                    TokenValue::Expr(expr, integer) => {
                        named.extend(names_in(&expr).into_iter().map(String::from));
                        let x = eval(&expr, &constants).map_err(|e| format!("{what}: {e}"))?;
                        if integer && x.fract() != 0.0 {
                            return Err(format!("{what}: '{expr}' = {x} is not a whole number"));
                        }
                        if glsl { glsl_float(x) } else { js_number(x) }
                    }
                };
                out.push((name.clone(), value));
            }
            // longest first, so a token that starts another doesn't break it
            out.sort_by_key(|t| std::cmp::Reverse(t.0.len()));
            Ok(out)
        };
        // WGSL numbers as written in JS (1920, .5): an abstract int or float, as the source had
        let shader_tokens = tokens(api != Api::WebGpu)?;
        let js_tokens = tokens(false)?;
        if let Some((name, _)) = constants.iter().find(|(c, _)| !named.contains(c)) {
            return Err(format!("constants.{name}: no token or constant uses it"));
        }
        Ok(Values { constants, constant_files, shader_tokens, js_tokens })
    }
}

/// The keys of a mapping, each one of `allowed`.
fn keys<'a>(m: &'a serde_yaml_ng::Mapping, what: &str, allowed: &[&str]) -> Result<Vec<&'a str>> {
    m.keys()
        .map(|k| match k.as_str() {
            Some(k) if allowed.contains(&k) => Ok(k),
            _ => Err(format!("{what}: unknown key {} ({})", serde_yaml_ng::to_string(k).unwrap_or_default().trim(), allowed.join(", "))),
        })
        .collect()
}

/// A token's expression (and whether it must be a whole number), or its text.
enum TokenValue {
    Expr(String, bool),
    Text(String),
}

fn token_value(what: &str, v: &Yaml) -> Result<TokenValue> {
    let form = || format!("{what}: an expression, {{expr, integer}} or {{text}}");
    Ok(match v {
        Yaml::Number(n) => TokenValue::Expr(n.to_string(), false),
        Yaml::String(s) => TokenValue::Expr(s.clone(), false),
        Yaml::Mapping(m) => match keys(m, what, &["expr", "integer", "text"])?.as_slice() {
            ["text"] => TokenValue::Text(m["text"].as_str().ok_or(format!("{what}.text: a string"))?.to_string()),
            ["expr"] | ["expr", "integer"] | ["integer", "expr"] => TokenValue::Expr(
                m["expr"].as_str().ok_or(format!("{what}.expr: a string"))?.to_string(),
                m.get("integer").map_or(Ok(false), |b| b.as_bool().ok_or(format!("{what}.integer: true or false")))?,
            ),
            _ => return Err(form()),
        },
        _ => return Err(form()),
    })
}

/// The constants an expression names.
pub(super) fn names_in(expr: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let b = expr.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i].is_ascii_alphabetic() || b[i] == b'_' {
            let s = i;
            while i < b.len() && word(b[i]) {
                i += 1;
            }
            out.push(&expr[s..i]);
        } else if b[i].is_ascii_digit() || b[i] == b'.' {
            // a number, its exponent included
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'.') {
                i += 1;
            }
        } else {
            i += 1;
        }
    }
    out
}

// ---------------------------------------------------------------- numbers and expressions

/// A float as the shortest text that reads back to it, in exponent form below 1e-4 and from 1e16
/// (`1.0`, `0.5`, `1e-05`, `1e+16`).
pub fn float_repr(v: f64) -> String {
    if v == 0.0 {
        return if v.is_sign_negative() { "-0.0".into() } else { "0.0".into() };
    }
    let sci = format!("{v:e}"); // d.ddde[-]x, shortest digits
    let (mant, exp) = sci.split_once('e').unwrap();
    let exp: i32 = exp.parse().unwrap();
    let neg = mant.starts_with('-');
    let digits: String = mant.chars().filter(|c| c.is_ascii_digit()).collect();
    let sign = if neg { "-" } else { "" };
    if !(-4..16).contains(&exp) {
        let m = if digits.len() > 1 { format!("{}.{}", &digits[..1], &digits[1..]) } else { digits };
        return format!("{sign}{m}e{}{:02}", if exp < 0 { '-' } else { '+' }, exp.abs());
    }
    let n = digits.len() as i32;
    let body = if exp < 0 {
        format!("0.{}{digits}", "0".repeat((-exp - 1) as usize))
    } else if exp + 1 >= n {
        format!("{digits}{}.0", "0".repeat((exp + 1 - n) as usize))
    } else {
        format!("{}.{}", &digits[..(exp + 1) as usize], &digits[(exp + 1) as usize..])
    };
    format!("{sign}{body}")
}

/// Shortest spelling of a GLSL number literal with the same type (2.0 -> 2., 0.5 -> .5).
pub(super) fn short_number(text: &str) -> String {
    if !text.contains('.') || text.to_lowercase().contains('e') {
        return text.to_string();
    }
    let (whole, frac) = text.split_once('.').unwrap();
    let (whole, frac) = (whole.trim_start_matches('0'), frac.trim_end_matches('0'));
    let w = if !whole.is_empty() {
        whole
    } else if !frac.is_empty() {
        ""
    } else {
        "0"
    };
    format!("{w}.{frac}")
}

/// A number as a GLSL float: the shortest spelling, a negative one in parentheses.
pub(super) fn glsl_float(v: f64) -> String {
    let s = float_repr(v.abs());
    let s = if s.contains('e') { s } else { short_number(&s) };
    if v < 0.0 { format!("(-{s})") } else { s }
}

pub(super) fn word(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

/// A number from a token expression: numbers, constants, + - * / and parentheses.
pub(super) fn eval(expr: &str, constants: &[(String, f64)]) -> Result<f64> {
    struct P<'a> {
        s: &'a [u8],
        i: usize,
        c: &'a [(String, f64)],
        text: &'a str,
    }
    impl P<'_> {
        fn ws(&mut self) {
            while self.i < self.s.len() && self.s[self.i].is_ascii_whitespace() {
                self.i += 1;
            }
        }
        fn err(&self) -> String {
            format!("bad expression '{}' at {}", self.text, self.i)
        }
        fn sum(&mut self) -> Result<f64> {
            let mut v = self.product()?;
            loop {
                self.ws();
                match self.s.get(self.i) {
                    Some(b'+') => {
                        self.i += 1;
                        v += self.product()?;
                    }
                    Some(b'-') => {
                        self.i += 1;
                        v -= self.product()?;
                    }
                    _ => return Ok(v),
                }
            }
        }
        fn product(&mut self) -> Result<f64> {
            let mut v = self.atom()?;
            loop {
                self.ws();
                match self.s.get(self.i) {
                    Some(b'*') => {
                        self.i += 1;
                        v *= self.atom()?;
                    }
                    Some(b'/') => {
                        self.i += 1;
                        v /= self.atom()?;
                    }
                    _ => return Ok(v),
                }
            }
        }
        fn atom(&mut self) -> Result<f64> {
            self.ws();
            let start = self.i;
            match self.s.get(self.i) {
                Some(b'(') => {
                    self.i += 1;
                    let v = self.sum()?;
                    self.ws();
                    if self.s.get(self.i) != Some(&b')') {
                        return Err(self.err());
                    }
                    self.i += 1;
                    Ok(v)
                }
                Some(b'-') => {
                    self.i += 1;
                    Ok(-self.atom()?)
                }
                Some(c) if c.is_ascii_digit() || *c == b'.' => {
                    while self.i < self.s.len() && (self.s[self.i].is_ascii_digit() || matches!(self.s[self.i], b'.' | b'e' | b'E')) {
                        self.i += 1;
                    }
                    self.text[start..self.i].parse().map_err(|_| self.err())
                }
                Some(c) if c.is_ascii_alphabetic() || *c == b'_' => {
                    while self.i < self.s.len() && (self.s[self.i].is_ascii_alphanumeric() || self.s[self.i] == b'_') {
                        self.i += 1;
                    }
                    let name = &self.text[start..self.i];
                    self.c.iter().find(|(k, _)| k == name).map(|x| x.1).ok_or(format!("unknown constant '{name}' in '{}'", self.text))
                }
                _ => Err(self.err()),
            }
        }
    }
    let mut p = P { s: expr.as_bytes(), i: 0, c: constants, text: expr };
    let v = p.sum()?;
    p.ws();
    if p.i != p.s.len() {
        return Err(p.err());
    }
    Ok(v)
}
