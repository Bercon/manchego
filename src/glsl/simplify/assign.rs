//! Assignments: self-assignments dropped, `a = a + b` as `a += b`, `a += 1` as `a++`.

use super::analysis::Ctx;
use crate::glsl::ast::{Id, Module, Node, tree_eq};
use crate::glsl::dec::Dec;
use crate::glsl::effects::{has_writes, walk};
use crate::glsl::resolve::Resolver;
use crate::glsl::tree::*;
use std::collections::HashMap;

pub fn drop_self_assign(m: &mut Module) -> bool {
    for f in functions(m) {
        for block in blocks(m, fbody(m, f)) {
            for (k, s) in stmts_of(m, block).into_iter().enumerate() {
                if let Node::Assign { lhs, op: "=", rhs } = m.node(s)
                    && matches!(m.node(*lhs), Node::Ident { .. })
                    && tree_eq(m, *rhs, m, *lhs, false)
                {
                    let mut st = stmts_of(m, block);
                    st.remove(k);
                    set_stmts(m, block, st);
                    return true;
                }
            }
        }
    }
    false
}

pub fn compound_assign(m: &mut Module) -> bool {
    let ctx = Ctx::new(m);
    let has_matrix =
        m.decls.iter().any(|&d| walk(m, d).iter().any(|&n| matches!(m.node(n), Node::Type { name, .. } if name.starts_with("mat"))));
    let decls = m.decls.clone();
    let r = Resolver::new(m, &decls).expect("simplify: resolve");
    let mut counter_type: HashMap<Id, String> = HashMap::new();
    for (locals, _) in &r.functions {
        for &k in locals {
            let s = &r.locals[k];
            let t = crate::glsl::resolve::decl_type(m, s.decl()).unwrap_or("");
            if t == "int" || t == "float" {
                for &n in &s.nodes {
                    counter_type.insert(n, t.to_string());
                }
            }
        }
    }
    drop(r);
    let mut changed = false;
    for f in functions(m) {
        for n in walk(m, fbody(m, f)) {
            let Node::Assign { lhs, op: "=", rhs } = m.node(n).clone() else { continue };
            let Node::Binary { op: bop, left, right } = m.node(rhs).clone() else { continue };
            if !matches!(bop, "+" | "-" | "*" | "/") || !ctx.fx.pure(m, lhs) {
                continue;
            }
            let new_op = crate::glsl::parse::intern(&format!("{bop}="));
            // `a = a + (a = b)` would read a after the inner write
            if tree_eq(m, left, m, lhs, false) && !has_writes(m, right) {
                if let Node::Assign { op, rhs, .. } = m.node_mut(n) {
                    *op = new_op;
                    *rhs = right;
                }
                changed = true;
            } else if tree_eq(m, right, m, lhs, false) && matches!(bop, "+" | "*") && !(bop == "*" && has_matrix) && ctx.fx.pure(m, left) {
                if let Node::Assign { op, rhs, .. } = m.node_mut(n) {
                    *op = new_op;
                    *rhs = left;
                }
                changed = true;
            }
        }
        for n in walk(m, fbody(m, f)) {
            let slots: Vec<(usize, Id)> = match m.node(n) {
                Node::Block { stmts, .. } => stmts.iter().copied().enumerate().collect(),
                Node::For { update: Some(u), .. } => vec![(usize::MAX, *u)],
                _ => continue,
            };
            for (k, s) in slots {
                let Node::Assign { lhs, op, rhs } = m.node(s).clone() else { continue };
                if !matches!(op, "+=" | "-=") {
                    continue;
                }
                let Node::Literal(l) = m.node(rhs).clone() else { continue };
                if l.value != Dec::from_i64(1) || !matches!(m.node(lhs), Node::Ident { .. }) {
                    continue;
                }
                if counter_type.get(&lhs).map(|s| s.as_str()) != Some(if l.is_float { "float" } else { "int" }) {
                    continue;
                }
                let inc = m.add(Node::IncDec { lhs, op: if op == "+=" { "++" } else { "--" }, prefix: false });
                match m.node_mut(n) {
                    Node::Block { stmts, .. } => stmts[k] = inc,
                    Node::For { update, .. } => *update = Some(inc),
                    _ => {}
                }
                changed = true;
            }
        }
    }
    changed
}
