//! The report's heat map and source map as plain text files (data/), for reading without the
//! viewer: by a person with grep, or by a language model asked what takes the space.
//!
//! - `heat.md`: totals, the cost per region and per source file, the costliest source lines
//!   and names.
//! - `lines.tsv`: every line of every source file with the stream bytes it costs.
//! - `names.tsv`: the page's tokens grouped by text and original name: uses, cost, the share
//!   Brotli codes as literals, or PPMd didn't guess, and the source lines.
//!
//! The costs are those of the viewer: the heat layer's bits per page byte; a source token gets
//! the bits of the page bytes linked to it (shared evenly when a link covers several tokens), a
//! line the bits of the tokens starting on it.

use super::{Kind, LayerData, Packer, Report};
use std::collections::HashMap;
use std::fmt::Write;

const TOP: usize = 50;

/// (file name, contents) for data/; nothing without a heat layer.
pub fn files(r: &Report) -> Vec<(String, String)> {
    let Some(heat) = r.layers.iter().find_map(|l| match (&l.id[..], &l.data) {
        ("heat", LayerData::Bytes { values, .. }) => Some(&values[..]),
        _ => None,
    }) else {
        return Vec::new();
    };
    let costs = Costs::new(r, heat);
    let names = costs.names();
    vec![("heat.md".into(), heat_md(&costs, &names)), ("lines.tsv".into(), lines_tsv(&costs)), ("names.tsv".into(), names_tsv(r, &names))]
}

/// What the report's files cost, from the heat layer and the links.
struct Costs<'a> {
    r: &'a Report,
    /// bits per page byte
    heat: &'a [f32],
    /// per file
    docs: Vec<DocCost>,
    /// page token start -> (file, its byte, exact): the first link
    source: HashMap<usize, (usize, usize, bool)>,
    /// the page bytes linked to some file
    linked: Vec<bool>,
}

struct DocCost {
    /// where each line starts
    starts: Vec<usize>,
    /// the stream bytes of each line's tokens, by line number (from 1)
    lines: Vec<f64>,
}

impl DocCost {
    /// The number of the line a byte is on.
    fn line_of(&self, b: usize) -> usize {
        self.starts.partition_point(|&s| s <= b)
    }
}

/// The page's tokens of one text and original name.
struct Name<'a> {
    text: &'a str,
    original: String,
    kind: Kind,
    count: usize,
    bits: f64,
    bytes: usize,
    /// the bytes the packer didn't have from before
    literal: usize,
    sources: Vec<String>,
}

impl Name<'_> {
    fn bits_per_use(&self) -> f64 {
        self.bits / self.count as f64
    }
    fn literal_percent(&self) -> f64 {
        100.0 * self.literal as f64 / self.bytes.max(1) as f64
    }
    /// The first few places it comes from.
    fn places(&self) -> String {
        const MOST: usize = 8;
        let mut s = self.sources.iter().take(MOST).cloned().collect::<Vec<_>>().join(" ");
        if self.sources.len() > MOST {
            write!(s, " +{} more", self.sources.len() - MOST).unwrap();
        }
        s
    }
}

