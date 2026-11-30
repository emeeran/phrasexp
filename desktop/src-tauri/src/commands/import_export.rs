//! Library import/export and the format importers/exporters.

use super::*;

// -- Library import/export ------------------------------------------------- //
/// Export the whole library (folders + active phrases) as JSON. The payload includes
/// `sensitive_count` so the UI can warn that `list_phrases` returns DECRYPTED bodies —
/// the export file is NOT encrypted, so treat it as sensitive.
#[tauri::command]
pub fn export_library(state: State<'_, AppState>) -> Result<serde_json::Value, ApiError> {
    let folders = state.db.list_folders()?;
    let phrases = state.db.list_phrases(None, None, false)?;
    let sensitive_count = phrases.iter().filter(|p| p.sensitive).count();
    Ok(serde_json::json!({
        "folders": folders,
        "phrases": phrases,
        "sensitive_count": sensitive_count,
    }))
}

// -- Format exporters (3.3): Espanso YAML / TextExpander CSV / plain CSV ------- //
// Foreign formats carry TEXT-ONLY snippets: macros, images, and AI bodies have no
// honest representation there, so phrases containing them are SKIPPED and the
// count is reported. Regex triggers and app scoping likewise don't transfer.

/// One exportable row: trigger/abbreviation, replacement text, label.
pub(crate) struct ExportRow {
    pub(crate) trigger: String,
    pub(crate) label: String,
    pub(crate) text: String,
}

/// Distill phrases into export rows; returns (rows, skipped_count). Phrases
/// without an abbreviation, with regex triggers, with macro/image/AI bodies, or
/// with empty text are skipped. Pure — unit-tested.
pub(crate) fn export_rows(phrases: &[Phrase]) -> (Vec<ExportRow>, usize) {
    let mut rows = Vec::new();
    let mut skipped = 0usize;
    for p in phrases {
        let Some(abbr) = p.abbreviation.as_deref().filter(|a| !a.is_empty()) else {
            skipped += 1;
            continue;
        };
        let is_regex = p
            .triggers
            .iter()
            .any(|t| t.kind == crate::domain::models::TriggerType::Autotext && t.regex);
        if is_regex {
            skipped += 1;
            continue;
        }
        // Only plain-text bodies transfer; anything else (macro/image segment) can't.
        let mut text = String::new();
        let mut exportable = true;
        for seg in &p.body {
            match seg {
                crate::domain::models::Segment::Text { text: t } => text.push_str(t),
                _ => {
                    exportable = false;
                    break;
                }
            }
        }
        if !exportable || text.trim().is_empty() {
            skipped += 1;
            continue;
        }
        rows.push(ExportRow {
            trigger: abbr.to_string(),
            label: p.name.clone(),
            text,
        });
    }
    (rows, skipped)
}

pub(crate) fn export_payload(text: String, exported: usize, skipped: usize) -> serde_json::Value {
    serde_json::json!({ "text": text, "exported": exported, "skipped": skipped })
}

/// Espanso `matches` YAML — re-importable by Espanso directly (`espanso match`).
#[tauri::command]
pub fn export_espanso(state: State<'_, AppState>) -> Result<serde_json::Value, ApiError> {
    let phrases = state.db.list_phrases(None, None, false)?;
    let (rows, skipped) = export_rows(&phrases);
    let text = espanso_yaml(&rows);
    Ok(export_payload(text, rows.len(), skipped))
}

/// TextExpander CSV (official columns: abbreviation, snippet, label) — round-trips
/// through the existing `import_textexpander`.
#[tauri::command]
pub fn export_textexpander_csv(state: State<'_, AppState>) -> Result<serde_json::Value, ApiError> {
    let phrases = state.db.list_phrases(None, None, false)?;
    let (rows, skipped) = export_rows(&phrases);
    Ok(export_payload(textexpander_csv(&rows), rows.len(), skipped))
}

