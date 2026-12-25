//! The report's links: which bytes of the source files each token of the page came from (map.rs), and
//! the parameters whose values it holds.

use super::align::{Tok, pairs, region_tokens, significant, text_tokens};
use super::map::{SrcTok, key, seed_extend};
use super::{Doc, Kind, Lang, Link, Report};

/// The documents region `r`'s code comes from: (doc, its own) where own are the part's own files
/// (common's are shared). Empty: no candidates.
fn region_docs(report: &Report, r: usize) -> Vec<(usize, bool)> {
    let region = &report.regions[r];
    let roles = |d: &Doc| d.role.split(", ").map(str::to_string).collect::<Vec<_>>();
    let docs = report.docs.iter().enumerate();
    match region.lang {
        Lang::Html | Lang::Css => docs.filter(|(_, d)| d.lang == Lang::Html).map(|(n, _)| (n, true)).collect(),
        Lang::Js => docs
            .filter_map(|(n, d)| match (d.lang, roles(d).iter().any(|r| r == "script")) {
                (Lang::Js, true) => Some((n, true)),
                (Lang::Html, _) => Some((n, false)),
                _ => None,
            })
            .collect(),
        Lang::Glsl | Lang::Wgsl => {
            let mine = |d: &Doc, part: &str| roles(d).iter().any(|r| r == part || *r == format!("{part} template"));
            let own = docs.clone().filter(|(_, d)| mine(d, &region.label)).map(|(n, _)| (n, true));
            let common = docs.clone().filter(|(_, d)| region.label != "common shader" && mine(d, "common shader")).map(|(n, _)| (n, false));
            let all: Vec<(usize, bool)> = own.chain(common).collect();
            if all.is_empty() { docs.filter(|(_, d)| d.lang == region.lang).map(|(n, _)| (n, false)).collect() } else { all }
        }
        Lang::Yaml => vec![],
    }
}

/// Region `r`'s links to the source files: its tokens aligned with `readable` (None: the page's
/// tokens themselves), and that matched with its documents' tokens (map.rs). (page token, link)
pub(super) fn region_links(report: &Report, r: usize, readable: Option<(&str, Lang)>) -> Option<Vec<(usize, Link)>> {
    let docs = region_docs(report, r);
    if docs.is_empty() {
        return Some(vec![]);
    }
    let (mine, page) = region_tokens(report, r);
    let (theirs, pairs): (Vec<Tok>, Vec<(usize, usize)>) = match readable {
        Some((text, lang)) => {
            let theirs = text_tokens(text, lang);
            let p = pairs(&page, &theirs)?;
            (theirs, p)
        }
        None => (page.clone(), (0..page.len()).map(|i| (i, i)).collect()),
    };
    let source: Vec<(String, SrcTok)> = docs
        .iter()
        .flat_map(|&(n, own)| {
            let d = &report.docs[n];
            d.tokens
                .iter()
                .filter(|t| significant(t.2))
                .map(move |&(s, e, k)| (key(k, &d.text[s..e]), SrcTok { doc: n, start: s, end: e, own }))
        })
        .collect();
    let keys: Vec<String> = theirs.iter().map(|(k, t)| key(*k, t)).collect();
    let matched = seed_extend(&keys, &source);
    Some(
        pairs
            .into_iter()
            .filter_map(|(i, j)| {
                let (p, exact) = matched[j]?;
                let t = &report.tokens[mine[i]];
                let s = source[p].1;
                Some((mine[i], Link { page: (t.start, t.end), doc: s.doc, at: (s.start, s.end), exact }))
            })
            .collect(),
    )
}

/// An entry of a parameters section: its section, key, the bytes of the whole entry and its value.
struct Entry {
    section: String,
    key: String,
    at: (usize, usize),
    value: String,
}

/// The constants and tokens entries of a YAML document (parameters.yaml), block or flow style.
fn entries(d: &Doc) -> Vec<Entry> {
    const SECTIONS: [&str; 2] = ["constants", "tokens"];
    let text = &d.text;
    let col = |at: usize| at - text[..at].rfind('\n').map_or(0, |n| n + 1);
    let toks: Vec<(usize, usize, Kind)> = d.tokens.iter().copied().filter(|t| significant(t.2)).collect();
    let mut out = Vec::new();
    let mut section: Option<String> = None;
    let mut depth = 0i32;
    let mut k = 0;
    while k < toks.len() {
        let (s, e, kind) = toks[k];
        let word = &text[s..e];
        if kind == Kind::Attr && col(s) == 0 {
            section = SECTIONS.contains(&word).then(|| word.to_string());
            depth = 0;
            k += 1;
            continue;
        }
        match word {
            "{" | "[" => depth += 1,
            "}" | "]" => depth -= 1,
            _ => {}
        }
        // an entry: a key right in the section (block: indented; flow: depth 1)
        let entry_depth = if text[..s].rfind('\n').is_some_and(|n| text[n..s].trim().is_empty()) && depth == 0 { 0 } else { 1 };
        if let (Some(sec), Kind::Attr) = (&section, kind)
            && depth == entry_depth
        {
            let key_col = col(s);
            let mut end = e;
            let mut m = k + 1;
            let mut d2 = 0i32;
            while m < toks.len() {
                let (s2, e2, k2) = toks[m];
                let w = &text[s2..e2];
                if d2 == 0 && (w == "," || w == "}" && depth == 1)
                    || k2 == Kind::Attr && d2 == 0 && depth == 0 && col(s2) <= key_col
                    || col(s2) == 0 && depth == 0
                {
                    break;
                }
                match w {
                    "{" | "[" => d2 += 1,
                    "}" | "]" => d2 -= 1,
                    _ => {}
                }
                end = e2;
                m += 1;
            }
            let value_from = text[e..end].find(':').map_or(end, |c| e + c + 1);
            out.push(Entry { section: sec.clone(), key: word.to_string(), at: (s, end), value: text[value_from..end].trim().to_string() });
            k = m;
            continue;
        }
        k += 1;
    }
    out
}

/// Links from the page to the parameters: a page token whose source token is (or holds, in a
/// string) a token replaced by its value links to that token's entry, and to the constants its
/// value names.
pub(super) fn parameter_links(report: &Report, links: &[(usize, Link)]) -> Vec<Link> {
    let Some(pd) = report.docs.iter().position(|d| d.role.split(", ").any(|r| r == "parameters")) else {
        return vec![];
    };
    let all = entries(&report.docs[pd]);
    let find = |section: &str, key: &str| all.iter().find(|e| e.section == section && e.key == key);
    let mut out = Vec::new();
    for (_, l) in links {
        if l.doc == pd {
            continue;
        }
        let text = &report.docs[l.doc].text[l.at.0..l.at.1];
        let words = text
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .filter(|w| w.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_'));
        for w in words {
            let Some(e) = find("tokens", w) else { continue };
            out.push(Link { page: l.page, doc: pd, at: e.at, exact: true });
            let names = e.value.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'));
            for c in names.filter_map(|n| find("constants", n)) {
                out.push(Link { page: l.page, doc: pd, at: c.at, exact: true });
            }
        }
    }
    out
}
