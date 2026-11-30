//! Repository tests.

use super::*;
use crate::domain::models::Macro;
use chrono::TimeZone;
use std::collections::HashMap;

fn db() -> Db {
    Db::open_in_memory().unwrap()
}

#[test]
fn counter_increments_per_name_and_persists() {
    let db = db();
    assert_eq!(db.next_counter("inv").unwrap(), 1);
    assert_eq!(db.next_counter("inv").unwrap(), 2);
    assert_eq!(db.next_counter("other").unwrap(), 1); // separate sequence
    assert_eq!(db.next_counter("inv").unwrap(), 3);
}

#[test]
fn add_spellcheck_ignore_persists_idempotently() {
    let db = db();
    let _ = db.load_settings().unwrap(); // ensure the settings row exists
    db.add_spellcheck_ignore("Frontline").unwrap();
    db.add_spellcheck_ignore("frontline").unwrap(); // case-insensitive duplicate
    db.add_spellcheck_ignore("nginx").unwrap();
    let s = db.load_settings().unwrap();
    let words: Vec<&str> = s.spellcheck_ignore.split(',').map(|w| w.trim()).collect();
    assert!(words.contains(&"frontline"), "stored lowercased");
    assert!(words.contains(&"nginx"));
    assert_eq!(
        words.iter().filter(|w| **w == "frontline").count(),
        1,
        "idempotent"
    );
}

#[test]
fn spellcheck_learned_roundtrip_and_unlearn() {
    let db = db();
    let _ = db.load_settings().unwrap(); // ensure settings row / migrations ran
    db.add_spellcheck_learned("recieve", "receive").unwrap();
    // upsert: re-learn overwrites
    db.add_spellcheck_learned("recieve", "receiver").unwrap();
    let learned = db.list_spellcheck_learned().unwrap();
    assert_eq!(learned.get("recieve").map(String::as_str), Some("receiver"));
    // unlearn
    db.remove_spellcheck_learned("recieve").unwrap();
    assert!(!db
        .list_spellcheck_learned()
        .unwrap()
        .contains_key("recieve"));
    // removing a non-existent typo is a no-op, not an error
    db.remove_spellcheck_learned("zzzz").unwrap();
}

fn new_folder(db: &Db, name: &str) -> Folder {
    let f = Folder {
        id: uuid::Uuid::new_v4().to_string(),
        name: name.into(),
        parent_id: None,
        created_at: now_iso(),
        enabled: true,
    };
    db.create_folder(&f).unwrap()
}

fn new_phrase(db: &Db, folder_id: &str, name: &str, body: Vec<Segment>) -> Phrase {
    let p = Phrase {
        id: uuid::Uuid::new_v4().to_string(),
        folder_id: folder_id.into(),
        name: name.into(),
        abbreviation: None,
        content_type: ContentType::Plain,
        body,
        triggers: vec![],
        sensitive: false,
        app_scope: None,
        expanded_count: 0,
        last_used_at: None,
        case_mode: Default::default(),
        created_at: now_iso(),
        updated_at: now_iso(),
        deleted_at: None,
        tags: Vec::new(),
    };
    db.create_phrase(&p).unwrap()
}

fn clip(text: &str, i: u32) -> ClipboardEntry {
    // distinct, strictly-increasing timestamps (i as seconds from a base) so
    // "oldest by captured_at" is well-defined for the eviction test.
    let base = chrono::Utc.with_ymd_and_hms(2026, 8, 1, 0, 0, 0).unwrap();
    ClipboardEntry {
        id: uuid::Uuid::new_v4().to_string(),
        text: text.into(),
        captured_at: (base + chrono::Duration::seconds(i as i64)).to_rfc3339(),
    }
}

#[test]
fn phrase_crud_roundtrip() {
    let db = db();
    let f = new_folder(&db, "Inbox");
    let p = new_phrase(&db, &f.id, "Sig", vec![Segment::Text { text: "Hi".into() }]);
    let got = db.get_phrase(&p.id).unwrap().unwrap();
    assert_eq!(got.name, "Sig");
    assert_eq!(db.list_phrases(None, None, false).unwrap().len(), 1);
}

#[test]
fn duplicate_abbreviation_allowed_for_multimatch() {
    // Multiple phrases may share an abbreviation (resolved by a selection menu).
    let db = db();
    let f = new_folder(&db, "Inbox");
    let mut a = new_phrase(&db, &f.id, "A", vec![Segment::Text { text: "a".into() }]);
    a.abbreviation = Some("sig".into());
    a.triggers = vec![TriggerBinding {
        kind: TriggerType::Autotext,
        abbreviation: Some("sig".into()),
        key: None,
        regex: false,
        execute: Default::default(),
    }];
    db.update_phrase(&a).unwrap();
    let mut b = new_phrase(&db, &f.id, "B", vec![Segment::Text { text: "b".into() }]);
    b.abbreviation = Some("sig".into());
    // no Conflict — both coexist (set via update since new_phrase already inserted b)
    db.update_phrase(&b).unwrap();
    let matches = db
        .list_phrases(None, Some("sig"), false)
        .unwrap()
        .iter()
        .filter(|p| p.abbreviation.as_deref() == Some("sig"))
        .count();
    assert_eq!(matches, 2);
}

#[test]
fn soft_delete_excludes_from_resolve_and_list() {
    let db = db();
    let f = new_folder(&db, "Inbox");
    let mut p = new_phrase(&db, &f.id, "A", vec![Segment::Text { text: "x".into() }]);
    p.abbreviation = Some("sig".into());
    p.triggers = vec![TriggerBinding {
        kind: TriggerType::Autotext,
        abbreviation: Some("sig".into()),
        key: None,
        regex: false,
        execute: Default::default(),
    }];
    db.update_phrase(&p).unwrap();
    db.soft_delete_phrase(&p.id).unwrap();
    assert!(db.list_phrases(None, None, false).unwrap().is_empty());
    assert_eq!(db.list_phrases(None, None, true).unwrap().len(), 1);
    let trig = TriggerRequest {
        kind: TriggerType::Autotext,
        abbreviation: Some("sig".into()),
        key: None,
    };
    assert!(db.resolve(&trig).unwrap().is_none());
}