/// Plain CSV (`abbreviation,text` per line) — round-trips through `import_csv`.
#[tauri::command]
pub fn export_csv(state: State<'_, AppState>) -> Result<serde_json::Value, ApiError> {
    let phrases = state.db.list_phrases(None, None, false)?;
    let (rows, skipped) = export_rows(&phrases);
    Ok(export_payload(plain_csv(&rows), rows.len(), skipped))
}

pub(crate) fn textexpander_csv(rows: &[ExportRow]) -> String {
    let mut w = csv::WriterBuilder::new().from_writer(Vec::new());
    let _ = w.write_record(["abbreviation", "snippet", "label"]);
    for r in rows {
        let _ = w.write_record([&r.trigger, &r.text, &r.label]);
    }
    String::from_utf8_lossy(&w.into_inner().unwrap_or_default()).into_owned()
}

/// Espanso `matches` YAML (pure helper — the command wraps it with counts).
/// serde_yaml emits literal block scalars for multiline `replace` values, so
/// multi-line snippets round-trip without hand-rolled quoting.
pub(crate) fn espanso_yaml(rows: &[ExportRow]) -> String {
    let matches: Vec<serde_yaml::Value> = rows
        .iter()
        .map(|r| {
            serde_yaml::to_value(serde_json::json!({
                "trigger": r.trigger,
                "replace": r.text,
                "label": r.label,
            }))
            .unwrap_or(serde_yaml::Value::Null)
        })
        .collect();
    let mut root = serde_yaml::Mapping::new();
    root.insert(
        serde_yaml::Value::from("matches"),
        serde_yaml::to_value(&matches).unwrap_or(serde_yaml::Value::Null),
    );
    serde_yaml::to_string(&serde_yaml::Value::Mapping(root)).unwrap_or_default()
}

pub(crate) fn plain_csv(rows: &[ExportRow]) -> String {
    let mut w = csv::WriterBuilder::new().from_writer(Vec::new());
    for r in rows {
        let _ = w.write_record([&r.trigger, &r.text]);
    }
    String::from_utf8_lossy(&w.into_inner().unwrap_or_default()).into_owned()
}

/// Import phrases from CSV: one per line, `abbreviation,text` (text may contain commas).
/// Existing abbreviations are skipped. Returns the number imported.
#[tauri::command]
pub fn import_csv(
    csv_text: String,
    folder_id: Option<String>,
    state: State<'_, AppState>,
) -> Result<u32, ApiError> {
    check_size("import file", csv_text.len(), MAX_IMPORT_BYTES)?;
    let folder_id = resolve_folder(&state, folder_id)?;

    let mut rdr = csv::ReaderBuilder::new()
        .has_headers(false)
        .from_reader(csv_text.as_bytes());
    let mut count = 0u32;
    for result in rdr.records() {
        let Ok(record) = result else { continue };
        if record.len() < 2 {
            continue;
        }
        let abbr = record[0].trim().to_string();
        let text = record[1].to_string();
        if abbr.is_empty() && text.is_empty() {
            continue;
        }
        count += create_import_phrase(&state, &folder_id, &abbr, &text, None)?;
    }
    after_library_change(&state, None, false);
    Ok(count)
}

// -- TextExpander / Espanso import (1.6) ------------------------------------ //
/// One parsed import row: abbreviation, replacement text, optional label.
pub(crate) type ImportRow = (String, String, Option<String>);

