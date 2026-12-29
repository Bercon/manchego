//! The search state: the minified program and the choices the size search may change, all valid
//! by construction:
//!   * names: a ranking of the module symbols (the i-th takes the first short name its programs
//!     don't use yet; functions are overloaded by parameter types), a ranking of each function's
//!     locals and of the struct field names; entry points keep their names
//!   * the order of module declarations within a part (declare before use)
//!   * the order inside runs of pairwise independent simple statements
//!   * the active alternative of each Choice
//!   * print choices: int constructor arguments (hidden Choices), comma bodies, swizzle letters
//!   * operand order of commutative operators (only in the polish)
//!
//! The analysis (symbols, dependencies, runs, ...) is fixed and shared (Arc); a state is the
//! module plus the rankings. A candidate starts as a copy of its parent, so what most moves leave
//! alone (the tree, the groups, the shaders' print) is shared until one changes it. The random moves
//! are in mutate.rs, the polish's wide ones in pairs.rs.

use crate::glsl::ast::{Id, Lang, Module, Node, Section};
use crate::glsl::parse::Result;
use crate::glsl::program::part_count;
use crate::glsl::resolve::binding_partition;
use crate::js::ScriptNames;
use crate::search::choices::FIELD_SETS;
use crate::search::edits::set_any_name;
use crate::search::names::{AS_WRITTEN, Fixed};
use crate::search::odds::Odds;
use crate::search::printed::Printed;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

pub use crate::search::analysis::Analysis;
pub use crate::search::moves::{MoveKind, PairKind, PolishLetters, SiteLang};
#[cfg(test)]
pub(crate) use crate::search::{choices::swappable_binaries, edits::flip_operands};

/// A page group in the search: an annotation group (`site` Page) or a group the build found in
/// the script (js_sites), moved with that move kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PageGroup {
    pub kind: crate::annotations::GroupKind,
    pub members: usize,
    pub site: MoveKind,
}

/// A part of the state that two states of one search may differ in (the tests'
/// SearchState::differences).
#[cfg(test)]
#[derive(Clone, Debug)]
pub enum Part {
    Node(Id),
    Terms(usize),
    Page(usize),
    Decls,
    CondParens,
    ModuleNames,
    LocalNames,
    Fields,
    FieldSet,
    JsNames,
    Alias,
    Released,
    Letters,
}

/// A name keep_short_names keeps that the search may release (short_name_release): a shader
/// source name (its module symbols, locals and fields so written) or a script variable.
#[derive(Clone, Debug, PartialEq)]
pub enum SoftName {
    Shader(String),
    Js(usize),
}

