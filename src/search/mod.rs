//! The size search: the searched state, the local search, the polish and the cost function (the .cmd size of the page with the state's program).

pub mod optimizer;
pub mod checkpoint;
pub mod clones;
pub mod credit;
pub mod merge;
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

/// The heat (heat.rs: bits per page byte, in sixteenths, at most 255) of the pages costed lately,
/// by page key. The heat is a pure function of the page, so the cache only saves time; a full
/// shard is cleared.
pub struct HeatCache {
    shards: Vec<Mutex<HashMap<PageKey, Arc<HeatEntry>>>>,
}

/// A page's heat as the cache keeps it.
pub struct HeatEntry {
    /// bits per page byte, in sixteenths, at most 255
    pub bits: Vec<u8>,
    /// the stream's copies: (page position, length, distance); the source is position - distance
    pub copies: Vec<(u32, u32, u32)>,
}

/// Pages a heat cache keeps (about 10-13 KB each).
const HEAT_CAPACITY: usize = 8192;

impl Default for HeatCache {
    fn default() -> HeatCache {
        HeatCache { shards: (0..SHARDS).map(|_| Mutex::new(HashMap::new())).collect() }
    }
}

impl HeatCache {
    fn get(&self, key: PageKey) -> Option<Arc<HeatEntry>> {
        self.shards[key.0 as usize % SHARDS].lock().unwrap().get(&key).cloned()
    }
    fn put(&self, key: PageKey, heat: &crate::heat::Heat) -> Arc<HeatEntry> {
        let bits = heat.bits.iter().map(|&b| (b * 16.0).round().min(255.0) as u8).collect::<Vec<u8>>();
        let copies = heat
            .refs
            .iter()
            .filter(|r| r.kind == crate::heat::Kind::Copy && r.distance <= r.at)
            .map(|r| (r.at as u32, r.len as u32, r.distance as u32))
            .collect();
        let q = Arc::new(HeatEntry { bits, copies });
        let mut map = self.shards[key.0 as usize % SHARDS].lock().unwrap();
        if map.len() >= HEAT_CAPACITY / SHARDS {
            map.clear();
        }
        map.insert(key, q.clone());
        q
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
    /// Some: states keep their page bytes, and every page compressed also gets its heat
    /// (heat-targeted moves, `experimental.heat_target`)
    pub heat: Option<HeatCache>,
    /// costs in bits (compress::bits_cost) instead of bytes: the search's finer objective
    pub bits: bool,
}

impl PageCost {
    pub fn new(templates: Vec<PageTemplate>, script: Option<Arc<ScriptNames>>) -> PageCost {
        PageCost { templates, script, modes: compress::MODES.to_vec(), cache: Some(CostCache::default()), heat: None, bits: false }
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
        let c = {
            let brotli = || match &self.heat {
                // the first mode's stream through the logged encoder (the same stream), its heat kept
                Some(hc) => time(Step::Brotli, || {
                    let h = crate::heat::heat(&data, self.modes[0]);
                    hc.put(key, &h);
                    let rest = self.modes[1..].iter().map(|&m| compress::stream(&data, m, 0).len());
                    compress::bootstrapped_size(rest.chain([h.stream_bytes]).min().unwrap(), compress::DEFAULT)
                }),
                None if self.bits => time(Step::Brotli, || compress::bits_cost(&data, &self.modes)),
                None => time(Step::Brotli, || compress::bytes_cost(&data, &self.modes)),
            };
            match &self.cache {
                Some(cache) => cache.get(key, parent, brotli),
                None => brotli(),
            }
        };
        if self.heat.is_some() {
            state.page = Some(Arc::new(data));
        }
        c
    }
}

impl CostFn for PageCost {
    fn cost(&self, state: &mut SearchState) -> usize {
        let data = self.page(state);
        let key = time(Step::Key, || page_key(&data));
        self.cost_of(state, data, key)
    }
    fn cost_if_changed(&self, state: &mut SearchState, parent: Option<PageKey>) -> Option<usize> {
        let data = self.page(state);
        self.cost_page(state, data, parent)
    }
    fn page_of(&self, state: &mut SearchState) -> Option<Vec<u8>> {
        self.heat.is_some().then(|| self.page(state))
    }
    fn cost_page(&self, state: &mut SearchState, data: Vec<u8>, parent: Option<PageKey>) -> Option<usize> {
        let key = time(Step::Key, || page_key(&data));
        (Some(key) != parent).then(|| self.cost_of(state, data, key))
    }
    fn heat_of(&self, state: &SearchState) -> Option<(Arc<Vec<u8>>, Arc<HeatEntry>)> {
        let (hc, page, key) = (self.heat.as_ref()?, state.page.clone()?, state.page_key?);
        let heat = hc.get(key).unwrap_or_else(|| hc.put(key, &crate::heat::heat(&page, self.modes[0])));
        Some((page, heat))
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
