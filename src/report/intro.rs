//! The build's report: the packed page with its regions (the shader parts found where the build
//! put them), the original names of the shaders' and the script's short names, and the sizes.

use super::align::{align, pairs, Tok};
use super::map::{key, seed_extend, SrcTok};
use super::lex::lex_text;
use super::{Kind, Lang, Layer, LayerData, Link, NameSpan, Report, Span};
use crate::glsl::parse::Result;
use crate::page::{readable_script, Aliases, JsNames, PageSources};

/// What the build knows about the page it made.
pub struct Intro<'a> {
    pub title: &'a str,
    pub src: &'a PageSources,
    /// the payload: <name>_uncompressed.html, the bytes packed (compress::page_bytes of the page)
    pub page: &'a str,
    /// the shader parts' names and code as in the page (common first)
    pub parts: &'a [String],
    pub code: &'a [String],
    /// the same code printed with the source's names; None: the shaders keep their names
    pub readable: Option<&'a [String]>,
    pub shader_lang: Lang,
    /// how the page was made: build_page_with's arguments
    pub aliases: &'a Aliases,
    pub js_names: JsNames<'a>,
    pub uniforms: &'a [(String, String)],
    pub choices: &'a [Vec<usize>],
    /// where the shader parts are in the page (shader_spans); None: they weren't found
    pub spans: Option<&'a [PartSpan]>,
    /// the project's source files, as documents
    pub files: &'a [SourceFile],
    pub packed: Packed<'a>,
}

