//! The shader parts (common, then the programs) as one module (parse_program) and back
//! (split_program), and the short names the renaming hands out.

use crate::glsl::ast::{EntryPoint, Id, Lang, Module, ModuleInfo, Node, Section, tree_eq};
use crate::glsl::parse::{Result, Scope, parse_part, preprocess, settle_local_structs};
use crate::glsl::print::{print_decls, print_module, print_module_pretty};
use crate::glsl::resolve::is_taken;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

/// The parts (name, source) as one module: part 0 is common, then the programs. The main of
/// every program after the first is called main_<part name> inside the module; each
/// declaration remembers its part.
#[cfg(test)]
pub fn parse_program(sources: &[(&str, &str)]) -> Result<Module> {
    parse_program_lang(Lang::Glsl, sources, "")
}

/// The shader stage attribute of a WGSL entry point.
fn wgsl_stage(m: &Module, d: Id) -> Option<&'static str> {
    let Node::Function { attrs, .. } = m.node(d) else { return None };
    ["@compute", "@vertex", "@fragment"].into_iter().find(|a| attrs.contains(a))
}

/// A WGSL function with a shader stage attribute: an entry point of its part.
pub fn is_wgsl_entry(m: &Module, d: Id) -> bool {
    wgsl_stage(m, d).is_some()
}

/// The short names the entry points print with, by number: per entry point (ModuleInfo::entries) the
/// number of its name. Those the script gives one name share it, those of one module don't, and
/// otherwise there are as few as can be: one, if every module has one entry point.
pub fn entry_numbers(m: &Module) -> Vec<usize> {
    let entries = &m.info.entries;
    let named = |k: usize| m.info.script_names.contains(&entries[k].written);
    // the entry points printed alike, by the first of them
    let first = |k: usize| if named(k) { entries.iter().position(|e| e.written == entries[k].written).unwrap() } else { k };
    let mut parts: Vec<Vec<Section>> = Vec::new();
    let mut numbers: Vec<usize> = Vec::with_capacity(entries.len());
    for k in 0..entries.len() {
        let number = if first(k) < k {
            numbers[first(k)]
        } else {
            let own: Vec<Section> = (k..entries.len()).filter(|&j| first(j) == k).map(|j| entries[j].section).collect();
            let free = parts.iter().position(|taken| own.iter().all(|s| !taken.contains(s))).unwrap_or(parts.len());
            parts.resize(parts.len().max(free + 1), Vec::new());
            parts[free].extend(own);
            free
        };
        numbers.push(number);
    }
    numbers
}

/// The number of an entry point's name (entry_numbers) by its name in the module.
pub fn entry_number(m: &Module, name: &str) -> usize {
    m.info.entries.iter().position(|e| e.name == name).map_or(0, |k| entry_numbers(m)[k])
}

/// The entry points against the script's names (ModuleInfo::script_names): a pipeline without an
/// `entryPoint` takes its module's only one of the stage.
pub fn check_entry_points(m: &Module) -> Result<()> {
    let named = |e: &EntryPoint| m.info.script_names.contains(&e.written);
    for (k, e) in m.info.entries.iter().enumerate() {
        if named(e) && m.decls.iter().any(|&d| m.name(d) == Some(&e.written)) {
            return Err(format!("the script's '{}' is an entry point and another declaration: give each a name of its own", e.written));
        }
        let stage = |e: &EntryPoint| m.decls.iter().find(|&&d| m.name(d) == Some(&e.name)).and_then(|&d| wgsl_stage(m, d));
        let other = m.info.entries.iter().enumerate().find(|(j, o)| *j != k && o.section == e.section && stage(o) == stage(e));
        if let (false, Some((_, o))) = (named(e), other) {
            let (part, other, name) = (part_name(m, e.section), &o.written, &e.written);
            let stage = stage(e).unwrap();
            return Err(format!(
                "{part}: '{other}' and '{name}' are both {stage}, and the script names no '{name}' (entryPoint: '{name}', elsewhere `${name}`)"
            ));
        }
    }
    Ok(())
}

