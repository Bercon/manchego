//! The project file's tests.

use super::overrides::{OPEN_MAPS, uncomment};
use super::sources::{dollar_names, unused_token};
use super::values::{eval, glsl_float, names_in, short_number};
use super::*;

#[test]
fn polish_auto_is_wide_from_100k_steps() {
    assert!(!Polish::Auto.wide(Steps::Count(99_999)));
    assert!(Polish::Auto.wide(Steps::Count(100_000)));
    assert!(Polish::Auto.wide(Steps::Inf));
    assert!(!Polish::Quick.wide(Steps::Count(1_000_000)));
    assert!(Polish::Wide.wide(Steps::Count(1_000)));
    assert_eq!(SearchConfig::default().polish, Polish::Auto);
}

#[test]
fn dollar_name_strings() {
    // a string of capitals is one name each, as the shaders declare them
    assert_eq!(dollar_names("u(`$A$B$x`[i]); s = '$q'; `$tmp_1$C`"), ["A", "B", "x", "tmp_1", "C"]);
    let renamed =
        crate::page::rename_uniforms("`$A$B$x`[i]", &[("$A".into(), "c".into()), ("$B".into(), "a".into()), ("$x".into(), "b".into())]);
    assert_eq!(renamed, "`cab`[i]");
}

#[test]
fn numbers() {
    for (v, want) in [
        (0.0, "0.0"),
        (-0.0, "-0.0"),
        (1.0, "1.0"),
        (0.5, "0.5"),
        (1e-5, "1e-05"),
        (1.5e16, "1.5e+16"),
        (0.00012, "0.00012"),
        (123.25, "123.25"),
        (-2e3, "-2000.0"),
    ] {
        assert_eq!(float_repr(v), want, "{v}");
    }
    for (t, want) in [("2.0", "2."), ("0.50", ".5"), ("0.0", "0."), ("1e3", "1e3"), ("7", "7")] {
        assert_eq!(short_number(t), want);
    }
    assert_eq!(glsl_float(-0.25), "(-.25)");
    assert_eq!(glsl_float(1e-7), "1e-07");
}

#[test]
fn expressions() {
    let c = vec![("W".to_string(), 1280.0)];
    for (e, want) in [("W/2", 640.0), ("(W - 80) * 2", 2400.0), ("-W+1", -1279.0), ("1.5e1", 15.0)] {
        assert_eq!(eval(e, &c).unwrap(), want, "{e}");
    }
    for bad in ["(1", "1 +", "H", "1 2", "*"] {
        assert!(eval(bad, &c).is_err(), "{bad}");
    }
    assert_eq!(names_in("W*2.5e3/(H_2-x1)"), vec!["W", "H_2", "x1"]);
}

/// A test's folder. The one that made it takes it away when dropped.
struct Folder {
    dir: PathBuf,
    made: bool,
}

