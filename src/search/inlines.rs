//! Locals that may give way to their value: `float a=x*y;`, used twice or more, prints as it is,
//! or without it and with `x*y` at its uses, or with both, each use on its own. Which is smallest
//! depends on what else the page repeats, so the search decides. (The pass inline-locals makes the
//! clear cases once, by the page as it is before the search.)

use crate::glsl::ast::{Id, Lang, Module, Node, children};
use crate::glsl::dce::names_in;
use crate::glsl::effects::walk;
use crate::glsl::resolve::Symbol;
use crate::glsl::simplify::multi_use_candidates;
use crate::glsl::tree::{makes_pointer, wgsl_concrete};
use crate::search::state::SearchState;
use std::collections::{HashMap, HashSet};

/// The most nodes the copies of the values may add to the tree.
const MOST_COPIED: usize = 4_000;

/// A local with its value at every use.
#[derive(Debug, Clone)]
pub struct Link {
    pub decl: Id,
    /// a hidden Choice each, of the local's name and its value
    pub uses: Vec<Use>,
}

#[derive(Debug, Clone)]
pub struct Use {
    pub choice: Id,
    /// the name, one of the options; the other is the value
    name: Id,
    value: Id,
    /// the nodes of the value as declared and as here
    pairs: Vec<(Id, Id)>,
}

/// Makes the uses of every local that may be replaced by its value a choice of the two, all of
/// them the name; the locals' declarations. Those whose value names another come first: that one's
/// uses in the copies are uses too.
pub fn add_links(m: &mut Module) -> Vec<Id> {
    let mut out = Vec::new();
    let mut done: HashSet<Id> = HashSet::new();
    let mut copied = 0;
    let doubtful = doubtful_names(m);
    loop {
        let found = multi_use_candidates(m).into_iter().rev().find(|c| !done.contains(&c.3));
        let Some((_, _, _, decl, uses)) = found else { return out };
        done.insert(decl);
        let &Node::VarDecl { init: Some(init), .. } = m.node(decl) else { unreachable!() };
        let size = walk(m, init).len() * uses.len();
        // (`float a=a*2.;` reads another a, which the copies wouldn't)
        let own = m.name(decl).is_some_and(|n| names_in(m, init).contains(n));
        // (an annotated alternative prints its others in a comment, which can't hold another's)
        let annotated = walk(m, init).iter().any(|&n| matches!(m.node(n), Node::Choice { hidden: false, .. }));
        if own || annotated || !same_anywhere(m, decl, init, &doubtful) || copied + size > MOST_COPIED {
            continue;
        }
        for choice in uses {
            let name = m.node(choice).clone();
            let options = vec![m.add(name), m.deep_copy(init)];
            *m.node_mut(choice) = Node::Choice { options, hidden: true };
        }
        copied += size;
        out.push(decl);
    }
}

/// Whether the value, read where the local is, is the local's to the bit: no more precise than the
/// local (WGSL's constant expressions are worked out exactly, a GLSL sampler's color or an int may
/// have fewer bits than the float it is put into), and not asked of the neighbouring pixels, which
/// may take another branch there.
fn same_anywhere(m: &Module, decl: Id, init: Id, doubtful: &Doubtful) -> bool {
    let wgsl = m.lang == Lang::Wgsl;
    let placed = |callee: &str| match wgsl {
        true => {
            callee.starts_with("textureSample") && !["Level", "Grad", "ClampToEdge"].iter().any(|e| callee.ends_with(e))
                || ["dpdx", "dpdy", "fwidth"].iter().any(|d| callee.starts_with(d))
        }
        false => ["texture", "texelFetch", "dFd", "fwidth"].iter().any(|d| callee.starts_with(d)),
    };
    wgsl_concrete(m, init)
        && !walk(m, init).iter().any(|&n| match m.node(n) {
            Node::Call { callee, .. } => placed(m.type_name(*callee)),
            Node::Member { name, .. } => doubtful.fields.contains(name),
            _ => false,
        })
        && !m.name(decl).is_some_and(|n| doubtful.names.contains(n))
        && names_in(m, init).is_disjoint(&doubtful.names)
}

/// The variables, and the fields of structs and uniform blocks, that a link's value may not read.
#[derive(Default)]
struct Doubtful {
    names: HashSet<String>,
    fields: HashSet<String>,
}

