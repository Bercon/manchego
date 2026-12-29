//! The print choices of a program: other spellings of literals, comma bodies, swizzle letters, WGSL's
//! `select` returns; and the operators whose operands may trade places.

use crate::glsl::ast::{Id, Lang, Literal, Module, Node};
use crate::glsl::dec::Dec;
use crate::glsl::effects::{Effects, asks_neighbours, walk};
use crate::glsl::print::{comma_allowed, format_literal};
use crate::glsl::types::{ScopedTypes, TypeEnv, swizzle_indices, type_of, vec_size};
use std::collections::HashSet;

pub const FIELD_SETS: [&str; 3] = ["xyzw", "rgba", "stpq"];

/// How many of FIELD_SETS a language has: WGSL has no stpq.
pub fn field_set_count(lang: Lang) -> usize {
    match lang {
        Lang::Glsl => 3,
        Lang::Wgsl => 2,
    }
}

pub fn is_swizzle_name(s: &str, lang: Lang) -> bool {
    (1..=4).contains(&s.len()) && FIELD_SETS[..field_set_count(lang)].iter().any(|set| s.chars().all(|c| set.contains(c)))
}

/// The int spelling of a whole-number float literal when it is shorter.
fn int_text(lit: &Literal) -> Option<String> {
    if !lit.is_float || !lit.value.is_integer() || lit.value.abs() >= Dec::from_i64(1 << 24) {
        return None;
    }
    let text = lit.value.int_string();
    (text.len() < format_literal(lit).len()).then_some(text)
}

/// A float literal's spelling without an exponent (`.0001`), when its shortest has one (`1e-4`).
fn decimal_text(lit: &Literal) -> Option<String> {
    if !lit.is_float || lit.hex_text.is_some() {
        return None;
    }
    let short = format_literal(lit);
    // zero: `0.` or `.0`, the same length
    if lit.value.is_zero() {
        return match short.as_str() {
            "0." => Some(".0".into()),
            ".0" => Some("0.".into()),
            _ => None,
        };
    }
    if !short.contains('e') {
        return None;
    }
    let (digits, exp) = lit.value.digits_exp();
    let n = digits.len() as i64;
    Some(if exp >= 0 {
        format!("{digits}{}.", "0".repeat(exp as usize))
    } else if -exp >= n {
        format!(".{}{digits}", "0".repeat((-exp - n) as usize))
    } else {
        let k = (n + exp) as usize;
        format!("{}.{}", &digits[..k], &digits[k..])
    })
}

/// Float literals printed with an exponent may print without one: the zeros may compress
/// better (`.0001` among other runs of zeros); a float zero prints `0.` or `.0`. Each such literal
/// node becomes a hidden Choice of the two spellings.
fn add_literal_spellings(m: &mut Module) {
    let all: Vec<Id> = m.decls.iter().flat_map(|&d| walk(m, d)).collect();
    // an option of another choice (an int choice's float) keeps its one spelling
    let options: HashSet<Id> = all
        .iter()
        .filter_map(|&n| match m.node(n) {
            Node::Choice { options, .. } => Some(options.clone()),
            _ => None,
        })
        .flatten()
        .collect();
    let lits: Vec<Id> =
        all.into_iter().filter(|&n| !options.contains(&n) && matches!(m.node(n), Node::Literal(l) if decimal_text(l).is_some())).collect();
    for n in lits {
        let Node::Literal(l) = m.node(n).clone() else { unreachable!() };
        let text = decimal_text(&l).unwrap();
        let short = m.add(Node::Literal(l.clone()));
        let long = m.add(Node::Literal(Literal { hex_text: Some(text), ..l }));
        *m.node_mut(n) = Node::Choice { options: vec![short, long], hidden: true };
    }
}

/// An argument without its minus.
fn unsigned(m: &Module, arg: Id) -> Id {
    match m.node(arg) {
        Node::Unary { op: "-", expr } => *expr,
        _ => arg,
    }
}

