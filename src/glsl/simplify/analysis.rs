//! What the rewrites ask before they move or drop a value: who writes and reads what, and where
//! a statement sits.

use crate::glsl::ast::{Id, Lang, Module, Node};
use crate::glsl::effects::{Effects, walk};
use crate::glsl::resolve::Resolver;
use crate::glsl::tree::*;
use std::collections::{HashMap, HashSet};

/// A module's functions, and what of its variables they write and read.
pub(super) struct Ctx {
    pub(super) funcs_list: Vec<(String, Id)>,
    pub(super) funcs: HashMap<String, Id>,
    pub(super) globals: HashSet<String>,
    pub(super) written_globals: HashSet<String>,
    /// pointers, and all that may be written without its name (remote_names)
    pub(super) pointers: HashSet<String>,
    pub(super) remote: HashSet<String>,
    pub(super) fx: Effects,
    /// written globals each function reads (transitively)
    pub(super) reads: HashMap<String, HashSet<String>>,
}

impl Ctx {
    pub(super) fn new(m: &Module) -> Ctx {
        let funcs_list = funcs_ordered(m);
        let funcs: HashMap<String, Id> = funcs_list.iter().cloned().collect();
        let globals: HashSet<String> = m
            .decls
            .iter()
            .filter_map(|&d| match m.node(d) {
                Node::VarDecl { kind, name, .. } if crate::glsl::effects::is_module_var(m, kind) => Some(name.clone()),
                _ => None,
            })
            .collect();
        let (pointers, remote) = remote_names(m);
        let mut written = remote.clone();
        for (_, f) in &funcs_list {
            written.extend(written_names(m, fbody(m, *f), &funcs));
        }
        let written_globals: HashSet<String> = globals.intersection(&written).cloned().collect();
        let mut reads: HashMap<String, HashSet<String>> = HashMap::new();
        let mut calls: HashMap<String, HashSet<String>> = HashMap::new();
        for (n, f) in &funcs_list {
            let mut r = HashSet::new();
            let mut c = HashSet::new();
            for x in walk(m, fbody(m, *f)) {
                match m.node(x) {
                    Node::Ident { name } if written_globals.contains(name) => {
                        r.insert(name.clone());
                    }
                    Node::Call { callee, .. } if funcs.contains_key(m.type_name(*callee)) => {
                        c.insert(m.type_name(*callee).to_string());
                    }
                    _ => {}
                }
            }
            reads.insert(n.clone(), r);
            calls.insert(n.clone(), c);
        }
        loop {
            let mut changed = false;
            for (n, _) in &funcs_list {
                for c in calls[n].clone() {
                    let add: Vec<String> = reads[&c].difference(&reads[n]).cloned().collect();
                    if !add.is_empty() {
                        reads.get_mut(n).unwrap().extend(add);
                        changed = true;
                    }
                }
            }
            if !changed {
                break;
            }
        }
        Ctx { funcs_list, funcs, globals, written_globals, pointers, remote, fx: Effects::new(m, &m.decls), reads }
    }
}

/// WGSL: the names of pointers, and of what a write may reach without its name or as an argument:
/// what they point to, and the textures stored to.
pub(super) fn remote_names(m: &Module) -> (HashSet<String>, HashSet<String>) {
    let (mut pointers, mut remote) = (HashSet::new(), HashSet::new());
    if m.lang != Lang::Wgsl {
        return (pointers, remote);
    }
    for n in m.decls.iter().flat_map(|&d| walk(m, d)) {
        match m.node(n) {
            Node::VarDecl { name, ty, .. } | Node::Param { name, ty, .. } if m.type_name(*ty).starts_with("ptr<") => {
                pointers.extend([name.clone()])
            }
            Node::VarDecl { name, init: Some(i), .. } if matches!(m.node(*i), Node::Unary { op: "&", .. }) => {
                pointers.extend([name.clone()])
            }
            Node::Unary { op: "&", expr } => remote.extend(names_in(m, *expr)),
            Node::Call { callee, args } if m.type_name(*callee) == "textureStore" => remote.extend(names_in(m, args[0])),
            _ => {}
        }
    }
    remote.extend(pointers.iter().cloned());
    (pointers, remote)
}

