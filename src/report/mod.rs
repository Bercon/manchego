//! report.html: the packed page as a readable, explorable document. One self-contained file (no
//! network, no dependencies) with the page's exact bytes, pretty printed with the viewer's own
//! soft whitespace, syntax coloured, and with layers on top of it.
//!
//! The model is the page's bytes and things said about byte ranges of it:
//!
//!   tokens   the page cut into tokens covering every byte (lex.rs): kind (colour), region
//!            (language) and the soft whitespace the pretty print puts before it (layout.rs)
//!   regions  the markup, the script, each shader part: byte ranges in a tree
//!   stats    labelled numbers for the header (sizes, the search's settings)
//!   layers   anything else, as one of a few generic kinds the viewer knows how to draw:
//!            names (the source's name of a short name, align.rs), spans (labelled ranges, may
//!            overlap: dictionary words, matches), bytes (a number per byte: heat maps), contexts
//!            (how PPMd predicted each byte)
//!
//! A new visualization adds a layer (Report::add_layer) and, only for a new kind of drawing, a
//! renderer in viewer.js's LAYER_KINDS. intro.rs makes the build's report.
//!
//! All offsets are byte offsets into the page (UTF-8); the viewer maps them to characters.

pub mod align;
pub mod bootstrap;
pub mod data;
pub mod intro;
mod layers;
pub mod layout;
pub mod lex;
mod lines;
mod links;
pub mod map;
#[cfg(test)]
mod viewer_tests;

use serde_json::{Value, json};

/// The language of a region.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    Html,
    Css,
    Js,
    Glsl,
    Wgsl,
    /// the project files (not in the page)
    Yaml,
}

impl Lang {
    pub fn name(self) -> &'static str {
        match self {
            Lang::Html => "html",
            Lang::Css => "css",
            Lang::Js => "js",
            Lang::Glsl => "glsl",
            Lang::Wgsl => "wgsl",
            Lang::Yaml => "yaml",
        }
    }
}

/// A token's kind: its colour in the viewer (KINDS are the CSS class names, in this order).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Ws,
    Comment,
    Keyword,
    Type,
    Builtin,
    Ident,
    Num,
    Str,
    Punct,
    Tag,
    Attr,
    Directive,
    Text,
}

pub const KINDS: [&str; 13] = ["ws", "comment", "kw", "type", "builtin", "id", "num", "str", "punct", "tag", "attr", "dir", "text"];

/// Soft whitespace before a token: none, a space, or (>= 0) a line break and that many indents.
pub const SOFT_NONE: i16 = -1;
pub const SOFT_SPACE: i16 = -2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Token {
    pub start: usize,
    pub end: usize,
    pub kind: Kind,
    pub soft: i16,
    pub region: u16,
}

#[derive(Clone, Debug)]
pub struct Region {
    pub lang: Lang,
    pub label: String,
    pub start: usize,
    pub end: usize,
    pub parent: Option<usize>,
}

/// A box in the header: one or more labelled numbers.
#[derive(Clone, Debug)]
pub struct Stat {
    pub items: Vec<StatItem>,
    /// shown on hover
    pub note: String,
}

/// A number in a header box, with its label.
#[derive(Clone, Debug)]
pub struct StatItem {
    pub value: String,
    pub label: String,
    /// "good" or "bad": the value coloured (under and over the budget)
    pub tone: Option<&'static str>,
    /// an (i) after the label, explaining it on hover
    pub info: Option<StatInfo>,
}

/// What an (i) shows: a title, a paragraph and code.
#[derive(Clone, Debug)]
pub struct StatInfo {
    pub title: String,
    pub text: String,
    pub code: String,
    /// shown faded after the code: what follows it in the file (the bootstrap's: the Brotli
    /// stream's first bytes, as an editor shows binary)
    pub tail: String,
}

/// Binary bytes as an editor shows them: printable ASCII and Latin-1 letters as themselves, the
/// rest as '.'.
pub fn binary_text(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| if (0x21..0x7f).contains(&b) || b >= 0xa1 { char::from(b) } else { '.' }).collect()
}

