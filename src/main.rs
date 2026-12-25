//! manchego: a size-optimizing packer for WebGL and WebGPU intros (README.md).
//!
//!   manchego [PROJECT] [options]
//!
//! The command line: parses the options, runs the build (src/build/) and writes its outputs.

#![allow(clippy::field_reassign_with_default)]

use manchego::build::{self, build};
use manchego::compress;
use manchego::export;
use manchego::project::{ExperimentalConfig, ExportConfig, Project, SearchConfig, SearchCost, Steps};
use std::path::{Path, PathBuf};
use std::time::Instant;

/// mimalloc instead of the system allocator (the default feature `mimalloc`): the search's
/// candidates clone and drop many small trees, and the builds run 4.5% faster.
#[cfg(feature = "mimalloc")]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

const USAGE: &str = "usage: manchego [PROJECT] [options]

  PROJECT            the project file, or a folder holding manchego.yaml (default: ./manchego.yaml)

  --steps N          a walk's search steps: 20000, 20k, 1.5m; inf searches until Ctrl+C (default
                     20k; search.steps). Small for a quick look, big for the final squeeze
  --no-search        no size search (search.steps 0): names ranked by use, source order;
                     deterministic, seconds
  --seed N           the base seed (default 0; search.seed): another one gives another search
  --walks N          searches run at once, in rounds: each round goes on from the best few of the
                     one before; with search.cost brotli each runs alone and the smallest wins
                     (default: threads / queue; search.walks). More find a smaller page
  --queue N          a walk's candidates in flight, or auto (default: 1; with search.cost brotli
                     8 for builds of 50k steps or fewer, whose walks then make more steps,
                     else 4; search.queue)
  --threads N        worker threads (default: all; search.threads)
  --polish           with search.cost brotli, the wide polish (search.polish wide): also every
                     pair swap and relocation, on the best three walks; smaller, but it adds up
                     to a 20k search's time whatever the steps. On from --steps 100k (auto)
  --no-polish        the quick polish only (search.polish quick), also at 100k steps and up

  --<setting> VALUE  any setting of the project file by its path, for this run:
                     --opt.js.minify false   --output.dir build2   --opt.skip_passes rename,dce
                     (a list's items comma-separated; manchego.template.yaml lists every setting)
  --clean            delete everything in the output folder before the build
  --quiet            no progress line, only warnings and the last line
  --verbose          also print the build log (data/build.log): the passes, the walks, the files
  --checkpoints DIR  write the best state there (step_<N>.json) after each round of walks and at
                     the end; with search.cost brotli every walk's best, at the end and with
                     --checkpoint-every N every N steps (25k)
  --resume FILE      start from a checkpoint's best state, with search.cost brotli each walk from
                     its own (the same project and settings); with --steps 0 only the polish runs
  --debug LIST       comma-separated: moves (the moves' statistics), profile (time each step of
                     the candidates), history (data/history.csv: best and current cost over the
                     steps), no-cost-cache (compress every candidate, also those costed before),
                     walks (the search's final cost in bits and its steps, with search.cost brotli every
                     walk's; one line each, for tools)

export (after the build; export.* settings as above, e.g. --export.fps 30):
  --export DIR       record the built page: PNG frames and audio.wav (intro), or <name>.png
                     (executable graphics)
  --video FILE       record it as a video (.mp4, .mkv or .mov; needs ffmpeg on the PATH); the
                     audio stays whole, the video ends at the duration
  --audio FILE.wav   the audio here; alone, only the audio (no frames run, quick)
  --no-audio         no audio written, none in the video
  --export-frames 30,60,2.5s     with --export DIR: only these frames (numbers from 0, or the
                     frame shown at a time in seconds) as PNGs; no audio, no video
  --headed           a visible browser window      --chrome PATH   the browser (Chrome or Edge)

Options that would change nothing are errors: a search option with --no-search, an option given
twice. Ctrl+C during the search stops every walk: the build goes on with the best state found so
far, which the command doesn't give again (a second Ctrl+C quits at once).";

fn fail(msg: &str) -> ! {
    eprintln!("manchego: {msg}");
    std::process::exit(2)
}

fn ok<T>(r: Result<T, String>) -> T {
    r.unwrap_or_else(|e| fail(&e))
}

fn write(path: &Path, data: impl AsRef<[u8]>) {
    if let Some(d) = path.parent() {
        ok(std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display())));
    }
    ok(std::fs::write(path, data).map_err(|e| format!("{}: {e}", path.display())));
}

