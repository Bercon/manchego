//! Manchego: counts of the bytes the encoder fills itself (beyond what its allocator hands out),
//! for measuring a call's memory traffic. Off unless `start` was called on this thread; then each
//! counted fill costs a thread-local add. Without the `std` feature it counts nothing.

/// Bytes filled by the encoder, by what it filled.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Fills {
    /// the H10 hasher's bucket table set to its invalid position (at creation and in Prepare)
    pub h10_buckets: usize,
    /// the Zopfli nodes' costs, reset before each pass (InitNodeCosts)
    pub zopfli_nodes: usize,
}

#[cfg(feature = "std")]
std::thread_local! {
    static FILLS: core::cell::Cell<Option<Fills>> = const { core::cell::Cell::new(None) };
}

/// Starts counting on this thread (from zero).
pub fn start() {
    #[cfg(feature = "std")]
    FILLS.with(|f| f.set(Some(Fills::default())));
}

/// Stops counting on this thread and returns the counts since `start`.
pub fn take() -> Fills {
    #[cfg(feature = "std")]
    return FILLS.with(|f| f.take()).unwrap_or_default();
    #[cfg(not(feature = "std"))]
    Fills::default()
}

#[inline(always)]
pub(crate) fn count(_what: fn(&mut Fills) -> &mut usize, _bytes: usize) {
    #[cfg(feature = "std")]
    FILLS.with(|f| {
        if let Some(mut c) = f.get() {
            *_what(&mut c) += _bytes;
            f.set(Some(c));
        }
    });
}

/// What the encoder wants of its next allocation: a hint an allocator may take or ignore. An
/// allocator that ignores it hands out zeroed memory, as stock's does, and the encoder fills
/// what it must itself; so the streams are the same either way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Want {
    /// zeroed memory (every allocation but those below)
    Zeroed,
    /// any contents: the encoder writes every element before it reads it
    Any,
    /// a u32 buffer with every element this value, if the allocator has one (it then calls
    /// `handed_filled`); otherwise any contents, which the encoder fills
    Filled(u32),
}

#[cfg(feature = "std")]
std::thread_local! {
    static WANT: core::cell::Cell<Want> = const { core::cell::Cell::new(Want::Zeroed) };
    static HANDED_FILLED: core::cell::Cell<bool> = const { core::cell::Cell::new(false) };
    static FREEING_FILLED: core::cell::Cell<Option<u32>> = const { core::cell::Cell::new(None) };
    static POISON: core::cell::Cell<bool> = const { core::cell::Cell::new(false) };
}

/// For the allocator: what the encoder wants of the allocation being made.
pub fn want() -> Want {
    #[cfg(feature = "std")]
    return WANT.with(|w| w.get());
    #[cfg(not(feature = "std"))]
    Want::Zeroed
}

/// For the allocator: it is handing out a buffer filled as `Want::Filled` asked.
pub fn handed_filled() {
    #[cfg(feature = "std")]
    HANDED_FILLED.with(|h| h.set(true));
}

/// For the allocator: the buffer being freed has every element this value (it may hand it out
/// again for `Want::Filled` of that value), or None.
pub fn freeing_filled() -> Option<u32> {
    #[cfg(feature = "std")]
    return FREEING_FILLED.with(|f| f.get());
    #[cfg(not(feature = "std"))]
    None
}

/// For tests: the encoder fills the buffers it asked with `Want::Any` with garbage, and checks
/// that the buckets it frees as filled are, so a test can show that what was skipped wasn't
/// needed.
pub fn set_poison(on: bool) {
    #[cfg(feature = "std")]
    POISON.with(|p| p.set(on));
    let _ = on;
}

pub(crate) fn poison() -> bool {
    #[cfg(feature = "std")]
    return POISON.with(|p| p.get());
    #[cfg(not(feature = "std"))]
    false
}