impl StatItem {
    pub fn new(value: impl ToString, label: &str) -> StatItem {
        StatItem { value: value.to_string(), label: label.into(), tone: None, info: None }
    }
    pub fn tone(mut self, tone: &'static str) -> StatItem {
        self.tone = Some(tone);
        self
    }
    pub fn info(mut self, info: StatInfo) -> StatItem {
        self.info = Some(info);
        self
    }
}

impl Stat {
    /// One line of text: "4123 B .cmd, 27 B over budget".
    pub fn text(&self) -> String {
        self.items.iter().map(|i| format!("{} {}", i.value, i.label)).collect::<Vec<_>>().join(", ")
    }
}

/// A layer: something said about byte ranges of the page, drawn by the viewer by its kind.
#[derive(Clone, Debug)]
pub struct Layer {
    /// unique, [a-z0-9_-]
    pub id: String,
    pub title: String,
    /// a sentence for the layer's legend
    pub description: String,
    /// drawn when the viewer opens
    pub visible: bool,
    pub data: LayerData,
}

#[derive(Clone, Debug)]
pub enum LayerData {
    /// what a span of the page was called in the source; the viewer can show the short names, the
    /// source's, or both
    Names(Vec<NameSpan>),
    /// labelled ranges, which may overlap and nest (dictionary words, search matches); drawn as a
    /// tint, stronger where more cover a byte, with every label in the tooltip
    Spans { color: String, spans: Vec<Span> },
    /// a value per page byte (NaN: none), drawn as a heat map from `min` to `max`; diverging: a
    /// scale with its middle at zero (gains and losses)
    Bytes { unit: String, values: Vec<f32>, diverging: bool },
    /// PPMd's prediction of each page byte: a table of them in the tooltip, a summary by context
    /// length in the legend, drawn as a tint by that length
    Contexts(Vec<crate::ppmd::Step>),
}

/// What packed the page: the viewer's words, and whether it has Brotli's dictionary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Packer {
    Brotli,
    Ppmd,
}

impl Packer {
    pub fn name(self) -> &'static str {
        match self {
            Packer::Brotli => "Brotli",
            Packer::Ppmd => "PPMd",
        }
    }
}

#[derive(Clone, Debug)]
pub struct NameSpan {
    pub start: usize,
    pub end: usize,
    /// the name in the source
    pub original: String,
    /// where it is (a shader part, the script)
    pub scope: String,
}

#[derive(Clone, Debug)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub label: String,
}

/// A document besides the page: a source file, shown with line numbers and syntax colours.
#[derive(Clone, Debug)]
pub struct Doc {
    /// unique, [a-z0-9_-]
    pub id: String,
    /// the file's path (relative to the project's files' common folder)
    pub label: String,
    /// what it is to the build: "page markup", "script", "scene shader"
    pub role: String,
    pub lang: Lang,
    pub text: String,
    /// covering the text (lex::lex_text)
    pub tokens: Vec<(usize, usize, Kind)>,
}

/// Where a page token came from: bytes `at` of document `doc` (map.rs). A page token may have
/// several (code inlined in more than one place goes the other way: several page tokens, one
/// source token), and a value filled in from parameters.yaml links to its entry there too.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Link {
    pub page: (usize, usize),
    pub doc: usize,
    pub at: (usize, usize),
    /// the same token; false: in a gap between two matches, or a value put in for a token
    pub exact: bool,
}

/// How the page was built, for rebuilding it from the report's files.
#[derive(Clone, Debug, Default)]
pub struct ProjectInfo {
    /// manchego.yaml's path among the docs
    pub config: Option<String>,
    /// the command line, from the folder of the docs' paths
    pub command: String,
    /// the commit of the project's repository, `<hash>-dirty` with changes
    pub commit: Option<String>,
    /// the packer and its version
    pub packer: String,
}

