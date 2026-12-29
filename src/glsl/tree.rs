//! Tree helpers shared by the passes (expression children, substitution,
//! replacement by identity, written names, locals, functions and their blocks).

use crate::glsl::ast::{Id, Module, Node, children};
use crate::glsl::effects::{qual_last, walk};
use std::collections::{HashMap, HashSet};

/// A function's body.
pub fn fbody(m: &Module, f: Id) -> Id {
    match m.node(f) {
        Node::Function { body, .. } => *body,
        _ => unreachable!(),
    }
}

pub fn functions(m: &Module) -> Vec<Id> {
    m.decls.iter().copied().filter(|&d| matches!(m.node(d), Node::Function { .. })).collect()
}

/// The parent of every node under root.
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

/// The statements of a Block.
pub fn stmts_of(m: &Module, b: Id) -> Vec<Id> {
    match m.node(b) {
        Node::Block { stmts, .. } => stmts.clone(),
        _ => unreachable!(),
    }
}

pub fn set_stmts(m: &mut Module, b: Id, new: Vec<Id>) {
    if let Node::Block { stmts, .. } = m.node_mut(b) {
        *stmts = new;
    }
}

pub fn fname(m: &Module, f: Id) -> String {
    m.name(f).unwrap().to_string()
}

/// The direct child expressions of an expression node (a Call's arguments, not its callee).
pub fn expr_children(m: &Module, e: Id) -> Vec<Id> {
    match m.node(e) {
        Node::Unary { expr, .. } | Node::Member { expr, .. } => vec![*expr],
        Node::Binary { left, right, .. } => vec![*left, *right],
        Node::Ternary { cond, a, b } => vec![*cond, *a, *b],
        Node::Call { args, .. } => args.clone(),
        Node::Index { expr, index } => vec![*expr, *index],
        Node::Choice { options, .. } => options.clone(),
        // assignment expressions (also as statements: map_stmt_exprs maps those itself)
        Node::Assign { lhs, rhs, .. } => vec![*lhs, *rhs],
        Node::IncDec { lhs, .. } => vec![*lhs],
        Node::Comma { left, right } => vec![*left, *right],
        _ => vec![],
    }
}

pub fn set_expr_children(m: &mut Module, e: Id, new: &[Id]) {
    match m.node_mut(e) {
        Node::Unary { expr, .. } | Node::Member { expr, .. } => *expr = new[0],
        Node::Binary { left, right, .. } => {
            *left = new[0];
            *right = new[1];
        }
        Node::Ternary { cond, a, b } => {
            *cond = new[0];
            *a = new[1];
            *b = new[2];
        }
        Node::Call { args, .. } => args.copy_from_slice(new),
        Node::Index { expr, index } => {
            *expr = new[0];
            *index = new[1];
        }
        Node::Choice { options, .. } => options.copy_from_slice(new),
        Node::Assign { lhs, rhs, .. } => {
            *lhs = new[0];
            *rhs = new[1];
        }
        Node::IncDec { lhs, .. } => *lhs = new[0],
        Node::Comma { left, right } => {
            *left = new[0];
            *right = new[1];
        }
        _ => {}
    }
}

/// Replace each direct child expression of e by f(child), in order.
pub fn map_expr_children(m: &mut Module, e: Id, f: &mut dyn FnMut(&mut Module, Id) -> Id) {
    let kids = expr_children(m, e);
    if kids.is_empty() {
        return;
    }
    let new: Vec<Id> = kids.iter().map(|&c| f(m, c)).collect();
    set_expr_children(m, e, &new);
}

