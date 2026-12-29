//! What each source line costs in the packed file: every token of the page counts on one source line,
//! the one it links to, or on none, so the lines and the rest add up to the heat map's total.
//!
//! A value put in for a token counts where the code uses it, not on its entry in parameters.yaml.

use super::{LayerData, Link, Packer, Report};
use serde_json::{Value, json};
use std::collections::HashMap;

/// What some bytes of the page cost.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Cost {
    pub bits: f64,
    /// of `bits`, those of the bytes the packer didn't have from before (known)
    pub new_bits: f64,
    /// how many bytes they are in the page
    pub bytes: usize,
}

impl Cost {
    pub fn add(&mut self, c: Cost) {
        self.bits += c.bits;
        self.new_bits += c.new_bits;
        self.bytes += c.bytes;
    }

    /// In packed bytes: all, the new and the known.
    pub fn split(&self) -> [f64; 3] {
        [self.bits / 8.0, self.new_bits / 8.0, (self.bits - self.new_bits) / 8.0]
    }
}

/// The page's cost, by where it comes from.
pub(super) struct LineCosts {
    /// per file, where each line starts
    starts: Vec<Vec<usize>>,
    /// per file, its lines
    pub docs: Vec<Vec<Cost>>,
    /// per region, its tokens that link to no file
    pub rest: Vec<Cost>,
}

impl LineCosts {
    /// None without a heat map.
    pub fn new(r: &Report) -> Option<LineCosts> {
        let heat = heat(r)?;
        let known = known(r);
        let starts: Vec<Vec<usize>> =
            r.docs.iter().map(|d| std::iter::once(0).chain(d.text.match_indices('\n').map(|(i, _)| i + 1)).collect()).collect();
        let docs = starts.iter().map(|s| vec![Cost::default(); s.len()]).collect();
        let mut costs = LineCosts { starts, docs, rest: vec![Cost::default(); r.regions.len()] };
        // (a token's first link is its own, those to the parameters come after)
        let mut links: HashMap<usize, &Link> = HashMap::new();
        for l in &r.links {
            links.entry(l.page.0).or_insert(l);
        }
        for t in &r.tokens {
            let mut cost = Cost { bytes: t.end - t.start, ..Cost::default() };
            for (&bits, known) in heat[t.start..t.end].iter().zip(&known[t.start..t.end]).filter(|(b, _)| b.is_finite()) {
                cost.bits += f64::from(bits);
                cost.new_bits += if *known { 0.0 } else { f64::from(bits) };
            }
            let of = match links.get(&t.start) {
                Some(l) => {
                    let line = costs.line_of(l.doc, l.at.0);
                    &mut costs.docs[l.doc][line - 1]
                }
                None => &mut costs.rest[t.region as usize],
            };
            of.add(cost);
        }
        Some(costs)
    }

    /// The number of the line (from 1) that byte `at` of a file is on.
    pub fn line_of(&self, doc: usize, at: usize) -> usize {
        self.starts[doc].partition_point(|&s| s <= at)
    }

    pub fn text<'a>(&self, r: &'a Report, doc: usize, line: usize) -> &'a str {
        let (text, starts) = (&r.docs[doc].text, &self.starts[doc]);
        let e = starts.get(line).map_or(text.len(), |&e| e - 1);
        text[starts[line - 1]..e].trim_end_matches('\r')
    }

    /// Every line of every file: (the file, its number, its cost).
    pub fn all(&self) -> impl Iterator<Item = (usize, usize, Cost)> {
        self.docs.iter().enumerate().flat_map(|(n, d)| d.iter().enumerate().map(move |(i, &c)| (n, i + 1, c)))
    }

    /// The lines that are in the page, costliest first.
    pub fn costliest(&self) -> Vec<(usize, usize, Cost)> {
        let mut lines: Vec<_> = self.all().filter(|l| l.2.bytes > 0).collect();
        lines.sort_by(|a, b| b.2.bits.total_cmp(&a.2.bits));
        lines
    }

    /// For the viewer: the packed page's size, [file, line, bits, new bits, page bytes, ...] costliest
    /// first, and [region, bits, new bits, page bytes, ...] of what links to no file.
    pub fn json(&self, r: &Report) -> Value {
        let round = |v: f64| json!((v * 100.0).round() / 100.0);
        let numbers = |c: Cost| [round(c.bits), round(c.new_bits), json!(c.bytes)];
        let lines: Vec<Value> =
            self.costliest().into_iter().flat_map(|(doc, line, c)| [json!(doc), json!(line)].into_iter().chain(numbers(c))).collect();
        let rest = self.rest.iter().enumerate().filter(|(_, c)| c.bytes > 0);
        let rest: Vec<Value> = rest.flat_map(|(n, &c)| std::iter::once(json!(n)).chain(numbers(c))).collect();
        json!({"packed": r.packed_bytes, "lines": lines, "rest": rest})
    }
}