/// The whole report.
#[derive(Clone, Debug)]
pub struct Report {
    pub title: String,
    pub packer: Packer,
    /// the packed page's size in the written file, without the bootstrap
    pub packed_bytes: usize,
    pub page: String,
    pub tokens: Vec<Token>,
    pub regions: Vec<Region>,
    pub stats: Vec<Stat>,
    /// lines for the report's notes panel (what was left out and why)
    pub notes: Vec<String>,
    pub layers: Vec<Layer>,
    /// the source files
    pub docs: Vec<Doc>,
    pub project: Option<ProjectInfo>,
    /// page tokens to the documents' tokens
    pub links: Vec<Link>,
    /// per region: its label, its code's bytes (tokens other than whitespace and comments) and how
    /// many of them link to a source file
    pub coverage: Vec<(String, usize, usize)>,
}

const VIEWER_HTML: &str = include_str!("viewer.html");
const VIEWER_CSS: &str = include_str!("viewer.css");
const VIEWER_JS: &str = include_str!("viewer.js");
/// The logo, a wheel of manchego (assets/logo, made by tools/make_logos.py): the header's and the
/// tab's icon, 64 px wide to stay sharp on high-DPI screens
const LOGO_64: &[u8] = include_bytes!("../../assets/logo/manchego-64.webp");

impl Report {
    /// The report of `page`, lexed and laid out; embedded: code regions the build put inside the
    /// script (start, end, language, label), such as the shader parts.
    pub fn new(title: &str, page: &str, embedded: &[(usize, usize, Lang, String)]) -> Report {
        let (mut tokens, regions) = lex::lex_page(page, embedded);
        let mut notes = Vec::new();
        if !lex::covers(&tokens, page.len()) {
            // a lexer bug must not lose bytes: the page shows whole, the gaps as plain text
            tokens = fill_gaps(tokens, page.len());
            notes.push("Some of the page wasn't lexed (a report bug): it shows as plain text.".into());
        }
        layout::layout(page, &mut tokens, &regions);
        Report {
            title: title.into(),
            packer: Packer::Brotli,
            packed_bytes: 0,
            page: page.into(),
            tokens,
            regions,
            stats: Vec::new(),
            notes,
            layers: Vec::new(),
            docs: Vec::new(),
            project: None,
            links: Vec::new(),
            coverage: Vec::new(),
        }
    }

    /// Adds a source file as a document, lexed as `lang`; its id.
    pub fn add_doc(&mut self, label: &str, role: &str, lang: Lang, text: &str) -> String {
        let id = format!("doc{}", self.docs.len());
        let mut tokens: Vec<(usize, usize, Kind)> = lex::lex_text(text, lang).iter().map(|t| (t.start, t.end, t.kind)).collect();
        // what the lexer left out shows as plain text
        tokens.sort_by_key(|t| t.0);
        let mut covered = Vec::with_capacity(tokens.len());
        let mut at = 0;
        for (s, e, k) in tokens {
            let s = s.max(at);
            if e <= s {
                continue;
            }
            if s > at {
                covered.push((at, s, Kind::Text));
            }
            covered.push((s, e, k));
            at = e;
        }
        if at < text.len() {
            covered.push((at, text.len(), Kind::Text));
        }
        self.docs.push(Doc { id: id.clone(), label: label.into(), role: role.into(), lang, text: text.into(), tokens: covered });
        id
    }

    pub fn stat_box(&mut self, items: Vec<StatItem>, note: &str) {
        self.stats.push(Stat { items, note: note.into() });
    }

    pub fn add_layer(&mut self, layer: Layer) {
        assert!(!self.layers.iter().any(|l| l.id == layer.id), "report layer '{}' twice", layer.id);
        if let Some(n) = match &layer.data {
            LayerData::Bytes { values, .. } => Some(values.len()),
            LayerData::Contexts(steps) => Some(steps.len()),
            _ => None,
        } {
            assert_eq!(n, self.page.len(), "report layer '{}': one value per page byte", layer.id);
        }
        self.layers.push(layer);
    }

