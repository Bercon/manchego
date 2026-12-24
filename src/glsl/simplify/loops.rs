//! Loops: a bound from the break at the body's start, and the counters that can be floats
//! (the greedy pass float-loops).

use super::analysis::local_sym_of_decl;
use super::{is_ident, unwrap_blocks};
use crate::glsl::ast::{Id, Lang, Module, Node};
use crate::glsl::dce::lit;
use crate::glsl::dec::Dec;
use crate::glsl::effects::walk;
use crate::glsl::resolve::{Resolver, Symbol};
use crate::glsl::tree::*;

fn single_break(m: &Module, s: Id) -> bool {
    matches!(m.node(unwrap_blocks(m, s)), Node::Keyword { word: "break" })
}

pub(super) fn loop_bound_from_break(m: &mut Module) -> bool {
    for f in functions(m) {
        for lp in walk(m, fbody(m, f)) {
            let Node::For { init, cond: Some(cond), update: Some(update), body } = m.node(lp).clone() else { continue };
            let [init] = init[..] else { continue };
            let Node::VarDecl { name, ty, init: Some(iv), kind, .. } = m.node(init).clone() else { continue };
            // (WGSL: `var i = 0` or `var i: i32 = 0`; never a suffixed literal, which stays as written)
            let int = crate::glsl::types::declared_type(&crate::glsl::types::ScopedTypes::new(m, &[]), m, ty, Some(iv), kind) == "int";
            if !int || !matches!(m.node(iv), Node::Literal(l) if l.hex_text.is_none()) {
                continue;
            }
            let Node::Binary { op: cop, left: cl, right: cr } = m.node(cond).clone() else { continue };
            if !matches!(cop, "<" | "<=") || !is_ident(m, cl, &name) {
                continue;
            }
            let Node::Literal(bound_lit) = m.node(cr).clone() else { continue };
            if bound_lit.is_float || bound_lit.hex_text.is_some() {
                continue;
            }
            if !matches!(m.node(update), Node::IncDec { lhs, op: "++", .. } if is_ident(m, *lhs, &name)) {
                continue;
            }
            let bs = stmts_of(m, body);
            if bs.is_empty() {
                continue;
            }
            let Node::If { cond: fc, then, other: None } = m.node(bs[0]).clone() else { continue };
            if !single_break(m, then) {
                continue;
            }
            let Node::Binary { op: fop, left, right } = m.node(fc).clone() else { continue };
            if !matches!(fop, ">=" | ">") {
                continue;
            }
            let Node::Literal(lim) = m.node(right).clone() else { continue };
            if lim.hex_text.is_some() {
                continue;
            }
            let float_of_i = matches!(m.node(left), Node::Call { callee, args } if matches!(m.node(*callee), Node::Type { name: t, precision: "" } if t == "float" || t == "f32") && args.len() == 1 && is_ident(m, args[0], &name));
            let stop: i128 = if is_ident(m, left, &name) && !lim.is_float {
                lim.value.to_i128().unwrap() + (fop == ">") as i128
            } else if float_of_i && lim.is_float {
                let floor = floor_dec(&lim.value);
                if fop == ">" {
                    floor + 1
                } else if lim.value.is_integer() {
                    floor
                } else {
                    floor + 1
                }
            } else {
                continue;
            };
            let bound = bound_lit.value.to_i128().unwrap() + (cop == "<=") as i128;
            let i = m.add(Node::Ident { name });
            let l = m.add(Node::Literal(lit(Dec::from_i64(bound.min(stop) as i64), false)));
            let c = m.add(Node::Binary { op: "<", left: i, right: l });
            if let Node::For { cond, .. } = m.node_mut(lp) {
                *cond = Some(c);
            }
            let mut bs = bs;
            bs.remove(0);
            set_stmts(m, body, bs);
            return true;
        }
    }
    false
}

fn floor_dec(d: &Dec) -> i128 {
    let t = d.to_i128().unwrap();
    if d.is_negative() && !d.is_integer() { t - 1 } else { t }
}

fn int_literal(m: &Module, e: Id) -> Option<Id> {
    let l = match m.node(e) {
        Node::Unary { op: "-", expr } => *expr,
        _ => e,
    };
    matches!(m.node(l), Node::Literal(x) if !x.is_float && x.hex_text.is_none()).then_some(l)
}

#[derive(Clone, Copy)]
enum PlanStep {
    Lit(Id),
    Cast(Id),
    /// WGSL: the update `k++` / `k--` becomes `k+=1` / `k-=1` (`++` takes integers only)
    Step(Id),
}

