//! Clipboard history commands.

use super::*;

// -- Clipboard ------------------------------------------------------------- //
#[tauri::command]
pub fn list_clipboard(
    limit: Option<i64>,
    state: State<'_, AppState>,
) -> Result<Vec<ClipboardEntry>, ApiError> {
    Ok(state.db.list_clipboard(limit.unwrap_or(50))?)
}

#[tauri::command]
pub fn add_clipboard(
    payload: ClipboardCreate,
    state: State<'_, AppState>,
) -> Result<ClipboardEntry, ApiError> {
    let entry = ClipboardEntry {
        id: Uuid::new_v4().to_string(),
        text: payload.text,
        captured_at: now_iso(),
    };
    let cap = state.clipboard_max_entries.load(Ordering::Relaxed) as usize;
    state.db.add_clipboard(&entry, cap)?;
    Ok(entry)
}

#[tauri::command]
pub fn clear_clipboard(state: State<'_, AppState>) -> Result<(), ApiError> {
    state.db.clear_clipboard()?;
    Ok(())
}

#[tauri::command]
pub fn reset_database(state: State<'_, AppState>, app: tauri::AppHandle) -> Result<(), ApiError> {
    state.db.reset_database()?;
    after_library_change(&state, Some(&app), false);
    Ok(())
}

#[tauri::command]
pub fn folder_counts(state: State<'_, AppState>) -> Result<Vec<(String, u32)>, ApiError> {
    Ok(state.db.folder_counts()?)
}

/// Test the AI connection with a simple prompt.
#[tauri::command]
pub async fn test_ai(state: State<'_, AppState>) -> Result<String, ApiError> {
    let settings = state.db.load_settings()?;
    let result = crate::triggers::ai::complete(&settings, "Say hello in one word.").await;
    match result {
        Ok(text) => Ok(format!("AI ok — response: {text}")),
        Err(e) => Err(ApiError::from(e)),
    }
}

/// List the user-editable AI action presets (builtins seeded on first run).
#[tauri::command]
pub fn list_ai_actions(state: State<'_, AppState>) -> Result<Vec<AiAction>, ApiError> {
    Ok(state.db.list_ai_actions()?)
}

/// Create or update an AI action. Builtin actions are editable but stay builtin.
#[tauri::command]
pub fn save_ai_action(state: State<'_, AppState>, action: AiAction) -> Result<AiAction, ApiError> {
    Ok(state.db.save_ai_action(&action)?)
}

/// Delete a custom AI action. Builtin actions cannot be deleted.
#[tauri::command]
pub fn delete_ai_action(state: State<'_, AppState>, action_id: String) -> Result<(), ApiError> {
    Ok(state.db.delete_ai_action(&action_id)?)
}

/// Generate `count` rewording variations of `text` via the AI endpoint (PhraseExpress
/// v18-style template variation — expansion then picks one at random via a Pick macro).
#[tauri::command]
pub async fn ai_variations(
    state: State<'_, AppState>,
    text: String,
    count: usize,
) -> Result<Vec<String>, ApiError> {
    if text.trim().is_empty() {
        return Err(ApiError::from(DomainError::Validation(
            "Nothing to vary — write some text first".into(),
        )));
    }
    let count = count.clamp(1, 5);
    let settings = state.db.load_settings()?;
    let prompt = format!(
        "Generate {count} distinct variations of the text below. Keep the meaning and \
         approximate length; naturally vary wording and tone. Separate each variation \
         with a line containing only ---. Return nothing else — no numbering, no \
         commentary.\n\nText:\n{text}"
    );
    let raw = crate::triggers::ai::complete(&settings, &prompt).await?;
    let vars = parse_variations(&raw, count);
    if vars.is_empty() {
        return Err(ApiError::from(DomainError::Validation(
            "AI returned no usable variations — try again or adjust the model".into(),
        )));
    }
    Ok(vars)
}