/// Puts a choice in the place of a call's literal: argument k, `arg`, is `lit` or minus `lit`.
fn replace_literal(m: &mut Module, (call, k, arg, lit): (Id, usize, Id, Id), choice: Id) {
    if arg == lit {
        if let Node::Call { args, .. } = m.node_mut(call) {
            args[k] = choice;
        }
    } else if let Node::Unary { expr, .. } = m.node_mut(arg) {
        *expr = choice;
    }
}

/// WGSL's counterpart of GLSL's int constructor arguments: an integral literal argument of a float
/// constructor (`vec3f(1, x, 2)`, `f32(1)`, `vec2<f32>(..)`, `mat2x2f(..)`) prints as an abstract
/// int (`1`) or a float (`1.`), a hidden Choice, the int first. Every argument of a float
/// constructor is an f32 or converts to one, so both are the same value. (Generic `vec3(..)`
/// takes its type from its arguments: not there.)
fn add_wgsl_ctor_choices(m: &mut Module) {
    let float_ctor = |name: &str| {
        matches!(name, "f32" | "vec2f" | "vec3f" | "vec4f") || name.contains("<f32>") || (name.starts_with("mat") && name.ends_with('f'))
    };
    let mut found: Vec<(Id, usize, Id, Id)> = Vec::new();
    for d in m.decls.clone() {
        for n in walk(m, d) {
            let Node::Call { callee, args } = m.node(n) else { continue };
            if !float_ctor(m.type_name(*callee)) {
                continue;
            }
            for (k, &a) in args.iter().enumerate() {
                let lit = unsigned(m, a);
                if let Node::Literal(l) = m.node(lit)
                    && l.hex_text.is_none()
                    && l.value.is_integer()
                    && l.value.to_i128().is_some_and(|v| v.abs() < 1 << 24)
                {
                    found.push((n, k, a, lit));
                }
            }
        }
    }
    for (call, k, arg, lit) in found {
        let Node::Literal(l) = m.node(lit).clone() else { unreachable!() };
        let int = m.add(Node::Literal(Literal { value: l.value.clone(), is_float: false, hex_text: None }));
        let float = m.add(Node::Literal(Literal { value: l.value, is_float: true, hex_text: None }));
        let choice = m.add(Node::Choice { options: vec![int, float], hidden: true });
        replace_literal(m, (call, k, arg, lit), choice);
    }
}

/// The statements of `s` if it is a single `return e;` (in blocks of one statement): e.
fn single_return(m: &Module, mut s: Id) -> Option<Id> {
    while let Node::Block { stmts, .. } = m.node(s) {
        if stmts.len() != 1 {
            return None;
        }
        s = stmts[0];
    }
    match m.node(s) {
        Node::Return { expr: Some(e) } => Some(*e),
        _ => None,
    }
}

/// WGSL's counterpart of GLSL's `?:` returns (simplify's ternary_returns): `if (c) { return a; }
/// return b;` (or with `else`) may print as `return select(b, a, c);`, a hidden statement Choice
/// the search decides (the `if` first, as written). WGSL has no `?:`, and `select` evaluates both
/// values: only where a, b and c are pure, the function returns a scalar or a vector (what
/// `select` takes), and a and b each have a concrete type (an abstract one would make the
/// `select` abstract).
fn add_select_returns(m: &mut Module) {
    let fx = Effects::new(m, &m.decls);
    let selectable = |ty: &str| matches!(ty, "f32" | "f16" | "i32" | "u32" | "bool") || ty.starts_with("vec");
    for d in m.decls.clone() {
        let Node::Function { ret, .. } = m.node(d).clone() else { continue };
        if !matches!(m.node(ret), Node::Type { name, .. } if selectable(name)) {
            continue;
        }
        for block in walk(m, d) {
            let Node::Block { stmts, .. } = m.node(block).clone() else { continue };
            let mut out: Vec<Id> = Vec::with_capacity(stmts.len());
            let mut k = 0;
            let mut changed = false;
            while k < stmts.len() {
                let s = stmts[k];
                let found = match m.node(s).clone() {
                    Node::If { cond, then, other } => single_return(m, then).and_then(|a| match other {
                        Some(o) => single_return(m, o).map(|b| (cond, a, b, 1)),
                        None => stmts.get(k + 1).and_then(|&n| single_return(m, n)).map(|b| (cond, a, b, 2)),
                    }),
                    _ => None,
                };
                let ok = found.is_some_and(|(c, a, b, _)| {
                    fx.pure(m, a)
                        && fx.pure(m, b)
                        && fx.pure(m, c)
                        && crate::glsl::tree::wgsl_concrete(m, a)
                        && crate::glsl::tree::wgsl_concrete(m, b)
                });
                match found {
                    Some((cond, a, b, n)) if ok => {
                        let written = m.add(Node::Block { stmts: stmts[k..k + n].to_vec(), comma: false });
                        let callee = m.add(Node::Type { name: "select".into(), precision: "" });
                        let (a, b, cond) = (m.deep_copy(a), m.deep_copy(b), m.deep_copy(cond));
                        let call = m.add(Node::Call { callee, args: vec![b, a, cond] });
                        let ret = m.add(Node::Return { expr: Some(call) });
                        let sel = m.add(Node::Block { stmts: vec![ret], comma: false });
                        out.push(m.add(Node::Choice { options: vec![written, sel], hidden: true }));
                        k += n;
                        changed = true;
                    }
                    _ => {
                        out.push(s);
                        k += 1;
                    }
                }
            }
            if changed && let Node::Block { stmts, .. } = m.node_mut(block) {
                *stmts = out;
            }
        }
    }
}

