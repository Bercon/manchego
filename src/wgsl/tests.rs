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
    match naga_ok(src) {
        Err(e) if !e.contains("InvalidArgumentPointerSpace") => panic!("source rejected by naga: {e}\n{src}"),
        _ => {}
    }
    let code = packed(src).unwrap();
    match naga_ok(&code) {
        Err(e) if !e.contains("InvalidArgumentPointerSpace") => panic!("output rejected by naga: {e}\n{code}"),
        _ => {}
    }
    code
}

/// passes() without naga.
fn packed(src: &str) -> Result<String, String> {
    use crate::glsl::minify::{Program, minify_program};
    use crate::glsl::program::{PrintMode, split_program};
    use crate::search::state::SearchState;
    let program = Program { lang: crate::glsl::ast::Lang::Wgsl, ..Program::default() };
    let sources = vec![("common".to_string(), String::new()), ("main".to_string(), src.to_string())];
    let m = minify_program(&program, &sources, &["dce", "inline", "simplify", "reuse"], None, 1, false)?;
    let mut s = SearchState::new(m, true, true)?;
    s.apply_names();
    s.verify()?;
    Ok(split_program(&mut s.module, PrintMode::Checked, None)?.join(""))
}

/// A sample or a derivative stays where every pixel gets to it: naga refuses the ones that moved.
#[test]
fn samples_stay_out_of_branches() {
    let head = "@group(0)@binding(0)var t:texture_2d<f32>;@group(0)@binding(1)var s:sampler;";
    let look = "fn look(p:vec2f)->f32{let c=textureSample(t,s,p);return c.x*c.y;}";
    let run = |functions: &str, body: &str| {
        passes(&format!("{head}{functions}@fragment fn main(@location(0)u:vec4f)->@location(0)vec4f{{var x=u;{body}return x;}}"))
    };
    let sample = "textureSample(";
    for (functions, body, asks, branch) in [
        // into a branch, a loop's body, behind a return, a function's sample
        ("", "let c=textureSample(t,s,u.xy);if u.z>0.{x=c;}", sample, "if"),
        ("", "let c=dpdx(u.x);if u.z>0.{x.y=2.;}else{x.x=c;}", "dpdx(", "if"),
        ("", "let c=fwidth(u.x);if u.z>0.{return x;}x.x=c;", "fwidth(", "if"),
        ("", "let c=textureSample(t,s,u.xy).x;let d=u.z>0.&&c>.5;if d{x.y=2.;}", sample, "&&"),
        (look, "let c=look(u.xy)+look(u.yx);if u.z>0.{x.x=c;}", "+", "if"),
        // as an argument, into the function's `&&`
        ("fn both(a:f32,b:f32)->bool{return a>0.&&b>.5;}", "if both(u.z,dpdy(u.y)){x.x=2.;}", "dpdy(", "&&"),
    ] {
        let out = run(functions, body);
        assert!(out.find(asks).unwrap() < out.find(branch).unwrap(), "{body}: {out}");
    }
    // where every pixel gets to it, or a level is given, it moves
    for body in [
        "let c=textureSample(t,s,u.xy);x.z=2.;x+=c;",
        "let c=textureSample(t,s,u.xy);if c.x>0.{x.y=2.;}",
        "let c=textureSample(t,s,u.xy);for(var i=0;i<3;i++){if x.y>4.{break;}x.y+=x.y;}x+=c;",
        "let c=textureSampleLevel(t,s,u.xy,0.);if u.z>0.{x=c;}",
    ] {
        let out = run("", body);
        assert!(!out.contains("let "), "{body}: {out}");
    }
}

