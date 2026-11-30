//! Clipboard auto-capture — polls the system clipboard and records text changes
//! into the bounded history. Toggleable via the `clipboard_enabled` flag.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use crate::db::Db;
use crate::domain::models::ClipboardEntry;

// Clipboard changes aren't time-critical (it's history capture), so poll on a leisurely
// interval to minimize idle wakeups/CPU. A captured entry may lag by at most this long.
const POLL_MS: u64 = 1500;

/// MIME targets / formats a source app sets to say "don't record this copy" (password
/// managers: KeePassXC, Bitwarden, 1Password, KDE Wallet …).
const CONCEALED_MARKERS: &[&str] = &[
    "x-kde-passwordManagerHint",
    "org.nspasteboard.ConcealedType",
    "ExcludeClipboardContentFromMonitorProcessing",
];

/// Best-effort: does the current clipboard carry a "concealed" marker? arboard can't
/// list targets, so on Linux this asks wl-paste / xclip when installed; elsewhere (or
/// without the tools) it returns false and the window-title exclude list applies.
fn clipboard_is_concealed() -> bool {
    #[cfg(target_os = "linux")]
    {
        let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some();
        let out = if wayland {
            std::process::Command::new("wl-paste").arg("--list-types").output()
        } else {
            std::process::Command::new("xclip")
                .args(["-selection", "clipboard", "-o", "-t", "TARGETS"])
                .output()
        };
        if let Ok(o) = out {
            return has_concealed_marker(&String::from_utf8_lossy(&o.stdout));
        }
    }
    false
}

fn has_concealed_marker(targets: &str) -> bool {
    targets
        .lines()
        .any(|t| CONCEALED_MARKERS.iter().any(|m| t.trim().eq_ignore_ascii_case(m)))
}

pub fn start(
    db: Arc<Db>,
    enabled: Arc<AtomicBool>,
    max_length: Arc<std::sync::atomic::AtomicU32>,
    max_entries: Arc<std::sync::atomic::AtomicU32>,
    current_title: Arc<std::sync::Mutex<Option<String>>>,
    exclude_apps: Arc<std::sync::Mutex<std::collections::HashSet<String>>>,
) {
    crate::supervise::spawn_supervised("clipboard-history", move || {
        // Created inside the thread (arboard::Clipboard is not guaranteed Send).
        let mut clip = match arboard::Clipboard::new() {
            Ok(c) => c,
            Err(e) => {
                // Panic so the supervisor retries with backoff (a display server that
                // wasn't ready at login is the usual cause) instead of history dying
                // for the whole session with only a stderr line.
                panic!("clipboard init error: {e}");
            }
        };
        let mut last: Option<String> = clip.get_text().ok().filter(|s| !s.is_empty());

        loop {
            std::thread::sleep(Duration::from_millis(POLL_MS));
            if !enabled.load(Ordering::Relaxed) {
                last = None;
                continue;
            }
            let max = max_length.load(std::sync::atomic::Ordering::Relaxed) as usize;
            match clip.get_text() {
                Ok(text) => {
                    if text.is_empty() || Some(&text) == last.as_ref() {
                        continue;
                    }
                    if max > 0 && text.len() > max {
                        last = Some(text);
                        continue;
                    }
                    last = Some(text.clone());
                    // 0 entries = history off (it used to mean "unbounded").
                    let cap = max_entries.load(std::sync::atomic::Ordering::Relaxed) as usize;
                    if cap == 0 {
                        continue;
                    }
                    if crate::triggers::autotext::title_excluded(&current_title, &exclude_apps) {
                        crate::debug_log("clipboard: skipped (excluded app)");
                        continue;
                    }
                    if clipboard_is_concealed() {
                        crate::debug_log("clipboard: skipped (source marked it concealed)");
                        continue;
                    }
                    crate::debug_log(&format!("clipboard captured: {} chars", text.len()));
                    let entry = ClipboardEntry {
                        id: uuid::Uuid::new_v4().to_string(),
                        text,
                        captured_at: crate::domain::now_iso(),
                    };
                    if let Err(e) = db.add_clipboard(&entry, cap) {
                        eprintln!("[phrasexp] clipboard history write failed: {e}");
                    }
                }
                Err(e) => {
                    crate::debug_log(&format!("clipboard get_text error: {e}"));
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concealed_marker_detection() {
        assert!(has_concealed_marker("text/plain\nx-kde-passwordManagerHint\n"));
        assert!(!has_concealed_marker("text/plain\nUTF8_STRING\n"));
    }
}
