//! WGSL tokenizer and parser into the shared tree (glsl::ast with Lang::Wgsl), the whole WGSL
//! grammar with what its extensions add (`enable` and `requires` name them): structs, `const` / `override` / `var<space, access>` / `alias` at module scope, functions with
//! attributes, `let` / `var` / `const`, `if`, `for`, `while`, `loop` / `continuing` / `break if`,
//! `switch`, `discard`, `++` / `--` and compound assignments, `_ = e`, pointers (`&`, `*`),
//! templated types and calls (`array<f32, 4>(...)`, `bitcast<u32>(x)`). `const_assert` is
//! dropped (it only checks), as `@must_use` is. Directives (`enable f16;`) are kept as written. A
//! `@diagnostic` filter inside a function that silences a rule moves to the function's attributes.
//!
//! The tree conventions (ast::Lang): a type is a Type node named as written without spaces
//! (`vec3f`, `array<f32,4>`, "" for none), a declaration's kind holds its attributes, keyword and
//! address space (`@group(0)@binding(0)var<storage,read_write>`, `let`, `const`, `override`,
//! `alias`; a plain `var` is ""), a parameter's or member's qual its attributes, a return type's
//! precision its attributes.
//!
//! Alternative expressions (`x * x /*| pow2(x) */`) work as in GLSL: the comments end the whole
//! expression.

use crate::glsl::ast::{Id, Lang, Literal, Module, Node, Section, intern_dyn};
use crate::glsl::dec::Dec;
use crate::glsl::parse::{ASSIGN_OPS, Kind, Result, Tok, count, exponent, line_of};

/// The reserved words that are keywords (they can't be names).
pub const KEYWORDS: &[&str] = &[
    "alias", "break", "case", "const", "const_assert", "continue", "continuing", "default", "diagnostic", "discard", "else", "enable",
    "false", "fn", "for", "if", "let", "loop", "override", "requires", "return", "struct", "switch", "true", "var", "while",
];

/// Identifiers that take a template list when followed by '<' (in types and calls).
fn is_templated(name: &str) -> bool {
    matches!(
        name,
        "array"
            | "bitcast"
            | "ptr"
            | "atomic"
            | "vec2"
            | "vec3"
            | "vec4"
            | "sampler"
            | "binding_array"
            | "texel_buffer"
            | "bufferView"
            | "bufferArrayView"
    ) || (name.starts_with("mat") && name.len() == 6 && name.as_bytes()[4] == b'x')
        || name.starts_with("texture_")
}

/// The attributes whose arguments are words (enumerants), not expressions.
const WORD_ATTRS: &[&str] = &["builtin", "interpolate", "diagnostic"];

const OPS: &[&str] = &[
    ">>=", "<<=", "->", "&&", "||", "==", "!=", "<=", ">=", "<<", ">>", "++", "--", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "-",
    "+", "*", "/", "%", "&", "|", "^", "~", "!", "<", ">", "=", "(", ")", "[", "]", "{", "}", ",", ";", ":", ".", "@",
];

