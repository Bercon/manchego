//! Annotations (docs/ANNOTATIONS.md) in the page, the script and the shaders: equivalent orders
//! and alternatives the size search picks from, and names.
//!
//! ```text
//! /*@REORDER*/                 /*@ALTERNATIVE*/
//! a = 1; /*@AND*/              x = t / 2; /*@OR*/
//! b = 2; /*@AND*/              x = t * .5; /*@END_ALTERNATIVE*/
//! c = 3; /*@END_REORDER*/
//! ```
//!
//! A `REORDER` group's members may come in any order, an `ALTERNATIVE` group prints one of its
//! members. The author vouches for both; nothing is checked. Groups nest (an alternative may be a
//! member of a reorder group).
//!
//! `block_annotations` reads the written form. It takes the name annotations (`/*@NAME x*/`,
//! `/*@KEEP*/`) out, and turns the group annotations into an internal line form
//! (LINE_FORM and a keyword, such as `reorder`), each followed by a line break, which the rest of
//! this module reads.
//!
//! In the page (HTML) a member is the text between the annotations, trimmed, and the members are
//! joined without a separator (CSS declarations each ending in `;`). In the script the members
//! are statements: the annotations must sit between statements, and the members are joined with
//! `;`.
//!
//! The groups then become markers, `/*@g.i@*/` (group g, its i-th boundary: 0 opens, the member
//! count closes), which the page keeps through its templating. Oxc's compressor would move or
//! join statements across such comments, so for it the markers are `debugger;` statements, which
//! no expression can absorb and which keep their order (js::minify); their order maps them back.
//! `resolve` finally prints each group as the search chose.

use crate::glsl::parse::Result;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupKind {
    Reorder,
    Alternative,
}

#[derive(Clone, Debug)]
pub struct Group {
    pub kind: GroupKind,
    pub members: usize,
    /// a script group (members are statements), else page text
    pub js: bool,
    /// where it starts, for messages ("src/main.js:12")
    pub at: String,
    /// how a group inside the script's code prints (the build's groups, the author's expression
    /// alternatives); None: the author's statement or page text groups
    pub auto: Option<AutoSite>,
    /// a group the build found in the script itself (js_sites), not one the author wrote
    pub found: bool,
}

/// The move kinds a group the build found belongs to (search::state::MoveKind has the same).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SiteKind {
    #[default]
    Statements,
    Decls,
    Operands,
    Commas,
    Choices,
    Keys,
}

/// How a group inside script code prints: its members trimmed, glued back to the code around
/// them (js_glue).
/// - A reorder group: the members in the chosen order, joined with `sep`, or position by
///   position with `gaps` when they are given (`a(),b();c()` keeps its `,` and `;` where they
///   are); a group of two with `flipped` prints `b flipped a` when its members trade places
///   (`a<b` / `b>a`).
/// - An alternative group: the chosen member; with `forms`, every member in order, as the chosen
///   form (pre, sep, post) prints them (`a(),b()` / `{a();b()}`): its options are the forms.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct AutoSite {
    pub kind: SiteKind,
    pub sep: String,
    pub flipped: Option<String>,
    pub gaps: Vec<String>,
    pub forms: Vec<(String, String, String)>,
    /// an alternative of one member: the spellings it may print as (the member is alts[0])
    pub alts: Vec<String>,
}

impl AutoSite {
    pub fn new(kind: SiteKind, sep: &str) -> AutoSite {
        AutoSite { kind, sep: sep.to_string(), ..AutoSite::default() }
    }

    /// What separates members i and i + 1 in the source.
    pub fn gap(&self, i: usize) -> &str {
        match self.forms.first() {
            Some(f) => &f.1,
            None => self.gaps.get(i).map_or(self.sep.as_str(), |g| g.as_str()),
        }
    }
}

impl Group {
    /// A group the build found in the script.
    pub fn auto(kind: GroupKind, members: usize, site: AutoSite) -> Group {
        Group { kind, members, js: true, at: format!("the script's {:?} site", site.kind), auto: Some(site), found: true }
    }

