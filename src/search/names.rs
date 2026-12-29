//! The names a state's rankings give out (SearchState::assign_names). The search asks for them for
//! every candidate, so the work is on numbers: a name is its place among the short names, what a
//! scope has taken a set of bits. What doesn't change in a search is prepared once: the symbols'
//! holes (Holes, in the Analysis) and the names the author fixed (Fixed, made again when a move
//! releases one).

use crate::glsl::ast::{Id, Lang, Module, Node, Section};
use crate::glsl::print::NO_HOLE;
use crate::glsl::program::{entry_number, entry_numbers, is_wgsl_entry, names_for};
use crate::glsl::resolve::Symbol;
use crate::search::edits::{any_name, set_any_name};
use crate::search::state::SearchState;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::{Arc, OnceLock};

/// In place of a short name: the name as written in the source.
pub const AS_WRITTEN: u32 = u32::MAX;

/// The places of the one-letter names among the short names (they come first, or with
/// lower_first among the first few hundred).
pub fn single_names(names: &[String]) -> Vec<usize> {
    names.iter().take(2048).enumerate().filter(|(_, s)| s.len() == 1).map(|(k, _)| k).collect()
}

/// The names of a program as holes in its print: the module symbols, then the locals, the field
/// groups and the entry points' names (GLSL: one, `main`; WGSL: glsl::program::entry_numbers).
#[derive(Debug)]
pub struct Holes {
    /// per node: the hole its name goes in (NO_HOLE: none)
    pub of: Vec<u32>,
    /// per hole: its name as written (but the entry points')
    pub written: Vec<String>,
    /// the first local's hole, the first field group's, the entry points' first
    locals: usize,
    fields: usize,
    pub entry: usize,
    /// how many names the entry points have
    entries: usize,
    /// the names given out (names_for)
    short: &'static [String],
    /// the places of the one-letter names among them (single_names), and per name up to the last
    /// of these which one it is (NO_HOLE: not one letter)
    pub singles: Vec<usize>,
    single_rank: Vec<u32>,
    /// the programs, and per module symbol those that have it
    programs: usize,
    in_programs: Vec<Range<usize>>,
    /// how many different function signatures there are (Analysis::signature)
    signatures: usize,
    /// per name of one or two letters its place among the short ones, once asked for
    places: OnceLock<HashMap<&'static str, u32>>,
}

impl Holes {
    pub fn new(m: &Module, module_syms: &[Symbol], locals: &[Symbol], field_groups: &[Vec<Id>], signature: &[Option<usize>]) -> Holes {
        let short = names_for(m);
        let singles = single_names(short);
        let mut single_rank = vec![NO_HOLE; singles.last().map_or(0, |&n| n + 1)];
        for (k, &n) in singles.iter().enumerate() {
            single_rank[n] = k as u32;
        }
        let section: Vec<Option<Section>> = module_syms.iter().map(|s| m.section(s.decl())).collect();
        let programs = section.iter().flatten().map(|s| s.0 as usize).max().unwrap_or(1).max(1);
        let in_programs = section
            .iter()
            .map(|s| match s {
                Some(s) if !s.is_common() => s.program()..s.program() + 1,
                _ => 0..programs,
            })
            .collect();
        // a node of two groups gets the later one's name, as the names are written (write_names)
        let mut of = vec![NO_HOLE; m.nodes.len()];
        let (first_local, first_field) = (module_syms.len(), module_syms.len() + locals.len());
        let entry = first_field + field_groups.len();
        let groups = (first_local..).zip(locals.iter().map(|s| &s.nodes));
        let groups = groups.chain((0..).zip(module_syms.iter().map(|s| &s.nodes))).chain((first_field..).zip(field_groups));
        for (hole, nodes) in groups {
            for &n in nodes {
                of[n as usize] = hole as u32;
            }
        }
        for &d in &m.decls {
            if is_entry_point(m, d) {
                of[d as usize] = (entry + entry_number(m, m.name(d).unwrap())) as u32;
            }
        }
        let mut written: Vec<String> = module_syms.iter().chain(locals).map(|s| s.name.clone()).collect();
        written.extend(field_groups.iter().map(|g| g.first().map_or(String::new(), |&n| any_name(m, n).to_string())));
        Holes {
            of,
            written,
            locals: first_local,
            fields: first_field,
            entry,
            entries: entry_numbers(m).into_iter().max().map_or(1, |n| n + 1),
            short,
            singles,
            single_rank,
            programs,
            in_programs,
            signatures: signature.iter().flatten().max().map_or(0, |&s| s + 1),
            places: OnceLock::new(),
        }
    }

    /// The hole of a field group.
    pub fn field(&self, group: usize) -> usize {
        self.fields + group
    }