#[test]
fn learned_corrections_are_capped_oldest_first() {
    let db = db();
    for i in 0..(MAX_LEARNED + 3) {
        db.add_spellcheck_learned(&format!("t{i}"), "x").unwrap();
    }
    let learned = db.list_spellcheck_learned().unwrap();
    assert_eq!(learned.len(), MAX_LEARNED);
    assert!(!learned.contains_key("t0") && learned.contains_key(&format!("t{}", MAX_LEARNED + 2)));
}

#[test]
fn reset_database_clears_everything_and_disconnects_sync() {
    let db = db();
    let f = new_folder(&db, "Inbox");
    new_phrase(&db, &f.id, "A", vec![Segment::Text { text: "x".into() }]);
    db.conn()
        .execute_batch(
            "INSERT INTO counters (name, value) VALUES ('n', 3); \
             INSERT INTO spellcheck_learned (typo, correction) VALUES ('teh', 'the');",
        )
        .unwrap();
    let mut s = db.load_settings().unwrap();
    s.sync_dir = "/tmp/somewhere".into();
    db.save_settings(&s).unwrap();

    db.reset_database().unwrap();
    let count = |t: &str| -> i64 {
        db.conn().query_row(&format!("SELECT COUNT(*) FROM {t}"), [], |r| r.get(0)).unwrap()
    };
    for t in ["phrases", "folders", "counters", "spellcheck_learned"] {
        assert_eq!(count(t), 0, "{t} not cleared");
    }
    assert_eq!(db.load_settings().unwrap().sync_dir, "");
}

#[test]
fn migrations_are_rerunnable_and_classify_errors() {
    let db = db();
    db.run_migrations().expect("second run is a no-op");
    let conn = db.conn();
    let dup = conn
        .execute("ALTER TABLE folders ADD COLUMN enabled INTEGER", [])
        .unwrap_err();
    assert!(schema::is_benign_migration_error(&dup));
    let real = conn.execute("ALTER TABLE no_such_table ADD COLUMN x INTEGER", []).unwrap_err();
    assert!(!schema::is_benign_migration_error(&real));
}

#[test]
fn db_survives_a_panic_while_the_lock_is_held() {
    let db = Arc::new(db());
    let d2 = Arc::clone(&db);
    let _ = std::thread::spawn(move || {
        let _g = d2.conn.lock().unwrap();
        panic!("boom while holding the DB lock");
    })
    .join();
    assert!(db.conn.is_poisoned());
    new_folder(&db, "still works");
    assert_eq!(db.list_folders().unwrap().len(), 1);
}

#[test]
fn delete_folder_with_only_deleted_phrases_succeeds() {
    let db = db();
    let f = new_folder(&db, "Old");
    let p = new_phrase(&db, &f.id, "A", vec![Segment::Text { text: "x".into() }]);
    db.soft_delete_phrase(&p.id).unwrap();
    assert!(db.delete_folder(&f.id).unwrap(), "emptied folder must delete");
    assert!(db.get_phrase(&p.id).unwrap().is_none());
}

#[test]
fn delete_folder_refuses_active_phrases_and_subfolders() {
    let db = db();
    let f = new_folder(&db, "Parent");
    new_phrase(&db, &f.id, "A", vec![Segment::Text { text: "x".into() }]);
    assert!(matches!(db.delete_folder(&f.id), Err(DomainError::FolderNotEmpty(_))));

    let g = new_folder(&db, "P2");
    db.create_folder(&Folder {
        id: "child".into(),
        name: "Child".into(),
        parent_id: Some(g.id.clone()),
        created_at: now_iso(),
        enabled: true,
    })
    .unwrap();
    assert!(matches!(db.delete_folder(&g.id), Err(DomainError::FolderNotEmpty(_))));
}

#[test]
fn update_phrase_persists_folder_move_and_returns_written_stamp() {
    let db = db();
    let f1 = new_folder(&db, "Inbox");
    let f2 = new_folder(&db, "Work");
    let mut p = new_phrase(&db, &f1.id, "A", vec![Segment::Text { text: "x".into() }]);
    let before = p.updated_at.clone();
    p.folder_id = f2.id.clone();
    let saved = db.update_phrase(&p).unwrap();
    let stored = db.get_phrase(&p.id).unwrap().unwrap();
    assert_eq!(stored.folder_id, f2.id, "folder move must be persisted");
    assert_eq!(saved.updated_at, stored.updated_at, "returned stamp = stored stamp");
    assert!(saved.updated_at > before);

    p.folder_id = "no-such-folder".into();
    assert!(matches!(db.update_phrase(&p), Err(DomainError::NotFound(_))));
}

#[test]
fn soft_delete_and_folder_merge_bump_updated_at() {
    // Sync is LWW on updated_at alone: tombstones and folder moves that keep the
    // old stamp lose to live copies on other devices and never propagate.
    let db = db();
    let f1 = new_folder(&db, "Inbox");
    let f2 = new_folder(&db, "Work");
    let p = new_phrase(&db, &f1.id, "A", vec![Segment::Text { text: "x".into() }]);
    let before = p.updated_at.clone();

    db.merge_folders(&f1.id, &f2.id).unwrap();
    let moved = db.get_phrase(&p.id).unwrap().unwrap();
    assert_eq!(moved.folder_id, f2.id);
    assert!(moved.updated_at > before, "merge_folders must bump updated_at");

    let after_move = moved.updated_at.clone();
    db.soft_delete_phrase(&p.id).unwrap();
    let tombstone = db.get_phrase(&p.id).unwrap().unwrap();
    assert!(tombstone.deleted_at.is_some());
    assert!(
        tombstone.updated_at > after_move,
        "soft_delete_phrase must bump updated_at"
    );
}

