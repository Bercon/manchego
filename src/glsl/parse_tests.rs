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
        ("@compute @workgroup_size(1) fn c(){}|", "error: common: WGSL entry point 'c': entry points go in the other parts"),
        (
            "|@compute @workgroup_size(1) fn c(){}@compute @workgroup_size(1) fn d(){}",
            "@compute@workgroup_size(1)fn main(){}@compute@workgroup_size(1)fn main__2_scene(){}",
        ),
        ("|@compute @workgroup_size(1) fn c(){}@compute @workgroup_size(1) fn c(){}", "error: 'c' is declared twice in scene"),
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

#[test]
fn array_sizes() {
    table(&[
        ("const int N=4;float a[N];void main(){a[0]=1.;}", "const int N=4;float a[4];void main(){a[0]=1.;}"),
        (
            "const int N=4,M=N*2-1;void main(){const int K=M/2;vec3 a[(K+1)<<1|1];a[0]=vec3(1);}",
            "const int N=4,M=N*2-1;void main(){const int K=M/2;vec3 a[9];a[0]=vec3(1);}",
        ),
        ("const uint N=3u;float a[N];float b[0x10];float c[uint(2)*N];", "const uint N=3u;float a[3];float b[16];float c[6];"),
        (
            "const int N=4;void main(){{const int N=2;float a[N];a[0]=1.;}float a[N];a[0]=1.;}",
            "const int N=4;void main(){{const int N=2;float a[2];a[0]=1.;}float a[4];a[0]=1.;}",
        ),
        (
            "const int N=4;void main(){int N=2;float a[N];}",
            "error: GLSL line 1 near \"]\": an array's size must be a positive constant made of integer literals and const ints",
        ),
        (
            "const int N=4;void f(int N){float a[N];}",
            "error: GLSL line 1 near \"]\": an array's size must be a positive constant made of integer literals and const ints",
        ),
        (
            "const int N=4;void main(){for(int N=0;N<2;N++){float a[N];}}",
            "error: GLSL line 1 near \"]\": an array's size must be a positive constant made of integer literals and const ints",
        ),
        (
            "const float N=4.;float a[N];",
            "error: GLSL line 1 near \"]\": an array's size must be a positive constant made of integer literals and const ints",
        ),
        (
            "float a[N];",
            "error: GLSL line 1 near \"]\": an array's size must be a positive constant made of integer literals and const ints",
        ),
        (
            "const int N=0;float a[N];",
            "error: GLSL line 1 near \"]\": an array's size must be a positive constant made of integer literals and const ints",
        ),
        (
            "const int N=2147483647;float a[N+1];",
            "error: GLSL line 1 near \"]\": an array's size must be a positive constant made of integer literals and const ints",
        ),
        (
            "const int N=-7;float a[N/-2];",
            "error: GLSL line 1 near \"]\": an array's size must be a positive constant made of integer literals and const ints",
        ),
        (
            "const int N=4/0;float a[N];",
            "error: GLSL line 1 near \"]\": an array's size must be a positive constant made of integer literals and const ints",
        ),
        (
            "float a[gl_MaxDrawBuffers];",
            "error: GLSL line 1 near \"]\": an array's size must be a positive constant made of integer literals and const ints",
        ),
        (
            "float a[2.];",
            "error: GLSL line 1 near \"]\": an array's size must be a positive constant made of integer literals and const ints",
        ),
        (
            "const int N=(4/*| 5 */);float a[N];",
            "error: GLSL line 1 near \"]\": an array's size must be a positive constant made of integer literals and const ints",
        ),
        ("float a[4][2];", "error: GLSL line 1 near \"[\": arrays of arrays are not GLSL ES 3.00"),
        (
            "const int N=2;float b[N]=float[N](1.,2.);float[N] f(float x[N]){return x;}",
            "const int N=2;float b[2]=float[2](1.,2.);float[2]f(float[2]x){return x;}",
        ),
        ("const int N=2;struct S{float a[N];};uniform vec2 X[N*4];", "const int N=2;struct S{float[2]a;};uniform vec2 X[8];"),
        (
            "int n=2;float a[n];",
            "error: GLSL line 1 near \"]\": an array's size must be a positive constant made of integer literals and const ints",
        ),
    ]);
}