    /// The choices the search has: the forms of a group with forms, else its members.
    pub fn options(&self) -> usize {
        match &self.auto {
            Some(a) if !a.forms.is_empty() => a.forms.len(),
            Some(a) if !a.alts.is_empty() => a.alts.len(),
            _ => self.members,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Annotations {
    pub groups: Vec<Group>,
}

/// Per group: a permutation of its members (an alternative prints the first).
pub type Choices = Vec<Vec<usize>>;

/// What an annotation starts with in the internal line form, before its keyword: a line comment
/// no source has.
const LINE_FORM: &str = "//\u{1}#";

const KEYWORDS: [(&str, GroupKind, u8); 6] = [
    ("reorder", GroupKind::Reorder, 0),
    ("and", GroupKind::Reorder, 1),
    ("endreorder", GroupKind::Reorder, 2),
    ("alternative", GroupKind::Alternative, 0),
    ("or", GroupKind::Alternative, 1),
    ("endalternative", GroupKind::Alternative, 2),
];

/// A name annotation: `x /*@keep*/` (to: None, the name stays as written) or
/// `x /*@name q*/` (to: q). It names the identifier just before it.
#[derive(Clone, Debug, PartialEq)]
pub struct Pin {
    pub name: String,
    pub to: Option<String>,
}

/// The annotations as written, in upper case: `REORDER` ... `END_REORDER` -> the internal
/// keyword (`endreorder`).
const WRITTEN: [(&str, &str); 6] = [
    ("REORDER", "reorder"),
    ("AND", "and"),
    ("END_REORDER", "endreorder"),
    ("ALTERNATIVE", "alternative"),
    ("OR", "or"),
    ("END_ALTERNATIVE", "endalternative"),
];

/// The annotations, written `/*@REORDER*/`, `/*@AND*/`, `/*@END_REORDER*/`,
/// `/*@ALTERNATIVE*/`, `/*@OR*/`, `/*@END_ALTERNATIVE*/` (upper case only), become the internal
/// line form (LINE_FORM, the keyword and a line break), and the name annotations (`x /*@KEEP*/`,
/// `x /*@NAME q*/`) are taken out. `/*@` followed by another upper case word is an error (a typo);
/// other `/*@...*/` comments (`/*@__PURE__*/`) stay.
pub fn block_annotations(text: &str, file: &str) -> Result<(String, Vec<Pin>)> {
    if !text.contains("/*@") {
        return Ok((text.to_string(), Vec::new()));
    }
    let mut out = String::with_capacity(text.len());
    let mut pins = Vec::new();
    let mut pos = 0;
    while let Some(k) = text[pos..].find("/*@") {
        let at = pos + k;
        let Some(e) = text[at..].find("*/") else { break };
        let end = at + e + 2;
        let body = text[at + 3..end - 2].trim();
        let (word, arg) = body.split_once(char::is_whitespace).map_or((body, ""), |(w, a)| (w, a.trim()));
        let line = text[..at].matches('\n').count() + 1;
        let here = format!("{file}:{line}: /*@{body}*/");
        out.push_str(&text[pos..at]);
        let upper = !word.is_empty() && word.starts_with(|c: char| c.is_ascii_uppercase()) && word.chars().all(|c| c.is_ascii_uppercase() || c == '_');
        let known = WRITTEN.iter().find(|w| w.0 == word);
        if let Some(&(_, kw)) = known {
            if !arg.is_empty() {
                return Err(format!("{here}: takes nothing after it"));
            }
            out.push_str(&format!("{LINE_FORM}{kw}\n"));
        } else if ["DEBUG", "END_DEBUG", "DROP", "END_DROP"].contains(&word) {
            // resolved on the text (page::resolve_blocks): the script's later, with the debug page
            if !arg.is_empty() {
                return Err(format!("{here}: takes nothing after it"));
            }
            out.push_str(&text[at..end]);
        } else if word == "WEBGL" {
            // a call on the WebGL context inside `with`: `/*@WEBGL*/.name` (aliases.rs)
            if !arg.is_empty() {
                return Err(format!("{here}: takes nothing after it"));
            }
            if !text[end..].starts_with('.') {
                return Err(format!("{here}: write /*@WEBGL*/.method, the context's method just after it"));
            }
            out.push_str(crate::page::WEBGL_WITH);
        } else if word == "KEEP" || word == "NAME" {
            // the identifier just before
            let before = out.trim_end();
            let ident: String = before.chars().rev().take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '$').collect::<Vec<_>>().into_iter().rev().collect();
            if ident.is_empty() || ident.starts_with(|c: char| c.is_ascii_digit()) {
                return Err(format!("{here} names the identifier just before it, and there is none"));
            }
            let to = if word == "KEEP" {
                if !arg.is_empty() {
                    return Err(format!("{here}: takes nothing after it"));
                }
                None
            } else {
                if arg.is_empty() || !arg.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                    return Err(format!("{here}: write /*@NAME x*/"));
                }
                Some(arg.to_string())
            };
            let pin = Pin { name: ident.trim_start_matches('$').to_string(), to };
            if let Some(p) = pins.iter().find(|p: &&Pin| p.name == pin.name && p.to != pin.to) {
                return Err(format!("{file}:{line}: '{}' is annotated twice, differently ({:?} and {:?})", pin.name, p.to, pin.to));
            }
            pins.push(pin);
        } else if upper {
            return Err(format!("{here}: no such annotation (REORDER, AND, END_REORDER, ALTERNATIVE, OR, END_ALTERNATIVE, KEEP, NAME, WEBGL)"));
        } else if WRITTEN.iter().any(|w| w.0.eq_ignore_ascii_case(word)) || ["keep", "name", "webgl"].iter().any(|w| w.eq_ignore_ascii_case(word)) {
            return Err(format!("{here}: annotations are upper case (/*@{}*/)", word.to_ascii_uppercase()));
        } else {
            out.push_str(&text[at..end]);
        }
        pos = end;
    }
    out.push_str(&text[pos..]);
    Ok((out, pins))
}

pub fn marker(g: usize, i: usize) -> String {
    format!("/*@{g}.{i}@*/")
}

impl Annotations {
    pub fn is_empty(&self) -> bool {
        self.groups.is_empty()
    }

    /// The source order.
    pub fn identity(&self) -> Choices {
        self.groups.iter().map(|g| (0..g.options()).collect()).collect()
    }

