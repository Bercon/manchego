//! `output.server: zip` end to end. A process has one bootstrap (compress::set_bootstrap), so these
//! builds have a test binary of their own.

use manchego::build::{Options, Output, build};
use manchego::compress::{Bootstrap, set_bootstrap};
use manchego::project::Project;
use manchego::search::optimizer::Options as SearchOptions;
use std::path::PathBuf;

/// The program's allocator (main.rs): with the system's, builds at once wait for each other's memory.
#[cfg(feature = "mimalloc")]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn zip_build(example: &str, o: &Options, overrides: &[(&str, &str)]) -> Output {
    set_bootstrap(Bootstrap::Zip);
    let mut all = vec![("output.server".to_string(), "zip".to_string())];
    all.extend(overrides.iter().map(|(k, v)| (k.to_string(), v.to_string())));
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("examples").join(example).join("manchego.yaml");
    build(&Project::load_with(&path, &all).unwrap(), o).unwrap_or_else(|e| panic!("{example}: {e}"))
}

fn no_search() -> Options {
    Options { no_search: true, log_passes: false, search: SearchOptions { threads: 4, ..SearchOptions::default() }, ..Options::default() }
}

/// What Windows' own tar.exe unpacks from the .cmd, run as the .cmd runs it.
#[cfg(windows)]
fn unpacked(cmd: &[u8]) -> Vec<u8> {
    use std::sync::atomic::{AtomicU32, Ordering};
    static N: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!("manchego_zip_{}_{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("intro.cmd"), cmd).unwrap();
    let file = std::fs::File::open(dir.join("intro.cmd")).unwrap();
    // (its exit code is 1: there is no central directory)
    std::process::Command::new(r"C:\Windows\System32\tar.exe")
        .arg("x")
        .stdin(file)
        .current_dir(&dir)
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap();
    let page = std::fs::read(dir.join(".htm")).unwrap();
    std::fs::remove_dir_all(dir).unwrap();
    page
}

/// Without a search: the short header, the page tar unpacks, and a report of PPMd's coding instead
/// of Brotli's.
#[cfg(windows)]
fn check(example: &str) {
    let out = zip_build(example, &no_search(), &[]);
    assert!(out.entry.starts_with(b"PK00&tar x<%0&PK\x03\x04"), "{:?}", String::from_utf8_lossy(&out.entry[..61]));
    assert!(unpacked(&out.entry) == out.page);
    assert!(
        out.report_page.contains(r#""packer":"PPMd""#)
            && out.report_page.contains(r#""dictionary":null"#)
            && !out.report_page.contains("Brotli heat")
    );
    let heat = &out.data.iter().find(|d| d.0 == "heat.md").unwrap().1;
    assert!(heat.contains("## By context length") && !heat.contains("Brotli"));
}

macro_rules! examples {
    ($($name:ident),*) => {$(
        #[test]
        #[cfg(windows)]
        fn $name() {
            check(stringify!($name));
        }
    )*};
}

examples!(
    core_critical, feenikslintu, fluid_dynamics_101, highway_4k, incendium, knits_n_sips, kornell_box, minimal, newton_protocol, virgo_1302
);

/// The search: the same .cmd for a seed on any number of threads, no bigger than without, and the
/// backup beside it is the same page behind the safe header, packed with Brotli.
#[test]
#[cfg(windows)]
fn searched() {
    let mut o = no_search();
    let without = zip_build("kornell_box", &o, &[]).entry.len();
    o.no_search = false;
    o.search = SearchOptions { steps: 200, walks: 3, queue_length: 1, progress: false, ..o.search };
    let out = zip_build("kornell_box", &o, &[("output.bootstrap", "cmd_safe")]);
    assert!(out.entry.len() <= without, "{} searched, {without} without", out.entry.len());
    assert!(unpacked(&out.entry) == out.page);
    let safe = out.safe_cmd.unwrap();
    assert!(safe.starts_with(b"set \"f=%~f0\"&powershell "));
    o.search.threads = 1;
    let again = zip_build("kornell_box", &o, &[]);
    assert!(again.entry == out.entry && again.safe_cmd.is_none());
}
