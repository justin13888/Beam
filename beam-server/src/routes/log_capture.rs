//! Capturing the `tracing` events one test emits.
//!
//! A test asserting what a 5xx logged reads Kynos's `kynos::error` event,
//! whose callsite every test in the binary shares. `tracing` caches each
//! callsite's interest globally, computed over the dispatchers alive when it
//! is (re)built; with only per-thread subscribers, a concurrent test with none
//! can store `never` for that callsite after this test's subscriber rebuilt
//! it, and the event is then skipped on every thread. Under load that made the
//! assertion see no event at all.
//!
//! [`capture`] first installs, once per binary, a global subscriber enabled at
//! `ERROR` that discards what it receives. Every interest computation then
//! includes it, so no `ERROR` callsite can be cached as `never`, and the
//! global maximum level never falls below `ERROR`. The capturing subscriber
//! itself is per-thread, so tests do not read each other's events.

use std::sync::{Arc, Mutex, Once};

use tracing::subscriber::DefaultGuard;

/// Events formatted as text, as an operator's log shows them.
#[derive(Clone, Default)]
pub(crate) struct CapturedLogs(Arc<Mutex<Vec<u8>>>);

impl CapturedLogs {
    /// Everything captured since the last [`Self::clear`].
    pub(crate) fn text(&self) -> String {
        String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
    }

    /// The captured lines at `ERROR`.
    pub(crate) fn errors(&self) -> Vec<String> {
        self.text()
            .lines()
            .filter(|line| line.contains(" ERROR "))
            .map(str::to_owned)
            .collect()
    }

    /// Asserts exactly one `ERROR` event was captured, carrying each of
    /// `expected`: none, or more than one -- a fault reported twice -- fails.
    pub(crate) fn assert_one_error_containing(&self, expected: &[&str]) {
        let errors = self.errors();
        let [event] = errors.as_slice() else {
            panic!(
                "one ERROR event per fault, not {}: {}",
                errors.len(),
                self.text()
            );
        };
        for expected in expected {
            assert!(
                event.contains(expected),
                "the event lacks {expected:?}: {event}"
            );
        }
    }

    pub(crate) fn clear(&self) {
        self.0.lock().unwrap().clear();
    }
}

/// Captures this thread's events until the guard drops.
pub(crate) fn capture() -> (CapturedLogs, DefaultGuard) {
    static GLOBAL: Once = Once::new();
    GLOBAL.call_once(|| {
        // Another test binary's subscriber cannot be here: each binary is its
        // own process. Ignoring the error keeps a second caller harmless.
        let _ = tracing::subscriber::set_global_default(
            tracing_subscriber::fmt()
                .with_max_level(tracing::Level::ERROR)
                .with_writer(std::io::sink)
                .finish(),
        );
    });
    let logs = CapturedLogs::default();
    let guard = tracing::subscriber::set_default(
        tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer({
                let logs = logs.clone();
                move || LogWriter(logs.0.clone())
            })
            .finish(),
    );
    (logs, guard)
}

/// A `tracing` writer appending to a shared buffer.
struct LogWriter(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for LogWriter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