#[derive(Clone, Debug)]
pub struct SearchState {
    pub a: Arc<Analysis>,
    /// the tree. Its names are those written last (write_names, restore_names), mostly the source's:
    /// the search prints without them
    pub module: Module,
    /// the names of the last page costed, or of the last apply_names: per hole (Analysis::holes)
    /// the place among the short names, or AS_WRITTEN
    pub names: Vec<u32>,
    /// the names are the search's own (given.rs), no longer what the rankings give
    pub given: bool,
    /// the names the author fixed, as assign_names needs them
    pub fixed: Option<Arc<Fixed>>,
    /// the shaders' print, as of the last page costed (print_shaders)
    pub printed: Option<Arc<Printed>>,
    pub module_rank: Vec<usize>,
    /// the local names: groups of (function, local symbol), in rank order; each group takes the
    /// first short name free in all its functions. Groups of one local each, kept in each
    /// function's order, rank each function's locals on its own (ungroup_locals)
    pub local_groups: Arc<Vec<Vec<(usize, usize)>>>,
    /// a permutation of the field groups
    pub fields: Vec<usize>,
    pub field_set: usize,
    /// the script's variables (none: the script keeps its names) and each one's place among
    /// js::js_short_names()
    pub script: Option<Arc<ScriptNames>>,
    pub js_names: Vec<usize>,
    /// per script variable, its clone partners, strongest first (clones::js_partners; with
    /// clone_names): the script's local name moves give a variable a partner's letter
    pub js_partners: Arc<Vec<Vec<usize>>>,
    /// which of the page cost's alias choices the page uses, of `alias_choices`
    pub alias: usize,
    pub alias_choices: usize,
    /// the page's annotation groups (kind, member count) and per group its members' order (an
    /// alternative prints the first)
    pub page_groups: Arc<Vec<PageGroup>>,
    pub page_choices: Arc<crate::annotations::Choices>,
    /// per language (SiteLang) and move kind: whether the search and the polish may make it
    /// there (manchego.yaml "opt.skip_moves")
    on: [[bool; MoveKind::COUNT]; 2],
    /// false: names stay as written (the "rename" pass skipped)
    pub rename: bool,
    /// names one letter long as written keep it (manchego.yaml "opt.keep_short_names"): the
    /// author's picks; only the longer names are searched
    pub keep_short: bool,
    /// names the author picked (manchego.yaml "source.names" or `/*@NAME x*/`): source name -> name, for
    /// every module-scope name, local and field written so
    pub pinned: Arc<HashMap<String, String>>,
    /// names never renamed (`/*@keep*/` on a name longer than the short names)
    pub kept_names: Arc<HashSet<String>>,
    /// with keep_short: the share of the moves that release a kept one-letter name to the
    /// search, or give a released one back its letter (manchego.yaml "opt.short_name_release"; 0:
    /// they stay kept)
    pub release: f64,
    /// the names such a move picks from (init_soft)
    pub soft: Arc<Vec<SoftName>>,
    /// the shader source names released, and per script variable whether it is
    pub released_names: Arc<HashSet<String>>,
    pub released_js: Arc<Vec<bool>>,
    /// the locals' names may be grouped across functions (manchego.yaml "opt.group_local_names"):
    /// the search splits and merges groups; else only two locals of a function trade names
    pub group_locals: bool,
    /// the share of the local name moves that split a group or move a local to another group;
    /// the rest trade two groups' names (manchego.yaml "opt.local_group_moves"; 0.5 with
    /// group_locals, 0 without). Low: the groups found at the start (by source name, by clones)
    /// are favoured, and only now and then broken up
    pub group_moves: f64,
    /// the key of the page this state was last costed as (PageCost), None before
    pub page_key: Option<crate::search::PageKey>,
    /// the early stop's first-pass estimate (bits) and the cost of the page this state was last
    /// costed as (PageCost, search.early_stop); None when not known
    pub stop_estimate: Option<(f64, usize)>,
    /// the page this state was last costed as with its coding (coded::CodedCost), which the pages of the
    /// states made from it are coded from
    pub coded: Option<Arc<crate::recode::Coded>>,
    /// the page this state was last costed as with its size as a ZIP .cmd's (PageCost::order)
    pub packed: Option<Arc<crate::ppmd::Packed>>,
    /// the shaders' one-letter names permuted (opt.letter_moves): the k-th one-letter short name
    /// prints as the `letters[k]`-th (single_names); empty: as listed
    pub letters: Vec<u8>,
    /// the weight of the letter moves in the search, and whether the polish makes them (0: off;
    /// manchego.yaml "opt.letter_moves")
    pub letter_moves: f64,
    /// the letter swaps a polish of this state tries (experimental.mid_polish_letters)
    pub polish_letters: PolishLetters,
    /// the shares of the random moves that are one of the polish's single changes, and one of its
    /// wide moves (search::coded; 0 in the walks at Brotli's cost)
    pub polish_moves: (f64, f64),
    /// the odds the walks at the final coding draw the moves by that are no renames
    pub odds: Option<Arc<Odds>>,
}

