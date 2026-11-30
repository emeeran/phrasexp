//! Autotext / spellcheck / listener status and diagnostics commands.

use super::*;

// -- Autotext -------------------------------------------------------------- //
#[derive(Debug, serde::Serialize)]
pub struct AutotextStatus {
    pub enabled: bool,
    pub running: bool,
    pub events_seen: u64,
    pub abbreviations: usize,
    /// macOS only: the Accessibility grant (None elsewhere). False means the listener
    /// runs but macOS silently drops every event.
    pub accessibility_granted: Option<bool>,
    /// macOS only: Secure Input is suppressing global taps (password field focused).
    pub secure_input_active: Option<bool>,
    /// A supervised background thread panicked or is down, or the last index rebuild
    /// failed — expansion may be partially broken even though `running` is true.
    pub degraded: bool,
    /// Per-thread health (panic counts, last panic message).
    pub threads: std::collections::BTreeMap<&'static str, crate::supervise::ThreadHealth>,
}

#[tauri::command]
pub fn autotext_status(state: State<'_, AppState>) -> AutotextStatus {
    let perms = crate::platform::permissions();
    AutotextStatus {
        enabled: state.autotext_enabled.load(Ordering::Relaxed),
        running: state.autotext_running.load(Ordering::Relaxed),
        events_seen: state.autotext_events.load(Ordering::Relaxed),
        abbreviations: state.abbrev_index.lock().map(|i| i.len()).unwrap_or(0),
        accessibility_granted: perms.accessibility_granted,
        secure_input_active: perms.secure_input_active,
        degraded: crate::supervise::degraded() || INDEX_DEGRADED.load(Ordering::Relaxed),
        threads: crate::supervise::health(),
    }
}

/// Diagnostics for Settings → About (4.3): listener health, injector backend, log
/// location and the last log lines. Secrets never appear here: the log holds no
/// settings values, and typed text is only logged at PHRASEXP_DEBUG=2.
#[derive(Debug, serde::Serialize)]
pub struct Diagnostics {
    pub version: &'static str,
    pub os: &'static str,
    pub session: String,
    pub status: AutotextStatus,
    pub log_dir: Option<String>,
    pub log_tail: Vec<String>,
}

#[tauri::command]
pub fn diagnostics(state: State<'_, AppState>) -> Diagnostics {
    let session = std::env::var("XDG_SESSION_TYPE")
        .or_else(|_| std::env::var("WAYLAND_DISPLAY").map(|_| "wayland".into()))
        .unwrap_or_else(|_| "unknown".into());
    Diagnostics {
        version: env!("CARGO_PKG_VERSION"),
        os: std::env::consts::OS,
        session,
        status: autotext_status(state),
        log_dir: crate::applog::dir().map(|d| d.to_string_lossy().into_owned()),
        log_tail: crate::applog::tail(200),
    }
}

/// Offer-mode: apply a chosen correction. Validates `corrected` was an offered candidate,
/// then echo-suppresses `backspace(orig + space) + type(corrected + space)` into the
/// re-focused text app. Returns false (no-op) if no valid pending offer exists.
#[tauri::command]
pub fn apply_correction(
    corrected: String,
    state: State<'_, AppState>,
    app: tauri::AppHandle,
) -> Result<bool, ApiError> {
    let Some(orig) = crate::triggers::autotext::take_pending_offer(
        &corrected,
        &state.spellcheck_offer,
        &state.spellcheck_offer_candidates,
    ) else {
        return Ok(false);
    };
    clear_spellcheck_offer(&state);
    // Learn-on-accept: the user chose this correction, so persist the typo→correction
    // pair. Next occurrence corrects via exact-match (no popup, no re-ranking). `orig`
    // may carry punctuation wrappers ("(teh,") — learn the clean core so future
    // occurrences match regardless of wrappers.
    let core_pair = crate::triggers::autotext::learn_pair_from_offer(&orig, &corrected);
    if let Some((typo, fixed)) = core_pair {
        if let Ok(mut g) = state.spellcheck_learned.lock() {
            g.insert(typo.clone(), fixed.clone());
        }
        let _ = state.db.add_spellcheck_learned(&typo, &fixed);
    }
    crate::triggers::autotext::inject_with_suppression(
        &app,
        &state.autotext_injecting,
        &state.autotext_last_echo,
        move |inj| {
            crate::triggers::autotext::inject_correction(&orig, &corrected, inj);
        },
    );
    Ok(true)
}