    /// The text with its annotations replaced by markers, the groups added. js: script groups.
    pub fn mark(&mut self, text: &str, js: bool, file: &str) -> Result<String> {
        let mut out = String::with_capacity(text.len());
        // open groups: (group, boundaries so far)
        let mut open: Vec<(usize, usize)> = Vec::new();
        for (line_no, line) in text.split_inclusive('\n').enumerate() {
            let Some((at, kw)) = find_line_annotation(line) else {
                out.push_str(line);
                continue;
            };
            let &(_, kind, role) = KEYWORDS.iter().find(|k| k.0 == kw).unwrap();
            let here = format!("{file}:{}", line_no + 1);
            out.push_str(line[..at].trim_end());
            let m = match role {
                0 => {
                    let g = self.groups.len();
                    self.groups.push(Group { kind, members: 0, js, at: here, auto: None, found: false });
                    open.push((g, 1));
                    marker(g, 0)
                }
                _ => {
                    let Some(&mut (g, ref mut n)) = open.last_mut() else {
                        return Err(format!("{here}: #{kw} outside a group"));
                    };
                    if self.groups[g].kind != kind {
                        return Err(format!("{here}: #{kw} in a group opened at {} of the other kind", self.groups[g].at));
                    }
                    let m = marker(g, *n);
                    *n += 1;
                    if role == 2 {
                        self.groups[g].members = *n - 1;
                        open.pop();
                    }
                    m
                }
            };
            out.push_str(&m);
            if line.ends_with('\n') {
                out.push('\n');
            }
        }
        if let Some(&(g, _)) = open.last() {
            return Err(format!("{}: group never closed", self.groups[g].at));
        }
        Ok(out)
    }

    /// The page with each group printed as chosen and the markers gone. Errors on markers out of
    /// place (moved or dropped by the minifier) and empty members.
    pub fn resolve(&self, page: &str, choices: &[Vec<usize>]) -> Result<String> {
        if self.groups.is_empty() {
            return Ok(page.to_string());
        }
        struct Frame {
            g: usize,
            next: usize,
            members: Vec<String>,
            cur: Buf,
        }
        let mut root = Buf { text: String::with_capacity(page.len()), ..Buf::default() };
        let mut stack: Vec<Frame> = Vec::new();
        let mut rest = page;
        loop {
            let (text, mark, after) = match rest.find("/*@") {
                Some(k) => {
                    let end = rest[k..].find("@*/").ok_or("annotations: an unfinished marker")? + k;
                    let id = &rest[k + 3..end];
                    let (g, i) = id.split_once('.').ok_or_else(|| format!("annotations: bad marker {id}"))?;
                    let g: usize = g.parse().map_err(|_| format!("annotations: bad marker {id}"))?;
                    let i: usize = i.parse().map_err(|_| format!("annotations: bad marker {id}"))?;
                    (&rest[..k], Some((g, i)), &rest[end + 3..])
                }
                None => (rest, None, ""),
            };
            match stack.last_mut() {
                Some(f) => f.cur.push(text),
                None => root.push(text),
            }
            let Some((g, i)) = mark else { break };
            rest = after;
            let group = self.groups.get(g).ok_or_else(|| format!("annotations: no group {g}"))?;
            let moved = || format!("{}: the minifier moved or dropped this group's code (keep its comments between statements)", group.at);
            if i == 0 {
                stack.push(Frame { g, next: 1, members: Vec::new(), cur: Buf::default() });
                continue;
            }
            let f = stack.last_mut().filter(|f| f.g == g && f.next == i).ok_or_else(moved)?;
            let member = std::mem::take(&mut f.cur).text;
            let member = match (&group.auto, group.js) {
                // the stripper may leave a space next to a marker; js_glue puts back the ones needed
                // the text keeps what separates the members (it parses as it was): drop it
                (Some(site), _) if i < group.members => member.trim().strip_suffix(site.gap(i - 1)).unwrap_or(member.trim()).trim(),
                (Some(_), _) => member.trim(),
                (None, true) => member.trim().trim_matches(';').trim(),
                (None, false) => member.trim(),
            };
            if member.is_empty() {
                return Err(format!("{}: member {} is empty (the minifier dropped it?)", group.at, i));
            }
            f.members.push(member.to_string());
            f.next += 1;
            if i < group.members {
                continue;
            }
            let f = stack.pop().unwrap();
            let order = &choices[g];
            let text = match (group.kind, &group.auto) {
                (GroupKind::Alternative, Some(site)) if !site.forms.is_empty() => {
                    let (pre, sep, post) = &site.forms[order[0]];
                    let mut out = pre.clone();
                    for (n, m) in f.members.iter().enumerate() {
                        if n > 0 {
                            js_glue(&mut out, sep);
                        }
                        js_glue(&mut out, m);
                    }
                    js_glue(&mut out, post);
                    out
                }
                (GroupKind::Alternative, Some(site)) if !site.alts.is_empty() => site.alts[order[0]].clone(),
                (GroupKind::Alternative, _) => f.members[order[0]].clone(),
                (GroupKind::Reorder, Some(site)) => {
                    let mut out = String::new();
                    for (n, &k) in order.iter().enumerate() {
                        if n > 0 {
                            let sep = match &site.flipped {
                                Some(fl) if order[0] == 1 => fl.as_str(),
                                _ => site.gap(n - 1),
                            };
                            js_glue(&mut out, sep);
                        }
                        js_glue(&mut out, &f.members[k]);
                    }
                    out
                }
                (GroupKind::Reorder, None) => {
                    let parts: Vec<&str> = order.iter().map(|&k| f.members[k].as_str()).collect();
                    parts.join(if group.js { ";" } else { "" })
                }
            };
            let buf = match stack.last_mut() {
                Some(p) => &mut p.cur,
                None => &mut root,
            };
            if group.auto.is_some() {
                // a found group sits inside code: its ends may meet a word or an operator
                buf.glue = true;
                buf.push(&text);
                buf.glue = true;
            } else {
                buf.push(&text);
                // the statement after a script group needs its `;` (the members lost theirs)
                buf.sep = group.js;
            }
        }
        if let Some(f) = stack.last() {
            return Err(format!("{}: the minifier moved or dropped this group's end", self.groups[f.g].at));
        }
        Ok(root.text)
    }
}

/// A page cut up for `write`: its text, slots `S` for what differs from page to page, and the groups
/// with their members.
#[derive(Clone, Debug)]
pub enum Piece<S> {
    Text(String),
    Slot(S),
    /// a group's number and members
    Group(usize, Vec<Vec<Piece<S>>>),
}

impl Annotations {
    /// The pieces of a page, its texts holding the groups' markers, with the groups taken out of the
    /// texts. The page must be one `resolve` takes.
    pub fn nest<S>(&self, page: Vec<Piece<S>>) -> Result<Vec<Piece<S>>> {
        let mut root = Vec::new();
        // the open groups: the number, the members so far and the one being read
        type Open<S> = (usize, Vec<Vec<Piece<S>>>, Vec<Piece<S>>);
        let mut open: Vec<Open<S>> = Vec::new();
        for piece in page {
            let Piece::Text(text) = piece else {
                open.last_mut().map_or(&mut root, |o| &mut o.2).push(piece);
                continue;
            };
            let mut rest = text.as_str();
            loop {
                let at = rest.find("/*@").unwrap_or(rest.len());
                if at > 0 {
                    open.last_mut().map_or(&mut root, |o| &mut o.2).push(Piece::Text(rest[..at].to_string()));
                }
                if at == rest.len() {
                    break;
                }
                let bad = || format!("annotations: bad marker in {}", &rest[at..]);
                let (id, after) = rest[at + 3..].split_once("@*/").ok_or_else(bad)?;
                let (g, i) = id.split_once('.').ok_or_else(bad)?;
                let (g, i): (usize, usize) = (g.parse().map_err(|_| bad())?, i.parse().map_err(|_| bad())?);
                rest = after;
                if i == 0 {
                    open.push((g, Vec::new(), Vec::new()));
                    continue;
                }
                let o = open.last_mut().filter(|o| o.0 == g && o.1.len() + 1 == i).ok_or_else(|| format!("annotations: marker {id} out of place"))?;
                o.1.push(std::mem::take(&mut o.2));
                if i == self.groups[g].members {
                    let (g, members, _) = open.pop().unwrap();
                    open.last_mut().map_or(&mut root, |o| &mut o.2).push(Piece::Group(g, members));
                }
            }
        }
        Ok(root)
    }

