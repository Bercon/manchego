//! The project file (manchego.yaml): where an intro's sources are, how its shader parts are put
//! together, the tokens to fill in and where the output goes. Everything intro-specific is here;
//! the rest of the packer only sees the page sources and the shader parts.
//!
//!   config     the two files as written: sections, defaults, value types
//!   overrides  the command line's settings put in before the file is read
//!   values     constants, tokens and their expressions
//!   yaml       YAML text read into those types
//!   sources    the source files read, includes in place, tokens filled in
//!
//! manchego.template.yaml lists every key with its default and what it does (a test checks it
//! against `Config`). The file is strict: an unknown key, a key twice, a setting the build would
//! not use, a constant nothing uses or a token the sources don't have is an error.

mod config;
mod overrides;
mod sources;
#[cfg(test)]
mod tests;
mod values;
mod yaml;

pub use config::{
    AUTO_QUEUE_LONG, AUTO_QUEUE_STEPS, AUTO_WIDE_STEPS, ExperimentalConfig, ExportClock, ExportConfig, ExportStart, ExportType,
    MILDEST_ASCENT, MILDEST_ASCENT_WIDE, MidPolishLetters, Polish, Queue, SearchConfig, SearchCost, Steps,
};
pub use sources::read_text;
pub use values::float_repr;
pub use yaml::from_yaml;

use crate::api::Api;
use crate::glsl::minify::PASSES;
use crate::glsl::parse::Result;
use crate::page::{AliasConfig, AliasLetters, AliasMode};
use crate::search::state::MoveKind;
use config::{AliasesConfig, Config, Ordered};
use overrides::apply_overrides;
use serde_json::Value;
use std::path::{Path, PathBuf};
use values::{Values, word};

/// A shader part: its file, with the files it includes (`/*@INCLUDE "file"*/`) put in place
/// (None: a common part the project doesn't have).
#[derive(Clone, Debug, Default)]
pub struct Part {
    pub name: String,
    pub file: Option<PathBuf>,
}

#[derive(Clone, Debug)]
pub struct Project {
    pub api: Api,
    pub html: PathBuf,
    /// the script parts, in the page's order: each one's name (`CODE_<NAME>` in the page marks where it goes)
    /// and file
    pub js: Vec<(String, PathBuf)>,
    /// manchego.yaml itself (None: made from a Config in memory)
    pub config: Option<PathBuf>,
    /// parameters.yaml
    pub parameters: Option<PathBuf>,
    /// the files constants read a #define from
    pub constant_files: Vec<PathBuf>,
    pub constants: Vec<(String, f64)>,
    /// common (in front of every program; may be empty), then the programs (fragment shaders)
    pub parts: Vec<Part>,
    /// the tokens as the shader parts get them (GLSL floats; WGSL as JavaScript writes numbers),
    /// longest first
    pub shader_tokens: Vec<(String, String)>,
    /// letters the script replaces in the shader text at run time (ModuleInfo::substituted_letters)
    pub substituted_letters: String,
    /// shader passes not run ("rename" keeps the names)
    pub skip: Vec<String>,
    /// search moves not made (search::state::MoveKind::key)
    pub search_off: Vec<String>,
    /// squeeze the markup's spaces (page::squeeze_html)
    pub html_minify: bool,
    /// shader and script names one letter long as written keep it
    pub keep_short_names: bool,
    /// with keep_short_names: the share of the search's moves that release one of those names
    /// to the search or give it back (0: they stay)
    pub short_name_release: f64,
    /// the search renames the undeclared globals the script assigns
    pub js_rename_globals: bool,
    /// the script's top-level var, let and const lose their keyword
    pub js_drop_top_level_vars: bool,
    /// local names grouped by source name across functions
    pub group_local_names: bool,
    /// the share of the local name moves that split or join groups (None: 0.5 with
    /// group_local_names, else 0)
    pub local_group_moves: Option<f64>,
    /// local names grouped by where the code repeats (search::clones)
    pub clone_names: bool,
    /// literal spellings as search choices
    pub literal_spellings: bool,
    /// spaces and zeros put in where they make the found page smaller (crate::spare)
    pub spare_bytes: bool,
    /// the weight of the moves that trade two one-letter shader names' letters, and whether the
    /// polish makes them (0: off)
    pub letter_moves: f64,
    /// shader names picked by hand (source name -> name)
    pub names: Vec<(String, String)>,
    /// the same tokens as the script gets them (JavaScript numbers), longest first
    pub js_tokens: Vec<(String, String)>,
    pub webgl_context: String,
    pub js_minify: bool,
    /// functions and methods the script's statement runs take as only reading (js_sites)
    pub js_pure_calls: Vec<String>,
    /// try Oxc's option sets (js::VARIANTS) and keep the one whose script compresses smallest
    pub js_compress_variants: bool,
    pub aliases: AliasConfig,
    pub out_dir: PathBuf,
    /// the output files' name: `<name>.cmd`, `<name>_report.html`, ...
    pub name: String,
    /// the intro's name as the report shows it (output.title, else the name)
    pub title: String,
    /// the entry: `<name>.cmd` behind the bootstrap (true), or the bare stream as `<name>.html.br`
    pub bootstrap: bool,
    /// also `<name>_safe.cmd`, the page behind Bootstrap::Safe's header
    pub safe: bool,
    /// how the .cmd serves itself; the search's sizes are its .cmd's
    pub server: crate::compress::Bootstrap,
    pub search: SearchConfig,
    pub experimental: ExperimentalConfig,
    pub budget: usize,
    /// Brotli's quality-11 effort (compress::Encoder)
    pub brotli: crate::compress::Encoder,
    pub export: ExportConfig,
}

