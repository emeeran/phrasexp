//! Phrase CRUD and editor images.

use super::*;

// -- Phrases --------------------------------------------------------------- //
#[tauri::command]
pub fn list_phrases(
    folder_id: Option<String>,
    q: Option<String>,
    include_deleted: Option<bool>,
    sort: Option<SortKey>,
    state: State<'_, AppState>,
) -> Result<Vec<PhraseSummary>, ApiError> {
    let mut phrases = state.db.list_phrases(
        folder_id.as_deref(),
        q.as_deref(),
        include_deleted.unwrap_or(false),
    )?;
    match sort.unwrap_or_default() {
        SortKey::Name => phrases.sort_by_key(|p| p.name.to_lowercase()),
        SortKey::Updated => phrases.sort_by(|a, b| b.updated_at.cmp(&a.updated_at)),
        SortKey::Created => phrases.sort_by(|a, b| b.created_at.cmp(&a.created_at)),
        SortKey::MostUsed => phrases.sort_by(|a, b| {
            b.expanded_count
                .cmp(&a.expanded_count)
                .then_with(|| b.last_used_at.cmp(&a.last_used_at))
        }),
    }
    Ok(phrases.iter().map(|p| state.db.summary(p)).collect())
}

#[tauri::command]
pub fn get_phrase(phrase_id: String, state: State<'_, AppState>) -> Result<Phrase, ApiError> {
    Ok(state.db.get_active_phrase(&phrase_id)?)
}

/// Batch fetch by id — the popup chooser resolves its 2-5 candidates without the
/// whole-library read of `list_phrases`. Preserves the caller's id order.
#[tauri::command]
pub fn get_phrases(
    ids: Vec<String>,
    state: State<'_, AppState>,
) -> Result<Vec<PhraseSummary>, ApiError> {
    let phrases = state.db.phrases_by_ids(&ids)?;
    Ok(phrases.iter().map(|p| state.db.summary(p)).collect())
}

#[tauri::command]
pub fn create_phrase(
    mut payload: PhraseCreate,
    state: State<'_, AppState>,
    app: tauri::AppHandle,
) -> Result<Phrase, ApiError> {
    payload.normalize()?;
    let phrase = Phrase {
        id: Uuid::new_v4().to_string(),
        folder_id: payload.folder_id,
        name: payload.name,
        abbreviation: payload.abbreviation,
        content_type: payload.content_type,
        body: payload.body,
        triggers: payload.triggers,
        sensitive: payload.sensitive,
        app_scope: payload.app_scope,
        expanded_count: 0,
        last_used_at: None,
        case_mode: payload.case_mode.unwrap_or_default(),
        created_at: now_iso(),
        updated_at: now_iso(),
        deleted_at: None,
        tags: payload.tags,
    };
    let saved = state.db.create_phrase(&phrase)?;
    after_library_change(&state, Some(&app), true);
    Ok(saved)
}

#[tauri::command]
pub fn update_phrase(
    phrase_id: String,
    payload: PhraseUpdate,
    state: State<'_, AppState>,
    app: tauri::AppHandle,
) -> Result<Phrase, ApiError> {
    let existing = state.db.get_active_phrase(&phrase_id)?;
    let updated = apply_update(existing, payload)?;
    let saved = state.db.update_phrase(&updated)?;
    after_library_change(&state, Some(&app), true);
    Ok(saved)
}

#[tauri::command]
pub fn delete_phrase(
    phrase_id: String,
    state: State<'_, AppState>,
    app: tauri::AppHandle,
) -> Result<(), ApiError> {
    if state.db.soft_delete_phrase(&phrase_id)?.is_none() {
        return Err(not_found(format!("phrase {phrase_id} not found")));
    }
    after_library_change(&state, Some(&app), true);
    Ok(())
}

// -- Images ---------------------------------------------------------------- //
/// Store a pasted image (PNG data URL) under the app data dir; returns the file path
/// the phrase body references.
#[tauri::command]
pub fn save_image(app: tauri::AppHandle, data_url: String) -> Result<String, ApiError> {
    let b64 = data_url
        .strip_prefix("data:image/png;base64,")
        .ok_or_else(|| {
            ApiError::from(DomainError::Validation(
                "image must be a PNG data URL".into(),
            ))
        })?;
    // base64 is 4/3 of the decoded size: refuse before decoding a huge payload.
    check_size("image", b64.len() / 4 * 3, MAX_IMAGE_BYTES)?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(b64)
        .map_err(|e| ApiError::from(DomainError::Validation(format!("image decode: {e}"))))?;
    let dir = crate::data_dir(&app).join("images");
    std::fs::create_dir_all(&dir)
        .map_err(|e| ApiError::from(DomainError::Validation(format!("image dir: {e}"))))?;
    let path = dir.join(format!("{}.png", Uuid::new_v4()));
    std::fs::write(&path, bytes)
        .map_err(|e| ApiError::from(DomainError::Validation(format!("image write: {e}"))))?;
    Ok(path.to_string_lossy().into_owned())
}

/// Largest image the editor may store (decoded bytes).
pub(crate) const MAX_IMAGE_BYTES: usize = 10 * 1024 * 1024;
/// Largest import file any importer accepts.
pub(crate) const MAX_IMPORT_BYTES: usize = 20 * 1024 * 1024;

/// Refuse oversized payloads with a named error before parsing them.
pub(crate) fn check_size(what: &str, len: usize, max: usize) -> Result<(), ApiError> {
    if len > max {
        return Err(ApiError::from(DomainError::Validation(format!(
            "{what} is too large ({:.1} MB; the limit is {} MB)",
            len as f64 / 1_048_576.0,
            max / 1_048_576
        ))));
    }
    Ok(())
}

/// `path`, resolved, if it is a PNG inside `dir`. Both sides are canonicalized:
/// `Path::starts_with` compares components, so `images/../../x.png` used to pass.
pub(crate) fn stored_image_path(dir: &std::path::Path, path: &std::path::Path) -> Option<std::path::PathBuf> {
    let dir = dir.canonicalize().ok()?;
    let p = path.canonicalize().ok()?;
    let png = p.extension().is_some_and(|e| e.eq_ignore_ascii_case("png"));
    (png && p.starts_with(&dir) && p.is_file()).then_some(p)
}

/// Read one of OUR stored images back as a data URL (editor preview only) — rejects
/// anything outside the images dir so the command can't probe arbitrary files.
#[tauri::command]
pub fn read_image(app: tauri::AppHandle, path: String) -> Result<String, ApiError> {
    let dir = crate::data_dir(&app).join("images");
    let Some(p) = stored_image_path(&dir, std::path::Path::new(&path)) else {
        return Err(ApiError::from(DomainError::Validation(
            "not an app-stored image".into(),
        )));
    };
    let bytes = std::fs::read(&p)
        .map_err(|e| ApiError::from(DomainError::Validation(format!("image read: {e}"))))?;
    Ok(format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    ))
}
