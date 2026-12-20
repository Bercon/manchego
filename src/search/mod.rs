//! The size search: the searched state, the local search, the polish and the cost function (the .cmd size of the page with the state's program).

pub mod optimizer;
pub mod checkpoint;
pub mod clones;
pub mod polish;
pub mod profile;
pub mod state;

use crate::compress;
use crate::glsl::program::{split_program, PrintMode};
use crate::js::ScriptNames;
use crate::page::PageTemplate;
use optimizer::CostFn;
use profile::{time, Step};
use state::SearchState;
use std::collections::HashMap;
use std::cell::Cell;
use std::hash::{DefaultHasher, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// A page's identity: two 64-bit SipHashes of its bytes (the second salted) and its length.
pub type PageKey = (u64, u64, usize);

pub fn page_key(data: &[u8]) -> PageKey {
    let mut a = DefaultHasher::new();
    a.write(data);
    let mut b = DefaultHasher::new();
    b.write_u64(0x9E37_79B9_7F4A_7C15);
    b.write(data);
    (a.finish(), b.finish(), data.len())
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
}

impl PageCost {
    pub fn new(templates: Vec<PageTemplate>, script: Option<Arc<ScriptNames>>) -> PageCost {
        PageCost { templates, script, modes: compress::MODES.to_vec(), cache: Some(CostCache::default()), bits: false, early_stop: 0 }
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
        time(Step::ApplyNames, || state.apply_names());
        let code = time(Step::Print, || split_program(&mut state.module, PrintMode::Fast, None).expect("print"));
        let page = time(Step::Page, || self.templates[state.alias].page_with(&code, &state.uniforms(), &self.names(state), &state.page_choices));
        time(Step::Key, || compress::page_bytes(&page))
    }

    pub fn cache_stats(&self) -> CacheStats {
        self.cache.as_ref().map_or_else(CacheStats::default, |c| c.stats())
    }
}

impl PageCost {
    fn cost_of(&self, state: &mut SearchState, data: Vec<u8>, key: PageKey) -> usize {
        let parent = state.page_key.replace(key);
        let bound = STOP_BOUND.with(Cell::get);
        let brotli = || match (self.bits, &self.modes[..]) {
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
