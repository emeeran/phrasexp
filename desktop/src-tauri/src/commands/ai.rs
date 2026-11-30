//! Citations and the AI flows (selection AI, decisions, models).

use super::*;

// -- Citations -------------------------------------------------------------- //

/// Look up structured citation metadata on Crossref for a DOI, URL, or raw
/// title (free, no key; runs Rust-side so capabilities stay untouched).
#[tauri::command]
pub async fn fetch_citation_metadata(
    source: String,
) -> Result<crate::domain::citation::CiteMeta, ApiError> {
    if source.trim().is_empty() {
        return Err(ApiError::from(DomainError::Validation(
            "Enter a DOI, URL, or title first".into(),
        )));
    }
    Ok(crate::domain::citation::fetch_metadata(&source).await?)
}

/// Format already-fetched metadata into a house style (apa | mla | chicago) —
/// the same pure formatter the {cite} macro uses at expansion time.
#[tauri::command]
pub fn format_citation(
    meta: crate::domain::citation::CiteMeta,
    style: String,
) -> Result<String, ApiError> {
    Ok(crate::domain::citation::format_citation(&meta, &style)?)
}

/// Split the variations response on `---` separators, trimming empties. Pure so tests
/// can pin the parsing without a network. (A variation containing a literal `---`
/// would split early — acceptable for natural-language body text.)
pub(crate) fn parse_variations(raw: &str, count: usize) -> Vec<String> {
    raw.split("---")
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .take(count)
        .collect()
}
/// Run an AI action on the selection captured by the selection-AI hotkey. The popup
/// hides before calling this; on success the popup is re-shown in result mode with
/// the rewrite and the choice of Replace / Insert / Retry / Discard (ai_decide) —
/// nothing is pasted until the user decides. The user's prior clipboard is restored
/// on every terminal path.
#[tauri::command]
pub async fn run_ai_action(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    action_id: String,
    params: Option<std::collections::HashMap<String, String>>,
) -> Result<String, ApiError> {
    // Take the context out up front — no lock may be held across the await.
    let ctx = state
        .ai_selection
        .lock()
        .ok()
        .and_then(|mut g| g.take())
        .ok_or_else(|| ApiError::from(DomainError::Validation("No pending selection".into())))?;
    state
        .ai_cancel
        .store(false, std::sync::atomic::Ordering::Relaxed);
    // Both failure paths restore the selection copy + prior clipboard; success keeps
    // them (old_clipboard rides into AiPending so ai_decide can restore it later).
    let restore_on_failure = || {
        restore_clipboard(Some(ctx.selection.clone()));
        restore_clipboard(ctx.old_clipboard.clone());
    };
    match stream_ai_action(&app, &state, &action_id, &ctx.selection, params.clone()).await {
        Ok(result) => {
            if let Ok(mut g) = state.ai_result.lock() {
                *g = Some(crate::AiPending {
                    action_id,
                    result: result.clone(),
                    selection: ctx.selection.clone(),
                    params,
                    old_clipboard: ctx.old_clipboard,
                });
            }
            // Bring the popup back in result mode, then hand over the rewrite —
            // plus the original selection so the webview can show a diff preview.
            crate::show_popup(&app);
            let _ = app.emit(
                "ai-result",
                serde_json::json!({ "result": result, "original": ctx.selection }),
            );
            Ok(result)
        }
        Err(e) if e.to_string().contains(crate::triggers::ai::CANCELLED_MSG) => {
            // User cancelled mid-stream: same cleanup as a discard — the user's
            // text is untouched, their prior clipboard comes back, the popup
            // stands down (no result view to show).
            restore_on_failure();
            let _ = app.emit("ai-cancelled", ());
            Ok(String::new())
        }
        Err(e) => {
            // Nothing was pasted: put back the selection copy so the user's target
            // text is still reachable, then restore their original clipboard. Show
            // the popup — it's the surface the user is looking at (the main window
            // is usually hidden to tray, so phrase-error toasts are never seen).
            restore_on_failure();
            crate::show_popup(&app);
            let _ = app.emit("ai-result-error", e.to_string());
            Err(ApiError::from(e))
        }
    }
}