    /// Adds the page of these pieces (nest) to `out`, each group as chosen: the text `resolve` gives
    /// for the page with the slots filled in, without assembling that first (the size search's cost
    /// makes a page per candidate).
    pub fn write<S>(&self, pieces: &[Piece<S>], choices: &[Vec<usize>], slot: &impl Fn(&S, &mut String), out: &mut String) {
        let start = out.len();
        // Buf's
        let (mut sep, mut glue) = (false, false);
        for p in pieces {
            let at = out.len();
            let mut group = None;
            match p {
                Piece::Text(t) => out.push_str(t),
                Piece::Slot(s) => slot(s, out),
                Piece::Group(g, members) => {
                    group = Some(&self.groups[*g]);
                    glue |= self.groups[*g].auto.is_some();
                    self.write_group(*g, members, choices, slot, out);
                }
            }
            if out.len() > at {
                if sep && !out[at..].starts_with([';', '}', ')']) {
                    out.insert(at, ';');
                } else if glue {
                    glue_at(out, start, at);
                }
                (sep, glue) = (false, false);
            }
            match group {
                Some(g) if g.auto.is_some() => glue = true,
                Some(g) => sep = g.js,
                None => {}
            }
        }
    }

    fn write_group<S>(&self, g: usize, members: &[Vec<Piece<S>>], choices: &[Vec<usize>], slot: &impl Fn(&S, &mut String), out: &mut String) {
        let (group, order, start) = (&self.groups[g], &choices[g], out.len());
        let glued = |out: &mut String, s: &str| {
            let at = out.len();
            out.push_str(s);
            glue_at(out, start, at);
        };
        let member = |out: &mut String, k: usize| {
            let at = out.len();
            self.write(&members[k], choices, slot, out);
            // the text from `at` on without what `end` and `start` leave out of it
            let cut = |out: &mut String, end: fn(&str) -> &str, start: fn(&str) -> &str| {
                out.truncate(at + end(&out[at..]).len());
                let lead = out.len() - at - start(&out[at..]).len();
                if lead > 0 {
                    out.replace_range(at..at + lead, "");
                }
            };
            let trim = |out: &mut String| cut(out, str::trim_end, str::trim_start);
            trim(out);
            match &group.auto {
                Some(site) if k + 1 < group.members => {
                    if out[at..].ends_with(site.gap(k)) {
                        out.truncate(out.len() - site.gap(k).len());
                        trim(out);
                    }
                }
                Some(_) => {}
                None if group.js => {
                    cut(out, |s| s.trim_end_matches(';'), |s| s.trim_start_matches(';'));
                    trim(out);
                }
                None => {}
            }
        };
        match (group.kind, &group.auto) {
            (GroupKind::Alternative, Some(site)) if !site.forms.is_empty() => {
                let (pre, sep, post) = &site.forms[order[0]];
                out.push_str(pre);
                for k in 0..members.len() {
                    if k > 0 {
                        glued(out, sep);
                    }
                    let at = out.len();
                    member(out, k);
                    glue_at(out, start, at);
                }
                glued(out, post);
            }
            (GroupKind::Alternative, Some(site)) if !site.alts.is_empty() => out.push_str(&site.alts[order[0]]),
            (GroupKind::Alternative, _) => member(out, order[0]),
            (GroupKind::Reorder, Some(site)) => {
                for (n, &k) in order.iter().enumerate() {
                    if n > 0 {
                        glued(out, site.flipped.as_deref().filter(|_| order[0] == 1).unwrap_or(site.gap(n - 1)));
                    }
                    let at = out.len();
                    member(out, k);
                    glue_at(out, start, at);
                }
            }
            (GroupKind::Reorder, None) => {
                for (n, &k) in order.iter().enumerate() {
                    if n > 0 && group.js {
                        out.push(';');
                    }
                    member(out, k);
                }
            }
        }
    }
}

/// js_glue for text already in place: `out[start..at]` and what follows it.
fn glue_at(out: &mut String, start: usize, at: usize) {
    if at > start && at < out.len() && runs_together(out.as_bytes()[at - 1], out.as_bytes()[at]) {
        out.insert(at, ' ');
    }
}

/// Text being assembled; sep: a `;` is due before the next text unless it brings one (or `}`);
/// glue: the next text meets script code where a marker was (js_glue).
#[derive(Default)]
struct Buf {
    text: String,
    sep: bool,
    glue: bool,
}

impl Buf {
    fn push(&mut self, s: &str) {
        if s.is_empty() {
            return;
        }
        if self.sep && !s.starts_with([';', '}', ')']) {
            self.text.push(';');
        }
        self.sep = false;
        if std::mem::take(&mut self.glue) {
            js_glue(&mut self.text, s);
        } else {
            self.text.push_str(s);
        }
    }
}

/// Appends script code where a marker was: a space where the two sides would run together (two
/// words, `+ +`, `- -`, `/ /`, `/ *`).
pub fn js_glue(out: &mut String, s: &str) {
    if let (Some(&a), Some(&b)) = (out.as_bytes().last(), s.as_bytes().first())
        && runs_together(a, b)
    {
        out.push(' ');
    }
    out.push_str(s);
}

fn runs_together(a: u8, b: u8) -> bool {
    let word = |c: u8| c.is_ascii_alphanumeric() || c == b'_' || c == b'$' || c >= 0x80;
    (word(a) && word(b)) || (a == b && matches!(a, b'+' | b'-')) || (a == b'/' && matches!(b, b'/' | b'*'))
}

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
                return Err(format!("{}: a shader #alternative between declarations holds whole functions with the same header", ms[0].here));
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
    edits.sort_by_key(|e| (e.0, e.1));
    let mut out = String::with_capacity(text.len() + edits.len() * 16);
    let mut pos = 0;
    for (from, to, insert) in edits {
        out.push_str(&text[pos..from]);
        out.push_str(&insert);
        pos = to;
    }
    out.push_str(&text[pos..]);
    Ok(out)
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
                    return Err(format!("{here}: the functions of a #alternative between declarations have the same header: `{h}` differs from `{header}`"));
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
    edits.sort_by_key(|e| (e.0, e.1));
    let mut out = String::with_capacity(text.len() + edits.len() * 16);
    let mut pos = 0;
    for (from, to, insert) in edits {
        out.push_str(&text[pos..from]);
        out.push_str(&insert);
        pos = to;
    }
    out.push_str(&text[pos..]);
    Ok(out)
}

