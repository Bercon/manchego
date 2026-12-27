//! The markup written otherwise: tags and attributes in capitals, attributes in another order or in
//! quotes, a line break for a space between them, and the declarations of a `style` in another order and
//! with other spaces. A browser makes the same elements of all of these.
//!
//! After the search and the spare bytes (`spare`), on the page they ended with.

use crate::recode::{self, Care, Coded, Coding, Effort, Follower, Meter, Page};
use crate::report::intro::PartSpan;
use crate::report::lex::lex_page;
use crate::report::{Kind, Lang, Token};
use crate::search::optimizer::par_map;
use std::cell::RefCell;

/// The most changes one after another.
const ROUNDS: usize = 8;
/// How many pages, the smallest as followed, have their coding improved, and for how long.
const TRIED: usize = 4;
const EFFORT: Effort = Effort { chains: 16, steps: 10_000 };

/// What a script or a style may see the difference with: an attribute's text, the order of attributes or
/// of declarations.
const SEEN: [&str; 8] = ["etAttribute", "asAttribute", ".attributes", "HTML", "cssText", "XMLSerializer", ".style[", "[style"];
/// The elements whose contents are text, whatever tags seem to be in it.
const RAW: [&str; 9] = ["<title", "<textarea", "<noscript", "<xmp", "<iframe", "<noembed", "<noframes", "<plaintext", "<template"];

/// The properties whose declarations may trade places: each with its family, and whether it stands for
/// others of that family. Two of one family trade only if neither does. Any other property stays put, and
/// so do all beside it.
const PROPERTIES: [(&str, &str, bool); 41] = [
    ("position", "position", false),
    ("left", "inset", false),
    ("top", "inset", false),
    ("right", "inset", false),
    ("bottom", "inset", false),
    ("inset", "inset", true),
    ("width", "size", false),
    ("height", "size", false),
    ("min-width", "size", false),
    ("min-height", "size", false),
    ("max-width", "size", false),
    ("max-height", "size", false),
    ("cursor", "cursor", false),
    ("opacity", "opacity", false),
    ("z-index", "z-index", false),
    ("display", "display", false),
    ("visibility", "visibility", false),
    ("color", "color", false),
    ("background", "background", true),
    ("background-color", "background", false),
    ("margin", "margin", true),
    ("margin-left", "margin", false),
    ("margin-top", "margin", false),
    ("padding", "padding", true),
    ("padding-left", "padding", false),
    ("padding-top", "padding", false),
    ("border", "border", true),
    ("overflow", "overflow", true),
    ("font", "font", true),
    ("font-size", "font", false),
    ("font-family", "font", false),
    ("font-weight", "font", false),
    ("font-style", "font", false),
    ("line-height", "font", false),
    ("text-align", "text-align", false),
    ("letter-spacing", "letter-spacing", false),
    ("white-space", "white-space", true),
    ("transform", "transform", false),
    ("filter", "filter", false),
    ("image-rendering", "image-rendering", false),
    ("object-fit", "object-fit", false),
];

/// A page with its markup written otherwise.
pub struct Rewritten {
    pub page: String,
    /// where its shader parts are
    pub spans: Vec<PartSpan>,
    pub coding: Coding,
    /// what the markup was and is, and the bits saved
    pub from: String,
    pub to: String,
    pub saved: u32,
}

/// An attribute: the space before it, its name, and its value as written, if it has one.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Attribute {
    space: String,
    name: String,
    value: Option<String>,
}

/// A tag: where it is, its name with the `<` or `</`, its attributes, and the space before its `>`.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Tag {
    at: (usize, usize),
    name: String,
    attributes: Vec<Attribute>,
    last: String,
}

impl Tag {
    fn text(&self) -> String {
        let mut out = self.name.clone();
        for a in &self.attributes {
            out += &a.space;
            out += &a.name;
            if let Some(v) = &a.value {
                out.push('=');
                out += v;
            }
        }
        out + &self.last + ">"
    }

