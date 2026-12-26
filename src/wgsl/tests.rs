//! WGSL parse / print round trips, checked against naga.

use crate::wgsl::parse::parse;
use crate::wgsl::print::{print_module, print_module_pretty};

/// naga's verdict on a module (parse and validate).
fn naga_ok(text: &str) -> Result<(), String> {
    let module = naga::front::wgsl::parse_str(text).map_err(|e| e.emit_to_string(text))?;
    naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
        .validate(&module)
        .map_err(|e| format!("{e:?}"))?;
    Ok(())
}

/// Minimal and pretty print (both checked by reparsing); the minimal one.
fn round_trip(src: &str) -> String {
    let m = parse(src).unwrap_or_else(|e| panic!("{e}"));
    let min = print_module(&m, &m.decls, None, true).unwrap_or_else(|e| panic!("{e}"));
    print_module_pretty(&m, &m.decls, None).unwrap_or_else(|e| panic!("{e}"));
    min
}

/// The source prints as `want`, and both are valid WGSL by naga.
fn prints_as(src: &str, want: &str) {
    naga_ok(src).unwrap_or_else(|e| panic!("source rejected by naga: {e}\n{src}"));
    let out = round_trip(src);
    assert_eq!(out, want);
    naga_ok(&out).unwrap_or_else(|e| panic!("output rejected by naga: {e}\n{out}"));
}

#[test]
fn declarations() {
    prints_as(
        "struct U { d : f32, t : f32 }\n@group(0) @binding(0) var<storage, read_write> A : array<f32>;\n@group(0) @binding(1) var<uniform> u : U;\nconst N = 4;\noverride K: f32 = 1.0;\nalias V = vec3<f32>;\nvar<private> p: V;\n",
        "struct U{d:f32,t:f32}@group(0)@binding(0)var<storage,read_write>A:array<f32>;@group(0)@binding(1)var<uniform>u:U;const N=4;override K:f32=1.;alias V=vec3<f32>;var<private>p:V;",
    );
}

#[test]
fn functions_and_statements() {
    prints_as(
        "@group(0) @binding(0) var<storage, read_write> A : array<f32>;
fn f(t: ptr<function, f32>, p: vec3f) -> f32 { *t += p.x; return (*t) * 2.0; }
@compute @workgroup_size(4, 4, 4)
fn main(@builtin(global_invocation_id) g: vec3u) {
    var s = 0.0;
    let k = g.x + g.y * 4u;
    for (var i = 0; i < 4; i++) { s += f32(i); if (s > 3.) { break; } else if s < 1. { continue; } else { s -= 1.; } }
    while (s > 9.) { s /= 2.; }
    loop { s += 1.; if s > 10. { break; } continuing { s *= 1.0; break if s > 100.; } }
    switch (k) { case 0u, 1u: { s = 1.; } case 2u { s = 2.; } default { s = 3.; } }
    _ = f(&s, vec3(1.));
    A[k] = select(s, -s, s < 0.) + f(&s, vec3f(s));
}
",
        "@group(0)@binding(0)var<storage,read_write>A:array<f32>;fn f(t:ptr<function,f32>,p:vec3f)->f32{*t+=p.x;return*t*2.;}@compute@workgroup_size(4,4,4)fn main(@builtin(global_invocation_id)g:vec3u){var s=0.;let k=g.x+g.y*4u;for(var i=0;i<4;i++){s+=f32(i);if s>3.{break;}else if s<1.{continue;}else{s-=1.;}}while s>9.{s/=2.;}loop{s+=1.;if s>10.{break;}continuing{s*=1.;break if s>1e2;}}switch k{case 0u,1u{s=1.;}case 2u{s=2.;}default{s=3.;}}_=f(&s,vec3(1.));A[k]=select(s,-s,s<0.)+f(&s,vec3f(s));}",
    );
}

