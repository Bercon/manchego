//! Unused and constant parameters dropped, calls with constant arguments evaluated.

use super::analysis::Ctx;
use super::is_ident;
use crate::glsl::ast::{Id, Lang, Module, Node, tree_eq};
use crate::glsl::dce::{self, is_bool};
use crate::glsl::effects::{has_writes, walk};
use crate::glsl::fold::Folder;
use crate::glsl::resolve::is_entry;
use crate::glsl::tree::*;
use std::collections::HashMap;

pub(super) fn prune_params(m: &mut Module) -> bool {
    let ctx = Ctx::new(m);
    let mut calls: HashMap<String, Vec<Id>> = HashMap::new();
    for (_, f) in &ctx.funcs_list {
        for n in walk(m, fbody(m, *f)) {
            if let Node::Call { callee, .. } = m.node(n) {
                let c = m.type_name(*callee);
                if ctx.funcs.contains_key(c) {
                    calls.entry(c.to_string()).or_default().push(n);
                }
            }
        }
    }
    for (name, f) in ctx.funcs_list.clone() {
        if is_entry(&name) || !calls.contains_key(&name) {
            continue;
        }
        let sites = calls[&name].clone();
        let body = fbody(m, f);
        let written = written_names(m, body, &ctx.funcs);
        let Node::Function { params, .. } = m.node(f).clone() else { unreachable!() };
        for (i, &p) in params.iter().enumerate() {
            if is_out(m, p) {
                continue;
            }
            let pname = m.name(p).unwrap().to_string();
            let all = walk(m, body);
            let refs: Vec<Id> = all.iter().copied().filter(|&n| is_ident(m, n, &pname)).collect();
            let shadowed = all.iter().any(|&n| matches!(m.node(n), Node::VarDecl { name, .. } if *name == pname));
            let args: Vec<Id> = sites
                .iter()
                .map(|&c| match m.node(c) {
                    Node::Call { args, .. } => args[i],
                    _ => unreachable!(),
                })
                .collect();
            let drop_param = |m: &mut Module| {
                if let Node::Function { params, .. } = m.node_mut(f) {
                    params.remove(i);
                }
                for &c in &sites {
                    if let Node::Call { args, .. } = m.node_mut(c) {
                        args.remove(i);
                    }
                }
            };
            if refs.is_empty() && !shadowed && args.iter().all(|&a| ctx.fx.pure(m, a)) {
                drop_param(m);
                return true;
            }
            let first = args[0];
            if shadowed || refs.is_empty() || written.contains(&pname) || !args.iter().all(|&a| tree_eq(m, a, m, first, false)) {
                continue;
            }
            let l = match m.node(first) {
                Node::Unary { op: "-", expr } => *expr,
                _ => first,
            };
            if !(matches!(m.node(l), Node::Literal(_)) || is_bool(m, first, None)) {
                continue;
            }
            // WGSL: the literal typed as the parameter (`256u` for a u32)
            let ptype = m.node(p).clone();
            let Node::Param { ty: pty, .. } = ptype else { unreachable!() };
            let ptype = m.type_name(pty).to_string();
            if m.lang == Lang::Wgsl && !is_bool(m, first, None) && wgsl_literal_as(m, first, &ptype).is_none() {
                continue;
            }
            for &n in &refs {
                let c = if m.lang == Lang::Wgsl && !is_bool(m, first, None) {
                    wgsl_literal_as(m, first, &ptype).unwrap()
                } else {
                    m.deep_copy(first)
                };
                replace_node(m, body, n, c);
            }
            drop_param(m);
            return true;
        }
    }
    false
}

/// A literal, a negated one, true / false, or a constructor of those.
pub(super) fn is_constant(m: &Module, e: Id) -> bool {
    match m.node(e) {
        Node::Literal(_) => true,
        Node::Unary { op: "-", expr } => matches!(m.node(*expr), Node::Literal(_)),
        Node::Unary { .. } => false,
        Node::Ident { name } => name == "true" || name == "false",
        Node::Call { callee, args } => {
            matches!(m.type_name(*callee), "float" | "int" | "bool" | "vec2" | "vec3" | "vec4") && args.iter().all(|&a| is_constant(m, a))
        }
        _ => false,
    }
}

