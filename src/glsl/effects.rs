//! The tree walk and the side-effect analysis: a function is impure when it
//! has an out / inout parameter, writes a module variable or calls an impure function; an
//! expression is pure when it calls no impure function and assigns nothing (an assignment or
//! ++ / -- inside an expression is a write, whatever it writes). Functions are known by name, the last
//! declaration of a name winning.

use crate::glsl::ast::{children, Id, Lang, Module, Node};
use std::collections::{HashMap, HashSet};

/// Every node of the subtree, pre-order.
pub fn walk(m: &Module, id: Id) -> Vec<Id> {
    let mut out = Vec::new();
    fn go(m: &Module, id: Id, out: &mut Vec<Id>) {
        out.push(id);
        for c in children(m.node(id)) {
            go(m, c, out);
        }
    }
    go(m, id, &mut out);
    out
}

/// Whether the subtree holds an assignment or ++ / -- (a write, wherever it sits).
pub fn has_writes(m: &Module, id: Id) -> bool {
    matches!(m.node(id), Node::Assign { .. } | Node::IncDec { .. }) || children(m.node(id)).into_iter().any(|c| has_writes(m, c))
}

/// The last word of a parameter qualifier ("const in" -> "in"), "" for none.
pub fn qual_last(q: &str) -> &str {
    q.split_whitespace().last().unwrap_or("")
}

/// A module variable a function may write: GLSL's writable kinds, every WGSL `var`.
pub fn is_module_var(m: &Module, kind: &str) -> bool {
    match m.lang {
        Lang::Glsl => crate::glsl::parse::is_writable(kind),
        Lang::Wgsl => kind.is_empty() || kind.contains("var"),
    }
}

/// WGSL builtins with a side effect (writes, synchronisation).
pub fn wgsl_builtin_writes(name: &str) -> bool {
    name.starts_with("atomic")
        || matches!(name, "textureStore" | "workgroupBarrier" | "storageBarrier" | "textureBarrier" | "workgroupUniformLoad")
}

pub struct Effects {
    /// name -> the last function declared with it, in first-declaration order of the names
    pub funcs: Vec<(String, Id)>,
    pub func_index: HashMap<String, usize>,
    pub globals: HashSet<String>,
    pub impure: HashSet<String>,
}

impl Effects {
    pub fn new(m: &Module, decls: &[Id]) -> Effects {
        let mut funcs: Vec<(String, Id)> = Vec::new();
        let mut func_index = HashMap::new();
        let mut globals = HashSet::new();
        for &d in decls {
            match m.node(d) {
                Node::Function { name, .. } => match func_index.get(name) {
                    Some(&k) => funcs[k] = (name.clone(), d),
                    None => {
                        func_index.insert(name.clone(), funcs.len());
                        funcs.push((name.clone(), d));
                    }
                },
                // module variables and outputs: writing one is a side effect
                Node::VarDecl { kind, name, .. } if m.lang == Lang::Glsl && crate::glsl::parse::is_writable(kind) => {
                    globals.insert(name.clone());
                }
                // WGSL: every module `var` (private, workgroup, storage); const, override, alias not
                Node::VarDecl { kind, name, .. } if m.lang == Lang::Wgsl && (kind.is_empty() || kind.contains("var")) => {
                    globals.insert(name.clone());
                }
                _ => {}
            }
        }
        let mut fx = Effects { funcs, func_index, globals, impure: HashSet::new() };
        fx.impure = fx.impure_functions(m);
        fx
    }

    fn impure_functions(&self, m: &Module) -> HashSet<String> {
        let mut impure = HashSet::new();
        let mut calls: Vec<(String, HashSet<String>)> = Vec::new();
        for (name, f) in &self.funcs {
            let Node::Function { params, .. } = m.node(*f) else { unreachable!() };
            let mut writes = params.iter().any(|&p| match m.node(p) {
                Node::Param { qual, .. } => matches!(qual_last(qual), "out" | "inout"),
                _ => false,
            });
            // WGSL: writing through a pointer parameter (`p[i] = x`) is a side effect
            if m.lang == Lang::Wgsl {
                let ptrs: HashSet<&str> = params
                    .iter()
                    .filter_map(|&p| match m.node(p) {
                        Node::Param { name, ty, .. } if m.type_name(*ty).starts_with("ptr<") => Some(name.as_str()),
                        _ => None,
                    })
                    .collect();
                if !ptrs.is_empty() {
                    for n in walk(m, *f) {
                        if let Node::Assign { lhs, .. } | Node::IncDec { lhs, .. } = m.node(n) {
                            let mut root = *lhs;
                            while let Node::Index { expr, .. } | Node::Member { expr, .. } = m.node(root) {
                                root = *expr;
                            }
                            if matches!(m.node(root), Node::Ident { name } if ptrs.contains(name.as_str())) {
                                writes = true;
                            }
                        }
                    }
                }
            }
            let mut called = HashSet::new();
            self.scan_effects(m, *f, &mut writes, &mut called);
            if writes {
                impure.insert(name.clone());
            }
            calls.push((name.clone(), called));
        }
        loop {
            let mut changed = false;
            for (n, cs) in &calls {
                if !impure.contains(n) && cs.iter().any(|c| impure.contains(c)) {
                    impure.insert(n.clone());
                    changed = true;
                }
            }
            if !changed {
                return impure;
            }
        }
    }

    /// Direct global writes and the user functions called, anywhere under node.
    fn scan_effects(&self, m: &Module, node: Id, writes: &mut bool, calls: &mut HashSet<String>) {
        match m.node(node) {
            Node::Assign { lhs, .. } | Node::IncDec { lhs, .. } => {
                let mut root = *lhs;
                while let Node::Index { expr, .. } | Node::Member { expr, .. } = m.node(root) {
                    root = *expr;
                }
                // by name: a local shadowing a global counts as a write (conservative)
                if let Node::Ident { name } = m.node(root)
                    && self.globals.contains(name) {
                        *writes = true;
                    }
                // WGSL: a write through a pointer (`*p = x`, `(*p)[i] = x`, `p[i] = x` with p a
                // pointer parameter: any write to a parameter's root, parameters being immutable)
                if matches!(m.node(root), Node::Unary { op: "*", .. }) {
                    *writes = true;
                }
            }
            Node::Call { callee, .. } => {
                let name = m.type_name(*callee);
                if self.func_index.contains_key(name) {
                    calls.insert(name.to_string());
                }
                if m.lang == Lang::Wgsl && wgsl_builtin_writes(name) {
                    *writes = true;
                }
            }
            _ => {}
        }
        for c in children(m.node(node)) {
            self.scan_effects(m, c, writes, calls);
        }
    }

    pub fn pure(&self, m: &Module, e: Id) -> bool {
        let n = m.node(e);
        if let Node::Call { callee, .. } = n
            && (self.impure.contains(m.type_name(*callee)) || (m.lang == Lang::Wgsl && wgsl_builtin_writes(m.type_name(*callee)))) {
                return false;
            }
        if matches!(n, Node::Assign { .. } | Node::IncDec { .. }) {
            return false;
        }
        children(n).into_iter().all(|c| matches!(m.node(c), Node::Type { .. }) || self.pure(m, c))
    }
}