/// Resolve one AI decision from the result popup.
/// - `replace` — paste over the still-active selection (target regains focus when
///   the popup hides, so the rewrite lands in place of the original).
/// - `insert` — collapse the selection to its end (Right arrow), then paste: the
///   original survives, the rewrite is added after it.
/// - `copy` — put the rewrite on the clipboard and stop; the user's prior clipboard
///   is deliberately NOT restored, since the rewrite is meant to be taken from there.
/// - `retry` — run the same action again on the same selection; the pending result
///   stays until the new one replaces it, so a failed retry keeps the old output.
/// - `rerun` — like retry, but through a DIFFERENT builtin (the result view's
///   quick chips): `text` carries the target action id, and the pending slot's
///   action + params adopt it so a later retry re-runs the chip action.
/// - `discard` — nothing was pasted; just restore the user's prior clipboard.
/// `text` optionally overrides what replace/insert/copy act on — the webview sends
/// it when the user picked one option out of a multi-option response.
#[tauri::command]
pub async fn ai_decide(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    decision: String,
    text: Option<String>,
) -> Result<String, ApiError> {
    // Peek, run, then take — so a retry error leaves the previous result decidable.
    let pending = state
        .ai_result
        .lock()
        .ok()
        .and_then(|g| g.clone())
        .ok_or_else(|| ApiError::from(DomainError::Validation("No pending AI result".into())))?;
    // An override narrower than the pending result must still carry content.
    let chosen = match text {
        Some(ref t) if !t.trim().is_empty() => t.clone(),
        _ => pending.result.clone(),
    };
    match decision.as_str() {
        "replace" | "insert" => {
            let _ = state.ai_result.lock().map(|mut g| *g = None);
            // Restore on every outcome: a failed caret move or paste used to `?` out
            // first, leaving the selection copy on the clipboard for good.
            let delivered = (|| {
                if decision == "insert" {
                    state.injector.move_right(1)?;
                }
                state.injector.paste_text(&chosen)
            })();
            restore_clipboard(pending.old_clipboard);
            delivered?;
            Ok(chosen)
        }
        "copy" => {
            let _ = state.ai_result.lock().map(|mut g| *g = None);
            copy_to_clipboard(&chosen)?;
            Ok(chosen)
        }
        "retry" => {
            state
                .ai_cancel
                .store(false, std::sync::atomic::Ordering::Relaxed);
            match stream_ai_action(
                &app,
                &state,
                &pending.action_id,
                &pending.selection,
                pending.params.clone(),
            )
            .await
            {
                Ok(fresh) => {
                    let result = fresh.clone();
                    if let Ok(mut g) = state.ai_result.lock() {
                        *g = Some(crate::AiPending { result, ..pending });
                    }
                    Ok(fresh)
                }
                Err(e) if e.to_string().contains(crate::triggers::ai::CANCELLED_MSG) => {
                    // Cancelled mid-retry: the old pending result is still in its
                    // slot, but the popup stands down like a first-run cancel.
                    let _ = app.emit("ai-cancelled", ());
                    Ok(String::new())
                }
                Err(e) => Err(ApiError::from(e)),
            }
        }
        "rerun" => {
            let Some(action_id) = text.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
                return Err(ApiError::from(DomainError::Validation(
                    "rerun needs an action id".into(),
                )));
            };
            state
                .ai_cancel
                .store(false, std::sync::atomic::Ordering::Relaxed);
            match stream_ai_action(&app, &state, action_id, &pending.selection, None).await {
                Ok(fresh) => {
                    if let Ok(mut g) = state.ai_result.lock() {
                        *g = Some(crate::AiPending {
                            action_id: action_id.to_string(),
                            // Chip builtins carry no interactive tokens; drop the
                            // origin action's params so they can't leak across.
                            params: None,
                            result: fresh.clone(),
                            ..pending
                        });
                    }
                    Ok(fresh)
                }
                Err(e) if e.to_string().contains(crate::triggers::ai::CANCELLED_MSG) => {
                    // Same stand-down as a cancelled retry.
                    let _ = app.emit("ai-cancelled", ());
                    Ok(String::new())
                }
                // Peek-not-take (shared pending above): a failed rerun keeps the
                // previous result decidable, same as a failed retry.
                Err(e) => Err(ApiError::from(e)),
            }
        }
        "discard" => {
            let _ = state.ai_result.lock().map(|mut g| *g = None);
            restore_clipboard(pending.old_clipboard);
            Ok(pending.result)
        }
        other => Err(ApiError::from(DomainError::Validation(format!(
            "unknown ai decision: {other}"
        )))),
    }
}

/// Load settings + the action, substitute the selection (and the interactive
/// `{token}` parameters, when the template asks for any) into the template, and
/// stream the completion — each delta is emitted to the webview as `ai-delta`
/// (payload = accumulated text) so the popup renders progressively. Shared by the
/// first run and every retry.
pub(crate) async fn stream_ai_action(
    app: &tauri::AppHandle,
    state: &State<'_, AppState>,
    action_id: &str,
    selection: &str,
    params: Option<std::collections::HashMap<String, String>>,
) -> DomainResult<String> {
    let settings = state.db.load_settings()?;
    let action = state
        .db
        .get_ai_action(action_id)?
        .ok_or_else(|| DomainError::NotFound(format!("ai action {action_id} not found")))?;
    let params = required_params(&action.prompt_template, params.as_ref())?;
    let prompt = substitute_template(&action.prompt_template, selection, &params);
    let cancel = std::sync::Arc::clone(&state.ai_cancel);
    let emitter = app.clone();
    let mut acc = String::new();
    let result = crate::triggers::ai::complete_stream(&settings, &prompt, &cancel, |delta| {
        acc.push_str(delta);
        // The webview APPENDS each delta to its own accumulator — re-emitting the
        // whole accumulated string per token was O(n²) IPC churn on long answers.
        let _ = emitter.emit("ai-delta", delta);
    })
    .await?;
    Ok(result)
}

