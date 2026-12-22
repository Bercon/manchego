//! The shader passes: the parts parsed as one module, then
//!   dce           dead code removal (dce.rs)
//!   inline        functions called once inlined (inline.rs)
//!   simplify      size rewrites alternating with dead code removal (simplify.rs)
//!   inline-multi  functions called from several places inlined where the .cmd gets smaller
//!   inline-locals locals used several times substituted where the .cmd gets smaller
//!   reuse         a dead local takes over a later one of the same type (reuse.rs)
//!   float-loops   int loop counters made floats where the .cmd gets smaller
//! The greedy passes cost every candidate of a round at once (threads) and keep the best.

use crate::compress;
use crate::glsl::ast::{node_repr, Id, Lang, Module, Node};
use crate::glsl::effects::walk;
use crate::glsl::parse::Result;
use crate::glsl::program::{parse_program_lang, split_program, PrintMode};
use crate::glsl::{dce, inline, reuse, simplify};
use crate::page::{Aliases, PageSources, PageTemplate};
use crate::search::optimizer::par_map;
use crate::search::state::SearchState;
use std::collections::HashSet;

pub const PASSES: [&str; 8] = ["dce", "inline", "simplify", "inline-multi", "inline-locals", "reuse", "float-loops", "rename"];

/// The shader passes' cost: .cmd size of the page with this tree (renamed, no WebGL aliases).
pub struct TreeCost {
    pub template: PageTemplate,
    /// name locals by groups across functions (SearchState::local_groups), else each function's
    /// on its own
    pub grouped_locals: bool,
    /// false: the names stay as written (the rename pass skipped)
    pub rename: bool,
}

impl TreeCost {
    pub fn new(src: &PageSources) -> Result<TreeCost> {
        Ok(TreeCost { template: PageTemplate::new(src, &Aliases::default(), &[], false)?, grouped_locals: false, rename: true })
    }

    pub fn cost(&self, tree: &Module) -> usize {
        let mut state = SearchState::new(tree.clone(), false, true).expect("tree cost: search state");
        if !self.grouped_locals {
            state.ungroup_locals();
        }
        if !self.rename {
            state.configure(&[], false).expect("tree cost: configure");
        }
        state.apply_names();
        let code = split_program(&mut state.module, PrintMode::Fast, None).expect("tree cost: print");
        compress::cost(&self.template.page(&code, &state.uniforms(), &[]), &compress::MODES)
    }
}

/// A simplified copy of tree with the rewrite applied, None if it doesn't apply.
fn rewritten<K>(tree: &Module, apply: &(dyn Fn(&mut Module, &K) -> bool + Sync), key: &K) -> Option<Module> {
    let mut trial = tree.clone();
    if !apply(&mut trial, key) {
        return None;
    }
    simplify::simplify_all(&mut trial);
    Some(trial.compact())
}

/// A greedy pass: try every candidate rewrite on a copy, simplify, keep the best copy when
/// the .cmd gets smaller; until none helps. describe -> (log line, identity of a candidate that
/// didn't help, None: try it again after every change).
pub fn greedy<K: Clone + Send + Sync>(
    mut tree: Module,
    cost: &TreeCost,
    threads: usize,
    candidates: &dyn Fn(&Module) -> Vec<K>,
    apply: &(dyn Fn(&mut Module, &K) -> bool + Sync),
    describe: &dyn Fn(&Module, &K) -> (String, Option<String>),
    log: bool,
) -> Module {
    let mut best = cost.cost(&tree);
    let mut skip: HashSet<String> = HashSet::new();
    loop {
        let todo: Vec<(K, String, Option<String>)> = candidates(&tree)
            .into_iter()
            .map(|k| {
                let (text, ident) = describe(&tree, &k);
                (k, text, ident)
            })
            .filter(|(_, _, ident)| ident.as_ref().is_none_or(|i| !skip.contains(i)))
            .collect();
        if todo.is_empty() {
            return tree;
        }
        let base = &tree;
        let costs: Vec<Option<usize>> = par_map(&todo, threads, |(k, _, _)| rewritten(base, apply, k).map(|t| cost.cost(&t)));
        let mut found: Option<(usize, usize)> = None;
        for (i, c) in costs.iter().enumerate() {
            let Some(c) = *c else { continue };
            if c >= best {
                if let Some(id) = &todo[i].2 {
                    skip.insert(id.clone());
                }
            } else if found.is_none_or(|(fc, _)| c < fc) {
                found = Some((c, i));
            }
        }
        let Some((c, i)) = found else { return tree };
        tree = rewritten(&tree, apply, &todo[i].0).unwrap();
        if log {
            crate::note!("{}: {best} -> {c} bytes", todo[i].1);
        }
        best = c;
    }
}

fn node_at(m: &Module, key: &(String, usize)) -> Id {
    let f = m.decls.iter().copied().find(|&d| matches!(m.node(d), Node::Function { name, .. } if *name == key.0)).unwrap();
    let Node::Function { body, .. } = m.node(f) else { unreachable!() };
    walk(m, *body)[key.1]
}