    /// The report's data, as the viewer reads it.
    fn to_json(&self) -> Value {
        // tokens cover the text in order, so each is its length (the starts add up)
        let tokens: Vec<Value> =
            self.tokens.iter().flat_map(|t| [json!(t.end - t.start), json!(t.kind as u8), json!(t.soft), json!(t.region)]).collect();
        let regions: Vec<Value> = self
            .regions
            .iter()
            .map(|r| json!({"lang": r.lang.name(), "label": r.label, "start": r.start, "end": r.end, "parent": r.parent}))
            .collect();
        let stats: Vec<Value> = self
            .stats
            .iter()
            .map(|s| {
                let items: Vec<Value> = s
                    .items
                    .iter()
                    .map(|i| {
                        let info = i.info.as_ref().map(|f| json!({"title": f.title, "text": f.text, "code": f.code, "tail": f.tail}));
                        json!({"value": i.value, "label": i.label, "tone": i.tone, "info": info})
                    })
                    .collect();
                json!({"items": items, "note": s.note})
            })
            .collect();
        let layers: Vec<Value> = self
            .layers
            .iter()
            .map(|l| {
                let mut v = json!({"id": l.id, "title": l.title, "description": l.description, "visible": l.visible});
                let data = match &l.data {
                    LayerData::Names(spans) => json!({
                        "kind": "names",
                        "spans": spans.iter().map(|s| json!([s.start, s.end, s.original, s.scope])).collect::<Vec<_>>(),
                    }),
                    LayerData::Spans { color, spans } => json!({
                        "kind": "spans",
                        "color": color,
                        "spans": spans.iter().map(|s| json!([s.start, s.end, s.label])).collect::<Vec<_>>(),
                    }),
                    LayerData::Bytes { unit, values, diverging } => json!({
                        "kind": "bytes",
                        "unit": unit,
                        "diverging": diverging,
                        // NaN isn't JSON
                        "values": values.iter().map(|&v| if v.is_finite() { json!(round(v)) } else { Value::Null }).collect::<Vec<_>>(),
                    }),
                    LayerData::Contexts(steps) => json!({
                        "kind": "contexts",
                        "found": steps.iter().map(|s| s.found).collect::<Vec<_>>(),
                        // the rest per byte with escapes: [byte, tried, escapes, their bits]
                        "escaped": steps.iter().enumerate().filter(|(_, s)| s.escapes > 0 || s.tried != s.found).map(|(i, s)| json!([i, s.tried, s.escapes, round(s.escape_bits)])).collect::<Vec<_>>(),
                        // [byte, percent, byte, percent...] those of 1% and up, the first always
                        "guesses": steps.iter().map(|s| s.guesses.iter().enumerate().filter(|(k, g)| *k == 0 || g.1 >= 0.01).flat_map(|(_, g)| [json!(g.0), json!((g.1 * 100.0).round() as u8)]).collect::<Vec<_>>()).collect::<Vec<_>>(),
                    }),
                };
                v.as_object_mut().unwrap().extend(data.as_object().unwrap().clone());
                v
            })
            .collect();
        let docs: Vec<Value> = self
            .docs
            .iter()
            .enumerate()
            .map(|(n, d)| {
                let links: Vec<Value> = self
                    .links
                    .iter()
                    .filter(|l| l.doc == n)
                    .flat_map(|l| [json!(l.page.0), json!(l.page.1), json!(l.at.0), json!(l.at.1), json!(l.exact as u8)])
                    .collect();
                json!({
                    "links": links,
                    "id": d.id,
                    "label": d.label,
                    "role": d.role,
                    "lang": d.lang.name(),
                    "text": d.text,
                    "tokens": d.tokens.iter().flat_map(|&(s, e, k)| [json!(e - s), json!(k as u8)]).collect::<Vec<_>>(),
                })
            })
            .collect();
        let project =
            self.project.as_ref().map(|p| json!({"config": p.config, "command": p.command, "commit": p.commit, "packer": p.packer}));
        json!({
            "version": 6,
            "packer": self.packer.name(),
            "dictionary": (self.packer == Packer::Brotli).then(dictionary),
            "project": project,
            "coverage": self.coverage.iter().map(|(l, n, m)| json!([l, n, m])).collect::<Vec<_>>(),
            "docs": docs,
            "title": self.title,
            "page": self.page,
            "kinds": KINDS,
            "tokens": tokens,
            "regions": regions,
            "stats": stats,
            "notes": self.notes,
            "layers": layers,
            "lines": lines::LineCosts::new(self).map(|c| c.json(self)),
        })
    }

