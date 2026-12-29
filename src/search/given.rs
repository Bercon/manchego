//! Names given one by one. The rankings (names.rs) give each symbol the first name free for it, so a
//! function's locals always take the first letters its module names leave, and two locals of a function
//! never have one name. The search at the final coding starts from the names the rankings give and from
//! then on changes them themselves (SearchState::names): a symbol may have any name that none of the
//! symbols it conflicts with has.
//!
//! Two symbols conflict when a use of one could then mean the other. A module name conflicts with the
//! others of its programs (functions of other parameters aside) and with the locals in whose scope it
//! is used, two locals with one another in one scope, or in nested ones if the outer is used in the
//! inner. So the loops of a function can all count in `i`. (WGSL's `var k=f(k);` may hide what it reads:
//! its scope starts after it.)
//!
//! A symbol takes a name another one in its way has by a chain (Kempe's, of graph colouring): that one
//! takes the symbol's old name, those in the way of this take the new one, and so on. A chain is always
//! valid and its own inverse, and any valid names can be reached by chains. A local that isn't declared,
//! as its value is written out (inlines.rs), stands in no chain's way: it takes a third name.

use crate::glsl::ast::{Id, Lang, Module, Node, children, is_stmt_choice};
use crate::glsl::effects::walk;
use crate::glsl::resolve::Resolver;
use crate::rng::Rng;
use crate::search::names::{AS_WRITTEN, Fixed, Holes};
use crate::search::state::{MoveKind, SearchState};
use std::collections::HashMap;

/// The scopes of a function: each one's outer scope, and per node the scope it is in.
struct Scopes<'m> {
    m: &'m Module,
    outer: Vec<usize>,
    /// a statement alternative's option: the alternative. It prints without braces, so its names are the
    /// scope's around it
    option: Vec<Option<Id>>,
    at: HashMap<Id, usize>,
}

