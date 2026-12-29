//! Functions called once inlined (expression functions substituted, statement
//! functions spliced before the statement holding the call, out-parameter functions spliced in
//! place of the call statement), and inline_function for the greedy inline-multi pass. Functions
//! are known by name, the last declaration of a name winning.

use crate::glsl::ast::{Id, Lang, Module, Node, intern_dyn, is_stmt_choice, is_uniform};
use crate::glsl::effects::{Effects, asks_neighbours, has_writes, in_branch, walk};
use crate::glsl::resolve::is_entry;
use crate::glsl::tree::*;
use crate::wgsl::parse::{silence, silenced};
use std::collections::{HashMap, HashSet};

/// Inline every function called exactly once (repeated). Returns the inlined names.
pub fn inline_single_calls(m: &mut Module) -> Vec<String> {
    let mut done = Vec::new();
    let mut counter = max_prefix(m);
    while let Some(name) = inline_one(m, &mut counter, None) {
        let keep: Vec<Id> =
            m.decls.iter().copied().filter(|&d| !matches!(m.node(d), Node::Function { name: n, .. } if *n == name)).collect();
        m.decls = keep;
        done.push(name);
    }
    done
}

/// Inline every call of `name` and drop it; false (the module partly changed) when a call site
/// can't be inlined.
pub fn inline_function(m: &mut Module, name: &str) -> bool {
    let mut counter = max_prefix(m);
    loop {
        let any = m.decls.iter().any(|&d| match m.node(d) {
            Node::Function { body, .. } => {
                walk(m, *body).iter().any(|&n| matches!(m.node(n), Node::Call { callee, .. } if m.type_name(*callee) == name))
            }
            _ => false,
        });
        if !any {
            let keep: Vec<Id> =
                m.decls.iter().copied().filter(|&d| !matches!(m.node(d), Node::Function { name: n, .. } if n == name)).collect();
            m.decls = keep;
            return true;
        }
        if inline_one(m, &mut counter, Some(name)).is_none() {
            return false;
        }
    }
}

/// Functions other than the entry points called from two or more places.
pub fn multi_call_functions(m: &Module) -> Vec<String> {
    called_functions(m, 2..usize::MAX)
}

/// Functions other than the entry points called from exactly one place.
pub fn single_call_functions(m: &Module) -> Vec<String> {
    called_functions(m, 1..2)
}

/// Functions other than the entry points (and those called in an alternative) whose number of
/// call sites is in `count`.
fn called_functions(m: &Module, count_range: std::ops::Range<usize>) -> Vec<String> {
    let funcs = funcs_ordered(m);
    let names: HashSet<&str> = funcs.iter().map(|(n, _)| n.as_str()).collect();
    let mut count: Vec<(String, usize)> = Vec::new();
    for (_, f) in &funcs {
        let Node::Function { body, .. } = m.node(*f) else { unreachable!() };
        for n in walk(m, *body) {
            if let Node::Call { callee, .. } = m.node(n) {
                let c = m.type_name(*callee);
                if names.contains(c) {
                    match count.iter_mut().find(|(x, _)| x == c) {
                        Some(e) => e.1 += 1,
                        None => count.push((c.to_string(), 1)),
                    }
                }
            }
        }
    }
    let in_choice = called_in_choice(m);
    count.into_iter().filter(|(n, k)| count_range.contains(k) && !is_entry(n) && !in_choice.contains(n)).map(|(n, _)| n).collect()
}

/// Functions called inside an alternative (expression or statements), and those holding a
/// statement alternative (never inlined).
fn called_in_choice(m: &Module) -> HashSet<String> {
    let mut out = HashSet::new();
    for &d in &m.decls {
        if let Node::Function { body, name, .. } = m.node(d) {
            if walk(m, *body).into_iter().any(|n| is_stmt_choice(m, n)) {
                out.insert(name.clone());
            }
            for n in walk(m, *body) {
                if matches!(m.node(n), Node::Choice { .. }) {
                    for c in walk(m, n) {
                        if let Node::Call { callee, .. } = m.node(c) {
                            out.insert(m.type_name(*callee).to_string());
                        }
                    }
                }
            }
        }
    }
    out
}