impl SearchState {
    /// search: analyse the statement runs and operands (the random search's moves); print_choices:
    /// add the print choices to the tree.
    pub fn new(mut module: Module, search: bool, print_choices: bool) -> Result<SearchState> {
        let (a, module_rank) = Analysis::new(&mut module, search, print_choices)?;
        let mut state = SearchState {
            names: vec![AS_WRITTEN; a.holes.entry],
            given: false,
            module,
            fixed: None,
            printed: None,
            module_rank,
            local_groups: Arc::new(a.name_groups.clone()),
            fields: (0..a.field_groups.len()).collect(),
            field_set: 0,
            script: None,
            js_names: Vec::new(),
            js_partners: Arc::new(Vec::new()),
            alias: 0,
            alias_choices: 1,
            page_groups: Arc::new(Vec::new()),
            page_choices: Arc::default(),
            on: [[true; MoveKind::COUNT]; 2],
            rename: true,
            keep_short: false,
            pinned: Arc::new(HashMap::new()),
            kept_names: Arc::new(HashSet::new()),
            release: 0.0,
            soft: Arc::new(Vec::new()),
            released_names: Arc::new(HashSet::new()),
            released_js: Arc::new(Vec::new()),
            group_locals: false,
            group_moves: 0.0,
            page_key: None,
            coded: None,
            packed: None,
            polish_moves: (0.0, 0.0),
            odds: None,
            stop_estimate: None,
            letters: Vec::new(),
            letter_moves: 0.0,
            polish_letters: PolishLetters::All,
            a: Arc::new(a),
        };
        state.apply_field_set();
        Ok(state)
    }

    /// The script's part of the search: its variables (named as the script names them) and how
    /// many alias choices the page cost has.
    pub fn with_script(mut self, script: Option<Arc<ScriptNames>>, alias_choices: usize) -> SearchState {
        self.js_names = script.as_ref().map_or(Vec::new(), |s| s.initial());
        self.script = script;
        self.alias_choices = alias_choices.max(1);
        self.alias = 0;
        self
    }

    /// Whether the search and the polish may make moves of this kind, in some language.
    pub fn enabled(&self, kind: MoveKind) -> bool {
        self.on[0][kind as usize] || self.on[1][kind as usize]
    }

    /// Whether moves of this kind are made in the shaders.
    pub fn shader_on(&self, kind: MoveKind) -> bool {
        self.on[SiteLang::Shader as usize][kind as usize]
    }

    /// Whether moves of this kind are made in the script.
    pub fn js_on(&self, kind: MoveKind) -> bool {
        self.on[SiteLang::Js as usize][kind as usize]
    }

    /// Whether page group g may change: an annotation group with `page` on, a found one with its
    /// kind on in the script.
    pub fn group_on(&self, g: usize) -> bool {
        let pg = self.page_groups[g];
        pg.members > 1 && if pg.site == MoveKind::Page { self.enabled(MoveKind::Page) } else { self.js_on(pg.site) }
    }

    fn set_off(&mut self, lang: Option<SiteLang>, kind: MoveKind) {
        for l in [SiteLang::Shader, SiteLang::Js] {
            if lang.is_none_or(|x| x == l) {
                self.on[l as usize][kind as usize] = false;
            }
        }
    }

    /// Turn move kinds off ("search_off" keys, `kind` or `glsl.kind` / `wgsl.kind` / `js.kind`)
    /// and, with rename false, keep every name as written. What a kind's print choice changed goes
    /// back to the source's (swizzle letters, comma bodies).
    pub fn configure(&mut self, off: &[String], rename: bool) -> Result<()> {
        let wgsl = self.module.lang == Lang::Wgsl;
        for key in off {
            let (lang, kind) = MoveKind::from_off_key(key)?;
            let l = match lang {
                None => None,
                Some("js") => Some(SiteLang::Js),
                Some(l) => {
                    if (l == "wgsl") != wgsl {
                        return Err(format!("opt.skip_moves: '{key}': the shaders are {}", if wgsl { "WGSL" } else { "GLSL" }));
                    }
                    Some(SiteLang::Shader)
                }
            };
            self.set_off(l, kind);
        }
        self.rename = rename;
        if !rename {
            for k in [MoveKind::ModuleNames, MoveKind::LocalNames, MoveKind::Fields, MoveKind::Letters] {
                self.set_off(Some(SiteLang::Shader), k);
            }
            self.restore_names();
        }
        if !self.shader_on(MoveKind::FieldSet) {
            let a = self.a.clone();
            for ((mbr, _), text) in a.swizzles.iter().zip(&a.swizzle_text) {
                set_any_name(&mut self.module, *mbr, text);
            }
        }
        if !self.shader_on(MoveKind::Commas) {
            for &b in &self.a.comma_blocks.clone() {
                if let Node::Block { comma, .. } = self.module.node_mut(b) {
                    *comma = false;
                }
            }
        }
        Ok(())
    }

