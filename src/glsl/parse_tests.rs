//! The preprocessor, the tokenizer and the parser: (source, minimal print or error) tables.

use crate::glsl::ast::Lang;
use crate::glsl::parse::{parse, preprocess};
use crate::glsl::print::print_module;
use crate::glsl::program::parse_program_lang;

/// The minimal print of the preprocessed and parsed source, or "error: ...".
fn parsed(src: &str) -> String {
    match preprocess(src).and_then(|p| parse(&p)) {
        Ok(m) => print_module(&m, &m.decls, true).unwrap_or_else(|e| format!("print error: {e}")),
        Err(e) => format!("error: {e}"),
    }
}

/// `PROBE_IN=cases.txt cargo test --lib parse_tests::probe -- --nocapture`: a table row per line
/// (`\n` in a line is a line break).
#[test]
fn probe() {
    let Some(path) = std::env::var_os("PROBE_IN") else { return };
    for c in std::fs::read_to_string(path).unwrap().lines().filter(|l| !l.is_empty()) {
        let src = c.replace(r"\n", "\n");
        println!("PROBE ({c:?}, {:?}),", parsed(&src));
    }
}

/// The program of parts (`|` between them: common first), resolved: its minimal print or the error.
fn program(lang: Lang, src: &str) -> String {
    let names = ["common", "scene", "post"];
    let parts: Vec<(&str, &str)> = names.iter().copied().zip(src.split('|')).collect();
    let m = match parse_program_lang(lang, &parts, "") {
        Ok(m) => m,
        Err(e) => return format!("error: {e}"),
    };
    if let Err(e) = crate::glsl::resolve::Resolver::new(&m, &m.decls) {
        return format!("error: {e}");
    }
    match lang {
        Lang::Glsl => print_module(&m, &m.decls, true),
        Lang::Wgsl => crate::wgsl::print::print_module(&m, &m.decls, None, true),
    }
    .unwrap_or_else(|e| format!("print error: {e}"))
}

#[test]
fn resolve_errors() {
    // (common|scene[|post], the error)
    let glsl = [
        ("|float sin;void main(){}", "error: GLSL: 'sin' redeclares a builtin or keyword"),
        (
            "|float f(float x){return x;}float f(float y){return y;}void main(){}",
            "error: 'f' is declared twice in scene (one declaration per name: no overloads or prototypes)",
        ),
        ("|void main(){float a;float a;}", "error: GLSL: 'a' declared twice in one scope"),
        ("|void main(){a=1.;}", "error: GLSL: 'a' is not declared (before its use)"),
        ("|void main(){float a=b;float b;}", "error: GLSL: 'b' is not declared (before its use)"),
        (
            "float a;|float a;void main(){}",
            "error: 'a' is declared in both common and scene: the shaders are minimized as one program, so give it one name per part or move it to common.glsl",
        ),
        (
            "|float a;void main(){}|void main(){a=1.;}",
            "error: 'a' is declared in scene but used in post: a part sees only common's declarations and its own",
        ),
        (
            "|float f(){return 1.;}void main(){}|void main(){gl_FragColor=vec4(f());}",
            "error: 'f' is declared in scene but used in post: a part sees only common's declarations and its own",
        ),
        ("float c;|float a=c;void main(){}|void main(){c=1.;}", "float c,a=c;void main(){}void main_post(){c=1.;}"),
        (
            "|float a;void main(){}|float a;void main(){}",
            "error: 'a' is declared in both scene and post: the shaders are minimized as one program, so give it one name per part or move it to common.glsl",
        ),
    ];
    let wgsl = [
        ("|fn f(){}fn f(){}", "error: 'f' is declared twice in scene (one declaration per name: no overloads or prototypes)"),
        ("|fn f(){a=1;}", "error: WGSL: 'a' is not declared"),
        ("|fn f(){let a=1;let b=a;}", "fn f(){let a=1;let b=a;}"),
        ("@compute @workgroup_size(1) fn c(){}|", "error: common: WGSL entry point 'c': one per part, none in common"),
        (
            "|@compute @workgroup_size(1) fn c(){}@compute @workgroup_size(1) fn d(){}",
            "error: scene: WGSL entry point 'd': one per part, none in common",
        ),
        (
            "|const k=1;@compute @workgroup_size(1) fn c(){}|@compute @workgroup_size(1) fn d(){let x=k;}",
            "error: 'k' is declared in scene but used in post: a part sees only common's declarations and its own",
        ),
        ("|fn main2(){}", "error: scene: WGSL names starting with main are kept for the entry points"),
    ];
    let failed: Vec<String> = glsl
        .iter()
        .map(|c| (Lang::Glsl, c))
        .chain(wgsl.iter().map(|c| (Lang::Wgsl, c)))
        .filter_map(|(lang, (src, want))| {
            let got = program(lang, src);
            (got != *want).then(|| format!("{src}\n   got  {got}\n   want {want}"))
        })
        .collect();
    assert!(failed.is_empty(), "\n{}", failed.join("\n"));
}

