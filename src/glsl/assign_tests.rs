//! Assignments, ++ / -- and the comma operator inside expressions: parsing, printing (precedence
//! and round trip) and the passes keeping the order of evaluation.

use crate::glsl::ast::{Id, Module, Node};
use crate::glsl::effects::walk;
use crate::glsl::parse::parse;
use crate::glsl::print::{print_module, print_module_pretty};
use crate::glsl::program::{PrintMode, parse_program, split_program};
use crate::glsl::tree::lhs_root;
use crate::glsl::{dce, inline, minify, simplify};
use crate::search::state::SearchState;

/// The minimal print of a module (round trip checked).
fn min(m: &Module) -> String {
    print_module(m, &m.decls, true).unwrap()
}

/// A main body in a module with the usual declarations.
fn module(body: &str) -> String {
    format!(
        "precision highp float;uniform float T;float g;void main(){{float a=T,b=T*2.,c=T*3.;int i=0,j=1;{body}gl_FragColor=vec4(a,b,c,g);}}"
    )
}

/// The print of main's body statements (after the declarations of `module`).
fn body_of(text: &str) -> String {
    let start = text.find("j=1;").unwrap() + 4;
    let end = text.find("gl_FragColor=vec4(a,b,c,g)").unwrap();
    text[start..end].to_string()
}

fn roundtrip(body: &str) -> String {
    let m = parse(&module(body)).unwrap_or_else(|e| panic!("{body}: {e}"));
    print_module_pretty(&m, &m.decls, None).unwrap_or_else(|e| panic!("{body}: {e}"));
    body_of(&min(&m))
}