impl std::ops::Deref for Folder {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.dir
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        if self.made {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}

/// The folder of that name with the files the cases name: a fresh one, or the one the test holds.
fn folder(name: &str) -> Folder {
    let dir = std::env::temp_dir().join(format!("manchego_project_{}_{name}", std::process::id()));
    let made = std::fs::create_dir(&dir).is_ok();
    std::fs::write(dir.join("defs.glsl"), "#define N 7\n#define BAD x y\n").unwrap();
    Folder { dir, made }
}

/// Loads the manchego.yaml text in the folder of that name.
fn load(name: &str, yaml: &str) -> std::result::Result<Project, String> {
    let dir = folder(name);
    std::fs::write(dir.join("manchego.yaml"), yaml).unwrap();
    Project::load(&dir.join("manchego.yaml"))
}

/// Loads the manchego.yaml text with the parameters.yaml text next to it.
fn load_with(name: &str, yaml: &str, parameters: &str) -> std::result::Result<Project, String> {
    let dir = folder(name);
    std::fs::write(dir.join("parameters.yaml"), parameters).unwrap();
    load(name, &format!("{yaml}parameters: parameters.yaml\n"))
}

const BASE: &str = "html: i.html\njs: {main: i.js}\nshaders:\n  scene: s.glsl\n";

/// parameters.yaml: the constants and tokens, its {file} paths relative to it. In
/// manchego.yaml they are unknown keys: it holds nothing that goes into the intro.
#[test]
fn parameters_file() {
    let dir = folder("parameters");
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("src/defs.glsl"), "#define N 3\n").unwrap();
    std::fs::write(dir.join("s.glsl"), "void main(){}").unwrap();
    std::fs::write(dir.join("i.js"), "").unwrap();
    std::fs::write(dir.join("src/parameters.yaml"), "constants: {W: 4, N: {file: defs.glsl}}\ntokens: {P_W: W*N, P_X: 1}\n").unwrap();
    let p = load("parameters", &format!("{BASE}parameters: src/parameters.yaml\n")).unwrap();
    // one set of tokens: GLSL floats for the shaders, JavaScript numbers for the script
    assert_eq!(p.shader_tokens, vec![("P_W".to_string(), "12.".to_string()), ("P_X".to_string(), "1.".to_string())]);
    assert_eq!(p.js_tokens, vec![("P_W".to_string(), "12".to_string()), ("P_X".to_string(), "1".to_string())]);
    let roles: Vec<String> =
        p.files().unwrap().into_iter().map(|(f, r)| format!("{}: {r}", f.file_name().unwrap().to_string_lossy())).collect();
    assert_eq!(
        roles,
        [
            "manchego.yaml: project file", "parameters.yaml: parameters", "i.html: page markup", "i.js: script", "s.glsl: scene shader",
            "defs.glsl: constants"
        ]
    );
    for key in ["constants", "tokens"] {
        let e = load("parameters", &format!("{BASE}{key}: {{P_W: 1}}\n")).unwrap_err();
        assert!(e.contains(&format!("unknown field `{key}`")), "{e}");
    }
    let e = load_with("parameters", BASE, "names: {a: b}\n").unwrap_err();
    assert!(e.contains("unknown field `names`"), "{e}");
}

/// constants' {file, define} reads a WGSL `const` as it reads a GLSL `#define`.
#[test]
fn constants_from_wgsl() {
    let dir = folder("wgsl_constants");
    std::fs::write(dir.join("defs.wgsl"), "const LEN: f32 = 349.5;\nconst ROWS = 48u;\n").unwrap();
    let yaml = "api: webgpu\nhtml: i.html\njs: {main: i.js}\nshaders:\n  scene: s.glsl\n";
    let parameters = "constants: {LEN: {file: defs.wgsl}, R: {file: defs.wgsl, define: ROWS}}\ntokens: {P_N: LEN * R}\n";
    let p = load_with("wgsl_constants", yaml, parameters).unwrap();
    assert_eq!(p.constants, vec![("LEN".to_string(), 349.5), ("R".to_string(), 48.0)]);
    assert_eq!(p.shader_tokens, vec![("P_N".to_string(), "16776".to_string())]);
}

/// The script's `entryPoint` strings count as `$name`s, where they name an entry point of the shaders.
#[test]
fn entry_points_of_the_script() {
    let dir = folder("wgsl_entries");
    std::fs::write(dir.join("s.wgsl"), "@compute @workgroup_size(1) fn /* */ go(){}\nfn f(){}@fragment fn fs(){}").unwrap();
    std::fs::write(dir.join("e.js"), "g({entryPoint:'go'},{entryPoint:\"f\"},`CODE_SCENE`,`$fs`)").unwrap();
    let p = load("wgsl_entries", "api: webgpu\nhtml: i.html\njs: {main: e.js}\nshaders:\n  scene: s.wgsl\n").unwrap();
    assert_eq!(p.script_names().unwrap(), ["go", "fs"]);
    // in each script part
    std::fs::write(dir.join("a.js"), "g({entryPoint:'fs'})").unwrap();
    let p = load("wgsl_entries", "api: webgpu\nhtml: i.html\njs: {start: a.js, main: e.js}\nshaders:\n  scene: s.wgsl\n").unwrap();
    assert_eq!(p.script_names().unwrap(), ["fs", "go"]);
}

