//! The resolver: every name node bound to the declaration it refers to, with GLSL's
//! scoping (function scope shared by the parameters and the body's top level, nested blocks, a
//! for statement's own scope, a declaration visible after its declarator, locals shadowing module
//! names, declare before use at module scope too) and overloads picked by exact argument types.

use crate::glsl::ast::{Id, Lang, Module, Node, Section, is_stmt_choice};
use crate::glsl::parse::{BUILTIN_FUNCTIONS, BUILTIN_TYPES, BUILTIN_VARIABLES, KEYWORDS, Result};
use crate::glsl::types::{TypeEnv, type_of};
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};

/// Entry points: main, and `main_<program>` in a module of several programs. Never renamed.
pub fn is_entry(name: &str) -> bool {
    name == "main" || name.starts_with("main_")
}

/// Names a declaration may not take and short_names() never generates.
pub fn is_taken(name: &str) -> bool {
    KEYWORDS.contains(&name)
        || BUILTIN_FUNCTIONS.contains(&name)
        || BUILTIN_TYPES.contains(&name)
        || BUILTIN_VARIABLES.contains(&name)
        || name == "main"
}

/// A declaration and every node whose name refers to it (the declaration first).
#[derive(Clone, Debug)]
pub struct Symbol {
    pub name: String,
    pub nodes: Vec<Id>,
}

impl Symbol {
    pub fn decl(&self) -> Id {
        self.nodes[0]
    }
}

/// A function's parameter types: what tells its overloads apart.
pub fn param_types(m: &Module, f: Id) -> Vec<String> {
    let Node::Function { params, .. } = m.node(f) else { panic!("param_types of a non-function") };
    params
        .iter()
        .map(|&p| match m.node(p) {
            Node::Param { ty, .. } => m.type_name(*ty).to_string(),
            _ => unreachable!(),
        })
        .collect()
}

/// The declared type name of a VarDecl or Param.
pub fn decl_type(m: &Module, d: Id) -> Option<&str> {
    match m.node(d) {
        Node::VarDecl { ty, .. } | Node::Param { ty, .. } => Some(m.type_name(*ty)),
        _ => None,
    }
}

/// A symbol reference: a module symbol or a local (parameter / local variable).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Sym {
    Module(usize),
    Local(usize),
}

pub struct Resolver<'m> {
    m: &'m Module,
    /// In declaration order; overloads after the first are separate symbols.
    pub module_syms: Vec<Symbol>,
    by_name: HashMap<String, usize>,
    /// function name -> its declarations (module symbol indices)
    pub overloads: HashMap<String, Vec<usize>>,
    pub locals: Vec<Symbol>,
    /// per function: (its locals, the module symbols it references)
    pub functions: Vec<(Vec<usize>, HashSet<usize>)>,
    /// Member nodes (struct field renaming)
    pub members: Vec<Id>,
    scopes: Vec<HashMap<String, usize>>,
    /// the scope count outside each statement alternative's option being resolved
    alt_base: Vec<usize>,
    cur_locals: Vec<usize>,
    used: HashSet<usize>,
    /// the part of the declaration being resolved
    cur_section: Option<Section>,
    error: RefCell<Option<String>>,
}