/// GLSL: `for(int k=0;...)` with k used only in float(k), in the update and against int
/// literals. WGSL: `for(var k=0;...)` (or `var k:i32=0`) with k used only in f32(k), in the update
/// and in comparisons with abstract int literals (which take k's type: they stay as written).
fn float_loop_plan(m: &Module, f: Id, lp: Id, sym: &Symbol) -> Option<Vec<PlanStep>> {
    let wgsl = m.lang == Lang::Wgsl;
    let Node::For { init, update, .. } = m.node(lp).clone() else { return None };
    let [d] = init[..] else { return None };
    let Node::VarDecl { kind, ty, init: Some(dinit), .. } = m.node(d).clone() else { return None };
    let int = match wgsl {
        true => kind.is_empty() && matches!(m.type_name(ty), "" | "i32"),
        false => m.type_name(ty) == "int",
    };
    if !int {
        return None;
    }
    let first = int_literal(m, dinit)?;
    let upd_ok = match update.map(|u| m.node(u)) {
        Some(Node::IncDec { .. }) => true,
        Some(Node::Assign { op, rhs, .. }) => matches!(*op, "+=" | "-=") && int_literal(m, *rhs).is_some(),
        _ => false,
    };
    if !upd_ok {
        return None;
    }
    let parents = parents_of(m, fbody(m, f));
    let mut plan = vec![PlanStep::Lit(first)];
    let update = update.unwrap();
    match m.node(update) {
        Node::Assign { rhs, .. } if !wgsl => plan.push(PlanStep::Lit(int_literal(m, *rhs).unwrap())),
        Node::IncDec { .. } if wgsl => plan.push(PlanStep::Step(update)),
        _ => {}
    }
    let upd_lhs = match m.node(update) {
        Node::IncDec { lhs, .. } | Node::Assign { lhs, .. } => Some(*lhs),
        _ => None,
    };
    let cast = if wgsl { "f32" } else { "float" };
    for &rf in &sym.nodes[1..] {
        let p = parents.get(&rf).copied();
        if p == Some(update) || Some(rf) == upd_lhs {
            continue;
        }
        let p = p?;
        match m.node(p) {
            Node::Call { callee, args } if m.type_name(*callee) == cast && args.len() == 1 => plan.push(PlanStep::Cast(p)),
            Node::Binary { op, left, right } if wgsl && matches!(*op, "==" | "!=" | "<" | ">" | "<=" | ">=") => {
                int_literal(m, if *left == rf { *right } else { *left })?;
            }
            Node::Binary { op, left, right } if !wgsl && matches!(*op, "+" | "-" | "*" | "/" | "==" | "!=" | "<" | ">" | "<=" | ">=") => {
                let other = if *left == rf { *right } else { *left };
                plan.push(PlanStep::Lit(int_literal(m, other)?));
            }
            _ => return None,
        }
    }
    plan.iter().any(|s| matches!(s, PlanStep::Cast(_))).then_some(plan)
}

fn float_loop_candidates(m: &Module) -> Vec<(Id, usize, Id, Vec<PlanStep>)> {
    let r = Resolver::new(m, &m.decls).expect("simplify: resolve");
    let sym_of = local_sym_of_decl(&r);
    let mut out = Vec::new();
    for f in functions(m) {
        for (k, n) in walk(m, fbody(m, f)).into_iter().enumerate() {
            if let Node::For { init, .. } = m.node(n)
                && let [i] = init[..]
                && let Some(&s) = sym_of.get(&i)
                    && let Some(plan) = float_loop_plan(m, f, n, &r.locals[s]) {
                        out.push((f, k, n, plan));
                    }
        }
    }
    out
}

/// Loops whose counter can become a float, as (function name, position among its body's nodes).
pub fn float_loops(m: &Module) -> Vec<(String, usize)> {
    float_loop_candidates(m).into_iter().map(|(f, k, _, _)| (fname(m, f), k)).collect()
}

/// Make the counter of the loop named by key a float.
pub fn float_loop(m: &mut Module, key: &(String, usize)) -> bool {
    for (f, k, lp, plan) in float_loop_candidates(m) {
        if (fname(m, f), k) != *key {
            continue;
        }
        let Node::For { init, .. } = m.node(lp).clone() else { unreachable!() };
        let d = init[0];
        let Node::VarDecl { ty, .. } = m.node(d).clone() else { unreachable!() };
        let precision = m.type_key(ty).1;
        // WGSL: `var k=0.`, the type from the literal
        let t = m.add(Node::Type { name: if m.lang == Lang::Wgsl { String::new() } else { "float".to_string() }, precision });
        if let Node::VarDecl { ty, .. } = m.node_mut(d) {
            *ty = t;
        }
        let body = fbody(m, f);
        for step in plan {
            match step {
                PlanStep::Lit(l) => {
                    if let Node::Literal(x) = m.node_mut(l) {
                        x.is_float = true;
                    }
                }
                PlanStep::Cast(c) => {
                    let Node::Call { args, .. } = m.node(c).clone() else { unreachable!() };
                    replace_node(m, body, c, args[0]);
                }
                PlanStep::Step(u) => {
                    let Node::IncDec { lhs, op, .. } = m.node(u).clone() else { unreachable!() };
                    let one = m.add(Node::Literal(lit(Dec::from_i64(1), false)));
                    *m.node_mut(u) = Node::Assign { lhs, op: if op == "++" { "+=" } else { "-=" }, rhs: one };
                }
            }
        }
        return true;
    }
    false
}