/// The heat layer: the bits of each page byte.
pub(super) fn heat(r: &Report) -> Option<&[f32]> {
    r.layers.iter().find_map(|l| match (&l.id[..], &l.data) {
        ("heat", LayerData::Bytes { values, .. }) => Some(&values[..]),
        _ => None,
    })
}

/// Per page byte, whether the packer had it from before: Brotli's copies and dictionary words, PPMd's
/// right guesses.
pub(super) fn known(r: &Report) -> Vec<bool> {
    let ids: &[&str] = if r.packer == Packer::Ppmd { &["guessed"] } else { &["copies", "dict"] };
    let mut known = vec![false; r.page.len()];
    for l in r.layers.iter().filter(|l| ids.contains(&&l.id[..])) {
        if let LayerData::Spans { spans, .. } = &l.data {
            for s in spans {
                known[s.start.min(r.page.len())..s.end.min(r.page.len())].fill(true);
            }
        }
    }
    known
}

#[cfg(test)]
mod tests {
    use super::super::{Lang, Layer, Span};
    use super::*;

    /// Every byte counts once: on the line its token's own link leads to, not on the parameter it links
    /// to as well, or on its region.
    #[test]
    fn every_byte_counts_once() {
        let page = "<html>\n<script>a=1920;b=a</script>";
        let mut r = Report::new("t", page, &[]);
        let js = r.add_doc("a.js", "script", Lang::Js, "a = P_W;\r\nb =\n a");
        assert_eq!(js, "doc0");
        r.add_doc("p.yaml", "parameters", Lang::Yaml, "tokens:\n  P_W: 1920\n");
        r.packed_bytes = 40;
        let at = |s: &str| page.find(s).unwrap();
        let mut link = |s: usize, e: usize, doc: usize, a: usize, b: usize, exact: bool| {
            r.links.push(Link { page: (s, e), doc, at: (a, b), exact });
        };
        link(at("1920"), at("1920") + 4, 0, 4, 7, false);
        link(at("b="), at("b=") + 1, 0, 10, 11, true);
        link(at("a</"), at("a</") + 1, 0, 15, 16, true);
        link(at("1920"), at("1920") + 4, 1, 10, 19, true);
        assert!(LineCosts::new(&r).is_none());
        let layer = |id: &str, data| Layer { id: id.into(), title: id.into(), description: String::new(), visible: false, data };
        r.add_layer(layer("heat", LayerData::Bytes { unit: "bits".into(), values: vec![2.0; page.len()], diverging: false }));
        let copy = Span { start: at("20;"), end: at("20;") + 2, label: String::new() };
        r.add_layer(layer("copies", LayerData::Spans { color: "#000000".into(), spans: vec![copy] }));

        let costs = LineCosts::new(&r).unwrap();
        let lines: Vec<_> = costs.costliest().iter().map(|&(d, n, c)| (d, n, c.bits, c.new_bits, c.bytes)).collect();
        assert_eq!(lines, [(0, 1, 8.0, 4.0, 4), (0, 2, 2.0, 2.0, 1), (0, 3, 2.0, 2.0, 1)]);
        assert_eq!([costs.text(&r, 0, 1), costs.text(&r, 0, 2), costs.text(&r, 0, 3)], ["a = P_W;", "b =", " a"]);
        assert_eq!(costs.rest.iter().map(|c| c.bytes).sum::<usize>(), page.len() - 6);
        assert_eq!(costs.rest.iter().map(|c| c.bits).sum::<f64>(), 2.0 * (page.len() - 6) as f64);
        let v = costs.json(&r);
        assert_eq!(v["packed"], 40);
        assert_eq!(v["lines"].as_array().unwrap()[..5], [json!(0), json!(1), json!(8.0), json!(4.0), json!(4)]);
    }
}