    /// report.html: the viewer with the data in it.
    pub fn to_html(&self) -> String {
        // inside <script type="application/json"> nothing may close the element: a '<' is only
        // ever inside a JSON string, where \u003c means the same
        let data = self.to_json().to_string().replace('<', "\\u003c");
        VIEWER_HTML
            .replace("/*TITLE*/", &escape_html(&self.title))
            .replace("/*ICON*/", &webp_url(LOGO_64))
            .replace("/*LOGO*/", &webp_url(LOGO_64))
            .replace("/*CSS*/", VIEWER_CSS)
            .replace("/*JS*/", viewer_js())
            .replace("/*DATA*/", &data)
    }
}

/// A value of a bytes layer to the precision a heat map shows: two decimals, three below 1 (a
/// third of the data's size, in the heat map's case).
fn round(v: f32) -> f64 {
    let digits = if v.abs() >= 1.0 { 2 } else { 3 };
    format!("{v:.digits$}").parse().unwrap_or(v as f64)
}

/// The viewer's script, minified by Oxc (its source where Oxc fails, which a test rules out).
fn viewer_js() -> &'static str {
    static JS: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    JS.get_or_init(|| crate::js::minify_plain(VIEWER_JS).unwrap_or_else(|_| VIEWER_JS.to_string()))
}

/// Brotli's built-in dictionary, for the viewer's dictionary search: the words (each byte a
/// character), the bits of the word count per length (4 to 24 bytes) and the 121 transforms as
/// [prefix, type, suffix] (type: 0 as is, 1-9 omit that many last bytes, 10 the first letter upper
/// case, 11 all upper case, 12-20 omit 1-9 first bytes).
fn dictionary() -> Value {
    use brotli_decompressor::dictionary::{kBrotliDictionary, kBrotliDictionarySizeBitsByLength};
    let latin1 = |b: &[u8]| -> String { b.iter().map(|&c| c as char).collect() };
    let transforms: Vec<Value> = dict_transforms().iter().map(|(pre, ty, suf)| json!([latin1(pre), ty, latin1(suf)])).collect();
    json!({"words": latin1(&kBrotliDictionary), "bits": kBrotliDictionarySizeBitsByLength, "transforms": transforms})
}

/// Brotli's transforms: (prefix, type, suffix), the type as in dictionary().
fn dict_transforms() -> Vec<(Vec<u8>, u8, Vec<u8>)> {
    use brotli_decompressor::transform::{kNumTransforms, kTransforms};
    // a transform's prefix and suffix: what it puts around a word of bytes it never writes
    (0..kNumTransforms)
        .map(|t| {
            let mut out = [0u8; 64];
            let n = brotli::TransformDictionaryWord(&mut out, &[1u8; 24], 24, t) as usize;
            let out = &out[..n];
            let first = out.iter().position(|&b| b == 1).unwrap_or(0);
            let last = out.iter().rposition(|&b| b == 1).map_or(first, |p| p + 1);
            (out[..first].to_vec(), kTransforms[t as usize].transform, out[last..].to_vec())
        })
        .collect()
}

