//! Size rewrites, in place, each keeping every value:
//! single-use and literal locals substituted, else after return dropped, ternary returns, loop
//! bounds from breaks, unused / constant parameters, vector constructors, compound assignment,
//! self-assignments, constant calls evaluated, and the typed folds. Also the candidates of the
//! greedy passes: multi-use locals (inline-locals) and float loop counters (float-loops).

use crate::glsl::ast::{children, tree_eq, Id, Lang, Module, Node};
use crate::glsl::dce::{self, is_bool, lit, names_in, terminates};
use crate::glsl::dec::Dec;
use crate::glsl::effects::{has_writes, walk, Effects};
use crate::glsl::fold::{self, Folder};
use crate::glsl::print::format_literal;
use crate::glsl::resolve::{is_entry, Resolver, Symbol};
use crate::glsl::tree::*;
use std::collections::{HashMap, HashSet};

/// One round of all rewrites; true if anything changed.
pub fn simplify(m: &mut Module) -> bool {
    let wgsl = m.lang == Lang::Wgsl;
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
    // WGSL has no `?:` (its `select` returns are search choices: search::state)
    let glsl_only: [fn(&mut Module) -> bool; 1] = [ternary_returns];
    let mut changed = false;
    for step in steps {
        if wgsl && glsl_only.iter().any(|g| std::ptr::fn_addr_eq(*g, step)) {
            continue;
        }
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

// ---------------------------------------------------------------- shared analysis

struct Ctx {
    funcs_list: Vec<(String, Id)>,
    funcs: HashMap<String, Id>,
    globals: HashSet<String>,
    written_globals: HashSet<String>,
    /// pointers, and all that may be written without its name (remote_names)
    pointers: HashSet<String>,
    remote: HashSet<String>,
    fx: Effects,
    /// written globals each function reads (transitively)
    reads: HashMap<String, HashSet<String>>,
}

impl Ctx {
    fn new(m: &Module) -> Ctx {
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
fn remote_names(m: &Module) -> (HashSet<String>, HashSet<String>) {
    let (mut pointers, mut remote) = (HashSet::new(), HashSet::new());
    if m.lang != Lang::Wgsl {
        return (pointers, remote);
    }
    for n in m.decls.iter().flat_map(|&d| walk(m, d)) {
        match m.node(n) {
            Node::VarDecl { name, ty, .. } | Node::Param { name, ty, .. } if m.type_name(*ty).starts_with("ptr<") => pointers.extend([name.clone()]),
            Node::VarDecl { name, init: Some(i), .. } if matches!(m.node(*i), Node::Unary { op: "&", .. }) => pointers.extend([name.clone()]),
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
fn writes_remote(m: &Module, s: Id, reads: &HashSet<String>, ctx: &Ctx) -> bool {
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

fn fbody(m: &Module, f: Id) -> Id {
    match m.node(f) {
        Node::Function { body, .. } => *body,
        _ => unreachable!(),
    }
}

fn functions(m: &Module) -> Vec<Id> {
    m.decls.iter().copied().filter(|&d| matches!(m.node(d), Node::Function { .. })).collect()
}

/// parent of every node under root
pub fn parents_of(m: &Module, root: Id) -> HashMap<Id, Id> {
    let mut out = HashMap::new();
    fn visit(m: &Module, n: Id, out: &mut HashMap<Id, Id>) {
        for c in children(m.node(n)) {
            out.insert(c, n);
            visit(m, c, out);
        }
    }
    visit(m, root, &mut out);
    out
}

/// Every Block under node, pre-order.
pub fn blocks(m: &Module, node: Id) -> Vec<Id> {
    walk(m, node).into_iter().filter(|&n| matches!(m.node(n), Node::Block { .. })).collect()
}

fn stmts(m: &Module, b: Id) -> Vec<Id> {
    match m.node(b) {
        Node::Block { stmts, .. } => stmts.clone(),
        _ => unreachable!(),
    }
}

fn set_stmts(m: &mut Module, b: Id, new: Vec<Id>) {
    if let Node::Block { stmts, .. } = m.node_mut(b) {
        *stmts = new;
    }
}

fn is_loop(m: &Module, n: Id) -> bool {
    matches!(m.node(n), Node::For { .. } | Node::While { .. } | Node::DoWhile { .. })
}

/// The index in block of the statement holding `node`, None when a loop lies in between.
fn statement_index(m: &Module, parents: &HashMap<Id, Id>, block: Id, node: Id) -> Option<usize> {
    let mut node = node;
    while let Some(&p) = parents.get(&node) {
        if p == block {
            return stmts(m, block).iter().position(|&s| s == node);
        }
        if is_loop(m, p) {
            return None;
        }
        node = p;
    }
    None
}

/// No statement writes one of names (by name; impure calls may write globals).
fn unwritten(m: &Module, stmts: &[Id], names: &HashSet<String>, ctx: &Ctx) -> bool {
    let global_reads = names.iter().any(|n| ctx.globals.contains(n));
    let remote_reads = !names.is_disjoint(&ctx.remote);
    for &s in stmts {
        if remote_reads && writes_remote(m, s, names, ctx) {
            return false;
        }
        if written_names(m, s, &ctx.funcs).iter().any(|n| names.contains(n)) {
            return false;
        }
        if global_reads && walk(m, s).iter().any(|&n| matches!(m.node(n), Node::Call { callee, .. } if ctx.fx.impure.contains(m.type_name(*callee)))) {
            return false;
        }
    }
    true
}

fn declared_in(m: &Module, stmts: &[Id]) -> HashSet<String> {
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
fn value_reads(m: &Module, init: Id, written: &HashSet<String>, ctx: &Ctx) -> (HashSet<String>, HashSet<String>) {
    let names = names_in(m, init);
    let mut reads: HashSet<String> = names.iter().filter(|n| written.contains(*n) || ctx.written_globals.contains(*n) || ctx.remote.contains(*n)).cloned().collect();
    for x in walk(m, init) {
        if let Node::Call { callee, .. } = m.node(x)
            && let Some(r) = ctx.reads.get(m.type_name(*callee)) {
                reads.extend(r.iter().cloned());
            }
    }
    (names, reads)
}

fn local_sym_of_decl(r: &Resolver) -> HashMap<Id, usize> {
    let mut out = HashMap::new();
    for (locals, _) in &r.functions {
        for &k in locals {
            out.insert(r.locals[k].decl(), k);
        }
    }
    out
}

// ---------------------------------------------------------------- single-use locals

fn inline_single_use_locals(m: &mut Module) -> bool {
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
            for (k, d) in stmts(m, block).into_iter().enumerate() {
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
                let all = stmts(m, block);
                let between = &all[k + 1..j + 1];
                let (names, reads) = value_reads(m, init, &written, &ctx);
                if !reads.is_empty() && !unwritten(m, between, &reads, &ctx) {
                    continue;
                }
                if names.iter().any(|n| declared_in(m, between).contains(n)) {
                    continue;
                }
                if !replace_node(m, body, refn, init) {
                    continue;
                }
                let mut s = stmts(m, block);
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
    let typed_ok = m.type_name(ty).is_empty() || wgsl_concrete(m, init) || matches!(m.node(init), Node::Literal(l) if l.hex_text.as_deref().is_some_and(|t| !t.starts_with("0x")));
    typed_ok && uses.iter().all(|u| !matches!(parents.get(u).map(|&p| m.node(p)), Some(Node::Unary { op: "&", .. })))
}

/// WGSL pointers: `*&x` is x, `&*p` is p, and a pointer indexes or picks a member directly:
/// `(*p)[i]` is `p[i]`, `(*p).f` is `p.f` (pointer composite access).
fn wgsl_pointers(m: &mut Module) -> bool {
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
                    && ((op == "*" && inner_op == "&") || (op == "&" && inner_op == "*")) {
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
fn wgsl_int_literals(m: &mut Module) -> bool {
    if m.lang != Lang::Wgsl {
        return false;
    }
    let user: HashSet<String> = m.decls.iter().filter_map(|&d| match m.node(d) {
        Node::Function { name, .. } => Some(name.clone()),
        _ => None,
    }).collect();
    // builtins whose float arguments all have one type (select: the first two)
    let same_type = |name: &str| -> Option<usize> {
        match name {
            "min" | "max" | "clamp" | "mix" | "pow" | "step" | "smoothstep" | "atan2" | "distance" | "dot" | "fma" | "cross" => Some(usize::MAX),
            "select" => Some(2),
            _ => None,
        }
    };
    let float_ctor = |name: &str| matches!(name, "f32" | "vec2f" | "vec3f" | "vec4f") || name.contains("<f32>") || (name.starts_with("mat") && name.ends_with('f'));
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
fn wgsl_constructors(m: &mut Module) -> bool {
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
            let typed_vec = b.len() == 5 && name.starts_with("vec") && matches!(b[3], b'2'..=b'4') && matches!(b[4], b'f' | b'i' | b'u' | b'h');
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

// ---------------------------------------------------------------- self-assignments, literal locals

pub fn drop_self_assign(m: &mut Module) -> bool {
    for f in functions(m) {
        for block in blocks(m, fbody(m, f)) {
            for (k, s) in stmts(m, block).into_iter().enumerate() {
                if let Node::Assign { lhs, op: "=", rhs } = m.node(s)
                    && matches!(m.node(*lhs), Node::Ident { .. }) && tree_eq(m, *rhs, m, *lhs, false) {
                        let mut st = stmts(m, block);
                        st.remove(k);
                        set_stmts(m, block, st);
                        return true;
                    }
            }
        }
    }
    false
}

const SHORT_LITERAL: usize = 4;

fn literal_locals(m: &mut Module) -> bool {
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
                && sym.nodes[1..].iter().all(|r| matches!(parents.get(r).map(|&p| m.node(p)), Some(Node::Member { expr, .. }) if expr == r));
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
            let mut s = stmts(m, block);
            if let Some(pos) = s.iter().position(|&x| x == d) {
                s.remove(pos);
            }
            set_stmts(m, block, s);
            return true;
        }
    }
    false
}

// ---------------------------------------------------------------- else after return, ternaries

fn drop_else_after_return(m: &mut Module) -> bool {
    for f in functions(m) {
        for block in blocks(m, fbody(m, f)) {
            for (k, s) in stmts(m, block).into_iter().enumerate() {
                if let Node::If { then, other: Some(o), .. } = m.node(s).clone()
                    && terminates(m, then) {
                        if let Node::If { other, .. } = m.node_mut(s) {
                            *other = None;
                        }
                        let mut st = stmts(m, block);
                        st.insert(k + 1, o);
                        set_stmts(m, block, st);
                        return true;
                    }
            }
        }
    }
    false
}

fn single_return(m: &Module, mut s: Id) -> Option<Id> {
    while let Node::Block { stmts, .. } = m.node(s) {
        if stmts.len() != 1 {
            break;
        }
        s = stmts[0];
    }
    match m.node(s) {
        Node::Return { expr: Some(e) } => Some(*e),
        _ => None,
    }
}

fn ternary_returns(m: &mut Module) -> bool {
    for f in functions(m) {
        for block in blocks(m, fbody(m, f)) {
            let st = stmts(m, block);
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

fn single_break(m: &Module, mut s: Id) -> bool {
    while let Node::Block { stmts, .. } = m.node(s) {
        if stmts.len() != 1 {
            break;
        }
        s = stmts[0];
    }
    matches!(m.node(s), Node::Keyword { word: "break" })
}

fn loop_bound_from_break(m: &mut Module) -> bool {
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
            let bs = stmts(m, body);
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

// ---------------------------------------------------------------- parameters

fn prune_params(m: &mut Module) -> bool {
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
            let args: Vec<Id> = sites.iter().map(|&c| match m.node(c) {
                Node::Call { args, .. } => args[i],
                _ => unreachable!(),
            }).collect();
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
                let c = if m.lang == Lang::Wgsl && !is_bool(m, first, None) { wgsl_literal_as(m, first, &ptype).unwrap() } else { m.deep_copy(first) };
                replace_node(m, body, n, c);
            }
            drop_param(m);
            return true;
        }
    }
    false
}

// ---------------------------------------------------------------- vector constructors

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

// ---------------------------------------------------------------- compound assignment

pub fn compound_assign(m: &mut Module) -> bool {
    let ctx = Ctx::new(m);
    let has_matrix = m.decls.iter().any(|&d| walk(m, d).iter().any(|&n| matches!(m.node(n), Node::Type { name, .. } if name.starts_with("mat"))));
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

// ---------------------------------------------------------------- multi-use locals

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
            let st = stmts(m, block);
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
                if walk(m, *init).iter().any(|&x| matches!(m.node(x), Node::Call { callee, .. } if ctx.funcs.contains_key(m.type_name(*callee)))) {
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
                out.push((*f, block, k, d, nodes[1..].to_vec()));
            }
        }
    }
    out
}

fn fname(m: &Module, f: Id) -> String {
    m.name(f).unwrap().to_string()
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
            let mut st = stmts(m, block);
            st.remove(k);
            set_stmts(m, block, st);
            return true;
        }
    }
    false
}

// ---------------------------------------------------------------- float loop counters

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
                {
                    let l = int_literal(m, other)?;
                    plan.push(PlanStep::Lit(l))
                }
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

// ---------------------------------------------------------------- constant calls

/// A literal, a negated one, true / false, or a constructor of those.
pub fn is_constant(m: &Module, e: Id) -> bool {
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
    let ret = stmts(m, body)[0];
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
    let st = stmts(m, *body);
    st.len() == 1
        && matches!(m.node(st[0]), Node::Return { expr: Some(e) } if !has_writes(m, *e))
        && !params.iter().any(|&p| is_out(m, p))
}

fn constant_calls(m: &mut Module) -> bool {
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
                && replace_node(m, body, n, v) {
                    return true;
                }
        }
    }
    false
}
