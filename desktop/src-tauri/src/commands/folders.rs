//! Folder commands, plus the shared post-mutation refresh (`after_library_change`).

use super::*;

// -- Folders --------------------------------------------------------------- //
#[tauri::command]
pub fn list_folders(state: State<'_, AppState>) -> Result<Vec<Folder>, ApiError> {
    Ok(state.db.list_folders()?)
}

#[tauri::command]
pub fn create_folder(
    payload: FolderCreate,
    state: State<'_, AppState>,
) -> Result<Folder, ApiError> {
    let folder = Folder {
        id: Uuid::new_v4().to_string(),
        name: payload.name,
        parent_id: payload.parent_id,
        created_at: now_iso(),
        enabled: true,
    };
    Ok(state.db.create_folder(&folder)?)
}

#[tauri::command]
pub fn delete_folder(folder_id: String, state: State<'_, AppState>) -> Result<(), ApiError> {
    if state.db.delete_folder(&folder_id)? {
        Ok(())
    } else {
        Err(not_found(format!("folder {folder_id} not found")))
    }
}

/// Common post-library-change tail: rebuild the abbreviation index, refresh the
/// app-poll flag (app-scoped phrases may have changed), re-register per-phrase
/// hotkeys when an AppHandle is available, and optionally kick off an
/// export-on-change sync. Every command that creates/deletes/edits library
/// content ends with the relevant subset of these.
/// Set when the last abbreviation-index rebuild failed: the live index is stale (phrases
/// saved since then may not fire). Read by the listener status.
pub static INDEX_DEGRADED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(crate) fn after_library_change(state: &State<'_, AppState>, app: Option<&tauri::AppHandle>, sync: bool) {
    // A failed rebuild keeps the previous index (still better than none), but must not
    // be silent: phrases saved since then won't trigger.
    match crate::triggers::rebuild_index(&state.db, &state.abbrev_index) {
        Ok(_) => INDEX_DEGRADED.store(false, Ordering::Relaxed),
        Err(e) => {
            INDEX_DEGRADED.store(true, Ordering::Relaxed);
            log_error!("abbreviation index rebuild failed — index is stale: {e}");
            let target = app.or(APP_HANDLE.get());
            if let Some(app) = target {
                let _ = app.emit(
                    "phrase-error",
                    format!("Abbreviation index rebuild failed; recent changes may not trigger: {e}"),
                );
            }
        }
    }
    state.refresh_app_poll_needed();
    // Tell every webview (popup included) the library mutated, so cached lists can
    // refresh on event instead of re-fetching on every focus gain.
    if let Some(app) = app {
        let _ = app.emit("library-changed", ());
        crate::reregister_hotkeys(app);
    }
    if sync {
        spawn_sync(std::sync::Arc::clone(&state.db));
    }
}

/// Enable/disable a folder (mute its phrases without deleting). Rebuilds the abbreviation
/// index + per-phrase hotkeys so a disabled folder stops triggering immediately. Returns the
/// new enabled state.
#[tauri::command]
pub fn set_folder_enabled(
    folder_id: String,
    enabled: bool,
    state: State<'_, AppState>,
    app: tauri::AppHandle,
) -> Result<bool, ApiError> {
    state
        .db
        .set_folder_enabled(&folder_id, enabled)?
        .ok_or_else(|| not_found(format!("folder {folder_id} not found")))?;
    after_library_change(&state, Some(&app), false);
    Ok(enabled)
}

/// Merge `source_id` into `target_id`: bulk-move all phrases (soft-deleted included),
/// then delete the source folder. Returns how many phrases moved. Rebuilds the
/// abbreviation index + hotkeys since phrases may have changed triggering folders.
#[tauri::command]
pub fn merge_folders(
    source_id: String,
    target_id: String,
    state: State<'_, AppState>,
    app: tauri::AppHandle,
) -> Result<u32, ApiError> {
    let moved = state
        .db
        .merge_folders(&source_id, &target_id)?
        .ok_or_else(|| not_found(format!("folder {source_id} not found")))?;
    after_library_change(&state, Some(&app), false);
    Ok(moved)
}
