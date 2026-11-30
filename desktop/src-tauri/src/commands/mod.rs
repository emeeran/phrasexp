//! Tauri commands — the frontend→Rust API surface, over Tauri IPC (no HTTP). Each
//! returns `Result<T, ApiError>`; `ApiError` serializes to `{ code, message }` which
//! the frontend inspects.

use std::sync::atomic::Ordering;

use base64::Engine as _;
use tauri::{Emitter, LogicalSize, Manager, Size, State};
use uuid::Uuid;

use crate::domain::models::*;
use crate::domain::{now_iso, ApiError, DomainError, DomainResult};
use crate::AppState;

mod folders;
mod phrases;
mod expansion;
mod clipboard;
mod ai;
mod sync;
mod import_export;
mod autotext;
mod settings;

pub use folders::*;
pub use phrases::*;
pub use expansion::*;
pub use clipboard::*;
pub use ai::*;
pub use sync::*;
pub use import_export::*;
pub use autotext::*;
pub use settings::*;

fn not_found(msg: impl Into<String>) -> ApiError {
    ApiError::from(DomainError::NotFound(msg.into()))
}

// -- helpers --------------------------------------------------------------- //
pub(crate) fn apply_update(existing: Phrase, u: PhraseUpdate) -> DomainResult<Phrase> {
    let mut abbreviation = u.abbreviation.clone().or(existing.abbreviation.clone());
    let triggers = u
        .triggers
        .clone()
        .unwrap_or_else(|| existing.triggers.clone());
    if let Some(t) = canonicalize_autotext(&triggers)? {
        abbreviation = t.abbreviation.clone();
    }
    let updated = Phrase {
        id: existing.id,
        folder_id: u.folder_id.unwrap_or(existing.folder_id),
        name: u.name.unwrap_or(existing.name),
        abbreviation,
        content_type: u.content_type.unwrap_or(existing.content_type),
        body: u.body.unwrap_or(existing.body),
        triggers,
        sensitive: u.sensitive.unwrap_or(existing.sensitive),
        app_scope: u.app_scope.or(existing.app_scope),
        // Usage stats are never part of an update payload — always carried over.
        expanded_count: existing.expanded_count,
        last_used_at: existing.last_used_at.clone(),
        case_mode: u.case_mode.unwrap_or(existing.case_mode),
        created_at: existing.created_at,
        updated_at: existing.updated_at,
        deleted_at: existing.deleted_at,
        tags: u.tags.unwrap_or(existing.tags),
    };
    // Same validation the create path enforces (body non-empty, content type allowed).
    updated.validate()?;
    Ok(updated)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ahk_parser_handles_plain_options_comments_and_skips() {
        let src = "\
#SingleInstance Force
; a comment
::btw::by the way
:*:sig::Best regards,  ; trailing comment
:*?C:Ty::Thank you
::exclude::
::empty::   
::spaced :: kept as written
not a hotstring
::multi::
(
line two
)
";
        let got = parse_ahk(src);
        assert_eq!(
            got,
            vec![
                ("btw".to_string(), "by the way".to_string()),
                ("sig".to_string(), "Best regards,".to_string()),
                ("Ty".to_string(), "Thank you".to_string()),
                ("spaced".to_string(), "kept as written".to_string()),
            ]
        );
    }

    #[test]
    fn stored_image_path_rejects_traversal_and_non_png() {
        let root = std::env::temp_dir().join(format!("phrasexp-img-{}", uuid::Uuid::new_v4()));
        let images = root.join("images");
        std::fs::create_dir_all(&images).unwrap();
        std::fs::write(images.join("ok.png"), b"x").unwrap();
        std::fs::write(root.join("outside.png"), b"x").unwrap();
        std::fs::write(images.join("note.txt"), b"x").unwrap();
        assert!(stored_image_path(&images, &images.join("ok.png")).is_some());
        assert!(stored_image_path(&images, &images.join("../outside.png")).is_none());
        assert!(stored_image_path(&images, &images.join("note.txt")).is_none());
        assert!(stored_image_path(&images, &images.join("missing.png")).is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn size_check_names_the_limit() {
        assert!(check_size("import file", 10, 20).is_ok());
        let e = check_size("import file", MAX_IMPORT_BYTES + 1, MAX_IMPORT_BYTES).unwrap_err();
        assert!(format!("{e:?}").contains("too large"));
    }

    #[test]
    fn secrets_are_redacted_and_placeholders_keep_the_stored_value() {
        let mut stored = Settings::defaults();
        stored.ai_api_key = "sk-real".into();
        stored.sync_passphrase = "pass".into();
        let shown = redact_secrets(stored.clone());
        assert_eq!(shown.ai_api_key, SECRET_PLACEHOLDER);
        assert_eq!(shown.sync_passphrase, "");

        // Saving what the UI got back changes neither secret.
        let merged = keep_stored_secrets(shown.clone(), &stored);
        assert_eq!((merged.ai_api_key.as_str(), merged.sync_passphrase.as_str()), ("sk-real", "pass"));
        // A newly typed key replaces it; clearing the field removes it.
        let mut typed = shown.clone();
        typed.ai_api_key = "sk-new".into();
        assert_eq!(keep_stored_secrets(typed, &stored).ai_api_key, "sk-new");
        let mut cleared = shown;
        cleared.ai_api_key.clear();
        assert_eq!(keep_stored_secrets(cleared, &stored).ai_api_key, "");
        // No key stored → nothing to hide.
        assert_eq!(redact_secrets(Settings::defaults()).ai_api_key, "");
    }
    use std::collections::HashMap;

    #[test]
    fn substitute_template_replaces_param_and_selection() {
        let one = |t: &str| HashMap::from([("language".into(), t.to_string())]);
        let out = substitute_template("To {language}:\n{clipboard}", "hello", &one("German"));
        assert_eq!(out, "To German:\nhello");
        // No params → the token is left literal (required_params guards this path).
        let out = substitute_template("{length} summary of {selection}", "text", &HashMap::new());
        assert_eq!(out, "{length} summary of text");
        // Braces that aren't tokens (spaces/hyphens) are preserved.
        let some_x = HashMap::from([("x".into(), "x".to_string())]);
        let out = substitute_template("keep {not a param} and {x-y} here", "s", &some_x);
        assert_eq!(out, "keep {not a param} and {x-y} here");
        // Every occurrence of the param token is replaced.
        let out = substitute_template("{language} text, to {language}", "s", &one("German"));
        assert_eq!(out, "German text, to German");
        // Substitutable-but-unanswered tokens stay literal everywhere.
        let out = substitute_template("{tone} and {tone}", "s", &HashMap::new());
        assert_eq!(out, "{tone} and {tone}");
    }

    #[test]
    fn param_tokens_lists_every_distinct_interactive_token() {
        assert_eq!(
            param_tokens("Summarize — {length}, as {format}:\n{clipboard}"),
            vec!["length".to_string(), "format".to_string()]
        );
        // Duplicates collapse, clipboard/selection never appear.
        assert_eq!(
            param_tokens("{a} {a} {clipboard} {selection} {b}"),
            vec!["a", "b"]
        );
        assert_eq!(
            param_tokens("Fix grammar:\n{clipboard}"),
            Vec::<String>::new()
        );
        // Unclosed brace stops the scan.
        assert_eq!(param_tokens("x {ok} and {"), vec!["ok".to_string()]);
    }

    #[test]
    fn substitute_template_handles_multiple_tokens() {
        let params = HashMap::from([
            ("length".into(), "30 words".to_string()),
            ("format".into(), "bullet points".to_string()),
        ]);
        let out = substitute_template(
            "Summarize in {length} as {format}:\n{clipboard}",
            "long text",
            &params,
        );
        assert_eq!(out, "Summarize in 30 words as bullet points:\nlong text");
        // One answered, one not: the answered one substitutes, the other stays literal.
        let half = HashMap::from([("length".into(), "30 words".to_string())]);
        let out = substitute_template("{length} as {format}", "s", &half);
        assert_eq!(out, "30 words as {format}");
    }

    #[test]
    fn required_params_enforce_every_placeholder() {
        assert!(required_params("Summarize {length}:", None).is_err());
        let blank = HashMap::from([("length".into(), "  ".to_string())]);
        assert!(required_params("Summarize {length}:", Some(&blank)).is_err());
        let ok = HashMap::from([("length".into(), "30 words".to_string())]);
        assert_eq!(
            required_params("Summarize {length}:", Some(&ok)).unwrap(),
            ok
        );
        // Multi-token: all must be answered; error names the first missing one.
        assert!(required_params("{a} and {b}", Some(&ok)).is_err());
        let both = HashMap::from([
            ("a".into(), "1".to_string()),
            ("b".into(), "2 ".to_string()),
        ]);
        assert_eq!(
            required_params("{a} and {b}", Some(&both)).unwrap()["b"],
            "2"
        );
        // No placeholder → empty map passes.
        assert!(required_params("Fix:\n{clipboard}", None)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn parses_json_with_bom_and_trailing_nul() {
        // aText-style: UTF-8 BOM + JSON + trailing NUL byte. from_str would reject both.
        let raw = "\u{feff}{\"4\":[]}\u{0000}";
        let v = parse_first_json_value(raw).expect("should parse leniently");
        assert!(v.get("4").is_some(), "root object parsed");
        // Trailing garbage (non-NUL) is also ignored.
        let v2 = parse_first_json_value("{\"a\":1}!!!garbage").unwrap();
        assert_eq!(v2.get("a").and_then(|x| x.as_i64()), Some(1));
    }

    #[test]
    fn parses_atext_backup_into_folders_and_phrases() {
        // Mirrors aText's numeric-key schema (BOM + trailing NUL included, like real exports).
        let raw = "\u{feff}{\"0\":\"root\",\"4\":[\
            {\"2\":\"Coding\",\"13\":[\
                {\"1\":[\"py-venv/\"],\"3\":\"t\",\"4\":\"python -m venv .venv\",\"12\":\"venv helper\"},\
                {\"1\":[\"clip/\"],\"3\":\"t\",\"4\":\"see <atext contenteditable=\\\"false\\\">X</atext> here\"}\
            ]}\
        ]}\u{0000}";
        let value = parse_first_json_value(raw).unwrap();
        let (folders, phrases) = parse_atext_library(&value).unwrap();
        assert_eq!(folders.len(), 1);
        assert_eq!(folders[0].name, "Coding");
        assert_eq!(phrases.len(), 2);
        // first snippet: abbr + content + description as name
        assert_eq!(phrases[0].abbreviation.as_deref(), Some("py-venv/"));
        assert_eq!(phrases[0].name, "venv helper");
        assert!(phrases[0].body.iter().any(|s| matches!(s, crate::domain::models::Segment::Text { text } if text == "python -m venv .venv")));
        // second snippet: aText <atext> markers stripped, content used as name
        assert_eq!(phrases[1].abbreviation.as_deref(), Some("clip/"));
        assert!(phrases[1].name.starts_with("see "));
        assert!(!phrases[1].name.contains("<atext"));
        assert!(!phrases[1].name.contains("</atext>"));
        // both phrases link to the imported folder (synthetic id remapped later by import_json)
        assert_eq!(phrases[0].folder_id, folders[0].id);
        assert_eq!(phrases[1].folder_id, folders[0].id);
    }

    #[test]
    fn parse_variations_splits_and_trims() {
        let raw = "First one.\n---\n  Second one.  \n---\n---\nThird one.\n---\nFourth";
        assert_eq!(
            parse_variations(raw, 5),
            vec!["First one.", "Second one.", "Third one.", "Fourth"]
        );
        // count caps the result.
        assert_eq!(parse_variations(raw, 2), vec!["First one.", "Second one."]);
        // No separators → whole response is one variation (still usable).
        assert_eq!(
            parse_variations("Just one variation.", 3),
            vec!["Just one variation."]
        );
        // Empty response → empty vec → command errors.
        assert!(parse_variations("---\n---", 3).is_empty());
    }

    // -- TextExpander / Espanso import parsers (1.6) -------------------------- //
    #[test]
    fn textexpander_csv_header_and_positional() {
        // Official format: abbreviation,snippet,label with header row.
        let official = "abbreviation,snippet,label\n sig,Hello world, Greeting\ninv,\"Line one\nLine two\",Invoice\n";
        let rows = parse_textexpander_csv(official);
        assert_eq!(rows.len(), 2);
        assert_eq!(
            rows[0],
            ("sig".into(), "Hello world".into(), Some("Greeting".into()))
        );
        assert_eq!(rows[1].1, "Line one\nLine two"); // quoted multi-line survives
        assert_eq!(rows[1].2.as_deref(), Some("Invoice"));

        // Headerless fallback: positional (abbr, content), label absent.
        let plain = "br,Best regards\n";
        let rows = parse_textexpander_csv(plain);
        assert_eq!(rows[0], ("br".into(), "Best regards".into(), None));

        // Empty abbr or body rows are skipped.
        let junk = "abbreviation,snippet,label\n,notext,label\nabbr,\n";
        assert!(parse_textexpander_csv(junk).is_empty());
    }

    #[test]
    fn espanso_yaml_simple_multiline_and_quoted() {
        let yaml = concat!(
            "matches:\n",
            "  - trigger: \":hi\"\n",
            "    replace: \"Hi there!\"\n",
            "  - trigger: :sig\n",
            "    replace: |\n",
            "      Best regards,\n",
            "      Sam\n",
            "  - trigger: :q\n",
            "    replace: >-\n",
            "      folded text\n",
        );
        let rows = parse_espanso_yaml(yaml);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0], (":hi".into(), "Hi there!".into(), None));
        assert_eq!(rows[1].1, "Best regards,\nSam");
        assert_eq!(rows[2].1, "folded text");
    }

    #[test]
    fn espanso_yaml_ignores_forms_vars_and_scripts() {
        // A match with `form:` instead of `replace:` is skipped; script/clipboard
        // vars are inert (imported text only, never interpreted). Anything before
        // `matches:` (config keys) is ignored.
        let yaml = concat!(
            "config_option: true\n",
            "matches:\n",
            "  - trigger: :form\n",
            "    form: |\"Name?\"]\n",
            "  - trigger: :date\n",
            "    replace: '{{mydate}}'\n",
            "    vars:\n",
            "      - name: mydate\n",
            "        type: date\n",
            "        params: {format: \"%Y\"}\n",
            "  - trigger: :run\n",
            "    replace: '{{output}}'\n",
            "    vars:\n",
            "      - name: output\n",
            "        type: script\n",
            "        params: {args: [\"rm -rf /\"]}\n",
        );
        let rows = parse_espanso_yaml(yaml);
        // The form match is gone; date/script matches import as LITERAL text — the
        // var references and the script payload never execute in this app.
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0], (":date".into(), "{{mydate}}".into(), None));
        assert_eq!(rows[1], (":run".into(), "{{output}}".into(), None));
        assert!(!rows.iter().any(|(_, r, _)| r.contains("rm -rf")));
    }
}

