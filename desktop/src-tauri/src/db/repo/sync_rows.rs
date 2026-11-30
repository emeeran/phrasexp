//! Sync row application (file-based library mirroring, last-writer-wins).

use super::*;

impl Db {
    // ----------------------------------------------------------------------- //
    // Sync (file-based library mirroring, last-writer-wins)
    // ----------------------------------------------------------------------- //
    /// Insert or replace a folder row from a sync source.
    pub fn upsert_synced_folder(&self, folder: &Folder) -> DomainResult<()> {
        let conn = self.conn();
        conn.execute(
            "INSERT INTO folders (id, name, parent_id, created_at, enabled) \
             VALUES (?1, ?2, ?3, ?4, ?5) \
             ON CONFLICT(id) DO UPDATE SET \
                name=excluded.name, parent_id=excluded.parent_id, enabled=excluded.enabled",
            params![
                folder.id,
                folder.name,
                folder.parent_id,
                folder.created_at,
                folder.enabled as i64
            ],
        )
        .map_err(db_err)?;
        Ok(())
    }

    /// Insert or replace a phrase row verbatim from a sync source: every field —
    /// including `updated_at`, `deleted_at`, and usage stats — is taken from
    /// `phrase`. Unlike `update_phrase`, no timestamps are bumped (otherwise the
    /// two devices would each see a "newer" copy after every sync and ping-pong
    /// forever). The previous row is snapshotted first, so an overwrite stays
    /// recoverable via version history.
    pub fn upsert_synced_phrase(&self, phrase: &Phrase) -> DomainResult<()> {
        phrase.validate()?;
        let (body_json, triggers_json, tags_json) = self.encode_phrase_row(phrase)?;
        {
            let conn = self.conn();
            conn.execute(
                "INSERT INTO phrases \
                 (id, folder_id, name, abbreviation, content_type, body_json, triggers_json, \
                  sensitive, app_scope, expanded_count, last_used_at, case_mode, created_at, \
                  updated_at, deleted_at, tags) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16) \
                 ON CONFLICT(id) DO UPDATE SET \
                    folder_id=excluded.folder_id, name=excluded.name, \
                    abbreviation=excluded.abbreviation, content_type=excluded.content_type, \
                    body_json=excluded.body_json, triggers_json=excluded.triggers_json, \
                    sensitive=excluded.sensitive, app_scope=excluded.app_scope, \
                    expanded_count=excluded.expanded_count, last_used_at=excluded.last_used_at, \
                    case_mode=excluded.case_mode, created_at=excluded.created_at, \
                    updated_at=excluded.updated_at, deleted_at=excluded.deleted_at, \
                    tags=excluded.tags",
                params![
                    phrase.id,
                    phrase.folder_id,
                    phrase.name,
                    phrase.abbreviation,
                    content_type_str(phrase.content_type),
                    body_json,
                    triggers_json,
                    phrase.sensitive as i64,
                    phrase.app_scope,
                    phrase.expanded_count as i64,
                    phrase.last_used_at,
                    case_mode_str(phrase.case_mode),
                    phrase.created_at,
                    phrase.updated_at,
                    phrase.deleted_at,
                    tags_json,
                ],
            )
            .map_err(db_err)?;
        }
        self.snapshot_current(&phrase.id)?;
        Ok(())
    }

    pub fn get_active_phrase(&self, id: &str) -> DomainResult<Phrase> {
        match self.get_phrase(id)? {
            Some(p) if p.deleted_at.is_none() => Ok(p),
            _ => Err(DomainError::NotFound(format!("phrase {id} not found"))),
        }
    }

    /// Filters applied in Rust (library sizes are modest; avoids dynamic SQL plumbing).
    pub fn list_phrases(
        &self,
        folder_id: Option<&str>,
        q: Option<&str>,
        include_deleted: bool,
    ) -> DomainResult<Vec<Phrase>> {
        let crypto = self.crypto();
        let conn = self.conn();
        // deleted_at / folder_id are plaintext columns: filter them in SQL so
        // filtered-out rows never pay the decrypt+parse cost of body_json.
        // prepare_cached: list runs on every library mutation ×3 (index, hotkeys,
        // poller) — a per-call prepare recompiles the SQL each time.
        let mut stmt = conn
            .prepare_cached(
                "SELECT id, folder_id, name, abbreviation, content_type, body_json, \
                        triggers_json, sensitive, app_scope, expanded_count, last_used_at, case_mode, created_at, updated_at, deleted_at, tags \
                 FROM phrases \
                 WHERE (?1 IS NULL OR folder_id = ?1) AND (?2 = 1 OR deleted_at IS NULL)",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![folder_id, include_deleted], |r| row_to_phrase(r, crypto))
            .map_err(db_err)?;
        let needle = q.map(|s| s.to_lowercase());
        let mut out = Vec::new();
        for row in rows {
            let p = row.map_err(db_err)?;
            if let Some(n) = &needle {
                let in_name = p.name.to_lowercase().contains(n);
                let in_abbr = p
                    .abbreviation
                    .as_deref()
                    .map(|a| a.to_lowercase().contains(n))
                    .unwrap_or(false);
                if !in_name && !in_abbr {
                    continue;
                }
            }
            out.push(p);
        }
        Ok(out)
    }

