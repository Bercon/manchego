//! Tests of the search state: its analysis, its print choices and its moves.

use crate::glsl::ast::{Id, Module, Node};
use crate::glsl::program::parse_program;
use crate::search::edits::{any_name, swap_choice, swap_members, swap_terms};
use crate::search::state::{MoveKind, PairKind, SearchState};
use std::collections::HashSet;

#[test]
fn fixed_script_names_stay_until_released() {
    let m = parse_program(&[("common", ""), ("scene", "precision highp float;void main(){gl_FragColor=vec4(1);}")]).unwrap();
    let mut s = SearchState::new(m, true, false).unwrap();
    let js = "function f(a,b,longer,other){return a+b+longer+other}f(1,2,3,4)";
    let script = crate::js::script_names(js, true, &[], &["a".to_string(), "b".to_string()], false, "", &Default::default()).unwrap();
    let fixed: Vec<usize> = (0..script.names.len()).filter(|&v| script.fixed[v]).collect();
    s = s.with_script(Some(script), 1);
    s.keep_short = true;
    s.release = 0.5;
    s.init_soft();
    assert_eq!(s.soft.len(), 2);
    let start = s.js_names.clone();
    let mut rand = crate::rng::Rng::new(7);
    for _ in 0..500 {
        s.swap_js_names(&mut rand);
        for &v in &fixed {
            assert_eq!(s.js_names[v], start[v]);
        }
    }
    // released: free to move; given back: its letter again
    while !s.released_js[fixed[0]] {
        s.toggle_release(&mut rand);
    }
    let mut moved = false;
    for _ in 0..500 {
        s.swap_js_names(&mut rand);
        moved |= s.js_names[fixed[0]] != start[fixed[0]];
    }
    assert!(moved);
    for _ in 0..500 {
        s.toggle_release(&mut rand);
        if !s.released_js[fixed[0]] {
            assert_eq!(s.js_names[fixed[0]], start[fixed[0]]);
            break;
        }
        s.swap_js_names(&mut rand);
    }
    assert!(s.pick_kind(&mut rand).is_some());
}

#[test]
fn script_local_name_moves_group_and_stay_legal() {
    let m = parse_program(&[("common", ""), ("scene", "precision highp float;uniform float time;void main(){gl_FragColor=vec4(time);}")])
        .unwrap();
    let mut s = SearchState::new(m, true, false).unwrap();
    // f's and g's parameters print alike: clone partners
    let js = "function f(x,y){return x*y+x}function g(p,q){return p*q+p}let keep=f(1,2)+g(3,4);function h(a){let b=a*2;return b}h(keep)";
    let script = crate::js::script_names(js, true, &[], &[], false, "", &Default::default()).unwrap();
    let var = |n: &str| script.names.iter().position(|x| x == n).unwrap();
    let partners = crate::search::clones::js_partners(&script.template, script.names.len());
    assert!(partners[var("x")].contains(&var("p")) && partners[var("y")].contains(&var("q")), "{partners:?}");
    s = s.with_script(Some(script.clone()), 1);
    s.js_partners = std::sync::Arc::new(partners);
    s.apply_names();
    assert!(s.has_moves(MoveKind::LocalNames));
    let mut rand = crate::rng::Rng::new(3);
    let mut grouped = false;
    for _ in 0..2000 {
        s.js_local_move(&mut rand);
        // never two variables of nested scopes with one name
        for v in 0..s.js_names.len() {
            assert!(script.conflicts[v].iter().all(|&o| s.js_names[o] != s.js_names[v]));
        }
        grouped |= s.js_names[var("x")] == s.js_names[var("p")];
    }
    assert!(grouped);
    // off in the script alone: the shaders' local names still move
    let mut t = s.clone();
    t.configure(&["js.local_names".into()], true).unwrap();
    assert!(!t.js_local_moves() && t.shader_on(MoveKind::LocalNames));
}

#[test]
fn move_kind_keys() {
    for k in MoveKind::ALL {
        assert_eq!(MoveKind::from_key(k.key()).unwrap(), k);
        assert!(!k.name().is_empty());
    }
    assert!(MoveKind::from_key("nope").unwrap_err().contains("decls, module_names"));
}

