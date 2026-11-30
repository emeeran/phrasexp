//! SQLite repository via rusqlite.
//! Same schema (migrations/0001_init.sql), same invariants.

use std::sync::{Arc, Mutex, OnceLock};

use rusqlite::{params, Connection, OptionalExtension};

use std::collections::HashMap;

use super::crypto::{Crypto, ENVELOPE_PREFIX};
use crate::domain::error::{DomainError, DomainResult};
use crate::domain::models::{
    AiAction, CaseMode, ClipboardEntry, ContentType, Folder, Macro, OutChunk, Phrase,
    PhraseSummary, PhraseVersion, Segment, Settings, TriggerBinding, TriggerRequest, TriggerType,
};
use crate::domain::{evaluate_macro, now_iso, preview_text};

mod folders;
mod phrases;
mod sync_rows;
mod clipboard;
mod expansion;
mod versions;
mod settings;
mod ai_actions;
mod schema;


fn db_err(e: rusqlite::Error) -> DomainError {
    DomainError::Validation(format!("database error: {e}"))
}

/// One-row existence probe: true if the query returns a row.
fn row_exists(conn: &Connection, sql: &str, id: &str) -> DomainResult<bool> {
    Ok(conn
        .query_row(sql, params![id], |_| Ok(true))
        .optional()
        .map_err(db_err)?
        .unwrap_or(false))
}

/// Best-effort read of the current clipboard text (for the Clipboard macro).
fn read_clipboard_text() -> Option<String> {
    arboard::Clipboard::new()
        .ok()
        .and_then(|mut c| c.get_text().ok())
        .filter(|s| !s.is_empty())
}

/// The first literal-text segment of a phrase (used for duplicate grouping).
fn first_text(p: &Phrase) -> Option<String> {
    for seg in &p.body {
        if let Segment::Text { text } = seg {
            return Some(text.clone());
        }
    }
    None
}

/// Canonical tag form: trimmed, lowercased, deduplicated, `#` stripped. Tags match
/// case-insensitively in search, so storage is canonical.
fn normalize_tags(tags: &[String]) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for t in tags {
        let t = t.trim().trim_start_matches('#').to_lowercase();
        if !t.is_empty() && seen.insert(t.clone()) {
            out.push(t);
        }
    }
    out
}

fn content_type_str(c: ContentType) -> &'static str {
    match c {
        ContentType::Plain => "plain",
        ContentType::Markdown => "markdown",
        ContentType::Richtext => "richtext",
        ContentType::Html => "html",
        ContentType::Word => "word",
    }
}

fn case_mode_str(m: CaseMode) -> &'static str {
    match m {
        CaseMode::Adapt => "adapt",
        CaseMode::Always => "always",
        CaseMode::Never => "never",
    }
}

fn parse_case_mode(s: &str) -> CaseMode {
    match s {
        "always" => CaseMode::Always,
        "never" => CaseMode::Never,
        _ => CaseMode::Adapt,
    }
}

fn parse_content_type(s: &str) -> ContentType {
    match s {
        "markdown" => ContentType::Markdown,
        "richtext" => ContentType::Richtext,
        "html" => ContentType::Html,
        "word" => ContentType::Word,
        _ => ContentType::Plain,
    }
}

// --------------------------------------------------------------------------- //
// At-rest encryption helpers. Envelope is `enc1:<b64(nonce‖ct‖tag)>`
// stored inline in existing TEXT columns. `crypto == None` (tests, or a machine with no
// keychain) means the layer is inert: writes are plaintext, enveloped reads degrade.
// --------------------------------------------------------------------------- //

/// Body shown for an encrypted row whose key isn't available (keychain absent/wrong machine).
const LOCKED_PLACEHOLDER: &str = "[encrypted — keychain unavailable]";

/// Encrypt `plain` when crypto is available, else pass it through unchanged.
fn maybe_encrypt(crypto: Option<&Crypto>, plain: &str) -> String {
    crypto
        .and_then(|c| c.encrypt_str(plain))
        .unwrap_or_else(|| plain.to_string())
}