/// No item twice, and `check` passes each.
fn unique_list(key: &str, items: &[String], check: impl Fn(&str) -> Result<()>) -> Result<()> {
    for (k, item) in items.iter().enumerate() {
        check(item)?;
        if items[..k].contains(item) {
            return Err(format!("{key}: '{item}' twice"));
        }
    }
    Ok(())
}

fn js_ident(s: &str) -> bool {
    s.bytes().next().is_some_and(|b| b.is_ascii_alphabetic() || b == b'_' || b == b'$')
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'$')
}

impl Project {
    /// Read a project file; paths in it are relative to its folder.
    pub fn load(path: &Path) -> Result<Project> {
        Project::load_with(path, &[])
    }

    /// A project file with the command line's overrides (`--opt.js.minify false`: path, value)
    /// put in before it is read (apply_overrides).
    pub fn load_with(path: &Path, overrides: &[(String, String)]) -> Result<Project> {
        let mut doc: Value = from_yaml(&read_text(path)?).map_err(|e| format!("{}: {e}", path.display()))?;
        if doc.is_null() {
            doc = Value::Object(Default::default());
        }
        apply_overrides(&mut doc, overrides)?;
        let cfg: Config = serde_json::from_value(doc).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut p = Project::from_config(cfg, path.parent().unwrap_or(Path::new("."))).map_err(|e| format!("{}: {e}", path.display()))?;
        p.config = Some(path.to_path_buf());
        Ok(p)
    }

