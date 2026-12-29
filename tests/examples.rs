//! The examples built end to end. Each `--no-search` build (and one short search) must give the
//! page in tests/snapshots/ byte for byte, and its .cmd size. After a change that is meant to
//! change the output, `MANCHEGO_BLESS=1 cargo test --release --test examples` rewrites them.

use manchego::build::{Options, build};
use manchego::project::{Project, SearchCost};
use manchego::search::optimizer::Options as SearchOptions;
use std::path::PathBuf;

/// The program's allocator (main.rs): with the system's, builds at once wait for each other's memory.
#[cfg(feature = "mimalloc")]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// Builds the example and compares it with its snapshot (`<snapshot>.html`: a line with the
/// .cmd size, then the page).
fn check(example: &str, snapshot: &str, o: &Options) {
    check_with(example, snapshot, o, &[]);
}

/// check, with the command line's overrides of the project file (`output.bootstrap`, ...).
fn check_with(example: &str, snapshot: &str, o: &Options, overrides: &[(&str, &str)]) {
    let overrides: Vec<(String, String)> = overrides.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    let project = Project::load_with(&root().join("examples").join(example).join("manchego.yaml"), &overrides).unwrap();
    let out = build(&project, o).unwrap_or_else(|e| panic!("{example}: {e}"));
    assert!(out.ref_debug_page.contains("<script>") && out.debug_page.len() >= out.page.len() - 1);
    assert!(!out.templated.is_empty());
    // report.html's links to the source files: most of the page's code has one (93% to 100% when
    // this was written)
    let (bytes, mapped) = out.coverage.iter().fold((0, 0), |a, c| (a.0 + c.1, a.1 + c.2));
    let regions: Vec<String> = out.coverage.iter().map(|c| format!("{} {:.0}%", c.0, 100.0 * c.2 as f64 / c.1 as f64)).collect();
    assert!(mapped as f64 >= 0.9 * bytes as f64, "{example}: {mapped} of {bytes} code bytes link to a source file: {regions:?}");
    check_lines(example, &out);
    let mut got = format!("cmd {}\n", out.entry.len()).into_bytes();
    got.extend_from_slice(&out.page);
    let path = root().join("tests/snapshots").join(format!("{snapshot}.html"));
    if std::env::var_os("MANCHEGO_BLESS").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &got).unwrap();
        return;
    }
    let want = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e} (MANCHEGO_BLESS=1 writes it)", path.display()));
    if got != want {
        let i = got.iter().zip(&want).take_while(|(a, b)| a == b).count();
        let show = |v: &[u8]| String::from_utf8_lossy(&v[i.saturating_sub(60)..(i + 60).min(v.len())]).into_owned();
        panic!("{snapshot}: differs at byte {i}\n--- got\n{}\n--- want\n{}", show(&got), show(&want));
    }
}

/// data/: the source lines and what comes from none add up to the packed page, and their page bytes to the
/// page.
fn check_lines(example: &str, out: &manchego::build::Output) {
    let file = |name: &str| &out.data.iter().find(|d| d.0 == name).unwrap().1;
    let number = |s: &str| s.trim().parse::<f64>().unwrap_or_else(|e| panic!("{example}: {s:?}: {e}"));
    let mut lines = (0.0, 0.0);
    for l in file("lines.tsv").lines().skip(1) {
        let c: Vec<&str> = l.split('\t').collect();
        assert!((number(c[2]) - number(c[3]) - number(c[4])).abs() < 0.011, "{example}: {l}");
        lines = (lines.0 + number(c[2]), lines.1 + number(c[5]));
    }
    // the table's rows: the files, the regions' tokens without a line, the packing's own, all
    let table = file("heat.md").split("## By source file").nth(1).unwrap().split("## ").next().unwrap();
    let rows: Vec<Vec<&str>> =
        table.lines().filter(|l| l.starts_with("| ")).skip(1).map(|l| l.split('|').map(str::trim).collect()).collect();
    let sum = |of: &dyn Fn(&str) -> bool, column: usize| {
        rows.iter().filter(|r| of(r[1])).map(|r| if r[column].is_empty() { 0.0 } else { number(r[column]) }).sum::<f64>()
    };
    let (all, file_row) = (|f: &str| f == "**all**", |f: &str| !f.starts_with(['(', '*']));
    let rounding = 0.05 * rows.len() as f64;
    assert!((sum(&file_row, 4) - lines.0).abs() < rounding + 0.005 * file("lines.tsv").lines().count() as f64, "{example}: {table}");
    assert!((sum(&|f| !all(f), 4) - sum(&all, 4)).abs() < rounding, "{example}: {table}");
    // (the header's size of the packed page, which the table's last row has)
    assert!(file("heat.md").contains(&format!(", {} B bootstrap", out.entry.len() as f64 - sum(&all, 4))), "{example}: {table}");
    assert_eq!(sum(&file_row, 7), lines.1, "{example}: {table}");
    assert_eq!(sum(&|f| !all(f), 7), out.page.len() as f64, "{example}: {table}");
}

