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
//! module plus the rankings, cheap enough to clone per candidate.

use crate::glsl::ast::{Id, Lang, Literal, Module, Node, Section};
use crate::glsl::dec::Dec;
use crate::glsl::effects::{qual_last, walk, Effects};
use crate::glsl::parse::{Result, BUILTIN_VARIABLES};
use crate::glsl::print::{comma_allowed, format_literal};
use crate::glsl::program::{names_for, part_count};
use crate::glsl::resolve::{binding_partition, is_entry, param_types, Resolver, Sym, Symbol};
use crate::glsl::types::{swizzle_indices, type_of, vec_size, ScopedTypes, TypeEnv};
use crate::js::ScriptNames;
use crate::rng::Rng;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

pub const FIELD_SETS: [&str; 3] = ["xyzw", "rgba", "stpq"];

/// How many of FIELD_SETS a language has: WGSL has no stpq.
fn field_set_count(lang: Lang) -> usize {
    match lang {
        Lang::Glsl => 3,
        Lang::Wgsl => 2,
    }
}

/// GLSL ES 1.00 (`^^`: logical xor)
const COMMUTATIVE: &[&str] = &["+", "*", "==", "!=", "&&", "||", "^^"];
/// GLSL ES 3.00 also has the bitwise operators
const COMMUTATIVE_ES3: &[&str] = &["+", "*", "==", "!=", "&&", "||", "^^", "&", "|", "^"];
/// WGSL: the bitwise operators, no `^^`
const COMMUTATIVE_WGSL: &[&str] = &["+", "*", "==", "!=", "&&", "||", "&", "|", "^"];

fn flipped(op: &'static str) -> &'static str {
    match op {
        "<" => ">",
        ">" => "<",
        "<=" => ">=",
        ">=" => "<=",
        o => o,
    }
}

/// The kinds of moves the search makes, in the order mutate weighs them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MoveKind {
    Decls,
    ModuleNames,
    LocalNames,
    Fields,
    Statements,
    Choices,
    Operands,
    Commas,
    FieldSet,
    JsNames,
    Alias,
    Page,
    Keys,
    Release,
    /// two of the shaders' one-letter names trade letters everywhere (opt.letter_moves)
    Letters,
}

/// The polish's wide moves (SearchState::pair_moves): the rankings and orders it swaps pairs
/// of, and its relocations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PairKind {
    ModuleRank,
    LocalGroups,
    Fields,
    /// a statement run (Analysis::stmt_runs)
    Stmt(usize),
    Decls,
    Js,
    /// relocations (the polish undoes them by restoring the state): a decl moves from place i
    /// to place j, the ones between shift
    DeclMove,
    /// the k-th member of local group g (i = g * 64 + k) joins group j, or a group of its own
    /// right after g (j = usize::MAX)
    LocalMove,
    /// script variable i takes name j (an index into js::js_short_names()) where its scopes allow
    JsRename,
}

/// Where a move kind's sites are: the shaders (GLSL or WGSL, one tree) or the script.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SiteLang {
    Shader,
    Js,
}

/// A page group in the search: an annotation group (`site` Page) or a group the build found in
/// the script (js_sites), moved with that move kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PageGroup {
    pub kind: crate::annotations::GroupKind,
    pub members: usize,
    pub site: MoveKind,
}

impl MoveKind {
    /// The move kind of a group the build found in the script.
    pub fn of_site(k: crate::annotations::SiteKind) -> MoveKind {
        use crate::annotations::SiteKind as S;
        match k {
            S::Statements => MoveKind::Statements,
            S::Decls => MoveKind::Decls,
            S::Operands => MoveKind::Operands,
            S::Commas => MoveKind::Commas,
            S::Choices => MoveKind::Choices,
            S::Keys => MoveKind::Keys,
        }
    }

    pub const COUNT: usize = 15;
    pub const ALL: [MoveKind; MoveKind::COUNT] = [
        MoveKind::Decls,
        MoveKind::ModuleNames,
        MoveKind::LocalNames,
        MoveKind::Fields,
        MoveKind::Statements,
        MoveKind::Choices,
        MoveKind::Operands,
        MoveKind::Commas,
        MoveKind::FieldSet,
        MoveKind::JsNames,
        MoveKind::Alias,
        MoveKind::Page,
        MoveKind::Keys,
        MoveKind::Release,
        MoveKind::Letters,
    ];

    /// The name in the move statistics.
    pub fn name(self) -> &'static str {
        [
            "decls", "module names", "local names", "fields", "statements", "choices", "operands", "commas", "field set", "js names", "alias key",
            "page groups", "object keys", "short names", "letters",
        ][self as usize]
    }

    /// The manchego.yaml "opt.skip_moves" key.
    pub fn key(self) -> &'static str {
        [
            "decls", "module_names", "local_names", "fields", "statements", "choices", "operands", "commas", "swizzles", "js_names", "aliases", "page", "keys",
            "short_names", "letters",
        ][self as usize]
    }

    pub fn from_key(key: &str) -> Result<MoveKind> {
        MoveKind::ALL.into_iter().find(|k| k.key() == key).ok_or_else(|| {
            let keys: Vec<&str> = MoveKind::ALL.iter().map(|k| k.key()).collect();
            format!("opt.skip_moves: '{key}' is none of {}", keys.join(", "))
        })
    }

    /// An "opt.skip_moves" entry: `kind` (every language) or `glsl.kind`, `wgsl.kind`, `js.kind`
    /// (that language only, which must have such moves). The language as written.
    pub fn from_off_key(key: &str) -> Result<(Option<&str>, MoveKind)> {
        let Some((lang, kind)) = key.split_once('.') else { return Ok((None, MoveKind::from_key(key)?)) };
        let k = MoveKind::from_key(kind).map_err(|e| e.replace(&format!("'{kind}'"), &format!("'{key}'")))?;
        let l = match lang {
            "glsl" | "wgsl" => SiteLang::Shader,
            "js" => SiteLang::Js,
            _ => return Err(format!("opt.skip_moves: '{key}': the language is glsl, wgsl or js")),
        };
        if !k.in_lang(l, lang == "wgsl") {
            return Err(format!("opt.skip_moves: '{key}': {lang} has no {} moves", k.key()));
        }
        Ok((Some(lang), k))
    }

    /// Whether the language has moves of this kind (wgsl: the shaders are WGSL).
    pub fn in_lang(self, lang: SiteLang, wgsl: bool) -> bool {
        use MoveKind::*;
        match lang {
            SiteLang::Shader => match self {
                Decls | ModuleNames | LocalNames | Fields | Statements | Choices | Operands | FieldSet | Release | Letters => true,
                Commas => !wgsl,
                JsNames | Alias | Page | Keys => false,
            },
            SiteLang::Js => matches!(self, Decls | LocalNames | Statements | Choices | Operands | Commas | Keys | JsNames | Release),
        }
    }

    /// The default weight of the kind in mutate.
    fn weight(self) -> f64 {
        // operands: 0 (the random search did worse with them); the polish flips them
        // release: none here; its share of the moves is SearchState::release (pick_kind)
        // letters: SearchState::letter_moves (pick_kind)
        [0.15, 0.35, 0.25, 0.05, 0.2, 0.1, 0.0, 0.03, 0.01, 0.25, 0.02, 0.15, 0.1, 0.0, 0.0][self as usize]
    }
}

/// The fixed part of a search state.
#[derive(Debug)]
pub struct Analysis {
    pub module_syms: Vec<Symbol>,
    pub locals: Vec<Symbol>,
    pub section: Vec<Option<Section>>,
    /// per module symbol: its interned parameter types if it is a function
    pub signature: Vec<Option<usize>>,
    pub entries: HashSet<String>,
    /// per function (resolver order): the non-entry module symbols it references
    pub func_refs: Vec<Vec<usize>>,
    pub field_groups: Vec<Vec<Id>>,
    pub kept_fields: HashSet<String>,
    pub deps: HashMap<Id, Vec<Id>>,
    pub choices: Vec<Id>,
    pub stmt_runs: Vec<(Id, usize, usize)>,
    /// the shaders' annotated `#reorder` groups: (block, its members' statements); the members stay
    /// contiguous and trade places whole
    pub forced: Vec<(Id, Vec<Vec<Id>>)>,
    /// WGSL statements with a condition: the optional parentheses (Module::cond_parens) are a
    /// choice
    pub has_conds: bool,
    /// the shaders' annotated `#reorder` groups of terms (Module::term_groups, still whole)
    pub terms: Vec<Vec<Id>>,
    pub operands: Vec<Id>,
    /// calls of min, max, dot and distance whose two arguments may trade places (opt.rewrites'
    /// arg_flips): drawn and polished as choices
    pub arg_flips: Vec<Id>,
    /// opt.rewrites' halves: each `x*.5` / `x/2.` choice and its option as written
    pub halves: Vec<(Id, Id)>,
    pub comma_blocks: Vec<Id>,
    pub swizzles: Vec<(Id, Vec<u8>)>,
    /// each swizzle as written
    pub swizzle_text: Vec<String>,
    /// the module symbols the script names as `$name` (Module::script_names), in its order
    pub script_syms: Vec<usize>,
    /// the module symbols renamed in the script (its `$name`s, then GLSL's uniforms), and each
    /// one's original as the script writes it (`$name` or the uniform's name)
    pub uniform_syms: Vec<usize>,
    pub uniform_original: Vec<String>,
    pub original: Vec<(Id, String)>,
    pub labels: Vec<(Id, String)>,
    pub overload: bool,
    /// how many of FIELD_SETS the swizzles may use
    pub field_sets: usize,
    /// per function (resolver order): its locals ranked by use
    pub local_order: Vec<Vec<usize>>,
    /// the locals grouped by source name (the k-th of a name in each function, by use), ranked by
    /// use: the search's start
    pub name_groups: Vec<Vec<(usize, usize)>>,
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
    pub module: Module,
    pub module_rank: Vec<usize>,
    /// the local names: groups of (function, local symbol), in rank order; each group takes the
    /// first short name free in all its functions. Groups of one local each, kept in each
    /// function's order, rank each function's locals on its own (ungroup_locals)
    pub local_groups: Vec<Vec<(usize, usize)>>,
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
    pub page_choices: crate::annotations::Choices,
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
    /// the shaders' one-letter names permuted (opt.letter_moves): the k-th one-letter short name
    /// prints as the letters[k]-th (single_names); empty: as listed
    pub letters: Vec<u8>,
    /// the weight of the letter moves in the search, and whether the polish makes them (0: off;
    /// manchego.yaml "opt.letter_moves")
    pub letter_moves: f64,
    /// the consistent start's further group moves (manchego.yaml "opt.start_rules"): statement
    /// runs with the most repeated statements first (polish::sort_runs rules 4 and 5), and every
    /// shader's declarations in one order (polish::sort_decls)
    pub shared_first: bool,
    pub decl_order: bool,
    /// experimental.fixed_model_passes (S2): the Zopfli cost model the walk last fitted, which
    /// costs this state's page (PageCost); None: the encoder's own passes
    pub zopfli_model: Option<Arc<crate::compress::ZopfliModel>>,
}

fn is_swizzle_name(s: &str, lang: Lang) -> bool {
    (1..=4).contains(&s.len()) && FIELD_SETS[..field_set_count(lang)].iter().any(|set| s.chars().all(|c| set.contains(c)))
}

/// The (block, start, end) runs of a block's consecutive simple statements are made of these.
fn child_blocks(m: &Module, s: Id) -> Vec<Id> {
    match m.node(s) {
        Node::Block { .. } => vec![s],
        Node::If { then, other, .. } => {
            let mut v = vec![*then];
            if let Some(o) = other {
                v.extend(child_blocks(m, *o));
            }
            v
        }
        Node::For { body, .. } | Node::While { body, .. } | Node::DoWhile { body, .. } | Node::Switch { body, .. } => vec![*body],
        Node::Loop { body, continuing } => std::iter::once(*body).chain(*continuing).collect(),
        _ => vec![],
    }
}

impl SearchState {
    /// search: analyse the statement runs and operands (the random search's moves); print_choices:
    /// add the print choices to the tree.
    pub fn new(mut module: Module, search: bool, print_choices: bool) -> Result<SearchState> {
        let wgsl = module.lang == Lang::Wgsl;
        let forced = take_marks(&mut module);
        // before the other print choices: a rewritten expression is copied as written
        let halves = if print_choices && search && module.halves { add_halves(&mut module) } else { vec![] };
        let (comma_blocks, swizzles) = if print_choices { add_print_choices(&mut module) } else { (vec![], vec![]) };
        let swizzle_text: Vec<String> = swizzles.iter().map(|(mbr, _)| any_name(&module, *mbr).to_string()).collect();
        for (mbr, idx) in &swizzles {
            let new: String = idx.iter().map(|&k| FIELD_SETS[0].as_bytes()[k as usize] as char).collect();
            if let Node::Member { name, .. } = module.node_mut(*mbr) {
                *name = new;
            }
        }
        let decls = module.decls.clone();
        let r = Resolver::new(&module, &decls)?;
        let m = &module;
        // the names the script uses: its `$name`s (named first, in apply_names, so they get one
        // letter each), then GLSL's uniforms (`` `name` `` in the script)
        let mut script_syms: Vec<usize> = Vec::new();
        for n in &m.script_names {
            let k = r.module_syms.iter().position(|s| s.name == *n).ok_or(format!("the script's ${n} is not a module-scope shader name"))?;
            script_syms.push(k);
        }
        let mut uniform_original: Vec<String> = script_syms.iter().map(|&k| format!("${}", r.module_syms[k].name)).collect();
        let mut uniform_syms = script_syms.clone();
        if !wgsl {
            for k in (0..r.module_syms.len()).filter(|&k| matches!(m.node(r.module_syms[k].decl()), Node::VarDecl { kind: "uniform", .. })) {
                uniform_syms.push(k);
                uniform_original.push(r.module_syms[k].name.clone());
            }
        }

        let mut module_rank: Vec<usize> = (0..r.module_syms.len())
            .filter(|&k| !is_entry(&r.module_syms[k].name) && !script_syms.contains(&k))
            .collect();
        module_rank.sort_by_key(|&k| std::cmp::Reverse(r.module_syms[k].nodes.len()));
        let mut entries: HashSet<String> =
            r.module_syms.iter().filter(|s| is_entry(&s.name)).map(|s| s.name.clone()).collect();
        entries.insert("main".to_string());
        let section = r.module_syms.iter().map(|s| m.section(s.decl())).collect();
        let mut sig_ids: HashMap<Vec<String>, usize> = HashMap::new();
        let signature = r
            .module_syms
            .iter()
            .map(|s| {
                matches!(m.node(s.decl()), Node::Function { .. }).then(|| {
                    let sig = param_types(m, s.decl());
                    let n = sig_ids.len();
                    *sig_ids.entry(sig).or_insert(n)
                })
            })
            .collect();

        // the script may replace a substituted letter with a `$name` (INCENDIUM's buffers): a function that
        // uses one keeps its locals off every `$name`'s name
        let functions: Vec<Id> = m.decls.iter().copied().filter(|&d| matches!(m.node(d), Node::Function { .. })).collect();
        let uses_substituted = |f: Id| {
            !m.substituted_letters.is_empty()
                && walk(m, f).into_iter().any(|n| matches!(m.node(n), Node::Ident { name } if name.len() == 1 && m.substituted_letters.contains(name.as_str())))
        };
        let mut local_ranks: Vec<Vec<usize>> = Vec::new();
        let mut func_refs = Vec::new();
        for (fk, (locals, used)) in r.functions.iter().enumerate() {
            let mut used = used.clone();
            if uses_substituted(functions[fk]) {
                used.extend(script_syms.iter().copied());
            }
            let mut rank = locals.clone();
            rank.sort_by_key(|&k| std::cmp::Reverse(r.locals[k].nodes.len()));
            local_ranks.push(rank);
            let mut refs: Vec<usize> = used.iter().copied().filter(|&k| !is_entry(&r.module_syms[k].name)).collect();
            refs.sort_unstable();
            func_refs.push(refs);
        }
        // the hand-written way: a role keeps its name in every function (`g` for the invocation
        // id in every shader), which compresses far better than names ranked per function
        let mut group_of: HashMap<(String, usize), usize> = HashMap::new();
        let mut local_groups: Vec<Vec<(usize, usize)>> = Vec::new();
        for (f, rank) in local_ranks.iter().enumerate() {
            let mut seen: HashMap<&str, usize> = HashMap::new();
            for &k in rank {
                let name = r.locals[k].name.as_str();
                let nth = seen.entry(name).or_insert(0);
                let key = (name.to_string(), *nth);
                *nth += 1;
                let g = *group_of.entry(key).or_insert_with(|| {
                    local_groups.push(Vec::new());
                    local_groups.len() - 1
                });
                local_groups[g].push((f, k));
            }
        }
        let group_uses = |g: &Vec<(usize, usize)>| g.iter().map(|&(_, k)| r.locals[k].nodes.len()).sum::<usize>();
        local_groups.sort_by_key(|g| std::cmp::Reverse(group_uses(g)));

        // struct fields by name, ranked by use; swizzle-like names stay
        let mut field_names: Vec<String> = Vec::new();
        let mut field_nodes: HashMap<String, Vec<Id>> = HashMap::new();
        for &d in &m.decls {
            if let Node::Struct { members, .. } = m.node(d) {
                for &mbr in members {
                    let name = m.name(mbr).unwrap().to_string();
                    if !field_nodes.contains_key(&name) {
                        field_names.push(name.clone());
                    }
                    field_nodes.entry(name).or_default().push(mbr);
                }
            }
        }
        let kept_fields: HashSet<String> = field_names.iter().filter(|f| is_swizzle_name(f, m.lang)).cloned().collect();
        for &e in &r.members {
            if let Node::Member { name, .. } = m.node(e)
                && let Some(v) = field_nodes.get_mut(name) {
                    v.push(e);
                }
        }
        let mut field_groups: Vec<Vec<Id>> =
            field_names.iter().filter(|f| !kept_fields.contains(*f)).map(|f| field_nodes[f].clone()).collect();
        field_groups.sort_by_key(|g| std::cmp::Reverse(g.len()));

        let name_of = |id: Id| any_name(m, id).to_string();
        let mut original: Vec<(Id, String)> = Vec::new();
        for &k in script_syms.iter().chain(&module_rank) {
            original.extend(r.module_syms[k].nodes.iter().map(|&n| (n, name_of(n))));
        }
        for rank in &local_ranks {
            for &k in rank {
                original.extend(r.locals[k].nodes.iter().map(|&n| (n, name_of(n))));
            }
        }
        for g in &field_groups {
            original.extend(g.iter().map(|&n| (n, name_of(n))));
        }
        let labels = m
            .decls
            .iter()
            .filter(|&&d| matches!(m.node(d), Node::Function { .. } | Node::Struct { .. }))
            .map(|&d| (d, name_of(d)))
            .collect();

        // declaration order: the declarations each one references
        let mut node_decl: HashMap<Id, Id> = HashMap::new();
        for s in &r.module_syms {
            for &n in &s.nodes {
                node_decl.insert(n, s.decl());
            }
        }
        let mut deps = HashMap::new();
        for &d in &m.decls {
            let mut refs: Vec<Id> = Vec::new();
            // WGSL: any module-scope order is valid
            if !wgsl && !matches!(m.node(d), Node::Precision { .. }) {
                for n in walk(m, d) {
                    if let Some(&x) = node_decl.get(&n)
                        && x != d && !refs.contains(&x) {
                            refs.push(x);
                        }
                }
            }
            deps.insert(d, refs);
        }

        let choices = m.decls.iter().flat_map(|&d| walk(m, d)).filter(|&n| matches!(m.node(n), Node::Choice { .. })).collect();
        let mut stmt_runs = if search { independent_runs(m, &r) } else { vec![] };
        // a forced group's members move: a run inside its span would lose its place
        stmt_runs.retain(|&(b, lo, hi)| {
            !forced.iter().any(|(fb, members)| {
                let Node::Block { stmts, .. } = m.node(*fb) else { return false };
                let span_lo = stmts.iter().position(|s| members[0].contains(s)).unwrap();
                let span_hi = span_lo + members.iter().map(|x| x.len()).sum::<usize>();
                *fb == b && lo < span_hi && span_lo < hi
            })
        });
        let forced = if search { forced } else { vec![] };
        let terms = if search { whole_term_groups(m) } else { vec![] };
        let operands = if search { swappable_binaries(m) } else { vec![] };
        // a flip would break a term chain
        let operands: Vec<Id> = operands.into_iter().filter(|n| !terms.iter().any(|g| g.contains(n))).collect();
        let arg_flips = if search && m.arg_flips { flippable_calls(m) } else { vec![] };

        let a = Analysis {
            module_syms: r.module_syms.clone(),
            locals: r.locals.clone(),
            section,
            signature,
            entries,
            func_refs,
            field_groups,
            kept_fields,
            deps,
            choices,
            stmt_runs,
            forced,
            has_conds: wgsl
                && search
                && m.decls.iter().flat_map(|&d| walk(m, d)).any(|n| matches!(m.node(n), Node::If { .. } | Node::While { .. } | Node::Switch { .. })),
            terms,
            operands,
            arg_flips,
            halves,
            comma_blocks,
            swizzles,
            swizzle_text,
            script_syms,
            uniform_syms,
            uniform_original,
            original,
            labels,
            overload: !wgsl,
            field_sets: field_set_count(module.lang),
            local_order: local_ranks,
            name_groups: local_groups.clone(),
        };
        let n_fields = a.field_groups.len();
        drop(r);
        let mut state = SearchState {
            a: Arc::new(a),
            module,
            module_rank,
            local_groups,
            fields: (0..n_fields).collect(),
            field_set: 0,
            script: None,
            js_names: Vec::new(),
            js_partners: Arc::new(Vec::new()),
            alias: 0,
            alias_choices: 1,
            page_groups: Arc::new(Vec::new()),
            page_choices: Vec::new(),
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
            letters: Vec::new(),
            letter_moves: 0.0,
            shared_first: false,
            decl_order: false,
            zopfli_model: None,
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
                .map(|g| PageGroup { kind: g.kind, members: g.options(), site: if g.found { MoveKind::of_site(g.auto.as_ref().unwrap().kind) } else { MoveKind::Page } })
                .collect(),
        );
        self.page_choices = annotations.identity();
        self
    }