    /// What a browser makes of it: no order of the attributes, no case, no quotes, a style's
    /// declarations as `declared` has them.
    fn meaning(&self) -> (String, Vec<(String, Option<String>)>) {
        let value = |a: &Attribute| {
            let v = bare(a.value.as_deref()?).1;
            Some(match declarations(v) {
                Some(d) if a.name.eq_ignore_ascii_case("style") => declared(&d),
                _ => v.to_string(),
            })
        };
        let mut all: Vec<_> = self.attributes.iter().map(|a| (a.name.to_ascii_lowercase(), value(a))).collect();
        all.sort();
        (self.name.to_ascii_lowercase(), all)
    }
}

/// A value's quote, if it has one, and the value.
fn bare(value: &str) -> (Option<char>, &str) {
    match value.chars().next() {
        Some(q @ ('"' | '\'')) if value.len() > 1 && value.ends_with(q) => (Some(q), &value[1..value.len() - 1]),
        _ => (None, value),
    }
}

/// The page's tags that may be written otherwise, all but those of an odd form.
fn tags(page: &str) -> Vec<Tag> {
    let (tokens, regions) = lex_page(page, &[]);
    let text = |t: &Token| page[t.start..t.end].to_string();
    let html: Vec<&Token> = tokens.iter().filter(|t| regions[t.region as usize].lang == Lang::Html).collect();
    let (mut out, mut raw) = (Vec::new(), None::<String>);
    for (k, t) in html.iter().enumerate() {
        if t.kind != Kind::Tag || !page[t.start..].starts_with('<') || page[t.start..].starts_with("<!") {
            continue;
        }
        let mut tag = Tag { at: (t.start, 0), name: text(t), attributes: Vec::new(), last: String::new() };
        let mut rest = html[k + 1..].iter().copied().peekable();
        while let Some(t) = rest.next() {
            let own = &page[t.start..t.end];
            match t.kind {
                Kind::Ws => tag.last = own.to_string(),
                Kind::Attr => {
                    let mut a = Attribute { space: std::mem::take(&mut tag.last), name: own.to_string(), value: None };
                    if rest.next_if(|n| n.kind == Kind::Punct).is_some() {
                        let Some(v) = rest.next_if(|n| n.kind == Kind::Str) else { break };
                        a.value = Some(text(v));
                    }
                    tag.attributes.push(a);
                }
                Kind::Tag if own == ">" => {
                    tag.at.1 = t.end;
                    break;
                }
                _ => break,
            }
        }
        let names: Vec<String> = tag.attributes.iter().map(|a| a.name.to_ascii_lowercase()).collect();
        let odd = names.iter().enumerate().any(|(k, n)| names[..k].contains(n) || !n.bytes().all(|b| b.is_ascii_alphabetic() || b == b'-'));
        // (page_bytes looks for `<html>` as it is written)
        let name = tag.name.to_ascii_lowercase();
        if raw.as_ref().is_some_and(|r| r[1..] != name[2.min(name.len())..] || !name.starts_with("</")) {
            continue;
        }
        raw = RAW.contains(&name.as_str()).then(|| name.clone());
        if tag.at.1 > 0
            && !odd
            && name != "<html"
            && tag.attributes.iter().all(|a| !a.space.is_empty())
            && tag.text() == page[tag.at.0..tag.at.1]
        {
            out.push(tag);
        }
    }
    out
}

/// A declaration: the space before it, its property, the colon with the space after it, and the value.
type Declaration = (String, String, String, String);

/// A style's declarations. None if it is of a form not known here.
fn declarations(style: &str) -> Option<Vec<Declaration>> {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b" .,-#%".contains(&b);
    let all: Option<Vec<Declaration>> = style
        .strip_suffix(';')
        .unwrap_or(style)
        .split(';')
        .map(|d| {
            let (property, value) = d.split_once(':')?;
            let (name, text) = (property.trim_matches(' '), value.trim_start_matches(' '));
            let known = !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphabetic() || b == b'-') && !name.starts_with("--");
            (known && property.ends_with(name) && !text.is_empty() && text.bytes().all(plain) && !text.ends_with(' ')).then(|| {
                let space = |n: usize| " ".repeat(n);
                (space(property.len() - name.len()), name.to_string(), format!(":{}", space(value.len() - text.len())), text.to_string())
            })
        })
        .collect();
    all
}