#[test]
fn folder_not_empty_blocks_delete() {
    let db = db();
    let f = new_folder(&db, "Inbox");
    new_phrase(&db, &f.id, "A", vec![Segment::Text { text: "x".into() }]);
    let err = db.delete_folder(&f.id).unwrap_err();
    assert!(matches!(err, DomainError::FolderNotEmpty(_)));
}

#[test]
fn merge_folders_moves_all_phrases_and_deletes_source() {
    let db = db();
    let src = new_folder(&db, "Old");
    let dst = new_folder(&db, "New");
    let live = new_phrase(
        &db,
        &src.id,
        "kept",
        vec![Segment::Text { text: "k".into() }],
    );
    // A soft-deleted phrase must move too — an undelete must not land in a ghost folder.
    let mut gone = new_phrase(
        &db,
        &src.id,
        "gone",
        vec![Segment::Text { text: "g".into() }],
    );
    gone.deleted_at = Some(now_iso());
    db.soft_delete_phrase(&gone.id).unwrap();

    let moved = db.merge_folders(&src.id, &dst.id).unwrap();
    assert_eq!(moved, Some(2));

    // source folder is gone
    assert!(!db.list_folders().unwrap().iter().any(|f| f.id == src.id));
    // live phrase now resolves under the target folder
    let p = db.get_phrase(&live.id).unwrap().unwrap();
    assert_eq!(p.folder_id, dst.id);
    // soft-deleted row moved as well (raw check — it's invisible via get_phrase)
    let fid: String = {
        let conn = db.conn.lock().unwrap();
        conn.query_row(
            "SELECT folder_id FROM phrases WHERE id = ?1",
            params![gone.id],
            |r| r.get(0),
        )
        .unwrap()
    };
    assert_eq!(fid, dst.id);
    // no version snapshots were written for the move (content unchanged)
    assert!(db.list_versions(&live.id).unwrap().is_empty());
    // merging into a now-deleted folder reports the miss
    assert_eq!(db.merge_folders(&src.id, &dst.id).unwrap(), None);
}

#[test]
fn record_usage_increments_and_stamps_and_survives_update() {
    let db = db();
    let f = new_folder(&db, "Inbox");
    let p = new_phrase(&db, &f.id, "Sig", vec![Segment::Text { text: "Hi".into() }]);

    assert_eq!(db.get_phrase(&p.id).unwrap().unwrap().expanded_count, 0);
    db.record_usage(&p.id).unwrap();
    db.record_usage(&p.id).unwrap();
    let got = db.get_phrase(&p.id).unwrap().unwrap();
    assert_eq!(got.expanded_count, 2);
    assert!(got.last_used_at.is_some());

    // Editing the phrase must NOT reset the counter.
    let edited = Phrase {
        name: "Sig v2".into(),
        ..got
    };
    db.update_phrase(&edited).unwrap();
    let after = db.get_phrase(&p.id).unwrap().unwrap();
    assert_eq!(after.expanded_count, 2);
    assert_eq!(after.name, "Sig v2");

    // Soft-deleted phrases are not counted.
    db.soft_delete_phrase(&p.id).unwrap();
    db.record_usage(&p.id).unwrap();
    assert_eq!(db.get_phrase(&p.id).unwrap().unwrap().expanded_count, 2);

    // Summary carries the stats for list views.
    assert_eq!(db.summary(&after).expanded_count, 2);
}

#[test]
fn merge_folders_rejects_self_missing_target() {
    let db = db();
    let f = new_folder(&db, "A");
    assert!(matches!(
        db.merge_folders(&f.id, &f.id).unwrap_err(),
        DomainError::Validation(_)
    ));
    let other = new_folder(&db, "B");
    let ghost_id = format!("{}-nope", other.id);
    assert!(matches!(
        db.merge_folders(&f.id, &ghost_id).unwrap_err(),
        DomainError::NotFound(_)
    ));
}

#[test]
fn clipboard_capacity_evicts_oldest() {
    const CAP: usize = 100; // the default capacity
    let db = db();
    for i in 0..(CAP as u32 + 1) {
        db.add_clipboard(&clip(&format!("item-{i}"), i), CAP)
            .unwrap();
    }
    let listed = db.list_clipboard((CAP as i64) + 1).unwrap();
    assert_eq!(listed.len(), CAP);
    assert!(listed.iter().all(|e| e.text != "item-0"));
    assert!(listed.iter().any(|e| e.text == format!("item-{CAP}")));
}

#[test]
fn clipboard_capacity_is_configurable() {
    let db = db();
    // A custom (smaller) cap evicts the oldest beyond it.
    for i in 0..10u32 {
        db.add_clipboard(&clip(&format!("item-{i}"), i), 5).unwrap();
    }
    let listed = db.list_clipboard(100).unwrap();
    assert_eq!(listed.len(), 5);
    // Most recent 5 kept (item-9 .. item-5); item-0..4 evicted.
    assert_eq!(listed.first().unwrap().text, "item-9");
    assert!(listed
        .iter()
        .all(|e| !e.text.ends_with("-0") && !e.text.ends_with("-4")));
}

#[test]
fn clipboard_capacity_zero_is_unlimited() {
    let db = db();
    for i in 0..150u32 {
        db.add_clipboard(&clip(&format!("item-{i}"), i), 0).unwrap();
    }
    let listed = db.list_clipboard(1000).unwrap();
    assert_eq!(listed.len(), 150);
}

