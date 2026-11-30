//! Schema creation and migrations (6.2).
//!
//! The base schema (`migrations/0001_init.sql`) is idempotent. After it, [`STEPS`] are
//! numbered migrations: step `n` runs once, in its own transaction, and records
//! `PRAGMA user_version = n + 1` in that same transaction, so a crash can't leave a
//! half-applied step marked done. **Only append to `STEPS`; never reorder or edit
//! one that has shipped.**
//!
//! Databases from before versioning have `user_version = 0` and every step already
//! applied. Each step re-runs once; "duplicate column" is the expected no-op there,
//! and anything else stops startup with a named error.

use rusqlite::{params, Connection};

use super::db_err;
use crate::domain::{DomainError, DomainResult};

const BASE_SQL: &str = include_str!("../../../migrations/0001_init.sql");

/// Numbered additive migrations, in order. Append only.
pub(super) const STEPS: &[&str] = &[
        "ALTER TABLE settings ADD COLUMN ai_enabled INTEGER NOT NULL DEFAULT 0",
        "ALTER TABLE settings ADD COLUMN ai_base_url TEXT NOT NULL DEFAULT 'https://api.groq.com/openai/v1'",
        "ALTER TABLE settings ADD COLUMN ai_api_key TEXT NOT NULL DEFAULT ''",
        "ALTER TABLE settings ADD COLUMN ai_model TEXT NOT NULL DEFAULT 'llama-3.3-70b-versatile'",
        // Global brand-voice instructions sent as a system message with every AI call.
        "ALTER TABLE settings ADD COLUMN ai_instructions TEXT NOT NULL DEFAULT ''",
        // Sampling temperature + optional token cap for AI calls (0 = provider default).
        "ALTER TABLE settings ADD COLUMN ai_temperature REAL NOT NULL DEFAULT 1.0",
        "ALTER TABLE settings ADD COLUMN ai_max_tokens INTEGER NOT NULL DEFAULT 0",
        // Hotkey for the selection-based AI flow (rewrite selection in place).
        "ALTER TABLE settings ADD COLUMN ai_selection_hotkey TEXT NOT NULL DEFAULT 'Control+Alt+A'",
        // Window-title substrings where autotext expansion is disabled entirely.
        "ALTER TABLE settings ADD COLUMN autotext_exclude_apps TEXT NOT NULL DEFAULT ''",
        "ALTER TABLE settings ADD COLUMN sync_passphrase TEXT NOT NULL DEFAULT ''",
        "ALTER TABLE phrases ADD COLUMN app_scope TEXT",
        "ALTER TABLE settings ADD COLUMN spellcheck_enabled INTEGER NOT NULL DEFAULT 1",
        "ALTER TABLE settings ADD COLUMN case_adapt_enabled INTEGER NOT NULL DEFAULT 1",
        "ALTER TABLE settings ADD COLUMN spellcheck_ignore TEXT NOT NULL DEFAULT ''",
        "ALTER TABLE settings ADD COLUMN spellcheck_mode TEXT NOT NULL DEFAULT 'normal'",
        "ALTER TABLE settings ADD COLUMN spellcheck_hotkey TEXT NOT NULL DEFAULT 'Control+Shift+Space'",
        "ALTER TABLE settings ADD COLUMN clipboard_max_length INTEGER NOT NULL DEFAULT 10000",
        "ALTER TABLE settings ADD COLUMN clipboard_max_entries INTEGER NOT NULL DEFAULT 100",
        "ALTER TABLE settings ADD COLUMN spellcheck_exclude_apps TEXT NOT NULL DEFAULT ''",
        "ALTER TABLE settings ADD COLUMN spellcheck_delivery TEXT NOT NULL DEFAULT 'silent'",
        "ALTER TABLE settings ADD COLUMN start_minimized INTEGER NOT NULL DEFAULT 0",
        // File-based sync: target directory (empty = sync off). All other sync
        // state (manifest, last run) lives in the sync folder itself.
        "ALTER TABLE settings ADD COLUMN sync_dir TEXT NOT NULL DEFAULT ''",
        "ALTER TABLE folders ADD COLUMN enabled INTEGER NOT NULL DEFAULT 1",
        // At-rest encryption toggle. Default ON; inert when no keychain is present.
        "ALTER TABLE settings ADD COLUMN encrypt_at_rest INTEGER NOT NULL DEFAULT 1",
        // Opt-in sentence review (AI grammar pass offered after sentence end).
        // Default OFF — it sends typed text to the AI provider.
        "ALTER TABLE settings ADD COLUMN review_sentence INTEGER NOT NULL DEFAULT 0",
        // Learned spellcheck corrections (typo → correction), learned on accept and
        // unlearned on undo. A table (not a settings CSV) because it's an unbounded map.
        "CREATE TABLE IF NOT EXISTS spellcheck_learned (\
         typo TEXT PRIMARY KEY, correction TEXT NOT NULL)",
        // Usage stats (1.4): expansion counter + last-used stamp. Nullable/defaulted
        // so pre-existing DB files stay valid.
        "ALTER TABLE phrases ADD COLUMN expanded_count INTEGER NOT NULL DEFAULT 0",
        "ALTER TABLE phrases ADD COLUMN last_used_at TEXT",
        "ALTER TABLE phrases ADD COLUMN case_mode TEXT NOT NULL DEFAULT 'adapt'",
        // Free-form tags (JSON array of lowercase strings), searchable via #tag.
        "ALTER TABLE phrases ADD COLUMN tags TEXT NOT NULL DEFAULT '[]'",
        // Persistent named counters for the counter macro.
        "CREATE TABLE IF NOT EXISTS counters (name TEXT PRIMARY KEY, value INTEGER NOT NULL)",
        // Window-title substrings where clipboard history never records (2.18).
        "ALTER TABLE settings ADD COLUMN clipboard_exclude_apps TEXT NOT NULL DEFAULT ''",
        // Folder tombstones for sync: a deleted folder's id + when, so the next
        // sync doesn't resurrect it from another device's snapshot. Purged after
        // FOLDER_TOMBSTONE_TTL_DAYS.
        "CREATE TABLE IF NOT EXISTS folder_tombstones (\
         id TEXT PRIMARY KEY, deleted_at TEXT NOT NULL)",
        // User-editable AI action presets (1.6). Builtin rows seeded below —
        // INSERT OR IGNORE so user edits to builtins survive upgrades.
        "CREATE TABLE IF NOT EXISTS ai_actions (\
         id TEXT PRIMARY KEY, name TEXT NOT NULL, prompt_template TEXT NOT NULL, \
         sort_order INTEGER NOT NULL DEFAULT 0, builtin INTEGER NOT NULL DEFAULT 0)",
];