/// A marker's argument: a small integer literal.
fn marker_number(m: &Module, a: Id) -> Option<u32> {
    match m.node(a) {
        Node::Literal(l) => l.value.int_string().parse::<u32>().ok(),
        _ => None,
    }
}

/// The two numbers of a marker statement `name(g, i);` (annotations::shader_marks).
fn marker(m: &Module, s: Id, name: &str) -> Option<(u32, u32)> {
    let Node::CallStmt { call } = m.node(s) else { return None };
    let Node::Call { callee, args } = m.node(*call) else { return None };
    if m.type_name(*callee) != name || args.len() != 2 {
        return None;
    }
    Some((marker_number(m, args[0])?, marker_number(m, args[1])?))
}

/// `__mark__(g, i);` statements (annotations::shader_marks) to Node::Mark.
fn convert_marks(m: &mut Module) {
    for id in 0..m.nodes.len() as Id {
        if let Some((group, index)) = marker(m, id, "__mark__") {
            m.nodes[id as usize] = Node::Mark { group, index };
        }
    }
}

/// A `__alt__(g, i);` statement (annotations::shader_marks' statement alternatives): (g, i).
fn alt_mark(m: &Module, s: Id) -> Option<(u32, u32)> {
    marker(m, s, "__alt__")
}

/// Each statement alternative, `__alt__(g, 0); a.. __alt__(g, 1); b.. __alt__(g, n);` in one
/// block, to a statement Choice of the Blocks {a..}, {b..}, ... (outer groups first: an inner
/// group moves into its option and is found there next).
fn convert_alts(m: &mut Module, part: &str) -> Result<()> {
    loop {
        let found = (0..m.nodes.len() as Id).find_map(|b| {
            let Node::Block { stmts, .. } = m.node(b) else { return None };
            stmts.iter().position(|&s| alt_mark(m, s).is_some()).map(|k| (b, k))
        });
        let Some((b, k)) = found else { return Ok(()) };
        let Node::Block { stmts, .. } = m.node(b) else { unreachable!() };
        let stmts = stmts.clone();
        let (g, i) = alt_mark(m, stmts[k]).unwrap();
        let bad = || format!("{part}: a statement #alternative opens and closes in one block, between whole statements");
        if i != 0 {
            return Err(bad());
        }
        let mut options = Vec::new();
        let mut cur = Vec::new();
        let mut next = 1;
        let mut end = None;
        for (j, &s) in stmts.iter().enumerate().skip(k + 1) {
            match alt_mark(m, s) {
                Some((g2, i2)) if g2 == g => {
                    if i2 != next {
                        return Err(bad());
                    }
                    next += 1;
                    options.push(m.add(Node::Block { stmts: std::mem::take(&mut cur), comma: false }));
                    // the last boundary closes the group unless another of its boundaries follows
                    if !stmts[j + 1..].iter().any(|&x| alt_mark(m, x).is_some_and(|(g3, _)| g3 == g)) {
                        end = Some(j);
                        break;
                    }
                }
                _ => cur.push(s),
            }
        }
        let Some(end) = end else { return Err(bad()) };
        if options.len() < 2 {
            return Err(format!("{part}: a statement #alternative has two or more options"));
        }
        let choice = one_statement_choice(m, &options).unwrap_or_else(|| m.add(Node::Choice { options, hidden: false }));
        let mut new = stmts[..k].to_vec();
        new.push(choice);
        new.extend_from_slice(&stmts[end + 1..]);
        if let Node::Block { stmts, .. } = m.node_mut(b) {
            *stmts = new;
        }
    }
}