impl<'m> Scopes<'m> {
    /// The first scope is the parameters' and the body's.
    fn new(m: &'m Module, function: Id) -> Scopes<'m> {
        let mut s = Scopes { m, outer: vec![usize::MAX], option: vec![None], at: HashMap::new() };
        s.at.insert(function, 0);
        for c in children(m.node(function)) {
            s.open(c, 0);
        }
        s
    }

    /// A new scope in another.
    fn inner(&mut self, outer: usize, option: Option<Id>) -> usize {
        self.outer.push(outer);
        self.option.push(option);
        self.outer.len() - 1
    }

    fn visit(&mut self, n: Id, scope: usize) {
        let m = self.m;
        self.at.insert(n, scope);
        match m.node(n) {
            _ if is_stmt_choice(m, n) => {
                for o in children(m.node(n)) {
                    let inner = self.inner(scope, Some(n));
                    self.open(o, inner);
                }
            }
            Node::Block { .. } => {
                let inner = self.inner(scope, None);
                self.open(n, inner);
            }
            // a loop's own names and its body's in one: GLSL ES 3.00 has them so
            Node::For { .. } | Node::Loop { .. } => {
                let inner = self.inner(scope, None);
                children(m.node(n)).into_iter().for_each(|c| self.open(c, inner));
            }
            _ => children(m.node(n)).into_iter().for_each(|c| self.visit(c, scope)),
        }
    }

    /// A block whose statements are in `scope`, or another node.
    fn open(&mut self, n: Id, scope: usize) {
        match self.m.node(n) {
            Node::Block { stmts, .. } => {
                self.at.insert(n, scope);
                stmts.iter().for_each(|&s| self.visit(s, scope));
            }
            _ => self.visit(n, scope),
        }
    }

    /// A scope and those around it.
    fn around(&self, scope: usize) -> impl Iterator<Item = usize> {
        std::iter::successors(Some(scope), |&s| Some(self.outer[s]).filter(|&o| o != usize::MAX))
    }

    /// The scope a declaration's name is in.
    fn of(&self, decl: Id) -> usize {
        self.around(self.at[&decl]).find(|&s| self.option[s].is_none()).unwrap()
    }

    /// Whether some of the nodes are where the name of the declaration would hide theirs: in its scope,
    /// or in one inside it.
    fn hides(&self, decl: Id, nodes: &[Id]) -> bool {
        let scope = self.of(decl);
        let own = if self.m.lang == Lang::Wgsl { walk(self.m, decl) } else { Vec::new() };
        nodes
            .iter()
            .filter(|n| !own[1.min(own.len())..].contains(n))
            .filter_map(|n| self.at.get(n))
            .any(|&at| self.around(at).any(|s| s == scope))
    }

    /// Whether two declarations are in two options of one alternative, which the page never has both of.
    fn apart(&self, x: Id, y: Id) -> bool {
        self.around(self.at[&x])
            .any(|s| self.option[s].is_some() && self.around(self.at[&y]).any(|t| t != s && self.option[t] == self.option[s]))
    }
}

/// Per hole of the shaders those that may not have its name. `functions`: as in the resolver's list of them
/// the node, the module symbols that its locals keep off, and whether they do so in all of it.
pub fn conflicts(
    m: &Module,
    r: &Resolver,
    h: &Holes,
    functions: &[(Id, &[usize], bool)],
    signature: &[Option<usize>],
    fields: &[Vec<Id>],
) -> Vec<Vec<u32>> {
    let mut near: Vec<Vec<u32>> = vec![Vec::new(); h.entry];
    let mut add = |x: usize, y: usize| {
        near[x].push(y as u32);
        near[y].push(x as u32);
    };
    let programs = h.in_programs();
    for x in 0..r.module_syms.len() {
        for y in 0..x {
            let (p, q) = (&programs[x], &programs[y]);
            let overloads = signature[x].is_some() && signature[y].is_some() && signature[x] != signature[y] && m.lang == Lang::Glsl;
            if p.start < q.end && q.start < p.end && !overloads {
                add(x, y);
            }
        }
    }
    for (f, (locals, _)) in r.functions.iter().enumerate() {
        let (node, refs, all) = functions[f];
        let scopes = Scopes::new(m, node);
        for (k, &x) in locals.iter().enumerate() {
            for &y in &locals[..k] {
                // (all of one's uses are in the other's scope if it is the inner one, none if they are apart)
                let (p, q) = (&r.locals[x], &r.locals[y]);
                if scopes.hides(q.decl(), &p.nodes) && scopes.hides(p.decl(), &q.nodes) && !scopes.apart(p.decl(), q.decl()) {
                    add(h.local(x), h.local(y));
                }
            }
            for &s in refs {
                if all || scopes.hides(r.locals[x].decl(), &r.module_syms[s].nodes) {
                    add(h.local(x), s);
                }
            }
        }
    }
    // the fields of one struct or uniform block
    let group_of: HashMap<Id, usize> = fields.iter().enumerate().flat_map(|(g, nodes)| nodes.iter().map(move |&n| (n, g))).collect();
    let mut pairs = std::collections::BTreeSet::new();
    for &d in &m.decls {
        if let Some(members) = m.fields(d) {
            let groups: Vec<usize> = members.iter().filter_map(|n| group_of.get(n).copied()).collect();
            pairs.extend(groups.iter().flat_map(|&x| groups.iter().filter(move |&&y| y < x).map(move |&y| (x, y))));
        }
    }
    pairs.into_iter().for_each(|(x, y)| add(h.field(x), h.field(y)));
    near
}

impl SearchState {
    /// The names as the rankings give them now, each its symbol's own from here on.
    pub fn give_names(&mut self) {
        if self.rename && !self.given {
            self.assign_names();
            self.given = true;
        }
    }

    /// The holes of the names a kind of moves changes.
    fn holes_of(&self, kind: MoveKind) -> std::ops::Range<usize> {
        let h = &self.a.holes;
        match kind {
            MoveKind::ModuleNames => 0..h.local(0),
            MoveKind::LocalNames => h.local(0)..h.field(0),
            MoveKind::Fields => h.field(0)..h.entry,
            _ => 0..h.entry,
        }
    }

    /// The kind of the moves that change a hole's name.
    pub(crate) fn kind_of(&self, hole: usize) -> MoveKind {
        let h = &self.a.holes;
        if hole < h.local(0) {
            MoveKind::ModuleNames
        } else if hole < h.field(0) {
            MoveKind::LocalNames
        } else {
            MoveKind::Fields
        }
    }

