//! The shader passes one rule at a time: (program, minified program) tables.

use crate::glsl::minify::minify_tree;
use crate::glsl::program::{PrintMode, split_program};

const COMMON: &str = "precision highp float;uniform float T;uniform vec4 V;";

/// The scene part after the passes (printed checked, names as written).
fn run(passes: &[&str], scene: &str) -> String {
    let sources = vec![("common".to_string(), COMMON.to_string()), ("scene".to_string(), scene.to_string())];
    let mut m = minify_tree(&sources, passes, None, 1, false).unwrap_or_else(|e| panic!("{scene}: {e}"));
    split_program(&mut m, PrintMode::Checked, None).unwrap()[1].clone()
}

/// main's body around `body`, with locals a (float), v (vec4), i (int), b (bool) to use.
fn main(body: &str) -> String {
    format!("void main(){{float a=T;vec4 v=V;int i=int(T);bool b=T>1.;{body}gl_FragColor=v+a+float(i)+float(b);}}")
}

/// The statements `run` leaves between main's locals and its output (all of main when those went).
/// In the tables a case starting with '!' is a whole program instead.
fn body(passes: &[&str], stmts: &str) -> String {
    let out = run(passes, &main(stmts));
    match (out.find("bool b=T>1.;"), out.find("gl_FragColor")) {
        (Some(s), Some(e)) => out[s + 12..e].to_string(),
        _ => out,
    }
}

fn check(passes: &[&str], cases: &[(&str, &str)]) {
    let failed: Vec<String> = cases
        .iter()
        .map(|(c, want)| (c, want, c.strip_prefix('!').map_or_else(|| body(passes, c), |p| run(passes, p))))
        .filter(|(_, want, got)| got != *want)
        .map(|(c, want, got)| format!("{c}\n   got  {got}\n   want {want}"))
        .collect();
    assert!(failed.is_empty(), "\n{}", failed.join("\n"));
}

#[test]
fn dce() {
    check(
        &["dce"],
        &[
            ("b=!true;", "b=false;"),
            ("b=1.<2.;", "b=true;"),
            ("b=2>1;", "b=true;"),
            ("b=1.<=1.;", "b=true;"),
            ("b=2.>=3.;", "b=false;"),
            ("b=1==1;", "b=true;"),
            ("b=1.!=1.;", "b=false;"),
            ("i=2+3;", "i=5;"),
            ("i=2-3;", "i=-1;"),
            ("i=2*3;", "i=6;"),
            // out of 32 bits, integer division: kept
            ("i=2147483647+1;", "i=2147483647+1;"),
            ("i=7/2;", "i=7/2;"),
            // division by zero, out of f32's range: kept
            ("a=1./0.;", "a=1./0.;"),
            ("a=1e38*100.;", "a=1e38*1e2;"),
            // a quotient longer than the division: the common factor goes
            ("a=2./6.;", "a=1./3.;"),
            ("a=1./3.;", "a=1./3.;"),
            ("a=6./4.;", "a=1.5;"),
            ("a=1.5+2.25;", "a=3.75;"),
            ("a=T*1.;", "a=T;"),
            ("a=1.*T;", "a=T;"),
            ("b=true&&!b;", "b=!b;"),
            ("b=false&&b;", "b=false;"),
            ("b=!b&&true;", "b=!b;"),
            ("b=b||true;", "b=true;"),
            ("b=!b||false;", "b=!b;"),
            ("b=true^^false;", "b=true;"),
            // the left operand writes: kept
            ("b=(a+=1.)>0.||true;", "b=(a+=1.)>0.||true;"),
            ("a=true?T:2.;", "a=T;"),
            // no effect: gone, but not where the index has one
            ("a=1.*a;v.xy=v.xy;v[i]=v[i];b=true&&b;", ""),
            ("v[i++]=v[i++];v.xy=v.yx;a+=a;", "v[i++]=v[i++];v.xy=v.yx;a+=a;"),
            ("if(b){a=a;}else{a=2.;}", "if(b){}else a=2.;"),
            ("a=false?a:2.;", "a=2.;"),
            ("a=(a,T);", "a=T;"),
            ("v[i]=v[1+1];", "v[i]=v[2];"),
            ("v.x=-(1.+2.);", "v.x=-3.;"),
            ("i++;i--;", "i++;i--;"),
            ("if(true){a=1.;}", "a=1.;"),
            ("if(false){a=1.;}", ""),
            ("if(false){a=1.;}else{a=2.;}", "a=2.;"),
            ("if(false){a=1.;}else if(b){a=2.;}", "if(b)a=2.;"),
            ("if(true){float c=T;a=c*c;}", "float c=T;a=c*c;"),
            ("if(b){a=1.;}else if(false){a=2.;}", "if(b)a=1.;"),
            ("if(b){a=1.;}else if(true){a=2.;a=3.;}", "if(b)a=1.;else{a=2.;a=3.;}"),
            ("for(int k=0;false;k++){a+=1.;}", ""),
            ("while(false){a+=1.;}", ""),
            // the body runs once
            ("do{a+=1.;}while(false);", "do a+=1.;while(false);"),
            ("{a=1.;}", "a=1.;"),
            // a block whose declaration would clash stays
            ("{float a=2.;v.x=a;}", "{float a=2.;v.x=a;}"),
            // after return: dropped, and the locals no longer used
            ("a=1.;return;a=2.;", "void main(){float a=T;a=1.;return;}"),
        ],
    );
    // module constants, constant functions, unreachable functions
    assert_eq!(
        run(&["dce"], "const float K=2.;float f(){return 3.;}void g(){}void main(){gl_FragColor=vec4(K*2.+f());}"),
        "void main(){gl_FragColor=vec4(7.);}"
    );
    // a switch: dead code ends at the next label
    assert_eq!(
        run(&["dce"], "void main(){int k=1;switch(k){case 1+1:k=2;break;k=3;case 3:break;default:k=4;}gl_FragColor=vec4(k);}"),
        "void main(){int k=1;switch(k){case 2:k=2;break;case 3:break;default:k=4;}gl_FragColor=vec4(k);}"
    );
}