/// The print choices: int literals as hidden Choices in the tree; returns the blocks that may
/// print as comma bodies (set to comma) and the swizzles as (Member, indices).
pub fn add_print_choices(m: &mut Module) -> (Vec<Id>, Vec<(Id, Vec<u8>)>) {
    if m.lang == Lang::Wgsl {
        // as in GLSL: the constructor choices first, a constructor's literal stays theirs
        add_wgsl_ctor_choices(m);
        if m.literal_spellings {
            add_literal_spellings(m);
        }
        add_select_returns(m);
        return (vec![], wgsl_swizzles(m));
    }
    let mut blocks = Vec::new();
    let mut ctor_args: Vec<(Id, usize, Id, Id)> = Vec::new();
    for d in m.decls.clone() {
        for n in walk(m, d) {
            let bodies: Vec<Id> = match m.node(n) {
                Node::If { then, other, .. } => {
                    let mut v = vec![*then];
                    if let Some(o) = other
                        && matches!(m.node(*o), Node::Block { .. })
                    {
                        v.push(*o);
                    }
                    v
                }
                Node::For { body, .. } | Node::While { body, .. } | Node::DoWhile { body, .. } => vec![*body],
                Node::Call { callee, args } if matches!(m.type_name(*callee), "vec2" | "vec3" | "vec4") => {
                    for (k, &a) in args.iter().enumerate() {
                        let lit = unsigned(m, a);
                        if let Node::Literal(l) = m.node(lit)
                            && int_text(l).is_some()
                        {
                            ctor_args.push((n, k, a, lit));
                        }
                    }
                    vec![]
                }
                _ => vec![],
            };
            for b in bodies {
                if comma_allowed(m, b) {
                    if let Node::Block { comma, .. } = m.node_mut(b) {
                        *comma = true;
                    }
                    blocks.push(b);
                }
            }
        }
    }
    for (call, k, arg, lit) in ctor_args {
        let Node::Literal(l) = m.node(lit) else { unreachable!() };
        let int = Literal { value: Dec::parse(&l.value.int_string()).unwrap(), is_float: false, hex_text: None };
        let new = m.add(Node::Literal(int));
        let choice = m.add(Node::Choice { options: vec![new, lit], hidden: true });
        replace_literal(m, (call, k, arg, lit), choice);
    }
    // after the int choices: a constructor's `0.` stays the int choice's float option
    if m.literal_spellings {
        add_literal_spellings(m);
    }
    let mut finder = SwizzleFinder { t: ScopedTypes::new(m, &m.decls), found: Vec::new(), scalar_mul: None };
    finder.run(m);
    (blocks, finder.found)
}