#[test]
fn overrides_of_the_script() {
    let dir = folder("wgsl_overrides");
    std::fs::write(dir.join("c.wgsl"), "override K=1.;override M=1.;").unwrap();
    std::fs::write(dir.join("s.wgsl"), "@id(1) override L=2.;override N:f32;@compute @workgroup_size(1) fn go(){}").unwrap();
    std::fs::write(dir.join("e.js"), "g({constants:{K:2,L:3,N:4}},`$M`,`CODE_COMMON`,`CODE_SCENE`)").unwrap();
    let p = load("wgsl_overrides", "api: webgpu\nhtml: i.html\njs: {main: e.js}\nshaders:\n  common: c.wgsl\n  scene: s.wgsl\n").unwrap();
    assert_eq!(p.script_names().unwrap(), ["M", "K", "N"]);
}

#[test]
fn loads() {
    let p = load_with(
        "ok",
        "html: i.html\njs: {main: i.js}\n\
         shaders:\n  common: \"c.glsl\"\n  scene: s.glsl\n\
         opt: {webgl_aliases: {mode: unique, letters: 3, loop_var: $k}, skip_passes: [reuse], skip_moves: [commas]}\nsource: {names: {a: b}}\n",
        "constants:\n  W: 4\n  N: {file: defs.glsl}\n  H: W*N\n\
         tokens:\n  P_H: H\n  P_W: {expr: W/2, integer: true}\n  P_X: 1.5\n  P_T: {text: abc}\n",
    )
    .unwrap();
    assert_eq!(p.constants, vec![("W".to_string(), 4.0), ("N".to_string(), 7.0), ("H".to_string(), 28.0)]);
    let t = |v: &[(&str, &str)]| -> Vec<(String, String)> { v.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect() };
    assert_eq!(p.shader_tokens, t(&[("P_H", "28."), ("P_W", "2."), ("P_X", "1.5"), ("P_T", "abc")]));
    assert_eq!(p.js_tokens, t(&[("P_H", "28"), ("P_W", "2"), ("P_X", "1.5"), ("P_T", "abc")]));
    assert_eq!((p.aliases.mode, p.aliases.letters, p.aliases.loop_var.as_str()), (AliasMode::Unique, AliasLetters::Three, "$k"));
    assert_eq!((p.names.clone(), p.skip.clone()), (vec![("a".to_string(), "b".to_string())], vec!["reuse".to_string()]));
    let file = |k: usize| p.parts[k].file.as_ref().unwrap().file_name().unwrap().to_string_lossy().into_owned();
    assert_eq!((file(0), file(1), p.parts.len()), ("c.glsl".to_string(), "s.glsl".to_string(), 2));
    // (lines added to BASE, the error's start)
    let cases = [
        ("bogus: 1", "unknown field `bogus`"),
        ("glsl_tokens: {}", "unknown field `glsl_tokens`"),
        ("html: j.html", "duplicate mapping key: html at line"),
        ("api: webgl3", "api 'webgl3'"),
        ("constants: {N: {file: defs.glsl, define: BAD}}", "neither #define BAD nor const BAD found"),
        ("constants: {N: {file: defs.glsl, def: N}}", "constants.N: unknown key def"),
        ("constants: {N: [1]}", "constants.N: a number"),
        ("constants: {N: 1}", "constants.N: no token or constant uses it"),
        ("constants: {N: M+1}", "constants.N: unknown constant 'M'"),
        ("constants: {N: 1, N: 2}", "duplicate mapping key: N at line 1"),
        ("tokens: {P: {integer: true}}", "tokens.P: an expression"),
        ("tokens: {P: {expr: '1', text: a}}", "tokens.P: an expression"),
        ("tokens: {P: {expr: '1', integer: 1}}", "tokens.P.integer: true or false"),
        ("tokens: {P: {expr: '1/2', integer: true}}", "tokens.P: '1/2' = 0.5 is not a whole number"),
        ("tokens: {P: [1]}", "tokens.P: an expression"),
        ("tokens: {P: {colour: 1}}", "tokens.P: unknown key colour"),
        ("source: {substituted_letters: '1'}", "source.substituted_letters '1': letters"),
        ("api: webgpu\nopt: {webgl_aliases: {mode: off}}", "opt.webgl_aliases: not for api: webgpu"),
        ("opt: {skip_passes: reuse}", "invalid type: string \"reuse\", expected a sequence"),
        ("opt: {skip_passes: [reuse, reuse]}", "opt.skip_passes: 'reuse' twice"),
        ("opt: {skip_passes: [nope]}", "opt.skip_passes: 'nope' is none of"),
        ("opt: {skip_moves: [nope]}", "opt.skip_moves: 'nope' is none of"),
        ("source: {names: []}", "invalid type: sequence, expected a mapping"),
        ("source: {names: {a: 'b c'}}", "source.names: 'a': 'b c'"),
        ("opt: {webgl_aliases: chrome}", "invalid type: string \"chrome\""),
        ("opt: {webgl_aliases: {bad: 1}}", "unknown field `bad`"),
        ("opt: {webgl_aliases: {mode: nope}}", "WebGL aliases 'nope'"),
        ("opt: {webgl_aliases: {letters: true}}", "webgl_aliases.letters: 2, 3 or auto"),
        ("opt: {webgl_aliases: {letters: '3'}}", "webgl_aliases.letters: 2, 3 or auto"),
        ("opt: {webgl_aliases: {letters: 4}}", "WebGL alias letters '4'"),
        ("opt: {webgl_aliases: {loop_var: 1x}}", "webgl_aliases.loop_var: '1x'"),
        ("source: {webgl_context: a.b}", "source.webgl_context: 'a.b'"),
        ("opt: {js: {minify: yes}}", "invalid type: string \"yes\", expected a boolean"),
        ("opt: {short_name_release: 0.1}", "opt.short_name_release: 0.1 without keep_short_names"),
        ("output: {name: a/b}", "output.name 'a/b'"),
        ("output: {folder: x}", "unknown field `folder`"),
        ("output: {bootstrap: zip}", "output.bootstrap 'zip'"),
        ("output: {server: ftp}", "output.server 'ftp'"),
        ("output: {server: zip, bootstrap: none}", "output.bootstrap 'none' writes"),
        ("search: {steps: 10x}", "'10x': a step count"),
        ("search: {steps: 1.5}", "'1.5': a whole number of steps"),
        ("search: {queue: 0}", "search: queue, walks and threads are at least 1"),
        ("experimental: {strains: 3}", "experimental.strains: only with experimental.restart"),
        ("experimental: {strain_share: 2}", "experimental.strain_share 2"),
        ("js: {}", "js: no script part"),
        ("js: {main: i.js, music: ''}", "js.music: no file"),
        ("js: {Main: i.js}", "js.Main: part names"),
        ("budget: 0", "budget: more than 0"),
        ("shaders:\n  Scene: s.glsl", "shaders.Scene: part names"),
        ("shaders:\n  scene: ''", "shaders.scene: no file"),
        ("shaders:\n  scene: {files: [s.glsl]}", "invalid type: map, expected a string"),
        ("shaders:\n  common: c.glsl", "shaders: no program"),
        ("shaders:\n  common: ''\n  scene: s.glsl", "shaders.common: no file"),
    ];
    for (k, (change, want)) in cases.iter().enumerate() {
        // a replaced key: BASE without it
        let key = &change[..change.find(':').unwrap() + 1];
        let base: String = if key == "js:" {
            BASE.lines().filter(|l| !l.starts_with("js:")).map(|l| format!("{l}\n")).collect()
        } else if key == "shaders:" {
            BASE.lines().take(2).map(|l| format!("{l}\n")).collect()
        } else {
            BASE.into()
        };
        // the constants and tokens: in parameters.yaml
        let res = match ["constants:", "tokens:", "shader_tokens:", "js_tokens:"].contains(&key) {
            true => load_with(&format!("bad{k}"), &base, &format!("{change}\n")),
            false => load(&format!("bad{k}"), &format!("{base}{change}\n")),
        };
        let err = res.err().unwrap_or_else(|| format!("no error: {change}"));
        assert!(err.contains(want), "{change}: {err}");
    }
}