/// The length and kind of the number at i.
fn number(b: &[u8], i: usize) -> (Kind, usize) {
    let suffix = |n: usize, set: &[u8]| if i + n < b.len() && set.contains(&b[i + n]) { n + 1 } else { n };
    if b[i] == b'0' && i + 1 < b.len() && (b[i + 1] == b'x' || b[i + 1] == b'X') {
        let h = count(b, i + 2, |c| c.is_ascii_hexdigit());
        let mut n = 2 + h;
        let mut float = false;
        if i + n < b.len() && b[i + n] == b'.' {
            n += 1 + count(b, i + n + 1, |c| c.is_ascii_hexdigit());
            float = true;
        }
        let e = exponent(b, i + n, b"pP");
        if e > 0 || float {
            return (Kind::Float, suffix(n + e, b"fh"));
        }
        return (Kind::Int, suffix(n, b"iu"));
    }
    let d = count(b, i, |c| c.is_ascii_digit());
    if i + d < b.len() && b[i + d] == b'.' {
        let f = count(b, i + d + 1, |c| c.is_ascii_digit());
        let e = exponent(b, i + d + 1 + f, b"eE");
        return (Kind::Float, suffix(d + 1 + f + e, b"fh"));
    }
    let e = exponent(b, i + d, b"eE");
    if e > 0 {
        return (Kind::Float, suffix(d + e, b"fh"));
    }
    if i + d < b.len() && (b[i + d] == b'f' || b[i + d] == b'h') {
        return (Kind::Float, d + 1);
    }
    (Kind::Int, suffix(d, b"iu"))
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
        if source[i..].starts_with("//") {
            i = source[i..].find('\n').map_or(b.len(), |k| i + k);
            continue;
        }
        if source[i..].starts_with("/*|") {
            let Some(k) = source[i + 3..].find("*/") else { return Err(format!("WGSL line {}: unclosed /*|", line_of(source, i))) };
            toks.push(Tok { kind: Kind::Alt, text: source[i..i + 3 + k + 2].to_string(), pos: i });
            i += 3 + k + 2;
            continue;
        }
        if source[i..].starts_with("/*") {
            // block comments nest
            let mut depth = 0;
            let mut k = i;
            loop {
                if k + 1 >= b.len() {
                    return Err(format!("WGSL line {}: unclosed comment", line_of(source, i)));
                }
                if b[k] == b'/' && b[k + 1] == b'*' {
                    depth += 1;
                    k += 2;
                } else if b[k] == b'*' && b[k + 1] == b'/' {
                    depth -= 1;
                    k += 2;
                    if depth == 0 {
                        break;
                    }
                } else {
                    k += 1;
                }
            }
            i = k;
            continue;
        }
        let (kind, len) = if c.is_ascii_digit() || (c == '.' && i + 1 < b.len() && b[i + 1].is_ascii_digit()) {
            number(b, i)
        } else if c.is_ascii_alphabetic() || c == '_' {
            (Kind::Ident, count(b, i, |c| c.is_ascii_alphanumeric() || c == b'_'))
        } else if let Some(op) = OPS.iter().find(|op| source[i..].starts_with(**op)) {
            (Kind::Op, op.len())
        } else {
            return Err(format!("WGSL: unexpected character {c:?} at line {}", line_of(source, i)));
        };
        toks.push(Tok { kind, text: source[i..i + len].to_string(), pos: i });
        i += len;
    }
    toks.push(Tok { kind: Kind::Eof, text: String::new(), pos: b.len() });
    Ok(toks)
}

/// A hex float's value (0x1.8p3), as a decimal.
fn hex_float(text: &str) -> Option<Dec> {
    let body = &text[2..];
    let (mant, exp) = match body.find(['p', 'P']) {
        Some(k) => (&body[..k], body[k + 1..].parse::<i32>().ok()?),
        None => (body, 0),
    };
    let (int, frac) = mant.split_once('.').unwrap_or((mant, ""));
    let mut v = 0f64;
    for c in int.chars() {
        v = v * 16.0 + c.to_digit(16)? as f64;
    }
    let mut scale = 1.0 / 16.0;
    for c in frac.chars() {
        v += c.to_digit(16)? as f64 * scale;
        scale /= 16.0;
    }
    Dec::parse(&format!("{:e}", v * 2f64.powi(exp)))
}

/// A literal token. Kept as written in hex_text (and never folded): ints with a suffix (`1u`, `2i`;
/// printed decimal), hex ints, hex floats; floats with a suffix are printed shortest with it.
fn parse_literal(tok: &Tok) -> Result<Literal> {
    let text = tok.text.as_str();
    let bad = || format!("WGSL: bad literal {text:?}");
    if tok.kind == Kind::Int {
        let suffix = text.strip_suffix(['i', 'u']).map_or("", |_| &text[text.len() - 1..]);
        let body = &text[..text.len() - suffix.len()];
        if body.len() > 2 && (body.starts_with("0x") || body.starts_with("0X")) {
            let v = num_bigint::BigUint::parse_bytes(&body.as_bytes()[2..], 16).ok_or_else(bad)?;
            return Ok(Literal { value: Dec::from_biguint(v), is_float: false, hex_text: Some(text.to_string()) });
        }
        if body.len() > 1 && body.starts_with('0') {
            return Err(format!("WGSL: a decimal literal can't start with 0: {text:?}"));
        }
        let value = Dec::parse(body).ok_or_else(bad)?;
        let hex_text = (!suffix.is_empty()).then(|| format!("{}{suffix}", value.int_string()));
        return Ok(Literal { value, is_float: false, hex_text });
    }
    if text.starts_with("0x") || text.starts_with("0X") {
        let body = text.trim_end_matches(['f', 'h']);
        return Ok(Literal { value: hex_float(body).ok_or_else(bad)?, is_float: true, hex_text: Some(text.to_string()) });
    }
    let suffix = if text.ends_with(['f', 'h']) { &text[text.len() - 1..] } else { "" };
    let body = &text[..text.len() - suffix.len()];
    let value = Dec::parse(body).ok_or_else(bad)?;
    let hex_text = (!suffix.is_empty()).then(|| {
        let plain = crate::glsl::print::format_literal(&Literal { value: value.clone(), is_float: true, hex_text: None });
        format!("{plain}{suffix}")
    });
    Ok(Literal { value, is_float: true, hex_text })
}

