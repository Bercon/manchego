//! The build log: what a build found and decided along the way (the passes, the search's starts and
//! walks, the files written), kept for data/build.log instead of the console. Collected only after
//! `start`, so library callers (the tests) keep nothing.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

static LOG: Mutex<Option<String>> = Mutex::new(None);
static ECHO: AtomicBool = AtomicBool::new(false);

/// Starts collecting (and drops anything collected before); with `echo` each line is also printed
/// (--verbose).
pub fn start(echo: bool) {
    *LOG.lock().unwrap() = Some(String::new());
    ECHO.store(echo, Ordering::Relaxed);
}

/// One line of the log; nothing when not collecting.
pub fn note(line: &str) {
    if ECHO.load(Ordering::Relaxed) {
        println!("{line}");
    }
    if let Some(log) = LOG.lock().unwrap().as_mut() {
        log.push_str(line);
        log.push('\n');
    }
}

/// The log so far, emptied.
pub fn take() -> String {
    LOG.lock().unwrap().as_mut().map_or_else(String::new, std::mem::take)
}

/// `note!("...", args)`: a line of the build log.
#[macro_export]
macro_rules! note {
    ($($t:tt)*) => { $crate::log::note(&format!($($t)*)) };
}