#[test]
fn preprocess_tokenize_parse() {
    // (source with `\n` for line breaks, the print or the error)
    let cases = [
        ("#if 1+2*3==7 && (4|1)==5 && (6^3)==5 && (6&3)==2 && 1<<2==4 && 8>>1==4 && 7%4==3 && 9/3==3\\nfloat a;\\n#endif", "float a;"),
        ("#if 2!=3 && 1<2 && 2<=2 && 3>=2 && !0 && ~0==-1 && -1<0 && +1==1 && (0||1)\\nfloat a;\\n#endif", "float a;"),
        ("#if 0 || 2>3\\nfloat a;\\n#else\\nfloat b;\\n#endif", "float b;"),
        ("#if NOT_DEFINED\\nfloat a;\\n#endif", ""),
        ("#define X\\n#if defined X && defined(X)\\nfloat a;\\n#endif", "float a;"),
        ("#if defined(X\\nfloat a;\\n#endif", "error: GLSL line 1: defined( needs a ')'"),
        ("#if 1/0\\n#endif", "error: GLSL line 1: division by zero in a condition"),
        ("#if 1%0\\n#endif", "error: GLSL line 1: division by zero in a condition"),
        ("#if (1\\n#endif", "error: GLSL line 1: a condition needs a ')'"),
        ("#if )\\n#endif", "error: GLSL line 1: unexpected \")\" in a condition"),
        ("#if 1 2\\n#endif", "error: GLSL line 1: unexpected \"2\" in a condition"),
        ("#endif", "error: GLSL line 1: #endif without #if"),
        ("#if 1\\nfloat a;", "error: GLSL: #if without #endif"),
        ("#define\\n", "error: GLSL line 1: #define needs a name"),
        ("#error boom", "error: GLSL line 1: #error boom"),
        (
            "#extension GL_OES_standard_derivatives : enable",
            "error: GLSL line 1: unsupported directive \"#extension GL_OES_standard_derivatives : enable\"",
        ),
        ("#define F(a,b) a+b\\nfloat x=F((1.,2.),3.);", "float x=(1.,2.)+3.;"),
        ("#define F(a,b) a+b\\nfloat x=F(1.);", "error: GLSL: macro F takes 2 arguments"),
        ("#define F(a) a\\nfloat F=1.;", "float F=1.;"),
        ("#define G(a,b) b\\nfloat x=G(1.,2.);", "float x=2.;"),
        ("#define A A+1.\\nfloat x=A;", "error: GLSL: recursive #define"),
        ("float a;/* never closed", "error: GLSL line 1 near \"/\": expected a type"),
        ("float a=(1./*| 2.\\n */);", "float a=1.;"),
        ("float a=1./*x*/+2.;", "float a=1.+2.;"),
        ("float a=1.;/*| a */", "error: GLSL line 1 near \"/*| a */\": expected a type"),
        ("float a=09;", "error: GLSL: bad octal literal \"09\""),
        ("float a=1.@2.;", "error: GLSL: unexpected character '@' at line 1"),
        ("float[2] a[2];", "error: GLSL line 1 near \";\": arrays of arrays are not GLSL ES 3.00"),
        ("struct S{float a[];};S s;void main(){s.a;}", "error: GLSL line 1 near \";\": a member array needs a size"),
        ("void f(float a[]){}void main(){}", "error: GLSL line 1 near \")\": a parameter array needs a size"),
        ("layout(location=x) out vec4 o;", "error: GLSL line 1 near \"x\": a location must be an integer literal"),
        ("layout(location=0) float o;", "error: GLSL line 1 near \"o\": expected in or out"),
        ("float f(){return f();}void main(){f();}", "float f(){return f();}void main(){f();}"),
        ("float f();float g(){return f();}float f(){return g();}void main(){f();}", "error: GLSL: recursive functions"),
        ("precision foo float;", "error: GLSL line 1 near \"foo\": expected a precision"),
        ("void main(){;;}", "void main(){}"),
        ("float a=(1. /*| 2. */ /*| 3. */);", "float a=1.;"),
        ("float a=(1. /*| 2. 3. */);", "error: GLSL line 1 near \"3.\": an alternative comment must hold exactly one expression"),
        ("void f(const in float a){}void main(){f(1.);}", "void f(const in float a){}void main(){f(1.);}"),
        ("float f(const float a){return a;}void main(){f(1.);}", "float f(const float a){return a;}void main(){f(1.);}"),
        ("float a=;", "error: GLSL line 1 near \";\": expected an expression"),
        ("float a=1.", "error: GLSL line 1 near \"\": expected \";\""),
        ("void main(){float b=float[](1.,2.)[0];}", "void main(){float b=float[](1.,2.)[0];}"),
        ("void main(){float b[2]=float[2](1.,2.);}", "void main(){float b[2]=float[2](1.,2.);}"),
        ("void main(){gl_FragColor=vec4(int[2]);}", "error: GLSL line 1 near \")\": expected an array constructor"),
        ("void main(){x}", "error: GLSL line 1 near \"}\": expected an assignment, increment or call statement"),
        ("in float v;out vec4 o;void main(){o=vec4(v);}", "in float v;out vec4 o;void main(){o=vec4(v);}"),
    ];
    let failed: Vec<String> = cases
        .iter()
        .filter_map(|(src, want)| {
            let got = parsed(&src.replace(r"\n", "\n"));
            (got != *want).then(|| format!("{src}\n   got  {got}\n   want {want}"))
        })
        .collect();
    assert!(failed.is_empty(), "\n{}", failed.join("\n"));
    // a line continuation
    assert_eq!(parsed("#define TWO 1. + \\\n 1.\nfloat x=TWO;"), "float x=1.+1.;");
}