/// The severity and the rule of `diagnostic(severity,rule)`.
fn diagnostic_filter(attr: &str) -> Option<(&str, &str)> {
    attr.strip_prefix("diagnostic(")?.strip_suffix(')')?.split_once(',')
}

/// The rules a function's attributes silence.
pub fn silenced(attrs: &str) -> impl Iterator<Item = &str> {
    attrs.split('@').filter_map(diagnostic_filter).filter(|(severity, _)| *severity != "error").map(|(_, rule)| rule)
}

/// A function's attributes that silence `rules` too.
pub fn silence<'r>(attrs: &str, rules: impl Iterator<Item = &'r str>) -> String {
    let mut out = attrs.to_string();
    for rule in rules {
        if !silenced(&out).any(|r| r == rule) {
            out = out.replace(&format!("@diagnostic(error,{rule})"), "") + &format!("@diagnostic(off,{rule})");
        }
    }
    out
}

pub struct Parser<'a> {
    toks: Vec<Tok>,
    i: usize,
    source: &'a str,
    /// expressions written in parentheses (unary-level operands of & | ^ << >>)
    parenthesized: std::collections::HashSet<Id>,
    /// the rules that filters inside the function being read silence
    silenced: Vec<String>,
    pub m: Module,
}

const RELATIONAL: &[&str] = &["<", ">", "<=", ">=", "==", "!="];

fn op(s: &str) -> &'static str {
    crate::glsl::parse::intern(s)
}

