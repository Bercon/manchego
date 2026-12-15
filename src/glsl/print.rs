//! The GLSL printer: minimal (no comments, spaces only where tokens would merge, shortest
//! literals, parentheses only where precedence needs them, braces only where needed, adjacent
//! declarations of one type merged) and pretty (one statement per line, indented). Both are
//! checked by reparsing (round trip).

use crate::glsl::ast::{flat_stmts, is_stmt_choice, module_eq, Id, Literal, Module, Node};
use crate::glsl::parse::{binary_level, parse, strip_comments, Result, ASSIGN, BUILTIN_VARIABLES, COMMA, PRIMARY, TERNARY, UNARY};
use std::collections::HashMap;

/// The shortest spelling of a literal (0.5 -> .5, 2.0 -> 2., 0.0001 -> 1e-4).
pub fn format_literal(lit: &Literal) -> String {
    if let Some(h) = &lit.hex_text {
        return h.clone();
    }
    if !lit.is_float {
        return lit.value.int_string();
    }
    if lit.value.is_zero() {
        return "0.".to_string();
    }
    let (digits, exp) = lit.value.digits_exp();
    let n = digits.len() as i64;
    let mut candidates = Vec::with_capacity(3);
    if exp >= 0 {
        candidates.push(format!("{digits}{}.", "0".repeat(exp as usize)));
    } else if -exp >= n {
        candidates.push(format!(".{}{digits}", "0".repeat((-exp - n) as usize)));
    } else {
        let k = (n + exp) as usize;
        candidates.push(format!("{}.{}", &digits[..k], &digits[k..]));
    }
    let sci = exp + n - 1;
    candidates.push(format!("{}{}e{sci}", &digits[..1], if n > 1 { format!(".{}", &digits[1..]) } else { String::new() }));
    candidates.push(format!("{digits}e{exp}"));
    // min(key=len): the first of the shortest
    let mut best = candidates[0].clone();
    for c in &candidates[1..] {
        if c.len() < best.len() {
            best = c.clone();
        }
    }
    best
}

/// An expression's precedence level (Choices followed to the active option).
pub fn level(m: &Module, e: Id) -> u8 {
    match m.node(m.active(e)) {
        Node::Binary { op, .. } => binary_level(op).unwrap(),
        Node::Ternary { .. } => TERNARY,
        Node::Unary { .. } | Node::IncDec { prefix: true, .. } => UNARY,
        Node::Assign { .. } => ASSIGN,
        Node::Comma { .. } => COMMA,
        _ => PRIMARY,
    }
}

/// Whether two module declarations / statements merge into one declaration statement: both
/// VarDecls with the same qualifiers and type.
fn merges(m: &Module, a: Id, b: Id) -> bool {
    match (m.node(a), m.node(b)) {
        (Node::VarDecl { kind: k1, ty: t1, .. }, Node::VarDecl { kind: k2, ty: t2, .. }) => {
            k1 == k2 && m.type_key(*t1) == m.type_key(*t2)
        }
        _ => false,
    }
}

/// Whether a body can be printed as a comma body: two or more expression statements.
pub fn comma_allowed(m: &Module, b: Id) -> bool {
    let Node::Block { stmts, .. } = m.node(b) else { return false };
    stmts.len() > 1 && stmts.iter().all(|&s| matches!(m.node(s), Node::Assign { .. } | Node::IncDec { .. } | Node::CallStmt { .. }))
}

pub fn is_comma_body(m: &Module, b: Id) -> bool {
    matches!(m.node(b), Node::Block { comma: true, .. }) && comma_allowed(m, b)
}

fn ends_without_else(m: &Module, mut s: Id) -> bool {
    loop {
        match m.node(s) {
            Node::If { other: Some(o), .. } if matches!(m.node(*o), Node::If { .. }) => s = *o,
            Node::If { other, .. } => return other.is_none(),
            _ => unreachable!(),
        }
    }
}