/// Ctrl+C ends the search (optimizer::STOP); the build goes on with the best state so far. A
/// second Ctrl+C quits at once.
fn stop_on_ctrl_c() {
    use std::sync::atomic::Ordering;
    let set = ctrlc::set_handler(|| {
        if manchego::search::optimizer::STOP.swap(true, Ordering::Relaxed) {
            eprintln!("\nmanchego: stopped");
            std::process::exit(130);
        }
        eprintln!("\nCtrl+C: stopping (a search keeps the best found so far, an export ends there); Ctrl+C again quits at once");
    });
    if let Err(e) = set {
        eprintln!("manchego: can't catch Ctrl+C ({e}); it quits without writing the best so far");
    }
}

/// The options that take no value.
const FLAGS: [&str; 8] = ["--no-search", "--polish", "--no-polish", "--clean", "--quiet", "--verbose", "--no-audio", "--headed"];
/// The options with a value that are not settings of the project file.
const VALUED: [&str; 9] =
    ["--debug", "--export", "--video", "--audio", "--export-frames", "--chrome", "--checkpoints", "--checkpoint-every", "--resume"];
/// The search's shortcuts: their setting.
const SHORTCUTS: [(&str, &str); 5] = [
    ("--steps", "search.steps"),
    ("--seed", "search.seed"),
    ("--walks", "search.walks"),
    ("--queue", "search.queue"),
    ("--threads", "search.threads"),
];
/// What a rebuild leaves out of the command: paths of this machine, the output, the export.
const NOT_REBUILT: [&str; 13] = [
    "--clean", "--debug", "--export", "--video", "--audio", "--export-frames", "--chrome", "--no-audio", "--headed", "--output.dir",
    "--quiet", "--verbose", "--export.",
];

/// The command line, parsed: the project file, the overrides of its settings, the other options.
struct Args {
    project: PathBuf,
    overrides: Vec<(String, String)>,
    flags: Vec<String>,
    valued: Vec<(String, String)>,
    /// the command a rebuild runs (report.html): without the project file and NOT_REBUILT
    command: Vec<String>,
}

impl Args {
    fn parse(argv: &[String]) -> Args {
        let mut project = None;
        let (mut overrides, mut flags, mut valued, mut command) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let mut it = argv.iter();
        while let Some(a) = it.next() {
            let mut value = |a: &str| it.next().cloned().unwrap_or_else(|| fail(&format!("{a} needs a value")));
            let rebuilt = !NOT_REBUILT.iter().any(|n| a == n || (n.ends_with('.') && a.starts_with(n)));
            if FLAGS.contains(&a.as_str()) {
                if flags.contains(a) {
                    fail(&format!("{a} given twice"));
                }
                flags.push(a.clone());
                if a == "--no-search" {
                    overrides.push(("search.steps".to_string(), "0".to_string()));
                }
                if a == "--polish" || a == "--no-polish" {
                    if flags.iter().any(|f| f == "--polish") && flags.iter().any(|f| f == "--no-polish") {
                        fail("--polish and --no-polish: one of them");
                    }
                    overrides.push(("search.polish".to_string(), if a == "--polish" { "wide" } else { "quick" }.to_string()));
                }
                if rebuilt {
                    command.push(a.clone());
                }
            } else if VALUED.contains(&a.as_str()) {
                if valued.iter().any(|(k, _)| k == a) {
                    fail(&format!("{a} given twice"));
                }
                let v = value(a);
                valued.push((a.clone(), v));
            } else if let Some(&(_, path)) = SHORTCUTS.iter().find(|(s, _)| s == a) {
                let v = value(a);
                command.extend([a.clone(), v.clone()]);
                overrides.push((path.to_string(), v));
            } else if let Some(path) = a.strip_prefix("--").filter(|p| p.contains('.')) {
                let v = value(a);
                if rebuilt {
                    command.extend([a.clone(), v.clone()]);
                }
                overrides.push((path.to_string(), v));
            } else if a.starts_with('-') {
                fail(&format!("unknown option {a} (manchego --help lists them)"));
            } else if project.replace(PathBuf::from(a)).is_some() {
                fail(&format!("{a}: one project file"));
            }
        }
        // a shortcut and its setting are one path: apply_overrides refuses it given twice
        let mut project = project.unwrap_or_else(|| PathBuf::from("manchego.yaml"));
        if project.is_dir() {
            project = project.join("manchego.yaml");
        }
        Args { project, overrides, flags, valued, command }
    }
    fn flag(&self, name: &str) -> bool {
        self.flags.iter().any(|f| f == name)
    }
    fn value(&self, name: &str) -> Option<&str> {
        self.valued.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }
    fn overrides(&self, prefix: &str) -> bool {
        self.overrides.iter().any(|(p, _)| p.starts_with(prefix))
    }
}