#[test]
fn operators_keep_wgsl_parentheses() {
    // && with ||, & with |, shifts with arithmetic, relational with relational need parentheses
    prints_as(
        "fn f(a: u32, b: u32, x: bool, y: bool, z: bool) -> u32 { if ((x && y) || z) { return (a & b) | (a ^ b); } return (a << 2u) + (b >> (a + 1u)) - ~(a % 3u) + ((a + b) & 7u); }",
        "fn f(a:u32,b:u32,x:bool,y:bool,z:bool)->u32{if(x&&y)||z{return(a&b)|(a^b);}return(a<<2u)+(b>>(a+1u))-~(a%3u)+((a+b)&7u);}",
    );
    // a comparison argument that could open a template list
    prints_as(
        "fn g(a: f32, b: f32) -> bool { return select((a < b), a > b, a < 1.); }",
        "fn g(a:f32,b:f32)->bool{return select((a<b),a>b,a<1.);}",
    );
}

#[test]
fn literals() {
    prints_as(
        "fn f() -> vec4f { let a = 0.50; let b = 2.0f; let c = 1e3; let d = 0x1Fu + 7u; let e = 3i; let h = 0x1p2; return vec4f(a + b, c, f32(d) + f32(e), h); }",
        "fn f()->vec4f{let a=.5;let b=2.f;let c=1e3;let d=0x1Fu+7u;let e=3i;let h=0x1p2;return vec4f(a+b,c,f32(d)+f32(e),h);}",
    );
}

#[test]
fn templates_and_alternatives() {
    let out = round_trip(
        "fn f(p: vec3f) -> f32 { var a = array<f32, 2>(1., 2.); let b = bitcast<u32>(p.x); return (a[0] * p.x /*| p.x * a[0] */) + f32(b); }",
    );
    assert_eq!(out, "fn f(p:vec3f)->f32{var a=array<f32,2>(1.,2.);let b=bitcast<u32>(p.x);return a[0]*p.x+f32(b);}");
    naga_ok(&out).unwrap();
    // nested template lists closed by >>
    prints_as("var<private> m: array<vec3<f32>, 2>;", "var<private>m:array<vec3<f32>,2>;");
}

#[test]
fn directives_and_const_assert() {
    let out = round_trip("diagnostic(off, derivative_uniformity);\nconst N = 3;\nconst_assert N > 2;\nfn f() { const_assert 1 < 2; }");
    assert_eq!(out, "diagnostic(off,derivative_uniformity);const N=3;fn f(){}");
}

#[test]
fn rejects() {
    for bad in ["fn f() { let a; }", "fn f() -> u32 { return 1 + 2 << 3; }", "fn f() { a = b < c < d; }", "@workgroup_size(N) fn f() {}"] {
        assert!(parse(bad).is_err(), "{bad}");
    }
}

fn read(path: &str) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

/// The INCENDIUM example's shaders, with the build's parameters filled in (substituted_letters stay
/// names).
#[test]
fn incendium_shaders() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/incendium/src/wgsl");
    let common = read(&format!("{dir}/common.wgsl")).unwrap();
    let fill = |s: &str| {
        let mut out = String::new();
        // the first of each `/*@ALTERNATIVE*/ ... /*@OR*/ ... /*@END_ALTERNATIVE*/`
        let mut s = s.to_string();
        while let Some(k) = s.find("/*@OR*/") {
            let end = s[k..].find("/*@END_ALTERNATIVE*/").map(|e| k + e + "/*@END_ALTERNATIVE*/".len()).unwrap();
            s.replace_range(k..end, "");
        }
        let mut rest = s.replace('$', "");
        while let Some(k) = rest.find("P_") {
            out.push_str(&rest[..k]);
            let end = rest[k..].find(|c: char| !c.is_ascii_alphanumeric() && c != '_').map_or(rest.len(), |e| k + e);
            out.push_str(if &rest[k..end] == "P_PRESENTATION_FORMAT" { "rgba8unorm" } else { "4" });
            rest = rest[end..].to_string();
        }
        out + &rest
    };
    round_trip(&fill(&common));
    for f in [
        "advect", "blur", "composite", "divergence", "gradient_subtract", "interpolate", "lighting", "music", "render", "restrict", "solve",
    ] {
        let src = read(&format!("{dir}/{f}.wgsl")).unwrap();
        // the ALTERNATIVE lines declare a name twice: fine for the parser
        round_trip(&fill(&src));
    }
}