/// The declarations as a browser reads them, in an order of their own as far as it doesn't matter.
fn declared(all: &[Declaration]) -> String {
    let mut out: Vec<(String, &str)> = all.iter().map(|d| (d.1.to_ascii_lowercase(), d.3.as_str())).collect();
    if free(all) {
        out.sort_unstable();
    }
    format!("{out:?}")
}

/// Whether the declarations may stand in any order.
fn free(all: &[Declaration]) -> bool {
    let families: Option<Vec<_>> = all.iter().map(|d| PROPERTIES.iter().find(|p| p.0.eq_ignore_ascii_case(&d.1))).collect();
    families.is_some_and(|f| f.iter().enumerate().all(|(k, a)| f[..k].iter().all(|b| a.0 != b.0 && (a.1 != b.1 || !a.2 && !b.2))))
}

fn style_text(all: &[Declaration], end: &str) -> String {
    all.iter().map(|d| format!("{}{}{}{}", d.0, d.1, d.2, d.3)).collect::<Vec<_>>().join(";") + end
}

/// The style written otherwise, by one change. `spaces`: whether it may have any.
fn styles(style: &str, spaces: bool) -> Vec<String> {
    let Some(all) = declarations(style) else { return Vec::new() };
    let end = if style.ends_with(';') { ";" } else { "" };
    let mut out = vec![style_text(&all, if end.is_empty() { ";" } else { "" })];
    if free(&all) {
        for order in orders(all.len()) {
            out.push(style_text(&order.iter().map(|&k| all[k].clone()).collect::<Vec<_>>(), end));
        }
    }
    for k in 0..all.len() {
        for name in cases(&all[k].1) {
            let mut new = all.clone();
            new[k].1 = name;
            out.push(style_text(&new, end));
        }
    }
    if spaces {
        for part in 0..2 {
            let with = |d: &mut Declaration, yes: bool| {
                let (to, what) = if part == 0 { (&mut d.0, " ") } else { (&mut d.2, ": ") };
                *to = if yes { what.to_string() } else { what.trim_end().to_string() };
            };
            for k in 0..all.len() {
                let mut new = all.clone();
                let has = if part == 0 { !all[k].0.is_empty() } else { all[k].2.len() > 1 };
                with(&mut new[k], !has);
                out.push(style_text(&new, end));
            }
            for yes in [true, false] {
                let mut new = all.clone();
                new.iter_mut().skip(1 - part).for_each(|d| with(d, yes));
                out.push(style_text(&new, end));
            }
        }
        let mut new = all;
        new.iter_mut().for_each(|d| d.2 = ": ".into());
        new.iter_mut().skip(1).for_each(|d| d.0 = " ".into());
        out.push(style_text(&new, end));
    }
    out
}

/// All orders of a few things; of more, those one move or one trade away.
fn orders(n: usize) -> Vec<Vec<usize>> {
    let own: Vec<usize> = (0..n).collect();
    let mut out = vec![own.clone()];
    if n <= 5 {
        for k in 1..n {
            out = out.iter().flat_map(|o| (0..=k).map(|to| [&o[..k - to], &[k], &o[k - to..k], &o[k + 1..]].concat())).collect();
        }
    } else {
        for a in 0..n {
            for b in 0..n {
                let (mut moved, mut traded) = (own.clone(), own.clone());
                let x = moved.remove(a);
                moved.insert(b, x);
                traded.swap(a, b);
                out.extend([moved, traded]);
            }
        }
    }
    out.sort_unstable();
    out.dedup();
    out.retain(|o| *o != own);
    out
}

/// A name in other cases: all of it, its first letter, and any one letter.
fn cases(name: &str) -> Vec<String> {
    let mut out = vec![name.to_ascii_uppercase(), name.to_ascii_lowercase()];
    for (k, c) in name.char_indices() {
        let other = if c.is_ascii_uppercase() { c.to_ascii_lowercase() } else { c.to_ascii_uppercase() };
        out.push(format!("{}{other}{}", &name[..k], &name[k + 1..]));
    }
    out.retain(|n| n != name);
    out.sort_unstable();
    out.dedup();
    out
}

