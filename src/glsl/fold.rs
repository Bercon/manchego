//! Typed algebraic folds, in place (zero terms, products with zero, x / 1., literal
//! vector arithmetic, swizzle constructors, swizzles of swizzles and of literal constructors,
//! literal chains, builtins of float literals, c ? x : x).

use crate::glsl::ast::{Id, Literal, Module, Node, is_stmt_choice, tree_eq};
use crate::glsl::dce::{arith_value, is_float_one, is_long, lit, signed_node};
use crate::glsl::dec::{Dec, shortest_f32};
use crate::glsl::effects::Effects;
use crate::glsl::parse::is_builtin_type;
use crate::glsl::print::format_literal;
use crate::glsl::tree::{map_expr_children, map_stmt_exprs};
use crate::glsl::types::{ScopedTypes, canonical_name, declared_type, spelled, swizzle_indices, type_of};

fn zero_literal(m: &Module, e: Id) -> bool {
    matches!(m.node(e), Node::Literal(l) if l.hex_text.is_none() && l.value.is_zero())
}

/// A float literal (or a negated one) as a literal with a signed value, else None.
fn literal_value(m: &Module, e: Id) -> Option<Literal> {
    match m.node(e) {
        Node::Literal(l) if l.is_float => Some(l.clone()),
        Node::Unary { op: "-", expr } => match m.node(*expr) {
            Node::Literal(l) if l.is_float => Some(lit(l.value.neg(), true)),
            _ => None,
        },
        _ => None,
    }
}

/// A component of a float constructor as a float literal: a float literal, or in WGSL an integer
/// one (`vec3f(1,2,3)`: the build writes the floats so), or a negated one.
fn float_component(m: &Module, a: Id) -> Option<Literal> {
    if let Some(l) = literal_value(m, a) {
        return Some(l);
    }
    if m.lang != crate::glsl::ast::Lang::Wgsl {
        return None;
    }
    let int = |l: &Literal| (!l.is_float && l.hex_text.is_none()).then(|| lit(l.value.clone(), true));
    match m.node(a) {
        Node::Literal(l) => int(l),
        Node::Unary { op: "-", expr } => match m.node(*expr) {
            Node::Literal(l) => int(l).map(|l| lit(l.value.neg(), true)),
            _ => None,
        },
        _ => None,
    }
}

pub struct Folder {
    t: ScopedTypes,
    fx: Effects,
    changed: bool,
}

impl Folder {
    pub fn new(m: &Module) -> Folder {
        Folder { t: ScopedTypes::new(m, &m.decls), fx: Effects::new(m, &m.decls), changed: false }
    }

    fn ty(&self, m: &Module, e: Id) -> Option<String> {
        type_of(&self.t, m, e)
    }

    fn pure(&self, m: &Module, e: Id) -> bool {
        self.fx.pure(m, e)
    }

    fn fold(&mut self, e: Id) -> Id {
        self.changed = true;
        e
    }

    /// A zero value whose evaluation has no effect.
    fn is_zero(&self, m: &Module, e: Id) -> bool {
        if zero_literal(m, e) {
            return true;
        }
        match m.node(e) {
            Node::Call { callee, args } => {
                is_builtin_type(&canonical_name(m, m.type_name(*callee))) && !args.is_empty() && args.iter().all(|&a| zero_literal(m, a))
            }
            Node::Binary { op: "*", left, right } => {
                (self.is_zero(m, *left) && self.pure(m, *right)) || (self.is_zero(m, *right) && self.pure(m, *left))
            }
            _ => false,
        }
    }

