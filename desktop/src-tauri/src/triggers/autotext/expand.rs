//! Expansion engine: delayed (delimiter-mode) pending matches, case adaptation,
//! phrase expansion + injection (`maybe_expand` / `fire_delayed`), and the shared
//! echo-quiet wait.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use tauri::{Emitter, Manager};

use crate::db::Db;
use crate::domain::case_adapt;
use crate::domain::models::{CaseMode, Macro, Phrase, Segment};
use crate::triggers::Injector;

use super::index::AbbrevIndex;
use super::offer::show_chooser;

/// Does the phrase body contain a macro matching `f`?
fn has_macro(p: &Phrase, f: impl Fn(&Macro) -> bool) -> bool {
    p.body
        .iter()
        .any(|s| matches!(s, Segment::Macro { macro_value } if f(macro_value)))
}

/// Does the phrase need the inputform popup before it can expand?
fn has_inputform(p: &Phrase) -> bool {
    has_macro(p, |m| matches!(m, Macro::InputForm { .. }))
}


// ------------------------------------------------------------------------- //
// 1.4 delimiter-mode pending match (pure state transitions, unit-tested)
// ------------------------------------------------------------------------- //
/// A matched delayed abbreviation parked until the next key decides its fate.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct PendingMatch {
    /// The abbreviation text as typed (what must still end the buffer to fire).
    pub(super) abbr: String,
    /// Candidate phrase ids (may be >1 → chooser on fire, like immediate mode).
    pub(super) ids: Vec<String>,
}

/// What the listener should do with a pending match for a given next key.
/// (Return/Tab are intercepted earlier, before `key_to_char`, so this helper
/// only ever deals with printable chars.)
#[derive(Debug, PartialEq)]
pub(super) enum PendingAction {
    /// Fire the expansion; the delimiter char is re-typed after it.
    Fire(char),
    /// The pending match is dead — drop it and process the key normally.
    Drop,
}

/// The fixed delimiter set: space + common punctuation. Enter/Tab aren't
/// `key_to_char` outputs, so the listener matches them as raw keys
/// (see the `Key::Return | Key::Tab` arm).
fn is_delimiter_char(c: char) -> bool {
    matches!(c, ' ' | ',' | '.' | ';' | ':' | '!' | '?')
}

/// Pure decision for a printable char arriving while a pending match exists.
/// `buffer` is the buffer BEFORE the char is pushed.
pub(super) fn transition_pending(pending: &PendingMatch, ch: char, buffer: &str) -> PendingAction {
    if is_delimiter_char(ch) && buffer.ends_with(&pending.abbr) {
        PendingAction::Fire(ch)
    } else {
        PendingAction::Drop
    }
}

/// Apply case adaptation to every text chunk of a chunk-stream expansion — same
/// transform as the flat view, applied chunk-wise (the transform depends only on
/// the abbreviation, never on surrounding text).
fn apply_case_mode_chunks(
    mut chunks: Vec<crate::domain::models::OutChunk>,
    abbr: &str,
    mode: CaseMode,
    global_on: bool,
) -> Vec<crate::domain::models::OutChunk> {
    for c in &mut chunks {
        if let crate::domain::models::OutChunk::Text(t) = c {
            *t = apply_case_mode(std::mem::take(t), abbr, mode, global_on);
        }
    }
    chunks
}

/// Case adaptation honoring the per-phrase override (1.4):
/// Always → adapt regardless of the global toggle; Never → verbatim;
/// Adapt → follow the global toggle (the previous, default behavior).
fn apply_case_mode(output: String, abbr: &str, mode: CaseMode, global_on: bool) -> String {
    match mode {
        CaseMode::Always => case_adapt(&output, abbr),
        CaseMode::Never => output,
        CaseMode::Adapt => {
            if global_on {
                case_adapt(&output, abbr)
            } else {
                output
            }
        }
    }
}

