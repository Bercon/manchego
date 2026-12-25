//! The shaders' annotations: the groups in a shader part's source become what parse_program reads
//! (statement marks, term groups, choices).

use super::{GroupKind, KEYWORDS, LINE_FORM, find_line_annotation};
use crate::glsl::parse::Result;
use std::collections::HashMap;

/// A shader part's annotations. Inside a function, a group of whole statements (each marker
/// after a `;`, `{` or `}`) becomes `__mark__(g, i);` statements (parse_program turns them into
/// ast::Node::Mark: reorder group g's i-th boundary); a group of terms, each member starting with
/// its operator (`+ a /*@AND*/`), has each term wrapped as `+__m__(g, i, a)` (parse_program
/// records them in ModuleInfo::term_groups). Between declarations they are dropped (the search
/// orders declarations itself), and so is any other group. next: the next group number.
///
/// An `ALTERNATIVE` of whole statements inside a function becomes `__alt__(g, i);` statements
/// (parse_program turns each group into a statement ast::Node::Choice); one of expressions
/// becomes the expression form `(a /*| b */)` (expression_alternative); one between declarations
/// must hold functions with the same header, which become one function whose body is the
/// alternative (decl_alternatives).
pub fn shader_marks(text: &str, file: &str, next: &mut u32) -> Result<String> {
    if !text.contains(LINE_FORM) {
        return Ok(text.to_string());
    }
    let owned;
    let text = if text.contains(&format!("{LINE_FORM}alternative")) {
        owned = decl_alternatives(text, file, next)?;
        owned.as_str()
    } else {
        text
    };
    // first pass: each annotation's offset, the end of its line, its group and index
    struct M {
        at: usize,
        eol: usize,
        g: u32,
        i: u32,
        after_code: char,
        inside: bool,
        alt: bool,
        here: String,
    }
    let mut depth: i64 = 0;
    let mut last_code = '{';
    let mut open: Vec<(u32, u32, i64, GroupKind)> = Vec::new();
    let mut marks: Vec<M> = Vec::new();
    let mut offset = 0;
    for (line_no, line) in text.split_inclusive('\n').enumerate() {
        let line_at = offset;
        offset += line.len();
        let code_end = line.find("//").unwrap_or(line.len());
        let code = &line[..code_end];
        depth += code.matches('{').count() as i64 - code.matches('}').count() as i64;
        if let Some(c) = code.trim_end().chars().last() {
            last_code = c;
        }
        let Some((at, kw)) = find_line_annotation(line) else { continue };
        let here = format!("{file}:{}", line_no + 1);
        let &(_, kind, role) = KEYWORDS.iter().find(|k| k.0 == kw).unwrap();
        let (g, i) = match role {
            0 => {
                open.push((*next, 1, depth, kind));
                *next += 1;
                (*next - 1, 0)
            }
            _ => {
                let Some(&mut (g, ref mut n, d, k)) = open.last_mut() else {
                    return Err(format!("{here}: #{kw} outside a group"));
                };
                if k != kind {
                    return Err(format!("{here}: #{kw} inside another kind of group"));
                }
                if d != depth {
                    return Err(format!("{here}: #{kw} at another brace depth than its group's start"));
                }
                let i = *n;
                *n += 1;
                if role == 2 {
                    open.pop();
                }
                (g, i)
            }
        };
        let eol = line_at + line.trim_end_matches(['\n', '\r']).len();
        marks.push(M { at: line_at + at, eol, g, i, after_code: last_code, inside: depth > 0, alt: kind == GroupKind::Alternative, here });
    }
    if !open.is_empty() {
        return Err(format!("{file}: an annotation group never closed"));
    }
    // each group: statements, terms or neither
    #[derive(PartialEq)]
    enum Kind {
        Stmts,
        Terms,
        Drop,
        Alt,
        ExprAlt,
    }
    // the first code character after a marker's line (line comments skipped)
    let next_code = |from: usize| -> Option<(usize, char)> {
        let mut k = from;
        let b = text.as_bytes();
        while k < b.len() {
            if text[k..].starts_with("//") {
                k = text[k..].find('\n').map_or(b.len(), |e| k + e);
            } else if b[k].is_ascii_whitespace() {
                k += 1;
            } else {
                return Some((k, text[k..].chars().next().unwrap()));
            }
        }
        None
    };
    let mut kinds: HashMap<u32, Kind> = HashMap::new();
    let mut last_of: HashMap<u32, u32> = HashMap::new();
    for m in &marks {
        let e = last_of.entry(m.g).or_insert(0);
        *e = (*e).max(m.i);
    }
    for g in last_of.keys() {
        let ms: Vec<&M> = marks.iter().filter(|m| m.g == *g).collect();
        let inside = ms.iter().all(|m| m.inside);
        let stmts = ms.iter().all(|m| matches!(m.after_code, ';' | '{' | '}'));
        let terms = ms[..ms.len() - 1].iter().all(|m| next_code(m.eol).is_some_and(|(_, c)| matches!(c, '+' | '-' | '*')));
        if ms[0].alt {
            if !inside {
                return Err(format!(
                    "{}: a shader #alternative between declarations holds whole functions with the same header",
                    ms[0].here
                ));
            }
            kinds.insert(*g, if stmts { Kind::Alt } else { Kind::ExprAlt });
            continue;
        }
        let kind = if !inside {
            Kind::Drop
        } else if stmts {
            Kind::Stmts
        } else if terms {
            Kind::Terms
        } else {
            Kind::Drop
        };
        kinds.insert(*g, kind);
    }
    // second pass: the edits, by offset (insertions, and the comments cut)
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    for m in &marks {
        let kind = &kinds[&m.g];
        if *kind == Kind::ExprAlt {
            if m.i == 0 {
                edits.push(expression_alternative(text, &marks.iter().map(|x| (x.at, x.eol, x.g, &x.here)).collect::<Vec<_>>(), m.g)?);
            }
            continue;
        }
        let mut at_mark = String::new();
        match kind {
            Kind::Stmts => at_mark = format!(" __mark__({},{});", m.g, m.i),
            Kind::Alt => at_mark = format!(" __alt__({},{});", m.g, m.i),
            Kind::Terms if m.i > 0 => at_mark = ")".to_string(),
            _ => {}
        }
        edits.push((m.at, m.eol, at_mark));
        if *kind == Kind::Terms && m.i < last_of[&m.g] {
            let (k, c) = next_code(m.eol).unwrap();
            let k = k + c.len_utf8();
            edits.push((k, k, format!("__m__({},{},", m.g, m.i)));
        }
    }
    Ok(edited(text, edits))
}