/// The names of variables and fields whose values are no links. GLSL: whose precision may not be the floats'
/// default, with one of their own, and the ints. WGSL: that a pointer may write,
/// and the textures stored to.
fn doubtful_names(m: &Module) -> Doubtful {
    let glsl = m.lang == Lang::Glsl;
    let own = |ty: Id| match m.node(ty) {
        Node::Type { precision, name } if glsl => {
            !precision.is_empty() || ["int", "uint", "ivec", "uvec"].iter().any(|t| name.starts_with(t))
        }
        Node::Type { name, .. } => name.starts_with("ptr<"),
        _ => false,
    };
    let mut out = HashSet::new();
    for n in m.decls.iter().flat_map(|&d| walk(m, d)) {
        match m.node(n) {
            Node::VarDecl { ty, name, .. } | Node::Param { ty, name, .. } if own(*ty) => out.extend([name.clone()]),
            Node::VarDecl { name, init: Some(i), .. } if makes_pointer(m, *i) => out.extend([name.clone()]),
            Node::Unary { op: "&", expr } => out.extend(names_in(m, *expr)),
            Node::Call { callee, args } if m.type_name(*callee) == "textureStore" => out.extend(names_in(m, args[0])),
            _ => {}
        }
    }
    let members = m.decls.iter().filter_map(|&d| m.fields(d)).flatten();
    let fields = members.filter_map(|&f| match m.node(f) {
        Node::Param { ty, name, .. } if own(*ty) => Some(name.clone()),
        _ => None,
    });
    Doubtful { fields: fields.collect(), names: out }
}

/// The links of the declarations `add_links` made them for, once the tree has all its nodes (other
/// choices copy parts of it).
pub fn find_links(m: &Module, decls: &[Id], locals: &[Symbol]) -> Vec<Link> {
    fn pair(m: &Module, a: Id, b: Id, out: &mut Vec<(Id, Id)>) {
        let (x, y) = (m.node(a), m.node(b));
        let (of_x, of_y) = (children(x), children(y));
        if std::mem::discriminant(x) == std::mem::discriminant(y) && of_x.len() == of_y.len() {
            out.push((a, b));
            of_x.into_iter().zip(of_y).for_each(|(a, b)| pair(m, a, b, out));
        }
    }
    let choice_of: HashMap<Id, Id> = m
        .decls
        .iter()
        .flat_map(|&d| walk(m, d))
        .filter_map(|n| match m.node(n) {
            Node::Choice { options, hidden: true } => Some((options[0], n)),
            _ => None,
        })
        .collect();
    let link = |&decl: &Id| {
        let &Node::VarDecl { init: Some(init), .. } = m.node(decl) else { unreachable!() };
        let nodes = &locals.iter().find(|l| l.decl() == decl).expect("a local").nodes;
        let uses = nodes[1..]
            .iter()
            .map(|&name| {
                let choice = choice_of[&name];
                let Node::Choice { options, .. } = m.node(choice) else { unreachable!() };
                let mut pairs = Vec::new();
                pair(m, init, options[1], &mut pairs);
                Use { choice, name, value: options[1], pairs }
            })
            .collect();
        Link { decl, uses }
    };
    decls.iter().map(link).collect()
}

/// The value written `from` is written the same way at `to`: its operands and choices in the same
/// order.
fn mirror(m: &mut Module, pairs: impl Iterator<Item = (Id, Id)> + Clone) {
    let to: HashMap<Id, Id> = pairs.clone().collect();
    let there = |n: &Id| to.get(n).copied();
    for (a, b) in pairs {
        let new = match m.node(a) {
            Node::Binary { op, left, right } => there(left).zip(there(right)).map(|(left, right)| Node::Binary { op, left, right }),
            Node::Choice { options, hidden } => {
                options.iter().map(there).collect::<Option<_>>().map(|options| Node::Choice { options, hidden: *hidden })
            }
            _ => None,
        };
        if let Some(new) = new {
            *m.node_mut(b) = new;
        }
    }
}

/// The nodes under `n` that are printed.
fn printed(m: &Module, n: Id, out: &mut HashSet<Id>) {
    let n = m.active(n);
    if !m.gone(n) {
        out.insert(n);
        children(m.node(n)).into_iter().for_each(|c| printed(m, c, out));
    }
}