/// The INCENDIUM example renamed as the build does, each part templated as its script does
/// (blur's buffers and sizes, the multigrid offsets and sizes, the music data): naga accepts
/// common + part.
#[test]
fn incendium_example() {
    use crate::glsl::minify::{Program, minify_program};
    use crate::search::state::SearchState;
    let project = crate::project::Project::load(std::path::Path::new("examples/incendium/manchego.yaml")).unwrap();
    let sources = project.sources().unwrap();
    let program = Program {
        lang: project.api.lang(),
        substituted_letters: project.substituted_letters.clone(),
        script_names: project.script_names().unwrap(),
    };
    assert_eq!(program.script_names, ["velocity_out", "smoke_out", "tmp"]);
    let m = minify_program(&program, &sources, &["dce", "inline", "simplify", "reuse"], None, 1, false).unwrap();
    let start = SearchState::new(m, true, true).unwrap();
    assert!(!start.a.stmt_runs.is_empty() && !start.a.operands.is_empty() && !start.a.swizzles.is_empty());
    // as minified, then after search moves: every operand flipped, rgba swizzles and random moves
    let mut moved = start.clone();
    for &e in &start.a.operands.clone() {
        crate::search::state::flip_operands(&mut moved.module, e);
    }
    moved.field_set = 1;
    moved.apply_field_set();
    let mut rand = crate::rng::Rng::new(7);
    for _ in 0..3000 {
        moved.mutate(&mut rand);
    }
    for mut s in [start, moved] {
        incendium_validate(&sources, &mut s, Z_INCENDIUM);
    }
}

/// FEENIKSLINTU's shaders: valid WGSL after the passes (the typed folds included) and after
/// random search moves.
#[test]
fn feenikslintu_example() {
    use crate::glsl::minify::{Program, minify_program};
    use crate::search::state::SearchState;
    let project = crate::project::Project::load(std::path::Path::new("examples/feenikslintu/manchego.yaml")).unwrap();
    let sources = project.sources().unwrap();
    let program = Program {
        lang: project.api.lang(),
        substituted_letters: project.substituted_letters.clone(),
        script_names: project.script_names().unwrap(),
    };
    let m = minify_program(&program, &sources, &["dce", "inline", "simplify", "reuse"], None, 1, false).unwrap();
    let start = SearchState::new(m, true, true).unwrap();
    let mut moved = start.clone();
    let mut rand = crate::rng::Rng::new(11);
    for _ in 0..3000 {
        moved.mutate(&mut rand);
    }
    for mut s in [start, moved] {
        incendium_validate(&sources, &mut s, "vec3(1.,2.,3.)");
    }
}

/// What incendium's script puts for a Z left in the code.
const Z_INCENDIUM: &str = "1,2,3";

/// z: what the script puts for a Z left in the code (feenikslintu: its Bezier points, vec3s).
fn incendium_validate(sources: &[(String, String)], s: &mut crate::search::state::SearchState, z: &str) {
    use crate::glsl::program::{PrintMode, split_program};
    s.apply_names();
    s.verify().unwrap();
    let names: Vec<(String, String)> = s.uniforms();
    assert!(names.iter().all(|(_, n)| n.len() == 1), "{names:?}");
    let code = split_program(&mut s.module, PrintMode::Checked, None).unwrap();
    let name = |n: &str| names.iter().find(|(o, _)| o == n).unwrap().1.clone();
    for (k, (part, _)) in sources.iter().enumerate().skip(1) {
        let fill: Vec<String> = match part.as_str() {
            "blur" => vec![name("$velocity_out"), name("$smoke_out"), "1920".into(), "1".into(), "1920".into()],
            "restrict" | "solve" | "interpolate" => ["0", "16777216", "256", "128", "1"].map(String::from).to_vec(),
            _ => vec![],
        };
        let mut text = code[k].clone();
        for (p, v) in "ZWXYQ".chars().zip(&fill) {
            text = text.replace(p, v);
        }
        // (feenikslintu's script gives render vec4 buffers: main.js)
        let common = if z.starts_with("vec3") && part == "render" { code[0].replace("f32>;", "vec4f>;") } else { code[0].clone() };
        let text = format!("{common}{}", text.replace('Z', z));
        // storage pointer parameters are core WGSL in browsers (unrestricted_pointer_parameters),
        // naga's validator doesn't take them yet: its parse (which types every expression) must
        // pass, its validation may fail only on them
        match naga_ok(&text) {
            Err(e) if !e.contains("InvalidArgumentPointerSpace") => panic!(
                "{part}: {e}
{text}"
            ),
            _ => {}
        }
    }
}

