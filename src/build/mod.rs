//! The build: the project's sources through the shader passes, the size search and the polish to
//! the packed page and the self-extracting .cmd (search.rs, output.rs). `build` makes every output in memory; the
//! command line (main.rs) writes them.

mod output;
#[cfg(test)]
mod parts_tests;
mod search;

use output::finish_build;
pub use search::{SearchSetup, Searched, run_search, setup_search};

use crate::api::Api;
use crate::compress;
use crate::glsl::ast::Node;
use crate::glsl::minify::{PASSES, Program, TreeCost, minify_program};
use crate::glsl::parse::{Result, is_io};
use crate::glsl::program::{PrintMode, names_for, split_program};
use crate::page::{self, Aliases, JsNames, best_aliases, build_page_with};
use crate::project::{Project, Queue, SearchCost};
use crate::search::optimizer::Options as SearchOptions;
use crate::search::state::{MoveKind, SearchState};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

#[derive(Clone, Debug)]
pub struct Options {
    /// no size search: names ranked by use, source order (deterministic)
    pub no_search: bool,
    /// time each step of the search's candidates and print the profile (`--debug profile`)
    pub profile_cost: bool,
    /// the search's and the polish's costs remembered per page (search::CostCache)
    pub cost_cache: bool,
    /// log the greedy shader passes
    pub log_passes: bool,
    /// `--checkpoints DIR`: every walk's best written there every `search.checkpoint_every`
    /// steps and at the end (search::checkpoint)
    pub checkpoints: Option<std::path::PathBuf>,
    /// `--resume FILE`: the walks start from that checkpoint's walks
    pub resume: Option<std::path::PathBuf>,
    /// with resume and `--steps 0`: no walks, only the polish of the checkpoint's walks
    pub polish_only: bool,
    /// `--debug walks`: print every walk's final cost (bits) and steps, for tools/arms_bench.py
    pub walk_costs: bool,
    /// what a candidate costs (search.cost)
    pub cost: SearchCost,
    pub search: SearchOptions,
    /// the options the build was run with that matter to a rebuild (for report.html): the command
    /// line without the project file, the output folder and the export's options
    pub command: Vec<String>,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            no_search: false,
            profile_cost: false,
            cost_cache: true,
            log_passes: true,
            checkpoints: None,
            resume: None,
            polish_only: false,
            walk_costs: false,
            cost: SearchCost::Coded,
            search: SearchOptions::default(),
            command: Vec::new(),
        }
    }
}

/// Everything a build writes, and what it reports.
pub struct Output {
    /// data/: the intro's parts after the templates and the passes (file name, contents)
    pub templated: Vec<(String, Vec<u8>)>,
    /// data/: the heat map and the source map as text (report::data)
    pub data: Vec<(String, String)>,
    /// `<name>_uncompressed.html`: exactly the bytes compressed, so it is what the entry unpacks to
    pub page: Vec<u8>,
    pub debug_page: String,
    /// the shaders parsed and printed only, for checking that the passes keep the output
    pub ref_debug_page: String,
    /// the intro as shipped: `<name>.cmd` (the packed page behind the bootstrap), or with no bootstrap
    /// `<name>.html.br` (the stream alone, compress::plain_stream)
    pub entry: Vec<u8>,
    /// the entry's file name ending: ".cmd" or ".html.br"
    pub entry_ext: &'static str,
    pub safe_cmd: Option<Vec<u8>>,
    /// data/search.svg (searched builds)
    pub plot: Option<String>,
    /// the search's history as CSV (searched builds): step, seconds since the search started,
    /// the best and the current cost (the search's cost, before the polish)
    pub history_csv: Option<String>,
    /// the report printed between the pages and the .cmd: shader sizes, the WebGL aliases
    pub report: Vec<String>,
    /// `<name>_report.html`: the page pretty printed with its original names and sizes (report/)
    pub report_page: String,
    /// per region of the page: its label, its code's bytes and how many link to a source file
    pub coverage: Vec<(String, usize, usize)>,
}

/// The passes run: all but the skipped ones (the options' and the project's, each skipped once).
pub fn passes(project: &Project) -> Vec<&'static str> {
    PASSES.iter().copied().filter(|p| !project.skip.iter().any(|s| s == p)).collect()
}