/// The first annotation in the internal line form on the line: (its offset, the keyword).
fn find_line_annotation(line: &str) -> Option<(usize, &'static str)> {
    let mut from = 0;
    while let Some(k) = line[from..].find(LINE_FORM) {
        let at = from + k;
        let word: String = line[at + LINE_FORM.len()..].chars().take_while(|c| c.is_ascii_alphabetic()).collect();
        if let Some(kw) = KEYWORDS.iter().find(|kw| kw.0 == word) {
            return Some((at, kw.0));
        }
        from = at + LINE_FORM.len();
    }
    None
}

/// The call an expression group is while the script is parsed (to_alt_calls).
const ALT_CALL: &str = "__MGALT__";

/// For Oxc: expression groups as calls (to_alt_calls), and each other marker becomes
/// `;debugger;`; returns those markers in order. An error if the script has its own `debugger`.
pub fn to_debugger(js: &str) -> Result<(String, Vec<String>)> {
    if !js.contains("/*@") {
        return Ok((js.to_string(), Vec::new()));
    }
    if has_word(js, "debugger") {
        return Err("annotations: the script has a debugger statement, which the minifier's markers use".into());
    }
    let js = to_alt_calls(js)?;
    let mut out = String::with_capacity(js.len());
    let mut ids = Vec::new();
    let mut rest = js.as_str();
    while let Some(k) = rest.find("/*@") {
        let end = rest[k..].find("@*/").ok_or("annotations: an unfinished marker")? + k + 3;
        out.push_str(&rest[..k]);
        out.push_str(";debugger;");
        ids.push(rest[k..end].to_string());
        rest = &rest[end..];
    }
    out.push_str(rest);
    Ok((out, ids))
}

