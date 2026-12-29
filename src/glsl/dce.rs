//! Dead code removal, in place, repeated until nothing changes: literal folds
//! (comparisons, !, && / || / ^^, ?:, + - * / of literals, x * 1.), branches and loops that can't
//! run, statements after return / break / continue / discard, unused locals, constant functions,
//! module declarations no entry point reaches. Nothing is dropped whose evaluation could have a
//! side effect (effects.rs). Functions, constants and module names are known by name, the last
//! declaration of a name winning.

use crate::glsl::ast::{Id, Lang, Literal, Module, Node, children, is_stmt_choice, tree_eq};
use crate::glsl::dec::{Dec, shortest_f32};
use crate::glsl::effects::{Effects, walk};
use crate::glsl::print::format_literal;
use crate::glsl::resolve::{Resolver, is_entry};
use crate::glsl::tree::{map_expr_children, map_stmt_exprs};
use std::collections::{HashMap, HashSet};

const LONG_DIGITS: u64 = 4;
const PREC: u64 = 40;

pub fn remove_dead_code(m: &mut Module) {
    while pass(m) {}
}

pub fn is_bool(m: &Module, e: Id, value: Option<bool>) -> bool {
    matches!(m.node(e), Node::Ident { name } if (name == "true" || name == "false") && value.is_none_or(|v| name == if v { "true" } else { "false" }))
}

fn bool_node(m: &mut Module, v: bool) -> Id {
    m.add(Node::Ident { name: if v { "true" } else { "false" }.to_string() })
}

pub fn lit(value: Dec, is_float: bool) -> Literal {
    Literal { value, is_float, hex_text: None }
}

pub fn is_long(l: &Literal) -> bool {
    l.is_float && l.value.significant_digits() > LONG_DIGITS
}

/// Printed length of a literal with a signed value.
fn text_len(l: &Literal) -> usize {
    format_literal(&Literal { value: l.value.abs(), is_float: l.is_float, hex_text: l.hex_text.clone() }).len()
        + l.value.is_negative() as usize
}

/// a op b of two literals with signed values, as a signed literal, or None when it doesn't fold
/// (floats exact then rounded to f32 and spelled shortest; ints + - *
/// within 32 bits; not long from long; no division longer than itself).
pub fn arith_value(op: &str, a: &Literal, b: &Literal) -> Option<Literal> {
    if a.hex_text.is_some() || b.hex_text.is_some() || a.is_float != b.is_float {
        return None;
    }
    if a.is_float {
        if op == "/" && b.value.is_zero() {
            return None;
        }
        let r = match op {
            "+" => a.value.add(&b.value, PREC),
            "-" => a.value.sub(&b.value, PREC),
            "*" => a.value.mul(&b.value, PREC),
            "/" => a.value.div(&b.value, PREC),
            _ => return None,
        };
        let r32 = r.to_f32();
        #[allow(clippy::neg_cmp_op_on_partial_ord)] // NaN is out of range too
        if !(r32.abs() < 3.4e38) || (r32 != 0.0 && r32.abs() < 1.2e-38) {
            return None;
        }
        let mag = shortest_f32(r32.abs());
        let out = lit(if r32 < 0.0 { mag.neg() } else { mag }, true);
        if (is_long(a) || is_long(b)) && is_long(&out) {
            return None;
        }
        if op == "/" && text_len(&out) > text_len(a) + 1 + text_len(b) {
            return None;
        }
        return Some(out);
    }
    let r = match op {
        "+" => a.value.add(&b.value, 1000),
        "-" => a.value.sub(&b.value, 1000),
        "*" => a.value.mul(&b.value, 1000),
        _ => return None,
    };
    let v = r.to_i128()?;
    if !(-(1i128 << 31)..(1i128 << 31)).contains(&v) {
        return None;
    }
    Some(lit(r, false))
}

/// A literal with a signed value as a tree node (a minus is a Unary).
pub fn signed_node(m: &mut Module, l: &Literal) -> Id {
    if l.value.is_negative() {
        let inner = m.add(Node::Literal(Literal { value: l.value.neg(), is_float: l.is_float, hex_text: l.hex_text.clone() }));
        m.add(Node::Unary { op: "-", expr: inner })
    } else {
        m.add(Node::Literal(l.clone()))
    }
}

