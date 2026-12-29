//! The report's heat map and source map as plain text files (data/), for reading without the
//! viewer: by a person with grep, or by a language model asked what takes the space.
//!
//! - `heat.md`: totals, the cost per region and per source file, the costliest source lines
//!   and names.
//! - `lines.tsv`: every line of every source file with the packed bytes it costs.
//! - `names.tsv`: the page's tokens grouped by text and original name: uses, cost, the share
//!   Brotli codes as literals, or PPMd didn't guess, and the source lines.
//!
//! The costs are the heat layer's bits per page byte, by token; the lines' are the viewer's (lines.rs).

use super::lines::{Cost, LineCosts, heat, known};
use super::{Kind, LayerData, Packer, Report};
use std::collections::HashMap;
use std::fmt::Write;

const TOP: usize = 50;

/// (file name, contents) for data/; nothing without a heat layer.
pub fn files(r: &Report) -> Vec<(String, String)> {
    let (Some(heat), Some(lines)) = (heat(r), LineCosts::new(r)) else {
        return Vec::new();
    };
    let costs = Costs::new(r, heat, lines);
    let names = costs.names();
    vec![("heat.md".into(), heat_md(&costs, &names)), ("lines.tsv".into(), lines_tsv(&costs)), ("names.tsv".into(), names_tsv(r, &names))]
}

/// What the report's files cost, from the heat layer and the links.
struct Costs<'a> {
    r: &'a Report,
    /// bits per page byte
    heat: &'a [f32],
    lines: LineCosts,
    /// page token start -> (file, its byte, exact): the first link
    source: HashMap<usize, (usize, usize, bool)>,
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
    fn new(r: &'a Report, heat: &'a [f32], lines: LineCosts) -> Costs<'a> {
        let mut source = HashMap::new();
        for l in &r.links {
            let e = source.entry(l.page.0).or_insert((l.doc, l.at.0, l.exact));
            if l.exact && !e.2 {
                *e = (l.doc, l.at.0, true);
            }
        }
        Costs { r, heat, lines, source }
    }

    /// The bits of the page bytes from `s` to `e`.
    fn bits(&self, s: usize, e: usize) -> f64 {
        self.heat.get(s..e.min(self.heat.len())).unwrap_or(&[]).iter().filter(|v| v.is_finite()).map(|&v| v as f64).sum()
    }

    /// The page's tokens grouped by text and original name, costliest first.
    fn names(&self) -> Vec<Name<'a>> {
        let r = self.r;
        let known = known(r);
        // (the first name at a place counts)
        let mut originals: HashMap<usize, String> = HashMap::new();
        for s in r.layers.iter().filter_map(|l| if let LayerData::Names(spans) = &l.data { Some(spans) } else { None }).flatten() {
            originals.entry(s.start).or_insert_with(|| s.original.clone());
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
                let place = format!("{}:{}", r.docs[d].label, self.lines.line_of(d, at));
                if !g.sources.contains(&place) {
                    g.sources.push(place);
                }
            }
        }
        groups.sort_by(|a, b| b.bits.total_cmp(&a.bits));
        groups
    }
}

/// What a name's literal bytes are called, and what they are.
fn literal_share(packer: Packer) -> (&'static str, &'static str) {
    match packer {
        Packer::Ppmd => ("missed", "the share of its bytes that weren't PPMd's likeliest guess"),
        Packer::Brotli => ("literal", "the share of its bytes Brotli codes as literals rather than copies or dictionary words"),
    }
}

/// What the bytes are called that the packer didn't have from before, and those it had (known).
fn new_and_known(packer: Packer) -> [&'static str; 2] {
    match packer {
        Packer::Ppmd => ["missed", "guessed"],
        Packer::Brotli => ["literals", "copied"],
    }
}

fn lines_tsv(costs: &Costs) -> String {
    let [new, known] = new_and_known(costs.r.packer);
    let mut tsv = format!("file\tline\tbytes\t{new}\t{known}\tpage_bytes\ttext\n");
    for (n, line, c) in costs.lines.all() {
        let [all, new, known] = c.split();
        let text = cell(costs.lines.text(costs.r, n, line));
        writeln!(tsv, "{}\t{line}\t{all:.2}\t{new:.2}\t{known:.2}\t{}\t{text}", costs.r.docs[n].label, c.bytes).unwrap();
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
    let [new, known] = new_and_known(r.packer);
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
         A source line costs what the page's tokens that link to it cost; the links come from matching \
         the page's tokens to the files' (some are approximate). Each token counts once, on one line or on none; \
         a value from parameters.yaml counts where the code uses it. Files here:\n\n\
         - `lines.tsv`: file, line, bytes, {new} and {known} (their two parts), page_bytes (before packing), text: \
         every line of every source file.\n\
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

    let known_as = match r.packer {
        Packer::Brotli => "literals: in bytes Brotli spells out; copied: in copies of earlier bytes and dictionary words",
        Packer::Ppmd => "missed: in bytes that weren't PPMd's likeliest guess; guessed: in those that were",
    };
    let row = |c: &Cost| {
        let [all, new, known] = c.split();
        format!("{all:.1} | {new:.1} | {known:.1} | {}", c.bytes)
    };
    write!(
        md,
        "\n## By source file\n\nThe stream bytes in two parts ({known_as}). All of the packed page is here.\n\n\
         | file | role | lines | stream bytes | {new} | {known} | page bytes |\n|---|---|---:|---:|---:|---:|---:|\n"
    )
    .unwrap();
    let sum = |costs: &[Cost]| {
        costs.iter().fold(Cost::default(), |mut a, &c| {
            a.add(c);
            a
        })
    };
    let mut by_file: Vec<(Cost, usize)> = costs.lines.docs.iter().enumerate().map(|(n, d)| (sum(d), n)).collect();
    by_file.sort_by(|a, b| b.0.bits.total_cmp(&a.0.bits));
    for (c, n) in &by_file {
        writeln!(md, "| {} | {} | {} | {} |", r.docs[*n].label, r.docs[*n].role, costs.lines.docs[*n].len(), row(c)).unwrap();
    }
    for (g, c) in r.regions.iter().zip(&costs.lines.rest).filter(|(_, c)| c.bytes > 0) {
        writeln!(md, "| (no source line) | {}: whitespace, generated code, what didn't match | | {} |", g.label, row(c)).unwrap();
    }
    let what = match r.packer {
        Packer::Brotli => "the stream's headers and codes",
        Packer::Ppmd => "PPMd's parameters and end",
    };
    writeln!(md, "| (no page byte) | {what} | | {:.1} | | | |", r.packed_bytes as f64 - total).unwrap();
    writeln!(md, "| **all** | the packed page, without the bootstrap | | {:.1} | | | {} |", r.packed_bytes as f64, r.page.len()).unwrap();

    writeln!(
        md,
        "\n## Costliest source lines (top {TOP})\n\n| file:line | bytes | {new} | {known} | page bytes | text |\n|---|---:|---:|---:|---:|---|"
    )
    .unwrap();
    for (n, line, c) in costs.lines.costliest().iter().take(TOP) {
        let text = clip(costs.lines.text(r, *n, *line).trim(), 100);
        writeln!(md, "| {}:{line} | {} | `{text}` |", r.docs[*n].label, row(c)).unwrap();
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