#[test]
fn expand_through_repo_resolve() {
    let db = db();
    let f = new_folder(&db, "Inbox");
    let mut p = new_phrase(
        &db,
        &f.id,
        "Greet",
        vec![
            Segment::Text {
                text: "Hello ".into(),
            },
            Segment::Macro {
                macro_value: Macro::InputForm {
                    field: "n".into(),
                    kind: Default::default(),
                    options: vec![],
                },
            },
        ],
    );
    p.abbreviation = Some("hi".into());
    p.triggers = vec![TriggerBinding {
        kind: TriggerType::Autotext,
        abbreviation: Some("hi".into()),
        key: None,
        regex: false,
        execute: Default::default(),
    }];
    db.update_phrase(&p).unwrap();
    let trig = TriggerRequest {
        kind: TriggerType::Autotext,
        abbreviation: Some("hi".into()),
        key: None,
    };
    let phrase = db.resolve(&trig).unwrap().unwrap();
    let mut inputs = HashMap::new();
    inputs.insert("n".into(), "Sam".into());
    assert_eq!(
        tauri::async_runtime::block_on(db.expand(&phrase, &inputs))
            .unwrap()
            .0,
        "Hello Sam"
    );
}

#[test]
fn nested_phrase_expands_recursively() {
    let db = db();
    let f = new_folder(&db, "Inbox");
    let inner = new_phrase(
        &db,
        &f.id,
        "Inner",
        vec![Segment::Text {
            text: "World".into(),
        }],
    );
    let outer = new_phrase(
        &db,
        &f.id,
        "Outer",
        vec![
            Segment::Text {
                text: "Hello ".into(),
            },
            Segment::Macro {
                macro_value: Macro::Nested {
                    phrase_id: inner.id.clone(),
                },
            },
        ],
    );
    assert_eq!(
        tauri::async_runtime::block_on(db.expand(&outer, &HashMap::new()))
            .unwrap()
            .0,
        "Hello World"
    );
}

#[test]
fn find_duplicates_groups_identical_content() {
    let db = db();
    let f = new_folder(&db, "Inbox");
    new_phrase(
        &db,
        &f.id,
        "A",
        vec![Segment::Text {
            text: "same text".into(),
        }],
    );
    new_phrase(
        &db,
        &f.id,
        "B",
        vec![Segment::Text {
            text: "same text".into(),
        }],
    );
    new_phrase(
        &db,
        &f.id,
        "C",
        vec![Segment::Text {
            text: "unique".into(),
        }],
    );
    let groups = db.find_duplicates().unwrap();
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].len(), 2);
}

#[test]
fn version_history_records_and_restores() {
    let db = db();
    let f = new_folder(&db, "Inbox");
    let mut p = new_phrase(&db, &f.id, "P", vec![Segment::Text { text: "v1".into() }]);
    // edit -> snapshots "v1", applies "v2"
    p.body = vec![Segment::Text { text: "v2".into() }];
    db.update_phrase(&p).unwrap();

    let versions = db.list_versions(&p.id).unwrap();
    assert_eq!(versions.len(), 1);
    // restoring the snapshot brings back "v1"
    let restored = db.restore_version(&p.id, &versions[0].id).unwrap();
    match &restored.body[0] {
        Segment::Text { text } => assert_eq!(text, "v1"),
        _ => panic!("expected text segment"),
    }
}

#[test]
fn reserved_content_type_rejected() {
    let db = db();
    let f = new_folder(&db, "Inbox");
    let mut p = new_phrase(&db, &f.id, "A", vec![Segment::Text { text: "x".into() }]);
    p.content_type = ContentType::Html;
    let err = db.create_phrase(&p).unwrap_err();
    assert!(matches!(err, DomainError::ReservedContentType(_)));
}

// ----- encryption-at-rest -------------------------------------------------- //

const TEST_DEK: [u8; 32] = [0x42; 32];

fn db_with_crypto() -> Db {
    let db = Db::open_in_memory().unwrap();
    db.set_crypto(Arc::new(Crypto::for_testing(Some(TEST_DEK))));
    db
}

fn sensitive_phrase(db: &Db, folder_id: &str, name: &str, body: &str) -> Phrase {
    let p = Phrase {
        id: uuid::Uuid::new_v4().to_string(),
        folder_id: folder_id.into(),
        name: name.into(),
        abbreviation: None,
        content_type: ContentType::Plain,
        body: vec![Segment::Text { text: body.into() }],
        triggers: vec![],
        sensitive: true,
        app_scope: None,
        expanded_count: 0,
        last_used_at: None,
        case_mode: Default::default(),
        created_at: now_iso(),
        updated_at: now_iso(),
        deleted_at: None,
        tags: Vec::new(),
    };
    db.create_phrase(&p).unwrap()
}

fn raw_col(db: &Db, table: &str, col: &str, id: &str) -> String {
    let conn = db.conn.lock().unwrap();
    let sql = format!("SELECT {col} FROM {table} WHERE id = ?1");
    conn.query_row(&sql, params![id], |r| r.get::<_, String>(0))
        .unwrap()
}

#[test]
fn sensitive_body_is_encrypted_at_rest() {
    let db = db_with_crypto();
    let f = new_folder(&db, "Inbox");
    let p = sensitive_phrase(&db, &f.id, "api", "sk-secret-123");
    // On disk: enveloped, not the plaintext.
    let raw = raw_col(&db, "phrases", "body_json", &p.id);
    assert!(
        raw.starts_with(ENVELOPE_PREFIX),
        "raw body should be enveloped"
    );
    assert!(!raw.contains("sk-secret-123"));
    // Through the API: transparently decrypted.
    let fetched = db.get_phrase(&p.id).unwrap().unwrap();
    assert_eq!(
        fetched.body,
        vec![Segment::Text {
            text: "sk-secret-123".into()
        }]
    );
}