    /// The tree nodes the moves change in place (a block's statements and comma flag, a choice's
    /// options, a binary's operands), each a part on its own.
    pub(crate) fn part_nodes(&self) -> Vec<Id> {
        let a = &self.a;
        let mut v: Vec<Id> = a.stmt_runs.iter().map(|r| r.0).chain(a.forced.iter().map(|f| f.0)).collect();
        v.extend(a.comma_blocks.iter().chain(&a.choices).chain(&a.operands).chain(&a.arg_flips));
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
        for (g, (x, y)) in self.page_choices.iter().zip(&other.page_choices).enumerate() {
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

    /// The linked groups for `randomize`: one per top-level declaration (sorted by id, so the
    /// numbering doesn't follow the declaration order), then one per page group. The parts
    /// inside one function (its statement runs, choices, term groups, operands, commas) go
    /// together.
    pub fn linked_groups(&self) -> usize {
        self.module.decls.len() + self.page_groups.len()
    }

    /// Sets every part of the chosen linked groups (`chosen[k]`, see `linked_groups`) to a
    /// random value of its own: statement runs and reorder groups shuffled, a random option of
    /// each choice, operands and commas flipped at random. Only the enabled move kinds; the
    /// names and the declaration order stay. The parts changed.
    pub fn randomize(&mut self, rand: &mut Rng, chosen: &[bool]) -> usize {
        let a = self.a.clone();
        let mut decls = self.module.decls.clone();
        decls.sort();
        let mut group: HashMap<Id, usize> = HashMap::new();
        for (k, &d) in decls.iter().enumerate() {
            for n in walk(&self.module, d) {
                group.insert(n, k);
            }
        }
        let pick = |n: Id| group.get(&n).is_some_and(|&k| chosen.get(k).copied().unwrap_or(false));
        let mut changed = 0;
        if self.shader_on(MoveKind::Statements) {
            for &(block, lo, hi) in &a.stmt_runs {
                if pick(block) {
                    let Node::Block { stmts, .. } = self.module.node_mut(block) else { unreachable!() };
                    for i in (lo + 1..hi).rev() {
                        stmts.swap(i, lo + rand.below(i - lo + 1));
                    }
                    changed += 1;
                }
            }
            for (block, members) in &a.forced {
                if pick(*block) && members.len() > 1 {
                    for _ in 0..2 * members.len() {
                        let (i, j) = rand.pair(0, members.len());
                        swap_members(&mut self.module, *block, members, i, j);
                    }
                    changed += 1;
                }
            }
            for g in &a.terms {
                if pick(g[0]) && g.len() > 1 {
                    for _ in 0..2 * g.len() {
                        let (i, j) = rand.pair(0, g.len());
                        swap_terms(&mut self.module, g[i], g[j]);
                    }
                    changed += 1;
                }
            }
        }
        if self.shader_on(MoveKind::Choices) {
            for &c in &a.choices {
                if pick(c) {
                    let n = match self.module.node(c) {
                        Node::Choice { options, .. } => options.len(),
                        _ => unreachable!(),
                    };
                    swap_choice(&mut self.module, c, rand.below(n));
                    changed += 1;
                }
            }
            for &c in &a.arg_flips {
                if pick(c) && rand.below(2) == 1 {
                    flip_args(&mut self.module, c);
                    changed += 1;
                }
            }
        }
        if self.shader_on(MoveKind::Operands) {
            for &e in &a.operands {
                if pick(e) && rand.below(2) == 1 {
                    flip_operands(&mut self.module, e);
                    changed += 1;
                }
            }
        }
        if self.shader_on(MoveKind::Commas) {
            for &b in &a.comma_blocks {
                if pick(b) && rand.below(2) == 1 {
                    toggle_comma(&mut self.module, b);
                    changed += 1;
                }
            }
        }
        let groups = self.page_groups.clone();
        for (g, pg) in groups.iter().enumerate() {
            if !self.group_on(g) || !chosen.get(decls.len() + g).copied().unwrap_or(false) {
                continue;
            }
            let n = pg.members;
            match pg.kind {
                crate::annotations::GroupKind::Alternative => self.swap_page(g, 0, rand.below(n)),
                crate::annotations::GroupKind::Reorder => {
                    for i in (1..n).rev() {
                        self.swap_page(g, i, rand.below(i + 1));
                    }
                }
            }
            changed += 1;
        }
        changed
    }

    /// Swap members i and j of page group g (an alternative: i = 0 picks member j).
    pub fn swap_page(&mut self, g: usize, i: usize, j: usize) {
        self.page_choices[g].swap(i, j);
    }

    /// A random change to page group g: another member first (an alternative), or two members
    /// trading places or one moved to another's place (swap).
    fn move_group(&mut self, g: usize, rand: &mut Rng) {
        let pg = self.page_groups[g];
        let n = pg.members;
        if n < 2 {
            return;
        }
        match pg.kind {
            crate::annotations::GroupKind::Alternative => self.swap_page(g, 0, rand.range(1, n)),
            crate::annotations::GroupKind::Reorder => swap(&mut self.page_choices[g], rand, 0, None),
        }
    }

    /// The page groups whose moves are of this kind and may change.
    fn groups_of(&self, kind: MoveKind) -> Vec<usize> {
        (0..self.page_groups.len()).filter(|&g| self.page_groups[g].site == kind && self.group_on(g)).collect()
    }

    /// How many places in the shaders moves of this kind may change (0 with the kind off there).
    fn shader_sites(&self, kind: MoveKind) -> usize {
        if !self.shader_on(kind) {
            return 0;
        }
        let a = &self.a;
        match kind {
            MoveKind::Decls | MoveKind::ModuleNames | MoveKind::LocalNames => 1,
            MoveKind::Fields => usize::from(a.field_groups.len() > 1),
            MoveKind::Statements => a.stmt_runs.len() + a.forced.len() + a.terms.len(),
            MoveKind::Choices => a.choices.len() + a.arg_flips.len() + usize::from(a.has_conds),
            MoveKind::Operands => a.operands.len(),
            MoveKind::Commas => a.comma_blocks.len(),
            MoveKind::FieldSet => usize::from(!a.swizzles.is_empty()),
            _ => 0,
        }
    }

    // ---- names

    pub fn apply_names(&mut self) {
        if !self.rename {
            return;
        }
        let names = names_for(&self.module);
        // the letter permutation (opt.letter_moves): the search's ranks and the fixed names work on
        // the names as listed (virtual), printed through it (physical)
        let singles = if self.letters.is_empty() { Vec::new() } else { single_names(names) };
        let letters = self.letters.clone();
        let phys = |n: usize| -> usize {
            match singles.iter().position(|&x| x == n) {
                Some(k) if k < letters.len() => singles[letters[k] as usize],
                _ => n,
            }
        };
        let virt = |p: usize| -> usize {
            match singles.iter().position(|&x| x == p) {
                Some(k) => letters.iter().position(|&l| l as usize == k).map_or(p, |j| singles[j]),
                None => p,
            }
        };
        let name_of = |n: usize| -> &'static str { &names[phys(n)] };
        let a = &*self.a;
        let script_first: &[usize] = &a.script_syms;
        // per program: names taken by non-functions; function name -> signatures
        let programs = a.section.iter().flatten().map(|s| s.0 as usize).max().unwrap_or(1).max(1);
        let mut used: Vec<Vec<bool>> = vec![vec![false; 1024]; programs];
        let mut overloads: Vec<HashMap<usize, Vec<usize>>> = vec![HashMap::new(); programs];
        let all: Vec<usize> = (0..programs).collect();
        let mut assigned = vec![usize::MAX; a.module_syms.len()];
        let taken = |v: &Vec<bool>, n: usize| n < v.len() && v[n];
        // the author's one-letter names first
        let (pinned, keep_short, released) = (self.pinned.clone(), self.keep_short, self.released_names.clone());
        let fixing = keep_short || !pinned.is_empty();
        let short = |name: &str| -> Option<usize> {
            match pinned.get(name) {
                Some(to) => names.iter().position(|x| x == to).map(virt),
                None => (keep_short && name.len() == 1 && !released.contains(name)).then(|| names.iter().position(|x| x == name)).flatten().map(virt),
            }
        };
        let progs_of = |sym: usize| -> Vec<usize> {
            match a.section[sym] {
                Some(s) if !s.is_common() => vec![s.program()],
                _ => all.clone(),
            }
        };
        if fixing {
            for &sym in script_first.iter().chain(&self.module_rank) {
                let Some(n) = short(&a.module_syms[sym].name) else { continue };
                let progs = progs_of(sym);
                if progs.iter().all(|&p| !taken(&used[p], n) && !overloads[p].contains_key(&n)) {
                    for &p in &progs {
                        if n >= used[p].len() {
                            used[p].resize(n + 1, false);
                        }
                        used[p][n] = true;
                    }
                    assigned[sym] = n;
                }
            }
        }
        // fixed names (pinned, keep_short): the longer module names avoid the letters the fixed locals keep
        let reserved: HashSet<usize> =
            if fixing { a.locals.iter().filter_map(|s| short(&s.name)).collect() } else { HashSet::new() };
        let kept_names = self.kept_names.clone();
        for &sym in script_first.iter().chain(&self.module_rank) {
            if assigned[sym] != usize::MAX || kept_names.contains(&a.module_syms[sym].name) {
                continue;
            }
            let one;
            let progs: &[usize] = match a.section[sym] {
                Some(s) if !s.is_common() => {
                    one = [s.program()];
                    &one
                }
                _ => &all,
            };
            let sig = a.signature[sym].filter(|_| a.overload);
            let n = match sig {
                Some(sig) => {
                    let n = (0..)
                        .find(|&n| {
                            !reserved.contains(&n)
                                && progs.iter().all(|&p| !taken(&used[p], n) && !overloads[p].get(&n).is_some_and(|s| s.contains(&sig)))
                        })
                        .unwrap();
                    for &p in progs {
                        overloads[p].entry(n).or_default().push(sig);
                    }
                    n
                }
                None => {
                    let n = (0..)
                        .find(|&n| !reserved.contains(&n) && progs.iter().all(|&p| !taken(&used[p], n) && !overloads[p].contains_key(&n)))
                        .unwrap();
                    for &p in progs {
                        if n >= used[p].len() {
                            used[p].resize(n + 1, false);
                        }
                        used[p][n] = true;
                    }
                    n
                }
            };
            assigned[sym] = n;
        }
        // per function: the short names its module references and its named locals hold
        let mut taken: Vec<Vec<bool>> = a
            .func_refs
            .iter()
            .map(|refs| {
                let mut v = vec![false; 64];
                // (a kept name holds no short name)
                for &s in refs.iter().filter(|&&s| assigned[s] != usize::MAX) {
                    let n = assigned[s];
                    if n >= v.len() {
                        v.resize(n + 1, false);
                    }
                    v[n] = true;
                }
                v
            })
            .collect();
        let free = |v: &Vec<bool>, n: usize| n >= v.len() || !v[n];
        // keep_short: the groups whose locals are all one letter as written, and free, keep it
        let mut kept: Vec<Option<usize>> = vec![None; self.local_groups.len()];
        if fixing {
            // only the module names a function uses stand in the way: locals written with the same
            // name in one function (sibling loops' `i`) were valid as written
            let refs_only = taken.clone();
            let mut fixed_by: Vec<HashMap<usize, &str>> = vec![HashMap::new(); taken.len()];
            for (k, group) in self.local_groups.iter().enumerate() {
                let Some(&(_, first)) = group.first() else { continue };
                let source = a.locals[first].name.as_str();
                let Some(n) = short(source) else { continue };
                if group.iter().all(|&(f, sym)| {
                    let own = a.locals[sym].name.as_str();
                    let theirs = fixed_by[f].get(&n);
                    free(&refs_only[f], n)
                        && own == source
                        && theirs.is_none_or(|s| *s == source)
                }) {
                    for &(f, _) in group {
                        fixed_by[f].insert(n, source);
                    }
                    for &(f, _) in group {
                        if n >= taken[f].len() {
                            taken[f].resize(n + 1, false);
                        }
                        taken[f][n] = true;
                    }
                    kept[k] = Some(n);
                }
            }
        }
        for (k, group) in self.local_groups.iter().enumerate() {
            if kept_names.contains(&a.locals[group[0].1].name) {
                continue;
            }
            let n = match kept[k] {
                Some(n) => n,
                None => (0..).find(|&n| group.iter().all(|&(f, _)| free(&taken[f], n))).unwrap(),
            };
            for &(f, sym) in group {
                if n >= taken[f].len() {
                    taken[f].resize(n + 1, false);
                }
                taken[f][n] = true;
                for &node in &a.locals[sym].nodes {
                    self.module.set_name(node, name_of(n));
                }
            }
        }
        for (sym, &n) in assigned.iter().enumerate() {
            if n != usize::MAX {
                for &node in &a.module_syms[sym].nodes {
                    self.module.set_name(node, name_of(n));
                }
            }
        }
        let mut n = 0;
        // keep_short: the one-letter fields as written keep them, the others go around them
        let mut kept_short: HashSet<&str> = HashSet::new();
        let mut keep_field = vec![false; a.field_groups.len()];
        if fixing {
            let original: HashMap<Id, &str> = a.original.iter().map(|(id, s)| (*id, s.as_str())).collect();
            for (g, nodes) in a.field_groups.iter().enumerate() {
                if let Some(k) = nodes.first().and_then(|x| original.get(x)).and_then(|s| short(s)) {
                    keep_field[g] = true;
                    kept_short.insert(name_of(k));
                    for &node in nodes {
                        set_any_name(&mut self.module, node, name_of(k));
                    }
                }
            }
        }
        let original: HashMap<Id, &str> = a.original.iter().map(|(id, s)| (*id, s.as_str())).collect();
        for &g in &self.fields {
            if keep_field[g] || a.field_groups[g].first().and_then(|x| original.get(x)).is_some_and(|s| kept_names.contains(*s)) {
                continue;
            }
            while a.kept_fields.contains(name_of(n)) || kept_short.contains(name_of(n)) {
                n += 1;
            }
            for &node in &a.field_groups[g] {
                set_any_name(&mut self.module, node, name_of(n));
            }
            n += 1;
        }
    }

    /// A copy with every name the search gives printed `_` (the kept names as written): the
    /// page opt.name_alphabet's frequency counts the letters of.
    pub fn without_names(&self) -> SearchState {
        let mut s = self.clone();
        for (n, name) in &self.a.original {
            if !self.kept_names.contains(name) {
                set_any_name(&mut s.module, *n, "_");
            }
        }
        s
    }

    /// Each function's locals on their own.
    pub fn ungroup_locals(&mut self) {
        let order = self.a.local_order.clone();
        self.set_local_ranks(&order);
    }

    /// Ungrouped locals, each function's in this order.
    pub fn set_local_ranks(&mut self, ranks: &[Vec<usize>]) {
        let depth = ranks.iter().map(|r| r.len()).max().unwrap_or(0);
        self.local_groups = (0..depth).flat_map(|i| ranks.iter().enumerate().filter_map(move |(f, r)| r.get(i).map(|&k| vec![(f, k)]))).collect();
    }

    /// A move of the local names: two groups trade ranks, or a local leaves its group for a new
    /// one or joins a group that has no local of its function.
    fn move_locals(&mut self, rand: &mut Rng) {
        let groups = &mut self.local_groups;
        if groups.len() < 2 {
            return;
        }
        // (0.5 draws as before local_group_moves existed, so seeds give the same searches)
        let kind = if self.group_moves <= 0.0 {
            0
        } else if self.group_moves == 0.5 {
            rand.below(4)
        } else if rand.f64() < self.group_moves {
            2 + rand.below(2)
        } else {
            0
        };
        match kind {
            // two groups with a function in common: a swap of names somewhere
            0 | 1 => {
                let i = rand.below(groups.len());
                let funcs: Vec<usize> = groups[i].iter().map(|m| m.0).collect();
                let near: Vec<usize> =
                    (0..groups.len()).filter(|&j| j != i && groups[j].iter().any(|m| funcs.contains(&m.0))).collect();
                if near.is_empty() {
                    return;
                }
                groups.swap(i, near[rand.below(near.len())]);
            }
            2 => {
                let from = rand.below(groups.len());
                if groups[from].len() < 2 {
                    return;
                }
                let k = rand.below(groups[from].len());
                let member = groups[from].remove(k);
                let at = rand.below(groups.len() + 1);
                groups.insert(at, vec![member]);
            }
            _ => {
                let from = rand.below(groups.len());
                let k = rand.below(groups[from].len());
                let (f, sym) = groups[from][k];
                let to = rand.below(groups.len());
                if to == from || groups[to].iter().any(|&(g, _)| g == f) {
                    return;
                }
                groups[to].push((f, sym));
                groups[from].remove(k);
                if groups[from].is_empty() {
                    groups.remove(from);
                }
            }
        }
    }

    /// (original uniform name, current name)
    pub fn uniforms(&self) -> Vec<(String, String)> {
        self.a
            .uniform_syms
            .iter()
            .zip(&self.a.uniform_original)
            .map(|(&k, orig)| (orig.clone(), self.module.name(self.a.module_syms[k].decl()).unwrap().to_string()))
            .collect()
    }

    pub fn restore_names(&mut self) {
        for (n, name) in &self.a.original {
            set_any_name(&mut self.module, *n, name);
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
        Ok(())
    }

    // ---- mutations


    /// Whether the state has anything for moves of this kind to change.
    fn has_moves(&self, kind: MoveKind) -> bool {
        match kind {
            MoveKind::JsNames => self.js_on(kind) && self.js_names.len() > 1,
            MoveKind::LocalNames => self.shader_sites(kind) > 0 || self.js_local_moves(),
            MoveKind::Alias => self.alias_choices > 1,
            MoveKind::Release => self.release > 0.0 && !self.soft.is_empty(),
            MoveKind::Letters => self.letter_moves > 0.0 && self.rename && self.shader_on(kind),
            _ => self.shader_sites(kind) > 0 || !self.groups_of(kind).is_empty(),
        }
    }

    /// A random move, each kind by its weight; the kind made.
    pub fn mutate(&mut self, rand: &mut Rng) -> MoveKind {
        match self.pick_kind(rand) {
            Some(k) => {
                self.apply_move(k, rand);
                k
            }
            None => MoveKind::Decls,
        }
    }

    /// The kind of the next random move (mutate's draw), None when no kind has moves.
    pub fn pick_kind(&self, rand: &mut Rng) -> Option<MoveKind> {
        let mut options: Vec<(f64, MoveKind)> = MoveKind::ALL
            .into_iter()
            .filter(|&k| k != MoveKind::Release)
            .map(|k| (if k == MoveKind::Letters { self.letter_moves } else { k.weight() }, k))
            .filter(|&(w, k)| self.enabled(k) && self.has_moves(k) && !(k == MoveKind::Operands && w == 0.0))
            .collect();
        if self.enabled(MoveKind::Release) && self.has_moves(MoveKind::Release) && self.release < 1.0 {
            // its share of all the moves
            let others: f64 = options.iter().map(|o| o.0).sum();
            options.push((others * self.release / (1.0 - self.release), MoveKind::Release));
        }
        if options.is_empty() {
            return None;
        }
        let mut x = rand.f64() * options.iter().map(|o| o.0).sum::<f64>();
        let mut pick = options.last().unwrap().1;
        for &(wt, k) in &options {
            x -= wt;
            if x <= 0.0 {
                pick = k;
                break;
            }
        }
        Some(pick)
    }

    /// A random move of this kind.
    pub fn apply_move(&mut self, pick: MoveKind, rand: &mut Rng) {
        // a place in the shaders or a group of the script (its own kind), each place as likely
        if !matches!(pick, MoveKind::JsNames | MoveKind::Alias | MoveKind::Release | MoveKind::Letters) {
            let groups = self.groups_of(pick);
            if !groups.is_empty() {
                let n = self.shader_sites(pick);
                let k = rand.below(n + groups.len());
                if k >= n {
                    self.move_group(groups[k - n], rand);
                    return;
                }
            }
        }
        let a = self.a.clone();
        match pick {
            MoveKind::Decls => self.swap_decls(rand),
            MoveKind::ModuleNames => swap(&mut self.module_rank, rand, 0, None),
            MoveKind::LocalNames => {
                // the shaders' groups or the script's variables, each language as likely
                let shader = self.shader_sites(pick) > 0;
                if self.js_local_moves() && (!shader || rand.below(2) == 0) {
                    self.js_local_move(rand);
                } else {
                    self.move_locals(rand);
                }
            }
            MoveKind::Fields => swap(&mut self.fields, rand, 0, None),
            MoveKind::Statements => {
                let k = rand.below(a.stmt_runs.len() + a.forced.len() + a.terms.len());
                if k >= a.stmt_runs.len() + a.forced.len() {
                    let g = &a.terms[k - a.stmt_runs.len() - a.forced.len()];
                    let (i, j) = rand.pair(0, g.len());
                    swap_terms(&mut self.module, g[i], g[j]);
                } else if k < a.stmt_runs.len() {
                    let (block, lo, hi) = a.stmt_runs[k];
                    let Node::Block { stmts, .. } = self.module.node_mut(block) else { unreachable!() };
                    swap(stmts, rand, lo, Some(hi));
                } else {
                    let (block, members) = &a.forced[k - a.stmt_runs.len()];
                    let (i, j) = rand.pair(0, members.len());
                    swap_members(&mut self.module, *block, members, i, j);
                }
            }
            MoveKind::Choices if a.has_conds && rand.below(a.choices.len() + a.arg_flips.len() + 1) == 0 => {
                self.module.cond_parens = !self.module.cond_parens
            }
            MoveKind::Choices => {
                let k = rand.below(a.choices.len() + a.arg_flips.len());
                if k >= a.choices.len() {
                    flip_args(&mut self.module, a.arg_flips[k - a.choices.len()]);
                    return;
                }
                let c = a.choices[k];
                let n = match self.module.node(c) {
                    Node::Choice { options, .. } => options.len(),
                    _ => unreachable!(),
                };
                let k = rand.range(1, n);
                swap_choice(&mut self.module, c, k);
            }
            MoveKind::Operands => flip_operands(&mut self.module, a.operands[rand.below(a.operands.len())]),
            MoveKind::Commas => toggle_comma(&mut self.module, a.comma_blocks[rand.below(a.comma_blocks.len())]),
            MoveKind::FieldSet => {
                let n = a.field_sets;
                self.field_set = (self.field_set + rand.range(1, n)) % n;
                self.apply_field_set();
            }
            MoveKind::JsNames => self.swap_js_names(rand),
            MoveKind::Alias => self.alias = (self.alias + rand.range(1, self.alias_choices)) % self.alias_choices,
            MoveKind::Page | MoveKind::Keys => {}
            MoveKind::Release => self.toggle_release(rand),
            MoveKind::Letters => {
                let moves = self.letter_swaps();
                if !moves.is_empty() {
                    let (p, q) = moves[rand.below(moves.len())];
                    self.swap_letters(p, q);
                }
            }
        }
    }

    /// The letter moves (opt.letter_moves) of this state: (p, q), the p-th and q-th one-letter names
    /// (single_names) trading letters in every scope, p one the shaders print now; with q unused that
    /// renames every name with p's letter (Pakettic's rename). The letters a fixed name keeps
    /// (source.names, keep_short_names) stay out.
    pub(crate) fn letter_swaps(&self) -> Vec<(usize, usize)> {
        let names = names_for(&self.module);
        let singles = single_names(names);
        let a = &self.a;
        let mut fixed: HashSet<&str> = self.pinned.values().map(|s| s.as_str()).collect();
        if self.keep_short {
            fixed.extend(a.module_syms.iter().chain(&a.locals).map(|s| s.name.as_str()).filter(|n| n.len() == 1 && !self.released_names.contains(*n)));
        }
        let mut used = vec![false; singles.len()];
        let printed = a.module_syms.iter().chain(&a.locals).filter_map(|s| s.nodes.first()).chain(a.field_groups.iter().filter_map(|g| g.first()));
        for &n in printed {
            let name = any_name(&self.module, n);
            if name.len() == 1
                && let Some(k) = singles.iter().position(|&x| names[x] == name)
            {
                used[k] = true;
            }
        }
        let free = |k: usize| !fixed.contains(names[singles[k]].as_str());
        let mut out = Vec::new();
        for p in (0..singles.len()).filter(|&p| used[p] && free(p)) {
            out.extend((0..singles.len()).filter(|&q| q != p && free(q) && !(used[q] && q < p)).map(|q| (p, q)));
        }
        out
    }

    /// The p-th and q-th one-letter names trade letters (letter_swaps).
    pub(crate) fn swap_letters(&mut self, p: usize, q: usize) {
        if self.letters.is_empty() {
            self.letters = (0..single_names(names_for(&self.module)).len() as u8).collect();
        }
        let (Some(u), Some(v)) = (self.letters.iter().position(|&l| l as usize == p), self.letters.iter().position(|&l| l as usize == q)) else { return };
        self.letters.swap(u, v);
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
    fn js_fixed(&self, v: usize) -> bool {
        self.script.as_ref().is_some_and(|s| s.fixed[v]) && !self.released_js.get(v).copied().unwrap_or(false)
    }

    /// A release move: a kept name joins the search, or a released one gets its letter back
    /// (a script variable only where its letter is free in its scopes).
    pub(crate) fn toggle_release(&mut self, rand: &mut Rng) {
        if self.soft.is_empty() {
            return;
        }
        match self.soft[rand.below(self.soft.len())].clone() {
            SoftName::Shader(name) => {
                let set = Arc::make_mut(&mut self.released_names);
                let released = !set.remove(&name);
                if released {
                    set.insert(name.clone());
                }
            }
            SoftName::Js(v) => {
                let Some(script) = self.script.clone() else { return };
                if !self.released_js[v] {
                    Arc::make_mut(&mut self.released_js)[v] = true;
                    return;
                }
                let Some(o) = crate::js::js_short_names().iter().position(|x| *x == script.names[v]) else { return };
                let mut got = self.js_names.clone();
                got[v] = usize::MAX;
                if self.js_names[v] == o || script.free(&got, v, o) {
                    self.js_names[v] = o;
                    Arc::make_mut(&mut self.released_js)[v] = false;
                }
            }
        }
    }

    /// Whether the script's variables have local name moves (js_local_move).
    fn js_local_moves(&self) -> bool {
        self.js_on(MoveKind::LocalNames) && self.script.is_some() && self.js_names.len() > 1
    }

    /// The script's counterpart of the shaders' local group moves: a variable takes the letter of
    /// another variable (they print alike: one group), of a clone partner (clones::js_partners),
    /// or of a shader name (the same letter in both languages), or a letter no variable has (it
    /// leaves its group); always where its scopes allow it.
    fn js_local_move(&mut self, rand: &mut Rng) {
        let Some(script) = self.script.clone() else { return };
        let all = crate::js::js_short_names();
        let n = self.js_names.len();
        let v = rand.below(n);
        if self.js_fixed(v) {
            return;
        }
        let to = match rand.below(4) {
            0 => {
                let used: HashSet<usize> = self.js_names.iter().copied().collect();
                let Some(t) = (0..all.len()).find(|&t| !used.contains(&t) && !script.reserved.contains(&all[t])) else { return };
                t
            }
            1 => self.js_names[rand.below(n)],
            2 => match self.js_partners.get(v).filter(|p| !p.is_empty()) {
                Some(p) => self.js_names[p[rand.below(p.len())]],
                None => self.js_names[rand.below(n)],
            },
            _ => {
                // a shader name as the last page costed printed it
                let syms = &self.a.module_syms;
                if syms.is_empty() {
                    return;
                }
                let s = &syms[rand.below(syms.len())];
                let Some(name) = self.module.name(s.decl()) else { return };
                let Some(t) = all.iter().position(|x| x == name) else { return };
                t
            }
        };
        if to == self.js_names[v] || script.reserved.contains(&all[to]) {
            return;
        }
        let mut got = self.js_names.clone();
        got[v] = usize::MAX;
        if script.free(&got, v, to) {
            self.js_names[v] = to;
        }
    }

    /// A move of the script's names: two names trade places everywhere (always safe), or two
    /// variables trade names where their scopes allow it.
    fn swap_js_names(&mut self, rand: &mut Rng) {
        let Some(script) = self.script.clone() else { return };
        let all = crate::js::js_short_names();
        if rand.below(2) == 0 {
            // a used name and any name up to a few past the used ones
            let used = &self.js_names;
            let a = used[rand.below(used.len())];
            let top = used.iter().max().unwrap() + 8;
            let b = rand.below(top.min(all.len()));
            if a == b || script.reserved.contains(&all[b]) {
                return;
            }
            // a fixed variable keeps its name
            if (0..self.js_names.len()).any(|v| self.js_fixed(v) && (self.js_names[v] == a || self.js_names[v] == b)) {
                return;
            }
            for n in &mut self.js_names {
                if *n == a {
                    *n = b;
                } else if *n == b {
                    *n = a;
                }
            }
        } else {
            let (s, t) = rand.pair(0, self.js_names.len());
            if self.js_fixed(s) || self.js_fixed(t) {
                return;
            }
            let (ns, nt) = (self.js_names[s], self.js_names[t]);
            let mut got = self.js_names.clone();
            got[s] = usize::MAX;
            got[t] = usize::MAX;
            if script.free(&got, s, nt) && script.free(&got, t, ns) {
                self.js_names.swap(s, t);
            }
        }
    }

    /// The polish's wide moves (polish::polish): every pair swap of the rankings and orders the
    /// random search swaps two places of at random, of the kinds on; and the relocations: every
    /// decl moved to another place, every script variable given another name, and (with group
    /// moves) every local moved to another group or to a group of its own. Some become invalid
    /// as other moves are made: swap_pair checks.
    pub(crate) fn pair_moves(&self) -> Vec<(PairKind, usize, usize)> {
        let pairs = |n: usize, lo: usize| -> Vec<(usize, usize)> { (lo..n).flat_map(|i| (i + 1..n).map(move |j| (i, j))).collect() };
        let mut out = Vec::new();
        if self.rename && self.shader_on(MoveKind::ModuleNames) {
            out.extend(pairs(self.module_rank.len(), 0).into_iter().map(|(i, j)| (PairKind::ModuleRank, i, j)));
        }
        if self.rename && self.shader_on(MoveKind::LocalNames) {
            let g = &self.local_groups;
            for (i, j) in pairs(g.len(), 0) {
                if g[i].iter().any(|a| g[j].iter().any(|b| a.0 == b.0)) {
                    out.push((PairKind::LocalGroups, i, j));
                }
            }
        }
        if self.rename && self.shader_on(MoveKind::Fields) && self.a.field_groups.len() > 1 {
            out.extend(pairs(self.fields.len(), 0).into_iter().map(|(i, j)| (PairKind::Fields, i, j)));
        }
        if self.shader_on(MoveKind::Statements) {
            for (k, &(_, lo, hi)) in self.a.stmt_runs.iter().enumerate() {
                out.extend(pairs(hi, lo).into_iter().map(|(i, j)| (PairKind::Stmt(k), i, j)));
            }
        }
        if self.shader_on(MoveKind::Decls) {
            let n = self.module.decls.len();
            out.extend(pairs(n, 0).into_iter().map(|(i, j)| (PairKind::Decls, i, j)));
        }
        if self.js_on(MoveKind::JsNames) && self.script.is_some() {
            out.extend(pairs(self.js_names.len(), 0).into_iter().map(|(i, j)| (PairKind::Js, i, j)));
        }
        // the relocations
        if self.shader_on(MoveKind::Decls) {
            let n = self.module.decls.len();
            for i in 0..n {
                for j in 0..n {
                    if i.abs_diff(j) > 1 {
                        out.push((PairKind::DeclMove, i, j));
                    }
                }
            }
        }
        if self.js_local_moves() {
            let all = crate::js::js_short_names();
            let top = (self.js_names.iter().max().unwrap() + 8).min(all.len());
            for (v, &cur) in self.js_names.iter().enumerate() {
                out.extend((0..top).filter(|&t| t != cur).map(|t| (PairKind::JsRename, v, t)));
            }
        }
        if self.rename && self.shader_on(MoveKind::LocalNames) && self.group_moves > 0.0 {
            let g = &self.local_groups;
            for (from, group) in g.iter().enumerate() {
                for (k, &(f, _)) in group.iter().enumerate().take(64) {
                    if group.len() > 1 {
                        out.push((PairKind::LocalMove, from * 64 + k, usize::MAX));
                    }
                    for (to, other) in g.iter().enumerate() {
                        if to != from && !other.iter().any(|m| m.0 == f) {
                            out.push((PairKind::LocalMove, from * 64 + k, to));
                        }
                    }
                }
            }
        }
        out
    }

    /// Make a wide move (pair_moves); false (and nothing changed) when it isn't valid now. The
    /// swaps are their own inverses, the relocations aren't.
    pub(crate) fn swap_pair(&mut self, kind: PairKind, i: usize, j: usize) -> bool {
        match kind {
            PairKind::ModuleRank => self.module_rank.swap(i, j),
            PairKind::LocalGroups => self.local_groups.swap(i, j),
            PairKind::Fields => self.fields.swap(i, j),
            PairKind::Stmt(k) => {
                let block = self.a.stmt_runs[k].0;
                let Node::Block { stmts, .. } = self.module.node_mut(block) else { unreachable!() };
                stmts.swap(i, j);
            }
            PairKind::Decls => {
                let decls = &self.module.decls;
                if matches!(self.module.node(decls[i]), Node::Precision { .. })
                    || matches!(self.module.node(decls[j]), Node::Precision { .. })
                    || self.module.section(decls[i]) != self.module.section(decls[j])
                {
                    return false;
                }
                self.module.decls.swap(i, j);
                if !self.order_ok(i, j + 1) {
                    self.module.decls.swap(i, j);
                    return false;
                }
            }
            PairKind::Js => {
                let Some(script) = self.script.clone() else { return false };
                if self.js_fixed(i) || self.js_fixed(j) {
                    return false;
                }
                let (ni, nj) = (self.js_names[i], self.js_names[j]);
                if ni == nj {
                    return false;
                }
                let mut got = self.js_names.clone();
                got[i] = usize::MAX;
                got[j] = usize::MAX;
                if !(script.free(&got, i, nj) && script.free(&got, j, ni)) {
                    return false;
                }
                self.js_names.swap(i, j);
            }
            PairKind::JsRename => {
                let Some(script) = self.script.clone() else { return false };
                let all = crate::js::js_short_names();
                if self.js_fixed(i) || self.js_names[i] == j || script.reserved.contains(&all[j]) {
                    return false;
                }
                let mut got = self.js_names.clone();
                got[i] = usize::MAX;
                if !script.free(&got, i, j) {
                    return false;
                }
                self.js_names[i] = j;
            }
            PairKind::DeclMove => {
                let d = self.module.decls.remove(i);
                self.module.decls.insert(j, d);
                if !self.order_ok(i.min(j), i.max(j) + 1) {
                    let d = self.module.decls.remove(j);
                    self.module.decls.insert(i, d);
                    return false;
                }
            }
            PairKind::LocalMove => {
                let (from, k) = (i / 64, i % 64);
                let groups = &mut self.local_groups;
                if from >= groups.len() || k >= groups[from].len() {
                    return false;
                }
                let member = groups[from][k];
                if j == usize::MAX {
                    if groups[from].len() < 2 {
                        return false;
                    }
                    groups[from].remove(k);
                    groups.insert(from + 1, vec![member]);
                } else {
                    if j >= groups.len() || groups[j].iter().any(|m| m.0 == member.0) {
                        return false;
                    }
                    groups[j].push(member);
                    groups[from].remove(k);
                    if groups[from].is_empty() {
                        groups.remove(from);
                    }
                }
            }
        }
        true
    }

    pub fn order_ok(&self, lo: usize, hi: usize) -> bool {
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

    fn swap_decls(&mut self, rand: &mut Rng) {
        let movable: Vec<usize> =
            (0..self.module.decls.len()).filter(|&k| !matches!(self.module.node(self.module.decls[k]), Node::Precision { .. })).collect();
        if movable.len() < 2 {
            return;
        }
        for _ in 0..20 {
            let (x, y) = rand.pair(0, movable.len());
            let (i, j) = (movable[x.min(y)], movable[x.max(y)]);
            let decls = &self.module.decls;
            if self.module.section(decls[i]) != self.module.section(decls[j]) {
                continue;
            }
            // a swap, or half the time a relocation either way
            let (from, to) = match rand.below(4) {
                0 => (i, j),
                1 => (j, i),
                _ => (usize::MAX, 0),
            };
            if from == usize::MAX {
                self.module.decls.swap(i, j);
            } else {
                relocate(&mut self.module.decls, from, to);
            }
            if self.order_ok(i, j + 1) {
                return;
            }
            if from == usize::MAX {
                self.module.decls.swap(i, j);
            } else {
                relocate(&mut self.module.decls, to, from);
            }
        }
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

/// The places of the one-letter names among the short names (they come first, or with
/// lower_first among the first few hundred).
pub fn single_names(names: &[String]) -> Vec<usize> {
    names.iter().take(2048).enumerate().filter(|(_, s)| s.len() == 1).map(|(k, _)| k).collect()
}

/// The name of a named node or a Member's field name.
pub fn any_name(m: &Module, node: Id) -> &str {
    match m.node(node) {
        Node::Member { name, .. } => name,
        _ => m.name(node).unwrap(),
    }
}

fn set_any_name(m: &mut Module, node: Id, new: &str) {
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
fn swap<T>(lst: &mut [T], rand: &mut Rng, lo: usize, hi: Option<usize>) {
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
fn relocate<T>(lst: &mut [T], i: usize, j: usize) {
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

/// a+b -> b+a, a<b -> b>a (its own inverse).
pub fn flip_operands(m: &mut Module, e: Id) {
    if let Node::Binary { op, left, right } = m.node_mut(e) {
        std::mem::swap(left, right);
        *op = flipped(op);
    }
}

/// f(a, b) -> f(b, a) (its own inverse).
pub fn flip_args(m: &mut Module, call: Id) {
    if let Node::Call { args, .. } = m.node_mut(call) {
        args.swap(0, 1);
    }
}

/// The builtins whose two arguments may trade places (opt.rewrites' arg_flips): the same value
/// either way, bit for bit (min and max but for NaN and the sign of a zero).
pub const FLIPPABLE: &[&str] = &["min", "max", "dot", "distance"];

/// A float literal that is a power of two from 2^-12 to 2^12, and its inverse.
fn power_of_two(m: &Module, e: Id) -> Option<Literal> {
    let Node::Literal(l) = m.node(e) else { return None };
    if !l.is_float || l.hex_text.is_some() {
        return None;
    }
    let v = l.value.to_f64();
    let k = v.log2();
    if !(v > 0.0 && k == k.round() && k.abs() <= 12.0) {
        return None;
    }
    // exact in decimal: 2^-k has k digits after the point
    let inv = Dec::parse(&format!("{}", 1.0 / v))?;
    (inv.to_f64() * v == 1.0).then_some(Literal { value: inv, is_float: true, hex_text: None })
}

/// opt.rewrites' halves: a float (or float vector; in GLSL also a matrix) times a power of two
/// `x*.5` (or `.5*x`) may print `x/2.`, and `x/2.` may print `x*.5`: the same bits (a power of
/// two scales the exponent alone; the result is the same rounding of the same value). Each such
/// Binary becomes a hidden Choice, the written form first. Not inside another choice's options
/// or a `#reorder` term group. Returns (choice, the written option).
fn add_halves(m: &mut Module) -> Vec<(Id, Id)> {
    let all: Vec<Id> = m.decls.iter().flat_map(|&d| walk(m, d)).collect();
    let mut skip: HashSet<Id> = m.term_groups.iter().flatten().copied().collect();
    for &n in &all {
        if let Node::Choice { options, .. } = m.node(n) {
            skip.extend(options.iter().flat_map(|&o| walk(m, o)));
        }
    }
    let mut finder = SwizzleFinder { t: ScopedTypes::new(m, &m.decls), found: Vec::new(), scalar_mul: None, known: Some(HashMap::new()) };
    finder.run(m);
    let known = finder.known.unwrap();
    let wgsl = m.lang == Lang::Wgsl;
    let float = |e: Id| {
        known.get(&e).is_some_and(|t| t == "float" || matches!(t.as_str(), "vec2" | "vec3" | "vec4") || (!wgsl && t.starts_with("mat")))
    };
    let mut found: Vec<(Id, Id, &'static str, Literal)> = Vec::new();
    for &n in &all {
        if skip.contains(&n) {
            continue;
        }
        let Node::Binary { op, left, right } = m.node(n) else { continue };
        let (x, inv) = match *op {
            "*" => match (power_of_two(m, *right), power_of_two(m, *left)) {
                (Some(inv), _) => (*left, inv),
                (None, Some(inv)) => (*right, inv),
                _ => continue,
            },
            "/" => match power_of_two(m, *right) {
                Some(inv) => (*left, inv),
                None => continue,
            },
            _ => continue,
        };
        if float(x) && power_of_two(m, x).is_none() {
            found.push((n, x, if *op == "*" { "/" } else { "*" }, inv));
        }
    }
    let mut out = Vec::new();
    for (n, x, op, inv) in found {
        let written = m.add(m.node(n).clone());
        let left = m.deep_copy(x);
        let right = m.add(Node::Literal(inv));
        let alt = m.add(Node::Binary { op, left, right });
        *m.node_mut(n) = Node::Choice { options: vec![written, alt], hidden: true };
        out.push((n, written));
    }
    out
}

/// The calls of FLIPPABLE builtins (not shadowed by a declaration) with two pure arguments of one
/// known type: `min(v, 0.)` with v a vector stays.
fn flippable_calls(m: &Module) -> Vec<Id> {
    let declared: HashSet<&str> = m.decls.iter().filter_map(|&d| m.name(d)).collect();
    let fx = Effects::new(m, &m.decls);
    let mut finder = SwizzleFinder { t: ScopedTypes::new(m, &m.decls), found: Vec::new(), scalar_mul: None, known: Some(HashMap::new()) };
    finder.run(m);
    let known = finder.known.unwrap();
    let ty = |e: Id| known.get(&e).filter(|t| !t.starts_with('?'));
    let mut out: Vec<Id> = m
        .decls
        .iter()
        .flat_map(|&d| walk(m, d))
        .filter_map(|e| match m.node(e) {
            Node::Call { callee, args } if args.len() == 2 => Some((e, m.type_name(*callee), args)),
            _ => None,
        })
        .filter(|(_, f, _)| FLIPPABLE.contains(f) && !declared.contains(f))
        .filter(|(_, _, args)| ty(args[0]).is_some() && ty(args[0]) == ty(args[1]) && fx.pure(m, args[0]) && fx.pure(m, args[1]))
        .map(|(e, ..)| e)
        .collect();
    out.sort_unstable();
    out
}

pub fn toggle_comma(m: &mut Module, b: Id) {
    if let Node::Block { comma, .. } = m.node_mut(b) {
        *comma = !*comma;
    }
}

pub(crate) fn swappable_binaries(m: &Module) -> Vec<Id> {
    let all: Vec<Id> = m.decls.iter().flat_map(|&d| walk(m, d)).collect();
    // with matrices, only a * whose operands are known not to be matrices may swap
    let mut scalar_mul = None;
    let wgsl = m.lang == Lang::Wgsl;
    let has_matrix = all.iter().any(|&n| matches!(m.node(n), Node::Type { name, .. } if name.starts_with("mat")));
    if has_matrix {
        let mut finder = SwizzleFinder { t: ScopedTypes::new(m, &m.decls), found: Vec::new(), scalar_mul: Some(HashSet::new()), known: None };
        finder.run(m);
        scalar_mul = finder.scalar_mul;
    }
    // GLSL ES 1.00 Appendix A: a for condition is `index op constant`, and Firefox rejects
    // `6. > i` ("Invalid condition"), so a loop condition keeps its operand order (GLSL ES 3.00
    // and WGSL have no such rule)
    let loop_conds: HashSet<Id> = all
        .iter()
        .filter(|_| !wgsl && !m.glsl_es3)
        .filter_map(|&n| match m.node(n) {
            Node::For { cond, .. } => *cond,
            _ => None,
        })
        .collect();
    let commutative = if wgsl {
        COMMUTATIVE_WGSL
    } else if m.glsl_es3 {
        COMMUTATIVE_ES3
    } else {
        COMMUTATIVE
    };
    let fx = Effects::new(m, &m.decls);
    all
        .into_iter()
        .filter(|n| !loop_conds.contains(n))
        .filter(|&n| match m.node(n) {
            Node::Binary { op, left, right } => {
                (commutative.contains(op) || matches!(*op, "<" | ">" | "<=" | ">="))
                    && (*op != "*" || scalar_mul.as_ref().is_none_or(|s| s.contains(&n)))
                    && fx.pure(m, *left)
                    && fx.pure(m, *right)
            }
            _ => false,
        })
        .collect()
}

// ---- independent statement runs

#[derive(Default, Clone)]
struct Access {
    reads: HashSet<Sym>,
    writes: HashSet<Sym>,
    calls: HashSet<String>,
    /// WGSL: an access the sets can't describe (a barrier or atomic, a write or read through a
    /// pointer that may alias, a substituted letter the script fills in): the statement stays put
    barrier: bool,
}

struct Runs<'a> {
    m: &'a Module,
    sym_of: HashMap<Id, Sym>,
    /// WGSL locals holding a pointer (`let p = &x;`): accessing one is a barrier
    pointer_syms: HashSet<Sym>,
    fx_funcs: Vec<(String, Id)>,
    funcs: HashMap<String, Id>,
}

/// A builtin variable (gl_FragColor, ...) as a symbol of its own, past the module symbols.
fn builtin_sym(name: &str) -> Option<Sym> {
    BUILTIN_VARIABLES.iter().position(|&b| b == name).map(|k| Sym::Module(usize::MAX - k))
}

impl Runs<'_> {
    /// The symbol a name node refers to: a declaration, or a builtin variable.
    fn sym(&self, e: Id) -> Option<Sym> {
        match self.m.node(e) {
            Node::Ident { name } => self.sym_of.get(&e).copied().or_else(|| builtin_sym(name)),
            _ => None,
        }
    }

    fn root(&self, mut e: Id) -> Option<Sym> {
        while let Node::Index { expr, .. } | Node::Member { expr, .. } = self.m.node(e) {
            e = *expr;
        }
        self.sym(e)
    }

    fn expr(&self, e: Id, acc: &mut Access) {
        let m = self.m;
        match m.node(e) {
            Node::Ident { name } => {
                if let Some(s) = self.sym(e) {
                    acc.reads.insert(s);
                    if self.pointer_syms.contains(&s) {
                        acc.barrier = true;
                    }
                } else if self.is_substituted(e, name) {
                    acc.barrier = true;
                }
            }
            // WGSL: `&x` lets the callee (or a pointer) read and write x; `*p` may be anything
            Node::Unary { op: "&", expr } => self.lhs(*expr, acc, true),
            Node::Unary { op: "*", expr } => {
                acc.barrier = true;
                self.expr(*expr, acc);
            }
            Node::Call { callee, args } if m.lang == Lang::Wgsl && crate::glsl::effects::wgsl_builtin_writes(m.type_name(*callee)) => {
                match (m.type_name(*callee), args.first()) {
                    ("textureStore", Some(&t)) => self.lhs(t, acc, false),
                    _ => acc.barrier = true,
                }
                for &a in args {
                    self.expr(a, acc);
                }
            }
            Node::Call { callee, args } => {
                let f = if self.sym_of.contains_key(callee) { self.funcs.get(m.type_name(*callee)).copied() } else { None };
                let params = match f.map(|f| m.node(f)) {
                    Some(Node::Function { name, params, .. }) => {
                        acc.calls.insert(name.clone());
                        Some(params)
                    }
                    _ => None,
                };
                for (k, &a) in args.iter().enumerate() {
                    let qual = params.map(|p| match m.node(p[k]) {
                        Node::Param { qual, .. } => qual_last(qual),
                        _ => "",
                    });
                    match qual {
                        Some("out") => self.lhs(a, acc, false),
                        Some("inout") => self.lhs(a, acc, true),
                        _ => self.expr(a, acc),
                    }
                }
            }
            Node::Unary { expr, .. } | Node::Member { expr, .. } => self.expr(*expr, acc),
            Node::Binary { left, right, .. } => {
                self.expr(*left, acc);
                self.expr(*right, acc);
            }
            Node::Ternary { cond, a, b } => {
                for x in [cond, a, b] {
                    self.expr(*x, acc);
                }
            }
            Node::Index { expr, index } => {
                self.expr(*expr, acc);
                self.expr(*index, acc);
            }
            Node::Choice { options, .. } => {
                for &o in options {
                    self.expr(o, acc);
                }
            }
            Node::Assign { lhs, op, rhs } => {
                self.lhs(*lhs, acc, *op != "=");
                self.expr(*rhs, acc);
            }
            Node::IncDec { lhs, .. } => self.lhs(*lhs, acc, true),
            Node::Comma { left, right } => {
                self.expr(*left, acc);
                self.expr(*right, acc);
            }
            _ => {}
        }
    }

    fn lhs(&self, mut e: Id, acc: &mut Access, also_read: bool) {
        if let Some(w) = self.root(e) {
            acc.writes.insert(w);
            if also_read {
                acc.reads.insert(w);
            }
            if self.pointer_syms.contains(&w) {
                acc.barrier = true;
            }
        }
        loop {
            match self.m.node(e) {
                Node::Index { expr, index } => {
                    self.expr(*index, acc);
                    e = *expr;
                }
                Node::Member { expr, .. } => e = *expr,
                _ => break,
            }
        }
        match self.m.node(e) {
            // a write through a pointer, or to the script's buffer
            Node::Unary { .. } => {
                acc.barrier = true;
                self.expr(e, acc);
            }
            Node::Ident { name } if self.sym(e).is_none() && self.is_substituted(e, name) => acc.barrier = true,
            _ => {}
        }
    }

    fn is_substituted(&self, e: Id, name: &str) -> bool {
        !self.sym_of.contains_key(&e) && name.len() == 1 && self.m.substituted_letters.contains(name)
    }

    fn stmt(&self, s: Id, acc: &mut Access) {
        let m = self.m;
        match m.node(s) {
            Node::VarDecl { init, .. } => {
                if let Some(i) = init {
                    self.expr(*i, acc);
                }
                acc.writes.insert(self.sym_of[&s]);
            }
            Node::Assign { .. } | Node::IncDec { .. } => self.expr(s, acc),
            Node::CallStmt { call } => self.expr(*call, acc),
            Node::Block { stmts, .. } => {
                for &x in stmts {
                    self.stmt(x, acc);
                }
            }
            Node::If { cond, then, other } => {
                self.expr(*cond, acc);
                self.stmt(*then, acc);
                if let Some(o) = other {
                    self.stmt(*o, acc);
                }
            }
            Node::For { init, cond, update, body } => {
                for x in init.iter().chain(update) {
                    self.stmt(*x, acc);
                }
                if let Some(c) = cond {
                    self.expr(*c, acc);
                }
                self.stmt(*body, acc);
            }
            Node::While { cond, body } | Node::DoWhile { body, cond } => {
                self.expr(*cond, acc);
                self.stmt(*body, acc);
            }
            Node::Loop { body, continuing } => {
                self.stmt(*body, acc);
                if let Some(c) = continuing {
                    self.stmt(*c, acc);
                }
            }
            Node::BreakIf { cond } => self.expr(*cond, acc),
            Node::Switch { expr, body } => {
                self.expr(*expr, acc);
                self.stmt(*body, acc);
            }
            Node::Case { value: Some(v) } => self.expr(*v, acc),
            Node::Return { expr: Some(e) } => self.expr(*e, acc),
            // a statement #alternative: whichever option prints
            Node::Choice { options, .. } => {
                for &o in options {
                    self.stmt(o, acc);
                }
            }
            _ => {}
        }
    }
}

/// Takes the annotated `#reorder` marks (Node::Mark) out of every block; returns the groups, as
/// (block, the statements of each member), that have two or more non-empty members. The passes
/// may have removed or inlined statements: a group that doesn't nest properly in one block is
/// dropped.
fn take_marks(m: &mut Module) -> Vec<(Id, Vec<Vec<Id>>)> {
    let blocks: Vec<Id> = m
        .decls
        .iter()
        .flat_map(|&d| walk(m, d))
        .filter(|&n| matches!(m.node(n), Node::Block { stmts, .. } if stmts.iter().any(|&s| matches!(m.node(s), Node::Mark { .. }))))
        .collect();
    let mut groups = Vec::new();
    for b in blocks {
        let Node::Block { stmts, .. } = m.node(b) else { unreachable!() };
        let stmts = stmts.clone();
        let mut last: HashMap<u32, u32> = HashMap::new();
        for &s in &stmts {
            if let Node::Mark { group, index } = *m.node(s) {
                let e = last.entry(group).or_insert(0);
                *e = (*e).max(index);
            }
        }
        // the open groups: (group, members)
        let mut open: Vec<(u32, Vec<Vec<Id>>)> = Vec::new();
        let mut kept = Vec::new();
        for &s in &stmts {
            let Node::Mark { group, index } = *m.node(s) else {
                for (_, members) in &mut open {
                    members.last_mut().unwrap().push(s);
                }
                kept.push(s);
                continue;
            };
            if index == 0 {
                if !open.iter().any(|o| o.0 == group) {
                    open.push((group, vec![vec![]]));
                }
                continue;
            }
            let Some(at) = open.iter().position(|o| o.0 == group) else { continue };
            // groups opened inside this one and not closed: malformed
            open.truncate(at + 1);
            if index == last[&group] {
                let (_, members) = open.pop().unwrap();
                let members: Vec<Vec<Id>> = members.into_iter().filter(|x| !x.is_empty()).collect();
                if members.len() > 1 {
                    groups.push((b, members));
                }
            } else {
                open.last_mut().unwrap().1.push(vec![]);
            }
        }
        if let Node::Block { stmts, .. } = m.node_mut(b) {
            *stmts = kept;
        }
    }
    groups
}

/// The term groups the passes left whole: each node still in the tree, still a chain of + and -
/// (or of *).
fn whole_term_groups(m: &Module) -> Vec<Vec<Id>> {
    if m.term_groups.is_empty() {
        return vec![];
    }
    let live: HashSet<Id> = m.decls.iter().flat_map(|&d| walk(m, d)).collect();
    let op = |b: Id| match m.node(b) {
        Node::Binary { op, .. } => *op,
        _ => "",
    };
    m.term_groups
        .iter()
        .filter(|g| {
            g.iter().all(|b| live.contains(b))
                && (g.iter().all(|&b| matches!(op(b), "+" | "-")) || g.iter().all(|&b| op(b) == "*"))
                && g.windows(2).all(|w| matches!(m.node(w[1]), Node::Binary { left, .. } if *left == w[0]))
        })
        .cloned()
        .collect()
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

/// Members i and j of a forced group trade places (each keeps its statements' current order).
pub fn swap_members(m: &mut Module, block: Id, members: &[Vec<Id>], i: usize, j: usize) {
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
    segs.swap(i, j);
    let flat: Vec<Id> = segs.into_iter().flat_map(|x| x.1).collect();
    stmts.splice(lo..hi, flat);
}

/// Runs (block, start, end) of consecutive simple statements that are pairwise independent.
fn independent_runs(m: &Module, r: &Resolver) -> Vec<(Id, usize, usize)> {
    let fx = Effects::new(m, &m.decls);
    let sym_of = r.sym_of();
    // WGSL pointers held in locals: `let p = &x;`, `let q = p;` with p a pointer parameter or
    // local (in declaration order)
    let mut pointer_syms: HashSet<Sym> = HashSet::new();
    if m.lang == Lang::Wgsl {
        // a pointer parameter is a root of its own (WGSL's alias rules forbid it to alias a
        // written variable): only the locals copying one are pointers here
        let mut ptr_params: HashSet<Sym> = HashSet::new();
        for s in &r.locals {
            let d = s.decl();
            match m.node(d) {
                Node::Param { ty, .. } if m.type_name(*ty).starts_with("ptr<") => {
                    ptr_params.insert(sym_of[&d]);
                }
                Node::VarDecl { init: Some(i), ty, .. } => {
                    let copy = matches!(m.node(*i), Node::Ident { .. })
                        && sym_of.get(i).is_some_and(|x| pointer_syms.contains(x) || ptr_params.contains(x));
                    if m.type_name(*ty).starts_with("ptr<") || matches!(m.node(*i), Node::Unary { op: "&", .. }) || copy {
                        pointer_syms.insert(sym_of[&d]);
                    }
                }
                _ => {}
            }
        }
    }
    let runs_ctx = Runs {
        m,
        sym_of,
        pointer_syms,
        funcs: fx.funcs.iter().cloned().collect(),
        fx_funcs: fx.funcs.clone(),
    };
    // module variables, outputs and the builtin ones (gl_FragColor): what a function may read or
    // write
    let mutable: HashSet<Sym> = (0..r.module_syms.len())
        .filter(|&k| matches!(m.node(r.module_syms[k].decl()), Node::VarDecl { kind, .. } if crate::glsl::effects::is_module_var(m, kind)))
        .map(Sym::Module)
        .chain(BUILTIN_VARIABLES.iter().filter_map(|b| builtin_sym(b)))
        .collect();

    // function summaries: globals read / written, transitively through calls
    let mut summary: HashMap<String, Access> = HashMap::new();
    for (name, f) in &runs_ctx.fx_funcs {
        let Node::Function { body, .. } = m.node(*f) else { unreachable!() };
        let mut acc = Access::default();
        runs_ctx.stmt(*body, &mut acc);
        acc.reads.retain(|s| mutable.contains(s));
        acc.writes.retain(|s| mutable.contains(s));
        summary.insert(name.clone(), acc);
    }
    loop {
        let mut changed = false;
        for (name, _) in &runs_ctx.fx_funcs {
            let calls: Vec<String> = summary[name].calls.iter().cloned().collect();
            for c in calls {
                let callee = summary[&c].clone();
                let entry = summary.get_mut(name).unwrap();
                if !callee.reads.is_subset(&entry.reads)
                    || !callee.writes.is_subset(&entry.writes)
                    || !callee.calls.is_subset(&entry.calls)
                    || (callee.barrier && !entry.barrier)
                {
                    entry.barrier |= callee.barrier;
                    entry.reads.extend(callee.reads);
                    entry.writes.extend(callee.writes);
                    entry.calls.extend(callee.calls);
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    // None: the statement has a barrier and moves nowhere
    let full_access = |s: Id| -> Option<(HashSet<Sym>, HashSet<Sym>)> {
        let mut acc = Access::default();
        runs_ctx.stmt(s, &mut acc);
        let (mut reads, mut writes) = (acc.reads, acc.writes);
        for c in &acc.calls {
            reads.extend(summary[c].reads.iter().copied());
            writes.extend(summary[c].writes.iter().copied());
            acc.barrier |= summary[c].barrier;
        }
        (!acc.barrier).then_some((reads, writes))
    };

    let mut runs = Vec::new();
    fn scan(
        m: &Module,
        block: Id,
        full_access: &dyn Fn(Id) -> Option<(HashSet<Sym>, HashSet<Sym>)>,
        runs: &mut Vec<(Id, usize, usize)>,
    ) {
        let Node::Block { stmts, .. } = m.node(block) else { unreachable!() };
        let mut run_start = 0;
        let mut members: Vec<(HashSet<Sym>, HashSet<Sym>)> = Vec::new();
        for (k, &s) in stmts.iter().enumerate() {
            let simple = matches!(m.node(s), Node::VarDecl { .. } | Node::Assign { .. } | Node::IncDec { .. } | Node::CallStmt { .. });
            let info = if simple { full_access(s) } else { None };
            let ok = match &info {
                Some((r1, w1)) => members.iter().all(|(r2, w2)| w1.is_disjoint(r2) && w1.is_disjoint(w2) && w2.is_disjoint(r1)),
                None => false,
            };
            if ok {
                members.push(info.unwrap());
            } else {
                if members.len() > 1 {
                    runs.push((block, run_start, k));
                }
                match info {
                    Some(i) => {
                        run_start = k;
                        members = vec![i];
                    }
                    None => {
                        run_start = k + 1;
                        members = vec![];
                    }
                }
            }
            for child in child_blocks(m, s) {
                scan(m, child, full_access, runs);
            }
        }
        if members.len() > 1 {
            runs.push((block, run_start, stmts.len()));
        }
    }
    for (_, f) in &runs_ctx.fx_funcs {
        let Node::Function { body, .. } = m.node(*f) else { unreachable!() };
        scan(m, *body, &full_access, &mut runs);
    }
    runs
}

// ---- print choices

/// The int spelling of a whole-number float literal when it is shorter.
fn int_text(lit: &Literal) -> Option<String> {
    if !lit.is_float || !lit.value.is_integer() || lit.value.abs() >= Dec::from_i64(1 << 24) {
        return None;
    }
    let text = lit.value.int_string();
    (text.len() < format_literal(lit).len()).then_some(text)
}

/// A float literal's spelling without an exponent (`.0001`), when its shortest has one (`1e-4`).
fn decimal_text(lit: &Literal) -> Option<String> {
    if !lit.is_float || lit.hex_text.is_some() {
        return None;
    }
    let short = format_literal(lit);
    // zero: `0.` or `.0`, the same length
    if lit.value.is_zero() {
        return match short.as_str() {
            "0." => Some(".0".into()),
            ".0" => Some("0.".into()),
            _ => None,
        };
    }
    if !short.contains('e') {
        return None;
    }
    let (digits, exp) = lit.value.digits_exp();
    let n = digits.len() as i64;
    Some(if exp >= 0 {
        format!("{digits}{}.", "0".repeat(exp as usize))
    } else if -exp >= n {
        format!(".{}{digits}", "0".repeat((-exp - n) as usize))
    } else {
        let k = (n + exp) as usize;
        format!("{}.{}", &digits[..k], &digits[k..])
    })
}

/// Float literals printed with an exponent may print without one: the zeros may compress
/// better (`.0001` among other runs of zeros); a float zero prints `0.` or `.0`. Each such literal node becomes a hidden Choice of
/// the two spellings.
fn add_literal_spellings(m: &mut Module) {
    let all: Vec<Id> = m.decls.iter().flat_map(|&d| walk(m, d)).collect();
    // an option of another choice (an int choice's float) keeps its one spelling
    let options: HashSet<Id> = all
        .iter()
        .filter_map(|&n| match m.node(n) {
            Node::Choice { options, .. } => Some(options.clone()),
            _ => None,
        })
        .flatten()
        .collect();
    let lits: Vec<Id> = all
        .into_iter()
        .filter(|&n| !options.contains(&n) && matches!(m.node(n), Node::Literal(l) if decimal_text(l).is_some()))
        .collect();
    for n in lits {
        let Node::Literal(l) = m.node(n).clone() else { unreachable!() };
        let text = decimal_text(&l).unwrap();
        let short = m.add(Node::Literal(l.clone()));
        let long = m.add(Node::Literal(Literal { hex_text: Some(text), ..l }));
        *m.node_mut(n) = Node::Choice { options: vec![short, long], hidden: true };
    }
}

/// WGSL's counterpart of GLSL's int constructor arguments: an integral literal argument of a float
/// constructor (`vec3f(1, x, 2)`, `f32(1)`, `vec2<f32>(..)`, `mat2x2f(..)`) prints as an abstract
/// int (`1`) or a float (`1.`), a hidden Choice, the int first. Every argument of a float
/// constructor is an f32 or converts to one, so both are the same value. (Generic `vec3(..)`
/// takes its type from its arguments: not there.)
fn add_wgsl_ctor_choices(m: &mut Module) {
    let float_ctor = |name: &str| matches!(name, "f32" | "vec2f" | "vec3f" | "vec4f") || name.contains("<f32>") || (name.starts_with("mat") && name.ends_with('f'));
    let mut found: Vec<(Id, usize, Id, Id)> = Vec::new();
    for d in m.decls.clone() {
        for n in walk(m, d) {
            let Node::Call { callee, args } = m.node(n) else { continue };
            if !float_ctor(m.type_name(*callee)) {
                continue;
            }
            for (k, &a) in args.iter().enumerate() {
                let lit = match m.node(a) {
                    Node::Unary { op: "-", expr } => *expr,
                    _ => a,
                };
                if let Node::Literal(l) = m.node(lit)
                    && l.hex_text.is_none()
                    && l.value.is_integer()
                    && l.value.to_i128().is_some_and(|v| v.abs() < 1 << 24)
                {
                    found.push((n, k, a, lit));
                }
            }
        }
    }
    for (call, k, arg, lit) in found {
        let Node::Literal(l) = m.node(lit).clone() else { unreachable!() };
        let int = m.add(Node::Literal(Literal { value: l.value.clone(), is_float: false, hex_text: None }));
        let float = m.add(Node::Literal(Literal { value: l.value, is_float: true, hex_text: None }));
        let choice = m.add(Node::Choice { options: vec![int, float], hidden: true });
        if arg == lit {
            if let Node::Call { args, .. } = m.node_mut(call) {
                args[k] = choice;
            }
        } else if let Node::Unary { expr, .. } = m.node_mut(arg) {
            *expr = choice;
        }
    }
}

/// The statements of `s` if it is a single `return e;` (in blocks of one statement): e.
fn single_return(m: &Module, mut s: Id) -> Option<Id> {
    while let Node::Block { stmts, .. } = m.node(s) {
        if stmts.len() != 1 {
            return None;
        }
        s = stmts[0];
    }
    match m.node(s) {
        Node::Return { expr: Some(e) } => Some(*e),
        _ => None,
    }
}

/// WGSL's counterpart of GLSL's `?:` returns (simplify's ternary_returns): `if (c) { return a; }
/// return b;` (or with `else`) may print as `return select(b, a, c);`, a hidden statement Choice
/// the search decides (the `if` first, as written). WGSL has no `?:`, and `select` evaluates both
/// values: only where a, b and c are pure, the function returns a scalar or a vector (what
/// `select` takes), and a and b each have a concrete type (an abstract one would make the
/// `select` abstract).
fn add_select_returns(m: &mut Module) {
    let fx = Effects::new(m, &m.decls);
    let selectable = |ty: &str| {
        matches!(ty, "f32" | "f16" | "i32" | "u32" | "bool")
            || ty.starts_with("vec")
    };
    for d in m.decls.clone() {
        let Node::Function { ret, .. } = m.node(d).clone() else { continue };
        if !matches!(m.node(ret), Node::Type { name, .. } if selectable(name)) {
            continue;
        }
        for block in walk(m, d) {
            let Node::Block { stmts, .. } = m.node(block).clone() else { continue };
            let mut out: Vec<Id> = Vec::with_capacity(stmts.len());
            let mut k = 0;
            let mut changed = false;
            while k < stmts.len() {
                let s = stmts[k];
                let found = match m.node(s).clone() {
                    Node::If { cond, then, other } => single_return(m, then).and_then(|a| match other {
                        Some(o) => single_return(m, o).map(|b| (cond, a, b, 1)),
                        None => stmts.get(k + 1).and_then(|&n| single_return(m, n)).map(|b| (cond, a, b, 2)),
                    }),
                    _ => None,
                };
                let ok = found.is_some_and(|(c, a, b, _)| {
                    fx.pure(m, a) && fx.pure(m, b) && fx.pure(m, c) && crate::glsl::tree::wgsl_concrete(m, a) && crate::glsl::tree::wgsl_concrete(m, b)
                });
                match found {
                    Some((cond, a, b, n)) if ok => {
                        let written = m.add(Node::Block { stmts: stmts[k..k + n].to_vec(), comma: false });
                        let callee = m.add(Node::Type { name: "select".into(), precision: "" });
                        let (a, b, cond) = (m.deep_copy(a), m.deep_copy(b), m.deep_copy(cond));
                        let call = m.add(Node::Call { callee, args: vec![b, a, cond] });
                        let ret = m.add(Node::Return { expr: Some(call) });
                        let sel = m.add(Node::Block { stmts: vec![ret], comma: false });
                        out.push(m.add(Node::Choice { options: vec![written, sel], hidden: true }));
                        k += n;
                        changed = true;
                    }
                    _ => {
                        out.push(s);
                        k += 1;
                    }
                }
            }
            if changed && let Node::Block { stmts, .. } = m.node_mut(block) {
                *stmts = out;
            }
        }
    }
}

/// The print choices: int literals as hidden Choices in the tree; returns the blocks that may
/// print as comma bodies (set to comma) and the swizzles as (Member, indices).
pub fn add_print_choices(m: &mut Module) -> (Vec<Id>, Vec<(Id, Vec<u8>)>) {
    if m.lang == Lang::Wgsl {
        // as in GLSL: the constructor choices first, a constructor's literal stays theirs
        add_wgsl_ctor_choices(m);
        if m.literal_spellings {
            add_literal_spellings(m);
        }
        add_select_returns(m);
        return (vec![], wgsl_swizzles(m));
    }
    let mut blocks = Vec::new();
    let mut ctor_args: Vec<(Id, usize, Id, Id)> = Vec::new();
    for d in m.decls.clone() {
        for n in walk(m, d) {
            let bodies: Vec<Id> = match m.node(n) {
                Node::If { then, other, .. } => {
                    let mut v = vec![*then];
                    if let Some(o) = other
                        && matches!(m.node(*o), Node::Block { .. }) {
                            v.push(*o);
                        }
                    v
                }
                Node::For { body, .. } | Node::While { body, .. } | Node::DoWhile { body, .. } => vec![*body],
                Node::Call { callee, args } if matches!(m.type_name(*callee), "vec2" | "vec3" | "vec4") => {
                    for (k, &a) in args.iter().enumerate() {
                        let lit = match m.node(a) {
                            Node::Unary { op: "-", expr } => *expr,
                            _ => a,
                        };
                        if let Node::Literal(l) = m.node(lit)
                            && int_text(l).is_some() {
                                ctor_args.push((n, k, a, lit));
                            }
                    }
                    vec![]
                }
                _ => vec![],
            };
            for b in bodies {
                if comma_allowed(m, b) {
                    if let Node::Block { comma, .. } = m.node_mut(b) {
                        *comma = true;
                    }
                    blocks.push(b);
                }
            }
        }
    }
    for (call, k, arg, lit) in ctor_args {
        let Node::Literal(l) = m.node(lit) else { unreachable!() };
        let int = Literal { value: Dec::parse(&l.value.int_string()).unwrap(), is_float: false, hex_text: None };
        let new = m.add(Node::Literal(int));
        let choice = m.add(Node::Choice { options: vec![new, lit], hidden: true });
        if arg == lit {
            if let Node::Call { args, .. } = m.node_mut(call) {
                args[k] = choice;
            }
        } else if let Node::Unary { expr, .. } = m.node_mut(arg) {
            *expr = choice;
        }
    }
    // after the int choices: a constructor's `0.` stays the int choice's float option
    if m.literal_spellings {
        add_literal_spellings(m);
    }
    let mut finder = SwizzleFinder { t: ScopedTypes::new(m, &m.decls), found: Vec::new(), scalar_mul: None, known: None };
    finder.run(m);
    (blocks, finder.found)
}

/// WGSL's swizzles, without types: a member named like an xyzw / rgba swizzle that no struct field
/// is named. Assignment targets included (`v.x = 1` may be `v.r = 1`).
fn wgsl_swizzles(m: &Module) -> Vec<(Id, Vec<u8>)> {
    let mut fields: HashSet<&str> = HashSet::new();
    for &d in &m.decls {
        if let Node::Struct { members, .. } = m.node(d) {
            fields.extend(members.iter().filter_map(|&x| m.name(x)));
        }
    }
    m.decls
        .iter()
        .flat_map(|&d| walk(m, d))
        .filter_map(|n| match m.node(n) {
            Node::Member { name, .. } if is_swizzle_name(name, Lang::Wgsl) && !fields.contains(name.as_str()) => {
                Some((n, swizzle_indices(name).unwrap()))
            }
            _ => None,
        })
        .collect()
}

/// The folder's type walk with every fold turned off: collects the vector swizzles (the same
/// expressions it visits: not assignment targets, ++ / -- or for updates) and, when asked
/// (scalar_mul), the * operations whose operands are known not to be matrices.
struct SwizzleFinder {
    t: ScopedTypes,
    found: Vec<(Id, Vec<u8>)>,
    scalar_mul: Option<HashSet<Id>>,
    /// when asked: the type of each argument of a call of two arguments and of each operand of
    /// `*` and `/`, where the inference knows it
    known: Option<HashMap<Id, String>>,
}

impl SwizzleFinder {
    fn run(&mut self, m: &Module) {
        for &d in &m.decls {
            match m.node(d) {
                Node::VarDecl { init: Some(i), .. } => self.expr(m, *i),
                Node::Function { params, body, .. } => {
                    self.t.push();
                    for &p in params {
                        if let Node::Param { name, ty, .. } = m.node(p) {
                            self.t.declare(name, &crate::glsl::types::canonical_name(m, m.type_name(*ty)));
                        }
                    }
                    self.block(m, *body, false);
                    self.t.pop();
                }
                _ => {}
            }
        }
    }

    fn expr(&mut self, m: &Module, e: Id) {
        match m.node(e) {
            Node::Binary { op, left, right } => {
                if matches!(*op, "*" | "/")
                    && let Some(known) = self.known.as_mut()
                {
                    for &a in [left, right] {
                        if let Some(t) = type_of(&self.t, m, a) {
                            known.insert(a, t);
                        }
                    }
                }
                if *op == "*" && self.scalar_mul.is_some() {
                    // (WGSL: `?vec3` and `?` are types the inference doesn't know)
                    let known = |e: Id| type_of(&self.t, m, e).is_some_and(|t| !t.starts_with("mat") && !t.starts_with('?'));
                    if known(*left) && known(*right)
                        && let Some(set) = self.scalar_mul.as_mut()
                    {
                        set.insert(e);
                    }
                }
                self.expr(m, *left);
                self.expr(m, *right);
            }
            Node::Unary { expr, .. } => self.expr(m, *expr),
            Node::Ternary { cond, a, b } => {
                self.expr(m, *cond);
                self.expr(m, *a);
                self.expr(m, *b);
            }
            Node::Call { args, .. } => {
                if args.len() == 2
                    && let Some(known) = self.known.as_mut()
                {
                    for &a in args {
                        if let Some(t) = type_of(&self.t, m, a) {
                            known.insert(a, t);
                        }
                    }
                }
                for &a in args {
                    self.expr(m, a);
                }
            }
            Node::Index { expr, index } => {
                self.expr(m, *expr);
                self.expr(m, *index);
            }
            Node::Member { expr, name } => {
                self.expr(m, *expr);
                if let Some(t) = type_of(&self.t, m, *expr)
                    && let Some(idx) = swizzle_indices(name)
                        && vec_size(&t) > 1 && !self.t.is_struct(&t) {
                            self.found.push((e, idx));
                        }
            }
            Node::Choice { options, .. } => {
                for &o in options {
                    self.expr(m, o);
                }
            }
            // as the statements: the value, not the target
            Node::Assign { rhs, .. } => self.expr(m, *rhs),
            Node::Comma { left, right } => {
                self.expr(m, *left);
                self.expr(m, *right);
            }
            _ => {}
        }
    }

    fn block(&mut self, m: &Module, b: Id, new_scope: bool) {
        if new_scope {
            self.t.push();
        }
        let Node::Block { stmts, .. } = m.node(b) else { unreachable!() };
        for &s in stmts {
            self.stmt(m, s);
        }
        if new_scope {
            self.t.pop();
        }
    }

    fn stmt(&mut self, m: &Module, s: Id) {
        match m.node(s) {
            Node::VarDecl { name, ty, init, kind, .. } => {
                if let Some(i) = init {
                    self.expr(m, *i);
                }
                let t = crate::glsl::types::declared_type(&self.t, m, *ty, *init, kind);
                self.t.declare(name, &t);
            }
            Node::Assign { rhs, .. } => self.expr(m, *rhs),
            Node::CallStmt { call } => self.expr(m, *call),
            Node::Return { expr: Some(e) } => self.expr(m, *e),
            Node::Block { .. } => self.block(m, s, true),
            Node::If { cond, then, other } => {
                self.expr(m, *cond);
                self.block(m, *then, true);
                if let Some(o) = other {
                    self.stmt(m, *o);
                }
            }
            Node::For { init, cond, body, .. } => {
                self.t.push();
                for i in init {
                    self.stmt(m, *i);
                }
                if let Some(c) = cond {
                    self.expr(m, *c);
                }
                self.block(m, *body, true);
                self.t.pop();
            }
            Node::While { cond, body } | Node::DoWhile { body, cond } => {
                self.expr(m, *cond);
                self.block(m, *body, true);
            }
            Node::Switch { expr, body } => {
                self.expr(m, *expr);
                self.block(m, *body, true);
            }
            Node::Case { value: Some(v) } => self.expr(m, *v),
            Node::Choice { options, .. } => {
                for &o in options {
                    self.block(m, o, true);
                }
            }
            Node::Loop { body, continuing } => {
                self.t.push();
                self.block(m, *body, false);
                if let Some(c) = continuing {
                    self.block(m, *c, true);
                }
                self.t.pop();
            }
            Node::BreakIf { cond } => self.expr(m, *cond),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{MoveKind, SearchState};
    use crate::glsl::ast::{Id, Module, Node};
    use std::collections::HashSet;
    use crate::glsl::program::parse_program;

    #[test]
    fn fixed_script_names_stay_until_released() {
        let m = parse_program(&[("common", ""), ("scene", "precision highp float;void main(){gl_FragColor=vec4(1);}")]).unwrap();
        let mut s = SearchState::new(m, true, false).unwrap();
        let js = "function f(a,b,longer,other){return a+b+longer+other}f(1,2,3,4)";
        let script = crate::js::script_names(js, true, &[], &["a".to_string(), "b".to_string()], false, "").unwrap();
        let fixed: Vec<usize> = (0..script.names.len()).filter(|&v| script.fixed[v]).collect();
        s = s.with_script(Some(script), 1);
        s.keep_short = true;
        s.release = 0.5;
        s.init_soft();
        assert_eq!(s.soft.len(), 2);
        let start = s.js_names.clone();
        let mut rand = crate::rng::Rng::new(7);
        for _ in 0..500 {
            s.swap_js_names(&mut rand);
            for &v in &fixed {
                assert_eq!(s.js_names[v], start[v]);
            }
        }
        // released: free to move; given back: its letter again
        while !s.released_js[fixed[0]] {
            s.toggle_release(&mut rand);
        }
        let mut moved = false;
        for _ in 0..500 {
            s.swap_js_names(&mut rand);
            moved |= s.js_names[fixed[0]] != start[fixed[0]];
        }
        assert!(moved);
        for _ in 0..500 {
            s.toggle_release(&mut rand);
            if !s.released_js[fixed[0]] {
                assert_eq!(s.js_names[fixed[0]], start[fixed[0]]);
                break;
            }
            s.swap_js_names(&mut rand);
        }
        assert!(s.pick_kind(&mut rand).is_some());
    }

    #[test]
    fn script_local_name_moves_group_and_stay_legal() {
        let m = parse_program(&[("common", ""), ("scene", "precision highp float;uniform float time;void main(){gl_FragColor=vec4(time);}")]).unwrap();
        let mut s = SearchState::new(m, true, false).unwrap();
        // f's and g's parameters print alike: clone partners
        let js = "function f(x,y){return x*y+x}function g(p,q){return p*q+p}let keep=f(1,2)+g(3,4);function h(a){let b=a*2;return b}h(keep)";
        let script = crate::js::script_names(js, true, &[], &[], false, "").unwrap();
        let var = |n: &str| script.names.iter().position(|x| x == n).unwrap();
        let partners = crate::search::clones::js_partners(&script.template, script.names.len());
        assert!(partners[var("x")].contains(&var("p")) && partners[var("y")].contains(&var("q")), "{partners:?}");
        s = s.with_script(Some(script.clone()), 1);
        s.js_partners = std::sync::Arc::new(partners);
        s.apply_names();
        assert!(s.has_moves(MoveKind::LocalNames));
        let mut rand = crate::rng::Rng::new(3);
        let mut grouped = false;
        for _ in 0..2000 {
            s.js_local_move(&mut rand);
            // never two variables of nested scopes with one name
            for v in 0..s.js_names.len() {
                assert!(script.conflicts[v].iter().all(|&o| s.js_names[o] != s.js_names[v]));
            }
            grouped |= s.js_names[var("x")] == s.js_names[var("p")];
        }
        assert!(grouped);
        // off in the script alone: the shaders' local names still move
        let mut t = s.clone();
        t.configure(&["js.local_names".into()], true).unwrap();
        assert!(!t.js_local_moves() && t.shader_on(MoveKind::LocalNames));
    }

    #[test]
    fn move_kind_keys() {
        for k in MoveKind::ALL {
            assert_eq!(MoveKind::from_key(k.key()).unwrap(), k);
            assert!(!k.name().is_empty());
        }
        assert!(MoveKind::from_key("nope").unwrap_err().contains("decls, module_names"));
    }

    #[test]
    fn search_off_per_language() {
        assert_eq!(MoveKind::from_off_key("js.statements").unwrap(), (Some("js"), MoveKind::Statements));
        assert_eq!(MoveKind::from_off_key("operands").unwrap(), (None, MoveKind::Operands));
        assert!(MoveKind::from_off_key("js.swizzles").unwrap_err().contains("js has no swizzles moves"));
        assert!(MoveKind::from_off_key("wgsl.commas").unwrap_err().contains("wgsl has no commas"));
        assert!(MoveKind::from_off_key("glsl.keys").unwrap_err().contains("glsl has no keys"));
        assert!(MoveKind::from_off_key("hlsl.decls").unwrap_err().contains("glsl, wgsl or js"));
        assert!(MoveKind::from_off_key("js.nope").unwrap_err().contains("'js.nope' is none of"));
        let src = "precision highp float;uniform vec4 V;void main(){gl_FragColor=V*V;}";
        let m = parse_program(&[("common", ""), ("scene", src)]).unwrap();
        let mut s = SearchState::new(m, true, false).unwrap();
        assert!(s.configure(&["wgsl.operands".into()], true).unwrap_err().contains("the shaders are GLSL"));
        let m = parse_program(&[("common", ""), ("scene", src)]).unwrap();
        let mut s = SearchState::new(m, true, false).unwrap();
        s.configure(&["glsl.operands".into(), "js.statements".into()], true).unwrap();
        assert!(!s.shader_on(MoveKind::Operands) && s.js_on(MoveKind::Operands));
        assert!(s.shader_on(MoveKind::Statements) && !s.js_on(MoveKind::Statements));
        assert!(s.enabled(MoveKind::Operands) && s.enabled(MoveKind::Statements));
        let kinds = crate::build::script_site_kinds(&["js.statements".into(), "keys".into(), "glsl.operands".into()]).unwrap();
        use crate::annotations::SiteKind as K;
        assert_eq!(kinds, vec![K::Decls, K::Operands, K::Commas, K::Choices]);
    }

    #[test]
    fn configure_without_rename_restores_names_swizzles_and_commas() {
        let src = "precision highp float;uniform vec4 V;void main(){vec4 c=V.xyzw;c.x=1.;c.y=2.;gl_FragColor=c.rgba;}";
        let m = parse_program(&[("common", ""), ("scene", src)]).unwrap();
        let mut s = SearchState::new(m, true, false).unwrap();
        let print = |s: &SearchState| crate::glsl::print::print_module(&s.module, &s.module.decls, true).unwrap();
        let before = print(&s);
        s.configure(&["swizzles".into(), "commas".into()], false).unwrap();
        assert!(!s.shader_on(MoveKind::LocalNames) && !s.enabled(MoveKind::FieldSet) && !s.enabled(MoveKind::Commas));
        assert!(s.configure(&["nope".into()], false).is_err());
        let after = print(&s);
        assert!(after.contains("V.xyzw") && after.contains("c.rgba"), "{before}\n{after}");
    }

    #[test]
    fn loop_conditions_keep_their_operand_order() {
        let src = "precision highp float;void main(){float d=0.;for(float b=0.;b<6.;b++)d+=b>d?1.:0.;gl_FragColor=vec4(d);}";
        let m = parse_program(&[("common", ""), ("scene", src)]).unwrap();
        let s = SearchState::new(m, true, false).unwrap();
        let m = &s.module;
        let cond = (0..m.nodes.len() as u32)
            .find_map(|n| match m.node(n) {
                Node::For { cond, .. } => *cond,
                _ => None,
            })
            .unwrap();
        assert!(!s.a.operands.contains(&cond));
        assert!(s.a.operands.iter().any(|&n| matches!(m.node(n), Node::Binary { op: ">", .. })), "the ?: comparison still swaps");
    }

    /// The statement runs of a WGSL entry point's body, as (start, end) pairs.
    fn wgsl_runs(body: &str) -> Vec<(usize, usize)> {
        use crate::glsl::ast::Lang;
        use crate::glsl::program::parse_program_lang;
        let src = format!(
            "var<workgroup> g:array<f32,4>;var<private> h:f32;fn w(p:ptr<function,f32>){{*p=1.;}}@compute @workgroup_size(1) fn c(){{{body}}}"
        );
        let m = parse_program_lang(Lang::Wgsl, &[("common", ""), ("pass", &src)], "Q").unwrap();
        let s = SearchState::new(m, true, true).unwrap();
        s.a.stmt_runs.iter().map(|&(_, lo, hi)| (lo, hi)).collect()
    }

    #[test]
    fn randomize_changes_only_the_chosen_groups() {
        use crate::glsl::ast::Lang;
        use crate::glsl::program::parse_program_lang;
        let src = "var<private> h:f32;fn f(x:f32)->f32{var p=x; var q=2.; return p*q+.0001;}
@compute @workgroup_size(1) fn c(){
 var a=1.;var b=2.;var e=3.;
 /*@REORDER*/
 h+=a; /*@AND*/
 h*=2.; /*@AND*/
 h-=a*b; /*@END_REORDER*/
 h+=(e /*| e*1. */);
}
";
        let mut m = parse_program_lang(Lang::Wgsl, &[("common", ""), ("pass", src)], "Q").unwrap();
        m.literal_spellings = true;
        let base = SearchState::new(m, true, true).unwrap();
        let n = base.linked_groups();
        // nothing chosen: nothing changes
        let mut s = base.clone();
        assert_eq!(s.randomize(&mut crate::rng::Rng::new(1), &vec![false; n]), 0);
        assert!(s.differences(&base).is_empty());
        // everything chosen, over seeds: something changes, and only parts the moves could reach
        let mut changed = false;
        for seed in 0..20 {
            let mut s = base.clone();
            assert!(s.randomize(&mut crate::rng::Rng::new(seed), &vec![true; n]) > 0);
            for p in s.differences(&base) {
                assert!(matches!(p, super::Part::Node(_) | super::Part::Terms(_) | super::Part::Page(_)), "{p:?}");
            }
            changed |= !s.differences(&base).is_empty();
        }
        assert!(changed);
    }

    #[test]
    fn literal_spelling_choices() {
        use crate::glsl::ast::Lang;
        use crate::glsl::program::parse_program_lang;
        let src = "@compute @workgroup_size(1) fn c(){var a=vec4(.21,0.,.0001,2.);}";
        let mut m = parse_program_lang(Lang::Wgsl, &[("common", ""), ("pass", src)], "Q").unwrap();
        m.literal_spellings = true;
        let mut s = SearchState::new(m, true, true).unwrap();
        // 0. or .0, and 1e-4 or .0001; .21 and 2. have one spelling
        assert_eq!(s.a.choices.len(), 2);
        let text = |s: &SearchState| crate::wgsl::print::print_decls(&s.module, &s.module.decls, None);
        let first = text(&s);
        assert!(first.contains("0.,1e-4"), "{first}");
        for &c in &s.a.choices.clone() {
            if let Node::Choice { options, .. } = s.module.node_mut(c) {
                options.swap(0, 1);
            }
        }
        let t = text(&s);
        assert!(t.contains(".0,.0001"), "{t}");
    }

    #[test]
    fn shader_reorder_marks_are_forced_groups() {
        use crate::glsl::ast::Lang;
        use crate::glsl::program::parse_program_lang;
        // the members write the same variable: no automatic run, but the author says they commute
        let src = "var<private> h:f32;@compute @workgroup_size(1) fn c(){
 var a=1.;
 /*@REORDER*/
 h+=a; /*@AND*/
 h*=2.;
 h+=3.; /*@AND*/
 h-=a; /*@END_REORDER*/
}
";
        let m = parse_program_lang(Lang::Wgsl, &[("common", ""), ("pass", src)], "Q").unwrap();
        let mut s = SearchState::new(m, true, true).unwrap();
        let a = s.a.clone();
        assert_eq!(a.forced.len(), 1);
        let (block, members) = &a.forced[0];
        assert_eq!(members.iter().map(|x| x.len()).collect::<Vec<_>>(), vec![1, 2, 1]);
        assert!(a.stmt_runs.iter().all(|r| r.0 != *block), "no automatic run overlaps the group");
        let text = |s: &SearchState| crate::wgsl::print::print_decls(&s.module, &s.module.decls, None);
        assert!(!text(&s).contains("__mark__"));
        super::swap_members(&mut s.module, *block, members, 0, 1);
        assert!(text(&s).contains("h*=2.;h+=3.;h+=a;h-=a;"), "{}", text(&s));
        super::swap_members(&mut s.module, *block, members, 1, 2);
        assert!(text(&s).contains("h*=2.;h+=3.;h-=a;h+=a;"), "{}", text(&s));
    }

    /// Every combination of a state's statement alternatives, printed and checked.
    /// The program printed with every combination of its statement alternatives (the author's;
    /// with `hidden` the build's too).
    fn alternative_prints_with(s: &SearchState, check: &dyn Fn(&Module) -> String, hidden: bool) -> Vec<String> {
        let stmt_choices: Vec<Id> = s.a.choices.iter().copied().filter(|&c| crate::glsl::ast::is_stmt_choice(&s.module, c) && (hidden || !is_hidden(&s.module, c))).collect();
        let mut out = Vec::new();
        let mut t = s.clone();
        for combo in 0..1usize << stmt_choices.len() {
            for (k, &c) in stmt_choices.iter().enumerate() {
                let Node::Choice { options, .. } = t.module.node_mut(c) else { unreachable!() };
                options.sort();
                if combo >> k & 1 == 1 {
                    options.swap(0, 1);
                }
            }
            out.push(check(&t.module));
        }
        out
    }

    fn alternative_prints(s: &SearchState, check: &dyn Fn(&Module) -> String) -> Vec<String> {
        alternative_prints_with(s, check, false)
    }

    fn is_hidden(m: &Module, c: Id) -> bool {
        matches!(m.node(c), Node::Choice { hidden: true, .. })
    }

    const WGSL_ALTERNATIVES: &str = "var<private> h:f32;
/*@ALTERNATIVE*/
fn g(t:vec4f,p:vec4f)->vec4f{
 var b=p.w+t.w;
 if(b==0.){return t;}
 return vec4(mix(p.xyz,t.xyz,t.w/b),b);
}
/*@OR*/
fn g(t:vec4f,p:vec4f)->vec4f{
 var c=p.w+t.w; /*@REORDER*/
 h+=1.; /*@AND*/
 h*=2.; /*@END_REORDER*/
 return select(vec4(mix(p.xyz,t.xyz,t.w/c),c),t,c==0.);
} /*@END_ALTERNATIVE*/
fn k(t:vec4f,p:vec4f)->vec4f{
 var b=p.w+t.w;
 /*@ALTERNATIVE*/
 if(b==0.){return t;}
 return vec4(mix(p.xyz,t.xyz,t.w/b),b); /*@OR*/
 var e=b==0.;
 return select(vec4(mix(p.xyz,t.xyz,t.w/b),b),t,e); /*@END_ALTERNATIVE*/
}
@compute @workgroup_size(1) fn c(){var q=g(vec4(h),vec4(1.));h=k(q,q).x+k(q,q).y;}
";

    #[test]
    fn randomize_reaches_statement_and_declaration_alternatives() {
        use crate::glsl::ast::Lang;
        use crate::glsl::program::parse_program_lang;
        let m = parse_program_lang(Lang::Wgsl, &[("common", ""), ("pass", WGSL_ALTERNATIVES)], "Q").unwrap();
        let base = SearchState::new(m, true, true).unwrap();
        let stmt_choices: Vec<Id> = base.a.choices.iter().copied().filter(|&c| crate::glsl::ast::is_stmt_choice(&base.module, c) && !is_hidden(&base.module, c)).collect();
        assert_eq!(stmt_choices.len(), 2);
        let first = |s: &SearchState, c: Id| match s.module.node(c) {
            Node::Choice { options, .. } => options[0],
            _ => unreachable!(),
        };
        let all = vec![true; base.linked_groups()];
        for &c in &stmt_choices {
            let flipped = (0..20).any(|seed| {
                let mut s = base.clone();
                s.randomize(&mut crate::rng::Rng::new(seed), &all);
                first(&s, c) != first(&base, c)
            });
            assert!(flipped, "a strain never picks the other option of {c:?}");
        }
    }

    #[test]
    fn wgsl_statement_and_declaration_alternatives() {
        use crate::glsl::ast::Lang;
        use crate::glsl::minify::{minify_program, Program};
        let program = Program { lang: Lang::Wgsl, substituted_letters: "Q".into(), script_names: vec![] };
        let sources = vec![("common".to_string(), String::new()), ("pass".to_string(), WGSL_ALTERNATIVES.to_string())];
        for (k, passes) in [&[][..], &["dce", "inline", "simplify", "inline-multi", "inline-locals", "reuse"][..], &["dce", "inline", "simplify"][..]].into_iter().enumerate() {
            let mut m = minify_program(&program, &sources, passes, None, 1, false).unwrap();
            if k == 2 {
                // the greedy passes' every candidate (they run only with a cost)
                for key in crate::glsl::simplify::multi_use_locals(&m) {
                    crate::glsl::simplify::inline_local(&mut m, &key);
                }
                for name in crate::glsl::inline::multi_call_functions(&m) {
                    crate::glsl::inline::inline_function(&mut m, &name);
                }
                crate::glsl::reuse::reuse_dead_vars(&mut m);
                crate::glsl::dce::remove_dead_code(&mut m);
            }
            let s = SearchState::new(m, true, true).unwrap();
            let check = |m: &Module| crate::wgsl::print::print_module(m, &m.decls, None, true).unwrap();
            let prints = alternative_prints(&s, &check);
            assert_eq!(prints.len(), 4, "two statement alternatives");
            assert_eq!(prints.iter().collect::<HashSet<_>>().len(), 4, "{prints:#?}");
            assert!(prints.iter().any(|p| p.contains("if ") && p.matches("select(").count() == 1), "{prints:#?}");
            assert!(prints.iter().all(|p| !p.contains("__")), "{prints:#?}");
            // the reorder group inside an option is a forced group
            assert_eq!(s.a.forced.len(), 1);
            let pretty = crate::wgsl::print::print_module_pretty(&s.module, &s.module.decls, None).unwrap();
            assert!(pretty.contains("/*|"), "{pretty}");
        }
    }

    #[test]
    fn glsl_es3_swaps_bitwise_operators_and_loop_conditions() {
        let src = "precision highp float;uniform int I;uniform bool B;void main(){int a=I&3;bool c=B^^true;for(int i=0;i<I;i++)a+=i;gl_FragColor=vec4(a,c,0,0);}";
        let ops = |es3: bool| -> Vec<&'static str> {
            let mut m = parse_program(&[("common", ""), ("scene", src)]).unwrap();
            m.glsl_es3 = es3;
            let s = SearchState::new(m, true, false).unwrap();
            let mut v: Vec<&'static str> = s.a.operands.iter().map(|&n| match s.module.node(n) {
                Node::Binary { op, .. } => *op,
                _ => unreachable!(),
            }).collect();
            v.sort();
            v
        };
        assert_eq!(ops(false), vec!["^^"]);
        assert_eq!(ops(true), vec!["&", "<", "^^"]);
    }

    #[test]
    fn wgsl_float_constructor_literals_are_choices() {
        use crate::glsl::ast::Lang;
        use crate::glsl::program::parse_program_lang;
        let src = "var<private> h:vec3f;@compute @workgroup_size(1) fn c(){h=vec3f(1,h.x,-2.)+vec3(1,2,3)+vec3f(f32(4),1.5,0x10);}";
        let m = parse_program_lang(Lang::Wgsl, &[("common", ""), ("pass", src)], "").unwrap();
        let mut s = SearchState::new(m, true, true).unwrap();
        let check = |m: &Module| crate::wgsl::print::print_module(m, &m.decls, None, true).unwrap();
        // 1, -2. and f32's 4 (not the generic vec3's, not 1.5 or the hex)
        let ints: Vec<Id> = s.a.choices.iter().copied().filter(|&c| matches!(s.module.node(c), Node::Choice { options, hidden: true } if options.len() == 2 && matches!(s.module.node(options[0]), Node::Literal(l) if !l.is_float))).collect();
        assert_eq!(ints.len(), 3, "{}", check(&s.module));
        let p = check(&s.module);
        assert!(p.contains("vec3f(1,h.x,-2)") && p.contains("f32(4)") && p.contains("vec3(1,2,3)"), "{p}");
        for &c in &ints {
            crate::search::state::swap_choice(&mut s.module, c, 1);
        }
        let p = check(&s.module);
        assert!(p.contains("vec3f(1.,h.x,-2.)") && p.contains("f32(4.)") && p.contains("vec3(1,2,3)"), "{p}");
    }

    #[test]
    fn wgsl_select_returns() {
        use crate::glsl::ast::Lang;
        use crate::glsl::program::parse_program_lang;
        let src = "var<private> h:f32;
fn f(x:f32,y:f32)->f32{if(x<y){return x*2.;}return y;}
fn g(x:f32)->f32{if(x<1.){return h;}else{return x;}}
fn n(x:f32)->f32{if(x<1.){return 1.;}return 2.;}
fn s(x:f32)->f32{if(x<1.){h=x;return x;}return 2.*x;}
fn w(x:f32)->f32{if(x<1.){return f(x,x);}return x;}
@compute @workgroup_size(1) fn c(){h=f(h,1.)+g(h)+n(h)+s(h)+w(h);}
";
        let m = parse_program_lang(Lang::Wgsl, &[("common", ""), ("pass", src)], "").unwrap();
        let s = SearchState::new(m, true, true).unwrap();
        let check = |m: &Module| crate::wgsl::print::print_module(m, &m.decls, None, true).unwrap();
        let prints = alternative_prints_with(&s, &check, true);
        // f, g and w (a pure function's call): three choices; n's values are abstract, s writes
        assert_eq!(prints.len(), 8, "{prints:#?}");
        let all = prints.iter().find(|p| p.matches("select(").count() == 3).unwrap();
        assert!(all.contains("return select(y,x*2.,x<y);") && all.contains("return select(x,h,x<1.);") && all.contains("return select(x,f(x,x),x<1.);"), "{all}");
        assert!(!all.contains("select(2.") && !all.contains("select(2.*x"), "{all}");
        assert!(prints.iter().any(|p| !p.contains("select(")));
        // every print parses again
        for p in &prints {
            parse_program_lang(Lang::Wgsl, &[("common", ""), ("pass", p)], "").unwrap();
        }
    }

    #[test]
    fn glsl_statement_and_declaration_alternatives() {
        let src = "precision highp float;uniform vec4 V;
/*@ALTERNATIVE*/
vec4 g(vec4 t, vec4 p) {
 float b = p.w + t.w;
 if (b == 0.) return t;
 return vec4(mix(p.xyz, t.xyz, t.w / b), b);
}
/*@OR*/
vec4 g(vec4 t, vec4 p) {
 float b = p.w + t.w;
 return mix(vec4(mix(p.xyz, t.xyz, t.w / b), b), t, float(b == 0.));
}
/*@END_ALTERNATIVE*/
void main() {
 vec4 c = g(V, V.yxzw);
 /*@ALTERNATIVE*/
 gl_FragColor = c; /*@OR*/
 vec4 d = c.wzyx;
 gl_FragColor = d + d.x; /*@END_ALTERNATIVE*/
}
";
        use crate::glsl::minify::{minify_program, Program};
        let program = Program { lang: crate::glsl::ast::Lang::Glsl, substituted_letters: String::new(), script_names: vec![] };
        let sources = vec![("common".to_string(), String::new()), ("scene".to_string(), src.to_string())];
        let all = &crate::glsl::minify::PASSES[..];
        for m in [parse_program(&[("common", ""), ("scene", src)]).unwrap(), minify_program(&program, &sources, all, None, 1, false).unwrap()] {
            let s = SearchState::new(m, true, true).unwrap();
            let check = |m: &Module| crate::glsl::print::print_module(m, &m.decls, true).unwrap();
            let prints = alternative_prints(&s, &check);
            assert_eq!(prints.iter().collect::<HashSet<_>>().len(), 4, "{prints:#?}");
            assert!(prints.iter().any(|p| p.contains("float(b==0.)")), "{prints:#?}");
            let pretty = crate::glsl::print::print_module_pretty(&s.module, &s.module.decls, None).unwrap();
            assert!(pretty.contains("/*|"), "{pretty}");
        }
    }

    #[test]
    fn statement_alternatives_inside_a_block() {
        use crate::glsl::ast::Lang;
        use crate::glsl::minify::{minify_program, Program};
        // one statement each, alike but for the value: an expression alternative
        let src = "var<private> h:f32;@compute @workgroup_size(1) fn c(){
 /*@ALTERNATIVE*/
 var w = h * 2. - 1.; /*@OR*/
 var w = h / .5 - 1.; /*@END_ALTERNATIVE*/
 /*@ALTERNATIVE*/
 h = w; /*@OR*/
 h = w * 1.; /*@END_ALTERNATIVE*/
 /*@ALTERNATIVE*/
 var q = w; h += q; /*@OR*/
 h += w; h *= 1.5; /*@END_ALTERNATIVE*/
 h -= 1.;
}
";
        let src = src.replace(" h -= 1.;", " h -= max(h,
 /*@ALTERNATIVE*/
 1., /*@OR*/
 1.5, /*@END_ALTERNATIVE*/
 h);");
        let program = Program { lang: Lang::Wgsl, substituted_letters: "Q".into(), script_names: vec![] };
        let sources = vec![("common".to_string(), String::new()), ("pass".to_string(), src)];
        let m = minify_program(&program, &sources, &[], None, 1, false).unwrap();
        let s = SearchState::new(m, true, true).unwrap();
        let stmt = s.a.choices.iter().filter(|&&c| crate::glsl::ast::is_stmt_choice(&s.module, c)).count();
        assert_eq!((s.a.choices.len(), stmt), (4, 1));
        let check = |m: &Module| crate::wgsl::print::print_module(m, &m.decls, None, true).unwrap();
        let prints = alternative_prints(&s, &check);
        assert!(prints[0].ends_with("var q=w;h+=q;h-=max(h,1.,h);}") && prints[1].ends_with("h+=w;h*=1.5;h-=max(h,1.,h);}"), "{prints:#?}");
        // and through the passes
        let all = ["dce", "inline", "simplify", "inline-multi", "inline-locals", "reuse"];
        let m = minify_program(&program, &sources, &all, None, 1, false).unwrap();
        let s = SearchState::new(m, true, true).unwrap();
        for p in alternative_prints(&s, &check) {
            assert!(p.contains("h-=max(h,1"), "{p}");
        }
    }

    #[test]
    fn statement_alternative_errors() {
        use crate::glsl::ast::Lang;
        use crate::glsl::program::parse_program_lang;
        let err = |src: &str| parse_program_lang(Lang::Wgsl, &[("common", ""), ("pass", src)], "Q").unwrap_err();
        let entry = "@compute @workgroup_size(1) fn c(){}";
        // functions with different headers
        let e = err(&format!("/*@ALTERNATIVE*/
fn f(a:f32)->f32{{return a;}}
/*@OR*/
fn f(b:f32)->f32{{return b;}}
/*@END_ALTERNATIVE*/
{entry}"));
        assert!(e.contains("same header"), "{e}");
        // the code after an option declaring its name again
        let e = err(&format!("fn f(a:f32)->f32{{var x=a;
/*@ALTERNATIVE*/
var y=x;x+=y; /*@OR*/
x*=2.; /*@END_ALTERNATIVE*/
var y=x;return y;}}
{entry}"));
        assert!(e.contains("prints without braces"), "{e}");
        // an option's declaration clashing with the code around it
        let e = err(&format!("fn f(a:f32)->f32{{var x=a;
/*@ALTERNATIVE*/
return x; /*@OR*/
var x=2.;return x; /*@END_ALTERNATIVE*/
}}
{entry}"));
        assert!(e.contains("prints without braces"), "{e}");
        // an alternative between declarations of something else than functions
        let e = err(&format!("/*@ALTERNATIVE*/
const k = 1.; /*@OR*/
const k = 2.; /*@END_ALTERNATIVE*/
{entry}"));
        assert!(e.contains("whole functions"), "{e}");
        // an alternative of expressions with a comment inside
        let e = err(&format!("fn f(a:f32)->f32{{return a +
/*@ALTERNATIVE*/
1. /*@OR*/
2. // two
/*@END_ALTERNATIVE*/
;}}
{entry}"));
        assert!(e.contains("without comments"), "{e}");
    }

    #[test]
    fn shader_reorder_terms_are_term_groups() {
        use crate::glsl::ast::Lang;
        use crate::glsl::program::parse_program_lang;
        let src = "var<private> h:f32;@compute @workgroup_size(1) fn c(){\n var a=1.;\n h=(a\n  /*@REORDER*/\n  + a*2. /*@AND*/\n  - 3. /*@AND*/\n  + h /*@END_REORDER*/\n  )/2.;\n}\n";
        let m = parse_program_lang(Lang::Wgsl, &[("common", ""), ("pass", src)], "Q").unwrap();
        assert_eq!(m.term_groups.len(), 1);
        let mut s = SearchState::new(m, true, true).unwrap();
        let a = s.a.clone();
        assert_eq!(a.terms.len(), 1);
        assert!(a.operands.iter().all(|n| !a.terms[0].contains(n)));
        let text = |s: &SearchState| crate::wgsl::print::print_decls(&s.module, &s.module.decls, None);
        assert!(text(&s).contains("h=(a+a*2.-3.+h)/2.;"), "{}", text(&s));
        super::swap_terms(&mut s.module, a.terms[0][0], a.terms[0][1]);
        assert!(text(&s).contains("h=(a-3.+a*2.+h)/2.;"), "{}", text(&s));
        super::swap_terms(&mut s.module, a.terms[0][0], a.terms[0][2]);
        assert!(text(&s).contains("h=(a+h+a*2.-3.)/2.;"), "{}", text(&s));
    }

    #[test]
    fn pinned_and_kept_names() {
        use crate::glsl::ast::Lang;
        use crate::glsl::program::parse_program_lang;
        let src = "var<private> heat/*@NAME H*/:f32;var<private> cold_one/*@KEEP*/:f32;fn helper(v:f32)->f32{return v*2.;}@compute @workgroup_size(1) fn c(){\n for(var i=0;i<2;i++){heat+=helper(f32(i));}\n for(var i=0;i<3;i++){cold_one+=f32(i);}\n}\n";
        let m = parse_program_lang(Lang::Wgsl, &[("common", ""), ("pass", src)], "Q").unwrap();
        assert_eq!(m.pins.len(), 2);
        let mut s = SearchState::new(m, true, true).unwrap();
        s.pinned = std::sync::Arc::new([("heat".to_string(), "H".to_string()), ("v".to_string(), "v".to_string())].into_iter().collect());
        s.kept_names = std::sync::Arc::new(["cold_one".to_string()].into_iter().collect());
        s.keep_short = true;
        s.ungroup_locals();
        s.apply_names();
        let text = crate::wgsl::print::print_decls(&s.module, &s.module.decls, None);
        assert!(text.contains("var<private>H:f32;") && text.contains("cold_one:f32") && text.contains("(v:f32)"), "{text}");
        // both loops keep `i`, as written
        assert_eq!(text.matches("var i=0").count(), 2, "{text}");
    }

    #[test]
    fn argument_flips_where_exact() {
        use crate::glsl::print::print_decls;
        let src = "precision highp float;uniform vec3 V;uniform float T;float f(float x){return x;}void main(){float a=min(T,f(T)),b=max(V.x,T),c=dot(V,V.zyx),d=min(V,0.).x,e=distance(V,vec3(T));gl_FragColor=vec4(a,b,c,d+e);}";
        let mut m = parse_program(&[("common", ""), ("scene", src)]).unwrap();
        m.arg_flips = true;
        let mut s = SearchState::new(m, true, false).unwrap();
        // min(V, 0.): a vector and a float; the others have one type each
        assert_eq!(s.a.arg_flips.len(), 4);
        for &c in &s.a.arg_flips.clone() {
            super::flip_args(&mut s.module, c);
        }
        let text = print_decls(&s.module, &s.module.decls);
        assert!(text.contains("min(f(T),T)") && text.contains("max(T,V.x)") && text.contains("dot(V.zyx,V)") && text.contains("min(V,0.)") && text.contains("distance(vec3(T),V)"), "{text}");
        // the group moves: every min, max, dot, distance at once (none: one call each) and by argument
        assert!(crate::search::polish::arg_groups(&s).is_empty());
        let src = "fn f(a:f32,b:f32)->f32{return min(a,b)+min(a,2.)+min(b,a);}@compute @workgroup_size(1) fn c(){_=f(1.,2.);}";
        let mut m = crate::glsl::program::parse_program_lang(crate::glsl::ast::Lang::Wgsl, &[("common", ""), ("pass", src)], "").unwrap();
        m.arg_flips = true;
        let s = SearchState::new(m, true, false).unwrap();
        assert_eq!(s.a.arg_flips.len(), 3);
        let groups = crate::search::polish::arg_groups(&s);
        // all three; a first everywhere ([2]: a single, left out); b first; a second ([0, 1]); b second
        assert!(groups.contains(&vec![0, 1, 2]) && groups.contains(&vec![0, 1]), "{groups:?}");
        // without the setting: none
        let m = crate::glsl::program::parse_program_lang(crate::glsl::ast::Lang::Wgsl, &[("common", ""), ("pass", src)], "").unwrap();
        assert!(SearchState::new(m, true, false).unwrap().a.arg_flips.is_empty());
    }

    #[test]
    fn shared_statements_first_and_one_declaration_order() {
        use crate::glsl::print::print_decls;
        use crate::search::polish::{sort_decls, sort_runs};
        let src = "precision highp float;float P,Q,R;void f(){P+=1.;Q+=2.;}void g(){Q+=2.;R+=3.;}void main(){f();g();gl_FragColor=vec4(P,Q,R,1);}";
        for rule in [4, 5] {
            let mut s = SearchState::new(parse_program(&[("common", ""), ("scene", src)]).unwrap(), true, false).unwrap();
            sort_runs(&mut s, rule);
            let text = print_decls(&s.module, &s.module.decls);
            assert!(text.contains("void f(){Q+=2.;P+=1.;}void g(){Q+=2.;R+=3.;}"), "{rule}: {text}");
        }
        let src = "precision highp float;uniform float T;float g(float x){return x*T;}uniform float A;float f(float x){return g(x)+A;}void main(){gl_FragColor=vec4(f(T),g(T),0,1);}";
        let mut s = SearchState::new(parse_program(&[("common", ""), ("scene", src)]).unwrap(), true, false).unwrap();
        sort_decls(&mut s, 0);
        assert_eq!(
            print_decls(&s.module, &s.module.decls),
            "precision highp float;uniform float A,T;float g(float x){return x*T;}float f(float x){return g(x)+A;}void main(){gl_FragColor=vec4(f(T),g(T),0,1);}"
        );
        assert!(s.order_ok(0, s.module.decls.len()));
    }

    #[test]
    fn halves_where_exact() {
        use crate::glsl::print::print_decls;
        use crate::search::polish::{apply, Move};
        let src = "precision highp float;uniform vec3 V;uniform float T;uniform mat2 M;void main(){int i=int(T)/2;float a=T*.5,b=.25*T,c=T/2.,d=T*3.;vec3 v=V*.5;mat2 n=M/4.;gl_FragColor=vec4(v,a+b+c+d+float(i)+n[0].x);}";
        let mut m = parse_program(&[("common", ""), ("scene", src)]).unwrap();
        m.halves = true;
        let mut s = SearchState::new(m, true, true).unwrap();
        // T*.5, .25*T, T/2., V*.5, M/4.; not T*3. nor the int division
        assert_eq!(s.a.halves.len(), 5);
        assert_eq!(print_decls(&s.module, &s.module.decls), src);
        apply(&mut s, Move::Halves(true));
        let text = print_decls(&s.module, &s.module.decls);
        assert!(text.contains("a=T/2.,b=T/4.,c=T*.5,d=T*3.;vec3 v=V/2.;mat2 n=M*.25;"), "{text}");
        apply(&mut s, Move::Halves(false));
        assert_eq!(print_decls(&s.module, &s.module.decls), src);
        // WGSL: no matrix divided by a number
        let src = "@group(0)@binding(0) var<uniform> M:mat2x2f;fn f(x:f32)->f32{return x*.5+(x+1.)/8.;}fn g()->mat2x2f{return M*.5;}@compute @workgroup_size(1) fn c(){_=f(1.);_=g();}";
        let mut m = crate::glsl::program::parse_program_lang(crate::glsl::ast::Lang::Wgsl, &[("common", ""), ("pass", src)], "").unwrap();
        m.halves = true;
        let mut s = SearchState::new(m, true, true).unwrap();
        assert_eq!(s.a.halves.len(), 2);
        apply(&mut s, Move::Halves(true));
        let text = crate::wgsl::print::print_decls(&s.module, &s.module.decls, None);
        assert!(text.contains("return x/2.+(x+1.)*.125;") && text.contains("M*.5"), "{text}");
    }

    #[test]
    fn letter_moves_rename_everywhere_and_keep_fixed_names() {
        use crate::glsl::print::print_decls;
        let src = "precision highp float;uniform float T;float wave(float p){return sin(p*T);}void main(){float x=wave(1.);gl_FragColor=vec4(x,wave(x),0,1);}";
        let mut s = SearchState::new(parse_program(&[("common", ""), ("scene", src)]).unwrap(), true, false).unwrap();
        s.pinned = std::sync::Arc::new([("wave".to_string(), "w".to_string())].into_iter().collect());
        s.letter_moves = 1.0;
        s.ungroup_locals();
        s.apply_names();
        let before = print_decls(&s.module, &s.module.decls);
        let swaps = s.letter_swaps();
        // `w` is pinned: never moved; every used letter may go to any other free letter
        let w = 22;
        assert!(!swaps.is_empty() && swaps.iter().all(|&(p, q)| p != w && q != w), "{swaps:?}");
        // the used `a` to the unused `Z`: every `a` becomes `Z`
        assert_eq!(before, "precision highp float;uniform float a;float w(float b){return sin(b*a);}void main(){float a=w(1.);gl_FragColor=vec4(a,w(a),0,1);}");
        s.swap_letters(0, 51);
        s.verify().unwrap();
        let after = print_decls(&s.module, &s.module.decls);
        assert_eq!(after, "precision highp float;uniform float Z;float w(float b){return sin(b*Z);}void main(){float Z=w(1.);gl_FragColor=vec4(Z,w(Z),0,1);}");
        // back
        s.swap_letters(0, 51);
        s.apply_names();
        assert_eq!(print_decls(&s.module, &s.module.decls), before);
    }

    #[test]
    fn wgsl_runs_respect_barriers_and_pointers() {
        // independent: one run
        assert_eq!(wgsl_runs("var a=1.;var b=2.;h=a+b;"), vec![(0, 2)]);
        // a barrier splits the run
        assert_eq!(wgsl_runs("g[0]=1.;h=2.;workgroupBarrier();g[2]=3.;var a=4.;"), vec![(0, 2), (3, 5)]);
        // `w(&a)` writes a: it can't pass the read of a
        assert_eq!(wgsl_runs("var a=1.;var b=2.;w(&a);h=a;"), vec![(0, 2)]);
        // a pointer local may alias anything: its statements stay put
        assert_eq!(wgsl_runs("var a=1.;var b=2.;let p=&a;*p=3.;h=b;"), vec![(0, 2)]);
        // the script fills in the substituted letter: its statements stay put
        assert_eq!(wgsl_runs("var a=1.;var b=2.;Q[0]=a;h=b;"), vec![(0, 2)]);
    }

    #[test]
    fn wgsl_swizzles_skip_struct_fields() {
        use crate::glsl::ast::Lang;
        use crate::glsl::program::parse_program_lang;
        let src = "struct S{x:f32,q:f32}var<private> s:S;var<private> v:vec4f;@compute @workgroup_size(1) fn c(){v.x=s.x+v.y+v.ba.x+s.q;}";
        let m = parse_program_lang(Lang::Wgsl, &[("common", ""), ("pass", src)], "").unwrap();
        let s = SearchState::new(m, true, true).unwrap();
        let names: Vec<String> = s.a.swizzles.iter().map(|(n, _)| super::any_name(&s.module, *n).to_string()).collect();
        // `.x` is also a field name: left alone; stpq letters are no WGSL swizzle (`q` is a field)
        let mut names = names;
        names.sort();
        // `.ba` starts as xyzw letters
        assert_eq!(names, ["y", "zw"]);
        assert_eq!(s.a.field_sets, 2);
    }
}