/// Options that are each one statement, alike but for one expression (`var w = a;` /
/// `var w = b;`, `p = a;` / `p = b;`, `return a;` / `return b;`): that statement with the
/// expression a Choice, `var w = (a /*| b */);`, which prints the same.
fn one_statement_choice(m: &mut Module, options: &[Id]) -> Option<Id> {
    let one: Vec<Id> = options
        .iter()
        .map(|&o| match m.node(o) {
            Node::Block { stmts, .. } if stmts.len() == 1 => Some(stmts[0]),
            _ => None,
        })
        .collect::<Option<_>>()?;
    let first = one[0];
    let slot = |m: &Module, s: Id| -> Option<Id> {
        let same = match (m.node(first), m.node(s)) {
            (
                Node::VarDecl { kind: k1, name: n1, ty: t1, init: Some(_), .. },
                Node::VarDecl { kind: k2, name: n2, ty: t2, init: Some(_), .. },
            ) => k1 == k2 && n1 == n2 && m.type_key(*t1) == m.type_key(*t2),
            (Node::Assign { lhs: l1, op: o1, .. }, Node::Assign { lhs: l2, op: o2, .. }) => o1 == o2 && tree_eq(m, *l1, m, *l2, false),
            (Node::Return { expr: Some(_) }, Node::Return { expr: Some(_) }) => true,
            _ => false,
        };
        if !same {
            return None;
        }
        match m.node(s) {
            Node::VarDecl { init, .. } => *init,
            Node::Assign { rhs, .. } => Some(*rhs),
            Node::Return { expr } => *expr,
            _ => None,
        }
    };
    let exprs: Vec<Id> = one.iter().map(|&s| slot(m, s)).collect::<Option<_>>()?;
    let choice = m.add(Node::Choice { options: exprs, hidden: false });
    match m.node_mut(first) {
        Node::VarDecl { init, .. } => *init = Some(choice),
        Node::Assign { rhs, .. } => *rhs = choice,
        Node::Return { expr } => *expr = Some(choice),
        _ => unreachable!(),
    }
    Some(first)
}