/// The passes on a one-part WGSL program (the part's code after dce, inline, simplify and reuse
/// and the renaming, both checked); naga accepts it.
fn passes(src: &str) -> String {
    use crate::glsl::minify::{Program, minify_program};
    use crate::glsl::program::{PrintMode, split_program};
    use crate::search::state::SearchState;
    match naga_ok(src) {
        Err(e) if !e.contains("InvalidArgumentPointerSpace") => panic!("source rejected by naga: {e}\n{src}"),
        _ => {}
    }
    let program = Program { lang: crate::glsl::ast::Lang::Wgsl, ..Program::default() };
    let sources = vec![("common".to_string(), String::new()), ("main".to_string(), src.to_string())];
    let m = minify_program(&program, &sources, &["dce", "inline", "simplify", "reuse"], None, 1, false).unwrap();
    let mut s = SearchState::new(m, true, true).unwrap();
    s.apply_names();
    s.verify().unwrap();
    let code = split_program(&mut s.module, PrintMode::Checked, None).unwrap().join("");
    match naga_ok(&code) {
        Err(e) if !e.contains("InvalidArgumentPointerSpace") => panic!("output rejected by naga: {e}\n{code}"),
        _ => {}
    }
    code
}

const BUF: &str = "@group(0)@binding(0)var<storage,read_write>A:array<f32>;\n";

#[test]
fn passes_keep_wgsl_types() {
    // a u32 parameter always given 256: substituted as 256u, not as an i32
    let out = passes(&format!(
        "{BUF}fn h(t:u32,p:vec3u)->u32{{var k=t;return p.x+p.y*k;}}@compute @workgroup_size(1) fn main(@builtin(global_invocation_id) g:vec3u){{A[h(256,g)]=1.;A[h(256,g+1)]=2.;}}"
    ));
    assert!(!out.contains("var") || out.contains("256u"), "{out}");
    // an abstract literal local keeps its default type
    let out = passes(&format!(
        "{BUF}@compute @workgroup_size(1) fn main(@builtin(global_invocation_id) g:vec3u){{var c=3;var s=0.;for(var i=0;i<c;i++){{s+=f32(i);}}A[g.x]=s*2.+f32(c);}}"
    ));
    assert!(out.contains("s*2+") || out.contains("*2+"), "{out}");
    // a function returning an abstract literal isn't substituted where its type would change
    let out = passes(&format!(
        "{BUF}fn k()->f32{{return 2;}}@compute @workgroup_size(1) fn main(@builtin(global_invocation_id) g:vec3u){{var x=k();x+=.5;A[g.x]=x;}}"
    ));
    assert!(!out.contains("var a=2;") && !out.contains("=2;a+="), "{out}");
}