fn max_prefix(m: &Module) -> u64 {
    let mut best = 0;
    for &d in &m.decls {
        for x in walk(m, d) {
            if let Node::Ident { name } | Node::VarDecl { name, .. } = m.node(x)
                && let Some(rest) = name.strip_prefix("_i")
            {
                let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
                if !digits.is_empty() && rest[digits.len()..].starts_with('_') {
                    best = best.max(digits.parse().unwrap_or(0));
                }
            }
        }
    }
    best
}

fn free_names(m: &Module, f: Id) -> HashSet<String> {
    let locals = local_names(m, f);
    walk(m, f)
        .into_iter()
        .filter_map(|n| match m.node(n) {
            // (a WGSL template type: its user word)
            Node::Ident { .. } | Node::Type { .. } => Some(m.name(n).unwrap().to_string()),
            _ => None,
        })
        .filter(|n| !locals.contains(n))
        .collect()
}

fn fparts(m: &Module, f: Id) -> (Id, Vec<Id>, Id) {
    match m.node(f) {
        Node::Function { ret, params, body, .. } => (*ret, params.clone(), *body),
        _ => unreachable!(),
    }
}

fn param_name_type(m: &Module, p: Id) -> (String, Id) {
    match m.node(p) {
        Node::Param { name, ty, .. } => (name.clone(), *ty),
        _ => unreachable!(),
    }
}

/// A literal (or negated literal) argument that fits the parameter type textually.
fn literal_fits(m: &Module, a: Id, ptype: &str) -> bool {
    let l = match m.node(a) {
        Node::Unary { op: "-", expr } => *expr,
        _ => a,
    };
    match m.node(l) {
        // WGSL: a suffixed literal fits its type, an abstract one the type it defaults to
        Node::Literal(lit) if m.lang == Lang::Wgsl => wgsl_literal_fits(lit, ptype),
        Node::Literal(lit) => lit.is_float == (ptype == "float") && (lit.is_float || ptype == "int"),
        _ => false,
    }
}

/// WGSL: the caller silences the rules the inlined function does.
fn keep_silent(m: &mut Module, f: Id, caller: Id) {
    let Node::Function { attrs: inlined, .. } = *m.node(f) else { unreachable!() };
    if let Node::Function { attrs, .. } = m.node_mut(caller)
        && inlined.contains("@diagnostic")
    {
        *attrs = intern_dyn(&silence(attrs, silenced(inlined)));
    }
}

