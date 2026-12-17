//! Manchego: counts of the bytes the encoder fills itself (beyond what its allocator hands out),
//! for measuring a call's memory traffic. Off unless `start` was called on this thread; then each
//! counted fill costs a thread-local add. Without the `std` feature it counts nothing.

/// Bytes filled by the encoder, by what it filled.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Fills {
    /// the H10 hasher's bucket table set to its invalid position (at creation and in Prepare)
    pub h10_buckets: usize,
    /// the Zopfli nodes reset before each pass (BrotliInitZopfliNodes)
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
