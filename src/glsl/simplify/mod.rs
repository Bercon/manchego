//! Size rewrites, in place, each keeping every value:
//! single-use and literal locals substituted, else after return dropped, ternary returns, loop
//! bounds from breaks, unused / constant parameters, vector constructors, compound assignment,
//! self-assignments, constant calls evaluated, and the typed folds. Also the candidates of the
//! greedy passes: multi-use locals (inline-locals) and float loop counters (float-loops).

mod analysis;
mod assign;
mod calls;
mod locals;
mod loops;
mod wgsl;

pub use assign::{compound_assign, drop_self_assign};
pub use locals::{inline_local, multi_use_candidates, multi_use_locals};
pub use loops::{float_loop, float_loops};

use crate::glsl::ast::{tree_eq, Id, Lang, Module, Node};
use crate::glsl::dce::{self, terminates};
use crate::glsl::effects::walk;
use crate::glsl::fold;
use crate::glsl::tree::*;
use calls::{constant_calls, prune_params};
use locals::{inline_single_use_locals, literal_locals};
use loops::loop_bound_from_break;
use wgsl::{wgsl_constructors, wgsl_int_literals, wgsl_pointers};

/// One round of all rewrites; true if anything changed.
pub fn simplify(m: &mut Module) -> bool {
    let steps: [fn(&mut Module) -> bool; 14] = [
        wgsl_pointers,
        wgsl_int_literals,
        wgsl_constructors,
        fold::fold,
        drop_self_assign,
        literal_locals,
        inline_single_use_locals,
        drop_else_after_return,
        ternary_returns,
        loop_bound_from_break,
        prune_params,
        vector_ctors,
        compound_assign,
        constant_calls,
    ];
    let mut changed = false;
    for step in steps {
        while step(m) {
            changed = true;
        }
    }
    changed
}

/// Dead code removal and the rewrites until nothing changes.
pub fn simplify_all(m: &mut Module) {
    dce::remove_dead_code(m);
    while simplify(m) {
        dce::remove_dead_code(m);
    }
}

fn drop_else_after_return(m: &mut Module) -> bool {
    for f in functions(m) {
        for block in blocks(m, fbody(m, f)) {
            for (k, s) in stmts_of(m, block).into_iter().enumerate() {
                if let Node::If { then, other: Some(o), .. } = m.node(s).clone()
                    && terminates(m, then) {
                        if let Node::If { other, .. } = m.node_mut(s) {
                            *other = None;
                        }
                        let mut st = stmts_of(m, block);
                        st.insert(k + 1, o);
                        set_stmts(m, block, st);
                        return true;
                    }
            }
        }
    }
    false
}

/// The one statement of nested blocks, else the statement itself.
fn unwrap_blocks(m: &Module, mut s: Id) -> Id {
    while let Node::Block { stmts, .. } = m.node(s) {
        if stmts.len() != 1 {
            break;
        }
        s = stmts[0];
    }
    s
}

fn single_return(m: &Module, s: Id) -> Option<Id> {
    match m.node(unwrap_blocks(m, s)) {
        Node::Return { expr: Some(e) } => Some(*e),
        _ => None,
    }
}

fn ternary_returns(m: &mut Module) -> bool {
    // WGSL has no `?:` (its `select` returns are search choices: search::choices)
    if m.lang == Lang::Wgsl {
        return false;
    }
    for f in functions(m) {
        for block in blocks(m, fbody(m, f)) {
            let st = stmts_of(m, block);
            for (k, &s) in st.iter().enumerate() {
                let Node::If { cond, then, other } = m.node(s).clone() else { continue };
                let Some(a) = single_return(m, then) else { continue };
                if let Some(o) = other {
                    if let Some(b) = single_return(m, o) {
                        let t = m.add(Node::Ternary { cond, a, b });
                        let r = m.add(Node::Return { expr: Some(t) });
                        let mut st = st.clone();
                        st[k] = r;
                        set_stmts(m, block, st);
                        return true;
                    }
                } else if k + 1 < st.len()
                    && let Some(b) = single_return(m, st[k + 1]) {
                        let t = m.add(Node::Ternary { cond, a, b });
                        let r = m.add(Node::Return { expr: Some(t) });
                        let mut st = st.clone();
                        st.splice(k..k + 2, [r]);
                        set_stmts(m, block, st);
                        return true;
                    }
            }
        }
    }
    false
}

fn is_ident(m: &Module, e: Id, name: &str) -> bool {
    matches!(m.node(e), Node::Ident { name: n } if n == name)
}

fn vector_ctors(m: &mut Module) -> bool {
    let mut changed = false;
    for f in functions(m) {
        for n in walk(m, fbody(m, f)) {
            let Node::Call { callee, args } = m.node(n).clone() else { continue };
            let wgsl_vec = m.lang == Lang::Wgsl && matches!(m.type_name(callee), "vec2f" | "vec3f" | "vec4f" | "vec2i" | "vec3i" | "vec4i" | "vec2u" | "vec3u" | "vec4u");
            if !(wgsl_vec || matches!(m.type_name(callee), "vec2" | "vec3" | "vec4" | "ivec2" | "ivec3" | "ivec4")) || args.len() < 2 {
                continue;
            }
            let a0 = args[0];
            let lit_like = match m.node(a0) {
                Node::Literal(_) => true,
                Node::Unary { expr, .. } => matches!(m.node(*expr), Node::Literal(_)),
                _ => false,
            };
            if lit_like && args.iter().all(|&a| tree_eq(m, a, m, a0, false)) {
                if let Node::Call { args, .. } = m.node_mut(n) {
                    args.truncate(1);
                }
                changed = true;
            }
        }
    }
    changed
}
