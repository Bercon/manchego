//! The GLSL parser (GLSL ES 1.00 expressions in full: assignments,
//! ++ / -- and the comma operator inside expressions too; the declarations and statements the
//! intros use, anything else is an error). Errors are strings.
//!
//! GLSL ES 3.00 (WebGL 2) is parsed by the same code: its builtins, types and keywords are in the
//! lists of words.rs too (a superset: none is short enough to change the generated names), and module
//! `in` / `out` variables, `layout(location=N)` included, are declarations of their own kind.
//! The `#version` line is dropped; the page writes it (api.rs).
//!
//! Two things are written another way in the tree: an array's size is its value (`float a[N*2]` with
//! `const int N=4;` is `float a[8]`), and a struct declared in a function stands in front of it, under
//! a name nothing else has (settle_local_structs).

mod preprocess;
mod scope;
mod tokens;
mod words;

pub use preprocess::{preprocess, strip_comments};
pub use scope::{Scope, settle_local_structs};
pub use tokens::{Kind, Tok, count, exponent, line_of, tokenize};
pub use words::{
    ASSIGN, ASSIGN_OPS, BUILTIN_FUNCTIONS, BUILTIN_TYPES, BUILTIN_VARIABLES, COMMA, KEYWORDS, PRIMARY, TERNARY, UNARY, binary_level,
    intern, is_builtin_type, is_io, is_writable,
};

use crate::glsl::ast::{INSTANCE, Id, Module, Node, intern_dyn};
use scope::{Int, Known, evaluate, local_struct_name};
use std::collections::{HashMap, HashSet};
use tokens::parse_literal;
use words::{
    BLOCK_LAYOUTS, DECL_QUALS, HIGHEST_BINARY, INTERPOLATION, IO_KINDS, LOWEST_BINARY, MATRIX_LAYOUTS, PARAM_QUALS, PRECISIONS, is_keyword,
    qualified_io,
};

pub type Result<T> = std::result::Result<T, String>;

pub struct Parser<'a> {
    toks: Vec<Tok>,
    i: usize,
    source: &'a str,
    /// the scopes around the current token, module scope first
    scopes: Vec<Scope>,
    /// the part (local_struct_name), and how many structs its functions declared so far
    part: usize,
    local_structs: usize,
    pub m: Module,
}