/// --debug: its items.
fn debug_items(args: &Args) -> Vec<String> {
    const ITEMS: [&str; 5] = ["moves", "profile", "history", "no-cost-cache", "walks"];
    let list: Vec<String> =
        args.value("--debug").map_or(vec![], |l| l.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect());
    for (k, item) in list.iter().enumerate() {
        if !ITEMS.contains(&item.as_str()) {
            fail(&format!("--debug {item}: one of {}", ITEMS.join(", ")));
        }
        if list[..k].contains(item) {
            fail(&format!("--debug {item} twice"));
        }
    }
    list
}

/// The build's options from the command line's, without the search's own (build::search_options);
/// fails on options that don't go together.
fn build_options(args: &Args, project: &Project, debug: &[String]) -> build::Options {
    let mut o = build::Options::default();
    let resume = args.value("--resume").map(PathBuf::from);
    // with --resume, --steps 0 is the polish of the checkpoint's walks alone
    o.polish_only = resume.is_some() && project.search.steps == Steps::Count(0);
    o.no_search = project.search.steps == Steps::Count(0) && resume.is_none();
    o.resume = resume;
    o.checkpoints = args.value("--checkpoints").map(PathBuf::from);
    if let Some(every) = args.value("--checkpoint-every") {
        if o.checkpoints.is_none() {
            fail("--checkpoint-every: only with --checkpoints DIR");
        }
        match Steps::parse(every) {
            Ok(Steps::Count(n)) if n > 0 => o.search.checkpoint_every = n,
            _ => fail(&format!("--checkpoint-every {every}: a step count, such as 25k")),
        }
    }
    if o.checkpoints.is_some() && (o.no_search || o.polish_only) {
        fail("--checkpoints: the walks' states, and no walks (--no-search, or --resume with --steps 0)");
    }
    if o.checkpoints.is_some() && project.experimental.restart > 0 {
        fail("--checkpoints: not with experimental.restart");
    }
    if o.no_search {
        let given: Vec<&str> = SHORTCUTS.iter().map(|s| s.0).filter(|s| *s != "--steps" && args.command.iter().any(|a| a == s)).collect();
        let polish = ["--polish", "--no-polish"].into_iter().find(|f| args.flag(f));
        if let Some(a) = given.first().copied().or(polish).or(args.overrides("experimental.").then_some("--experimental.*")) {
            fail(&format!("{a}: a search option, and no search (--no-search or search.steps 0)"));
        }
        if let Some(d) = debug.iter().find(|d| *d != "profile" && *d != "no-cost-cache") {
            fail(&format!("--debug {d}: a search's, and no search"));
        }
    }
    o
}

/// Warns of the settings that change nothing in this build.
fn warn_unread(project: &Project, cost: SearchCost, no_search: bool, checkpoint_every: bool) {
    let zip = project.server == compress::Bootstrap::Zip;
    let mut unread = SearchConfig { cost, ..project.search }.unread();
    if cost == SearchCost::Coded && project.experimental != ExperimentalConfig::default() {
        unread.push("experimental");
    }
    if cost == SearchCost::Coded && checkpoint_every {
        unread.push("--checkpoint-every");
    }
    if no_search {
        unread.clear();
    }
    if zip {
        // (PPMd's cost of a page stops early too)
        unread.retain(|u| *u != "search.early_stop");
        if project.search.cost != cost && !no_search {
            unread.push("search.cost");
        }
        // (the _safe.cmd beside a ZIP is a Brotli one)
        if project.brotli != compress::Encoder::default() && !project.safe {
            unread.push("brotli");
        }
    }
    if !unread.is_empty() {
        let (s, them) = if unread.len() == 1 { ("s", "it") } else { ("", "them") };
        let why = if zip {
            format!("output.server zip packs the page with PPMd, which doesn't read {them}")
        } else {
            format!("only the search with search.cost brotli reads {them}")
        };
        println!("Warning: {} change{s} nothing: {why}", unread.join(", "));
    }
}