#[test]
fn passes_on_pointers_and_constructors() {
    // a pointer argument substitutes: (*p)[i] becomes the buffer itself
    let out = passes(&format!(
        "{BUF}fn r(p:ptr<storage,array<f32>,read_write>,i:u32)->f32{{return (*p)[i]+(*p)[i+1];}}@compute @workgroup_size(1) fn main(@builtin(global_invocation_id) g:vec3u){{A[0]=r(&A,g.x);}}"
    ));
    assert!(!out.contains("*&") && !out.contains("(*"), "{out}");
    // vec3f(0.) is vec3f(); a concrete component fixes vec3f( to vec3(
    let out = passes(&format!(
        "{BUF}@compute @workgroup_size(1) fn main(@builtin(global_invocation_id) g:vec3u){{var v=vec3f(0.);var x=A[g.x];v+=vec3f(x,1.,2.);A[g.y]=v.y+v.z;}}"
    ));
    assert!(out.contains("vec3f()") || !out.contains("vec3f(0"), "{out}");
    assert!(out.contains("vec3("), "{out}");
    // a write through a pointer parameter is a side effect: the call stays
    let out = passes(&format!(
        "{BUF}fn w(p:ptr<function,f32>){{*p+=1.;}}@compute @workgroup_size(1) fn main(@builtin(global_invocation_id) g:vec3u){{var s=A[g.x];w(&s);w(&s);A[g.x]=s;}}"
    ));
    assert!(out.contains("+=1") || out.matches("+1").count() >= 2, "{out}");
    // s can take over a, unless a pointer to a is read after it
    let reused = |rest: &str| {
        let src =
            format!("{BUF}@compute @workgroup_size(1) fn main(@builtin(global_invocation_id) g:vec3u){{var a:f32=A[g.x];a*=a;{rest}}}");
        let lang = crate::glsl::ast::Lang::Wgsl;
        let mut m = crate::glsl::program::parse_program_lang(lang, &[("common", ""), ("main", &src)], "").unwrap();
        crate::glsl::reuse::reuse_dead_vars(&mut m)
    };
    assert_eq!(reused("A[0]=a;var s:f32=A[g.y];s*=s;A[1]=s;"), 1);
    assert_eq!(reused("let p=&a;A[0]=a;var s:f32=A[g.y];s*=s;A[1]=s+*p;"), 0);
}

#[test]
fn typed_folds_loop_bounds_and_constant_calls() {
    let main = |body: &str| format!("{BUF}@compute @workgroup_size(1) fn main(@builtin(global_invocation_id) g:vec3u){{{body}}}");
    // a product with zero, an abstract zero included: x*0 of an f32 x is an f32 0
    let out = passes(&main("var x=A[g.x];let y=x*0;A[g.y]=y+x*0.+A[1];"));
    assert!(!out.contains("*0"), "{out}");
    // a swizzle of a literal constructor keeps its element type: vec2f, not vec2 (i32)
    let out = passes(&main("let v=vec3f(1.,2.,3.).xy;A[g.x]=v.x+v.y*A[2];"));
    assert!(!out.contains(".xy"), "{out}");
    // the break at the top of the loop becomes its bound
    let out = passes(&main("var s=0.;for(var i=0;i<10;i++){if(i>=4){break;}s+=A[i];}A[g.x]=s;"));
    assert!(out.contains("<4"), "{out}");
    // a call of constants: an f32 parameter computes as f32 (3/2 would be 1)
    let out = passes(&format!(
        "{BUF}fn h(x:f32)->f32{{return x/2;}}@compute @workgroup_size(1) fn main(@builtin(global_invocation_id) g:vec3u){{A[g.x]=h(3)+A[1];A[g.y]=h(5)+A[2];}}"
    ));
    assert!(out.contains("1.5") && out.contains("2.5"), "{out}");
    // with matrices, a * of two vectors or scalars still swaps; a matrix product doesn't
    let src = main("let m=mat2x2f(A[0],A[1],A[2],A[3]);let v=vec2f(A[4],A[5]);let w=m*v;A[g.x]=w.x*A[6]+dot(v,v)*w.y;");
    passes(&src);
    let program = crate::glsl::minify::Program { lang: crate::glsl::ast::Lang::Wgsl, ..Default::default() };
    let m = crate::glsl::minify::minify_program(&program, &[("common".into(), String::new()), ("main".into(), src)], &[], None, 1, false)
        .unwrap();
    let ops = crate::search::state::swappable_binaries(&m);
    let muls = ops.iter().filter(|&&n| matches!(m.node(n), crate::glsl::ast::Node::Binary { op: "*", .. })).count();
    assert_eq!(muls, 2, "the two scalar products, not m*v");
}