    /// The project of a Config whose paths are relative to `root`; every setting checked.
    fn from_config(cfg: Config, root: &Path) -> Result<Project> {
        let api = Api::parse(&cfg.api)?;
        let parameters = cfg.parameters.as_ref().map(|p| root.join(p));
        let Values { constants, constant_files, shader_tokens, js_tokens } = Values::load(parameters.as_deref(), root, api)?;
        let parts = shader_parts(&cfg.shaders, root)?;
        let (src, opt) = (&cfg.source, &cfg.opt);
        if cfg.js.0.is_empty() {
            return Err("js: no script part (part name: its file)".into());
        }
        for (name, file) in &cfg.js.0 {
            if !part_name(name) {
                return Err(format!("js.{name}: part names are lowercase letters, digits and _"));
            }
            if file.is_empty() {
                return Err(format!("js.{name}: no file"));
            }
        }
        if !src.substituted_letters.chars().all(|c| c.is_ascii_alphabetic()) {
            return Err(format!("source.substituted_letters '{}': letters", src.substituted_letters));
        }
        let mut aliases = alias_config(&opt.webgl_aliases)?;
        if api == Api::WebGpu {
            if opt.webgl_aliases != AliasesConfig::default() {
                return Err("opt.webgl_aliases: not for api: webgpu".into());
            }
            aliases.mode = AliasMode::Off;
        }
        if !js_ident(&src.webgl_context) {
            return Err(format!("source.webgl_context: '{}' is not a JavaScript name", src.webgl_context));
        }
        unique_list("opt.skip_passes", &opt.skip_passes, |s| match PASSES.contains(&s) {
            true => Ok(()),
            false => Err(format!("opt.skip_passes: '{s}' is none of {}", PASSES.join(", "))),
        })?;
        unique_list("opt.skip_moves", &opt.skip_moves, |s| MoveKind::from_off_key(s).map(|_| ()))?;
        if let Some((from, to)) = src.names.0.iter().find(|(f, t)| !word_name(f) || !word_name(t)) {
            return Err(format!("source.names: '{from}': '{to}': names are letters, digits and _"));
        }
        if cfg.output.name.is_empty() || cfg.output.name.contains(['/', '\\']) {
            return Err(format!("output.name '{}': a file name", cfg.output.name));
        }
        let (bootstrap, safe) = match cfg.output.bootstrap.as_str() {
            "cmd" => (true, false),
            "cmd_safe" => (true, true),
            "none" => (false, false),
            x => return Err(format!("output.bootstrap '{x}': cmd, cmd_safe or none")),
        };
        let server = crate::compress::Bootstrap::parse(&cfg.output.server)
            .ok_or_else(|| format!("output.server '{}': tcp, tcp_firefox, http, safe or zip", cfg.output.server))?;
        if server == crate::compress::Bootstrap::Zip && cfg.output.bootstrap == "none" {
            return Err("output.bootstrap 'none' writes the page's Brotli stream alone, and output.server 'zip' packs the page with PPMd: pick another server".into());
        }
        if cfg.budget == 0 {
            return Err("budget: more than 0 bytes".into());
        }
        let search = &cfg.search;
        if search.queue == Queue::Count(0) || search.walks == Some(0) || search.threads == Some(0) {
            return Err("search: queue, walks and threads are at least 1".into());
        }
        let x = &cfg.experimental;
        if x.strains > 0 && x.restart == 0 {
            return Err("experimental.strains: only with experimental.restart".into());
        }
        if !(0.0..=1.0).contains(&x.strain_share) {
            return Err(format!("experimental.strain_share {}: 0 (1 / strains) up to 1", x.strain_share));
        }
        cfg.export.check()?;
        cfg.brotli.check()?;
        let js = cfg.js.0.iter().map(|(name, file)| (name.clone(), root.join(file))).collect();
        let (src, opt) = (cfg.source, cfg.opt);
        Ok(Project {
            api,
            html: root.join(&cfg.html),
            js,
            config: None,
            parameters,
            constant_files,
            constants,
            parts,
            shader_tokens,
            substituted_letters: src.substituted_letters,
            skip: opt.skip_passes,
            search_off: opt.skip_moves,
            html_minify: opt.html.minify,
            keep_short_names: opt.keep_short_names,
            js_rename_globals: opt.js.rename_globals,
            js_drop_top_level_vars: opt.js.drop_top_level_vars,
            short_name_release: check_release(opt.short_name_release, opt.keep_short_names, "opt.short_name_release")?,
            group_local_names: opt.group_local_names,
            local_group_moves: opt.local_group_moves.map(|x| check_share(x, "opt.local_group_moves")).transpose()?,
            clone_names: opt.clone_names,
            literal_spellings: opt.literal_spellings,
            spare_bytes: opt.spare_bytes,
            letter_moves: check_weight(opt.letter_moves, "opt.letter_moves")?,
            names: src.names.0,
            js_tokens,
            webgl_context: src.webgl_context,
            js_minify: opt.js.minify,
            js_pure_calls: src.js_pure_calls,
            js_compress_variants: opt.js.compress_variants,
            aliases,
            out_dir: root.join(&cfg.output.dir),
            title: if cfg.output.title.is_empty() { cfg.output.name.clone() } else { cfg.output.title },
            name: cfg.output.name,
            bootstrap,
            server,
            safe,
            search: cfg.search,
            experimental: cfg.experimental,
            budget: cfg.budget,
            brotli: cfg.brotli,
            export: cfg.export,
        })
    }
}