#[test]
fn search_off_per_language() {
    assert_eq!(MoveKind::from_off_key("js.statements").unwrap(), (Some("js"), MoveKind::Statements));
    assert_eq!(MoveKind::from_off_key("operands").unwrap(), (None, MoveKind::Operands));
    assert!(MoveKind::from_off_key("js.swizzles").unwrap_err().contains("js has no swizzles moves"));
    assert!(MoveKind::from_off_key("wgsl.commas").unwrap_err().contains("wgsl has no commas"));
    assert!(MoveKind::from_off_key("glsl.keys").unwrap_err().contains("glsl has no keys"));
    assert!(MoveKind::from_off_key("hlsl.decls").unwrap_err().contains("glsl, wgsl or js"));
    assert!(MoveKind::from_off_key("js.nope").unwrap_err().contains("'js.nope' is none of"));
    let src = "precision highp float;uniform vec4 V;void main(){gl_FragColor=V*V;}";
    let m = parse_program(&[("common", ""), ("scene", src)]).unwrap();
    let mut s = SearchState::new(m, true, false).unwrap();
    assert!(s.configure(&["wgsl.operands".into()], true).unwrap_err().contains("the shaders are GLSL"));
    let m = parse_program(&[("common", ""), ("scene", src)]).unwrap();
    let mut s = SearchState::new(m, true, false).unwrap();
    s.configure(&["glsl.operands".into(), "js.statements".into()], true).unwrap();
    assert!(!s.shader_on(MoveKind::Operands) && s.js_on(MoveKind::Operands));
    assert!(s.shader_on(MoveKind::Statements) && !s.js_on(MoveKind::Statements));
    assert!(s.enabled(MoveKind::Operands) && s.enabled(MoveKind::Statements));
    let kinds = crate::build::script_site_kinds(&["js.statements".into(), "keys".into(), "glsl.operands".into()]).unwrap();
    use crate::annotations::SiteKind as K;
    assert_eq!(kinds, vec![K::Decls, K::Operands, K::Commas, K::Choices]);
}

#[test]
fn configure_without_rename_restores_names_swizzles_and_commas() {
    let src = "precision highp float;uniform vec4 V;void main(){vec4 c=V.xyzw;c.x=1.;c.y=2.;gl_FragColor=c.rgba;}";
    let m = parse_program(&[("common", ""), ("scene", src)]).unwrap();
    let mut s = SearchState::new(m, true, false).unwrap();
    let print = |s: &SearchState| crate::glsl::print::print_module(&s.module, &s.module.decls, true).unwrap();
    let before = print(&s);
    s.configure(&["swizzles".into(), "commas".into()], false).unwrap();
    assert!(!s.shader_on(MoveKind::LocalNames) && !s.enabled(MoveKind::FieldSet) && !s.enabled(MoveKind::Commas));
    assert!(s.configure(&["nope".into()], false).is_err());
    let after = print(&s);
    assert!(after.contains("V.xyzw") && after.contains("c.rgba"), "{before}\n{after}");
}

#[test]
fn loop_conditions_keep_their_operand_order() {
    let src = "precision highp float;void main(){float d=0.;for(float b=0.;b<6.;b++)d+=b>d?1.:0.;gl_FragColor=vec4(d);}";
    let m = parse_program(&[("common", ""), ("scene", src)]).unwrap();
    let s = SearchState::new(m, true, false).unwrap();
    let m = &s.module;
    let cond = (0..m.nodes.len() as u32)
        .find_map(|n| match m.node(n) {
            Node::For { cond, .. } => *cond,
            _ => None,
        })
        .unwrap();
    assert!(!s.a.operands.contains(&cond));
    assert!(s.a.operands.iter().any(|&n| matches!(m.node(n), Node::Binary { op: ">", .. })), "the ?: comparison still swaps");
}

/// The statement runs of a WGSL entry point's body, as (start, end) pairs.
fn wgsl_runs(body: &str) -> Vec<(usize, usize)> {
    use crate::glsl::ast::Lang;
    use crate::glsl::program::parse_program_lang;
    let src = format!(
        "var<workgroup> g:array<f32,4>;var<private> h:f32;fn w(p:ptr<function,f32>){{*p=1.;}}@compute @workgroup_size(1) fn c(){{{body}}}"
    );
    let m = parse_program_lang(Lang::Wgsl, &[("common", ""), ("pass", &src)], "Q").unwrap();
    let s = SearchState::new(m, true, true).unwrap();
    s.a.stmt_runs.iter().map(|&(_, lo, hi)| (lo, hi)).collect()
}

#[test]
fn randomize_changes_only_the_chosen_groups() {
    use crate::glsl::ast::Lang;
    use crate::glsl::program::parse_program_lang;
    let src = "var<private> h:f32;fn f(x:f32)->f32{var p=x; var q=2.; return p*q+.0001;}
@compute @workgroup_size(1) fn c(){
 var a=1.;var b=2.;var e=3.;
 /*@REORDER*/
 h+=a; /*@AND*/
 h*=2.; /*@AND*/
 h-=a*b; /*@END_REORDER*/
 h+=(e /*| e*1. */);
}
";
    let mut m = parse_program_lang(Lang::Wgsl, &[("common", ""), ("pass", src)], "Q").unwrap();
    m.literal_spellings = true;
    let base = SearchState::new(m, true, true).unwrap();
    let n = base.linked_groups();
    // nothing chosen: nothing changes
    let mut s = base.clone();
    assert_eq!(s.randomize(&mut crate::rng::Rng::new(1), &vec![false; n]), 0);
    assert!(s.differences(&base).is_empty());
    // everything chosen, over seeds: something changes, and only parts the moves could reach
    let mut changed = false;
    for seed in 0..20 {
        let mut s = base.clone();
        assert!(s.randomize(&mut crate::rng::Rng::new(seed), &vec![true; n]) > 0);
        for p in s.differences(&base) {
            assert!(
                matches!(
                    p,
                    crate::search::state::Part::Node(_) | crate::search::state::Part::Terms(_) | crate::search::state::Part::Page(_)
                ),
                "{p:?}"
            );
        }
        changed |= !s.differences(&base).is_empty();
    }
    assert!(changed);
}

