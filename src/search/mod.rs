//! The size search: the searched state, the local search, the polish and the cost function (the .cmd
//! size of the page with the state's program).

mod analysis;
pub mod checkpoint;
pub(crate) mod choices;
pub mod clones;
pub mod coded;
mod edits;
mod given;
mod inlines;
mod last;
mod links;
mod moves;
mod mutate;
mod names;
mod odds;
pub mod optimizer;
mod pairs;
pub mod polish;
mod printed;
pub mod profile;
mod runs;
pub mod state;
#[cfg(test)]
mod state_tests;

use crate::compress;
use crate::js::{ScriptNames, js_short_names};
use crate::page::PageTemplate;
use crate::rng::Rng;
use optimizer::CostFn;
use profile::{Step, time};
use state::{MoveKind, SearchState};
use std::cell::Cell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// A page's identity: two 64-bit hashes of its bytes and its length.
pub type PageKey = (u64, u64, usize);

/// Each hash takes the page 16 bytes at a time: the two words, each mixed with the hash so far or a
/// constant, multiplied, the product's halves folded together (as wyhash does). The two differ in
/// their constants and in which word meets the hash.
pub fn page_key(data: &[u8]) -> PageKey {
    const K: [u64; 4] = [0xa076_1d64_78bd_642f, 0xe703_7ed1_a0b4_28db, 0x8ebc_6af0_9c88_c6e3, 0x5899_65cc_7537_4cc3];
    let fold = |x: u64, y: u64| {
        let p = u128::from(x) * u128::from(y);
        p as u64 ^ (p >> 64) as u64
    };
    let (mut a, mut b) = (K[0], K[1]);
    let mut mix = |c: &[u8; 16]| {
        let c = u128::from_le_bytes(*c);
        let (x, y) = (c as u64, (c >> 64) as u64);
        a = fold(x ^ K[1], y ^ a);
        b = fold(x ^ b, y ^ K[2]);
    };
    let (chunks, rest) = data.as_chunks::<16>();
    let mut last = [0; 16];
    last[..rest.len()].copy_from_slice(rest);
    chunks.iter().for_each(&mut mix);
    mix(&last);
    let n = data.len() as u64;
    (fold(a ^ K[3], n ^ K[0]), fold(b ^ K[0], n ^ K[3]), data.len())
}

std::thread_local! {
    /// The early stop's bound for the page this thread costs next (search.early_stop): Brotli's
    /// estimate after the optimal parse's first pass above which the page is not finished.
    static STOP_BOUND: Cell<f64> = const { Cell::new(f64::INFINITY) };
}

/// Runs `f` with the early stop's bound on this thread's costs (`PageCost` gives a page past it
/// the cost `STOPPED`).
pub fn with_stop_bound<R>(bound: f64, f: impl FnOnce() -> R) -> R {
    let before = STOP_BOUND.with(|b| b.replace(bound));
    let r = f();
    STOP_BOUND.with(|b| b.set(before));
    r
}

/// The cost of a page stopped early: more than any page's, so the walk rejects it (and the
/// polish takes it for a move not valid there).
pub const STOPPED: usize = usize::MAX;

/// The early stop's bound for the pages of states made from `parent` that cost more than
/// `accepted` only to be rejected: Brotli's first-pass estimate at which such a page is predicted
/// (the parent's cost plus the difference of their estimates) to cost `margin` bits more than
/// `accepted`. Infinite (no stop) with a margin of 0 or no estimate of the parent's.
pub fn stop_bound(parent: &SearchState, accepted: usize, margin: usize) -> f64 {
    match parent.stop_estimate {
        Some((estimate, c)) if margin > 0 => estimate + (accepted + margin) as f64 - c as f64,
        _ => f64::INFINITY,
    }
}

const SHARDS: usize = 64;
/// Entries a cache keeps (about 40 bytes each); a full shard is cleared.
const CAPACITY: usize = 4 << 20;