/// One set of tokens: each must be in the script or a shader part, not necessarily both.
#[test]
fn tokens_in_any_source() {
    let dir = folder("any_source");
    std::fs::write(dir.join("i.html"), "<html><script>CODE_MAIN</script>").unwrap();
    std::fs::write(dir.join("i.js"), "w=P_JS;`CODE_SCENE`").unwrap();
    std::fs::write(dir.join("s.glsl"), "void main(){gl_FragColor=vec4(P_SH);}").unwrap();
    let p = load_with("any_source", BASE, "tokens: {P_JS: 1, P_SH: 2}\n").unwrap();
    p.page_sources().unwrap();
    assert!(p.sources().unwrap().last().unwrap().1.contains("vec4(2.)"));
    let p = load_with("any_source", BASE, "tokens: {P_JS: 1, P_SH: 2, P_NONE: 3}\n").unwrap();
    assert_eq!(p.page_sources().err().unwrap(), "tokens.P_NONE: not in the sources");
}

/// Several script parts: each in an element of its own, in the page's order, whole by itself.
#[test]
fn script_parts() {
    let dir = folder("script_parts");
    std::fs::write(dir.join("s.glsl"), "void main(){}").unwrap();
    let yaml = "html: i.html\njs: {one: a.js, two: b.js}\nshaders:\n  scene: s.glsl\n";
    let sources = |html: &str, one: &str, two: &str| {
        for (file, text) in [("i.html", html), ("a.js", one), ("b.js", two)] {
            std::fs::write(dir.join(file), text).unwrap();
        }
        load("script_parts", yaml).unwrap().page_sources().map(|s| s.js)
    };
    let html = "<html><script>CODE_ONE</script><p><script> CODE_TWO\n</script>";
    let js = sources(html, "a=1", "(b=>b)()").unwrap();
    assert_eq!(js.split(crate::page::PART).map(str::trim).collect::<Vec<_>>(), ["a=1\n;", "(b=>b)()"]);
    // the last element may end with the page
    sources("<html><script>CODE_ONE</script><script>CODE_TWO", "", "").unwrap();
    for (html, one, two, want) in [
        ("<html><script>CODE_ONE</script>", "", "", "js: no <script>CODE_TWO</script>"),
        ("<html><script>CODE_ONE;CODE_TWO</script>", "", "", "js: no <script>CODE_ONE</script>"),
        ("<html><script>CODE_ONE</script><script type=module>CODE_TWO</script>", "", "", "js: no <script>CODE_TWO</script>"),
        ("<html><script>CODE_ONE</script><script>CODE_TWO</script><script>CODE_ONE</script>", "", "", "CODE_ONE</script> twice"),
        ("<html><script>CODE_TWO</script><script>CODE_ONE</script>", "", "", "js: CODE_TWO comes earlier"),
        (html, "f(", "1)", "CODE_ONE: JS minify: the script doesn't parse"),
        (html, "function f(){}", "f();function f(){}", "js: function f is declared in CODE_ONE and in CODE_TWO"),
        (html, "/*@DROP*/a", "b/*@END_DROP*/", "goes from one script part into another"),
        (html, "/*@REORDER*/a;/*@AND*/", "b;/*@END_REORDER*/", "group never closed"),
    ] {
        let err = sources(html, one, two).err().unwrap_or_else(|| format!("no error: {html} {one} {two}"));
        assert!(err.contains(want), "{want}: {err}");
    }
}