impl<'a> Costs<'a> {
    fn new(r: &'a Report, heat: &'a [f32]) -> Costs<'a> {
        let mut costs = Costs { r, heat, docs: Vec::new(), source: HashMap::new(), linked: vec![false; r.page.len()] };
        let mut token_bits: Vec<Vec<f64>> = r.docs.iter().map(|d| vec![0.0; d.tokens.len()]).collect();
        for l in &r.links {
            let d = &r.docs[l.doc];
            let lo = d.tokens.partition_point(|t| t.1 <= l.at.0);
            let toks: Vec<usize> = (lo..d.tokens.len())
                .take_while(|&t| d.tokens[t].0 < l.at.1)
                .filter(|&t| !matches!(d.tokens[t].2, Kind::Ws | Kind::Comment))
                .collect();
            if !toks.is_empty() {
                let share = costs.bits(l.page.0, l.page.1) / toks.len() as f64;
                for t in toks {
                    token_bits[l.doc][t] += share;
                }
            }
            costs.linked[l.page.0..l.page.1.min(r.page.len())].fill(true);
            let e = costs.source.entry(l.page.0).or_insert((l.doc, l.at.0, l.exact));
            if l.exact && !e.2 {
                *e = (l.doc, l.at.0, true);
            }
        }
        for (d, bits) in r.docs.iter().zip(&token_bits) {
            let mut starts = vec![0];
            starts.extend(d.text.bytes().enumerate().filter(|&(_, c)| c == b'\n').map(|(i, _)| i + 1));
            let mut cost = DocCost { lines: vec![0.0; starts.len() + 1], starts };
            for (&(s, _, _), bits) in d.tokens.iter().zip(bits) {
                let line = cost.line_of(s);
                cost.lines[line] += bits / 8.0;
            }
            costs.docs.push(cost);
        }
        costs
    }

    /// The bits of the page bytes from `s` to `e`.
    fn bits(&self, s: usize, e: usize) -> f64 {
        self.heat.get(s..e.min(self.heat.len())).unwrap_or(&[]).iter().filter(|v| v.is_finite()).map(|&v| v as f64).sum()
    }

    /// Every line of every file: (its cost, the file, its number).
    fn lines(&self) -> impl Iterator<Item = (f64, usize, usize)> {
        self.docs.iter().enumerate().flat_map(|(n, c)| c.lines.iter().enumerate().skip(1).map(move |(line, &cost)| (cost, n, line)))
    }

    fn line_text(&self, n: usize, line: usize) -> &str {
        let (text, starts) = (&self.r.docs[n].text, &self.docs[n].starts);
        let e = starts.get(line).map_or(text.len(), |&e| e - 1);
        text[starts[line - 1]..e].trim_end_matches('\r')
    }

    /// The page's tokens grouped by text and original name, costliest first.
    fn names(&self) -> Vec<Name<'a>> {
        let r = self.r;
        // what the packer has from before: Brotli's copies and dictionary words, PPMd's right guesses
        let mut known = vec![false; r.page.len()];
        for id in [if r.packer == Packer::Ppmd { "guessed" } else { "copies" }, "dict"] {
            for (s, e, _) in spans(r, id) {
                known[s.min(r.page.len())..e.min(r.page.len())].fill(true);
            }
        }
        // (the first name at a place counts)
        let mut originals: HashMap<usize, String> = HashMap::new();
        for (s, _, original) in spans(r, "names") {
            originals.entry(s).or_insert(original);
        }
        let mut groups: Vec<Name> = Vec::new();
        let mut index: HashMap<(&str, &str), usize> = HashMap::new();
        for t in r.tokens.iter().filter(|t| !matches!(t.kind, Kind::Ws | Kind::Comment)) {
            let text = &r.page[t.start..t.end];
            let original = originals.get(&t.start).map_or("", |s| &s[..]);
            let n = *index.entry((text, original)).or_insert_with(|| {
                groups.push(Name {
                    text,
                    original: original.to_string(),
                    kind: t.kind,
                    count: 0,
                    bits: 0.0,
                    bytes: 0,
                    literal: 0,
                    sources: Vec::new(),
                });
                groups.len() - 1
            });
            let g = &mut groups[n];
            g.count += 1;
            g.bits += self.bits(t.start, t.end);
            g.bytes += t.end - t.start;
            g.literal += known[t.start..t.end].iter().filter(|&&b| !b).count();
            if let Some(&(d, at, _)) = self.source.get(&t.start) {
                let place = format!("{}:{}", r.docs[d].label, self.docs[d].line_of(at));
                if !g.sources.contains(&place) {
                    g.sources.push(place);
                }
            }
        }
        groups.sort_by(|a, b| b.bits.total_cmp(&a.bits));
        groups
    }
}