/// A dictionary reference in words: the word (its number counts the words of every length, as
/// the viewer's search does) and the transform: `word #475 "math", transform 9 (first upper case)`.
pub fn dict_word_label(len: u8, id: u16, transform: u8) -> String {
    use brotli_decompressor::dictionary::{kBrotliDictionary, kBrotliDictionaryOffsetsByLength, kBrotliDictionarySizeBitsByLength as BITS};
    let (l, id) = (len as usize, id as usize);
    if !(4..=24).contains(&l) || id >= 1 << BITS[l] {
        return format!("word {id} of length {len}");
    }
    let number: usize = (4..l).map(|k| 1usize << BITS[k]).sum::<usize>() + id;
    let at = kBrotliDictionaryOffsetsByLength[l] as usize + id * l;
    let word = String::from_utf8_lossy(&kBrotliDictionary[at..at + l]).into_owned();
    let mut out = format!("word #{number} {word:?}");
    let all = dict_transforms();
    if let Some((pre, ty, suf)) = all.get(transform as usize) {
        let mut how = Vec::new();
        if !pre.is_empty() {
            how.push(format!("{:?} +", String::from_utf8_lossy(pre)));
        }
        how.push(match ty {
            0 => "the word".to_string(),
            1..=9 => format!("the word less its last {ty}"),
            10 => "the word, first letter upper case".to_string(),
            11 => "the word in upper case".to_string(),
            _ => format!("the word less its first {}", ty - 11),
        });
        if !suf.is_empty() {
            how.push(format!("+ {:?}", String::from_utf8_lossy(suf)));
        }
        out.push_str(&format!(", transform {transform} ({})", how.join(" ")));
    }
    out
}

