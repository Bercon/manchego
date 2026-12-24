//! Clone naming (docs/EXPERIMENTS.md, Names): the locals grouped by where the code repeats, without the
//! cost function.
//!
//! The state's program is printed with every local that the search names as a placeholder of
//! its own, every other name as it is (module names, fields, the locals whose names are fixed).
//! In the token stream the placeholders are masked, so two runs of tokens are equal when their
//! code is equal up to the locals' names: parameterized clones (Baker's p-strings; type-2 clones
//! in clone detection). It works on the printed text, not on tree nodes, because that is what
//! Brotli copies: a clone may span parts of two statements, and two different trees may print
//! alike.
//!
//! Every pair of equal runs of K tokens links the locals at the same offsets. A run with n
//! copies weighs 1/(n-1) per pair, so code repeated twenty times doesn't drown the rest. The
//! locals are then clustered agglomeratively: the two clusters joined by the most weight merge,
//! unless a function has a local in both. Each cluster becomes a local group, which takes one
//! name in all its functions (SearchState::apply_names), so the copies print alike.
//!
//! With a generator the link weights are scaled by random factors (0.5-1.5): another seed,
//! another clustering, for the search's restarts.

use super::state::SearchState;
use crate::glsl::program::{split_program, PrintMode};
use crate::rng::Rng;
use std::collections::{BTreeMap, HashMap};

/// The length of the equal runs that link locals, in tokens. 4 merges too much, 8 too little
/// (INCENDIUM, docs/EXPERIMENTS.md).
pub const K: usize = 6;

/// Equal runs with more copies than this link each copy to the next MAX_COPIES only.
const MAX_COPIES: usize = 64;

/// The printed program's tokens: identifiers, numbers and single punctuation characters.
fn tokens(code: &str) -> Vec<&str> {
    let b = code.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        let start = i;
        if c.is_ascii_alphabetic() || c == b'_' {
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
        } else if c.is_ascii_digit() || (c == b'.' && b.get(i + 1).is_some_and(|d| d.is_ascii_digit())) {
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'.') {
                i += 1;
            }
        } else {
            i += code[i..].chars().next().map_or(1, |ch| ch.len_utf8());
        }
        out.push(&code[start..i]);
    }
    out
}

/// Whether the search may name this local: not pinned, not kept, not a one-letter name kept as
/// written.
fn movable(state: &SearchState, name: &str) -> bool {
    !(state.pinned.contains_key(name) || state.kept_names.contains(name) || (state.keep_short && name.len() == 1))
}

/// The links between the movable locals: (sym, sym) -> weight, sym < sym, two functions. With
/// `short`, the one-letter names keep_short_names keeps count as movable too (partners).
pub fn links(state: &SearchState, func_of: &[usize], k: usize, rand: Option<&mut Rng>, short: bool) -> BTreeMap<(usize, usize), f64> {
    let a = &state.a;
    let mut s = state.clone();
    s.apply_names();
    let mut placeholder: HashMap<String, usize> = HashMap::new();
    for (sym, local) in a.locals.iter().enumerate() {
        let name = &local.name;
        let free = movable(state, name) || (short && !state.pinned.contains_key(name) && !state.kept_names.contains(name));
        if func_of[sym] == usize::MAX || !free {
            continue;
        }
        let name = format!("L{sym}_");
        for &node in &local.nodes {
            s.module.set_name(node, &name);
        }
        placeholder.insert(name, sym);
    }
    let parts = split_program(&mut s.module, PrintMode::Fast, None).expect("print");
    // the stream: token ids, a masked local is id 0 and remembers its symbol; parts are apart
    let mut ids: HashMap<&str, u32> = HashMap::new();
    let mut stream: Vec<u32> = Vec::new();
    let mut local: Vec<usize> = Vec::new();
    for (p, code) in parts.iter().enumerate() {
        for t in tokens(code) {
            match placeholder.get(t) {
                Some(&sym) => {
                    stream.push(0);
                    local.push(sym);
                }
                None => {
                    let n = ids.len() as u32 + 2;
                    stream.push(*ids.entry(t).or_insert(n));
                    local.push(usize::MAX);
                }
            }
        }
        stream.push(1_000_000 + p as u32); // a part boundary matches nothing
        local.push(usize::MAX);
    }
    let mut runs: HashMap<&[u32], Vec<usize>> = HashMap::new();
    for i in 0..stream.len().saturating_sub(k - 1) {
        let run = &stream[i..i + k];
        if run.contains(&0) && run.iter().all(|&t| t < 1_000_000) {
            runs.entry(run).or_default().push(i);
        }
    }
    let mut runs: Vec<(&[u32], Vec<usize>)> = runs.into_iter().filter(|(_, at)| at.len() > 1).collect();
    runs.sort(); // deterministic
    let mut w: BTreeMap<(usize, usize), f64> = BTreeMap::new();
    for (run, at) in &runs {
        let offsets: Vec<usize> = (0..k).filter(|&o| run[o] == 0).collect();
        let share = 1.0 / (at.len() - 1).min(MAX_COPIES) as f64;
        for x in 0..at.len() {
            for y in x + 1..at.len().min(x + 1 + MAX_COPIES) {
                for &o in &offsets {
                    let (u, v) = (local[at[x] + o], local[at[y] + o]);
                    if func_of[u] != func_of[v] {
                        *w.entry((u.min(v), u.max(v))).or_insert(0.0) += share;
                    }
                }
            }
        }
    }
    if let Some(r) = rand {
        for x in w.values_mut() {
            *x *= 0.5 + r.f64();
        }
    }
    w
}

