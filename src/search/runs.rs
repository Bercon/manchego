//! The runs of statements that may stand in any order: consecutive simple ones, none of which reads or
//! writes what another writes.

use crate::glsl::ast::{Id, Lang, Module, Node};
use crate::glsl::effects::{qual_last, Effects};
use crate::glsl::parse::BUILTIN_VARIABLES;
use crate::glsl::resolve::{Resolver, Sym};
use std::collections::{HashMap, HashSet};

#[derive(Default, Clone)]
struct Access {
    reads: HashSet<Sym>,
    writes: HashSet<Sym>,
    calls: HashSet<String>,
    /// WGSL: an access the sets can't describe (a barrier or atomic, a write or read through a
    /// pointer that may alias, a substituted letter the script fills in): the statement stays put
    barrier: bool,
}

struct Runs<'a> {
    m: &'a Module,
    sym_of: HashMap<Id, Sym>,
    /// WGSL locals holding a pointer (`let p = &x;`): accessing one is a barrier
    pointer_syms: HashSet<Sym>,
    fx_funcs: Vec<(String, Id)>,
    funcs: HashMap<String, Id>,
}

/// A builtin variable (gl_FragColor, ...) as a symbol of its own, past the module symbols.
fn builtin_sym(name: &str) -> Option<Sym> {
    BUILTIN_VARIABLES.iter().position(|&b| b == name).map(|k| Sym::Module(usize::MAX - k))
}

impl Runs<'_> {
    /// The symbol a name node refers to: a declaration, or a builtin variable.
    fn sym(&self, e: Id) -> Option<Sym> {
        match self.m.node(e) {
            Node::Ident { name } => self.sym_of.get(&e).copied().or_else(|| builtin_sym(name)),
            _ => None,
        }
    }

    fn root(&self, mut e: Id) -> Option<Sym> {
        while let Node::Index { expr, .. } | Node::Member { expr, .. } = self.m.node(e) {
            e = *expr;
        }
        self.sym(e)
    }

    fn expr(&self, e: Id, acc: &mut Access) {
        let m = self.m;
        match m.node(e) {
            Node::Ident { name } => {
                if let Some(s) = self.sym(e) {
                    acc.reads.insert(s);
                    if self.pointer_syms.contains(&s) {
                        acc.barrier = true;
                    }
                } else if self.is_substituted(e, name) {
                    acc.barrier = true;
                }
            }
            // WGSL: `&x` lets the callee (or a pointer) read and write x; `*p` may be anything
            Node::Unary { op: "&", expr } => self.lhs(*expr, acc, true),
            Node::Unary { op: "*", expr } => {
                acc.barrier = true;
                self.expr(*expr, acc);
            }
            Node::Call { callee, args } if m.lang == Lang::Wgsl && crate::glsl::effects::wgsl_builtin_writes(m.type_name(*callee)) => {
                match (m.type_name(*callee), args.first()) {
                    ("textureStore", Some(&t)) => self.lhs(t, acc, false),
                    _ => acc.barrier = true,
                }
                for &a in args {
                    self.expr(a, acc);
                }
            }
            Node::Call { callee, args } => {
                let f = if self.sym_of.contains_key(callee) { self.funcs.get(m.type_name(*callee)).copied() } else { None };
                let params = match f.map(|f| m.node(f)) {
                    Some(Node::Function { name, params, .. }) => {
                        acc.calls.insert(name.clone());
                        Some(params)
                    }
                    _ => None,
                };
                for (k, &a) in args.iter().enumerate() {
                    let qual = params.map(|p| match m.node(p[k]) {
                        Node::Param { qual, .. } => qual_last(qual),
                        _ => "",
                    });
                    match qual {
                        Some("out") => self.lhs(a, acc, false),
                        Some("inout") => self.lhs(a, acc, true),
                        _ => self.expr(a, acc),
                    }
                }
            }
            Node::Unary { expr, .. } | Node::Member { expr, .. } => self.expr(*expr, acc),
            Node::Binary { left, right, .. } => {
                self.expr(*left, acc);
                self.expr(*right, acc);
            }
            Node::Ternary { cond, a, b } => {
                for x in [cond, a, b] {
                    self.expr(*x, acc);
                }
            }
            Node::Index { expr, index } => {
                self.expr(*expr, acc);
                self.expr(*index, acc);
            }
            Node::Choice { options, .. } => {
                for &o in options {
                    self.expr(o, acc);
                }
            }
            Node::Assign { lhs, op, rhs } => {
                self.lhs(*lhs, acc, *op != "=");
                self.expr(*rhs, acc);
            }
            Node::IncDec { lhs, .. } => self.lhs(*lhs, acc, true),
            Node::Comma { left, right } => {
                self.expr(*left, acc);
                self.expr(*right, acc);
            }
            _ => {}
        }
    }

    fn lhs(&self, mut e: Id, acc: &mut Access, also_read: bool) {
        if let Some(w) = self.root(e) {
            acc.writes.insert(w);
            if also_read {
                acc.reads.insert(w);
            }
            if self.pointer_syms.contains(&w) {
                acc.barrier = true;
            }
        }
        loop {
            match self.m.node(e) {
                Node::Index { expr, index } => {
                    self.expr(*index, acc);
                    e = *expr;
                }
                Node::Member { expr, .. } => e = *expr,
                _ => break,
            }
        }
        match self.m.node(e) {
            // a write through a pointer, or to the script's buffer
            Node::Unary { .. } => {
                acc.barrier = true;
                self.expr(e, acc);
            }
            Node::Ident { name } if self.sym(e).is_none() && self.is_substituted(e, name) => acc.barrier = true,
            _ => {}
        }
    }

    fn is_substituted(&self, e: Id, name: &str) -> bool {
        !self.sym_of.contains_key(&e) && name.len() == 1 && self.m.info.substituted_letters.contains(name)
    }

    fn stmt(&self, s: Id, acc: &mut Access) {
        let m = self.m;
        match m.node(s) {
            Node::VarDecl { init, .. } => {
                if let Some(i) = init {
                    self.expr(*i, acc);
                }
                acc.writes.insert(self.sym_of[&s]);
            }
            Node::Assign { .. } | Node::IncDec { .. } => self.expr(s, acc),
            Node::CallStmt { call } => self.expr(*call, acc),
            Node::Block { stmts, .. } => {
                for &x in stmts {
                    self.stmt(x, acc);
                }
            }
            Node::If { cond, then, other } => {
                self.expr(*cond, acc);
                self.stmt(*then, acc);
                if let Some(o) = other {
                    self.stmt(*o, acc);
                }
            }
            Node::For { init, cond, update, body } => {
                for x in init.iter().chain(update) {
                    self.stmt(*x, acc);
                }
                if let Some(c) = cond {
                    self.expr(*c, acc);
                }
                self.stmt(*body, acc);
            }
            Node::While { cond, body } | Node::DoWhile { body, cond } => {
                self.expr(*cond, acc);
                self.stmt(*body, acc);
            }
            Node::Loop { body, continuing } => {
                self.stmt(*body, acc);
                if let Some(c) = continuing {
                    self.stmt(*c, acc);
                }
            }
            Node::BreakIf { cond } => self.expr(*cond, acc),
            Node::Switch { expr, body } => {
                self.expr(*expr, acc);
                self.stmt(*body, acc);
            }
            Node::Case { value: Some(v) } => self.expr(*v, acc),
            Node::Return { expr: Some(e) } => self.expr(*e, acc),
            // a statement ALTERNATIVE: whichever option prints
            Node::Choice { options, .. } => {
                for &o in options {
                    self.stmt(o, acc);
                }
            }
            _ => {}
        }
    }
}

