//! The memory Brotli's encoder works in, kept from call to call, and counts of what it asks for.

/// The encoder's memory: every buffer it frees is kept in a pool of this thread, by element type
/// and length, and handed back reset to `T::default()` (the encoder expects zeroed memory, as the
/// stock allocator's `vec![T::default(); len]` gives it), except where the encoder says it needs
/// no zeroing (`brotli::enc::manchego::Want`): a buffer it writes before it reads, and the H10
/// bucket table, which it hands back all one value and takes again so, without refilling it.
#[derive(Default)]
pub(super) struct Pool;

/// An encoder buffer.
pub(super) struct PoolMem<T>(Box<[T]>);

impl<T> Default for PoolMem<T> {
    fn default() -> Self {
        PoolMem(Vec::new().into_boxed_slice())
    }
}
impl<T> brotli::SliceWrapper<T> for PoolMem<T> {
    fn slice(&self) -> &[T] {
        &self.0
    }
}
impl<T> brotli::SliceWrapperMut<T> for PoolMem<T> {
    fn slice_mut(&mut self) -> &mut [T] {
        &mut self.0
    }
}

/// Buffers kept per (type, length); more than this many of one kind are dropped.
const POOL_DEPTH: usize = 4;

/// A shelf of the pool: element type, length, and the value every element has (a buffer the
/// encoder freed as `freeing_filled`), or None (any contents).
type Shelf = (std::any::TypeId, usize, Option<u32>);

thread_local! {
    static POOL: std::cell::RefCell<std::collections::HashMap<Shelf, Vec<Box<dyn std::any::Any>>>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

impl<T: Clone + Default + 'static> brotli::Allocator<T> for Pool {
    type AllocatedMemory = PoolMem<T>;
    fn alloc_cell(&mut self, len: usize) -> PoolMem<T> {
        use brotli::enc::manchego::{handed_filled, want, Want};
        if len == 0 {
            return PoolMem::default();
        }
        let want = want();
        let t = std::any::TypeId::of::<T>();
        // (the buffer, whether it is filled as Want::Filled asked)
        let kept = POOL.with(|p| {
            let mut p = p.borrow_mut();
            let mut take = |filled| p.get_mut(&(t, len, filled)).and_then(|v| v.pop());
            match want {
                Want::Filled(v) => take(Some(v)).map(|b| (b, true)).or_else(|| take(None).map(|b| (b, false))),
                _ => take(None).map(|b| (b, false)),
            }
        });
        let kept = kept.and_then(|(b, filled)| b.downcast::<Box<[T]>>().ok().map(|b| (b, filled)));
        let zero = want == Want::Zeroed && kept.is_some();
        if STATS_ON.get() {
            count_alloc::<T>(len, zero, kept.is_none());
        }
        match kept {
            Some((mut b, filled)) => {
                if filled {
                    handed_filled();
                }
                if zero {
                    b.fill(T::default());
                }
                PoolMem(*b)
            }
            None => PoolMem(vec![T::default(); len].into_boxed_slice()),
        }
    }
    fn free_cell(&mut self, mem: PoolMem<T>) {
        if mem.0.is_empty() {
            return;
        }
        let shelf = (std::any::TypeId::of::<T>(), mem.0.len(), brotli::enc::manchego::freeing_filled());
        POOL.with(|p| {
            let mut p = p.borrow_mut();
            let kept = p.entry(shelf).or_default();
            if kept.len() < POOL_DEPTH {
                kept.push(Box::new(mem.0));
            }
        });
    }
}

impl brotli::enc::BrotliAlloc for Pool {}

/// What the encoder's calls on one thread asked of the pool, and what the encoder filled itself
/// (`alloc_stats`).
#[derive(Clone, Debug, Default)]
pub struct AllocStats {
    /// buffers handed out, and their bytes
    pub allocs: usize,
    pub bytes: usize,
    /// bytes zeroed: reused buffers the pool reset, and fresh ones from the system allocator
    pub zeroed_reused: usize,
    pub zeroed_fresh: usize,
    /// per element type and length: buffers handed out
    pub by_kind: std::collections::BTreeMap<(&'static str, usize), usize>,
    /// the bytes the encoder filled itself (the H10 bucket table, the Zopfli nodes)
    pub fills: brotli::enc::manchego::Fills,
}

thread_local! {
    static STATS_ON: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static STATS: std::cell::RefCell<AllocStats> = std::cell::RefCell::new(AllocStats::default());
}

fn count_alloc<T>(len: usize, zeroed: bool, fresh: bool) {
    let bytes = len * size_of::<T>();
    STATS.with(|s| {
        let mut s = s.borrow_mut();
        s.allocs += 1;
        s.bytes += bytes;
        if zeroed {
            s.zeroed_reused += bytes;
        }
        if fresh {
            s.zeroed_fresh += bytes;
        }
        let name = std::any::type_name::<T>();
        *s.by_kind.entry((name.rsplit("::").next().unwrap_or(name), len)).or_default() += 1;
    });
}

/// `f`'s result and what its encoder calls on this thread allocated, zeroed and filled. Off
/// otherwise: a pool allocation then checks one thread-local flag.
pub fn alloc_stats<R>(f: impl FnOnce() -> R) -> (R, AllocStats) {
    STATS.with(|s| *s.borrow_mut() = AllocStats::default());
    brotli::enc::manchego::start();
    STATS_ON.set(true);
    let r = f();
    STATS_ON.set(false);
    let mut stats = STATS.with(|s| std::mem::take(&mut *s.borrow_mut()));
    stats.fills = brotli::enc::manchego::take();
    (r, stats)
}