/// The local's function per local symbol (usize::MAX: none).
fn functions(state: &SearchState) -> Vec<usize> {
    let mut func_of = vec![usize::MAX; state.a.locals.len()];
    for (f, locals) in state.a.local_order.iter().enumerate() {
        for &sym in locals {
            func_of[sym] = f;
        }
    }
    func_of
}

/// The local groups by clones: the fixed locals keep their groups by source name, the movable
/// ones are clustered by their links; all groups ranked by uses.
pub fn clone_groups(state: &SearchState, rand: Option<&mut Rng>) -> Vec<Vec<(usize, usize)>> {
    let a = &state.a;
    let func_of = functions(state);
    let w = links(state, &func_of, K, rand, false);
    let mut groups: Vec<Vec<(usize, usize)>> = Vec::new();
    for g in &a.name_groups {
        let fixed: Vec<(usize, usize)> = g.iter().copied().filter(|&(_, sym)| !movable(state, &a.locals[sym].name)).collect();
        if !fixed.is_empty() {
            groups.push(fixed);
        }
    }
    // the movable locals' clusters: members and functions, merged by most weight between them
    let mut cluster: Vec<usize> = (0..a.locals.len()).collect();
    let mut members: Vec<Vec<usize>> = (0..a.locals.len()).map(|s| vec![s]).collect();
    loop {
        let mut between: BTreeMap<(usize, usize), f64> = BTreeMap::new();
        for (&(u, v), &x) in &w {
            let (cu, cv) = (cluster[u], cluster[v]);
            if cu != cv {
                *between.entry((cu.min(cv), cu.max(cv))).or_insert(0.0) += x;
            }
        }
        let mut order: Vec<((usize, usize), f64)> = between.into_iter().collect();
        order.sort_by(|p, q| q.1.partial_cmp(&p.1).unwrap().then(p.0.cmp(&q.0)));
        let merge = order.into_iter().map(|(c, _)| c).find(|&(cu, cv)| {
            !members[cu].iter().any(|&s| members[cv].iter().any(|&t| func_of[s] == func_of[t]))
        });
        let Some((cu, cv)) = merge else { break };
        let moved = std::mem::take(&mut members[cv]);
        for &s in &moved {
            cluster[s] = cu;
        }
        members[cu].extend(moved);
    }
    for (c, m) in members.iter().enumerate() {
        let m: Vec<(usize, usize)> = m
            .iter()
            .copied()
            .filter(|&s| cluster[s] == c && func_of[s] != usize::MAX && movable(state, &a.locals[s].name))
            .map(|s| (func_of[s], s))
            .collect();
        if !m.is_empty() {
            groups.push(m);
        }
    }
    let uses = |g: &Vec<(usize, usize)>| g.iter().map(|&(_, s)| crate::search::inlines::printed_uses(&a.in_links, &a.locals[s].nodes)).sum::<usize>();
    groups.sort_by_key(|g| std::cmp::Reverse(uses(g)));
    groups
}