    /// The share of the names, the script's too, that the search can change.
    pub(crate) fn free_names(&mut self) -> f64 {
        let fixed = self.fixed_names();
        let holes = (0..self.names.len()).filter(|&hole| self.shader_on(self.kind_of(hole)) && !self.holds(&fixed, hole)).count();
        let vars = if self.js_on(MoveKind::JsNames) { (0..self.js_names.len()).filter(|&v| !self.js_fixed(v)).count() } else { 0 };
        let free = holes + vars;
        free as f64 / (self.names.len() + self.js_names.len()).max(1) as f64
    }

    /// Whether the author fixed the name the hole has.
    fn holds(&self, fixed: &Fixed, hole: usize) -> bool {
        self.names[hole] == AS_WRITTEN || fixed.keeps(hole, self.names[hole])
    }

    /// Whether the hole may have the name at all: the script's `$name`s have one letter, a field
    /// none of the names that look like swizzles.
    fn may_have(&self, hole: usize, name: u32) -> bool {
        let (h, a) = (&self.a.holes, &self.a);
        if hole >= h.field(0) {
            return !a.kept_fields.contains(h.short_name(name));
        }
        !a.script_syms.contains(&hole) || h.short_name(name).len() == 1
    }

    /// Whether the hole is a local's that isn't declared now (inlines.rs): its name is free to take.
    fn is_gone(&self, hole: usize) -> bool {
        let (h, a) = (&self.a.holes, &self.a);
        !a.links.is_empty() && (h.local(0)..h.field(0)).contains(&hole) && self.module.gone(a.locals[hole - h.local(0)].decl())
    }

    /// The holes that trade the names `to` and the hole's own so that it gets `to`, and those of locals
    /// not declared that have to take a third one; None where a name among them is fixed or can't be the
    /// other, or a hole is `not` to be among them.
    fn chain(&self, fixed: &Fixed, hole: usize, to: u32, not: impl Fn(usize) -> bool) -> Option<(Vec<u32>, Vec<u32>)> {
        let from = self.names[hole];
        if from == to {
            return None;
        }
        let (mut chain, mut away) = (vec![hole as u32], Vec::new());
        let mut k = 0;
        while let Some(&x) = chain.get(k) {
            let other = if self.names[x as usize] == from { to } else { from };
            if not(x as usize) || self.holds(fixed, x as usize) || !self.may_have(x as usize, other) {
                return None;
            }
            for &y in &self.a.conflicts[x as usize] {
                if self.names[y as usize] == other && !chain.contains(&y) && !away.contains(&y) {
                    if self.is_gone(y as usize) && !self.holds(fixed, y as usize) { away.push(y) } else { chain.push(y) }
                }
            }
            k += 1;
        }
        Some((chain, away))
    }

    /// Gives the hole the name (its place among the short ones) by a chain; false, and nothing
    /// changed, where it can't have it.
    pub fn give(&mut self, hole: usize, to: u32) -> bool {
        let fixed = self.fixed_names();
        let Some((chain, away)) = self.chain(&fixed, hole, to, |_| false) else { return false };
        let from = self.names[hole];
        for &x in &chain {
            let n = &mut self.names[x as usize];
            *n = if *n == from { to } else { from };
        }
        for y in away {
            self.names[y as usize] = self.spare_name(y as usize);
        }
        true
    }

    /// The name most used of those none in the hole's way has.
    fn spare_name(&self, hole: usize) -> u32 {
        let free = |n: u32| !self.a.conflicts[hole].iter().any(|&y| self.names[y as usize] == n);
        let mut names: Vec<u32> = self.names.iter().copied().filter(|&n| n != AS_WRITTEN && self.may_have(hole, n) && free(n)).collect();
        names.sort_unstable();
        let most = names.chunk_by(|a, b| a == b).max_by_key(|c| (c.len(), std::cmp::Reverse(c[0]))).map(|c| c[0]);
        most.unwrap_or_else(|| (0..).find(|&n| self.may_have(hole, n) && free(n)).unwrap())
    }

