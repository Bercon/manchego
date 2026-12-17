//! The build: the project's sources through the shader passes, the size search and the polish to
//! the packed page and the self-extracting .cmd. `build` makes every output in memory; the
//! command line (main.rs) writes them.

use crate::api::Api;
use crate::compress;
use crate::glsl::ast::{Lang, Node};
use crate::glsl::minify::{minify_program, Program, TreeCost, PASSES};
use crate::glsl::parse::{is_io, Result};
use crate::glsl::program::{names_for, split_program, PrintMode};
use crate::page::{self, alias_candidates, alias_key, alias_loop, best_aliases, build_page, build_page_with, AliasMode, Aliases, JsNames, PageTemplate};
use crate::plot::search_plot;
use crate::project::Project;
use crate::report::{StatInfo, StatItem};
use crate::search::optimizer::{run_walks, CostFn, Options as SearchOptions, Pool, Run};
use crate::search::state::{MoveKind, SearchState};
use crate::search::{CostCache, PageCost};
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
    /// experimental.fixed_model_passes (S2): the walks cost candidates with this many Zopfli
    /// passes from a cost model fitted at each mid-walk polish; 0 off
    pub fixed_model_passes: usize,
    /// `--debug walks`: print every walk's final cost (bits) and steps, for tools/arms_bench.py
    pub walk_costs: bool,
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
            fixed_model_passes: 0,
            walk_costs: false,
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
    /// <name>_uncompressed.html: exactly the bytes Brotli compresses, so it is what the entry unpacks to
    pub page: Vec<u8>,
    pub debug_page: String,
    /// the shaders parsed and printed only, for checking that the passes keep the output
    pub ref_debug_page: String,
    /// the intro as shipped: <name>.cmd (the stream behind the bootstrap), or with no bootstrap
    /// <name>.html.br (the stream alone, compress::plain_stream)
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
    /// <name>_report.html: the page pretty printed with its original names and sizes (report/)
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
    for pin in &state.module.pins {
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
    let in_shaders = |from: &String| state.a.module_syms.iter().chain(&state.a.locals).any(|s| &s.name == from) || state.a.original.iter().any(|(_, n)| n == from);
    names.retain(|(from, to)| in_shaders(from) || !script.contains(&(from.clone(), to.clone())));
    for (from, to) in &names {
        if !short.contains(to) {
            return Err(format!("names: '{from}' -> '{to}': '{to}' is not a name the shaders may use (a reserved word, builtin or substituted letter?)"));
        }
        if !state.a.module_syms.iter().chain(&state.a.locals).any(|s| &s.name == from) && !state.a.original.iter().any(|(_, n)| n == from) {
            return Err(format!("names: '{from}': no shader or script name '{from}'"));
        }
    }
    state.pinned = Arc::new(names.into_iter().collect());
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

/// What the search found besides the state: the alias choice, the script's names and the plot's
/// data.
#[derive(Clone)]
pub struct Searched {
    aliases: Aliases,
    names: Vec<String>,
    history: Vec<(usize, usize, usize)>,
    times: Vec<f64>,
    pub polished: usize,
    seconds: f64,
    /// with several walks: the winning walk's seed (its rebuild needs only it)
    pub walk: Option<u64>,
    /// stopped by Ctrl+C: the command doesn't give this result again
    pub stopped: bool,
}

/// What every search from one start shares: the alias letter choices, the page templates and
/// the start state (its script names, kept names and local groups set up).
pub struct SearchSetup {
    choices: Vec<Aliases>,
    cost: Arc<PageCost>,
    pub start: SearchState,
}

impl SearchSetup {
    /// A cost of this setup's pages with caches of its own (the encoder could change
    /// between searches, so no costs are shared between them).
    fn fresh_cost(&self, modes: Vec<compress::Mode>, cache: bool) -> PageCost {
        PageCost {
            templates: self.cost.templates.clone(),
            script: self.cost.script.clone(),
            modes,
            cache: cache.then(CostCache::default),
            bits: false,
            fixed_model_passes: 0,
        }
    }
}

/// The size search and the polish, from `state`.
fn search(state: SearchState, src: &page::PageSources, rename: bool, clone_names: bool, o: &Options) -> Result<(SearchState, Searched)> {
    let setup = setup_search(state, src, rename, clone_names, o)?;
    let start = setup.start.clone();
    run_search(&setup, start, clone_names, o)
}

/// The search's setup from the prepared state: the alias choices, the script, the kept short
/// names and the local groups it starts from.
pub fn setup_search(mut state: SearchState, src: &page::PageSources, rename: bool, clone_names: bool, o: &Options) -> Result<SearchSetup> {
    let mut probe = state.clone();
    let (_, code, uniforms) = finish(&mut probe, true)?;
    // the letter choices worth trying, best first; the search switches between them (with no
    // aliases the minified script is another, so that is a choice only when it is the best)
    let candidates = alias_candidates(src, &code, &uniforms)?;
    let sized = candidates.len();
    let mut choices: Vec<Aliases> =
        if candidates[0].at.is_empty() { vec![Aliases::default()] } else { candidates.into_iter().filter(|a| !a.at.is_empty()).collect() };
    let script = page::script_names(src, &choices[0])?;
    choices.retain(|a| page::script_names(src, a).is_ok_and(|s| s.names == script.names));
    let script = page::reserve_loop_keys(src, script, &choices);
    if choices.len() > 1 {
        crate::note!("WebGL aliases: {} letter choices for the search (of {sized} sized)", choices.len());
    }
    let script = (!script.names.is_empty()).then_some(script);
    if let Some(s) = &script {
        crate::note!("Script: {} variables named by the search", s.names.len());
    }
    let templates = choices.iter().map(|a| PageTemplate::new(src, a, &uniforms, script.is_some())).collect::<Result<Vec<_>>>()?;
    state = state.with_script(script.clone(), choices.len());
    if let (true, Some(s)) = (clone_names, &script) {
        state.js_partners = Arc::new(crate::search::clones::js_partners(&s.template, s.names.len()));
    }
    state.init_soft();
    if state.release > 0.0 {
        crate::note!("Short names: {} kept, {:.1}% of the moves release or restore one", state.soft.len(), state.release * 100.0);
    }
    let mut cost = PageCost::new(templates, script);
    if !o.cost_cache {
        cost.cache = None;
    }
    let cost = Arc::new(cost);
    // the locals named by source name across functions, or each function's on its own:
    // whichever starts smaller (hand-written names are roles; machine-made ones may not be)
    // (clone_names: and the locals grouped by where the code repeats, search::clones)
    if (state.group_locals || clone_names) && rename && state.shader_on(MoveKind::LocalNames) {
        let mut starts: Vec<(&str, SearchState)> = Vec::new();
        if state.group_locals {
            starts.push(("by source name", state.clone()));
        }
        let mut flat = state.clone();
        flat.ungroup_locals();
        starts.push(("per function", flat));
        if clone_names {
            let mut c = state.clone();
            c.local_groups = crate::search::clones::clone_groups(&state, None);
            starts.push(("by clones", c));
        }
        let costs: Vec<usize> = crate::search::optimizer::par_map(&starts, starts.len(), |(_, s)| cost.cost(&mut s.clone()));
        let best = (0..starts.len()).min_by_key(|&i| costs[i]).unwrap();
        let line: Vec<String> = starts.iter().zip(&costs).map(|((how, _), c)| format!("{c} {how}")).collect();
        crate::note!("Local names: {}", line.join(", "));
        state = starts.swap_remove(best).1;
    }
    Ok(SearchSetup { choices, cost, start: state })
}

impl SearchSetup {
    /// The page bytes Brotli compresses for a state of this setup (for the probes).
    pub fn page(&self, state: &mut SearchState) -> Vec<u8> {
        self.cost.page(state)
    }
}

/// For the probes (src/bin/brotli_probe.rs): a project's search setup and a checkpoint's walks
/// as states of it, each checked to cost (in bits, generic mode, as the search costs) what it cost
/// when saved; a walk that doesn't is an error.
pub fn checkpoint_walks(project: &Project, path: &std::path::Path) -> Result<(SearchSetup, Vec<SearchState>, crate::search::checkpoint::Checkpoint)> {
    let mut o = Options::default();
    o.search = search_options(project);
    o.search.progress = false;
    let p = prepare(project, &o)?;
    let setup = setup_search(p.state, &p.src, p.rename, p.clone_names, &o)?;
    let c = crate::search::checkpoint::read(path)?;
    let mut states = Vec::new();
    for (k, wk) in c.walks.iter().enumerate() {
        let mut s = crate::search::checkpoint::load_state(&setup.start, &wk.state)?;
        let page = setup.page(&mut s);
        let bits = compress::bits_cost(&page, &[compress::Mode::Generic]);
        // a walk costed with a Zopfli model (experimental.fixed_model_passes) costed otherwise
        if wk.zopfli_model.is_none() && bits.div_ceil(8) != wk.cost.div_ceil(c.unit) {
            return Err(format!("{}: walk {k} costs {} bytes here, {} when saved", path.display(), bits.div_ceil(8), wk.cost.div_ceil(c.unit)));
        }
        states.push(s);
    }
    Ok((setup, states, c))
}

/// How many of the best walks the wide polish polishes: the smallest after its polish wins.
/// Walks end in different funnels, and the polish gains differ between them (docs/EXPERIMENTS.md).
const POLISH_WALKS: usize = 3;

/// One search from `state` (the setup's start, or a state an earlier search of the same setup
/// found) and the polish.
pub fn run_search(setup: &SearchSetup, state: SearchState, clone_names: bool, o: &Options) -> Result<(SearchState, Searched)> {
    let mut search_cost = setup.fresh_cost(vec![compress::Mode::Generic], o.cost_cache);
    // the search and the polish cost in bits, the stream's last byte without its padding: finer
    // than bytes, so fewer moves are neutral (docs/EXPERIMENTS.md)
    search_cost.bits = true;
    search_cost.fixed_model_passes = o.fixed_model_passes;
    let unit = 8;
    let search_cost = Arc::new(search_cost);
    // the polish costs as the search does, generic mode only (it wins on every example; the
    // final compress still tries both modes): half the Brotli runs of costing both, and the
    // search's cost itself, whose cache already holds the walks' pages
    let cost = search_cost.clone();
    if o.profile_cost {
        crate::search::profile::enable();
    }
    let pool_of = |threads: usize| Pool::new(threads, search_cost.clone(), o.search.remutate);
    let mut so = o.search.clone();
    so.clone_names = clone_names;
    so.unit = unit;
    so.checkpoints = o.checkpoints.is_some();
    // the walks' starts: the setup's start, or a checkpoint's walks (each checked to cost what
    // it cost when saved)
    let mut state = state;
    if o.resume.is_none() {
        let before = search_cost.cost(&mut state);
        let after = crate::search::polish::consistent_start(&mut state, search_cost.as_ref(), o.search.threads);
        crate::note!("Consistent start: {} to {} bytes", before.div_ceil(unit), after.div_ceil(unit));
    }
    let mut starts = vec![state];
    let mut base_step = 0;
    if let Some(path) = &o.resume {
        let c = crate::search::checkpoint::read(path)?;
        starts.clear();
        for (k, wk) in c.walks.iter().enumerate() {
            let mut s = crate::search::checkpoint::load_state(&setup.start, &wk.state)?;
            if let Some(v) = &wk.zopfli_model {
                let m = compress::ZopfliModel::from_vec(v).ok_or_else(|| format!("{}: walk {k}'s Zopfli model doesn't fit", path.display()))?;
                s.zopfli_model = Some(Arc::new(m));
            }
            let got = search_cost.cost(&mut s);
            let same = if c.unit == unit { got == wk.cost } else { got.div_ceil(unit) == wk.cost.div_ceil(c.unit) };
            if !same {
                return Err(format!(
                    "{}: walk {k} costs {} bytes here, {} when saved: another project, other settings or another version",
                    path.display(),
                    got.div_ceil(unit),
                    wk.cost.div_ceil(c.unit)
                ));
            }
            starts.push(s);
        }
        if starts.is_empty() {
            return Err(format!("{}: a checkpoint with no walks", path.display()));
        }
        base_step = c.step;
        crate::note!("Resumed from {}: {} walks at step {}", path.display(), starts.len(), c.step);
    }
    let (mut runs, mut w) = if o.polish_only {
        // the checkpoint's walks as they are, for the polish
        let runs: Vec<Run> = starts
            .into_iter()
            .map(|mut s| {
                let c = search_cost.cost(&mut s);
                Run { best: s, best_cost: c, history: vec![(0, c, c)], times: vec![0.0], steps: 0, seconds: 0.0, checkpoints: vec![], current: None }
            })
            .collect();
        let w = (0..runs.len()).min_by_key(|&i| (runs[i].best_cost, i)).unwrap();
        (runs, w)
    } else {
        run_walks(&starts, &so, &pool_of)
    };
    if let Some(dir) = &o.checkpoints {
        // the k-th checkpoint of every walk (Ctrl+C may leave walks with fewer)
        let n = runs.iter().map(|r| r.checkpoints.len()).min().unwrap_or(0);
        for k in 0..n {
            let step = base_step + runs[0].checkpoints[k].0;
            let walks = runs
                .iter()
                .enumerate()
                .map(|(i, r)| {
                    let (_, seconds, cost, s, (cur_cost, cur)) = &r.checkpoints[k];
                    let state = crate::search::checkpoint::save_state(&setup.start, s)?;
                    let zopfli_model = s.zopfli_model.as_ref().map(|m| m.to_vec());
                    let current = Some(crate::search::checkpoint::SavedCurrent { cost: *cur_cost, state: crate::search::checkpoint::save_state(&setup.start, cur)? });
                    Ok(crate::search::checkpoint::SavedWalk { seed: so.seed.wrapping_add(i as u64), cost: *cost, seconds: *seconds, state, zopfli_model, current })
                })
                .collect::<Result<Vec<_>>>()?;
            let c = crate::search::checkpoint::Checkpoint { step, unit, walks };
            crate::search::checkpoint::write(&dir.join(format!("step_{step}.json")), &c)?;
        }
        crate::note!("Checkpoints: {n} written to {}", dir.display());
    }
    // S2: a walk's best costed with the Zopfli model it last fitted; the choice of the walk, the
    // polish and the file need the encoder's own cost
    if runs.iter().any(|r| r.best.zopfli_model.is_some()) {
        for r in &mut runs {
            if r.best.zopfli_model.take().is_some() {
                r.best.page_key = None;
                r.best_cost = search_cost.cost(&mut r.best);
            }
        }
        w = (0..runs.len()).min_by_key(|&i| (runs[i].best_cost, i)).unwrap();
    }
    // bits back to bytes (rounded up: the bytes the stream takes); the walk's best by bits stays
    let bits: Vec<usize> = runs.iter().map(|r| r.best_cost).collect();
    if o.walk_costs {
        let list = |v: Vec<String>| v.join(" ");
        println!("Walk costs (bits): {}", list(bits.iter().map(|b| b.to_string()).collect()));
        println!("Walk steps: {}", list(runs.iter().map(|r| r.steps.to_string()).collect()));
    }
    for r in &mut runs {
        r.best_cost = r.best_cost.div_ceil(unit);
        for h in &mut r.history {
            *h = (h.0, h.1.div_ceil(unit), h.2.div_ceil(unit));
        }
    }
    let stopped = crate::search::optimizer::stopped();
    // the adaptive stop ended the walks early (all at one step)
    let halted = !o.polish_only && !stopped && so.adaptive_stop > 0.0 && (so.steps == 0 || runs[0].steps < so.steps);
    if halted {
        let line = format!(
            "Adaptive stop: the walks ended at step {}, the best of them having gained under {} bytes since step {} (experimental.adaptive_stop)",
            runs[0].steps,
            so.adaptive_stop,
            runs[0].steps / 2
        );
        println!("{line}");
        crate::note!("{line}");
    }
    if stopped {
        println!("Warning: the search was stopped by Ctrl+C, so its command doesn't give this result again");
        crate::note!("Warning: the search was stopped by Ctrl+C, so its command doesn't give this result again");
    }
    for line in crate::search::profile::report(runs[w].steps as u64) {
        println!("{line}");
    }
    let r = &runs[w];
    crate::note!("Search: {} -> {} bytes ({} steps, {:.0} s)", r.history[0].1, r.best_cost, r.steps, r.seconds);
    let c = search_cost.cache_stats();
    if c.lookups > 0 {
        let distinct = c.lookups - c.hits;
        crate::note!(
            "Cost cache: {} of {} pages costed before ({:.0}%; {:.0}% the parent's own), {distinct} compressed, {:.0} distinct pages/s",
            c.hits,
            c.lookups,
            100.0 * c.hits as f64 / c.lookups as f64,
            100.0 * c.parent_hits as f64 / c.lookups as f64,
            distinct as f64 / r.seconds.max(1e-9)
        );
    }
    // the wide polish polishes the best few walks (the search's best first), and the smallest
    // after its polish wins; the quick one the best walk alone
    let mut order: Vec<usize> = (0..runs.len()).collect();
    order.sort_by_key(|&i| (i != w, bits[i], i));
    let mut won: Option<(usize, usize, SearchState, Vec<crate::search::polish::Move>, Vec<usize>)> = None;
    let wide = o.search.wide_polish;
    if o.search.auto_polish {
        let line = format!(
            "Polish: wide, as the walks make {} steps or more (--no-polish: the quick polish)",
            crate::project::Steps::Count(crate::project::AUTO_WIDE_STEPS)
        );
        if o.search.progress {
            println!("{line}");
        }
        crate::note!("{line}");
    }
    for &i in order.iter().take(if wide { POLISH_WALKS } else { 1 }) {
        let mut s = runs[i].best.clone();
        let po = crate::search::polish::PolishOptions { wide, cycles: o.search.name_cycles, ..Default::default() };
        let pd = crate::search::polish::polish_with(&mut s, cost.as_ref(), o.search.threads, &po);
        let p = pd.cost;
        crate::note!("Polish of walk {i}: {} -> {} bytes", runs[i].best_cost, p.div_ceil(unit));
        if won.as_ref().is_none_or(|b| p < b.1) {
            // the last round's moves and costs: only the mildest ascent needs them
            let (ms, cs) = if o.search.mildest_ascent > 0 { pd.last.into_iter().unzip() } else { (vec![], vec![]) };
            won = Some((i, p, s, ms, cs));
        }
    }
    let (w, mut polished, mut state, last_moves, last_costs) = won.unwrap();
    if o.search.mildest_ascent > 0 {
        let last: Vec<_> = last_moves.into_iter().zip(last_costs).collect();
        let ascents = crate::search::polish::mildest_ascent(&state, polished, &last, cost.as_ref(), o.search.threads, o.search.mildest_ascent);
        for a in &ascents {
            crate::note!("Mildest ascent: {:?} +{} bits, after the quick polish {:+} bits", a.mv, a.raised - polished, a.polished as isize - polished as isize);
        }
        let better = ascents.iter().filter(|a| a.polished < polished).count();
        let same = ascents.iter().filter(|a| a.polished == polished).count();
        let best = ascents.iter().enumerate().min_by_key(|(i, a)| (a.polished, *i)).map(|(i, _)| i);
        let delta = best.map_or(0, |b| ascents[b].polished as isize - polished as isize);
        let line = format!(
            "Mildest ascent: {} least-worsening moves from {polished} bits, each quick-polished: {better} better (the best at {delta:+} bits), {same} back at the same cost, {} worse",
            ascents.len(),
            ascents.len() - better - same
        );
        println!("{line}");
        crate::note!("{line}");
        if let (true, Some(b)) = (o.search.mildest_keep, best)
            && ascents[b].polished < polished
        {
            let a = ascents.into_iter().nth(b).unwrap();
            crate::note!("Mildest ascent: kept, {polished} -> {} bits", a.polished);
            (polished, state) = (a.polished, a.state);
        }
    }
    let polished = polished.div_ceil(unit);
    let mut walk = None;
    if runs.len() > 1 {
        // after an adaptive stop the walks decided together: the rebuild runs them all
        let sizes: Vec<String> = runs.iter().map(|r| r.best_cost.to_string()).collect();
        let seed = so.seed.wrapping_add(w as u64);
        crate::note!("Walks: {} at queue {} ({} threads each): {}; the best after the polish is walk {w} (seed {seed})", runs.len(), so.queue_length, (so.threads / runs.len()).max(1), sizes.join(" "));
        walk = (!halted).then_some(seed);
    }
    let r = runs.swap_remove(w);
    crate::note!("Polish: {} -> {polished} bytes", r.best_cost);
    let searched = Searched { aliases: setup.choices[state.alias].clone(), names: cost.names(&state), history: r.history, times: r.times, polished, seconds: r.seconds, walk, stopped };
    Ok((state, searched))
}

/// The project's files for the report, each with its path from the folder they all share
/// (manchego.yaml's folder, or one above it): every file the build reads, which with the packer
/// is what a rebuild needs.
fn report_files(project: &Project, shader_lang: crate::report::Lang) -> Result<Vec<crate::report::intro::SourceFile>> {
    use crate::report::Lang as L;
    let files = project.files()?;
    let dirs: Vec<Vec<std::path::Component>> = files.iter().map(|f| f.0.parent().map_or(vec![], |p| p.components().collect())).collect();
    let common = (0..).take_while(|&k| dirs.iter().all(|d| d.len() > k && d[k] == dirs[0][k])).count();
    files
        .into_iter()
        .map(|(path, role)| {
            let label: std::path::PathBuf = path.components().skip(common).collect();
            let ext = path.extension().map_or(String::new(), |e| e.to_string_lossy().to_lowercase());
            let lang = match ext.as_str() {
                "html" | "htm" => L::Html,
                "js" | "mjs" | "json" => L::Js,
                "yaml" | "yml" => L::Yaml,
                "wgsl" => L::Wgsl,
                "glsl" | "frag" | "vert" => L::Glsl,
                _ if role.contains("shader") || role == "constants" => shader_lang,
                _ => L::Js,
            };
            Ok(crate::report::intro::SourceFile { label: label.display().to_string().replace('\\', "/"), role, lang, text: crate::project::read_text(&path)? })
        })
        .collect()
}

/// The commit the project's folder is at, `<hash>-dirty` with changes not committed (as `git
/// describe --dirty` counts them: tracked files only). None outside a git repository.
fn git_commit(dir: &std::path::Path) -> Option<String> {
    let git = |args: &[&str]| -> Option<String> {
        let out = std::process::Command::new("git").arg("-C").arg(dir).args(args).output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
    };
    let hash = git(&["rev-parse", "HEAD"])?;
    let dirty = !git(&["status", "--porcelain", "--untracked-files=no"])?.is_empty();
    Some(if dirty { format!("{hash}-dirty") } else { hash })
}

/// The search's options from the project's search: and experimental: sections (the command
/// line's overrides in them).
pub fn search_options(project: &Project) -> SearchOptions {
    let (s, x) = (&project.search, &project.experimental);
    let mut o = SearchOptions::default();
    if let Some(t) = s.threads {
        o.threads = t;
    }
    o.queue_length = s.queue;
    o.walks = s.walks.unwrap_or((o.threads / s.queue).max(1));
    o.steps = s.steps.per_walk();
    o.seed = s.seed;
    o.restart = x.restart;
    o.strains = x.strains;
    o.strain_share = x.strain_share;
    o.walk_parts = x.walk_parts;
    o.mid_polish_rounds = x.mid_polish_rounds;
    o.stagnation_polish = x.stagnation_polish;
    o.stagnation_count = x.stagnation_count;
    o.polish_slack = x.polish_slack;
    o.polish_current = x.polish_current;
    o.adaptive_stop = x.adaptive_stop;
    o.adaptive_min = x.adaptive_min;
    o.speculative = x.speculative;
    o.mildest_ascent = x.mildest_ascent;
    o.mildest_keep = x.mildest_keep;
    o.name_cycles = x.name_cycles;
    o.dont_look = x.dont_look;
    o.dont_look_bits = x.dont_look_bits;
    o.mid_polish_wide = match x.mid_polish_wide.as_str() {
        "half" => crate::search::optimizer::MidWide::Half,
        "every" => crate::search::optimizer::MidWide::Every,
        _ => crate::search::optimizer::MidWide::None,
    };
    o.wide_polish = s.polish.wide(s.steps);
    o.auto_polish = s.polish == crate::project::Polish::Auto && o.wide_polish;
    o
}

/// The command a rebuild runs: the build's own, or with several walks the winning walk alone
/// (`--seed` its seed, `--walks 1`), which gives the same page at a fraction of the cost.
pub fn rebuild_command(command: &[String], walk: Option<u64>) -> Vec<String> {
    let Some(seed) = walk else { return command.to_vec() };
    let mut out = Vec::new();
    let mut it = command.iter();
    while let Some(a) = it.next() {
        if a == "--seed" || a == "--walks" {
            it.next();
        } else {
            out.push(a.clone());
        }
    }
    out.extend(["--seed".to_string(), seed.to_string(), "--walks".to_string(), "1".to_string()]);
    out
}

/// The WebGL aliases line of the report.
fn alias_report(src: &page::PageSources, aliases: &Aliases) -> Option<String> {
    let mode = src.aliases.mode.name();
    if !src.js.contains(page::ALIAS_MARKER) {
        return (src.aliases.mode != AliasMode::Off).then(|| format!("WebGL aliases: none (the script has no {})", page::ALIAS_MARKER));
    }
    if aliases.at.is_empty() {
        return Some(format!("WebGL aliases ({mode}): none (no letter choice made the .cmd smaller)"));
    }
    let mut ms = aliases.methods.clone();
    ms.sort();
    let list: Vec<String> = ms.iter().map(|m| format!("{m}->{}", alias_key(m, &aliases.at))).collect();
    Some(format!("WebGL aliases ({mode}) {}: {}", alias_loop(&src.context, &src.aliases.loop_var, &aliases.at), list.join(", ")))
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
    let p = prepare(project, o)?;
    if o.no_search {
        return finish_build(project, o, p, None);
    }
    let Prepared { src, sources, program, rename, clone_names, state } = p;
    let (state, searched) = search(state, &src, rename, clone_names, o)?;
    finish_build(project, o, Prepared { src, sources, program, rename, clone_names, state }, Some(searched))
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
}

/// The settings of the search's moves from the project: the short name release, the local
/// group moves.
pub fn move_settings(state: &mut SearchState, project: &Project) {
    state.release = project.short_name_release;
    state.group_moves = project.local_group_moves.unwrap_or(if state.group_locals { 0.5 } else { 0.0 });
    state.letter_moves = project.letter_moves;
    state.shared_first = project.start_rules.iter().any(|r| r == "shared_first");
    state.decl_order = project.start_rules.iter().any(|r| r == "decl_order");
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
    let program = Program { lang: project.api.lang(), substituted_letters: project.substituted_letters.clone(), script_names: project.script_names()? };
    let mut tree = minify_program(&program, &sources, &passes, Some(&tree_cost), o.search.threads, o.log_passes)?;
    if project.api == Api::WebGl1 && tree.decls.iter().any(|&d| matches!(tree.node(d), Node::VarDecl { kind, .. } if is_io(kind))) {
        return Err("the shaders declare in / out variables, which are GLSL ES 3.00: set api: webgl2 in manchego.yaml".into());
    }
    tree.literal_spellings = project.literal_spellings;
    tree.glsl_es3 = project.api == Api::WebGl2;
    tree.arg_flips = project.rewrites.iter().any(|r| r == "arg_flips");
    tree.halves = project.rewrites.iter().any(|r| r == "halves");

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
        state.local_groups = crate::search::clones::clone_groups(&state, None);
    }
    set_name_alphabet(&mut state, &src, project, rename)?;
    if !src.annotations.is_empty() || !state.a.forced.is_empty() || !state.a.terms.is_empty() {
        crate::note!(
            "Annotations: {} page and script groups, {} shader #reorder groups of statements and {} of terms",
            src.annotations.groups.len(),
            state.a.forced.len(),
            state.a.terms.len()
        );
    }
    Ok(Prepared { src, sources, program, rename, clone_names, state })
}