/// The tag written otherwise, by one change. `first`: it starts the page, and its name and the byte after
/// it are what tells a browser that this is one.
fn others(tag: &Tag, first: bool) -> Vec<Tag> {
    let mut out = Vec::new();
    let mut add = |change: &dyn Fn(&mut Tag)| {
        let mut new = tag.clone();
        change(&mut new);
        if first && new.attributes.first().map(|a| &a.space) != tag.attributes.first().map(|a| &a.space) {
            return;
        }
        out.push(new);
    };
    let input = tag.name.eq_ignore_ascii_case("<input");
    if !first {
        cases(&tag.name).into_iter().for_each(|n| add(&|t| t.name = n.clone()));
    }
    if !first || !tag.attributes.is_empty() {
        for last in ["", " ", "\n"] {
            add(&|t| t.last = last.into());
        }
    }
    if !input && tag.attributes.len() > 1 {
        for order in orders(tag.attributes.len()) {
            add(&|t| {
                for (to, &from) in order.iter().enumerate() {
                    t.attributes[to] = Attribute { space: tag.attributes[to].space.clone(), ..tag.attributes[from].clone() };
                }
            });
        }
    }
    for (k, a) in tag.attributes.iter().enumerate() {
        for space in [" ", "\n", "  "] {
            add(&|t| t.attributes[k].space = space.into());
        }
        cases(&a.name).into_iter().for_each(|n| add(&|t| t.attributes[k].name = n.clone()));
        let Some(value) = &a.value else { continue };
        let (quote, text) = bare(value);
        let mut texts = vec![text.to_string()];
        if a.name.eq_ignore_ascii_case("style") {
            texts.extend(styles(text, true));
        }
        for text in texts {
            for q in ["", "'", "\""] {
                let fine = if q.is_empty() { unquoted(&text) } else { !text.contains(q) };
                // (another quote alone, or the text alone, but for spaces that need one)
                if fine && (text == bare(value).1 || quote.map_or(String::new(), String::from) == q || text.contains(' ')) {
                    add(&|t| t.attributes[k].value = Some(format!("{q}{text}{q}")));
                }
            }
        }
    }
    out.retain(|t| t != tag);
    out
}

/// Whether a value may stand without quotes.
fn unquoted(value: &str) -> bool {
    !value.is_empty() && !value.contains([' ', '\t', '\r', '\n', '\x0c', '"', '\'', '`', '=', '<', '>'])
}

/// The pages a change of one tag makes, or a change of all tags or attributes of one name.
fn pages(page: &str) -> Vec<String> {
    let all = tags(page);
    let first = |t: &Tag| page[..t.at.0].trim().is_empty();
    let write = |changes: &[(&Tag, Tag)]| {
        let mut out = page.to_string();
        for (from, to) in changes.iter().rev() {
            out.replace_range(from.at.0..from.at.1, &to.text());
        }
        out
    };
    let mut out: Vec<String> = Vec::new();
    for t in &all {
        out.extend(others(t, first(t)).into_iter().map(|n| write(&[(t, n)])));
    }
    // both tags of an element
    for (k, a) in all.iter().enumerate().filter(|t| !first(t.1)) {
        for b in all[k + 1..].iter().filter(|b| b.name.trim_start_matches(['<', '/']) == &a.name[1..]) {
            for name in cases(&a.name[1..]) {
                let with =
                    |t: &Tag| Tag { name: if t.name.starts_with("</") { format!("</{name}") } else { format!("<{name}") }, ..t.clone() };
                out.push(write(&[(a, with(a)), (b, with(b))]));
            }
        }
    }
    out.sort_unstable();
    out.dedup();
    out.retain(|p| p != page);
    out
}

/// Whether the two pages are the same but for how their tags are written.
fn same_page(a: &str, b: &str) -> bool {
    let parts = |page: &str| {
        let (mut between, mut at) = (Vec::new(), 0);
        let all = tags(page);
        for t in &all {
            between.push(page[at..t.at.0].to_string());
            at = t.at.1;
        }
        between.push(page[at..].to_string());
        (between, all.iter().map(Tag::meaning).collect::<Vec<_>>())
    };
    parts(a) == parts(b)
}

