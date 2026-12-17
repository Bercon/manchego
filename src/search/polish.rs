//! The polish: after the search, every single change of the operand orders,
//! alternatives, comma bodies, swizzle letters and WebGL alias choice is tried, kept when the .cmd gets smaller,
//! until none helps; then (the wide polish, search.polish) the same with the wide moves too: every pair swap of the names and
//! orders the search swaps at random, and the relocations (a declaration to another place, a local
//! to another name group, a script variable to another name). A walk's end is rarely the best of
//! those. Each round costs every change at once (in threads), then makes the improving ones best
//! first, each kept only if the .cmd still gets smaller with the ones before it.

use crate::glsl::ast::Node;
use crate::search::optimizer::{par_map, CostFn};
use crate::annotations::GroupKind;
use crate::search::state::{flip_args, flip_operands, swap_choice, toggle_comma, MoveKind, PairKind, SearchState};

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
    /// a call's arguments trade places (Analysis::arg_flips)
    Arg(usize),
    /// a group move: these calls' arguments flipped at once (arg_groups)
    ArgFlips(std::sync::Arc<Vec<usize>>),
    /// a group move: every `x*.5` / `x/2.` choice as written (false) or rewritten (true)
    Halves(bool),
    /// every part's declarations in one order (sort_decls)
    SortDecls(u8),
    /// three places of a ranking (module names or local name groups) rotate: i takes j's, j
    /// k's, k i's (backwards with `true`); with the pair swaps every assignment of three names
    /// among themselves (cycle_moves)
    Cycle(PairKind, usize, usize, usize, bool),
}