/// An allocation with any contents (`Want::Any`); poisoned with `garbage` in tests.
pub(crate) fn try_alloc_any<T: Copy, A: crate::memory::Allocator<T>>(
    m: &mut A,
    len: usize,
    garbage: T,
) -> Result<A::AllocatedMemory, crate::memory::AllocError> {
    use crate::memory::SliceWrapperMut;
    #[cfg(feature = "std")]
    WANT.with(|w| w.set(Want::Any));
    let r = crate::memory::try_alloc_cell(m, len);
    #[cfg(feature = "std")]
    WANT.with(|w| w.set(Want::Zeroed));
    r.map(|mut mem| {
        if poison() {
            mem.slice_mut().fill(garbage);
        }
        mem
    })
}

/// A u32 allocation with every element `value`: from the allocator if it has one so (true), or
/// any contents for the caller to fill (false).
pub(crate) fn try_alloc_filled<A: crate::memory::Allocator<u32>>(
    m: &mut A,
    len: usize,
    value: u32,
) -> Result<(A::AllocatedMemory, bool), crate::memory::AllocError> {
    #[cfg(feature = "std")]
    {
        WANT.with(|w| w.set(Want::Filled(value)));
        HANDED_FILLED.with(|h| h.set(false));
    }
    let r = crate::memory::try_alloc_cell(m, len);
    #[cfg(feature = "std")]
    WANT.with(|w| w.set(Want::Zeroed));
    #[cfg(feature = "std")]
    let filled = HANDED_FILLED.with(|h| h.replace(false));
    #[cfg(not(feature = "std"))]
    let filled = false;
    r.map(|mem| (mem, filled))
}

/// Frees a u32 buffer whose every element is `value`.
pub(crate) fn free_filled<A: crate::memory::Allocator<u32>>(m: &mut A, mem: A::AllocatedMemory, value: u32) {
    #[cfg(feature = "std")]
    FREEING_FILLED.with(|f| f.set(Some(value)));
    m.free_cell(mem);
    #[cfg(feature = "std")]
    FREEING_FILLED.with(|f| f.set(None));
    let _ = value;
}

/// Manchego: an early stop. Between `stop_begin` and `stop_end` on this thread, the optimal
/// parse sums its first pass's cost estimates (the shortest path's cost, in bits, of each piece);
/// once the sum passes the bound, the parse skips its other passes and the metablock is stored
/// uncompressed, so the call is cheap and its stream useless: the caller only learns it is over.
/// Outside `stop_begin`/`stop_end` nothing is summed and nothing stops, so the streams are stock's.
#[derive(Clone, Copy)]
struct Stop {
    bound: f64,
    pass1: f64,
    stopped: bool,
}

#[cfg(feature = "std")]
std::thread_local! {
    static STOP: core::cell::Cell<Option<Stop>> = const { core::cell::Cell::new(None) };
}

/// Starts summing the first passes' estimates on this thread; stops past `bound` (infinity:
/// never).
pub fn stop_begin(_bound: f64) {
    #[cfg(feature = "std")]
    STOP.with(|s| s.set(Some(Stop { bound: _bound, pass1: 0.0, stopped: false })));
}

/// Ends it: the first passes' summed estimate, and whether the call stopped.
pub fn stop_end() -> (f64, bool) {
    #[cfg(feature = "std")]
    return STOP.with(|s| s.take()).map_or((0.0, false), |s| (s.pass1, s.stopped));
    #[cfg(not(feature = "std"))]
    (0.0, false)
}

/// A first pass ended at this estimate: whether to stop.
#[inline]
pub(crate) fn first_pass(_cost: f64) -> bool {
    #[cfg(feature = "std")]
    return STOP.with(|s| match s.get() {
        Some(mut st) => {
            st.pass1 += _cost;
            st.stopped |= st.pass1 > st.bound;
            s.set(Some(st));
            st.stopped
        }
        None => false,
    });
    #[cfg(not(feature = "std"))]
    false
}

/// Whether the call has stopped (its metablocks are stored uncompressed).
#[inline]
pub(crate) fn stopped() -> bool {
    #[cfg(feature = "std")]
    return STOP.with(|s| s.get().is_some_and(|st| st.stopped));
    #[cfg(not(feature = "std"))]
    false
}