#[test]
fn literal_spelling_choices() {
    use crate::glsl::ast::Lang;
    use crate::glsl::program::parse_program_lang;
    let src = "@compute @workgroup_size(1) fn c(){var a=vec4(.21,0.,.0001,2.);}";
    let mut m = parse_program_lang(Lang::Wgsl, &[("common", ""), ("pass", src)], "Q").unwrap();
    m.literal_spellings = true;
    let mut s = SearchState::new(m, true, true).unwrap();
    // 0. or .0, and 1e-4 or .0001; .21 and 2. have one spelling
    assert_eq!(s.a.choices.len(), 2);
    let text = |s: &SearchState| crate::wgsl::print::print_decls(&s.module, &s.module.decls, None);
    let first = text(&s);
    assert!(first.contains("0.,1e-4"), "{first}");
    for &c in &s.a.choices.clone() {
        if let Node::Choice { options, .. } = s.module.node_mut(c) {
            options.swap(0, 1);
        }
    }
    let t = text(&s);
    assert!(t.contains(".0,.0001"), "{t}");
}

#[test]
fn shader_reorder_marks_are_forced_groups() {
    use crate::glsl::ast::Lang;
    use crate::glsl::program::parse_program_lang;
    // the members write the same variable: no automatic run, but the author says they commute
    let src = "var<private> h:f32;@compute @workgroup_size(1) fn c(){
 var a=1.;
 /*@REORDER*/
 h+=a; /*@AND*/
 h*=2.;
 h+=3.; /*@AND*/
 h-=a; /*@END_REORDER*/
}
";
    let m = parse_program_lang(Lang::Wgsl, &[("common", ""), ("pass", src)], "Q").unwrap();
    let mut s = SearchState::new(m, true, true).unwrap();
    let a = s.a.clone();
    assert_eq!(a.forced.len(), 1);
    let (block, members) = &a.forced[0];
    assert_eq!(members.iter().map(|x| x.len()).collect::<Vec<_>>(), vec![1, 2, 1]);
    assert!(a.stmt_runs.iter().all(|r| r.0 != *block), "no automatic run overlaps the group");
    let text = |s: &SearchState| crate::wgsl::print::print_decls(&s.module, &s.module.decls, None);
    assert!(!text(&s).contains("__mark__"));
    swap_members(&mut s.module, *block, members, 0, 1);
    assert!(text(&s).contains("h*=2.;h+=3.;h+=a;h-=a;"), "{}", text(&s));
    swap_members(&mut s.module, *block, members, 1, 2);
    assert!(text(&s).contains("h*=2.;h+=3.;h-=a;h+=a;"), "{}", text(&s));
    // the polish tries every pair of them
    let pairs: Vec<_> = s.pair_moves().into_iter().filter(|m| m.0 == PairKind::Forced(0)).collect();
    assert_eq!(pairs.iter().map(|m| (m.1, m.2)).collect::<Vec<_>>(), [(0, 1), (0, 2), (1, 2)]);
    let before = text(&s);
    assert!(s.swap_pair(PairKind::Forced(0), 0, 2) && text(&s).contains("h+=a;h-=a;h*=2.;h+=3.;"), "{}", text(&s));
    assert!(s.swap_pair(PairKind::Forced(0), 0, 2) && text(&s) == before);
    assert!(s.swap_pair(PairKind::ForcedMove(0), 0, 2) && text(&s).contains("h-=a;h+=a;h*=2.;h+=3.;"), "{}", text(&s));
}

/// The program printed with every combination of its statement alternatives (the author's;
/// with `hidden` the build's too).
fn alternative_prints_with(s: &SearchState, check: &dyn Fn(&Module) -> String, hidden: bool) -> Vec<String> {
    let stmt_choices: Vec<Id> =
        s.a.choices
            .iter()
            .copied()
            .filter(|&c| crate::glsl::ast::is_stmt_choice(&s.module, c) && (hidden || !is_hidden(&s.module, c)))
            .collect();
    let mut out = Vec::new();
    let mut t = s.clone();
    for combo in 0..1usize << stmt_choices.len() {
        for (k, &c) in stmt_choices.iter().enumerate() {
            let Node::Choice { options, .. } = t.module.node_mut(c) else { unreachable!() };
            options.sort();
            if combo >> k & 1 == 1 {
                options.swap(0, 1);
            }
        }
        out.push(check(&t.module));
    }
    out
}

fn alternative_prints(s: &SearchState, check: &dyn Fn(&Module) -> String) -> Vec<String> {
    alternative_prints_with(s, check, false)
}

