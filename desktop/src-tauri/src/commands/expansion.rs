//! Expansion / injection commands.

use super::*;

// -- Execution ------------------------------------------------------------- //
#[tauri::command]
pub async fn expand_phrase(
    req: ExpandRequest,
    state: State<'_, AppState>,
) -> Result<ExpandResponse, ApiError> {
    let trigger = req.trigger.clone();
    let phrase = state.db.resolve(&trigger)?.ok_or_else(|| {
        ApiError::from(DomainError::NotFound(
            "no phrase matches the given trigger".into(),
        ))
    })?;
    let (output, _images) = state.db.expand(&phrase, &req.inputs).await?;
    Ok(ExpandResponse {
        phrase_id: phrase.id,
        abbreviation: phrase.abbreviation,
        content_type: phrase.content_type,
        output,
    })
}

/// Resolve a phrase by id, expand it, and type the result into the focused app
/// via the session-aware Injector (enigo on X11/Win/macOS, ydotool on Wayland).
#[tauri::command]
pub async fn inject_phrase(
    phrase_id: String,
    inputs: Option<std::collections::HashMap<String, String>>,
    mode: Option<OutputMode>,
    state: State<'_, AppState>,
) -> Result<String, ApiError> {
    let phrase = state.db.get_active_phrase(&phrase_id)?;
    let inputs = inputs.unwrap_or_default();
    let chunks = state
        .db
        .expand_chunks_with_clip(&phrase, &inputs, None)
        .await?;
    let (output, _images) = OutChunk::flatten(&chunks);
    match mode.unwrap_or_default() {
        OutputMode::Copy => copy_to_clipboard(&output)?,
        OutputMode::Type => {
            crate::triggers::inject::deliver_chunks(&*state.injector, phrase.content_type, &chunks)?
        }
    }
    // Usage stats (1.4): count manual popup/copy injections too.
    let _ = state.db.record_usage(&phrase_id);
    Ok(output)
}

/// Resolve a trigger to its phrase WITHOUT expanding — lets the UI detect inputform
/// fields and collect them before expansion (used by the Test panel). Returns None if
/// no non-deleted phrase matches the trigger.
#[tauri::command]
pub fn resolve_phrase(
    trigger: TriggerRequest,
    state: State<'_, AppState>,
) -> Result<Option<Phrase>, ApiError> {
    Ok(state.db.resolve(&trigger)?)
}

/// Copy text to the system clipboard (best-effort).
pub(crate) fn copy_to_clipboard(text: &str) -> Result<(), ApiError> {
    arboard::Clipboard::new()
        .and_then(|mut c| c.set_text(text))
        .map_err(|e| ApiError::from(DomainError::Validation(format!("clipboard set: {e}"))))?;
    Ok(())
}
