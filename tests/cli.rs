//! The program itself: its options, what it refuses and the files it writes. Every test runs it on a
//! copy of examples/minimal in a folder of its own.

use std::path::{Path, PathBuf};
use std::process::Command;

/// What a run printed, and its exit code.
struct Ran {
    out: String,
    err: String,
    code: Option<i32>,
}

/// A copy of examples/minimal, without its build.
fn project(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("cli").join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let from = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("examples/minimal");
    for f in ["intro.html", "intro.js", "manchego.yaml", "parameters.yaml", "common.glsl", "scene.glsl"] {
        std::fs::copy(from.join(f), dir.join(f)).unwrap();
    }
    dir
}

/// Runs manchego in the project's folder, which holds the manchego.yaml it takes by default.
fn run(dir: &Path, args: &[&str]) -> Ran {
    let o = Command::new(env!("CARGO_BIN_EXE_manchego")).args(args).current_dir(dir).env_remove("CHROME").output().unwrap();
    let text = |b: Vec<u8>| String::from_utf8_lossy(&b).into_owned();
    Ran { out: text(o.stdout), err: text(o.stderr), code: o.status.code() }
}

/// A run that has to succeed.
fn runs(dir: &Path, args: &[&str]) -> Ran {
    let r = run(dir, args);
    assert_eq!(r.code, Some(0), "{args:?}: {}{}", r.out, r.err);
    r
}

/// The names in a folder, sorted.
fn names(dir: &Path) -> Vec<String> {
    let mut all: Vec<String> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    all.sort();
    all
}