#[test]
fn arrays_of_structs() {
    table(&[
        (
            "struct S{float x;};uniform S a[2],b;void main(){gl_FragColor=vec4(a[1].x+b.x);}",
            "struct S{float x;};uniform S a[2];uniform S b;void main(){gl_FragColor=vec4(a[1].x+b.x);}",
        ),
        (
            "struct S{float x;};S[2] f(S a[2]){S b[2]=S[2](a[0],a[1]);b[1].x=2.;return b;}void main(){f(S[](S(1.),S(2.)));}",
            "struct S{float x;};S[2]f(S[2]a){S b[2]=S[2](a[0],a[1]);b[1].x=2.;return b;}void main(){f(S[](S(1.),S(2.)));}",
        ),
        (
            "struct S{float x;};struct T{S s[3];};T t;void main(){t.s[1].x=1.;}",
            "struct S{float x;};struct T{S[3]s;};T t;void main(){t.s[1].x=1.;}",
        ),
        ("struct S{float x;}s[2],t;void main(){s[0]=t;}", "struct S{float x;};S s[2];S t;void main(){s[0]=t;}"),
    ]);
}

#[test]
fn structs_in_functions() {
    table(&[
        (
            "void main(){struct S{float x;};S s=S(1.);gl_FragColor=vec4(s.x);}",
            "struct S{float x;};void main(){S s=S(1.);gl_FragColor=vec4(s.x);}",
        ),
        (
            "void main(){struct S{float x;}s[2];s[0]=S(1.);gl_FragColor=vec4(s[0].x);}",
            "struct S{float x;};void main(){S s[2];s[0]=S(1.);gl_FragColor=vec4(s[0].x);}",
        ),
        (
            "void f(){struct S{float x;}s=S(1.);}void main(){struct S{vec2 y;struct Q{float z;};};}",
            "error: GLSL line 1 near \"struct\": expected a type",
        ),
        (
            "void f(){struct S{float x;}s=S(1.);}void main(){struct S{vec2 y;}s=S(vec2(1));gl_FragColor=vec4(s.y,0,1);}",
            "struct S{float x;};void f(){S s=S(1.);}struct S2{vec2 y;};void main(){S2 s=S2(vec2(1));gl_FragColor=vec4(s.y,0,1);}",
        ),
        (
            "struct S{float x;};void main(){S a=S(1.);{struct S{vec2 y;};S b=S(vec2(1));S c[2];}S d=S(2.);}",
            "struct S{float x;};struct S2{vec2 y;};void main(){S a=S(1.);{S2 b=S2(vec2(1));S2 c[2];}S d=S(2.);}",
        ),
        (
            "void main(){struct S{float x;};struct T{S s;};T t=T(S(1.));float S=t.s.x;gl_FragColor=vec4(S);}",
            "struct S2{float x;};struct T{S2 s;};void main(){T t=T(S2(1.));float S=t.s.x;gl_FragColor=vec4(S);}",
        ),
        ("void main(){struct S{float x;};struct S{float y;};}", "error: GLSL line 1 near \";\": 'S' declared twice in one scope"),
        (
            "void main(){const int N=2;struct S{float x[N];};S s;s.x[1]=1.;gl_FragColor=vec4(s.x[1]);}",
            "struct S{float[2]x;};void main(){const int N=2;S s;s.x[1]=1.;gl_FragColor=vec4(s.x[1]);}",
        ),
        (
            "void main(){for(int i=0;i<2;i++){struct S{float a;};S s=S(1.);gl_FragColor=vec4(s.a);}}",
            "struct S{float a;};void main(){for(int i=0;i<2;i++){S s=S(1.);gl_FragColor=vec4(s.a);}}",
        ),
        ("void main(){struct S{float x;}S;}", "struct S2{float x;};void main(){S2 S;}"),
    ]);
}

#[test]
fn uniform_blocks() {
    table(&[
        ("uniform B{vec4 a;};out vec4 o;void main(){o=a;}", "uniform B{vec4 a;};out vec4 o;void main(){o=a;}"),
        (
            "layout ( std140 , row_major ) uniform B { mat4 m , n ; vec4 a[2]; layout(column_major) mat4 k; layout(row_major) uniform mat4 l;} b[2];out vec4 o;void main(){o=b[1].a[1]*b[0].m*b[0].k;}",
            "layout(std140,row_major)uniform B{mat4 m,n;vec4[2]a;layout(column_major)mat4 k;layout(row_major)mat4 l;}b[2];out vec4 o;void main(){o=b[1].a[1]*b[0].m*b[0].k;}",
        ),
        (
            "uniform B{highp vec4 a;layout(row_major)mat4 m;};out vec4 o;void main(){o=a*m;}",
            "uniform B{highp vec4 a;layout(row_major)mat4 m;};out vec4 o;void main(){o=a*m;}",
        ),
        (
            "struct S{float x;};const int N=2;layout(std140)uniform B{S s[N];}b[N];void main(){}",
            "struct S{float x;};const int N=2;layout(std140)uniform B{S[2]s;}b[2];void main(){}",
        ),
        (
            "layout(shared)uniform B{vec4 a;};",
            "error: GLSL line 1 near \"shared\": the layouts supported here are std140, row_major, column_major",
        ),
        (
            "layout(std140)uniform;",
            "error: GLSL line 1 near \";\": a default layout is not supported: write it in front of each uniform block",
        ),
        (
            "layout(std140,binding=1)uniform B{vec4 a;};",
            "error: GLSL line 1 near \"binding\": the layouts supported here are std140, row_major, column_major",
        ),
        ("uniform B{};", "error: GLSL line 1 near \";\": a uniform block needs a member"),
        ("uniform B{vec4 a;}b[];", "error: GLSL line 1 near \";\": this array needs a size"),
        ("uniform B{vec4 a[];};", "error: GLSL line 1 near \";\": a member array needs a size"),
        ("uniform B{float a;};uniform B{float b;};", "uniform B{float a;};uniform B{float b;};"),
        ("layout(std140)uniform float a;", "error: GLSL line 1 near \")\": only layout(location = N) is supported"),
    ]);
}