/// The costs of the pages already compressed, with the early stop's first-pass estimate (NaN:
/// none), or STOPPED and the estimate for a page stopped early. The cost depends only on the page
/// bytes (and the modes, one cache per PageCost), and a page stops exactly when its estimate is
/// above the bound, so a hit gives exactly what Brotli would, and a search is the same with or
/// without the cache.
pub struct CostCache {
    shards: Vec<Mutex<HashMap<PageKey, (usize, f64)>>>,
    /// lookups, hits, hits on the page of the state the candidate was made from
    lookups: AtomicU64,
    hits: AtomicU64,
    parent_hits: AtomicU64,
    /// pages stopped early (search.early_stop)
    stopped: AtomicU64,
}

/// What a cache saw: (lookups, hits, hits that were the parent's own page).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CacheStats {
    pub lookups: u64,
    pub hits: u64,
    pub parent_hits: u64,
    /// pages compressed that stopped early (search.early_stop)
    pub stopped: u64,
}

impl Default for CostCache {
    fn default() -> CostCache {
        CostCache {
            shards: (0..SHARDS).map(|_| Mutex::new(HashMap::new())).collect(),
            lookups: AtomicU64::new(0),
            hits: AtomicU64::new(0),
            parent_hits: AtomicU64::new(0),
            stopped: AtomicU64::new(0),
        }
    }
}

impl CostCache {
    /// The cost of the page with this key and its estimate, computing them on a miss: STOPPED
    /// when the estimate is above `bound`, as the encoder would stop. A page that stopped before
    /// is compressed again under a bound it doesn't pass. `parent`: the key of the page the state
    /// was made from, for the statistics.
    fn get(&self, key: PageKey, parent: Option<PageKey>, bound: f64, compute: impl FnOnce() -> (usize, f64)) -> (usize, f64) {
        self.lookups.fetch_add(1, Ordering::Relaxed);
        let shard = &self.shards[key.0 as usize % SHARDS];
        let known = time(Step::Cache, || shard.lock().unwrap().get(&key).copied());
        if let Some((c, estimate)) = known.filter(|&(c, e)| c != STOPPED || e > bound) {
            self.hits.fetch_add(1, Ordering::Relaxed);
            if parent == Some(key) {
                self.parent_hits.fetch_add(1, Ordering::Relaxed);
            }
            return if estimate > bound { (STOPPED, estimate) } else { (c, estimate) };
        }
        // compressed outside the lock: two threads may compress one page, both get its cost
        let c = compute();
        if c.0 == STOPPED {
            self.stopped.fetch_add(1, Ordering::Relaxed);
        }
        time(Step::Cache, || {
            let mut map = shard.lock().unwrap();
            if map.len() >= CAPACITY / SHARDS {
                map.clear();
            }
            map.insert(key, c);
        });
        c
    }

    pub fn stats(&self) -> CacheStats {
        CacheStats {
            lookups: self.lookups.load(Ordering::Relaxed),
            hits: self.hits.load(Ordering::Relaxed),
            parent_hits: self.parent_hits.load(Ordering::Relaxed),
            stopped: self.stopped.load(Ordering::Relaxed),
        }
    }
}

/// The .cmd size of the release page with the state's names and orders,
/// the smallest over `modes` (both Brotli modes by default). One page template per WebGL alias
/// choice (the state's `alias` picks one); with `script`, the templates have holes for the
/// script's variables, named from the state's `js_names`.
pub struct PageCost {
    pub templates: Vec<PageTemplate>,
    pub script: Option<Arc<ScriptNames>>,
    pub modes: Vec<compress::Mode>,
    /// None: every page compressed (`--debug no-cost-cache`)
    pub cache: Option<CostCache>,
    /// costs in bits (compress::bits_cost) instead of bytes: the search's finer objective
    pub bits: bool,
    /// the early stop's margin in bits (search.early_stop; 0: off)
    pub early_stop: usize,
    /// a ZIP .cmd's PPMd order (crate::zip); 0: the best one for each page
    pub order: std::sync::atomic::AtomicUsize,
}

impl PageCost {
    /// Costs a ZIP .cmd's pages at the best order for this state's from now on: a fifteenth of the time.
    pub fn tune_order(&self, state: &SearchState) {
        let order = crate::ppmd::best_order(&self.page(&mut state.clone()));
        self.order.store(order, Ordering::Relaxed);
    }

    pub fn new(templates: Vec<PageTemplate>, script: Option<Arc<ScriptNames>>) -> PageCost {
        PageCost {
            templates,
            script,
            modes: compress::MODES.to_vec(),
            cache: Some(CostCache::default()),
            bits: false,
            early_stop: 0,
            order: Default::default(),
        }
    }