/// Tokens the sources don't have.
#[test]
fn unused_tokens() {
    let tokens = |names: &[&str]| -> Vec<(String, String)> {
        let mut t: Vec<(String, String)> = names.iter().map(|n| (n.to_string(), "1".to_string())).collect();
        t.sort_by_key(|t| std::cmp::Reverse(t.0.len()));
        t
    };
    assert!(unused_token("t", &tokens(&["P_A", "P_AB"]), &mut ["P_AB+P_A".into()]).is_ok());
    // P_A only inside P_AB
    assert_eq!(unused_token("t", &tokens(&["P_A", "P_AB"]), &mut ["P_AB".into()]).unwrap_err(), "t.P_A: not in the sources");
    assert!(unused_token("t", &tokens(&["P_A"]), &mut ["x".into(), "P_A".into()]).is_ok());
}

/// The templates' format: the description (`# ` lines), the key, an empty line. A key's line
/// follows its description, or its mapping's line (an indented key: `shaders:` and its
/// parts); a description follows an empty line, or the line opening its mapping.
fn check_format(file: &str, text: &str) {
    let lines: Vec<&str> = text.lines().collect();
    let comment = |l: &str| l.trim_start().starts_with("# ");
    for k in 1..lines.len() {
        let (above, l) = (lines[k - 1], lines[k]);
        let at = format!("{file}:{}: '{l}'", k + 1);
        if comment(l) {
            assert!(above.trim().is_empty() || comment(above) || above.ends_with(':'), "{at}: no empty line above the description");
        } else if !l.trim().is_empty() {
            assert!(comment(above) || (l.starts_with(' ') && !above.trim().is_empty()), "{at}: no description above the key");
        }
    }
}