fn is_hidden(m: &Module, c: Id) -> bool {
    matches!(m.node(c), Node::Choice { hidden: true, .. })
}

const WGSL_ALTERNATIVES: &str = "var<private> h:f32;
/*@ALTERNATIVE*/
fn g(t:vec4f,p:vec4f)->vec4f{
 var b=p.w+t.w;
 if(b==0.){return t;}
 return vec4(mix(p.xyz,t.xyz,t.w/b),b);
}
/*@OR*/
fn g(t:vec4f,p:vec4f)->vec4f{
 var c=p.w+t.w; /*@REORDER*/
 h+=1.; /*@AND*/
 h*=2.; /*@END_REORDER*/
 return select(vec4(mix(p.xyz,t.xyz,t.w/c),c),t,c==0.);
} /*@END_ALTERNATIVE*/
fn k(t:vec4f,p:vec4f)->vec4f{
 var b=p.w+t.w;
 /*@ALTERNATIVE*/
 if(b==0.){return t;}
 return vec4(mix(p.xyz,t.xyz,t.w/b),b); /*@OR*/
 var e=b==0.;
 return select(vec4(mix(p.xyz,t.xyz,t.w/b),b),t,e); /*@END_ALTERNATIVE*/
}
@compute @workgroup_size(1) fn c(){var q=g(vec4(h),vec4(1.));h=k(q,q).x+k(q,q).y;}
";

#[test]
fn randomize_reaches_statement_and_declaration_alternatives() {
    use crate::glsl::ast::Lang;
    use crate::glsl::program::parse_program_lang;
    let m = parse_program_lang(Lang::Wgsl, &[("common", ""), ("pass", WGSL_ALTERNATIVES)], "Q").unwrap();
    let base = SearchState::new(m, true, true).unwrap();
    let stmt_choices: Vec<Id> = base
        .a
        .choices
        .iter()
        .copied()
        .filter(|&c| crate::glsl::ast::is_stmt_choice(&base.module, c) && !is_hidden(&base.module, c))
        .collect();
    assert_eq!(stmt_choices.len(), 2);
    let first = |s: &SearchState, c: Id| match s.module.node(c) {
        Node::Choice { options, .. } => options[0],
        _ => unreachable!(),
    };
    let all = vec![true; base.linked_groups()];
    for &c in &stmt_choices {
        let flipped = (0..20).any(|seed| {
            let mut s = base.clone();
            s.randomize(&mut crate::rng::Rng::new(seed), &all);
            first(&s, c) != first(&base, c)
        });
        assert!(flipped, "a strain never picks the other option of {c:?}");
    }
}

#[test]
fn wgsl_statement_and_declaration_alternatives() {
    use crate::glsl::ast::Lang;
    use crate::glsl::minify::{Program, minify_program};
    let program = Program { lang: Lang::Wgsl, substituted_letters: "Q".into(), script_names: vec![] };
    let sources = vec![("common".to_string(), String::new()), ("pass".to_string(), WGSL_ALTERNATIVES.to_string())];
    for (k, passes) in
        [&[][..], &["dce", "inline", "simplify", "inline-multi", "inline-locals", "reuse"][..], &["dce", "inline", "simplify"][..]]
            .into_iter()
            .enumerate()
    {
        let mut m = minify_program(&program, &sources, passes, None, 1, false).unwrap();
        if k == 2 {
            // the greedy passes' every candidate (they run only with a cost)
            for key in crate::glsl::simplify::multi_use_locals(&m) {
                crate::glsl::simplify::inline_local(&mut m, &key);
            }
            for name in crate::glsl::inline::multi_call_functions(&m) {
                crate::glsl::inline::inline_function(&mut m, &name);
            }
            crate::glsl::reuse::reuse_dead_vars(&mut m);
            crate::glsl::dce::remove_dead_code(&mut m);
        }
        let s = SearchState::new(m, true, true).unwrap();
        let check = |m: &Module| crate::wgsl::print::print_module(m, &m.decls, None, true).unwrap();
        let prints = alternative_prints(&s, &check);
        assert_eq!(prints.len(), 4, "two statement alternatives");
        assert_eq!(prints.iter().collect::<HashSet<_>>().len(), 4, "{prints:#?}");
        assert!(prints.iter().any(|p| p.contains("if ") && p.matches("select(").count() == 1), "{prints:#?}");
        assert!(prints.iter().all(|p| !p.contains("__")), "{prints:#?}");
        // the reorder group inside an option is a forced group
        assert_eq!(s.a.forced.len(), 1);
        let pretty = crate::wgsl::print::print_module_pretty(&s.module, &s.module.decls, None).unwrap();
        assert!(pretty.contains("/*|"), "{pretty}");
    }
}