fn inline_one(m: &mut Module, counter: &mut u64, target: Option<&str>) -> Option<String> {
    let funcs_list = funcs_ordered(m);
    let funcs: HashMap<String, Id> = funcs_list.iter().cloned().collect();
    let module_names: HashSet<String> = m.module_names().map(|d| fname(m, d)).collect();
    let mut sites: HashMap<String, Vec<(Id, Id)>> = HashMap::new();
    for (_, caller) in &funcs_list {
        let (_, _, body) = fparts(m, *caller);
        for n in walk(m, body) {
            if let Node::Call { callee, .. } = m.node(n) {
                let c = m.type_name(*callee);
                if funcs.contains_key(c) {
                    sites.entry(c.to_string()).or_default().push((*caller, n));
                }
            }
        }
    }
    let effects = Effects::new(m, &m.decls);
    let in_choice = called_in_choice(m);

    let mut candidates: Vec<(String, Id, Id, Id)> = Vec::new();
    for (name, f) in &funcs_list {
        if is_entry(name) || in_choice.contains(name) {
            continue;
        }
        let s = sites.get(name).cloned().unwrap_or_default();
        if target.is_none() && s.len() == 1 {
            candidates.push((name.clone(), *f, s[0].0, s[0].1));
        } else if Some(name.as_str()) == target {
            candidates.extend(s.iter().map(|&(c, call)| (name.clone(), *f, c, call)));
        }
    }
    for (name, f, caller, call) in candidates {
        let flocals = local_names(m, f);
        if caller == f || flocals.iter().any(|n| module_names.contains(n)) {
            continue;
        }
        let (ret, params, fbody) = fparts(m, f);
        if params.iter().any(|&p| is_out(m, p)) {
            if inline_out_call(m, f, caller, call, counter, &funcs, &effects) {
                keep_silent(m, f, caller);
                return Some(name);
            }
            continue;
        }
        let returns: Vec<Id> = walk(m, fbody).into_iter().filter(|&n| matches!(m.node(n), Node::Return { .. })).collect();
        let fstmts = stmts_of(m, fbody);
        let last = fstmts.last().copied();
        if returns.len() != 1
            || Some(returns[0]) != last
            || matches!(m.node(returns[0]), Node::Return { expr: None })
            || matches!(m.type_name(ret), "void" | "")
        {
            continue;
        }
        let caller_locals = local_names(m, caller);
        if free_names(m, f).iter().any(|n| caller_locals.contains(n)) {
            continue;
        }
        let args: Vec<Id> = match m.node(call) {
            Node::Call { args, .. } => args.clone(),
            _ => unreachable!(),
        };
        if !args.iter().all(|&a| effects.pure(m, a)) {
            continue;
        }
        let assigned = written_names(m, fbody, &funcs);
        let trivial = |m: &Module, a: Id, p: Id| -> bool {
            let (pname, pty) = param_name_type(m, p);
            if assigned.contains(&pname) {
                return false;
            }
            if let Node::Ident { name } = m.node(a) {
                return caller_locals.contains(name);
            }
            // WGSL: `&x` for a pointer parameter (parameters are never assigned)
            if m.lang == Lang::Wgsl
                && let Node::Unary { op: "&", expr } = m.node(a)
            {
                return matches!(m.node(*expr), Node::Ident { .. });
            }
            literal_fits(m, a, m.type_name(pty))
        };

        *counter += 1;
        let prefix = format!("_i{counter}_");
        let body = m.deep_copy(fbody);
        let mapping: HashMap<String, String> = flocals.iter().map(|n| (n.clone(), prefixed(&prefix, n))).collect();
        rename_locals(m, body, &mapping);
        let pnames: Vec<String> = params.iter().map(|&p| prefixed(&prefix, &param_name_type(m, p).0)).collect();

        let (_, _, caller_body) = fparts(m, caller);
        if fstmts.len() == 1 {
            // expression function: substitute in place
            let ret_stmt = stmts_of(m, body)[0];
            let Node::Return { expr: Some(e) } = m.node(ret_stmt) else { unreachable!() };
            let e = *e;
            // an expression that assigns: no parameter may be written (the argument would become
            // the target) and no argument may read what it writes (the arguments were evaluated
            // before the body)
            let ok_writes = params.iter().all(|&p| !assigned.contains(&param_name_type(m, p).0)) && {
                let written = written_names(m, e, &funcs);
                written.is_empty() || args.iter().all(|&a| names_in(m, a).is_disjoint(&written))
            };
            // an argument that asks the neighbouring pixels stays out of the body's branches
            let ok_branches = params.iter().zip(&args).enumerate().all(|(k, (_, &a))| {
                !asks_neighbours(m, a) || {
                    let parents = parents_of(m, e);
                    walk(m, e)
                        .into_iter()
                        .filter(|&n| matches!(m.node(n), Node::Ident { name } if *name == pnames[k]))
                        .all(|n| !in_branch(m, &parents, e, 0, n))
                }
            });
            if ok_writes
                && ok_branches
                && params.iter().zip(&args).enumerate().all(|(k, (&p, &a))| trivial(m, a, p) || ident_uses(m, e, &pnames[k]) == 1)
            {
                let holder = m.add(Node::Return { expr: Some(e) });
                for (k, &a) in args.iter().enumerate() {
                    substitute(m, holder, &pnames[k], a);
                }
                let Node::Return { expr: Some(new) } = m.node(holder) else { unreachable!() };
                let new = *new;
                if (m.lang == Lang::Glsl || wgsl_concrete(m, new)) && replace_node(m, caller_body, call, new) {
                    keep_silent(m, f, caller);
                    return Some(name);
                }
            }
        }

        // statement function: splice before the statement holding the call
        let Some((block, k, slot_whole, conditional)) = find_statement(m, caller_body, call) else { continue };
        let s = stmts_of(m, block)[k];
        let mut in_stmt = Vec::new();
        calls_in_stmt(m, s, &mut in_stmt);
        let others_pure = in_stmt.iter().all(|&(c, _)| effects.pure(m, c) || c == call);
        if conditional || !(slot_whole || (!effects.impure.contains(&name) && others_pure)) {
            continue;
        }
        // the body moves before the statement: nothing of the statement may assign before it
        let stmt_writes =
            slot(m, s).is_some_and(|e| has_writes(m, e)) || matches!(m.node(s), Node::Assign { lhs, .. } if has_writes(m, *lhs));
        if stmt_writes {
            continue;
        }
        let mut bstmts = stmts_of(m, body);
        let last = bstmts.pop().unwrap();
        let Node::Return { expr: Some(mut result) } = m.node(last).clone() else { unreachable!() };
        let mut decls = Vec::new();
        for (k, (&p, &a)) in params.iter().zip(&args).enumerate() {
            if trivial(m, a, p) {
                let ret_node = m.add(Node::Return { expr: Some(result) });
                let mut hs = bstmts.clone();
                hs.push(ret_node);
                let holder = m.add(Node::Block { stmts: hs, comma: false });
                substitute(m, holder, &pnames[k], a);
                let mut hs = stmts_of(m, holder);
                let r = hs.pop().unwrap();
                let Node::Return { expr: Some(x) } = m.node(r) else { unreachable!() };
                result = *x;
                bstmts = hs;
            } else {
                let ty = m.deep_copy(param_name_type(m, p).1);
                // WGSL: a parameter is immutable (and a pointer can only be a let)
                let kind = if m.lang == Lang::Wgsl { "let" } else { "" };
                decls.push(m.add(Node::VarDecl { kind, name: pnames[k].clone(), ty, init: Some(a), section: None, gone: false }));
            }
        }
        let mut spliced = decls;
        spliced.extend(bstmts);
        let mut bs = stmts_of(m, block);
        if matches!(m.node(s), Node::CallStmt { call: c } if *c == call) {
            if !effects.pure(m, result) {
                continue;
            }
            bs.splice(k..k + 1, spliced);
        } else if slot_whole
            && matches!(m.node(s), Node::VarDecl { .. } | Node::Return { .. } | Node::Assign { op: "=", .. })
            && (m.lang == Lang::Glsl || wgsl_concrete(m, result))
        {
            set_slot(m, s, result);
            bs.splice(k..k, spliced);
        } else {
            let r = prefix[..prefix.len() - 1].to_string();
            let ty = m.deep_copy(ret);
            spliced.push(m.add(Node::VarDecl { kind: "", name: r.clone(), ty, init: Some(result), section: None, gone: false }));
            let ident = m.add(Node::Ident { name: r });
            replace_in_stmt(m, s, call, ident);
            bs.splice(k..k, spliced);
        }
        set_stmts(m, block, bs);
        keep_silent(m, f, caller);
        return Some(name);
    }
    None
}