/// Erase `n` characters with echo suppression on — injected backspaces would
/// otherwise re-enter this listener's buffer (see the inject-on-worker-thread
/// note in `maybe_expand`).
fn erase_suppressed(inj: &dyn Injector, inj_flag: &Arc<AtomicBool>, n: usize) {
    inj_flag.store(true, Ordering::SeqCst);
    crate::triggers::inject::log_if_err(inj.backspace(n), "erase abbreviation");
    inj_flag.store(false, Ordering::SeqCst);
}

// ------------------------------------------------------------------------- //
// Expansion worker (2.1): nothing slow runs on the key-listener thread.
// ------------------------------------------------------------------------- //

/// One expansion to run off the listener thread: erase what was typed, evaluate the
/// phrase (macros may hit the network, run a shell, read a file), deliver, and re-type
/// the delimiter in delayed mode. The listener has already set `inj_flag`.
pub(super) struct ExpansionJob {
    /// Characters to erase first (abbreviation, + delimiter in delayed mode).
    pub erase: usize,
    pub phrase: Arc<Phrase>,
    pub abbr: String,
    pub case_adapt_on: bool,
    pub delim: Option<Delim>,
    pub flag: Arc<AtomicBool>,
    pub last_echo: Arc<Mutex<Option<std::time::Instant>>>,
    pub app: tauri::AppHandle,
}

/// Clears the echo-suppression flag when dropped — after the echoes quiesce on the
/// normal path, and also while unwinding from a panic, which used to leave `inj_flag`
/// stuck `true` and autotext, spellcheck and chord hotkeys dead until restart.
pub(super) struct SuppressionGuard {
    flag: Arc<AtomicBool>,
    last_echo: Arc<Mutex<Option<std::time::Instant>>>,
}

impl SuppressionGuard {
    pub(super) fn new(flag: Arc<AtomicBool>, last_echo: Arc<Mutex<Option<std::time::Instant>>>) -> Self {
        Self { flag, last_echo }
    }
}

impl Drop for SuppressionGuard {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.flag.store(false, Ordering::SeqCst);
        } else {
            quiet_clear(&self.flag, &self.last_echo);
        }
    }
}

/// Expansion jobs queued or running — lets Quit wait for an in-flight delivery
/// instead of exiting halfway through typing it.
static EXPANSIONS_IN_FLIGHT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Number of expansion jobs queued or running.
pub fn expansions_in_flight() -> usize {
    EXPANSIONS_IN_FLIGHT.load(Ordering::SeqCst)
}

/// Bounded so a stuck job (or a key-repeat storm) can't queue unbounded work.
const EXPANSION_QUEUE: usize = 16;

static EXPANSION_TX: std::sync::OnceLock<std::sync::mpsc::SyncSender<ExpansionJob>> =
    std::sync::OnceLock::new();

/// Queue a job on the single expansion worker (started on first use). Jobs run in
/// order, so two quick expansions can't interleave their keystrokes. If the queue is
/// full the job is dropped (and its suppression flag released) rather than blocking
/// the listener.
pub(super) fn enqueue_expansion(job: ExpansionJob) {
    let tx = EXPANSION_TX.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::sync_channel::<ExpansionJob>(EXPANSION_QUEUE);
        std::thread::Builder::new()
            .name("expansion-worker".into())
            .spawn(move || {
                for job in rx {
                    let flag = Arc::clone(&job.flag);
                    // Decrement however the job ends (normal, error, panic).
                    struct InFlight;
                    impl Drop for InFlight {
                        fn drop(&mut self) {
                            EXPANSIONS_IN_FLIGHT.fetch_sub(1, Ordering::SeqCst);
                        }
                    }
                    let _in_flight = InFlight;
                    // A panicking job must not kill the worker (every later expansion
                    // would then be dropped silently). The guard inside the job has
                    // already released the flag; this is belt and braces.
                    if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run_expansion(job)))
                        .is_err()
                    {
                        flag.store(false, Ordering::SeqCst);
                        log_error!("expansion job panicked; worker continues");
                    }
                }
            })
            .expect("spawn expansion worker");
        tx
    });
    EXPANSIONS_IN_FLIGHT.fetch_add(1, Ordering::SeqCst);
    if let Err(e) = tx.try_send(job) {
        EXPANSIONS_IN_FLIGHT.fetch_sub(1, Ordering::SeqCst);
        let job = match e {
            std::sync::mpsc::TrySendError::Full(j) | std::sync::mpsc::TrySendError::Disconnected(j) => j,
        };
        job.flag.store(false, Ordering::SeqCst);
        log_error!("expansion queue full — dropped {:?}", job.abbr);
    }
}