/// parse_program in either language. WGSL: a program part's entry points (its functions with
/// @compute, @vertex or @fragment) are called main / `main_<part>` inside the module like GLSL's
/// main, those after a part's first `main__<number>_<part>` (ModuleInfo::entries); substituted_letters: ModuleInfo::substituted_letters.
pub fn parse_program_lang(lang: Lang, sources: &[(&str, &str)], substituted_letters: &str) -> Result<Module> {
    let info = ModuleInfo {
        parts: sources.iter().map(|s| s.0.to_string()).collect(),
        substituted_letters: substituted_letters.to_string(),
        ..ModuleInfo::default()
    };
    let mut m = Module { info: Arc::new(info), lang, ..Module::default() };
    let mut groups = 0u32;
    let mut common = Scope::new();
    for (k, &(part_name, text)) in sources.iter().enumerate() {
        let section = Section(k as u8);
        let (text, pins) = crate::annotations::block_annotations(text, part_name)?;
        Arc::make_mut(&mut m.info).pins.extend(pins);
        let text = crate::annotations::shader_marks(&text, part_name, &mut groups)?;
        let text = text.as_str();
        let mut part = match lang {
            Lang::Glsl => {
                let (part, scope) = parse_part(&preprocess(text)?, k, &common)?;
                if k == 0 {
                    common = scope;
                }
                part
            }
            Lang::Wgsl => crate::wgsl::parse::parse(text).map_err(|e| format!("{part_name}: {e}"))?,
        };
        if text.contains("__mark__(") {
            convert_marks(&mut part);
        }
        if text.contains("__alt__(") {
            convert_alts(&mut part, part_name)?;
        }
        Arc::make_mut(&mut m.info).directives.extend(part.info.directives.iter().map(|(_, d)| (section, d.clone())));
        for &d in &part.decls {
            let id = m.import(&part, d);
            if lang == Lang::Wgsl && is_wgsl_entry(&m, id) {
                let written = m.name(id).unwrap().to_string();
                if k == 0 {
                    return Err(format!("{part_name}: WGSL entry point '{written}': entry points go in the other parts"));
                }
                let before: Vec<&EntryPoint> = m.info.entries.iter().filter(|e| e.section == section).collect();
                if before.iter().any(|e| e.written == written) {
                    return Err(format!("'{written}' is declared twice in {part_name}"));
                }
                let name = match before.len() {
                    0 if k == 1 => "main".to_string(),
                    0 => format!("main_{part_name}"),
                    n => format!("main__{}_{part_name}", n + 1),
                };
                m.set_name(id, &name);
                Arc::make_mut(&mut m.info).entries.push(EntryPoint { section, name, written });
            } else if lang == Lang::Wgsl && m.name(id).is_some_and(|n| n.starts_with("main")) {
                return Err(format!("{part_name}: WGSL names starting with main are kept for the entry points"));
            }
            if k >= 2 && lang == Lang::Glsl && matches!(m.node(id), Node::Function { name, .. } if name == "main") {
                m.set_name(id, &format!("main_{part_name}"));
            }
            m.set_section(id, section);
            m.decls.push(id);
        }
    }
    settle_local_structs(&mut m);
    let mut seen: HashMap<String, Section> = HashMap::new();
    for d in m.module_names() {
        let name = m.name(d).unwrap().to_string();
        let s = m.section(d).unwrap();
        if let Some(prev) = seen.get(&name) {
            if *prev == s {
                return Err(format!(
                    "'{name}' is declared twice in {} (one declaration per name: no overloads or prototypes)",
                    part_name(&m, s)
                ));
            }
            return Err(format!(
                "'{name}' is declared in both {} and {}: the shaders are minimized as one program, so give it one name per part or move it to common.glsl",
                part_name(&m, *prev),
                part_name(&m, s)
            ));
        }
        seen.insert(name, s);
    }
    // a type's text shows which of its words are declarations only if none is a predeclared one too
    if lang == Lang::Wgsl {
        let templates = (0..m.nodes.len() as Id).filter_map(|n| match m.node(n) {
            Node::Type { name, .. } if name.contains('<') => Some(name.as_str()),
            _ => None,
        });
        let words: std::collections::HashSet<&str> = templates.flat_map(|t| t.split(|c: char| !c.is_alphanumeric() && c != '_')).collect();
        for &d in m.decls.iter().filter(|&&d| !matches!(m.node(d), Node::Function { .. })) {
            let name = m.name(d).unwrap();
            if words.contains(name) && crate::wgsl::names::is_taken(name) {
                return Err(format!(
                    "WGSL: '{name}' is a word of WGSL's own that a type like array<{name}> can't tell apart: name it otherwise"
                ));
            }
        }
    }
    convert_terms(&mut m);
    // undeclared names and uses across parts, as an error here rather than in a pass
    crate::glsl::resolve::Resolver::new(&m, &m.decls)?;
    Ok(m)
}

/// `__m__(g, i, x)` terms (annotations::shader_marks' groups of terms) to plain x, recording each
/// group's Binary nodes in ModuleInfo::term_groups. A group whose terms aren't one left-leaning chain
/// of + and - (or of *) is only unwrapped.
fn convert_terms(m: &mut Module) {
    let mut found: HashMap<u32, Vec<(u32, Id)>> = HashMap::new();
    for id in 0..m.nodes.len() as Id {
        let Node::Binary { right, .. } = m.node(id) else { continue };
        let Node::Call { callee, args } = m.node(*right) else { continue };
        if m.type_name(*callee) != "__m__" || args.len() != 3 {
            continue;
        }
        let (Some(g), Some(i), x) = (marker_number(m, args[0]), marker_number(m, args[1]), args[2]) else { continue };
        if let Node::Binary { right, .. } = m.node_mut(id) {
            *right = x;
        }
        found.entry(g).or_default().push((i, id));
    }
    let mut groups: Vec<(u32, Vec<Id>)> = Vec::new();
    for (g, mut terms) in found {
        terms.sort();
        let ids: Vec<Id> = terms.iter().map(|t| t.1).collect();
        let op = |b: Id| match m.node(b) {
            Node::Binary { op, .. } => *op,
            _ => "",
        };
        let additive = ids.iter().all(|&b| matches!(op(b), "+" | "-"));
        let product = ids.iter().all(|&b| op(b) == "*");
        let chain = ids.windows(2).all(|w| matches!(m.node(w[1]), Node::Binary { left, .. } if *left == w[0]));
        if ids.len() > 1 && (additive || product) && chain {
            groups.push((g, ids));
        }
    }
    groups.sort();
    Arc::make_mut(&mut m.info).term_groups = groups.into_iter().map(|g| g.1).collect();
}

