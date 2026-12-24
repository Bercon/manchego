//! The WGSL printer: minimal (no comments, spaces only where tokens
//! would merge, shortest literals, only the parentheses WGSL's grammar needs: it forbids mixing
//! `&&` with `||`, `&` with `|`, shifts with arithmetic, relational operators with each other)
//! and pretty (one statement per line, indented). Both are checked by reparsing.

use crate::glsl::ast::{is_stmt_choice, module_eq, Id, Module, Node, Section};
use crate::glsl::parse::Result;
use crate::glsl::print::{format_literal, Tokens};
use crate::wgsl::parse::parse;

const PRIMARY: u8 = 100;
const UNARY: u8 = 90;
const MULT: u8 = 80;
const ADD: u8 = 70;
const SHIFT: u8 = 60;
const REL: u8 = 50;
const BITWISE: u8 = 40;
const LOGICAL: u8 = 30;

pub fn op_level(op: &str) -> u8 {
    match op {
        "*" | "/" | "%" => MULT,
        "+" | "-" => ADD,
        "<<" | ">>" => SHIFT,
        "<" | ">" | "<=" | ">=" | "==" | "!=" => REL,
        "&" | "|" | "^" => BITWISE,
        "&&" | "||" => LOGICAL,
        _ => panic!("not a WGSL binary operator: {op}"),
    }
}

pub fn level(m: &Module, e: Id) -> u8 {
    match m.node(m.active(e)) {
        Node::Binary { op, .. } => op_level(op),
        Node::Unary { .. } => UNARY,
        _ => PRIMARY,
    }
}

/// Can child be printed without parentheses as an operand of parent_op?
pub fn child_ok(m: &Module, parent_op: &str, child: Id, right: bool) -> bool {
    let lvl = level(m, child);
    let cop = match m.node(m.active(child)) {
        Node::Binary { op, .. } => Some(*op),
        _ => None,
    };
    match op_level(parent_op) {
        MULT => lvl >= UNARY || (!right && lvl == MULT),
        ADD => lvl >= MULT || (!right && lvl == ADD),
        SHIFT => lvl >= UNARY,
        REL => lvl >= SHIFT,
        BITWISE => lvl >= UNARY || (!right && cop == Some(parent_op)),
        LOGICAL => lvl >= REL || (!right && cop == Some(parent_op)),
        _ => unreachable!(),
    }
}

/// The length of the attributes at the start of a declaration kind (`@group(0)@binding(1)var`).
pub fn attrs_len(kind: &str) -> usize {
    let b = kind.as_bytes();
    let mut i = 0;
    while i < b.len() && b[i] == b'@' {
        i += 1;
        while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
            i += 1;
        }
        if i < b.len() && b[i] == b'(' {
            i += kind[i..].find(')').map_or(b.len() - i, |k| k + 1);
        }
    }
    i
}

pub struct Printer<'a> {
    pub out: Tokens<'a>,
    pretty: bool,
    indent: usize,
}