fn run_expansion(job: ExpansionJob) {
    let _guard = SuppressionGuard::new(Arc::clone(&job.flag), Arc::clone(&job.last_echo));
    let state = job.app.state::<crate::AppState>();
    let db = state.db.clone();
    let inj = state.injector.clone();
    // Erase first so the abbreviation disappears at once, even if evaluation is slow.
    crate::triggers::inject::log_if_err(inj.backspace(job.erase), "erase abbreviation");
    match tauri::async_runtime::block_on(db.expand_chunks_with_clip(&job.phrase, &HashMap::new(), None)) {
        Ok(chunks) => {
            let chunks = apply_case_mode_chunks(chunks, &job.abbr, job.phrase.case_mode, job.case_adapt_on);
            crate::triggers::inject::log_if_err(
                crate::triggers::inject::deliver_chunks(&*inj, job.phrase.content_type, &chunks),
                "deliver",
            );
            if let Some(d) = job.delim {
                retype_delimiter(&inj, d);
            }
            // Usage stats (1.4): counted once delivered.
            let _ = db.record_usage(&job.phrase.id);
        }
        Err(e) => {
            crate::notify::error(
                crate::notify::Kind::Expansion,
                &format!("PhraseXp: couldn't expand {:?}", job.abbr),
                &e.to_string(),
            );
            let _ = job.app.emit("phrase-error", format!("{e}"));
            if let Some(d) = job.delim {
                retype_delimiter(&inj, d);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn maybe_expand(
    buffer: &mut String,
    idx: &Mutex<AbbrevIndex>,
    db: &Db,
    inj: &dyn Injector,
    inj_flag: &Arc<AtomicBool>,
    case_adapt_flag: &AtomicBool,
    current: &Mutex<Option<String>>,
    last_echo: &Arc<Mutex<Option<std::time::Instant>>>,
    app: &tauri::AppHandle,
) {
    let matched = idx.lock().map(|i| i.match_suffix(buffer)).ok().flatten();
    let Some((abbr, ids)) = matched else {
        // Diagnostic: what the buffer holds when a word completes, so a mismatch between
        // typed keys and indexed abbreviations is visible instead of silent.
        if buffer.ends_with([' ', '\n', '\t']) {
            if crate::debug_typed_enabled() {
                crate::debug_log(&format!("word done, no match: {buffer:?}"));
            } else {
                crate::debug_log(&format!("word done, no match ({} chars)", buffer.chars().count()));
            }
        }
        return;
    };
    crate::debug_log(&format!("match {abbr:?} → {} phrase(s)", ids.len()));

    if ids.len() > 1 {
        // Multi-match: erase the typed abbreviation and surface a chooser.
        erase_suppressed(inj, inj_flag, abbr.chars().count());
        buffer.clear();
        show_chooser(app, ids);
        return;
    }

    let id = &ids[0];
    // Cache-first: the index holds parsed phrases from rebuild time, so the hot
    // path skips the per-expansion DB read + JSON parse/decrypt entirely. Misses
    // (sensitive phrases, freshly-edited rows) fall back to the DB.
    let phrase: std::sync::Arc<Phrase> = {
        let cached = idx.lock().ok().and_then(|i| i.cached_phrase(id));
        match cached {
            Some(p) => p,
            None => match db.get_phrase(id) {
                Ok(Some(p)) => std::sync::Arc::new(p),
                _ => return,
            },
        }
    };
    if phrase.deleted_at.is_some() || has_inputform(&phrase) {
        return; // inputform phrases need the popup; skip silent expansion.
    }
    // App scoping — only fire for this phrase if its app_scope matches the focused window.
    if let Some(scope) = &phrase.app_scope {
        let cur = current.lock().map(|g| g.clone()).ok().flatten();
        if !crate::triggers::app_context::scope_active(scope, &cur) {
            return; // wrong application focused
        }
    }

    // Everything from here runs on the expansion worker: a macro can be slow (AI,
    // {cite}, a nested AI phrase, a shell command), and the listener must keep
    // processing keys. Injection must happen off the listener thread anyway: rdev
    // (XRecord) sees our XTest keystrokes as echoes, and they must be suppressed live.
    inj_flag.store(true, Ordering::SeqCst);
    if let Ok(mut t) = last_echo.lock() {
        *t = None; // the listener sets it on the first echo
    }
    buffer.clear();
    enqueue_expansion(ExpansionJob {
        erase: abbr.chars().count(),
        phrase,
        abbr,
        case_adapt_on: case_adapt_flag.load(Ordering::Relaxed),
        delim: None,
        flag: Arc::clone(inj_flag),
        last_echo: Arc::clone(last_echo),
        app: app.clone(),
    });
}

/// 1.4 delimiter mode: fire a parked pending match. The user typed `abbr` then a
/// delimiter (already delivered to the app — rdev can't suppress keys), so the
/// injection erases abbr + the delimiter, expands, and re-types the delimiter
/// after the expansion (or the raw Return/Tab key for key delimiters).
#[allow(clippy::too_many_arguments)]
pub(super) fn fire_delayed(
    pending: &PendingMatch,
    delim: Delim,
    buffer: &mut String,
    idx: &Mutex<AbbrevIndex>,
    db: &Db,
    inj_flag: &Arc<AtomicBool>,
    last_echo: &Arc<Mutex<Option<std::time::Instant>>>,
    case_adapt_flag: &AtomicBool,
    current: &Mutex<Option<String>>,
    app: &tauri::AppHandle,
) {
    let abbr = pending.abbr.clone();
    let ids = pending.ids.clone();
    // Erase abbreviation + delimiter, then either the chooser (multi) or the phrase.
    let erase = abbr.chars().count() + 1; // +1 for the delimiter
    inj_flag.store(true, Ordering::SeqCst);
    let state = app.state::<crate::AppState>();
    let inj_arc = state.injector.clone();
    if ids.len() > 1 {
        crate::triggers::inject::log_if_err(inj_arc.backspace(erase), "erase abbreviation");
        inj_flag.store(false, Ordering::SeqCst);
        buffer.clear();
        show_chooser(app, ids);
        return;
    }
    let id = ids[0].clone();
    // Cache-first, same as maybe_expand (index holds parsed phrases from rebuild).
    let phrase: std::sync::Arc<Phrase> = {
        let cached = idx.lock().ok().and_then(|i| i.cached_phrase(&id));
        match cached {
            Some(p) => p,
            None => match db.get_phrase(&id) {
                Ok(Some(p)) => std::sync::Arc::new(p),
                _ => {
                    // Phrase vanished while pending: leave the user's text as typed.
                    inj_flag.store(false, Ordering::SeqCst);
                    return;
                }
            },
        }
    };
    if phrase.deleted_at.is_some() || has_inputform(&phrase) {
        inj_flag.store(false, Ordering::SeqCst);
        return; // inputform phrases need the popup; the delimiter just stands.
    }
    if let Some(scope) = &phrase.app_scope {
        let cur = current.lock().map(|g| g.clone()).ok().flatten();
        if !crate::triggers::app_context::scope_active(scope, &cur) {
            inj_flag.store(false, Ordering::SeqCst);
            return;
        }
    }

    // Erase, expand, deliver and re-type the delimiter on the expansion worker.
    if let Ok(mut t) = last_echo.lock() {
        *t = None;
    }
    buffer.clear();
    enqueue_expansion(ExpansionJob {
        erase,
        phrase,
        abbr,
        case_adapt_on: case_adapt_flag.load(Ordering::Relaxed),
        delim: Some(delim),
        flag: Arc::clone(inj_flag),
        last_echo: Arc::clone(last_echo),
        app: app.clone(),
    });
}

/// The delimiter that fired a delayed expansion: a printable char, or a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Delim {
    Char(char),
    Key(crate::triggers::inject::NamedKey),
}

/// Re-type the delimiter that fired a delayed expansion, through the active injector
/// (so ydotool works on Wayland). Tab used to be re-emitted as Return — submitting
/// forms — via a raw enigo tap that also bypassed ydotool.
pub(super) fn retype_delimiter(inj: &Arc<dyn Injector>, delim: Delim) {
    let r = match delim {
        Delim::Char(c) => inj.type_text(&c.to_string()),
        Delim::Key(k) => inj.tap_key(k),
    };
    crate::triggers::inject::log_if_err(r, "retype delimiter");
}

/// Longest `quiet_clear` may hold the suppression flag after an injection.
const QUIET_CLEAR_MAX: std::time::Duration = std::time::Duration::from_millis(1500);

/// Wait for injected echoes to quiesce, then clear the suppression flag
/// (shared tail of the delayed-mode injection workers). Sleeps on the shared
/// echo condvar instead of polling the clock: the listener pings after every
/// observed echo, so a worker wakes only when something actually happened.
/// Phase 1 waits (bounded 500 ms) for the first echo; phase 2 waits out the
/// 60 ms quiet gap after the last one. No echo at all → immediate release
/// after the phase-1 deadline, same as the old polling loop.
pub(super) fn quiet_clear(
    flag: &Arc<AtomicBool>,
    last_echo: &Arc<Mutex<Option<std::time::Instant>>>,
) {
    let quiet_gap = std::time::Duration::from_millis(60);
    // Hard cap on the whole wait. rdev can't tell our echoes from real keys, so a user
    // who keeps typing refreshes the echo stamp forever — phase 2 used to never end,
    // and every key was swallowed while the flag stayed up.
    let hard_deadline = std::time::Instant::now() + QUIET_CLEAR_MAX;
    let mut guard = last_echo.lock().unwrap_or_else(|e| e.into_inner());
    *guard = None;
    // Phase 1 — wait for the first echo, bounded (an expansion can produce none).
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(500);
    while guard.is_none() {
        let now = std::time::Instant::now();
        if now >= deadline {
            break;
        }
        let (g, _t) = crate::triggers::inject::ECHO_CV
            .wait_timeout(guard, deadline - now)
            .unwrap_or_else(|e| e.into_inner());
        guard = g;
    }
    // Phase 2 — wait out the quiet gap after the last echo, never past the hard cap.
    loop {
        let elapsed_since_echo = guard.map(|t| t.elapsed()).unwrap_or_default();
        if guard.is_none() || elapsed_since_echo >= quiet_gap {
            break;
        }
        let now = std::time::Instant::now();
        if now >= hard_deadline {
            crate::debug_log("quiet_clear: echoes never quiesced; releasing at the hard cap");
            break;
        }
        let wait = (quiet_gap - elapsed_since_echo).min(hard_deadline - now);
        let (g, _t) = crate::triggers::inject::ECHO_CV
            .wait_timeout(guard, wait)
            .unwrap_or_else(|e| e.into_inner());
        guard = g;
    }
    flag.store(false, Ordering::SeqCst);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::triggers::autotext::index::phrase;

    #[test]
    fn quiet_clear_releases_at_the_hard_cap_under_endless_echoes() {
        let flag = Arc::new(AtomicBool::new(true));
        let le = Arc::new(Mutex::new(None));
        let stop = Arc::new(AtomicBool::new(false));
        let (l2, s2) = (Arc::clone(&le), Arc::clone(&stop));
        let pinger = std::thread::spawn(move || {
            while !s2.load(Ordering::SeqCst) {
                *l2.lock().unwrap() = Some(std::time::Instant::now());
                crate::triggers::inject::notify_echo();
                std::thread::sleep(std::time::Duration::from_millis(15));
            }
        });
        let start = std::time::Instant::now();
        quiet_clear(&flag, &le);
        let took = start.elapsed();
        stop.store(true, Ordering::SeqCst);
        pinger.join().unwrap();
        assert!(!flag.load(Ordering::SeqCst));
        assert!(took < QUIET_CLEAR_MAX + std::time::Duration::from_millis(400), "took {took:?}");
    }

    #[test]
    fn suppression_guard_releases_the_flag_on_panic_and_normal_exit() {
        let flag = Arc::new(AtomicBool::new(true));
        let le = Arc::new(Mutex::new(None));
        let (f2, l2) = (Arc::clone(&flag), Arc::clone(&le));
        let r = std::thread::spawn(move || {
            let _g = SuppressionGuard::new(f2, l2);
            panic!("worker died mid-injection");
        })
        .join();
        assert!(r.is_err());
        assert!(!flag.load(Ordering::SeqCst), "flag stuck after panic");

        flag.store(true, Ordering::SeqCst);
        drop(SuppressionGuard::new(Arc::clone(&flag), Arc::clone(&le)));
        assert!(!flag.load(Ordering::SeqCst));
    }

    #[test]
    fn delimiter_keys_are_retyped_as_themselves() {
        use crate::triggers::inject::{test_injector::RecordingInjector, NamedKey};
        let rec = Arc::new(RecordingInjector::new());
        let inj: Arc<dyn Injector> = rec.clone();
        retype_delimiter(&inj, Delim::Key(NamedKey::Tab));
        retype_delimiter(&inj, Delim::Key(NamedKey::Return));
        retype_delimiter(&inj, Delim::Char(','));
        assert_eq!(
            rec.snapshot(),
            vec!["tap_key(Tab)", "tap_key(Return)", "type_text(\",\")"]
        );
    }

    #[test]
    fn inputform_detected() {
        let with_input = phrase(
            "p",
            Some("hi"),
            vec![Segment::Macro {
                macro_value: Macro::InputForm {
                    field: "n".into(),
                    kind: Default::default(),
                    options: vec![],
                },
            }],
        );
        let plain = phrase("p", Some("hi"), vec![Segment::Text { text: "Hi".into() }]);
        assert!(has_inputform(&with_input));
        assert!(!has_inputform(&plain));
    }

    #[test]
    fn transition_pending_fires_on_delimiter_and_drops_otherwise() {
        let p = PendingMatch {
            abbr: "sig".into(),
            ids: vec!["p1".into()],
        };
        // fire: delimiter + buffer still ends with the abbr
        assert_eq!(
            transition_pending(&p, ' ', "hi sig"),
            PendingAction::Fire(' ')
        );
        for d in [',', '.', ';', ':', '!', '?'] {
            assert_eq!(transition_pending(&p, d, "hi sig"), PendingAction::Fire(d));
        }
        // drop: ordinary letter
        assert_eq!(transition_pending(&p, 'n', "hi sig"), PendingAction::Drop);
        // drop: delimiter but the buffer moved on (abbr no longer a suffix)
        assert_eq!(transition_pending(&p, ' ', "hi sign"), PendingAction::Drop);
    }

    #[test]
    fn is_delimiter_char_covers_punctuation_only() {
        assert!(is_delimiter_char(' '));
        assert!(is_delimiter_char(','));
        assert!(!is_delimiter_char('a'));
        assert!(!is_delimiter_char('/'));
    }

    #[test]
    fn apply_case_mode_respects_per_phrase_override() {
        use crate::domain::models::CaseMode;
        // body "hello there", abbr "SIG" → ALL CAPS adaptation
        let adapted = "HELLO THERE".to_string();
        let raw = "hello there".to_string();
        assert_eq!(
            apply_case_mode(raw.clone(), "SIG", CaseMode::Always, false),
            adapted
        );
        assert_eq!(
            apply_case_mode(raw.clone(), "sig", CaseMode::Always, false),
            raw.clone()
        );
        assert_eq!(
            apply_case_mode(raw.clone(), "SIG", CaseMode::Never, true),
            raw.clone()
        );
        assert_eq!(
            apply_case_mode(raw.clone(), "SIG", CaseMode::Adapt, true),
            adapted
        );
        assert_eq!(
            apply_case_mode(raw.clone(), "SIG", CaseMode::Adapt, false),
            raw
        );
    }
}
