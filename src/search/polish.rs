//! The polish: after the search, every single change of the operand orders,
//! alternatives, comma bodies, swizzle letters and WebGL alias choice is tried, kept when the .cmd gets smaller,
//! until none helps; then (the wide polish, search.polish) the same with the wide moves too: every pair swap of the names and
//! orders the search swaps at random, and the relocations (a declaration to another place, a local
//! to another name group, a script variable to another name). A walk's end is rarely the best of
//! those. Each round costs every change at once (in threads), then makes the improving ones best
//! first, each kept only if the .cmd still gets smaller with the ones before it.

use crate::glsl::ast::Node;
use crate::search::optimizer::{par_map, CostFn};
use crate::search::parts::{self, Part};
use crate::annotations::GroupKind;
use crate::search::state::{flip_operands, swap_choice, toggle_comma, MoveKind, PairKind, PolishLetters, SearchState};

#[derive(Clone, Debug)]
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
    /// a wide move: a pair swap or a relocation (SearchState::pair_moves)
    Pair(PairKind, usize, usize),
    /// a group move: these operand pairs flipped at once (op_groups)
    Flips(std::sync::Arc<Vec<usize>>),
    /// every statement run sorted by one rule (sort_runs)
    SortRuns(u8),
    /// two one-letter names trade letters (SearchState::letter_swaps)
    Letter(usize, usize),
    /// a local gives way to its value at all its uses, or comes back (SearchState::toggle_link)
    Link(usize),
    /// one use of a local prints its value, or its name (SearchState::toggle_use)
    Use(usize, usize),
}

impl Move {
    pub fn kind(&self) -> MoveKind {
        match self {
            Move::Op(_) | Move::Flips(_) => MoveKind::Operands,
            Move::SortRuns(_) => MoveKind::Statements,
            Move::Choice(..) | Move::Parens => MoveKind::Choices,
            Move::Comma(_) => MoveKind::Commas,
            Move::Fields(_) => MoveKind::FieldSet,
            Move::Alias(_) => MoveKind::Alias,
            Move::Page(..) => MoveKind::Page,
            Move::Pair(k, ..) => k.move_kind(),
            Move::Letter(..) => MoveKind::Letters,
            Move::Link(_) | Move::Use(..) => MoveKind::Inlines,
        }
    }
}

/// Every single change the polish tries.
pub fn moves(state: &SearchState) -> Vec<Move> {
    let mut out = all_moves(state);
    out.retain(|m| match *m {
        Move::Page(g, ..) => state.group_on(g),
        Move::Alias(_) => state.enabled(MoveKind::Alias),
        Move::Pair(..) => true,
        _ => state.shader_on(m.kind()),
    });
    out
}