/// Every distinct interactive token, in template order. Multi-token templates
/// (e.g. Summarize's `{length}` + `{format}`) prompt once per token.
pub(crate) fn param_tokens(template: &str) -> Vec<String> {
    let mut rest = template;
    let mut out: Vec<String> = Vec::new();
    while let Some(start) = rest.find('{') {
        let Some(end_rel) = rest[start..].find('}') else {
            break;
        };
        let end = start + end_rel;
        let token = &rest[start + 1..end];
        if is_param_token(token) && !out.iter().any(|t| t == token) {
            out.push(token.to_string());
        }
        rest = &rest[end + 1..];
    }
    out
}

/// A brace token is an interactive param (substitutable from answers) when it's
/// non-empty, alphanumeric/underscore, and not the reserved `{clipboard}`/`{selection}`.
pub(crate) fn is_param_token(token: &str) -> bool {
    !token.is_empty()
        && token != "clipboard"
        && token != "selection"
        && token.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Validate the params against the template's placeholders: every interactive
/// token needs a non-empty answer (the frontend prompts; reaching here without
/// one means a non-interactive caller). Returns the answers keyed by token
/// (empty map when the template has none).
pub(crate) fn required_params(
    template: &str,
    params: Option<&std::collections::HashMap<String, String>>,
) -> DomainResult<std::collections::HashMap<String, String>> {
    let empty = std::collections::HashMap::new();
    let provided = params.unwrap_or(&empty);
    let mut out = std::collections::HashMap::new();
    for token in param_tokens(template) {
        let value = provided
            .get(&token)
            .map(|v| v.trim())
            .filter(|v| !v.is_empty())
            .ok_or_else(|| {
                DomainError::Validation(format!("This action needs a value for {{{token}}}"))
            })?;
        out.insert(token, value.to_string());
    }
    Ok(out)
}

/// Substitute `{clipboard}`/`{selection}` with the captured selection and any
/// remaining `{token}` with its keyed param answer. Unknown/unclosed braces
/// survive literally, so prose containing braces isn't mangled. Pure — unit-tested.
pub(crate) fn substitute_template(
    template: &str,
    selection: &str,
    params: &std::collections::HashMap<String, String>,
) -> String {
    let base = template
        .replace("{clipboard}", selection)
        .replace("{selection}", selection);
    let mut out = String::with_capacity(base.len());
    let mut rest = base.as_str();
    while let Some(start) = rest.find('{') {
        match rest[start..].find('}') {
            Some(end_rel) => {
                let end = start + end_rel;
                let token = &rest[start + 1..end];
                if is_param_token(token) {
                    if let Some(p) = params.get(token) {
                        out.push_str(&rest[..start]);
                        out.push_str(p);
                        rest = &rest[end + 1..];
                        continue;
                    }
                    // Substitutable but unanswered — keep it literally (required_params
                    // rejects this path upstream; this is just the safe fallback).
                }
                // Known placeholder already replaced, or not a token: keep literally.
                out.push_str(&rest[..=end]);
                rest = &rest[end + 1..];
            }
            None => {
                // Unclosed brace: emit the remainder verbatim.
                out.push_str(rest);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

/// Cancel an in-flight streaming AI request. The stream stops at the next chunk;
/// `run_ai_action`/retry recognize the cancel, restore the clipboard, and emit
/// `ai-cancelled` so the popup stands down.
#[tauri::command]
pub fn ai_cancel(state: State<'_, AppState>) {
    state
        .ai_cancel
        .store(true, std::sync::atomic::Ordering::Relaxed);
}

/// Abandon a captured selection (Esc in the AI action list): clear the slot and
/// put the user's prior clipboard back. No-op when nothing is pending.
#[tauri::command]
pub fn ai_dismiss_selection(state: State<'_, AppState>) {
    let ctx = state.ai_selection.lock().ok().and_then(|mut g| g.take());
    if let Some(ctx) = ctx {
        restore_or_clear_clipboard(ctx.old_clipboard);
    }
}

/// Like `restore_clipboard`, but an empty prior clipboard is restored as empty
/// rather than leaving our copy of the selection behind.
pub(crate) fn restore_or_clear_clipboard(clip_text: Option<String>) {
    if let Ok(mut c) = arboard::Clipboard::new() {
        let _ = match clip_text {
            Some(prev) => c.set_text(&prev),
            None => c.clear(),
        };
    }
}

/// Put `clip_text` back on the clipboard (no-op on None) — used to hand back the
/// user's prior clipboard after the selection-AI flow is done with it.
pub(crate) fn restore_clipboard(clip_text: Option<String>) {
    if let Some(prev) = clip_text {
        if let Ok(mut c) = arboard::Clipboard::new() {
            let _ = c.set_text(&prev);
        }
    }
}