pub fn is_float_one(m: &Module, e: Id) -> bool {
    matches!(m.node(e), Node::Literal(l) if l.is_float && l.value == Dec::from_i64(1))
}

fn compare(op: &str, a: &Literal, b: &Literal) -> bool {
    use std::cmp::Ordering::*;
    let ord = if a.is_float || b.is_float {
        let (x, y) = (a.value.to_f32(), b.value.to_f32());
        x.partial_cmp(&y)
    } else {
        Some(a.value.cmp(&b.value))
    };
    match (op, ord) {
        (_, None) => op == "!=",
        ("<", Some(o)) => o == Less,
        (">", Some(o)) => o == Greater,
        ("<=", Some(o)) => o != Greater,
        (">=", Some(o)) => o != Less,
        ("==", Some(o)) => o == Equal,
        ("!=", Some(o)) => o != Equal,
        _ => unreachable!(),
    }
}

/// Control never continues past s.
pub fn terminates(m: &Module, s: Id) -> bool {
    match m.node(s) {
        Node::Return { .. } | Node::Keyword { .. } => true,
        Node::Block { stmts, .. } => stmts.last().is_some_and(|&x| terminates(m, x)),
        Node::If { then, other: Some(o), .. } => terminates(m, *then) && terminates(m, *o),
        Node::Choice { options, .. } if is_stmt_choice(m, s) => options.iter().all(|&o| terminates(m, o)),
        _ => false,
    }
}

/// Names of the Ident and Type nodes under node.
pub fn names_in(m: &Module, node: Id) -> HashSet<String> {
    let mut out = HashSet::new();
    for n in walk(m, node) {
        match m.node(n) {
            Node::Ident { .. } | Node::Type { .. } => {
                // (a WGSL template type: its user word)
                out.insert(m.name(n).unwrap().to_string());
            }
            _ => {}
        }
    }
    out
}

/// The parts of the dead code pass other passes use: effects, constants, constant functions.
pub struct Pass {
    pub fx: Effects,
    pub const_literals: HashMap<String, Literal>,
    pub constant_funcs: HashMap<String, Id>,
    pub changed: bool,
}

impl Pass {
    pub fn new(m: &Module) -> Pass {
        let fx = Effects::new(m, &m.decls);
        let mut local_names = HashSet::new();
        for (_, f) in &fx.funcs {
            let Node::Function { params, body, .. } = m.node(*f) else { unreachable!() };
            for &p in params {
                local_names.insert(m.name(p).unwrap().to_string());
            }
            for n in walk(m, *body) {
                if let Node::VarDecl { name, .. } | Node::Param { name, .. } = m.node(n) {
                    local_names.insert(name.clone());
                }
            }
        }
        let mut const_literals = HashMap::new();
        for &d in &m.decls {
            if let Node::VarDecl { kind: "const", name, init: Some(i), .. } = m.node(d)
                && let Node::Literal(l) = m.node(*i)
                && !local_names.contains(name)
            {
                const_literals.insert(name.clone(), l.clone());
            }
        }
        let mut constant_funcs = HashMap::new();
        for (name, f) in &fx.funcs {
            let Node::Function { params, body, ret, .. } = m.node(*f) else { unreachable!() };
            let Node::Block { stmts, .. } = m.node(*body) else { unreachable!() };
            // WGSL: the literal must have the return type itself (`return 2;` from an f32 function
            // is an f32, a bare 2 an i32)
            let fits = |e: Id| match m.node(e) {
                Node::Literal(l) => m.lang == Lang::Glsl || crate::glsl::tree::wgsl_literal_fits(l, m.type_name(*ret)),
                _ => is_bool(m, e, None),
            };
            if params.is_empty()
                && !is_entry(name)
                && stmts.len() == 1
                && let Node::Return { expr: Some(e) } = m.node(stmts[0])
                && fits(*e)
            {
                constant_funcs.insert(name.clone(), *e);
            }
        }
        Pass { fx, const_literals, constant_funcs, changed: false }
    }

    pub fn pure(&self, m: &Module, e: Id) -> bool {
        self.fx.pure(m, e)
    }

    fn fold(&mut self, e: Id) -> Id {
        self.changed = true;
        e
    }

