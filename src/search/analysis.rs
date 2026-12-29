//! What a search knows about its program from the start: the symbols, dependencies, runs and choices
//! its moves work on.

use crate::glsl::ast::{Id, Lang, Module, Node, is_uniform};
use crate::glsl::effects::walk;
use crate::glsl::parse::Result;
use crate::glsl::program::entry_numbers;
use crate::glsl::resolve::{Resolver, Symbol, is_entry, param_types};
use crate::search::choices::{FIELD_SETS, add_print_choices, field_set_count, is_swizzle_name, swappable_binaries};
use crate::search::edits::any_name;
use crate::search::given::conflicts;
use crate::search::inlines::{Link, add_links, find_links, in_links, printed_uses};
use crate::search::names::Holes;
use crate::search::printed::Layout;
use crate::search::runs::independent_runs;
use std::collections::{HashMap, HashSet};

/// The fixed part of a search state.
#[derive(Debug)]
pub struct Analysis {
    pub module_syms: Vec<Symbol>,
    pub locals: Vec<Symbol>,
    /// per module symbol: its interned parameter types if it is a function
    pub signature: Vec<Option<usize>>,
    /// per function (resolver order): the non-entry module symbols it references
    pub func_refs: Vec<Vec<usize>>,
    pub field_groups: Vec<Vec<Id>>,
    pub kept_fields: HashSet<String>,
    pub deps: HashMap<Id, Vec<Id>>,
    pub choices: Vec<Id>,
    /// the locals that may give way to their value, their symbols, and the nodes in the values
    pub links: Vec<Link>,
    pub link_locals: Vec<usize>,
    pub in_links: Vec<Vec<(u32, u32)>>,
    pub stmt_runs: Vec<(Id, usize, usize)>,
    /// the shaders' annotated `REORDER` groups: (block, its members' statements); the members stay
    /// contiguous and trade places whole
    pub forced: Vec<(Id, Vec<Vec<Id>>)>,
    /// WGSL statements with a condition: the optional parentheses (Module::cond_parens) are a
    /// choice
    pub has_conds: bool,
    /// the shaders' annotated `REORDER` groups of terms (ModuleInfo::term_groups, still whole)
    pub terms: Vec<Vec<Id>>,
    pub operands: Vec<Id>,
    pub comma_blocks: Vec<Id>,
    pub swizzles: Vec<(Id, Vec<u8>)>,
    /// each swizzle as written
    pub swizzle_text: Vec<String>,
    /// the module symbols the script names as `$name` (ModuleInfo::script_names), in its order
    pub script_syms: Vec<usize>,
    /// the holes (Holes) of the names renamed in the script: the module symbols of its `$name`s,
    /// then GLSL's uniforms and uniform blocks, and the fields; and each one's original as the
    /// script writes it (`$name`, the uniform's name, `.field`)
    pub uniform_holes: Vec<usize>,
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
    /// where the names go in the print, and the declarations' fixed part of it
    pub holes: Holes,
    /// per hole those that may not have its name (given.rs)
    pub conflicts: Vec<Vec<u32>>,
    pub layout: Layout,
}

