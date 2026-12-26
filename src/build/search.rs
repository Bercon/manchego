//! The build's size search: its setup from the prepared state, the walks or the search at the final
//! coding, the polish, and the checkpoints.

use super::{Options, finish};
use crate::compress;
use crate::glsl::parse::Result;
use crate::page::{self, Aliases, PageTemplate, alias_candidates};
use crate::project::{AUTO_QUEUE_LONG, AUTO_QUEUE_STEPS, AUTO_WIDE_STEPS, SearchCost, Steps};
use crate::search::optimizer::{CostFn, Options as SearchOptions, Pool, Run, announce_walks, run_walks};
use crate::search::polish::{Move, mildest_ascent, polish_last};
use crate::search::state::{MoveKind, SearchState};
use crate::search::{CostCache, PageCost, checkpoint};
use std::path::Path;
use std::sync::Arc;

/// What the search found besides the state: the alias choice, the script's names and the plot's
/// data.
#[derive(Clone)]
pub struct Searched {
    pub(super) aliases: Aliases,
    pub(super) names: Vec<String>,
    pub(super) history: Vec<(usize, usize, usize)>,
    pub(super) times: Vec<f64>,
    pub(super) polished: usize,
    pub(super) seconds: f64,
    /// with several walks: the winning walk's seed (its rebuild needs only it)
    pub(super) walk: Option<u64>,
    /// the coding of the page the search ended with (search.cost coded), for the written file
    pub(super) coding: Option<crate::recode::Coding>,
}

/// What every search from one start shares: the alias letter choices, the page templates and
/// the start state (its script names, kept names and local groups set up).
pub struct SearchSetup {
    choices: Vec<Aliases>,
    pub(crate) cost: Arc<PageCost>,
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
            early_stop: 0,
            order: Default::default(),
        }
    }
}