/// The script's groups inside expressions (the first marker right after `=`, `(`, `,`, an
/// operator or `return`) as calls, `__MGALT__(g,(member),(member))`, so that the script parses
/// (markers between two members don't): Oxc and the build's other passes treat each member as
/// an expression of its own. from_alt_calls makes them markers again. The other markers stay.
pub fn to_alt_calls(js: &str) -> Result<String> {
    if !js.contains("/*@") {
        return Ok(js.to_string());
    }
    // the markers: (start, end, group and index)
    let mut marks = Vec::new();
    let mut from = 0;
    while let Some(k) = js[from..].find("/*@") {
        let at = from + k;
        let end = js[at..].find("@*/").ok_or("annotations: an unfinished marker")? + at + 3;
        let gi = js[at + 3..end - 3].split_once('.').and_then(|(g, i)| Some((g.parse::<usize>().ok()?, i.parse::<usize>().ok()?)));
        marks.push((at, end, gi));
        from = end;
    }
    let mut last: HashMap<usize, usize> = HashMap::new();
    for &(_, _, gi) in &marks {
        if let Some((g, i)) = gi {
            let n = last.entry(g).or_insert(0);
            *n = (*n).max(i);
        }
    }
    let expression: std::collections::HashSet<usize> =
        marks.iter().filter_map(|&(at, _, gi)| gi.filter(|&(g, i)| i == 0 && last[&g] >= 2 && in_expression(&js[..at])).map(|(g, _)| g)).collect();
    if expression.is_empty() {
        return Ok(js.to_string());
    }
    let mut out = String::with_capacity(js.len());
    let mut pos = 0;
    for &(at, end, gi) in &marks {
        let Some((g, i)) = gi.filter(|(g, _)| expression.contains(g)) else { continue };
        out.push_str(&js[pos..at]);
        pos = end;
        if i == 0 {
            out.push_str(&format!("{ALT_CALL}({g},("));
        } else if i < last[&g] {
            out.push_str("),(");
        } else {
            out.push_str("))");
        }
    }
    out.push_str(&js[pos..]);
    Ok(out)
}

/// Whether code right after `before` is inside an expression: after an operator, `=`, `(`, `[`,
/// `,`, `?` or a keyword that takes an expression (comments, markers and space skipped).
fn in_expression(before: &str) -> bool {
    let mut b = before;
    loop {
        b = b.trim_end();
        if b.ends_with("*/") {
            match b.rfind("/*") {
                Some(k) => b = &b[..k],
                None => return false,
            }
            continue;
        }
        let line = b.rfind('\n').map_or(0, |k| k + 1);
        if let Some(k) = b[line..].find("//") {
            b = &b[..line + k];
            continue;
        }
        break;
    }
    let Some(c) = b.chars().last() else { return false };
    if "=([,?+-*/%&|^!~<>".contains(c) {
        return true;
    }
    let word: String = b.chars().rev().take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '$').collect::<Vec<_>>().into_iter().rev().collect();
    matches!(word.as_str(), "return" | "typeof" | "void" | "in" | "of" | "new" | "delete" | "await" | "yield" | "instanceof")
}

/// After Oxc: the `debugger` statements back to their markers, in order (the expression groups
/// stay calls: from_alt_calls).
pub fn from_debugger(js: &str, ids: &[String]) -> Result<String> {
    if ids.is_empty() {
        return Ok(js.to_string());
    }
    let stmt: Vec<&String> = ids.iter().collect();
    let mut out = String::with_capacity(js.len());
    let mut rest = js;
    let mut n = 0;
    while let Some(k) = find_word(rest, "debugger") {
        out.push_str(&rest[..k]);
        let id = stmt.get(n).ok_or("annotations: the minifier added debugger statements")?;
        out.push_str(id);
        n += 1;
        rest = &rest[k + "debugger".len()..];
    }
    out.push_str(rest);
    if n != stmt.len() {
        return Err(format!("annotations: the minifier dropped {} of the markers (a group in dead code?)", stmt.len() - n));
    }
    Ok(out)
}

