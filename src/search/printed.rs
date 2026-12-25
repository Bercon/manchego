//! The shaders as the search's cost prints them: each declaration's text is kept with holes for
//! the names (names::Holes), so a candidate prints only the declarations its move changed, and
//! its page is put together from the texts and its names. The texts are the ones split_program
//! prints (the tests compare them).

use crate::glsl::ast::{Id, Lang, Module, Node, Nodes, Section};
use crate::glsl::effects::walk;
use crate::glsl::print::{Printer, Text};
use crate::search::state::{Analysis, SearchState};
use std::collections::HashMap;
use std::sync::Arc;

/// In Layout::merge: a declaration that merges with none.
const ALONE: u32 = u32::MAX;

/// What a search never changes about the declarations. Each has a number, its place in the
/// start's order.
#[derive(Debug)]
pub struct Layout {
    /// per node: its number if it is a declaration
    number: Vec<u32>,
    ids: Vec<Id>,
    section: Vec<Option<Section>>,
    /// GLSL's variables: which of them print as one declaration when they are neighbours (the same
    /// number: the same qualifiers and type)
    merge: Vec<u32>,
    /// per chunk of the tree (ast::Nodes): the declarations with nodes in it. The search's moves
    /// change the order of a declaration's nodes, not which they are
    in_chunk: Vec<Vec<u32>>,
}

impl Layout {
    pub fn new(m: &Module) -> Layout {
        let ids = m.decls.clone();
        let mut in_chunk: Vec<Vec<u32>> = vec![Vec::new(); m.nodes.len().div_ceil(Nodes::CHUNK)];
        let mut number = vec![ALONE; m.nodes.len()];
        let mut kinds = HashMap::new();
        let mut merge = Vec::with_capacity(ids.len());
        for (k, &d) in ids.iter().enumerate() {
            number[d as usize] = k as u32;
            for n in walk(m, d) {
                let chunk = &mut in_chunk[Nodes::chunk_of(n)];
                if chunk.last() != Some(&(k as u32)) {
                    chunk.push(k as u32);
                }
            }
            merge.push(match m.node(d) {
                Node::VarDecl { kind, ty, .. } if m.lang == Lang::Glsl => {
                    let next = kinds.len() as u32;
                    *kinds.entry((*kind, m.type_key(*ty))).or_insert(next)
                }
                _ => ALONE,
            });
        }
        Layout { number, section: ids.iter().map(|&d| m.section(d)).collect(), ids, merge, in_chunk }
    }
}

/// A declaration's text.
#[derive(Debug)]
struct Decl {
    /// GLSL's variables: the qualifiers and type, left out after a variable it merges with
    head: Option<Text>,
    body: Text,
}

/// A state's shaders: every declaration's text, and the tree they are printed from.
#[derive(Clone, Debug)]
pub struct Printed {
    nodes: Nodes,
    cond_parens: bool,
    decls: Vec<Arc<Decl>>,
}

fn print(m: &Module, a: &Analysis, k: u32) -> Arc<Decl> {
    let d = a.layout.ids[k as usize];
    let hole_of = &a.holes.of;
    let (head, body) = match (m.lang, m.node(d)) {
        (Lang::Glsl, Node::VarDecl { .. }) => {
            let (mut head, mut p) = (Printer::with_holes(hole_of), Printer::with_holes(hole_of));
            head.decl_head(m, d);
            let mut head = head.out.into_text();
            // the type and the name are two words
            head.text.push(' ');
            p.declarator(m, d);
            p.out.push(";");
            (Some(head), p.out.into_text())
        }
        (Lang::Glsl, _) => {
            let mut p = Printer::with_holes(hole_of);
            p.decl(m, d);
            (None, p.out.into_text())
        }
        (Lang::Wgsl, _) => {
            let mut p = crate::wgsl::print::Printer::with_holes(hole_of);
            p.decl(m, d);
            (None, p.out.into_text())
        }
    };
    // (split_program's check)
    assert!(!body.text.contains('`') && !body.text.contains("${"), "shader code that can't go into a JS template literal as is");
    Arc::new(Decl { head, body })
}

fn fill(t: &Text, names: &[&str], out: &mut String) {
    let mut at = 0;
    for &(end, hole) in &t.holes {
        out.push_str(&t.text[at..end as usize]);
        out.push_str(names[hole as usize]);
        at = end as usize;
    }
    out.push_str(&t.text[at..]);
}

impl SearchState {
    /// Brings the texts (`printed`) up to the state's tree: those of the declarations with nodes
    /// in a chunk of the tree that was written to since.
    pub fn print_shaders(&mut self) {
        let (m, a) = (&self.module, &*self.a);
        let old = self.printed.take().filter(|p| p.cond_parens == m.cond_parens);
        self.printed = Some(match old {
            Some(p) if p.nodes.same(&m.nodes) => p,
            Some(mut p) => {
                let mut stale: Vec<u32> = m.nodes.changed_chunks(&p.nodes).flat_map(|c| a.layout.in_chunk[c].iter().copied()).collect();
                stale.sort_unstable();
                stale.dedup();
                let q = Arc::make_mut(&mut p);
                for k in stale {
                    q.decls[k as usize] = print(m, a, k);
                }
                q.nodes = m.nodes.clone();
                p
            }
            None => Arc::new(Printed {
                nodes: m.nodes.clone(),
                cond_parens: m.cond_parens,
                decls: (0..a.layout.ids.len() as u32).map(|k| print(m, a, k)).collect(),
            }),
        });
    }

    /// Adds the code of a part (its section's declarations in the state's order) to `out`, with
    /// `names` in the holes (hole_names), as split_program prints it. After print_shaders.
    pub fn push_code(&self, part: usize, names: &[&str], out: &mut String) {
        let (m, l) = (&self.module, &self.a.layout);
        let printed = self.printed.as_ref().expect("printed shaders");
        let section = Section(part as u8);
        if m.lang == Lang::Wgsl {
            crate::wgsl::print::directives(m, Some(section)).for_each(|d| out.push_str(d));
        }
        let mut before = ALONE;
        for &d in &m.decls {
            let k = l.number[d as usize] as usize;
            if l.section[k] != Some(section) {
                continue;
            }
            let decl = &printed.decls[k];
            if l.merge[k] != ALONE && l.merge[k] == before {
                // `float a;float b;` is `float a,b;`
                out.pop();
                out.push(',');
            } else if let Some(h) = &decl.head {
                fill(h, names, out);
            }
            fill(&decl.body, names, out);
            before = l.merge[k];
        }
    }
}