fn run(args: Args) {
    let began = Instant::now();
    let project = ok(Project::load_with(&args.project, &args.overrides));
    let debug = debug_items(&args);
    let mut o = build_options(&args, &project, &debug);
    let cost = build::search_cost(&project);
    warn_unread(&project, cost, o.no_search, o.search.checkpoint_every > 0);
    let every = o.search.checkpoint_every;
    o.search = build::search_options(&project, o.resume.is_some());
    o.search.checkpoint_every = every;
    o.search.stats = debug.iter().any(|d| d == "moves");
    o.profile_cost = debug.iter().any(|d| d == "profile");
    o.cost_cache = !debug.iter().any(|d| d == "no-cost-cache");
    o.cost = cost;
    o.walk_costs = debug.iter().any(|d| d == "walks");
    let quiet = args.flag("--quiet");
    o.search.progress = !quiet;
    manchego::log::start(args.flag("--verbose"));
    // the log's first line: the command as run
    let ran: Vec<String> = std::env::args().skip(1).map(|a| if a.contains(' ') { format!("\"{a}\"") } else { a }).collect();
    manchego::note!("Command: manchego {}", ran.join(" "));
    let mut command = args.command.clone();
    // the walks change the result and their default follows the threads: the command says how
    // many this run had
    if !o.no_search && project.search.walks.is_none() && !command.iter().any(|a| a == "--walks") {
        command.extend(["--walks".to_string(), o.search.walks.to_string()]);
    }
    // a resumed build starts from the checkpoint: its rebuild needs the file
    if let Some(r) = &o.resume {
        command.extend(["--resume".to_string(), r.display().to_string()]);
    }
    o.command = command;
    let hardware = std::thread::available_parallelism().map_or(1, |n| n.get());
    let used = o.search.walks * o.search.queue_length;
    // only when the project file or the command sets them: the defaults use every thread they can
    let set = project.search.walks.is_some() || project.search.threads.is_some() || project.search.queue != SearchConfig::default().queue;
    if !o.no_search && set && used != hardware {
        println!(
            "Warning: {} walks x queue {} keep {used} of this machine's {hardware} threads busy (search.walks, search.queue, search.threads)",
            o.search.walks, o.search.queue_length
        );
    }
    let (export_cfg, export_req) = export_options(&args, &project);
    let out_dir = project.out_dir.clone();
    if args.flag("--clean") {
        clean(&out_dir, &project);
    }
    let encoder = project.brotli;
    ok(compress::set_encoder(encoder));
    compress::set_bootstrap(project.server);
    if encoder != compress::Encoder::default() && project.server != compress::Bootstrap::Zip {
        manchego::note!("Brotli: {encoder} (default: {})", compress::Encoder::default());
    }
    if !o.no_search || export_req.is_some() {
        stop_on_ctrl_c();
    }
    let out = ok(build(&project, &o));

    let data_dir = out_dir.join("data");
    let report_path = out_dir.join(format!("{}_report.html", project.name));
    write_outputs(&out, &project, debug.iter().any(|d| d == "history"));
    let budget = project.budget;
    let size = out.entry.len();
    let fit = match size.cmp(&budget) {
        std::cmp::Ordering::Less => format!("{} under the {budget} budget", budget - size),
        std::cmp::Ordering::Equal => format!("exactly the {budget} budget"),
        std::cmp::Ordering::Greater => format!("{} OVER the {budget} budget", size - budget),
    };
    let took = format!("Build took {:.0} s, final size {size} bytes ({fit})", began.elapsed().as_secs_f64());
    manchego::note!("{took}");
    write(&data_dir.join("build.log"), manchego::log::take().as_bytes());
    if let Some(safe_cmd) = &out.safe_cmd
        && safe_cmd.len() > budget
    {
        println!("Warning: {} is {} bytes over the budget", safe_path(&project).display(), safe_cmd.len() - budget);
    }
    if !quiet {
        println!("Wrote files to {}", out_dir.display());
        println!("Report: {}", file_url(&report_path));
    }
    println!("{took}");
    if let Some(req) = export_req {
        // a Ctrl+C that stopped the search doesn't stop the export
        manchego::search::optimizer::STOP.store(false, std::sync::atomic::Ordering::Relaxed);
        ok(export::export(&out.page, &export_cfg, &req, &manchego::search::optimizer::stopped));
    }
}