impl SearchState {
    /// Whether every local a printed name means is declared, as far as the links go. `locals`: each
    /// local's nodes, its declaration first.
    pub fn links_hold<'a>(&self, locals: impl Iterator<Item = &'a [Id]>) -> bool {
        let gone: Vec<&[Id]> = locals.filter(|l| self.module.gone(l[0])).collect();
        if gone.is_empty() {
            return true;
        }
        let mut shown = HashSet::new();
        self.module.decls.iter().for_each(|&d| printed(&self.module, d, &mut shown));
        !gone.iter().any(|l| l.iter().any(|n| shown.contains(n)))
    }

    /// Whether use `u` of link `k` prints the value.
    fn prints_value(&self, k: usize, u: usize) -> bool {
        let u = &self.a.links[k].uses[u];
        matches!(self.module.node(u.choice), Node::Choice { options, .. } if options[0] == u.value)
    }

    /// Whether local `k` isn't declared: every use that is printed prints its value.
    fn gone(&self, k: usize) -> bool {
        self.module.gone(self.a.links[k].decl)
    }

    /// All uses of local `k` print its value, or its name if they did; written as they are where the
    /// value is printed now.
    pub fn toggle_link(&mut self, k: usize) {
        let a = self.a.clone();
        let link = &a.links[k];
        let gone = self.gone(k);
        if gone {
            mirror(&mut self.module, link.uses[0].pairs.iter().map(|&(x, y)| (y, x)));
        }
        for (i, u) in link.uses.iter().enumerate() {
            if gone || !self.prints_value(k, i) {
                self.set_use(u, !gone);
            }
        }
        self.declare_used();
    }

    /// Use `i` of local `k` alone prints the other of its name and its value.
    pub fn toggle_use(&mut self, k: usize, i: usize) {
        let a = self.a.clone();
        let link = &a.links[k];
        let to_value = !self.prints_value(k, i);
        if self.gone(k) {
            mirror(&mut self.module, link.uses[i].pairs.iter().map(|&(x, y)| (y, x)));
        }
        self.set_use(&link.uses[i], to_value);
        self.declare_used();
    }

    /// The locals whose name is printed somewhere are declared, the others not. (In the links'
    /// order: the uses of one are in the values of those before it.)
    fn declare_used(&mut self) {
        let a = self.a.clone();
        for (k, l) in a.links.iter().enumerate() {
            let used = (0..l.uses.len()).any(|i| !self.prints_value(k, i) && !self.asleep(l.uses[i].choice));
            self.module.set_gone(l.decl, !used);
        }
    }

    fn set_use(&mut self, u: &Use, value: bool) {
        if value {
            mirror(&mut self.module, u.pairs.iter().copied());
        }
        if let Node::Choice { options, .. } = self.module.node_mut(u.choice) {
            *options = if value { vec![u.value, u.name] } else { vec![u.name, u.value] };
        }
    }

    /// Whether the node, one that a move changes, prints nowhere now: it is in a value that isn't
    /// printed there.
    pub fn asleep(&self, n: Id) -> bool {
        self.a.in_links[n as usize]
            .iter()
            .any(|&(k, u)| if u == u32::MAX { self.gone(k as usize) } else { !self.prints_value(k as usize, u as usize) })
    }
}

/// Per node: the links it is in a value of, and which use (u32::MAX: the declaration).
pub fn in_links(m: &Module, links: &[Link]) -> Vec<Vec<(u32, u32)>> {
    let mut out = vec![Vec::new(); m.nodes.len()];
    for (k, l) in links.iter().enumerate() {
        let values = std::iter::once((l.decl, u32::MAX)).chain(l.uses.iter().enumerate().map(|(i, u)| (u.value, i as u32)));
        for (n, u) in values {
            walk(m, n).into_iter().for_each(|n| out[n as usize].push((k as u32, u)));
        }
    }
    out
}

/// How many of the nodes print when every use of a link prints its name.
pub fn printed_uses(in_links: &[Vec<(u32, u32)>], nodes: &[Id]) -> usize {
    nodes.iter().filter(|&&n| in_links[n as usize].iter().all(|l| l.1 == u32::MAX)).count()
}

#[cfg(test)]
mod tests {
    use crate::build::{Options, prepare};
    use crate::glsl::ast::{Id, Lang, Module, Node};
    use crate::glsl::effects::walk;
    use crate::glsl::print::print_module;
    use crate::glsl::program::{PrintMode, parse_program, parse_program_lang, split_program};
    use crate::glsl::simplify::{inline_local, multi_use_locals, simplify_all};
    use crate::project::Project;
    use crate::rng::Rng;
    use crate::search::state::{MoveKind, SearchState};
    use std::collections::HashSet;