fn no_search() -> Options {
    Options { no_search: true, log_passes: false, search: SearchOptions { threads: 4, ..SearchOptions::default() }, ..Options::default() }
}

/// A search at Brotli's own cost (search.cost brotli), quiet.
fn brotli_search(steps: usize, queue: usize) -> Options {
    let mut o = no_search();
    o.no_search = false;
    o.cost = SearchCost::Brotli;
    o.search.steps = steps;
    o.search.queue_length = queue;
    o.search.progress = false;
    o
}

/// A search at the final coding (search.cost coded), quiet.
fn coded_search(steps: usize, walks: usize) -> Options {
    let mut o = brotli_search(steps, 1);
    o.cost = SearchCost::Coded;
    o.search.walks = walks;
    o
}

macro_rules! examples {
    ($($name:ident),*) => {$(
        #[test]
        fn $name() {
            check(stringify!($name), stringify!($name), &no_search());
        }
    )*};
}

examples!(
    core_critical, feenikslintu, fluid_dynamics_101, highway_4k, incendium, knits_n_sips, kornell_box, minimal, newton_protocol, virgo_1302
);

/// `output.bootstrap: cmd_safe`: the entry as without it, and beside it the same page as
/// `output.server: safe` builds, whichever server the entry has.
#[test]
fn minimal_safe_cmd() {
    let build = |bootstrap: &str, server: &str| {
        let overrides = [("output.bootstrap", bootstrap), ("output.server", server)].map(|(k, v)| (k.to_string(), v.to_string()));
        build(&Project::load_with(&root().join("examples/minimal/manchego.yaml"), &overrides).unwrap(), &no_search()).unwrap()
    };
    let safe = build("cmd", "safe");
    assert!(safe.entry.starts_with(b"set \"f=%~f0\"&powershell ") && safe.safe_cmd.is_none());
    for server in ["tcp", "tcp_firefox", "http"] {
        let both = build("cmd_safe", server);
        assert!(both.entry == build("cmd", server).entry, "{server}");
        assert!(both.page == safe.page && both.safe_cmd.unwrap() == safe.entry, "{server}");
    }
}

/// The search, the polish and the compression: deterministic for a seed
/// at a fixed step count.
#[test]
fn minimal_search() {
    let mut o = brotli_search(60, 4);
    let safe = [("output.bootstrap", "cmd_safe")];
    check_with("minimal", "minimal_search", &o, &safe);
    // the cost cache gives exactly Brotli's sizes: the same search without it
    o.cost_cache = false;
    check_with("minimal", "minimal_search", &o, &safe);
}

/// The search at the final coding: the same page and .cmd for a seed and a number of walks,
/// whatever the threads, and no bigger than the search at Brotli's cost with the same steps.
#[test]
fn minimal_coded_search() {
    let mut o = coded_search(400, 3);
    check("minimal", "minimal_coded_search", &o);
    o.search.threads = 1;
    check("minimal", "minimal_coded_search", &o);
    let project = Project::load(&root().join("examples/minimal/manchego.yaml")).unwrap();
    let out = build(&project, &o).unwrap();
    let mut b = brotli_search(400, 4);
    b.search.walks = 3;
    let brotli = build(&project, &b).unwrap();
    assert!(out.entry.len() <= brotli.entry.len(), "{} at the final coding, {} at Brotli's", out.entry.len(), brotli.entry.len());
}