/// A void body without `return;`, None when a return sits
/// where it can't be removed.
fn without_early_returns(m: &mut Module, stmts: &[Id]) -> Option<Vec<Id>> {
    let mut out = Vec::new();
    for (i, &s) in stmts.iter().enumerate() {
        if let Node::Return { expr } = m.node(s) {
            return (expr.is_none() && i == stmts.len() - 1).then_some(out);
        }
        if let Node::If { cond, then, other: None } = m.node(s).clone() {
            let ts = stmts_of(m, then);
            if ts.last().is_some_and(|&x| matches!(m.node(x), Node::Return { expr: None })) {
                let t = without_early_returns(m, &ts[..ts.len() - 1])?;
                let rest = without_early_returns(m, &stmts[i + 1..])?;
                let tb = m.add(Node::Block { stmts: t, comma: false });
                let rb = if rest.is_empty() { None } else { Some(m.add(Node::Block { stmts: rest, comma: false })) };
                out.push(m.add(Node::If { cond, then: tb, other: rb }));
                return Some(out);
            }
        }
        if walk(m, s).iter().any(|&n| matches!(m.node(n), Node::Return { .. })) {
            return None;
        }
        out.push(s);
    }
    Some(out)
}

fn inline_out_call(m: &mut Module, f: Id, caller: Id, call: Id, counter: &mut u64, funcs: &HashMap<String, Id>, effects: &Effects) -> bool {
    let (ret, params, fbody) = fparts(m, f);
    if m.type_name(ret) != "void" {
        return false;
    }
    let (_, _, caller_body) = fparts(m, caller);
    let Some((block, k, _, conditional)) = find_statement(m, caller_body, call) else { return false };
    let s = stmts_of(m, block)[k];
    if conditional || !matches!(m.node(s), Node::CallStmt { call: c } if *c == call) {
        return false;
    }
    let caller_locals = local_names(m, caller);
    if free_names(m, f).iter().any(|n| caller_locals.contains(n)) {
        return false;
    }
    let args: Vec<Id> = match m.node(call) {
        Node::Call { args, .. } => args.clone(),
        _ => unreachable!(),
    };
    let outs: Vec<Id> = params.iter().zip(&args).filter(|(p, _)| is_out(m, **p)).map(|(_, a)| *a).collect();
    let mut out_names = HashSet::new();
    for &a in &outs {
        match m.node(a) {
            Node::Ident { name } if caller_locals.contains(name) => {
                out_names.insert(name.clone());
            }
            _ => return false,
        }
    }
    if out_names.len() != outs.len() {
        return false;
    }
    let ins: Vec<Id> = params.iter().zip(&args).filter(|(p, _)| !is_out(m, **p)).map(|(_, a)| *a).collect();
    if ins.iter().any(|&a| names_in(m, a).iter().any(|n| out_names.contains(n))) || !ins.iter().all(|&a| effects.pure(m, a)) {
        return false;
    }
    let fstmts = stmts_of(m, fbody);
    let Some(stmts) = without_early_returns(m, &fstmts) else { return false };
    let read_only: HashSet<String> = m
        .module_names()
        .filter_map(|d| match m.node(d) {
            Node::VarDecl { kind, name, .. } if is_uniform(kind) || *kind == "const" => Some(name.clone()),
            _ => None,
        })
        .collect();
    let assigned = written_names(m, fbody, funcs);
    let trivial = |m: &Module, a: Id, p: Id| -> bool {
        let (pname, pty) = param_name_type(m, p);
        if assigned.contains(&pname) {
            return false;
        }
        if let Node::Ident { name } = m.node(a) {
            return caller_locals.contains(name) || read_only.contains(name);
        }
        literal_fits(m, a, m.type_name(pty))
    };

    *counter += 1;
    let prefix = format!("_i{counter}_");
    let copies: Vec<Id> = stmts.iter().map(|&x| m.deep_copy(x)).collect();
    let holder = m.add(Node::Block { stmts: copies, comma: false });
    let flocals = local_names(m, f);
    let mapping: HashMap<String, String> = flocals.iter().map(|n| (n.clone(), prefixed(&prefix, n))).collect();
    rename_locals(m, holder, &mapping);
    let mut decls = Vec::new();
    for (&p, &a) in params.iter().zip(&args) {
        let (pname, pty) = param_name_type(m, p);
        let pn = prefixed(&prefix, &pname);
        if is_out(m, p) || trivial(m, a, p) {
            substitute(m, holder, &pn, a);
        } else {
            let ty = m.deep_copy(pty);
            decls.push(m.add(Node::VarDecl { kind: "", name: pn, ty, init: Some(a), section: None, gone: false }));
        }
    }
    let mut bs = stmts_of(m, block);
    let mut new = decls;
    new.extend(stmts_of(m, holder));
    bs.splice(k..k + 1, new);
    set_stmts(m, block, bs);
    true
}

