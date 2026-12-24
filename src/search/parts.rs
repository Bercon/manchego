//! The parts two states of one search differ in, and one's part given to the other: how the ends of
//! two walks are combined (search::coded).

use crate::glsl::ast::{Id, Node};
use crate::glsl::effects::walk;
use crate::search::names::AS_WRITTEN;
use crate::search::state::{MoveKind, PairKind, SearchState};
use std::sync::Arc;

/// A part of the state that two states of one search may differ in.
#[derive(Clone, Debug, PartialEq)]
pub enum Part {
    /// the statements of a block, those of one run of them
    Order(Id),
    Run(usize),
    /// a choice's option, an operand pair's sides, a block's commas
    Node(Id),
    Comma(Id),
    Terms(usize),
    Page(usize),
    /// a declaration behind the one it follows
    Decl(Id),
    Parens,
    FieldSet,
    Alias,
    /// what the uses of a local that may give way to its value print (inlines.rs), and one of them
    Link(usize),
    Use(usize, usize),
    /// a name: a shader hole's (names.rs), a script variable's
    Name(usize),
    Js(usize),
    Released,
    /// all the parts in one declaration, or one of its kinds
    All(Arc<Vec<Part>>),
}

/// The parts `b` differs from `a` in, each alone, then sets of them. Both with their names assigned.
pub fn differing(a: &SearchState, b: &SearchState) -> Vec<Part> {
    let mut out = single(a, b);
    let sets = together(a, &out);
    out.extend(sets);
    out
}

fn single(a: &SearchState, b: &SearchState) -> Vec<Part> {
    let an = &*a.a;
    let mut out = Vec::new();
    for (k, &(block, lo, hi)) in an.stmt_runs.iter().enumerate() {
        if an.forced.iter().all(|f| f.0 != block) && stmts(a, block)[lo..hi] != stmts(b, block)[lo..hi] {
            out.push(Part::Run(k));
        }
    }
    let mut blocks: Vec<Id> = an.forced.iter().map(|f| f.0).collect();
    blocks.dedup();
    out.extend(blocks.into_iter().filter(|&n| stmts(a, n) != stmts(b, n)).map(Part::Order));
    out.extend((0..an.terms.len()).filter(|&g| an.terms[g].iter().any(|&n| !same(a, b, n) && !a.asleep(n))).map(Part::Terms));
    let in_terms = |n: &Id| an.terms.iter().any(|g| g.contains(n));
    out.extend(an.choices.iter().chain(&an.operands).copied().filter(|n| !in_terms(n) && !same(a, b, *n) && !a.asleep(*n)).map(Part::Node));
    out.extend(an.comma_blocks.iter().copied().filter(|&n| comma(a, n) != comma(b, n)).map(Part::Comma));
    out.extend((0..a.page_choices.len()).filter(|&g| a.page_choices[g] != b.page_choices[g]).map(Part::Page));
    let before = |s: &SearchState, d: Id| s.module.decls.iter().position(|&x| x == d).and_then(|k| k.checked_sub(1)).map(|k| s.module.decls[k]);
    out.extend(a.module.decls.iter().copied().filter(|&d| before(a, d) != before(b, d)).map(Part::Decl));
    let whole = [(Part::Parens, a.module.cond_parens != b.module.cond_parens), (Part::FieldSet, a.field_set != b.field_set), (Part::Alias, a.alias != b.alias), (Part::Released, a.released_names != b.released_names || a.released_js != b.released_js)];
    out.extend(whole.into_iter().filter(|p| p.1).map(|p| p.0));
    for (k, l) in an.links.iter().enumerate() {
        let uses: Vec<Part> = (0..l.uses.len()).filter(|&i| a.prints_value(k, i) != b.prints_value(k, i)).map(|i| Part::Use(k, i)).collect();
        out.extend((!uses.is_empty()).then_some(Part::Link(k)));
        out.extend(uses.into_iter().filter(|_| l.uses.len() > 1));
    }
    // (a local that isn't declared has no name to speak of)
    out.extend((0..a.names.len()).filter(|&x| a.names[x] != b.names[x] && !a.is_gone(x) && !b.is_gone(x)).map(Part::Name));
    out.extend((0..a.js_names.len()).filter(|&v| a.js_names[v] != b.js_names[v]).map(Part::Js));
    out
}