    /// A literal operand: a literal, a negated literal or a scalar module constant.
    fn literal(&self, m: &Module, e: Id) -> Option<Literal> {
        match m.node(e) {
            Node::Literal(l) => Some(l.clone()),
            Node::Ident { name } => self.const_literals.get(name).cloned(),
            Node::Unary { op: "-", expr } => match m.node(*expr) {
                Node::Literal(l) if l.hex_text.is_none() => Some(lit(l.value.neg(), l.is_float)),
                _ => None,
            },
            _ => None,
        }
    }

    pub fn expr(&mut self, m: &mut Module, e: Id) -> Id {
        map_expr_children(m, e, &mut |m, c| self.expr(m, c));
        match m.node(e).clone() {
            Node::Unary { op: "!", expr: x } if is_bool(m, x, None) => {
                let v = is_bool(m, x, Some(false));
                let b = bool_node(m, v);
                self.fold(b)
            }
            Node::Binary { op, left: l, right: r } => self.binary(m, e, op, l, r),
            Node::Ternary { cond: c, a: x, b: y } if is_bool(m, c, None) => {
                let pick = if is_bool(m, c, Some(true)) { x } else { y };
                self.fold(pick)
            }
            Node::Call { callee, args } if args.is_empty() => match self.constant_funcs.get(m.type_name(callee)) {
                Some(&c) => {
                    let copy = m.deep_copy(c);
                    self.fold(copy)
                }
                None => e,
            },
            // a left operand without effect is dropped
            Node::Comma { left, right } if self.pure(m, left) => self.fold(right),
            _ => e,
        }
    }

    /// The folds of a binary expression whose operands are folded already.
    fn binary(&mut self, m: &mut Module, e: Id, op: &'static str, l: Id, r: Id) -> Id {
        let (mut lv, mut rv) = (self.literal(m, l), self.literal(m, r));
        // WGSL: an abstract int meeting a float is a float (`3./2` is 1.5)
        if m.lang == Lang::Wgsl
            && let (Some(a), Some(b)) = (&mut lv, &mut rv)
            && a.is_float != b.is_float
            && a.hex_text.is_none()
            && b.hex_text.is_none()
        {
            a.is_float = true;
            b.is_float = true;
        }
        if let (Some(a), Some(b)) = (&lv, &rv) {
            if matches!(op, "<" | ">" | "<=" | ">=" | "==" | "!=") {
                let b = bool_node(m, compare(op, a, b));
                return self.fold(b);
            }
            if matches!(op, "+" | "-" | "*" | "/") {
                if let Some(r) = arith_value(op, a, b) {
                    let n = signed_node(m, &r);
                    return self.fold(n);
                }
                if op == "/"
                    && a.is_float
                    && let (Node::Literal(x), Node::Literal(y)) = (m.node(l), m.node(r))
                    && let Some((x, y)) = reduced_fraction(&x.value, &y.value)
                {
                    let a = m.add(Node::Literal(lit(Dec::from_i64(x), true)));
                    let b = m.add(Node::Literal(lit(Dec::from_i64(y), true)));
                    let n = m.add(Node::Binary { op: "/", left: a, right: b });
                    return self.fold(n);
                }
            }
        }
        // WGSL: `2 * 1.` is an abstract float, `2` an abstract int: only a float literal
        // keeps its type without the factor
        let keeps = |m: &Module, x: Id| m.lang == Lang::Glsl || matches!(m.node(x), Node::Literal(l) if l.is_float);
        if op == "*" && is_float_one(m, r) && keeps(m, l) {
            return self.fold(l);
        }
        if op == "*" && is_float_one(m, l) && keeps(m, r) {
            return self.fold(r);
        }
        if op == "&&" || op == "||" {
            let absorbing = op == "||";
            if is_bool(m, l, None) {
                let pick = if is_bool(m, l, Some(absorbing)) { l } else { r };
                return self.fold(pick);
            }
            if is_bool(m, r, None) {
                if !is_bool(m, r, Some(absorbing)) {
                    return self.fold(l);
                }
                if self.pure(m, l) {
                    return self.fold(r);
                }
            }
        }
        if op == "^^" && is_bool(m, l, None) && is_bool(m, r, None) {
            let v = m.name(l) != m.name(r);
            let b = bool_node(m, v);
            return self.fold(b);
        }
        e
    }

    // ---- statements