/// Parse a TextExpander CSV export (official columns: abbreviation, snippet, label).
/// The header row is detected by name when present; otherwise columns fall back to
/// positional (0=abbr, 1=content). Pure — unit-tested without the DB.
pub(crate) fn parse_textexpander_csv(csv_text: &str) -> Vec<ImportRow> {
    let mut rdr = csv::ReaderBuilder::new()
        .has_headers(false)
        .from_reader(csv_text.as_bytes());
    let records: Vec<Vec<String>> = rdr
        .records()
        .filter_map(|r| r.ok())
        .map(|r| r.iter().map(|c| c.to_string()).collect())
        .collect();
    let mut rows = Vec::new();
    let mut abbr_col = 0usize;
    let mut body_col = 1usize;
    let mut label_col: Option<usize> = None;
    let mut start = 0usize;
    if let Some(first) = records.first() {
        let lower: Vec<String> = first.iter().map(|c| c.trim().to_lowercase()).collect();
        if let Some(i) = lower.iter().position(|c| c == "abbreviation") {
            abbr_col = i;
            body_col = lower
                .iter()
                .position(|c| c == "snippet" || c == "content")
                .unwrap_or(i + 1);
            label_col = lower.iter().position(|c| c == "label" || c == "name");
            start = 1; // header row consumed
        }
    }
    for rec in &records[start..] {
        let abbr = rec
            .get(abbr_col)
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        let body = rec.get(body_col).cloned().unwrap_or_default();
        if abbr.is_empty() || body.is_empty() {
            continue;
        }
        let label = label_col
            .and_then(|i| rec.get(i))
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        rows.push((abbr, body, label));
    }
    rows
}

/// Parse an Espanso matches file (YAML subset): entries under `matches:` with
/// `trigger:` + `replace:` keys, including `|`/`|-`/`>` block scalars. Everything
/// else — forms, vars, script extensions — is IGNORED: only literal replacement
/// text is imported, and this app never interprets Espanso semantics, so nothing
/// imported can execute. Pure — unit-tested without the DB.
pub(crate) fn parse_espanso_yaml(yaml: &str) -> Vec<ImportRow> {
    let mut rows = Vec::new();
    let mut in_matches = false;
    let mut trigger: Option<String> = None;
    let mut replace: Option<String> = None;
    // Indent of the `replace:` key while a block scalar (|/>) is being collected.
    let mut block_key_indent: Option<usize> = None;

    fn flush(
        rows: &mut Vec<ImportRow>,
        trigger: &mut Option<String>,
        replace: &mut Option<String>,
    ) {
        if let (Some(t), Some(r)) = (trigger.take(), replace.take()) {
            let t = t.trim();
            let r = r.trim();
            if !t.is_empty() && !r.is_empty() {
                rows.push((t.to_string(), r.to_string(), None));
            }
        }
    }

    /// Store one `trigger:`/`replace:` key line (with or without the `- ` list
    /// prefix already stripped). Other keys (form/vars/extensions) are ignored;
    /// a match without a literal `replace` is skipped at flush — imported
    /// snippets are inert text only.
    fn store_match_key(
        body: &str,
        indent: usize,
        trigger: &mut Option<String>,
        replace: &mut Option<String>,
        block_key_indent: &mut Option<usize>,
    ) {
        if let Some(v) = body.strip_prefix("trigger:") {
            *trigger = Some(unquote(v));
        } else if let Some(v) = body.strip_prefix("replace:") {
            let v = v.trim();
            if matches!(v, "|" | "|-" | "|+" | ">" | ">-") {
                *block_key_indent = Some(indent);
                *replace = Some(String::new());
            } else if !v.is_empty() {
                *replace = Some(unquote(v));
            }
        }
    }

    for raw in yaml.lines() {
        // Inside a block scalar: blank lines and anything deeper-indented than the
        // `replace:` key are content. Collected as literal lines (the folded `>`
        // variant is imported line-broken rather than space-folded — close enough
        // for snippet text, and honest about being a subset parser).
        if let Some(key_indent) = block_key_indent {
            let line_indent = raw.len() - raw.trim_start().len();
            if raw.trim().is_empty() || line_indent > key_indent {
                if let Some(r) = &mut replace {
                    if !r.is_empty() {
                        r.push('\n');
                    }
                    // Strip the standard 2-space content indent relative to the key
                    // (deeper content keeps its extra spaces). Byte slicing is safe:
                    // the prefix is only treated as indent when it's all whitespace.
                    let strip = key_indent + 2;
                    let content = match raw.get(..strip.min(raw.len())) {
                        Some(prefix) if prefix.trim().is_empty() => {
                            raw.get(strip.min(raw.len())..).unwrap_or(raw.trim_start())
                        }
                        _ => raw.trim_start(),
                    };
                    r.push_str(content.trim_end());
                }
                continue;
            }
            block_key_indent = None;
            flush(&mut rows, &mut trigger, &mut replace);
        }
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let indent = raw.len() - raw.trim_start().len();
        if trimmed == "matches:" {
            in_matches = true;
            continue;
        }
        if !in_matches {
            continue;
        }
        // A new list item ends the previous match entry.
        if let Some(rest) = trimmed.strip_prefix("- ") {
            flush(&mut rows, &mut trigger, &mut replace);
            store_match_key(
                rest.trim(),
                indent,
                &mut trigger,
                &mut replace,
                &mut block_key_indent,
            );
            // Other first-keys (form:, word:, ...) — entry ignored via empty replace.
            continue;
        }
        store_match_key(
            trimmed,
            indent,
            &mut trigger,
            &mut replace,
            &mut block_key_indent,
        );
    }
    flush(&mut rows, &mut trigger, &mut replace);
    rows
}