/// Its checkpoints: the best state after every round and at the end, which a search starts from
/// again; without walks they are polished.
#[test]
fn minimal_coded_checkpoints() {
    let project = Project::load(&root().join("examples/minimal/manchego.yaml")).unwrap();
    let dir = std::env::temp_dir().join(format!("manchego_coded_checkpoints_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut o = coded_search(40, 2);
    o.checkpoints = Some(dir.clone());
    let all = build(&project, &o).unwrap();
    assert!(dir.join("step_10.json").is_file() && dir.join("step_40.json").is_file());
    o.checkpoints = None;
    o.resume = Some(dir.join("step_40.json"));
    o.polish_only = true;
    let polished = build(&project, &o).unwrap();
    assert!(polished.entry.len() <= all.entry.len() + 4, "{} from the last checkpoint, {}", polished.entry.len(), all.entry.len());
    o.resume = Some(dir.join("step_10.json"));
    o.polish_only = false;
    build(&project, &o).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Walks: the build with three walks writes the winning walk's page, which that walk alone
/// (`walks: 1`, its seed) gives again, and the report's rebuild command is that walk alone. With
/// the wide polish (`--polish`), which polishes the three best walks, and without it.
#[test]
fn minimal_walks() {
    let project = Project::load(&root().join("examples/minimal/manchego.yaml")).unwrap();
    for wide in [false, true] {
        let mut o = brotli_search(40, 2);
        o.search.seed = 5;
        o.search.walks = 3;
        o.search.wide_polish = wide;
        walks_rebuild(&project, &o);
    }
}

/// The early stop (search.early_stop) keeps a search deterministic: whether a page stops
/// depends only on the page and its bound, also when the cost cache answers, so the page is the
/// same again and without the cache. A small margin, so that many pages stop.
#[test]
fn minimal_early_stop() {
    let project = Project::load(&root().join("examples/minimal/manchego.yaml")).unwrap();
    let mut o = brotli_search(200, 4);
    o.search.early_stop = 2;
    let page = build(&project, &o).unwrap().page;
    assert!(build(&project, &o).unwrap().page == page, "the same page again");
    o.cost_cache = false;
    assert!(build(&project, &o).unwrap().page == page, "the same page without the cost cache");
}

fn walks_rebuild(project: &Project, o: &Options) {
    let all = build(project, o).unwrap();
    let alone: Vec<_> = (5..8)
        .map(|seed| {
            let mut one = o.clone();
            one.search.seed = seed;
            one.search.walks = 1;
            build(project, &one).unwrap().page
        })
        .collect();
    // the report's walk alone gives the page (more than one walk may end on it)
    let k = (0..alone.len())
        .find(|&k| all.report_page.contains(&format!("--seed {} --walks 1", 5 + k)))
        .expect("the report's rebuild command is one walk alone");
    assert!(alone[k] == all.page, "the walks' page is the report's walk's alone");
}

/// Checkpoints: the walks' states written at a step and at the end; the polish alone from the
/// last one (`--resume FILE --steps 0`) gives the build's page again, and a search resumed from
/// the first goes on from there.
#[test]
fn minimal_checkpoints() {
    let project = Project::load(&root().join("examples/minimal/manchego.yaml")).unwrap();
    let dir = std::env::temp_dir().join(format!("manchego_checkpoints_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut o = brotli_search(40, 2);
    o.search.walks = 2;
    o.search.checkpoint_every = 20;
    o.checkpoints = Some(dir.clone());
    let all = build(&project, &o).unwrap();
    assert!(dir.join("step_20.json").is_file() && dir.join("step_40.json").is_file());
    let mut p = o;
    p.checkpoints = None;
    p.resume = Some(dir.join("step_40.json"));
    p.polish_only = true;
    assert!(build(&project, &p).unwrap().page == all.page, "the polish of the last checkpoint is the build's page");
    p.resume = Some(dir.join("step_20.json"));
    p.polish_only = false;
    p.search.steps = 20;
    build(&project, &p).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Without re-drawn moves (`--remutate 0`): still one search per seed.
#[test]
fn minimal_remutate() {
    let project = Project::load(&root().join("examples/minimal/manchego.yaml")).unwrap();
    let mut o = brotli_search(40, 4);
    o.search.remutate = 0;
    let a = build(&project, &o).unwrap();
    assert_eq!(build(&project, &o).unwrap().page, a.page);
}

/// `minimal` with annotations added (script and page groups, shader statement and term
/// groups, a shader alternative), searched with some moves off
/// and other alias settings.
#[test]
fn minimal_annotated_search() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("minimal_annotated");
    std::fs::create_dir_all(&dir).unwrap();
    let ex = root().join("examples/minimal");
    let edit = |file: &str, edits: &[(&str, &str)]| {
        let mut text = std::fs::read_to_string(ex.join(file)).unwrap().replace("\r\n", "\n");
        for (from, to) in edits {
            assert!(text.contains(from), "{file}: {from}");
            text = text.replace(from, to);
        }
        let path = dir.join(file);
        std::fs::write(&path, text).unwrap();
        path
    };
    let mut project = Project::load(&ex.join("manchego.yaml")).unwrap();
    project.js[0].1 = edit(
        "intro.js",
        &[
            ("c.width = P_W;\nc.height = P_H;", "/*@REORDER*/c.width = P_W; /*@AND*/c.height = P_H; /*@END_REORDER*/"),
            (
                "g.enableVertexAttribArray(0);",
                "/*@ALTERNATIVE*/g.enableVertexAttribArray(0); /*@OR*/g.enableVertexAttribArray(!1); /*@END_ALTERNATIVE*/",
            ),
        ],
    );
    project.html = edit("intro.html", &[("<html>Click", "<html>/*@ALTERNATIVE*/Click/*@OR*/click/*@END_ALTERNATIVE*/")]);
    project.parts[1].file = Some(edit(
        "scene.glsl",
        &[
            ("    vec2 uv", "    /*@REORDER*/vec2 uv"),
            ("    float c = 0.0;", "    /*@AND*/float c = 0.0; /*@END_REORDER*/"),
            ("u_time * 0.2", "u_time * (0.2 /*| 1.0 / 5.0 */)"),
            ("vec3(c) * vec3(1.0, 0.8, 0.6)", "vec3(c) /*@REORDER*/ * vec3(1.0, 0.8, 0.6) /*@AND*/ * u_time /*@END_REORDER*/"),
        ],
    ));
    project.search_off = vec!["fields".into(), "commas".into()];
    project.group_local_names = false;
    project.keep_short_names = true;
    project.aliases.mode = manchego::page::AliasMode::Unique;
    project.aliases.letters = manchego::page::AliasLetters::Three;
    for o in [brotli_search(80, 4), coded_search(200, 2)] {
        let out = build(&project, &o).unwrap();
        let page = String::from_utf8(out.page.clone()).unwrap();
        assert!(page.contains("lick") && !page.contains("#reorder") && !page.contains("/*@") && !page.contains(";;"), "{page}");
        // the same build again: deterministic
        assert_eq!(build(&project, &o).unwrap().page, out.page);
    }
}

/// A short search on three more examples (conditions, operands, more functions): the moves the
/// minimal one lacks; never bigger than the `--no-search` build. A test each, to run at once.
fn short_searches(example: &str) {
    let project = Project::load(&root().join("examples").join(example).join("manchego.yaml")).unwrap();
    let base = build(&project, &no_search()).unwrap();
    for o in [brotli_search(40, 4), coded_search(40, 4)] {
        let out = build(&project, &o).unwrap_or_else(|e| panic!("{example}: {e}"));
        assert!(out.entry.len() <= base.entry.len() + 4, "{example}: {} > {}", out.entry.len(), base.entry.len());
    }
}

#[test]
fn short_searches_kornell_box() {
    short_searches("kornell_box");
}

#[test]
fn short_searches_fluid_dynamics_101() {
    short_searches("fluid_dynamics_101");
}

#[test]
fn short_searches_feenikslintu() {
    short_searches("feenikslintu");
}

/// The shader names kept (the `rename` pass skipped) and the name moves with it.
#[test]
fn minimal_keeps_names() {
    let mut project = Project::load(&root().join("examples/minimal/manchego.yaml")).unwrap();
    project.skip.push("rename".into());
    let mut o = no_search();
    o.no_search = false;
    o.search.steps = 20;
    o.search.progress = false;
    let out = build(&project, &o).unwrap();
    assert!(String::from_utf8_lossy(&out.page).contains("u_time"));
}

/// A copy of minimal in a folder of its own, its script and shader changed by `edit`.
fn minimal_variant(dir: &str, edit: impl Fn(&str, String) -> String) -> Project {
    let out = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(dir);
    std::fs::create_dir_all(&out).unwrap();
    for f in ["intro.html", "intro.js", "manchego.yaml", "parameters.yaml", "common.glsl", "scene.glsl"] {
        let text = std::fs::read_to_string(root().join("examples/minimal").join(f)).unwrap();
        std::fs::write(out.join(f), edit(f, text)).unwrap();
    }
    Project::load(&out.join("manchego.yaml")).unwrap()
}

/// `/*@INCLUDE "file"*/` in the script: minimal with its shader setup (a `/*@DEBUG*/` block in it)
/// in an included file gives minimal's page, and the report links the included code to that file.
#[test]
fn script_include() {
    let cut = |text: &str| (text.find("p = g.createProgram();").unwrap(), text.find("g.linkProgram(p);").unwrap());
    let project = minimal_variant("script_include", |f, text| match f {
        "intro.js" => {
            let (from, to) = cut(&text);
            format!("{}/*@INCLUDE \"lib/setup.js\"*/{}", &text[..from], &text[to..])
        }
        _ => text,
    });
    let text = std::fs::read_to_string(root().join("examples/minimal/intro.js")).unwrap();
    let (from, to) = cut(&text);
    let lib = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("script_include/lib");
    std::fs::create_dir_all(&lib).unwrap();
    std::fs::write(lib.join("setup.js"), &text[from..to]).unwrap();
    let plain = build(&Project::load(&root().join("examples/minimal/manchego.yaml")).unwrap(), &no_search()).unwrap();
    let out = build(&project, &no_search()).unwrap();
    assert_eq!(String::from_utf8_lossy(&out.page), String::from_utf8_lossy(&plain.page));
    let roles: Vec<String> =
        project.files().unwrap().into_iter().map(|(f, r)| format!("{}: {r}", f.file_name().unwrap().to_string_lossy())).collect();
    assert!(roles.contains(&"setup.js: script".to_string()), "{roles:?}");
    let script = out.coverage.iter().find(|c| c.0 == "script").unwrap();
    let before = plain.coverage.iter().find(|c| c.0 == "script").unwrap();
    // as many linked as without the include, but a byte at each seam
    assert!(script.2 + 2 >= before.2, "the script's bytes linked to a source file: {} with the include, {} without", script.2, before.2);
}

/// `with (g)` and `/*@WEBGL*/.name`: minimal's calls written bare inside `with`. The page has them
/// bare, aliased or by their full name, no alias is a keyword or a script name, and an unknown
/// method is an error that names the marker.
#[test]
fn webgl_with_calls() {
    let with_g = |t: String| {
        let t = t
            .replace("CODE_WEBGL_ALIASES;\n", "CODE_WEBGL_ALIASES;\nwith (g) {\n")
            .replace("requestAnimationFrame(f)\n})()\n}", "requestAnimationFrame(f)\n})()\n}}");
        t.replace("g.", "/*@WEBGL*/.")
    };
    let project = minimal_variant("webgl_with", |f, t| if f == "intro.js" { with_g(t) } else { t });
    let mut o = no_search();
    o.no_search = false;
    o.search.steps = 200;
    o.search.progress = false;
    let out = build(&project, &o).unwrap();
    let page = String::from_utf8_lossy(&out.page).into_owned();
    assert!(!page.contains("WEBGL_WITH") && !page.contains("/*@"), "{page}");
    // the loop `for(L in X)X[L[a]+L[b]]=X[L]` and `with(X)`, whatever the search named X and L
    let lp = page.find("for(").unwrap() + 4;
    let (l, rest) = page[lp..].split_once(" in ").unwrap();
    let x = &rest[..rest.find(')').unwrap()];
    assert!(page.contains(&format!("with({x})")) && !page.contains(&format!("{x}.d")), "{page}");
    // (the search may leave a spare space in it)
    let keys = rest[rest.find('[').unwrap() + 1..rest.find("]=").unwrap()].replace(' ', "");
    let at: Vec<usize> = keys.split('+').map(|k| k.trim_start_matches(&format!("{l}[")).trim_end_matches(']').parse().unwrap()).collect();
    assert!(at.len() >= 2, "{page}");
    for m in ["drawArrays", "useProgram", "linkProgram", "createProgram"] {
        let key = manchego::page::alias_key(m, &at);
        assert!(page.contains(&format!("{key}(")) || page.contains(&format!("{m}(")), "{m} ({key}): {page}");
        assert!(!manchego::page::RESERVED_ALIASES.contains(&key.as_str()) || page.contains(&format!("{m}(")), "{m}");
    }
    let bad = minimal_variant("webgl_with_unknown", |f, t| {
        if f == "intro.js" { with_g(t).replace("/*@WEBGL*/.drawArrays", "/*@WEBGL*/.drawArray") } else { t }
    });
    let e = build(&bad, &no_search()).err().unwrap();
    assert!(e.contains("/*@WEBGL*/") && e.contains("drawArray"), "{e}");
}

/// GLSL substituted_letters and `$name`s: the script fills `Q` in the shader text with the uniform it
/// names as `$u_time`, and also looks the uniform up as `` `u_time` ``. Both get its new name, no
/// generated name has a Q, and with the names kept `$u_time` becomes `u_time`.
#[test]
fn glsl_substituted_letters_and_script_names() {
    let project = minimal_variant("glsl_substituted_letters", |f, t| match f {
        "manchego.yaml" => t + "source: {substituted_letters: Q}\n",
        "intro.js" => t.replace("`CODE_COMMON` + `CODE_SCENE`", "(`CODE_COMMON` + `CODE_SCENE`).replaceAll(`Q`, `$u_time`)"),
        "scene.glsl" => t.replace("fract(u_time * 0.2", "fract(Q * 0.2"),
        _ => t,
    });
    assert_eq!(project.script_names().unwrap(), ["u_time"]);
    for rename in [true, false] {
        let mut project = project.clone();
        if !rename {
            project.skip.push("rename".into());
        }
        let mut o = no_search();
        o.no_search = false;
        o.search.steps = 50;
        o.search.progress = false;
        let out = build(&project, &o).unwrap();
        let page = String::from_utf8_lossy(&out.page).into_owned();
        assert!(!page.contains('$'), "{page}");
        let at = page.find(".replaceAll(`Q`,`").unwrap_or_else(|| panic!("{page}")) + 17;
        let name = &page[at..at + page[at..].find('`').unwrap()];
        assert_eq!(name == "u_time", !rename, "{page}");
        // the lookup `getUniformLocation(program, name)`, whatever the search named the program
        assert!(page.contains(&format!(",`{name}`)")), "{page}");
        assert!(page.contains(&format!("uniform float {name};")), "{page}");
        // Q only as a name of its own
        assert!(page.contains("Q*") || page.contains("*Q"), "{page}");
        assert!(!page.split(|c: char| !c.is_ascii_alphanumeric() && c != '_').any(|w| w.len() > 1 && w.contains('Q')), "{page}");
    }
}