#[test]
fn nonsensitive_body_stays_plaintext() {
    let db = db_with_crypto();
    let f = new_folder(&db, "Inbox");
    let p = new_phrase(
        &db,
        &f.id,
        "hi",
        vec![Segment::Text {
            text: "hello".into(),
        }],
    );
    let raw = raw_col(&db, "phrases", "body_json", &p.id);
    assert!(
        !raw.starts_with(ENVELOPE_PREFIX),
        "non-sensitive body stays plaintext"
    );
    assert!(raw.contains("hello"));
}

#[test]
fn no_crypto_layer_means_plaintext() {
    // The default in-memory db (no set_crypto) is pure plaintext.
    let db = db();
    let f = new_folder(&db, "Inbox");
    let p = sensitive_phrase(&db, &f.id, "api", "sk-xyz");
    let raw = raw_col(&db, "phrases", "body_json", &p.id);
    assert!(
        !raw.starts_with(ENVELOPE_PREFIX),
        "no crypto → plaintext even if sensitive"
    );
    assert!(raw.contains("sk-xyz"));
}

#[test]
fn version_snapshot_carries_envelope_verbatim() {
    let db = db_with_crypto();
    let f = new_folder(&db, "Inbox");
    let mut p = sensitive_phrase(&db, &f.id, "api", "v1-secret");
    // Updating snapshots the current body into phrase_versions (raw envelope copy).
    p.body = vec![Segment::Text {
        text: "v2-secret".into(),
    }];
    db.update_phrase(&p).unwrap();

    let versions = db.list_versions(&p.id).unwrap();
    assert_eq!(versions.len(), 1);
    // list_versions decrypts for display.
    assert_eq!(
        versions[0].body,
        vec![Segment::Text {
            text: "v1-secret".into()
        }]
    );

    // The stored snapshot column is enveloped (rode through the raw copy untouched).
    let conn = db.conn.lock().unwrap();
    let stored: String = conn
        .query_row(
            "SELECT body_json FROM phrase_versions WHERE phrase_id=?1",
            params![p.id],
            |r| r.get(0),
        )
        .unwrap();
    drop(conn);
    assert!(stored.starts_with(ENVELOPE_PREFIX));
}

#[test]
fn clipboard_text_is_encrypted_at_rest() {
    let db = db_with_crypto();
    let entry = clip("confidential", 1);
    db.add_clipboard(&entry, 100).unwrap();
    let raw = raw_col(&db, "clipboard_entries", "text", &entry.id);
    assert!(raw.starts_with(ENVELOPE_PREFIX));
    assert!(!raw.contains("confidential"));
    // list_clipboard decrypts transparently.
    let listed = db.list_clipboard(100).unwrap();
    assert_eq!(listed[0].text, "confidential");
}

#[test]
fn ai_generation_settings_roundtrip() {
    let db = db();
    let mut s = db.load_settings().unwrap();
    s.ai_temperature = 0.4;
    s.ai_max_tokens = 1024;
    db.save_settings(&s).unwrap();
    let loaded = db.load_settings().unwrap();
    assert!((loaded.ai_temperature - 0.4).abs() < 1e-9);
    assert_eq!(loaded.ai_max_tokens, 1024);
    // Back to the defaults (1.0 / unset) persists too.
    s.ai_temperature = 1.0;
    s.ai_max_tokens = 0;
    db.save_settings(&s).unwrap();
    let loaded = db.load_settings().unwrap();
    assert!((loaded.ai_temperature - 1.0).abs() < 1e-9);
    assert_eq!(loaded.ai_max_tokens, 0);
}

#[test]
fn ai_api_key_encrypted_when_nonempty() {
    let db = db_with_crypto();
    let mut s = db.load_settings().unwrap();
    s.ai_api_key = "sk-key-999".into();
    db.save_settings(&s).unwrap();
    let conn = db.conn.lock().unwrap();
    let raw: String = conn
        .query_row("SELECT ai_api_key FROM settings WHERE id=1", [], |r| {
            r.get(0)
        })
        .unwrap();
    drop(conn);
    assert!(
        raw.starts_with(ENVELOPE_PREFIX),
        "non-empty key is enveloped"
    );
    // Empty key is NOT enveloped.
    s.ai_api_key = String::new();
    db.save_settings(&s).unwrap();
    let conn = db.conn.lock().unwrap();
    let raw2: String = conn
        .query_row("SELECT ai_api_key FROM settings WHERE id=1", [], |r| {
            r.get(0)
        })
        .unwrap();
    drop(conn);
    assert!(raw2.is_empty(), "empty key stays empty");
    // Loads back as the plaintext key.
    s.ai_api_key = "sk-key-999".into();
    db.save_settings(&s).unwrap();
    assert_eq!(db.load_settings().unwrap().ai_api_key, "sk-key-999");
}

#[test]
fn migrate_encrypt_at_rest_is_idempotent() {
    // Start plaintext (no crypto), create a sensitive phrase + clipboard + ai key.
    let db = db();
    let _ = db.load_settings().unwrap();
    let f = new_folder(&db, "Inbox");
    let p = sensitive_phrase(&db, &f.id, "api", "sk-plain");
    let entry = clip("pw", 1);
    db.add_clipboard(&entry, 100).unwrap();
    let mut s = db.load_settings().unwrap();
    s.ai_api_key = "sk-ai".into();
    db.save_settings(&s).unwrap();

    // Attach crypto and migrate.
    db.set_crypto(Arc::new(Crypto::for_testing(Some(TEST_DEK))));
    db.migrate_encrypt_at_rest().unwrap();
    assert!(raw_col(&db, "phrases", "body_json", &p.id).starts_with(ENVELOPE_PREFIX));
    assert!(raw_col(&db, "clipboard_entries", "text", &entry.id).starts_with(ENVELOPE_PREFIX));
    // Second run is a no-op (no double-prefix, no error).
    db.migrate_encrypt_at_rest().unwrap();
    let body = raw_col(&db, "phrases", "body_json", &p.id);
    assert_eq!(
        body.matches(ENVELOPE_PREFIX).count(),
        1,
        "no double encryption"
    );
    // And the data still decrypts.
    assert_eq!(
        db.get_phrase(&p.id).unwrap().unwrap().body,
        vec![Segment::Text {
            text: "sk-plain".into()
        }]
    );
}

