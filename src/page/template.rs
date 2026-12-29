//! The release page as a template, for the size search: stripped and minified once, then filled in for
//! every candidate.

use super::{Aliases, JsNames, PageSources, build_page_with, rename_uniforms};
use crate::annotations::Piece;
use crate::glsl::parse::Result;

/// The room a page is given at first.
const PAGE_SIZE: usize = 16 << 10;

/// The release page stripped once with the markers in place of the shader code (and holes for
/// the script's variables); page() fills them in (the same bytes as build_page, much faster).
#[derive(Clone, Debug)]
pub struct PageTemplate {
    parts: Vec<String>, // text between the gaps
    gaps: Vec<Gap>,     // what goes into each gap
    /// the annotation groups, whose markers the parts hold
    annotations: crate::annotations::Annotations,
    /// the same page cut up for write(): the groups nested, the uniforms' names gaps too
    pieces: Vec<Piece<Gap>>,
}

#[derive(Clone, Copy, Debug)]
enum Gap {
    Code(usize),
    Name(usize),
    Uniform(usize),
}

/// A part of the page with gaps for the uniforms' names where rename_uniforms puts them.
fn uniform_gaps(part: &str, uniforms: &[(String, String)]) -> Vec<Piece<Gap>> {
    if uniforms.is_empty() || !part.contains(['`', '$']) {
        return vec![Piece::Text(part.to_string())];
    }
    // renamed to their numbers between marks the page doesn't have
    let mark = ('\u{e000}'..).find(|&c| !part.contains(c)).unwrap();
    let numbers: Vec<(String, String)> =
        uniforms.iter().enumerate().map(|(k, (old, _))| (old.clone(), format!("{mark}{k}{mark}"))).collect();
    let marked = rename_uniforms(part, &numbers);
    marked
        .split(mark)
        .enumerate()
        .map(|(k, t)| if k % 2 == 0 { Piece::Text(t.to_string()) } else { Piece::Slot(Gap::Uniform(t.parse().unwrap())) })
        .collect()
}

impl PageTemplate {
    /// names: holes for the script's variables (page() then needs their names)
    pub fn new(src: &PageSources, aliases: &Aliases, uniforms: &[(String, String)], names: bool) -> Result<PageTemplate> {
        let code: Vec<String> = src.markers.iter().map(|m| if src.js.contains(m.as_str()) { m.clone() } else { String::new() }).collect();
        // uniforms keep their original names here; page() renames them (in template literals)
        let originals: Vec<(String, String)> = uniforms.iter().map(|(o, _)| (o.clone(), o.clone())).collect();
        let how = if names { JsNames::Holes } else { JsNames::AsWritten };
        let (_, page) = build_page_with(src, &code, false, aliases, how, &originals, None)?;
        let mut found: Vec<(usize, usize, Gap)> = Vec::new();
        for (k, m) in src.markers.iter().enumerate() {
            let hits: Vec<usize> = page.match_indices(m.as_str()).map(|(i, _)| i).collect();
            if hits.is_empty() && !src.js.contains(m.as_str()) {
                continue; // a part the script leaves out
            }
            if hits.len() != 1 {
                return Err(format!("page template: {m} found {} times", hits.len()));
            }
            found.push((hits[0], m.len(), Gap::Code(k)));
        }
        if names {
            for (at, _) in page.match_indices("$MJ") {
                let len = page[at + 3..].find('$').ok_or("page template: unfinished name hole")? + 4;
                let k = page[at + 3..at + len - 1].parse().map_err(|_| "page template: bad name hole")?;
                found.push((at, len, Gap::Name(k)));
            }
        }
        found.sort_by_key(|f| f.0);
        let mut parts = Vec::new();
        let mut last = 0;
        for &(at, len, _) in &found {
            parts.push(page[last..at].to_string());
            last = at + len;
        }
        parts.push(page[last..].to_string());
        let gaps: Vec<Gap> = found.iter().map(|f| f.2).collect();
        let mut t = PageTemplate { parts, gaps, annotations: src.annotations.clone(), pieces: Vec::new() };
        // the markers must be where the groups need them (Oxc kept them in place); a name hole
        // as some name (a member may be a variable alone)
        let mut check = String::new();
        for (k, part) in t.parts.iter().enumerate() {
            check.push_str(part);
            if let Some(Gap::Name(_)) = t.gaps.get(k) {
                check.push('x');
            }
        }
        t.annotations.resolve(&check, &t.annotations.identity())?;
        let mut pieces = Vec::new();
        for (k, part) in t.parts.iter().enumerate() {
            pieces.extend(uniform_gaps(part, &originals));
            pieces.extend(t.gaps.get(k).map(|&g| Piece::Slot(g)));
        }
        t.pieces = t.annotations.nest(pieces)?;
        Ok(t)
    }

    /// The page page_with gives, for the search's cost: `code(k, out)` adds the k-th part's code to
    /// `out`, `uniform` and `name` are the names of the uniforms new() was given (in their order)
    /// and of the script's variables.
    pub fn write<'n>(
        &self,
        code: impl Fn(usize, &mut String),
        uniform: impl Fn(usize) -> &'n str,
        name: impl Fn(usize) -> &'n str,
        choices: &[Vec<usize>],
    ) -> String {
        let fill = |gap: &Gap, out: &mut String| match *gap {
            Gap::Code(k) => code(k, out),
            Gap::Name(k) => out.push_str(name(k)),
            Gap::Uniform(k) => out.push_str(uniform(k)),
        };
        let mut out = String::with_capacity(PAGE_SIZE);
        self.annotations.write(&self.pieces, choices, &fill, &mut out);
        out
    }

    /// names: the script's variables' names, if the template has holes for them
    pub fn page(&self, code: &[String], uniforms: &[(String, String)], names: &[String]) -> String {
        self.page_with(code, uniforms, names, &self.annotations.identity())
    }

    /// page() with the annotation groups as chosen
    pub fn page_with(&self, code: &[String], uniforms: &[(String, String)], names: &[String], choices: &[Vec<usize>]) -> String {
        let page = self.assemble(code, uniforms, names);
        self.annotations.resolve(&page, choices).expect("annotations")
    }

    fn assemble(&self, code: &[String], uniforms: &[(String, String)], names: &[String]) -> String {
        let mut out =
            String::with_capacity(self.parts.iter().map(|p| p.len()).sum::<usize>() + code.iter().map(|c| c.len()).sum::<usize>());
        for (k, part) in self.parts.iter().enumerate() {
            if uniforms.is_empty() || !part.contains(['`', '$']) {
                out.push_str(part);
            } else {
                out.push_str(&rename_uniforms(part, uniforms));
            }
            match self.gaps.get(k) {
                Some(Gap::Code(c)) => out.push_str(&code[*c]),
                Some(Gap::Name(n)) => out.push_str(&names[*n]),
                Some(Gap::Uniform(_)) | None => {}
            }
        }
        out
    }
}
