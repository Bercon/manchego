//! The shader parts (common, then the programs) as one module (parse_program) and back
//! (split_program), and the short names the renaming hands out.

use crate::glsl::ast::{tree_eq, Id, Lang, Module, Node, Section};
use crate::glsl::parse::{parse, preprocess, Result};
use crate::glsl::print::{print_decls, print_module, print_module_pretty};
use crate::glsl::resolve::is_taken;
use std::collections::HashMap;
use std::sync::OnceLock;

/// The parts (name, source) as one module: part 0 is common, then the programs. The main of
/// every program after the first is called main_<part name> inside the module; each
/// declaration remembers its part.
pub fn parse_program(sources: &[(&str, &str)]) -> Result<Module> {
    parse_program_lang(Lang::Glsl, sources, "")
}

/// A WGSL function with a shader stage attribute: its part's entry point.
pub fn is_wgsl_entry(m: &Module, d: Id) -> bool {
    matches!(m.node(d), Node::Function { attrs, .. } if ["@compute", "@vertex", "@fragment"].iter().any(|a| attrs.contains(a)))
}

/// parse_program in either language. WGSL: each program part has one entry point (a function
/// with @compute, @vertex or @fragment), called main / main_<part> inside the module like GLSL's
/// main; substituted_letters: Module::substituted_letters.
/// `__mark__(g, i);` statements (annotations::shader_marks) to Node::Mark.
fn convert_marks(m: &mut Module) {
    for id in 0..m.nodes.len() as Id {
        let Node::CallStmt { call } = m.node(id) else { continue };
        let Node::Call { callee, args } = m.node(*call) else { continue };
        if m.type_name(*callee) != "__mark__" || args.len() != 2 {
            continue;
        }
        let num = |a: Id| match m.node(a) {
            Node::Literal(l) => l.value.int_string().parse::<u32>().ok(),
            _ => None,
        };
        if let (Some(group), Some(index)) = (num(args[0]), num(args[1])) {
            m.nodes[id as usize] = Node::Mark { group, index };
        }
    }
}