impl<'a> Parser<'a> {
    pub fn new(source: &'a str) -> Result<Parser<'a>> {
        Ok(Parser { toks: tokenize(source)?, i: 0, source, scopes: vec![Scope::new()], part: 0, local_structs: 0, m: Module::default() })
    }

    fn peek(&self, k: usize) -> &Tok {
        &self.toks[(self.i + k).min(self.toks.len() - 1)]
    }

    fn error<T>(&self, msg: &str) -> Result<T> {
        let tok = self.peek(0);
        Err(format!("GLSL line {} near {:?}: {msg}", line_of(self.source, tok.pos), tok.text))
    }

    fn at(&self, text: &str, k: usize) -> bool {
        let t = self.peek(k);
        t.text == text && matches!(t.kind, Kind::Op | Kind::Ident)
    }

    fn accept(&mut self, text: &str) -> bool {
        if self.at(text, 0) {
            self.i += 1;
            true
        } else {
            false
        }
    }

    fn expect(&mut self, text: &str) -> Result<()> {
        if !self.at(text, 0) {
            return self.error(&format!("expected {text:?}"));
        }
        self.i += 1;
        Ok(())
    }

    fn word(&mut self) -> Result<String> {
        if self.peek(0).kind != Kind::Ident {
            return self.error("expected a word");
        }
        self.i += 1;
        Ok(self.toks[self.i - 1].text.clone())
    }

    fn ident(&mut self) -> Result<String> {
        let t = self.peek(0);
        if t.kind != Kind::Ident || (is_keyword(&t.text) && !is_builtin_type(&t.text)) {
            return self.error("expected identifier");
        }
        self.i += 1;
        Ok(self.toks[self.i - 1].text.clone())
    }

    fn is_type(&self, k: usize) -> bool {
        let t = self.peek(k);
        t.kind == Kind::Ident && (is_builtin_type(&t.text) || PRECISIONS.contains(&t.text.as_str()) || self.names_struct(k))
    }

    /// Whether the word at k names a struct (common's may be unknown here): only a type has another
    /// word after it, or after its array size.
    fn names_struct(&self, k: usize) -> bool {
        let t = self.peek(k);
        t.kind == Kind::Ident && !is_keyword(&t.text) && self.peek(self.after_brackets(k + 1)).kind == Kind::Ident
    }

    /// The place after the `[...]` at k, k where there is none.
    fn after_brackets(&self, k: usize) -> usize {
        self.after_pair(k, "[", "]")
    }

    fn after_pair(&self, k: usize, open: &str, close: &str) -> usize {
        if !self.at(open, k) {
            return k;
        }
        let mut depth = 0;
        for i in k.. {
            if self.at(open, i) {
                depth += 1;
            } else if self.at(close, i) {
                depth -= 1;
            }
            if depth == 0 || self.peek(i).kind == Kind::Eof {
                return i + 1;
            }
        }
        unreachable!()
    }

    // -- scopes
    /// What the innermost declaration of a name in scope is.
    fn known(&self, name: &str) -> Option<&Known> {
        self.scopes.iter().rev().find_map(|s| s.get(name))
    }

    /// (A name declared twice in one scope, as two options of an alternative may, is no constant.)
    fn declare(&mut self, name: &str, what: Known) {
        let scope = self.scopes.last_mut().unwrap();
        let what = if scope.contains_key(name) { Known::Other } else { what };
        scope.insert(name.to_string(), what);
    }

    /// At a boundary of a statement alternative: what was declared since its start is only there
    /// with one of the options, so no constant from here on.
    fn end_option(&mut self, before: &HashSet<String>) -> Result<()> {
        let scope = self.scopes.last_mut().unwrap();
        for (_, what) in scope.iter_mut().filter(|(name, _)| !before.contains(*name)) {
            if matches!(what, Known::Struct(_)) {
                return self.error("a struct can't be declared in a statement alternative");
            }
            *what = Known::Other;
        }
        Ok(())
    }

    /// f in a scope of its own.
    fn scoped<T>(&mut self, f: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        self.scopes.push(Scope::new());
        let r = f(self);
        self.scopes.pop();
        r
    }

    /// The value of a constant int expression, None for any other.
    fn const_int(&self, e: Id) -> Option<Int> {
        evaluate(&self.m, e, &|name| match self.known(name) {
            Some(Known::Int(v)) => Some(*v),
            _ => None,
        })
    }

    /// A type's name in the tree.
    fn struct_name(&self, name: String) -> String {
        match self.known(&name) {
            Some(Known::Struct(new)) => new.clone(),
            _ => name,
        }
    }

    fn ty(&mut self) -> Result<Id> {
        let prec = if PRECISIONS.contains(&self.peek(0).text.as_str()) { intern(&self.peek(0).text.clone()) } else { "" };
        if !prec.is_empty() {
            self.i += 1;
        }
        let name = self.peek(0).text.clone();
        if !self.is_type(0) {
            return self.error("expected a type");
        }
        self.i += 1;
        let name = self.struct_name(name);
        Ok(self.m.add(Node::Type { name, precision: prec }))
    }

    /// `[N]` (Some("[N]")), `[]` (Some("[]")) or nothing (None). A size is a constant int expression.
    fn array_dims(&mut self) -> Result<Option<String>> {
        if !self.accept("[") {
            return Ok(None);
        }
        if self.accept("]") {
            return Ok(Some("[]".to_string()));
        }
        let e = self.ternary_expr()?;
        let n = match self.const_int(e) {
            Some(Int::Signed(n @ 1..)) => n as u32,
            Some(Int::Unsigned(n @ 1..)) => n,
            _ => return self.error("an array's size must be a positive constant made of integer literals and const ints"),
        };
        self.expect("]")?;
        if self.at("[", 0) {
            return self.error("arrays of arrays are not GLSL ES 3.00");
        }
        Ok(Some(format!("[{n}]")))
    }

    /// The type node `elem` as an array type (`vec2` + `[8]` -> `vec2[8]`).
    fn array_of(&mut self, elem: Id, dims: &str) -> Result<Id> {
        let Node::Type { name, precision } = self.m.node(elem).clone() else { unreachable!() };
        if name.contains('[') {
            return self.error("arrays of arrays are not GLSL ES 3.00");
        }
        Ok(self.m.add(Node::Type { name: format!("{name}{dims}"), precision }))
    }

    /// A type with an optional array size (`float[3]`): a parameter's, a member's, a return type.
    fn sized_ty(&mut self) -> Result<Id> {
        let t = self.ty()?;
        match self.array_dims()? {
            None => Ok(t),
            Some(d) if d == "[]" => self.error("this array needs a size"),
            Some(d) => self.array_of(t, &d),
        }
    }

    /// The number of tokens of a type at k (precision, name, array size), 0 when there is none.
    fn type_len(&self, k: usize) -> usize {
        let p = PRECISIONS.contains(&self.peek(k).text.as_str()) as usize;
        if !self.is_type(k + p) || (p == 1 && PRECISIONS.contains(&self.peek(k + 1).text.as_str())) {
            return 0;
        }
        self.after_brackets(k + p + 1) - k
    }

    // -- module
    /// The module, and what is declared at module scope.
    pub fn module(mut self) -> Result<(Module, Scope)> {
        let mut prototypes = false;
        while self.peek(0).kind != Kind::Eof {
            if self.accept("precision") {
                if !PRECISIONS.contains(&self.peek(0).text.as_str()) {
                    return self.error("expected a precision");
                }
                let prec = intern(&self.word()?);
                let ty = self.ty()?;
                let d = self.m.add(Node::Precision { precision: prec, ty, section: None });
                self.m.decls.push(d);
                self.expect(";")?;
            } else if self.at("struct", 0) {
                let ds = self.struct_decl()?;
                self.m.decls.extend(ds);
            } else if self.at_uniform_block() {
                let d = self.uniform_block()?;
                self.m.decls.push(d);
            } else if self.at("layout", 0)
                || ((self.at("in", 0) || self.at("out", 0)) && self.is_type(1))
                || INTERPOLATION.contains(&self.peek(0).text.as_str())
            {
                let kind = self.io_kind()?;
                let ds = self.declaration_of(kind)?;
                self.m.decls.extend(ds);
                self.expect(";")?;
            } else if self.type_len(0) > 0 && self.peek(self.type_len(0)).kind == Kind::Ident && self.at("(", self.type_len(0) + 1) {
                // a prototype (`float f(vec3 p);`) is dropped: the functions are put in an order
                // that needs none at the end
                if let Some(d) = self.function()? {
                    self.m.decls.push(d);
                } else {
                    prototypes = true;
                }
            } else {
                let ds = self.declaration()?;
                self.m.decls.extend(ds);
                self.expect(";")?;
            }
        }
        if prototypes {
            self.callees_first()?;
        }
        Ok((self.m, self.scopes.swap_remove(0)))
    }

    /// Move each function after the functions it calls (GLSL has no recursion, so there is such
    /// an order): what a prototype allowed, a call before the definition, without one.
    fn callees_first(&mut self) -> Result<()> {
        let m = &mut self.m;
        for _ in 0..m.decls.len() * m.decls.len() + 1 {
            let mut moved = false;
            for i in 0..m.decls.len() {
                let Node::Function { body, .. } = m.node(m.decls[i]) else { continue };
                let called: HashSet<&str> = crate::glsl::effects::walk(m, *body)
                    .into_iter()
                    .filter_map(|n| match m.node(n) {
                        Node::Call { callee, .. } => Some(m.type_name(*callee)),
                        _ => None,
                    })
                    .collect();
                let last = (i + 1..m.decls.len())
                    .rev()
                    .find(|&j| matches!(m.node(m.decls[j]), Node::Function { name, .. } if called.contains(name.as_str())));
                if let Some(j) = last {
                    let d = m.decls.remove(i);
                    m.decls.insert(j, d);
                    moved = true;
                    break;
                }
            }
            if !moved {
                return Ok(());
            }
        }
        Err("GLSL: recursive functions".to_string())
    }

    /// A struct, and the variables declared with it (`struct S{float a;} s;`). In a function the
    /// struct goes to the module's declarations, before the function's, and the variables are all
    /// that is returned.
    fn struct_decl(&mut self) -> Result<Vec<Id>> {
        self.expect("struct")?;
        let name = self.ident()?;
        let members = self.members(false)?;
        let mut out = Vec::new();
        if self.scopes.len() == 1 {
            self.declare(&name, Known::Other);
            out.push(self.m.add(Node::Struct { name: name.clone(), members, section: None }));
        } else {
            if self.scopes.last().unwrap().contains_key(&name) {
                return self.error(&format!("'{name}' declared twice in one scope"));
            }
            let new = local_struct_name(&name, self.part, self.local_structs);
            self.local_structs += 1;
            self.declare(&name, Known::Struct(new.clone()));
            let d = self.m.add(Node::Struct { name: new, members, section: None });
            self.m.decls.push(d);
        }
        if !self.at(";", 0) {
            // the variables: a declaration of the struct's type
            let at = self.i;
            self.toks.insert(at, Tok { kind: Kind::Ident, text: name, pos: self.toks[at].pos });
            out.extend(self.declaration_of("")?);
        }
        self.expect(";")?;
        Ok(out)
    }

    /// The members of a struct or a uniform block, in braces, as Params with a layout of their own in
    /// qual (`layout(row_major)mat4 m;`, only in a block).
    fn members(&mut self, block: bool) -> Result<Vec<Id>> {
        self.expect("{")?;
        let mut members = Vec::new();
        while !self.accept("}") {
            let mut layout = "";
            if block {
                layout = self.layout(MATRIX_LAYOUTS)?;
                self.accept("uniform");
            }
            let t = self.sized_ty()?;
            let mut first = true;
            loop {
                let mut ty = if first { t } else { self.m.deep_copy(t) };
                first = false;
                let n = self.ident()?;
                if let Some(d) = self.array_dims()? {
                    if d == "[]" {
                        return self.error("a member array needs a size");
                    }
                    ty = self.array_of(ty, &d)?;
                }
                members.push(self.m.add(Node::Param { qual: layout, name: n, ty }));
                if !self.accept(",") {
                    break;
                }
            }
            self.expect(";")?;
        }
        Ok(members)
    }

    /// `[layout(...)] uniform Name {`, or a default layout for the blocks after it, `layout(...) uniform;`.
    fn at_uniform_block(&self) -> bool {
        let k = if self.at("layout", 0) { self.after_pair(1, "(", ")") } else { 0 };
        self.at("uniform", k) && (self.at("{", k + 2) || self.at(";", k + 1))
    }

    fn uniform_block(&mut self) -> Result<Id> {
        let layout = self.layout(BLOCK_LAYOUTS)?;
        self.expect("uniform")?;
        if self.at(";", 0) {
            return self.error("a default layout is not supported: write it in front of each uniform block");
        }
        let name = self.ident()?;
        self.declare(&name, Known::Other);
        let members = self.members(true)?;
        if members.is_empty() {
            return self.error("a uniform block needs a member");
        }
        let instance = if self.at(";", 0) {
            for &mbr in &members {
                // names of the module, as uniforms of their own are
                let Node::Param { qual, name, ty } = self.m.node(mbr).clone() else { unreachable!() };
                self.declare(&name, Known::Other);
                let kind = if qual.is_empty() { "uniform" } else { intern_dyn(&format!("{qual}uniform")) };
                *self.m.node_mut(mbr) = Node::VarDecl { kind, name, ty, init: None, section: None, gone: false };
            }
            None
        } else {
            let variable = self.ident()?;
            self.declare(&variable, Known::Other);
            let mut ty = self.m.add(Node::Type { name: name.clone(), precision: "" });
            if let Some(d) = self.array_dims()? {
                if d == "[]" {
                    return self.error("this array needs a size");
                }
                ty = self.array_of(ty, &d)?;
            }
            Some(self.m.add(Node::VarDecl { kind: INSTANCE, name: variable, ty, init: None, section: None, gone: false }))
        };
        self.expect(";")?;
        Ok(self.m.add(Node::UniformBlock { layout, name, members, instance, section: None }))
    }

    /// `layout(a, b)` with these words, as it is printed, or "" where there is none.
    fn layout(&mut self, words: &[&str]) -> Result<&'static str> {
        if !self.accept("layout") {
            return Ok("");
        }
        self.expect("(")?;
        let mut all = Vec::new();
        loop {
            if !words.contains(&self.peek(0).text.as_str()) {
                return self.error(&format!("the layouts supported here are {}", words.join(", ")));
            }
            all.push(self.word()?);
            if !self.accept(",") {
                break;
            }
        }
        self.expect(")")?;
        Ok(intern_dyn(&format!("layout({})", all.join(","))))
    }