#[test]
fn simplify() {
    // (main's statements, the program: simplify substitutes main's locals where it can)
    check(
        &["dce", "simplify"],
        &[
            ("a=a+0.;", "void main(){gl_FragColor=V+T+float(int(T))+float(T>1.);}"),
            ("a=0.+a;", "void main(){gl_FragColor=V+T+float(int(T))+float(T>1.);}"),
            ("a=a-0.;", "void main(){gl_FragColor=V+T+float(int(T))+float(T>1.);}"),
            ("a=0.-a;", "void main(){float a=T;a=-a;gl_FragColor=V+a+float(int(T))+float(T>1.);}"),
            ("a=a*0.;", "void main(){float a=T;a=0.;gl_FragColor=V+a+float(int(T))+float(T>1.);}"),
            ("v=v*0.;", "void main(){vec4 v=V;v*=0.;gl_FragColor=v+T+float(int(T))+float(T>1.);}"),
            ("v=v+vec4(0.);", "void main(){gl_FragColor=V+T+float(int(T))+float(T>1.);}"),
            ("a=a/1.;", "void main(){gl_FragColor=V+T+float(int(T))+float(T>1.);}"),
            ("a=a*1.;", "void main(){gl_FragColor=V+T+float(int(T))+float(T>1.);}"),
            ("v=vec4(1.,2.,3.,4.)+vec4(1.);", "void main(){vec4 v=V;v=vec4(2.,3.,4.,5.);gl_FragColor=v+T+float(int(T))+float(T>1.);}"),
            ("v=vec4(1.,2.,3.,4.)*2.;", "void main(){vec4 v=V;v=vec4(2.,4.,6.,8.);gl_FragColor=v+T+float(int(T))+float(T>1.);}"),
            (
                "v=vec4(1.,2.,3.,4.)-vec4(1.,1.,1.,1.);",
                "void main(){vec4 v=V;v=vec4(0.,1.,2.,3.);gl_FragColor=v+T+float(int(T))+float(T>1.);}",
            ),
            ("v.xy=vec4(1.,2.,3.,4.).zw;", "void main(){vec4 v=V;v.xy=vec2(3.,4.);gl_FragColor=v+T+float(int(T))+float(T>1.);}"),
            ("v.x=vec4(1.,2.,3.,4.).y;", "void main(){vec4 v=V;v.x=2.;gl_FragColor=v+T+float(int(T))+float(T>1.);}"),
            ("v.xy=vec4(5.).zw;", "void main(){vec4 v=V;v.xy=vec2(5.);gl_FragColor=v+T+float(int(T))+float(T>1.);}"),
            ("v.y=v.yx.y;", "void main(){vec4 v=V;v.y=v.x;gl_FragColor=v+T+float(int(T))+float(T>1.);}"),
            ("v.xy=v.wzyx.yx;", "void main(){vec4 v=V;v.xy=v.zw;gl_FragColor=v+T+float(int(T))+float(T>1.);}"),
            ("v.yz=vec2(v.x,v.y);", "void main(){vec4 v=V;v.yz=v.xy;gl_FragColor=v+T+float(int(T))+float(T>1.);}"),
            ("v.xy=vec2(v.z,v.x);", "void main(){vec4 v=V;v.xy=v.zx;gl_FragColor=v+T+float(int(T))+float(T>1.);}"),
            ("v.yz=vec2(v.xyz);", "void main(){vec4 v=V;v.yz=v.xy;gl_FragColor=v+T+float(int(T))+float(T>1.);}"),
            ("v=vec4(v);", "void main(){gl_FragColor=V+T+float(int(T))+float(T>1.);}"),
            ("a=a+1.+2.;", "void main(){float a=T;a+=3.;gl_FragColor=V+a+float(int(T))+float(T>1.);}"),
            ("a=a-1.-2.;", "void main(){float a=T;a-=3.;gl_FragColor=V+a+float(int(T))+float(T>1.);}"),
            ("a=1.-a+1.;", "void main(){float a=T;a=2.-a;gl_FragColor=V+a+float(int(T))+float(T>1.);}"),
            ("a=a*2.*3.;", "void main(){float a=T;a*=6.;gl_FragColor=V+a+float(int(T))+float(T>1.);}"),
            ("a=a*2./4.;", "void main(){float a=T;a*=.5;gl_FragColor=V+a+float(int(T))+float(T>1.);}"),
            ("a=a/2./5.;", "void main(){float a=T;a*=.1;gl_FragColor=V+a+float(int(T))+float(T>1.);}"),
            ("a=2.*a*.5;", "void main(){gl_FragColor=V+T+float(int(T))+float(T>1.);}"),
            ("a=a*3.*7.;", "void main(){float a=T;a*=21.;gl_FragColor=V+a+float(int(T))+float(T>1.);}"),
            ("a=abs(-2.);", "void main(){float a=T;a=2.;gl_FragColor=V+a+float(int(T))+float(T>1.);}"),
            ("a=min(1.,2.);", "void main(){float a=T;a=1.;gl_FragColor=V+a+float(int(T))+float(T>1.);}"),
            ("a=max(1.,2.);", "void main(){float a=T;a=2.;gl_FragColor=V+a+float(int(T))+float(T>1.);}"),
            ("a=floor(1.5);", "void main(){float a=T;a=1.;gl_FragColor=V+a+float(int(T))+float(T>1.);}"),
            ("a=ceil(1.5);", "void main(){float a=T;a=2.;gl_FragColor=V+a+float(int(T))+float(T>1.);}"),
            ("a=fract(1.5);", "void main(){float a=T;a=.5;gl_FragColor=V+a+float(int(T))+float(T>1.);}"),
            ("a=sign(-3.);", "void main(){float a=T;a=-1.;gl_FragColor=V+a+float(int(T))+float(T>1.);}"),
            ("a=clamp(5.,0.,1.);", "void main(){float a=T;a=1.;gl_FragColor=V+a+float(int(T))+float(T>1.);}"),
            ("a=step(1.,2.);", "void main(){float a=T;a=1.;gl_FragColor=V+a+float(int(T))+float(T>1.);}"),
            ("a=sin(0.);", "void main(){float a=T;a=sin(0.);gl_FragColor=V+a+float(int(T))+float(T>1.);}"),
            ("a=b?a:a;", "void main(){gl_FragColor=V+T+float(int(T))+float(T>1.);}"),
            ("v=vec4(1.,1.,1.,1.);", "void main(){vec4 v=V;v=vec4(1.);gl_FragColor=v+T+float(int(T))+float(T>1.);}"),
            ("a=a+a*0.;", "void main(){gl_FragColor=V+T+float(int(T))+float(T>1.);}"),
            ("a=a;", "void main(){gl_FragColor=V+T+float(int(T))+float(T>1.);}"),
            ("a=a+1.;", "void main(){float a=T;a++;gl_FragColor=V+a+float(int(T))+float(T>1.);}"),
            ("a=a*a;", "void main(){float a=T;a*=a;gl_FragColor=V+a+float(int(T))+float(T>1.);}"),
            ("a=a-T;", "void main(){float a=T;a-=T;gl_FragColor=V+a+float(int(T))+float(T>1.);}"),
            ("a=T-a;", "void main(){float a=T;a=T-a;gl_FragColor=V+a+float(int(T))+float(T>1.);}"),
            ("a=a/T;", "void main(){float a=T;a/=T;gl_FragColor=V+a+float(int(T))+float(T>1.);}"),
            ("float c=T*2.;a=c;", "void main(){float a=T;a=T*2.;gl_FragColor=V+a+float(int(T))+float(T>1.);}"),
            ("float c=1.;a=c+c;", "void main(){float a=T;a=2.;gl_FragColor=V+a+float(int(T))+float(T>1.);}"),
            ("float c=T;c=c+1.;a=c;", "void main(){float a=T,c=T;c++;a=c;gl_FragColor=V+a+float(int(T))+float(T>1.);}"),
            ("if(b){a=1.;return;}else{a=2.;}", "if(b){a=1.;return;}a=2.;"),
            (
                "for(int k=0;k<100;k++){if(k>=5)break;a+=1.;}",
                "void main(){float a=T;for(int k=0;k<5;k++)a++;gl_FragColor=V+a+float(int(T))+float(T>1.);}",
            ),
            (
                "for(int k=0;k<=9;k++){if(k>3)break;a+=1.;}",
                "void main(){float a=T;for(int k=0;k<4;k++)a++;gl_FragColor=V+a+float(int(T))+float(T>1.);}",
            ),
            (
                "!float f(float x){if(x>0.)return 1.;else return 2.;}void main(){gl_FragColor=vec4(f(T));}",
                "float f(float x){return x>0.?1.:2.;}void main(){gl_FragColor=vec4(f(T));}",
            ),
            (
                "for(int k=0;k<100;k++){if(float(k)>2.5)break;a+=1.;}",
                "void main(){float a=T;for(int k=0;k<3;k++)a++;gl_FragColor=V+a+float(int(T))+float(T>1.);}",
            ),
            (
                "for(int k=0;k<100;k++){if(float(k)>=2.)break;a+=1.;}",
                "void main(){float a=T;for(int k=0;k<2;k++)a++;gl_FragColor=V+a+float(int(T))+float(T>1.);}",
            ),
            (
                "for(int k=0;k<100;k++){if(float(k)>2.)break;a+=1.;}",
                "void main(){float a=T;for(int k=0;k<3;k++)a++;gl_FragColor=V+a+float(int(T))+float(T>1.);}",
            ),
            // not the loop's first statement, not a plain break, not a constant bound, not ++: kept
            (
                "for(int k=0;k<100;k++){if(float(k)>=-1.5)break;a+=1.;}",
                "void main(){float a=T;for(int k=0;k<100;k++){if(float(k)>=-1.5)break;a++;}gl_FragColor=V+a+float(int(T))+float(T>1.);}",
            ),
            (
                "for(int k=0;k<100;k++){a+=1.;if(k>=5)break;}",
                "void main(){float a=T;for(int k=0;k<100;k++){a++;if(k>=5)break;}gl_FragColor=V+a+float(int(T))+float(T>1.);}",
            ),
            (
                "for(int k=0;k<100;k++){if(k>=5){a=1.;break;}a+=1.;}",
                "void main(){float a=T;for(int k=0;k<100;k++){if(k>=5){a=1.;break;}a++;}gl_FragColor=V+a+float(int(T))+float(T>1.);}",
            ),
            (
                "for(int k=0;k<100;k++){if(k==5)break;a+=1.;}",
                "void main(){float a=T;for(int k=0;k<100;k++){if(k==5)break;a++;}gl_FragColor=V+a+float(int(T))+float(T>1.);}",
            ),
            (
                "for(int k=0;k<100;k+=2){if(k>=5)break;a+=1.;}",
                "void main(){float a=T;for(int k=0;k<100;k+=2){if(k>=5)break;a++;}gl_FragColor=V+a+float(int(T))+float(T>1.);}",
            ),
            // a bound already lower: kept
            (
                "for(int k=0;k<3;k++){if(k>=5)break;a+=1.;}",
                "void main(){float a=T;for(int k=0;k<3;k++)a++;gl_FragColor=V+a+float(int(T))+float(T>1.);}",
            ),
            (
                "!float g(float x,float y){return x+y;}void main(){gl_FragColor=vec4(g(T,-2.)+g(V.x,-2.));}",
                "float g(float x){return x+-2.;}void main(){gl_FragColor=vec4(g(T)+g(V.x));}",
            ),
            (
                "!float g(float x,float y){return x+y;}void main(){gl_FragColor=vec4(g(T,-2.)+g(V.x,-3.));}",
                "float g(float x,float y){return x+y;}void main(){gl_FragColor=vec4(g(T,-2.)+g(V.x,-3.));}",
            ),
            ("a=T*a;", "void main(){float a=T;a*=T;gl_FragColor=V+a+float(int(T))+float(T>1.);}"),
            ("a=T+a;", "void main(){float a=T;a+=T;gl_FragColor=V+a+float(int(T))+float(T>1.);}"),
            ("i=2*i;", "void main(){int i=int(T);i*=2;gl_FragColor=V+T+float(i)+float(T>1.);}"),
            ("for(int k=0;k<5;k=k+1)a+=1.;", "void main(){float a=T;for(int k=0;k<5;k++)a++;gl_FragColor=V+a+float(int(T))+float(T>1.);}"),
            ("a=1.-1.+a;", "void main(){gl_FragColor=V+T+float(int(T))+float(T>1.);}"),
            ("a=a*3./3.;", "void main(){gl_FragColor=V+T+float(int(T))+float(T>1.);}"),
            ("a=-a+a;", "void main(){float a=T;a+=-a;gl_FragColor=V+a+float(int(T))+float(T>1.);}"),
            ("a=-(-a);", "void main(){float a=T;a=- -a;gl_FragColor=V+a+float(int(T))+float(T>1.);}"),
            ("v=vec4(1.,2.,3.,4.)*vec4(2.);", "void main(){vec4 v=V;v=vec4(2.,4.,6.,8.);gl_FragColor=v+T+float(int(T))+float(T>1.);}"),
            // no folding: division, unknown calls
            (
                "v=vec4(1.,2.,3.,4.)/vec4(2.);",
                "void main(){vec4 v=V;v=vec4(1.,2.,3.,4.)/vec4(2.);gl_FragColor=v+T+float(int(T))+float(T>1.);}",
            ),
            ("a=pow(2.,3.);", "void main(){float a=T;a=pow(2.,3.);gl_FragColor=V+a+float(int(T))+float(T>1.);}"),
            ("a=abs(a*0.);", "void main(){float a=T;a=0.;gl_FragColor=V+a+float(int(T))+float(T>1.);}"),
        ],
    );
    // ternary returns, unused and constant parameters, constant calls
    assert_eq!(
        run(
            &["dce", "simplify"],
            "float f(float x){if(x>0.)return 1.;return 2.;}float g(float x,float y){return x+1.;}float h(float x){return x*2.;}void main(){gl_FragColor=vec4(f(T)+g(T,2.)+g(1.,2.)+h(3.));}"
        ),
        "float f(float x){return x>0.?1.:2.;}float g(float x){return x+1.;}void main(){gl_FragColor=vec4(f(T)+g(T)+8.);}"
    );
}