    fn binary(&mut self, m: &mut Module, e: Id) -> Id {
        let Some(whole) = self.ty(m, e) else { return e };
        let Node::Binary { op, left, right } = m.node(e).clone() else { unreachable!() };
        if (op == "+" || op == "-") && self.is_zero(m, right) && self.ty(m, left).as_deref() == Some(&whole) {
            return self.fold(left);
        }
        if op == "+" && self.is_zero(m, left) && self.ty(m, right).as_deref() == Some(&whole) {
            return self.fold(right);
        }
        if op == "-" && self.is_zero(m, left) && self.ty(m, right).as_deref() == Some(&whole) {
            let n = m.add(Node::Unary { op: "-", expr: right });
            return self.fold(n);
        }
        if op == "*" && (whole == "float" || whole == "int") && self.is_zero(m, e) {
            let n = m.add(Node::Literal(lit(Dec::zero(), whole == "float")));
            return self.fold(n);
        }
        if op == "/" && is_float_one(m, right) && self.ty(m, left).as_deref() == Some(&whole) {
            return self.fold(left);
        }
        if matches!(op, "+" | "-" | "*")
            && let Some(n) = Self::vector_arith(m, e, &whole)
        {
            return self.fold(n);
        }
        if whole == "float" || whole.starts_with("vec") || whole.starts_with("mat") {
            let folded = match op {
                "+" | "-" => self.sum_chain(m, e),
                "*" | "/" => self.product_chain(m, e),
                _ => None,
            };
            if let Some(n) = folded {
                return self.fold(n);
            }
        }
        e
    }

    // ---- literal chains

    fn terms(&self, m: &Module, e: Id, sign: i32, out: &mut Vec<(i32, Id)>) -> bool {
        if let Node::Binary { op, left, right } = m.node(e)
            && (*op == "+" || *op == "-")
        {
            let rs = if *op == "+" { sign } else { -sign };
            return self.terms(m, *left, sign, out) && self.terms(m, *right, rs, out);
        }
        out.push((sign, e));
        self.ty(m, e).is_some()
    }

    fn sum_chain(&self, m: &mut Module, e: Id) -> Option<Id> {
        let mut terms = Vec::new();
        if !self.terms(m, e, 1, &mut terms) {
            return None;
        }
        let lits: Vec<(usize, Literal)> = terms
            .iter()
            .enumerate()
            .filter_map(|(k, &(_, t))| literal_value(m, t).filter(|_| self.ty(m, t).as_deref() == Some("float")).map(|l| (k, l)))
            .collect();
        if lits.len() < 2 {
            return None;
        }
        let mut total = lit(Dec::zero(), true);
        for (k, l) in &lits {
            let signed = lit(if terms[*k].0 < 0 { l.value.neg() } else { l.value.clone() }, true);
            let nxt = arith_value("+", &total, &signed)?;
            if is_long(l) && is_long(&nxt) {
                return None;
            }
            total = nxt;
        }
        let first = lits[0].0;
        let drop: Vec<usize> = lits.iter().map(|x| x.0).collect();
        let mut out: Vec<(i32, Id)> = Vec::new();
        for (k, &(sign, t)) in terms.iter().enumerate() {
            if k == first {
                if !total.value.is_zero() {
                    if out.is_empty() {
                        let n = signed_node(m, &total);
                        out.push((1, n));
                    } else {
                        let s = if total.value.is_negative() { -1 } else { 1 };
                        let n = m.add(Node::Literal(lit(total.value.abs(), true)));
                        out.push((s, n));
                    }
                }
            } else if !drop.contains(&k) {
                out.push((sign, t));
            }
        }
        if out.is_empty() {
            return Some(m.add(Node::Literal(lit(Dec::zero(), true))));
        }
        let (sign, mut node) = out[0];
        if sign < 0 {
            node = m.add(Node::Unary { op: "-", expr: node });
        }
        for &(sign, t) in &out[1..] {
            node = m.add(Node::Binary { op: if sign > 0 { "+" } else { "-" }, left: node, right: t });
        }
        (self.ty(m, node) == self.ty(m, e)).then_some(node)
    }