/// An alternative of expressions, in the internal line form (`a, /*@OR*/` / `b,
/// /*@END_ALTERNATIVE*/` as written): its span (from its first comment to the end of its last's line) as
/// `(a /*| b */),`, the members' common trailing comma after it. marks: every annotation's
/// (offset, end of line, group, place).
fn expression_alternative(text: &str, marks: &[(usize, usize, u32, &String)], g: u32) -> Result<(usize, usize, String)> {
    let ms: Vec<_> = marks.iter().filter(|m| m.2 == g).collect();
    let (from, to) = (ms[0].0, ms[ms.len() - 1].1);
    let here = ms[0].3;
    if marks.iter().any(|m| m.2 != g && from < m.0 && m.0 < to) {
        return Err(format!("{here}: an alternative of expressions holds no other annotations"));
    }
    let members: Vec<&str> = ms.windows(2).map(|w| text[w[0].1..w[1].0].trim_end()).collect();
    if members.iter().any(|x| x.contains("//") || x.contains("/*") || x.trim().is_empty()) {
        return Err(format!("{here}: an alternative of expressions holds expressions, without comments"));
    }
    let comma = members.iter().all(|x| x.ends_with(','));
    let member = |x: &str| if comma { x[..x.len() - 1].to_string() } else { x.to_string() };
    let mut out = format!("({}", member(members[0]));
    for x in &members[1..] {
        out.push_str(&format!(" /*| {} */", member(x)));
    }
    out.push(')');
    if comma {
        out.push(',');
    }
    Ok((from, to, out))
}

/// The offset just past the `}` matching the `{` at open (comments skipped).
fn matching_brace(text: &str, open: usize) -> Option<usize> {
    let b = text.as_bytes();
    let mut depth = 0;
    let mut k = open;
    while k < b.len() {
        if text[k..].starts_with("//") {
            k = text[k..].find('\n').map_or(b.len(), |e| k + e);
            continue;
        }
        if text[k..].starts_with("/*") {
            k = text[k + 2..].find("*/").map_or(b.len(), |e| k + 2 + e + 2);
            continue;
        }
        match b[k] {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(k + 1);
                }
            }
            _ => {}
        }
        k += 1;
    }
    None
}

