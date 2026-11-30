//! Expansion (reads the system clipboard for the {clipboard} macro).

use super::*;

impl Db {
    // ----------------------------------------------------------------------- //
    // Expansion (Clipboard macro needs the system clipboard)
    // ----------------------------------------------------------------------- //
    /// Expand to (text, image paths) using the live system clipboard. Images
    /// (in body order) are delivered after the text.
    pub async fn expand(
        &self,
        phrase: &Phrase,
        inputs: &HashMap<String, String>,
    ) -> DomainResult<(String, Vec<String>)> {
        let clip = read_clipboard_text();
        self.expand_with_clip(phrase, inputs, clip.as_deref()).await
    }

    /// Expand to the ordered chunk stream — text/image/delay in body order. The
    /// injection worker delivers this; previews and tests use the flat views.
    pub async fn expand_chunks_with_clip(
        &self,
        phrase: &Phrase,
        inputs: &HashMap<String, String>,
        clip: Option<&str>,
    ) -> DomainResult<Vec<OutChunk>> {
        let now = chrono::Utc::now();
        self.expand_inner(phrase, inputs, now, clip, 0).await
    }

    /// Expand with an explicit clipboard value instead of the live system
    /// clipboard — used by the selection-based AI flow (the captured selection
    /// is passed directly) and by tests.
    pub async fn expand_with_clip(
        &self,
        phrase: &Phrase,
        inputs: &HashMap<String, String>,
        clip: Option<&str>,
    ) -> DomainResult<(String, Vec<String>)> {
        let chunks = self.expand_chunks_with_clip(phrase, inputs, clip).await?;
        Ok(OutChunk::flatten(&chunks))
    }

    /// Recursive walk: handles Nested (linked phrases, depth-limited) and Clipboard;
    /// delegates the pure macros to evaluate_macro. Produces the ordered chunk stream
    /// so side-effect macros (Image, Delay) keep their position between text.
    pub(crate) async fn expand_inner(
        &self,
        phrase: &Phrase,
        inputs: &HashMap<String, String>,
        now: chrono::DateTime<chrono::Utc>,
        clip: Option<&str>,
        depth: u8,
    ) -> DomainResult<Vec<OutChunk>> {
        if depth > 8 {
            return Err(DomainError::Validation("phrase nesting too deep".into()));
        }
        let mut out: Vec<OutChunk> = Vec::new();
        for seg in &phrase.body {
            match seg {
                Segment::Text { text } => out.push(OutChunk::Text(text.clone())),
                Segment::Macro { macro_value } => match macro_value {
                    Macro::Clipboard => out.push(OutChunk::Text(clip.unwrap_or("").to_string())),
                    Macro::Image { path } => out.push(OutChunk::Image(path.clone())),
                    Macro::Delay { ms } => out.push(OutChunk::Delay((*ms).clamp(0, 5000))),
                    Macro::Cursor => out.push(OutChunk::Cursor),
                    Macro::Ai { prompt } => {
                        let settings = self.load_settings()?;
                        let resolved = prompt.replace("{clipboard}", clip.unwrap_or(""));
                        let text = crate::triggers::ai::complete(&settings, &resolved).await?;
                        out.push(OutChunk::Text(text));
                    }
                    Macro::AiAction { action_id } => {
                        let action = self.get_ai_action(action_id)?.ok_or_else(|| {
                            DomainError::NotFound(format!("ai action {action_id} not found"))
                        })?;
                        let settings = self.load_settings()?;
                        // {selection} is an alias for {clipboard}: the selection-based AI
                        // flow captures the selection onto the clipboard before expanding.
                        let resolved = action
                            .prompt_template
                            .replace("{clipboard}", clip.unwrap_or(""))
                            .replace("{selection}", clip.unwrap_or(""));
                        let text = crate::triggers::ai::complete(&settings, &resolved).await?;
                        out.push(OutChunk::Text(text));
                    }
                    Macro::Cite { source, style } => {
                        // A blank source prompts once via the inputs popup (field
                        // "cite" — collected by the frontend like an inputform field).
                        let src = if source.trim().is_empty() {
                            inputs
                                .get("cite")
                                .map(|s| s.trim())
                                .filter(|s| !s.is_empty())
                                .ok_or_else(|| DomainError::MissingInput("cite".into()))?
                        } else {
                            source.trim()
                        };
                        let meta = crate::domain::citation::fetch_metadata(src).await?;
                        let text = crate::domain::citation::format_citation(&meta, style)?;
                        out.push(OutChunk::Text(text));
                    }
                    Macro::Nested { phrase_id } => {
                        let linked = self.get_phrase(phrase_id)?.ok_or_else(|| {
                            DomainError::NotFound(format!("nested phrase {phrase_id} not found"))
                        })?;
                        if linked.deleted_at.is_some() {
                            return Err(DomainError::NotFound(format!(
                                "nested phrase {phrase_id} is deleted"
                            )));
                        }
                        // Box the recursive future — an async fn that recurses by value would
                        // otherwise have an infinitely-sized future type.
                        let nested =
                            Box::pin(self.expand_inner(&linked, inputs, now, clip, depth + 1))
                                .await?;
                        out.extend(nested);
                    }
                    Macro::Counter { name } => {
                        out.push(OutChunk::Text(self.next_counter(name)?.to_string()))
                    }
                    other => out.push(OutChunk::Text(evaluate_macro(other, inputs, now)?)),
                },
            }
        }
        Ok(out)
    }

    /// Next value of a named persistent counter (created at 1 on first use). Powers the
    /// counter macro — invoice / ticket numbering that survives restarts.
    pub fn next_counter(&self, name: &str) -> DomainResult<i64> {
        let conn = self.conn();
        conn.query_row(
            "INSERT INTO counters(name, value) VALUES (?1, 1) \
             ON CONFLICT(name) DO UPDATE SET value = value + 1 RETURNING value",
            params![name],
            |r| r.get(0),
        )
        .map_err(db_err)
    }

    /// Group active phrases whose first text segment is identical (duplicate content).
    pub fn find_duplicates(&self) -> DomainResult<Vec<Vec<Phrase>>> {
        let phrases = self.list_phrases(None, None, false)?;
        let mut groups: std::collections::HashMap<String, Vec<Phrase>> =
            std::collections::HashMap::new();
        for p in phrases {
            if let Some(key) = first_text(&p) {
                groups.entry(key).or_default().push(p);
            }
        }
        Ok(groups.into_values().filter(|g| g.len() > 1).collect())
    }
}