/// opt.name_alphabet: the order of the shader names' letters. frequency: by their count on the
/// page printed with every name the search gives left out (Terser's count; the script's
/// variables left out too, the WebGL methods without aliases), most first.
fn set_name_alphabet(state: &mut SearchState, src: &page::PageSources, project: &Project, rename: bool) -> Result<()> {
    let alphabet = project.name_alphabet.as_str();
    state.module.lower_first = alphabet.ends_with("lower_first");
    if !rename || !alphabet.starts_with("frequency") {
        return Ok(());
    }
    let mut s = state.without_names();
    let code = split_program(&mut s.module, PrintMode::Fast, None)?;
    let uniforms = s.uniforms();
    let page = match build_page_with(src, &code, false, &Aliases::default(), JsNames::Holes, &uniforms, Some(&s.page_choices)) {
        Ok((_, page)) => page,
        Err(_) => build_page_with(src, &code, false, &Aliases::default(), JsNames::AsWritten, &uniforms, Some(&s.page_choices))?.1,
    };
    // the script's name holes ($MJ12$) left out
    let mut text = String::with_capacity(page.len());
    let mut rest = page.as_str();
    while let Some(at) = rest.find("$MJ") {
        text.push_str(&rest[..at]);
        let after = &rest[at + 3..];
        let digits = after.bytes().take_while(u8::is_ascii_digit).count();
        rest = if digits > 0 && after[digits..].starts_with('$') { &after[digits + 1..] } else { after };
    }
    text.push_str(rest);
    state.module.name_letters = crate::glsl::program::letters_by_count(&text);
    crate::note!("Name alphabet: {} ({alphabet})", state.module.name_letters);
    Ok(())
}

