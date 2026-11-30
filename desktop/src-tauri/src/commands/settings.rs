//! Settings, encryption status and related commands.

use super::*;

// -- Settings -------------------------------------------------------------- //
#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> Result<Settings, ApiError> {
    Ok(redact_secrets(state.db.load_settings()?))
}

/// Stand-in for a stored secret in settings sent to the webview. The decrypted AI key
/// and sync passphrase used to go to the webview in full on every settings load.
pub const SECRET_PLACEHOLDER: &str = "••••••••";

/// Settings as the webview may see them: the AI key is a placeholder when set (so the
/// UI can show "a key is stored"), and the sync passphrase is never sent (it has its
/// own set-only command).
pub(crate) fn redact_secrets(mut s: Settings) -> Settings {
    if !s.ai_api_key.is_empty() {
        s.ai_api_key = SECRET_PLACEHOLDER.into();
    }
    s.sync_passphrase.clear();
    s
}

/// Merge a settings payload from the webview with the stored secrets: a placeholder
/// AI key means "unchanged", and the passphrase is only changed by sync_set_passphrase.
pub(crate) fn keep_stored_secrets(mut payload: Settings, stored: &Settings) -> Settings {
    if payload.ai_api_key == SECRET_PLACEHOLDER {
        payload.ai_api_key = stored.ai_api_key.clone();
    }
    payload.sync_passphrase = stored.sync_passphrase.clone();
    payload
}

/// Report whether at-rest encryption is actually active. `enabled` is the user's
/// intent (the setting); `available` is whether a DEK is loaded (keychain present). Encryption
/// is only in effect when both are true — the UI uses this to warn when the toggle can't work.
#[tauri::command]
pub fn crypto_status(state: State<'_, AppState>) -> Result<serde_json::Value, ApiError> {
    let enabled = state
        .db
        .load_settings()
        .map(|s| s.encrypt_at_rest)
        .unwrap_or(false);
    Ok(serde_json::json!({
        "enabled": enabled,
        "available": state.db.crypto_available(),
        "key_corrupt": state.db.crypto_key_corrupt(),
    }))
}

/// Explicit recovery for a corrupt keychain key: store a fresh key. Everything already
/// encrypted under the lost key stays unreadable (shown as locked). Requires `confirm`
/// so a stray call can't destroy data; takes effect on the next launch.
#[tauri::command]
pub fn crypto_reset_key(confirm: bool) -> Result<(), ApiError> {
    if !confirm {
        return Err(DomainError::Validation("crypto_reset_key requires confirm=true".into()).into());
    }
    let store = crate::db::crypto::KeyringStore::new().map_err(|e| {
        ApiError::from(DomainError::Validation(format!("keychain unavailable: {e}")))
    })?;
    crate::db::Crypto::reset_key(&store).map_err(|()| {
        ApiError::from(DomainError::Validation("could not write the new key to the keychain".into()))
    })
}

#[tauri::command]
pub fn set_settings(
    payload: Settings,
    state: State<'_, AppState>,
    app: tauri::AppHandle,
) -> Result<Settings, ApiError> {
    // Detect an encryption-at-rest toggle so we can re-migrate the whole library
    // (encrypt-all on enable, decrypt-all on disable) and avoid a mixed plaintext/cipher state.
    let stored = state.db.load_settings()?;
    let prev_encrypt_at_rest = Some(stored.encrypt_at_rest);
    let payload = keep_stored_secrets(payload, &stored);
    let saved = state.db.save_settings(&payload)?;

    // Apply runtime side-effects.
    state
        .autotext_enabled
        .store(saved.autotext_enabled, Ordering::Relaxed);
    state
        .clipboard_enabled
        .store(saved.clipboard_enabled, Ordering::Relaxed);
    state
        .clipboard_max_length
        .store(saved.clipboard_max_length, Ordering::Relaxed);
    state
        .clipboard_max_entries
        .store(saved.clipboard_max_entries, Ordering::Relaxed);
    state
        .spellcheck_enabled
        .store(saved.spellcheck_enabled, Ordering::Relaxed);
    state
        .case_adapt_enabled
        .store(saved.case_adapt_enabled, Ordering::Relaxed);
    state
        .review_sentence
        .store(saved.review_sentence, Ordering::Relaxed);
    if let Ok(mut guard) = state.spellcheck_ignore.lock() {
        *guard = csv_set(&saved.spellcheck_ignore);
    }
    if let Ok(mut guard) = state.spellcheck_mode.lock() {
        *guard = saved.spellcheck_mode.clone();
    }
    if let Ok(mut guard) = state.spellcheck_delivery.lock() {
        *guard = saved.spellcheck_delivery.clone();
    }
    // Spellcheck toggle hotkey: the rdev listener reads this live from the shared
    // mutex, so updating it here takes effect on the next keypress — no shortcut
    // re-registration needed (reregister_hotkeys only handles popup/per-phrase).
    if let Ok(mut guard) = state.spellcheck_hotkey.lock() {
        *guard = saved.spellcheck_hotkey.clone();
    }
    if let Ok(mut guard) = state.spellcheck_exclude_apps.lock() {
        *guard = csv_set(&saved.spellcheck_exclude_apps);
    }
    if let Ok(mut guard) = state.autotext_exclude_apps.lock() {
        *guard = csv_set(&saved.autotext_exclude_apps);
    }
    if let Ok(mut guard) = state.clipboard_exclude_apps.lock() {
        *guard = csv_set(&saved.clipboard_exclude_apps);
    }
    // Settings changed — the poller may no longer (or now) need the window title.
    state.refresh_app_poll_needed();

    // Re-register popup + per-phrase hotkeys (cheap; covers popup-hotkey changes).
    crate::reregister_hotkeys(&app);

    // If the at-rest encryption toggle changed, re-migrate the library in one pass so
    // there's no mixed plaintext/cipher state. No-op when the keychain is unavailable.
    if prev_encrypt_at_rest != Some(saved.encrypt_at_rest) && state.db.crypto_available() {
        // Each migration is one transaction, so a failure leaves the library as it was;
        // put the toggle back too so the setting matches the data, and say so.
        let migrated = if saved.encrypt_at_rest {
            state.db.migrate_encrypt_at_rest()
        } else {
            state.db.decrypt_at_rest()
        };
        if let Err(e) = migrated {
            let mut reverted = saved.clone();
            reverted.encrypt_at_rest = !saved.encrypt_at_rest;
            state.db.save_settings(&reverted)?;
            return Err(DomainError::Validation(format!(
                "could not {} the library — setting reverted: {e}",
                if saved.encrypt_at_rest { "encrypt" } else { "decrypt" }
            ))
            .into());
        }
    }

    // Launch-on-login.
    use tauri_plugin_autostart::ManagerExt;
    let al = app.autolaunch();
    let _ = if saved.autostart {
        al.enable()
    } else {
        al.disable()
    };

    Ok(redact_secrets(saved))
}