/// The operands of `&&` and `||` swap only where the left one may move behind the right.
#[test]
fn samples_stay_left_of_and() {
    let swaps = |cond: &str| {
        let src = format!("@fragment fn main(@location(0)u:vec4f)->@location(0)vec4f{{if {cond}{{return u;}}return u.yxzw;}}");
        let m = parse(&src).unwrap();
        crate::search::choices::swappable_binaries(&m)
            .into_iter()
            .filter(|&n| matches!(m.node(n), crate::glsl::ast::Node::Binary { op: "&&", .. }))
            .count()
    };
    assert_eq!((swaps("u.x>0.&&u.y>0."), swaps("dpdx(u.x)>0.&&u.y>0.")), (1, 0));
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

/// What WGSL's extensions add, through the passes and the renaming (Chrome compiles both sides of each
/// row; naga doesn't know them all). Subgroup and quad calls stay where they are, a filter inside a
/// function goes to its attributes and with it into the caller.
#[test]
fn extensions() {
    let cases = [
        (
            "enable f16;@group(0)@binding(0)var<storage,read_write>A:array<vec4<f16>>;fn h(x:f16)->f16{return x*2;}@compute @workgroup_size(1) fn m(@builtin(global_invocation_id)g:vec3u){A[g.x]=vec4h(1,2,3,4)*h(A[g.y].x)+vec4h(mat2x2h(1,0,0,1)[0],f16(g.x),1.5h);}",
            "enable f16;@group(0)@binding(0)var<storage,read_write>a:array<vec4<f16>>;@compute@workgroup_size(1)fn b(@builtin(global_invocation_id)b:vec3u){a[b.x]=vec4h(1,2,3,4)*(a[b.y].x*2)+vec4(mat2x2h(1,0,0,1)[0],f16(b.x),1.5h);}",
        ),
        (
            "enable dual_source_blending;struct Out{@location(0)@blend_src(0)color:vec4f,@location(0)@blend_src(1)blend:vec4f}@fragment fn m(@builtin(position)p:vec4f)->Out{var o:Out;o.color=p;o.blend=p*.5;return o;}",
            "enable dual_source_blending;struct a{@location(0)@blend_src(0)a:vec4f,@location(0)@blend_src(1)b:vec4f}@fragment fn b(@builtin(position)c:vec4f)->a{var b:a;b.a=c;b.b=c*.5;return b;}",
        ),
        (
            "enable clip_distances;struct Out{@builtin(position)pos:vec4f,@builtin(clip_distances)clip:array<f32,2>}@vertex fn m(@builtin(vertex_index)i:u32)->Out{var o:Out;o.pos=vec4f(f32(i),0,0,1);o.clip[0]=o.pos.x;return o;}",
            "enable clip_distances;struct a{@builtin(position)a:vec4f,@builtin(clip_distances)b:array<f32,2>}@vertex fn b(@builtin(vertex_index)c:u32)->a{var b:a;b.a=vec4(f32(c),0,0,1);b.b[0]=b.a.x;return b;}",
        ),
        (
            "enable primitive_index;@fragment fn m(@builtin(primitive_index)p:u32)->@location(0)vec4f{return vec4f(f32(p));}",
            "enable primitive_index;@fragment fn a(@builtin(primitive_index)a:u32)->@location(0)vec4f{return vec4f(f32(a));}",
        ),
        (
            "enable subgroups;enable subgroup_size_control;requires subgroup_id;@group(0)@binding(0)var<storage,read_write>A:array<u32>;@compute @workgroup_size(16) @subgroup_size(16) fn m(@builtin(subgroup_id)i:u32,@builtin(num_subgroups)n:u32){A[i]=n;}",
            "enable subgroups;enable subgroup_size_control;requires subgroup_id;@group(0)@binding(0)var<storage,read_write>a:array<u32>;@compute@workgroup_size(16)@subgroup_size(16)fn b(@builtin(subgroup_id)b:u32,@builtin(num_subgroups)c:u32){a[b]=c;}",
        ),
        (
            "enable subgroups;@group(0)@binding(0)var<storage,read_write>A:array<f32>;@compute @workgroup_size(8) fn m(@builtin(global_invocation_id)g:vec3u){let s=subgroupAdd(A[g.x]);let q=A[g.y]*2.;if g.x>3u{A[g.x]=s+q;}}",
            "enable subgroups;@group(0)@binding(0)var<storage,read_write>a:array<f32>;@compute@workgroup_size(8)fn b(@builtin(global_invocation_id)b:vec3u){let c=subgroupAdd(a[b.x]);let d=a[b.y]*2;if b.x>3u{a[b.x]=c+d;}}",
        ),
        (
            "enable subgroups;@group(0)@binding(0)var<storage,read_write>A:array<f32>;fn k(x:f32)->f32{return subgroupMax(x)*2.;}@compute @workgroup_size(8) fn m(@builtin(global_invocation_id)g:vec3u){var s=k(A[g.x]);if A[g.y]>3.{s+=1.;}A[g.x]=s;}",
            "enable subgroups;@group(0)@binding(0)var<storage,read_write>a:array<f32>;@compute@workgroup_size(8)fn b(@builtin(global_invocation_id)b:vec3u){var c=subgroupMax(a[b.x])*2;if a[b.y]>3{c+=1;}a[b.x]=c;}",
        ),
        (
            "enable subgroups;@fragment fn m(@builtin(position)p:vec4f)->@location(0)vec4f{let d=quadSwapX(p);let e=p*2.;if p.x>9.{return d;}return e;}",
            "enable subgroups;@fragment fn a(@builtin(position)a:vec4f)->@location(0)vec4f{let b=quadSwapX(a);if a.x>9{return b;}return a*2;}",
        ),
        (
            "requires immediate_address_space;struct Im{a:f32,b:f32}var<immediate>im:Im;fn f(p:ptr<immediate,Im>)->f32{let q=p.a;return q*(*p).b+q;}@fragment fn m(@builtin(position)p:vec4f)->@location(0)vec4f{return vec4f(f(&im)*p.x);}",
            "requires immediate_address_space;struct b{a:f32,b:f32}var<immediate>a:b;@fragment fn c(@builtin(position)c:vec4f)->@location(0)vec4f{let b=(&a).a;return vec4f((b*a.b+b)*c.x);}",
        ),
        (
            "requires linear_indexing;@group(0)@binding(0)var<storage,read_write>A:array<u32>;@compute @workgroup_size(1) fn m(@builtin(global_invocation_index)g:u32,@builtin(workgroup_index)w:u32){A[g]=w;}",
            "requires linear_indexing;@group(0)@binding(0)var<storage,read_write>a:array<u32>;@compute@workgroup_size(1)fn b(@builtin(global_invocation_index)b:u32,@builtin(workgroup_index)c:u32){a[b]=c;}",
        ),
        (
            "requires texture_and_sampler_let,texture_formats_tier1;@group(0)@binding(0)var tex:texture_2d<f32>;@group(0)@binding(1)var o:texture_storage_2d<rg16unorm,write>;@compute @workgroup_size(1) fn m(){let u=tex;textureStore(o,vec2(),textureLoad(u,vec2i(),0));}",
            "requires texture_and_sampler_let,texture_formats_tier1;@group(0)@binding(0)var a:texture_2d<f32>;@group(0)@binding(1)var b:texture_storage_2d<rg16unorm,write>;@compute@workgroup_size(1)fn c(){textureStore(b,vec2(),textureLoad(a,vec2i(),0));}",
        ),
        (
            "requires swizzle_assignment;@fragment fn m(@builtin(position)p:vec4f)->@location(0)vec4f{var v=p;v.xy=v.yx;v.zw*=v.xy;return v;}",
            "requires swizzle_assignment;@fragment fn a(@builtin(position)b:vec4f)->@location(0)vec4f{var a=b;a.xy=a.yx;a.zw*=a.xy;return a;}",
        ),
        (
            "requires buffer_view;struct Pt{pos:vec2f,vel:vec2f}@group(0)@binding(0)var<storage,read_write>buf:buffer;@compute @workgroup_size(1) fn m(@builtin(global_invocation_id)g:vec3u){let p=bufferView<Pt>(&buf,g.x*16);let old=p.vel;p.vel=vec2f(1,2);bufferView<Pt>(&buf,0).pos=old+p.vel;let a=bufferArrayView<array<f32>>(&buf,0,bufferLength(&buf));a[1]=3.;*bufferView<f32>(&buf,0)=1;}",
            "requires buffer_view;struct b{b:vec2f,a:vec2f}@group(0)@binding(0)var<storage,read_write>a:buffer;@compute@workgroup_size(1)fn c(@builtin(global_invocation_id)d:vec3u){let c=bufferView<b>(&a,d.x*16);let e=c.a;c.a=vec2f(1,2);bufferView<b>(&a,0).b=e+c.a;let f=bufferArrayView<array<f32>>(&a,0,bufferLength(&a));f[1]=3;*bufferView<f32>(&a,0)=1;}",
        ),
        (
            "@must_use fn f(x:f32)->f32{return x+1;}@fragment fn m(@builtin(position)p:vec4f)->@location(0)vec4f{return vec4f(f(p.x),f(p.y),0,1);}",
            "fn a(a:f32)->f32{return a+1;}@fragment fn b(@builtin(position)b:vec4f)->@location(0)vec4f{return vec4(a(b.x),a(b.y),0,1);}",
        ),
        (
            "@group(0)@binding(0)var t:texture_2d<f32>;@group(0)@binding(1)var s:sampler;fn look(p:vec2f)->vec4f{var c=vec4f();@diagnostic(off,derivative_uniformity) if p.x>1.{c=textureSample(t,s,p);}return c;}@fragment fn m(@builtin(position)p:vec4f)->@location(0)vec4f{return look(p.xy);}",
            "@group(0)@binding(0)var a:texture_2d<f32>;@group(0)@binding(1)var b:sampler;@fragment@diagnostic(off,derivative_uniformity)fn c(@builtin(position)e:vec4f)->@location(0)vec4f{let c:vec2f=e.xy;var d=vec4f();if c.x>1{d=textureSample(a,b,c);}return d;}",
        ),
        (
            "@group(0)@binding(0)var t:texture_2d<f32>;@group(0)@binding(1)var s:sampler;@fragment @diagnostic(error,derivative_uniformity) fn m(@builtin(position)p:vec4f)->@location(0)vec4f{var c=vec4f();switch i32(p.x) @diagnostic(off,derivative_uniformity) {case 1 @diagnostic(warning,derivative_uniformity) {c=textureSample(t,s,p.xy);}default{c.x=1.;}}loop @diagnostic(off,chromium.unreachable_code) {c.y+=1.;if c.y>4.{break;}continuing @diagnostic(error,derivative_uniformity) {c.z+=1.;}}return c;}",
            "@group(0)@binding(0)var a:texture_2d<f32>;@group(0)@binding(1)var b:sampler;@fragment@diagnostic(off,derivative_uniformity)@diagnostic(off,chromium.unreachable_code)fn c(@builtin(position)d:vec4f)->@location(0)vec4f{var c=vec4f();switch i32(d.x){case 1{c=textureSample(a,b,d.xy);}default{c.x=1;}}loop{c.y+=1;if c.y>4{break;}continuing{c.z+=1;}}return c;}",
        ),
    ];
    for (src, want) in cases {
        assert_eq!(packed(src).as_deref(), Ok(want), "{src}");
    }
    for (bad, err) in [
        ("fn f(){@diagnostic(off,derivative_uniformity) let a=1;}", "attributes on a statement that takes none"),
        ("fn f(){@must_not if true {}}", "'@must_not' isn't an attribute of a statement"),
        ("struct sample{a:f32}var<private> s:array<sample,2>;", "'sample' is a word of WGSL's own"),
    ] {
        let e = packed(&format!("{bad}@compute @workgroup_size(1) fn m(){{}}")).unwrap_err();
        assert!(e.contains(err), "{bad}: {e}");
    }
}

/// A loop's continuing block sees the body's locals: b doesn't become a, whose name is another's there.
#[test]
fn reuse_and_the_continuing_block() {
    let out = passes(&format!(
        "{BUF}@compute @workgroup_size(1) fn main(){{var a:f32=A[0];a*=a;A[1]=a;\
         loop{{var b:f32=A[2];b*=b;if b>9{{break;}}continuing{{var a:f32=A[1];a*=a;A[2]+=b+a+1;}}}}}}"
    ));
    assert!(out.contains("var b:f32=") && out.contains("continuing{var d:f32="), "{out}");
}

/// Entry points: one name for all where each module has one; those of a module apart; those the script
/// gives one name alike. The script's `$name`s get them, through the search's renaming.
#[test]
fn entry_points() {
    use crate::glsl::minify::{Program, minify_program};
    use crate::glsl::program::{PrintMode, split_program};
    use crate::search::state::SearchState;
    let entry = |stage: &str, name: &str| match stage {
        "v" => format!("@vertex fn {name}()->@builtin(position)vec4f{{return vec4f(k);}}"),
        "f" => format!("@fragment fn {name}()->@location(0)vec4f{{return vec4f(k);}}"),
        _ => format!("@compute @workgroup_size(1) fn {name}(){{_=k;}}"),
    };
    // (the parts' entry points, the script's names, the entry points as printed: a is the constant's)
    let cases = [
        ("c.main|c.main|c.other", "", "b|b|b"),
        ("v.vs f.fs|c.main", "", "b c|b"),
        ("c.one c.two|c.one|c.three", "one two", "b c|b|b"),
        ("c.two c.one|c.one c.three|c.two", "one two three", "b c|c b|b"),
    ];
    let state = |parts: &str, names: &str| {
        let mut sources = vec![("common".to_string(), "override k=1.;".to_string())];
        for (n, part) in parts.split('|').enumerate() {
            let code = part.split(' ').map(|e| e.split_once('.').unwrap()).map(|(s, name)| entry(s, name)).collect();
            sources.push((format!("p{n}"), code));
        }
        let script_names = names.split_whitespace().map(String::from).collect();
        let program = Program { lang: crate::glsl::ast::Lang::Wgsl, script_names, ..Program::default() };
        minify_program(&program, &sources, &["dce", "inline", "simplify", "reuse"], None, 1, false)
            .and_then(|m| SearchState::new(m, true, true))
    };
    let mut rand = crate::rng::Rng::new(3);
    for (parts, names, want) in cases {
        let mut s = state(parts, names).unwrap();
        for moves in [0, 200] {
            for _ in 0..moves {
                s.mutate(&mut rand);
            }
            s.apply_names();
            s.verify().unwrap();
            let uniforms = s.uniforms();
            let code = split_program(&mut s.module, PrintMode::Checked, None).unwrap();
            code[1..].iter().for_each(|part| naga_ok(&(code[0].clone() + part)).unwrap());
            // the stages' declarations move: each entry point by the name it was written with
            let printed = |part: usize| -> Vec<&str> { code[part].split("fn ").skip(1).map(|f| f.split('(').next().unwrap()).collect() };
            if moves == 0 {
                let all: Vec<String> = (1..code.len()).map(|p| printed(p).join(" ")).collect();
                assert_eq!(all.join("|"), want, "{parts}");
            }
            for (n, part) in parts.split('|').enumerate() {
                let own: Vec<&str> = part.split(' ').map(|e| e.split_once('.').unwrap().1).collect();
                let distinct: std::collections::HashSet<&str> = printed(n + 1).into_iter().collect();
                assert_eq!(distinct.len(), own.len());
                for (old, new) in &uniforms {
                    assert!(!own.contains(&&old[1..]) || distinct.contains(new.as_str()), "{parts}: {uniforms:?} {code:?}");
                }
            }
            assert_eq!(uniforms.len(), names.split_whitespace().count());
        }
    }
    for (parts, names, err) in [
        ("c.one c.two", "one", "p0: 'one' and 'two' are both @compute, and the script names no 'two'"),
        ("c.k", "k", "'k' is an entry point and another declaration"),
        ("c.one", "gone", "$gone is not a module-scope shader name"),
    ] {
        let e = state(parts, names).err().unwrap();
        assert!(e.contains(err), "{e}");
    }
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
/// print or error) rows. With PROBE_PASSES=1 the print after the passes and the renaming.
#[test]
fn probe() {
    let Some(path) = std::env::var_os("PROBE_IN") else { return };
    for c in std::fs::read_to_string(path).unwrap().lines().filter(|l| !l.is_empty()) {
        let got = match std::env::var_os("PROBE_PASSES") {
            Some(_) => packed(c),
            None => parse(c).and_then(|m| print_module(&m, &m.decls, None, true)),
        };
        let got = got.unwrap_or_else(|e| format!("error: {e}"));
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