impl Analysis {
    /// The analysis of a program, which gets its print choices first (see SearchState::new); and the
    /// module symbols the search names, ranked by use.
    pub fn new(module: &mut Module, search: bool, print_choices: bool) -> Result<(Analysis, Vec<usize>)> {
        let wgsl = module.lang == Lang::Wgsl;
        let forced = take_marks(module);
        let linked = if search && print_choices { add_links(module) } else { vec![] };
        let (comma_blocks, swizzles) = if print_choices { add_print_choices(module) } else { (vec![], vec![]) };
        let swizzle_text: Vec<String> = swizzles.iter().map(|(mbr, _)| any_name(module, *mbr).to_string()).collect();
        for (mbr, idx) in &swizzles {
            let new: String = idx.iter().map(|&k| FIELD_SETS[0].as_bytes()[k as usize] as char).collect();
            if let Node::Member { name, .. } = module.node_mut(*mbr) {
                *name = new;
            }
        }
        let decls = module.decls.clone();
        let r = Resolver::new(module, &decls)?;
        let m = &*module;
        let links = find_links(m, &linked, &r.locals);
        let in_links = in_links(m, &links);
        // (a name's uses for its rank: those in values that don't print yet aren't)
        let uses = |nodes: &[Id]| printed_uses(&in_links, nodes);
        let (script_syms, mut uniform_holes, mut uniform_original) = script_names(m, &r)?;
        let mut module_rank: Vec<usize> =
            (0..r.module_syms.len()).filter(|&k| !is_entry(&r.module_syms[k].name) && !script_syms.contains(&k)).collect();
        module_rank.sort_by_key(|&k| std::cmp::Reverse(uses(&r.module_syms[k].nodes)));
        let signature = signatures(m, &r);

        // the script may replace a substituted letter with a `$name` (INCENDIUM's buffers): a function that
        // uses one keeps its locals off every `$name`'s name
        let functions: Vec<Id> = m.decls.iter().copied().filter(|&d| matches!(m.node(d), Node::Function { .. })).collect();
        let uses_substituted = |f: Id| {
            !m.info.substituted_letters.is_empty()
                && walk(m, f).into_iter().any(
                    |n| matches!(m.node(n), Node::Ident { name } if name.len() == 1 && m.info.substituted_letters.contains(name.as_str())),
                )
        };
        let mut local_ranks: Vec<Vec<usize>> = Vec::new();
        let mut func_refs = Vec::new();
        for (fk, (locals, used)) in r.functions.iter().enumerate() {
            let mut used = used.clone();
            if uses_substituted(functions[fk]) {
                used.extend(script_syms.iter().copied());
            }
            let mut rank = locals.clone();
            rank.sort_by_key(|&k| std::cmp::Reverse(uses(&r.locals[k].nodes)));
            local_ranks.push(rank);
            let mut refs: Vec<usize> = used.iter().copied().filter(|&k| !is_entry(&r.module_syms[k].name)).collect();
            refs.sort_unstable();
            func_refs.push(refs);
        }
        let name_groups = groups_by_name(&r, &local_ranks, uses);
        let (kept_fields, field_groups) = fields_by_name(m, &r, uses);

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

        let deps = dependencies(m, &r);
        let link_uses: HashSet<Id> = links.iter().flat_map(|l| &l.uses).map(|u| u.choice).collect();
        let choices = m
            .decls
            .iter()
            .flat_map(|&d| walk(m, d))
            .filter(|n| matches!(m.node(*n), Node::Choice { .. }) && !link_uses.contains(n))
            .collect();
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

        let holes = Holes::new(m, &r.module_syms, &r.locals, &field_groups, &signature);
        if !wgsl {
            for (g, nodes) in field_groups.iter().enumerate() {
                uniform_holes.push(holes.field(g));
                uniform_original.push(format!(".{}", any_name(m, nodes[0])));
            }
        }
        for (e, number) in m.info.entries.iter().zip(entry_numbers(m)) {
            let name = format!("${}", e.written);
            if m.info.script_names.contains(&e.written) && !uniform_original.contains(&name) {
                uniform_holes.push(holes.entry + number);
                uniform_original.push(name);
            }
        }
        let conflicts = if search {
            let all: Vec<(Id, &[usize], bool)> =
                functions.iter().zip(&func_refs).map(|(&f, refs)| (f, &refs[..], uses_substituted(f))).collect();
            conflicts(m, &r, &holes, &all, &signature, &field_groups)
        } else {
            vec![Vec::new(); holes.entry]
        };
        let a = Analysis {
            holes,
            conflicts,
            layout: Layout::new(m),
            module_syms: r.module_syms.clone(),
            locals: r.locals.clone(),
            signature,
            func_refs,
            field_groups,
            kept_fields,
            deps,
            choices,
            link_locals: (0..r.locals.len()).filter(|&k| links.iter().any(|l| l.decl == r.locals[k].decl())).collect(),
            in_links,
            links,
            stmt_runs,
            forced,
            has_conds: wgsl
                && search
                && m.decls
                    .iter()
                    .flat_map(|&d| walk(m, d))
                    .any(|n| matches!(m.node(n), Node::If { .. } | Node::While { .. } | Node::Switch { .. })),
            terms,
            operands,
            comma_blocks,
            swizzles,
            swizzle_text,
            script_syms,
            uniform_holes,
            uniform_original,
            original,
            labels,
            overload: !wgsl,
            field_sets: field_set_count(m.lang),
            local_order: local_ranks,
            name_groups,
        };
        Ok((a, module_rank))
    }
}

