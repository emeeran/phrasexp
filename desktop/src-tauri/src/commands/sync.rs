//! File-based sync commands and the coalescing auto-sync worker.

use super::*;

// -- File-based sync (Settings → Data) ------------------------------------- //

/// Header of the sync snapshot, for the settings UI's "last sync" line.
#[derive(Debug, serde::Serialize)]
pub struct SyncStatus {
    pub dir: String,
    pub device: Option<String>,
    pub exported_at: Option<String>,
    pub phrases: Option<usize>,
}

/// Pull + push against the configured sync folder, then rebuild the trigger index
/// (imported/updated phrases must start firing immediately).
#[tauri::command]
pub fn sync_now(
    state: State<'_, AppState>,
    app: tauri::AppHandle,
) -> Result<crate::sync::SyncReport, ApiError> {
    let report = crate::sync::sync_now(&state.db)?;
    after_library_change(&state, Some(&app), false);
    Ok(report)
}

/// Point sync at a folder (empty string disables). Takes effect on the next
/// sync_now / startup sync.
#[tauri::command]
pub fn sync_set_dir(state: State<'_, AppState>, dir: String) -> Result<(), ApiError> {
    let mut s = state.db.load_settings()?;
    s.sync_dir = dir.trim().to_string();
    state.db.save_settings(&s)?;
    Ok(())
}

/// Set the sync snapshot passphrase (empty = plaintext snapshot). Every device
/// sharing the sync folder must use the SAME passphrase — a mismatch is a named
/// decryption error at merge time, never a silent library overwrite.
#[tauri::command]
pub fn sync_set_passphrase(state: State<'_, AppState>, passphrase: String) -> Result<(), ApiError> {
    // Re-seals the existing snapshot under the new passphrase (and rolls the setting
    // back if that fails), so changing it can't strand the folder.
    if let Some(report) = crate::sync::change_passphrase(&state.db, &passphrase)? {
        if report.imported + report.updated + report.deleted > 0 {
            after_library_change(&state, None, false);
        }
    }
    Ok(())
}

/// Current sync configuration + snapshot header (None fields when no snapshot
/// exists yet — sync is configured but hasn't run).
#[tauri::command]
pub fn sync_status(state: State<'_, AppState>) -> Result<SyncStatus, ApiError> {
    let settings = state.db.load_settings()?;
    let dir = settings.sync_dir;
    let (mut device, mut exported_at, mut phrases) = (None, None, None);
    if !dir.trim().is_empty() {
        let h = crate::sync::read_snapshot_header(std::path::Path::new(&dir));
        device = h.device;
        exported_at = h.exported_at;
        phrases = h.phrase_count;
    }
    Ok(SyncStatus {
        dir,
        device,
        exported_at,
        phrases,
    })
}

/// Auto-sync coalescing: a burst of library mutations (import, rapid saves)
/// collapses into ONE sync ~2 s after the last request, instead of a whole-library
/// snapshot rewrite per edit. Manual "Sync now" bypasses this and runs immediately.
pub(crate) static SYNC_REQUESTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub(crate) static SYNC_WORKER_RUNNING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Best-effort sync after a library mutation: never blocks the command, never
/// surfaces errors (a failed auto-sync just means the file is one beat behind;
/// Settings → Data → "Sync now" forces it).
/// App handle for background work that must refresh live state (index, webviews,
/// hotkeys) after it changes the library. Set once in `setup`.
pub static APP_HANDLE: std::sync::OnceLock<tauri::AppHandle> = std::sync::OnceLock::new();

/// After a background sync: if it changed the library, rebuild the abbreviation index
/// and notify webviews, exactly like a local edit (but without scheduling another sync).
/// Previously only the manual command did this, so tombstones and pulled phrases from
/// auto/startup sync never reached the live index until some local edit.
pub fn refresh_after_sync(report: &crate::sync::SyncReport) {
    if report.imported + report.updated + report.deleted == 0 {
        return;
    }
    if let Some(app) = APP_HANDLE.get() {
        let state = app.state::<AppState>();
        after_library_change(&state, Some(app), false);
    }
}

pub(crate) fn spawn_sync(db: std::sync::Arc<crate::db::Db>) {
    use std::sync::atomic::Ordering;
    SYNC_REQUESTED.store(true, Ordering::Relaxed);
    // One worker at a time; it keeps looping while requests keep arriving and
    // exits after a quiet window. The double-check on exit closes the race where
    // a request lands between the last swap and the running-flag clear.
    if SYNC_WORKER_RUNNING.swap(true, Ordering::Relaxed) {
        return;
    }
    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_secs(2));
        if SYNC_REQUESTED.swap(false, Ordering::Relaxed) {
            match crate::sync::sync_now(&db) {
                Ok(report) => refresh_after_sync(&report),
                Err(e) => crate::notify::error(crate::notify::Kind::Sync, "PhraseXp: sync failed", &e.to_string()),
            }
            continue;
        }
        SYNC_WORKER_RUNNING.store(false, Ordering::Relaxed);
        if SYNC_REQUESTED.swap(false, Ordering::Relaxed) {
            SYNC_WORKER_RUNNING.store(true, Ordering::Relaxed);
            continue;
        }
        break;
    });
}

/// Fetch available models from the provider's /models endpoint.
#[tauri::command]
pub async fn list_ai_models(state: State<'_, AppState>) -> Result<Vec<String>, ApiError> {
    let settings = state.db.load_settings()?;
    if settings.ai_api_key.is_empty() {
        return Err(ApiError::from(DomainError::Validation(
            "Enter an API key first".into(),
        )));
    }
    let base = settings.ai_base_url.trim_end_matches('/');
    let url = format!("{base}/models");
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .build()
        .map_err(|e| ApiError::from(DomainError::Validation(format!("http client: {e}"))))?;
    let resp = client
        .get(&url)
        .bearer_auth(&settings.ai_api_key)
        .send()
        .await
        .map_err(|e| ApiError::from(DomainError::Validation(format!("request: {e}"))))?;
    let val: serde_json::Value = resp
        .json()
        .await
        .map_err(|e| ApiError::from(DomainError::Validation(format!("parse: {e}"))))?;
    let models = val["data"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|m| m["id"].as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    Ok(models)
}