/// The expression groups' calls (to_alt_calls) back to their markers. A member keeps
/// parentheses where the code around would read it otherwise.
pub fn from_alt_calls(js: &str) -> Result<String> {
    if !js.contains(ALT_CALL) {
        return Ok(js.to_string());
    }
    use oxc::allocator::Allocator;
    use oxc::ast::ast::*;
    use oxc::ast_visit::{walk, Visit};
    use oxc::span::{GetSpan, SourceType};

    #[derive(Default)]
    struct Calls {
        /// (start, end, group, members: (start, end, needs parentheses where any expression
        /// may stand, needs them elsewhere))
        calls: Vec<(u32, u32, usize, Vec<(u32, u32, bool, bool)>)>,
        /// where any expression but a sequence may stand
        open: std::collections::HashSet<(u32, u32)>,
    }
    fn span(e: &Expression) -> (u32, u32) {
        (e.span().start, e.span().end)
    }
    impl<'a> Visit<'a> for Calls {
        fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
            if let Expression::Identifier(id) = &it.callee
                && id.name == ALT_CALL
                && let Some(Argument::NumericLiteral(g)) = it.arguments.first()
            {
                let members = it.arguments[1..]
                    .iter()
                    .filter_map(|a| a.as_expression())
                    .map(|a| {
                        // a member as written: `(a+b)` stands for `a+b`, comments in it kept
                        let (e, inside) = match a {
                            Expression::ParenthesizedExpression(p) => (&p.expression, 1),
                            e => (e, 0),
                        };
                        let simple = matches!(
                            e,
                            Expression::Identifier(_)
                                | Expression::NumericLiteral(_)
                                | Expression::StringLiteral(_)
                                | Expression::BooleanLiteral(_)
                                | Expression::NullLiteral(_)
                                | Expression::TemplateLiteral(_)
                                | Expression::StaticMemberExpression(_)
                                | Expression::ComputedMemberExpression(_)
                                | Expression::CallExpression(_)
                                | Expression::ParenthesizedExpression(_)
                                | Expression::ArrayExpression(_)
                                | Expression::ThisExpression(_)
                        );
                        (a.span().start + inside, a.span().end - inside, matches!(e, Expression::SequenceExpression(_)), !simple)
                    })
                    .collect();
                self.calls.push((it.span.start, it.span.end, g.value as usize, members));
            }
            for a in &it.arguments {
                if let Some(e) = a.as_expression() {
                    self.open.insert(span(e));
                }
            }
            walk::walk_call_expression(self, it);
        }
        fn visit_variable_declarator(&mut self, it: &VariableDeclarator<'a>) {
            if let Some(e) = &it.init {
                self.open.insert(span(e));
            }
            walk::walk_variable_declarator(self, it);
        }
        fn visit_assignment_expression(&mut self, it: &AssignmentExpression<'a>) {
            self.open.insert(span(&it.right));
            walk::walk_assignment_expression(self, it);
        }
        fn visit_return_statement(&mut self, it: &ReturnStatement<'a>) {
            if let Some(e) = &it.argument {
                self.open.insert(span(e));
            }
            walk::walk_return_statement(self, it);
        }
        fn visit_parenthesized_expression(&mut self, it: &ParenthesizedExpression<'a>) {
            self.open.insert(span(&it.expression));
            walk::walk_parenthesized_expression(self, it);
        }
        fn visit_conditional_expression(&mut self, it: &ConditionalExpression<'a>) {
            self.open.insert(span(&it.consequent));
            self.open.insert(span(&it.alternate));
            walk::walk_conditional_expression(self, it);
        }
    }

    let allocator = Allocator::default();
    let parsed = oxc::parser::Parser::new(&allocator, js, SourceType::script()).parse();
    if parsed.diagnostics.has_errors() {
        return Err(format!("annotations: the minified script doesn't parse: {:?}", parsed.diagnostics.first()));
    }
    let mut c = Calls::default();
    c.visit_program(&parsed.program);
    c.calls.sort_by_key(|c| c.0);
    let mut seen = std::collections::HashSet::new();
    for call in &c.calls {
        if !seen.insert(call.2) {
            return Err(format!("annotations: the minifier copied the expression group {}", call.2));
        }
    }
    // js[a..b] with the calls in it as markers (one parse: markers between members don't parse)
    fn render(js: &str, a: u32, b: u32, c: &Calls, out: &mut String) {
        let mut pos = a;
        for (start, end, g, members) in &c.calls {
            if *start < pos || *end > b {
                continue;
            }
            out.push_str(&js[pos as usize..*start as usize]);
            let open = c.open.contains(&(*start, *end));
            for (i, &(ma, mb, seq, other)) in members.iter().enumerate() {
                out.push_str(&marker(*g, i));
                let paren = (open && seq) || (!open && other);
                if paren {
                    out.push('(');
                }
                render(js, ma, mb, c, out);
                if paren {
                    out.push(')');
                }
            }
            out.push_str(&marker(*g, members.len()));
            pos = *end;
        }
        out.push_str(&js[pos as usize..b as usize]);
    }
    let mut out = String::with_capacity(js.len());
    render(js, 0, js.len() as u32, &c, &mut out);
    Ok(out)
}

fn find_word(s: &str, w: &str) -> Option<usize> {
    let b = s.as_bytes();
    let ident = |c: u8| c.is_ascii_alphanumeric() || c == b'_' || c == b'$';
    let mut from = 0;
    while let Some(k) = s[from..].find(w) {
        let at = from + k;
        let end = at + w.len();
        if (at == 0 || !ident(b[at - 1])) && (end == b.len() || !ident(b[end])) {
            return Some(at);
        }
        from = at + 1;
    }
    None
}