/// A layer's spans: start, end, and the label or original name.
fn spans(r: &Report, id: &str) -> Vec<(usize, usize, String)> {
    r.layers.iter().find(|l| l.id == id).map_or_else(Vec::new, |l| match &l.data {
        LayerData::Spans { spans, .. } => spans.iter().map(|s| (s.start, s.end, s.label.clone())).collect(),
        LayerData::Names(spans) => spans.iter().map(|s| (s.start, s.end, s.original.clone())).collect(),
        LayerData::Bytes { .. } | LayerData::Contexts(_) => Vec::new(),
    })
}

/// What a name's literal bytes are called, and what they are.
fn literal_share(packer: Packer) -> (&'static str, &'static str) {
    match packer {
        Packer::Ppmd => ("missed", "the share of its bytes that weren't PPMd's likeliest guess"),
        Packer::Brotli => ("literal", "the share of its bytes Brotli codes as literals rather than copies or dictionary words"),
    }
}

fn lines_tsv(costs: &Costs) -> String {
    let mut tsv = String::from("file\tline\tbytes\ttext\n");
    for (cost, n, line) in costs.lines() {
        writeln!(tsv, "{}\t{line}\t{cost:.2}\t{}", costs.r.docs[n].label, cell(costs.line_text(n, line))).unwrap();
    }
    tsv
}

fn names_tsv(r: &Report, names: &[Name]) -> String {
    let mut tsv = format!("text\toriginal\tkind\tcount\tbytes\tavg_bits\t{}_pct\tsources\n", literal_share(r.packer).0);
    for g in names {
        writeln!(
            tsv,
            "{}\t{}\t{}\t{}\t{:.2}\t{:.2}\t{:.0}\t{}",
            cell(g.text),
            cell(&g.original),
            super::KINDS[g.kind as usize],
            g.count,
            g.bits / 8.0,
            g.bits_per_use(),
            g.literal_percent(),
            g.places(),
        )
        .unwrap();
    }
    tsv
}