/// WGSL's swizzles, without types: a member named like an xyzw / rgba swizzle that no struct field
/// is named. Assignment targets included (`v.x = 1` may be `v.r = 1`).
fn wgsl_swizzles(m: &Module) -> Vec<(Id, Vec<u8>)> {
    let mut fields: HashSet<&str> = HashSet::new();
    for &d in &m.decls {
        if let Node::Struct { members, .. } = m.node(d) {
            fields.extend(members.iter().filter_map(|&x| m.name(x)));
        }
    }
    m.decls
        .iter()
        .flat_map(|&d| walk(m, d))
        .filter_map(|n| match m.node(n) {
            Node::Member { name, .. } if is_swizzle_name(name, Lang::Wgsl) && !fields.contains(name.as_str()) => {
                Some((n, swizzle_indices(name).unwrap()))
            }
            _ => None,
        })
        .collect()
}

/// The folder's type walk with every fold turned off: collects the vector swizzles (the same
/// expressions it visits: not assignment targets, ++ / -- or for updates) and, when asked
/// (scalar_mul), the * operations whose operands are known not to be matrices.
struct SwizzleFinder {
    t: ScopedTypes,
    found: Vec<(Id, Vec<u8>)>,
    scalar_mul: Option<HashSet<Id>>,
}

impl SwizzleFinder {
    fn run(&mut self, m: &Module) {
        for &d in &m.decls {
            match m.node(d) {
                Node::VarDecl { init: Some(i), .. } => self.expr(m, *i),
                Node::Function { params, body, .. } => {
                    self.t.push();
                    for &p in params {
                        if let Node::Param { name, ty, .. } = m.node(p) {
                            self.t.declare(name, &crate::glsl::types::canonical_name(m, m.type_name(*ty)));
                        }
                    }
                    self.block(m, *body, false);
                    self.t.pop();
                }
                _ => {}
            }
        }
    }

    fn expr(&mut self, m: &Module, e: Id) {
        match m.node(e) {
            Node::Binary { op, left, right } => {
                if *op == "*" && self.scalar_mul.is_some() {
                    // (WGSL: `?vec3` and `?` are types the inference doesn't know)
                    let known = |e: Id| type_of(&self.t, m, e).is_some_and(|t| !t.starts_with("mat") && !t.starts_with('?'));
                    if known(*left)
                        && known(*right)
                        && let Some(set) = self.scalar_mul.as_mut()
                    {
                        set.insert(e);
                    }
                }
                self.expr(m, *left);
                self.expr(m, *right);
            }
            Node::Unary { expr, .. } => self.expr(m, *expr),
            Node::Ternary { cond, a, b } => {
                self.expr(m, *cond);
                self.expr(m, *a);
                self.expr(m, *b);
            }
            Node::Call { args, .. } => {
                for &a in args {
                    self.expr(m, a);
                }
            }
            Node::Index { expr, index } => {
                self.expr(m, *expr);
                self.expr(m, *index);
            }
            Node::Member { expr, name } => {
                self.expr(m, *expr);
                if let Some(t) = type_of(&self.t, m, *expr)
                    && let Some(idx) = swizzle_indices(name)
                    && vec_size(&t) > 1
                    && !self.t.is_struct(&t)
                {
                    self.found.push((e, idx));
                }
            }
            Node::Choice { options, .. } => {
                for &o in options {
                    self.expr(m, o);
                }
            }
            // as the statements: the value, not the target
            Node::Assign { rhs, .. } => self.expr(m, *rhs),
            Node::Comma { left, right } => {
                self.expr(m, *left);
                self.expr(m, *right);
            }
            _ => {}
        }
    }

    fn block(&mut self, m: &Module, b: Id, new_scope: bool) {
        if new_scope {
            self.t.push();
        }
        let Node::Block { stmts, .. } = m.node(b) else { unreachable!() };
        for &s in stmts {
            self.stmt(m, s);
        }
        if new_scope {
            self.t.pop();
        }
    }