#[test]
fn inline() {
    // an expression function, an inout one, a statement function, an out parameter
    assert_eq!(
        run(
            &["dce", "inline", "simplify"],
            "float f(float x){return x*x;}void s(inout float x){x+=1.;}float t(float x){float y=x*2.;return y+1.;}void o(out float x){x=T;}void main(){float a=T;s(a);float c;o(c);gl_FragColor=vec4(f(a)+t(a)+c);}"
        ),
        "void main(){float a=T;a++;float c;c=T;gl_FragColor=vec4(a*a+(a*2.+1.)+c);}"
    );
}

#[test]
fn reuse() {
    // c takes over a, dead by then
    assert_eq!(
        run(&["dce", "reuse"], "void main(){float a=T*2.;gl_FragColor.x=a*a;float c=T*3.;gl_FragColor.y=c*c;}"),
        "void main(){float a=T*2.;gl_FragColor.x=a*a;a=T*3.;gl_FragColor.y=a*a;}"
    );
}

/// The greedy passes' rewrites without the cost: main's statements after dce and simplify, with
/// the first candidate of `pass` applied ("float-loops", "inline-locals" or "inline-multi"; "-"
/// when there is none), then simplify again.
fn first(pass: &str, stmts: &str) -> String {
    use crate::glsl::{inline, simplify};
    let src = stmts.strip_prefix('!').map_or_else(|| main(stmts), String::from);
    let sources = vec![("common".to_string(), COMMON.to_string()), ("scene".to_string(), src)];
    let mut m = minify_tree(&sources, &["dce", "simplify"], None, 1, false).unwrap();
    let applied = match pass {
        "float-loops" => simplify::float_loops(&m).first().is_some_and(|k| simplify::float_loop(&mut m, k)),
        "inline-locals" => simplify::multi_use_locals(&m).first().is_some_and(|k| simplify::inline_local(&mut m, k)),
        "inline-multi" => inline::multi_call_functions(&m).first().is_some_and(|k| inline::inline_function(&mut m, k)),
        _ => unreachable!(),
    };
    if !applied {
        return "-".into();
    }
    simplify::simplify_all(&mut m);
    let out = split_program(&mut m, PrintMode::Checked, None).unwrap()[1].clone();
    match (stmts.starts_with('!'), out.find("bool b=T>1.;"), out.find("gl_FragColor")) {
        (false, Some(s), Some(e)) => out[s + 12..e].to_string(),
        _ => out,
    }
}

