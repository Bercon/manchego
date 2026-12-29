//! The build's report: the packed page with its regions (the shader parts found where the build
//! put them), the original names of the shaders' and the script's short names, and the sizes.

use super::align::{align, region_tokens, significant, text_tokens};
use super::layers::{heat_layers, trace_layers};
use super::links::{parameter_links, region_links};
use super::{Lang, Layer, LayerData, Link, NameSpan, Report};
use crate::glsl::parse::Result;
use crate::page::{PageSources, readable_scripts};

/// What the build knows about the page it made.
pub struct Intro<'a> {
    pub title: &'a str,
    pub src: &'a PageSources,
    /// the payload: `<name>_uncompressed.html`, the bytes packed (compress::page_bytes of the page)
    pub page: &'a str,
    /// the shader parts' names and code as in the page (common first)
    pub parts: &'a [String],
    pub code: &'a [String],
    /// the same code printed with the source's names; None: the shaders keep their names
    pub readable: Option<&'a [String]>,
    pub shader_lang: Lang,
    /// the annotation groups as chosen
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
    let marked: Vec<String> =
        code.iter().enumerate().map(|(k, c)| if c.is_empty() { c.clone() } else { format!("{}{c}{CLOSE}", open(k)) }).collect();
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

/// Per script element of the page, the script part it holds (the first for one that holds none).
fn script_parts(src: &PageSources) -> Vec<usize> {
    let regions = super::lex::lex_page(&src.html, &[]).1;
    let part = |code: &str| src.js_markers.iter().position(|m| code.trim() == m).unwrap_or(0);
    regions.iter().filter(|r| r.lang == Lang::Js).map(|r| part(&src.html[r.start..r.end])).collect()
}

/// The names of region `r`'s tokens that `readable` (in `lang`) writes otherwise.
fn region_names(report: &Report, r: usize, readable: &str, lang: Lang) -> Option<Vec<NameSpan>> {
    let (mine, page) = region_tokens(report, r);
    let theirs = text_tokens(readable, lang);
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
    let readable_js = readable_scripts(i.src, i.choices);
    // the script part in each script element
    let parts = script_parts(i.src);
    if i.src.js_markers.len() > 1 {
        for (&r, &part) in scripts.iter().zip(&parts) {
            report.regions[r].label = format!("{} script", i.src.js_markers[part].trim_start_matches("CODE_").to_lowercase());
        }
    }
    let script = |r: usize| {
        let part = scripts.iter().position(|&s| s == r).and_then(|n| parts.get(n)).map_or(0, |&p| p);
        readable_js.as_ref().ok().and_then(|js| js.get(part)).map(String::as_str)
    };
    match &readable_js {
        Ok(_) => {
            for &r in &scripts {
                match script(r).and_then(|js| region_names(&report, r, js, Lang::Js)) {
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
    let mut links: Vec<(usize, Link)> = Vec::new();
    for r in 0..report.regions.len() {
        let region = &report.regions[r];
        let part = spans
            .iter()
            .copied()
            .flatten()
            .position(|&(s, e, _)| s == region.start && e == region.end)
            .map(|n| spans.as_ref().unwrap()[n].2);
        let readable = match (region.lang, part) {
            (Lang::Glsl | Lang::Wgsl, Some(k)) => Some((i.readable.map_or(i.code[k].as_str(), |rd| rd[k].as_str()), i.shader_lang)),
            (Lang::Js, _) => script(r).map(|s| (s, Lang::Js)),
            _ => None,
        };
        if region.lang == Lang::Js && readable.is_none() {
            continue;
        }
        match region_links(&report, r, readable) {
            Some(v) => links.extend(v),
            None => report
                .notes
                .push(format!("The {}'s tokens couldn't be paired with its readable print: it has no links to the source.", region.label)),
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