impl<'m> Resolver<'m> {
    /// Resolve the declarations `decls` of m (a whole module or one program of it).
    pub fn new(m: &'m Module, decls: &[Id]) -> Result<Resolver<'m>> {
        let mut r = Resolver {
            m,
            module_syms: Vec::new(),
            by_name: HashMap::new(),
            overloads: HashMap::new(),
            locals: Vec::new(),
            functions: Vec::new(),
            members: Vec::new(),
            scopes: Vec::new(),
            alt_base: Vec::new(),
            cur_locals: Vec::new(),
            used: HashSet::new(),
            cur_section: None,
            error: RefCell::new(None),
        };
        // WGSL: module-scope declarations are visible everywhere (any order)
        let wgsl = m.lang == Lang::Wgsl;
        if wgsl {
            for &d in decls {
                if !matches!(m.node(d), Node::Precision { .. }) {
                    r.declare_module(d)?;
                }
            }
        }
        let declare = |r: &mut Resolver<'m>, d: Id| if wgsl { Ok(()) } else { r.declare_module(d) };
        for &d in decls {
            r.cur_locals.clear();
            r.used.clear();
            r.scopes.clear();
            r.cur_section = m.section(d);
            match m.node(d) {
                Node::Function { ret, params, body, .. } => {
                    r.ref_(*ret)?;
                    declare(&mut r, d)?;
                    r.scopes.push(HashMap::new());
                    for &p in params {
                        let Node::Param { ty, .. } = m.node(p) else { unreachable!() };
                        r.ref_(*ty)?;
                        r.declare(p)?;
                    }
                    r.block(*body, false)?;
                    let locals = std::mem::take(&mut r.cur_locals);
                    let used = std::mem::take(&mut r.used);
                    r.functions.push((locals, used));
                }
                Node::Struct { members, .. } => {
                    for &mbr in members {
                        let Node::Param { ty, .. } = m.node(mbr) else { unreachable!() };
                        r.ref_(*ty)?;
                    }
                    declare(&mut r, d)?;
                }
                Node::UniformBlock { members, instance, .. } => {
                    for &mbr in members {
                        if let Node::Param { ty, .. } | Node::VarDecl { ty, .. } = m.node(mbr) {
                            r.ref_(*ty)?;
                        }
                    }
                    for v in m.declared(d) {
                        r.declare_module(v)?;
                    }
                    if let Some(Node::VarDecl { ty, .. }) = instance.map(|i| m.node(i)) {
                        r.ref_(*ty)?;
                    }
                }
                Node::VarDecl { ty, init, .. } => {
                    r.ref_(*ty)?;
                    if let Some(i) = init {
                        r.expr(*i)?;
                    }
                    declare(&mut r, d)?;
                }
                Node::Precision { .. } => {}
                n => return Err(format!("resolver: not a declaration {n:?}")),
            }
        }
        Ok(r)
    }

    fn name(&self, id: Id) -> &'m str {
        self.m.name(id).unwrap()
    }

    fn declare_module(&mut self, node: Id) -> Result<()> {
        let name = self.name(node);
        if self.m.lang == Lang::Wgsl {
            if crate::wgsl::names::is_reserved(name) {
                return Err(format!("WGSL: '{name}' is a reserved word"));
            }
            if self.by_name.contains_key(name) {
                return Err(format!("WGSL: duplicate module-scope name '{name}'"));
            }
            let idx = self.module_syms.len();
            if matches!(self.m.node(node), Node::Function { .. }) {
                self.overloads.insert(name.to_string(), vec![idx]);
            }
            self.module_syms.push(Symbol { name: name.to_string(), nodes: vec![node] });
            self.by_name.insert(name.to_string(), idx);
            return Ok(());
        }
        if is_taken(name) && !is_entry(name) {
            return Err(format!("GLSL: '{name}' redeclares a builtin or keyword"));
        }
        let idx = self.module_syms.len();
        let is_fn = matches!(self.m.node(node), Node::Function { .. });
        if is_fn && self.overloads.contains_key(name) {
            let sig = param_types(self.m, node);
            if self.overloads[name].iter().any(|&o| param_types(self.m, self.module_syms[o].decl()) == sig) {
                return Err(format!("GLSL: function '{name}({})' declared twice", sig.join(", ")));
            }
            self.overloads.get_mut(name).unwrap().push(idx);
            self.module_syms.push(Symbol { name: name.to_string(), nodes: vec![node] });
            return Ok(());
        }
        if self.by_name.contains_key(name) {
            return Err(format!("GLSL: duplicate module-scope name '{name}'"));
        }
        if is_fn {
            self.overloads.insert(name.to_string(), vec![idx]);
        }
        self.module_syms.push(Symbol { name: name.to_string(), nodes: vec![node] });
        self.by_name.insert(name.to_string(), idx);
        Ok(())
    }