    /// The hole of a local.
    pub fn local(&self, sym: usize) -> usize {
        self.locals + sym
    }

    /// The name at a place among the short ones.
    pub fn short_name(&self, n: u32) -> &'static str {
        &self.short[n as usize]
    }

    /// The place of a name of one or two letters.
    pub fn place_of(&self, name: &str) -> Option<u32> {
        let places = || self.short.iter().enumerate().take_while(|(_, n)| n.len() <= 2).map(|(k, n)| (n.as_str(), k as u32)).collect();
        self.places.get_or_init(places).get(name).copied()
    }

    /// Per module symbol the programs that have it.
    pub fn in_programs(&self) -> &[Range<usize>] {
        &self.in_programs
    }

    fn single_rank(&self, n: usize) -> Option<usize> {
        self.single_rank.get(n).filter(|&&k| k != NO_HOLE).map(|&k| k as usize)
    }
}

/// Whether a function prints with one of the entry points' names (split_program): GLSL's main_<part>,
/// WGSL's stage functions.
fn is_entry_point(m: &Module, d: Id) -> bool {
    match (m.lang, m.node(d)) {
        (Lang::Wgsl, _) => is_wgsl_entry(m, d),
        (_, Node::Function { name, section: Some(s), .. }) if s.0 >= 2 => {
            name.strip_prefix("main_").is_some_and(|n| m.info.parts.get(s.0 as usize).is_some_and(|p| p == n))
        }
        _ => false,
    }
}

/// The names the author fixed (source.names, keep_short_names, `/*@keep*/`), per hole.
#[derive(Debug)]
pub struct Fixed {
    // what it is made from
    pinned: Arc<HashMap<String, String>>,
    kept_names: Arc<HashSet<String>>,
    released: Arc<HashSet<String>>,
    keep_short: bool,
    /// the short name a hole keeps, as the page prints it (AS_WRITTEN: none)
    at: Vec<u32>,
    /// never renamed
    keep: Vec<bool>,
    /// the short names the locals keep, each once
    locals: Vec<u32>,
    /// more than any place in `at`
    end: usize,
}

impl Fixed {
    pub fn new(s: &SearchState) -> Fixed {
        let h = &s.a.holes;
        let place = |name: &String| -> u32 {
            let k = match s.pinned.get(name) {
                Some(to) => h.short.iter().position(|x| x == to),
                None if s.keep_short && name.len() == 1 && !s.released_names.contains(name) => {
                    h.singles.iter().copied().find(|&k| h.short[k] == *name)
                }
                None => None,
            };
            k.map_or(AS_WRITTEN, |k| k as u32)
        };
        let at: Vec<u32> = h.written.iter().map(place).collect();
        let mut locals: Vec<u32> = at[h.locals..h.fields].iter().copied().filter(|&k| k != AS_WRITTEN).collect();
        locals.sort_unstable();
        locals.dedup();
        Fixed {
            pinned: s.pinned.clone(),
            kept_names: s.kept_names.clone(),
            released: s.released_names.clone(),
            keep_short: s.keep_short,
            keep: h.written.iter().map(|n| s.kept_names.contains(n)).collect(),
            locals,
            end: at.iter().filter(|&&k| k != AS_WRITTEN).max().map_or(0, |&k| k as usize + 1),
            at,
        }
    }

    /// Whether it is still what `s` fixes (the sets are shared until a move changes one).
    fn is_for(&self, s: &SearchState) -> bool {
        Arc::ptr_eq(&self.pinned, &s.pinned)
            && Arc::ptr_eq(&self.kept_names, &s.kept_names)
            && Arc::ptr_eq(&self.released, &s.released_names)
            && self.keep_short == s.keep_short
    }

    /// Whether the hole keeps the name it has, `n`.
    pub fn keeps(&self, hole: usize, n: u32) -> bool {
        self.keep[hole] || self.at[hole] == n
    }
}

/// Sets of small numbers, all below 64 * words.
struct Sets {
    words: usize,
    bits: Vec<u64>,
}

impl Sets {
    fn new(sets: usize, words: usize) -> Sets {
        Sets { words, bits: vec![0; sets * words] }
    }
    fn add(&mut self, set: usize, x: usize) {
        self.bits[set * self.words + x / 64] |= 1 << (x % 64);
    }
    fn has(&self, set: usize, x: usize) -> bool {
        self.word(set, x / 64) >> (x % 64) & 1 == 1
    }
    /// The w-th 64 numbers of a set.
    fn word(&self, set: usize, w: usize) -> u64 {
        self.bits[set * self.words + w]
    }
}