#[test]
fn greedy_rewrites() {
    const E: &str = "gl_FragColor=V+a+float(int(T))+float(T>1.);}";
    let m = |s: &str| format!("void main(){{float a=T;{s}{E}");
    let mv = |s: &str| format!("void main(){{vec4 v=V;{s}gl_FragColor=v+T+float(int(T))+float(T>1.);}}");
    let cases: Vec<(&str, &str, String)> = vec![
        ("float-loops", "for(int k=0;k<5;k+=2)a+=float(k);", m("for(float k=0.;k<5.;k+=2.)a+=k;")),
        ("float-loops", "for(int k=0;k<5;k-=-1)a+=float(k);", m("for(float k=0.;k<5.;k-=-1.)a+=k;")),
        ("float-loops", "for(int k=0;k<5;k++)a+=float(k)*2.;", m("for(float k=0.;k<5.;k++)a+=k*2.;")),
        ("float-loops", "for(int k=0;k<5;k=k+1)a+=float(k);", m("for(float k=0.;k<5.;k++)a+=k;")),
        // an int use, no cast, a non-literal step or start, the cast of an expression: none
        ("float-loops", "for(int k=0;k<5;k++){a+=float(k);i+=k;}", "-".into()),
        ("float-loops", "for(int k=0;k<5;k++)a+=1.;", "-".into()),
        ("float-loops", "for(int k=0;k<5;k+=i)a+=float(k);", "-".into()),
        ("float-loops", "for(int k=0x0;k<5;k++)a+=float(k);", "-".into()),
        ("float-loops", "for(int k=0;k<5;k++)a+=float(k*i);", "-".into()),
        ("inline-locals", "float c=T*2.;v.x=c;v.y=c;", mv("v.x=T*2.;v.y=T*2.;")),
        ("inline-locals", "float c=sin(T);v.x=c;v.y=c;", mv("v.x=sin(T);v.y=sin(T);")),
        (
            "inline-locals",
            "float c=T*2.;v.x=c;a=1.;v.y=c;",
            "void main(){float a=T;vec4 v=V;v.x=T*2.;a=1.;v.y=T*2.;gl_FragColor=v+a+float(int(T))+float(T>1.);}".into(),
        ),
        // reassigned, its operand reassigned, used in a loop, declared without a value: none
        ("inline-locals", "float c=T*2.;v.x=c;c=1.;v.y=c;", "-".into()),
        ("inline-locals", "float c=a;a=1.;v.x=c;v.y=c;", "-".into()),
        ("inline-locals", "float c=T*2.;for(int k=0;k<2;k++)v.x+=c;", "-".into()),
        ("inline-locals", "float c;c=T;v.x=c;v.y=c;", "-".into()),
        (
            "inline-multi",
            "!float f(float x){return x*x;}void main(){gl_FragColor=vec4(f(T),f(V.x),0.,1.);}",
            "void main(){float _i1_x=T,_i2_x=V.x;gl_FragColor=vec4(_i1_x*_i1_x,_i2_x*_i2_x,0.,1.);}".into(),
        ),
        (
            "inline-multi",
            "!void s(inout float x){x+=1.;}void main(){float a=T;s(a);s(a);gl_FragColor=vec4(a);}",
            "void main(){float a=T;a++;a++;gl_FragColor=vec4(a);}".into(),
        ),
        (
            "inline-multi",
            "!float t(float x){float y=x*2.;return y+1.;}void main(){gl_FragColor=vec4(t(T)+t(V.x));}",
            "void main(){gl_FragColor=vec4(T*2.+2.+V.x*2.);}".into(),
        ),
        (
            "inline-multi",
            "!void o(out float x){x=T;}void main(){float a,c;o(a);o(c);if(T>0.)o(a);gl_FragColor=vec4(a+c);}",
            "void main(){float a,c;a=T;c=T;if(T>0.)a=T;gl_FragColor=vec4(a+c);}".into(),
        ),
        (
            "inline-multi",
            "!void s(inout float x){if(x>0.){x=1.;return;}x=2.;}void main(){float a=T,c=V.x;s(a);s(c);gl_FragColor=vec4(a+c);}",
            "void main(){float a=T,c=V.x;if(a>0.)a=1.;else a=2.;if(c>0.)c=1.;else c=2.;gl_FragColor=vec4(a+c);}".into(),
        ),
        (
            "inline-multi",
            "!float f(float x){if(x>0.)return 1.;return 2.;}void main(){gl_FragColor=vec4(f(T)+f(V.x));}",
            "void main(){gl_FragColor=vec4((T>0.?1.:2.)+(V.x>0.?1.:2.));}".into(),
        ),
        (
            "inline-multi",
            "!float f(float x){float y=x;y+=T;return y;}void main(){gl_FragColor=vec4(f(T)+f(V.x));}",
            "void main(){float _i1_y=T;_i1_y+=T;float _i2_y=V.x;_i2_y+=T;gl_FragColor=vec4(_i1_y+_i2_y);}".into(),
        ),
        // an out parameter's call inside an expression: none
        ("inline-multi", "!float o(out float x){x=T;return 1.;}void main(){float a,c;c=o(a)+o(c);gl_FragColor=vec4(a+c);}", "-".into()),
        ("inline-multi", "!float o(out float x){x=T;return 1.;}void main(){float a,c;if(o(a)>0.)c=1.;gl_FragColor=vec4(a+c);}", "-".into()),
    ];
    let failed: Vec<String> = cases
        .iter()
        .filter_map(|(pass, c, want)| {
            let got = first(pass, c);
            (got != *want).then(|| format!("{pass} {c}\n   got  {got}\n   want {want}"))
        })
        .collect();
    assert!(failed.is_empty(), "\n{}", failed.join("\n"));
}