#[test]
fn passes_keep_loops_and_switches() {
    passes(&format!(
        "{BUF}@compute @workgroup_size(1) fn main(@builtin(global_invocation_id) g:vec3u){{var s=0.;var i=0u;loop{{s+=A[i];continuing{{i++;break if i>=g.x;}}}}switch g.y{{case 0u,1u{{s*=2.;}}default{{s=0.;}}}}A[0]=s;}}"
    ));
}

#[test]
fn parse_table() {
    // (source, minimal print or error); the prints are valid WGSL by naga (checked when added)
    let cases = [
        ("fn f()->f32{return 0x1.8p1+0x.8p0+0x1.8+0x1p-2f+.5e2f;}", "fn f()->f32{return 0x1.8p1+0x.8p0+0x1.8+0x1p-2f+50.f;}"),
        ("fn f(a:i32)->i32{ return --a+(1- -a)+-(-a); }", "fn f(a:i32)->i32{return- -a+(1- -a)+- -a;}"),
        ("fn f(a:bool)->bool{ return !!a; }", "fn f(a:bool)->bool{return!!a;}"),
        ("fn f(){ {let a=1;} ; }", "fn f(){{let a=1;}}"),
        ("fn f(a:bool){ if a { } else if !a { } else { } }", "fn f(a:bool){if a{}else if!a{}else{}}"),
        ("fn f(a:bool){ loop { if a { break; } continuing { break if a; } } }", "fn f(a:bool){loop{if a{break;}continuing{break if a;}}}"),
        ("fn f(a:i32){ var b=a; b++; b--; b+=1; b<<=1u; b>>=1u; }", "fn f(a:i32){var b=a;b++;b--;b+=1;b<<=1u;b>>=1u;}"),
        (
            "fn f(){ var c=0; for(;;){break;} for(var i=0;i<2;i++){c+=i;} while c>0 {c--;} }",
            "fn f(){var c=0;for(;;){break;}for(var i=0;i<2;i++){c+=i;}while c>0{c--;}}",
        ),
        (
            "fn f(x:i32){ switch(x){ case 1, 2: { let y=2; var z=y; } case default { } } }",
            "fn f(x:i32){switch x{case 1,2{let y=2;var z=y;}default{}}}",
        ),
        ("fn f(x:i32){ switch x { case 1, default: {} } }", "fn f(x:i32){switch x{case 1,default{}}}"),
        ("fn f(p:ptr<function,i32>){ *p=1; let q=&*p; }", "fn f(p:ptr<function,i32>){*p=1;let q=&*p;}"),
        ("fn f(){ var a:array<array<f32,2>,2>; a[0][1]=1.; }", "fn f(){var a:array<array<f32,2>,2>;a[0][1]=1.;}"),
        ("var<private> m: array<vec3<f32>,2>=array<vec3<f32>,2>();", "var<private>m:array<vec3<f32>,2> =array<vec3<f32>,2>();"),
        ("fn f(){ let a=vec2<f32>(1.)>=vec2<f32>(0.); }", "fn f(){let a=vec2<f32>(1.)>=vec2<f32>(0.);}"),
        ("fn f()->i32{return 012;}", "error: WGSL: a decimal literal can't start with 0: \"012\""),
        ("fn f()->f32{return 1e;}", "error: WGSL line 1 near \"e\": expected \";\""),
        ("fn f(){} /* open", "error: WGSL line 1: unclosed comment"),
        ("fn f(){ let a=1; } $", "error: WGSL: unexpected character '$' at line 1"),
        ("enable f16", "error: WGSL line 1 near \"\": a directive needs a ';'"),
        ("@group(0) struct S{a:f32}", "error: WGSL line 1 near \"struct\": attributes on a struct"),
        ("@group(0) alias A=f32;", "error: WGSL line 1 near \"alias\": attributes on an alias"),
        ("let x=1;", "error: WGSL line 1 near \"let\": expected a module-scope declaration"),
        ("@foo(+) fn f(){}", "error: WGSL line 1 near \"+\": expected an attribute argument"),
        (
            "var<private> a: array<f32, 1.5>;",
            "error: WGSL line 1 near \"1.5\": a template argument must be a type, a word or an integer literal",
        ),
        ("fn f(){ override a=1; }", "error: WGSL line 1 near \"override\": expected an expression"),
        ("fn f(){ var a; }", "error: WGSL line 1 near \";\": a declaration needs a type or an initializer"),
        ("fn f(){", "error: WGSL line 1 near \"\": unexpected end"),
        ("fn f(){ for(var i=0;i<2;let j=1){} }", "error: WGSL line 1 near \")\": a for update can't declare"),
        ("fn f(){ 1+2; }", "error: WGSL line 1 near \"+\": expected a declaration, assignment, increment or call statement"),
        (
            "fn f(a:i32)->i32{ return (a /*| a a */); }",
            "error: WGSL line 1 near \"a\": an alternative comment must hold exactly one expression",
        ),
        ("fn f()->i32{ return vec2<i32>; }", "error: WGSL line 1 near \";\": a template list without a call"),
        ("fn f()->i32{ return ); }", "error: WGSL line 1 near \")\": expected an expression"),
        ("fn f(x:i32){ switch x { default, case 3 { } } }", "error: WGSL line 1 near \",\": expected \"{\""),
    ];
    let failed: Vec<String> = cases
        .iter()
        .filter_map(|(src, want)| {
            let got = parse(src).and_then(|m| print_module(&m, &m.decls, None, true)).unwrap_or_else(|e| format!("error: {e}"));
            (got != *want).then(|| format!("{src}\n   got  {got}\n   want {want}"))
        })
        .collect();
    assert!(failed.is_empty(), "\n{}", failed.join("\n"));
}