/// The smallest number in no set, `taken(w)` being the w-th 64 numbers of all of them.
fn first_free(taken: impl Fn(usize) -> u64) -> usize {
    let (w, t) = (0..).map(|w| (w, taken(w))).find(|&(_, t)| t != !0).unwrap();
    w * 64 + t.trailing_ones() as usize
}

impl SearchState {
    /// The names of the state's rankings, as `names`: the module symbols in rank order each take
    /// the first name their programs don't use, then the local groups the first one free in all
    /// their functions, then the fields. The tree keeps the names it has (write_names). Names given
    /// one by one (given.rs) stay.
    pub fn assign_names(&mut self) {
        if !self.rename || self.given {
            return;
        }
        let fixed = self.fixed_names();
        self.names = self.assigned(&fixed);
    }

    /// The fixed names as they are now.
    pub(crate) fn fixed_names(&mut self) -> Arc<Fixed> {
        let fixed = self.fixed.take().filter(|f| f.is_for(self)).unwrap_or_else(|| Arc::new(Fixed::new(self)));
        self.fixed = Some(fixed.clone());
        fixed
    }

    fn assigned(&self, fixed: &Fixed) -> Vec<u32> {
        let a = &*self.a;
        let h = &a.holes;
        // the letter permutation (opt.letter_moves): the search's ranks and the fixed names work on
        // the names as listed (virtual), printed through it (physical)
        let letters = &self.letters;
        let phys = |n: usize| match h.single_rank(n) {
            Some(k) if k < letters.len() => h.singles[letters[k] as usize],
            _ => n,
        };
        let virt = |p: usize| match h.single_rank(p) {
            Some(k) if !letters.is_empty() => letters.iter().position(|&l| l as usize == k).map_or(p, |j| h.singles[j]),
            _ => p,
        };
        let fixed_at = |hole: usize| Some(fixed.at[hole]).filter(|&p| p != AS_WRITTEN).map(|p| virt(p as usize));
        let fixing = fixed.end > 0;
        // the first free name is at most the number of names given out so far
        let most = (h.fields + 1).max(fixed.end).max(if fixing { h.single_rank.len() } else { 0 });
        let words = most / 64 + 1;
        let mut names = vec![AS_WRITTEN; h.entry];

        // per program: the names of all but functions; of functions; of the functions of each
        // signature (GLSL overloads by it)
        let programs = h.programs;
        let mut used = Sets::new(programs * (2 + h.signatures), words);
        let set_of = |p: usize, sig: Option<usize>| p + programs * sig.map_or(0, |s| 2 + s);
        let functions = |p: usize| p + programs;
        let ranked = || a.script_syms.iter().chain(&self.module_rank).copied();
        // the author's names first
        if fixing {
            for sym in ranked() {
                let Some(n) = fixed_at(sym) else { continue };
                if h.in_programs[sym].clone().all(|p| !used.has(p, n)) {
                    h.in_programs[sym].clone().for_each(|p| used.add(p, n));
                    names[sym] = n as u32;
                }
            }
        }
        // the longer module names avoid the letters the fixed locals keep
        let mut reserved = Sets::new(1, words);
        fixed.locals.iter().for_each(|&p| reserved.add(0, virt(p as usize)));
        for sym in ranked() {
            if names[sym] != AS_WRITTEN || fixed.keep[sym] {
                continue;
            }
            let sig = a.signature[sym].filter(|_| a.overload);
            let n = first_free(|w| {
                h.in_programs[sym].clone().fold(reserved.word(0, w), |t, p| {
                    t | used.word(p, w) | used.word(if sig.is_some() { set_of(p, sig) } else { functions(p) }, w)
                })
            });
            for p in h.in_programs[sym].clone() {
                used.add(set_of(p, sig), n);
                if sig.is_some() {
                    used.add(functions(p), n);
                }
            }
            names[sym] = n as u32;
        }

        // per function: the short names its module references and its named locals hold
        let mut taken = Sets::new(a.func_refs.len(), words);
        for (f, refs) in a.func_refs.iter().enumerate() {
            // (a kept name holds no short name)
            for &s in refs.iter().filter(|&&s| names[s] != AS_WRITTEN) {
                taken.add(f, names[s] as usize);
            }
        }
        // the groups whose locals are all written with one fixed name, and free, keep it
        let mut kept: Vec<Option<usize>> = Vec::new();
        if fixing {
            // only the module names a function uses stand in the way: locals written with the same
            // name in one function (sibling loops' `i`) were valid as written
            let refs_only = Sets { words, bits: taken.bits.clone() };
            // per function: the names kept by its locals, and by locals written how
            let mut fixed_by: Vec<(usize, usize, &str)> = Vec::new();
            let mut fixed_in = Sets::new(a.func_refs.len(), words);
            for group in &*self.local_groups {
                let Some(&(_, first)) = group.first() else {
                    kept.push(None);
                    continue;
                };
                let source = a.locals[first].name.as_str();
                let keeps = fixed_at(h.locals + first).filter(|&n| {
                    group.iter().all(|&(f, sym)| {
                        !refs_only.has(f, n)
                            && a.locals[sym].name == source
                            && (!fixed_in.has(f, n) || fixed_by.iter().rev().find(|b| b.0 == f && b.1 == n).is_none_or(|b| b.2 == source))
                    })
                });
                if let Some(n) = keeps {
                    for &(f, _) in group {
                        fixed_by.push((f, n, source));
                        fixed_in.add(f, n);
                        taken.add(f, n);
                    }
                }
                kept.push(keeps);
            }
        }
        // a local that isn't printed (search::inlines) leaves its name to the others
        let gone: Vec<usize> = if a.links.is_empty() {
            Vec::new()
        } else {
            a.link_locals.iter().copied().filter(|&s| self.module.gone(a.locals[s].decl())).collect()
        };
        for (k, group) in self.local_groups.iter().enumerate() {
            if fixed.keep[h.locals + group[0].1] {
                continue;
            }
            let there = || group.iter().filter(|m| !gone.contains(&m.1));
            if there().next().is_none() {
                continue;
            }
            let n = kept.get(k).copied().flatten().unwrap_or_else(|| first_free(|w| there().fold(0, |t, &(f, _)| t | taken.word(f, w))));
            for &(f, sym) in there() {
                taken.add(f, n);
                names[h.locals + sym] = n as u32;
            }
        }
        if !gone.is_empty() {
            for &(f, sym) in self.local_groups.iter().flatten().filter(|m| gone.contains(&m.1) && !fixed.keep[h.locals + m.1]) {
                let n = first_free(|w| taken.word(f, w));
                taken.add(f, n);
                names[h.locals + sym] = n as u32;
            }
        }
        for n in names.iter_mut().filter(|n| **n != AS_WRITTEN) {
            *n = phys(*n as usize) as u32;
        }

        // the fields: the fixed ones keep their names, the others go around them
        let mut kept_short: Vec<usize> = Vec::new();
        for (g, name) in names.iter_mut().enumerate().skip(h.fields) {
            if let Some(n) = fixed_at(g) {
                *name = phys(n) as u32;
                kept_short.push(phys(n));
            }
        }
        let mut free = (0..).map(phys).filter(|&n| !a.kept_fields.contains(&h.short[n]) && !kept_short.contains(&n));
        for &g in &self.fields {
            if fixed.at[h.fields + g] == AS_WRITTEN && !fixed.keep[h.fields + g] {
                names[h.fields + g] = free.next().unwrap() as u32;
            }
        }
        names
    }