/// The shader parts in the order the page gets them: common (its file None without one), then the
/// programs.
fn shader_parts(shaders: &Ordered<String>, root: &Path) -> Result<Vec<Part>> {
    let part = |name: &str, file: &str| -> Result<Part> {
        if file.is_empty() {
            return Err(format!("shaders.{name}: no file"));
        }
        Ok(Part { name: name.into(), file: Some(root.join(file)) })
    };
    let mut parts = vec![match shaders.0.iter().find(|(n, _)| n == "common") {
        Some((_, s)) => part("common", s)?,
        None => Part { name: "common".into(), file: None },
    }];
    for (name, s) in shaders.0.iter().filter(|(n, _)| n != "common") {
        if !part_name(name) {
            return Err(format!("shaders.{name}: part names are lowercase letters, digits and _"));
        }
        parts.push(part(name, s)?);
    }
    if parts.len() < 2 {
        return Err("shaders: no program (a part other than common)".into());
    }
    Ok(parts)
}

/// A part's name: lowercase letters, digits and _.
fn part_name(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// A shader name: letters, digits and _.
fn word_name(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(word)
}

/// webgl_aliases: the mode, the letters (2, 3 or auto) and the loop variable.
fn alias_config(c: &AliasesConfig) -> Result<AliasConfig> {
    let letters = match &c.letters {
        Value::Number(n) => n.to_string(),
        Value::String(s) if s == "auto" => s.clone(),
        _ => return Err("webgl_aliases.letters: 2, 3 or auto".into()),
    };
    if !js_ident(&c.loop_var) {
        return Err(format!("webgl_aliases.loop_var: '{}' is not a JavaScript name", c.loop_var));
    }
    if c.candidates == 0 {
        return Err("webgl_aliases.candidates: at least 1".into());
    }
    Ok(AliasConfig {
        mode: AliasMode::parse(&c.mode)?,
        letters: AliasLetters::parse(&letters)?,
        loop_var: c.loop_var.clone(),
        candidates: c.candidates,
    })
}

/// A short_name_release value: a share of the moves, under 1, and only with keep_short_names.
fn check_release(x: f64, keep_short: bool, what: &str) -> Result<f64> {
    if !(0.0..1.0).contains(&x) {
        return Err(format!("{what}: {x} is not a share of the moves (0 up to, not including, 1)"));
    }
    if x > 0.0 && !keep_short {
        return Err(format!("{what}: {x} without keep_short_names: true releases nothing"));
    }
    Ok(x)
}

/// A move kind's weight: 0 (off) or more.
fn check_weight(x: f64, what: &str) -> Result<f64> {
    if !(x.is_finite() && x >= 0.0) {
        return Err(format!("{what}: {x}: a move weight, 0 (off) or more"));
    }
    Ok(x)
}

/// A share of moves: 0 to 1.
fn check_share(x: f64, what: &str) -> Result<f64> {
    if !(0.0..=1.0).contains(&x) {
        return Err(format!("{what}: {x}: a share of the moves, 0 to 1"));
    }
    Ok(x)
}
