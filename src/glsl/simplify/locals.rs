//! Locals substituted into their uses: single-use ones, literal ones, and the multi-use
//! candidates of the greedy pass (inline-locals).

use super::analysis::*;
use super::calls::is_constant;
use crate::glsl::ast::{Id, Lang, Module, Node};
use crate::glsl::effects::{asks_neighbours, in_branch, walk};
use crate::glsl::print::format_literal;
use crate::glsl::resolve::{Resolver, Symbol};
use crate::glsl::tree::*;
use std::collections::HashMap;

pub(super) fn inline_single_use_locals(m: &mut Module) -> bool {
    let ctx = Ctx::new(m);
    let decls = m.decls.clone();
    let r = Resolver::new(m, &decls).expect("simplify: resolve");
    let sym_of = local_sym_of_decl(&r);
    let syms: Vec<Symbol> = r.locals.clone();
    drop(r);
    for (_, f) in ctx.funcs_list.clone() {
        let body = fbody(m, f);
        let written = written_names(m, body, &ctx.funcs);
        let parents = parents_of(m, body);
        for block in blocks(m, body) {
            for (k, d) in stmts_of(m, block).into_iter().enumerate() {
                let Node::VarDecl { name, init: Some(init), ty, .. } = m.node(d).clone() else { continue };
                if written.contains(&name) {
                    continue;
                }
                let Some(&sym) = sym_of.get(&d) else { continue };
                if syms[sym].nodes.len() != 2 {
                    continue;
                }
                let refn = syms[sym].nodes[1];
                if m.lang == Lang::Wgsl && !wgsl_substitutable(m, &parents, ty, init, &[refn]) {
                    continue;
                }
                if !ctx.fx.pure(m, init) {
                    continue;
                }
                let Some(j) = statement_index(m, &parents, block, refn) else { continue };
                if j <= k {
                    continue;
                }
                let all = stmts_of(m, block);
                let between = &all[k + 1..j + 1];
                let (names, reads) = value_reads(m, init, &written, &ctx);
                if !reads.is_empty() && !unwritten(m, between, &reads, &ctx) {
                    continue;
                }
                if names.iter().any(|n| declared_in(m, between).contains(n)) {
                    continue;
                }
                if asks_neighbours(m, init) && in_branch(m, &parents, block, k + 1, refn) {
                    continue;
                }
                if !replace_node(m, body, refn, init) {
                    continue;
                }
                let mut s = stmts_of(m, block);
                s.remove(k);
                set_stmts(m, block, s);
                return true;
            }
        }
    }
    false
}

/// WGSL: a local's value may replace its uses when it keeps its type there (the declaration has
/// no type, or the value a concrete one) and no use takes the local's address.
fn wgsl_substitutable(m: &Module, parents: &HashMap<Id, Id>, ty: Id, init: Id, uses: &[Id]) -> bool {
    let typed_ok = m.type_name(ty).is_empty()
        || wgsl_concrete(m, init)
        || matches!(m.node(init), Node::Literal(l) if l.hex_text.as_deref().is_some_and(|t| !t.starts_with("0x")));
    typed_ok && uses.iter().all(|u| !matches!(parents.get(u).map(|&p| m.node(p)), Some(Node::Unary { op: "&", .. })))
}

const SHORT_LITERAL: usize = 4;

pub(super) fn literal_locals(m: &mut Module) -> bool {
    let ctx = Ctx::new(m);
    let decls = m.decls.clone();
    let r = Resolver::new(m, &decls).expect("simplify: resolve");
    let functions: Vec<Vec<Symbol>> = r.functions.iter().map(|(ls, _)| ls.iter().map(|&k| r.locals[k].clone()).collect()).collect();
    drop(r);
    // the functions by name and the resolver's functions pair by position
    for ((_, f), local_syms) in ctx.funcs_list.iter().zip(&functions) {
        let body = fbody(m, *f);
        let written = written_names(m, body, &ctx.funcs);
        let parents = parents_of(m, body);
        for sym in local_syms {
            let d = sym.decl();
            let Node::VarDecl { kind: "", name, init: Some(init), ty, .. } = m.node(d).clone() else { continue };
            if written.contains(&name) {
                continue;
            }
            if m.lang == Lang::Wgsl && !wgsl_substitutable(m, &parents, ty, init, &sym.nodes[1..]) {
                continue;
            }
            let (l, negated) = match m.node(init) {
                Node::Unary { op: "-", expr } => (*expr, true),
                _ => (init, false),
            };
            let short = matches!(m.node(l), Node::Literal(x) if format_literal(x).len() + negated as usize <= SHORT_LITERAL);
            let swizzled = matches!(m.node(init), Node::Call { .. })
                && is_constant(m, init)
                && sym.nodes[1..]
                    .iter()
                    .all(|r| matches!(parents.get(r).map(|&p| m.node(p)), Some(Node::Member { expr, .. }) if expr == r));
            if !(short || swizzled) {
                continue;
            }
            let Some(&block) = parents.get(&d) else { continue };
            if !matches!(m.node(block), Node::Block { .. }) {
                continue;
            }
            for &r in &sym.nodes[1..] {
                let c = m.deep_copy(init);
                replace_node(m, body, r, c);
            }
            let mut s = stmts_of(m, block);
            if let Some(pos) = s.iter().position(|&x| x == d) {
                s.remove(pos);
            }
            set_stmts(m, block, s);
            return true;
        }
    }
    false
}