/// `PROBE_IN=cases.txt PROBE_PASSES=dce,simplify cargo test --lib probe -- --nocapture` prints a
/// table row per line of cases.txt, for new cases (check every output before adding it).
#[test]
fn probe_cases() {
    let (Some(path), Some(passes)) = (std::env::var_os("PROBE_IN"), std::env::var_os("PROBE_PASSES")) else { return };
    let passes = passes.into_string().unwrap();
    let passes: Vec<&str> = passes.split(',').filter(|p| !p.is_empty()).collect();
    for c in std::fs::read_to_string(path).unwrap().lines().filter(|l| !l.is_empty()) {
        // a line starting with '!' is a whole program
        let got = match (&passes[..], c.strip_prefix('!')) {
            (&[p @ ("float-loops" | "inline-locals" | "inline-multi")], _) => first(p, c),
            (_, Some(p)) => run(&passes, p),
            _ => body(&passes, c),
        };
        println!("PROBE (\"{c}\", \"{got}\"),");
    }
}

/// Uniform blocks, arrays of structs, sizes that were constants and structs of functions.
#[test]
fn blocks_and_struct_arrays() {
    let all = ["dce", "inline", "simplify", "reuse"];
    check(
        &["dce"],
        &[
            (
                "!const int N=2;void main(){float a[N];a[1]=T;gl_FragColor=vec4(a[1]);}",
                "void main(){float a[2];a[1]=T;gl_FragColor=vec4(a[1]);}",
            ),
            (
                "!void main(){struct S{float x;};struct Q{float y;};Q q=Q(T);gl_FragColor=vec4(q.y);}",
                "struct Q{float y;};void main(){Q q=Q(T);gl_FragColor=vec4(q.y);}",
            ),
            (
                "!struct S{float x;};struct Q{float x;};uniform B{S s;};uniform C{float c;}d;void main(){gl_FragColor=V;}",
                "struct S{float x;};uniform B{S s;};uniform C{float c;}d;void main(){gl_FragColor=V;}",
            ),
            (
                "!struct S{float x;};void main(){S a[2],b[2];a[0]=S(T);b[1]=S(2.);b[0].x=1.;gl_FragColor=vec4(a[0].x);}",
                "struct S{float x;};void main(){S a[2],b[2];a[0]=S(T);b[1]=S(2.);b[0].x=1.;gl_FragColor=vec4(a[0].x);}",
            ),
        ],
    );
    check(
        &all,
        &[
            (
                "!uniform B{vec4 k;float w;}b[2];float f(float x){return x*b[1].w;}void main(){gl_FragColor=b[0].k*f(T);}",
                "uniform B{vec4 k;float w;}b[2];void main(){gl_FragColor=b[0].k*(T*b[1].w);}",
            ),
            (
                "!uniform B{vec4 k;float w;};float f(float w,float x){return x*w;}void main(){float a=w;gl_FragColor=k*f(T,a);}",
                "uniform B{vec4 k;float w;};float f(float w,float x){return x*w;}void main(){gl_FragColor=k*f(T,w);}",
            ),
            (
                "!uniform B{float w;};float f(float x){return x*w;}void main(){float w=T*3.;w+=f(w)*w;gl_FragColor=vec4(w,w,f(T),1);}",
                "uniform B{float w;};float f(float x){return x*w;}void main(){float w=T*3.;w+=f(w)*w;gl_FragColor=vec4(w,w,f(T),1);}",
            ),
            (
                "!struct S{float x;};float f(S s[2]){return s[0].x*s[1].x;}void main(){S a[2];a[0]=S(T);a[1]=S(V.x);gl_FragColor=vec4(f(a));}",
                "struct S{float x;};void main(){S a[2];a[0]=S(T);a[1]=S(V.x);gl_FragColor=vec4(a[0].x*a[1].x);}",
            ),
            (
                "!float f(float t){struct S{float x;};S s=S(t);s.x*=T;return s.x;}void main(){struct S{vec2 y;};S s=S(V.xy);gl_FragColor=vec4(s.y,f(3.),f(V.y));}",
                "struct S{float x;};float f(float t){S s=S(t);s.x*=T;return s.x;}struct S2{vec2 y;};void main(){gl_FragColor=vec4(S2(V.xy).y,f(3.),f(V.y));}",
            ),
        ],
    );
}
