//! `--debug profile`: the time of each step of a candidate, summed over every worker thread.
//! Off (the default) a step costs one relaxed load.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Instant;

static ON: AtomicBool = AtomicBool::new(false);

/// The steps of a candidate, in order.
#[derive(Clone, Copy)]
pub enum Step {
    /// the worker's copy of the parent state
    Clone,
    Mutate,
    ApplyNames,
    /// the declarations the move changed printed
    Print,
    /// the page from its template, the declarations' prints and the names
    Page,
    /// the page's bytes and their key
    Key,
    /// the cache lookup (hits and misses) and the insert after a miss, not the Brotli between
    Cache,
    /// the page compressed: Brotli (misses only), or PPMd for a ZIP
    Brotli,
    /// the parent's coding carried over to the page (search::coded)
    Follow,
    /// another coding of the parent's page, for a move that left the page as it was
    Refine,
}

const NAMES: [&str; 10] = [
    "clone the parent", "mutate", "apply names", "print the shaders", "assemble the page", "page bytes and key", "cache lookup", "Brotli",
    "carry the coding", "change the coding",
];

static NANOS: [AtomicU64; NAMES.len()] = [const { AtomicU64::new(0) }; NAMES.len()];
static CALLS: [AtomicU64; NAMES.len()] = [const { AtomicU64::new(0) }; NAMES.len()];

pub fn enable() {
    ON.store(true, Ordering::Relaxed);
    for k in 0..NAMES.len() {
        NANOS[k].store(0, Ordering::Relaxed);
        CALLS[k].store(0, Ordering::Relaxed);
    }
}

/// `f`, timed as `step` when profiling.
#[inline]
pub fn time<T>(step: Step, f: impl FnOnce() -> T) -> T {
    if !ON.load(Ordering::Relaxed) {
        return f();
    }
    let t = Instant::now();
    let out = f();
    NANOS[step as usize].fetch_add(t.elapsed().as_nanos() as u64, Ordering::Relaxed);
    CALLS[step as usize].fetch_add(1, Ordering::Relaxed);
    out
}

/// The report: per step its calls, mean ms per call, ms per candidate (`candidates`: the
/// candidates costed) and share of the total thread time.
pub fn report(candidates: u64) -> Vec<String> {
    if !ON.load(Ordering::Relaxed) {
        return Vec::new();
    }
    let total: u64 = NANOS.iter().map(|n| n.load(Ordering::Relaxed)).sum();
    let mut out = vec![
        format!("Cost profile ({candidates} candidates; ms summed over the threads):"),
        format!("  {:<20} {:>9} {:>9} {:>11} {:>6}", "step", "calls", "ms/call", "ms/candid.", "share"),
    ];
    let zip = crate::compress::bootstrap_in_use() == crate::compress::Bootstrap::Zip;
    for (k, name) in NAMES.iter().enumerate() {
        let name = if zip && *name == "Brotli" { "PPMd" } else { name };
        let (n, c) = (NANOS[k].load(Ordering::Relaxed) as f64, CALLS[k].load(Ordering::Relaxed));
        out.push(format!(
            "  {name:<20} {c:>9} {:>9.3} {:>11.3} {:>5.1}%",
            if c > 0 { n / c as f64 / 1e6 } else { 0.0 },
            n / candidates.max(1) as f64 / 1e6,
            100.0 * n / total.max(1) as f64
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_are_timed_when_on() {
        assert_eq!(time(Step::Mutate, || 7), 7);
        enable();
        time(Step::Brotli, || std::thread::sleep(std::time::Duration::from_millis(2)));
        let r = report(1);
        assert_eq!(r.len(), 2 + NAMES.len());
        let row = r.iter().find(|l| l.contains("Brotli")).unwrap();
        assert!(!row.contains(" 0.000 "), "{r:?}");
        ON.store(false, Ordering::Relaxed);
        assert!(report(1).is_empty());
    }
}