/// The blocks right inside a statement.
fn child_blocks(m: &Module, s: Id) -> Vec<Id> {
    match m.node(s) {
        Node::Block { .. } => vec![s],
        Node::If { then, other, .. } => {
            let mut v = vec![*then];
            if let Some(o) = other {
                v.extend(child_blocks(m, *o));
            }
            v
        }
        Node::For { body, .. } | Node::While { body, .. } | Node::DoWhile { body, .. } | Node::Switch { body, .. } => vec![*body],
        Node::Loop { body, continuing } => std::iter::once(*body).chain(*continuing).collect(),
        _ => vec![],
    }
}

/// Runs (block, start, end) of consecutive simple statements that are pairwise independent.
pub fn independent_runs(m: &Module, r: &Resolver) -> Vec<(Id, usize, usize)> {
    let fx = Effects::new(m, &m.decls);
    let sym_of = r.sym_of();
    // WGSL pointers held in locals: `let p = &x;`, `let q = p;` with p a pointer parameter or
    // local (in declaration order)
    let mut pointer_syms: HashSet<Sym> = HashSet::new();
    if m.lang == Lang::Wgsl {
        // a pointer parameter is a root of its own (WGSL's alias rules forbid it to alias a
        // written variable): only the locals copying one are pointers here
        let mut ptr_params: HashSet<Sym> = HashSet::new();
        for s in &r.locals {
            let d = s.decl();
            match m.node(d) {
                Node::Param { ty, .. } if m.type_name(*ty).starts_with("ptr<") => {
                    ptr_params.insert(sym_of[&d]);
                }
                Node::VarDecl { init: Some(i), ty, .. } => {
                    let copy = matches!(m.node(*i), Node::Ident { .. })
                        && sym_of.get(i).is_some_and(|x| pointer_syms.contains(x) || ptr_params.contains(x));
                    if m.type_name(*ty).starts_with("ptr<") || matches!(m.node(*i), Node::Unary { op: "&", .. }) || copy {
                        pointer_syms.insert(sym_of[&d]);
                    }
                }
                _ => {}
            }
        }
    }
    let runs_ctx = Runs {
        m,
        sym_of,
        pointer_syms,
        funcs: fx.funcs.iter().cloned().collect(),
        fx_funcs: fx.funcs.clone(),
    };
    // module variables, outputs and the builtin ones (gl_FragColor): what a function may read or
    // write
    let mutable: HashSet<Sym> = (0..r.module_syms.len())
        .filter(|&k| matches!(m.node(r.module_syms[k].decl()), Node::VarDecl { kind, .. } if crate::glsl::effects::is_module_var(m, kind)))
        .map(Sym::Module)
        .chain(BUILTIN_VARIABLES.iter().filter_map(|b| builtin_sym(b)))
        .collect();

    // function summaries: globals read / written, transitively through calls
    let mut summary: HashMap<String, Access> = HashMap::new();
    for (name, f) in &runs_ctx.fx_funcs {
        let Node::Function { body, .. } = m.node(*f) else { unreachable!() };
        let mut acc = Access::default();
        runs_ctx.stmt(*body, &mut acc);
        acc.reads.retain(|s| mutable.contains(s));
        acc.writes.retain(|s| mutable.contains(s));
        summary.insert(name.clone(), acc);
    }
    loop {
        let mut changed = false;
        for (name, _) in &runs_ctx.fx_funcs {
            let calls: Vec<String> = summary[name].calls.iter().cloned().collect();
            for c in calls {
                let callee = summary[&c].clone();
                let entry = summary.get_mut(name).unwrap();
                if !callee.reads.is_subset(&entry.reads)
                    || !callee.writes.is_subset(&entry.writes)
                    || !callee.calls.is_subset(&entry.calls)
                    || (callee.barrier && !entry.barrier)
                {
                    entry.barrier |= callee.barrier;
                    entry.reads.extend(callee.reads);
                    entry.writes.extend(callee.writes);
                    entry.calls.extend(callee.calls);
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    // None: the statement has a barrier and moves nowhere
    let full_access = |s: Id| -> Option<(HashSet<Sym>, HashSet<Sym>)> {
        let mut acc = Access::default();
        runs_ctx.stmt(s, &mut acc);
        let (mut reads, mut writes) = (acc.reads, acc.writes);
        for c in &acc.calls {
            reads.extend(summary[c].reads.iter().copied());
            writes.extend(summary[c].writes.iter().copied());
            acc.barrier |= summary[c].barrier;
        }
        (!acc.barrier).then_some((reads, writes))
    };

    let mut runs = Vec::new();
    fn scan(
        m: &Module,
        block: Id,
        full_access: &dyn Fn(Id) -> Option<(HashSet<Sym>, HashSet<Sym>)>,
        runs: &mut Vec<(Id, usize, usize)>,
    ) {
        let Node::Block { stmts, .. } = m.node(block) else { unreachable!() };
        let mut run_start = 0;
        let mut members: Vec<(HashSet<Sym>, HashSet<Sym>)> = Vec::new();
        for (k, &s) in stmts.iter().enumerate() {
            let simple = matches!(m.node(s), Node::VarDecl { .. } | Node::Assign { .. } | Node::IncDec { .. } | Node::CallStmt { .. });
            let info = if simple { full_access(s) } else { None };
            let ok = match &info {
                Some((r1, w1)) => members.iter().all(|(r2, w2)| w1.is_disjoint(r2) && w1.is_disjoint(w2) && w2.is_disjoint(r1)),
                None => false,
            };
            if ok {
                members.push(info.unwrap());
            } else {
                if members.len() > 1 {
                    runs.push((block, run_start, k));
                }
                match info {
                    Some(i) => {
                        run_start = k;
                        members = vec![i];
                    }
                    None => {
                        run_start = k + 1;
                        members = vec![];
                    }
                }
            }
            for child in child_blocks(m, s) {
                scan(m, child, full_access, runs);
            }
        }
        if members.len() > 1 {
            runs.push((block, run_start, stmts.len()));
        }
    }
    for (_, f) in &runs_ctx.fx_funcs {
        let Node::Function { body, .. } = m.node(*f) else { unreachable!() };
        scan(m, *body, &full_access, &mut runs);
    }
    runs
}