/// The hand-picked names: manchego.yaml's names, then the shaders' annotations. A name is picked
/// in one of the two places: in both is an error, even when they agree.
/// Entries the script has (`script`: page::PageSources::js_named) needn't be shader names.
fn pin_names(state: &mut SearchState, project: &Project, script: &[(String, String)]) -> Result<()> {
    let mut names = project.names.clone();
    let mut kept = HashSet::new();
    let short = names_for(&state.module);
    for pin in &state.module.info.pins {
        if let Some((_, to)) = project.names.iter().find(|(from, _)| *from == pin.name) {
            let note = match &pin.to {
                Some(p) => format!("/*@NAME {p}*/"),
                None => "/*@KEEP*/".into(),
            };
            return Err(format!("names: '{}' -> '{to}' in the project file, and {note} in the shaders: pick it in one place", pin.name));
        }
        match &pin.to {
            Some(to) => names.push((pin.name.clone(), to.clone())),
            None if short.contains(&pin.name) => names.push((pin.name.clone(), pin.name.clone())),
            None => {
                kept.insert(pin.name.clone());
            }
        }
    }
    for (k, (from, to)) in names.iter().enumerate() {
        if let Some((_, other)) = names[..k].iter().find(|(f, t)| f == from && t != to) {
            return Err(format!("names: '{from}' is named both '{other}' and '{to}'"));
        }
    }
    state.kept_names = Arc::new(kept);
    if names.is_empty() {
        return Ok(());
    }
    let in_shaders = |from: &String| {
        state.a.module_syms.iter().chain(&state.a.locals).any(|s| &s.name == from) || state.a.original.iter().any(|(_, n)| n == from)
    };
    names.retain(|(from, to)| in_shaders(from) || !script.contains(&(from.clone(), to.clone())));
    for (from, to) in &names {
        if !short.contains(to) {
            return Err(format!(
                "names: '{from}' -> '{to}': '{to}' is not a name the shaders may use (a reserved word, builtin or substituted letter?)"
            ));
        }
        if !state.a.module_syms.iter().chain(&state.a.locals).any(|s| &s.name == from) && !state.a.original.iter().any(|(_, n)| n == from) {
            return Err(format!("names: '{from}': no shader or script name '{from}'"));
        }
    }
    state.pinned = Arc::new(names.into_iter().collect());
    Ok(())
}

/// What a candidate costs: search.cost, but for a ZIP, whose one coding there is costs its bits.
pub fn search_cost(project: &Project) -> SearchCost {
    if project.server == compress::Bootstrap::Zip { SearchCost::Coded } else { project.search.cost }
}

/// The search's options from the project's search: and experimental: sections (the command
/// line's overrides in them).
pub fn search_options(project: &Project, resumed: bool) -> SearchOptions {
    let (s, x) = (&project.search, &project.experimental);
    let mut o = SearchOptions::default();
    if let Some(t) = s.threads {
        o.threads = t;
    }
    let (queue, steps, auto_queue) = match (search_cost(project), s.queue) {
        // a walk a thread: many short walks and few long ones end level
        (SearchCost::Coded, Queue::Auto) => (1, s.steps, None),
        _ => s.queue.resolve(s.steps, !resumed),
    };
    o.queue_length = queue;
    o.auto_queue = auto_queue;
    o.walks = s.walks.unwrap_or((o.threads / queue).max(1));
    o.steps = steps.per_walk();
    o.seed = s.seed;
    o.restart = x.restart;
    o.strains = x.strains;
    o.strain_share = x.strain_share;
    o.mid_letters = x.mid_polish_letters;
    o.wide_polish = s.polish.wide(s.steps);
    o.auto_polish = s.polish == crate::project::Polish::Auto && o.wide_polish;
    o.early_stop = s.early_stop;
    o.mildest_ascent =
        s.mildest_ascent.unwrap_or(if o.wide_polish { crate::project::MILDEST_ASCENT_WIDE } else { crate::project::MILDEST_ASCENT });
    o
}

/// The kinds of the script's own sites the search makes: all of them but those `search_off`
/// turns off for every language or for `js`.
pub fn script_site_kinds(search_off: &[String]) -> Result<Vec<crate::annotations::SiteKind>> {
    use crate::annotations::SiteKind as S;
    let mut kinds = vec![S::Statements, S::Decls, S::Operands, S::Commas, S::Choices, S::Keys];
    for key in search_off {
        let (lang, kind) = MoveKind::from_off_key(key)?;
        if lang.is_none_or(|l| l == "js") {
            kinds.retain(|&k| MoveKind::of_site(k) != kind);
        }
    }
    Ok(kinds)
}