/// Offer-mode "delete typed word" (Backspace while the popup is open): erase the offered word
/// and its trailing space from the field. Unlike `apply_correction` there's no candidate to
/// validate, so this does NOT go through `take_pending_offer` — the backspace count is derived
/// from the stored RAW offer token itself (set by the listener), so a rogue frontend can't drive
/// an arbitrary `backspace(N)` count.
#[tauri::command]
pub fn delete_offer_word(
    state: State<'_, AppState>,
    app: tauri::AppHandle,
) -> Result<bool, ApiError> {
    let Some(orig) = state.spellcheck_offer.lock().ok().and_then(|g| g.clone()) else {
        return Ok(false);
    };
    clear_spellcheck_offer(&state);
    crate::triggers::autotext::inject_with_suppression(
        &app,
        &state.autotext_injecting,
        &state.autotext_last_echo,
        move |inj| {
            crate::triggers::autotext::inject_delete_word(&orig, inj);
        },
    );
    Ok(true)
}

/// Clear the pending spellcheck offer + ask the listener to drop its now-stale
/// thread-local buffer.
pub(crate) fn clear_spellcheck_offer(state: &State<'_, AppState>) {
    if let Ok(mut g) = state.spellcheck_offer.lock() {
        *g = None;
    }
    if let Ok(mut g) = state.spellcheck_offer_candidates.lock() {
        *g = Vec::new();
    }
    state.spellcheck_buffer_clear.store(true, Ordering::SeqCst);
}

/// Offer-mode "Add to dictionary": persist the word to the ignore list so it won't be
/// offered again, and update the runtime set immediately.
#[tauri::command]
pub fn spellcheck_ignore_word(
    word: String,
    state: State<'_, AppState>,
    app: tauri::AppHandle,
) -> Result<(), ApiError> {
    use tauri::Emitter;
    let w = word.trim().to_lowercase();
    if w.is_empty() {
        return Ok(());
    }
    // Runtime set update must happen regardless of persistence outcome.
    if let Ok(mut guard) = state.spellcheck_ignore.lock() {
        guard.insert(w.clone());
    }
    let _ = state.db.add_spellcheck_ignore(&w);
    let _ = app.emit("spellcheck-learned", w);
    Ok(())
}

/// Run `f` on the GTK main thread and block until it completes. Raw X11 calls share the X
/// display connection with GTK (which does its own X access on the main thread), so they must
/// be serialized there or they race / silently no-op.
pub(crate) fn on_main<R: Send + 'static>(
    app: &tauri::AppHandle,
    f: impl FnOnce(&tauri::AppHandle) -> R + Send + 'static,
) -> Option<R> {
    let (tx, rx) = std::sync::mpsc::channel();
    let app2 = app.clone();
    // If scheduling fails, `tx` drops with the closure and rx.recv() returns Err → None.
    let _ = app.run_on_main_thread(move || {
        let _ = tx.send(f(&app2));
    });
    rx.recv().ok()
}

/// Force keyboard focus onto the popup window. Called by the frontend after the offer/chooser
/// view has rendered (once the window is fully mapped) — this is the reliable moment to grab
/// focus, since the early grab in `show_spellcheck_offer` can race the window being mapped.
/// On X11 it bypasses WM focus-stealing prevention via a direct `XSetInputFocus`, on the main
/// thread so it doesn't race GTK.
#[tauri::command]
pub fn focus_popup(app: tauri::AppHandle) {
    on_main(&app, |a| {
        use tauri::Manager;
        if let Some(win) = a.get_webview_window("popup") {
            #[cfg(target_os = "windows")]
            crate::triggers::autotext::force_focus_win();
            let _ = win.set_focus();
            crate::triggers::autotext::force_focus_x11(&win);
        }
    });
}