/// Tokens covering 0..len: overlaps trimmed, gaps filled with text tokens.
fn fill_gaps(mut tokens: Vec<Token>, len: usize) -> Vec<Token> {
    tokens.sort_by_key(|t| t.start);
    let mut out = Vec::with_capacity(tokens.len());
    let mut at = 0;
    for mut t in tokens {
        t.start = t.start.max(at);
        if t.end <= t.start {
            continue;
        }
        if t.start > at {
            out.push(Token { start: at, end: t.start, kind: Kind::Text, soft: SOFT_NONE, region: t.region });
        }
        at = t.end;
        out.push(t);
    }
    if at < len {
        out.push(Token { start: at, end: len, kind: Kind::Text, soft: SOFT_NONE, region: 0 });
    }
    out
}

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// A WebP image as a data URL, for the report to carry its images inside it
fn webp_url(bytes: &[u8]) -> String {
    use base64::Engine;
    format!("data:image/webp;base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_holds_the_page() {
        let page = "<html>\n<script>a=`</script>`</script>";
        let mut r = Report::new("t", page, &[]);
        r.add_layer(Layer {
            id: "heat".into(),
            title: "Heat".into(),
            description: String::new(),
            visible: false,
            data: LayerData::Bytes { unit: "bits".into(), values: vec![1.0; page.len()], diverging: false },
        });
        let html = r.to_html();
        let data = html.split("id=\"data\">").nth(1).unwrap().split("</script>").next().unwrap();
        let v: Value = serde_json::from_str(data).unwrap();
        assert_eq!(v["page"], page);
        assert_eq!(v["layers"][0]["kind"], "bytes");
        assert!(!html.contains("/*DATA*/") && !html.contains("/*JS*/"));
    }

    /// Every layer kind on one page. MANCHEGO_REPORT_DEMO=path writes it, to look at the viewer.
    #[test]
    fn layer_kinds() {
        let page = "<html>\n<canvas id=c><script>g=c.getContext(`webgl`);s=`uniform float a;void main(){gl_FragColor=vec4(a);}`;f=d=>{g.uniform1f(g.ef(p,`a`),d)}</script>";
        let s = page.find("uniform float").unwrap();
        let e = page.find("}`").unwrap() + 1;
        let mut r = Report::new("demo", page, &[(s, e, Lang::Glsl, "scene shader".into())]);
        r.stat_box(vec![StatItem::new("512 B", ".cmd")], "an example");
        let at = |w: &str| page.find(w).unwrap();
        r.add_layer(Layer {
            id: "names".into(),
            title: "Original names".into(),
            description: "Two names.".into(),
            visible: true,
            data: LayerData::Names(vec![
                NameSpan { start: at("a;"), end: at("a;") + 1, original: "u_time".into(), scope: "scene shader".into() },
                NameSpan { start: at("ef("), end: at("ef(") + 2, original: "getUniformLocation".into(), scope: "script".into() },
            ]),
        });
        // overlapping words, as the Brotli dictionary layer will have
        let u = at("uniform float");
        r.add_layer(Layer {
            id: "dict".into(),
            title: "Dictionary words".into(),
            description: "Overlapping spans.".into(),
            visible: true,
            data: LayerData::Spans {
                color: "#4fb3ff".into(),
                spans: vec![
                    Span { start: u, end: u + 3, label: "uni".into() },
                    Span { start: u, end: u + 7, label: "uniform".into() },
                    Span { start: u + 8, end: u + 13, label: "float".into() },
                ],
            },
        });
        let values: Vec<f32> = (0..page.len()).map(|b| if b < 8 { f32::NAN } else { ((b * 37) % 97) as f32 / 10.0 }).collect();
        r.add_layer(Layer {
            id: "heat".into(),
            title: "Bits per byte".into(),
            description: "A made-up heat map.".into(),
            visible: false,
            data: LayerData::Bytes { unit: "bits".into(), values, diverging: false },
        });
        let v = r.to_json();
        assert_eq!(v["layers"].as_array().unwrap().len(), 3);
        assert_eq!(v["layers"][2]["values"][0], Value::Null);
        assert_eq!(v["regions"][2]["label"], "scene shader");
        if let Ok(path) = std::env::var("MANCHEGO_REPORT_DEMO") {
            std::fs::write(path, r.to_html()).unwrap();
        }
    }

    /// A source file's tokens cover it, and go into the data with it.
    #[test]
    fn docs_cover_their_text() {
        let mut r = Report::new("t", "<html>\n", &[]);
        let text = "// a\nfloat f(float x){return x*2.;}\n#define Ä 1\n";
        let id = r.add_doc("src/a.glsl", "scene shader", Lang::Glsl, text);
        let d = &r.docs[0];
        assert_eq!(d.id, id);
        assert_eq!(d.tokens.first().unwrap().0, 0);
        assert_eq!(d.tokens.last().unwrap().1, text.len());
        assert!(d.tokens.windows(2).all(|w| w[0].1 == w[1].0));
        let v = r.to_json();
        assert_eq!(v["docs"][0]["label"], "src/a.glsl");
        assert_eq!(v["docs"][0]["tokens"].as_array().unwrap().len(), d.tokens.len() * 2);
    }

    /// The viewer's script minifies, and the dictionary's transforms are the RFC's.
    #[test]
    fn viewer_and_dictionary() {
        crate::js::minify_plain(VIEWER_JS).unwrap();
        assert!(viewer_js().len() < VIEWER_JS.len());
        let d = dictionary();
        assert_eq!(d["words"].as_str().unwrap().chars().count(), 122_784);
        let t = d["transforms"].as_array().unwrap();
        assert_eq!(t.len(), 121);
        assert_eq!(t[0], json!(["", 0, ""]));
        assert_eq!(t[2], json!([" ", 0, " "]));
        assert_eq!(t[3], json!(["", 12, ""]));
        assert_eq!(t[4], json!(["", 10, " "]));
        assert_eq!(t[5], json!(["", 0, " the "]));
        assert_eq!(dict_word_label(4, 0, 0), "word #0 \"time\", transform 0 (the word)");
        assert!(dict_word_label(4, 0, 9).ends_with("transform 9 (the word, first letter upper case)"), "{}", dict_word_label(4, 0, 9));
        assert_eq!(round(7.33333), 7.33);
        assert_eq!(round(0.07777), 0.078);
    }

    #[test]
    fn gaps_are_filled() {
        let t = |s, e| Token { start: s, end: e, kind: Kind::Ident, soft: SOFT_NONE, region: 0 };
        let filled = fill_gaps(vec![t(2, 4), t(3, 6)], 8);
        let spans: Vec<(usize, usize)> = filled.iter().map(|t| (t.start, t.end)).collect();
        assert_eq!(spans, [(0, 2), (2, 4), (4, 6), (6, 8)]);
    }
}
