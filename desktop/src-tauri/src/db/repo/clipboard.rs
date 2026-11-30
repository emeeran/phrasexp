//! Clipboard history storage.

use super::*;

impl Db {
    // ----------------------------------------------------------------------- //
    // Clipboard
    // ----------------------------------------------------------------------- //
    /// Insert a clipboard entry, then evict the oldest rows beyond `capacity`.
    /// `capacity == 0` skips eviction; the capture loop treats 0 as "history off" and
    /// never calls this with it.
    pub fn add_clipboard(&self, entry: &ClipboardEntry, capacity: usize) -> DomainResult<()> {
        let text = maybe_encrypt(self.crypto(), &entry.text);
        let conn = self.conn();
        conn.execute(
            "INSERT INTO clipboard_entries (id, text, captured_at) VALUES (?1, ?2, ?3)",
            params![entry.id, text, entry.captured_at],
        )
        .map_err(db_err)?;
        // Capacity-bounded — evict oldest beyond the cap in one statement (no
        // select-all + per-row delete round trip per capture).
        if capacity == 0 {
            return Ok(());
        }
        conn.execute(
            "DELETE FROM clipboard_entries WHERE id NOT IN \
             (SELECT id FROM clipboard_entries ORDER BY captured_at DESC, rowid DESC LIMIT ?1)",
            params![capacity],
        )
        .map_err(db_err)?;
        Ok(())
    }

    pub fn list_clipboard(&self, limit: i64) -> DomainResult<Vec<ClipboardEntry>> {
        let conn = self.conn();
        let mut stmt = conn
            .prepare(
                "SELECT id, text, captured_at FROM clipboard_entries \
                 ORDER BY captured_at DESC LIMIT ?1",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![limit], |r| {
                Ok(ClipboardEntry {
                    id: r.get(0)?,
                    text: r.get(1)?,
                    captured_at: r.get(2)?,
                })
            })
            .map_err(db_err)?;
        let mut out = Vec::new();
        for row in rows {
            let entry: ClipboardEntry = row.map_err(db_err)?;
            // Decrypt; skip locked rows (no key) rather than surfacing ciphertext.
            if let Some(text) = maybe_decrypt(self.crypto(), &entry.text) {
                out.push(ClipboardEntry { text, ..entry });
            }
        }
        Ok(out)
    }

    pub fn clear_clipboard(&self) -> DomainResult<()> {
        let conn = self.conn();
        conn.execute("DELETE FROM clipboard_entries", [])
            .map_err(db_err)?;
        Ok(())
    }

    /// Reset: delete all user data (phrases, folders, clipboard, versions). Keeps settings.
    /// Wipe all user data in one transaction (a crash mid-reset used to leave a partial
    /// library): phrases, versions, folders, clipboard, learned spellings, counters and
    /// folder tombstones. Settings survive — except the sync folder, which is
    /// disconnected: otherwise the next sync re-imports the whole library from the
    /// snapshot. Reconnecting it later is a deliberate "rejoin".
    pub fn reset_database(&self) -> DomainResult<()> {
        {
            let conn = self.conn();
            let tx = conn.unchecked_transaction().map_err(db_err)?;
            tx.execute_batch(
                "DELETE FROM phrase_versions; \
                 DELETE FROM clipboard_entries; \
                 DELETE FROM phrases; \
                 DELETE FROM folders; \
                 DELETE FROM spellcheck_learned; \
                 DELETE FROM counters; \
                 DELETE FROM folder_tombstones;",
            )
            .map_err(db_err)?;
            tx.commit().map_err(db_err)?;
        }
        let mut settings = self.load_settings()?;
        if !settings.sync_dir.is_empty() {
            settings.sync_dir.clear();
            self.save_settings(&settings)?;
        }
        Ok(())
    }

