//! AI action presets.

use super::*;

impl Db {
    // ----------------------------------------------------------------------- //
    // AI actions
    // ----------------------------------------------------------------------- //
    pub(crate) fn ai_action_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<AiAction> {
        Ok(AiAction {
            id: row.get("id")?,
            name: row.get("name")?,
            prompt_template: row.get("prompt_template")?,
            sort_order: row.get("sort_order")?,
            builtin: row.get::<_, i64>("builtin")? != 0,
        })
    }

    pub fn list_ai_actions(&self) -> DomainResult<Vec<AiAction>> {
        let conn = self.conn();
        let mut stmt = conn
            .prepare("SELECT id, name, prompt_template, sort_order, builtin FROM ai_actions ORDER BY sort_order, name")
            .map_err(db_err)?;
        let rows = stmt
            .query_map([], Self::ai_action_from_row)
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    pub fn get_ai_action(&self, id: &str) -> DomainResult<Option<AiAction>> {
        let conn = self.conn();
        conn.query_row(
            "SELECT id, name, prompt_template, sort_order, builtin FROM ai_actions WHERE id = ?1",
            params![id],
            Self::ai_action_from_row,
        )
        .optional()
        .map_err(db_err)
    }

    /// Insert or update an action. Builtin rows may be edited (template/name/order)
    /// but the `builtin` flag itself is preserved from the stored row.
    pub fn save_ai_action(&self, action: &AiAction) -> DomainResult<AiAction> {
        if action.id.trim().is_empty() {
            return Err(DomainError::MissingInput("ai action id is required".into()));
        }
        if action.name.trim().is_empty() {
            return Err(DomainError::MissingInput(
                "ai action name is required".into(),
            ));
        }
        let conn = self.conn();
        let stored_builtin: Option<bool> = conn
            .query_row(
                "SELECT builtin FROM ai_actions WHERE id = ?1",
                params![action.id],
                |r| r.get::<_, i64>(0).map(|v| v != 0),
            )
            .optional()
            .map_err(db_err)?;
        let builtin = stored_builtin.unwrap_or(action.builtin);
        conn.execute(
            "INSERT INTO ai_actions (id, name, prompt_template, sort_order, builtin) \
             VALUES (?1, ?2, ?3, ?4, ?5) \
             ON CONFLICT(id) DO UPDATE SET \
                name=excluded.name, prompt_template=excluded.prompt_template, \
                sort_order=excluded.sort_order",
            params![
                action.id,
                action.name,
                action.prompt_template,
                action.sort_order,
                builtin as i64
            ],
        )
        .map_err(db_err)?;
        Ok(AiAction {
            builtin,
            ..action.clone()
        })
    }

    /// Delete a custom action. Builtin actions can only be edited, never removed —
    /// the seeded set is part of the product's baseline behavior.
    pub fn delete_ai_action(&self, id: &str) -> DomainResult<()> {
        let conn = self.conn();
        let n = conn
            .execute(
                "DELETE FROM ai_actions WHERE id = ?1 AND builtin = 0",
                params![id],
            )
            .map_err(db_err)?;
        if n == 0 {
            return Err(DomainError::NotFound(format!(
                "ai action {id} not found or builtin"
            )));
        }
        Ok(())
    }

    /// Idempotently append `word` to the spellcheck-ignore list (stored lowercased).
    /// Read-modify-write under a single connection lock so concurrent callers can't race.
    pub fn add_spellcheck_ignore(&self, word: &str) -> DomainResult<()> {
        let w = word.trim().to_lowercase();
        if w.is_empty() {
            return Ok(());
        }
        let conn = self.conn();
        let current: Option<String> = conn
            .query_row(
                "SELECT spellcheck_ignore FROM settings WHERE id = 1",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(db_err)?;
        let mut words: Vec<String> = current
            .unwrap_or_default()
            .split(',')
            .map(|s| s.trim().to_lowercase())
            .filter(|s| !s.is_empty())
            .collect();
        if words.iter().any(|x| x == &w) {
            return Ok(()); // already ignored
        }
        words.push(w);
        let joined = words.join(", ");
        conn.execute(
            "UPDATE settings SET spellcheck_ignore = ?1 WHERE id = 1",
            params![joined],
        )
        .map_err(db_err)?;
        self.invalidate_settings_cache();
        Ok(())
    }

    /// Record a learned spellcheck correction (typo → correction). Upsert: a re-learned
    /// typo overwrites the previous correction. Learned on accept, removed on undo.
    pub fn add_spellcheck_learned(&self, typo: &str, correction: &str) -> DomainResult<()> {
        let conn = self.conn();
        conn.execute(
            "INSERT INTO spellcheck_learned (typo, correction) VALUES (?1, ?2) \
             ON CONFLICT(typo) DO UPDATE SET correction = excluded.correction",
            params![typo.trim().to_lowercase(), correction.trim().to_lowercase()],
        )
        .map_err(db_err)?;
        // Bounded like version history: keep the newest MAX_LEARNED (by insertion).
        conn.execute(
            "DELETE FROM spellcheck_learned WHERE rowid NOT IN \
             (SELECT rowid FROM spellcheck_learned ORDER BY rowid DESC LIMIT ?1)",
            params![MAX_LEARNED as i64],
        )
        .map_err(db_err)?;
        Ok(())
    }

    /// Remove a learned correction (the user undid it — the pair was wrong).
    pub fn remove_spellcheck_learned(&self, typo: &str) -> DomainResult<()> {
        let conn = self.conn();
        conn.execute(
            "DELETE FROM spellcheck_learned WHERE typo = ?1",
            params![typo.trim().to_lowercase()],
        )
        .map_err(db_err)?;
        Ok(())
    }

    /// All learned corrections (typo → correction), loaded into the runtime map at startup.
    pub fn list_spellcheck_learned(
        &self,
    ) -> DomainResult<std::collections::HashMap<String, String>> {
        let conn = self.conn();
        let mut stmt = conn
            .prepare("SELECT typo, correction FROM spellcheck_learned")
            .map_err(db_err)?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(db_err)?;
        let mut out = std::collections::HashMap::new();
        for row in rows {
            let (t, c) = row.map_err(db_err)?;
            out.insert(t, c);
        }
        Ok(out)
    }
}