#[test]
fn glsl_es3_swaps_bitwise_operators_and_loop_conditions() {
    let src = "precision highp float;uniform int I;uniform bool B;void main(){int a=I&3;bool c=B^^true;for(int i=0;i<I;i++)a+=i;gl_FragColor=vec4(a,c,0,0);}";
    let ops = |es3: bool| -> Vec<&'static str> {
        let mut m = parse_program(&[("common", ""), ("scene", src)]).unwrap();
        m.glsl_es3 = es3;
        let s = SearchState::new(m, true, false).unwrap();
        let mut v: Vec<&'static str> =
            s.a.operands
                .iter()
                .map(|&n| match s.module.node(n) {
                    Node::Binary { op, .. } => *op,
                    _ => unreachable!(),
                })
                .collect();
        v.sort();
        v
    };
    assert_eq!(ops(false), vec!["^^"]);
    assert_eq!(ops(true), vec!["&", "<", "^^"]);
}

#[test]
fn wgsl_float_constructor_literals_are_choices() {
    use crate::glsl::ast::Lang;
    use crate::glsl::program::parse_program_lang;
    let src = "var<private> h:vec3f;@compute @workgroup_size(1) fn c(){h=vec3f(1,h.x,-2.)+vec3(1,2,3)+vec3f(f32(4),1.5,0x10);}";
    let m = parse_program_lang(Lang::Wgsl, &[("common", ""), ("pass", src)], "").unwrap();
    let mut s = SearchState::new(m, true, true).unwrap();
    let check = |m: &Module| crate::wgsl::print::print_module(m, &m.decls, None, true).unwrap();
    // 1, -2. and f32's 4 (not the generic vec3's, not 1.5 or the hex)
    let ints: Vec<Id> = s.a.choices.iter().copied().filter(|&c| matches!(s.module.node(c), Node::Choice { options, hidden: true } if options.len() == 2 && matches!(s.module.node(options[0]), Node::Literal(l) if !l.is_float))).collect();
    assert_eq!(ints.len(), 3, "{}", check(&s.module));
    let p = check(&s.module);
    assert!(p.contains("vec3f(1,h.x,-2)") && p.contains("f32(4)") && p.contains("vec3(1,2,3)"), "{p}");
    for &c in &ints {
        swap_choice(&mut s.module, c, 1);
    }
    let p = check(&s.module);
    assert!(p.contains("vec3f(1.,h.x,-2.)") && p.contains("f32(4.)") && p.contains("vec3(1,2,3)"), "{p}");
}

#[test]
fn wgsl_select_returns() {
    use crate::glsl::ast::Lang;
    use crate::glsl::program::parse_program_lang;
    let src = "var<private> h:f32;
fn f(x:f32,y:f32)->f32{if(x<y){return x*2.;}return y;}
fn g(x:f32)->f32{if(x<1.){return h;}else{return x;}}
fn n(x:f32)->f32{if(x<1.){return 1.;}return 2.;}
fn s(x:f32)->f32{if(x<1.){h=x;return x;}return 2.*x;}
fn w(x:f32)->f32{if(x<1.){return f(x,x);}return x;}
@compute @workgroup_size(1) fn c(){h=f(h,1.)+g(h)+n(h)+s(h)+w(h);}
";
    let m = parse_program_lang(Lang::Wgsl, &[("common", ""), ("pass", src)], "").unwrap();
    let s = SearchState::new(m, true, true).unwrap();
    let check = |m: &Module| crate::wgsl::print::print_module(m, &m.decls, None, true).unwrap();
    let prints = alternative_prints_with(&s, &check, true);
    // f, g and w (a pure function's call): three choices; n's values are abstract, s writes
    assert_eq!(prints.len(), 8, "{prints:#?}");
    let all = prints.iter().find(|p| p.matches("select(").count() == 3).unwrap();
    assert!(
        all.contains("return select(y,x*2.,x<y);")
            && all.contains("return select(x,h,x<1.);")
            && all.contains("return select(x,f(x,x),x<1.);"),
        "{all}"
    );
    assert!(!all.contains("select(2.") && !all.contains("select(2.*x"), "{all}");
    assert!(prints.iter().any(|p| !p.contains("select(")));
    // every print parses again
    for p in &prints {
        parse_program_lang(Lang::Wgsl, &[("common", ""), ("pass", p)], "").unwrap();
    }
}

