//! Phrase storage.

use super::*;

impl Db {
    // ----------------------------------------------------------------------- //
    // Phrases
    // ----------------------------------------------------------------------- //
    // Abbreviation uniqueness is intentionally NOT enforced — multiple phrases may share
    // an abbreviation; a multi-match selection menu resolves ambiguity.

    /// Encode a phrase into its stored column values: encrypted-if-sensitive
    /// body JSON, triggers JSON, canonical tags JSON.
    pub(crate) fn encode_phrase_row(&self, phrase: &Phrase) -> DomainResult<(String, String, String)> {
        let body_json = serde_json::to_string(&phrase.body)
            .map_err(|e| DomainError::Validation(format!("cannot serialize body: {e}")))?;
        let body_json = if phrase.sensitive {
            maybe_encrypt(self.crypto(), &body_json)
        } else {
            body_json
        };
        let triggers_json = serde_json::to_string(&phrase.triggers)
            .map_err(|e| DomainError::Validation(format!("cannot serialize triggers: {e}")))?;
        let tags_json = serde_json::to_string(&normalize_tags(&phrase.tags))
            .map_err(|e| DomainError::Validation(format!("cannot serialize tags: {e}")))?;
        Ok((body_json, triggers_json, tags_json))
    }

    pub fn create_phrase(&self, phrase: &Phrase) -> DomainResult<Phrase> {
        phrase.validate()?;
        {
            let conn = self.conn();
            if !row_exists(
                &conn,
                "SELECT 1 FROM folders WHERE id = ?1",
                &phrase.folder_id,
            )? {
                return Err(DomainError::NotFound(format!(
                    "folder {} not found",
                    phrase.folder_id
                )));
            }
        }
        let (body_json, triggers_json, tags_json) = self.encode_phrase_row(phrase)?;
        let conn = self.conn();
        conn.execute(
            "INSERT INTO phrases \
             (id, folder_id, name, abbreviation, content_type, body_json, triggers_json, \
              sensitive, app_scope, expanded_count, last_used_at, case_mode, created_at, updated_at, deleted_at, tags) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, NULL, ?11, ?12, ?13, NULL, ?14)",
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
                case_mode_str(phrase.case_mode),
                phrase.created_at,
                phrase.updated_at,
                tags_json,
            ],
        )
        .map_err(db_err)?;
        Ok(phrase.clone())
    }

    pub fn get_phrase(&self, id: &str) -> DomainResult<Option<Phrase>> {
        let crypto = self.crypto();
        let conn = self.conn();
        get_phrase_inner(&conn, id, crypto)
    }
}