    /// The page's annotation groups, in source order.
    pub fn with_annotations(mut self, annotations: &crate::annotations::Annotations) -> SearchState {
        self.page_groups = Arc::new(
            annotations
                .groups
                .iter()
                .map(|g| PageGroup {
                    kind: g.kind,
                    members: g.options(),
                    site: if g.found { MoveKind::of_site(g.auto.as_ref().unwrap().kind) } else { MoveKind::Page },
                })
                .collect(),
        );
        self.page_choices = Arc::new(annotations.identity());
        self
    }

    /// The tree nodes the moves change in place (a block's statements and comma flag, a choice's
    /// options, a binary's operands), each a part on its own.
    pub(crate) fn part_nodes(&self) -> Vec<Id> {
        let a = &self.a;
        let mut v: Vec<Id> = a.stmt_runs.iter().map(|r| r.0).chain(a.forced.iter().map(|f| f.0)).collect();
        v.extend(a.comma_blocks.iter().chain(&a.choices).chain(&a.operands));
        v.extend(a.links.iter().flat_map(|l| l.uses.iter().map(|u| u.choice).chain([l.decl])));
        v.sort();
        v.dedup();
        v
    }

    /// The parts `other` (a state of the same search) differs in.
    #[cfg(test)]
    pub fn differences(&self, other: &SearchState) -> Vec<Part> {
        let node = |s: &SearchState, n: Id| format!("{:?}", s.module.node(n));
        let mut d: Vec<Part> = self.part_nodes().into_iter().filter(|&n| node(self, n) != node(other, n)).map(Part::Node).collect();
        for (k, g) in self.a.terms.iter().enumerate() {
            if g.iter().any(|&n| node(self, n) != node(other, n)) {
                d.push(Part::Terms(k));
            }
        }
        for (g, (x, y)) in self.page_choices.iter().zip(&*other.page_choices).enumerate() {
            if x != y {
                d.push(Part::Page(g));
            }
        }
        let parts = [
            (Part::Decls, self.module.decls != other.module.decls),
            (Part::CondParens, self.module.cond_parens != other.module.cond_parens),
            (Part::ModuleNames, self.module_rank != other.module_rank),
            (Part::LocalNames, self.local_groups != other.local_groups),
            (Part::Fields, self.fields != other.fields),
            (Part::FieldSet, self.field_set != other.field_set),
            (Part::JsNames, self.js_names != other.js_names),
            (Part::Alias, self.alias != other.alias),
            (Part::Released, self.released_names != other.released_names || self.released_js != other.released_js),
            (Part::Letters, self.letters != other.letters),
        ];
        d.extend(parts.into_iter().filter(|p| p.1).map(|p| p.0));
        d
    }

    /// Each function's locals on their own.
    pub fn ungroup_locals(&mut self) {
        let order = self.a.local_order.clone();
        self.set_local_ranks(&order);
    }

    /// Ungrouped locals, each function's in this order.
    fn set_local_ranks(&mut self, ranks: &[Vec<usize>]) {
        let depth = ranks.iter().map(|r| r.len()).max().unwrap_or(0);
        self.local_groups =
            Arc::new((0..depth).flat_map(|i| ranks.iter().enumerate().filter_map(move |(f, r)| r.get(i).map(|&k| vec![(f, k)]))).collect());
    }

    /// (a name as the script writes it, its current one): Analysis::uniform_original
    pub fn uniforms(&self) -> Vec<(String, String)> {
        let names = self.hole_names();
        self.a.uniform_holes.iter().zip(&self.a.uniform_original).map(|(&k, orig)| (orig.clone(), names[k].to_string())).collect()
    }