fn part_name(m: &Module, s: Section) -> String {
    m.info.parts.get(s.0 as usize).cloned().unwrap_or_else(|| format!("part {}", s.0))
}

/// The number of parts of a module (its part names, else the highest part in use + 1).
pub fn part_count(m: &Module) -> usize {
    if !m.info.parts.is_empty() {
        return m.info.parts.len();
    }
    m.decls.iter().filter_map(|&d| m.section(d)).map(|s| s.0 as usize + 1).max().unwrap_or(1)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PrintMode {
    /// minimal, unchecked (the search's cost function)
    Fast,
    /// minimal, round trip checked
    Checked,
    Pretty,
}

/// The printed code of each part of a module from parse_program, in part order. comments: for
/// the pretty print.
pub fn split_program(m: &mut Module, mode: PrintMode, comments: Option<&HashMap<Id, String>>) -> Result<Vec<String>> {
    split_program_entry(m, mode, comments, false)
}

/// split_program; `as_written`: with WGSL's entry points named as in the source (the report's print),
/// not as the page has them.
pub fn split_program_entry(
    m: &mut Module,
    mode: PrintMode,
    comments: Option<&HashMap<Id, String>>,
    as_written: bool,
) -> Result<Vec<String>> {
    let n = part_count(m);
    let mut out = Vec::with_capacity(n);
    for k in 0..n {
        let section = Section(k as u8);
        let entry_name = format!("main_{}", part_name(m, section));
        let mut decls = Vec::new();
        for &d in &m.decls {
            match m.section(d) {
                None => return Err(format!("Shader pass made a module declaration without a part: {:?}", m.node(d))),
                Some(s) if s == section => decls.push(d),
                _ => {}
            }
        }
        let entries: Vec<(Id, String)> = decls
            .iter()
            .copied()
            .filter(|&d| match m.lang {
                Lang::Wgsl => is_wgsl_entry(m, d),
                Lang::Glsl => k >= 2 && matches!(m.node(d), Node::Function { name, .. } if *name == entry_name),
            })
            .map(|d| (d, m.name(d).unwrap().to_string()))
            .collect();
        let names: Vec<String> = entries
            .iter()
            .map(|(_, name)| match m.lang {
                Lang::Wgsl if as_written => m.info.entries.iter().find(|e| e.name == *name).map_or(name, |e| &e.written).clone(),
                Lang::Wgsl => wgsl_entry_name(m, entry_number(m, name)).to_string(),
                Lang::Glsl => "main".to_string(),
            })
            .collect();
        for ((d, _), name) in entries.iter().zip(&names) {
            m.set_name(*d, name);
        }
        let section_arg = Some(section);
        let text = match (m.lang, mode) {
            (Lang::Glsl, PrintMode::Fast) => Ok(print_decls(m, &decls)),
            (Lang::Glsl, PrintMode::Checked) => print_module(m, &decls, true).and_then(|t| check_substituted_letters(m, &t).map(|_| t)),
            (Lang::Glsl, PrintMode::Pretty) => print_module_pretty(m, &decls, comments),
            (Lang::Wgsl, PrintMode::Fast) => Ok(crate::wgsl::print::print_decls(m, &decls, section_arg)),
            (Lang::Wgsl, PrintMode::Checked) => {
                crate::wgsl::print::print_module(m, &decls, section_arg, true).and_then(|t| check_substituted_letters(m, &t).map(|_| t))
            }
            (Lang::Wgsl, PrintMode::Pretty) => crate::wgsl::print::print_module_pretty(m, &decls, section_arg),
        };
        for (d, name) in &entries {
            m.set_name(*d, name);
        }
        let text = text?;
        if mode != PrintMode::Pretty && (text.contains('`') || text.contains("${")) {
            return Err(format!("The {} shader code can't go into a JS template literal as is", part_name(m, section)));
        }
        out.push(text);
    }
    Ok(out)
}

/// The name a WGSL entry point is printed with, by its number (entry_numbers): that one of the short
/// names no module-scope declaration has.
fn wgsl_entry_name(m: &Module, number: usize) -> &'static str {
    let used: std::collections::HashSet<&str> = m.decls.iter().filter_map(|&d| m.name(d)).collect();
    names_for(m).iter().filter(|n| !used.contains(n.as_str())).nth(number).unwrap()
}