/// manchego.template.yaml: it loads, every value in it is the default, and it has every key.
/// Its keys commented out, uncommented, are examples of the other forms: they load too.
#[test]
fn template() {
    let text = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("manchego.template.yaml")).unwrap();
    check_format("manchego.template.yaml", &text);
    let dir = folder("template");
    std::fs::write(dir.join("manchego.yaml"), &text).unwrap();
    Project::load(&dir.join("manchego.yaml")).unwrap();
    let cfg: Config = from_yaml(&text).unwrap();
    // the defaults: the required keys only
    let raw: Value = from_yaml(&text).unwrap();
    let mut required = serde_json::Map::new();
    for k in ["html", "js", "shaders"] {
        required.insert(k.into(), raw[k].clone());
    }
    let defaults: Config = serde_json::from_value(Value::Object(required)).unwrap();
    assert_eq!(cfg, defaults, "a value in manchego.template.yaml is not the default");

    let examples = uncomment(&text);
    assert_ne!(examples, text);
    std::fs::write(dir.join("examples.yaml"), &examples).unwrap();
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("src/parameters.yaml"), "").unwrap();
    Project::load(&dir.join("examples.yaml")).unwrap();
    // every key: in the template or its examples
    let ex: Value = from_yaml(&examples).unwrap();
    let has = |path: &[&str], key: &str| {
        [&raw, &ex].iter().any(|doc| path.iter().try_fold(*doc, |d, p| d.get(*p)).is_some_and(|m| m.get(key).is_some()))
    };
    // every key of the defaults, at every depth (but in the maps the project names the keys of)
    fn walk(v: &Value, path: &mut Vec<String>, has: &dyn Fn(&[&str], &str) -> bool) {
        let Some(m) = v.as_object() else { return };
        if OPEN_MAPS.contains(&path.join(".").as_str()) {
            return;
        }
        for (k, sub) in m {
            let k = k.as_str();
            let at: Vec<&str> = path.iter().map(String::as_str).collect();
            assert!(has(&at, k), "manchego.template.yaml has no {}", [&at[..], &[k]].concat().join("."));
            path.push(k.to_string());
            walk(sub, path, has);
            path.pop();
        }
    }
    walk(&serde_json::to_value(&defaults).unwrap(), &mut Vec::new(), &has);
}