/// How the page is packed, for the layers.
pub enum Packed<'a> {
    /// the written stream's heat; None: it couldn't be read back
    Brotli(Option<&'a crate::heat::Heat>),
    Ppmd(&'a crate::heat::Trace),
}

/// A source file for the report.
pub struct SourceFile {
    pub label: String,
    /// what it is to the build: "page markup", "script", "scene shader"
    pub role: String,
    pub lang: Lang,
    pub text: String,
}

/// The heat layers: bits per byte, the copies and the dictionary words.
fn heat_layers(report: &mut Report, heat: &crate::heat::Heat) {
    use crate::heat::Kind as H;
    let total = heat.total_bits();
    let literal_bits: f64 = heat.bits.iter().zip(&heat.kind).filter(|(_, k)| **k == H::Literal).map(|(&b, _)| b as f64).sum();
    let literals = heat.kind.iter().filter(|&&k| k == H::Literal).count();
    report.add_layer(Layer {
        id: "heat".into(),
        title: "Brotli heat".into(),
        description: format!(
            "The bits the stream spends on each byte: {:.0} B in all; the rest of the {} B stream describes its codes. Literals: {literals} bytes, {:.0} B; copies and dictionary words: the rest.",
            total / 8.0,
            heat.stream_bytes,
            literal_bits / 8.0
        ),
        visible: false,
        data: LayerData::Bytes { unit: "bits".into(), values: heat.bits.clone(), diverging: false },
    });
    let spans = |kind: H| -> Vec<Span> {
        heat.refs
            .iter()
            .filter(|r| r.kind == kind)
            .map(|r| {
                let (c, d, x) = r.parts;
                let cost = format!("{} bits = {c} command + {d} distance + {x} extra", r.bits());
                let label = match (kind, r.word) {
                    (H::Copy, _) => format!(
                        "copy of {} B from {} B back (bytes {}–{}): {cost}",
                        r.len,
                        r.distance,
                        r.at.saturating_sub(r.distance),
                        r.at.saturating_sub(r.distance) + r.len,
                    ),
                    (_, Some((len, id, t))) => format!("dictionary {}: {cost}", super::dict_word_label(len, id, t)),
                    _ => format!("dictionary word of {} B: {cost}", r.len),
                };
                Span { start: r.at, end: r.at + r.len, label }
            })
            .collect()
    };
    let copies = spans(H::Copy);
    let words = spans(H::Dict);
    report.add_layer(Layer {
        id: "copies".into(),
        title: "Brotli copies".into(),
        description: format!("{} copies of earlier bytes.", copies.len()),
        visible: false,
        data: LayerData::Spans { color: "#4fb3ff".into(), spans: copies },
    });
    report.add_layer(Layer {
        id: "dict".into(),
        title: "Brotli dictionary".into(),
        description: format!("{} words from Brotli's built-in dictionary.", words.len()),
        visible: false,
        data: LayerData::Spans { color: "#c792ea".into(), spans: words },
    });
}

/// PPMd's layers: bits per byte, the bytes it guessed, those it hadn't seen after their context, and
/// each byte's prediction.
fn trace_layers(report: &mut Report, t: &crate::heat::Trace) {
    let page = report.page.clone().into_bytes();
    let bits = |f: &dyn Fn(usize) -> bool| -> f64 { t.steps.iter().enumerate().filter(|(i, _)| f(*i)).map(|(_, s)| f64::from(s.bits())).sum() };
    let guessed = |i: usize| t.steps[i].guesses[0].0 == page[i];
    let total = bits(&|_| true);
    report.add_layer(Layer {
        id: "heat".into(),
        title: "PPMd heat".into(),
        description: format!("The bits PPMd spends on each byte: {:.0} B in all; the rest of the {} B is its two parameters and its end.", total / 8.0, t.data_bytes),
        visible: false,
        data: LayerData::Bytes { unit: "bits".into(), values: t.steps.iter().map(|s| s.bits()).collect(), diverging: false },
    });
    // runs of bytes guessed right (no labels: the contexts' table in the tooltip says it)
    let mut runs: Vec<Span> = Vec::new();
    let mut at = 0;
    while at < page.len() {
        let end = (at..page.len()).find(|&i| !guessed(i)).unwrap_or(page.len());
        if end > at {
            runs.push(Span { start: at, end, label: String::new() });
        }
        at = end + 1;
    }
    let n = (0..page.len()).filter(|&i| guessed(i)).count();
    report.add_layer(Layer {
        id: "guessed".into(),
        title: "Guessed right".into(),
        description: format!("{n} of {} bytes ({:.0}%) were what the model found likeliest: {:.0} B in all.", page.len(), 100.0 * n as f64 / page.len().max(1) as f64, bits(&guessed) / 8.0),
        visible: false,
        data: LayerData::Spans { color: "#4fb3ff".into(), spans: runs },
    });
    let new = |i: usize| t.steps[i].escapes > 0;
    let spans: Vec<Span> = (0..page.len()).filter(|&i| new(i)).map(|i| Span { start: i, end: i + 1, label: String::new() }).collect();
    let escape_bits: f64 = t.steps.iter().map(|s| f64::from(s.escape_bits)).sum();
    report.add_layer(Layer {
        id: "new".into(),
        title: "New after its context".into(),
        description: format!("{} bytes the model hadn't seen after the bytes before them: {:.0} B in all, {:.0} B of it to say so.", spans.len(), bits(&new) / 8.0, escape_bits / 8.0),
        visible: false,
        data: LayerData::Spans { color: "#c792ea".into(), spans },
    });
    report.add_layer(Layer {
        id: "contexts".into(),
        title: "Context length".into(),
        description: format!("How many of the bytes before it gave each byte away, up to {} (the order). Longer is cheaper.", t.order),
        visible: false,
        data: LayerData::Contexts(t.steps.clone()),
    });
}

/// The sentinels around each shader part when the page is made again to find them: private use
/// characters, which go through the page's templating untouched (the code sits in template
/// literals, which the stripper keeps as they are).
const CLOSE: char = '\u{E000}';
fn open(k: usize) -> char {
    char::from_u32(0xE100 + k as u32).unwrap()
}

/// A shader part in the page: (start, end, part index).
pub type PartSpan = (usize, usize, usize);

/// Where each shader part is in `page`, made with `make` from the parts' code. None when the page made with
/// sentinels isn't the page without them (a part's code isn't where a template literal keeps it).
pub fn shader_spans(page: &str, code: &[String], make: impl Fn(&[String]) -> Result<String>) -> Result<Option<Vec<PartSpan>>> {
    let marked: Vec<String> = code.iter().enumerate().map(|(k, c)| if c.is_empty() { c.clone() } else { format!("{}{c}{CLOSE}", open(k)) }).collect();
    // as the payload has it (the line break after <html>)
    let marked = String::from_utf8(crate::compress::page_bytes(&make(&marked)?)).map_err(|e| e.to_string())?;
    let mut clean = String::with_capacity(marked.len());
    let mut spans = Vec::new();
    let mut opened: Vec<(usize, usize)> = Vec::new();
    for c in marked.chars() {
        match c as u32 {
            0xE000 => match opened.pop() {
                Some((k, s)) => spans.push((s, clean.len(), k)),
                None => return Ok(None),
            },
            n @ 0xE100..=0xE1FF => opened.push(((n - 0xE100) as usize, clean.len())),
            _ => clean.push(c),
        }
    }
    if clean != page || !opened.is_empty() {
        return Ok(None);
    }
    spans.sort();
    Ok(Some(spans))
}

/// Whether a string token is a whole literal (`` `u_time` ``), not a piece of one cut around a
/// shader part.
fn whole_literal(t: &str) -> bool {
    let b = t.as_bytes();
    b.len() >= 2 && matches!(b[0], b'`' | b'"' | b'\'') && b[b.len() - 1] == b[0]
}

/// The names of region `r`'s tokens that `readable` (in `lang`) writes otherwise.
fn region_names(report: &Report, r: usize, readable: &str, lang: Lang) -> Option<Vec<NameSpan>> {
    let significant = |k: Kind| !matches!(k, Kind::Ws | Kind::Comment);
    let mine: Vec<usize> = (0..report.tokens.len()).filter(|&t| report.tokens[t].region as usize == r && significant(report.tokens[t].kind)).collect();
    let tok = |text: &'_ str, kind: Kind| -> Kind {
        // only whole literals may pair as a renaming
        if kind == Kind::Str && !whole_literal(text) { Kind::Text } else { kind }
    };
    let page: Vec<Tok> = mine
        .iter()
        .map(|&t| {
            let x = &report.tokens[t];
            let text = &report.page[x.start..x.end];
            (tok(text, x.kind), text)
        })
        .collect();
    let lexed = lex_text(readable, lang);
    let theirs: Vec<Tok> = lexed.iter().filter(|t| significant(t.kind)).map(|t| (tok(&readable[t.start..t.end], t.kind), &readable[t.start..t.end])).collect();
    let pairs = align(&page, &theirs)?;
    let scope = &report.regions[r].label;
    Some(
        pairs
            .into_iter()
            .map(|(k, original)| {
                let t = &report.tokens[mine[k]];
                NameSpan { start: t.start, end: t.end, original, scope: scope.clone() }
            })
            .collect(),
    )
}

