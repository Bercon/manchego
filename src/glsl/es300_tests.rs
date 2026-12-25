//! GLSL ES 3.00 syntax beyond GLSL ES 1.00: parsing, the printer's round trip, and the passes and
//! the search keeping its meaning.

use crate::glsl::minify;
use crate::glsl::program::{PrintMode, parse_program, split_program};
use crate::search::state::SearchState;

/// The program part printed after the parse alone (round trip checked).
fn printed(scene: &str) -> String {
    let mut m = parse_program(&[("common", "precision highp float;uniform float T;"), ("scene", scene)]).unwrap();
    split_program(&mut m, PrintMode::Checked, None).unwrap()[1].clone()
}

/// The program part after every pass and a search state with its names applied (both checked).
fn minified(scene: &str) -> String {
    let sources =
        vec![("common".to_string(), "precision highp float;uniform float T;".to_string()), ("scene".to_string(), scene.to_string())];
    let mut m = minify::minify_tree(&sources, &["dce", "inline", "simplify", "reuse"], None, 1, false).unwrap();
    let code = split_program(&mut m, PrintMode::Checked, None).unwrap()[1].clone();
    let mut s = SearchState::new(m, true, true).unwrap();
    s.apply_names();
    s.verify().unwrap();
    split_program(&mut s.module, PrintMode::Checked, None).unwrap();
    code
}

#[test]
fn for_with_several_declarations() {
    let src = "out vec4 O;void main(){for(float t=0.,i=0.;i<9.;i++)t+=i,O+=t;}";
    assert_eq!(printed(src), src);
    assert!(minified(src).contains("for(float"), "{}", minified(src));
}

#[test]
fn do_while() {
    let src = "out vec4 O;void main(){float a=T;do a*=2.;while(a<9.);O=vec4(a);}";
    assert_eq!(printed(src), src);
    let src = "out vec4 O;void main(){float a=T;do{a*=2.;a+=1.;}while(a<9.);O=vec4(a);}";
    assert_eq!(printed(src), src);
    // a false condition still runs the body once
    let out = minified("out vec4 O;void main(){float a=T;do{a*=2.;}while(false);O=vec4(a);}");
    assert!(out.contains("*=2.") || out.contains("*2."), "{out}");
}

#[test]
fn switch() {
    let src = "out vec4 O;void main(){int i=int(T);float a=0.;switch(i){case 0:a=1.;break;case 1:case 2:a=2.;default:a+=3.;}O=vec4(a);}";
    assert_eq!(printed(src), src);
    // code after a break is dead only up to the next label; nested blocks stay
    let out = minified(
        "out vec4 O;void main(){int i=int(T);float a=0.;switch(i){case 0:a=1.;break;a=7.;case 1:{float b=T;a=b*b;}break;default:a+=3.;}O=vec4(a);}",
    );
    assert!(!out.contains("7."), "dead code kept: {out}");
    for want in ["case 0:", "case 1:", "default:", "+=3."] {
        assert!(out.contains(want), "{want} lost: {out}");
    }
}

#[test]
fn switch_rejects_a_statement_before_the_first_label() {
    let bad = "out vec4 O;void main(){switch(int(T)){O=vec4(1);case 0:break;}}";
    assert!(parse_program(&[("common", "precision highp float;uniform float T;"), ("scene", bad)]).is_err());
}

#[test]
fn literals() {
    // uints print as written, octals as decimals, a float's f is dropped
    let out = printed("out vec4 O;void main(){uint a=7u+0x1Fu;int b=010;float c=1.5f+2e1F;O=vec4(float(a),b,c,0);}");
    assert!(out.contains("7u+0x1Fu"), "{out}");
    assert!(out.contains("b=8"), "{out}");
    assert!(out.contains("1.5+20."), "{out}");
    let out = minified("out vec4 O;void main(){uint a=uint(T)*3u;O=vec4(float(a>>1u));}");
    assert!(out.contains("3u") && out.contains("1u"), "{out}");
}

#[test]
fn arrays() {
    let src = "out vec4 O;const float W[3]=float[3](1.,2.,3.);float f(float a[3]){return a[1];}void main(){float b[2];b[0]=T;b[1]=W[2];vec2 c[]=vec2[](vec2(T),vec2(1));O=vec4(f(W),b[1],c[1].x,c.length());}";
    let out = printed(src);
    assert!(out.contains("float b[2]"), "{out}");
    assert!(out.contains("vec2 c[2]=vec2[]("), "{out}");
    assert!(out.contains("f(float[3]a)"), "{out}");
    assert!(out.contains("c.length()"), "{out}");
    // `float[2] a` is `float a[2]`
    assert!(printed("out vec4 O;void main(){float[2] a=float[2](T,1.);O=vec4(a[0]);}").contains("float a[2]=float[2]("));
    let out = minified(src);
    assert!(out.contains("length()") || out.contains(",2)"), "{out}");
    for bad in ["out vec4 O;void main(){float a[];O=vec4(0);}", "out vec4 O;void main(){float a[2][2];O=vec4(0);}"] {
        assert!(parse_program(&[("common", "precision highp float;uniform float T;"), ("scene", bad)]).is_err(), "{bad}");
    }
}

#[test]
fn prototypes_and_struct_variables() {
    let src = "out vec4 O;float g(float x);struct S{float a;vec2 b[2];}s;void main(){s.a=g(T);s.b[1]=vec2(1);O=vec4(s.a,s.b[1],1);}float g(float x){return x*x;}";
    let out = printed(src);
    assert!(out.find("float g(").unwrap() < out.find("void main").unwrap(), "{out}");
    assert!(!out.contains("float g(float x);"), "{out}");
    assert!(out.contains("S s;") || out.contains("}s;"), "{out}");
    minified(src);
}

#[test]
fn interpolation_qualifiers_and_limits() {
    let out = printed("flat in int I;smooth in vec2 U;centroid in float C;out vec4 O;void main(){O=vec4(U,float(I+gl_MaxDrawBuffers),C);}");
    for want in ["flat in int", "smooth in vec2", "centroid in float", "gl_MaxDrawBuffers"] {
        assert!(out.contains(want), "{want}: {out}");
    }
}

#[test]
fn preprocessor() {
    let src = "#define SQ(x) x*x\n#define N 3\n#if N > 2 && defined(SQ)\nout vec4 O;\n#else\nout vec4 Q;\n#endif\n#ifdef GL_ES\n#pragma optimize(on)\n#undef N\n#define N 4\n#endif\n#ifndef N\nerror\n#elif N == 4\nvoid main(){O=vec4(SQ(T+1.),N,\\\n0,1);}\n#endif\n";
    let out = printed(src);
    assert!(out.contains("out vec4 O;"), "{out}");
    assert!(!out.contains("Q;"), "{out}");
    assert!(out.contains("(T+1.)*(T+1.)"), "{out}");
    assert!(out.contains(",4,0,1)"), "{out}");
}