/// Size the popup to its content (the frontend measures its mode view and calls
/// this after render). Both dims are optional and clamped, so a runaway webview
/// can't create an unusable window; width stays authoritative from the caller —
/// the webview mirrors the viewport width, so it naturally round-trips unchanged.
#[tauri::command]
pub fn resize_popup(app: tauri::AppHandle, width: Option<f64>, height: Option<f64>) {
    let Some(win) = app.get_webview_window("popup") else {
        return;
    };
    let w = width.map(|v| v.clamp(280.0, 900.0));
    let h = height.map(|v| v.clamp(120.0, 720.0));
    if let (Some(w), Some(h)) = (w, h) {
        let _ = win.set_size(Size::Logical(LogicalSize::new(w, h)));
    }
}

/// Take an active X11 keyboard grab on the popup so all keystrokes route to it (independent of
/// window focus) until `release_keyboard` or the window hides. Retries because `XGrabKeyboard`
/// requires the window to be viewable, and mapping can lag `show()` by a few ms.
#[tauri::command]
pub fn grab_keyboard(app: tauri::AppHandle) {
    for attempt in 1..=12 {
        let ok = on_main(&app, |a| {
            use tauri::Manager;
            a.get_webview_window("popup")
                .map(|win| crate::triggers::autotext::grab_keyboard_x11(&win))
                .unwrap_or(false)
        })
        .unwrap_or(false);
        if ok {
            crate::debug_log(&format!("keyboard grab succeeded on attempt {attempt}"));
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    log_warn!("keyboard grab FAILED after retries (window not viewable?)");
}

/// Release the keyboard grab taken by `grab_keyboard`. Called on every offer dismiss path
/// (accept / ignore / Esc) before hiding — also belt-and-suspenders for the auto-release X does
/// when the window unmaps.
#[tauri::command]
pub fn release_keyboard(app: tauri::AppHandle) {
    // Stop routing nav keys to the (now-dismissed) offer popup.
    crate::triggers::autotext::offer_latch_off();
    on_main(&app, |a| {
        use tauri::Manager;
        if let Some(win) = a.get_webview_window("popup") {
            crate::triggers::autotext::ungrab_keyboard_x11(&win);
        }
        // macOS: the popup took real key focus (no grab exists), so PhraseXp is the
        // active app. Hiding it hands activation back to the previous (typing) app —
        // a plain win.hide() would strand focus here. Skip when the main window is
        // open (user is interacting with the app itself).
        #[cfg(target_os = "macos")]
        {
            let main_visible = a
                .get_webview_window("main")
                .map(|w| w.is_visible().unwrap_or(false))
                .unwrap_or(false);
            if !main_visible {
                let _ = a.hide();
            }
        }
    });
}

/// Linux setup check (7.6): each prerequisite for reading keys and typing, with the
/// command that fixes it. Empty on other platforms.
#[tauri::command]
pub fn setup_check() -> serde_json::Value {
    #[cfg(target_os = "linux")]
    {
        serde_json::to_value(crate::platform_setup::run()).unwrap_or_default()
    }
    #[cfg(not(target_os = "linux"))]
    {
        serde_json::json!({ "session": std::env::consts::OS, "checks": [] })
    }
}

/// Type a short test line into whatever has focus, after `delay_ms` so the user can
/// click into a text field first. Proves the injection path end to end.
#[tauri::command]
pub fn test_injection(state: State<'_, AppState>, delay_ms: Option<u64>) {
    let inj = state.injector.clone();
    let delay = std::time::Duration::from_millis(delay_ms.unwrap_or(3000).min(10_000));
    std::thread::spawn(move || {
        std::thread::sleep(delay);
        crate::triggers::inject::log_if_err(
            inj.type_text("PhraseXp can type here ✓"),
            "test injection",
        );
    });
}