/// A substituted letter appears in the printed shader only as a name of its own (the script replaces
/// every occurrence of it).
fn check_substituted_letters(m: &Module, text: &str) -> Result<()> {
    if m.info.substituted_letters.is_empty() {
        return Ok(());
    }
    let b = text.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i].is_ascii_alphanumeric() || b[i] == b'_' {
            let s = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            let w = &text[s..i];
            if w.len() > 1 && w.chars().any(|c| m.info.substituted_letters.contains(c)) {
                return Err(format!("'{w}' has a substituted letter ({}): the script would replace it", m.info.substituted_letters));
            }
        } else {
            i += 1;
        }
    }
    Ok(())
}

const LETTERS: &str = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";
const DIGITS: &str = "0123456789";

/// Every name of one letter, then of two and of three characters, that ok takes.
fn names_where(ok: impl Fn(&str) -> bool) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut add = |s: String| {
        if ok(&s) {
            out.push(s);
        }
    };
    let tail: Vec<char> = LETTERS.chars().chain(DIGITS.chars()).collect();
    for a in LETTERS.chars() {
        add(a.to_string());
    }
    for a in LETTERS.chars() {
        for &b in &tail {
            add([a, b].iter().collect());
        }
    }
    for a in LETTERS.chars() {
        for &b in &tail {
            for &c in &tail {
                add([a, b, c].iter().collect());
            }
        }
    }
    out
}

/// The short names: single letters, then two and three characters, skipping reserved words
/// and builtins (as a list: index = rank).
fn short_names() -> &'static [String] {
    static NAMES: OnceLock<Vec<String>> = OnceLock::new();
    NAMES.get_or_init(|| names_where(|s| !is_taken(s)))
}

/// The short names of a module's language: GLSL's short_names(), or WGSL's (skipping its
/// reserved and predeclared words), in either without any name containing a substituted letter.
pub fn names_for(m: &Module) -> &'static [String] {
    if m.lang == Lang::Glsl && m.info.substituted_letters.is_empty() {
        return short_names();
    }
    static CACHE: std::sync::Mutex<Vec<(Lang, String, &'static [String])>> = std::sync::Mutex::new(Vec::new());
    let mut cache = CACHE.lock().unwrap();
    if let Some((_, _, v)) = cache.iter().find(|(l, k, _)| *l == m.lang && *k == m.info.substituted_letters) {
        return v;
    }
    let free = |s: &str| !s.chars().any(|c| m.info.substituted_letters.contains(c));
    let out: Vec<String> = if m.lang == Lang::Glsl {
        short_names().iter().filter(|s| free(s)).cloned().collect()
    } else {
        names_where(|s| !crate::wgsl::names::is_taken(s) && free(s))
    };
    let v: &'static [String] = Box::leak(out.into_boxed_slice());
    cache.push((m.lang, m.info.substituted_letters.clone(), v));
    v
}

