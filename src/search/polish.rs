//! The polish: after the search, every single change of the operand orders,
//! alternatives, comma bodies, swizzle letters and WebGL alias choice is tried, kept when the .cmd gets smaller,
//! until none helps. Each round costs every change at once (in threads), then makes the improving
//! ones best first, each kept only if the .cmd still gets smaller with the ones before it.

use crate::glsl::ast::Node;
use crate::search::optimizer::{par_map, CostFn};
use crate::annotations::GroupKind;
use crate::search::state::{flip_operands, swap_choice, toggle_comma, MoveKind, SearchState};

#[derive(Clone, Copy, Debug)]
pub enum Move {
    Op(usize),
    Choice(usize, usize),
    Comma(usize),
    Fields(usize),
    Alias(usize),
    /// page group, members i and j trade places
    Page(usize, usize, usize),
    /// WGSL conditions with or without parentheses
    Parens,
}

impl Move {
    fn kind(self) -> MoveKind {
        match self {
            Move::Op(_) => MoveKind::Operands,
            Move::Choice(..) | Move::Parens => MoveKind::Choices,
            Move::Comma(_) => MoveKind::Commas,
            Move::Fields(_) => MoveKind::FieldSet,
            Move::Alias(_) => MoveKind::Alias,
            Move::Page(..) => MoveKind::Page,
        }
    }
}

/// Every single change the polish tries.
pub fn moves(state: &SearchState) -> Vec<Move> {
    let mut out = all_moves(state);
    out.retain(|m| match *m {
        Move::Page(g, ..) => state.group_on(g),
        Move::Alias(_) => state.enabled(MoveKind::Alias),
        _ => state.shader_on(m.kind()),
    });
    out
}

fn all_moves(state: &SearchState) -> Vec<Move> {
    let a = &state.a;
    let mut out: Vec<Move> = (0..a.operands.len()).map(Move::Op).collect();
    if a.has_conds {
        out.push(Move::Parens);
    }
    for (i, &c) in a.choices.iter().enumerate() {
        let n = match state.module.node(c) {
            Node::Choice { options, .. } => options.len(),
            _ => unreachable!(),
        };
        out.extend((1..n).map(|k| Move::Choice(i, k)));
    }
    out.extend((0..a.comma_blocks.len()).map(Move::Comma));
    if !a.swizzles.is_empty() {
        out.extend((0..a.field_sets).filter(|&k| k != state.field_set).map(Move::Fields));
    }
    out.extend((0..state.alias_choices).filter(|&k| k != state.alias).map(Move::Alias));
    for (g, pg) in state.page_groups.iter().enumerate() {
        let n = pg.members;
        match pg.kind {
            GroupKind::Alternative => out.extend((1..n).map(|j| Move::Page(g, 0, j))),
            GroupKind::Reorder => out.extend((0..n).flat_map(|i| (i + 1..n).map(move |j| Move::Page(g, i, j)))),
        }
    }
    out
}

/// Make the change; returns the move that undoes it.
pub fn apply(state: &mut SearchState, mv: Move) -> Move {
    let a = state.a.clone();
    match mv {
        Move::Op(i) => flip_operands(&mut state.module, a.operands[i]),
        Move::Choice(i, k) => swap_choice(&mut state.module, a.choices[i], k),
        Move::Comma(i) => toggle_comma(&mut state.module, a.comma_blocks[i]),
        Move::Fields(k) => {
            let undo = Move::Fields(state.field_set);
            state.field_set = k;
            state.apply_field_set();
            return undo;
        }
        Move::Page(g, i, j) => state.swap_page(g, i, j),
        Move::Parens => state.module.cond_parens = !state.module.cond_parens,
        Move::Alias(k) => {
            let undo = Move::Alias(state.alias);
            state.alias = k;
            return undo;
        }
    }
    mv
}

/// Polish the state in place; returns its final cost.
pub fn polish(state: &mut SearchState, cost: &dyn CostFn, threads: usize) -> usize {
    let mut best = cost.cost(state);
    loop {
        let ms = moves(state);
        let base = &*state;
        let costs = par_map(&ms, threads, |&mv| {
            let mut s = base.clone();
            apply(&mut s, mv);
            cost.cost(&mut s)
        });
        let mut improving: Vec<(usize, usize)> = costs.iter().enumerate().filter(|(_, c)| **c < best).map(|(k, &c)| (c, k)).collect();
        improving.sort();
        let mut found = false;
        for (_, k) in improving {
            let undo = apply(state, ms[k]);
            let c = cost.cost(state);
            if c < best {
                best = c;
                found = true;
            } else {
                apply(state, undo);
            }
        }
        if !found {
            return best;
        }
    }
}