    /// The name in a hole (not the entry points').
    pub fn name_in(&self, hole: usize) -> &str {
        match self.names[hole] {
            AS_WRITTEN => &self.a.holes.written[hole],
            n => &self.a.holes.short[n as usize],
        }
    }

    /// Every hole's name, the entry points' last: `main`, in WGSL the first short names no
    /// module-scope declaration has.
    pub fn hole_names(&self) -> Vec<&str> {
        let h = &self.a.holes;
        let mut names: Vec<&str> = Vec::with_capacity(h.entry + h.entries);
        names.extend((0..h.entry).map(|k| self.name_in(k)));
        match self.module.lang {
            Lang::Glsl => names.push("main"),
            Lang::Wgsl => {
                let given = &self.names[..h.locals];
                let written = given.iter().zip(&h.written).filter(|(n, _)| **n == AS_WRITTEN);
                let free = |k: &usize| !given.contains(&(*k as u32)) && written.clone().all(|(_, w)| *w != h.short[*k]);
                names.extend((0..h.short.len()).filter(free).take(h.entries).map(|k| h.short[k].as_str()));
            }
        }
        names
    }

    /// The names of the state's rankings, in the tree too.
    pub fn apply_names(&mut self) {
        self.assign_names();
        self.write_names();
    }

    /// The assigned names written into the tree, which the search leaves alone: for printing it.
    pub fn write_names(&mut self) {
        let a = self.a.clone();
        let h = &a.holes;
        let nodes = a.locals.iter().map(|s| &s.nodes).enumerate().map(|(k, n)| (h.locals + k, n));
        let nodes = nodes
            .chain(a.module_syms.iter().map(|s| &s.nodes).enumerate())
            .chain(a.field_groups.iter().enumerate().map(|(k, n)| (h.fields + k, n)));
        for (hole, nodes) in nodes {
            if self.names[hole] != AS_WRITTEN {
                let name = &h.short[self.names[hole] as usize];
                for &n in nodes {
                    set_any_name(&mut self.module, n, name);
                }
            }
        }
    }
}