impl Move {
    fn kind(&self) -> MoveKind {
        match self {
            Move::Op(_) | Move::Flips(_) => MoveKind::Operands,
            Move::SortRuns(_) => MoveKind::Statements,
            Move::Choice(..) | Move::Parens | Move::Arg(_) | Move::ArgFlips(_) | Move::Halves(_) => MoveKind::Choices,
            Move::Comma(_) => MoveKind::Commas,
            Move::Fields(_) => MoveKind::FieldSet,
            Move::Alias(_) => MoveKind::Alias,
            Move::Page(..) => MoveKind::Page,
            Move::Pair(..) | Move::SortDecls(_) | Move::Cycle(..) => MoveKind::Decls,
            Move::Letter(..) => MoveKind::Letters,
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
    out.extend((0..a.arg_flips.len()).map(Move::Arg));
    if state.letter_moves > 0.0 && state.rename {
        out.extend(state.letter_swaps().into_iter().map(|(p, q)| Move::Letter(p, q)));
    }
    out
}

/// Make the change; returns the move that undoes it, None (nothing changed) for a pair swap that
/// isn't valid in this state.
pub fn try_apply(state: &mut SearchState, mv: Move) -> Option<Move> {
    match mv {
        Move::Pair(k, i, j) => state.swap_pair(k, i, j).then_some(mv),
        // not its own inverse: undone by restoring the state
        Move::SortRuns(_) | Move::Halves(_) | Move::SortDecls(_) => Some(apply(state, mv)),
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
        // two swaps of the same ranking (always valid)
        Move::Cycle(k, i, j, l, back) => {
            if back {
                state.swap_pair(k, j, l);
                state.swap_pair(k, i, j);
            } else {
                state.swap_pair(k, i, j);
                state.swap_pair(k, j, l);
            }
        }
        Move::Op(i) => flip_operands(&mut state.module, a.operands[i]),
        Move::SortRuns(rule) => {
            sort_runs(state, rule);
        }
        Move::SortDecls(rule) => {
            sort_decls(state, rule);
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
        Move::Arg(i) => flip_args(&mut state.module, a.arg_flips[i]),
        Move::ArgFlips(ref f) => {
            for &i in f.iter() {
                flip_args(&mut state.module, a.arg_flips[i]);
            }
        }
        Move::Halves(rewritten) => {
            for &(c, written) in &a.halves {
                let is_written = matches!(state.module.node(c), Node::Choice { options, .. } if options[0] == written);
                if is_written == rewritten {
                    swap_choice(&mut state.module, c, 1);
                }
            }
        }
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
    polish_with(state, cost, threads, &PolishOptions { wide, ..PolishOptions::default() }).cost
}

/// How a polish runs (polish_with). The default is `polish`'s quick polish.
#[derive(Clone, Debug, Default)]
pub struct PolishOptions {
    /// the wide moves too, after the single changes alone (polish's `wide`)
    pub wide: bool,
    /// at most this many rounds in each descent (experimental.mid_polish_rounds); 0: until none
    /// helps
    pub rounds: usize,
    /// only the moves with these keys (`format!("{mv:?}")`; polish_dont_look); None: all
    pub focus: Option<std::sync::Arc<std::collections::HashSet<String>>>,
    /// the wide polish also rotates three names within this many places of a ranking
    /// (cycle_moves; experimental.name_cycles); 0: off
    pub cycles: usize,
}

/// A polish's outcome: the final cost, and the moves of the descent's last round with their
/// costs (each made alone on the state that round started from; usize::MAX: not valid there).
pub struct Polished {
    pub cost: usize,
    pub last: Vec<(Move, usize)>,
}

/// `polish` with its options.
pub fn polish_with(state: &mut SearchState, cost: &dyn CostFn, threads: usize, o: &PolishOptions) -> Polished {
    let p = descend_with(state, cost, threads, false, false, o);
    if o.wide {
        descend_with(state, cost, threads, true, false, o)
    } else {
        p
    }
}

/// What a mid-walk polish leaves for the next one's don't-look bits (polish_dont_look, S5): the
/// polished state, and per move of its last round how far above the polished cost it came.
pub struct Memory {
    state: SearchState,
    above: std::collections::HashMap<String, usize>,
}

/// Whether the part a single change `mv` makes differs between `a` and `b` (states of one
/// search); true for the wide moves.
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

/// The polish `o` with don't-look bits (experimental.dont_look, S5). With the memory of the walk's
/// last polish, first a descent over only the single changes that are new, on parts changed
/// since then, or that came within `near` cost units of improving then; then the full polish `o`
/// certifies, so the end is a local optimum of the same moves as without, though it may be
/// another one (the order of the improvements differs). Returns the polish and the memory for
/// the next.
pub fn polish_dont_look(state: &mut SearchState, cost: &dyn CostFn, threads: usize, o: &PolishOptions, memory: Option<&Memory>, near: usize) -> (Polished, Memory) {
    if let Some(m) = memory {
        let focus: std::collections::HashSet<String> = moves(state)
            .into_iter()
            .filter(|mv| part_changed(mv, &m.state, state) || m.above.get(&format!("{mv:?}")).is_none_or(|&d| d <= near))
            .map(|mv| format!("{mv:?}"))
            .collect();
        let first = PolishOptions { wide: false, rounds: o.rounds, focus: Some(std::sync::Arc::new(focus)), cycles: 0 };
        polish_with(state, cost, threads, &first);
    }
    let p = polish_with(state, cost, threads, o);
    let above = p.last.iter().filter(|(_, c)| *c != usize::MAX).map(|(mv, c)| (format!("{mv:?}"), c.saturating_sub(p.cost))).collect();
    let memory = Memory { state: state.clone(), above };
    (p, memory)
}

/// The wide polish's small exhaustive neighbourhoods of the names (experimental.name_cycles, L1):
/// for every three places i < j < k of the module names' ranking within `window` places (k - i <
/// window), and of the local name groups when the three also share a function, both rotations.
/// With the pair swaps of the three, every assignment of their names among themselves is costed.
fn cycle_moves(state: &SearchState, window: usize) -> Vec<Move> {
    let mut out = Vec::new();
    let mut triples = |kind: PairKind, n: usize, ok: &dyn Fn(usize, usize, usize) -> bool| {
        for i in 0..n {
            for j in i + 1..n.min(i + window) {
                for k in j + 1..n.min(i + window) {
                    if ok(i, j, k) {
                        out.push(Move::Cycle(kind, i, j, k, false));
                        out.push(Move::Cycle(kind, i, j, k, true));
                    }
                }
            }
        }
    };
    if state.rename && state.shader_on(MoveKind::ModuleNames) {
        triples(PairKind::ModuleRank, state.module_rank.len(), &|_, _, _| true);
    }
    if state.rename && state.shader_on(MoveKind::LocalNames) {
        let g = &state.local_groups;
        let shared = |i: usize, j: usize, k: usize| g[i].iter().any(|a| g[j].iter().any(|b| b.0 == a.0) && g[k].iter().any(|c| c.0 == a.0));
        triples(PairKind::LocalGroups, g.len(), &shared);
    }
    out
}

/// One mildest ascent (mildest_ascent): the move made, the cost after it, after its quick polish,
/// and the polished state.
pub struct Ascent {
    pub mv: Move,
    pub raised: usize,
    pub polished: usize,
    pub state: SearchState,
}

/// Mildest ascent out of a polished state (experimental.mildest_ascent, P2): of the moves its
/// polish's last round costed (`last`; all at or above `cost_now`, the polished cost), the `k`
/// that worsen it least, each made alone on `state` and then quick-polished: first with the part
/// it changed left as it is (tabu, else the polish would mostly undo the move), then the whole
/// quick polish. In order of the worsening; deterministic.
pub fn mildest_ascent(state: &SearchState, cost_now: usize, last: &[(Move, usize)], cost: &dyn CostFn, threads: usize, k: usize) -> Vec<Ascent> {
    let mut worse: Vec<(usize, usize)> = last.iter().enumerate().filter(|(_, (_, c))| *c > cost_now && *c != usize::MAX).map(|(i, (_, c))| (*c, i)).collect();
    worse.sort();
    worse
        .into_iter()
        .take(k)
        .filter_map(|(raised, i)| {
            let mut s = state.clone();
            try_apply(&mut s, last[i].0.clone())?;
            let focus: std::collections::HashSet<String> = moves(&s).into_iter().filter(|mv| !part_changed(mv, state, &s)).map(|mv| format!("{mv:?}")).collect();
            polish_with(&mut s, cost, threads, &PolishOptions { focus: Some(std::sync::Arc::new(focus)), ..PolishOptions::default() });
            let polished = polish(&mut s, cost, threads, false);
            Some(Ascent { mv: last[i].0.clone(), raised, polished, state: s })
        })
        .collect()
}

/// Greedy descent: every change costed at once, then the improving ones made best first, each
/// kept only if the cost still falls with the ones before it; until none helps.
fn descend(state: &mut SearchState, cost: &dyn CostFn, threads: usize, wide: bool, groups_only: bool) -> usize {
    descend_with(state, cost, threads, wide, groups_only, &PolishOptions::default()).cost
}

/// `descend` with a polish's options (a round limit).
fn descend_with(state: &mut SearchState, cost: &dyn CostFn, threads: usize, wide: bool, groups_only: bool, o: &PolishOptions) -> Polished {
    let mut best = cost.cost(state);
    let mut round = 0;
    loop {
        round += 1;
        let mut ms = if groups_only { group_moves_of(state) } else { moves(state) };
        if let Some(f) = &o.focus {
            ms.retain(|m| f.contains(&format!("{m:?}")));
        }
        if wide {
            let pairs: Vec<Move> = state.pair_moves().into_iter().map(|(k, i, j)| Move::Pair(k, i, j)).collect();
            ms.extend(pairs);
            if o.cycles > 1 {
                ms.extend(cycle_moves(state, o.cycles));
            }
        }
        let base = &*state;
        let costs = par_map(&ms, threads, |mv| {
            let mut s = base.clone();
            match try_apply(&mut s, mv.clone()) {
                Some(_) => cost.cost(&mut s),
                None => usize::MAX,
            }
        });
        let mut improving: Vec<(usize, usize)> = costs.iter().enumerate().filter(|(_, c)| **c < best).map(|(k, &c)| (c, k)).collect();
        improving.sort();
        let order: Vec<usize> = improving.into_iter().map(|(_, k)| k).collect();
        let before = best;
        best = keep_improving(state, cost, threads, &ms, &order, best);
        if best == before || (o.rounds > 0 && round >= o.rounds) {
            return Polished { cost: best, last: ms.into_iter().zip(costs).collect() };
        }
    }
}

/// The moves of `order` made one after another, each kept only if the cost falls below the best
/// so far with the ones kept before it; returns the new best. The same moves are kept as when
/// they are tried one at a time, but `threads` are costed at once, each on the current state: the
/// first of them that improves is kept (those before it don't improve on this state, so one at a
/// time they would have been dropped), and the next batch starts after it on the new state.
/// Mostly a few of the improving moves are kept, so this takes a batch per kept move rather than
/// a compression per move.
fn keep_improving(state: &mut SearchState, cost: &dyn CostFn, threads: usize, ms: &[Move], order: &[usize], mut best: usize) -> usize {
    let mut rest = order;
    while !rest.is_empty() {
        let n = rest.len().min(threads.max(1));
        let base = &*state;
        let tried = par_map(&rest[..n], threads, |&k| {
            let mut s = base.clone();
            try_apply(&mut s, ms[k].clone()).map(|_| (cost.cost(&mut s), s))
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
        if state.shared_first {
            out.extend((4..6).map(Move::SortRuns));
        }
    }
    if state.decl_order && state.shader_on(MoveKind::Decls) && state.module.decls.len() > 2 {
        out.extend((0..2).map(Move::SortDecls));
    }
    if state.shader_on(MoveKind::Choices) && !state.a.arg_flips.is_empty() {
        out.extend(arg_groups(state).into_iter().map(|f| Move::ArgFlips(std::sync::Arc::new(f))));
    }
    if state.shader_on(MoveKind::Choices) && state.a.halves.len() > 1 {
        out.extend([Move::Halves(true), Move::Halves(false)]);
    }
    out
}

/// The argument group moves (opt.rewrites' arg_flips), as op_groups for operands: per builtin,
/// every call flipped at once; and for every argument text in two or more calls of one builtin,
/// the flips that put it first everywhere, and those that put it second.
pub fn arg_groups(state: &SearchState) -> Vec<Vec<usize>> {
    use std::collections::HashMap;
    let m = &state.module;
    let text = |e| {
        let mut p = crate::glsl::print::Printer::new(false, None);
        p.expr(m, e, false);
        crate::glsl::print::join(&p.out)
    };
    // (builtin, text) -> (site index, the text is first); (builtin, "") -> every site
    let mut groups: HashMap<(String, String), Vec<(usize, bool)>> = HashMap::new();
    for (i, &c) in state.a.arg_flips.iter().enumerate() {
        if let Node::Call { callee, args } = m.node(c) {
            let f = m.type_name(*callee).to_string();
            groups.entry((f.clone(), String::new())).or_default().push((i, false));
            let (x, y) = (text(args[0]), text(args[1]));
            if x != y {
                groups.entry((f.clone(), x)).or_default().push((i, true));
                groups.entry((f, y)).or_default().push((i, false));
            }
        }
    }
    let mut keys: Vec<_> = groups.keys().cloned().collect();
    keys.sort();
    let mut out = Vec::new();
    for k in keys {
        let g = &groups[&k];
        if k.1.is_empty() {
            if g.len() >= 2 {
                out.push(g.iter().map(|x| x.0).collect());
            }
            continue;
        }
        for first in [true, false] {
            let f: Vec<usize> = g.iter().filter(|&&(_, is_first)| is_first != first).map(|&(i, _)| i).collect();
            if f.len() >= 2 {
                out.push(f);
            }
        }
    }
    out.sort();
    out.dedup();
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
    let m = &state.module;
    let text = |e| {
        let mut p = crate::glsl::print::Printer::new(false, None);
        p.expr(m, e, false);
        crate::glsl::print::join(&p.out)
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
/// later). With opt.start_rules' shared_first, the statements repeated most elsewhere on the page
/// first (ties as rule 2): 4 by how often the statement's text appears elsewhere, 5 by how many
/// of its runs of 6 tokens do (shared_counts).
pub fn sort_runs(state: &mut SearchState, rule: u8) {
    use std::collections::HashMap;
    let a = state.a.clone();
    let text = |m: &crate::glsl::ast::Module, s| {
        let mut p = crate::glsl::print::Printer::new(false, None);
        p.stmt(m, s);
        crate::glsl::print::join(&p.out)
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
    let shared = if rule >= 4 { shared_counts(state, rule == 5) } else { Vec::new() };
    for (k, &(block, lo, hi)) in a.stmt_runs.iter().enumerate() {
        let mut idx: Vec<usize> = (0..hi - lo).collect();
        let t = &texts[k];
        match rule {
            0 => idx.sort_by(|&x, &y| t[x].cmp(&t[y])),
            1 => idx.sort_by(|&x, &y| t[y].cmp(&t[x])),
            4 | 5 => idx.sort_by_key(|&x| (std::cmp::Reverse(shared[k][x]), first[t[x].as_str()])),
            _ => idx.sort_by_key(|&x| first[t[x].as_str()]),
        }
        let Node::Block { stmts, .. } = state.module.node_mut(block) else { unreachable!() };
        let old: Vec<_> = stmts[lo..hi].to_vec();
        for (i, &x) in idx.iter().enumerate() {
            stmts[lo + i] = old[x];
        }
    }
}

/// The page's shaders printed as the page has them (all parts, unchecked), and a statement or a
/// declaration of them printed the same way.
fn shader_text(m: &crate::glsl::ast::Module, decls: &[crate::glsl::ast::Id]) -> String {
    match m.lang {
        crate::glsl::ast::Lang::Glsl => crate::glsl::print::print_decls(m, decls),
        crate::glsl::ast::Lang::Wgsl => crate::glsl::print::join(&{
            let mut p = crate::wgsl::print::Printer::new(false);
            p.module(m, decls);
            p.out
        }),
    }
}

fn stmt_text(m: &crate::glsl::ast::Module, s: crate::glsl::ast::Id) -> String {
    match m.lang {
        crate::glsl::ast::Lang::Glsl => {
            let mut p = crate::glsl::print::Printer::new(false, None);
            p.stmt(m, s);
            crate::glsl::print::join(&p.out)
        }
        crate::glsl::ast::Lang::Wgsl => {
            let mut p = crate::wgsl::print::Printer::new(false);
            p.stmt(m, s);
            crate::glsl::print::join(&p.out)
        }
    }
}

/// Code as tokens for the 6-token counts: runs of letters, digits, `_` and `.`, and every other
/// character alone (spaces left out).
fn tokens(text: &str) -> Vec<&str> {
    let b = text.as_bytes();
    let word = |c: u8| c.is_ascii_alphanumeric() || c == b'_' || c == b'.';
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let s = i;
        if word(b[i]) {
            while i < b.len() && word(b[i]) {
                i += 1;
            }
        } else {
            i += 1;
            if b[s] == b' ' || !text.is_char_boundary(s) || !text.is_char_boundary(i) {
                continue;
            }
        }
        out.push(&text[s..i]);
    }
    out
}

/// Per statement run, per statement: how much of it the page repeats elsewhere. windows false:
/// how many more times its text appears in the shaders; true: how many of its runs of 6 tokens
/// appear in the shaders more often than in the statement itself (a statement of fewer tokens
/// counts as one run).
fn shared_counts(state: &SearchState, windows: bool) -> Vec<Vec<usize>> {
    use std::collections::HashMap;
    const K: usize = 6;
    let m = &state.module;
    let page = shader_text(m, &m.decls);
    let page_tokens = tokens(&page);
    let mut seen: HashMap<&[&str], usize> = HashMap::new();
    if windows {
        for w in page_tokens.windows(K) {
            *seen.entry(w).or_default() += 1;
        }
    }
    let mut out = Vec::new();
    for &(block, lo, hi) in &state.a.stmt_runs {
        let Node::Block { stmts, .. } = m.node(block) else { unreachable!() };
        out.push(
            stmts[lo..hi]
                .iter()
                .map(|&s| {
                    let t = stmt_text(m, s);
                    if !windows {
                        return page.matches(t.as_str()).count().saturating_sub(1);
                    }
                    let own = tokens(&t);
                    if own.len() < K {
                        let n = page_tokens.windows(own.len().max(1)).filter(|w| *w == own.as_slice()).count();
                        return usize::from(n > 1);
                    }
                    let mut mine: HashMap<&[&str], usize> = HashMap::new();
                    for w in own.windows(K) {
                        *mine.entry(w).or_default() += 1;
                    }
                    own.windows(K).filter(|w| seen.get(w).copied().unwrap_or(0) > mine[w]).count()
                })
                .collect(),
        );
    }
    out
}

/// Every part's declarations in one order (opt.start_rules' decl_order): each part's declarations
/// (the precision statements stay in their places) taken in a topological order (declared before
/// use), the smallest key first among those ready. Rule 0: by kind (variables, structs,
/// functions) and then the printed text; 1: by the text alone. The same key in every part, so
/// the shaders' heads repeat each other.
pub fn sort_decls(state: &mut SearchState, rule: u8) {
    use crate::glsl::ast::Id;
    use std::collections::HashSet;
    let m = &state.module;
    let kind = |d: Id| match m.node(d) {
        Node::VarDecl { .. } => 1,
        Node::Struct { .. } => 2,
        Node::Function { .. } => 3,
        _ => 4,
    };
    let key = |d: Id| (if rule == 0 { kind(d) } else { 0 }, shader_text(m, &[d]));
    let decls = m.decls.clone();
    let mut new = decls.clone();
    let mut sections: Vec<_> = decls.iter().map(|&d| m.section(d)).collect();
    sections.dedup();
    for section in sections {
        let slots: Vec<usize> =
            (0..decls.len()).filter(|&i| m.section(decls[i]) == section && !matches!(m.node(decls[i]), Node::Precision { .. })).collect();
        let mut left: Vec<(u8, String, Id)> = slots.iter().map(|&i| decls[i]).map(|d| {
            let (k, t) = key(d);
            (k, t, d)
        }).collect();
        left.sort();
        let mine: HashSet<Id> = left.iter().map(|x| x.2).collect();
        let mut placed: HashSet<Id> = HashSet::new();
        let mut order = Vec::new();
        while !left.is_empty() {
            let Some(k) = left.iter().position(|x| state.a.deps[&x.2].iter().all(|d| !mine.contains(d) || placed.contains(d))) else { return };
            let (_, _, d) = left.remove(k);
            placed.insert(d);
            order.push(d);
        }
        for (&i, d) in slots.iter().zip(order) {
            new[i] = d;
        }
    }
    let old = std::mem::replace(&mut state.module.decls, new);
    if !state.order_ok(0, state.module.decls.len()) {
        state.module.decls = old;
    }
}