/// The module symbols the script names, those renamed in it, and these ones' originals (Analysis::script_syms,
/// uniform_holes, uniform_original; the fields come later).
fn script_names(m: &Module, r: &Resolver) -> Result<(Vec<usize>, Vec<usize>, Vec<String>)> {
    // the names the script uses: its `$name`s (named first, in apply_names, so they get one
    // letter each), then GLSL's uniforms and blocks (`` `name` `` in the script)
    let mut script_syms: Vec<usize> = Vec::new();
    for n in m.info.script_names.iter().filter(|n| !m.info.entries.iter().any(|e| e.written == **n)) {
        let k = r.module_syms.iter().position(|s| s.name == *n).ok_or(format!("the script's ${n} is not a module-scope shader name"))?;
        script_syms.push(k);
    }
    let mut uniform_original: Vec<String> = script_syms.iter().map(|&k| format!("${}", r.module_syms[k].name)).collect();
    let mut uniform_holes = script_syms.clone();
    if m.lang == Lang::Glsl {
        for k in (0..r.module_syms.len()).filter(|&k| in_script(m, r.module_syms[k].decl())) {
            uniform_holes.push(k);
            uniform_original.push(r.module_syms[k].name.clone());
        }
    }
    Ok((script_syms, uniform_holes, uniform_original))
}

/// Whether the script may look a module declaration's name up: a uniform or a uniform block.
fn in_script(m: &Module, d: Id) -> bool {
    match m.node(d) {
        Node::VarDecl { kind, .. } => is_uniform(kind),
        Node::UniformBlock { .. } => true,
        _ => false,
    }
}

/// Per module symbol the number of its parameter types if it is a function (Analysis::signature).
fn signatures(m: &Module, r: &Resolver) -> Vec<Option<usize>> {
    let mut sig_ids: HashMap<Vec<String>, usize> = HashMap::new();
    r.module_syms
        .iter()
        .map(|s| {
            matches!(m.node(s.decl()), Node::Function { .. }).then(|| {
                let sig = param_types(m, s.decl());
                let n = sig_ids.len();
                *sig_ids.entry(sig).or_insert(n)
            })
        })
        .collect()
}

/// The locals grouped by their names in the source (Analysis::name_groups).
fn groups_by_name(r: &Resolver, local_ranks: &[Vec<usize>], uses: impl Fn(&[Id]) -> usize) -> Vec<Vec<(usize, usize)>> {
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
    let group_uses = |g: &Vec<(usize, usize)>| g.iter().map(|&(_, k)| uses(&r.locals[k].nodes)).sum::<usize>();
    local_groups.sort_by_key(|g| std::cmp::Reverse(group_uses(g)));
    local_groups
}

