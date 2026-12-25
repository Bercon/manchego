//! The rewrites WGSL alone has: pointers, float literals as ints, constructors.

use crate::glsl::ast::{Id, Lang, Module, Node};
use crate::glsl::effects::walk;
use crate::glsl::print::format_literal;
use crate::glsl::tree::*;
use std::collections::HashSet;

/// WGSL pointers: `*&x` is x, `&*p` is p, and a pointer indexes or picks a member directly:
/// `(*p)[i]` is `p[i]`, `(*p).f` is `p.f` (pointer composite access).
pub(super) fn wgsl_pointers(m: &mut Module) -> bool {
    if m.lang != Lang::Wgsl {
        return false;
    }
    let mut changed = false;
    for f in functions(m) {
        for n in walk(m, fbody(m, f)) {
            let kids = expr_children(m, n);
            if kids.is_empty() {
                continue;
            }
            let mut new = kids.clone();
            for (k, &c) in kids.iter().enumerate() {
                let Node::Unary { op, expr } = m.node(c).clone() else { continue };
                // the inner of `*&x` / `&*p`
                if let Node::Unary { op: inner_op, expr: x } = m.node(expr).clone()
                    && ((op == "*" && inner_op == "&") || (op == "&" && inner_op == "*"))
                {
                    new[k] = x;
                    continue;
                }
                // `(*p)[i]`, `(*p).f`: the deref is the indexed / member expression
                let is_base = k == 0 && matches!(m.node(n), Node::Index { .. } | Node::Member { .. });
                if op == "*" && is_base {
                    new[k] = expr;
                }
            }
            if new != kids {
                set_expr_children(m, n, &new);
                changed = true;
            }
        }
    }
    changed
}

/// WGSL: an integral float literal (`2.`, `-4.`) the other side converts: `2` is an abstract int,
/// which becomes the float type it meets. Where: beside a concrete operand of an arithmetic or
/// comparison operator (the source is valid, so that operand is a float), as an assignment's
/// value, a typed declaration's or return's value, a user function's argument, a float
/// constructor's argument (`vec3f(1.)`), a builtin's argument whose other arguments share its
/// type and one of them is concrete.
pub(super) fn wgsl_int_literals(m: &mut Module) -> bool {
    if m.lang != Lang::Wgsl {
        return false;
    }
    let user: HashSet<String> = m
        .decls
        .iter()
        .filter_map(|&d| match m.node(d) {
            Node::Function { name, .. } => Some(name.clone()),
            _ => None,
        })
        .collect();
    // builtins whose float arguments all have one type (select: the first two)
    let same_type = |name: &str| -> Option<usize> {
        match name {
            "min" | "max" | "clamp" | "mix" | "pow" | "step" | "smoothstep" | "atan2" | "distance" | "dot" | "fma" | "cross" => {
                Some(usize::MAX)
            }
            "select" => Some(2),
            _ => None,
        }
    };
    let float_ctor = |name: &str| {
        matches!(name, "f32" | "vec2f" | "vec3f" | "vec4f") || name.contains("<f32>") || (name.starts_with("mat") && name.ends_with('f'))
    };
    let concrete = Concrete::new(m);
    let wgsl_concrete = |m: &Module, e: Id| concrete.is(m, e);
    let mut todo: Vec<Id> = Vec::new();
    for f in functions(m) {
        let Node::Function { ret, body, .. } = m.node(f).clone() else { unreachable!() };
        let typed_ret = !m.type_name(ret).is_empty();
        let all = walk(m, body);
        for n in all {
            match m.node(n).clone() {
                Node::Binary { op: "+" | "-" | "*" | "/" | "%" | "<" | ">" | "<=" | ">=" | "==" | "!=", left, right } => {
                    if wgsl_concrete(m, right) {
                        todo.push(left);
                    }
                    if wgsl_concrete(m, left) {
                        todo.push(right);
                    }
                }
                Node::Assign { rhs, .. } => todo.push(rhs),
                Node::VarDecl { ty, init: Some(i), .. } if !m.type_name(ty).is_empty() => todo.push(i),
                Node::Return { expr: Some(e) } if typed_ret => todo.push(e),
                Node::Call { callee, args } => {
                    let name = m.type_name(callee).to_string();
                    if user.contains(&name) || float_ctor(&name) {
                        todo.extend(args);
                    } else if let Some(k) = same_type(&name) {
                        let group = &args[..k.min(args.len())];
                        if group.iter().any(|&a| wgsl_concrete(m, a)) {
                            todo.extend(group);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    let mut changed = false;
    for e in todo {
        let l = match m.node(e) {
            Node::Unary { op: "-", expr } => *expr,
            _ => e,
        };
        let Node::Literal(lit) = m.node(l).clone() else { continue };
        if !lit.is_float || lit.hex_text.is_some() || !lit.value.is_integer() {
            continue;
        }
        let int = crate::glsl::ast::Literal { value: lit.value.clone(), is_float: false, hex_text: None };
        if format_literal(&int).len() >= format_literal(&lit).len() || lit.value.to_i128().is_none_or(|v| v.abs() >= 1 << 31) {
            continue;
        }
        *m.node_mut(l) = Node::Literal(int);
        changed = true;
    }
    changed
}

/// WGSL constructors: `vec3f(0.)` is `vec3f()`; with two or more arguments one of which is
/// concrete (every component of `vec3f(..)` is an f32 or abstract, so that one fixes the element
/// type) `vec3f(` is `vec3(`.
pub(super) fn wgsl_constructors(m: &mut Module) -> bool {
    if m.lang != Lang::Wgsl {
        return false;
    }
    // the constants and functions stay as they are below (only constructor names change)
    let concrete = Concrete::new(m);
    let mut changed = false;
    for f in functions(m) {
        for n in walk(m, fbody(m, f)) {
            let Node::Call { callee, args } = m.node(n).clone() else { continue };
            let name = m.type_name(callee).to_string();
            let b = name.as_bytes();
            let typed_vec =
                b.len() == 5 && name.starts_with("vec") && matches!(b[3], b'2'..=b'4') && matches!(b[4], b'f' | b'i' | b'u' | b'h');
            if !typed_vec {
                continue;
            }
            let zero = args.len() == 1 && matches!(m.node(args[0]), Node::Literal(l) if l.hex_text.is_none() && l.value.is_zero());
            if zero {
                if let Node::Call { args, .. } = m.node_mut(n) {
                    args.clear();
                }
                changed = true;
            } else if args.len() >= 2 && args.iter().any(|&a| concrete.is(m, a)) {
                let short = name[..4].to_string();
                if let Node::Type { name, .. } = m.node_mut(callee) {
                    *name = short;
                }
                changed = true;
            }
        }
    }
    changed
}