#[test]
fn decrypt_at_rest_round_trips_to_plaintext() {
    let db = db_with_crypto();
    let f = new_folder(&db, "Inbox");
    let p = sensitive_phrase(&db, &f.id, "api", "sk-rt");
    db.decrypt_at_rest().unwrap();
    let body = raw_col(&db, "phrases", "body_json", &p.id);
    assert!(
        !body.starts_with(ENVELOPE_PREFIX),
        "decrypted back to plaintext"
    );
    assert!(body.contains("sk-rt"));
    // Reads still work (plaintext passthrough with crypto attached).
    assert_eq!(
        db.get_phrase(&p.id).unwrap().unwrap().body,
        vec![Segment::Text {
            text: "sk-rt".into()
        }]
    );
}

#[test]
fn locked_phrase_cannot_be_overwritten_by_an_edit() {
    // No key attached, row holds an envelope → editing must refuse rather than
    // replace the only ciphertext copy with the placeholder.
    let db = db();
    let f = new_folder(&db, "Inbox");
    let p = new_phrase(&db, &f.id, "A", vec![Segment::Text { text: "x".into() }]);
    db.conn
        .lock()
        .unwrap()
        .execute(
            "UPDATE phrases SET body_json = 'enc1:AAAA' WHERE id = ?1",
            params![p.id],
        )
        .unwrap();
    let mut edited = db.get_phrase(&p.id).unwrap().unwrap();
    edited.name = "renamed".into();
    assert!(matches!(db.update_phrase(&edited), Err(DomainError::Validation(_))));
    assert_eq!(raw_col(&db, "phrases", "body_json", &p.id), "enc1:AAAA");
}

#[test]
fn locked_phrase_degrades_to_placeholder() {
    // Encrypt a body under key A, then try to read it with a different key (keychain loss /
    // new machine). It must degrade to a placeholder, never panic or leak ciphertext.
    let db = Db::open_in_memory().unwrap();
    db.set_crypto(Arc::new(Crypto::for_testing(Some(TEST_DEK))));
    let f = new_folder(&db, "Inbox");
    let p = sensitive_phrase(&db, &f.id, "api", "sk-real");
    let envelope = raw_col(&db, "phrases", "body_json", &p.id);
    assert!(envelope.starts_with(ENVELOPE_PREFIX));

    let wrong_key = Crypto::for_testing(Some([0x99; 32]));
    let decoded = decode_body_json(&envelope, Some(&wrong_key));
    assert!(
        decoded.contains(LOCKED_PLACEHOLDER),
        "wrong key → placeholder body"
    );
    assert!(!decoded.contains("sk-real"));

    // The correct key still decrypts it.
    let decoded_ok = decode_body_json(&envelope, Some(&Crypto::for_testing(Some(TEST_DEK))));
    assert!(decoded_ok.contains("sk-real"));
}
// -- AI actions (1.6) ------------------------------------------------------- //
#[test]
fn builtin_ai_actions_are_seeded_and_editable() {
    let db = db();
    let actions = db.list_ai_actions().unwrap();
    assert_eq!(
        actions.len(),
        crate::domain::models::BUILTIN_AI_ACTIONS.len()
    );
    assert!(actions.iter().all(|a| a.builtin));

    // Edit a builtin: name/template change, builtin flag preserved.
    let mut translated = actions
        .iter()
        .find(|a| a.id == "ai-translate")
        .unwrap()
        .clone();
    translated.name = "Translate (DE)".into();
    translated.prompt_template = "Translate to German:\n{clipboard}".into();
    let saved = db.save_ai_action(&translated).unwrap();
    assert!(saved.builtin);
    assert_eq!(
        db.get_ai_action("ai-translate").unwrap().unwrap().name,
        "Translate (DE)"
    );

    // Builtins cannot be deleted.
    assert!(db.delete_ai_action("ai-translate").is_err());
    assert!(db.get_ai_action("ai-translate").unwrap().is_some());
}

#[test]
fn merged_builtin_ai_actions_are_retired_unless_edited() {
    let db = db();
    // Fresh installs never seed the retired (merged-into-a-sibling) ids at all.
    for (retired, ..) in crate::domain::models::MERGED_AI_ACTIONS {
        assert!(db.get_ai_action(retired).unwrap().is_none(), "{retired}");
    }

    // Simulate a pre-merge database: both retired builtins present — one untouched,
    // one renamed/rewritten by the user.
    {
        let conn = db.conn.lock().unwrap();
        for (id, name, template) in [
            (
                "ai-clarity",
                "Rewrite for clarity",
                "Rewrite for maximum clarity and precision:\n{clipboard}",
            ),
            (
                "ai-simplify",
                "My simplifier",
                "Simplify this my way:\n{clipboard}",
            ),
        ] {
            conn.execute(
                "INSERT INTO ai_actions (id, name, prompt_template, sort_order, builtin) \
             VALUES (?1, ?2, ?3, 90, 1)",
                params![id, name, template],
            )
            .unwrap();
        }
    }
    // Re-running migrations (what the next launch does) retires the untouched row
    // and leaves the user-edited one alone.
    db.run_migrations().unwrap();
    assert!(db.get_ai_action("ai-clarity").unwrap().is_none());
    let kept = db.get_ai_action("ai-simplify").unwrap().unwrap();
    assert_eq!(kept.name, "My simplifier");
}