    fn declare(&mut self, node: Id) -> Result<()> {
        let name = self.name(node);
        if self.m.lang == Lang::Wgsl && crate::wgsl::names::is_reserved(name) && name != "_" {
            return Err(format!("WGSL: '{name}' is a reserved word"));
        }
        if self.scopes.last().unwrap().contains_key(name) {
            return Err(format!("GLSL: '{name}' declared twice in one scope"));
        }
        // an option prints inline: its own declarations join the enclosing scope
        let clash = || {
            format!(
                "'{name}': a statement #alternative's option declares a name the code around it declares too (the option prints without braces)"
            )
        };
        if self.scopes.last().unwrap().contains_key(&alt_key(name)) {
            return Err(clash());
        }
        if let Some(&b) = self.alt_base.last()
            && self.scopes.len() == b + 1
            && self.scopes[..b].iter().any(|s| s.contains_key(name))
        {
            return Err(clash());
        }
        let idx = self.locals.len();
        self.locals.push(Symbol { name: name.to_string(), nodes: vec![node] });
        self.scopes.last_mut().unwrap().insert(name.to_string(), idx);
        self.cur_locals.push(idx);
        Ok(())
    }

    /// Each part is compiled on its own after common: a declaration sees common's and its own
    /// part's module-scope declarations only.
    fn same_part(&self, s: usize) -> Result<()> {
        let (Some(cur), Some(at)) = (self.cur_section, self.m.section(self.module_syms[s].decl())) else { return Ok(()) };
        if at == cur || at.is_common() {
            return Ok(());
        }
        let part = |x: Section| self.m.info.parts.get(x.0 as usize).cloned().unwrap_or_else(|| format!("part {}", x.0));
        Err(format!(
            "'{}' is declared in {} but used in {}: a part sees only common's declarations and its own",
            self.module_syms[s].name,
            part(at),
            part(cur)
        ))
    }

    fn ref_(&mut self, node: Id) -> Result<()> {
        let name = self.name(node);
        for scope in self.scopes.iter().rev() {
            if let Some(&s) = scope.get(name) {
                self.locals[s].nodes.push(node);
                return Ok(());
            }
        }
        if self.m.lang == Lang::Wgsl {
            if let Node::Type { name: text, .. } = self.m.node(node)
                && crate::wgsl::names::user_word_count(text) > 1
            {
                return Err(format!("WGSL: the type '{text}' names more than one declaration (one per template type)"));
            }
            if let Some(&s) = self.by_name.get(name) {
                self.same_part(s)?;
                self.module_syms[s].nodes.push(node);
                self.used.insert(s);
                return Ok(());
            }
            let substituted = name.len() == 1 && self.m.info.substituted_letters.contains(name);
            if !(name.is_empty() || name.contains('<') || substituted || crate::wgsl::names::is_taken(name)) {
                return Err(format!("WGSL: '{name}' is not declared"));
            }
            return Ok(());
        }
        if let Some(&s) = self.by_name.get(name) {
            self.same_part(s)?;
            self.module_syms[s].nodes.push(node);
            self.used.insert(s);
        } else if !is_taken(name) && !(name.len() == 1 && self.m.info.substituted_letters.contains(name)) {
            return Err(format!("GLSL: '{name}' is not declared (before its use)"));
        }
        Ok(())
    }

    fn expr(&mut self, e: Id) -> Result<()> {
        let m = self.m;
        match m.node(e) {
            Node::Ident { .. } => self.ref_(e)?,
            Node::Literal(_) => {}
            Node::Unary { expr, .. } => self.expr(*expr)?,
            Node::Binary { left, right, .. } => {
                self.expr(*left)?;
                self.expr(*right)?;
            }
            Node::Ternary { cond, a, b } => {
                self.expr(*cond)?;
                self.expr(*a)?;
                self.expr(*b)?;
            }
            Node::Call { callee, args } => {
                for &a in args {
                    self.expr(a)?;
                }
                let name = m.type_name(*callee);
                let overloaded = self.overloads.get(name).is_some_and(|c| c.len() > 1);
                if overloaded && !self.scopes.iter().any(|s| s.contains_key(name)) {
                    let sym = self.overload_of(e)?;
                    self.module_syms[sym].nodes.push(*callee);
                    self.used.insert(sym);
                } else {
                    self.ref_(*callee)?;
                }
            }
            Node::Index { expr, index } => {
                self.expr(*expr)?;
                self.expr(*index)?;
            }
            Node::Member { expr, .. } => {
                self.expr(*expr)?;
                self.members.push(e);
            }
            Node::Choice { options, .. } => {
                for &o in options {
                    self.expr(o)?;
                }
            }
            Node::Assign { lhs, rhs, .. } => {
                self.expr(*lhs)?;
                self.expr(*rhs)?;
            }
            Node::IncDec { lhs, .. } => self.expr(*lhs)?,
            Node::Comma { left, right } => {
                self.expr(*left)?;
                self.expr(*right)?;
            }
            n => return Err(format!("resolver: not an expression {n:?}")),
        }
        Ok(())
    }