    fn factors(&self, m: &Module, e: Id, den: bool, out: &mut Vec<(bool, Id)>) -> bool {
        if let Node::Binary { op, left, right } = m.node(e) {
            if *op == "*" && !den {
                return self.factors(m, *left, false, out) && self.factors(m, *right, false, out);
            }
            if *op == "/" && !den && literal_value(m, *right).is_some() {
                return self.factors(m, *left, false, out) && self.factors(m, *right, true, out);
            }
        }
        out.push((den, e));
        self.ty(m, e).is_some()
    }

    fn product_chain(&self, m: &mut Module, e: Id) -> Option<Id> {
        let mut factors = Vec::new();
        if !self.factors(m, e, false, &mut factors) {
            return None;
        }
        let lits: Vec<(usize, Literal)> = factors
            .iter()
            .enumerate()
            .filter_map(|(k, &(_, t))| literal_value(m, t).filter(|_| self.ty(m, t).as_deref() == Some("float")).map(|l| (k, l)))
            .collect();
        if lits.len() < 2 {
            return None;
        }
        let mut value = lit(Dec::from_i64(1), true);
        for (k, l) in &lits {
            let nxt = arith_value(if factors[*k].0 { "/" } else { "*" }, &value, l)?;
            if is_long(l) && is_long(&nxt) {
                return None;
            }
            value = nxt;
        }
        if value.value.is_zero() {
            return None;
        }
        let lit_idx: Vec<usize> = lits.iter().map(|x| x.0).collect();
        let rest: Vec<(bool, Id)> = factors.iter().enumerate().filter(|(k, _)| !lit_idx.contains(k)).map(|(_, &f)| f).collect();
        let inverse = arith_value("/", &lit(Dec::from_i64(1), true), &value);
        let mul_text = format_literal(&lit(value.value.abs(), true)).len();
        let div_text = inverse.as_ref().map_or(99, |i| format_literal(&lit(i.value.abs(), true)).len());
        let use_div = inverse.as_ref().is_some_and(|inv| {
            div_text < mul_text && rest.iter().any(|(den, _)| !den) && !(is_long(inv) && lits.iter().any(|(_, x)| is_long(x)))
        });
        let first = lits[0].0;
        let one = Dec::from_i64(1);
        let mut out: Vec<(bool, Id)> = Vec::new();
        for (k, &(den, t)) in factors.iter().enumerate() {
            if k == first && !use_div && value.value != one {
                let n = signed_node(m, &value);
                out.push((false, n));
            } else if !lit_idx.contains(&k) {
                out.push((den, t));
            }
        }
        if use_div {
            let n = signed_node(m, inverse.as_ref().unwrap());
            out.push((true, n));
        }
        if out.is_empty() {
            return Some(m.add(Node::Literal(lit(one, true))));
        }
        if out[0].0 {
            let n = m.add(Node::Literal(lit(one, true)));
            out.insert(0, (false, n));
        }
        let mut node = out[0].1;
        for &(den, t) in &out[1..] {
            node = m.add(Node::Binary { op: if den { "/" } else { "*" }, left: node, right: t });
        }
        (self.ty(m, node) == self.ty(m, e)).then_some(node)
    }

    /// The n f32 literals of a float literal or a vecN constructor of literals.
    fn literal_components(m: &Module, e: Id, n: usize) -> Option<Vec<Literal>> {
        if let Some(l) = literal_value(m, e) {
            return Some(vec![l; n]);
        }
        if let Node::Call { callee, args } = m.node(e)
            && canonical_name(m, m.type_name(*callee)) == format!("vec{n}")
            && (args.len() == 1 || args.len() == n)
        {
            let lits: Option<Vec<Literal>> = args.iter().map(|&a| float_component(m, a)).collect();
            let lits = lits?;
            return Some(if lits.len() == 1 { vec![lits[0].clone(); n] } else { lits });
        }
        None
    }