fn read(path: PathBuf) -> String {
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

#[test]
fn help_lists_the_options() {
    let dir = project("help");
    for flag in ["-h", "--help"] {
        let r = runs(&dir, &["--no-such-option", flag]);
        assert!(r.out.starts_with("usage: manchego [PROJECT] [options]") && r.out.contains("--checkpoint-every N"), "{}", r.out);
    }
}

/// What it refuses: with a message that names the option, exit code 2, and nothing written.
#[test]
fn refused_options() {
    let dir = project("refused");
    let cases: &[(&[&str], &str)] = &[
        (&["--frobnicate"], "unknown option --frobnicate"),
        (&["--steps"], "--steps needs a value"),
        (&["--resume"], "--resume needs a value"),
        (&["--quiet", "--quiet"], "--quiet given twice"),
        (&["--debug", "moves", "--debug", "walks"], "--debug given twice"),
        (&["--steps", "10", "--steps", "20"], "--search.steps: given twice"),
        (&["--steps", "10", "--search.steps", "20"], "--search.steps: given twice"),
        (&["--polish", "--no-polish"], "--polish and --no-polish: one of them"),
        (&[".", "other.yaml"], "other.yaml: one project file"),
        (&["missing.yaml"], "missing.yaml"),
        (&["--opt.nothing", "1"], "--opt.nothing: no setting 'nothing' under opt"),
        (&["--debug", "moves,nothing"], "--debug nothing: one of moves"),
        (&["--debug", "moves,moves"], "--debug moves twice"),
        // a search's options, and no search
        (&["--no-search", "--seed", "1"], "--seed: a search option, and no search"),
        (&["--no-search", "--polish"], "--polish: a search option, and no search"),
        (&["--no-search", "--experimental.restart", "10"], "--experimental.*: a search option, and no search"),
        (&["--no-search", "--debug", "history"], "--debug history: a search's, and no search"),
        // checkpoints
        (&["--checkpoint-every", "10"], "--checkpoint-every: only with --checkpoints DIR"),
        (&["--checkpoints", "cp", "--checkpoint-every", "0"], "--checkpoint-every 0: a step count"),
        (&["--checkpoints", "cp", "--checkpoint-every", "inf"], "--checkpoint-every inf: a step count"),
        (&["--checkpoints", "cp", "--no-search"], "--checkpoints: the walks' states, and no walks"),
        (&["--checkpoints", "cp", "--resume", "x.json", "--steps", "0"], "--checkpoints: the walks' states, and no walks"),
        (&["--checkpoints", "cp", "--experimental.restart", "10"], "--checkpoints: not with experimental.restart"),
        // the export's options
        (&["--no-search", "--headed"], "--headed: export options without --export DIR"),
        (&["--no-search", "--no-audio"], "--no-audio: export options without --export DIR"),
        (&["--no-search", "--chrome", "x"], "--chrome: export options without --export DIR"),
        (&["--no-search", "--export-frames", "1"], "--export-frames: export options without --export DIR"),
        (&["--no-search", "--export.fps", "30"], "--export.*: export options without --export DIR"),
        (&["--no-search", "--export", "out", "--export-frames", "x"], "--export-frames: x is not a frame number"),
        (&["--no-search", "--export", "out", "--export-frames", "1", "--export.duration", "2"], "--export.duration with --export-frames"),
        (&["--no-search", "--audio", "a.wav", "--export.fps", "30"], "--export.fps with --audio alone"),
    ];
    let before = names(&dir);
    for (args, message) in cases {
        let r = run(&dir, args);
        assert_eq!(r.code, Some(2), "{args:?}: {}{}", r.out, r.err);
        assert!(r.err.starts_with("manchego: ") && r.err.contains(message), "{args:?}: {}", r.err);
    }
    assert_eq!(names(&dir), before);
}

/// The files of a build, and that a build of another kind takes the ones that no longer match away.
#[test]
fn files_of_each_bootstrap() {
    let dir = project("files");
    let build = dir.join("build");
    let r = runs(&dir, &["--no-search"]);
    assert_eq!(names(&build), ["data", "minimal.cmd", "minimal_report.html", "minimal_uncompressed.html"]);
    let size = std::fs::metadata(build.join("minimal.cmd")).unwrap().len();
    assert!(r.out.contains(&format!("final size {size} bytes ({} under the 1024 budget)", 1024 - size)), "{}", r.out);
    // the report's link: the path as a URL
    let link = r.out.lines().find_map(|l| l.strip_prefix("Report: ")).unwrap();
    assert!(link.starts_with("file:///") && link.ends_with("/build/minimal_report.html") && !link.contains(['\\', '?', ' ']), "{link}");
    let data = names(&build.join("data"));
    for f in ["build.log", "debug.html", "heat.md", "lines.tsv", "names.tsv", "ref_debug.html", "scene.min.glsl"] {
        assert!(data.iter().any(|d| d == f), "{f}: {data:?}");
    }

    runs(&dir, &["--no-search", "--output.bootstrap", "none"]);
    assert_eq!(names(&build), ["data", "minimal.html.br", "minimal_launch.cmd", "minimal_report.html", "minimal_uncompressed.html"]);
    assert!(read(build.join("minimal_launch.cmd")).contains("minimal.html.br"));

    runs(&dir, &["--no-search", "--output.bootstrap", "cmd_safe"]);
    assert_eq!(names(&build), ["data", "minimal.cmd", "minimal_report.html", "minimal_safe.cmd", "minimal_uncompressed.html"]);

    // the project given as a file, from another folder
    let file = dir.join("manchego.yaml");
    runs(dir.parent().unwrap(), &[file.to_str().unwrap(), "--no-search"]);
    assert_eq!(names(&build), ["data", "minimal.cmd", "minimal_report.html", "minimal_uncompressed.html"]);
}

/// Every build empties data/; --clean empties the whole output folder.
#[test]
fn clean_empties_the_output_folder() {
    let dir = project("clean");
    let build = dir.join("build");
    for f in ["data/old/old.txt", "kept/old.txt", "old.txt"] {
        std::fs::create_dir_all(build.join(f).parent().unwrap()).unwrap();
        std::fs::write(build.join(f), "old").unwrap();
    }
    runs(&dir, &["--no-search"]);
    assert!(!build.join("data/old").exists() && build.join("kept/old.txt").exists() && build.join("old.txt").exists());
    runs(&dir, &["--no-search", "--clean"]);
    assert_eq!(names(&build), ["data", "minimal.cmd", "minimal_report.html", "minimal_uncompressed.html"]);
}

/// --clean never empties a folder that holds the project.
#[test]
fn clean_keeps_the_project() {
    let dir = project("clean_refused");
    let before = names(&dir);
    for out in [".", ".."] {
        let r = run(&dir, &["--no-search", "--clean", "--output.dir", out]);
        assert_eq!(r.code, Some(2), "{}{}", r.out, r.err);
        assert!(r.err.contains("a file of the project; not deleting it"), "{}", r.err);
        assert_eq!(names(&dir), before);
    }
}

/// What it prints: --quiet only the last line, --verbose the build log too, which data/ has either way.
#[test]
fn quiet_and_verbose() {
    let dir = project("printed");
    let log = || read(dir.join("build/data/build.log"));
    let quiet = runs(&dir, &["--no-search", "--quiet", "--output.title", "Two words"]);
    assert!(quiet.out.lines().count() == 1 && quiet.out.starts_with("Build took "), "{}", quiet.out);
    assert!(log().starts_with("Command: manchego --no-search --quiet --output.title \"Two words\"\n"), "{}", log());
    let verbose = runs(&dir, &["--no-search", "--verbose"]);
    assert!(log().lines().all(|l| verbose.out.contains(l)), "{}", verbose.out);
}

#[test]
fn the_budget() {
    let dir = project("budget");
    let yaml = read(dir.join("manchego.yaml"));
    let with = |budget: u64| {
        std::fs::write(dir.join("manchego.yaml"), yaml.replace("budget: 1024", &format!("budget: {budget}"))).unwrap();
        runs(&dir, &["--no-search", "--output.bootstrap", "cmd_safe"]).out
    };
    with(1024);
    let size = |f: &str| std::fs::metadata(dir.join("build").join(f)).unwrap().len();
    let (entry, safe) = (size("minimal.cmd"), size("minimal_safe.cmd"));
    let exact = with(entry);
    assert!(exact.contains(&format!("(exactly the {entry} budget)")), "{exact}");
    assert!(exact.contains("minimal_safe.cmd is ") && exact.contains(&format!(" {} bytes over the budget", safe - entry)), "{exact}");
    assert!(with(entry - 5).contains(&format!("(5 OVER the {} budget)", entry - 5)));
}

/// Settings that change nothing in a build are named.
#[test]
fn unread_settings_are_warned_of() {
    let dir = project("unread");
    let warned = |args: &[&str], what: &str| {
        let r = runs(&dir, &[&["--steps", "4", "--quiet"], args].concat());
        let line = r.out.lines().find(|l| l.contains("nothing: ")).unwrap_or_else(|| panic!("{args:?}: {}", r.out));
        assert!(line.starts_with(&format!("Warning: {what} nothing: ")), "{args:?}: {line}");
    };
    warned(&["--no-polish"], "search.polish changes");
    warned(&["--no-polish", "--search.early_stop", "9"], "search.polish, search.early_stop change");
    warned(&["--output.server", "zip", "--brotli.zopfli_passes", "4"], "brotli changes");
    let r = runs(&dir, &["--no-search", "--quiet"]);
    assert!(!r.out.contains("Warning"), "{}", r.out);
}

/// A search with everything --debug has, its checkpoints, and the build that goes on from one. The
/// report's command to rebuild it has what decides the result and leaves out what is this machine's.
#[test]
fn search_checkpoints_and_resume() {
    let dir = project("search");
    let build = dir.join("build");
    let r = runs(
        &dir,
        &["--steps", "40", "--threads", "2", "--checkpoints", "cp", "--debug", "moves,profile,history,walks,no-cost-cache", "--verbose"],
    );
    assert!(r.out.contains("Starting search: 2 walks at queue 1"), "{}", r.out);
    let history = read(build.join("data/history.csv"));
    assert!(history.lines().count() > 1 && build.join("data/search.svg").is_file(), "{history}");
    let report = read(build.join("minimal_report.html"));
    assert!(report.contains("--steps 40 --threads 2 --walks 2") && !report.contains("--checkpoints cp"));
    assert_eq!(names(&dir.join("cp")).last().unwrap(), "step_40.json");

    runs(&dir, &["--steps", "0", "--resume", "cp/step_40.json", "--quiet"]);
    assert!(read(build.join("minimal_report.html")).contains("--resume cp/step_40.json"));
    assert!(!build.join("data/history.csv").exists());
}

/// The export starts after the build, whose files stay when it fails.
#[test]
fn export_without_a_browser() {
    let dir = project("export");
    let r = run(&dir, &["--no-search", "--export", "out", "--chrome", "no_browser.exe"]);
    assert_eq!(r.code, Some(2));
    assert!(r.err.contains("--chrome no_browser.exe: no such file"), "{}", r.err);
    assert!(dir.join("build/minimal.cmd").is_file() && names(&dir.join("out")).is_empty());
}