/// Whether the statement may write one of `reads`, some of them remote names, by another name or as
/// an argument.
pub(super) fn writes_remote(m: &Module, s: Id, reads: &HashSet<String>, ctx: &Ctx) -> bool {
    // (what a pointer reads may be written by its own name)
    let by_pointer = !reads.is_disjoint(&ctx.pointers);
    walk(m, s).iter().any(|&n| match m.node(n) {
        Node::Assign { lhs, .. } | Node::IncDec { lhs, .. } => match m.node(lhs_root(m, *lhs)) {
            Node::Ident { name } => ctx.pointers.contains(name) || (by_pointer && ctx.remote.contains(name)),
            _ => true,
        },
        Node::Call { callee, args } if crate::glsl::effects::wgsl_builtin_writes(m.type_name(*callee)) => {
            m.type_name(*callee) != "textureStore" || by_pointer || !names_in(m, args[0]).is_disjoint(reads)
        }
        Node::Call { callee, .. } => ctx.fx.impure.contains(m.type_name(*callee)),
        _ => false,
    })
}

pub(super) fn is_loop(m: &Module, n: Id) -> bool {
    matches!(m.node(n), Node::For { .. } | Node::While { .. } | Node::DoWhile { .. })
}

/// The index in block of the statement holding `node`, None when a loop lies in between.
pub(super) fn statement_index(m: &Module, parents: &HashMap<Id, Id>, block: Id, node: Id) -> Option<usize> {
    let mut node = node;
    while let Some(&p) = parents.get(&node) {
        if p == block {
            return stmts_of(m, block).iter().position(|&s| s == node);
        }
        if is_loop(m, p) {
            return None;
        }
        node = p;
    }
    None
}

/// No statement writes one of names (by name; impure calls may write globals).
pub(super) fn unwritten(m: &Module, stmts: &[Id], names: &HashSet<String>, ctx: &Ctx) -> bool {
    let global_reads = names.iter().any(|n| ctx.globals.contains(n));
    let remote_reads = !names.is_disjoint(&ctx.remote);
    for &s in stmts {
        if remote_reads && writes_remote(m, s, names, ctx) {
            return false;
        }
        if written_names(m, s, &ctx.funcs).iter().any(|n| names.contains(n)) {
            return false;
        }
        if global_reads
            && walk(m, s).iter().any(|&n| matches!(m.node(n), Node::Call { callee, .. } if ctx.fx.impure.contains(m.type_name(*callee))))
        {
            return false;
        }
    }
    true
}

pub(super) fn declared_in(m: &Module, stmts: &[Id]) -> HashSet<String> {
    let mut out = HashSet::new();
    for &s in stmts {
        for x in walk(m, s) {
            if let Node::VarDecl { name, .. } = m.node(x) {
                out.insert(name.clone());
            }
        }
    }
    out
}

/// The value's inputs that may change: written locals / globals it names, globals its calls read.
pub(super) fn value_reads(m: &Module, init: Id, written: &HashSet<String>, ctx: &Ctx) -> (HashSet<String>, HashSet<String>) {
    let names = names_in(m, init);
    let mut reads: HashSet<String> =
        names.iter().filter(|n| written.contains(*n) || ctx.written_globals.contains(*n) || ctx.remote.contains(*n)).cloned().collect();
    for x in walk(m, init) {
        if let Node::Call { callee, .. } = m.node(x)
            && let Some(r) = ctx.reads.get(m.type_name(*callee))
        {
            reads.extend(r.iter().cloned());
        }
    }
    (names, reads)
}

pub(super) fn local_sym_of_decl(r: &Resolver) -> HashMap<Id, usize> {
    let mut out = HashMap::new();
    for (locals, _) in &r.functions {
        for &k in locals {
            out.insert(r.locals[k].decl(), k);
        }
    }
    out
}