impl<'a> Printer<'a> {
    pub fn new(pretty: bool) -> Printer<'a> {
        Printer { out: Tokens::default(), pretty, indent: 0 }
    }

    /// The minimal print with holes for the names (Tokens::hole_of).
    pub fn with_holes(hole_of: &'a [u32]) -> Printer<'a> {
        Printer { out: Tokens::with_holes(hole_of), pretty: false, indent: 0 }
    }

    fn emit(&mut self, t: &str) {
        self.out.push(t);
    }

    fn nl(&mut self) {
        if self.pretty {
            self.out.push(&format!("\n{}", "    ".repeat(self.indent)));
        }
    }

    /// A binary or assignment operator: spaced in the pretty print.
    fn op(&mut self, o: &str) {
        if self.pretty {
            self.out.push(&format!(" {o} "));
        } else {
            self.emit(o);
        }
    }

    fn comma(&mut self) {
        self.emit(if self.pretty { ", " } else { "," });
    }

    fn colon(&mut self) {
        self.emit(if self.pretty { ": " } else { ":" });
    }

    /// Attributes (`@group(0)@binding(1)`), a space after each in the pretty print.
    fn attrs(&mut self, a: &str) {
        if a.is_empty() {
            return;
        }
        if self.pretty {
            let spaced = a.replace(")@", ") @");
            self.out.push(&format!("{spaced} "));
            // keep a word after a bare attribute (`@compute fn`) apart
        } else {
            self.emit(a);
        }
    }

    /// A declaration kind: attributes, then the keyword with its template (`var<storage,read_write>`).
    fn kind(&mut self, kind: &str) {
        if kind.is_empty() {
            self.emit("var");
            return;
        }
        let (attrs, word) = kind.split_at(attrs_len(kind));
        self.attrs(attrs);
        self.emit(word);
    }

    fn ty(&mut self, m: &Module, t: Id) {
        let (name, attrs) = m.type_key(t);
        self.attrs(attrs);
        if self.pretty {
            self.out.push(&name.replace(',', ", "));
        } else {
            self.out.push_name(m, t, name);
        }
    }

    pub fn module(&mut self, m: &Module, decls: &[Id]) {
        for &d in decls {
            self.nl();
            self.decl(m, d);
        }
    }

    pub fn decl(&mut self, m: &Module, d: Id) {
        match m.node(d) {
            Node::Struct { name, members, .. } => {
                self.emit("struct");
                self.out.push_name(m, d, name);
                self.emit("{");
                self.indent += 1;
                for (k, &mbr) in members.iter().enumerate() {
                    if k > 0 {
                        self.emit(",");
                    }
                    self.nl();
                    let Node::Param { qual, name, ty } = m.node(mbr) else { unreachable!() };
                    self.attrs(qual);
                    self.out.push_name(m, mbr, name);
                    self.colon();
                    self.ty(m, *ty);
                }
                self.indent -= 1;
                self.nl();
                self.emit("}");
            }
            Node::Function { ret, name, params, body, attrs, .. } => {
                self.attrs(attrs);
                self.emit("fn");
                self.out.push_name(m, d, name);
                self.emit("(");
                for (k, &p) in params.iter().enumerate() {
                    if k > 0 {
                        self.comma();
                    }
                    let Node::Param { qual, name, ty } = m.node(p) else { unreachable!() };
                    self.attrs(qual);
                    self.out.push_name(m, p, name);
                    self.colon();
                    self.ty(m, *ty);
                }
                self.emit(")");
                if !m.type_name(*ret).is_empty() {
                    self.op("->");
                    self.ty(m, *ret);
                }
                if self.pretty {
                    self.emit(" ");
                }
                self.block(m, *body);
            }
            Node::VarDecl { .. } => {
                self.var_decl(m, d);
                self.emit(";");
            }
            n => panic!("not a WGSL module declaration: {n:?}"),
        }
    }

    fn var_decl(&mut self, m: &Module, d: Id) {
        let Node::VarDecl { kind, name, ty, init, .. } = m.node(d) else { unreachable!() };
        if *kind == "alias" {
            self.emit("alias");
            self.out.push_name(m, d, name);
            self.op("=");
            self.ty(m, *ty);
            return;
        }
        self.kind(kind);
        self.out.push_name(m, d, name);
        if !m.type_name(*ty).is_empty() {
            self.colon();
            self.ty(m, *ty);
        }
        if let Some(i) = init {
            self.op("=");
            self.expr(m, *i, false);
        }
    }

    fn block(&mut self, m: &Module, b: Id) {
        let Node::Block { stmts, .. } = m.node(b) else { unreachable!() };
        self.emit("{");
        self.indent += 1;
        for &s in stmts.iter().filter(|&&s| !m.gone(s)) {
            self.nl();
            self.stmt(m, s);
        }
        self.indent -= 1;
        self.nl();
        self.emit("}");
    }

    /// A body: always braced in WGSL; a Block or a single statement (from a pass) gets braces.
    fn body(&mut self, m: &Module, b: Id) {
        if self.pretty {
            self.emit(" ");
        }
        if matches!(m.node(b), Node::Block { .. }) {
            self.block(m, b);
        } else {
            self.emit("{");
            self.stmt(m, b);
            self.emit("}");
        }
    }

    /// A statement's condition: `(c)` with Module::cond_parens, else bare.
    fn cond(&mut self, m: &Module, c: Id) {
        if m.cond_parens {
            self.emit("(");
            self.expr(m, c, false);
            self.emit(")");
        } else {
            self.expr(m, c, false);
        }
    }

    pub fn stmt(&mut self, m: &Module, s: Id) {
        match m.node(s) {
            Node::Mark { .. } => {}
            // a statement ALTERNATIVE: its active option inline (pretty: the others as comments)
            Node::Choice { options, hidden } if is_stmt_choice(m, s) => {
                let Node::Block { stmts, .. } = m.node(options[0]) else { unreachable!() };
                for (k, &x) in stmts.iter().filter(|&&x| !m.gone(x)).enumerate() {
                    if k > 0 {
                        self.nl();
                    }
                    self.stmt(m, x);
                }
                if self.pretty && !hidden {
                    for &o in &options[1..] {
                        let Node::Block { stmts, .. } = m.node(o) else { unreachable!() };
                        let mut p = Printer::new(true);
                        p.indent = self.indent;
                        for &x in stmts {
                            p.nl();
                            p.stmt(m, x);
                        }
                        self.nl();
                        let t = format!("/*| {} */", p.out.text().trim_start());
                        self.out.push(&t);
                    }
                }
            }
            Node::Block { .. } => self.block(m, s),
            Node::If { cond, then, other } => {
                self.emit("if");
                self.space_in_pretty();
                self.cond(m, *cond);
                self.body(m, *then);
                if let Some(o) = other {
                    self.space_in_pretty();
                    self.emit("else");
                    if matches!(m.node(*o), Node::If { .. }) {
                        self.space_in_pretty();
                        self.stmt(m, *o);
                    } else {
                        self.body(m, *o);
                    }
                }
            }
            Node::For { init, cond, update, body } => {
                self.emit("for");
                self.space_in_pretty();
                self.emit("(");
                if let [i] = init.as_slice() {
                    self.simple(m, *i);
                } else if init.len() > 1 {
                    panic!("a WGSL for declares one variable");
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
                self.body(m, *body);
            }
            Node::While { cond, body } => {
                self.emit("while");
                self.space_in_pretty();
                self.cond(m, *cond);
                self.body(m, *body);
            }
            Node::Loop { body, continuing } => {
                self.emit("loop");
                if self.pretty {
                    self.emit(" ");
                }
                let Node::Block { stmts, .. } = m.node(*body) else { unreachable!() };
                self.emit("{");
                self.indent += 1;
                for &x in stmts {
                    self.nl();
                    self.stmt(m, x);
                }
                if let Some(c) = continuing {
                    self.nl();
                    self.emit("continuing");
                    if self.pretty {
                        self.emit(" ");
                    }
                    self.block(m, *c);
                }
                self.indent -= 1;
                self.nl();
                self.emit("}");
            }
            Node::BreakIf { cond } => {
                self.emit("break");
                self.emit("if");
                self.space_in_pretty();
                self.expr(m, *cond, false);
                self.emit(";");
            }
            Node::Switch { expr, body } => {
                self.emit("switch");
                self.space_in_pretty();
                self.cond(m, *expr);
                if self.pretty {
                    self.emit(" ");
                }
                self.switch_body(m, *body);
            }
            Node::Case { .. } => panic!("a WGSL case label outside a switch body"),
            Node::Return { expr } => {
                self.emit("return");
                if let Some(e) = expr {
                    self.space_in_pretty();
                    self.expr(m, *e, false);
                }
                self.emit(";");
            }
            Node::Keyword { word } => {
                self.emit(word);
                self.emit(";");
            }
            _ => {
                self.simple(m, s);
                self.emit(";");
            }
        }
    }

    fn space_in_pretty(&mut self) {
        if self.pretty {
            self.emit(" ");
        }
    }

    /// A switch body: each run of labels with the statements up to the next label, as a clause
    /// (`case 1,2{...}`, `default{...}`, `case 3,default{...}`).
    fn switch_body(&mut self, m: &Module, body: Id) {
        let Node::Block { stmts, .. } = m.node(body) else { unreachable!() };
        self.emit("{");
        self.indent += 1;
        let mut k = 0;
        while k < stmts.len() {
            let mut labels = Vec::new();
            while k < stmts.len() && matches!(m.node(stmts[k]), Node::Case { .. }) {
                labels.push(stmts[k]);
                k += 1;
            }
            let start = k;
            while k < stmts.len() && !matches!(m.node(stmts[k]), Node::Case { .. }) {
                k += 1;
            }
            let rest = &stmts[start..k];
            self.nl();
            let values: Vec<Option<Id>> = labels
                .iter()
                .map(|&l| match m.node(l) {
                    Node::Case { value } => *value,
                    _ => unreachable!(),
                })
                .collect();
            assert!(!values.is_empty(), "WGSL switch statements before the first label");
            if values.len() == 1 && values[0].is_none() {
                self.emit("default");
            } else {
                self.emit("case");
                self.space_in_pretty();
                for (j, v) in values.iter().enumerate() {
                    if j > 0 {
                        self.comma();
                    }
                    match v {
                        Some(e) => self.expr(m, *e, false),
                        None => self.emit("default"),
                    }
                }
            }
            if self.pretty {
                self.emit(" ");
            }
            if let [b] = rest
                && matches!(m.node(*b), Node::Block { .. })
            {
                self.block(m, *b);
            } else {
                self.emit("{");
                self.indent += 1;
                for &x in rest {
                    self.nl();
                    self.stmt(m, x);
                }
                self.indent -= 1;
                self.nl();
                self.emit("}");
            }
        }
        self.indent -= 1;
        self.nl();
        self.emit("}");
    }

    fn simple(&mut self, m: &Module, s: Id) {
        match m.node(s) {
            Node::VarDecl { .. } => self.var_decl(m, s),
            Node::Assign { lhs, op, rhs } => {
                self.expr(m, *lhs, false);
                self.op(op);
                self.expr(m, *rhs, false);
            }
            Node::IncDec { lhs, op, .. } => {
                self.expr(m, *lhs, false);
                self.emit(op);
            }
            Node::CallStmt { call } => self.expr(m, *call, false),
            n => panic!("not a WGSL simple statement: {n:?}"),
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
            Node::Literal(lit) => self.out.push(&format_literal(lit)),
            Node::Ident { name } => self.out.push_name(m, e, name),
            Node::Unary { op, expr } => {
                self.emit(op);
                self.expr(m, *expr, level(m, *expr) < UNARY);
            }
            Node::Binary { op, left, right } => {
                self.expr(m, *left, !child_ok(m, op, *left, false));
                self.op(op);
                self.expr(m, *right, !child_ok(m, op, *right, true));
            }
            Node::Call { callee, args } => {
                self.out.push_name(m, *callee, m.type_name(*callee));
                self.emit("(");
                for (k, &a) in args.iter().enumerate() {
                    if k > 0 {
                        self.comma();
                    }
                    // `f(a<b,c>d)` would read as a template list: a `<` comparison that isn't the
                    // last argument keeps its parentheses
                    let lt = matches!(m.node(m.active(a)), Node::Binary { op: "<" | "<=", .. });
                    self.expr(m, a, lt && k + 1 < args.len());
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
                self.out.push_name(m, e, name);
            }
            Node::Choice { options, hidden } => {
                if !self.pretty || *hidden {
                    self.expr(m, options[0], false);
                    return;
                }
                self.emit("(");
                self.expr(m, options[0], false);
                for &o in &options[1..] {
                    let mut p = Printer::new(true);
                    p.expr(m, o, false);
                    let t = format!(" /*| {} */", p.out.text());
                    self.out.push(&t);
                }
                self.emit(")");
            }
            n => panic!("not a WGSL expression: {n:?}"),
        }
    }
}

/// The directives of `section` (None: of every part), in order.
pub fn directives(m: &Module, section: Option<Section>) -> impl Iterator<Item = &str> {
    m.info.directives.iter().filter(move |(s, _)| section.is_none_or(|x| x == *s)).map(|(_, d)| d.as_str())
}

/// The minimal print of the declarations `decls` of m (with the directives of `section`, all for
/// None), unchecked.
pub fn print_decls(m: &Module, decls: &[Id], section: Option<Section>) -> String {
    let mut p = Printer::new(false);
    for d in directives(m, section) {
        p.out.push(d);
    }
    p.module(m, decls);
    p.out.into_text().text
}

fn sub_module(m: &Module, decls: &[Id]) -> Module {
    let mut sub = Module { lang: m.lang, ..Module::default() };
    sub.decls = decls.iter().map(|&d| sub.import(m, d)).collect();
    sub
}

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

/// The minimal print, checked: it reads back as the same tree.
pub fn print_module(m: &Module, decls: &[Id], section: Option<Section>, check: bool) -> Result<String> {
    let text = print_decls(m, decls, section);
    if !check {
        return Ok(text);
    }
    let reparsed = parse(&text)?;
    if !module_eq(&sub_module(m, decls), &reparsed, true) {
        return Err(format!("WGSL round trip changed the tree (printer bug){}", difference(&sub_module(m, decls), &reparsed)));
    }
    if text.split(|c: char| !c.is_alphanumeric() && c != '_').any(|w| w.starts_with("__")) {
        return Err("WGSL: a name starting with __ in the output".to_string());
    }
    Ok(text)
}

/// One statement per line, indented; checked like the minimal print.
pub fn print_module_pretty(m: &Module, decls: &[Id], section: Option<Section>) -> Result<String> {
    let mut p = Printer::new(true);
    for d in directives(m, section) {
        p.out.push(d);
        p.out.push("\n");
    }
    p.module(m, decls);
    let text = p.out.text().trim_start().to_string() + "\n";
    // the inactive alternatives are comments here
    let mut plain = text.clone();
    while let Some(k) = plain.find(" /*|") {
        let end = plain[k..].find("*/").map_or(plain.len(), |e| k + e + 2);
        plain.replace_range(k..end, "");
    }
    let reparsed = parse(&plain)?;
    if !module_eq(&sub_module(m, decls), &reparsed, true) {
        return Err(format!("WGSL pretty print changed the tree (printer bug){}", difference(&sub_module(m, decls), &reparsed)));
    }
    Ok(text)
}