fn table(cases: &[(&str, &str)]) {
    let failed: Vec<String> = cases
        .iter()
        .map(|(src, want)| (src, want, parsed(src)))
        .filter(|(_, want, got)| got != *want)
        .map(|(src, want, got)| format!("{src}\n   got  {got}\n   want {want}"))
        .collect();
    assert!(failed.is_empty(), "\n{}", failed.join("\n"));
}

/// What a part takes of common: the constants of its array sizes and its structs.
#[test]
fn sizes_and_structs_across_parts() {
    let cases = [
        (
            "const int N=2;|float a[N];void main(){}|const int M=N+1;float b[M];void main(){}",
            "const int N=2;float a[2];void main(){}const int M=N+1;float b[3];void main_post(){}",
        ),
        (
            "|const int N=2;void main(){}|float b[N];void main(){}",
            "error: GLSL line 1 near \"]\": an array's size must be a positive constant made of integer literals and const ints",
        ),
        (
            "struct S{float x;};|S a[2];S b;S f(S s){return s;}void main(){a[1]=f(S(1.));}",
            "struct S{float x;};S a[2];S b;S f(S s){return s;}void main(){a[1]=f(S(1.));}",
        ),
        (
            "|struct S{float x;};void main(){}|void main(){S s;}",
            "error: 'S' is declared in scene but used in post: a part sees only common's declarations and its own",
        ),
        ("|void main(){S s;}", "error: GLSL: 'S' is not declared (before its use)"),
        // a name of its own in the whole program
        (
            "|void main(){struct S{float x;}s;}|void main(){struct S{vec2 y;}s;}",
            "struct S{float x;};void main(){S s;}struct S2{vec2 y;};void main_post(){S2 s;}",
        ),
        (
            "|uniform B{vec4 a;};float B;void main(){}",
            "error: 'B' is declared twice in scene (one declaration per name: no overloads or prototypes)",
        ),
        (
            "|uniform B{vec4 a;};float a;void main(){}",
            "error: 'a' is declared twice in scene (one declaration per name: no overloads or prototypes)",
        ),
        ("|uniform B{vec4 a;}b;float a;void main(){a=b.a.x;}", "uniform B{vec4 a;}b;float a;void main(){a=b.a.x;}"),
        (
            "|uniform B{vec4 a;}b;float b;void main(){}",
            "error: 'b' is declared twice in scene (one declaration per name: no overloads or prototypes)",
        ),
        (
            "uniform B{vec4 a;};|uniform B{vec4 b;};void main(){}",
            "error: 'B' is declared in both common and scene: the shaders are minimized as one program, so give it one name per part or move it to common.glsl",
        ),
        ("|uniform B{S a;};void main(){}", "error: GLSL: 'S' is not declared (before its use)"),
        // the names an alternative declares
        (
            "|void main(){/*@ALTERNATIVE*/const int N=2;/*@OR*/const int N=3;/*@END_ALTERNATIVE*/float a[N];}",
            "error: GLSL line 4 near \"]\": an array's size must be a positive constant made of integer literals and const ints",
        ),
        (
            "|void main(){/*@ALTERNATIVE*/struct S{float a;}s;/*@OR*/float s;/*@END_ALTERNATIVE*/}",
            "error: GLSL line 2 near \"__alt__\": a struct can't be declared in a statement alternative",
        ),
        (
            "|void main(){const int N=2;struct S{float a;}s;/*@ALTERNATIVE*/s.a=1.;/*@OR*/s.a=2.;/*@END_ALTERNATIVE*/float a[N];}",
            "struct S{float a;};void main(){const int N=2;S s;s.a=1.;float a[2];}",
        ),
    ];
    for (src, want) in cases {
        assert_eq!(program(Lang::Glsl, src), want, "{src}");
    }
}