#[test]
fn glsl_statement_and_declaration_alternatives() {
    let src = "precision highp float;uniform vec4 V;
/*@ALTERNATIVE*/
vec4 g(vec4 t, vec4 p) {
 float b = p.w + t.w;
 if (b == 0.) return t;
 return vec4(mix(p.xyz, t.xyz, t.w / b), b);
}
/*@OR*/
vec4 g(vec4 t, vec4 p) {
 float b = p.w + t.w;
 return mix(vec4(mix(p.xyz, t.xyz, t.w / b), b), t, float(b == 0.));
}
/*@END_ALTERNATIVE*/
void main() {
 vec4 c = g(V, V.yxzw);
 /*@ALTERNATIVE*/
 gl_FragColor = c; /*@OR*/
 vec4 d = c.wzyx;
 gl_FragColor = d + d.x; /*@END_ALTERNATIVE*/
}
";
    use crate::glsl::minify::{Program, minify_program};
    let program = Program { lang: crate::glsl::ast::Lang::Glsl, substituted_letters: String::new(), script_names: vec![] };
    let sources = vec![("common".to_string(), String::new()), ("scene".to_string(), src.to_string())];
    let all = &crate::glsl::minify::PASSES[..];
    for m in [parse_program(&[("common", ""), ("scene", src)]).unwrap(), minify_program(&program, &sources, all, None, 1, false).unwrap()] {
        let s = SearchState::new(m, true, true).unwrap();
        let check = |m: &Module| crate::glsl::print::print_module(m, &m.decls, true).unwrap();
        let prints = alternative_prints(&s, &check);
        assert_eq!(prints.iter().collect::<HashSet<_>>().len(), 4, "{prints:#?}");
        assert!(prints.iter().any(|p| p.contains("float(b==0.)")), "{prints:#?}");
        let pretty = crate::glsl::print::print_module_pretty(&s.module, &s.module.decls, None).unwrap();
        assert!(pretty.contains("/*|"), "{pretty}");
    }
}

#[test]
fn statement_alternatives_inside_a_block() {
    use crate::glsl::ast::Lang;
    use crate::glsl::minify::{Program, minify_program};
    // one statement each, alike but for the value: an expression alternative
    let src = "var<private> h:f32;@compute @workgroup_size(1) fn c(){
 /*@ALTERNATIVE*/
 var w = h * 2. - 1.; /*@OR*/
 var w = h / .5 - 1.; /*@END_ALTERNATIVE*/
 /*@ALTERNATIVE*/
 h = w; /*@OR*/
 h = w * 1.; /*@END_ALTERNATIVE*/
 /*@ALTERNATIVE*/
 var q = w; h += q; /*@OR*/
 h += w; h *= 1.5; /*@END_ALTERNATIVE*/
 h -= 1.;
}
";
    let src = src.replace(
        " h -= 1.;",
        " h -= max(h,
 /*@ALTERNATIVE*/
 1., /*@OR*/
 1.5, /*@END_ALTERNATIVE*/
 h);",
    );
    let program = Program { lang: Lang::Wgsl, substituted_letters: "Q".into(), script_names: vec![] };
    let sources = vec![("common".to_string(), String::new()), ("pass".to_string(), src)];
    let m = minify_program(&program, &sources, &[], None, 1, false).unwrap();
    let s = SearchState::new(m, true, true).unwrap();
    let stmt = s.a.choices.iter().filter(|&&c| crate::glsl::ast::is_stmt_choice(&s.module, c)).count();
    assert_eq!((s.a.choices.len(), stmt), (4, 1));
    let check = |m: &Module| crate::wgsl::print::print_module(m, &m.decls, None, true).unwrap();
    let prints = alternative_prints(&s, &check);
    assert!(prints[0].ends_with("var q=w;h+=q;h-=max(h,1.,h);}") && prints[1].ends_with("h+=w;h*=1.5;h-=max(h,1.,h);}"), "{prints:#?}");
    // and through the passes
    let all = ["dce", "inline", "simplify", "inline-multi", "inline-locals", "reuse"];
    let m = minify_program(&program, &sources, &all, None, 1, false).unwrap();
    let s = SearchState::new(m, true, true).unwrap();
    for p in alternative_prints(&s, &check) {
        assert!(p.contains("h-=max(h,1"), "{p}");
    }
}

#[test]
fn statement_alternative_errors() {
    use crate::glsl::ast::Lang;
    use crate::glsl::program::parse_program_lang;
    let err = |src: &str| parse_program_lang(Lang::Wgsl, &[("common", ""), ("pass", src)], "Q").unwrap_err();
    let entry = "@compute @workgroup_size(1) fn c(){}";
    // functions with different headers
    let e = err(&format!(
        "/*@ALTERNATIVE*/
fn f(a:f32)->f32{{return a;}}
/*@OR*/
fn f(b:f32)->f32{{return b;}}
/*@END_ALTERNATIVE*/
{entry}"
    ));
    assert!(e.contains("same header"), "{e}");
    // the code after an option declaring its name again
    let e = err(&format!(
        "fn f(a:f32)->f32{{var x=a;
/*@ALTERNATIVE*/
var y=x;x+=y; /*@OR*/
x*=2.; /*@END_ALTERNATIVE*/
var y=x;return y;}}
{entry}"
    ));
    assert!(e.contains("prints without braces"), "{e}");
    // an option's declaration clashing with the code around it
    let e = err(&format!(
        "fn f(a:f32)->f32{{var x=a;
/*@ALTERNATIVE*/
return x; /*@OR*/
var x=2.;return x; /*@END_ALTERNATIVE*/
}}
{entry}"
    ));
    assert!(e.contains("prints without braces"), "{e}");
    // an alternative between declarations of something else than functions
    let e = err(&format!(
        "/*@ALTERNATIVE*/
const k = 1.; /*@OR*/
const k = 2.; /*@END_ALTERNATIVE*/
{entry}"
    ));
    assert!(e.contains("whole functions"), "{e}");
    // an alternative of expressions with a comment inside
    let e = err(&format!(
        "fn f(a:f32)->f32{{return a +
/*@ALTERNATIVE*/
1. /*@OR*/
2. // two
/*@END_ALTERNATIVE*/
;}}
{entry}"
    ));
    assert!(e.contains("without comments"), "{e}");
}