    /// The overload a call picks: the declaration whose parameter types are the argument types.
    fn overload_of(&self, call: Id) -> Result<usize> {
        let Node::Call { callee, args } = self.m.node(call) else { unreachable!() };
        let name = self.m.type_name(*callee);
        let types: Vec<Option<String>> = args.iter().map(|&a| type_of(self, self.m, a)).collect();
        if let Some(e) = self.error.borrow_mut().take() {
            return Err(e);
        }
        let matches: Vec<usize> = self.overloads[name]
            .iter()
            .copied()
            .filter(|&o| {
                let sig = param_types(self.m, self.module_syms[o].decl());
                sig.len() == types.len() && sig.iter().zip(&types).all(|(s, t)| t.as_deref() == Some(s.as_str()))
            })
            .collect();
        if matches.len() != 1 {
            let shown: Vec<String> = types.iter().map(|t| t.clone().unwrap_or_else(|| "None".into())).collect();
            return Err(format!("GLSL: no single overload of '{name}' takes ({})", shown.join(", ")));
        }
        Ok(matches[0])
    }

    fn block(&mut self, b: Id, new_scope: bool) -> Result<()> {
        if new_scope {
            self.scopes.push(HashMap::new());
        }
        let Node::Block { stmts, .. } = self.m.node(b) else { unreachable!() };
        for &s in stmts {
            self.stmt(s)?;
        }
        if new_scope {
            self.scopes.pop();
        }
        Ok(())
    }

    fn stmt(&mut self, s: Id) -> Result<()> {
        let m = self.m;
        match m.node(s) {
            Node::Block { .. } => self.block(s, true)?,
            Node::VarDecl { ty, init, .. } => {
                self.ref_(*ty)?;
                if let Some(i) = init {
                    self.expr(*i)?; // before the declaration: may read an outer symbol of the same name
                }
                self.declare(s)?;
            }
            Node::If { cond, then, other } => {
                self.expr(*cond)?;
                self.block(*then, true)?;
                if let Some(o) = other {
                    self.stmt(*o)?;
                }
            }
            Node::For { init, cond, update, body } => {
                self.scopes.push(HashMap::new());
                for i in init {
                    self.stmt(*i)?;
                }
                if let Some(c) = cond {
                    self.expr(*c)?;
                }
                if let Some(u) = update {
                    self.stmt(*u)?;
                }
                self.block(*body, true)?;
                self.scopes.pop();
            }
            Node::While { cond, body } => {
                self.expr(*cond)?;
                self.block(*body, true)?;
            }
            Node::DoWhile { body, cond } => {
                self.block(*body, true)?;
                self.expr(*cond)?;
            }
            Node::Switch { expr, body } => {
                self.expr(*expr)?;
                self.block(*body, true)?;
            }
            Node::Case { value } => {
                if let Some(v) = value {
                    self.expr(*v)?;
                }
            }
            Node::Return { expr } => {
                if let Some(e) = expr {
                    self.expr(*e)?;
                }
            }
            Node::Keyword { .. } => {}
            Node::Assign { lhs, rhs, .. } => {
                self.expr(*lhs)?;
                self.expr(*rhs)?;
            }
            Node::IncDec { lhs, .. } => self.expr(*lhs)?,
            Node::CallStmt { call } => self.expr(*call)?,
            Node::Loop { body, continuing } => {
                // the continuing block sees the body's declarations
                self.scopes.push(HashMap::new());
                let Node::Block { stmts, .. } = m.node(*body) else { unreachable!() };
                for &st in stmts {
                    self.stmt(st)?;
                }
                if let Some(c) = continuing {
                    self.block(*c, true)?;
                }
                self.scopes.pop();
            }
            Node::BreakIf { cond } => self.expr(*cond)?,
            Node::Mark { .. } => {}
            // each option in a scope of its own; the names they declare (they print inline) may
            // not be declared again in the scope around them (alt_key)
            Node::Choice { options, .. } if is_stmt_choice(m, s) => {
                for &o in options {
                    self.alt_base.push(self.scopes.len());
                    self.scopes.push(HashMap::new());
                    let r = self.block(o, false);
                    let inner = self.scopes.pop().unwrap();
                    self.alt_base.pop();
                    r?;
                    let around = self.scopes.last_mut().unwrap();
                    for name in inner.keys() {
                        let key = if name.starts_with('\0') { name.clone() } else { alt_key(name) };
                        around.insert(key, usize::MAX);
                    }
                }
            }
            n => return Err(format!("resolver: not a statement {n:?}")),
        }
        Ok(())
    }