/// `parts` taken together: those within each declaration (its names, the rest, all), those of each
/// kind of names and orders.
fn together(a: &SearchState, parts: &[Part]) -> Vec<Part> {
    let an = &*a.a;
    let mut out = Vec::new();
    for &d in &a.module.decls {
        let nodes: std::collections::HashSet<Id> = walk(&a.module, d).into_iter().collect();
        let within = |p: &&Part| match **p {
            Part::Order(n) | Part::Node(n) | Part::Comma(n) => nodes.contains(&n),
            Part::Run(k) => nodes.contains(&an.stmt_runs[k].0),
            Part::Terms(g) => nodes.contains(&an.terms[g][0]),
            Part::Link(k) => nodes.contains(&an.links[k].decl),
            Part::Name(x) => a.kind_of(x) == MoveKind::LocalNames && nodes.contains(&an.locals[x - an.holes.local(0)].decl()),
            _ => false,
        };
        let all: Vec<Part> = parts.iter().filter(within).cloned().collect();
        let (names, rest): (Vec<Part>, Vec<Part>) = all.iter().cloned().partition(|p| matches!(p, Part::Name(_)));
        let sets = if names.is_empty() || rest.is_empty() { vec![all] } else { vec![names, rest, all] };
        out.extend(sets.into_iter().filter(|s| s.len() > 1));
    }
    let name = |p: &Part, kind: MoveKind| matches!(*p, Part::Name(x) if a.kind_of(x) == kind);
    let kinds: [&dyn Fn(&Part) -> bool; 7] = [
        &|p| name(p, MoveKind::ModuleNames),
        &|p| name(p, MoveKind::LocalNames),
        &|p| name(p, MoveKind::Fields),
        &|p| matches!(p, Part::Js(_)),
        &|p| matches!(p, Part::Decl(_)),
        &|p| matches!(p, Part::Page(_)),
        &|p| matches!(p, Part::Link(_)),
    ];
    for of_kind in kinds {
        let all: Vec<Part> = parts.iter().filter(|p| of_kind(p)).cloned().collect();
        if all.len() > 1 {
            out.push(all);
        }
    }
    out.into_iter().map(|p| Part::All(Arc::new(p))).collect()
}

fn stmts(s: &SearchState, block: Id) -> &[Id] {
    let Node::Block { stmts, .. } = s.module.node(block) else { unreachable!() };
    stmts
}

fn comma(s: &SearchState, block: Id) -> bool {
    matches!(s.module.node(block), Node::Block { comma: true, .. })
}

/// Whether a choice or an operand pair is the same in both.
fn same(a: &SearchState, b: &SearchState, n: Id) -> bool {
    match (a.module.node(n), b.module.node(n)) {
        (Node::Choice { options: x, .. }, Node::Choice { options: y, .. }) => x[0] == y[0],
        (Node::Binary { left: l, right: r, .. }, Node::Binary { left: x, right: y, .. }) => (l, r) == (x, y),
        _ => true,
    }
}

