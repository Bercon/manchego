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

const SHARDS: usize = 64;
/// Entries a cache keeps (about 40 bytes each); a full shard is cleared.
const CAPACITY: usize = 4 << 20;

/// The costs of the pages already compressed. The cost depends only on the page bytes (and the
/// modes, one cache per PageCost), so a hit gives exactly what Brotli would, and a search is the
/// same with or without the cache.
pub struct CostCache {
    shards: Vec<Mutex<HashMap<PageKey, usize>>>,
    /// lookups, hits, hits on the page of the state the candidate was made from
    lookups: AtomicU64,
    hits: AtomicU64,
    parent_hits: AtomicU64,
}

/// What a cache saw: (lookups, hits, hits that were the parent's own page).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CacheStats {
    pub lookups: u64,
    pub hits: u64,
    pub parent_hits: u64,
}

impl Default for CostCache {
    fn default() -> CostCache {
        CostCache {
            shards: (0..SHARDS).map(|_| Mutex::new(HashMap::new())).collect(),
            lookups: AtomicU64::new(0),
            hits: AtomicU64::new(0),
            parent_hits: AtomicU64::new(0),
        }
    }
}

impl CostCache {
    /// The cost of the page with this key, computing it on a miss. `parent`: the key of the page
    /// the state was made from, for the statistics.
    fn get(&self, key: PageKey, parent: Option<PageKey>, compute: impl FnOnce() -> usize) -> usize {
        self.lookups.fetch_add(1, Ordering::Relaxed);
        let shard = &self.shards[key.0 as usize % SHARDS];
        if let Some(c) = time(Step::Cache, || shard.lock().unwrap().get(&key).copied()) {
            self.hits.fetch_add(1, Ordering::Relaxed);
            if parent == Some(key) {
                self.parent_hits.fetch_add(1, Ordering::Relaxed);
            }
            return c;
        }
        // compressed outside the lock: two threads may compress one page, both get its cost
        let c = compute();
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
    /// experimental.fixed_model_passes (S2): refit gives a state a Zopfli cost model fitted to
    /// its page, and a state with a model costs this many passes from it; 0 off
    pub fixed_model_passes: usize,
}

impl PageCost {
    pub fn new(templates: Vec<PageTemplate>, script: Option<Arc<ScriptNames>>) -> PageCost {
        PageCost { templates, script, modes: compress::MODES.to_vec(), cache: Some(CostCache::default()), bits: false, fixed_model_passes: 0 }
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
    /// The key of a state's page: with a Zopfli cost model, the model's too (S2).
    fn key(state: &SearchState, data: &[u8]) -> PageKey {
        let k = page_key(data);
        match &state.zopfli_model {
            Some(m) => (k.0 ^ m.id, k.1 ^ m.id.rotate_left(29), k.2),
            None => k,
        }
    }

    fn cost_of(&self, state: &mut SearchState, data: Vec<u8>, key: PageKey) -> usize {
        let parent = state.page_key.replace(key);
        let model = state.zopfli_model.clone();
        let brotli = || match (&model, self.bits) {
            (Some(m), bits) => time(Step::Brotli, || {
                // S2: passes from the walk's model; the encoder's other limits as set
                let e = compress::encoder();
                let passes = self.fixed_model_passes.max(1);
                let streams = self.modes.iter().map(|&mode| compress::stream_from_model(&data, mode, 0, e, m, passes));
                match bits {
                    true => compress::bootstrapped_size(0, compress::DEFAULT) * 8 + streams.map(|s| compress::stream_bits(&s)).min().unwrap(),
                    false => compress::bootstrapped_size(streams.map(|s| s.len()).min().unwrap(), compress::DEFAULT),
                }
            }),
            (None, true) => time(Step::Brotli, || compress::bits_cost(&data, &self.modes)),
            (None, false) => time(Step::Brotli, || compress::bytes_cost(&data, &self.modes)),
        };
        match &self.cache {
            Some(cache) => cache.get(key, parent, brotli),
            None => brotli(),
        }
    }
}

impl CostFn for PageCost {
    fn cost(&self, state: &mut SearchState) -> usize {
        let data = self.page(state);
        let key = time(Step::Key, || PageCost::key(state, &data));
        self.cost_of(state, data, key)
    }
    fn cost_if_changed(&self, state: &mut SearchState, parent: Option<PageKey>) -> Option<usize> {
        let data = self.page(state);
        let key = time(Step::Key, || PageCost::key(state, &data));
        (Some(key) != parent).then(|| self.cost_of(state, data, key))
    }
    fn refit(&self, state: &mut SearchState) {
        if self.fixed_model_passes == 0 {
            return;
        }
        let data = self.page(state);
        let (_, m) = compress::fit_model(&data, compress::Mode::Generic, 0, compress::encoder());
        state.zopfli_model = Some(Arc::new(m));
        state.page_key = None;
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
        assert_eq!(cache.get(a, None, || 7), 7);
        assert_eq!(cache.get(a, Some(a), || unreachable!()), 7);
        assert_eq!(cache.get(a, Some(b), || unreachable!()), 7);
        assert_eq!(cache.get(b, Some(a), || 9), 9);
        assert_eq!(cache.stats(), CacheStats { lookups: 4, hits: 2, parent_hits: 1 });
    }
}