impl<'a> Parser<'a> {
    pub fn new(source: &'a str) -> Result<Parser<'a>> {
        let m = Module { lang: Lang::Wgsl, ..Module::default() };
        Ok(Parser { toks: tokenize(source)?, i: 0, source, parenthesized: Default::default(), silenced: Vec::new(), m })
    }

    fn peek(&self, k: usize) -> &Tok {
        &self.toks[(self.i + k).min(self.toks.len() - 1)]
    }

    fn error<T>(&self, msg: &str) -> Result<T> {
        let tok = self.peek(0);
        Err(format!("WGSL line {} near {:?}: {msg}", line_of(self.source, tok.pos), tok.text))
    }

    fn at(&self, text: &str) -> bool {
        self.at_k(text, 0)
    }

    fn at_k(&self, text: &str, k: usize) -> bool {
        let t = self.peek(k);
        t.text == text && matches!(t.kind, Kind::Op | Kind::Ident)
    }

    fn accept(&mut self, text: &str) -> bool {
        if self.at(text) {
            self.i += 1;
            true
        } else {
            false
        }
    }

    fn expect(&mut self, text: &str) -> Result<()> {
        if !self.accept(text) {
            return self.error(&format!("expected {text:?}"));
        }
        Ok(())
    }

    fn word(&mut self) -> Result<String> {
        if self.peek(0).kind != Kind::Ident {
            return self.error("expected a word");
        }
        self.i += 1;
        Ok(self.toks[self.i - 1].text.clone())
    }

    /// A name: an identifier that isn't a keyword.
    fn ident(&mut self) -> Result<String> {
        let t = self.peek(0);
        if t.kind != Kind::Ident || KEYWORDS.contains(&t.text.as_str()) {
            return self.error("expected a name");
        }
        self.word()
    }

    /// '>' closing a template list; '>>', '>=', '>>=' are split.
    fn close_template(&mut self) -> Result<()> {
        let tok = self.peek(0).clone();
        if tok.text == ">" {
            self.i += 1;
        } else if tok.kind == Kind::Op && tok.text.starts_with('>') && tok.text.len() > 1 {
            self.toks[self.i] = Tok { kind: Kind::Op, text: tok.text[1..].to_string(), pos: tok.pos + 1 };
        } else {
            return self.error("expected '>' closing a template list");
        }
        Ok(())
    }

    // -- module
    pub fn module(mut self) -> Result<Module> {
        // directives come first
        while self.at("enable") || self.at("requires") || self.at("diagnostic") {
            let mut text = Vec::new();
            while !self.at(";") {
                if self.peek(0).kind == Kind::Eof {
                    return self.error("a directive needs a ';'");
                }
                text.push(self.peek(0).text.clone());
                self.i += 1;
            }
            self.i += 1;
            let mut t = crate::glsl::print::join(&text);
            t.push(';');
            std::sync::Arc::make_mut(&mut self.m.info).directives.push((Section(0), t));
        }
        while self.peek(0).kind != Kind::Eof {
            if self.accept(";") {
                continue;
            }
            let attrs = self.attrs()?;
            if self.at("struct") {
                if !attrs.is_empty() {
                    return self.error("attributes on a struct");
                }
                let d = self.struct_decl()?;
                self.m.decls.push(d);
            } else if self.at("fn") {
                let d = self.function(&attrs)?;
                self.m.decls.push(d);
            } else if self.accept("const_assert") {
                self.expr()?;
                self.expect(";")?;
            } else if self.at("alias") {
                if !attrs.is_empty() {
                    return self.error("attributes on an alias");
                }
                self.i += 1;
                let name = self.ident()?;
                self.expect("=")?;
                let ty = self.ty()?;
                self.expect(";")?;
                let d = self.m.add(Node::VarDecl { kind: "alias", name, ty, init: None, section: None, gone: false });
                self.m.decls.push(d);
            } else if self.at("var") || self.at("const") || self.at("override") {
                let d = self.var_decl(&attrs, true)?;
                self.expect(";")?;
                self.m.decls.push(d);
            } else {
                return self.error("expected a module-scope declaration");
            }
        }
        Ok(self.m)
    }

    /// `@name` or `@name(args)`, as one string without spaces (`@group(0)@binding(1)`).
    fn attrs(&mut self) -> Result<String> {
        let mut out = String::new();
        while self.accept("@") {
            let name = self.word()?;
            if name == "must_use" {
                continue;
            }
            out.push('@');
            out.push_str(&name);
            if self.accept("(") {
                let mut args: Vec<String> = Vec::new();
                while !self.accept(")") {
                    let tok = self.peek(0).clone();
                    match tok.kind {
                        Kind::Ident if WORD_ATTRS.contains(&name.as_str()) => {
                            let mut word = self.word()?;
                            // a browser's own rule: `chromium.unreachable_code`
                            while name == "diagnostic" && self.accept(".") {
                                word = format!("{word}.{}", self.word()?);
                            }
                            args.push(word);
                        }
                        Kind::Int | Kind::Float => {
                            self.i += 1;
                            args.push(crate::glsl::print::format_literal(&parse_literal(&tok)?));
                        }
                        Kind::Ident => {
                            return self.error("an attribute's arguments must be literals (a declared name isn't renamed there)");
                        }
                        _ => return self.error("expected an attribute argument"),
                    }
                    if !self.at(")") {
                        self.expect(",")?;
                    }
                }
                out.push('(');
                out.push_str(&args.join(","));
                out.push(')');
            }
        }
        Ok(out)
    }

    fn struct_decl(&mut self) -> Result<Id> {
        self.expect("struct")?;
        let name = self.ident()?;
        self.expect("{")?;
        let mut members = Vec::new();
        while !self.accept("}") {
            let attrs = self.attrs()?;
            let n = self.ident()?;
            self.expect(":")?;
            let ty = self.ty()?;
            members.push(self.m.add(Node::Param { qual: intern_dyn(&attrs), name: n, ty }));
            if !self.at("}") {
                self.expect(",")?;
            }
        }
        self.accept(";");
        Ok(self.m.add(Node::Struct { name, members, section: None }))
    }

    fn function(&mut self, attrs: &str) -> Result<Id> {
        self.expect("fn")?;
        let name = self.ident()?;
        self.expect("(")?;
        let mut params = Vec::new();
        while !self.accept(")") {
            let pattrs = self.attrs()?;
            let n = self.ident()?;
            self.expect(":")?;
            let ty = self.ty()?;
            params.push(self.m.add(Node::Param { qual: intern_dyn(&pattrs), name: n, ty }));
            if !self.at(")") {
                self.expect(",")?;
            }
        }
        let ret = if self.accept("->") {
            let rattrs = self.attrs()?;
            let t = self.ty()?;
            if let Node::Type { precision, .. } = self.m.node_mut(t) {
                *precision = intern_dyn(&rattrs);
            }
            t
        } else {
            self.m.add(Node::Type { name: String::new(), precision: "" })
        };
        self.silenced.clear();
        let body = self.block()?;
        let attrs = silence(attrs, self.silenced.iter().map(|s| s.as_str()));
        Ok(self.m.add(Node::Function { ret, name, params, body, section: None, attrs: intern_dyn(&attrs) }))
    }

    /// The attributes of a statement or a block, which are `@diagnostic` filters. They only decide which
    /// programs are refused, so one that silences its rule does it for the whole function, and one
    /// that makes it an error goes.
    fn filters(&mut self) -> Result<()> {
        if !self.at("@") {
            return Ok(());
        }
        let attrs = self.attrs()?;
        for a in attrs.split('@').skip(1) {
            let Some((severity, rule)) = diagnostic_filter(a) else {
                return self.error(&format!("'@{a}' isn't an attribute of a statement"));
            };
            if severity != "error" {
                self.silenced.push(rule.to_string());
            }
        }
        Ok(())
    }

    /// A type as its text without spaces: `f32`, `vec3<f32>`, `array<vec4f,4>`.
    fn type_text(&mut self) -> Result<String> {
        let name = self.word()?;
        if !self.at("<") {
            return Ok(name);
        }
        self.i += 1;
        let mut args = Vec::new();
        loop {
            let tok = self.peek(0).clone();
            match tok.kind {
                Kind::Ident => args.push(self.type_text()?),
                Kind::Int => {
                    self.i += 1;
                    args.push(crate::glsl::print::format_literal(&parse_literal(&tok)?));
                }
                _ => return self.error("a template argument must be a type, a word or an integer literal"),
            }
            if self.accept(",") {
                if self.at(">") || self.peek(0).text.starts_with('>') {
                    self.close_template()?;
                    break;
                }
                continue;
            }
            self.close_template()?;
            break;
        }
        Ok(format!("{name}<{}>", args.join(",")))
    }

    fn ty(&mut self) -> Result<Id> {
        let name = self.type_text()?;
        Ok(self.m.add(Node::Type { name, precision: "" }))
    }

    /// `var[<space, access>] name [: T] [= e]`, `let` / `const` / `override` (attrs in front).
    fn var_decl(&mut self, attrs: &str, module: bool) -> Result<Id> {
        let word = self.word()?;
        let mut kind = format!("{attrs}{word}");
        if word == "var" && self.at("<") {
            self.i += 1;
            let mut parts = Vec::new();
            loop {
                parts.push(self.word()?);
                if self.accept(",") {
                    continue;
                }
                self.close_template()?;
                break;
            }
            kind = format!("{kind}<{}>", parts.join(","));
        }
        if kind == "var" {
            kind.clear();
        }
        if !module && word == "override" {
            return self.error("override is a module-scope declaration");
        }
        let name = self.ident()?;
        let ty = if self.accept(":") { self.ty()? } else { self.m.add(Node::Type { name: String::new(), precision: "" }) };
        let init = if self.accept("=") { Some(self.expr()?) } else { None };
        if init.is_none() && (word == "let" || word == "const") {
            return self.error(&format!("{word} needs an initializer"));
        }
        if init.is_none() && self.m.type_name(ty).is_empty() {
            return self.error("a declaration needs a type or an initializer");
        }
        Ok(self.m.add(Node::VarDecl { kind: intern_dyn(&kind), name, ty, init, section: None, gone: false }))
    }

    // -- statements
    fn block(&mut self) -> Result<Id> {
        self.filters()?;
        self.expect("{")?;
        let mut stmts = Vec::new();
        while !self.accept("}") {
            stmts.extend(self.statement()?);
        }
        Ok(self.m.add(Node::Block { stmts, comma: false }))
    }

    fn statement(&mut self) -> Result<Vec<Id>> {
        if self.peek(0).kind == Kind::Eof {
            return self.error("unexpected end");
        }
        if self.at("@") {
            self.filters()?;
            if !["{", "if", "switch", "loop", "for", "while"].iter().any(|s| self.at(s)) {
                return self.error("attributes on a statement that takes none");
            }
        }
        if self.at("{") {
            return Ok(vec![self.block()?]);
        }
        if self.accept(";") {
            return Ok(vec![]);
        }
        if self.at("if") {
            return Ok(vec![self.if_stmt()?]);
        }
        if self.accept("for") {
            self.expect("(")?;
            let init = if self.at(";") { vec![] } else { vec![self.simple_stmt()?] };
            self.expect(";")?;
            let cond = if self.at(";") { None } else { Some(self.expr()?) };
            self.expect(";")?;
            let update = if self.at(")") { None } else { Some(self.simple_stmt()?) };
            if update.is_some_and(|u| matches!(self.m.node(u), Node::VarDecl { .. })) {
                return self.error("a for update can't declare");
            }
            self.expect(")")?;
            let body = self.block()?;
            return Ok(vec![self.m.add(Node::For { init, cond, update, body })]);
        }
        if self.accept("while") {
            let cond = self.expr()?;
            let body = self.block()?;
            return Ok(vec![self.m.add(Node::While { cond, body })]);
        }
        if self.accept("loop") {
            self.filters()?;
            self.expect("{")?;
            let mut stmts = Vec::new();
            let mut continuing = None;
            while !self.accept("}") {
                if self.accept("continuing") {
                    continuing = Some(self.continuing()?);
                    self.expect("}")?;
                    break;
                }
                stmts.extend(self.statement()?);
            }
            let body = self.m.add(Node::Block { stmts, comma: false });
            return Ok(vec![self.m.add(Node::Loop { body, continuing })]);
        }
        if self.accept("switch") {
            return Ok(vec![self.switch()?]);
        }
        if self.accept("return") {
            let e = if self.at(";") { None } else { Some(self.expr()?) };
            self.expect(";")?;
            return Ok(vec![self.m.add(Node::Return { expr: e })]);
        }
        if self.at("break") || self.at("continue") || self.at("discard") {
            let word = op(&self.word()?);
            self.expect(";")?;
            return Ok(vec![self.m.add(Node::Keyword { word })]);
        }
        if self.accept("const_assert") {
            self.expr()?;
            self.expect(";")?;
            return Ok(vec![]);
        }
        let s = self.simple_stmt()?;
        self.expect(";")?;
        Ok(vec![s])
    }

    /// A continuing block (after the word): statements, the last may be `break if e;`.
    fn continuing(&mut self) -> Result<Id> {
        self.filters()?;
        self.expect("{")?;
        let mut stmts = Vec::new();
        while !self.accept("}") {
            if self.at("break") && self.at_k("if", 1) {
                self.i += 2;
                let cond = self.expr()?;
                self.expect(";")?;
                stmts.push(self.m.add(Node::BreakIf { cond }));
                self.expect("}")?;
                break;
            }
            stmts.extend(self.statement()?);
        }
        Ok(self.m.add(Node::Block { stmts, comma: false }))
    }

    /// `switch e { case a, b { ... } default { ... } }` (after the word): the body holds each
    /// clause's selectors as Case labels, then its block.
    fn switch(&mut self) -> Result<Id> {
        let expr = self.expr()?;
        self.filters()?;
        self.expect("{")?;
        let mut stmts = Vec::new();
        while !self.accept("}") {
            if self.accept("default") {
                stmts.push(self.m.add(Node::Case { value: None }));
            } else {
                self.expect("case")?;
                loop {
                    if self.accept("default") {
                        stmts.push(self.m.add(Node::Case { value: None }));
                    } else {
                        let v = self.expr()?;
                        stmts.push(self.m.add(Node::Case { value: Some(v) }));
                    }
                    if !self.accept(",") || self.at(":") || self.at("{") {
                        break;
                    }
                }
            }
            self.accept(":");
            stmts.push(self.block()?);
        }
        let body = self.m.add(Node::Block { stmts, comma: false });
        Ok(self.m.add(Node::Switch { expr, body }))
    }

    fn if_stmt(&mut self) -> Result<Id> {
        self.expect("if")?;
        let cond = self.expr()?;
        let then = self.block()?;
        let other = if self.accept("else") { Some(if self.at("if") { self.if_stmt()? } else { self.block()? }) } else { None };
        Ok(self.m.add(Node::If { cond, then, other }))
    }

    /// A declaration, assignment, increment or call (without the ';').
    fn simple_stmt(&mut self) -> Result<Id> {
        if self.at("let") || self.at("var") || self.at("const") {
            return self.var_decl("", false);
        }
        let lhs = self.unary_expr()?;
        let tok = self.peek(0).clone();
        if tok.kind == Kind::Op && (tok.text == "++" || tok.text == "--") {
            self.i += 1;
            return Ok(self.m.add(Node::IncDec { lhs, op: op(&tok.text), prefix: false }));
        }
        if tok.kind == Kind::Op && ASSIGN_OPS.contains(&tok.text.as_str()) {
            self.i += 1;
            let rhs = self.expr()?;
            return Ok(self.m.add(Node::Assign { lhs, op: op(&tok.text), rhs }));
        }
        if matches!(self.m.node(lhs), Node::Call { .. }) {
            return Ok(self.m.add(Node::CallStmt { call: lhs }));
        }
        self.error("expected a declaration, assignment, increment or call statement")
    }

    // -- expressions (WGSL's grammar: relational, short-circuit and bitwise levels don't mix freely)
    fn expr(&mut self) -> Result<Id> {
        let mut left = self.relational_expr()?;
        let tok = self.peek(0).clone();
        if tok.kind == Kind::Op && (tok.text == "&&" || tok.text == "||") {
            let o = op(&tok.text);
            while self.accept(o) {
                let right = self.relational_expr()?;
                left = self.m.add(Node::Binary { op: o, left, right });
            }
        } else if tok.kind == Kind::Op && matches!(tok.text.as_str(), "&" | "|" | "^") {
            let o = op(&tok.text);
            if !self.unary_level(left) {
                return self.error(&format!("'{o}' operand must be a unary expression"));
            }
            while self.accept(o) {
                let right = self.unary_expr()?;
                left = self.m.add(Node::Binary { op: o, left, right });
            }
        }
        if self.peek(0).kind == Kind::Alt {
            let mut options = vec![left];
            while self.peek(0).kind == Kind::Alt {
                let text = self.peek(0).text.clone();
                let mut sub = Parser::new(&text[3..text.len() - 2])?;
                let o = sub.expr()?;
                if sub.peek(0).kind != Kind::Eof {
                    return sub.error("an alternative comment must hold exactly one expression");
                }
                options.push(self.m.import(&sub.m, o));
                self.i += 1;
            }
            return Ok(self.m.add(Node::Choice { options, hidden: false }));
        }
        Ok(left)
    }

    fn relational_expr(&mut self) -> Result<Id> {
        let left = self.shift_expr()?;
        let tok = self.peek(0).clone();
        if tok.kind == Kind::Op && RELATIONAL.contains(&tok.text.as_str()) {
            self.i += 1;
            let right = self.shift_expr()?;
            return Ok(self.m.add(Node::Binary { op: op(&tok.text), left, right }));
        }
        Ok(left)
    }

    fn shift_expr(&mut self) -> Result<Id> {
        let left = self.additive_expr()?;
        let tok = self.peek(0).clone();
        if tok.kind == Kind::Op && (tok.text == "<<" || tok.text == ">>") {
            if !self.unary_level(left) {
                return self.error("a shift operand must be a unary expression");
            }
            self.i += 1;
            let right = self.unary_expr()?;
            return Ok(self.m.add(Node::Binary { op: op(&tok.text), left, right }));
        }
        Ok(left)
    }

    fn additive_expr(&mut self) -> Result<Id> {
        let mut left = self.multiplicative_expr()?;
        while self.peek(0).kind == Kind::Op && (self.at("+") || self.at("-")) {
            let o = op(&self.peek(0).text.clone());
            self.i += 1;
            let right = self.multiplicative_expr()?;
            left = self.m.add(Node::Binary { op: o, left, right });
        }
        Ok(left)
    }

    fn multiplicative_expr(&mut self) -> Result<Id> {
        let mut left = self.unary_expr()?;
        while self.peek(0).kind == Kind::Op && (self.at("*") || self.at("/") || self.at("%")) {
            let o = op(&self.peek(0).text.clone());
            self.i += 1;
            let right = self.unary_expr()?;
            left = self.m.add(Node::Binary { op: o, left, right });
        }
        Ok(left)
    }

    fn unary_expr(&mut self) -> Result<Id> {
        let tok = self.peek(0).clone();
        if tok.kind == Kind::Op && matches!(tok.text.as_str(), "-" | "!" | "~" | "&" | "*") {
            self.i += 1;
            let expr = self.unary_expr()?;
            return Ok(self.m.add(Node::Unary { op: op(&tok.text), expr }));
        }
        // `--x` is two minus signs in an expression; `&&p` two address-ofs (WGSL's tokenizer
        // splits them by context)
        if tok.kind == Kind::Op && (tok.text == "--" || tok.text == "&&") {
            let one = &tok.text[..1];
            self.toks[self.i] = Tok { kind: Kind::Op, text: one.to_string(), pos: tok.pos + 1 };
            let expr = self.unary_expr()?;
            return Ok(self.m.add(Node::Unary { op: op(one), expr }));
        }
        self.postfix_expr()
    }

    fn unary_level(&self, e: Id) -> bool {
        !matches!(self.m.node(e), Node::Binary { .. }) || self.parenthesized.contains(&e)
    }

    fn postfix_expr(&mut self) -> Result<Id> {
        let mut e = self.primary_expr()?;
        loop {
            if self.accept("[") {
                let index = self.expr()?;
                self.expect("]")?;
                e = self.m.add(Node::Index { expr: e, index });
            } else if self.accept(".") {
                let name = self.word()?;
                e = self.m.add(Node::Member { expr: e, name });
            } else {
                return Ok(e);
            }
        }
    }

    fn primary_expr(&mut self) -> Result<Id> {
        let tok = self.peek(0).clone();
        if tok.kind == Kind::Float || tok.kind == Kind::Int {
            self.i += 1;
            let lit = parse_literal(&tok)?;
            return Ok(self.m.add(Node::Literal(lit)));
        }
        if self.accept("(") {
            let e = self.expr()?;
            self.expect(")")?;
            self.parenthesized.insert(e);
            return Ok(e);
        }
        if tok.kind == Kind::Ident {
            if KEYWORDS.contains(&tok.text.as_str()) && tok.text != "true" && tok.text != "false" {
                return self.error("expected an expression");
            }
            let name = if self.at_k("<", 1) && is_templated(&tok.text) { self.type_text()? } else { self.word()? };
            if self.accept("(") {
                let mut args = Vec::new();
                while !self.accept(")") {
                    args.push(self.expr()?);
                    if !self.at(")") {
                        self.expect(",")?;
                    }
                }
                let callee = self.m.add(Node::Type { name, precision: "" });
                return Ok(self.m.add(Node::Call { callee, args }));
            }
            if name.contains('<') {
                return self.error("a template list without a call");
            }
            return Ok(self.m.add(Node::Ident { name }));
        }
        self.error("expected an expression")
    }
}

/// The names of a source's entry points, as far as it can be read.
pub fn entry_points(source: &str) -> Vec<String> {
    let toks = tokenize(source).unwrap_or_default();
    let mut out = Vec::new();
    let mut stage = false;
    for (k, t) in toks.iter().enumerate() {
        if k > 0 && toks[k - 1].text == "@" {
            stage |= matches!(t.text.as_str(), "compute" | "vertex" | "fragment");
        } else if stage && t.text == "fn" {
            stage = false;
            out.extend(toks.get(k + 1).map(|n| n.text.clone()));
        }
    }
    out
}

/// The names of a source's `override`s that a pipeline's `constants` go by (one with an `@id` goes by
/// that), as far as it can be read.
pub fn overrides(source: &str) -> Vec<String> {
    let toks = tokenize(source).unwrap_or_default();
    let mut out = Vec::new();
    let mut id = false;
    for (k, t) in toks.iter().enumerate() {
        match t.text.as_str() {
            "id" if k > 0 && toks[k - 1].text == "@" => id = true,
            "override" => {
                let name = toks.get(k + 1).filter(|_| !std::mem::take(&mut id));
                out.extend(name.map(|n| n.text.clone()));
            }
            _ => {}
        }
    }
    out
}

pub fn parse(source: &str) -> Result<Module> {
    Parser::new(source)?.module()
}
