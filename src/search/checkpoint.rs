//! Checkpoints: a walk's best state, and its current state, saved to disk (`--checkpoints DIR`),
//! and a search resumed from one (`--resume FILE`, from the best states). A matured state is a
//! quick start for trying out a feature that works on states like it (a final polish, say),
//! without searching for hours first.
//!
//! A state is saved as its difference from the search's start (build::setup_search, which is
//! deterministic for a project and its settings): the parts the moves change (SearchState::
//! differences), the changed tree nodes in a form of their own. Loading checks that the state
//! costs what it cost when saved, so a checkpoint of another project, other settings or another
//! version of the code is refused rather than searched from a wrong state.

use crate::glsl::ast::{Id, Node, intern_dyn};
use crate::search::state::SearchState;
use serde::{Deserialize, Serialize};
use std::path::Path;

type Result<T> = std::result::Result<T, String>;

/// One checkpoint file: every walk's best (and current state) at a step.
#[derive(Serialize, Deserialize)]
pub struct Checkpoint {
    /// the step every walk had made
    pub step: usize,
    /// the cost's units per byte: 1 (bytes) or 8 (bits)
    pub unit: usize,
    pub walks: Vec<SavedWalk>,
}

#[derive(Serialize, Deserialize)]
pub struct SavedWalk {
    pub seed: u64,
    /// the walk's best cost at the step, in the checkpoint's units
    pub cost: usize,
    /// the walk's seconds to the step
    pub seconds: f64,
    pub state: SavedState,
    /// the walk's current state at the step and its cost (DLAS's current; it drifts on ties
    /// between improvements). Optional: older checkpoints have only the best
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current: Option<SavedCurrent>,
}

/// A walk's current state at a checkpoint (SavedWalk::current).
#[derive(Serialize, Deserialize)]
pub struct SavedCurrent {
    /// in the checkpoint's units
    pub cost: usize,
    pub state: SavedState,
}

/// A tree node the moves change: its new contents.
#[derive(Serialize, Deserialize)]
pub enum SavedNode {
    Block {
        stmts: Vec<Id>,
        comma: bool,
    },
    Choice {
        options: Vec<Id>,
        hidden: bool,
    },
    Binary {
        op: String,
        left: Id,
        right: Id,
    },
    /// a declaration, printed or not
    Decl {
        gone: bool,
    },
}

/// A state as its difference from the search's start.
#[derive(Serialize, Deserialize)]
pub struct SavedState {
    /// the start's tree size: a checkpoint of another tree is refused
    pub nodes: usize,
    pub changed: Vec<(Id, SavedNode)>,
    pub decls: Vec<Id>,
    pub cond_parens: bool,
    pub module_rank: Vec<usize>,
    pub local_groups: Vec<Vec<(usize, usize)>>,
    pub fields: Vec<usize>,
    pub field_set: usize,
    pub js_names: Vec<usize>,
    pub alias: usize,
    pub page_choices: Vec<Vec<usize>>,
    pub released_names: Vec<String>,
    pub released_js: Vec<bool>,
    /// the one-letter names' permutation (SearchState::letters; empty: none)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub letters: Vec<u8>,
    /// the names given one by one (SearchState::given; empty: the rankings')
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub names: Vec<u32>,
}

/// The nodes the moves change in place: the statement runs, choices, operands, commas and term
/// groups.
fn movable_nodes(s: &SearchState) -> Vec<Id> {
    let mut v = s.part_nodes();
    v.extend(s.a.terms.iter().flatten());
    v.sort();
    v.dedup();
    v
}