/// The build's files, into the output folder; `history`: data/history.csv too.
fn write_outputs(out: &build::Output, project: &Project, history: bool) {
    let out_dir = &project.out_dir;
    // the root holds what one runs and reads; everything else goes to data/, rewritten whole
    let data_dir = out_dir.join("data");
    if data_dir.is_dir() {
        // emptied, not deleted: an Explorer window open on it stays open
        ok(empty_dir(&data_dir));
    }
    for (name, data) in &out.templated {
        write(&data_dir.join(name), data);
    }
    for (name, data) in &out.data {
        write(&data_dir.join(name), data.as_bytes());
    }
    write(&data_dir.join("debug.html"), &out.debug_page);
    if let (true, Some(csv)) = (history, &out.history_csv) {
        write(&data_dir.join("history.csv"), csv);
        manchego::note!("Wrote {} (the search's best and current cost over the steps)", data_dir.join("history.csv").display());
    }
    write(&data_dir.join("ref_debug.html"), &out.ref_debug_page);
    let page_path = out_dir.join(format!("{}_uncompressed.html", project.name));
    let report_path = out_dir.join(format!("{}_report.html", project.name));
    write(&page_path, &out.page);
    write(&report_path, &out.report_page);
    for line in &out.report {
        manchego::note!("{line}");
    }
    manchego::note!("Wrote {} ({} bytes)", page_path.display(), out.page.len());
    manchego::note!("Wrote {}", report_path.display());
    manchego::note!("Wrote {} (the parts, debug pages, heat.md, lines.tsv, names.tsv, build.log)", data_dir.display());
    let budget = project.budget;
    let verdict = |n: usize| if n <= budget { "OK".to_string() } else { format!("{} over", n - budget) };
    let entry_path = out_dir.join(format!("{}{}", project.name, out.entry_ext));
    write(&entry_path, &out.entry);
    manchego::note!("Wrote {} ({} bytes, budget {budget}: {})", entry_path.display(), out.entry.len(), verdict(out.entry.len()));
    // the other kind of entry, from an earlier build, would no longer match the intro
    for ext in [".cmd", ".html.br"].into_iter().filter(|&e| e != out.entry_ext) {
        let _ = std::fs::remove_file(out_dir.join(format!("{}{ext}", project.name)));
    }
    // <name>_launch.cmd: serves the .html.br the way the .cmd serves itself
    let launch_path = out_dir.join(format!("{}_launch.cmd", project.name));
    if out.entry_ext == ".html.br" {
        write(&launch_path, compress::launcher(&format!("{}.html.br", project.name)).as_bytes());
        manchego::note!(
            "Wrote {} (serves {}.html.br with Content-Encoding: br and opens the browser)",
            launch_path.display(),
            project.name
        );
    } else {
        let _ = std::fs::remove_file(&launch_path);
    }
    let safe_path = safe_path(project);
    match &out.safe_cmd {
        Some(safe_cmd) => {
            write(&safe_path, safe_cmd);
            manchego::note!(
                "Wrote {} ({} bytes, budget {budget}: {}; returns to the console it was started from)",
                safe_path.display(),
                safe_cmd.len(),
                verdict(safe_cmd.len())
            );
        }
        // a stale one from an earlier cmd_safe build would no longer match the intro
        None => {
            let _ = std::fs::remove_file(&safe_path);
        }
    }
    if let Some(svg) = &out.plot {
        write(&data_dir.join("search.svg"), svg);
        manchego::note!("Wrote {} (the search's size over the steps)", data_dir.join("search.svg").display());
    }
}

/// The conservative .cmd's file, for `output.bootstrap: cmd_safe`.
fn safe_path(project: &Project) -> PathBuf {
    project.out_dir.join(format!("{}_safe.cmd", project.name))
}