#[test]
fn parse_and_print() {
    // (source, minimal print)
    let cases = [
        ("a=b=c;", "a=b=c;"),
        ("a+=b-=c;", "a+=b-=c;"),
        ("a=sin(b+=.7)*b;", "a=sin(b+=.7)*b;"),
        ("a=b*(c=c+1.);", "a=b*(c=c+1.);"),
        ("a=(b=c);", "a=b=c;"),
        ("i=j++ + ++i;", "i=j++ + ++i;"),
        ("i=j-- - --i;", "i=j-- - --i;"),
        ("i=-(++j);", "i=-++j;"),
        ("i=-(--j);", "i=- --j;"),
        ("++i;", "i++;"),
        ("--i;", "i--;"),
        ("i++;", "i++;"),
        ("a=(b=1.,c);", "a=(b=1.,c);"),
        ("a=(b,c,a);", "a=(b,c,a);"),
        ("a=max((b,c),a);", "a=max((b,c),a);"),
        ("a=max(b=1.,c);", "a=max(b=1.,c);"),
        ("a=a>0.?b=1.:c;", "a=a>0.?b=1.:c;"),
        ("a=a>0.?b:(c=1.);", "a=a>0.?b:(c=1.);"),
        ("a=a>0.?b:c=1.;", "a=a>0.?b:(c=1.);"),
        ("a=(a>0.?b:c)+1.;", "a=(a>0.?b:c)+1.;"),
        ("a=(b=c)>0.?b:c;", "a=(b=c)>0.?b:c;"),
        ("a=a>0.?(b,c):a;", "a=a>0.?(b,c):a;"),
        ("a>0.?b=1.:c++;", "a>0.?b=1.:c++;"),
        ("a>0.&&(b=1.)>0.;", "a>0.&&(b=1.)>0.;"),
        ("b=1.,c++;", "b=1.,c++;"),
        ("if(a>0.)b=c=1.,c++;", "if(a>0.)b=c=1.,c++;"),
        ("if((a=b)>0.)c=1.;", "if((a=b)>0.)c=1.;"),
        ("for(i=0,j=0;i<4;i++,j++)a+=b;", "for(i=0,j=0;i<4;i++,j++)a+=b;"),
        ("for(;i++<4;)a+=b;", "for(;i++<4;)a+=b;"),
        ("while((a-=1.)>0.)b++;", "while((a-=1.)>0.)b++;"),
        ("vec4 t=vec4(a);a=b*(t=t.zxyw).x;", "vec4 t=vec4(a);a=b*(t=t.zxyw).x;"),
        ("vec3 v=vec3(a);v.xy+=v.z+=1.;", "vec3 v=vec3(a);v.xy+=v.z+=1.;"),
        ("vec3 v=vec3(a);a=v[i++];", "vec3 v=vec3(a);a=v[i++];"),
        ("float d=(b=1.,2.);", "float d=(b=1.,2.);"),
        ("a=(b=c)*(c=a);", "a=(b=c)*(c=a);"),
    ];
    let mut bad = Vec::new();
    for (src, want) in cases {
        let got = roundtrip(src);
        if got != want {
            bad.push(format!("{src}: got {got} want {want}"));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

#[test]
fn parse_errors() {
    for body in ["1.=a;", "a+b=c;", "(a+b)++;", "++(a+b);", "a=b+c=1.;", "a+b;", "sin(a)=b;"] {
        assert!(parse(&module(body)).is_err(), "{body} parsed");
    }
}

#[test]
fn tree_shape() {
    let m = parse("void main(){float a,b,c;a=b=c;a=b++ + ++c;}").unwrap();
    let Node::Function { body, .. } = m.node(m.decls[0]) else { unreachable!() };
    let Node::Block { stmts, .. } = m.node(*body) else { unreachable!() };
    // right associative
    let Node::Assign { rhs, .. } = m.node(stmts[3]) else { panic!() };
    assert!(matches!(m.node(*rhs), Node::Assign { op: "=", .. }));
    let Node::Assign { rhs, .. } = m.node(stmts[4]) else { panic!() };
    let Node::Binary { left, right, .. } = m.node(*rhs) else { panic!() };
    assert!(matches!(m.node(*left), Node::IncDec { op: "++", prefix: false, .. }));
    assert!(matches!(m.node(*right), Node::IncDec { op: "++", prefix: true, .. }));
}

fn main_stmts(m: &Module) -> Vec<Id> {
    let f = m.decls.iter().copied().find(|&d| m.name(d) == Some("main")).unwrap();
    let Node::Function { body, .. } = m.node(f) else { unreachable!() };
    let Node::Block { stmts, .. } = m.node(*body) else { unreachable!() };
    stmts.clone()
}

/// Names assigned anywhere in main.
fn writes_to(m: &Module, name: &str) -> usize {
    let f = m.decls.iter().copied().find(|&d| m.name(d) == Some("main")).unwrap();
    walk(m, f)
        .into_iter()
        .filter(|&n| match m.node(n) {
            Node::Assign { lhs, .. } | Node::IncDec { lhs, .. } => m.name(lhs_root(m, *lhs)) == Some(name),
            _ => false,
        })
        .count()
}

#[test]
fn operands_never_swap_across_a_write() {
    let src = "precision highp float;uniform float T;void main(){float a=T,b=T*2.;float x=a*(a=b),y=(b=a)+b,z=a*b;gl_FragColor=vec4(x,y,z,a>0.&&(b=1.)>0.);}";
    let m = parse_program(&[("common", ""), ("scene", src)]).unwrap();
    let s = SearchState::new(m, true, false).unwrap();
    let m = &s.module;
    for &op in &s.a.operands {
        assert!(!crate::glsl::effects::has_writes(m, op), "operands of {:?} may swap", m.node(op));
    }
    // a*b still swaps
    assert!(s.a.operands.iter().any(|&n| matches!(m.node(n), Node::Binary { op: "*", left, right }
        if matches!(m.node(*left), Node::Ident { .. }) && matches!(m.node(*right), Node::Ident { .. }))));
}

#[test]
fn statement_runs_see_writes_in_expressions() {
    // x=b and the write of b inside the next statement may not trade places; y=1. and z=2. may
    let src = "precision highp float;uniform float T;void main(){float b=T,x,y,z;x=b;y=sin(b=2.);z=1.;gl_FragColor=vec4(x,y,z,b);}";
    let m = parse_program(&[("common", ""), ("scene", src)]).unwrap();
    let s = SearchState::new(m, true, false).unwrap();
    let st = main_stmts(&s.module);
    let k = |text: &str| st.iter().position(|&x| min_stmt(&s.module, x) == text).unwrap();
    let (xb, yb, z1) = (k("x=b"), k("y=sin(b=2.)"), k("z=1."));
    let runs: Vec<(usize, usize)> =
        s.a.stmt_runs
            .iter()
            .filter(|&&(block, _, _)| matches!(s.module.node(block), Node::Block { stmts, .. } if *stmts == st))
            .map(|&(_, lo, hi)| (lo, hi))
            .collect();
    assert!(!runs.iter().any(|&(lo, hi)| lo <= xb && yb < hi), "x=b and y=sin(b=2.) in one run");
    assert!(runs.iter().any(|&(lo, hi)| lo <= yb && z1 < hi), "y=sin(b=2.) and z=1. should be a run");
}

fn min_stmt(m: &Module, s: Id) -> String {
    let mut p = crate::glsl::print::Printer::new(false, None);
    match m.node(s) {
        Node::Assign { .. } | Node::IncDec { .. } => p.expr(m, s, false),
        Node::CallStmt { call } => p.expr(m, *call, false),
        _ => return String::new(),
    }
    p.out.into_text().text
}

#[test]
fn dce_keeps_writes() {
    // an unused local whose value assigns stays, a comma's left operand without effect goes
    let mut m = parse(&module("float u=(a=3.);b=(1.,c);c=(c++,a);")).unwrap();
    dce::remove_dead_code(&mut m);
    let text = min(&m);
    assert!(text.contains(",u=a=3.;b=c;c=(c++,a);"), "{text}");
    // && / || / ?: keep a right side that assigns
    let mut m = parse(&module("b=a>0.||(c=1.)>0.?1.:0.;b=true?a:(c=2.);b=a>0.&&true?b:c;")).unwrap();
    dce::remove_dead_code(&mut m);
    let text = min(&m);
    assert!(text.contains(";b=a>0.||(c=1.)>0.?1.:0.;b=a;b=a>0.?b:c;"), "{text}");
}

#[test]
fn simplify_keeps_the_order() {
    // v reads a before the write in its use's statement: not substituted
    let mut m = parse(&module("float v=a*2.;b=(a=2.)+v;")).unwrap();
    simplify::simplify_all(&mut m);
    let text = min(&m);
    assert!(text.contains(",v=a*2.;b=(a=2.)+v;"), "{text}");
    // a = a + (a = 2.) doesn't become a += (a = 2.); a = a + b does
    let mut m = parse(&module("a=a+(a=2.);b=b+c;")).unwrap();
    simplify::simplify_all(&mut m);
    let text = min(&m);
    assert!(text.contains(";a=a+(a=2.);b+=c;"), "{text}");
    // compound assignment inside an expression
    let mut m = parse(&module("b=sin(c=c*a);")).unwrap();
    simplify::simplify_all(&mut m);
    let text = min(&m);
    assert!(text.contains(";b=sin(c*=a);"), "{text}");
}

#[test]
fn inline_respects_writes() {
    // the parameter is written: the argument may not become the target
    let src =
        "precision highp float;uniform float T;float f(float x){return(x+=1.)*x;}void main(){float a=T;gl_FragColor=vec4(f(a),a,0,1);}";
    let mut m = parse(src).unwrap();
    inline::inline_single_calls(&mut m);
    assert_eq!(writes_to(&m, "a"), 0, "{}", min(&m));
    // the body writes g, the argument reads it: substituting would read the new value
    let src = "precision highp float;uniform float T;float g;float f(float x){return(g=3.)+x;}void main(){g=T;gl_FragColor=vec4(f(g));}";
    let mut m = parse(src).unwrap();
    inline::inline_single_calls(&mut m);
    let text = min(&m);
    assert!(!text.contains("(g=3.)+g"), "{text}");
    // a statement that assigns before the call: the body may not move in front of it
    let src = "precision highp float;uniform float T;float f(float x){float y=x*x;return y+x;}void main(){float a=T,b;b=(a=2.)+f(a);gl_FragColor=vec4(b);}";
    let mut m = parse(src).unwrap();
    inline::inline_single_calls(&mut m);
    let text = min(&m);
    assert!(text.contains("b=(a=2.)+f(a)"), "{text}");
    // an expression function that writes a local of the caller's argument still inlines safely
    let src = "precision highp float;uniform float T;float f(float x){return x*x;}void main(){float a=T;gl_FragColor=vec4(f(a+=1.));}";
    let mut m = parse(src).unwrap();
    inline::inline_single_calls(&mut m);
    assert_eq!(writes_to(&m, "a"), 1, "{}", min(&m));
}

#[test]
fn whole_pipeline_with_assignment_expressions() {
    let scene = "precision highp float;uniform float T;float seed;float rnd(){return fract(sin(seed+=.7)*seed);}\
        vec3 sphere,walls;float hit(vec3 o,vec3 d){float b=dot(o,d),det=b*b-dot(o,o)+1.,t;\
        if(det<0.)return-1.;det=sqrt(det);return .0001<(t=b-det)?t:b+det;}\
        void main(){vec4 tint=vec4(1,.5,.2,1);seed=T;sphere=walls=-vec3(T).zxy;float a=0.;int i=0;\
        for(int k=0;k<4;k++)a+=hit(sphere,walls)*rnd()*(tint=tint.zxyw).x,i++;\
        gl_FragColor=vec4(a,i>2?a=1.:a,tint.y,1);}";
    let sources = vec![("common".to_string(), String::new()), ("scene".to_string(), scene.to_string())];
    let mut m = minify::minify_tree(&sources, &["dce", "inline", "simplify", "reuse"], None, 1, false).unwrap();
    let code = split_program(&mut m, PrintMode::Checked, None).unwrap();
    let text = &code[1];
    for want in ["seed+=.7", "tint=tint.zxyw", "sphere=walls=", "a=1."] {
        assert!(text.contains(want), "{want} lost: {text}");
    }
    let mut s = SearchState::new(m, true, true).unwrap();
    s.apply_names();
    s.verify().unwrap();
    split_program(&mut s.module, PrintMode::Checked, None).unwrap();
}

#[test]
fn statement_runs_see_builtin_variables() {
    // the three writes of gl_FragColor keep their order
    let src = "precision highp float;uniform float T;void main(){float a=T;gl_FragColor=vec4(a);gl_FragColor*=.05;gl_FragColor.w=1.;a=2.;}";
    let m = parse_program(&[("common", ""), ("scene", src)]).unwrap();
    let s = SearchState::new(m, true, false).unwrap();
    let st = main_stmts(&s.module);
    let first = st.iter().position(|&x| min_stmt(&s.module, x) == "gl_FragColor=vec4(a)").unwrap();
    for &(_, lo, hi) in &s.a.stmt_runs {
        assert!(hi - lo < 2 || lo > first + 1 || hi <= first, "run {lo}..{hi} reorders gl_FragColor writes");
    }
}