/// A `__alt__(g, i);` statement (annotations::shader_marks' statement alternatives): (g, i).
fn alt_mark(m: &Module, s: Id) -> Option<(u32, u32)> {
    let Node::CallStmt { call } = m.node(s) else { return None };
    let Node::Call { callee, args } = m.node(*call) else { return None };
    if m.type_name(*callee) != "__alt__" || args.len() != 2 {
        return None;
    }
    let num = |a: Id| match m.node(a) {
        Node::Literal(l) => l.value.int_string().parse::<u32>().ok(),
        _ => None,
    };
    Some((num(args[0])?, num(args[1])?))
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
            (Node::VarDecl { kind: k1, name: n1, ty: t1, init: Some(_), .. }, Node::VarDecl { kind: k2, name: n2, ty: t2, init: Some(_), .. }) => {
                k1 == k2 && n1 == n2 && m.type_key(*t1) == m.type_key(*t2)
            }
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

pub fn parse_program_lang(lang: Lang, sources: &[(&str, &str)], substituted_letters: &str) -> Result<Module> {
    let mut m = Module { parts: sources.iter().map(|s| s.0.to_string()).collect(), lang, substituted_letters: substituted_letters.to_string(), ..Module::default() };
    let mut groups = 0u32;
    for (k, &(part_name, text)) in sources.iter().enumerate() {
        let section = Section(k as u8);
        let (text, pins) = crate::annotations::block_annotations(text, part_name)?;
        m.pins.extend(pins);
        let text = crate::annotations::shader_marks(&text, part_name, &mut groups)?;
        let text = text.as_str();
        let mut part = match lang {
            Lang::Glsl => parse(&preprocess(text)?)?,
            Lang::Wgsl => crate::wgsl::parse::parse(text).map_err(|e| format!("{part_name}: {e}"))?,
        };
        if text.contains("__mark__(") {
            convert_marks(&mut part);
        }
        if text.contains("__alt__(") {
            convert_alts(&mut part, part_name)?;
        }
        m.directives.extend(part.directives.iter().map(|(_, d)| (section, d.clone())));
        let mut entries = 0;
        for &d in &part.decls {
            let id = m.import(&part, d);
            if lang == Lang::Wgsl && is_wgsl_entry(&m, id) {
                entries += 1;
                if k == 0 || entries > 1 {
                    return Err(format!("{part_name}: WGSL entry point '{}': one per part, none in common", m.name(id).unwrap()));
                }
                let name = if k == 1 { "main".to_string() } else { format!("main_{part_name}") };
                m.set_name(id, &name);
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
    let mut seen: HashMap<String, Section> = HashMap::new();
    for &d in &m.decls {
        if matches!(m.node(d), Node::Precision { .. }) {
            continue;
        }
        let name = m.name(d).unwrap().to_string();
        let s = m.section(d).unwrap();
        if let Some(prev) = seen.get(&name) {
            if *prev == s {
                return Err(format!("'{name}' is declared twice in {} (one declaration per name: no overloads or prototypes)", part_name(&m, s)));
            }
            return Err(format!(
                "'{name}' is declared in both {} and {}: the shaders are minimized as one program, so give it one name per part or move it to common.glsl",
                part_name(&m, *prev),
                part_name(&m, s)
            ));
        }
        seen.insert(name, s);
    }
    convert_terms(&mut m);
    // undeclared names and uses across parts, as an error here rather than in a pass
    crate::glsl::resolve::Resolver::new(&m, &m.decls)?;
    Ok(m)
}

/// `__m__(g, i, x)` terms (annotations::shader_marks' groups of terms) to plain x, recording each
/// group's Binary nodes in Module::term_groups. A group whose terms aren't one left-leaning chain
/// of + and - (or of *) is only unwrapped.
fn convert_terms(m: &mut Module) {
    let mut found: HashMap<u32, Vec<(u32, Id)>> = HashMap::new();
    for id in 0..m.nodes.len() as Id {
        let Node::Binary { right, .. } = m.node(id) else { continue };
        let Node::Call { callee, args } = m.node(*right) else { continue };
        if m.type_name(*callee) != "__m__" || args.len() != 3 {
            continue;
        }
        let num = |a: Id| match m.node(a) {
            Node::Literal(l) => l.value.int_string().parse::<u32>().ok(),
            _ => None,
        };
        let (Some(g), Some(i), x) = (num(args[0]), num(args[1]), args[2]) else { continue };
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
    m.term_groups = groups.into_iter().map(|g| g.1).collect();
}

fn part_name(m: &Module, s: Section) -> String {
    m.parts.get(s.0 as usize).cloned().unwrap_or_else(|| format!("part {}", s.0))
}

/// The number of parts of a module (its part names, else the highest part in use + 1).
pub fn part_count(m: &Module) -> usize {
    if !m.parts.is_empty() {
        return m.parts.len();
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
    split_program_entry(m, mode, comments, None)
}

/// split_program with every entry point printed as `entry` (the report's print with the source's
/// names calls WGSL's `main`); None: as the page has it.
pub fn split_program_entry(m: &mut Module, mode: PrintMode, comments: Option<&HashMap<Id, String>>, entry_as: Option<&str>) -> Result<Vec<String>> {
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
        let entry = if m.lang == Lang::Wgsl {
            decls.iter().copied().find(|&d| is_wgsl_entry(m, d))
        } else {
            decls.iter().copied().find(|&d| k >= 2 && matches!(m.node(d), Node::Function { name, .. } if *name == entry_name))
        };
        let original = entry.map(|e| m.name(e).unwrap().to_string());
        if let Some(e) = entry {
            let name = match entry_as {
                Some(name) => name,
                None if m.lang == Lang::Wgsl => wgsl_entry_name(m),
                None => "main",
            };
            m.set_name(e, name);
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
        if let (Some(e), Some(o)) = (entry, original) {
            m.set_name(e, &o);
        }
        let text = text?;
        if mode != PrintMode::Pretty && (text.contains('`') || text.contains("${")) {
            return Err(format!("The {} shader code can't go into a JS template literal as is", part_name(m, section)));
        }
        out.push(text);
    }
    Ok(out)
}

/// The name every WGSL entry point is printed with (the script leaves the entry point out of its
/// pipelines, so one name serves all): the first short name no module-scope declaration has.
fn wgsl_entry_name(m: &Module) -> &'static str {
    let used: std::collections::HashSet<&str> = m.decls.iter().filter_map(|&d| m.name(d)).collect();
    names_for(m).iter().find(|n| !used.contains(n.as_str())).unwrap()
}

/// A substituted letter appears in the printed shader only as a name of its own (the script replaces
/// every occurrence of it).
fn check_substituted_letters(m: &Module, text: &str) -> Result<()> {
    if m.substituted_letters.is_empty() {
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
            if w.len() > 1 && w.chars().any(|c| m.substituted_letters.contains(c)) {
                return Err(format!("'{w}' has a substituted letter ({}): the script would replace it", m.substituted_letters));
            }
        } else {
            i += 1;
        }
    }
    Ok(())
}

const LETTERS: &str = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";
const DIGITS: &str = "0123456789";

/// The short names: single letters, then two and three characters, skipping reserved words
/// and builtins (as a list: index = rank).
pub fn short_names() -> &'static [String] {
    static NAMES: OnceLock<Vec<String>> = OnceLock::new();
    NAMES.get_or_init(|| {
        let mut out: Vec<String> = LETTERS.chars().map(String::from).collect();
        let tail: Vec<char> = LETTERS.chars().chain(DIGITS.chars()).collect();
        for a in LETTERS.chars() {
            for &b in &tail {
                let s: String = [a, b].iter().collect();
                if !is_taken(&s) {
                    out.push(s);
                }
            }
        }
        for a in LETTERS.chars() {
            for &b in &tail {
                for &c in &tail {
                    let s: String = [a, b, c].iter().collect();
                    if !is_taken(&s) {
                        out.push(s);
                    }
                }
            }
        }
        out
    })
}

/// The short names of a module's language: GLSL's short_names(), or WGSL's (skipping its
/// reserved and predeclared words), in either without any name containing a substituted letter.
/// With Module::name_letters the names' first letters come in that order, and with
/// Module::lower_first the lower-case two-letter names before the upper-case letters
/// (opt.name_alphabet).
pub fn names_for(m: &Module) -> &'static [String] {
    let default_order = m.name_letters.is_empty() && !m.lower_first;
    if m.lang == Lang::Glsl && m.substituted_letters.is_empty() && default_order {
        return short_names();
    }
    type Key = (Lang, String, String, bool);
    static CACHE: std::sync::Mutex<Vec<(Key, &'static [String])>> = std::sync::Mutex::new(Vec::new());
    let key: Key = (m.lang, m.substituted_letters.clone(), m.name_letters.clone(), m.lower_first);
    let mut cache = CACHE.lock().unwrap();
    if let Some((_, v)) = cache.iter().find(|(k, _)| *k == key) {
        return v;
    }
    let free = |s: &str| !s.chars().any(|c| m.substituted_letters.contains(c));
    let mut out: Vec<String> = if m.lang == Lang::Glsl && default_order {
        short_names().iter().filter(|s| free(s)).cloned().collect()
    } else {
        let ok = |s: &str| free(s) && if m.lang == Lang::Glsl { !is_taken(s) } else { !crate::wgsl::names::is_taken(s) };
        let letters: Vec<char> = if m.name_letters.is_empty() { LETTERS.chars().collect() } else { m.name_letters.chars().collect() };
        let tail: Vec<char> = LETTERS.chars().chain(DIGITS.chars()).collect();
        let mut out: Vec<String> = letters.iter().map(|c| c.to_string()).filter(|s| ok(s)).collect();
        for &a in &letters {
            for &b in &tail {
                let s: String = [a, b].iter().collect();
                if ok(&s) {
                    out.push(s);
                }
            }
        }
        for &a in &letters {
            for &b in &tail {
                for &c in &tail {
                    let s: String = [a, b, c].iter().collect();
                    if ok(&s) {
                        out.push(s);
                    }
                }
            }
        }
        out
    };
    if m.lower_first {
        // shrinko8: lower-case letters, lower-case two-character names, then the upper-case
        // letters and the rest
        let class = |s: &String| match (s.len(), s.chars().any(|c| c.is_ascii_uppercase())) {
            (1, false) => 0,
            (2, false) => 1,
            (1, true) => 2,
            (2, true) => 3,
            _ => 4,
        };
        out.sort_by_key(class);
    }
    let v: &'static [String] = Box::leak(out.into_boxed_slice());
    cache.push((key, v));
    v
}

/// opt.name_alphabet's frequency order: the 52 letters by how often each appears in `text` (the
/// page with the renamed names left out), most first; ties in a-z A-Z order.
pub fn letters_by_count(text: &str) -> String {
    let mut count = [0usize; 128];
    for b in text.bytes().filter(|b| b.is_ascii_alphabetic()) {
        count[b as usize] += 1;
    }
    let mut letters: Vec<char> = LETTERS.chars().collect();
    letters.sort_by_key(|&c| std::cmp::Reverse(count[c as usize]));
    letters.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::{parse_program, split_program, PrintMode};
    use crate::glsl::types::{type_of, ScopedTypes};
    use crate::glsl::ast::Node;

    #[test]
    fn name_alphabets() {
        let mut m = parse_program(&[("common", ""), ("scene", "void main(){}")]).unwrap();
        assert_eq!(super::names_for(&m), super::short_names());
        m.name_letters = super::letters_by_count("eeet; T");
        let n = super::names_for(&m);
        assert_eq!(&n[..4], ["e", "t", "T", "a"]);
        assert_eq!(n[52], "ea");
        m.lower_first = true;
        let n = super::names_for(&m);
        assert_eq!(&n[..3], ["e", "t", "a"]);
        assert!(n[26].len() == 2 && n[26].chars().all(|c| !c.is_ascii_uppercase()));
        let upper = n.iter().position(|x| x == "T").unwrap();
        assert!(n[..upper].iter().all(|x| x.len() <= 2 && !x.chars().any(|c| c.is_ascii_uppercase())));
        assert_eq!(n.len(), super::short_names().len());
    }

    #[test]
    fn uniform_arrays() {
        let src = "precision highp float;uniform vec2 X[8],Y[8];void main(){gl_FragColor=vec4(X[7].y,Y[0],1);}";
        let mut m = parse_program(&[("common", ""), ("scene", src)]).unwrap();
        let code = split_program(&mut m, PrintMode::Checked, None).unwrap();
        assert_eq!(code[1], src);
        let env = ScopedTypes::new(&m, &m.decls);
        let index = (0..m.nodes.len() as u32).find(|&n| matches!(m.node(n), Node::Index { .. })).unwrap();
        assert_eq!(type_of(&env, &m, index).as_deref(), Some("vec2"));
        for bad in ["struct S{float x;};uniform S a[2];void main(){}", "uniform float a[N];void main(){}"] {
            assert!(parse_program(&[("common", ""), ("scene", bad)]).is_err(), "{bad}");
        }
    }

    #[test]
    fn programs_with_uniforms() {
        let post = "uniform sampler2D S;void main(){gl_FragColor=texture2D(S,gl_FragCoord.xy);}";
        let mut m = parse_program(&[("common", "precision highp float;"), ("scene", "uniform float T;void main(){gl_FragColor=vec4(T);}"), ("post", post)]).unwrap();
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
        let call = (0..m.nodes.len() as u32).find(|&n| matches!(m.node(n), Node::Call { callee, .. } if m.type_name(*callee) == "texture")).unwrap();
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