    fn vector_arith(m: &mut Module, e: Id, whole: &str) -> Option<Id> {
        if !whole.starts_with("vec") {
            return None;
        }
        let n: usize = whole[whole.len() - 1..].parse().ok()?;
        let Node::Binary { op, left, right } = m.node(e).clone() else { unreachable!() };
        let a = Self::literal_components(m, left, n)?;
        let b = Self::literal_components(m, right, n)?;
        if op == "/" {
            return None;
        }
        let out: Option<Vec<Literal>> = a.iter().zip(&b).map(|(x, y)| arith_value(op, x, y)).collect();
        let out = out?;
        let args: Vec<Literal> = if out.iter().all(|v| *v == out[0]) { vec![out[0].clone()] } else { out };
        let args: Vec<Id> = args.iter().map(|v| signed_node(m, v)).collect();
        let callee = m.add(Node::Type { name: spelled(m, whole), precision: "" });
        Some(m.add(Node::Call { callee, args }))
    }

    /// min / max / abs / floor / ceil / fract / clamp / step / sign of float literals.
    fn builtin_literals(m: &mut Module, e: Id) -> Option<Id> {
        let Node::Call { callee, args } = m.node(e) else { unreachable!() };
        let name = m.type_name(*callee).to_string();
        let lits: Option<Vec<Literal>> = args.iter().map(|&a| literal_value(m, a)).collect();
        let lits = lits?;
        if lits.is_empty() {
            return None;
        }
        let arity = match name.as_str() {
            "min" | "max" | "step" => 2,
            "clamp" => 3,
            "abs" | "floor" | "ceil" | "fract" | "sign" => 1,
            _ => return None,
        };
        if lits.len() != arity {
            return None;
        }
        let v: Vec<f64> = lits.iter().map(|l| l.value.to_f32() as f64).collect();
        let r = match name.as_str() {
            "min" => {
                if v[1] < v[0] {
                    v[1]
                } else {
                    v[0]
                }
            }
            "max" => {
                if v[1] > v[0] {
                    v[1]
                } else {
                    v[0]
                }
            }
            "abs" => v[0].abs(),
            "floor" => v[0].floor(),
            "ceil" => v[0].ceil(),
            "fract" => v[0] - v[0].floor(),
            "clamp" => {
                let lo = if v[1] > v[0] { v[1] } else { v[0] };
                if v[2] < lo { v[2] } else { lo }
            }
            "step" => {
                if v[1] < v[0] {
                    0.0
                } else {
                    1.0
                }
            }
            "sign" => ((v[0] > 0.0) as i32 - (v[0] < 0.0) as i32) as f64,
            _ => unreachable!(),
        };
        let r = r as f32;
        let out = shortest_f32(r.abs());
        Some(signed_node(m, &lit(if r >= 0.0 { out } else { out.neg() }, true)))
    }

    fn call(&mut self, m: &mut Module, e: Id) -> Id {
        if let Some(n) = Self::builtin_literals(m, e) {
            return self.fold(n);
        }
        let Node::Call { callee, args } = m.node(e).clone() else { unreachable!() };
        let name = canonical_name(m, m.type_name(callee));
        if !(name.starts_with("vec") && is_builtin_type(&name)) || args.is_empty() {
            return e;
        }
        let n: usize = name[name.len() - 1..].parse().unwrap();
        if args.len() == 1 {
            let t = self.ty(m, args[0]);
            if t.as_deref() == Some(name.as_str()) {
                return self.fold(args[0]);
            }
            if let Some(t) = t
                && t.starts_with("vec")
                && t[t.len() - 1..].parse::<usize>().unwrap_or(0) > n
                && self.pure(m, args[0])
            {
                let x = m.add(Node::Member { expr: args[0], name: "xyzw"[..n].to_string() });
                return self.fold(x);
            }
            return e;
        }
        let mut base: Option<Id> = None;
        let mut picks: Vec<u8> = Vec::new();
        for &a in &args {
            let Node::Member { expr, name: mname } = m.node(a) else { return e };
            let idx = swizzle_indices(mname);
            let bt = self.ty(m, *expr);
            let ok =
                idx.is_some() && bt.as_deref().is_some_and(|t| t.starts_with("vec")) && base.is_none_or(|b| tree_eq(m, *expr, m, b, false));
            if !ok {
                return e;
            }
            base = Some(*expr);
            picks.extend(idx.unwrap());
        }
        let base = base.unwrap();
        if picks.len() != n || !self.pure(m, base) {
            return e;
        }
        if picks.iter().enumerate().all(|(k, &p)| p as usize == k) && self.ty(m, base).as_deref() == Some(name.as_str()) {
            let c = m.deep_copy(base);
            return self.fold(c);
        }
        let c = m.deep_copy(base);
        let letters: String = picks.iter().map(|&k| b"xyzw"[k as usize] as char).collect();
        let x = m.add(Node::Member { expr: c, name: letters });
        self.fold(x)
    }

