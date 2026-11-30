//! Thread supervision (2.7): long-running background threads restart after a panic
//! instead of dying silently, and their health is visible to the status view.

use std::collections::BTreeMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Mutex;

/// Health of one supervised thread.
#[derive(Debug, Clone, Default, serde::Serialize, PartialEq, Eq)]
pub struct ThreadHealth {
    /// Times the thread panicked (and was restarted, up to the limit).
    pub panics: u32,
    /// False once it exited for good: it gave up after too many panics, or returned.
    pub alive: bool,
    /// Message of the most recent panic.
    pub last_panic: Option<String>,
}

static HEALTH: Mutex<BTreeMap<&'static str, ThreadHealth>> = Mutex::new(BTreeMap::new());

/// Restarts allowed before a crash-looping thread is left down.
const MAX_RESTARTS: u32 = 5;

fn update(name: &'static str, f: impl FnOnce(&mut ThreadHealth)) {
    let mut map = HEALTH.lock().unwrap_or_else(|e| e.into_inner());
    f(map.entry(name).or_default());
}

/// Snapshot of every supervised thread's health.
pub fn health() -> BTreeMap<&'static str, ThreadHealth> {
    HEALTH.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// True when any supervised thread has panicked or is down.
pub fn degraded() -> bool {
    health().values().any(|h| h.panics > 0 || !h.alive)
}

fn panic_message(p: &(dyn std::any::Any + Send)) -> String {
    p.downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| p.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown panic".into())
}

/// Run `body` on a named thread. If it panics, log it, record it, and run it again
/// after a backoff (1 s, 2 s, 4 s, …), at most [`MAX_RESTARTS`] times. A normal return
/// ends the thread.
pub fn spawn_supervised<F>(name: &'static str, body: F) -> std::thread::JoinHandle<()>
where
    F: Fn() + Send + 'static,
{
    update(name, |h| h.alive = true);
    std::thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            let mut restarts = 0u32;
            loop {
                match catch_unwind(AssertUnwindSafe(&body)) {
                    Ok(()) => break,
                    Err(p) => {
                        let msg = panic_message(&*p);
                        crate::notify::error(
                            crate::notify::Kind::ThreadRestart,
                            "PhraseXp hit an internal error",
                            &format!("{name} crashed and is restarting: {msg}"),
                        );
                        update(name, |h| {
                            h.panics += 1;
                            h.last_panic = Some(msg);
                        });
                        if restarts >= MAX_RESTARTS {
                            log_error!("thread {name} gave up after {restarts} restarts");
                            break;
                        }
                        std::thread::sleep(std::time::Duration::from_secs(1 << restarts.min(5)));
                        restarts += 1;
                    }
                }
            }
            update(name, |h| h.alive = false);
        })
        .expect("spawn supervised thread")
}

/// Call `f`, recording (not propagating) a panic under `name`. For callbacks that
/// run inside a foreign loop (the key listener) where unwinding must stop here.
pub fn guard<R>(name: &'static str, f: impl FnOnce() -> R) -> Option<R> {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(r) => Some(r),
        Err(p) => {
            let msg = panic_message(&*p);
            log_error!("{name} panicked (recovered): {msg}");
            update(name, |h| {
                h.alive = true;
                h.panics += 1;
                h.last_panic = Some(msg);
            });
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::Arc;

    #[test]
    fn panicking_body_is_restarted_and_recorded() {
        let runs = Arc::new(AtomicU32::new(0));
        let r = Arc::clone(&runs);
        spawn_supervised("test-restart", move || {
            if r.fetch_add(1, Ordering::SeqCst) == 0 {
                panic!("first run fails");
            }
        })
        .join()
        .unwrap();
        assert_eq!(runs.load(Ordering::SeqCst), 2, "restarted once, then returned");
        let h = health()["test-restart"].clone();
        assert_eq!(h.panics, 1);
        assert!(!h.alive);
        assert_eq!(h.last_panic.as_deref(), Some("first run fails"));
    }

    #[test]
    fn guard_swallows_and_records_a_panic() {
        assert_eq!(guard("test-guard", || 7), Some(7));
        assert_eq!(guard("test-guard", || -> i32 { panic!("cb") }), None);
        assert_eq!(health()["test-guard"].panics, 1);
    }
}