/// True for the error an additive migration produces on a DB that already has the
/// change: `ALTER TABLE … ADD COLUMN` on an existing column.
pub(super) fn is_benign_migration_error(e: &rusqlite::Error) -> bool {
    e.to_string().contains("duplicate column name")
}

pub(super) fn schema_version(conn: &Connection) -> DomainResult<usize> {
    let v: i64 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(db_err)?;
    Ok(usize::try_from(v).unwrap_or(0))
}

/// Bring the database up to date: base schema, pending numbered steps, then the
/// idempotent AI-action data passes.
pub(super) fn migrate(conn: &mut Connection) -> DomainResult<()> {
    conn.execute_batch(BASE_SQL).map_err(db_err)?;
    let done = schema_version(conn)?;
    for (i, stmt) in STEPS.iter().enumerate().skip(done) {
        let tx = conn.transaction().map_err(db_err)?;
        if let Err(e) = tx.execute(stmt, []) {
            if !is_benign_migration_error(&e) {
                return Err(DomainError::Validation(format!(
                    "database migration {} failed ({e}): {stmt}",
                    i + 1
                )));
            }
        }
        tx.pragma_update(None, "user_version", (i + 1) as i64)
            .map_err(db_err)?;
        tx.commit().map_err(db_err)?;
    }
    seed_ai_actions(conn);
    Ok(())
}