pub struct Printer<'a> {
    pub out: Vec<String>,
    pretty: bool,
    indent: usize,
    comments: Option<&'a HashMap<Id, String>>,
}

impl<'a> Printer<'a> {
    pub fn new(pretty: bool, comments: Option<&'a HashMap<Id, String>>) -> Printer<'a> {
        Printer { out: Vec::with_capacity(4096), pretty, indent: 0, comments }
    }

    fn emit(&mut self, t: &str) {
        self.out.push(t.to_string());
    }
    fn nl(&mut self) {
        if self.pretty {
            self.out.push(format!("\n{}", "    ".repeat(self.indent)));
        }
    }
    fn op(&mut self, o: &str) {
        if self.pretty {
            self.out.push(format!(" {o} "));
        } else {
            self.emit(o);
        }
    }
    fn comma(&mut self) {
        self.emit(if self.pretty { ", " } else { "," });
    }

    pub fn module(&mut self, m: &Module, decls: &[Id]) {
        for (k, &d) in decls.iter().enumerate() {
            if k > 0 && merges(m, decls[k - 1], d) {
                continue;
            }
            if k > 0 {
                self.nl();
                if self.pretty && matches!(m.node(d), Node::Function { .. }) {
                    self.nl();
                }
            }
            if matches!(m.node(d), Node::VarDecl { .. }) {
                let mut run = vec![d];
                for &e in &decls[k + 1..] {
                    if !merges(m, d, e) {
                        break;
                    }
                    run.push(e);
                }
                self.decl_run(m, &run);
                self.emit(";");
            } else {
                if self.pretty
                    && let Some(c) = self.comments.and_then(|c| c.get(&d)) {
                        let line = format!("// {c}");
                        self.emit(&line);
                        self.nl();
                    }
                self.decl(m, d);
            }
        }
    }

    fn ty(&mut self, m: &Module, t: Id) {
        let (name, prec) = m.type_key(t);
        if !prec.is_empty() {
            self.emit(prec);
        }
        self.emit(name);
    }

    fn decl(&mut self, m: &Module, d: Id) {
        match m.node(d) {
            Node::Precision { precision, ty, .. } => {
                self.emit("precision");
                self.emit(precision);
                self.ty(m, *ty);
                self.emit(";");
            }
            Node::Struct { name, members, .. } => {
                self.emit("struct");
                self.emit(name);
                self.emit("{");
                self.indent += 1;
                let mut k = 0;
                while k < members.len() {
                    let ty_of = |id: Id| match m.node(id) {
                        Node::Param { ty, .. } => *ty,
                        _ => unreachable!(),
                    };
                    let first = members[k];
                    let mut run = vec![first];
                    while k + run.len() < members.len() && m.type_key(ty_of(members[k + run.len()])) == m.type_key(ty_of(first)) {
                        run.push(members[k + run.len()]);
                    }
                    self.nl();
                    self.ty(m, ty_of(first));
                    for (j, &mbr) in run.iter().enumerate() {
                        if j > 0 {
                            self.comma();
                        }
                        self.emit(m.name(mbr).unwrap());
                    }
                    self.emit(";");
                    k += run.len();
                }
                self.indent -= 1;
                self.nl();
                self.emit("}");
                self.emit(";");
            }
            Node::Function { ret, name, params, body, .. } => {
                self.ty(m, *ret);
                self.emit(name);
                self.emit("(");
                for (k, &p) in params.iter().enumerate() {
                    if k > 0 {
                        self.comma();
                    }
                    let Node::Param { qual, name, ty } = m.node(p) else { unreachable!() };
                    for q in qual.split_whitespace() {
                        self.emit(q);
                    }
                    self.ty(m, *ty);
                    self.emit(name);
                }
                self.emit(")");
                self.block(m, *body);
            }
            n => panic!("not a module declaration: {n:?}"),
        }
    }

    /// Declarations of the same qualifiers and type as one statement (without ';').
    fn decl_run(&mut self, m: &Module, run: &[Id]) {
        let Node::VarDecl { kind, ty, .. } = m.node(run[0]) else { unreachable!() };
        if !kind.is_empty() {
            self.emit(kind);
        }
        // an array's type is named `vec2[8]` and printed as `vec2 X[8]` (each declarator its own
        // size: `float a, b[2]`)
        let (tname, prec) = m.type_key(*ty);
        let elem = tname.find('[').map_or(tname, |k| &tname[..k]);
        if !prec.is_empty() {
            self.emit(prec);
        }
        self.emit(elem);
        for (k, &d) in run.iter().enumerate() {
            if k > 0 {
                self.comma();
            }
            let Node::VarDecl { name, init, ty, .. } = m.node(d) else { unreachable!() };
            let tname = m.type_name(*ty);
            let dims = tname.find('[').map_or("", |k| &tname[k..]);
            self.emit(name);
            if !dims.is_empty() {
                self.emit(dims);
            }
            if let Some(i) = init {
                self.op("=");
                self.expr(m, *i, level(m, *i) <= COMMA);
            }
        }
    }

    fn block(&mut self, m: &Module, b: Id) {
        let Node::Block { stmts, .. } = m.node(b) else { unreachable!() };
        self.emit("{");
        self.indent += 1;
        self.stmts(m, stmts);
        self.indent -= 1;
        self.nl();
        self.emit("}");
    }

    fn stmts(&mut self, m: &Module, stmts: &[Id]) {
        // statement #alternatives print their active option inline (pretty: and the others as comments)
        let flat;
        let stmts = if self.pretty {
            stmts
        } else {
            flat = flat_stmts(m, stmts);
            &flat
        };
        let mut k = 0;
        while k < stmts.len() {
            let s = stmts[k];
            self.nl();
            if matches!(m.node(s), Node::VarDecl { .. }) {
                let mut run = vec![s];
                while k + run.len() < stmts.len() && merges(m, s, stmts[k + run.len()]) {
                    run.push(stmts[k + run.len()]);
                }
                self.decl_run(m, &run);
                self.emit(";");
                k += run.len();
            } else {
                self.stmt(m, s);
                k += 1;
            }
        }
    }

    /// A sub-statement: without braces when it is one statement that allows it, or a comma body.
    fn body(&mut self, m: &Module, b: Id, before_else: bool) {
        let Node::Block { stmts, .. } = m.node(b) else { unreachable!() };
        let stmts = &flat_stmts(m, stmts);
        if is_comma_body(m, b) {
            self.indent += 1;
            self.nl();
            for (k, &s) in stmts.iter().enumerate() {
                if k > 0 {
                    self.comma();
                }
                self.simple(m, s);
            }
            self.emit(";");
            self.indent -= 1;
            return;
        }
        if stmts.len() == 1 {
            let s = stmts[0];
            let dangling = before_else && matches!(m.node(s), Node::If { .. }) && ends_without_else(m, s);
            if !matches!(m.node(s), Node::Block { .. } | Node::VarDecl { .. }) && !dangling {
                self.indent += 1;
                self.nl();
                self.stmt(m, s);
                self.indent -= 1;
                return;
            }
        }
        if self.pretty {
            self.emit(" ");
        }
        self.block(m, b);
    }

    fn keyword_paren(&mut self, word: &str) {
        if self.pretty {
            let t = format!("{word} (");
            self.emit(&t);
        } else {
            self.emit(word);
            self.emit("(");
        }
    }

    pub(crate) fn stmt(&mut self, m: &Module, s: Id) {
        match m.node(s) {
            Node::Mark { .. } => {}
            Node::Choice { options, hidden } if is_stmt_choice(m, s) => {
                let Node::Block { stmts, .. } = m.node(options[0]) else { unreachable!() };
                for (k, &x) in stmts.iter().enumerate() {
                    if k > 0 {
                        self.nl();
                    }
                    self.stmt(m, x);
                }
                if self.pretty && !hidden {
                    for &o in &options[1..] {
                        let Node::Block { stmts, .. } = m.node(o) else { unreachable!() };
                        let mut p = Printer::new(true, None);
                        p.indent = self.indent;
                        p.stmts(m, stmts);
                        self.nl();
                        let t = format!("/*| {} */", join(&p.out).trim_start());
                        self.out.push(t);
                    }
                }
            }
            // `a=1,b++;` among other statements
            Node::Block { stmts, .. } if is_comma_body(m, s) => {
                for (k, &x) in stmts.iter().enumerate() {
                    if k > 0 {
                        self.comma();
                    }
                    self.simple(m, x);
                }
                self.emit(";");
            }
            Node::Block { .. } => self.block(m, s),
            Node::If { cond, then, other } => {
                self.keyword_paren("if");
                self.expr(m, *cond, false);
                self.emit(")");
                self.body(m, *then, other.is_some());
                if let Some(o) = other {
                    self.nl();
                    self.emit("else");
                    if matches!(m.node(*o), Node::If { .. }) {
                        if self.pretty {
                            self.emit(" ");
                        }
                        self.stmt(m, *o);
                    } else {
                        self.body(m, *o, false);
                    }
                }
            }
            Node::For { init, cond, update, body } => {
                self.keyword_paren("for");
                match init.as_slice() {
                    [] => {}
                    [i] if !matches!(m.node(*i), Node::VarDecl { .. }) => self.simple(m, *i),
                    decls => self.decl_run(m, decls),
                }
                self.emit(if self.pretty { "; " } else { ";" });
                if let Some(c) = cond {
                    self.expr(m, *c, false);
                }
                self.emit(if self.pretty { "; " } else { ";" });
                if let Some(u) = update {
                    self.simple(m, *u);
                }
                self.emit(")");
                self.body(m, *body, false);
            }
            Node::While { cond, body } => {
                self.keyword_paren("while");
                self.expr(m, *cond, false);
                self.emit(")");
                self.body(m, *body, false);
            }
            Node::DoWhile { body, cond } => {
                self.emit("do");
                self.body(m, *body, false);
                self.nl();
                self.keyword_paren("while");
                self.expr(m, *cond, false);
                self.emit(");");
            }
            Node::Switch { expr, body } => {
                self.keyword_paren("switch");
                self.expr(m, *expr, false);
                self.emit(")");
                if self.pretty {
                    self.emit(" ");
                }
                self.block(m, *body);
            }
            Node::Case { value } => match value {
                Some(v) => {
                    self.emit("case");
                    self.expr(m, *v, false);
                    self.emit(":");
                }
                None => self.emit("default:"),
            },
            Node::Return { expr } => {
                self.emit("return");
                if let Some(e) = expr {
                    self.expr(m, *e, false);
                }
                self.emit(";");
            }
            Node::Keyword { word } => {
                self.emit(word);
                self.emit(";");
            }
            Node::VarDecl { .. } => {
                self.decl_run(m, &[s]);
                self.emit(";");
            }
            _ => {
                self.simple(m, s);
                self.emit(";");
            }
        }
    }

    fn simple(&mut self, m: &Module, s: Id) {
        match m.node(s) {
            Node::Assign { .. } | Node::IncDec { .. } => self.expr(m, s, false),
            Node::CallStmt { call } => self.expr(m, *call, false),
            n => panic!("not a simple statement: {n:?}"),
        }
    }

    pub fn expr(&mut self, m: &Module, e: Id, parens: bool) {
        if parens {
            self.emit("(");
            self.expr(m, e, false);
            self.emit(")");
            return;
        }
        match m.node(e) {
            Node::Literal(lit) => {
                let t = format_literal(lit);
                self.out.push(t);
            }
            Node::Ident { name } => self.emit(name),
            Node::Unary { op, expr } => {
                self.emit(op);
                self.expr(m, *expr, level(m, *expr) < UNARY);
            }
            Node::Binary { op, left, right } => {
                let lvl = binary_level(op).unwrap();
                self.expr(m, *left, level(m, *left) < lvl);
                self.op(op);
                self.expr(m, *right, level(m, *right) <= lvl);
            }
            Node::Ternary { cond, a, b } => {
                self.expr(m, *cond, level(m, *cond) <= TERNARY);
                self.op("?");
                // `c ? expression : assignment_expression`; a comma in the middle gets parentheses
                // all the same, an assignment on the right too (C reads `c?a:b=1` differently)
                self.expr(m, *a, level(m, *a) <= COMMA);
                self.op(":");
                self.expr(m, *b, level(m, *b) < TERNARY);
            }
            Node::Assign { lhs, op, rhs } => {
                self.expr(m, *lhs, level(m, *lhs) < PRIMARY);
                self.op(op);
                self.expr(m, *rhs, level(m, *rhs) < ASSIGN);
            }
            Node::IncDec { lhs, op, prefix: true } => {
                self.emit(op);
                self.expr(m, *lhs, level(m, *lhs) < UNARY);
            }
            Node::IncDec { lhs, op, prefix: false } => {
                self.expr(m, *lhs, level(m, *lhs) < PRIMARY);
                self.emit(op);
            }
            Node::Comma { left, right } => {
                self.expr(m, *left, level(m, *left) < COMMA);
                self.comma();
                self.expr(m, *right, level(m, *right) <= COMMA);
            }
            Node::Call { callee, args } => {
                self.emit(m.type_name(*callee));
                self.emit("(");
                for (k, &a) in args.iter().enumerate() {
                    if k > 0 {
                        self.comma();
                    }
                    self.expr(m, a, level(m, a) <= COMMA);
                }
                self.emit(")");
            }
            Node::Index { expr, index } => {
                self.expr(m, *expr, level(m, *expr) < PRIMARY);
                self.emit("[");
                self.expr(m, *index, false);
                self.emit("]");
            }
            Node::Member { expr, name } => {
                let p = level(m, *expr) < PRIMARY || matches!(m.node(m.active(*expr)), Node::Literal(_));
                self.expr(m, *expr, p);
                self.emit(".");
                self.emit(name);
            }
            Node::Choice { options, hidden } => {
                if !self.pretty || *hidden {
                    self.expr(m, options[0], false);
                    return;
                }
                // parenthesized so the comments bind to this expression only
                self.emit("(");
                self.expr(m, options[0], false);
                for &o in &options[1..] {
                    let mut p = Printer::new(true, None);
                    p.expr(m, o, false);
                    let t = format!(" /*| {} */", join(&p.out));
                    self.out.push(t);
                }
                self.emit(")");
            }
            n => panic!("not an expression: {n:?}"),
        }
    }
}

const OP_CHARS: &str = "-+*/%&|^~!<>=";
const MULTI_OPS: &[&str] = &[
    ">>=", "<<=", "&&", "||", "^^", "==", "!=", "<=", ">=", "<<", ">>", "++", "--", "+=", "-=", "*=", "/=", "%=", "&=",
    "|=", "^=", "//", "/*",
];

fn word_char(c: char) -> bool {
    // '.' counts as part of a word for number literals (".5", "2.")
    c.is_alphanumeric() || c == '_' || c == '.'
}

/// The tokens joined, with a space only where adjacent tokens would merge.
pub fn join<S: AsRef<str>>(tokens: &[S]) -> String {
    let mut out = String::with_capacity(tokens.iter().map(|t| t.as_ref().len()).sum::<usize>() + 64);
    let mut prev: &str = "";
    for t in tokens {
        let t = t.as_ref();
        if !prev.is_empty() && t != "." && prev != "." {
            let b = t.chars().next().unwrap();
            let a = prev.chars().next_back().unwrap();
            if b != ' ' && b != '\n' && a != ' ' && a != '\n' {
                let need = (word_char(a) && word_char(b))
                    || (OP_CHARS.contains(a) && OP_CHARS.contains(b) && {
                        let ab: String = [a, b].iter().collect();
                        MULTI_OPS.iter().any(|op| op.starts_with(&ab))
                    });
                if need {
                    out.push(' ');
                }
            }
        }
        out.push_str(t);
        prev = t;
    }
    out
}

/// The minimal print of the declarations `decls` of m, unchecked (the search's cost function).
pub fn print_decls(m: &Module, decls: &[Id]) -> String {
    let mut p = Printer::new(false, None);
    p.module(m, decls);
    join(&p.out)
}

/// Where a reparsed module differs from the printed one, for the error message.
fn difference(a: &Module, b: &Module) -> String {
    if a.decls.len() != b.decls.len() {
        return format!(": {} declarations printed, {} read back", a.decls.len(), b.decls.len());
    }
    a.decls
        .iter()
        .zip(&b.decls)
        .find_map(|(&x, &y)| crate::glsl::ast::tree_difference(a, x, b, y, true))
        .map_or(String::new(), |(x, y)| format!(":\n  printed {x}\n  read    {y}"))
}

fn sub_module(m: &Module, decls: &[Id]) -> Module {
    let mut sub = Module::default();
    sub.decls = decls.iter().map(|&d| sub.import(m, d)).collect();
    sub
}

/// Names the output may not use: \b(\w*__\w*|gl_\w*) that aren't builtin variables.
fn reserved_names(text: &str) -> Vec<String> {
    let mut found = std::collections::BTreeSet::new();
    let mut word = String::new();
    for c in text.chars().chain(std::iter::once(' ')) {
        if c.is_alphanumeric() || c == '_' {
            word.push(c);
            continue;
        }
        if !word.is_empty() {
            // the regex finds the first match in the word: gl_ anywhere at a word start, or a
            // word containing __ (whole word)
            if word.contains("__") || (word.starts_with("gl_") && !BUILTIN_VARIABLES.contains(&word.as_str())) {
                found.insert(word.clone());
            }
            word.clear();
        }
    }
    found.into_iter().filter(|w| !BUILTIN_VARIABLES.contains(&w.as_str())).collect()
}

/// The minimal print; check: reparse and compare, and no reserved names.
pub fn print_module(m: &Module, decls: &[Id], check: bool) -> Result<String> {
    let text = print_decls(m, decls);
    if !check {
        return Ok(text);
    }
    let reparsed = parse(&text)?;
    if !module_eq(&sub_module(m, decls), &reparsed, true) {
        return Err(format!("GLSL round trip changed the tree (printer bug){}", difference(&sub_module(m, decls), &reparsed)));
    }
    let reserved = reserved_names(&text);
    if !reserved.is_empty() {
        return Err(format!("GLSL: reserved identifiers (__ or gl_) in the output: {:?}", &reserved[..reserved.len().min(5)]));
    }
    Ok(text)
}

/// The pretty print: one statement per line, indented; comments: {declaration: text}
/// printed as a // line above that declaration.
pub fn print_module_pretty(m: &Module, decls: &[Id], comments: Option<&HashMap<Id, String>>) -> Result<String> {
    let mut p = Printer::new(true, comments);
    p.module(m, decls);
    let text = join(&p.out) + "\n";
    let reparsed = parse(&strip_comments(&text, false))?;
    if !module_eq(&sub_module(m, decls), &reparsed, true) {
        return Err(format!("GLSL pretty print changed the tree (printer bug){}", difference(&sub_module(m, decls), &reparsed)));
    }
    Ok(text)
}