/// The page with its markup written the way that makes it smallest, if one makes it smaller. `spans`:
/// where its shader parts are. The same on any number of threads.
pub fn rewritten(page: &str, spans: &[PartSpan], coding: &Coding, threads: usize) -> Option<Rewritten> {
    std::thread_local! {
        static FOLLOWER: RefCell<Follower> = RefCell::default();
    }
    if SEEN.iter().any(|w| page.contains(w)) {
        return None;
    }
    let mut now = FOLLOWER.with_borrow_mut(|f| Coded::new(page.as_bytes(), coding.clone(), f));
    let first = now.bits;
    let mut all: Vec<(u32, String, Coding)> = Vec::new();
    for _ in 0..ROUNDS {
        let text = String::from_utf8(now.data.clone()).unwrap();
        let new = pages(&text);
        let codings = par_map(&new, threads, |p| {
            let c = FOLLOWER.with_borrow_mut(|f| now.follow(p.clone().into_bytes(), f));
            (c.bits, c.coding)
        });
        let mut found: Vec<(u32, String, Coding)> = codings.into_iter().zip(new).map(|((b, c), p)| (b, p, c)).collect();
        found.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
        found.truncate(TRIED);
        let Some(best) = found.first().cloned() else { break };
        all.extend(found);
        if best.0 >= now.bits {
            break;
        }
        now = FOLLOWER.with_borrow_mut(|f| Coded::new(best.1.as_bytes(), best.2, f));
    }
    // (one that isn't smaller as followed seldom ends smaller, and the improving takes most of the time)
    all.retain(|p| p.0 < first && same_page(page, &p.1));
    if all.is_empty() {
        return None;
    }
    all.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
    all.dedup_by(|a, b| a.1 == b.1);
    all.truncate(TRIED);
    // against the page as it is, its coding improved as long
    all.push((0, page.to_string(), coding.clone()));
    let mut better = par_map(&all, threads, |(_, page, coding)| {
        let page = Page::new(page.as_bytes());
        let coding = recode::improve(&page, std::slice::from_ref(coding), EFFORT);
        (Meter::with(Care::Close).bits(&page, &coding), coding)
    });
    let was = better.last().unwrap().0;
    let k = (0..better.len()).min_by_key(|&k| (better[k].0, std::cmp::Reverse(k)))?;
    let new = all.swap_remove(k).1;
    let (old_tags, new_tags) = (tags(page), tags(&new));
    let moved = |at: usize| old_tags.iter().zip(&new_tags).rev().find(|t| t.0.at.1 <= at).map_or(at, |t| at + t.1.at.1 - t.0.at.1);
    // (what differs, for the log)
    let front = page.bytes().zip(new.bytes()).take_while(|(a, b)| a == b).count();
    let most = page.len().min(new.len()) - front;
    let back = page.bytes().rev().zip(new.bytes().rev()).take(most).take_while(|(a, b)| a == b).count();
    let part = |p: &str| String::from_utf8_lossy(&p.as_bytes()[front..p.len() - back]).into_owned();
    (better[k].0 < was).then(|| Rewritten {
        spans: spans.iter().map(|&(s, e, k)| (moved(s), moved(e), k)).collect(),
        saved: was - better[k].0,
        from: part(page),
        to: part(&new),
        coding: better.swap_remove(k).1,
        page: new,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = "<html>\n<canvas id=F width=9 style=position:fixed;left:0;top:0;cursor:none><script>a=`<b id=c>`;f(F)</script>";

    fn same(from: &str, to: &str) -> bool {
        let new = PAGE.replacen(from, to, 1);
        assert_ne!(new, PAGE, "{from}");
        same_page(PAGE, &new)
    }

    /// Every page tried is the same page, and the forms meant to be tried are.
    #[test]
    fn every_form_says_the_same() {
        let all = pages(PAGE);
        assert!(all.len() > 80, "{}", all.len());
        for p in &all {
            assert!(same_page(PAGE, p), "{p}");
            assert!(p.starts_with("<html>\n<") && p.contains("a=`<b id=c>`;f(F)"), "{p}");
        }
        for (from, to) in [
            ("id=", "ID="),
            ("<canvas", "<CANVAS"),
            ("<canvas id", "<canvas\nid"),
            ("</script>", "</SCRIPT>"),
            ("id=F width=9", "width=9 id=F"),
            ("id=F", "id='F'"),
            ("left:0;top:0", "top:0;left:0"),
            ("left:0", "LEFT:0"),
            ("position:fixed;left:0;top:0;cursor:none", "\"position:fixed; left:0; top:0; cursor:none\""),
            ("none>", "none;>"),
        ] {
            assert!(all.contains(&PAGE.replacen(from, to, 1)), "{to}");
        }
        assert!(all.contains(&PAGE.replacen("<script", "<Script", 1).replace("</script", "</Script")));
    }

    /// Values, text, scripts and the order of declarations that matters aren't the markup's writing.
    #[test]
    fn other_pages_are_refused() {
        for (from, to) in [
            ("id=F", "id=f"),
            ("width=9", "width=8"),
            ("width=9", "width='9 '"),
            ("fixed", "FIXED"),
            ("left:0;", ""),
            ("<html>\n", "<html> "),
            ("><script", "> <script"),
            ("<b id", "<B id"),
            ("f(F)", "f(F);"),
            (" width=9", ""),
        ] {
            assert!(!same(from, to), "{from} {to}");
        }
        let trade = |a: &str, b: &str| {
            let page = |x: &str, y: &str| format!("<p style='{x};{y}'>");
            assert_eq!(same_page(&page(a, b), &page(b, a)), pages(&format!("<p>{}", page(a, b))).contains(&format!("<p>{}", page(b, a))));
            same_page(&page(a, b), &page(b, a))
        };
        assert!(trade("left:0", "width:2vh") && trade("font-size:9px", "font-family:serif") && trade("color:red", "background:#fff"));
        for (a, b) in [
            ("left:0", "left:1px"),
            ("left:0", "LEFT:1px"),
            ("font:9px serif", "font-weight:bold"),
            ("inset:0", "top:1px"),
            ("background:red", "background-color:#fff"),
            ("border:0", "border-top:1px"),
            ("--a:0", "--b:1"),
        ] {
            assert!(!trade(a, b), "{a} {b}");
        }
    }

    /// The first tag's name and the byte after it, tags of an odd form and what isn't a tag stay.
    #[test]
    fn some_tags_stay() {
        assert!(pages("<body bgcolor=0>x").iter().all(|p| p.starts_with("<body ") && p.ends_with(">x")));
        for page in ["<html>", "<p id=a id=b>", "<!DOCTYPE html>", "<html lang=en><!-- <b> -->", "<br/>", "<p =a>", "<script ", "text"] {
            assert_eq!(pages(page), Vec::<String>::new(), "{page}");
        }
        assert!(pages("<p><title><b></title><i>").iter().all(|p| p.contains("<b>")));
        assert!(pages("<p><input type=range value=5>").iter().all(|p| p.find("range") < p.find('5')));
        let coding = Coding::plain();
        for script in ["F.getAttribute('id')", "F.outerHTML", "F.style[0]", "F.style.cssText", "document.querySelector('[style*=left]')"] {
            assert!(rewritten(&PAGE.replace("f(F)", script), &[], &coding, 4).is_none());
        }
    }

    /// The markup chosen makes the page smaller, by a coding of the page it makes.
    #[test]
    fn a_form_saves_bits() {
        let style = "TOP:0;LEFT:0;cursor:none;position:fixed";
        let code: String = (0..30).map(|k| format!("a[{}]=Math.sin({k}*b);", k * 7 % 13)).collect();
        let page = PAGE.replace("f(F)", &format!("c='{style}';{code}c='{style}'"));
        let coding = recode::improve(&Page::new(page.as_bytes()), &[Coding::plain()], Effort { chains: 4, steps: 4_000 });
        let at = page.find("a[").unwrap();
        let spans = [(at, at + code.len(), 0)];
        let one = rewritten(&page, &spans, &coding, 1).expect("smaller");
        let four = rewritten(&page, &spans, &coding, 4).expect("smaller");
        assert_eq!((&one.page, one.saved), (&four.page, four.saved));
        assert_eq!(one.page[one.spans[0].0..one.spans[0].1], code);
        assert!(one.page != page && same_page(&page, &one.page) && one.coding.fits(&Page::new(one.page.as_bytes())));
    }
}
