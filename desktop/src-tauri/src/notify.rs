//! User-visible error notifications (4.2). The main window usually sits hidden in the
//! tray, so in-app toasts go unseen; failures that stop expansion or sync are also
//! raised as OS notifications, at most once a minute per kind.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const THROTTLE: Duration = Duration::from_secs(60);

static LAST_SENT: Mutex<Option<HashMap<&'static str, Instant>>> = Mutex::new(None);

/// What went wrong — throttled independently.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Expansion,
    KeyLocked,
    Sync,
    ThreadRestart,
    Library,
}

impl Kind {
    fn key(self) -> &'static str {
        match self {
            Kind::Expansion => "expansion",
            Kind::KeyLocked => "key",
            Kind::Sync => "sync",
            Kind::ThreadRestart => "thread",
            Kind::Library => "library",
        }
    }
}

/// True (and records the send) when `kind` hasn't been notified within the window.
fn should_send(kind: Kind, now: Instant) -> bool {
    let mut g = LAST_SENT.lock().unwrap_or_else(|e| e.into_inner());
    let map = g.get_or_insert_with(HashMap::new);
    match map.get(kind.key()) {
        Some(t) if now.duration_since(*t) < THROTTLE => false,
        _ => {
            map.insert(kind.key(), now);
            true
        }
    }
}

/// Log `body` and show it as an OS notification (throttled per kind). Safe to call
/// from any thread, and before the app handle exists (then it only logs).
pub fn error(kind: Kind, title: &str, body: &str) {
    log_error!("{title}: {body}");
    if !should_send(kind, Instant::now()) {
        return;
    }
    if let Some(app) = crate::commands::APP_HANDLE.get() {
        use tauri_plugin_notification::NotificationExt;
        if let Err(e) = app.notification().builder().title(title).body(body).show() {
            crate::debug_log(&format!("notification failed: {e}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn throttles_per_kind() {
        let t0 = Instant::now();
        assert!(should_send(Kind::ThreadRestart, t0));
        assert!(!should_send(Kind::ThreadRestart, t0 + Duration::from_secs(10)));
        assert!(should_send(Kind::KeyLocked, t0), "kinds are independent");
        assert!(should_send(Kind::ThreadRestart, t0 + THROTTLE + Duration::from_secs(1)));
    }
}