/// Decrypt an enveloped value. `Some(plaintext)` for plaintext passthrough or successful
/// decrypt; `None` when enveloped but undecryptable (locked) — callers should skip such rows.
fn maybe_decrypt(crypto: Option<&Crypto>, raw: &str) -> Option<String> {
    if raw.starts_with(ENVELOPE_PREFIX) {
        crypto.and_then(|c| c.decrypt_str(raw))
    } else {
        Some(raw.to_string())
    }
}

/// Decode a stored `body_json`. Plaintext passes through; a successfully-decrypted envelope
/// returns its JSON; an undecryptable envelope returns a single placeholder segment so the
/// reader never fails on an encrypted row (the phrase surfaces as locked, not corrupt).
fn decode_body_json(raw: &str, crypto: Option<&Crypto>) -> String {
    if let Some(plain) = maybe_decrypt(crypto, raw) {
        plain
    } else {
        serde_json::to_string(&[Segment::Text {
            text: LOCKED_PLACEHOLDER.to_string(),
        }])
        .unwrap_or_else(|_| "[{}]".to_string())
    }
}

/// Cap on learned spellcheck corrections; the oldest are evicted first.
pub const MAX_LEARNED: usize = 5000;

/// Record that folder `id` was deleted here, so sync propagates it.
fn record_folder_tombstone(conn: &Connection, id: &str) -> DomainResult<()> {
    conn.execute(
        "INSERT INTO folder_tombstones (id, deleted_at) VALUES (?1, ?2) \
         ON CONFLICT(id) DO UPDATE SET deleted_at = excluded.deleted_at",
        params![id, now_iso()],
    )
    .map_err(db_err)?;
    Ok(())
}


pub struct Db {
    conn: Mutex<Connection>,
    /// Encryption layer (set once at desktop startup). `None` in tests / when the keychain is
    /// unavailable → all helpers above are inert and the layer behaves as plaintext.
    crypto: OnceLock<Arc<Crypto>>,
    /// Cached settings row (None = uncached). `load_settings` decrypts the API key
    /// through the OS keychain — a Secret Service round trip — and it was called per
    /// AI macro per expansion. Cleared by every settings writer.
    settings_cache: Mutex<Option<Arc<Settings>>>,
}

/// Snapshots retained per phrase (version history). Oldest pruned on every edit.
const MAX_PHRASE_VERSIONS: i64 = 50;

impl Db {
    pub fn open(path: &str) -> DomainResult<Self> {
        let conn = Connection::open(path).map_err(db_err)?;
        // WAL + synchronous=NORMAL: writes (record_usage, version snapshots) commit with
        // one fsync instead of a rollback journal's several, and readers stop blocking
        // writers — this db is on the keystroke path.
        conn.execute_batch(
            "PRAGMA foreign_keys = ON;
             PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;",
        )
        .map_err(db_err)?;
        let db = Self {
            conn: Mutex::new(conn),
            crypto: OnceLock::new(),
            settings_cache: Mutex::new(None),
        };
        db.run_migrations()?;
        Ok(db)
    }

    /// Attach the encryption layer. Called once at desktop startup (after open, before any
    /// read). Tests never call it, so they stay pure-plaintext.
    pub fn set_crypto(&self, crypto: Arc<Crypto>) {
        let _ = self.crypto.set(crypto);
    }

    /// True when encryption is active (a DEK is loaded).
    pub fn crypto_available(&self) -> bool {
        self.crypto.get().is_some_and(|c| c.is_available())
    }

    /// True when the keychain entry is corrupt and encryption is locked.
    pub fn crypto_key_corrupt(&self) -> bool {
        self.crypto.get().is_some_and(|c| c.is_key_corrupt())
    }

