//! Phrase version history.

use super::*;

impl Db {
    // ----------------------------------------------------------------------- //
    // Version history
    // ----------------------------------------------------------------------- //
    /// Snapshot the current body+triggers of a phrase into phrase_versions.
    pub(crate) fn snapshot_current(&self, phrase_id: &str) -> DomainResult<()> {
        let conn = self.conn();
        let row: Option<(String, String)> = conn
            .query_row(
                "SELECT body_json, triggers_json FROM phrases WHERE id = ?1",
                params![phrase_id],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()
            .map_err(db_err)?;
        if let Some((body_json, triggers_json)) = row {
            conn.execute(
                "INSERT INTO phrase_versions (id, phrase_id, body_json, triggers_json, saved_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    uuid::Uuid::new_v4().to_string(),
                    phrase_id,
                    body_json,
                    triggers_json,
                    now_iso(),
                ],
            )
            .map_err(db_err)?;
            // Unbounded history used to grow forever (AUDIT 231) — keep the newest
            // MAX_PHRASE_VERSIONS snapshots per phrase.
            conn.execute(
                "DELETE FROM phrase_versions WHERE phrase_id = ?1 AND id NOT IN \
                 (SELECT id FROM phrase_versions WHERE phrase_id = ?1 \
                  ORDER BY saved_at DESC, rowid DESC LIMIT ?2)",
                params![phrase_id, MAX_PHRASE_VERSIONS],
            )
            .map_err(db_err)?;
        }
        Ok(())
    }

    /// Decode a version row's encrypted body + triggers into domain types. `strict`
    /// propagates body parse errors (restore must not silently wipe a phrase);
    /// lenient mode (history list) degrades a corrupt row to empty segments so one
    /// bad row can't blank the list.
    pub(crate) fn decode_version_row(
        &self,
        body_json: &str,
        triggers_json: &str,
        strict: bool,
    ) -> DomainResult<(Vec<Segment>, Vec<TriggerBinding>)> {
        let body_json = decode_body_json(body_json, self.crypto());
        let body: Vec<Segment> = if strict {
            serde_json::from_str(&body_json)
                .map_err(|e| DomainError::Validation(format!("version body: {e}")))?
        } else {
            serde_json::from_str(&body_json).unwrap_or_default()
        };
        let triggers: Vec<TriggerBinding> =
            serde_json::from_str(triggers_json).unwrap_or_default();
        Ok((body, triggers))
    }

    pub fn list_versions(&self, phrase_id: &str) -> DomainResult<Vec<PhraseVersion>> {
        let conn = self.conn();
        let mut stmt = conn
            .prepare(
                "SELECT id, phrase_id, body_json, triggers_json, saved_at FROM phrase_versions \
                 WHERE phrase_id = ?1 ORDER BY saved_at DESC, rowid DESC",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![phrase_id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                ))
            })
            .map_err(db_err)?;
        let mut out = Vec::new();
        for row in rows {
            let (id, pid, body_json, triggers_json, saved_at) = row.map_err(db_err)?;
            let (body, triggers) = self.decode_version_row(&body_json, &triggers_json, false)?;
            out.push(PhraseVersion {
                id,
                phrase_id: pid,
                preview: preview_text(&body),
                body,
                triggers,
                saved_at,
            });
        }
        Ok(out)
    }

    pub fn restore_version(&self, phrase_id: &str, version_id: &str) -> DomainResult<Phrase> {
        let mut phrase = self
            .get_phrase(phrase_id)?
            .ok_or_else(|| DomainError::NotFound(format!("phrase {phrase_id} not found")))?;
        let (body, triggers) = {
            let conn = self.conn();
            let row: Option<(String, String)> = conn
                .query_row(
                    "SELECT body_json, triggers_json FROM phrase_versions \
                     WHERE id = ?1 AND phrase_id = ?2",
                    params![version_id, phrase_id],
                    |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
                )
                .optional()
                .map_err(db_err)?;
            let (bj, tj) = row.ok_or_else(|| DomainError::NotFound("version not found".into()))?;
            self.decode_version_row(&bj, &tj, true)?
        };
        phrase.body = body;
        phrase.triggers = triggers;
        self.update_phrase(&phrase) // snapshots current (pre-restore) + applies
    }
}