    /// params: the function's parameter names when b is its body (same scope).
    pub fn block(&mut self, m: &mut Module, b: Id, params: &HashSet<String>) {
        self.block_merging(m, b, params, true);
    }

    /// merge: splice plain nested blocks (not in a statement ALTERNATIVE's option, whose
    /// declarations join the scope around it)
    fn block_merging(&mut self, m: &mut Module, b: Id, params: &HashSet<String>, merge: bool) {
        let stmts = match m.node(b) {
            Node::Block { stmts, .. } => stmts.clone(),
            _ => unreachable!(),
        };
        let mut out: Vec<Id> = Vec::new();
        for &s in &stmts {
            let new = self.stmt(m, s);
            out.extend(new.into_iter().filter(|&x| !self.assigns_itself(m, x)));
            if out.last().is_some_and(|&x| terminates(m, x)) {
                break;
            }
        }
        let out = if merge { merge_nested(m, out, params) } else { out };
        if out != stmts {
            self.changed = true;
        }
        if let Node::Block { stmts, .. } = m.node_mut(b) {
            *stmts = out;
        }
    }

    /// `x=x;`, what inlining may leave: no effect, where x's index has none.
    fn assigns_itself(&self, m: &Module, s: Id) -> bool {
        matches!(m.node(s), &Node::Assign { lhs, op: "=", rhs } if tree_eq(m, lhs, m, rhs, false) && self.pure(m, rhs))
    }

    /// A switch body: code after a statement that ends control is dead only up to the next case
    /// label, and nested blocks stay (merging them would move their declarations into the switch's
    /// scope, across labels).
    fn switch_body(&mut self, m: &mut Module, b: Id) {
        let Node::Block { stmts, .. } = m.node(b).clone() else { unreachable!() };
        let mut out: Vec<Id> = Vec::new();
        let mut dead = false;
        for &s in &stmts {
            if matches!(m.node(s), Node::Case { .. }) {
                dead = false;
            }
            if dead {
                continue;
            }
            out.extend(self.stmt(m, s));
            dead = out.last().is_some_and(|&x| terminates(m, x));
        }
        if out != stmts {
            self.changed = true;
        }
        if let Node::Block { stmts, .. } = m.node_mut(b) {
            *stmts = out;
        }
    }

    fn splice(&mut self, m: &mut Module, b: Id) -> Vec<Id> {
        self.block(m, b, &HashSet::new());
        let Node::Block { stmts, .. } = m.node(b) else { unreachable!() };
        if stmts.iter().any(|&s| matches!(m.node(s), Node::VarDecl { .. })) { vec![b] } else { stmts.clone() }
    }