    /// Lock the connection, tolerating poison. A panic while the lock was held (e.g. in
    /// a listener thread mid-query) used to poison it process-wide, so every later DB
    /// call panicked too. SQLite keeps its own transactional consistency; the guard's
    /// poison flag adds nothing but a permanent outage.
    pub(crate) fn conn(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(crate) fn crypto(&self) -> Option<&Crypto> {
        self.crypto.get().map(|arc| arc.as_ref())
    }

    pub fn open_in_memory() -> DomainResult<Self> {
        let conn = Connection::open_in_memory().map_err(db_err)?;
        let db = Self {
            conn: Mutex::new(conn),
            crypto: OnceLock::new(),
            settings_cache: Mutex::new(None),
        };
        db.run_migrations()?;
        Ok(db)
    }

    pub(crate) fn run_migrations(&self) -> DomainResult<()> {
        let mut conn = self.conn();
        schema::migrate(&mut conn)
    }
}

fn row_to_folder(r: &rusqlite::Row) -> rusqlite::Result<Folder> {
    Ok(Folder {
        id: r.get(0)?,
        name: r.get(1)?,
        parent_id: r.get(2)?,
        created_at: r.get(3)?,
        enabled: r.get::<_, i64>(4)? != 0,
    })
}

fn row_to_phrase(r: &rusqlite::Row, crypto: Option<&Crypto>) -> rusqlite::Result<Phrase> {
    let body_json: String = r.get(5)?;
    let triggers_json: String = r.get(6)?;
    let content_type: String = r.get(4)?;
    let tags_json: String = r.get(15)?;
    let body_json = decode_body_json(&body_json, crypto);
    let body: Vec<Segment> = serde_json::from_str(&body_json).unwrap_or_default();
    let triggers: Vec<TriggerBinding> = serde_json::from_str(&triggers_json).unwrap_or_default();
    let tags: Vec<String> = serde_json::from_str(&tags_json).unwrap_or_default();
    Ok(Phrase {
        id: r.get(0)?,
        folder_id: r.get(1)?,
        name: r.get(2)?,
        abbreviation: r.get(3)?,
        content_type: parse_content_type(&content_type),
        body,
        triggers,
        sensitive: r.get::<_, i64>(7)? != 0,
        app_scope: r.get(8)?,
        expanded_count: r.get::<_, i64>(9)?.max(0) as u32,
        last_used_at: r.get(10)?,
        case_mode: parse_case_mode(&r.get::<_, String>(11)?),
        created_at: r.get(12)?,
        updated_at: r.get(13)?,
        deleted_at: r.get(14)?,
        tags,
    })
}

fn get_phrase_inner(
    conn: &Connection,
    id: &str,
    crypto: Option<&Crypto>,
) -> DomainResult<Option<Phrase>> {
    let row = conn
        .query_row(
            "SELECT id, folder_id, name, abbreviation, content_type, body_json, \
                    triggers_json, sensitive, app_scope, expanded_count, last_used_at, case_mode, created_at, updated_at, deleted_at, tags \
             FROM phrases WHERE id = ?1",
            params![id],
            |r| row_to_phrase(r, crypto),
        )
        .optional()
        .map_err(db_err)?;
    Ok(row)
}

/// Walk up the parent chain; reaching ourselves means a cycle.
/// (Defensive — unreachable via the create-only API.)
fn guard_no_cycle(conn: &Connection, folder_id: &str, parent_id: &str) -> DomainResult<()> {
    let mut cursor = parent_id.to_string();
    let mut seen = std::collections::HashSet::new();
    loop {
        if cursor.as_str() == folder_id || seen.contains(&cursor) {
            return Err(DomainError::Cycle(
                "folder parent_id would create a cycle".into(),
            ));
        }
        seen.insert(cursor.clone());
        let next: Option<String> = conn
            .query_row(
                "SELECT parent_id FROM folders WHERE id = ?1",
                params![cursor],
                |r| r.get::<_, Option<String>>(0),
            )
            .map_err(db_err)?;
        match next {
            Some(p) => cursor = p,
            None => return Ok(()),
        }
    }
}

#[cfg(test)]
mod tests;