/// Strip matching single/double quotes from a YAML scalar value.
pub(crate) fn unquote(v: &str) -> String {
    let v = v.trim();
    if v.len() >= 2
        && ((v.starts_with('"') && v.ends_with('"')) || (v.starts_with('\'') && v.ends_with('\'')))
    {
        v[1..v.len() - 1].to_string()
    } else {
        v.to_string()
    }
}

/// Import a TextExpander CSV export.
#[tauri::command]
pub fn import_textexpander(
    csv_text: String,
    folder_id: Option<String>,
    state: State<'_, AppState>,
) -> Result<u32, ApiError> {
    check_size("import file", csv_text.len(), MAX_IMPORT_BYTES)?;
    let folder_id = resolve_folder(&state, folder_id)?;
    let mut count = 0u32;
    for (abbr, body, label) in parse_textexpander_csv(&csv_text) {
        count += create_import_phrase(&state, &folder_id, &abbr, &body, label.as_deref())?;
    }
    after_library_change(&state, None, false);
    Ok(count)
}

/// Import an Espanso matches YAML file (literal trigger/replace pairs only).
#[tauri::command]
pub fn import_espanso(
    yaml_text: String,
    folder_id: Option<String>,
    state: State<'_, AppState>,
) -> Result<u32, ApiError> {
    check_size("import file", yaml_text.len(), MAX_IMPORT_BYTES)?;
    let folder_id = resolve_folder(&state, folder_id)?;
    let mut count = 0u32;
    for (trigger, body, label) in parse_espanso_yaml(&yaml_text) {
        count += create_import_phrase(&state, &folder_id, &trigger, &body, label.as_deref())?;
    }
    after_library_change(&state, None, false);
    Ok(count)
}

/// Create a phrase with a single text segment + autotext trigger. `label` (from
/// snippet metadata) overrides the name, which otherwise falls back to the first
/// 80 chars of the text, or the abbreviation for empty text. Returns 1 on success,
/// 0 on skip (e.g. duplicate id).
pub(crate) fn create_import_phrase(
    state: &State<'_, AppState>,
    folder_id: &str,
    abbr: &str,
    text: &str,
    label: Option<&str>,
) -> Result<u32, ApiError> {
    let name: String = match label {
        Some(l) => l.chars().take(80).collect(),
        None if text.is_empty() => abbr.to_string(),
        None => text.chars().take(80).collect(),
    };
    let phrase = simple_phrase(folder_id.to_string(), abbr, text, name);
    if state.db.create_phrase(&phrase).is_ok() {
        Ok(1)
    } else {
        Ok(0)
    }
}

/// Import AutoHotKey hotstrings (::trigger::replacement format).
/// Skips exclusion hotstrings (no replacement), directives, and comments.
#[tauri::command]
pub fn import_ahk(
    ahk_text: String,
    folder_id: Option<String>,
    state: State<'_, AppState>,
) -> Result<u32, ApiError> {
    check_size("import file", ahk_text.len(), MAX_IMPORT_BYTES)?;
    let folder_id = resolve_folder(&state, folder_id)?;

    let mut count = 0u32;
    for (abbr, replacement) in parse_ahk(&ahk_text) {
        count += create_import_phrase(&state, &folder_id, &abbr, &replacement, None)?;
    }
    after_library_change(&state, None, false);
    Ok(count)
}