/// --clean: everything in the output folder goes, the folder stays. Refused when the folder holds
/// the project file or a source file, or is a drive's root: a mistyped output.dir would delete the
/// project.
fn clean(out_dir: &Path, project: &Project) {
    let Ok(dir) = out_dir.canonicalize() else { return };
    if dir.parent().is_none() {
        fail(&format!("--clean: {} is a drive's root", out_dir.display()));
    }
    let mut inputs: Vec<PathBuf> = ok(project.files()).into_iter().map(|(p, _)| p).collect();
    inputs.extend(project.config.clone());
    for p in inputs {
        if p.canonicalize().is_ok_and(|p| p.starts_with(&dir)) {
            fail(&format!("--clean: {} holds {}, a file of the project; not deleting it", out_dir.display(), p.display()));
        }
    }
    let entries = ok(std::fs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir.display())));
    let mut n = 0;
    for entry in entries.flatten() {
        let path = entry.path();
        let is_dir = entry.file_type().is_ok_and(|t| t.is_dir());
        // data/ is emptied, not deleted: an Explorer window open on it stays open
        let r = if is_dir && entry.file_name() == "data" {
            empty_dir(&path)
        } else if is_dir {
            std::fs::remove_dir_all(&path).map_err(|e| format!("{}: {e}", path.display()))
        } else {
            std::fs::remove_file(&path).map_err(|e| format!("{}: {e}", path.display()))
        };
        ok(r.map_err(|e| format!("--clean: {e}")));
        n += 1;
    }
    manchego::note!("Cleaned {} ({n} entries)", out_dir.display());
}

/// A file's absolute file:/// URL: terminals (Windows Terminal, VS Code, mintty) open it on a
/// Ctrl+click.
fn file_url(path: &Path) -> String {
    let abs = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let s = abs.to_string_lossy().replace('\\', "/");
    let s = s.strip_prefix("//?/").unwrap_or(&s);
    let mut url = String::from("file:///");
    for b in s.trim_start_matches('/').bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b':' | b'-' | b'_' | b'.' | b'~' => url.push(b as char),
            _ => url.push_str(&format!("%{b:02X}")),
        }
    }
    url
}

/// Everything in a folder deleted, the folder kept.
fn empty_dir(dir: &Path) -> Result<(), String> {
    for entry in std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?.flatten() {
        let path = entry.path();
        let r = if entry.file_type().is_ok_and(|t| t.is_dir()) { std::fs::remove_dir_all(&path) } else { std::fs::remove_file(&path) };
        r.map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(())
}

/// The export: the project's export: section (with the command line's overrides in it), and
/// what to write (None: no export).
fn export_options(args: &Args, project: &Project) -> (ExportConfig, Option<export::Request>) {
    let c = project.export.clone();
    let dir = args.value("--export").map(PathBuf::from);
    let video = args.value("--video").map(PathBuf::from);
    let audio = args.value("--audio").map(PathBuf::from);
    let frames = args.value("--export-frames");
    if frames.is_some() && args.overrides("export.duration") {
        fail("--export.duration with --export-frames: the last frame asked for ends the run");
    }
    if audio.is_some() && dir.is_none() && video.is_none() {
        for o in ["export.duration", "export.fps", "export.width", "export.height"] {
            if args.overrides(o) {
                fail(&format!("--{o} with --audio alone: no frames are rendered, and the audio stays whole"));
            }
        }
    }
    if dir.is_none() && video.is_none() && audio.is_none() {
        let given = ["--export-frames", "--chrome"].iter().find(|o| args.value(o).is_some()).copied();
        if let Some(o) =
            given.or(["--headed", "--no-audio"].into_iter().find(|f| args.flag(f))).or(args.overrides("export.").then_some("--export.*"))
        {
            fail(&format!("{o}: export options without --export DIR, --video FILE or --audio FILE"));
        }
        return (c, None);
    }
    let frames = frames.map(|list| ok(export::parse_frames(list, c.fps)));
    let request = export::Request {
        dir,
        video,
        headed: args.flag("--headed"),
        chrome: args.value("--chrome").map(PathBuf::from),
        name: project.name.clone(),
        audio,
        no_audio: args.flag("--no-audio"),
        frames,
    };
    (c, Some(request))
}

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    if argv.iter().any(|a| a == "-h" || a == "--help") {
        println!("{USAGE}");
        return;
    }
    run(Args::parse(&argv));
}