/// The whole build of `project`.
pub fn build(project: &Project, o: &Options) -> Result<Output> {
    let mut p = prepare(project, o)?;
    if o.no_search {
        if project.server == compress::Bootstrap::Zip {
            end_line(&mut p, o)?;
        }
        return finish_build(project, o, p, None);
    }
    let Prepared { src, sources, program, rename, clone_names, state, .. } = p;
    let (state, searched) = search::search(state, &src, rename, clone_names, o)?;
    finish_build(project, o, Prepared { src, sources, program, rename, clone_names, state, aliases: None }, Some(searched))
}

/// Without a search: a page near the state's that gets a ZIP .cmd's short header, as
/// search::coded's end_line finds for a searched one: 1 page in 256 has the CRC for it, so a few
/// random moves are tried until some do, and the smallest is taken if it is smaller.
fn end_line(p: &mut Prepared, o: &Options) -> Result<()> {
    const TRIES: u64 = 1 << 12;
    let page_of = |s: &SearchState, aliases: Option<&Aliases>| -> Result<(Vec<u8>, Aliases)> {
        let mut s = s.clone();
        let (_, code, uniforms) = finish(&mut s, p.rename)?;
        let aliases = aliases.map_or_else(|| best_aliases(&p.src, &code, &uniforms), |a| Ok(a.clone()))?;
        let page = build_page_with(&p.src, &code, false, &aliases, JsNames::AsWritten, &uniforms, Some(&s.page_choices))?.1;
        Ok((compress::page_bytes(&page), aliases))
    };
    let (page, aliases) = page_of(&p.state, None)?;
    let (file, header) = crate::zip::cmd(&page)?;
    if header == crate::zip::HEADER {
        return Ok(());
    }
    let seeds: Vec<u64> = (0..TRIES).collect();
    let tried = crate::search::optimizer::par_map(&seeds, o.search.threads, |&i| {
        let mut rand = crate::rng::Rng::new((i + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let mut s = p.state.clone();
        for _ in 0..=i % 8 {
            s.mutate(&mut rand);
        }
        // (a page that doesn't build is one try less)
        let page = page_of(&s, Some(&aliases)).ok().filter(|(page, _)| crate::zip::ends_line(page))?.0;
        Some((crate::zip::bits_cost(&page), s, page))
    });
    let mut tried: Vec<_> = tried.into_iter().flatten().collect();
    tried.sort_by_key(|t| t.0);
    let short = tried.into_iter().find_map(|(_, s, page)| {
        crate::zip::cmd(&page).ok().filter(|c| c.1 == crate::zip::HEADER && c.0.len() < file.len()).map(|c| (s, c.0.len()))
    });
    if let Some((state, size)) = short {
        crate::note!("ZIP: a page with the short header, {size} bytes instead of {}", file.len());
        (p.state, p.aliases) = (state, Some(aliases));
    }
    Ok(())
}

/// The code to write: (pretty code with the original names of renamed functions and structs above
/// them, minified code (round-trip checked), uniforms (original, new)).
pub fn finish(state: &mut SearchState, rename: bool) -> Result<(Vec<String>, Vec<String>, Vec<(String, String)>)> {
    if rename {
        state.verify()?;
    } else {
        state.restore_names();
    }
    let m = &state.module;
    let comments: HashMap<_, String> = state
        .a
        .labels
        .iter()
        .filter(|(d, name)| m.name(*d) != Some(name.as_str()))
        .map(|(d, name)| (*d, if name.starts_with("main_") { "main".to_string() } else { name.clone() }))
        .collect();
    // (not renamed: the names as written, a `$name` becoming its name)
    let uniforms = state.uniforms();
    let pretty = split_program(&mut state.module, PrintMode::Pretty, Some(&comments))?;
    let code = split_program(&mut state.module, PrintMode::Checked, None)?;
    Ok((pretty, code, uniforms))
}

/// A build up to its search: the sources through the shader passes to the search's start state.
#[derive(Clone)]
pub struct Prepared {
    pub src: page::PageSources,
    sources: Vec<(String, String)>,
    program: Program,
    pub rename: bool,
    pub clone_names: bool,
    pub state: SearchState,
    /// the alias choice to take without a search; None: the best for the page
    aliases: Option<Aliases>,
}

/// The settings of the search's moves from the project: the short name release, the local
/// group moves.
fn move_settings(state: &mut SearchState, project: &Project) {
    state.release = project.short_name_release;
    state.group_moves = project.local_group_moves.unwrap_or(if state.group_locals { 0.5 } else { 0.0 });
    state.letter_moves = project.letter_moves;
}

pub fn prepare(project: &Project, o: &Options) -> Result<Prepared> {
    let passes = passes(project);
    let rename = passes.contains(&"rename");
    let mut src = project.page_sources()?;
    if !page::sniffs_as_html(&src.html) {
        return Err(format!(
            "{}: the page must start with a tag such as <html>, <body>, <p> or <script>: the .cmd serves it \
             without a Content-Type, and a browser shows a page that starts with anything else as plain text",
            project.html.display()
        ));
    }
    let sources = project.sources()?;

    // the shader passes
    let mut tree_cost = TreeCost::new(&src)?;
    tree_cost.rename = rename;
    tree_cost.grouped_locals = project.group_local_names;
    let program = Program {
        lang: project.api.lang(),
        substituted_letters: project.substituted_letters.clone(),
        script_names: project.script_names()?,
    };
    let mut tree = minify_program(&program, &sources, &passes, Some(&tree_cost), o.search.threads, o.log_passes)?;
    if project.api == Api::WebGl1 {
        for &d in &tree.decls {
            let what = match tree.node(d) {
                Node::VarDecl { kind, .. } if is_io(kind) => "in / out variables",
                Node::UniformBlock { .. } => "uniform blocks",
                _ => continue,
            };
            return Err(format!("the shaders declare {what}, which are GLSL ES 3.00: set api: webgl2 in manchego.yaml"));
        }
    }
    tree.literal_spellings = project.literal_spellings;
    tree.glsl_es3 = project.api == Api::WebGl2;

    // the compressor's options: those whose page (shaders as the passes left them) is smallest
    if src.minify && project.js_compress_variants {
        let mut s = SearchState::new(tree.clone(), false, true)?;
        if !rename {
            s.configure(&[], false)?;
        }
        s.apply_names();
        let code = split_program(&mut s.module, PrintMode::Checked, None)?;
        let sizes = src.pick_js_variant(&code, &s.uniforms(), &[compress::Mode::Generic])?;
        if sizes.iter().any(|&s| s != sizes[0]) {
            let all: Vec<String> = crate::js::VARIANTS.iter().zip(&sizes).map(|((n, ..), s)| format!("{n} {s}")).collect();
            crate::note!("Script compressor: {} (the unsearched page: {})", crate::js::VARIANTS[src.js_variant].0, all.join(", "));
        }
    }
    // the script's own sites, of the kinds the search makes there (none without a search)
    if !o.no_search {
        let opts = crate::js_sites::SiteOptions {
            kinds: script_site_kinds(&project.search_off)?,
            pure_calls: project.js_pure_calls.clone(),
            literal_spellings: project.literal_spellings,
            webgl2: project.api == Api::WebGl2,
            html_names: src.html_names.clone(),
        };
        src.find_script_sites(opts)?;
    }

    // the search state
    let mut state = SearchState::new(tree, !o.no_search, true)?.with_annotations(&src.annotations);
    state.configure(&project.search_off, rename)?;
    state.keep_short = project.keep_short_names;
    state.group_locals = project.group_local_names;
    move_settings(&mut state, project);
    pin_names(&mut state, project, &src.js_named)?;
    if !state.group_locals {
        state.ungroup_locals();
    }
    let clone_names = project.clone_names && rename && state.shader_on(MoveKind::LocalNames);
    if clone_names && o.no_search {
        // no search, no costs: the clone grouping as it is
        state.local_groups = Arc::new(crate::search::clones::clone_groups(&state, None));
    }
    if !src.annotations.is_empty() || !state.a.forced.is_empty() || !state.a.terms.is_empty() {
        crate::note!(
            "Annotations: {} page and script groups, {} shader reorder groups of statements and {} of terms",
            src.annotations.groups.len(),
            state.a.forced.len(),
            state.a.terms.len()
        );
    }
    Ok(Prepared { src, sources, program, rename, clone_names, state, aliases: None })
}