/// The statements under node (node itself first, pre-order), not the expressions: an assignment
/// inside an expression is reached through its statement's expressions (map_expr_children).
pub fn statements(m: &Module, node: Id) -> Vec<Id> {
    fn go(m: &Module, n: Id, out: &mut Vec<Id>) {
        out.push(n);
        match m.node(n) {
            Node::Block { stmts, .. } => stmts.iter().for_each(|&s| go(m, s, out)),
            Node::If { then, other, .. } => {
                go(m, *then, out);
                if let Some(o) = other {
                    go(m, *o, out);
                }
            }
            Node::For { init, update, body, .. } => {
                for s in init.iter().chain(update) {
                    go(m, *s, out);
                }
                go(m, *body, out);
            }
            Node::While { body, .. } | Node::DoWhile { body, .. } | Node::Switch { body, .. } => go(m, *body, out),
            Node::Loop { body, continuing } => {
                go(m, *body, out);
                if let Some(c) = continuing {
                    go(m, *c, out);
                }
            }
            Node::Function { body, .. } => go(m, *body, out),
            // a statement ALTERNATIVE (statements never hold an expression Choice)
            Node::Choice { options, .. } => options.iter().for_each(|&o| go(m, o, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    go(m, node, &mut out);
    out
}

/// Apply f to the expressions a statement holds directly.
pub fn map_stmt_exprs(m: &mut Module, n: Id, f: &mut dyn FnMut(&mut Module, Id) -> Id) {
    match m.node(n).clone() {
        Node::VarDecl { init: Some(i), .. } => {
            let x = f(m, i);
            if let Node::VarDecl { init, .. } = m.node_mut(n) {
                *init = Some(x);
            }
        }
        Node::Assign { lhs, rhs, .. } => {
            let l = f(m, lhs);
            let r = f(m, rhs);
            if let Node::Assign { lhs, rhs, .. } = m.node_mut(n) {
                *lhs = l;
                *rhs = r;
            }
        }
        Node::IncDec { lhs, .. } => {
            let l = f(m, lhs);
            if let Node::IncDec { lhs, .. } = m.node_mut(n) {
                *lhs = l;
            }
        }
        Node::CallStmt { call } => {
            let c = f(m, call);
            if let Node::CallStmt { call } = m.node_mut(n) {
                *call = c;
            }
        }
        Node::Return { expr: Some(e) } => {
            let x = f(m, e);
            if let Node::Return { expr } = m.node_mut(n) {
                *expr = Some(x);
            }
        }
        Node::If { cond, .. }
        | Node::While { cond, .. }
        | Node::DoWhile { cond, .. }
        | Node::Switch { expr: cond, .. }
        | Node::BreakIf { cond } => {
            let c = f(m, cond);
            match m.node_mut(n) {
                Node::If { cond, .. }
                | Node::While { cond, .. }
                | Node::DoWhile { cond, .. }
                | Node::Switch { expr: cond, .. }
                | Node::BreakIf { cond } => *cond = c,
                _ => {}
            }
        }
        Node::Case { value: Some(v) } => {
            let x = f(m, v);
            if let Node::Case { value } = m.node_mut(n) {
                *value = Some(x);
            }
        }
        Node::For { cond: Some(c), .. } => {
            let c = f(m, c);
            if let Node::For { cond, .. } = m.node_mut(n) {
                *cond = Some(c);
            }
        }
        _ => {}
    }
}

/// Replace every Ident `name` under node (expressions inside statements too) by a copy of arg.
pub fn substitute(m: &mut Module, node: Id, name: &str, arg: Id) {
    fn sub(m: &mut Module, e: Id, name: &str, arg: Id) -> Id {
        if matches!(m.node(e), Node::Ident { name: n } if n == name) {
            return m.deep_copy(arg);
        }
        map_expr_children(m, e, &mut |m, c| sub(m, c, name, arg));
        e
    }
    for n in statements(m, node) {
        map_stmt_exprs(m, n, &mut |m, e| sub(m, e, name, arg));
    }
}

/// e with the expression `target` (by identity) replaced by new.
pub fn replace_expr(m: &mut Module, e: Id, target: Id, new: Id) -> Id {
    if e == target {
        return new;
    }
    map_expr_children(m, e, &mut |m, c| replace_expr(m, c, target, new));
    e
}

/// Replace the expression node anywhere in a function body by new; whether it was found.
pub fn replace_node(m: &mut Module, body: Id, node: Id, new: Id) -> bool {
    let mut found = false;
    fn sub(m: &mut Module, e: Id, node: Id, new: Id, found: &mut bool) -> Id {
        if e == node {
            *found = true;
            return new;
        }
        map_expr_children(m, e, &mut |m, c| sub(m, c, node, new, found));
        e
    }
    for n in statements(m, body) {
        map_stmt_exprs(m, n, &mut |m, e| sub(m, e, node, new, &mut found));
    }
    found
}

/// WGSL: whether a value is a pointer made on the spot: `&x`, or a view of a buffer.
pub fn makes_pointer(m: &Module, e: Id) -> bool {
    match m.node(e) {
        Node::Unary { op: "&", .. } => true,
        Node::Call { callee, .. } => ["bufferView<", "bufferArrayView<"].iter().any(|v| m.type_name(*callee).starts_with(v)),
        _ => false,
    }
}

pub fn lhs_root(m: &Module, mut e: Id) -> Id {
    while let Node::Index { expr, .. } | Node::Member { expr, .. } = m.node(e) {
        e = *expr;
    }
    e
}

/// Functions by name in first-declaration order, the last declaration of a name winning.
pub fn funcs_ordered(m: &Module) -> Vec<(String, Id)> {
    let mut out: Vec<(String, Id)> = Vec::new();
    for &d in &m.decls {
        if let Node::Function { name, .. } = m.node(d) {
            match out.iter_mut().find(|(n, _)| n == name) {
                Some(x) => x.1 = d,
                None => out.push((name.clone(), d)),
            }
        }
    }
    out
}

fn param_qual(m: &Module, p: Id) -> &str {
    match m.node(p) {
        Node::Param { qual, .. } => qual,
        _ => "",
    }
}

pub fn is_out(m: &Module, p: Id) -> bool {
    matches!(qual_last(param_qual(m, p)), "out" | "inout")
}

/// Names assigned under node: assignment / ++ roots and arguments of out / inout parameters.
pub fn written_names(m: &Module, node: Id, funcs: &HashMap<String, Id>) -> HashSet<String> {
    let mut out = HashSet::new();
    for n in walk(m, node) {
        match m.node(n) {
            Node::Assign { lhs, .. } | Node::IncDec { lhs, .. } => {
                if let Node::Ident { name } = m.node(lhs_root(m, *lhs)) {
                    out.insert(name.clone());
                }
            }
            Node::Call { callee, args } => {
                if let Some(&f) = funcs.get(m.type_name(*callee)) {
                    let Node::Function { params, .. } = m.node(f) else { unreachable!() };
                    for (&p, &a) in params.iter().zip(args) {
                        if is_out(m, p)
                            && let Node::Ident { name } = m.node(lhs_root(m, a))
                        {
                            out.insert(name.clone());
                        }
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// A function's parameter and local names.
pub fn local_names(m: &Module, f: Id) -> HashSet<String> {
    let Node::Function { params, body, .. } = m.node(f) else { unreachable!() };
    let mut out: HashSet<String> = params.iter().map(|&p| m.name(p).unwrap().to_string()).collect();
    for n in walk(m, *body) {
        if let Node::VarDecl { name, .. } = m.node(n) {
            out.insert(name.clone());
        }
    }
    out
}

/// prefix + name without a double underscore.
pub fn prefixed(prefix: &str, name: &str) -> String {
    match name.strip_prefix('_') {
        Some(rest) => format!("{prefix}{rest}"),
        None => format!("{prefix}{name}"),
    }
}

pub fn ident_uses(m: &Module, node: Id, name: &str) -> usize {
    walk(m, node).into_iter().filter(|&n| matches!(m.node(n), Node::Ident { name: x } if x == name)).count()
}

/// Rename declarations and references (Ident, VarDecl) of the names in mapping.
pub fn rename_locals(m: &mut Module, node: Id, mapping: &HashMap<String, String>) {
    for n in walk(m, node) {
        let new = match m.node(n) {
            Node::Ident { name } | Node::VarDecl { name, .. } => mapping.get(name).cloned(),
            _ => None,
        };
        if let Some(x) = new {
            m.set_name(n, &x);
        }
    }
}

/// (call, conditional) for every call in an expression (not inside Choices); conditional = not
/// always evaluated (right side of && / ||, branches of ?:).
pub fn calls(m: &Module, e: Id, out: &mut Vec<(Id, bool)>, conditional: bool) {
    match m.node(e) {
        Node::Call { args, .. } => {
            out.push((e, conditional));
            for &a in args {
                calls(m, a, out, conditional);
            }
        }
        Node::Binary { op, left, right } => {
            calls(m, *left, out, conditional);
            calls(m, *right, out, conditional || matches!(*op, "&&" | "||"));
        }
        Node::Ternary { cond, a, b } => {
            calls(m, *cond, out, conditional);
            calls(m, *a, out, true);
            calls(m, *b, out, true);
        }
        Node::Unary { expr, .. } | Node::Member { expr, .. } => calls(m, *expr, out, conditional),
        Node::Index { expr, index } => {
            calls(m, *expr, out, conditional);
            calls(m, *index, out, conditional);
        }
        Node::Assign { lhs, rhs, .. } => {
            calls(m, *lhs, out, conditional);
            calls(m, *rhs, out, conditional);
        }
        Node::IncDec { lhs, .. } => calls(m, *lhs, out, conditional),
        Node::Comma { left, right } => {
            calls(m, *left, out, conditional);
            calls(m, *right, out, conditional);
        }
        _ => {}
    }
}

pub use crate::glsl::dce::names_in;

/// WGSL: an expression with a concrete type (it reads a variable or calls a user function), not
/// an abstract int or float whose type would come from where it lands rather than from the
/// function's return type.
pub fn wgsl_concrete(m: &Module, e: Id) -> bool {
    Concrete::new(m).is(m, e)
}

/// wgsl_concrete for many expressions of one module: the module's constants and functions
/// gathered once (a walk of the whole module), not once per expression. Valid while no constant
/// or function is added, removed or renamed.
pub struct Concrete {
    consts: HashSet<String>,
    funcs: HashSet<String>,
}

impl Concrete {
    pub fn new(m: &Module) -> Concrete {
        // constants (module or local) may be abstract, a substituted letter becomes a literal
        let consts = m
            .decls
            .iter()
            .flat_map(|&d| walk(m, d))
            .filter_map(|d| match m.node(d) {
                Node::VarDecl { kind: "const", name, .. } => Some(name.clone()),
                _ => None,
            })
            .collect();
        let funcs = m
            .decls
            .iter()
            .filter_map(|&d| match m.node(d) {
                Node::Function { name, .. } => Some(name.clone()),
                _ => None,
            })
            .collect();
        Concrete { consts, funcs }
    }

    /// wgsl_concrete(m, e)
    pub fn is(&self, m: &Module, e: Id) -> bool {
        walk(m, e).into_iter().any(|n| match m.node(n) {
            Node::Ident { name } => {
                !matches!(name.as_str(), "true" | "false")
                    && !self.consts.contains(name.as_str())
                    && !(name.len() == 1 && m.info.substituted_letters.contains(name.as_str()))
            }
            Node::Call { callee, .. } => self.funcs.contains(m.type_name(*callee)),
            _ => false,
        })
    }
}

/// WGSL: the literal's own type (its suffix, or what an abstract literal defaults to) is ptype.
pub fn wgsl_literal_fits(lit: &crate::glsl::ast::Literal, ptype: &str) -> bool {
    match &lit.hex_text {
        Some(t) if !t.starts_with("0x") || t.ends_with(['i', 'u']) => {
            matches!((t.chars().last().unwrap(), ptype), ('u', "u32") | ('i', "i32") | ('f', "f32") | ('h', "f16"))
        }
        Some(_) => false,
        None => {
            if lit.is_float {
                ptype == "f32"
            } else {
                ptype == "i32"
            }
        }
    }
}

/// WGSL: a literal standing for a value of type ptype wherever it lands: as it is when its type
/// (suffixed, or the type an abstract literal defaults to) is ptype, an abstract int given a u
/// suffix or a `.` for f32. None otherwise.
pub fn wgsl_literal_as(m: &mut Module, e: Id, ptype: &str) -> Option<Id> {
    let (l, negated) = match m.node(e) {
        Node::Unary { op: "-", expr } => (*expr, true),
        _ => (e, false),
    };
    let Node::Literal(lit) = m.node(l).clone() else { return None };
    if wgsl_literal_fits(&lit, ptype) {
        return Some(m.deep_copy(e));
    }
    if lit.hex_text.is_some() || lit.is_float || !lit.value.is_integer() {
        return None;
    }
    let new = match ptype {
        "u32" if !negated => {
            crate::glsl::ast::Literal { value: lit.value.clone(), is_float: false, hex_text: Some(format!("{}u", lit.value.to_i128()?)) }
        }
        "f32" => crate::glsl::ast::Literal { value: lit.value, is_float: true, hex_text: None },
        _ => return None,
    };
    let n = m.add(Node::Literal(new));
    Some(if negated { m.add(Node::Unary { op: "-", expr: n }) } else { n })
}