/// Parse AutoHotkey hotstrings: `::trigger::replacement` and the options form
/// `:*?C:trigger::replacement` (options are accepted and ignored — the old parser
/// skipped such lines entirely). Skips directives (`#`), comments (`;`), blank lines,
/// exclusion hotstrings with no replacement, and multi-line `::x::` + `(...)` blocks.
/// Inline comments (` ;` after two spaces, AHK's rule) are stripped.
pub(crate) fn parse_ahk(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('#') || line.starts_with(';') || line.is_empty() {
            continue;
        }
        // `:options:` prefix → strip up to the second colon.
        let Some(rest) = line.strip_prefix(':') else {
            continue;
        };
        let Some(opt_end) = rest.find(':') else {
            continue;
        };
        let rest = &rest[opt_end + 1..];
        let Some(idx) = rest.find("::") else {
            continue;
        };
        let abbr = rest[..idx].trim();
        let replacement_raw = &rest[idx + 2..];
        let replacement = replacement_raw
            .split("  ;")
            .next()
            .unwrap_or(replacement_raw)
            .trim();
        if abbr.is_empty() || replacement.is_empty() {
            continue;
        }
        out.push((abbr.to_string(), replacement.to_string()));
    }
    out
}

/// Import from an aText backup (.atext). Best-effort: the format embeds binary framing
/// within text values, so extraction is approximate. Finds abbreviation+content pairs
/// by detecting readable text separated by binary gaps (which become multi-space when
/// non-printable bytes are stripped). Returns the number imported.
#[tauri::command]
pub fn import_atext(
    atext_text: String,
    folder_id: Option<String>,
    state: State<'_, AppState>,
) -> Result<u32, ApiError> {
    check_size("import file", atext_text.len(), MAX_IMPORT_BYTES)?;
    // aText exports both binary .atext AND JSON. If the input is JSON, delegate to the JSON
    // importer (it understands aText's numeric-key schema); the binary regex parser below
    // would otherwise yield 0 phrases on a JSON file.
    let is_json = atext_text
        .trim_start()
        .trim_start_matches('\u{feff}')
        .starts_with(['{', '[']);
    if is_json {
        return import_json(atext_text, folder_id, state);
    }
    let folder_id = resolve_folder(&state, folder_id)?;

    // Strip non-printable bytes → spaces (binary framing becomes 2+ space gaps).
    let text: String = atext_text
        .chars()
        .map(|c| {
            if c.is_ascii_graphic() || c == ' ' {
                c
            } else {
                ' '
            }
        })
        .collect();

    // Find pairs: abbreviation (2-20 chars, starts with letter) + 2+ spaces + content (5+).
    let re = regex::Regex::new(
        r"([A-Za-z][A-Za-z0-9_,;:!/\.@#\-]{1,19}) {2,}([A-Za-z][A-Za-z0-9 ,.\!\?;\:\-()/\n']{4,200})",
    )
    .map_err(|e| ApiError::from(DomainError::Validation(format!("regex: {e}"))))?;

    let mut count = 0u32;
    let mut seen = std::collections::HashSet::new();

    for cap in re.captures_iter(&text) {
        let abbr = cap.get(1).map(|m| m.as_str()).unwrap_or("").trim();
        let content = cap.get(2).map(|m| m.as_str()).unwrap_or("").trim();

        // Aggressive filter: skip noise (UUIDs, hex, base64, JSON, too short/long).
        if abbr.len() < 2 || content.len() < 5 || content.len() > 200 {
            continue;
        }
        if abbr
            .chars()
            .filter(|c| c.is_ascii_hexdigit() || *c == '-')
            .count()
            == abbr.len()
        {
            continue; // UUID-like
        }
        if content.contains("{\"") || content.contains("=\"") || content.contains("BORw0") {
            continue; // JSON / base64
        }
        // Content should be mostly readable (>60% alpha+space).
        let readable = content
            .chars()
            .filter(|c| c.is_alphanumeric() || *c == ' ')
            .count();
        if (readable as f64 / content.len() as f64) < 0.6 {
            continue;
        }
        if seen.contains(abbr) {
            continue;
        }
        seen.insert(abbr.to_string());

        count += create_import_phrase(&state, &folder_id, abbr, content, None)?;
    }

    after_library_change(&state, None, false);
    Ok(count)
}