#[cfg(test)]
mod tests {
    use super::{PrintMode, parse_program, split_program};
    use crate::glsl::ast::Node;
    use crate::glsl::types::{ScopedTypes, type_of};

    #[test]
    fn uniform_arrays() {
        let src = "precision highp float;uniform vec2 X[8],Y[8];void main(){gl_FragColor=vec4(X[7].y,Y[0],1);}";
        let mut m = parse_program(&[("common", ""), ("scene", src)]).unwrap();
        let code = split_program(&mut m, PrintMode::Checked, None).unwrap();
        assert_eq!(code[1], src);
        let env = ScopedTypes::new(&m, &m.decls);
        let index = (0..m.nodes.len() as u32).find(|&n| matches!(m.node(n), Node::Index { .. })).unwrap();
        assert_eq!(type_of(&env, &m, index).as_deref(), Some("vec2"));
        for bad in ["uniform S a[2];void main(){}", "uniform float a[N];void main(){}"] {
            assert!(parse_program(&[("common", ""), ("scene", bad)]).is_err(), "{bad}");
        }
    }

    #[test]
    fn programs_with_uniforms() {
        let post = "uniform sampler2D S;void main(){gl_FragColor=texture2D(S,gl_FragCoord.xy);}";
        let mut m = parse_program(&[
            ("common", "precision highp float;"),
            ("scene", "uniform float T;void main(){gl_FragColor=vec4(T);}"),
            ("post", post),
        ])
        .unwrap();
        let code = split_program(&mut m, PrintMode::Checked, None).unwrap();
        assert_eq!(code.len(), 3);
        assert_eq!(code[2], post);
        // a uniform in common is shared by every program
        let mut m = parse_program(&[("common", "uniform float T;"), ("scene", "void main(){gl_FragColor=vec4(T);}")]).unwrap();
        assert_eq!(split_program(&mut m, PrintMode::Checked, None).unwrap()[0], "uniform float T;");
    }

    #[test]
    fn glsl_es_300() {
        // the version line is dropped (the page writes it); outputs with and without a location
        let common = "#version 300 es
precision highp float;uniform sampler2D A;";
        let scene = "layout(location=0)out vec4 O;layout(location=1)out vec4 V;void main(){int i=int(gl_FragCoord.x);O=texture(A,vec2(i%4,i/4));V=vec4(i&3);}";
        let post = "out vec4 C;void main(){C=texture(A,gl_FragCoord.xy);}";
        let mut m = parse_program(&[("common", common), ("scene", scene), ("post", post)]).unwrap();
        let code = split_program(&mut m, PrintMode::Checked, None).unwrap();
        assert_eq!(code, ["precision highp float;uniform sampler2D A;", scene, post]);
        split_program(&mut m, PrintMode::Pretty, None).unwrap();
        let env = ScopedTypes::new(&m, &m.decls);
        let call = (0..m.nodes.len() as u32)
            .find(|&n| matches!(m.node(n), Node::Call { callee, .. } if m.type_name(*callee) == "texture"))
            .unwrap();
        assert_eq!(type_of(&env, &m, call).as_deref(), Some("vec4"));
        for bad in ["layout(location=9)out vec4 O;void main(){}", "layout(binding=0)out vec4 O;void main(){}"] {
            assert!(parse_program(&[("common", ""), ("scene", bad)]).is_err(), "{bad}");
        }
        // an output array, and a for declaring two variables
        let shadows = "out vec4 S[2];void main(){S[1]=vec4(1);for(float t=0.,i=0.;i<9.;i++)t+=i,S[0]+=t;}";
        let mut m = parse_program(&[("common", common), ("shadows", shadows)]).unwrap();
        let code = split_program(&mut m, PrintMode::Checked, None).unwrap();
        assert_eq!(code[1], shadows);
        // any variable may be an array
        assert!(parse_program(&[("common", ""), ("scene", "vec4 L[2];void main(){}")]).is_ok());
    }
}