/// `/*@INCLUDE "file"*/`: the file's text in its place (its own includes too, the path
/// relative to the including file, `/*@DROP*/` blocks dropped first), and the included
/// files listed with the part's role. A cycle and a malformed include are errors.
#[test]
fn includes() {
    let dir = folder("includes");
    std::fs::create_dir_all(dir.join("lib")).unwrap();
    std::fs::write(dir.join("s.glsl"), "uniform float T;\n/*@INCLUDE \"lib/a.glsl\"*/\nvoid main(){}\n").unwrap();
    std::fs::write(dir.join("i.js"), "").unwrap();
    std::fs::write(
        dir.join("lib/a.glsl"),
        "float a(){return b();}\n/*@DROP*/\n/*@INCLUDE \"gone.glsl\"*/\n/*@END_DROP*/\n/*@INCLUDE \"b.glsl\"*/",
    )
    .unwrap();
    std::fs::write(dir.join("lib/b.glsl"), "float b(){return T;}").unwrap();
    let p = load("includes", BASE).unwrap();
    assert_eq!(p.sources().unwrap()[1].1, "uniform float T;\nfloat a(){return b();}\nfloat b(){return T;}\nvoid main(){}\n");
    let roles: Vec<String> =
        p.files().unwrap().into_iter().map(|(f, r)| format!("{}: {r}", f.file_name().unwrap().to_string_lossy())).collect();
    assert_eq!(roles[1..], ["i.html: page markup", "i.js: script", "s.glsl: scene shader", "a.glsl: scene shader", "b.glsl: scene shader"]);
    std::fs::write(dir.join("lib/b.glsl"), "/*@INCLUDE \"a.glsl\"*/").unwrap();
    assert!(p.sources().unwrap_err().contains("includes itself"));
    std::fs::write(dir.join("lib/b.glsl"), "/*@INCLUDE b.glsl*/").unwrap();
    assert!(p.sources().unwrap_err().contains("write an include as /*@INCLUDE \"file\"*/"));
}

/// The command line's overrides: typed by the template, lists from comma-separated items,
/// the project's own keys under js, shaders and source.names, and clear errors.
#[test]
fn overrides() {
    let dir = folder("overrides");
    std::fs::write(dir.join("manchego.yaml"), format!("{BASE}opt: {{skip_passes: [dce]}}\n")).unwrap();
    let o = |list: &[(&str, &str)]| -> Vec<(String, String)> { list.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect() };
    let load = |list: &[(&str, &str)]| Project::load_with(&dir.join("manchego.yaml"), &o(list));
    let p = load(&[
        ("opt.js.minify", "true"),
        ("opt.skip_passes", "rename,reuse"),
        ("output.name", "4k"),
        ("search.steps", "1.5m"),
        ("search.walks", "3"),
        ("source.names.foo", "x"),
        ("shaders.extra", "e.glsl"),
    ])
    .unwrap();
    assert!(p.js_minify);
    assert_eq!(p.skip, ["rename", "reuse"]);
    assert_eq!(p.name, "4k");
    assert_eq!((p.search.steps, p.search.walks), (Steps::Count(1_500_000), Some(3)));
    assert_eq!(p.names, [("foo".to_string(), "x".to_string())]);
    assert_eq!(p.parts.last().unwrap().name, "extra");
    assert!(load(&[("opt.skip_passes", "")]).unwrap().skip.is_empty());
    assert_eq!(load(&[("search.steps", "inf")]).unwrap().search.steps, Steps::Inf);
    for (list, want) in [
        (&[("opt.nope", "1")][..], "--opt.nope: no setting 'nope' under opt (there: js, html,"),
        (&[("nope", "1")], "--nope: no setting 'nope' (there: api,"),
        (&[("opt.js", "1")], "--opt.js: a section; give one of its settings (--opt.js.minify,"),
        (&[("budget.x", "1")], "--budget.x: 'budget' has no settings under it"),
        (&[("source.names.a.b", "1")], "--source.names.a.b: 'source.names.a' has no settings under it"),
        (&[("budget", "1"), ("budget", "2")], "--budget: given twice"),
        (&[("opt.js.minify", "maybe")], "invalid type: string \"maybe\", expected a boolean"),
    ] {
        let e = load(list).unwrap_err();
        assert!(e.contains(want), "{list:?}: {e}");
    }
}

