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
//! `resolve` finally prints each group as the search chose. script.rs takes the markers through Oxc,
//! shader.rs reads the shaders' groups.

mod script;
mod shader;

pub use script::{ALT_CALL, from_alt_calls, from_debugger, group_spans, to_alt_calls, to_debugger};
pub use shader::shader_marks;

use crate::glsl::parse::Result;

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
    /// an alternative of one member: the spellings it may print as (the member is `alts[0]`)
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
        let upper = !word.is_empty()
            && word.starts_with(|c: char| c.is_ascii_uppercase())
            && word.chars().all(|c| c.is_ascii_uppercase() || c == '_');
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
        } else if let Some(call) = crate::page::webgl_call(word, arg) {
            // a whole call whose arguments the search picks
            out.push_str(&call.map_err(|e| format!("{here}: {e}"))?);
            if !continues(&text[end..]) {
                out.push(';');
            }
        } else if word == "KEEP" || word == "NAME" {
            // the identifier just before
            let before = out.trim_end();
            let ident: String = before
                .chars()
                .rev()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '$')
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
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
            return Err(format!(
                "{here}: no such annotation (REORDER, AND, END_REORDER, ALTERNATIVE, OR, END_ALTERNATIVE, KEEP, NAME, WEBGL, WEBGL_BUFFER_DATA, \
                 WEBGL_VERTEX_ATTRIB_POINTER, WEBGL_GET_EXTENSION)"
            ));
        } else if WRITTEN.iter().any(|w| w.0.eq_ignore_ascii_case(word))
            || ["keep", "name", "webgl"].iter().any(|w| w.eq_ignore_ascii_case(word))
            || crate::page::webgl_call(&word.to_ascii_uppercase(), arg).is_some()
        {
            return Err(format!("{here}: annotations are upper case (/*@{}*/)", word.to_ascii_uppercase()));
        } else {
            out.push_str(&text[at..end]);
        }
        pos = end;
    }
    out.push_str(&text[pos..]);
    Ok((out, pins))
}

/// Whether the code after an annotation that stands for a call goes on with it, or ends the statement itself.
fn continues(mut after: &str) -> bool {
    loop {
        after = after.trim_start();
        after = if let Some(line) = after.strip_prefix("//") {
            line.split_once('\n').map_or("", |l| l.1)
        } else if after.starts_with("/*") && !after.starts_with("/*@") {
            after.split_once("*/").map_or("", |c| c.1)
        } else {
            return after.starts_with([';', ',', ')', ']', '}', '.', '?', ':', '|', '&', '=']);
        }
    }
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
                let o = open
                    .last_mut()
                    .filter(|o| o.0 == g && o.1.len() + 1 == i)
                    .ok_or_else(|| format!("annotations: marker {id} out of place"))?;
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

    fn write_group<S>(
        &self,
        g: usize,
        members: &[Vec<Piece<S>>],
        choices: &[Vec<usize>],
        slot: &impl Fn(&S, &mut String),
        out: &mut String,
    ) {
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
fn js_glue(out: &mut String, s: &str) {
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

#[cfg(test)]
mod tests {
    use super::script::in_expression;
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
        let html =
            &"<div style=\"top:0;\n// #reorder\ncolor:#fff; // #and\nfont-size:9vh; // #endreorder\nleft:0\">".replace("// #", LINE_FORM);
        let page = m.mark(html, false, "i.html").unwrap().replace('\n', "");
        assert_eq!(m.resolve(&page, &[vec![1, 0]]).unwrap(), "<div style=\"top:0;font-size:9vh;color:#fff;left:0\">");
    }

    /// `/*@WEBGL_BUFFER_DATA*/` and the like: a call, a statement of its own unless the code goes on.
    #[test]
    fn webgl_call_annotations() {
        let of = |js: &str| block_annotations(js, "t").map(|r| r.0);
        let call = of("/*@WEBGL_VERTEX_ATTRIB_POINTER*/").unwrap();
        assert!(call.contains(".vertexAttribPointer(0,2,5126,0,0,0") && call.ends_with(");"), "{call}");
        let call = call.trim_end_matches(';');
        assert_eq!(of("/*@WEBGL_VERTEX_ATTRIB_POINTER*/ // g.x()\n[a]").unwrap(), format!("{call}; // g.x()\n[a]"));
        assert_eq!(of("a,/*@WEBGL_VERTEX_ATTRIB_POINTER*/ /* b */ ,c").unwrap(), format!("a,{call} /* b */ ,c"));
        assert!(of("/*@WEBGL_GET_EXTENSION OES_texture_float*/").unwrap().contains(".getExtension(`OES_texture_float`"));
        assert!(of("/*@WEBGL_GET_EXTENSION*/").unwrap_err().contains("write /*@WEBGL_GET_EXTENSION"));
        assert!(of("/*@WEBGL_BUFFER_DATA 1*/").unwrap_err().contains("takes nothing"));
        assert!(of("/*@webgl_buffer_data*/").unwrap_err().contains("upper case"));
        assert!(of("/*@WEBGL_BUFER_DATA*/").unwrap_err().contains("no such annotation"));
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
        let (text, pins) = block_annotations(
            "/*@REORDER*/a=1; /*@AND*/b=2; /*@END_REORDER*/\nvar x /*@KEEP*/=1;var long_name/*@NAME q*/=2;/*@__PURE__*/f()",
            "t",
        )
        .unwrap();
        assert_eq!(
            text.replace(LINE_FORM, "// #"),
            "// #reorder\na=1; // #and\nb=2; // #endreorder\n\nvar x =1;var long_name=2;/*@__PURE__*/f()"
        );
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