fn significant(k: Kind) -> bool {
    !matches!(k, Kind::Ws | Kind::Comment)
}

/// The documents region `r`'s code comes from: (doc, its own) where own are the part's own files
/// (common's are shared). None: no candidates.
fn region_docs(report: &Report, r: usize) -> Vec<(usize, bool)> {
    let region = &report.regions[r];
    let roles = |d: &super::Doc| d.role.split(", ").map(str::to_string).collect::<Vec<_>>();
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
            let mine = |d: &super::Doc, part: &str| roles(d).iter().any(|r| r == part || *r == format!("{part} template"));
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
fn region_links(report: &Report, r: usize, readable: Option<(&str, Lang)>) -> Option<Vec<(usize, Link)>> {
    let docs = region_docs(report, r);
    if docs.is_empty() {
        return Some(vec![]);
    }
    let mine: Vec<usize> = (0..report.tokens.len()).filter(|&t| report.tokens[t].region as usize == r && significant(report.tokens[t].kind)).collect();
    let tok = |text: &'_ str, kind: Kind| -> Kind {
        if kind == Kind::Str && !whole_literal(text) { Kind::Text } else { kind }
    };
    let page: Vec<Tok> = mine
        .iter()
        .map(|&t| {
            let x = &report.tokens[t];
            let text = &report.page[x.start..x.end];
            (tok(text, x.kind), text)
        })
        .collect();
    let (theirs, pairs): (Vec<Tok>, Vec<(usize, usize)>) = match readable {
        Some((text, lang)) => {
            let lexed = lex_text(text, lang);
            let theirs: Vec<Tok> = lexed.iter().filter(|t| significant(t.kind)).map(|t| (tok(&text[t.start..t.end], t.kind), &text[t.start..t.end])).collect();
            let p = pairs(&page, &theirs)?;
            (theirs, p)
        }
        None => (page.clone(), (0..page.len()).map(|i| (i, i)).collect()),
    };
    let source: Vec<(String, SrcTok)> = docs
        .iter()
        .flat_map(|&(n, own)| {
            let d = &report.docs[n];
            d.tokens.iter().filter(|t| significant(t.2)).map(move |&(s, e, k)| (key(k, &d.text[s..e]), SrcTok { doc: n, start: s, end: e, own }))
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
fn entries(d: &super::Doc) -> Vec<Entry> {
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
                if d2 == 0 && (w == "," || w == "}" && depth == 1) || k2 == Kind::Attr && d2 == 0 && depth == 0 && col(s2) <= key_col || col(s2) == 0 && depth == 0 {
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
fn parameter_links(report: &Report, links: &[(usize, Link)]) -> Vec<Link> {
    let Some(pd) = report
        .docs
        .iter()
        .position(|d| d.role.split(", ").any(|r| r == "parameters"))
    else {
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
        let words = text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).filter(|w| w.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_'));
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

/// The report of the build's page.
pub fn intro_report(i: &Intro) -> Result<Report> {
    let spans = i.spans;
    let embedded: Vec<(usize, usize, Lang, String)> =
        spans.iter().copied().flatten().map(|&(s, e, k)| (s, e, i.shader_lang, format!("{} shader", i.parts[k]))).collect();
    let mut report = Report::new(i.title, i.page, &embedded);
    if spans.is_none() {
        report.notes.push("The shader parts weren't found in the page: they show as the script's strings, without their names.".into());
    }

    // the names: per shader part, and the script
    let mut names = Vec::new();
    if let (Some(readable), Some(spans)) = (i.readable, &spans) {
        // the embedded regions come last, in order
        let first = report.regions.len() - spans.len();
        for (n, &(_, _, k)) in spans.iter().enumerate() {
            let r = first + n;
            match region_names(&report, r, &readable[k], i.shader_lang) {
                Some(v) => names.extend(v),
                None => report.notes.push(format!("The {} shader's names couldn't be paired with its source's.", i.parts[k])),
            }
        }
    }
    let scripts: Vec<usize> = (0..report.regions.len()).filter(|&r| report.regions[r].lang == Lang::Js).collect();
    match readable_script(i.src, i.choices) {
        Ok(js) => {
            for &r in &scripts {
                match region_names(&report, r, &js, Lang::Js) {
                    Some(v) => names.extend(v),
                    None => report.notes.push("The script's names couldn't be paired with its source's.".into()),
                }
            }
        }
        Err(e) => report.notes.push(format!("The script's names: {e}")),
    }
    names.sort_by_key(|n| n.start);
    let count = names.len();
    report.add_layer(Layer {
        id: "names".into(),
        title: "Variable and function names".into(),
        description: format!(
            "{count} names in the page were written otherwise in the source: shader names, the script's variables, uniforms and WebGL methods with their aliases."
        ),
        visible: true,
        data: LayerData::Names(names),
    });
    match i.packed {
        Packed::Brotli(Some(h)) if h.bits.len() == report.page.len() => heat_layers(&mut report, h),
        Packed::Brotli(Some(_)) => report.notes.push("The heat map is left out: its page isn't the report's.".into()),
        Packed::Brotli(None) => {}
        Packed::Ppmd(t) => {
            report.packer = super::Packer::Ppmd;
            trace_layers(&mut report, t);
        }
    }
    for f in i.files {
        report.add_doc(&f.label, &f.role, f.lang, &f.text);
    }

    // the links to the source files, per region: the shader parts through their readable prints,
    // the script through the readable script, the markup as it is
    let script = readable_script(i.src, i.choices).ok();
    let mut links: Vec<(usize, Link)> = Vec::new();
    for r in 0..report.regions.len() {
        let region = &report.regions[r];
        let part = spans.iter().copied().flatten().position(|&(s, e, _)| s == region.start && e == region.end).map(|n| spans.as_ref().unwrap()[n].2);
        let readable = match (region.lang, part) {
            (Lang::Glsl | Lang::Wgsl, Some(k)) => Some((i.readable.map_or(i.code[k].as_str(), |rd| rd[k].as_str()), i.shader_lang)),
            (Lang::Js, _) => script.as_deref().map(|s| (s, Lang::Js)),
            _ => None,
        };
        if region.lang == Lang::Js && readable.is_none() {
            continue;
        }
        match region_links(&report, r, readable) {
            Some(v) => links.extend(v),
            None => report.notes.push(format!("The {}'s tokens couldn't be paired with its readable print: it has no links to the source.", region.label)),
        }
    }
    let params = parameter_links(&report, &links);
    for r in 0..report.regions.len() {
        let code: Vec<&super::Token> = report.tokens.iter().filter(|t| t.region as usize == r && significant(t.kind)).collect();
        let bytes: usize = code.iter().map(|t| t.end - t.start).sum();
        let mut linked: Vec<usize> = links.iter().filter(|(t, _)| report.tokens[*t].region as usize == r).map(|(t, _)| *t).collect();
        linked.dedup();
        let mapped: usize = linked.iter().map(|&t| report.tokens[t].end - report.tokens[t].start).sum();
        if bytes > 0 {
            report.coverage.push((report.regions[r].label.clone(), bytes, mapped));
        }
    }
    report.links = links.into_iter().map(|(_, l)| l).chain(params).collect();
    Ok(report)
}