    /// The statements replacing s.
    pub fn stmt(&mut self, m: &mut Module, s: Id) -> Vec<Id> {
        let empty = HashSet::new();
        match m.node(s).clone() {
            Node::If { cond, then, other } => {
                let c = self.expr(m, cond);
                if let Node::If { cond, .. } = m.node_mut(s) {
                    *cond = c;
                }
                if is_bool(m, c, None) {
                    self.changed = true;
                    if is_bool(m, c, Some(true)) {
                        return self.splice(m, then);
                    }
                    let Some(o) = other else { return vec![] };
                    if matches!(m.node(o), Node::If { .. }) {
                        return self.stmt(m, o);
                    }
                    return self.splice(m, o);
                }
                self.block(m, then, &empty);
                if let Some(o) = other {
                    let new = self.stmt(m, o);
                    let replacement = if new.is_empty() {
                        None
                    } else if new.len() == 1 && matches!(m.node(new[0]), Node::If { .. } | Node::Block { .. }) {
                        Some(new[0])
                    } else {
                        Some(m.add(Node::Block { stmts: new, comma: false }))
                    };
                    if let Node::If { other, .. } = m.node_mut(s) {
                        *other = replacement;
                    }
                }
                vec![s]
            }
            Node::For { init, cond, update, body } => {
                let init: Vec<Id> = init.iter().flat_map(|&i| self.stmt(m, i)).collect();
                if let Node::For { init: x, .. } = m.node_mut(s) {
                    *x = init.clone();
                }
                if let Some(c) = cond {
                    let c = self.expr(m, c);
                    if let Node::For { cond, .. } = m.node_mut(s) {
                        *cond = Some(c);
                    }
                    if is_bool(m, c, Some(false)) && init.iter().all(|&i| self.removable_init(m, i)) {
                        self.changed = true;
                        return vec![];
                    }
                }
                if let Some(u) = update {
                    let u = self.stmt(m, u)[0];
                    if let Node::For { update, .. } = m.node_mut(s) {
                        *update = Some(u);
                    }
                }
                self.block(m, body, &empty);
                vec![s]
            }
            Node::While { cond, body } => {
                let c = self.expr(m, cond);
                if let Node::While { cond, .. } = m.node_mut(s) {
                    *cond = c;
                }
                if is_bool(m, c, Some(false)) {
                    self.changed = true;
                    return vec![];
                }
                self.block(m, body, &empty);
                vec![s]
            }
            Node::DoWhile { body, cond } => {
                // the body runs at least once: a false condition doesn't drop the loop
                self.block(m, body, &empty);
                let c = self.expr(m, cond);
                if let Node::DoWhile { cond, .. } = m.node_mut(s) {
                    *cond = c;
                }
                vec![s]
            }
            Node::Switch { expr, body } => {
                let e = self.expr(m, expr);
                if let Node::Switch { expr, .. } = m.node_mut(s) {
                    *expr = e;
                }
                self.switch_body(m, body);
                vec![s]
            }
            Node::Block { .. } => {
                self.block(m, s, &empty);
                vec![s]
            }
            Node::Choice { options, .. } if is_stmt_choice(m, s) => {
                for o in options {
                    self.block_merging(m, o, &empty, false);
                }
                vec![s]
            }
            Node::Loop { body, continuing } => {
                self.block(m, body, &empty);
                if let Some(c) = continuing {
                    self.block(m, c, &empty);
                }
                vec![s]
            }
            Node::VarDecl { .. }
            | Node::Assign { .. }
            | Node::IncDec { .. }
            | Node::CallStmt { .. }
            | Node::Return { .. }
            | Node::Case { .. }
            | Node::BreakIf { .. }
            | Node::Keyword { .. }
            | Node::Mark { .. } => {
                map_stmt_exprs(m, s, &mut |m, x| self.expr(m, x));
                vec![s]
            }
            n => panic!("dce: not a statement {n:?}"),
        }
    }

    fn removable_init(&self, m: &Module, s: Id) -> bool {
        match m.node(s) {
            Node::VarDecl { init, .. } => init.is_none_or(|i| self.pure(m, i)),
            _ => false,
        }
    }

    fn unused_locals(&mut self, m: &mut Module) {
        let decls = m.decls.clone();
        let mut unused = HashSet::new();
        {
            let r = Resolver::new(m, &decls).expect("dce: resolve");
            for (locals, _) in &r.functions {
                for &k in locals {
                    let sym = &r.locals[k];
                    let d = sym.decl();
                    if sym.nodes.len() == 1
                        && let Node::VarDecl { init, .. } = m.node(d)
                        && init.is_none_or(|i| self.pure(m, i))
                    {
                        unused.insert(d);
                    }
                }
            }
        }
        if unused.is_empty() {
            return;
        }
        let funcs: Vec<Id> = self.fx.funcs.iter().map(|f| f.1).collect();
        for f in funcs {
            let Node::Function { body, .. } = m.node(f) else { unreachable!() };
            let body = *body;
            self.drop_decls(m, body, &unused);
        }
    }

    fn drop_decls(&mut self, m: &mut Module, node: Id, unused: &HashSet<Id>) {
        if let Node::Block { stmts, .. } = m.node_mut(node) {
            let before = stmts.len();
            stmts.retain(|s| !unused.contains(s));
            if stmts.len() != before {
                self.changed = true;
            }
        }
        for c in children(m.node(node)) {
            if matches!(
                m.node(c),
                Node::Block { .. }
                    | Node::If { .. }
                    | Node::For { .. }
                    | Node::While { .. }
                    | Node::DoWhile { .. }
                    | Node::Switch { .. }
                    | Node::Loop { .. }
            ) || is_stmt_choice(m, c)
            {
                self.drop_decls(m, c, unused);
            }
        }
    }

