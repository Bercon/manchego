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

use super::{Kind, LayerData, Report};
use std::fmt::Write;

const TOP: usize = 50;

/// (file name, contents) for data/; nothing without a heat layer.
pub fn files(r: &Report) -> Vec<(String, String)> {
    let Some(heat) = r.layers.iter().find_map(|l| match (&l.id[..], &l.data) {
        ("heat", LayerData::Bytes { values, .. }) => Some(values),
        _ => None,
    }) else {
        return Vec::new();
    };
    let bits = |s: usize, e: usize| -> f64 { heat.get(s..e.min(heat.len())).unwrap_or(&[]).iter().filter(|v| v.is_finite()).map(|&v| v as f64).sum() };
    let spans = |id: &str| -> Vec<(usize, usize, String)> {
        r.layers.iter().find(|l| l.id == id).map_or_else(Vec::new, |l| match &l.data {
            LayerData::Spans { spans, .. } => spans.iter().map(|s| (s.start, s.end, s.label.clone())).collect(),
            LayerData::Names(spans) => spans.iter().map(|s| (s.start, s.end, s.original.clone())).collect(),
            LayerData::Bytes { .. } | LayerData::Contexts(_) => Vec::new(),
        })
    };
    let names = spans("names");
    let ppmd = r.packer == super::Packer::Ppmd;
    // what the packer has from before: Brotli's copies and dictionary words, PPMd's right guesses
    let mut coded = spans(if ppmd { "guessed" } else { "copies" });
    coded.extend(spans("dict"));
    let (share, share_of) = if ppmd {
        ("missed", "the share of its bytes that weren't PPMd's likeliest guess")
    } else {
        ("literal", "the share of its bytes Brotli codes as literals rather than copies or dictionary words")
    };
    coded.sort_by_key(|c| c.0);

    // per doc: its line starts, its tokens' bits (from the links), the page bytes linked
    struct DocCost {
        lines: Vec<usize>,
        tok_bits: Vec<f64>,
    }
    let line_of = |lines: &[usize], b: usize| lines.partition_point(|&s| s <= b);
    let mut docs: Vec<DocCost> = r
        .docs
        .iter()
        .map(|d| {
            let mut lines = vec![0];
            lines.extend(d.text.bytes().enumerate().filter(|&(_, c)| c == b'\n').map(|(i, _)| i + 1));
            DocCost { lines, tok_bits: vec![0.0; d.tokens.len()] }
        })
        .collect();
    // page token start -> (doc, doc byte, exact): the first link, for names.tsv
    let mut source: std::collections::HashMap<usize, (usize, usize, bool)> = Default::default();
    let mut linked = vec![false; r.page.len()];
    for l in &r.links {
        let d = &r.docs[l.doc];
        let lo = d.tokens.partition_point(|t| t.1 <= l.at.0);
        let toks: Vec<usize> = (lo..d.tokens.len()).take_while(|&t| d.tokens[t].0 < l.at.1).filter(|&t| !matches!(d.tokens[t].2, Kind::Ws | Kind::Comment)).collect();
        if !toks.is_empty() {
            let share = bits(l.page.0, l.page.1) / toks.len() as f64;
            for t in toks {
                docs[l.doc].tok_bits[t] += share;
            }
        }
        for b in &mut linked[l.page.0..l.page.1.min(r.page.len())] {
            *b = true;
        }
        let e = source.entry(l.page.0).or_insert((l.doc, l.at.0, l.exact));
        if l.exact && !e.2 {
            *e = (l.doc, l.at.0, true);
        }
    }
    let line_costs: Vec<Vec<f64>> = r
        .docs
        .iter()
        .zip(&docs)
        .map(|(d, c)| {
            let mut cost = vec![0.0; c.lines.len() + 1];
            for (t, &(s, _, _)) in d.tokens.iter().enumerate() {
                cost[line_of(&c.lines, s)] += c.tok_bits[t] / 8.0;
            }
            cost
        })
        .collect();
    let line_text = |n: usize, line: usize| -> &str {
        let (d, c) = (&r.docs[n], &docs[n]);
        let s = c.lines[line - 1];
        let e = c.lines.get(line).map_or(d.text.len(), |&e| e - 1);
        d.text[s..e].trim_end_matches('\r')
    };

    // lines.tsv
    let mut lines_tsv = String::from("file\tline\tbytes\ttext\n");
    let mut all_lines: Vec<(f64, usize, usize)> = Vec::new();
    for (n, d) in r.docs.iter().enumerate() {
        for (line, &cost) in line_costs[n].iter().enumerate().take(docs[n].lines.len() + 1).skip(1) {
            writeln!(lines_tsv, "{}\t{line}\t{cost:.2}\t{}", d.label, cell(line_text(n, line))).unwrap();
            if cost > 0.0 {
                all_lines.push((cost, n, line));
            }
        }
    }

    // names.tsv: the page's tokens grouped by text and original name, costliest first
    let mut in_ref = vec![false; r.page.len()];
    for c in &coded {
        for b in &mut in_ref[c.0.min(r.page.len())..c.1.min(r.page.len())] {
            *b = true;
        }
    }
    struct Name<'a> {
        text: &'a str,
        original: &'a str,
        kind: Kind,
        count: usize,
        bits: f64,
        bytes: usize,
        literal: usize,
        sources: Vec<String>,
    }
    let mut groups: Vec<Name> = Vec::new();
    let mut index: std::collections::HashMap<(&str, &str), usize> = Default::default();
    for t in &r.tokens {
        if matches!(t.kind, Kind::Ws | Kind::Comment) {
            continue;
        }
        let text = &r.page[t.start..t.end];
        let original = names.iter().find(|s| s.0 == t.start).map_or("", |s| &s.2[..]);
        let n = *index.entry((text, original)).or_insert_with(|| {
            groups.push(Name { text, original, kind: t.kind, count: 0, bits: 0.0, bytes: 0, literal: 0, sources: Vec::new() });
            groups.len() - 1
        });
        let g = &mut groups[n];
        g.count += 1;
        g.bits += bits(t.start, t.end);
        g.bytes += t.end - t.start;
        g.literal += in_ref[t.start..t.end].iter().filter(|&&b| !b).count();
        if let Some(&(d, at, _)) = source.get(&t.start) {
            let src = format!("{}:{}", r.docs[d].label, line_of(&docs[d].lines, at));
            if !g.sources.contains(&src) {
                g.sources.push(src);
            }
        }
    }
    groups.sort_by(|a, b| b.bits.total_cmp(&a.bits));
    const SOURCES: usize = 8;
    let sources = |g: &Name| -> String {
        let mut s = g.sources.iter().take(SOURCES).cloned().collect::<Vec<_>>().join(" ");
        if g.sources.len() > SOURCES {
            write!(s, " +{} more", g.sources.len() - SOURCES).unwrap();
        }
        s
    };
    let mut names_tsv = format!("text\toriginal\tkind\tcount\tbytes\tavg_bits\t{share}_pct\tsources\n");
    for g in &groups {
        writeln!(
            names_tsv,
            "{}\t{}\t{}\t{}\t{:.2}\t{:.2}\t{:.0}\t{}",
            cell(g.text),
            cell(g.original),
            super::KINDS[g.kind as usize],
            g.count,
            g.bits / 8.0,
            g.bits / g.count as f64,
            100.0 * g.literal as f64 / g.bytes.max(1) as f64,
            sources(g),
        )
        .unwrap();
    }

    // heat.md
    let total = bits(0, r.page.len()) / 8.0;
    let mut md = format!("# {}: where the bytes go\n\n", r.title);
    md.push_str(if ppmd {
        "Costs are the bytes the page's bytes take in the file, packed with PPMd (the heat map of the report): \
         each is predicted from the few before it, by what followed them earlier in the page. "
    } else {
        "Costs are the stream bytes the page's symbols take, without the stream's descriptions of its codes \
         (the heat map of the report). "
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
                writeln!(md, "| {n} | {} | {} | {:.0} | {:.2} |", of.len(), of.iter().filter(|s| s.escapes > 0).count(), b / 8.0, b / of.len() as f64).unwrap();
            }
        }
    }

    md.push_str("\n## By region\n\n| region | page bytes | stream bytes | bits per byte |\n|---|---:|---:|---:|\n");
    for g in &r.regions {
        let b = bits(g.start, g.end);
        let n = g.end - g.start;
        writeln!(md, "| {} | {n} | {:.0} | {:.2} |", g.label, b / 8.0, b / n.max(1) as f64).unwrap();
    }

    md.push_str("\n## By source file\n\n| file | role | stream bytes | lines |\n|---|---|---:|---:|\n");
    let mut by_file: Vec<(f64, usize)> = line_costs.iter().enumerate().map(|(n, c)| (c.iter().sum(), n)).collect();
    by_file.sort_by(|a, b| b.0.total_cmp(&a.0));
    for &(cost, n) in &by_file {
        writeln!(md, "| {} | {} | {cost:.0} | {} |", r.docs[n].label, r.docs[n].role, docs[n].lines.len()).unwrap();
    }
    let unlinked: f64 = (0..r.page.len()).filter(|&b| !linked[b]).map(|b| bits(b, b + 1)).sum::<f64>() / 8.0;
    writeln!(md, "\nPage bytes linked to no file (markup, whitespace, generated code): {unlinked:.0} B.").unwrap();

    all_lines.sort_by(|a, b| b.0.total_cmp(&a.0));
    writeln!(md, "\n## Costliest source lines (top {TOP})\n\n| file:line | bytes | text |\n|---|---:|---|").unwrap();
    for &(cost, n, line) in all_lines.iter().take(TOP) {
        writeln!(md, "| {}:{line} | {cost:.1} | `{}` |", r.docs[n].label, clip(line_text(n, line).trim(), 100)).unwrap();
    }

    let punct: f64 = groups.iter().filter(|g| g.kind == Kind::Punct).map(|g| g.bits).sum::<f64>() / 8.0;
    writeln!(md, "\n## Costliest names and literals (top {TOP})\n\nPunctuation is left out here (it is in names.tsv): {punct:.0} B in all.\n\n| text | original | uses | bytes | bits per use | {share} % | from |\n|---|---|---:|---:|---:|---:|---|").unwrap();
    for g in groups.iter().filter(|g| g.kind != Kind::Punct).take(TOP) {
        writeln!(
            md,
            "| `{}` | {} | {} | {:.1} | {:.1} | {:.0} | {} |",
            clip(g.text, 60),
            g.original,
            g.count,
            g.bits / 8.0,
            g.bits / g.count as f64,
            100.0 * g.literal as f64 / g.bytes.max(1) as f64,
            clip(&sources(g), 80)
        )
        .unwrap();
    }

    vec![("heat.md".into(), md), ("lines.tsv".into(), lines_tsv), ("names.tsv".into(), names_tsv)]
}

/// A TSV cell: tabs and line breaks escaped.
fn cell(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\t', "\\t").replace('\n', "\\n").replace('\r', "\\r")
}

/// A markdown table cell, at most `n` characters, on one line.
fn clip(s: &str, n: usize) -> String {
    let one: String = s.replace('\n', "⏎").replace('|', "\\|").replace('`', "'");
    if one.chars().count() <= n {
        one
    } else {
        one.chars().take(n).collect::<String>() + "…"
    }
}