/// The first `{` outside comments from `from`.
fn first_brace(text: &str, from: usize) -> Option<usize> {
    let mut k = from;
    while k < text.len() {
        let r = &text[k..];
        if r.starts_with("//") {
            k = r.find('\n').map_or(text.len(), |e| k + e);
        } else if let Some(rest) = r.strip_prefix("/*") {
            k = rest.find("*/").map_or(text.len(), |e| k + 2 + e + 2);
        } else if r.starts_with('{') {
            return Some(k);
        } else {
            k += r.chars().next().unwrap().len_utf8();
        }
    }
    None
}

/// Code without its comments, its whitespace runs as one space.
fn normalized(code: &str) -> String {
    let mut out = String::new();
    for line in code.lines() {
        let line = line.find("//").map_or(line, |k| &line[..k]);
        out.push_str(line);
        out.push(' ');
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Blanks text: each character but the line breaks a space (the line numbers stay).
fn blank(s: &str) -> String {
    s.chars().map(|c| if c == '\n' { '\n' } else { ' ' }).collect()
}

/// The `ALTERNATIVE` groups between declarations whose members are each one function, all with
/// the same header (attributes, name, parameters and result as written): one function whose body
/// is a statement alternative of their bodies, its boundaries already `__alt__(g, i);`. The
/// members' other annotations stay. The line numbers stay.
fn decl_alternatives(text: &str, file: &str, next: &mut u32) -> Result<String> {
    // the module level alternative comments: (offset, line end, role, line number)
    let mut depth: i64 = 0;
    let mut found: Vec<(usize, usize, u8, usize)> = Vec::new();
    let mut offset = 0;
    for (line_no, line) in text.split_inclusive('\n').enumerate() {
        let line_at = offset;
        offset += line.len();
        let code = &line[..line.find("//").unwrap_or(line.len())];
        depth += code.matches('{').count() as i64 - code.matches('}').count() as i64;
        let Some((at, kw)) = find_line_annotation(line) else { continue };
        let &(_, kind, role) = KEYWORDS.iter().find(|k| k.0 == kw).unwrap();
        if kind == GroupKind::Alternative && depth == 0 {
            found.push((line_at + at, line_at + line.len(), role, line_no + 1));
        }
    }
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    let mut k = 0;
    while k < found.len() {
        let (_, _, role, line) = found[k];
        if role != 0 {
            return Err(format!("{file}:{line}: a #or or #endalternative between declarations without its #alternative"));
        }
        let Some(end) = found[k..].iter().position(|f| f.2 == 2).map(|e| k + e) else {
            return Err(format!("{file}:{line}: a #alternative never closed"));
        };
        if found[k + 1..end].iter().any(|f| f.2 == 0) {
            return Err(format!("{file}:{line}: a #alternative between declarations inside another"));
        }
        let g = *next;
        *next += 1;
        let marks = &found[k..=end];
        let members = marks.len() - 1;
        let mut header = String::new();
        for (i, w) in marks.windows(2).enumerate() {
            let (from, to) = (w[0].1, w[1].0);
            let here = format!("{file}:{}", w[0].3);
            let not_fn = || format!("{here}: a #alternative between declarations holds whole functions with the same header");
            let open = first_brace(text, from).filter(|&b| b < to).ok_or_else(not_fn)?;
            let close = matching_brace(text, open).filter(|&c| c <= to).ok_or_else(not_fn)?;
            if !normalized(&text[close..to]).is_empty() || !text[from..open].contains('(') {
                return Err(not_fn());
            }
            let h = normalized(&text[from..open]);
            if i == 0 {
                header = h;
                edits.push((open + 1, open + 1, format!(" __alt__({g},0);")));
            } else {
                if h != header {
                    return Err(format!(
                        "{here}: the functions of a #alternative between declarations have the same header: `{h}` differs from `{header}`"
                    ));
                }
                edits.push((from, open + 1, blank(&text[from..open + 1])));
            }
            let last = if i + 1 == members { "}" } else { "" };
            edits.push((close - 1, close, format!(" __alt__({g},{}); {last}", i + 1)));
        }
        for &(at, eol, _, _) in marks {
            edits.push((at, eol, blank(&text[at..eol])));
        }
        k = end + 1;
    }
    Ok(edited(text, edits))
}

/// The text with the edits (start, end, what replaces it) made, sorted by where they are.
fn edited(text: &str, mut edits: Vec<(usize, usize, String)>) -> String {
    edits.sort_by_key(|e| (e.0, e.1));
    let mut out = String::with_capacity(text.len() + edits.len() * 16);
    let mut pos = 0;
    for (from, to, insert) in edits {
        out.push_str(&text[pos..from]);
        out.push_str(&insert);
        pos = to;
    }
    out.push_str(&text[pos..]);
    out
}