#[test]
fn steps() {
    for (text, want) in [
        ("20000", Steps::Count(20000)),
        ("20k", Steps::Count(20000)),
        ("1.5M", Steps::Count(1_500_000)),
        ("0", Steps::Count(0)),
        ("inf", Steps::Inf),
        ("10_000", Steps::Count(10000)),
    ] {
        assert_eq!(Steps::parse(text).unwrap(), want, "{text}");
    }
    for bad in ["", "k", "-1", "1.5", "2x"] {
        assert!(Steps::parse(bad).is_err(), "{bad}");
    }
    assert_eq!(Steps::Count(200_000).to_string(), "200k");
    assert_eq!(Steps::Count(2_000_000).to_string(), "2m");
    assert_eq!(Steps::Count(1500).to_string(), "1500");
}

#[test]
fn queue_auto() {
    let n = Steps::Count;
    // short fresh builds: queue 8, more steps a walk; longer, endless or resumed: queue 4
    assert_eq!(Queue::Auto.resolve(n(20_000), true), (8, n(52_000), Some(20_000)));
    assert_eq!(Queue::Auto.resolve(n(50_000), true), (8, n(107_500), Some(50_000)));
    assert_eq!(Queue::Auto.resolve(n(2_000), true), (8, n(18_700), Some(2_000)));
    assert_eq!(Queue::Auto.resolve(n(1), true), (8, n(10), Some(1)));
    assert_eq!(Queue::Auto.resolve(n(50_001), true), (4, n(50_001), None));
    assert_eq!(Queue::Auto.resolve(Steps::Inf, true), (4, Steps::Inf, None));
    assert_eq!(Queue::Auto.resolve(n(20_000), false), (4, n(20_000), None));
    assert_eq!(Queue::Auto.resolve(n(0), true), (4, n(0), None));
    // set: as given
    assert_eq!(Queue::Count(8).resolve(n(20_000), true), (8, n(20_000), None));
    assert_eq!(Queue::Count(4).resolve(n(20_000), true), (4, n(20_000), None));
    for (text, want) in [("auto", Queue::Auto), ("Auto", Queue::Auto), ("8", Queue::Count(8)), ("'4'", Queue::Count(4))] {
        assert_eq!(from_yaml::<Queue>(text).unwrap(), want, "{text}");
    }
    for bad in ["-1", "1.5", "fast"] {
        assert!(from_yaml::<Queue>(bad).is_err(), "{bad}");
    }
    assert_eq!(serde_json::to_value(Queue::Auto).unwrap(), "auto");
}

/// parameters.template.yaml: it loads (all commented out: no values), and uncommented, with
/// every section, it loads too.
#[test]
fn parameters_template() {
    let text = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("parameters.template.yaml")).unwrap();
    check_format("parameters.template.yaml", &text);
    // the format check catches a key without its description and a description without its
    // empty line
    for bad in ["# A.\na: 1\nb: 2\n", "# A.\na: 1\n# B.\nb: 2\n", "# A.\na: 1\n\n#b: 2\n"] {
        assert!(std::panic::catch_unwind(|| check_format("bad", bad)).is_err(), "{bad}");
    }
    check_format("ok", "# A.\na: 1\n\n# B.\nb:\n  # C.\n  c: 1\n\n  # D.\n  #d: 2\n\n# E.\n#e:\n  #f: 3\n");
    let p = load_with("parameters_template", BASE, &text).unwrap();
    assert!(p.constants.is_empty() && p.shader_tokens.is_empty() && p.js_tokens.is_empty());
    let examples = uncomment(&text);
    let dir = folder("parameters_template");
    std::fs::write(dir.join("intro.glsl"), "#define INTRO_LEN 60.\n").unwrap();
    let p = load_with("parameters_template", BASE, &examples).unwrap();
    assert_eq!((p.constants.len(), p.shader_tokens.len(), p.js_tokens.len()), (3, 4, 4));
}