    /// The script's variable names for this state (empty without a script).
    pub fn names(&self, state: &SearchState) -> Vec<String> {
        match &self.script {
            Some(_) => ScriptNames::names_of(&state.js_names),
            None => Vec::new(),
        }
    }

    /// The bytes Brotli compresses for this state (sets its names).
    pub fn page(&self, state: &mut SearchState) -> Vec<u8> {
        time(Step::ApplyNames, || state.assign_names());
        time(Step::Print, || state.print_shaders());
        let script = js_short_names();
        self.write_page(state, &state.hole_names(), |v| script[state.js_names[v]].as_str())
    }

    /// The bytes with these names in the holes of the shaders (SearchState::hole_names) and of the
    /// script. After print_shaders.
    fn write_page<'n>(&self, state: &SearchState, names: &[&'n str], var: impl Fn(usize) -> &'n str) -> Vec<u8> {
        let page = time(Step::Page, || {
            self.templates[state.alias].write(
                |part, out| state.push_code(part, names, out),
                |k| names[state.a.uniform_holes[k]],
                var,
                &state.page_choices,
            )
        });
        time(Step::Key, || compress::into_page_bytes(page))
    }

    pub fn cache_stats(&self) -> CacheStats {
        self.cache.as_ref().map_or_else(CacheStats::default, |c| c.stats())
    }
}

impl PageCost {
    /// The cost of a ZIP .cmd's page, from the packed page of the state it was made from.
    fn packed_cost(state: &mut SearchState, data: Vec<u8>, order: usize, bound: f64) -> usize {
        std::thread_local!(static PACKER: std::cell::RefCell<crate::ppmd::Packer> = std::cell::RefCell::default());
        let parent = state.packed.take();
        // (most candidates are too big by far, which a guess tells in a tenth of the time)
        if bound.is_finite()
            && let Some(p) = &parent
            && crate::ppmd::guess_page(p, &data).is_some_and(|more| p.bits + more > bound - crate::zip::FIXED)
        {
            state.stop_estimate = None;
            return STOPPED;
        }
        match PACKER.with_borrow_mut(|p| p.pack(data, order, parent.as_ref(), bound - crate::zip::FIXED)) {
            Ok(packed) => {
                let cost = crate::zip::cost_of_bits(packed.bits);
                state.packed = Some(Arc::new(packed));
                state.stop_estimate = Some((cost as f64, cost));
                cost
            }
            Err(_) => {
                state.stop_estimate = None;
                STOPPED
            }
        }
    }

    fn cost_of(&self, state: &mut SearchState, data: Vec<u8>, key: PageKey) -> usize {
        let parent = state.page_key.replace(key);
        let bound = STOP_BOUND.with(Cell::get);
        let order = self.order.load(Ordering::Relaxed);
        if order != 0 {
            return time(Step::Brotli, || Self::packed_cost(state, data, order, bound));
        }
        let zip = compress::bootstrap_in_use() == compress::Bootstrap::Zip;
        let brotli = || match (self.bits, &self.modes[..]) {
            _ if zip => {
                let bits = time(Step::Brotli, || crate::zip::bits_cost(&data));
                (if self.bits { bits } else { bits.div_ceil(8) }, f64::NAN)
            }
            // the search's cost: with the early stop's first-pass estimate, and its bound
            (true, &[mode]) => time(Step::Brotli, || {
                let (c, estimate) = compress::bits_cost_bounded(&data, mode, bound);
                (c.unwrap_or(STOPPED), estimate)
            }),
            (true, _) => (time(Step::Brotli, || compress::bits_cost(&data, &self.modes)), f64::NAN),
            (false, _) => (time(Step::Brotli, || compress::bytes_cost(&data, &self.modes)), f64::NAN),
        };
        let (cost, estimate) = match &self.cache {
            Some(cache) => cache.get(key, parent, bound, brotli),
            None => brotli(),
        };
        state.stop_estimate = (cost != STOPPED && !estimate.is_nan()).then_some((estimate, cost));
        cost
    }
}