    const SRC: &str = "precision highp float;uniform vec4 V;
float f(vec2 p, vec2 q) {
 float a = p.y * 3.;
 float b = a + p.y * a;
 float c = b * b - a;
 float h = q.x + q.y;
 q.x = h * c;
 return h * q.x + c;
}
void main() {
 float d = f(V.xy, V.yz);
 vec2 e = V.zw * 2., g = V.xy * 3.;
 for (int i = 0; i < 4; i++) { vec2 g = g * 2.; d += g.x * g.y; }
 gl_FragColor = vec4(e, d, e.x);
}
";

    /// A value with an annotated alternative stays where it is.
    #[test]
    fn annotated_values_are_no_links() {
        let src = "precision highp float;uniform vec4 V;void main(){float a=/*@ALTERNATIVE*/V.x*3./*@OR*/3.*V.x/*@END_ALTERNATIVE*/;float b=V.y*a+2.;gl_FragColor=vec4(a,b,/*@ALTERNATIVE*/b*2./*@OR*/b+b/*@END_ALTERNATIVE*/,a);}";
        let mut s = SearchState::new(parse_program(&[("common", ""), ("scene", src)]).unwrap(), true, true).unwrap();
        assert_eq!(s.a.links.iter().map(|l| s.module.name(l.decl).unwrap()).collect::<Vec<_>>(), ["b"]);
        s.toggle_link(0);
        let mut m = s.module.clone();
        for mode in [PrintMode::Pretty, PrintMode::Checked] {
            split_program(&mut m, mode, None).unwrap();
        }
    }

    /// What a value may be elsewhere: more precise, of other pixels, or of inputs written since.
    #[test]
    fn values_that_may_differ_elsewhere_are_no_links() {
        let links = |s: SearchState| s.a.links.iter().map(|l| s.module.name(l.decl).unwrap().to_string()).collect::<Vec<_>>();
        let glsl = |body: &str| {
            let code = format!(
                "precision highp float;uniform vec4 V;uniform sampler2D S;uniform mediump vec4 M;uniform int I;uniform vec2 P;float G;void w(){{G=V.x;}}void main(){{G=V.y;{body}}}"
            );
            links(SearchState::new(parse_program(&[("common", ""), ("scene", &code)]).unwrap(), true, true).unwrap())
        };
        let use_twice = "gl_FragColor=vec4(a,V.x>0.?a:0.,G,1.);";
        assert_eq!(glsl(&format!("float a=V.x*P.y;{use_twice}")), ["a"]);
        assert_eq!(glsl(&format!("float a=V.x*G;{use_twice}")), ["a"]);
        for init in [
            "float a=2.*3.;", "float a=texture2D(S,P).x;", "float a=dFdx(P.x);", "float a=M.x*V.x;", "float a=float(I)*V.x;",
            "mediump float a=V.x*P.y;", "float a=V.x*G;w();", "float a=V.x*G;G=2.;", "vec2 p=P;float a=V.x*p.x;p.x=2.;",
        ] {
            assert_eq!(glsl(&format!("{init}{use_twice}")), [""; 0], "{init}");
        }
        let wgsl = |body: &str| {
            let code = format!(
                "@group(0)@binding(0)var<uniform>u:vec4f;@group(0)@binding(1)var t:texture_2d<f32>;@group(0)@binding(2)var s:sampler;@group(0)@binding(3)var<storage,read_write>b:array<f32>;@group(0)@binding(4)var o:texture_storage_2d<r32float,read_write>;const K=3.;@fragment fn f(@location(0)p:vec2f)->@location(0)vec4f{{var x=u.y;{body}return vec4f(a,select(0.,a,u.x>0.),x,1.);}}"
            );
            let m = parse_program_lang(Lang::Wgsl, &[("common", ""), ("scene", &code)], "").unwrap();
            links(SearchState::new(m, true, true).unwrap())
        };
        assert_eq!(wgsl("let a=u.x*p.y;"), ["a"]);
        assert_eq!(wgsl("let a=textureSampleLevel(t,s,p,0).x;"), ["a"]);
        for init in [
            "let a=K/7.;",
            "let a=textureSample(t,s,p).x;",
            "let a=dpdx(p.x);",
            "let a=x*u.x;x=2.;",
            "let q=&x;let a=x*u.x;*q=2.;",
            "let a=b[1]*u.x;b[1]=2.;",
            "let a=textureLoad(o,vec2(1,1)).x;textureStore(o,vec2(1,1),vec4f(x));",
        ] {
            assert!(!wgsl(init).contains(&"a".to_string()), "{init}");
        }
    }