fn has_word(s: &str, w: &str) -> bool {
    find_word(s, w).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_and_resolves_nested_groups() {
        let mut m = Annotations::default();
        let js = &"x=0;\n// #reorder\na=1; // #and\n// #alternative\nb=t/2; // #or\nb=t*.5; // #endalternative\n// #and\nc=3; // #endreorder\ny=1;\n".replace("// #", LINE_FORM);
        let marked = m.mark(js, true, "s.js").unwrap();
        assert_eq!(m.groups.len(), 2);
        assert_eq!((m.groups[0].members, m.groups[1].members), (3, 2));
        let page = marked.replace('\n', "");
        assert_eq!(m.resolve(&page, &m.identity()).unwrap(), "x=0;a=1;b=t/2;c=3;y=1;");
        let choices = vec![vec![2, 1, 0], vec![1, 0]];
        assert_eq!(m.resolve(&page, &choices).unwrap(), "x=0;c=3;b=t*.5;a=1;y=1;");
    }

    #[test]
    fn page_members_join_without_separator() {
        let mut m = Annotations::default();
        let html = &"<div style=\"top:0;\n// #reorder\ncolor:#fff; // #and\nfont-size:9vh; // #endreorder\nleft:0\">".replace("// #", LINE_FORM);
        let page = m.mark(html, false, "i.html").unwrap().replace('\n', "");
        assert_eq!(m.resolve(&page, &[vec![1, 0]]).unwrap(), "<div style=\"top:0;font-size:9vh;color:#fff;left:0\">");
    }

    /// `/*@WEBGL*/.name`: a call on the WebGL context inside `with`, carried as WEBGL_WITH.name.
    #[test]
    fn webgl_with_calls() {
        let (text, _) = block_annotations("with(g)/*@WEBGL*/.drawArrays(4,0,3),/*@WEBGL*/.clear(0)", "t").unwrap();
        assert_eq!(text, "with(g)WEBGL_WITH_CONTEXT.drawArrays(4,0,3),WEBGL_WITH_CONTEXT.clear(0)");
        assert!(block_annotations("/*@WEBGL*/ drawArrays(4,0,3)", "t").unwrap_err().contains("write /*@WEBGL*/.method"));
        assert!(block_annotations("/*@WEBGL g*/.clear(0)", "t").unwrap_err().contains("takes nothing"));
        assert!(block_annotations("/*@webgl*/.clear(0)", "t").unwrap_err().contains("upper case"));
    }

    #[test]
    fn block_form_and_name_annotations() {
        let (text, pins) = block_annotations("/*@REORDER*/a=1; /*@AND*/b=2; /*@END_REORDER*/\nvar x /*@KEEP*/=1;var long_name/*@NAME q*/=2;/*@__PURE__*/f()", "t").unwrap();
        assert_eq!(text.replace(LINE_FORM, "// #"), "// #reorder\na=1; // #and\nb=2; // #endreorder\n\nvar x =1;var long_name=2;/*@__PURE__*/f()");
        assert_eq!(pins, vec![Pin { name: "x".into(), to: None }, Pin { name: "long_name".into(), to: Some("q".into()) }]);
        assert!(block_annotations("/*@KEEP*/x", "t").is_err());
        assert!(block_annotations("x/*@NAME 1+*/", "t").is_err());
        // strict: upper case only, no typos
        assert!(block_annotations("/*@reorder*/a;/*@END_REORDER*/", "t").is_err());
        assert!(block_annotations("/*@END_REODER*/", "t").is_err());
    }

    #[test]
    fn line_comments_are_not_annotations() {
        let js = "// #reorder\na=1; // #and\nb=2; // #or\n/*@REORDER*/c=3; /*@AND*/d=4; /*@END_REORDER*/";
        let (text, _) = block_annotations(js, "t").unwrap();
        let mut m = Annotations::default();
        let marked = m.mark(&text, true, "t").unwrap();
        assert_eq!((m.groups.len(), m.groups[0].members), (1, 2));
        assert!(marked.starts_with("// #reorder\na=1; // #and\nb=2; // #or\n"), "{marked}");
        let glsl = "// #alternative\nfloat f(){return 1.;} // #or\nvoid main(){ // #reorder\nfloat a=f(); // #endreorder\n}\n";
        let (text, _) = block_annotations(glsl, "t").unwrap();
        assert_eq!(shader_marks(&text, "t", &mut 0).unwrap(), glsl);
    }

    #[test]
    fn debugger_markers_round_trip() {
        let (js, ids) = to_debugger("a=1;/*@0.0@*/b=2;/*@0.1@*/c=3;/*@0.2@*/").unwrap();
        assert_eq!(js, "a=1;;debugger;b=2;;debugger;c=3;;debugger;");
        // as Oxc prints it
        let back = from_debugger("a=1;debugger;b=2;debugger;c=3;debugger", &ids).unwrap();
        let mut m = Annotations::default();
        m.groups.push(Group { kind: GroupKind::Reorder, members: 2, js: true, at: String::new(), auto: None, found: false });
        assert_eq!(m.resolve(&back, &[vec![1, 0]]).unwrap(), "a=1;c=3;b=2");
        assert!(from_debugger("a=1;debugger;b=2", &ids).is_err());
    }

    #[test]
    fn expression_groups_go_through_the_minifier() {
        // an alternative inside an expression, and one inside it; a statement group around
        let js = "/*@0.0@*/x=/*@1.0@*/t/2/*@1.1@*/t*.5/*@1.2@*/;/*@0.1@*/z=f(/*@2.0@*/1e3/*@2.1@*/k+1/*@2.2@*/)*2;/*@0.2@*/";
        let (marked, ids) = to_debugger(js).unwrap();
        assert!(marked.contains("__MGALT__(1,(t/2),(t*.5))"), "{marked}");
        let (min, _) = crate::js::minify(&marked, "g", &[], 0).unwrap();
        let back = from_alt_calls(&from_debugger(&min, &ids).unwrap()).unwrap();
        let mut m = Annotations::default();
        for n in [2, 2, 2] {
            m.groups.push(Group { kind: GroupKind::Alternative, members: n, js: true, at: String::new(), auto: None, found: false });
        }
        m.groups[0].kind = GroupKind::Reorder;
        let all = |c: &[Vec<usize>]| m.resolve(&back, c).unwrap();
        // the members print as the minifier wrote them, parenthesized where they need it
        assert_eq!(all(&[vec![0, 1], vec![0], vec![0]]), "x=t/2;z=f(1e3)*2");
        assert_eq!(all(&[vec![1, 0], vec![1], vec![1]]), "z=f(k+1)*2;x=t*.5");
        // an operand: parentheses kept
        let (marked, ids) = to_debugger("y=2*/*@0.0@*/a+b/*@0.1@*/c/*@0.2@*/").unwrap();
        let (min, _) = crate::js::minify(&marked, "g", &[], 0).unwrap();
        let back = from_alt_calls(&from_debugger(&min, &ids).unwrap()).unwrap();
        let mut m = Annotations::default();
        m.groups.push(Group { kind: GroupKind::Alternative, members: 2, js: true, at: String::new(), auto: None, found: false });
        assert_eq!(m.resolve(&back, &[vec![0]]).unwrap(), "y=2*(a+b)");
        assert!(in_expression("return ") && in_expression("a = // x\n") && !in_expression("a();") && !in_expression("{ /* x */"));
    }
}