#[test]
fn shader_reorder_terms_are_term_groups() {
    use crate::glsl::ast::Lang;
    use crate::glsl::program::parse_program_lang;
    let src = "var<private> h:f32;@compute @workgroup_size(1) fn c(){\n var a=1.;\n h=(a\n  /*@REORDER*/\n  + a*2. /*@AND*/\n  - 3. /*@AND*/\n  + h /*@END_REORDER*/\n  )/2.;\n}\n";
    let m = parse_program_lang(Lang::Wgsl, &[("common", ""), ("pass", src)], "Q").unwrap();
    assert_eq!(m.info.term_groups.len(), 1);
    let mut s = SearchState::new(m, true, true).unwrap();
    let a = s.a.clone();
    assert_eq!(a.terms.len(), 1);
    assert!(a.operands.iter().all(|n| !a.terms[0].contains(n)));
    let text = |s: &SearchState| crate::wgsl::print::print_decls(&s.module, &s.module.decls, None);
    assert!(text(&s).contains("h=(a+a*2.-3.+h)/2.;"), "{}", text(&s));
    swap_terms(&mut s.module, a.terms[0][0], a.terms[0][1]);
    assert!(text(&s).contains("h=(a-3.+a*2.+h)/2.;"), "{}", text(&s));
    swap_terms(&mut s.module, a.terms[0][0], a.terms[0][2]);
    assert!(text(&s).contains("h=(a+h+a*2.-3.)/2.;"), "{}", text(&s));
    let relocated = s.pair_moves().into_iter().filter(|m| m.0 == PairKind::TermsMove(0)).map(|m| (m.1, m.2));
    assert_eq!(relocated.collect::<Vec<_>>(), [(0, 2), (2, 0)]);
    assert!(s.swap_pair(PairKind::TermsMove(0), 0, 2) && text(&s).contains("h=(a+a*2.-3.+h)/2.;"), "{}", text(&s));
    assert!(s.swap_pair(PairKind::TermsMove(0), 2, 0) && text(&s).contains("h=(a+h+a*2.-3.)/2.;"), "{}", text(&s));
}

#[test]
fn pinned_and_kept_names() {
    use crate::glsl::ast::Lang;
    use crate::glsl::program::parse_program_lang;
    let src = "var<private> heat/*@NAME H*/:f32;var<private> cold_one/*@KEEP*/:f32;fn helper(v:f32)->f32{return v*2.;}@compute @workgroup_size(1) fn c(){\n for(var i=0;i<2;i++){heat+=helper(f32(i));}\n for(var i=0;i<3;i++){cold_one+=f32(i);}\n}\n";
    let m = parse_program_lang(Lang::Wgsl, &[("common", ""), ("pass", src)], "Q").unwrap();
    assert_eq!(m.info.pins.len(), 2);
    let mut s = SearchState::new(m, true, true).unwrap();
    s.pinned = std::sync::Arc::new([("heat".to_string(), "H".to_string()), ("v".to_string(), "v".to_string())].into_iter().collect());
    s.kept_names = std::sync::Arc::new(["cold_one".to_string()].into_iter().collect());
    s.keep_short = true;
    s.ungroup_locals();
    s.apply_names();
    let text = crate::wgsl::print::print_decls(&s.module, &s.module.decls, None);
    assert!(text.contains("var<private>H:f32;") && text.contains("cold_one:f32") && text.contains("(v:f32)"), "{text}");
    // both loops keep `i`, as written
    assert_eq!(text.matches("var i=0").count(), 2, "{text}");
}

#[test]
fn letter_moves_rename_everywhere_and_keep_fixed_names() {
    use crate::glsl::print::print_decls;
    let src = "precision highp float;uniform float T;float wave(float p){return sin(p*T);}void main(){float x=wave(1.);gl_FragColor=vec4(x,wave(x),0,1);}";
    let mut s = SearchState::new(parse_program(&[("common", ""), ("scene", src)]).unwrap(), true, false).unwrap();
    s.pinned = std::sync::Arc::new([("wave".to_string(), "w".to_string())].into_iter().collect());
    s.letter_moves = 1.0;
    s.ungroup_locals();
    s.apply_names();
    let before = print_decls(&s.module, &s.module.decls);
    let swaps = s.letter_swaps();
    // `w` is pinned: never moved; every used letter may go to any other free letter
    let w = 22;
    assert!(!swaps.is_empty() && swaps.iter().all(|&(p, q)| p != w && q != w), "{swaps:?}");
    // the used `a` to the unused `Z`: every `a` becomes `Z`
    assert_eq!(
        before,
        "precision highp float;uniform float a;float w(float b){return sin(b*a);}void main(){float a=w(1.);gl_FragColor=vec4(a,w(a),0,1);}"
    );
    s.swap_letters(0, 51);
    s.verify().unwrap();
    let after = print_decls(&s.module, &s.module.decls);
    assert_eq!(
        after,
        "precision highp float;uniform float Z;float w(float b){return sin(b*Z);}void main(){float Z=w(1.);gl_FragColor=vec4(Z,w(Z),0,1);}"
    );
    // back
    s.swap_letters(0, 51);
    s.apply_names();
    assert_eq!(print_decls(&s.module, &s.module.decls), before);
}