    /// Live phrases by id, in the caller's order — the popup chooser's batch fetch
    /// (resolves 2-5 candidate ids without a whole-library decrypt pass).
    pub fn phrases_by_ids(&self, ids: &[String]) -> DomainResult<Vec<Phrase>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let crypto = self.crypto();
        let conn = self.conn();
        let placeholders = ids.iter().enumerate().map(|(i, _)| format!("?{}", i + 1)).collect::<Vec<_>>().join(", ");
        let sql = format!(
            "SELECT id, folder_id, name, abbreviation, content_type, body_json, \
                    triggers_json, sensitive, app_scope, expanded_count, last_used_at, case_mode, created_at, updated_at, deleted_at, tags \
             FROM phrases \
             WHERE deleted_at IS NULL AND id IN ({placeholders})"
        );
        let mut stmt = conn.prepare(&sql).map_err(db_err)?;
        let list: Vec<&str> = ids.iter().map(String::as_str).collect();
        let rows = stmt
            .query_map(rusqlite::params_from_iter(list.iter()), |r| row_to_phrase(r, crypto))
            .map_err(db_err)?;
        let mut by_id: HashMap<String, Phrase> = HashMap::new();
        for row in rows {
            let p = row.map_err(db_err)?;
            by_id.insert(p.id.clone(), p);
        }
        Ok(ids.iter().filter_map(|id| by_id.remove(id)).collect())
    }

    pub fn update_phrase(&self, phrase: &Phrase) -> DomainResult<Phrase> {
        phrase.validate()?;
        {
            let conn = self.conn();
            if !row_exists(&conn, "SELECT 1 FROM phrases WHERE id = ?1", &phrase.id)? {
                return Err(DomainError::NotFound(format!(
                    "phrase {} not found",
                    phrase.id
                )));
            }
            // A locked row (enveloped, no usable key) reads back as a placeholder; saving
            // it would overwrite the only copy of the ciphertext with that placeholder.
            let raw: Option<String> = conn
                .query_row("SELECT body_json FROM phrases WHERE id = ?1", params![phrase.id], |r| r.get(0))
                .optional()
                .map_err(db_err)?;
            if raw.is_some_and(|b| maybe_decrypt(self.crypto(), &b).is_none()) {
                return Err(DomainError::Validation(
                    "phrase is encrypted and the key is unavailable — it can't be edited".into(),
                ));
            }
            if !row_exists(&conn, "SELECT 1 FROM folders WHERE id = ?1", &phrase.folder_id)? {
                return Err(DomainError::NotFound(format!(
                    "folder {} not found",
                    phrase.folder_id
                )));
            }
        }
        self.snapshot_current(&phrase.id)?;
        let (body_json, triggers_json, tags_json) = self.encode_phrase_row(phrase)?;
        let now = now_iso();
        let conn = self.conn();
        conn.execute(
            "UPDATE phrases SET name=?1, abbreviation=?2, content_type=?3, body_json=?4, \
             triggers_json=?5, sensitive=?6, app_scope=?7, case_mode=?8, updated_at=?9, tags=?10, \
             folder_id=?12 WHERE id=?11",
            params![
                phrase.name,
                phrase.abbreviation,
                content_type_str(phrase.content_type),
                body_json,
                triggers_json,
                phrase.sensitive as i64,
                phrase.app_scope,
                case_mode_str(phrase.case_mode),
                now,
                tags_json,
                phrase.id,
                phrase.folder_id,
            ],
        )
        .map_err(db_err)?;
        let mut saved = phrase.clone();
        saved.updated_at = now;
        Ok(saved)
    }

    pub fn soft_delete_phrase(&self, id: &str) -> DomainResult<Option<Phrase>> {
        let crypto = self.crypto();
        let conn = self.conn();
        let existing = get_phrase_inner(&conn, id, crypto)?;
        match existing {
            None => Ok(None),
            Some(p) if p.deleted_at.is_some() => Ok(None),
            Some(_) => {
                // Bump updated_at along with the tombstone: sync is last-writer-wins
                // on updated_at alone, so a tombstone stamped at the old edit time
                // would lose to the live copies on other devices and never propagate.
                let now = now_iso();
                conn.execute(
                    "UPDATE phrases SET deleted_at = ?1, updated_at = ?1 WHERE id = ?2",
                    params![now, id],
                )
                .map_err(db_err)?;
                get_phrase_inner(&conn, id, crypto)
            }
        }
    }

    /// Resolution. Deleted phrases never resolve.
    /// First match in storage order wins (hotkey uniqueness not enforced in v1).
    pub fn resolve(&self, trigger: &TriggerRequest) -> DomainResult<Option<Phrase>> {
        let phrases = self.list_phrases(None, None, false)?;
        for phrase in &phrases {
            for binding in &phrase.triggers {
                if binding.kind != trigger.kind {
                    continue;
                }
                match trigger.kind {
                    TriggerType::Autotext => {
                        if trigger.abbreviation.is_some()
                            && binding.abbreviation == trigger.abbreviation
                        {
                            return Ok(Some(phrase.clone()));
                        }
                    }
                    TriggerType::Hotkey => {
                        if trigger.key.is_some() && binding.key == trigger.key {
                            return Ok(Some(phrase.clone()));
                        }
                    }
                }
            }
        }
        Ok(None)
    }
}