/// Gives `a` that part of `b`, as far as it can be had without the others; false if nothing changed.
pub fn take(a: &mut SearchState, b: &SearchState, part: &Part) -> bool {
    let an = a.a.clone();
    match *part {
        Part::Run(k) => {
            let (block, lo, hi) = an.stmt_runs[k];
            let from = stmts(b, block)[lo..hi].to_vec();
            let Node::Block { stmts, .. } = a.module.node_mut(block) else { unreachable!() };
            stmts[lo..hi].copy_from_slice(&from);
        }
        Part::Order(block) => {
            let from = stmts(b, block).to_vec();
            let Node::Block { stmts, .. } = a.module.node_mut(block) else { unreachable!() };
            *stmts = from;
        }
        Part::Node(n) => *a.module.node_mut(n) = b.module.node(n).clone(),
        Part::Comma(n) => crate::search::state::toggle_comma(&mut a.module, n),
        Part::Terms(g) => {
            for &n in &an.terms[g] {
                *a.module.node_mut(n) = b.module.node(n).clone();
            }
        }
        Part::Page(g) => Arc::make_mut(&mut a.page_choices)[g].clone_from(&b.page_choices[g]),
        Part::Decl(d) => {
            let at = |s: &SearchState, d: Id| s.module.decls.iter().position(|&x| x == d).unwrap();
            let Some(before) = at(b, d).checked_sub(1).map(|k| b.module.decls[k]) else { return false };
            let (i, k) = (at(a, d), at(a, before));
            let j = if k < i { k + 1 } else { k };
            if i == j || matches!(a.module.node(d), Node::Precision { .. }) || a.module.section(d) != a.module.section(before) {
                return false;
            }
            return a.swap_pair(PairKind::DeclMove, i, j);
        }
        Part::Parens => a.module.cond_parens = b.module.cond_parens,
        Part::FieldSet => {
            a.field_set = b.field_set;
            a.apply_field_set();
        }
        Part::Alias => a.alias = b.alias,
        Part::Link(k) => {
            for i in 0..an.links[k].uses.len() {
                take(a, b, &Part::Use(k, i));
            }
        }
        Part::Use(k, i) => {
            if a.prints_value(k, i) == b.prints_value(k, i) {
                return false;
            }
            a.toggle_use(k, i);
        }
        Part::Released => {
            // a kept script name is its own again
            for v in 0..a.js_names.len() {
                if a.released_js[v] && !b.released_js[v] && a.js_names[v] != b.js_names[v] && !take(a, b, &Part::Js(v)) {
                    return false;
                }
            }
            let mut kept: Vec<String> = a.released_names.difference(&b.released_names).cloned().collect();
            kept.sort_unstable();
            a.released_names = b.released_names.clone();
            a.released_js = b.released_js.clone();
            kept.iter().for_each(|n| a.give_back(n));
        }
        Part::Name(x) => return b.names[x] != AS_WRITTEN && !a.is_gone(x) && a.give(x, b.names[x]),
        Part::Js(v) => return a.js_names[v] != b.js_names[v] && a.give_js(v, b.js_names[v]),
        Part::All(ref ps) => {
            let mut any = false;
            for p in ps.iter() {
                any |= take(a, b, p);
            }
            return any;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::{prepare, setup_search, Options};
    use crate::project::Project;
    use crate::rng::Rng;

    /// Two ends of random walks: each part the one takes from the other leaves valid shaders and a
    /// valid script, and is then the same in both.
    #[test]
    fn parts_taken() {
        let examples = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples");
        let mut projects: Vec<_> = std::fs::read_dir(examples).unwrap().map(|d| d.unwrap().path().join("manchego.yaml")).filter(|p| p.exists()).collect();
        projects.sort();
        let kinds = crate::search::optimizer::par_map(&projects, 4, |path| {
            let mut o = Options { log_passes: false, ..Options::default() };
            o.search.threads = 1;
            let p = prepare(&Project::load(path).unwrap(), &o).unwrap();
            let mut start = setup_search(p.state, &p.src, p.rename, p.clone_names, &o).unwrap().start;
            // (the settings that fix and release names, in one of them)
            if path.to_string_lossy().contains("incendium") {
                start.release = 0.1;
            }
            start.give_names();
            let end = |seed: u64| {
                let (mut s, mut rand) = (start.clone(), Rng::new(seed));
                for _ in 0..400 {
                    s.mutate(&mut rand);
                }
                s
            };
            let (a, b) = (end(1), end(2));
            assert!(differing(&a, &a).is_empty());
            let mut kinds = [0; 5];
            for p in differing(&a, &b) {
                let mut s = a.clone();
                if !take(&mut s, &b, &p) {
                    continue;
                }
                let kind = match p {
                    Part::Name(_) => 0,
                    Part::Js(_) => 1,
                    Part::Link(_) | Part::Use(..) => 2,
                    Part::All(_) => 3,
                    _ => 4,
                };
                kinds[kind] += 1;
                let of = format!("{} {p:?}", path.display());
                s.verify().unwrap_or_else(|e| panic!("{of}: {e}"));
                if let Some(script) = &s.script {
                    crate::js::check_names(script, &s.js_names).unwrap_or_else(|e| panic!("{of}: {e}"));
                }
                let clash = |x: usize| s.names[x] != AS_WRITTEN && s.a.conflicts[x].iter().any(|&y| s.names[y as usize] == s.names[x]);
                assert!(!(0..s.names.len()).any(clash), "{of}: a name twice");
                if !matches!(p, Part::All(_) | Part::Released) {
                    assert!(!single(&s, &b).contains(&p), "{of}");
                }
            }
            kinds
        });
        let all: Vec<usize> = (0..5).map(|k| kinds.iter().map(|x| x[k]).sum()).collect();
        assert!(all.iter().all(|&n| n > 100), "{all:?} parts taken: names, the script's, links, sets, others");
    }
}