/// The expression a simple statement evaluates first (hoisting target).
pub fn slot(m: &Module, s: Id) -> Option<Id> {
    match m.node(s) {
        Node::VarDecl { init, .. } => *init,
        Node::Assign { rhs, .. } => Some(*rhs),
        Node::CallStmt { call } => Some(*call),
        Node::Return { expr } => *expr,
        Node::If { cond, .. } => Some(*cond),
        _ => None,
    }
}

fn set_slot(m: &mut Module, s: Id, e: Id) {
    match m.node_mut(s) {
        Node::VarDecl { init, .. } => *init = Some(e),
        Node::Assign { rhs, .. } => *rhs = e,
        Node::Return { expr } => *expr = Some(e),
        _ => {}
    }
}

fn calls_in_stmt(m: &Module, s: Id, out: &mut Vec<(Id, bool)>) {
    if let Some(e) = slot(m, s) {
        calls(m, e, out, false);
    }
    if let Node::Assign { lhs, .. } = m.node(s) {
        calls(m, *lhs, out, false);
    }
}

fn replace_in_stmt(m: &mut Module, s: Id, call: Id, new: Id) {
    match m.node(s).clone() {
        Node::VarDecl { init: Some(i), .. } => {
            let x = replace_expr(m, i, call, new);
            set_slot(m, s, x);
        }
        Node::Assign { rhs, .. } => {
            let x = replace_expr(m, rhs, call, new);
            set_slot(m, s, x);
        }
        Node::CallStmt { call: c } => {
            let x = replace_expr(m, c, call, new);
            if let Node::CallStmt { call } = m.node_mut(s) {
                *call = x;
            }
        }
        Node::Return { expr: Some(e) } => {
            let x = replace_expr(m, e, call, new);
            set_slot(m, s, x);
        }
        Node::If { cond, .. } => {
            let x = replace_expr(m, cond, call, new);
            if let Node::If { cond, .. } = m.node_mut(s) {
                *cond = x;
            }
        }
        _ => {}
    }
}