    /// The symbol a name node refers to, for every node of every symbol.
    pub fn sym_of(&self) -> HashMap<Id, Sym> {
        let mut out = HashMap::new();
        for (k, s) in self.module_syms.iter().enumerate() {
            for &n in &s.nodes {
                out.insert(n, Sym::Module(k));
            }
        }
        for (k, s) in self.locals.iter().enumerate() {
            for &n in &s.nodes {
                out.insert(n, Sym::Local(k));
            }
        }
        out
    }

    /// The struct, or the uniform block with an instance, of that name.
    fn struct_decl(&self, s: &str) -> Option<Id> {
        let &k = self.by_name.get(s)?;
        let d = self.module_syms[k].decl();
        self.m.fields(d).map(|_| d)
    }
}

/// A scope's mark for a name a statement ALTERNATIVE in it declares (no name holds a NUL).
fn alt_key(name: &str) -> String {
    format!("\0{name}")
}

/// The resolver's scopes and overloads for the type inference.
impl TypeEnv for Resolver<'_> {
    fn lookup(&self, name: &str) -> Option<String> {
        for scope in self.scopes.iter().rev() {
            if let Some(&s) = scope.get(name) {
                return decl_type(self.m, self.locals[s].decl()).map(String::from);
            }
        }
        let &k = self.by_name.get(name)?;
        let d = self.module_syms[k].decl();
        match self.m.node(d) {
            Node::VarDecl { .. } => decl_type(self.m, d).map(String::from),
            _ => None,
        }
    }
    fn struct_field(&self, s: &str, field: &str) -> Option<Option<String>> {
        let d = self.struct_decl(s)?;
        let members = self.m.fields(d)?;
        Some(members.iter().find(|&&mbr| self.m.name(mbr) == Some(field)).and_then(|&mbr| decl_type(self.m, mbr).map(String::from)))
    }
    fn is_struct(&self, s: &str) -> bool {
        self.struct_decl(s).is_some()
    }
    fn user_call(&self, m: &Module, call: Id, name: &str) -> Option<String> {
        let syms = self.overloads.get(name)?;
        let f = if syms.len() > 1 {
            match self.overload_of(call) {
                Ok(k) => self.module_syms[k].decl(),
                Err(e) => {
                    self.error.borrow_mut().get_or_insert(e);
                    return None;
                }
            }
        } else {
            self.module_syms[syms[0]].decl()
        };
        let Node::Function { ret, .. } = m.node(f) else { unreachable!() };
        Some(m.type_name(*ret).to_string())
    }
}

/// Which name nodes refer to the same declaration (each symbol's
/// nodes, sorted), for the declarations `decls`.
pub fn binding_partition(m: &Module, decls: &[Id]) -> Result<BTreeSet<Vec<Id>>> {
    let r = Resolver::new(m, decls)?;
    Ok(r.module_syms
        .iter()
        .chain(r.locals.iter())
        .map(|s| {
            let mut v = s.nodes.clone();
            v.sort_unstable();
            v
        })
        .collect())
}