/// Builtin AI actions: seed new ones and converge untouched rows onto the current
/// menu. Idempotent; runs every launch. Matches on the original text verbatim, so a
/// user-edited action is never changed.
fn seed_ai_actions(conn: &Connection) {
    for (i, (id, name, template)) in
        crate::domain::models::BUILTIN_AI_ACTIONS.iter().enumerate()
    {
        let _ = conn.execute(
            "INSERT OR IGNORE INTO ai_actions (id, name, prompt_template, sort_order, builtin) \
             VALUES (?1, ?2, ?3, ?4, 1)",
            params![id, name, template, i as i64],
        );
    }
    // Retire merged builtins: drop a row only while it still matches the
    // retired action's original text — user edits survive the merge.
    for (id, name, template, _target) in crate::domain::models::MERGED_AI_ACTIONS {
        let _ = conn.execute(
            "DELETE FROM ai_actions WHERE id = ?1 AND name = ?2 AND prompt_template = ?3",
            params![id, name, template],
        );
    }
    // Retemplate upgraded builtins in place — again only on the untouched text.
    for (id, old_template, new_template) in crate::domain::models::RETEMPLATED_AI_ACTIONS {
        let _ = conn.execute(
            "UPDATE ai_actions SET prompt_template = ?3 \
             WHERE id = ?1 AND prompt_template = ?2",
            params![id, old_template, new_template],
        );
    }
    // 2026-11 menu revamp: converge untouched rows onto the curated 13-tool
    // menu — retitle, re-prompt, and re-sort (position in BUILTIN_AI_ACTIONS).
    // Matched on template verbatim, like the passes above; a user-edited
    // action keeps its text and its menu slot. Runs after retemplating so an
    // old DB walks old → pre-revamp → current in one launch.
    for (id, name, template, old_templates) in crate::domain::models::REVAMPED_AI_ACTIONS {
        let Some(order) = crate::domain::models::BUILTIN_AI_ACTIONS
            .iter()
            .position(|(bid, _, _)| *bid == id)
        else {
            continue;
        };
        for old in old_templates {
            let _ = conn.execute(
                "UPDATE ai_actions SET name = ?2, prompt_template = ?3, sort_order = ?4 \
                 WHERE id = ?1 AND prompt_template = ?5",
                params![id, name, template, order as i64, old],
            );
        }
    }
    // Retire builtins dropped by the revamp — untouched rows only, so a
    // user-edited action survives as a custom one.
    for (id, name, template) in crate::domain::models::RETIRED_AI_ACTIONS {
        let _ = conn.execute(
            "DELETE FROM ai_actions WHERE id = ?1 AND name = ?2 AND prompt_template = ?3",
            params![id, name, template],
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fresh_db_is_at_the_latest_version_and_reruns_are_noops() {
        let mut conn = Connection::open_in_memory().unwrap();
        migrate(&mut conn).unwrap();
        assert_eq!(schema_version(&conn).unwrap(), STEPS.len());
        migrate(&mut conn).unwrap();
        assert_eq!(schema_version(&conn).unwrap(), STEPS.len());
    }

    #[test]
    fn pre_versioning_db_catches_up_without_errors() {
        // Fully migrated, but from before user_version existed.
        let mut conn = Connection::open_in_memory().unwrap();
        migrate(&mut conn).unwrap();
        conn.pragma_update(None, "user_version", 0i64).unwrap();
        migrate(&mut conn).expect("duplicate-column re-runs are benign");
        assert_eq!(schema_version(&conn).unwrap(), STEPS.len());
    }

    #[test]
    fn a_failing_step_is_not_marked_done() {
        let mut conn = Connection::open_in_memory().unwrap();
        migrate(&mut conn).unwrap();
        conn.pragma_update(None, "user_version", 0i64).unwrap();
        // Make step 1 (ALTER TABLE settings …) fail for a non-benign reason: the base
        // schema's CREATE TABLE IF NOT EXISTS skips a same-named view, and SQLite
        // can't add a column to a view.
        conn.execute_batch("DROP TABLE settings; CREATE VIEW settings AS SELECT 1 AS id;")
            .unwrap();
        let err = migrate(&mut conn).unwrap_err().to_string();
        assert!(err.contains("migration 1 failed"), "{err}");
        assert_eq!(schema_version(&conn).unwrap(), 0);
    }
}