    fn unreachable_decls(&mut self, m: &mut Module) {
        let mut names: HashMap<String, Id> = HashMap::new();
        let mut order: Vec<String> = Vec::new();
        for &d in &m.decls {
            if matches!(m.node(d), Node::Precision { .. }) {
                continue;
            }
            // (a uniform block's members and instance go with it, and it is always kept)
            let n = m.name(d).unwrap().to_string();
            if names.insert(n.clone(), d).is_none() {
                order.push(n);
            }
        }
        let mut reached: HashSet<String> = HashSet::new();
        // roots: the entry points, the names the script uses (`$name`s) and the uniform blocks (active
        // whether used or not, and numbered: without one the others would have other indices)
        let root = |n: &String| is_entry(n) || m.info.script_names.contains(n) || matches!(m.node(names[n]), Node::UniformBlock { .. });
        let mut todo: Vec<Id> = order.iter().filter(|n| root(n)).map(|n| names[n]).collect();
        while let Some(d) = todo.pop() {
            let name = m.name(d).unwrap().to_string();
            if reached.contains(&name) {
                continue;
            }
            reached.insert(name);
            for n in names_in(m, d) {
                if let Some(&x) = names.get(&n)
                    && !reached.contains(&n)
                {
                    todo.push(x);
                }
            }
        }
        let kept: Vec<Id> = m
            .decls
            .iter()
            .copied()
            .filter(|&d| matches!(m.node(d), Node::Precision { .. }) || reached.contains(m.name(d).unwrap()))
            .collect();
        if kept.len() != m.decls.len() {
            self.changed = true;
            m.decls = kept;
        }
    }
}

fn gcd(a: i128, b: i128) -> i128 {
    if b == 0 { a } else { gcd(b, a % b) }
}

/// x / y of two positive integers below 2^24 with their common factor divided out, None when they
/// have none.
fn reduced_fraction(x: &Dec, y: &Dec) -> Option<(i64, i64)> {
    let lim = Dec::from_i64(1 << 24);
    let ok = |v: &Dec| v.is_integer() && !v.is_zero() && !v.is_negative() && *v < lim;
    if !ok(x) || !ok(y) {
        return None;
    }
    let (xi, yi) = (x.to_i128()?, y.to_i128()?);
    let g = gcd(xi, yi);
    (g > 1).then(|| ((xi / g) as i64, (yi / g) as i64))
}

/// Splice plain nested blocks into the parent when their declarations can't clash.
fn merge_nested(m: &Module, mut stmts: Vec<Id>, params: &HashSet<String>) -> Vec<Id> {
    let mut k = 0;
    while k < stmts.len() {
        if let Node::Block { stmts: inner, .. } = m.node(stmts[k]) {
            let names: HashSet<&str> = inner
                .iter()
                .filter_map(|&x| match m.node(x) {
                    Node::VarDecl { name, .. } => Some(name.as_str()),
                    _ => None,
                })
                .collect();
            let mut blocked: HashSet<String> = params.clone();
            for (j, &x) in stmts.iter().enumerate() {
                if j != k
                    && let Node::VarDecl { name, .. } = m.node(x)
                {
                    blocked.insert(name.clone());
                }
                // a statement ALTERNATIVE's options print inline: their declarations are here too
                if let Node::Choice { options, .. } = m.node(x)
                    && is_stmt_choice(m, x)
                {
                    for &o in options {
                        let Node::Block { stmts: os, .. } = m.node(o) else { unreachable!() };
                        for &y in os {
                            if let Node::VarDecl { name, .. } = m.node(y) {
                                blocked.insert(name.clone());
                            }
                        }
                    }
                }
            }
            for &x in &stmts[k + 1..] {
                blocked.extend(names_in(m, x));
            }
            if !names.iter().any(|n| blocked.contains(*n)) {
                let inner = inner.clone();
                stmts.splice(k..k + 1, inner);
                continue;
            }
        }
        k += 1;
    }
    stmts
}

/// One round; true if anything changed.
pub fn pass(m: &mut Module) -> bool {
    let mut p = Pass::new(m);
    for d in m.decls.clone() {
        if let Node::Function { params, body, .. } = m.node(d) {
            let names: HashSet<String> = params.iter().map(|&x| m.name(x).unwrap().to_string()).collect();
            let body = *body;
            p.block(m, body, &names);
        }
    }
    p.unused_locals(m);
    p.unreachable_decls(m);
    p.changed
}