    fn stmt(&mut self, m: &Module, s: Id) {
        match m.node(s) {
            Node::VarDecl { name, ty, init, kind, .. } => {
                if let Some(i) = init {
                    self.expr(m, *i);
                }
                let t = crate::glsl::types::declared_type(&self.t, m, *ty, *init, kind);
                self.t.declare(name, &t);
            }
            Node::Assign { rhs, .. } => self.expr(m, *rhs),
            Node::CallStmt { call } => self.expr(m, *call),
            Node::Return { expr: Some(e) } => self.expr(m, *e),
            Node::Block { .. } => self.block(m, s, true),
            Node::If { cond, then, other } => {
                self.expr(m, *cond);
                self.block(m, *then, true);
                if let Some(o) = other {
                    self.stmt(m, *o);
                }
            }
            Node::For { init, cond, body, .. } => {
                self.t.push();
                for i in init {
                    self.stmt(m, *i);
                }
                if let Some(c) = cond {
                    self.expr(m, *c);
                }
                self.block(m, *body, true);
                self.t.pop();
            }
            Node::While { cond, body } | Node::DoWhile { body, cond } => {
                self.expr(m, *cond);
                self.block(m, *body, true);
            }
            Node::Switch { expr, body } => {
                self.expr(m, *expr);
                self.block(m, *body, true);
            }
            Node::Case { value: Some(v) } => self.expr(m, *v),
            Node::Choice { options, .. } => {
                for &o in options {
                    self.block(m, o, true);
                }
            }
            Node::Loop { body, continuing } => {
                self.t.push();
                self.block(m, *body, false);
                if let Some(c) = continuing {
                    self.block(m, *c, true);
                }
                self.t.pop();
            }
            Node::BreakIf { cond } => self.expr(m, *cond),
            _ => {}
        }
    }
}

/// GLSL ES 1.00 (`^^`: logical xor)
const COMMUTATIVE: &[&str] = &["+", "*", "==", "!=", "&&", "||", "^^"];
/// GLSL ES 3.00 also has the bitwise operators
const COMMUTATIVE_ES3: &[&str] = &["+", "*", "==", "!=", "&&", "||", "^^", "&", "|", "^"];
/// WGSL: the bitwise operators, no `^^`
const COMMUTATIVE_WGSL: &[&str] = &["+", "*", "==", "!=", "&&", "||", "&", "|", "^"];

pub fn swappable_binaries(m: &Module) -> Vec<Id> {
    let all: Vec<Id> = m.decls.iter().flat_map(|&d| walk(m, d)).collect();
    // with matrices, only a * whose operands are known not to be matrices may swap
    let mut scalar_mul = None;
    let wgsl = m.lang == Lang::Wgsl;
    let has_matrix = all.iter().any(|&n| matches!(m.node(n), Node::Type { name, .. } if name.starts_with("mat")));
    if has_matrix {
        let mut finder = SwizzleFinder { t: ScopedTypes::new(m, &m.decls), found: Vec::new(), scalar_mul: Some(HashSet::new()) };
        finder.run(m);
        scalar_mul = finder.scalar_mul;
    }
    // GLSL ES 1.00 Appendix A: a for condition is `index op constant`, and Firefox rejects
    // `6. > i` ("Invalid condition"), so a loop condition keeps its operand order (GLSL ES 3.00
    // and WGSL have no such rule)
    let loop_conds: HashSet<Id> = all
        .iter()
        .filter(|_| !wgsl && !m.glsl_es3)
        .filter_map(|&n| match m.node(n) {
            Node::For { cond, .. } => *cond,
            _ => None,
        })
        .collect();
    let commutative = if wgsl {
        COMMUTATIVE_WGSL
    } else if m.glsl_es3 {
        COMMUTATIVE_ES3
    } else {
        COMMUTATIVE
    };
    let fx = Effects::new(m, &m.decls);
    all.into_iter()
        .filter(|n| !loop_conds.contains(n))
        .filter(|&n| match m.node(n) {
            Node::Binary { op, left, right } => {
                (commutative.contains(op) || matches!(*op, "<" | ">" | "<=" | ">="))
                    && (*op != "*" || scalar_mul.as_ref().is_none_or(|s| s.contains(&n)))
                    && fx.pure(m, *left)
                    && fx.pure(m, *right)
                    && !(matches!(*op, "&&" | "||") && asks_neighbours(m, *left))
            }
            _ => false,
        })
        .collect()
}