fn heat_md(costs: &Costs, names: &[Name]) -> String {
    let r = costs.r;
    let (share, share_of) = literal_share(r.packer);
    let total = costs.bits(0, r.page.len()) / 8.0;
    let mut md = format!("# {}: where the bytes go\n\n", r.title);
    md.push_str(match r.packer {
        Packer::Ppmd => {
            "Costs are the bytes the page's bytes take in the file, packed with PPMd (the heat map of the report): \
             each is predicted from the few before it, by what followed them earlier in the page. "
        }
        Packer::Brotli => {
            "Costs are the stream bytes the page's symbols take, without the stream's descriptions of its codes \
             (the heat map of the report). "
        }
    });
    write!(
        md,
        "\
         A source line costs what the page bytes linked to its tokens cost; the links come from matching \
         the page's tokens to the files' (approximate where marked). Files here:\n\n\
         - `lines.tsv`: file, line, bytes, text: every line of every source file.\n\
         - `names.tsv`: the page's tokens grouped by text and original name, costliest first: text, original, \
         kind, count, bytes (stream bytes in all), avg_bits (per use), {share}_pct ({share_of}), sources (file:line).\n\
         - `debug.html`: the page before minification; `ref_debug.html`: the shaders only parsed and printed.\n\n"
    )
    .unwrap();
    md.push_str("## Totals\n\n");
    for s in &r.stats {
        writeln!(md, "- {} ({})", s.text(), s.note).unwrap();
    }
    writeln!(md, "- heat total: {total:.0} B").unwrap();

    // PPMd: the page's bytes by how many of the bytes before them gave them away
    if let Some(steps) = r.layers.iter().find_map(|l| if let LayerData::Contexts(s) = &l.data { Some(s) } else { None }) {
        md.push_str("\n## By context length\n\nHow many of the bytes before it gave each byte away; new: the model hadn't seen it after the longest context it knew.\n\n| length | page bytes | new | stream bytes | bits per byte |\n|---:|---:|---:|---:|---:|\n");
        for n in 0..=steps.iter().map(|s| s.found).max().unwrap_or(0) {
            let of: Vec<_> = steps.iter().filter(|s| s.found == n).collect();
            let b: f64 = of.iter().map(|s| f64::from(s.bits())).sum();
            if !of.is_empty() {
                writeln!(
                    md,
                    "| {n} | {} | {} | {:.0} | {:.2} |",
                    of.len(),
                    of.iter().filter(|s| s.escapes > 0).count(),
                    b / 8.0,
                    b / of.len() as f64
                )
                .unwrap();
            }
        }
    }

    md.push_str("\n## By region\n\n| region | page bytes | stream bytes | bits per byte |\n|---|---:|---:|---:|\n");
    for g in &r.regions {
        let b = costs.bits(g.start, g.end);
        let n = g.end - g.start;
        writeln!(md, "| {} | {n} | {:.0} | {:.2} |", g.label, b / 8.0, b / n.max(1) as f64).unwrap();
    }

    md.push_str("\n## By source file\n\n| file | role | stream bytes | lines |\n|---|---|---:|---:|\n");
    let mut by_file: Vec<(f64, usize)> = costs.docs.iter().enumerate().map(|(n, c)| (c.lines.iter().sum(), n)).collect();
    by_file.sort_by(|a, b| b.0.total_cmp(&a.0));
    for &(cost, n) in &by_file {
        writeln!(md, "| {} | {} | {cost:.0} | {} |", r.docs[n].label, r.docs[n].role, costs.docs[n].starts.len()).unwrap();
    }
    let unlinked: f64 = (0..r.page.len()).filter(|&b| !costs.linked[b]).map(|b| costs.bits(b, b + 1)).sum::<f64>() / 8.0;
    writeln!(md, "\nPage bytes linked to no file (markup, whitespace, generated code): {unlinked:.0} B.").unwrap();

    let mut lines: Vec<(f64, usize, usize)> = costs.lines().filter(|l| l.0 > 0.0).collect();
    lines.sort_by(|a, b| b.0.total_cmp(&a.0));
    writeln!(md, "\n## Costliest source lines (top {TOP})\n\n| file:line | bytes | text |\n|---|---:|---|").unwrap();
    for &(cost, n, line) in lines.iter().take(TOP) {
        writeln!(md, "| {}:{line} | {cost:.1} | `{}` |", r.docs[n].label, clip(costs.line_text(n, line).trim(), 100)).unwrap();
    }

    let punct: f64 = names.iter().filter(|g| g.kind == Kind::Punct).map(|g| g.bits).sum::<f64>() / 8.0;
    writeln!(md, "\n## Costliest names and literals (top {TOP})\n\nPunctuation is left out here (it is in names.tsv): {punct:.0} B in all.\n\n| text | original | uses | bytes | bits per use | {share} % | from |\n|---|---|---:|---:|---:|---:|---|").unwrap();
    for g in names.iter().filter(|g| g.kind != Kind::Punct).take(TOP) {
        writeln!(
            md,
            "| `{}` | {} | {} | {:.1} | {:.1} | {:.0} | {} |",
            clip(g.text, 60),
            g.original,
            g.count,
            g.bits / 8.0,
            g.bits_per_use(),
            g.literal_percent(),
            clip(&g.places(), 80)
        )
        .unwrap();
    }
    md
}

/// A TSV cell: tabs and line breaks escaped.
fn cell(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\t', "\\t").replace('\n', "\\n").replace('\r', "\\r")
}

/// A markdown table cell, at most `n` characters, on one line.
fn clip(s: &str, n: usize) -> String {
    let one: String = s.replace('\n', "⏎").replace('|', "\\|").replace('`', "'");
    if one.chars().count() <= n { one } else { one.chars().take(n).collect::<String>() + "…" }
}