#[test]
fn retemplated_builtin_ai_actions_upgrade_in_place() {
    let db = db();
    // A pre-upgrade DB still carries the old French-only Translate template.
    {
        let conn = db.conn.lock().unwrap();
        conn.execute("DELETE FROM ai_actions WHERE id = 'ai-translate'", [])
            .unwrap();
        conn.execute(
            "INSERT INTO ai_actions (id, name, prompt_template, sort_order, builtin) \
         VALUES ('ai-translate', 'Translate', 'Translate to French:\n{clipboard}', 0, 1)",
            [],
        )
        .unwrap();
    }
    db.run_migrations().unwrap();
    // Untouched template → upgraded through the whole chain to the CURRENT
    // builtin text ({language} prompt, v2 wording).
    let upgraded = db.get_ai_action("ai-translate").unwrap().unwrap();
    let builtin_v2 = crate::domain::models::BUILTIN_AI_ACTIONS
        .iter()
        .find(|(id, _, _)| *id == "ai-translate")
        .map(|(_, _, t)| *t)
        .unwrap();
    assert_eq!(upgraded.prompt_template, builtin_v2);

    // A user-edited template is left exactly as-is.
    db.save_ai_action(&AiAction {
        prompt_template: "Translate to German:\n{clipboard}".into(),
        ..upgraded
    })
    .unwrap();
    db.run_migrations().unwrap();
    assert_eq!(
        db.get_ai_action("ai-translate")
            .unwrap()
            .unwrap()
            .prompt_template,
        "Translate to German:\n{clipboard}"
    );
}

#[test]
fn revamp_converges_untouched_builtins_and_retires_dropped_ones() {
    let db = db();
    // Simulate a pre-revamp database: stock rows (old text), a user-edited
    // row, and a builtin the revamp retires.
    {
        let conn = db.conn.lock().unwrap();
        for (id, name, template, order) in [
            (
                "ai-formal",
                "Make formal",
                "Rewrite in a formal, professional tone. Keep the meaning and roughly the same length:\n{clipboard}",
                1,
            ),
            (
                "ai-translate",
                "My translator",
                "Translate to German:\n{clipboard}",
                0,
            ),
            (
                "ai-paraphrase",
                "Paraphrase",
                "Paraphrase this text in a {mode} style — same meaning, fresh wording, similar length:\n{clipboard}",
                19,
            ),
        ] {
            conn.execute(
                "INSERT OR REPLACE INTO ai_actions (id, name, prompt_template, sort_order, builtin) \
                 VALUES (?1, ?2, ?3, ?4, 1)",
                params![id, name, template, order],
            )
            .unwrap();
        }
    }
    db.run_migrations().unwrap();

    // Untouched stock row → retitled, re-prompted, re-sorted onto the menu.
    let formal = db.get_ai_action("ai-formal").unwrap().unwrap();
    let builtin = crate::domain::models::BUILTIN_AI_ACTIONS
        .iter()
        .find(|(id, _, _)| *id == "ai-formal")
        .unwrap();
    assert_eq!(formal.name, builtin.1);
    assert_eq!(formal.prompt_template, builtin.2);
    assert_eq!(formal.sort_order, 2); // Grammar check, Rewrite for clarity, then this.

    // User-edited template keeps its text (name too) and its slot.
    let mine = db.get_ai_action("ai-translate").unwrap().unwrap();
    assert_eq!(mine.name, "My translator");
    assert_eq!(mine.prompt_template, "Translate to German:\n{clipboard}");
    assert_eq!(mine.sort_order, 0);

    // Retired builtin, untouched → deleted by the revamp.
    assert!(db.get_ai_action("ai-paraphrase").unwrap().is_none());

    // New revamp builtins (no pre-revamp row) are seeded in menu order.
    let humanize = db.get_ai_action("ai-humanize").unwrap().unwrap();
    assert_eq!(humanize.sort_order, 4);
}

#[test]
fn custom_ai_actions_crud_roundtrip() {
    let db = db();
    assert!(db.list_ai_actions().unwrap().iter().all(|a| a.builtin));
    let action = AiAction {
        id: "custom-1".into(),
        name: "Proofread".into(),
        prompt_template: "Proofread:\n{selection}".into(),
        sort_order: 50,
        builtin: false,
    };
    db.save_ai_action(&action).unwrap();
    let listed = db.list_ai_actions().unwrap();
    assert_eq!(
        listed.len(),
        crate::domain::models::BUILTIN_AI_ACTIONS.len() + 1
    );
    assert!(listed.iter().any(|a| a.id == "custom-1" && !a.builtin));

    db.delete_ai_action("custom-1").unwrap();
    assert!(db.get_ai_action("custom-1").unwrap().is_none());
    assert!(db.delete_ai_action("custom-1").is_err());
    // Missing/blank id and name rejected.
    assert!(db
        .save_ai_action(&AiAction {
            id: "".into(),
            ..action.clone()
        })
        .is_err());
    assert!(db
        .save_ai_action(&AiAction {
            name: "  ".into(),
            ..action
        })
        .is_err());
}