impl CostFn for PageCost {
    fn cost(&self, state: &mut SearchState) -> usize {
        let data = self.page(state);
        let key = time(Step::Key, || page_key(&data));
        self.cost_of(state, data, key)
    }
    /// A ZIP .cmd's page says as much as a coding does.
    fn propose(&self, state: &mut SearchState, rand: &mut Rng) -> Option<MoveKind> {
        state.packed.as_ref()?;
        coded::propose(self, state, rand)
    }
    fn hopeless(&self, parent: &SearchState, child: &SearchState) -> bool {
        parent.packed.is_some() && coded::hopeless(self, parent, child)
    }
    fn stop_margin(&self) -> usize {
        self.early_stop
    }
    fn cost_if_changed(&self, state: &mut SearchState, parent: Option<PageKey>) -> Option<usize> {
        let data = self.page(state);
        let key = time(Step::Key, || page_key(&data));
        (Some(key) != parent).then(|| self.cost_of(state, data, key))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::{Options, prepare, setup_search};
    use crate::glsl::program::{PrintMode, split_program};
    use crate::project::Project;
    use crate::rng::Rng;
    use crate::search::polish;

    /// The page of a state the long way: its names written into the tree, the tree printed, the
    /// page assembled and then its groups resolved.
    fn page_from_tree(cost: &PageCost, state: &SearchState) -> String {
        let mut s = state.clone();
        s.write_names();
        let code = split_program(&mut s.module, PrintMode::Fast, None).unwrap();
        let page = cost.templates[s.alias].page_with(&code, &s.uniforms(), &cost.names(&s), &s.page_choices);
        page.replace("<html>", "<html>\n")
    }

    /// A default precision comes before what it is for, whatever the declarations' moves do:
    /// virgo_1302 has one for floats and one for 3D samplers.
    #[test]
    fn precisions_stay_in_front() {
        let project = Project::load(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/virgo_1302/manchego.yaml")).unwrap();
        let mut o = Options { log_passes: false, ..Options::default() };
        o.search.threads = 1;
        let mut state = prepare(&project, &o).unwrap().state;
        let mut rand = Rng::new(1);
        let mut moved = 0;
        for _ in 0..3_000 {
            let mut ms = state.pair_moves();
            ms.retain(|m| matches!(m.0, state::PairKind::Decls | state::PairKind::DeclMove));
            let (kind, i, j) = ms[rand.below(ms.len())];
            moved += usize::from(state.swap_pair(kind, i, j));
            let code = split_program(&mut state.module.clone(), PrintMode::Fast, None).unwrap();
            let common = &code[0];
            let first = |what: &str| common.find(what).unwrap_or_else(|| panic!("{what} in {common}"));
            assert!(first("sampler3D") == first("precision highp sampler3D") + "precision highp ".len(), "{common}");
            assert!(
                ["float ", "vec2 ", "vec3 ", "vec4 "].iter().all(|t| common.find(t).is_none_or(|at| at > first("precision highp float"))),
                "{common}"
            );
        }
        assert!(moved > 100, "{moved} moves made");
    }

    /// The polish makes the wide moves of one list one after another, so a move can come after
    /// others that took the last local out of a group: it is then turned down, not made.
    #[test]
    fn wide_moves_of_an_older_state() {
        let project = Project::load(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/incendium/manchego.yaml")).unwrap();
        let mut o = Options { log_passes: false, ..Options::default() };
        o.search.threads = 1;
        let mut state = prepare(&project, &o).unwrap().state;
        state.group_moves = 0.5;
        let locals = |s: &SearchState| {
            let mut all: Vec<_> = s.local_groups.iter().flatten().copied().collect();
            all.sort_unstable();
            all
        };
        let (before, groups) = (locals(&state), state.local_groups.len());
        let ms = state.pair_moves().into_iter().filter(|m| matches!(m.0, state::PairKind::LocalGroups | state::PairKind::LocalMove));
        // the moves of a group's only local to another group
        let (last, swaps): (Vec<_>, Vec<_>) = ms.partition(|m| matches!(m.0, state::PairKind::LocalMove));
        for (kind, i, j) in last.into_iter().rev().filter(|m| m.2 != usize::MAX) {
            if state.local_groups.get(i / 64).is_some_and(|g| g.len() == 1) {
                state.swap_pair(kind, i, j);
            }
        }
        assert!(state.local_groups.len() < groups, "{groups} groups before and after");
        let made: Vec<bool> = swaps.into_iter().map(|(kind, i, j)| state.swap_pair(kind, i, j)).collect();
        assert!(made.contains(&true) && made.contains(&false), "{made:?}");
        assert_eq!(locals(&state), before);
    }

    /// The search's cost makes the page of a state from kept texts (printed.rs): random walks over
    /// every kind of move, on every example, each page the same as the tree's own print.
    #[test]
    fn pages_from_kept_texts() {
        let examples = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples");
        let mut projects: Vec<_> =
            std::fs::read_dir(examples).unwrap().map(|d| d.unwrap().path().join("manchego.yaml")).filter(|p| p.exists()).collect();
        projects.sort();
        assert!(projects.len() > 5);
        optimizer::par_map(&projects, 4, |path| {
            let project = Project::load(path).unwrap();
            let mut o = Options { log_passes: false, ..Options::default() };
            o.search.threads = 1;
            let p = prepare(&project, &o).unwrap();
            for round in 0..3 {
                let mut start = p.state.clone();
                if round > 0 {
                    // the settings that fix, release and permute names
                    (start.keep_short, start.release, start.letter_moves, start.group_moves) = (true, 0.1, 0.1, 0.5);
                }
                if round == 2 {
                    let long = start
                        .a
                        .module_syms
                        .iter()
                        .chain(&start.a.locals)
                        .map(|s| s.name.clone())
                        .filter(|n| n.len() > 3 && !n.starts_with("main"));
                    let long: Vec<String> = long.collect();
                    start.kept_names = Arc::new(long.iter().take(1).cloned().collect());
                    start.pinned = Arc::new(long.iter().rev().take(2).cloned().zip(["Q".to_string(), "ab".to_string()]).collect());
                }
                let setup = setup_search(start, &p.src, p.rename, p.clone_names, &o).unwrap();
                let (cost, mut state) = (&*setup.cost, setup.start.clone());
                let mut rand = Rng::new(round);
                for step in 0..150 {
                    let mut next = state.clone();
                    let what = if step % 4 == 3 {
                        let mut ms = polish::moves(&next);
                        ms.extend(next.pair_moves().into_iter().map(|(k, i, j)| polish::Move::Pair(k, i, j)));
                        let mv = &ms[rand.below(ms.len())];
                        let what = format!("{mv:?}");
                        polish::apply(&mut next, mv);
                        what
                    } else {
                        format!("{:?}", next.mutate(&mut rand))
                    };
                    let page = String::from_utf8(cost.page(&mut next)).unwrap();
                    let tree = page_from_tree(cost, &next);
                    assert!(page == tree, "{}: round {round}, step {step}, {what}:\n{page}\n--- the tree's\n{tree}", path.display());
                    if rand.below(3) > 0 {
                        state = next;
                    }
                }
            }
        });
    }

    #[test]
    fn cache_hits_and_keys() {
        let cache = CostCache::default();
        let (a, b) = (page_key(b"<html>\nab"), page_key(b"<html>\nac"));
        assert_ne!(a, b);
        let inf = f64::INFINITY;
        assert_eq!(cache.get(a, None, inf, || (7, 1.0)), (7, 1.0));
        assert_eq!(cache.get(a, Some(a), inf, || unreachable!()), (7, 1.0));
        assert_eq!(cache.get(a, Some(b), inf, || unreachable!()), (7, 1.0));
        // a known cost under a bound its estimate passes stops, as the encoder would
        assert_eq!(cache.get(a, None, 0.5, || unreachable!()), (STOPPED, 1.0));
        // a page stopped early stops again under a bound it passes, and is compressed again
        // under one it doesn't
        assert_eq!(cache.get(b, Some(a), 1.5, || (STOPPED, 2.0)), (STOPPED, 2.0));
        assert_eq!(cache.get(b, Some(a), 1.0, || unreachable!()), (STOPPED, 2.0));
        assert_eq!(cache.get(b, Some(a), 3.0, || (9, 2.0)), (9, 2.0));
        assert_eq!(cache.get(b, None, inf, || unreachable!()), (9, 2.0));
        assert_eq!(cache.stats(), CacheStats { lookups: 8, hits: 5, parent_hits: 1, stopped: 1 });
    }
}