fn all_moves(state: &SearchState) -> Vec<Move> {
    let a = &state.a;
    let mut out: Vec<Move> = (0..a.operands.len()).filter(|&i| !state.asleep(a.operands[i])).map(Move::Op).collect();
    if a.has_conds {
        out.push(Move::Parens);
    }
    for (k, l) in a.links.iter().enumerate() {
        let uses = out.len() + 1;
        out.push(Move::Link(k));
        out.extend((0..l.uses.len()).filter(|&i| !state.asleep(l.uses[i].choice)).map(|i| Move::Use(k, i)));
        if out.len() == uses {
            out.pop();
        }
    }
    for (i, &c) in a.choices.iter().enumerate().filter(|c| !state.asleep(*c.1)) {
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
    if state.letter_moves > 0.0 && state.rename && state.polish_letters != PolishLetters::None {
        out.extend(state.letter_swaps_with(state.polish_letters == PolishLetters::Unused).into_iter().map(|(p, q)| Move::Letter(p, q)));
    }
    out
}

/// Make the change; returns the move that undoes it, None (nothing changed) for a pair swap that
/// isn't valid in this state.
pub fn try_apply(state: &mut SearchState, mv: Move) -> Option<Move> {
    match mv {
        Move::Pair(k, i, j) => state.swap_pair(k, i, j).then_some(mv),
        // not its own inverse: undone by restoring the state
        Move::SortRuns(_) | Move::Link(_) | Move::Use(..) => Some(apply(state, mv)),
        _ => Some(apply(state, mv)),
    }
}

/// Make the change; returns the move that undoes it.
pub fn apply(state: &mut SearchState, mv: Move) -> Move {
    let a = state.a.clone();
    match mv {
        Move::Pair(k, i, j) => {
            state.swap_pair(k, i, j);
        }
        Move::Op(i) => flip_operands(&mut state.module, a.operands[i]),
        Move::SortRuns(rule) => {
            sort_runs(state, rule);
        }
        Move::Flips(ref f) => {
            for &i in f.iter() {
                flip_operands(&mut state.module, a.operands[i]);
            }
        }
        Move::Choice(i, k) => swap_choice(&mut state.module, a.choices[i], k),
        Move::Comma(i) => toggle_comma(&mut state.module, a.comma_blocks[i]),
        Move::Fields(k) => {
            let undo = Move::Fields(state.field_set);
            state.field_set = k;
            state.apply_field_set();
            return undo;
        }
        Move::Page(g, i, j) => state.swap_page(g, i, j),
        Move::Letter(p, q) => state.swap_letters(p, q),
        Move::Link(k) => state.toggle_link(k),
        Move::Use(k, i) => state.toggle_use(k, i),
        Move::Parens => state.module.cond_parens = !state.module.cond_parens,
        Move::Alias(k) => {
            let undo = Move::Alias(state.alias);
            state.alias = k;
            return undo;
        }
    }
    mv
}

/// Polish the state in place; returns its final cost. The single changes first, to their end;
/// with `wide` then they and the wide moves (SearchState::pair_moves: pair swaps of the names and
/// orders, and relocations), so the wide polish ends where the single changes alone would, or
/// lower. The wide moves are many (pairs), so that polish takes about as long as a 20k search.
pub fn polish(state: &mut SearchState, cost: &dyn CostFn, threads: usize, wide: bool) -> usize {
    polish_last(state, cost, threads, wide).0
}

/// `polish`, and the moves its last round costed with their costs (each made alone on the
/// polished state; usize::MAX where not valid there), for the mildest ascent.
pub fn polish_last(state: &mut SearchState, cost: &dyn CostFn, threads: usize, wide: bool) -> (usize, Vec<(Move, usize)>) {
    let c = descend_last(state, cost, threads, false, false, None);
    if wide {
        descend_last(state, cost, threads, true, false, None)
    } else {
        c
    }
}

/// One mildest ascent: the move made, the cost after it, after the quick polish from there, and
/// that polished state.
pub struct Ascent {
    pub mv: Move,
    pub raised: usize,
    pub polished: usize,
    pub state: SearchState,
}

/// The mildest ascent out of a polished state (search.mildest_ascent): of the single changes its
/// polish's last round costed (`last`, all at or above `now`, the polished cost), the `k` that
/// worsen it least, each made alone on `state` and then quick-polished: first with the part it
/// changed held as it is (else the polish would mostly undo it), then the whole quick polish.
/// The polish leaves a state no single change improves; one step uphill and down again reaches
/// the neighbouring optima. In order of the worsening; deterministic.
pub fn mildest_ascent(state: &SearchState, now: usize, last: &[(Move, usize)], cost: &dyn CostFn, threads: usize, k: usize) -> Vec<Ascent> {
    let mut worse: Vec<(usize, usize)> = last.iter().enumerate().filter(|(_, (_, c))| *c > now && *c != usize::MAX).map(|(i, (_, c))| (*c, i)).collect();
    worse.sort();
    worse
        .into_iter()
        .take(k)
        .filter_map(|(raised, i)| {
            let mut s = state.clone();
            try_apply(&mut s, last[i].0.clone())?;
            let held: std::collections::HashSet<String> = moves(&s).iter().filter(|mv| part_changed(mv, state, &s)).map(|mv| format!("{mv:?}")).collect();
            descend_last(&mut s, cost, threads, false, false, Some(&held));
            let polished = polish(&mut s, cost, threads, false);
            Some(Ascent { mv: last[i].0.clone(), raised, polished, state: s })
        })
        .collect()
}

/// Whether the part a single change `mv` makes differs between `a` and `b` (states of one
/// search); true for the moves of several parts.
fn part_changed(mv: &Move, a: &SearchState, b: &SearchState) -> bool {
    let node = |n: crate::glsl::ast::Id| format!("{:?}", a.module.node(n)) != format!("{:?}", b.module.node(n));
    match *mv {
        Move::Op(i) => node(a.a.operands[i]),
        Move::Choice(i, _) => node(a.a.choices[i]),
        Move::Comma(i) => node(a.a.comma_blocks[i]),
        Move::Fields(_) => a.field_set != b.field_set,
        Move::Alias(_) => a.alias != b.alias,
        Move::Page(g, ..) => a.page_choices[g] != b.page_choices[g],
        Move::Parens => a.module.cond_parens != b.module.cond_parens,
        _ => true,
    }
}

/// Greedy descent: every change costed at once, then the improving ones made best first, each
/// kept only if the cost still falls with the ones before it; until none helps.
fn descend(state: &mut SearchState, cost: &dyn CostFn, threads: usize, wide: bool, groups_only: bool) -> usize {
    descend_last(state, cost, threads, wide, groups_only, None).0
}

/// `descend`, and its last round's moves with their costs; the moves in `held` (by `{:?}`) left
/// out.
fn descend_last(state: &mut SearchState, cost: &dyn CostFn, threads: usize, wide: bool, groups_only: bool, held: Option<&std::collections::HashSet<String>>) -> (usize, Vec<(Move, usize)>) {
    let mut best = cost.cost(state);
    loop {
        let mut ms = if groups_only { group_moves_of(state) } else { moves(state) };
        if let Some(h) = held {
            ms.retain(|mv| !h.contains(&format!("{mv:?}")));
        }
        if wide {
            let pairs: Vec<Move> = state.pair_moves().into_iter().map(|(k, i, j)| Move::Pair(k, i, j)).collect();
            ms.extend(pairs);
        }
        let make = |s: &mut SearchState, k: usize| try_apply(s, ms[k].clone()).is_some();
        let before = best;
        let (now, costs) = try_all(state, cost, threads, ms.len(), &make, true, best);
        best = now;
        if best == before {
            return (best, ms.into_iter().zip(costs).collect());
        }
    }
}

/// One round over the changes 0..`n`, which `make` makes (false: not valid in that state): all
/// costed at once on the state, then the improving ones made best first, each kept only if the cost
/// still falls with the ones before it. The new cost, and each change's on the state as it was
/// (usize::MAX where not valid). `screened`: those a guess gives no hope aren't costed.
fn try_all(state: &mut SearchState, cost: &dyn CostFn, threads: usize, n: usize, make: &Make, screened: bool, best: usize) -> (usize, Vec<usize>) {
    let base = &*state;
    // the early stop: a move only matters at or below `best`, and the mildest ascent takes
    // the least worsening, so moves predicted far above it needn't be finished (STOPPED)
    let stop = crate::search::stop_bound(base, best, cost.stop_margin());
    let all: Vec<usize> = (0..n).collect();
    let costs = par_map(&all, threads, |&k| {
        let mut s = base.clone();
        if !make(&mut s, k) || screened && cost.hopeless(base, &s) {
            return usize::MAX;
        }
        crate::search::with_stop_bound(stop, || cost.cost(&mut s))
    });
    let mut improving: Vec<(usize, usize)> = costs.iter().enumerate().filter(|(_, c)| **c < best).map(|(k, &c)| (c, k)).collect();
    improving.sort_unstable();
    let order: Vec<usize> = improving.into_iter().map(|(_, k)| k).collect();
    (keep_improving(state, cost, threads, make, &order, best), costs)
}

/// Makes the change of a number; false if it isn't valid in the state.
type Make<'a> = dyn Fn(&mut SearchState, usize) -> bool + Sync + 'a;

/// The parts of other ends of the search (search::parts) taken over, one or a few that go together
/// at a time, each kept if the cost falls, until none helps. Returns the cost.
pub fn take_parts(state: &mut SearchState, others: &[SearchState], cost: &dyn CostFn, threads: usize) -> usize {
    let mut best = cost.cost(state);
    loop {
        let parts: Vec<(&SearchState, Part)> = others.iter().flat_map(|o| parts::differing(state, o).into_iter().map(move |p| (o, p))).collect();
        let before = best;
        best = try_all(state, cost, threads, parts.len(), &|s, k| parts::take(s, parts[k].0, &parts[k].1), false, best).0;
        if best == before {
            return best;
        }
    }
}

/// The changes of `order` made one after another, each kept only if the cost falls below the best
/// so far with the ones kept before it; returns the new best. The same moves are kept as when
/// they are tried one at a time, but `threads` are costed at once, each on the current state: the
/// first of them that improves is kept (those before it don't improve on this state, so one at a
/// time they would have been dropped), and the next batch starts after it on the new state.
/// Mostly a few of the improving moves are kept, so this takes a batch per kept move rather than
/// a compression per move.
fn keep_improving(state: &mut SearchState, cost: &dyn CostFn, threads: usize, make: &Make, order: &[usize], mut best: usize) -> usize {
    let mut rest = order;
    while !rest.is_empty() {
        let n = rest.len().min(threads.max(1));
        let base = &*state;
        let stop = crate::search::stop_bound(base, best, cost.stop_margin());
        let tried = par_map(&rest[..n], threads, |&k| {
            let mut s = base.clone();
            make(&mut s, k).then(|| (crate::search::with_stop_bound(stop, || cost.cost(&mut s)), s))
        });
        let first = tried.into_iter().enumerate().find_map(|(i, t)| t.filter(|(c, _)| *c < best).map(|(c, s)| (i, c, s)));
        match first {
            Some((i, c, s)) => {
                best = c;
                *state = s;
                rest = &rest[i + 1..];
            }
            None => rest = &rest[n..],
        }
    }
    best
}

/// The group moves: operand flips and statement sorts that make a spelling the same everywhere.
fn group_moves_of(state: &SearchState) -> Vec<Move> {
    let mut out: Vec<Move> = Vec::new();
    if state.shader_on(MoveKind::Operands) {
        out.extend(op_groups(state).into_iter().map(|f| Move::Flips(std::sync::Arc::new(f))));
    }
    if state.shader_on(MoveKind::Statements) && !state.a.stmt_runs.is_empty() {
        out.extend((0..4).map(Move::SortRuns));
    }
    out
}

/// The start made consistent: the group moves alone, greedily, before the walks. The walks
/// change one part at a time, so they rarely reach a spelling that pays only when it is the same
/// everywhere; on mature walks the group moves find nothing more, so the polish leaves them out.
/// Returns the cost.
pub fn consistent_start(state: &mut SearchState, cost: &dyn CostFn, threads: usize) -> usize {
    descend(state, cost, threads, false, true)
}

/// The operand group moves: for every operand text that appears in two or more swappable binaries
/// of one operator family, the flips that put it on the left everywhere, and those that put it on
/// the right (when either changes something). So `.5*x` and `y*.5` can both become `x*.5`, `y*.5`
/// in one move, a spelling that only pays when it is the same everywhere.
pub fn op_groups(state: &SearchState) -> Vec<Vec<usize>> {
    use std::collections::HashMap;
    // (the texts have the names as the last page costed printed them)
    let mut named = state.clone();
    named.write_names();
    let m = &named.module;
    let text = |e| {
        let mut p = crate::glsl::print::Printer::new(false, None);
        p.expr(m, e, false);
        p.out.into_text().text
    };
    // (family, text) -> (operand index, the text is on the left)
    let mut groups: HashMap<(&'static str, String), Vec<(usize, bool)>> = HashMap::new();
    for (i, &e) in state.a.operands.iter().enumerate() {
        if let Node::Binary { op, left, right } = m.node(e) {
            let family = match *op {
                "<" | ">" => "<>",
                "<=" | ">=" => "<=>=",
                o => o,
            };
            let (l, r) = (text(*left), text(*right));
            if l == r {
                continue;
            }
            groups.entry((family, l)).or_default().push((i, true));
            groups.entry((family, r)).or_default().push((i, false));
        }
    }
    let mut keys: Vec<_> = groups.keys().cloned().collect();
    keys.sort();
    let mut out = Vec::new();
    for k in keys {
        let g = &groups[&k];
        if g.len() < 2 {
            continue;
        }
        for left in [true, false] {
            let f: Vec<usize> = g.iter().filter(|&&(_, on_left)| on_left != left).map(|&(i, _)| i).collect();
            // a flip of one alone is already a single move
            if f.len() >= 2 {
                out.push(f);
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

/// Sorts every statement run (its statements are pairwise independent) by one rule over their
/// printed text, the same in every run, so statements that repeat across functions and shaders
/// come in the same order: 0 by text, 1 by text descending, 2 by the order a text first appears
/// in the runs (later runs follow earlier ones), 3 by the order it last appears (earlier follow
/// later).
pub fn sort_runs(state: &mut SearchState, rule: u8) {
    use std::collections::HashMap;
    state.write_names();
    let a = state.a.clone();
    let text = |m: &crate::glsl::ast::Module, s| {
        // (WGSL's own printer: the GLSL one prints a missing type, `let x=..`, as an empty token)
        let out = if m.lang == crate::glsl::ast::Lang::Wgsl {
            let mut p = crate::wgsl::print::Printer::new(false);
            p.stmt(m, s);
            p.out
        } else {
            let mut p = crate::glsl::print::Printer::new(false, None);
            p.stmt(m, s);
            p.out
        };
        out.into_text().text
    };
    let mut texts: Vec<Vec<String>> = Vec::new();
    for &(block, lo, hi) in &a.stmt_runs {
        let Node::Block { stmts, .. } = state.module.node(block) else { unreachable!() };
        texts.push(stmts[lo..hi].iter().map(|&s| text(&state.module, s)).collect());
    }
    let mut first: HashMap<&str, usize> = HashMap::new();
    let mut n = 0;
    let order: Vec<&Vec<String>> = if rule == 3 { texts.iter().rev().collect() } else { texts.iter().collect() };
    for run in order {
        for t in run {
            first.entry(t.as_str()).or_insert_with(|| {
                n += 1;
                n
            });
        }
    }
    for (k, &(block, lo, hi)) in a.stmt_runs.iter().enumerate() {
        let mut idx: Vec<usize> = (0..hi - lo).collect();
        let t = &texts[k];
        match rule {
            0 => idx.sort_by(|&x, &y| t[x].cmp(&t[y])),
            1 => idx.sort_by(|&x, &y| t[y].cmp(&t[x])),
            _ => idx.sort_by_key(|&x| first[t[x].as_str()]),
        }
        let Node::Block { stmts, .. } = state.module.node_mut(block) else { unreachable!() };
        let old: Vec<_> = stmts[lo..hi].to_vec();
        for (i, &x) in idx.iter().enumerate() {
            stmts[lo + i] = old[x];
        }
    }
}