/// (function, block, index, declaration, uses) of each local that may be substituted into all of
/// its two or more uses.
pub fn multi_use_candidates(m: &Module) -> Vec<(Id, Id, usize, Id, Vec<Id>)> {
    let ctx = Ctx::new(m);
    let r = Resolver::new(m, &m.decls).expect("simplify: resolve");
    let sym_of = local_sym_of_decl(&r);
    let mut out = Vec::new();
    for (_, f) in &ctx.funcs_list {
        let body = fbody(m, *f);
        let written = written_names(m, body, &ctx.funcs);
        let parents = parents_of(m, body);
        for block in blocks(m, body) {
            let st = stmts_of(m, block);
            for (k, &d) in st.iter().enumerate() {
                let Node::VarDecl { kind, name, init: Some(init), ty, .. } = m.node(d) else { continue };
                if written.contains(name) || *kind == "const" {
                    continue;
                }
                let Some(&sym) = sym_of.get(&d) else { continue };
                let nodes = &r.locals[sym].nodes;
                if m.lang == Lang::Wgsl && !wgsl_substitutable(m, &parents, *ty, *init, &nodes[1..]) {
                    continue;
                }
                if nodes.len() < 3 || !ctx.fx.pure(m, *init) {
                    continue;
                }
                if walk(m, *init)
                    .iter()
                    .any(|&x| matches!(m.node(x), Node::Call { callee, .. } if ctx.funcs.contains_key(m.type_name(*callee))))
                {
                    continue;
                }
                let mut last: Option<usize> = None;
                for &rf in &nodes[1..] {
                    match statement_index(m, &parents, block, rf) {
                        Some(j) if j > k => last = Some(last.map_or(j, |l| l.max(j))),
                        _ => {
                            last = None;
                            break;
                        }
                    }
                }
                let Some(last) = last else { continue };
                let between = &st[k + 1..last + 1];
                let (names, reads) = value_reads(m, *init, &written, &ctx);
                if !reads.is_empty() && !unwritten(m, between, &reads, &ctx) {
                    continue;
                }
                if names.iter().any(|n| declared_in(m, between).contains(n)) {
                    continue;
                }
                if asks_neighbours(m, *init) && nodes[1..].iter().any(|&u| in_branch(m, &parents, block, k + 1, u)) {
                    continue;
                }
                out.push((*f, block, k, d, nodes[1..].to_vec()));
            }
        }
    }
    out
}

/// The multi-use local candidates as (function name, position of the declaration among the
/// function body's nodes).
pub fn multi_use_locals(m: &Module) -> Vec<(String, usize)> {
    multi_use_candidates(m)
        .into_iter()
        .map(|(f, _, _, d, _)| (fname(m, f), walk(m, fbody(m, f)).iter().position(|&n| n == d).unwrap()))
        .collect()
}

/// Substitute the local named by key into its uses and drop it.
pub fn inline_local(m: &mut Module, key: &(String, usize)) -> bool {
    for (f, block, k, d, uses) in multi_use_candidates(m) {
        if fname(m, f) == key.0 && walk(m, fbody(m, f)).get(key.1) == Some(&d) {
            let Node::VarDecl { init: Some(init), .. } = m.node(d).clone() else { unreachable!() };
            let body = fbody(m, f);
            for rf in uses {
                let c = m.deep_copy(init);
                if !replace_node(m, body, rf, c) {
                    return false;
                }
            }
            let mut st = stmts_of(m, block);
            st.remove(k);
            set_stmts(m, block, st);
            return true;
        }
    }
    false
}