    /// Idempotent one-time migration: envelope every sensitive phrase body (and the
    /// version snapshots belonging to sensitive phrases), the AI API key, and all clipboard
    /// history — all in one transaction. No-op per row if already enveloped; no-op entirely when
    /// encryption isn't available. Run at startup and whenever the toggle is turned on.
    pub fn migrate_encrypt_at_rest(&self) -> DomainResult<()> {
        let Some(crypto) = self.crypto() else {
            return Ok(());
        };
        if !crypto.is_available() {
            return Ok(());
        }
        let mut conn = self.conn();
        let tx = conn.transaction().map_err(db_err)?;

        // Sensitive phrase bodies + their version snapshots + clipboard history. Each batch:
        // collect the rows, drop the statement, then UPDATE (same connection, no active cursor).
        for (select, update) in [
            (
                "SELECT id, body_json FROM phrases WHERE sensitive=1 AND deleted_at IS NULL \
                 AND body_json NOT LIKE 'enc1:%'",
                "UPDATE phrases SET body_json=?1 WHERE id=?2" as &str,
            ),
            (
                "SELECT pv.id, pv.body_json FROM phrase_versions pv \
                 JOIN phrases p ON pv.phrase_id=p.id \
                 WHERE p.sensitive=1 AND pv.body_json NOT LIKE 'enc1:%'",
                "UPDATE phrase_versions SET body_json=?1 WHERE id=?2",
            ),
            (
                "SELECT id, text FROM clipboard_entries WHERE text<>'' AND text NOT LIKE 'enc1:%'",
                "UPDATE clipboard_entries SET text=?1 WHERE id=?2",
            ),
        ] {
            let mut sel = tx.prepare(select).map_err(db_err)?;
            let rows: Vec<(String, String)> = sel
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
                .map_err(db_err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(db_err)?;
            drop(sel);
            for (id, raw) in rows {
                let enc = maybe_encrypt(Some(crypto), &raw);
                tx.execute(update, params![enc, id]).map_err(db_err)?;
            }
        }
        // AI API key.
        let key_raw: Option<String> = tx
            .query_row("SELECT ai_api_key FROM settings WHERE id=1", [], |r| {
                r.get::<_, String>(0)
            })
            .optional()
            .map_err(db_err)?;
        if let Some(k) = key_raw {
            if !k.is_empty() && !k.starts_with(ENVELOPE_PREFIX) {
                let enc = maybe_encrypt(Some(crypto), &k);
                tx.execute("UPDATE settings SET ai_api_key=?1 WHERE id=1", params![enc])
                    .map_err(db_err)?;
            }
        }

        tx.commit().map_err(db_err)?;
        Ok(())
    }

    /// Inverse of `migrate_encrypt_at_rest`: decrypt every enveloped value back to
    /// plaintext, in one transaction. Used when the user turns the setting off. Rows that can't
    /// be decrypted (no key) are skipped — they stay enveloped (still locked), never corrupted.
    pub fn decrypt_at_rest(&self) -> DomainResult<()> {
        let Some(crypto) = self.crypto() else {
            return Ok(());
        };
        let mut conn = self.conn();
        let tx = conn.transaction().map_err(db_err)?;

        for (table, col) in [
            ("phrases", "body_json"),
            ("phrase_versions", "body_json"),
            ("clipboard_entries", "text"),
        ] {
            let select = format!("SELECT id, {col} FROM {table} WHERE {col} LIKE 'enc1:%'");
            let mut sel = tx.prepare(&select).map_err(db_err)?;
            let rows: Vec<(String, String)> = sel
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
                .map_err(db_err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(db_err)?;
            drop(sel);
            for (id, raw) in rows {
                if let Some(plain) = crypto.decrypt_str(&raw) {
                    let upd = format!("UPDATE {table} SET {col}=?1 WHERE id=?2");
                    tx.execute(&upd, params![plain, id]).map_err(db_err)?;
                }
            }
        }
        let key_raw: Option<String> = tx
            .query_row("SELECT ai_api_key FROM settings WHERE id=1", [], |r| {
                r.get::<_, String>(0)
            })
            .optional()
            .map_err(db_err)?;
        if let Some(k) = key_raw {
            if let Some(plain) = crypto.decrypt_str(&k) {
                tx.execute(
                    "UPDATE settings SET ai_api_key=?1 WHERE id=1",
                    params![plain],
                )
                .map_err(db_err)?;
            }
        }

        tx.commit().map_err(db_err)?;
        Ok(())
    }

    /// Phrase count per folder_id.
    pub fn folder_counts(&self) -> DomainResult<Vec<(String, u32)>> {
        let phrases = self.list_phrases(None, None, false)?;
        let mut counts: std::collections::HashMap<String, u32> = std::collections::HashMap::new();
        for p in &phrases {
            *counts.entry(p.folder_id.clone()).or_default() += 1;
        }
        Ok(counts.into_iter().collect())
    }

    /// Build a masked summary for list views.
    pub fn summary(&self, phrase: &Phrase) -> PhraseSummary {
        let preview = if phrase.sensitive {
            "***".to_string()
        } else {
            preview_text(&phrase.body)
        };
        PhraseSummary {
            id: phrase.id.clone(),
            folder_id: phrase.folder_id.clone(),
            name: phrase.name.clone(),
            abbreviation: phrase.abbreviation.clone(),
            content_type: phrase.content_type,
            sensitive: phrase.sensitive,
            content_preview: preview,
            deleted: phrase.deleted_at.is_some(),
            expanded_count: phrase.expanded_count,
            last_used_at: phrase.last_used_at.clone(),
            tags: phrase.tags.clone(),
        }
    }

    /// Usage stats (1.4): bump the expansion counter and stamp last-used. Fire-and-forget
    /// safe — a single fast statement, called from the listener thread after injection.
    pub fn record_usage(&self, phrase_id: &str) -> DomainResult<()> {
        let conn = self.conn();
        conn.execute(
            "UPDATE phrases SET expanded_count = expanded_count + 1, last_used_at = ?1 \
             WHERE id = ?2 AND deleted_at IS NULL",
            params![now_iso(), phrase_id],
        )
        .map_err(db_err)?;
        Ok(())
    }
}