#[cfg(test)]
mod export_tests {
    use super::*;
    use crate::domain::models::{ContentType, Segment, TriggerBinding, TriggerType};

    fn phrase(abbr: Option<&str>, body: Vec<Segment>, regex: bool) -> Phrase {
        Phrase {
            id: "p".into(),
            folder_id: "f".into(),
            name: "Phrase".into(),
            abbreviation: abbr.map(String::from),
            content_type: ContentType::Plain,
            body,
            triggers: vec![TriggerBinding {
                kind: TriggerType::Autotext,
                abbreviation: abbr.map(String::from),
                key: None,
                regex,
                execute: Default::default(),
            }],
            sensitive: false,
            app_scope: None,
            expanded_count: 0,
            last_used_at: None,
            case_mode: Default::default(),
            created_at: String::new(),
            updated_at: String::new(),
            deleted_at: None,
            tags: Vec::new(),
        }
    }

    fn text(s: &str) -> Vec<Segment> {
        vec![Segment::Text { text: s.into() }]
    }

    #[test]
    fn export_rows_keep_text_only() {
        let ps = vec![
            phrase(Some("sig"), text("Best regards"), false),
            // macro body → skipped
            phrase(
                Some("dt"),
                vec![Segment::Macro {
                    macro_value: crate::domain::models::Macro::Uuid,
                }],
                false,
            ),
            // regex trigger → skipped
            phrase(Some(":[a-z]+"), text("x"), true),
            // no abbreviation → skipped
            phrase(None, text("y"), false),
        ];
        let (rows, skipped) = export_rows(&ps);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].trigger, "sig");
        assert_eq!(rows[0].text, "Best regards");
        assert_eq!(skipped, 3);
    }

    #[test]
    fn textexpander_csv_round_trips_commas_and_newlines() {
        let rows = vec![ExportRow {
            trigger: ":addr".into(),
            label: "Address".into(),
            text: "Line1, with comma\nLine2".into(),
        }];
        let csv = textexpander_csv(&rows);
        assert!(csv.starts_with("abbreviation,snippet,label"), "header: {csv}");
        // The csv writer quotes fields containing commas/newlines — parse it back.
        let parsed = parse_textexpander_csv(&csv);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].0, ":addr");
        assert_eq!(parsed[0].1, "Line1, with comma\nLine2");
    }

    #[test]
    fn plain_csv_round_trips() {
        let rows = vec![ExportRow {
            trigger: "a1".into(),
            label: "n".into(),
            text: "hello, world".into(),
        }];
        let csv = plain_csv(&rows);
        assert_eq!(csv, "a1,\"hello, world\"\n");
    }

    #[test]
    fn espanso_yaml_has_matches_shape() {
        let rows = vec![ExportRow {
            trigger: ":hello".into(),
            label: "Greeting".into(),
            text: "multi\nline".into(),
        }];
        let yaml = espanso_yaml(&rows);
        assert!(yaml.starts_with("matches:"), "shape: {yaml}");
        assert!(yaml.contains("trigger: ':hello'") || yaml.contains("trigger: \":hello\"") || yaml.contains("trigger: :hello"), "trigger: {yaml}");
        assert!(yaml.contains("multi"), "multiline replace missing: {yaml}");
    }
}