#[test]
fn wgsl_runs_respect_barriers_and_pointers() {
    // independent: one run
    assert_eq!(wgsl_runs("var a=1.;var b=2.;h=a+b;"), vec![(0, 2)]);
    // a barrier splits the run
    assert_eq!(wgsl_runs("g[0]=1.;h=2.;workgroupBarrier();g[2]=3.;var a=4.;"), vec![(0, 2), (3, 5)]);
    // a subgroup's value depends on what ran before; a view of a buffer is a pointer
    assert_eq!(wgsl_runs("g[0]=1.;h=2.;let s=subgroupAdd(h);g[2]=3.;var a=4.;"), vec![(0, 2), (3, 5)]);
    assert_eq!(wgsl_runs("let p=bufferView<vec2f>(&g,0);p[0]=1.;bufferView<vec2f>(&g,0)[0]=2.;var a=4.;var b=5.;"), vec![(3, 5)]);
    // `w(&a)` writes a: it can't pass the read of a
    assert_eq!(wgsl_runs("var a=1.;var b=2.;w(&a);h=a;"), vec![(0, 2)]);
    // a pointer local may alias anything: its statements stay put
    assert_eq!(wgsl_runs("var a=1.;var b=2.;let p=&a;*p=3.;h=b;"), vec![(0, 2)]);
    // the script fills in the substituted letter: its statements stay put
    assert_eq!(wgsl_runs("var a=1.;var b=2.;Q[0]=a;h=b;"), vec![(0, 2)]);
}

#[test]
fn wgsl_swizzles_skip_struct_fields() {
    use crate::glsl::ast::Lang;
    use crate::glsl::program::parse_program_lang;
    let src = "struct S{x:f32,q:f32}var<private> s:S;var<private> v:vec4f;@compute @workgroup_size(1) fn c(){v.x=s.x+v.y+v.ba.x+s.q;}";
    let m = parse_program_lang(Lang::Wgsl, &[("common", ""), ("pass", src)], "").unwrap();
    let s = SearchState::new(m, true, true).unwrap();
    let names: Vec<String> = s.a.swizzles.iter().map(|(n, _)| any_name(&s.module, *n).to_string()).collect();
    // `.x` is also a field name: left alone; stpq letters are no WGSL swizzle (`q` is a field)
    let mut names = names;
    names.sort();
    // `.ba` starts as xyzw letters
    assert_eq!(names, ["y", "zw"]);
    assert_eq!(s.a.field_sets, 2);
}

/// Uniform blocks in the search: they keep their order, their members are names of the module or, with
/// an instance, fields, and the script gets the new names of both.
#[test]
fn uniform_blocks_in_the_search() {
    use crate::glsl::parse::parse;
    use crate::glsl::program::{PrintMode, split_program};
    use crate::rng::Rng;
    let common = "precision highp float;struct Lamp{vec3 at;float size;};uniform First{vec4 tint;};uniform float T;layout(std140)uniform Second{Lamp lamps[2];}second;uniform Third{float w;};";
    let scene = "out vec4 A;void main(){vec4 c=tint*T;for(int i=0;i<2;i++)c+=second.lamps[i].at.x*second.lamps[i].size;A=c;}";
    let start = SearchState::new(parse_program(&[("common", common), ("scene", scene)]).unwrap(), true, true).unwrap();
    let mut rand = Rng::new(3);
    let mut s = start;
    let mut names = HashSet::new();
    for _ in 0..200 {
        s.mutate(&mut rand);
        let mut now = s.clone();
        now.apply_names();
        now.verify().unwrap();
        let of: std::collections::HashMap<String, String> = now.uniforms().into_iter().collect();
        let code = split_program(&mut now.module, PrintMode::Checked, None).unwrap()[0].clone();
        let m = parse(&code).unwrap();
        let blocks: Vec<&str> =
            m.decls.iter().filter(|&&d| matches!(m.node(d), Node::UniformBlock { .. })).map(|&d| m.name(d).unwrap()).collect();
        assert_eq!(blocks, ["First", "Second", "Third"].map(|b| of[b].as_str()), "{code}");
        assert!(code.contains(&format!("vec4 {};", of["tint"])) && code.contains(&format!("float {};", of[".size"])), "{code} {of:?}");
        names.insert(blocks.join(" "));
    }
    assert!(names.len() > 5, "{names:?}");
}
