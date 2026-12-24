//! The changes the moves make in the tree: operands, choices, commas, terms and the members of a
//! group trade places, names are written.

use crate::glsl::ast::{Id, Module, Node};
use crate::rng::Rng;

/// The name of a named node or a Member's field name.
pub fn any_name(m: &Module, node: Id) -> &str {
    match m.node(node) {
        Node::Member { name, .. } => name,
        _ => m.name(node).unwrap(),
    }
}

pub fn set_any_name(m: &mut Module, node: Id, new: &str) {
    match m.node_mut(node) {
        Node::Member { name, .. } => {
            name.clear();
            name.push_str(new)
        }
        _ => m.set_name(node, new),
    }
}

/// Two places of `lst[lo..hi]` trade, or half the time (relocate) one moves to the other's place
/// and the ones between shift.
pub fn swap<T>(lst: &mut [T], rand: &mut Rng, lo: usize, hi: Option<usize>) {
    let hi = hi.unwrap_or(lst.len());
    if hi < lo + 2 {
        return;
    }
    let (i, j) = rand.pair(lo, hi);
    if rand.below(2) == 0 {
        relocate(lst, i, j);
    } else {
        lst.swap(i, j);
    }
}

/// The item at place i moves to place j, the ones between shift towards i.
pub fn relocate<T>(lst: &mut [T], i: usize, j: usize) {
    if i < j {
        lst[i..=j].rotate_left(1);
    } else {
        lst[j..=i].rotate_right(1);
    }
}

/// Alternative k becomes the active one (and the active one alternative k).
pub fn swap_choice(m: &mut Module, c: Id, k: usize) {
    if let Node::Choice { options, .. } = m.node_mut(c) {
        options.swap(0, k);
    }
}

fn flipped(op: &'static str) -> &'static str {
    match op {
        "<" => ">",
        ">" => "<",
        "<=" => ">=",
        ">=" => "<=",
        o => o,
    }
}

/// a+b -> b+a, a<b -> b>a (its own inverse).
pub fn flip_operands(m: &mut Module, e: Id) {
    if let Node::Binary { op, left, right } = m.node_mut(e) {
        std::mem::swap(left, right);
        *op = flipped(op);
    }
}

pub fn toggle_comma(m: &mut Module, b: Id) {
    if let Node::Block { comma, .. } = m.node_mut(b) {
        *comma = !*comma;
    }
}

/// Two members of a term group trade places: their operators and right operands.
pub fn swap_terms(m: &mut Module, a: Id, b: Id) {
    let Node::Binary { op: oa, right: ra, .. } = *m.node(a) else { unreachable!() };
    let Node::Binary { op: ob, right: rb, .. } = *m.node(b) else { unreachable!() };
    if let Node::Binary { op, right, .. } = m.node_mut(a) {
        (*op, *right) = (ob, rb);
    }
    if let Node::Binary { op, right, .. } = m.node_mut(b) {
        (*op, *right) = (oa, ra);
    }
}

/// The term at place i of a group moves to place j, the ones between shift.
pub fn move_term(m: &mut Module, group: &[Id], i: usize, j: usize) {
    if i < j {
        (i..j).for_each(|k| swap_terms(m, group[k], group[k + 1]));
    } else {
        (j..i).rev().for_each(|k| swap_terms(m, group[k], group[k + 1]));
    }
}

/// Members i and j of a forced group trade places (each keeps its statements' current order).
pub fn swap_members(m: &mut Module, block: Id, members: &[Vec<Id>], i: usize, j: usize) {
    order_members(m, block, members, |segs| segs.swap(i, j));
}

/// The members of a forced group in another order: `order` changes the list of them, in their
/// current order, each with its statements.
pub fn order_members(m: &mut Module, block: Id, members: &[Vec<Id>], order: impl FnOnce(&mut Vec<(usize, Vec<Id>)>)) {
    let Node::Block { stmts, .. } = m.node_mut(block) else { unreachable!() };
    let member_of = |s: Id| members.iter().position(|x| x.contains(&s));
    let lo = stmts.iter().position(|&s| member_of(s).is_some()).unwrap();
    let hi = lo + members.iter().map(|x| x.len()).sum::<usize>();
    // the members in their current order
    let mut segs: Vec<(usize, Vec<Id>)> = Vec::new();
    for &s in &stmts[lo..hi] {
        let k = member_of(s).unwrap();
        match segs.last_mut() {
            Some(seg) if seg.0 == k => seg.1.push(s),
            _ => segs.push((k, vec![s])),
        }
    }
    order(&mut segs);
    let flat: Vec<Id> = segs.into_iter().flat_map(|x| x.1).collect();
    stmts.splice(lo..hi, flat);
}