    /// The examples' own shaders, after thousands of moves of every kind: each local of a link may
    /// still be replaced by its value where it stands then (found anew, not kept), and with the
    /// locals inlined by the pass, the page is one text whichever the links print.
    #[test]
    fn links_of_the_examples_hold() {
        let run = |name: &str| {
            let mut project =
                Project::load(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples").join(name).join("manchego.yaml")).unwrap();
            project.skip = ["inline-multi", "inline-locals", "float-loops"].map(String::from).to_vec();
            let mut o = Options { log_passes: false, ..Options::default() };
            o.search.threads = 1;
            let start = prepare(&project, &o).unwrap().state;
            let mut rand = Rng::new(7);
            let mut s = start.clone();
            let mut checked = 0;
            for step in 1..=3_000 {
                if step == 1_500 {
                    // (from here on as in the coded search)
                    s.give_names();
                }
                s.mutate(&mut rand);
                if step % 100 > 0 {
                    continue;
                }
                assert!(s.clone().verify().is_ok(), "{name}");
                for l in &s.a.links {
                    let bad = written_before_use(&s.module, l.decl, &l.uses.iter().map(|u| u.choice).collect::<Vec<_>>());
                    assert!(bad.is_empty(), "{name}, step {step}: {:?} reads {bad:?}, written before its last use", s.module.name(l.decl));
                    checked += 1;
                }
            }
            let mut s = start.clone();
            for _ in 0..200 {
                s.apply_move(MoveKind::Inlines, &mut rand);
            }
            let inlined = |s: &SearchState| {
                let mut m = s.module.clone();
                let link = |m: &Module| multi_use_locals(m).into_iter().next();
                m = reparsed(&m);
                simplify_all(&mut m);
                while let Some(k) = link(&m) {
                    assert!(inline_local(&mut m, &k));
                    simplify_all(&mut m);
                }
                split_program(&mut m, PrintMode::Checked, None).unwrap().concat()
            };
            let (a, b) = (inlined(&s), inlined(&start));
            let at = a.bytes().zip(b.bytes()).take_while(|(x, y)| x == y).count();
            assert!(
                a == b,
                "{name}: {} / {}",
                &a[at.saturating_sub(60)..(at + 80).min(a.len())],
                &b[at.saturating_sub(60)..(at + 80).min(b.len())]
            );
            assert_eq!(checked, 30 * start.a.links.len());
            start.a.links.len()
        };
        let names = [
            "core_critical", "feenikslintu", "fluid_dynamics_101", "highway_4k", "incendium", "knits_n_sips", "newton_protocol",
            "virgo_1302",
        ];
        let links = crate::search::optimizer::par_map(&names, 8, |n| run(n));
        println!("{names:?} {links:?}");
        assert!(links.iter().sum::<usize>() > 50, "{links:?}");
    }

    /// What the value reads that is written after the local and before the end of the statement of
    /// its last use, in the order the statements have now: worked out here, by names, with what
    /// the functions called write.
    fn written_before_use(m: &Module, decl: Id, uses: &[Id]) -> Vec<String> {
        let root = |mut n: Id| loop {
            match m.node(n) {
                Node::Index { expr, .. } | Node::Member { expr, .. } | Node::Unary { op: "*" | "&", expr } => n = *expr,
                Node::Ident { name } => return name.clone(),
                x => panic!("written: {x:?}"),
            }
        };
        // (every argument of a call that isn't a value counts as written)
        let writes = |n: Id| -> (HashSet<String>, HashSet<String>) {
            let (mut names, mut calls) = (HashSet::new(), HashSet::new());
            for n in walk(m, n) {
                match m.node(n) {
                    Node::Assign { lhs, .. } | Node::IncDec { lhs, .. } => names.extend([root(*lhs)]),
                    Node::Unary { op: "&", expr } => names.extend([root(*expr)]),
                    Node::VarDecl { name, .. } if n != decl => names.extend([name.clone()]),
                    Node::Call { callee, args } => {
                        let callee = m.type_name(*callee).to_string();
                        if callee == "textureStore" || callee.starts_with("atomic") {
                            names.extend([root(args[0])]);
                        }
                        let of = m.decls.iter().find(|&&d| matches!(m.node(d), Node::Function { name, .. } if *name == callee));
                        if let Some(Node::Function { params, .. }) = of.map(|&d| m.node(d)) {
                            let out = |p: &Id| matches!(m.node(*p), Node::Param { qual, .. } if qual.contains("out"));
                            names.extend(params.iter().zip(args).filter(|(p, _)| out(p)).map(|(_, a)| root(*a)));
                            calls.insert(callee);
                        }
                    }
                    _ => {}
                }
            }
            (names, calls)
        };
        let blocks = m.decls.iter().flat_map(|&d| walk(m, d)).filter_map(|n| match m.node(n) {
            Node::Block { stmts, .. } => Some(stmts.clone()),
            _ => None,
        });
        let block = blocks.into_iter().find(|b| b.contains(&decl)).expect("in a block");
        let holds = |s: Id, n: Id| walk(m, s).contains(&n);
        let at = block.iter().position(|&s| s == decl).unwrap();
        let last = uses.iter().map(|&u| block.iter().position(|&s| holds(s, u)).expect("used in the block")).max().unwrap();
        assert!(uses.iter().all(|&u| block[at + 1..].iter().any(|&s| holds(s, u))), "used before it is declared");
        let (mut names, mut calls) = (HashSet::new(), Vec::new());
        for &s in &block[at + 1..=last] {
            let (n, c) = writes(s);
            names.extend(n);
            calls.extend(c);
        }
        let mut seen = HashSet::new();
        while let Some(c) = calls.pop() {
            if seen.insert(c.clone()) {
                for &d in m.decls.iter().filter(|&&d| m.name(d) == Some(c.as_str())) {
                    let Node::Function { body, .. } = m.node(d) else { continue };
                    let (n, c) = writes(*body);
                    // (its own locals aren't what the value reads)
                    names.extend(
                        n.into_iter().filter(|n| m.decls.iter().any(|&d| matches!(m.node(d), Node::VarDecl { name, .. } if name == n))),
                    );
                    calls.extend(c);
                }
            }
        }
        let Node::VarDecl { init: Some(init), .. } = m.node(decl) else { unreachable!() };
        crate::glsl::dce::names_in(m, *init).intersection(&names).cloned().collect()
    }

    /// The module as read back from its print.
    fn reparsed(m: &Module) -> Module {
        let text = split_program(&mut m.clone(), PrintMode::Checked, None).unwrap();
        let parts: Vec<(&str, &str)> = m.info.parts.iter().map(String::as_str).zip(text.iter().map(String::as_str)).collect();
        parse_program_lang(m.lang, &parts, &m.info.substituted_letters).unwrap()
    }

    /// The page with every local that can give way to its value inlined.
    fn all_inlined(text: &str) -> String {
        let mut m = parse_program(&[("common", ""), ("scene", text)]).unwrap();
        simplify_all(&mut m);
        while let Some(k) = multi_use_locals(&m).first() {
            assert!(inline_local(&mut m, k));
            simplify_all(&mut m);
        }
        print_module(&m, &m.decls, true).unwrap()
    }

    /// Whatever moves are made, the page says the same: with the locals inlined it is one text.
    #[test]
    fn values_replace_their_locals_and_come_back() {
        let mut start = SearchState::new(parse_program(&[("common", ""), ("scene", SRC)]).unwrap(), true, true).unwrap();
        start.configure(&[], false).unwrap();
        // (h isn't one, as what it reads is written before its last use, nor g, used in a loop, nor
        // the g in it, which reads the other)
        assert_eq!(start.a.links.len(), 4, "{:?}", start.a.links);
        let printed = |s: &SearchState| print_module(&s.module, &s.module.decls, true).unwrap();
        let want = all_inlined(&printed(&start));
        let mut s = start.clone();
        let mut rand = Rng::new(1);
        let mut seen = HashSet::new();
        for _ in 0..400 {
            s.apply_move(MoveKind::Inlines, &mut rand);
            let text = printed(&s);
            assert_eq!(all_inlined(&text), want, "{text}");
            seen.insert(text);
        }
        assert!(seen.len() > 40, "{}", seen.len());
        // a page with an undeclared local is refused
        let mut bad = start.clone();
        bad.module.set_gone(start.a.links[0].decl, true);
        assert!(start.clone().verify().is_ok() && s.verify().is_ok() && bad.verify().unwrap_err().contains("isn't declared"));
        // the operands flipped in a value stay so when its local comes back
        let k = (0..start.a.links.len()).find(|&k| start.a.links[k].uses.len() == 17).unwrap();
        let mut s = start.clone();
        s.toggle_link(k);
        let first = start.a.links[k].uses[0].value;
        crate::search::state::flip_operands(&mut s.module, first);
        s.toggle_link(k);
        assert!(printed(&s).contains("float a=3.*p.y") && !printed(&s).contains("p.y*3."), "{}", printed(&s));
    }
}