/// Parse the first JSON value in `text`, tolerating a leading UTF-8 BOM and any trailing
/// bytes (aText appends a NUL; `serde_json::from_str` rejects both). Used by `import_json`.
pub(crate) fn parse_first_json_value(text: &str) -> Result<serde_json::Value, serde_json::Error> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut de = serde_json::Deserializer::from_str(text);
    <serde_json::Value as serde::Deserialize>::deserialize(&mut de)
}

/// Parse an aText JSON backup (its numeric-key schema):
///   { "4":[ { "2": group_name, "13":[ { "1":[triggers], "4": content, "12": desc? } ] } ] }
/// Each group becomes a folder; each snippet becomes a plain-text phrase with its first trigger
/// as the abbreviation. Strips aText's internal `<atext ...>...</atext>` clipboard-macro markers
/// from content. Returns (folders, phrases) with phrases linked to their group's folder id.
pub(crate) fn parse_atext_library(value: &serde_json::Value) -> Result<(Vec<Folder>, Vec<Phrase>), ApiError> {
    let groups = value.get("4").and_then(|v| v.as_array()).ok_or_else(|| {
        ApiError::from(DomainError::Validation(
            "unrecognized JSON: expected a PhraseXp library, a phrase array, or an aText backup"
                .into(),
        ))
    })?;
    let tag_re = regex::Regex::new(r#"<atext[^>]*>|</atext>"#)
        .map_err(|e| ApiError::from(DomainError::Validation(format!("regex: {e}"))))?;
    let mut folders = Vec::new();
    let mut phrases = Vec::new();
    for (gi, group) in groups.iter().enumerate() {
        let gname = group
            .get("2")
            .and_then(|v| v.as_str())
            .unwrap_or("Imported")
            .to_string();
        // Synthetic folder id — import_json remaps it to a fresh UUID on insert.
        let folder_id = format!("__atext_group_{gi}");
        folders.push(Folder {
            id: folder_id.clone(),
            name: gname,
            parent_id: None,
            created_at: now_iso(),
            enabled: true,
        });
        if let Some(snippets) = group.get("13").and_then(|v| v.as_array()) {
            for snip in snippets {
                let abbr = snip
                    .get("1")
                    .and_then(|v| v.as_array())
                    .and_then(|a| a.first())
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let content = snip.get("4").and_then(|v| v.as_str()).unwrap_or("");
                let content = tag_re.replace_all(content, "").trim().to_string();
                if abbr.is_empty() && content.is_empty() {
                    continue;
                }
                let name = snip
                    .get("12")
                    .and_then(|v| v.as_str())
                    .map(String::from)
                    .unwrap_or_else(|| {
                        if content.is_empty() {
                            abbr.to_string()
                        } else {
                            content.chars().take(80).collect()
                        }
                    });
                phrases.push(simple_phrase(folder_id.clone(), abbr, &content, name));
            }
        }
    }
    Ok((folders, phrases))
}

/// Import a PhraseXp library export — `{"folders":[...],"phrases":[...]}` (the format produced
/// by `export_library`). Also accepts a bare `[phrase,...]` array. Preserves folder hierarchy
/// (rooted at `folder_id` when given) and full phrase bodies (macros, triggers); assigns fresh
/// IDs and remaps folder + nested-phrase references so re-importing can't collide. Phrases whose
/// abbreviation already exists are skipped. Returns the number of phrases imported.
#[tauri::command]
pub fn import_json(
    json_text: String,
    folder_id: Option<String>,
    state: State<'_, AppState>,
) -> Result<u32, ApiError> {
    check_size("import file", json_text.len(), MAX_IMPORT_BYTES)?;
    #[derive(serde::Deserialize)]
    struct LibraryImport {
        #[serde(default)]
        folders: Vec<Folder>,
        #[serde(default)]
        phrases: Vec<Phrase>,
    }
    // Strip BOM + tolerate trailing bytes (aText appends a NUL), then dispatch on shape.
    let value = parse_first_json_value(&json_text)
        .map_err(|e| ApiError::from(DomainError::Validation(format!("invalid JSON: {e}"))))?;
    let lib = match &value {
        serde_json::Value::Array(_) => {
            let phrases: Vec<Phrase> = serde_json::from_value(value.clone()).map_err(|e| {
                ApiError::from(DomainError::Validation(format!(
                    "invalid phrase array: {e}"
                )))
            })?;
            LibraryImport {
                folders: vec![],
                phrases,
            }
        }
        serde_json::Value::Object(map)
            if map.contains_key("folders") || map.contains_key("phrases") =>
        {
            serde_json::from_value::<LibraryImport>(value.clone()).map_err(|e| {
                ApiError::from(DomainError::Validation(format!(
                    "invalid library JSON: {e}"
                )))
            })?
        }
        serde_json::Value::Object(_) => {
            // Assume aText backup format (numeric keys: {"4":[groups...]}).
            let (folders, phrases) = parse_atext_library(&value)?;
            LibraryImport { folders, phrases }
        }
        _ => {
            return Err(ApiError::from(DomainError::Validation(
                "JSON must be an object or array".into(),
            )));
        }
    };

    // Folders: create with remapped parent_ids, rooted at `folder_id` (or root). Topologically
    // create parents before children; unresolved parents (cycles) fall back to root.
    let mut folder_map: std::collections::HashMap<String, String> =
        std::collections::HashMap::new();
    let mut pending = lib.folders;
    let mut passes = 0;
    while !pending.is_empty() && passes < 16 {
        let mut deferred = Vec::new();
        for f in pending.drain(..) {
            let parent_new = match &f.parent_id {
                Some(p) => match folder_map.get(p) {
                    Some(n) => Some(n.clone()),
                    None => {
                        deferred.push(f);
                        continue;
                    }
                },
                None => folder_id.clone(),
            };
            let new_id = Uuid::new_v4().to_string();
            let inserted = state
                .db
                .create_folder(&Folder {
                    id: new_id.clone(),
                    name: f.name,
                    parent_id: parent_new,
                    created_at: now_iso(),
                    enabled: f.enabled,
                })
                .is_ok();
            folder_map.insert(
                f.id,
                if inserted {
                    new_id
                } else {
                    folder_id.clone().unwrap_or_default()
                },
            );
        }
        pending = deferred;
        passes += 1;
    }
    for f in pending {
        let new_id = Uuid::new_v4().to_string();
        // Map only to a folder that really exists: a swallowed create error used to
        // leave phrases pointing at a missing folder (FK failure → silently dropped).
        // On failure the phrases fall back to the target folder below.
        match state.db.create_folder(&Folder {
            id: new_id.clone(),
            name: f.name.clone(),
            parent_id: folder_id.clone(),
            created_at: now_iso(),
            enabled: f.enabled,
        }) {
            Ok(_) => {
                folder_map.insert(f.id, new_id);
            }
            Err(e) => {
                crate::debug_log(&format!("import: folder {:?} not created ({e}); using target", f.name));
                folder_map.insert(f.id, folder_id.clone().unwrap_or_default());
            }
        }
    }

    // Phrases: pre-assign fresh IDs so Nested-macro phrase_id refs can be remapped.
    let phrase_id_map: std::collections::HashMap<String, String> = lib
        .phrases
        .iter()
        .map(|p| (p.id.clone(), Uuid::new_v4().to_string()))
        .collect();

    let mut count = 0u32;
    for mut p in lib.phrases {
        // Trust boundary: an imported library must not carry Shell/File/Env macros
        // (every other import format already only produces inert text phrases).
        if p.has_untrusted_macros() {
            crate::debug_log(&format!("import: skipping phrase with Shell/File/Env macro: {}", p.name));
            continue;
        }
        // Remap Nested-macro references to the imported phrase's new id.
        for seg in p.body.iter_mut() {
            if let Segment::Macro {
                macro_value: Macro::Nested { phrase_id },
            } = seg
            {
                if let Some(new_pid) = phrase_id_map.get(phrase_id) {
                    *phrase_id = new_pid.clone();
                }
            }
        }
        // Resolve a home folder: the remapped original, else the target, else skip.
        let folder = if let Some(f) = folder_map.get(&p.folder_id).filter(|f| !f.is_empty()) {
            f.clone()
        } else if let Some(t) = &folder_id {
            t.clone()
        } else {
            continue;
        };
        p.id = phrase_id_map
            .get(&p.id)
            .cloned()
            .unwrap_or_else(|| Uuid::new_v4().to_string());
        p.folder_id = folder;
        p.created_at = now_iso();
        p.updated_at = now_iso();
        p.deleted_at = None;
        if state.db.create_phrase(&p).is_ok() {
            count += 1;
        }
    }

    after_library_change(&state, None, false);
    Ok(count)
}

/// Resolve or create a folder for imports.
pub(crate) fn resolve_folder(
    state: &State<'_, AppState>,
    folder_id: Option<String>,
) -> Result<String, ApiError> {
    Ok(match folder_id {
        Some(f) => f,
        None => {
            state
                .db
                .create_folder(&Folder {
                    id: Uuid::new_v4().to_string(),
                    name: "Imported".into(),
                    parent_id: None,
                    created_at: now_iso(),
                    enabled: true,
                })?
                .id
        }
    })
}

/// Build a single text-segment phrase with an optional autotext trigger — the shape
/// every plain import path (CSV, aText, JSON-fallback) produces.
pub(crate) fn simple_phrase(folder_id: String, abbr: &str, text: &str, name: String) -> Phrase {
    let triggers = if abbr.is_empty() {
        Vec::new()
    } else {
        vec![TriggerBinding {
            kind: TriggerType::Autotext,
            abbreviation: Some(abbr.to_string()),
            key: None,
            regex: false,
            execute: Default::default(),
        }]
    };
    Phrase {
        id: Uuid::new_v4().to_string(),
        folder_id,
        name,
        abbreviation: if abbr.is_empty() {
            None
        } else {
            Some(abbr.to_string())
        },
        content_type: ContentType::Plain,
        body: vec![Segment::Text {
            text: text.to_string(),
        }],
        triggers,
        sensitive: false,
        app_scope: None,
        expanded_count: 0,
        last_used_at: None,
        case_mode: Default::default(),
        created_at: now_iso(),
        updated_at: now_iso(),
        deleted_at: None,
        tags: Vec::new(),
    }
}

/// Find phrases with duplicate first-text content, grouped.
#[tauri::command]
pub fn find_duplicates(state: State<'_, AppState>) -> Result<Vec<Vec<PhraseSummary>>, ApiError> {
    let groups = state.db.find_duplicates()?;
    Ok(groups
        .iter()
        .map(|g| g.iter().map(|p| state.db.summary(p)).collect())
        .collect())
}

/// Version history for a phrase.
#[tauri::command]
pub fn list_versions(
    phrase_id: String,
    state: State<'_, AppState>,
) -> Result<Vec<PhraseVersion>, ApiError> {
    Ok(state.db.list_versions(&phrase_id)?)
}

/// Restore a phrase to a prior version (snapshots the current state first).
#[tauri::command]
pub fn restore_version(
    phrase_id: String,
    version_id: String,
    state: State<'_, AppState>,
) -> Result<Phrase, ApiError> {
    let p = state.db.restore_version(&phrase_id, &version_id)?;
    after_library_change(&state, None, false);
    Ok(p)
}