    /// Every other name for every hole of the kinds, each chain once: the names in use, and one letter
    /// no hole has.
    pub fn given_moves(&self, kind: MoveKind) -> Vec<(usize, u32)> {
        let fixed = Fixed::new(self);
        let singles = &self.a.holes.singles;
        let mut names: Vec<u32> =
            self.names.iter().copied().filter(|&n| n != AS_WRITTEN).chain(singles.iter().map(|&n| n as u32)).collect();
        names.sort_unstable();
        names.dedup();
        let mut out = Vec::new();
        let holes = self.holes_of(kind);
        // per name the last hole that has one in its way with it
        let mut near = vec![usize::MAX; names.last().map_or(0, |&n| n as usize + 1)];
        for hole in holes.clone().filter(|&hole| !self.is_gone(hole) && !self.holds(&fixed, hole)) {
            for &y in &self.a.conflicts[hole] {
                if let Some(near) = near.get_mut(self.names[y as usize] as usize) {
                    *near = hole;
                }
            }
            for &n in names.iter().filter(|&&n| n != self.names[hole]) {
                // most often it is a chain of one; the others are found from their first hole
                let alone = near[n as usize] != hole;
                let may =
                    if alone { self.may_have(hole, n) } else { self.chain(&fixed, hole, n, |x| x < hole && holes.contains(&x)).is_some() };
                if may {
                    out.push((hole, n));
                }
            }
        }
        out
    }

    /// A random move of the names of a kind: a hole gets the name of another one of its kind (half the
    /// time, a local one of its function's), of any symbol, or any letter.
    pub(crate) fn give_one(&mut self, kind: MoveKind, rand: &mut Rng) {
        let holes = self.holes_of(kind);
        if holes.is_empty() {
            return;
        }
        let hole = holes.start + rand.below(holes.len());
        let to = match rand.below(4) {
            0 | 1 => {
                let near: Vec<u32> = self.a.conflicts[hole].iter().copied().filter(|&x| holes.contains(&(x as usize))).collect();
                if near.is_empty() {
                    self.names[holes.start + rand.below(holes.len())]
                } else {
                    self.names[near[rand.below(near.len())] as usize]
                }
            }
            2 => self.names[rand.below(self.names.len())],
            _ => self.a.holes.singles[rand.below(self.a.holes.singles.len())] as u32,
        };
        if to != AS_WRITTEN {
            self.give(hole, to);
        }
    }

    /// Two one-letter names trade places everywhere (letter_swaps), but where one is fixed.
    pub(crate) fn trade_letters(&mut self, p: usize, q: usize) {
        let fixed = self.fixed_names();
        let (x, y) = (self.a.holes.singles[p] as u32, self.a.holes.singles[q] as u32);
        let of = |n: u32| {
            if n == x {
                Some(y)
            } else if n == y {
                Some(x)
            } else {
                None
            }
        };
        let ok =
            (0..self.names.len()).all(|hole| of(self.names[hole]).is_none_or(|to| !self.holds(&fixed, hole) && self.may_have(hole, to)));
        if ok {
            self.names.iter_mut().for_each(|n| *n = of(*n).unwrap_or(*n));
        }
    }

    /// `give` for a variable of the script (ScriptNames::give).
    pub(crate) fn give_js(&mut self, v: usize, to: usize) -> bool {
        let Some(script) = self.script.clone() else { return false };
        let mut got = std::mem::take(&mut self.js_names);
        let given = script.give(&mut got, v, to, |o| self.js_fixed(o));
        self.js_names = got;
        given
    }