/// The value of call, if folding f's `return e;` with the constant arguments gives a constant.
fn evaluate_call(m: &mut Module, f: Id, call: Id) -> Option<Id> {
    let Node::Function { params, body, .. } = m.node(f).clone() else { unreachable!() };
    let ret = stmts_of(m, body)[0];
    let Node::Return { expr: Some(e) } = m.node(ret).clone() else { unreachable!() };
    let e = m.deep_copy(e);
    let holder = m.add(Node::Return { expr: Some(e) });
    let Node::Call { args, .. } = m.node(call).clone() else { unreachable!() };
    for (&p, &a) in params.iter().zip(&args) {
        let pname = m.name(p).unwrap().to_string();
        let a = if m.lang == Lang::Wgsl { wgsl_argument(m, p, a)? } else { a };
        substitute(m, holder, &pname, a);
    }
    let get = |m: &Module| match m.node(holder) {
        Node::Return { expr: Some(x) } => *x,
        _ => unreachable!(),
    };
    for _ in 0..50 {
        let before = m.deep_copy(get(m));
        let mut p = dce::Pass::new(m);
        let x = p.expr(m, get(m));
        if let Node::Return { expr } = m.node_mut(holder) {
            *expr = Some(x);
        }
        let mut fo = Folder::new(m);
        let x = fo.expr(m, get(m));
        if let Node::Return { expr } = m.node_mut(holder) {
            *expr = Some(x);
        }
        if tree_eq(m, before, m, get(m), false) {
            break;
        }
    }
    let x = get(m);
    is_constant(m, x).then_some(x)
}

/// WGSL: a constant argument as the parameter's type would make it, so that the function's body
/// computes with it as the call did (`f(3)` for an f32 x: `x/2` is 1.5, `3/2` would be 1). A
/// literal (or a negated one) to an f32 or i32 parameter; None for any other.
fn wgsl_argument(m: &mut Module, param: Id, arg: Id) -> Option<Id> {
    let Node::Param { ty, .. } = m.node(param) else { return None };
    let pt = crate::glsl::types::canonical_name(m, m.type_name(*ty));
    let (neg, l) = match m.node(arg) {
        Node::Literal(l) => (false, l.clone()),
        Node::Unary { op: "-", expr } => match m.node(*expr) {
            Node::Literal(l) => (true, l.clone()),
            _ => return None,
        },
        _ => return None,
    };
    if l.hex_text.is_some() {
        return None;
    }
    let l = match pt.as_str() {
        "float" => crate::glsl::ast::Literal { is_float: true, ..l },
        "int" if !l.is_float => l,
        _ => return None,
    };
    let x = m.add(Node::Literal(l));
    Some(if neg { m.add(Node::Unary { op: "-", expr: x }) } else { x })
}

fn expression_function(m: &Module, f: Id) -> bool {
    let Node::Function { params, body, .. } = m.node(f) else { return false };
    let st = stmts_of(m, *body);
    st.len() == 1 && matches!(m.node(st[0]), Node::Return { expr: Some(e) } if !has_writes(m, *e)) && !params.iter().any(|&p| is_out(m, p))
}

pub(super) fn constant_calls(m: &mut Module) -> bool {
    let funcs = funcs_ordered(m);
    let by_name: HashMap<String, Id> = funcs.iter().cloned().collect();
    for (_, caller) in &funcs {
        let body = fbody(m, *caller);
        for n in walk(m, body) {
            let Node::Call { callee, args } = m.node(n).clone() else { continue };
            let Some(&f) = by_name.get(m.type_name(callee)) else { continue };
            if args.is_empty() || !args.iter().all(|&a| is_constant(m, a)) {
                continue;
            }
            if !expression_function(m, f) {
                continue;
            }
            if let Some(v) = evaluate_call(m, f, n)
                && replace_node(m, body, n, v)
            {
                return true;
            }
        }
    }
    false
}