pub fn inline_multi_calls(tree: Module, cost: &TreeCost, threads: usize, log: bool) -> Module {
    let common: HashSet<String> = tree
        .decls
        .iter()
        .filter_map(|&d| match tree.node(d) {
            Node::Function { name, section: Some(s), .. } if s.is_common() => Some(name.clone()),
            _ => None,
        })
        .collect();
    greedy(
        tree,
        cost,
        threads,
        &|t: &Module| inline::multi_call_functions(t).into_iter().filter(|n| !common.contains(n)).collect::<Vec<String>>(),
        &|t: &mut Module, name: &String| inline::inline_function(t, name),
        &|_: &Module, name: &String| (format!("Inlined {name} (called from several places)"), None),
        log,
    )
}

pub fn inline_multi_locals(tree: Module, cost: &TreeCost, threads: usize, log: bool) -> Module {
    greedy(
        tree,
        cost,
        threads,
        &simplify::multi_use_locals,
        &|t: &mut Module, k: &(String, usize)| simplify::inline_local(t, k),
        &|t: &Module, k: &(String, usize)| {
            let d = node_at(t, k);
            let Node::VarDecl { name, init, .. } = t.node(d) else { unreachable!() };
            (
                format!("Inlined local {name} of {} (used several times)", k.0),
                Some(format!("{}|{name}|{}", k.0, init.map_or(String::new(), |i| node_repr(t, i)))),
            )
        },
        log,
    )
}

pub fn float_loops(tree: Module, cost: &TreeCost, threads: usize, log: bool) -> Module {
    greedy(
        tree,
        cost,
        threads,
        &simplify::float_loops,
        &|t: &mut Module, k: &(String, usize)| simplify::float_loop(t, k),
        &|t: &Module, k: &(String, usize)| {
            let lp = node_at(t, k);
            let Node::For { init, .. } = t.node(lp) else { unreachable!() };
            (format!("Float counter {} in {}", t.name(init[0]).unwrap_or("?"), k.0), Some(format!("{}|{}", k.0, node_repr(t, lp))))
        },
        log,
    )
}

/// The minified tree of the parts ((name, source): common first, then the programs).
pub fn minify_tree(sources: &[(String, String)], passes: &[&str], cost: Option<&TreeCost>, threads: usize, log: bool) -> Result<Module> {
    minify_program(&Program::default(), sources, passes, cost, threads, log)
}

/// The language of the parts and what the script needs of them.
#[derive(Clone, Debug, Default)]
pub struct Program {
    pub lang: Lang,
    /// ModuleInfo::substituted_letters
    pub substituted_letters: String,
    /// ModuleInfo::script_names
    pub script_names: Vec<String>,
}

/// minify_tree in either language. WGSL runs only the passes checked for it so far.
pub fn minify_program(
    program: &Program,
    sources: &[(String, String)],
    passes: &[&str],
    cost: Option<&TreeCost>,
    threads: usize,
    log: bool,
) -> Result<Module> {
    let parts: Vec<(&str, &str)> = sources.iter().map(|(n, t)| (n.as_str(), t.as_str())).collect();
    let mut tree = parse_program_lang(program.lang, &parts, &program.substituted_letters)?;
    std::sync::Arc::make_mut(&mut tree.info).script_names = program.script_names.clone();
    let wgsl_passes: &[&str] = &["dce", "inline", "simplify", "inline-multi", "inline-locals", "reuse", "float-loops"];
    let on = |p: &str| passes.contains(&p) && (program.lang == Lang::Glsl || wgsl_passes.contains(&p));
    if on("dce") {
        dce::remove_dead_code(&mut tree);
    }
    // WGSL: inlining a function called once doesn't always pay (a common function next to its
    // near copy compresses better), so with a cost it is greedy (below)
    let greedy_single = program.lang == Lang::Wgsl && cost.is_some();
    if on("inline") && !greedy_single {
        inline::inline_single_calls(&mut tree);
        dce::remove_dead_code(&mut tree);
    }
    if on("simplify") {
        simplify::simplify_all(&mut tree);
    }
    tree = tree.compact();
    if let Some(cost) = cost {
        if on("inline") && greedy_single {
            tree = greedy(
                tree,
                cost,
                threads,
                &|t: &Module| inline::single_call_functions(t),
                &|t: &mut Module, name: &String| inline::inline_function(t, name),
                &|_: &Module, name: &String| (format!("Inlined {name} (called once)"), None),
                log,
            );
        }
        if on("inline-multi") {
            tree = inline_multi_calls(tree, cost, threads, log);
        }
        if on("inline-locals") {
            tree = inline_multi_locals(tree, cost, threads, log);
        }
    }
    if on("reuse") {
        reuse::reuse_dead_vars(&mut tree);
        while simplify::compound_assign(&mut tree) || simplify::drop_self_assign(&mut tree) {}
    }
    if let (Some(cost), true) = (cost, on("float-loops")) {
        tree = float_loops(tree, cost, threads, log);
    }
    Ok(tree.compact())
}