    fn member(&mut self, m: &mut Module, e: Id) -> Id {
        let Node::Member { expr, name } = m.node(e).clone() else { unreachable!() };
        if let Node::Call { callee, args } = m.node(expr).clone() {
            let cname = canonical_name(m, m.type_name(callee));
            if matches!(cname.as_str(), "vec2" | "vec3" | "vec4") {
                let idx = swizzle_indices(&name);
                let n: usize = cname[3..].parse().unwrap();
                let lits: Vec<Option<Literal>> = args.iter().map(|&a| float_component(m, a)).collect();
                if let Some(idx) = idx
                    && (*idx.iter().max().unwrap() as usize) < n
                    && (lits.len() == 1 || lits.len() == n)
                    && lits.iter().all(|x| x.is_some())
                {
                    let picked: Vec<Literal> =
                        idx.iter().map(|&k| lits[if lits.len() == 1 { 0 } else { k as usize }].clone().unwrap()).collect();
                    if picked.len() == 1 {
                        let x = signed_node(m, &picked[0]);
                        return self.fold(x);
                    }
                    let args: Vec<Literal> = if picked.iter().all(|p| *p == picked[0]) { vec![picked[0].clone()] } else { picked.clone() };
                    let ids: Vec<Id> = args.iter().map(|p| signed_node(m, p)).collect();
                    let callee = m.add(Node::Type { name: spelled(m, &format!("vec{}", picked.len())), precision: "" });
                    let x = m.add(Node::Call { callee, args: ids });
                    return self.fold(x);
                }
            }
        }
        if let Node::Member { expr: inner_base, name: inner_name } = m.node(expr).clone() {
            let (outer, inner) = (swizzle_indices(&name), swizzle_indices(&inner_name));
            let bt = self.ty(m, inner_base);
            if let (Some(outer), Some(inner), Some(bt)) = (outer, inner, bt)
                && crate::glsl::types::vec_size(&bt) > 1
                && (*outer.iter().max().unwrap() as usize) < inner.len()
            {
                let letters: String = outer.iter().map(|&k| b"xyzw"[inner[k as usize] as usize] as char).collect();
                let x = m.add(Node::Member { expr: inner_base, name: letters });
                return self.fold(x);
            }
        }
        e
    }

    pub fn expr(&mut self, m: &mut Module, e: Id) -> Id {
        match m.node(e).clone() {
            // as the statements: an assignment's value folds, its target stays
            Node::Assign { rhs, .. } => {
                let x = self.expr(m, rhs);
                if let Node::Assign { rhs, .. } = m.node_mut(e) {
                    *rhs = x;
                }
                return e;
            }
            Node::IncDec { .. } => return e,
            _ => map_expr_children(m, e, &mut |m, c| self.expr(m, c)),
        }
        match m.node(e).clone() {
            Node::Binary { .. } => self.binary(m, e),
            Node::Ternary { cond, a, b } if tree_eq(m, a, m, b, false) && self.pure(m, cond) => self.fold(a),
            Node::Call { .. } => self.call(m, e),
            Node::Member { .. } => self.member(m, e),
            _ => e,
        }
    }