#[test]
fn ai_action_macro_resolves_template_and_substitutes_clipboard() {
    // Loopback server captures the prompt so we assert the full resolution chain:
    // action row → template → {clipboard}/{selection} substitution → AI call.
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut buf = [0u8; 8192];
        let n = stream.read(&mut buf).unwrap_or(0);
        let req = String::from_utf8_lossy(&buf[..n]).to_string();
        let body = r#"{"choices":[{"message":{"content":"ok"}}]}"#;
        let resp = format!(
        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );
        let _ = stream.write_all(resp.as_bytes());
        req
    });

    let db = db();
    let mut s = Settings::defaults();
    s.ai_enabled = true;
    s.ai_api_key = "k".into();
    s.ai_base_url = format!("http://{addr}");
    db.save_settings(&s).unwrap();

    db.save_ai_action(&AiAction {
        id: "cap".into(),
        name: "Cap".into(),
        prompt_template: "Rewrite this: {clipboard} / {selection}".into(),
        sort_order: 99,
        builtin: false,
    })
    .unwrap();

    let f = new_folder(&db, "F");
    let phrase = new_phrase(
        &db,
        &f.id,
        "AI",
        vec![Segment::Macro {
            macro_value: Macro::AiAction {
                action_id: "cap".into(),
            },
        }],
    );
    let (expanded, _) = tauri::async_runtime::block_on(db.expand_with_clip(
        &phrase,
        &HashMap::new(),
        Some("CLIP"),
    ))
    .unwrap();
    assert_eq!(expanded, "ok");

    let req = handle.join().unwrap();
    assert!(
        req.contains("Rewrite this: CLIP / CLIP"),
        "prompt not substituted: {req}"
    );
}

#[test]
fn ai_action_macro_with_missing_action_is_not_found() {
    let db = db();
    let f = new_folder(&db, "F");
    let phrase = new_phrase(
        &db,
        &f.id,
        "AI",
        vec![Segment::Macro {
            macro_value: Macro::AiAction {
                action_id: "gone".into(),
            },
        }],
    );
    let err = tauri::async_runtime::block_on(db.expand(&phrase, &HashMap::new())).unwrap_err();
    assert_eq!(err.code(), "not_found");
}

#[test]
fn delay_macro_produces_ordered_chunks_and_flattens() {
    let db = db();
    let f = new_folder(&db, "F");
    let phrase = new_phrase(
        &db,
        &f.id,
        "Delayed",
        vec![
            Segment::Text {
                text: "before".into(),
            },
            Segment::Macro {
                macro_value: Macro::Delay { ms: 250 },
            },
            Segment::Text {
                text: "after".into(),
            },
            // Out-of-range values clamp at expand (no panic, no huge stall).
            Segment::Macro {
                macro_value: Macro::Delay { ms: 99_999 },
            },
        ],
    );
    let chunks = tauri::async_runtime::block_on(db.expand_chunks_with_clip(
        &phrase,
        &HashMap::new(),
        Some("CLIP"),
    ))
    .unwrap();
    assert_eq!(
        chunks,
        vec![
            OutChunk::Text("before".into()),
            OutChunk::Delay(250),
            OutChunk::Text("after".into()),
            OutChunk::Delay(5000), // clamped
        ]
    );
    // Flat view: text joins, delays drop.
    let (text, images) = OutChunk::flatten(&chunks);
    assert_eq!(text, "beforeafter");
    assert!(images.is_empty());
}

#[test]
fn tags_roundtrip_normalized_and_searchable() {
    let db = db();
    let f = new_folder(&db, "F");
    let mut p = new_phrase(
        &db,
        &f.id,
        "Tagged",
        vec![Segment::Text {
            text: "hello".into(),
        }],
    );
    p.tags = vec![
        "  Sales ".into(),
        "#sales".into(),
        "Invoicing".into(),
        "".into(),
    ];
    db.update_phrase(&p).unwrap();
    let loaded = db.get_active_phrase(&p.id).unwrap();
    // Trimmed + lowercased + `#` stripped + deduped; blanks dropped; order kept.
    assert_eq!(
        loaded.tags,
        vec!["sales".to_string(), "invoicing".to_string()]
    );
    // Summary carries tags for the UI.
    assert_eq!(db.summary(&loaded).tags, loaded.tags);
    // Update replaces the set.
    let mut updated = loaded.clone();
    updated.tags = vec!["Legal".into()];
    db.update_phrase(&updated).unwrap();
    assert_eq!(
        db.get_active_phrase(&p.id).unwrap().tags,
        vec!["legal".to_string()]
    );
}

#[test]
fn phrase_versions_are_capped_per_phrase() {
    let db = db();
    let f = new_folder(&db, "F");
    let mut p = new_phrase(&db, &f.id, "V", vec![Segment::Text { text: "v0".into() }]);
    // 60 edits → 60 snapshots, capped at MAX_PHRASE_VERSIONS, newest kept.
    for i in 0..60 {
        p.body = vec![Segment::Text {
            text: format!("v{i}"),
        }];
        db.update_phrase(&p).unwrap();
    }
    let versions = db.list_versions(&p.id).unwrap();
    assert_eq!(versions.len() as i64, 50);
    // Newest kept. snapshot_current runs BEFORE each update, so 60 edits snapshot
    // bodies v0..v58 (the pre-edit body) — newest is v58, not v59.
    assert!(
        versions[0].preview.contains("v58"),
        "newest first, got {:?}",
        versions[0].preview
    );
}

#[test]
fn cursor_macro_marks_the_caret_position_in_chunks() {
    let db = db();
    let f = new_folder(&db, "F");
    let phrase = new_phrase(
        &db,
        &f.id,
        "Template",
        vec![
            Segment::Text {
                text: "Hello ".into(),
            },
            Segment::Macro {
                macro_value: Macro::Cursor,
            },
            Segment::Text {
                text: "world".into(),
            },
        ],
    );
    let chunks = tauri::async_runtime::block_on(db.expand_chunks_with_clip(
        &phrase,
        &HashMap::new(),
        None,
    ))
    .unwrap();
    assert_eq!(
        chunks,
        vec![
            OutChunk::Text("Hello ".into()),
            OutChunk::Cursor,
            OutChunk::Text("world".into()),
        ]
    );
    // Flat view: full text, cursor invisible (preview/tests).
    let (text, _) = OutChunk::flatten(&chunks);
    assert_eq!(text, "Hello world");
}