/// (block, index, call is the statement's whole expression, call is conditional) for the
/// statement of some block whose own expression holds the call.
fn find_statement(m: &Module, block: Id, call: Id) -> Option<(Id, usize, bool, bool)> {
    for (k, &s) in stmts_of(m, block).iter().enumerate() {
        if let Some(e) = slot(m, s) {
            let mut cs = Vec::new();
            calls(m, e, &mut cs, false);
            for (c, conditional) in cs {
                if c == call {
                    let whole = e == call && !matches!(m.node(s), Node::If { .. } | Node::CallStmt { .. });
                    return Some((block, k, whole, conditional));
                }
            }
        }
        for child in child_blocks(m, s) {
            if let Some(r) = find_statement(m, child, call) {
                return Some(r);
            }
        }
    }
    None
}

/// Blocks under a statement where hoisted statements can go (else-if conditions can't).
pub fn child_blocks(m: &Module, s: Id) -> Vec<Id> {
    match m.node(s) {
        Node::Block { .. } => vec![s],
        Node::If { then, other, .. } => {
            let mut out = vec![*then];
            let mut other = *other;
            while let Some(o) = other {
                match m.node(o) {
                    Node::If { then, other: next, .. } => {
                        out.push(*then);
                        other = *next;
                    }
                    _ => {
                        out.push(o);
                        break;
                    }
                }
            }
            out
        }
        Node::For { body, .. } | Node::While { body, .. } | Node::DoWhile { body, .. } | Node::Switch { body, .. } => vec![*body],
        Node::Loop { body, continuing } => std::iter::once(*body).chain(*continuing).collect(),
        Node::Choice { options, .. } if is_stmt_choice(m, s) => options.clone(),
        _ => vec![],
    }
}