    // ---- statements (scopes for the types)

    fn block(&mut self, m: &mut Module, b: Id, new_scope: bool) {
        if new_scope {
            self.t.push();
        }
        let Node::Block { stmts, .. } = m.node(b).clone() else { unreachable!() };
        for s in stmts {
            self.stmt(m, s);
        }
        if new_scope {
            self.t.pop();
        }
    }

    /// The expressions a statement holds directly folded.
    fn stmt_exprs(&mut self, m: &mut Module, s: Id) {
        map_stmt_exprs(m, s, &mut |m, x| self.expr(m, x));
    }

    fn stmt(&mut self, m: &mut Module, s: Id) {
        match m.node(s).clone() {
            Node::VarDecl { name, ty, init, kind, .. } => {
                self.stmt_exprs(m, s);
                // (a WGSL `let x = ..`: its value's type, the value as folded)
                let init = match m.node(s) {
                    Node::VarDecl { init, .. } => *init,
                    _ => init,
                };
                let tn = declared_type(&self.t, m, ty, init, kind);
                self.t.declare(&name, &tn);
            }
            Node::Assign { rhs, .. } => {
                let x = self.expr(m, rhs);
                if let Node::Assign { rhs, .. } = m.node_mut(s) {
                    *rhs = x;
                }
            }
            Node::IncDec { .. } | Node::Keyword { .. } | Node::Mark { .. } => {}
            Node::CallStmt { .. } | Node::Return { .. } | Node::Case { .. } => self.stmt_exprs(m, s),
            Node::Block { .. } => self.block(m, s, true),
            Node::Choice { options, .. } if is_stmt_choice(m, s) => {
                for o in options {
                    self.block(m, o, true);
                }
            }
            Node::If { then, other, .. } => {
                self.stmt_exprs(m, s);
                self.block(m, then, true);
                if let Some(o) = other {
                    self.stmt(m, o);
                }
            }
            Node::For { init, body, .. } => {
                self.t.push();
                for i in init {
                    self.stmt(m, i);
                }
                self.stmt_exprs(m, s);
                self.block(m, body, true);
                self.t.pop();
            }
            Node::While { body, .. } | Node::Switch { body, .. } => {
                self.stmt_exprs(m, s);
                self.block(m, body, true);
            }
            Node::DoWhile { body, .. } => {
                self.block(m, body, true);
                self.stmt_exprs(m, s);
            }
            // WGSL: the continuing block sees the body's declarations
            Node::Loop { body, continuing } => {
                self.t.push();
                self.block(m, body, false);
                if let Some(c) = continuing {
                    self.block(m, c, true);
                }
                self.t.pop();
            }
            Node::BreakIf { .. } => self.stmt_exprs(m, s),
            n => panic!("fold: not a statement {n:?}"),
        }
    }

    pub fn run(&mut self, m: &mut Module) -> bool {
        for d in m.decls.clone() {
            match m.node(d).clone() {
                Node::VarDecl { init: Some(i), .. } => {
                    let x = self.expr(m, i);
                    if let Node::VarDecl { init, .. } = m.node_mut(d) {
                        *init = Some(x);
                    }
                }
                Node::Function { params, body, .. } => {
                    self.t.push();
                    for p in params {
                        if let Node::Param { name, ty, .. } = m.node(p) {
                            let (n, t) = (name.clone(), canonical_name(m, m.type_name(*ty)));
                            self.t.declare(&n, &t);
                        }
                    }
                    self.block(m, body, false);
                    self.t.pop();
                }
                _ => {}
            }
        }
        self.changed
    }
}

/// One round of the folds; true if anything changed.
pub fn fold(m: &mut Module) -> bool {
    Folder::new(m).run(m)
}