/// The script's clone partners: per variable, the variables at the same offsets of equal runs of
/// K tokens in the script's name template (its holes `$MJk$` masked), strongest first, at most 8.
/// The same weighing as links(): a run with n copies weighs 1/(n-1) per pair.
pub fn js_partners(template: &str, vars: usize) -> Vec<Vec<usize>> {
    // the template's tokens, a hole as Err(variable)
    let mut toks: Vec<Result<&str, usize>> = Vec::new();
    let mut rest = template;
    while let Some(i) = rest.find("$MJ") {
        toks.extend(tokens(&rest[..i]).into_iter().map(Ok));
        let after = &rest[i + 3..];
        let Some(end) = after.find('$') else { break };
        match after[..end].parse::<usize>() {
            Ok(k) if k < vars => toks.push(Err(k)),
            _ => toks.push(Ok("$")),
        }
        rest = &after[end + 1..];
    }
    toks.extend(tokens(rest).into_iter().map(Ok));
    // (in order: the sum of a pair's shares depends on it in its last bits, and with it which of two
    // partners is the stronger)
    let mut runs: BTreeMap<Vec<&str>, Vec<usize>> = BTreeMap::new();
    for at in 0..toks.len().saturating_sub(K - 1) {
        let w = &toks[at..at + K];
        if !w.iter().any(|t| t.is_err()) {
            continue;
        }
        runs.entry(w.iter().map(|t| t.unwrap_or("$")).collect()).or_default().push(at);
    }
    let mut weight: BTreeMap<(usize, usize), f64> = BTreeMap::new();
    for copies in runs.values().filter(|c| c.len() > 1) {
        let wt = 1.0 / (copies.len() - 1) as f64;
        for (i, &x) in copies.iter().enumerate() {
            for &y in copies.iter().skip(i + 1).take(MAX_COPIES) {
                for o in 0..K {
                    if let (Err(v), Err(w)) = (toks[x + o], toks[y + o])
                        && v != w
                    {
                        *weight.entry((v.min(w), v.max(w))).or_default() += wt;
                    }
                }
            }
        }
    }
    let mut out: Vec<Vec<(usize, f64)>> = vec![Vec::new(); vars];
    for (&(v, w), &wt) in &weight {
        out[v].push((w, wt));
        out[w].push((v, wt));
    }
    out.into_iter()
        .map(|mut p| {
            p.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
            p.into_iter().take(8).map(|x| x.0).collect()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glsl::ast::Lang;
    use crate::glsl::program::parse_program_lang;

    #[test]
    fn tokens_of_printed_code() {
        assert_eq!(tokens("var b=vec3i(g)+.5;x.yz-=1e3"), vec!["var", "b", "=", "vec3i", "(", "g", ")", "+", ".5", ";", "x", ".", "yz", "-", "=", "1e3"]);
    }

    /// The partners of the examples' variables come in one order: the search picks from them by place.
    #[test]
    fn partners_are_the_same_each_time() {
        use crate::build::{prepare, setup_search, Options};
        for example in ["highway_4k", "core_critical"] {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples").join(example).join("manchego.yaml");
            let project = crate::project::Project::load(&path).unwrap();
            let o = Options { log_passes: false, ..Options::default() };
            let p = prepare(&project, &o).unwrap();
            let start = setup_search(p.state.clone(), &p.src, p.rename, p.clone_names, &o).unwrap().start;
            let script = start.script.as_ref().unwrap();
            for _ in 0..200 {
                assert_eq!(js_partners(&script.template, script.names.len()), *start.js_partners, "{example}");
            }
        }
    }

    #[test]
    fn copies_share_names() {
        // the same code with other names in two functions; a third function unlike them
        let src = "@group(0) @binding(0) var<storage,read_write> buf:array<f32>;\
            fn first(index:u32)->f32{var total=buf[index]*2.+buf[index+1];var other=total*total;return other-total;}\
            fn second(where_:u32)->f32{var sum=buf[where_]*2.+buf[where_+1];var tmp=sum*sum;return tmp-sum;}\
            fn third(q:f32)->f32{var z=q;return sin(z)*3.;}\
            @compute @workgroup_size(1) fn c(){buf[0]=first(1)+second(2)+third(3.);}";
        let m = parse_program_lang(Lang::Wgsl, &[("common", ""), ("pass", src)], "Q").unwrap();
        let mut s = SearchState::new(m, true, true).unwrap();
        s.ungroup_locals();
        s.local_groups = std::sync::Arc::new(clone_groups(&s, None));
        s.apply_names();
        let text = crate::wgsl::print::print_decls(&s.module, &s.module.decls, None);
        let body = |f: &str| {
            let at = text.find(&format!("fn {f}(")).unwrap_or_else(|| panic!("{f}: {text}"));
            let open = at + text[at..].find('(').unwrap();
            text[open..open + text[open..].find('}').unwrap()].to_string()
        };
        // the two copies print alike: function names differ, nothing else
        let fns: Vec<&str> = text.split("fn ").skip(1).filter(|f| f.contains("*2.+")).map(|f| f.split('(').next().unwrap()).collect();
        assert_eq!(fns.len(), 2, "{text}");
        assert_eq!(body(fns[0]), body(fns[1]), "{text}");
        // a seed gives a valid grouping too: no function twice in a group, every local once
        let mut r = Rng::new(7);
        let g = clone_groups(&s, Some(&mut r));
        let mut seen = std::collections::HashSet::new();
        for grp in &g {
            let mut fs: Vec<usize> = grp.iter().map(|m| m.0).collect();
            fs.sort();
            fs.dedup();
            assert_eq!(fs.len(), grp.len());
            for m in grp {
                assert!(seen.insert(m.1));
            }
        }
        assert_eq!(seen.len(), s.a.local_order.iter().map(|l| l.len()).sum::<usize>());
    }
}