/// `PROBE_IN=cases.txt cargo test --lib wgsl::tests::probe -- --nocapture`: (source, minimal
/// print or error) rows.
#[test]
fn probe() {
    let Some(path) = std::env::var_os("PROBE_IN") else { return };
    for c in std::fs::read_to_string(path).unwrap().lines().filter(|l| !l.is_empty()) {
        let got = parse(c).and_then(|m| print_module(&m, &m.decls, None, true)).unwrap_or_else(|e| format!("error: {e}"));
        let naga = if got.starts_with("error") {
            String::new()
        } else {
            naga_ok(&got).err().map_or(String::new(), |e| format!(" NAGA {}", e.lines().next().unwrap_or("")))
        };
        println!("PROBE ({c:?}, {got:?}),{naga}");
    }
}

/// The consistent start sorts the runs of WGSL statements, `let` ones too.
#[test]
fn sorted_runs() {
    use crate::search::state::SearchState;
    let src =
        format!("{BUF}@compute @workgroup_size(1) fn main(@builtin(global_invocation_id) g:vec3u){{let x=A[g.x];let y=A[g.y];A[0]=x+y;}}");
    let mut s = SearchState::new(parse(&src).unwrap(), true, false).unwrap();
    assert!(!s.a.stmt_runs.is_empty());
    for rule in 0..4 {
        crate::search::polish::sort_runs(&mut s, rule);
        naga_ok(&print_module(&s.module, &s.module.decls, None, true).unwrap()).unwrap();
    }
}