/// The size search and the polish, from `state`.
pub(super) fn search(
    state: SearchState,
    src: &page::PageSources,
    rename: bool,
    clone_names: bool,
    o: &Options,
) -> Result<(SearchState, Searched)> {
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
    if !state.a.links.is_empty() {
        crate::note!(
            "Locals the search may replace by their value: {}, {} uses",
            state.a.links.len(),
            state.a.links.iter().map(|l| l.uses.len()).sum::<usize>()
        );
    }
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
            c.local_groups = Arc::new(crate::search::clones::clone_groups(&state, None));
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

/// The search and the polish cost in bits, the stream's last byte without its padding: finer than
/// bytes, so fewer moves are neutral. This many are a byte.
const UNIT: usize = 8;

/// How many of the best walks the wide polish polishes: the smallest after its polish wins.
/// Walks end in different funnels, and the polish gains differ between them.
const POLISH_WALKS: usize = 3;

/// One search from `state` (the setup's start, or a state an earlier search of the same setup
/// found) and the polish.
pub fn run_search(setup: &SearchSetup, state: SearchState, clone_names: bool, o: &Options) -> Result<(SearchState, Searched)> {
    let mut search_cost = setup.fresh_cost(vec![compress::Mode::Generic], o.cost_cache);
    search_cost.bits = true;
    search_cost.early_stop = o.search.early_stop;
    let search_cost = Arc::new(search_cost);
    if o.profile_cost {
        crate::search::profile::enable();
    }
    let pool_of = |threads: usize| Pool::new(threads, search_cost.clone(), o.search.remutate);
    if let (Some(asked), SearchCost::Brotli) = (o.search.auto_queue, o.cost) {
        let line = format!(
            "Search: {} at queue {}, {} steps each: builds of {} steps or fewer do better so in about the same time (--queue {}: {} walks of {} steps)",
            if o.search.walks == 1 { "1 walk".to_string() } else { format!("{} walks", o.search.walks) },
            o.search.queue_length,
            Steps::Count(o.search.steps),
            Steps::Count(AUTO_QUEUE_STEPS),
            AUTO_QUEUE_LONG,
            (o.search.threads / AUTO_QUEUE_LONG).max(1),
            Steps::Count(asked)
        );
        say(&line, o);
    }
    let mut so = o.search.clone();
    so.clone_names = clone_names;
    so.unit = UNIT;
    so.checkpoints = o.checkpoints.is_some();
    // the walks' starts: the setup's start, or a checkpoint's walks
    let mut state = state;
    if o.resume.is_none() {
        let before = search_cost.cost(&mut state);
        let after = crate::search::polish::consistent_start(&mut state, search_cost.as_ref(), o.search.threads);
        crate::note!("Consistent start: {} to {} bytes", before.div_ceil(UNIT), after.div_ceil(UNIT));
    }
    let (starts, base_step) = match &o.resume {
        Some(path) => checkpoint_starts(setup, path, &search_cost)?,
        None => (vec![state], 0),
    };
    // (a page too long for a coding of ours is nowhere near an intro's)
    let zip = compress::bootstrap_in_use() == compress::Bootstrap::Zip;
    if zip || o.cost == SearchCost::Coded && starts.iter().all(|s| search_cost.page(&mut s.clone()).len() <= crate::recode::LONGEST) {
        return coded_search(setup, starts, base_step, &search_cost, &so, o);
    }
    let (mut runs, w) = if o.polish_only {
        // the checkpoint's walks as they are, for the polish
        let runs: Vec<Run> = starts
            .into_iter()
            .map(|mut s| {
                let c = search_cost.cost(&mut s);
                Run { best: s, best_cost: c, history: vec![(0, c, c)], times: vec![0.0], steps: 0, seconds: 0.0, checkpoints: vec![] }
            })
            .collect();
        let w = (0..runs.len()).min_by_key(|&i| (runs[i].best_cost, i)).unwrap();
        (runs, w)
    } else {
        announce_walks(&so);
        run_walks(&starts, &so, &pool_of)
    };
    write_checkpoints(setup, &runs, base_step, &so, o)?;
    // bits back to bytes (rounded up: the bytes the stream takes); the walk's best by bits stays
    let bits: Vec<usize> = runs.iter().map(|r| r.best_cost).collect();
    if o.walk_costs {
        let list = |v: Vec<String>| v.join(" ");
        println!("Walk costs (bits): {}", list(bits.iter().map(|b| b.to_string()).collect()));
        println!("Walk steps: {}", list(runs.iter().map(|r| r.steps.to_string()).collect()));
    }
    for r in &mut runs {
        r.best_cost = r.best_cost.div_ceil(UNIT);
        for h in &mut r.history {
            *h = (h.0, h.1.div_ceil(UNIT), h.2.div_ceil(UNIT));
        }
    }
    warn_if_stopped();
    for line in crate::search::profile::report(runs[w].steps as u64) {
        println!("{line}");
    }
    let r = &runs[w];
    crate::note!("Search: {} -> {} bytes ({} steps, {:.0} s)", r.history[0].1, r.best_cost, r.steps, r.seconds);
    let c = search_cost.cache_stats();
    if c.lookups > 0 {
        let distinct = c.lookups - c.hits;
        crate::note!(
            "Cost cache: {} of {} pages costed before ({:.0}%; {:.0}% the parent's own), {distinct} compressed ({} stopped early, {:.0}%), {:.0} distinct pages/s",
            c.hits,
            c.lookups,
            100.0 * c.hits as f64 / c.lookups as f64,
            100.0 * c.parent_hits as f64 / c.lookups as f64,
            c.stopped,
            100.0 * c.stopped as f64 / distinct.max(1) as f64,
            distinct as f64 / r.seconds.max(1e-9)
        );
    }
    let (w, polished, state) = polish_walks(&runs, w, &bits, &search_cost, o);
    let mut walk = None;
    if runs.len() > 1 {
        let sizes: Vec<String> = runs.iter().map(|r| r.best_cost.to_string()).collect();
        let seed = so.seed.wrapping_add(w as u64);
        crate::note!(
            "Walks: {} at queue {} ({} threads each): {}; the best after the polish is walk {w} (seed {seed})",
            runs.len(),
            so.queue_length,
            (so.threads / runs.len()).max(1),
            sizes.join(" ")
        );
        walk = Some(seed);
    }
    let r = runs.swap_remove(w);
    crate::note!("Polish: {} -> {polished} bytes", r.best_cost);
    let searched = Searched {
        aliases: setup.choices[state.alias].clone(),
        names: search_cost.names(&state),
        history: r.history,
        times: r.times,
        polished,
        seconds: r.seconds,
        walk,
        coding: None,
    };
    Ok((state, searched))
}

/// The walks a checkpoint's search goes on from, each checked to cost what it cost when saved, and the
/// checkpoint's step.
fn checkpoint_starts(setup: &SearchSetup, path: &Path, search_cost: &PageCost) -> Result<(Vec<SearchState>, usize)> {
    let c = checkpoint::read(path)?;
    let mut starts = Vec::new();
    for (k, wk) in c.walks.iter().enumerate() {
        let mut s = checkpoint::load_state(&setup.start, &wk.state)?;
        let got = search_cost.cost(&mut s);
        let same = if c.unit == UNIT { got == wk.cost } else { got.div_ceil(UNIT) == wk.cost.div_ceil(c.unit) };
        if !same {
            return Err(format!(
                "{}: walk {k} costs {} bytes here, {} when saved: another project, other settings or another version",
                path.display(),
                got.div_ceil(UNIT),
                wk.cost.div_ceil(c.unit)
            ));
        }
        starts.push(s);
    }
    if starts.is_empty() {
        return Err(format!("{}: a checkpoint with no walks", path.display()));
    }
    crate::note!("Resumed from {}: {} walks at step {}", path.display(), starts.len(), c.step);
    Ok((starts, c.step))
}

/// The polish of the walks, `best` the search's best and `bits` what each costs: the walk that won, its
/// bytes and its state. It costs as the search does, generic mode only (it wins on every example;
/// the final compress still tries both modes): half the Brotli runs of costing both, and the
/// search's cost itself, whose cache already holds the walks' pages.
fn polish_walks(runs: &[Run], best: usize, bits: &[usize], cost: &PageCost, o: &Options) -> (usize, usize, SearchState) {
    // the wide polish polishes the best few walks (the search's best first), and the smallest
    // after its polish wins; the quick one the best walk alone
    let mut order: Vec<usize> = (0..runs.len()).collect();
    order.sort_by_key(|&i| (i != best, bits[i], i));
    let mut won: Option<(usize, usize, SearchState, Vec<(Move, usize)>)> = None;
    let wide = o.search.wide_polish;
    if o.search.auto_polish {
        let line =
            format!("Polish: wide, as the walks make {} steps or more (--no-polish: the quick polish)", Steps::Count(AUTO_WIDE_STEPS));
        say(&line, o);
    }
    for &i in order.iter().take(if wide { POLISH_WALKS } else { 1 }) {
        let mut s = runs[i].best.clone();
        let (p, last) = polish_last(&mut s, cost, o.search.threads, wide);
        crate::note!("Polish of walk {i}: {} -> {} bytes", runs[i].best_cost, p.div_ceil(UNIT));
        if won.as_ref().is_none_or(|b| p < b.1) {
            won = Some((i, p, s, last));
        }
    }
    let (w, mut polished, mut state, last) = won.unwrap();
    if o.search.mildest_ascent > 0 {
        // out of the polished optimum: its mildest single changes uphill, each polished again
        let ascents = mildest_ascent(&state, polished, &last, cost, o.search.threads, o.search.mildest_ascent);
        for a in &ascents {
            crate::note!(
                "Mildest ascent: {:?} +{} bits, after the quick polish {:+} bits",
                a.mv,
                a.raised - polished,
                a.polished as isize - polished as isize
            );
        }
        let better = ascents.iter().filter(|a| a.polished < polished).count();
        let best = ascents.iter().enumerate().min_by_key(|(i, a)| (a.polished, *i)).map(|(i, _)| i);
        let line = format!("Mildest ascent: {} moves from {polished} bits, {better} of them better", ascents.len());
        let kept = best.filter(|&b| ascents[b].polished < polished);
        let line = match kept {
            Some(b) => format!("{line}, the best kept: {} bits", ascents[b].polished),
            None => line,
        };
        if o.walk_costs {
            println!("{line}");
        }
        crate::note!("{line}");
        if let Some(b) = kept {
            let a = ascents.into_iter().nth(b).unwrap();
            (polished, state) = (a.polished, a.state);
        }
    }
    (w, polished.div_ceil(UNIT), state)
}

/// A line of the build log, on the console too when the search shows its progress.
fn say(line: &str, o: &Options) {
    if o.search.progress {
        println!("{line}");
    }
    crate::note!("{line}");
}

/// The search at the final coding (search.cost coded) from the best of `starts`, and what it found.
fn coded_search(
    setup: &SearchSetup,
    starts: Vec<SearchState>,
    base_step: usize,
    cost: &Arc<PageCost>,
    so: &SearchOptions,
    o: &Options,
) -> Result<(SearchState, Searched)> {
    let start = starts.into_iter().min_by_key(|s| cost.cost(&mut s.clone())).unwrap();
    let (mut run, coding) = crate::search::coded::search(start, cost.clone(), so, o.polish_only, o.resume.is_none());
    write_checkpoints(setup, std::slice::from_ref(&run), base_step, so, o)?;
    if o.walk_costs {
        println!("Walk costs (bits): {}", run.best_cost);
        println!("Walk steps: {}", run.steps);
    }
    for line in crate::search::profile::report((run.steps * so.walks) as u64) {
        println!("{line}");
    }
    warn_if_stopped();
    for h in &mut run.history {
        *h = (h.0, h.1.div_ceil(UNIT), h.2.div_ceil(UNIT));
    }
    let polished = run.best_cost.div_ceil(UNIT);
    let state = run.best;
    crate::note!("Search: {} -> {polished} bytes ({} steps, {:.0} s)", run.history[0].1, run.steps, run.seconds);
    if run.steps > 0 {
        // (tools/process_examples.py reads both lines)
        crate::note!("Walks: {} at queue {}, in rounds, each from the best ends of the one before", so.walks, so.queue_length);
    }
    let searched = Searched {
        aliases: setup.choices[state.alias].clone(),
        names: cost.names(&state),
        history: run.history,
        times: run.times,
        polished,
        seconds: run.seconds,
        walk: None,
        coding,
    };
    Ok((state, searched))
}

/// Says so if Ctrl+C ended the search.
fn warn_if_stopped() {
    if crate::search::optimizer::stopped() {
        println!("Warning: the search was stopped by Ctrl+C, so its command doesn't give this result again");
        crate::note!("Warning: the search was stopped by Ctrl+C, so its command doesn't give this result again");
    }
}

/// The walks' checkpoints as files, for `--checkpoints`.
fn write_checkpoints(setup: &SearchSetup, runs: &[Run], base_step: usize, so: &SearchOptions, o: &Options) -> Result<()> {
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
                    let state = checkpoint::save_state(&setup.start, s)?;
                    let current = Some(checkpoint::SavedCurrent { cost: *cur_cost, state: checkpoint::save_state(&setup.start, cur)? });
                    Ok(checkpoint::SavedWalk { seed: so.seed.wrapping_add(i as u64), cost: *cost, seconds: *seconds, state, current })
                })
                .collect::<Result<Vec<_>>>()?;
            let c = checkpoint::Checkpoint { step, unit: so.unit, walks };
            checkpoint::write(&dir.join(format!("step_{step}.json")), &c)?;
        }
        crate::note!("Checkpoints: {n} written to {}", dir.display());
    }
    Ok(())
}