    /// The symbols written with a released name that is fixed again get it back, where they can.
    pub(crate) fn give_back(&mut self, written: &str) {
        let Some(to) = self.a.holes.singles.iter().copied().find(|&n| self.a.holes.short_name(n as u32) == written) else { return };
        for hole in 0..self.names.len() {
            if self.a.holes.written[hole] == written && self.names[hole] != to as u32 {
                self.give(hole, to as u32);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::{Options, prepare, setup_search};
    use crate::glsl::print::print_decls;
    use crate::glsl::program::parse_program;
    use crate::project::Project;

    fn given(src: &str) -> SearchState {
        let mut s = SearchState::new(parse_program(&[("common", ""), ("scene", src)]).unwrap(), true, false).unwrap();
        s.ungroup_locals();
        s.give_names();
        s
    }

    fn text(s: &mut SearchState) -> String {
        s.verify().unwrap();
        print_decls(&s.module, &s.module.decls)
    }

    fn hole(s: &SearchState, written: &str) -> usize {
        s.a.holes.written.iter().position(|w| w == written).unwrap()
    }

    #[test]
    fn scopes_that_never_meet_share_names() {
        let src = "precision highp float;uniform float T;void main(){float x=T;for(int i=0;i<4;i++)x+=1.;for(int j=0;j<4;j++){float y=x;x+=y;}for(int k=0;k<4;k++){float z=T;x-=z;}gl_FragColor=vec4(x);}";
        let mut s = given(src);
        // the rankings give the loops a counter each
        assert!(["int c=0", "int d=0", "int e=0"].iter().all(|l| text(&mut s).contains(l)), "{}", text(&mut s));
        let i = s.names[hole(&s, "i")];
        assert!(s.give(hole(&s, "j"), i));
        assert!(s.give(hole(&s, "k"), i));
        assert_eq!(text(&mut s).matches("(int c=0;c<4;c++)").count(), 3);
        // `z` may have the name of `x`'s but where `x` is used, so they trade
        let (x, z) = (s.names[hole(&s, "x")], s.names[hole(&s, "z")]);
        assert!(s.give(hole(&s, "z"), x));
        assert_eq!((s.names[hole(&s, "x")], s.names[hole(&s, "z")]), (z, x));
        text(&mut s);
    }

    #[test]
    fn a_hidden_name_is_not_used_where_it_is_hidden() {
        let src = "precision highp float;uniform float T;void main(){float x=T;gl_FragColor=vec4(x);{float y=1.;gl_FragColor.x+=y;{float w=y;gl_FragColor.y+=w;}}}";
        let mut s = given(src);
        let (t, x) = (s.names[hole(&s, "T")], s.names[hole(&s, "x")]);
        // the block uses neither the uniform nor `x`
        assert!(s.give(hole(&s, "y"), x) && s.names[hole(&s, "x")] == x);
        assert!(s.give(hole(&s, "y"), t) && s.names[hole(&s, "T")] == t);
        // `w`'s initial value is `y`: they can't have one name
        let y = s.names[hole(&s, "y")];
        assert!(s.give(hole(&s, "w"), y) && s.names[hole(&s, "y")] != y);
        text(&mut s);
    }

    /// A local that gave way to its value gives its name up, and comes back with one that is free.
    #[test]
    fn a_gone_local_is_in_no_names_way() {
        let src = "precision highp float;uniform vec4 V;void main(){float x=V.x*V.y;float y=V.z;y+=x;y*=x;gl_FragColor=vec4(y);}";
        let mut s = SearchState::new(parse_program(&[("common", ""), ("scene", src)]).unwrap(), true, true).unwrap();
        s.ungroup_locals();
        s.give_names();
        assert_eq!(s.a.links.len(), 1);
        let (x, y) = (hole(&s, "x"), hole(&s, "y"));
        let was = s.names[x];
        s.toggle_link(0);
        assert!(s.give(y, was));
        assert!(s.names[y] == was && s.names[x] != was);
        text(&mut s);
        s.toggle_link(0);
        assert!(s.names[x] != s.names[y] && text(&mut s).contains("float"));
        // declared, it trades
        let x_now = s.names[x];
        assert!(s.give(y, x_now) && s.names[x] == was);
        text(&mut s);
    }

    /// The other starts of a small page's search (start_over) are valid, with the rankings' names and with
    /// names of their own, and each is another page.
    #[test]
    fn other_starts_are_valid() {
        let examples = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples");
        let mut projects: Vec<_> =
            std::fs::read_dir(examples).unwrap().map(|d| d.unwrap().path().join("manchego.yaml")).filter(|p| p.exists()).collect();
        projects.sort();
        crate::search::optimizer::par_map(&projects, 4, |path| {
            let mut o = Options { log_passes: false, ..Options::default() };
            o.search.threads = 1;
            let p = prepare(&Project::load(path).unwrap(), &o).unwrap();
            let setup = setup_search(p.state.clone(), &p.src, p.rename, p.clone_names, &o).unwrap();
            let mut pages = std::collections::HashSet::from([setup.cost.page(&mut setup.start.clone())]);
            for k in 1..8 {
                let mut s = setup.start.clone();
                s.start_over(&mut Rng::new(k), k as usize, p.clone_names);
                for given in [false, true] {
                    if given {
                        s.give_names();
                    }
                    s.verify().unwrap_or_else(|e| panic!("{}: start {k}: {e}", path.display()));
                    if let Some(script) = &s.script {
                        crate::js::check_names(script, &s.js_names).unwrap_or_else(|e| panic!("{}: start {k}: {e}", path.display()));
                    }
                }
                assert!(pages.insert(setup.cost.page(&mut s)), "{}: start {k} is one of the others", path.display());
            }
        });
    }

    /// Any moves of the names leave each name meaning what it did, in the shaders and in the script,
    /// and a chain made again undoes itself.
    #[test]
    fn given_names_stay_valid() {
        let examples = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples");
        let mut projects: Vec<_> =
            std::fs::read_dir(examples).unwrap().map(|d| d.unwrap().path().join("manchego.yaml")).filter(|p| p.exists()).collect();
        projects.sort();
        crate::search::optimizer::par_map(&projects, 4, |path| {
            let project = Project::load(path).unwrap();
            let mut o = Options { log_passes: false, ..Options::default() };
            o.search.threads = 1;
            let p = prepare(&project, &o).unwrap();
            let mut s = setup_search(p.state.clone(), &p.src, p.rename, p.clone_names, &o).unwrap().start;
            // (the settings that fix and release names, in one of them)
            if path.to_string_lossy().contains("incendium") {
                s.release = 0.1;
            }
            s.give_names();
            for x in 0..s.names.len() {
                let same = |&&y: &&u32| s.names[y as usize] == s.names[x] && s.names[x] != AS_WRITTEN;
                assert!(!s.a.conflicts[x].iter().any(|y| same(&y)), "{}: {} at the start", path.display(), s.name_in(x));
            }
            let mut rand = Rng::new(3);
            let mut changed = 0;
            for step in 0..1_000 {
                let before = (s.names.clone(), s.js_names.clone());
                match rand.below(6) {
                    0 => {
                        let moves = s.pair_moves();
                        let names: Vec<_> = moves
                            .iter()
                            .filter(|m| m.0.move_kind() != MoveKind::Decls && m.0.move_kind() != MoveKind::Statements)
                            .collect();
                        let &(kind, i, j) = names[rand.below(names.len())];
                        assert!(!s.swap_pair(kind, i, j) || before != (s.names.clone(), s.js_names.clone()));
                    }
                    1 => {
                        let (hole, to) = (rand.below(s.names.len()), s.a.holes.singles[rand.below(30)] as u32);
                        let old = s.names[hole];
                        if s.give(hole, to) {
                            assert!(s.give(hole, old));
                            assert_eq!(s.names, before.0);
                            s.give(hole, to);
                        }
                    }
                    _ => {
                        let kind = [
                            MoveKind::ModuleNames,
                            MoveKind::LocalNames,
                            MoveKind::Fields,
                            MoveKind::JsNames,
                            MoveKind::Letters,
                            MoveKind::Release,
                        ][rand.below(6)];
                        s.apply_move(kind, &mut rand);
                    }
                }
                changed += usize::from(before != (s.names.clone(), s.js_names.clone()));
                if step % 10 == 0 {
                    s.verify().unwrap_or_else(|e| panic!("{}: step {step}: {e}", path.display()));
                    if let Some(script) = &s.script {
                        crate::js::check_names(script, &s.js_names).unwrap_or_else(|e| panic!("{}: step {step}: {e}", path.display()));
                    }
                }
            }
            assert!(changed > 400, "{}: {changed} moves changed names", path.display());
        });
    }
}
