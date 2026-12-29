//! Dead variable reuse. `float p = e;` becomes `m = e;` (every use of p becomes m) when an
//! earlier local or in parameter m of the same type is dead from there on. Repeated until no pair
//! merges; each merge is checked by resolving the names again.

use crate::glsl::ast::{Id, Lang, Module, Node};
use crate::glsl::effects::walk;
use crate::glsl::resolve::{Resolver, Symbol};
use crate::glsl::tree::{functions, lhs_root, parents_of};
use std::collections::HashMap;

pub fn reuse_dead_vars(m: &mut Module) -> usize {
    let mut merges = 0;
    while merge_one(m) {
        merges += 1;
    }
    merges
}

fn check_binding(m: &Module, decl: Id, uses: &[Id]) {
    let r = Resolver::new(m, &m.decls).expect("reuse: resolve");
    let sym = r.locals.iter().find(|s| s.decl() == decl).expect("reuse: declaration lost");
    assert!(uses.iter().all(|u| sym.nodes.contains(u)), "GLSL variable reuse: uses merged into '{}' bind elsewhere (reuse bug)", sym.name);
}

fn merge_one(m: &mut Module) -> bool {
    let r = Resolver::new(m, &m.decls).expect("reuse: resolve");
    let locals: Vec<Vec<Symbol>> = r.functions.iter().map(|(ls, _)| ls.iter().map(|&k| r.locals[k].clone()).collect()).collect();
    drop(r);
    for (f, local_syms) in functions(m).into_iter().zip(locals) {
        let Node::Function { body: fbody, .. } = m.node(f).clone() else { unreachable!() };
        let order = walk(m, fbody);
        let index: HashMap<Id, usize> = order.iter().enumerate().map(|(k, &n)| (n, k)).collect();
        let parent = parents_of(m, fbody);
        let span = |n: Id| -> (usize, usize) { (index[&n], index[&n] + walk(m, n).len()) };
        let ancestors = |mut n: Id| -> Vec<Id> {
            let mut out = Vec::new();
            while let Some(&p) = parent.get(&n) {
                out.push(p);
                n = p;
            }
            out
        };
        let vars: Vec<&Symbol> = local_syms
            .iter()
            .filter(|s| {
                matches!(m.node(s.decl()), Node::VarDecl { kind: "", .. })
                    && parent.get(&s.decl()).is_some_and(|&p| matches!(m.node(p), Node::Block { .. }))
            })
            .collect();
        // WGSL: parameters are immutable
        let wgsl = m.lang == Lang::Wgsl;
        // (a pointer kept in a local may read one where its name isn't)
        let pointed = order.iter().any(|&n| {
            matches!(m.node(n), Node::VarDecl { init: Some(i), .. } if walk(m, *i).iter().any(|&x| matches!(m.node(x), Node::Unary { op: "&", .. })))
        });
        if pointed {
            continue;
        }
        let params: Vec<&Symbol> =
            local_syms.iter().filter(|s| !wgsl && matches!(m.node(s.decl()), Node::Param { qual: "" | "in", .. })).collect();
        let decl_names: Vec<(usize, String)> = order
            .iter()
            .filter_map(|&n| match m.node(n) {
                Node::VarDecl { name, .. } => Some((index[&n], name.clone())),
                _ => None,
            })
            .collect();
        for p in &vars {
            let pd = p.decl();
            let Node::VarDecl { ty: pty, init: Some(pinit), .. } = m.node(pd).clone() else { continue };
            let p_at = index[&pd];
            let p_anc = ancestors(pd);
            let p_block = p_anc[0];
            // (a loop's continuing block sees the body's declarations)
            let p_scope = parent.get(&p_block).copied().filter(|&l| matches!(m.node(l), Node::Loop { .. })).unwrap_or(p_block);
            let p_scope_end = span(p_scope).1;
            let init_span = span(pinit);
            for mm in params.iter().chain(vars.iter()) {
                let md = mm.decl();
                if std::ptr::eq(*mm, *p) {
                    continue;
                }
                let mty = match m.node(md) {
                    Node::VarDecl { ty, .. } | Node::Param { ty, .. } => *ty,
                    _ => unreachable!(),
                };
                // WGSL: `var x = e;` has e's type, unknown here: only declared types compare
                if m.type_key(mty) != m.type_key(pty) || (wgsl && m.type_name(pty).is_empty()) {
                    continue;
                }
                let (m_block, m_at): (Id, i64) = if matches!(m.node(md), Node::Param { .. }) {
                    (fbody, -1)
                } else {
                    let at = index[&md] as i64;
                    if at >= p_at as i64 {
                        continue;
                    }
                    (parent[&md], at)
                };
                if !p_anc.contains(&m_block) {
                    continue;
                }
                // loops enclosing p's declaration but not m's
                let mut loops = Vec::new();
                for &a in &p_anc {
                    if a == m_block {
                        break;
                    }
                    if matches!(m.node(a), Node::For { .. } | Node::While { .. } | Node::DoWhile { .. } | Node::Loop { .. }) {
                        loops.push(a);
                    }
                }
                let refs: Vec<usize> = mm.nodes[1..].iter().map(|n| index[n]).collect();
                if let Some(&outer) = loops.last() {
                    let (lo, hi) = span(outer);
                    if refs.iter().any(|&k| lo <= k && k < hi) || refs.iter().any(|&k| k > p_at) {
                        continue;
                    }
                } else if refs.iter().any(|&k| k > p_at && !(init_span.0 <= k && k < init_span.1)) {
                    continue;
                }
                if decl_names.iter().any(|(k, name)| m_at < *k as i64 && *k < p_scope_end && *name == mm.name) {
                    continue;
                }
                // `m = (m = x) + ...` / `m = m++`: p's value may not write m itself
                if walk(m, pinit).iter().any(|&n| match m.node(n) {
                    Node::Assign { lhs, .. } | Node::IncDec { lhs, .. } => {
                        matches!(m.node(lhs_root(m, *lhs)), Node::Ident { name } if *name == mm.name)
                    }
                    _ => false,
                }) {
                    continue;
                }
                // merge
                let Node::Block { stmts, .. } = m.node(p_block).clone() else { unreachable!() };
                let k = stmts.iter().position(|&s| s == pd).unwrap();
                let target = m.add(Node::Ident { name: mm.name.clone() });
                let assign = m.add(Node::Assign { lhs: target, op: "=", rhs: pinit });
                if let Node::Block { stmts, .. } = m.node_mut(p_block) {
                    stmts[k] = assign;
                }
                let new_name = mm.name.clone();
                for &n in &p.nodes[1..] {
                    m.set_name(n, &new_name);
                }
                let mut uses = vec![target];
                uses.extend_from_slice(&p.nodes[1..]);
                check_binding(m, md, &uses);
                return true;
            }
        }
    }
    false
}