    /// A function definition, or None for a prototype.
    fn function(&mut self) -> Result<Option<Id>> {
        let ret = self.sized_ty()?;
        let name = self.ident()?;
        self.declare(&name, Known::Other);
        self.scoped(|p| p.function_after(ret, name))
    }

    /// The parameters and the body.
    fn function_after(&mut self, ret: Id, name: String) -> Result<Option<Id>> {
        self.expect("(")?;
        let mut params = Vec::new();
        if self.at("void", 0) && self.at(")", 1) {
            self.i += 1;
        }
        while !self.accept(")") {
            let mut qual = String::new();
            if self.accept("const") {
                qual.push_str("const");
            }
            if PARAM_QUALS.contains(&self.peek(0).text.as_str()) {
                let w = self.word()?;
                qual = format!("{qual} {w}").trim().to_string();
            }
            let mut ty = self.sized_ty()?;
            let n = self.ident()?;
            if let Some(d) = self.array_dims()? {
                if d == "[]" {
                    return self.error("a parameter array needs a size");
                }
                ty = self.array_of(ty, &d)?;
            }
            self.declare(&n, Known::Other);
            params.push(self.m.add(Node::Param { qual: intern(&qual), name: n, ty }));
            if !self.at(")", 0) {
                self.expect(",")?;
            }
        }
        if self.accept(";") {
            return Ok(None);
        }
        let body = self.block()?;
        Ok(Some(self.m.add(Node::Function { ret, name, params, body, section: None, attrs: "" })))
    }