/// The build's outputs from the searched (or unsearched) state.
pub fn finish_build(project: &Project, o: &Options, p: Prepared, searched: Option<Searched>) -> Result<Output> {
    let Prepared { src, sources, program, rename, mut state, .. } = p;
    // data/, the pages
    let (pretty, code, uniforms) = finish(&mut state, rename)?;
    let ext = if program.lang == Lang::Wgsl { "wgsl" } else { "glsl" };
    let mut templated = Vec::new();
    for (k, part) in project.parts.iter().enumerate() {
        if part.file.is_none() {
            continue;
        }
        templated.push((format!("{}.{ext}", part.name), sources[k].1.clone().into_bytes()));
        templated.push((format!("{}.pretty.{ext}", part.name), pretty[k].clone().into_bytes()));
        templated.push((format!("{}.min.{ext}", part.name), code[k].clone().into_bytes()));
    }
    let (aliases, names) = match &searched {
        Some(s) => (s.aliases.clone(), s.names.clone()),
        None => (best_aliases(&src, &code, &uniforms)?, Vec::new()),
    };
    let how = if names.is_empty() { JsNames::AsWritten } else { JsNames::Given(&names) };
    let (js, page) = build_page_with(&src, &code, false, &aliases, how, &uniforms, Some(&state.page_choices))?;
    if !src.annotations.is_empty() {
        crate::js::check_parses(&js).map_err(|e| format!("the script with the annotation groups as chosen: {e}"))?;
    }
    let js_name = project.js.file_name().map_or("intro.js".into(), |n| n.to_string_lossy().into_owned());
    templated.push((js_name, js.into_bytes()));
    let debug_page = build_page_with(&src, &code, true, &aliases, JsNames::AsWritten, &uniforms, Some(&state.page_choices))?.1;
    let raw = minify_program(&program, &sources, &[], None, 1, false)?;
    let ref_code = finish(&mut SearchState::new(raw, false, false)?, false)?.1;
    let ref_debug_page = build_page(&src, &ref_code, true, &Aliases::default(), JsNames::AsWritten, &[])?.1;

    let sizes: Vec<String> = sources
        .iter()
        .enumerate()
        .filter(|(_, (_, text))| !text.is_empty())
        .map(|(k, (name, text))| format!("{name} {} -> {}", text.len(), code[k].len()))
        .collect();
    let mut report = vec![format!("Shaders minified: {} bytes", sizes.join(", "))];
    report.extend(alias_report(&src, &aliases));

    // the entry: the .cmd files, or the plain .html.br
    let bootstrapped = project.bootstrap;
    let stream = compress::compress_page(&page)?;
    let cmd = compress::bootstrap(&stream, compress::DEFAULT)?;
    let safe_cmd = project.safe.map(|script| compress::bootstrap(&stream, script)).transpose()?;
    let (entry, entry_ext) = if bootstrapped { (cmd.clone(), ".cmd") } else { (compress::plain_stream(&stream), ".html.br") };

    // <name>_report.html
    let readable = if rename {
        let mut named = state.clone();
        named.restore_names();
        Some(crate::glsl::program::split_program_entry(&mut named.module, PrintMode::Fast, None, Some("main"))?)
    } else {
        None
    };
    let part_names: Vec<String> = project.parts.iter().map(|p| p.name.clone()).collect();
    let payload = String::from_utf8(compress::page_bytes(&page)).map_err(|e| e.to_string())?;
    // the heat of the stream as written: the smaller mode, as compress_page picks it (its
    // block sizes aside)
    let heat = compress::MODES.iter().map(|&m| crate::heat::heat(payload.as_bytes(), m)).min_by_key(|h| h.stream_bytes);
    let files = report_files(project, if program.lang == Lang::Wgsl { crate::report::Lang::Wgsl } else { crate::report::Lang::Glsl })?;
    let intro = crate::report::intro::Intro {
        title: &project.title,
        src: &src,
        page: &payload,
        parts: &part_names,
        code: &code,
        readable: readable.as_deref(),
        shader_lang: if program.lang == Lang::Wgsl { crate::report::Lang::Wgsl } else { crate::report::Lang::Glsl },
        aliases: &aliases,
        js_names: how,
        uniforms: &uniforms,
        choices: &state.page_choices,
        files: &files,
        heat: heat.as_ref(),
    };
    let mut rep = crate::report::intro::intro_report(&intro)?;
    // what a rebuild needs: the files (in the report), the command and the commit
    let config = files.iter().find(|f| f.role.split(", ").any(|r| r == "project file")).map(|f| f.label.clone());
    let mut command = vec!["manchego".to_string()];
    if let Some(c) = config.as_deref().filter(|c| *c != "manchego.yaml") {
        command.push(c.to_string());
    }
    command.extend(rebuild_command(&o.command, searched.as_ref().and_then(|s| s.walk)));
    rep.project = Some(crate::report::ProjectInfo {
        config,
        command: command.join(" "),
        commit: project.config.as_deref().and_then(|c| c.parent()).and_then(|d| git_commit(if d.as_os_str().is_empty() { std::path::Path::new(".") } else { d })),
        packer: format!("manchego {}", env!("CARGO_PKG_VERSION")),
    });
    let left = project.budget as i64 - entry.len() as i64;
    let budget = StatItem::new(format!("{} B", left.abs()), if left >= 0 { "under budget" } else { "over budget" }).tone(if left >= 0 { "good" } else { "bad" });
    let entry_name = format!("{}{entry_ext}", project.name);
    if bootstrapped {
        // the bootstrap's bytes: cmd's first line (the stream's first byte is the one it replaces)
        let header = cmd.len() - (stream.len() - 1);
        rep.stat_box(
            vec![StatItem::new(format!("{} B", cmd.len()), ".cmd"), budget],
            &format!("{entry_name}, the intro: the Brotli stream behind the bootstrap; budget {} B", project.budget),
        );
        let line = String::from_utf8_lossy(&cmd[..header]).trim_end().to_string();
        let info = StatInfo {
            title: format!("The bootstrap: {header} B"),
            text: format!(
                "The .cmd's first line. A Brotli stream may start with a metadata block, which decoders skip: the                  line is one. Its first two characters are the block's header (',' which cmd ignores, then '{}',                  the block's length: {} bytes, the rest of the line padded with spaces). cmd runs the line:                  PowerShell listens on http://[::1]:9999/, opens the browser there and answers with this very file,                  sent with Content-Encoding: br. The browser's own Brotli decoder skips the metadata block, the                  command, and inflates the page. With output.bootstrap: none the build writes the stream alone as                  {}.html.br.",
                char::from(cmd[1]),
                header - 2,
                project.name
            ),
            code: line,
            // a few lines of what follows: the compressed page, to the end of the file
            tail: crate::report::binary_text(&cmd[header..(header + 180).min(cmd.len())]),
        };
        rep.stat_box(
            vec![StatItem::new(format!("{} B", stream.len() - 1), "Brotli"), StatItem::new(format!("{header} B"), "bootstrap").info(info)],
            "the .cmd's two parts: the compressed page and the command line that serves it to the browser",
        );
    } else {
        rep.stat_box(
            vec![StatItem::new(format!("{} B", entry.len()), ".br"), budget],
            &format!("{entry_name}, the intro: the Brotli stream alone, no bootstrap; budget {} B", project.budget),
        );
    }
    rep.stat_box(
        vec![
            StatItem::new(format!("{} B", payload.len()), "uncompressed"),
            StatItem::new(format!("{:.2}", payload.len() as f64 / stream.len().max(1) as f64), "ratio"),
        ],
        &format!("{}_uncompressed.html: what Brotli compresses and the browser runs; the ratio: its bytes per byte of the Brotli stream", project.name),
    );
    let how_built = match &searched {
        None => "--no-search".to_string(),
        Some(s) => {
            let steps = s.history.last().map_or(0, |h| h.0);
            let seed = s.walk.unwrap_or(o.search.seed);
            let walks = if s.walk.is_some() { format!(", the best of {} walks", o.search.walks) } else { String::new() };
            let stopped = if s.stopped { ", stopped by Ctrl+C" } else { "" };
            format!("{steps} steps, queue {}, seed {seed}{walks}{stopped}", o.search.queue_length)
        }
    };
    rep.stat_box(vec![StatItem::new(how_built, "build")], "how the names and orders were found: the winning walk's steps, queue length and seed");
    let report_page = rep.to_html();
    let data = crate::report::data::files(&rep);
    let coverage = rep.coverage.clone();
    let history_csv = searched.as_ref().map(|s| {
        let mut csv = String::from("step,seconds,best,current
");
        for (&(step, best, cur), t) in s.history.iter().zip(&s.times) {
            csv.push_str(&format!("{step},{t:.3},{best},{cur}
"));
        }
        csv
    });
    let plot = searched.map(|s| {
        let (first, last) = (s.history[0], *s.history.last().unwrap());
        let title = format!(
            "Size search (queue {}, seed {}): {} -> {} bytes in {} steps, {:.0} s",
            o.search.queue_length, s.walk.unwrap_or(o.search.seed), first.1, last.1, last.0, s.seconds
        );
        // the search's sizes are the default .cmd's, with or without a bootstrap
        let label = if bootstrapped { format!("{}.cmd", project.name) } else { format!("{}.cmd (as costed)", project.name) };
        search_plot(&s.history, s.polished, cmd.len(), &label, &title)
    });
    Ok(Output { templated, data, page: compress::page_bytes(&page), debug_page, ref_debug_page, entry, entry_ext, safe_cmd, plot, history_csv, report, report_page, coverage })
}