/// `s` (a state of the search from `start`) as its difference from `start`.
pub fn save_state(start: &SearchState, s: &SearchState) -> Result<SavedState> {
    let mut changed = Vec::new();
    for n in movable_nodes(start) {
        let (a, b) = (start.module.node(n), s.module.node(n));
        if format!("{a:?}") == format!("{b:?}") {
            continue;
        }
        let saved = match b {
            Node::Block { stmts, comma } => SavedNode::Block { stmts: stmts.clone(), comma: *comma },
            Node::Choice { options, hidden } => SavedNode::Choice { options: options.clone(), hidden: *hidden },
            Node::Binary { op, left, right } => SavedNode::Binary { op: op.to_string(), left: *left, right: *right },
            Node::VarDecl { gone, .. } => SavedNode::Decl { gone: *gone },
            other => return Err(format!("checkpoint: node {n} changed to a kind it can't save: {other:?}")),
        };
        changed.push((n, saved));
    }
    let mut released_names: Vec<String> = s.released_names.iter().cloned().collect();
    released_names.sort();
    Ok(SavedState {
        nodes: start.module.nodes.len(),
        changed,
        decls: s.module.decls.clone(),
        cond_parens: s.module.cond_parens,
        module_rank: s.module_rank.clone(),
        local_groups: s.local_groups.to_vec(),
        fields: s.fields.clone(),
        field_set: s.field_set,
        js_names: s.js_names.clone(),
        alias: s.alias,
        page_choices: s.page_choices.to_vec(),
        released_names,
        released_js: s.released_js.to_vec(),
        letters: s.letters.clone(),
        names: if s.given { s.names.clone() } else { Vec::new() },
    })
}

/// The state `saved` describes, from `start`. The caller checks its cost.
pub fn load_state(start: &SearchState, saved: &SavedState) -> Result<SearchState> {
    let mut s = start.clone();
    let shape = |what: &str| format!("checkpoint: its {what} doesn't fit this search (another project, other settings or another version)");
    if saved.nodes != s.module.nodes.len() {
        return Err(shape("tree"));
    }
    let movable = movable_nodes(start);
    for (n, node) in &saved.changed {
        if !movable.contains(n) {
            return Err(shape("tree"));
        }
        if let SavedNode::Decl { gone } = node {
            s.module.set_gone(*n, *gone);
            continue;
        }
        let new = match (s.module.node(*n), node) {
            (Node::Block { .. }, SavedNode::Block { stmts, comma }) => Node::Block { stmts: stmts.clone(), comma: *comma },
            (Node::Choice { .. }, SavedNode::Choice { options, hidden }) => Node::Choice { options: options.clone(), hidden: *hidden },
            (Node::Binary { .. }, SavedNode::Binary { op, left, right }) => Node::Binary { op: intern_dyn(op), left: *left, right: *right },
            _ => return Err(shape("tree")),
        };
        *s.module.node_mut(*n) = new;
    }
    let same_len = saved.decls.len() == s.module.decls.len()
        && saved.module_rank.len() == s.module_rank.len()
        && saved.fields.len() == s.fields.len()
        && saved.js_names.len() == s.js_names.len()
        && saved.page_choices.len() == s.page_choices.len()
        && saved.released_js.len() == s.released_js.len()
        && saved.alias < s.alias_choices
        && (saved.names.is_empty() || saved.names.len() == s.names.len())
        && (saved.letters.is_empty() || {
            let n = crate::search::names::single_names(crate::glsl::program::names_for(&s.module)).len();
            let mut sorted = saved.letters.clone();
            sorted.sort_unstable();
            sorted.iter().enumerate().all(|(k, &l)| l as usize == k) && sorted.len() == n
        });
    if !same_len {
        return Err(shape("choices"));
    }
    s.module.decls = saved.decls.clone();
    s.module.cond_parens = saved.cond_parens;
    s.module_rank = saved.module_rank.clone();
    s.local_groups = std::sync::Arc::new(saved.local_groups.clone());
    s.fields = saved.fields.clone();
    s.js_names = saved.js_names.clone();
    s.alias = saved.alias;
    s.page_choices = std::sync::Arc::new(saved.page_choices.clone());
    s.released_names = std::sync::Arc::new(saved.released_names.iter().cloned().collect());
    s.released_js = std::sync::Arc::new(saved.released_js.clone());
    s.letters = saved.letters.clone();
    if !saved.names.is_empty() {
        (s.names, s.given) = (saved.names.clone(), true);
    }
    if s.field_set != saved.field_set {
        s.field_set = saved.field_set;
        s.apply_field_set();
    }
    s.page_key = None;
    Ok(s)
}

pub fn write(path: &Path, c: &Checkpoint) -> Result<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
    }
    let text = serde_json::to_string(c).map_err(|e| format!("{}: {e}", path.display()))?;
    std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))
}

pub fn read(path: &Path) -> Result<Checkpoint> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{}: not a checkpoint ({e})", path.display()))
}