    /// `[layout(location = N)] in|out` of a module declaration, as one of IO_KINDS.
    fn io_kind(&mut self) -> Result<&'static str> {
        let mut layout = String::new();
        if self.accept("layout") {
            self.expect("(")?;
            if self.word()? != "location" {
                return self.error("only layout(location = N) is supported");
            }
            self.expect("=")?;
            let n = self.peek(0).text.clone();
            if self.peek(0).kind != Kind::Int {
                return self.error("a location must be an integer literal");
            }
            self.i += 1;
            self.expect(")")?;
            layout = format!("layout(location={n})");
        }
        // flat / smooth, then centroid
        let mut interp = String::new();
        while INTERPOLATION.contains(&self.peek(0).text.as_str()) {
            interp.push_str(&self.word()?);
            interp.push(' ');
        }
        let dir = self.word()?;
        if dir != "in" && dir != "out" {
            return self.error("expected in or out");
        }
        let kind = format!("{layout}{dir}");
        let Some(k) = IO_KINDS.iter().find(|k| **k == kind) else {
            return self.error("locations 0 to 7 are supported");
        };
        if interp.is_empty() {
            return Ok(k);
        }
        Ok(qualified_io(format!("{layout}{interp}{dir}")))
    }

    /// [qualifier] type name [= init] {, name [= init]} (without the ';'). Each declarator gets
    /// its own copy of the type node. A uniform or an output may be an array, `uniform vec2 X[8]`,
    /// `out vec4 O[2]` (outputs at locations 0 and 1): its type node is named `vec2[8]`.
    fn declaration(&mut self) -> Result<Vec<Id>> {
        let kind = if DECL_QUALS.contains(&self.peek(0).text.as_str()) { intern(&self.word()?) } else { "" };
        self.declaration_of(kind)
    }

    fn declaration_of(&mut self, kind: &'static str) -> Result<Vec<Id>> {
        let t = self.ty()?;
        // `float[3] a, b`: every declarator an array of 3
        let shared = self.array_dims()?;
        let mut out = Vec::new();
        loop {
            let name = self.ident()?;
            let mut ty = if out.is_empty() { t } else { self.m.deep_copy(t) };
            let dims = match (shared.clone(), self.array_dims()?) {
                (Some(_), Some(_)) => return self.error("arrays of arrays are not GLSL ES 3.00"),
                (a, b) => a.or(b),
            };
            let init = if self.accept("=") { Some(self.assign_expr()?) } else { None };
            if let Some(mut d) = dims {
                if d == "[]" {
                    // an unsized array takes its size from its initializer, an array constructor
                    let n = init.and_then(|i| match self.m.node(i) {
                        Node::Call { callee, args } => {
                            let c = self.m.type_name(*callee);
                            if c.ends_with("[]") {
                                Some(args.len().to_string())
                            } else {
                                c.find('[').map(|k| c[k + 1..c.len() - 1].to_string())
                            }
                        }
                        _ => None,
                    });
                    match n {
                        Some(n) => d = format!("[{n}]"),
                        None => return self.error("an unsized array needs an array constructor as its initializer"),
                    }
                }
                ty = self.array_of(ty, &d)?;
            }
            let constant = kind == "const" && matches!(self.m.type_name(ty), "int" | "uint");
            let value = init.filter(|_| constant).and_then(|i| self.const_int(i));
            self.declare(&name, value.map_or(Known::Other, Known::Int));
            out.push(self.m.add(Node::VarDecl { kind, name, ty, init, section: None, gone: false }));
            if !self.accept(",") {
                return Ok(out);
            }
        }
    }

    // -- statements
    fn block(&mut self) -> Result<Id> {
        self.expect("{")?;
        let stmts = self.scoped(|p| {
            let mut stmts = Vec::new();
            // per statement alternative what was declared before it
            let mut before: HashMap<String, HashSet<String>> = HashMap::new();
            while !p.accept("}") {
                if p.at("__alt__", 0) {
                    // `__alt__(group, boundary)`
                    match before.get(&p.peek(2).text) {
                        Some(names) => p.end_option(names)?,
                        None => {
                            let names = p.scopes.last().unwrap().keys().cloned().collect();
                            before.insert(p.peek(2).text.clone(), names);
                        }
                    }
                }
                stmts.extend(p.statement()?);
            }
            Ok(stmts)
        })?;
        Ok(self.m.add(Node::Block { stmts, comma: false }))
    }

    fn body(&mut self) -> Result<Id> {
        if self.at("{", 0) {
            return self.block();
        }
        let stmts = self.scoped(|p| p.statement())?;
        if stmts.len() == 1 && matches!(self.m.node(stmts[0]), Node::Block { comma: true, .. }) {
            return Ok(stmts[0]);
        }
        Ok(self.m.add(Node::Block { stmts, comma: false }))
    }

    fn statement(&mut self) -> Result<Vec<Id>> {
        if self.at("{", 0) {
            return Ok(vec![self.block()?]);
        }
        if self.at("if", 0) {
            return Ok(vec![self.if_stmt()?]);
        }
        if self.accept("for") {
            return Ok(vec![self.scoped(|p| p.for_stmt())?]);
        }
        if self.accept("do") {
            let body = self.body()?;
            self.expect("while")?;
            self.expect("(")?;
            let cond = self.expr()?;
            self.expect(")")?;
            self.expect(";")?;
            return Ok(vec![self.m.add(Node::DoWhile { body, cond })]);
        }
        if self.accept("switch") {
            self.expect("(")?;
            let expr = self.expr()?;
            self.expect(")")?;
            // the body: statements and the case / default labels between them
            self.expect("{")?;
            let stmts = self.scoped(|p| p.switch_stmts())?;
            let body = self.m.add(Node::Block { stmts, comma: false });
            return Ok(vec![self.m.add(Node::Switch { expr, body })]);
        }
        if self.accept("while") {
            self.expect("(")?;
            let cond = self.expr()?;
            self.expect(")")?;
            let body = self.body()?;
            return Ok(vec![self.m.add(Node::While { cond, body })]);
        }
        if self.accept("return") {
            let e = if self.at(";", 0) { None } else { Some(self.expr()?) };
            self.expect(";")?;
            return Ok(vec![self.m.add(Node::Return { expr: e })]);
        }
        if ["break", "continue", "discard"].contains(&self.peek(0).text.as_str()) {
            let word = intern(&self.peek(0).text.clone());
            self.i += 1;
            self.expect(";")?;
            return Ok(vec![self.m.add(Node::Keyword { word })]);
        }
        if self.at(";", 0) {
            self.i += 1;
            return Ok(vec![]);
        }
        if self.at("struct", 0) {
            return self.struct_decl();
        }
        if self.is_decl_start() {
            let d = self.declaration()?;
            self.expect(";")?;
            return Ok(d);
        }
        let s = self.simple_stmt()?;
        if self.accept(",") {
            let mut stmts = vec![s, self.simple_stmt()?];
            while self.accept(",") {
                stmts.push(self.simple_stmt()?);
            }
            self.expect(";")?;
            return Ok(vec![self.m.add(Node::Block { stmts, comma: true })]);
        }
        self.expect(";")?;
        Ok(vec![s])
    }

    /// A for statement after its `for`.
    fn for_stmt(&mut self) -> Result<Id> {
        self.expect("(")?;
        // nothing, an expression statement, or one declaration of any number of variables
        let init = if self.at(";", 0) {
            vec![]
        } else if self.is_decl_start() {
            self.declaration()?
        } else {
            let e = self.expr()?;
            vec![self.stmt_of(e)?]
        };
        self.expect(";")?;
        let cond = if self.at(";", 0) { None } else { Some(self.expr()?) };
        self.expect(";")?;
        let update = if self.at(")", 0) {
            None
        } else {
            let e = self.expr()?;
            Some(self.stmt_of(e)?)
        };
        self.expect(")")?;
        let body = self.body()?;
        Ok(self.m.add(Node::For { init, cond, update, body }))
    }

    /// A switch body after its `{`.
    fn switch_stmts(&mut self) -> Result<Vec<Id>> {
        let mut stmts = Vec::new();
        while !self.accept("}") {
            if self.accept("case") {
                let value = self.expr()?;
                self.expect(":")?;
                stmts.push(self.m.add(Node::Case { value: Some(value) }));
            } else if self.accept("default") {
                self.expect(":")?;
                stmts.push(self.m.add(Node::Case { value: None }));
            } else {
                if stmts.is_empty() {
                    return self.error("a switch body starts with a case or default label");
                }
                stmts.extend(self.statement()?);
            }
        }
        Ok(stmts)
    }

    fn is_decl_start(&self) -> bool {
        let t = self.peek(0).text.as_str();
        if DECL_QUALS.contains(&t) || PRECISIONS.contains(&t) {
            return true;
        }
        let n = self.type_len(0);
        n > 0 && self.peek(n).kind == Kind::Ident
    }

    fn if_stmt(&mut self) -> Result<Id> {
        self.expect("if")?;
        self.expect("(")?;
        let cond = self.expr()?;
        self.expect(")")?;
        let then = self.body()?;
        let mut other = if self.accept("else") { Some(if self.at("if", 0) { self.if_stmt()? } else { self.body()? }) } else { None };
        // `else { if ... }` is `else if ...` (the printer writes it so)
        if let Some(Node::Block { stmts, comma: false }) = other.map(|o| self.m.node(o))
            && stmts.len() == 1
            && matches!(self.m.node(stmts[0]), Node::If { .. })
        {
            other = Some(stmts[0]);
        }
        Ok(self.m.add(Node::If { cond, then, other }))
    }

    /// One statement of `a, b, c;` (an assignment expression).
    fn simple_stmt(&mut self) -> Result<Id> {
        let e = self.assign_expr()?;
        self.stmt_of(e)
    }

    /// An expression as a statement: an assignment, ++ / -- (always postfix), a call, or any other
    /// expression with a side effect (CallStmt).
    fn stmt_of(&mut self, e: Id) -> Result<Id> {
        match self.m.node_mut(e) {
            Node::Assign { .. } => return Ok(e),
            Node::IncDec { prefix, .. } => {
                *prefix = false;
                return Ok(e);
            }
            _ => {}
        }
        let effect = crate::glsl::effects::walk(&self.m, e)
            .into_iter()
            .any(|n| matches!(self.m.node(n), Node::Assign { .. } | Node::IncDec { .. } | Node::Call { .. }));
        if effect {
            return Ok(self.m.add(Node::CallStmt { call: e }));
        }
        self.error("expected an assignment, increment or call statement")
    }

    fn lvalue(&self, e: Id) -> Result<()> {
        let mut r = e;
        while let Node::Index { expr, .. } | Node::Member { expr, .. } = self.m.node(r) {
            r = *expr;
        }
        if !matches!(self.m.node(r), Node::Ident { .. }) {
            return self.error("assignment to something that is not a variable");
        }
        Ok(())
    }

    // -- expressions
    /// expression: assignment expressions joined by the comma operator.
    fn expr(&mut self) -> Result<Id> {
        let mut e = self.assign_expr()?;
        while self.accept(",") {
            let right = self.assign_expr()?;
            e = self.m.add(Node::Comma { left: e, right });
        }
        Ok(e)
    }

    fn ternary_expr(&mut self) -> Result<Id> {
        let cond = self.binary_expr(LOWEST_BINARY)?;
        if self.accept("?") {
            let a = self.expr()?;
            self.expect(":")?;
            // GLSL ES 1.00: `cond ? expression : assignment_expression`
            let b = self.assign_expr()?;
            return Ok(self.m.add(Node::Ternary { cond, a, b }));
        }
        Ok(cond)
    }

    /// assignment_expression (right associative), with the alternative comments of a choice.
    fn assign_expr(&mut self) -> Result<Id> {
        let e = self.ternary_expr()?;
        let tok = self.peek(0).clone();
        if tok.kind == Kind::Op && ASSIGN_OPS.contains(&tok.text.as_str()) {
            self.lvalue(e)?;
            self.i += 1;
            let rhs = self.assign_expr()?;
            return Ok(self.m.add(Node::Assign { lhs: e, op: intern(&tok.text), rhs }));
        }
        if self.peek(0).kind == Kind::Alt {
            let mut options = vec![e];
            while self.peek(0).kind == Kind::Alt {
                let text = self.peek(0).text.clone();
                let inner = &text[3..text.len() - 2];
                let mut sub = Parser::new(inner)?;
                sub.scopes = self.scopes.clone();
                // the sub parser builds into its own arena: import the option
                let o = sub.assign_expr()?;
                if sub.peek(0).kind != Kind::Eof {
                    return sub.error("an alternative comment must hold exactly one expression");
                }
                options.push(self.m.import(&sub.m, o));
                self.i += 1;
            }
            return Ok(self.m.add(Node::Choice { options, hidden: false }));
        }
        Ok(e)
    }

    fn binary_expr(&mut self, level: u8) -> Result<Id> {
        if level > HIGHEST_BINARY {
            return self.unary_expr();
        }
        let mut left = self.binary_expr(level + 1)?;
        while self.peek(0).kind == Kind::Op && binary_level(&self.peek(0).text) == Some(level) {
            let op = intern(&self.peek(0).text.clone());
            self.i += 1;
            let right = self.binary_expr(level + 1)?;
            left = self.m.add(Node::Binary { op, left, right });
        }
        Ok(left)
    }

    fn unary_expr(&mut self) -> Result<Id> {
        let tok = self.peek(0).clone();
        if tok.kind == Kind::Op && ["-", "+", "!", "~"].contains(&tok.text.as_str()) {
            self.i += 1;
            let expr = self.unary_expr()?;
            return Ok(self.m.add(Node::Unary { op: intern(&tok.text), expr }));
        }
        if tok.kind == Kind::Op && (tok.text == "++" || tok.text == "--") {
            self.i += 1;
            let lhs = self.unary_expr()?;
            self.lvalue(lhs)?;
            return Ok(self.m.add(Node::IncDec { lhs, op: intern(&tok.text), prefix: true }));
        }
        self.postfix_expr()
    }

    fn postfix_expr(&mut self) -> Result<Id> {
        let mut e = self.primary_expr()?;
        loop {
            if self.accept("[") {
                let index = self.expr()?;
                e = self.m.add(Node::Index { expr: e, index });
                self.expect("]")?;
            } else if self.accept(".") {
                let mut name = self.ident()?;
                if name == "length" && self.at("(", 0) {
                    // `.length()` of an array, a vector or a matrix: a Member named `length()`
                    self.expect("(")?;
                    self.expect(")")?;
                    name.push_str("()");
                }
                e = self.m.add(Node::Member { expr: e, name });
            } else if self.at("++", 0) || self.at("--", 0) {
                self.lvalue(e)?;
                let op = intern(&self.peek(0).text.clone());
                self.i += 1;
                e = self.m.add(Node::IncDec { lhs: e, op, prefix: false });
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
            return Ok(e);
        }
        if tok.kind == Kind::Ident {
            let name = tok.text;
            if is_keyword(&name) && !is_builtin_type(&name) && name != "true" && name != "false" {
                return self.error("expected an expression");
            }
            self.i += 1;
            let mut name = name;
            let after = self.after_brackets(0);
            let array = after > 0 && (is_builtin_type(&name) || self.at("(", after));
            if array || self.at("(", 0) {
                name = self.struct_name(name);
            }
            if array {
                // an array constructor, `float[3](...)` or `float[](...)`
                let d = self.array_dims()?.unwrap();
                name.push_str(&d);
                if !self.at("(", 0) {
                    return self.error("expected an array constructor");
                }
            }
            if self.accept("(") {
                let mut args = Vec::new();
                if self.at("void", 0) && self.at(")", 1) {
                    self.i += 1;
                }
                while !self.accept(")") {
                    args.push(self.assign_expr()?);
                    if !self.at(")", 0) {
                        self.expect(",")?;
                    }
                }
                let callee = self.m.add(Node::Type { name, precision: "" });
                return Ok(self.m.add(Node::Call { callee, args }));
            }
            return Ok(self.m.add(Node::Ident { name }));
        }
        self.error("expected an expression")
    }
}

pub fn parse(source: &str) -> Result<Module> {
    let (mut m, _) = parse_part(source, 0, &Scope::new())?;
    settle_local_structs(&mut m);
    Ok(m)
}

/// A part of a program, its local structs not settled, and what it declares at module scope. common:
/// what the common part does.
pub fn parse_part(source: &str, part: usize, common: &Scope) -> Result<(Module, Scope)> {
    let mut p = Parser::new(source)?;
    p.part = part;
    p.scopes = vec![common.clone()];
    p.module()
}