/// float-loops on WGSL: the counter becomes `var k=0.` (`k++` becomes `k+=1`, as `++` takes
/// integers only), each f32(k) becomes k, and comparisons with abstract ints stay; naga accepts
/// every output. Other uses, and suffixed literals, keep the int counter.
#[test]
fn float_loops() {
    use crate::glsl::minify::{Program, minify_program};
    use crate::glsl::program::{PrintMode, split_program};
    use crate::glsl::simplify;
    let main = |body: &str| {
        format!("{BUF}@compute @workgroup_size(1) fn main(@builtin(global_invocation_id) g:vec3u){{var s=A[g.x];{body}A[g.y]=s;}}")
    };
    let first = |body: &str| -> String {
        let program = Program { lang: crate::glsl::ast::Lang::Wgsl, ..Program::default() };
        let sources = vec![("common".to_string(), String::new()), ("main".to_string(), main(body))];
        let mut m = minify_program(&program, &sources, &["dce", "simplify"], None, 1, false).unwrap();
        if !simplify::float_loops(&m).first().is_some_and(|k| simplify::float_loop(&mut m, k)) {
            return "-".into();
        }
        let code = split_program(&mut m, PrintMode::Checked, None).unwrap().join("");
        naga_ok(&code).unwrap_or_else(|e| panic!("{e}\n{code}"));
        let s = code.find("var s=A[g.x];").unwrap() + 13;
        code[s..code.find("A[g.y]=s;").unwrap()].to_string()
    };
    for (body, want) in [
        ("for(var k=0;k<5;k++){s+=f32(k);}", "for(var k=0.;k<5;k+=1){s+=k;}"),
        ("for(var k:i32=1;k<=8;k+=2){s+=f32(k)*.5;}", "for(var k=1.;k<=8;k+=2){s+=k*.5;}"),
        ("for(var k=4;k>0;k--){s*=f32(k);}", "for(var k=4.;k>0;k-=1){s*=k;}"),
        ("for(var k=0;k<5;k++){s+=f32(k);s+=A[k];}", "-"),
        ("for(var k=0;k<5;k++){s+=f32(k*2);}", "-"),
        ("for(var k=0;k<5i;k++){s+=f32(k);}", "-"),
        ("for(var k=0u;k<5u;k++){s+=f32(k);}", "-"),
        ("for(var k=0;k<5;k++){s+=1.;}", "-"),
    ] {
        naga_ok(&main(body)).unwrap_or_else(|e| panic!("{e}\n{body}"));
        assert_eq!(first(body), want, "{body}");
    }
}

/// A local isn't replaced by its value past a write the names don't show: through a pointer, of what
/// a pointer points to, or into a storage texture. Without one in between it is.
#[test]
fn values_wait_for_writes_at_a_distance() {
    let run = |body: &str| {
        let src = format!(
            "@group(0)@binding(0)var o:texture_storage_2d<r32float,read_write>;fn add(p:ptr<function,f32>){{*p+=1.;}}fn put(){{textureStore(o,vec2(1),vec4(3.));}}\
             @fragment fn main(@location(0)u:vec4f)->@location(0)vec4f{{var x=u.y;let q=&x;{body}}}"
        );
        let mut m = parse(&src).unwrap();
        let many = crate::glsl::simplify::multi_use_locals(&m).len();
        crate::glsl::simplify::simplify_all(&mut m);
        (many, print_module(&m, &m.decls, None, false).unwrap())
    };
    let load = "textureLoad(o,vec2(1)).x";
    for (value, write) in [
        ("x*u.x", "*q=2.;"),
        ("x*u.x", "add(q);"),
        ("x*u.x", "add(&x);"),
        ("*q*u.x", "x=2.;"),
        ("*q*u.x", "*q=2.;"),
        (load, "textureStore(o,vec2(1),vec4(2.));"),
        (load, "put();"),
    ] {
        for (uses, n) in [("vec4f(a,a,x,1)", 1), ("vec4f(a,0,x,1)", 0)] {
            let (many, text) = run(&format!("let a={value};{write}return {uses};"));
            assert!(many == 0 && text.contains("let a="), "{value} {write} {uses}: {many} {text}");
            let (many, _) = run(&format!("let a={value};return {uses};"));
            assert_eq!(many, n, "{value} {uses}");
        }
    }
    // a write of another variable by its own name reaches nothing else, wherever pointers are
    let (many, _) = run("var z=u.z;let w=&z;let a=x*u.x;z=2.;add(w);return vec4f(a,a,x,z);");
    assert_eq!(many, 0);
    let (many, _) = run("var z=u.z;let a=x*u.x;z=2.;return vec4f(a,a,x,z);");
    assert_eq!(many, 1);
}