/// The names of the struct fields that stay as they are, and the other fields' nodes, grouped by name
/// (Analysis::kept_fields, field_groups).
fn fields_by_name(m: &Module, r: &Resolver, uses: impl Fn(&[Id]) -> usize) -> (HashSet<String>, Vec<Vec<Id>>) {
    // struct fields by name, ranked by use; swizzle-like names stay
    let mut field_names: Vec<String> = Vec::new();
    let mut field_nodes: HashMap<String, Vec<Id>> = HashMap::new();
    for &d in &m.decls {
        if let Some(members) = m.fields(d) {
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
            && let Some(v) = field_nodes.get_mut(name)
        {
            v.push(e);
        }
    }
    let mut field_groups: Vec<Vec<Id>> = field_names.iter().filter(|f| !kept_fields.contains(*f)).map(|f| field_nodes[f].clone()).collect();
    field_groups.sort_by_key(|g| std::cmp::Reverse(uses(g)));
    (kept_fields, field_groups)
}

/// Per declaration those that must come before it (Analysis::deps).
fn dependencies(m: &Module, r: &Resolver) -> HashMap<Id, Vec<Id>> {
    let owner: HashMap<Id, Id> = m.decls.iter().flat_map(|&d| m.declared(d).into_iter().map(move |v| (v, d))).collect();
    let mut node_decl: HashMap<Id, Id> = HashMap::new();
    for s in &r.module_syms {
        for &n in &s.nodes {
            node_decl.insert(n, owner[&s.decl()]);
        }
    }
    let mut deps = HashMap::new();
    for &d in &m.decls {
        let mut refs: Vec<Id> = Vec::new();
        // WGSL: any module-scope order is valid
        if m.lang == Lang::Glsl && !matches!(m.node(d), Node::Precision { .. }) {
            for n in walk(m, d) {
                if let Some(&x) = node_decl.get(&n)
                    && x != d
                    && !refs.contains(&x)
                {
                    refs.push(x);
                }
            }
        }
        deps.insert(d, refs);
    }
    keep_precisions(m, &mut deps);
    keep_block_order(m, &mut deps);
    deps
}

/// The uniform blocks of a part stay in their order: their indices may go by it.
fn keep_block_order(m: &Module, deps: &mut HashMap<Id, Vec<Id>>) {
    let blocks: Vec<Id> = m.decls.iter().copied().filter(|&d| matches!(m.node(d), Node::UniformBlock { .. })).collect();
    for (k, &d) in blocks.iter().enumerate() {
        let before = blocks[..k].iter().rev().find(|&&b| m.section(b) == m.section(d));
        deps.get_mut(&d).unwrap().extend(before);
    }
}

/// A default precision (`precision highp sampler3D;`) holds from where it stands on: the declarations
/// of its shader that name a type of its kind stay on the side of it they are on.
fn keep_precisions(m: &Module, deps: &mut HashMap<Id, Vec<Id>>) {
    let kind_of = |ty: Id| match m.node(ty) {
        Node::Type { name, .. } => precision_kind(name),
        _ => None,
    };
    for (at, &p) in m.decls.iter().enumerate() {
        let Node::Precision { ty, .. } = m.node(p) else { continue };
        let kind = kind_of(*ty);
        for (k, &d) in m.decls.iter().enumerate() {
            if k == at || m.section(d) != m.section(p) || !walk(m, d).into_iter().any(|n| kind_of(n).is_some() && kind_of(n) == kind) {
                continue;
            }
            let (first, then) = if at < k { (p, d) } else { (d, p) };
            let needed = deps.get_mut(&then).unwrap();
            if !needed.contains(&first) {
                needed.push(first);
            }
        }
    }
}

/// The type whose default precision a GLSL type has: float, int, or the sampler itself.
fn precision_kind(name: &str) -> Option<&str> {
    let name = name.split('[').next().unwrap();
    if name.contains("sampler") {
        return Some(name);
    }
    if name == "float" || name.starts_with("vec") || name.starts_with("mat") {
        return Some("float");
    }
    (matches!(name, "int" | "uint") || name.starts_with("ivec") || name.starts_with("uvec")).then_some("int")
}

/// Takes the annotated `REORDER` marks (Node::Mark) out of every block; returns the groups, as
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
    if m.info.term_groups.is_empty() {
        return vec![];
    }
    let live: HashSet<Id> = m.decls.iter().flat_map(|&d| walk(m, d)).collect();
    let op = |b: Id| match m.node(b) {
        Node::Binary { op, .. } => *op,
        _ => "",
    };
    m.info
        .term_groups
        .iter()
        .filter(|g| {
            g.iter().all(|b| live.contains(b))
                && (g.iter().all(|&b| matches!(op(b), "+" | "-")) || g.iter().all(|&b| op(b) == "*"))
                && g.windows(2).all(|w| matches!(m.node(w[1]), Node::Binary { left, .. } if *left == w[0]))
        })
        .cloned()
        .collect()
}
