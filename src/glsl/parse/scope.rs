//! What the parser knows of the names in scope: the constant ints an array's size may be made of,
//! and the structs declared in functions, which the tree has at module scope.

use crate::glsl::ast::{Id, Module, Node};
use crate::glsl::parse::words::{BUILTIN_FUNCTIONS, is_builtin_type, is_keyword};
use std::collections::{HashMap, HashSet};

/// A constant of type int or uint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Int {
    Signed(i32),
    Unsigned(u32),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Known {
    /// a `const int` or `const uint`
    Int(Int),
    /// a struct declared in a function: its name in the tree (local_struct_name)
    Struct(String),
    /// a declaration of another kind, which hides an outer one of its name
    Other,
}

/// The names a scope declares.
pub type Scope = HashMap<String, Known>;

/// What separates a local struct's name from its number, until settle_local_structs names it.
const NUMBER: char = '\u{1}';

/// A name of its own for the k-th struct declared in a function of a part.
pub(super) fn local_struct_name(name: &str, part: usize, k: usize) -> String {
    format!("{name}{NUMBER}{part}.{k}")
}

/// Names the structs that were declared in functions: as written where nothing else has that name,
/// else with a number after it.
pub fn settle_local_structs(m: &mut Module) {
    let unsettled = |m: &Module, d: Id| m.name(d).filter(|n| n.contains(NUMBER)).map(String::from);
    let hoisted: Vec<String> = m.decls.iter().filter_map(|&d| unsettled(m, d)).collect();
    if hoisted.is_empty() {
        return;
    }
    let mut taken: HashSet<String> = (0..m.nodes.len() as Id).filter_map(|n| m.name(n).map(String::from)).collect();
    let mut names: HashMap<String, String> = HashMap::new();
    for old in hoisted {
        let written = old.split(NUMBER).next().unwrap();
        let free = |n: &String| !taken.contains(n) && !is_keyword(n) && !is_builtin_type(n) && !BUILTIN_FUNCTIONS.contains(&n.as_str());
        let new = std::iter::once(written.to_string()).chain((2..).map(|k| format!("{written}{k}"))).find(free).unwrap();
        taken.insert(new.clone());
        names.insert(old, new);
    }
    for n in 0..m.nodes.len() as Id {
        if let Some(new) = m.name(n).and_then(|old| names.get(old)) {
            m.set_name(n, new);
        }
    }
}

/// The value of a constant int expression: literals, the constants `known` gives, integer operators
/// and `int()` / `uint()` of them. None for anything else, or where the value isn't certain (out of
/// range, a division of negative ints).
pub(super) fn evaluate(m: &Module, e: Id, known: &dyn Fn(&str) -> Option<Int>) -> Option<Int> {
    use Int::*;
    let value = |e: Id| evaluate(m, e, known);
    match m.node(e) {
        Node::Literal(l) if !l.is_float => {
            let v = l.value.to_i128()?;
            match l.hex_text.as_ref().is_some_and(|t| t.ends_with(['u', 'U'])) {
                true => v.try_into().ok().map(Unsigned),
                false => v.try_into().ok().map(Signed),
            }
        }
        Node::Ident { name } => known(name),
        Node::Unary { op, expr } => match (*op, value(*expr)?) {
            ("+", v) => Some(v),
            ("-", Signed(v)) => v.checked_neg().map(Signed),
            ("~", Signed(v)) => Some(Signed(!v)),
            ("~", Unsigned(v)) => Some(Unsigned(!v)),
            _ => None,
        },
        Node::Call { callee, args } if args.len() == 1 => match (m.type_name(*callee), value(args[0])?) {
            ("int", Signed(v)) => Some(Signed(v)),
            ("int", Unsigned(v)) => v.try_into().ok().map(Signed),
            ("uint", Signed(v)) => v.try_into().ok().map(Unsigned),
            ("uint", Unsigned(v)) => Some(Unsigned(v)),
            _ => None,
        },
        Node::Binary { op, left, right } => {
            let (a, b) = (value(*left)?, value(*right)?);
            if matches!(*op, "<<" | ">>") {
                let by = match b {
                    Signed(b) => b.try_into().ok()?,
                    Unsigned(b) => b,
                };
                return match (*op, a) {
                    ("<<", Signed(a)) => a.checked_shl(by).map(Signed),
                    ("<<", Unsigned(a)) => a.checked_shl(by).map(Unsigned),
                    (_, Signed(a)) => a.checked_shr(by).map(Signed),
                    (_, Unsigned(a)) => a.checked_shr(by).map(Unsigned),
                };
            }
            match (a, b) {
                (Signed(a), Signed(b)) => match *op {
                    "+" => a.checked_add(b),
                    "-" => a.checked_sub(b),
                    "*" => a.checked_mul(b),
                    "/" if a >= 0 && b > 0 => Some(a / b),
                    "%" if a >= 0 && b > 0 => Some(a % b),
                    "&" => Some(a & b),
                    "|" => Some(a | b),
                    "^" => Some(a ^ b),
                    _ => None,
                }
                .map(Signed),
                (Unsigned(a), Unsigned(b)) => match *op {
                    "+" => a.checked_add(b),
                    "-" => a.checked_sub(b),
                    "*" => a.checked_mul(b),
                    "/" => a.checked_div(b),
                    "%" => a.checked_rem(b),
                    "&" => Some(a & b),
                    "|" => Some(a | b),
                    "^" => Some(a ^ b),
                    _ => None,
                }
                .map(Unsigned),
                _ => None,
            }
        }
        _ => None,
    }
}