    pub fn restore_names(&mut self) {
        for (n, name) in &self.a.original {
            set_any_name(&mut self.module, *n, name);
        }
        if !self.given {
            self.names.fill(AS_WRITTEN);
        }
    }

    fn programs(&self) -> Vec<Vec<Id>> {
        let m = &self.module;
        if m.decls.iter().all(|&d| m.section(d).is_none()) {
            return vec![m.decls.clone()];
        }
        (1..part_count(m))
            .map(|k| Section(k as u8))
            .filter(|&p| m.decls.iter().any(|&d| m.section(d) == Some(p)))
            .map(|p| m.decls.iter().copied().filter(|&d| matches!(m.section(d), Some(s) if s.is_common() || s == p)).collect())
            .collect()
    }

    fn partition(&self) -> Result<Vec<std::collections::BTreeSet<Vec<Id>>>> {
        self.programs().iter().map(|decls| binding_partition(&self.module, decls)).collect()
    }

    /// With the current names, every reference resolves to the same declaration as with the
    /// original names, and the declaration order keeps declare-before-use.
    pub fn verify(&mut self) -> Result<()> {
        self.restore_names();
        let before = self.partition()?;
        self.apply_names();
        if self.partition()? != before {
            return Err("GLSL names of the search state change which declaration a name refers to".into());
        }
        if !self.order_ok(0, self.module.decls.len()) {
            return Err("GLSL declaration order of the search state uses a name before its declaration".into());
        }
        if !self.links_hold(self.a.locals.iter().map(|l| &l.nodes[..])) {
            return Err("the search state uses a local that isn't declared (search::inlines)".into());
        }
        Ok(())
    }

    /// The names keep_short_names keeps and short_name_release may release: the shaders'
    /// one-letter source names (not the pinned ones) and the script's fixed variables. Call once
    /// the script is set (with_script).
    pub fn init_soft(&mut self) {
        let mut soft: Vec<SoftName> = Vec::new();
        if self.keep_short {
            let a = &self.a;
            let mut names: Vec<&str> = a
                .module_syms
                .iter()
                .chain(&a.locals)
                .map(|s| s.name.as_str())
                .chain(a.original.iter().map(|(_, s)| s.as_str()))
                .filter(|n| n.chars().count() == 1 && !self.pinned.contains_key(*n))
                .collect();
            names.sort();
            names.dedup();
            soft.extend(names.into_iter().map(|n| SoftName::Shader(n.to_string())));
        }
        if !self.shader_on(MoveKind::Release) {
            soft.clear();
        }
        let n_js = self.js_names.len();
        if let (Some(script), true) = (&self.script, self.js_on(MoveKind::Release)) {
            soft.extend((0..n_js).filter(|&v| script.fixed[v]).map(SoftName::Js));
        }
        self.soft = Arc::new(soft);
        self.released_names = Arc::new(HashSet::new());
        self.released_js = Arc::new(vec![false; n_js]);
    }

    /// Whether script variable v keeps its name as written (keep_short_names, not released).
    pub(crate) fn js_fixed(&self, v: usize) -> bool {
        self.script.as_ref().is_some_and(|s| s.fixed[v]) && !self.released_js.get(v).copied().unwrap_or(false)
    }

    pub(super) fn order_ok(&self, lo: usize, hi: usize) -> bool {
        let decls = &self.module.decls;
        let mut seen: HashSet<Id> = decls[..lo].iter().copied().collect();
        for &d in &decls[lo..hi] {
            if !self.a.deps[&d].iter().all(|x| seen.contains(x)) {
                return false;
            }
            seen.insert(d);
        }
        true
    }

    pub fn apply_field_set(&mut self) {
        if !self.shader_on(MoveKind::FieldSet) {
            return;
        }
        let letters = FIELD_SETS[self.field_set].as_bytes();
        let a = self.a.clone();
        for (mbr, idx) in &a.swizzles {
            let new: String = idx.iter().map(|&k| letters[k as usize] as char).collect();
            if let Node::Member { name, .. } = self.module.node_mut(*mbr) {
                *name = new;
            }
        }
    }
}
