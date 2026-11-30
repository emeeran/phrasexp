//! Settings row (cached) and spellcheck word lists.

use super::*;

impl Db {
    // ----------------------------------------------------------------------- //
    // Settings
    // ----------------------------------------------------------------------- //
    pub fn load_settings(&self) -> DomainResult<Settings> {
        // Cache-first: the cached copy skips a 26-column SELECT + a keychain
        // decrypt of the API key on every AI macro / AI action / hotkey reload.
        // Writers (`save_settings`, sync's settings merge) clear it.
        if let Ok(g) = self.settings_cache.lock() {
            if let Some(cached) = g.as_ref() {
                return Ok((**cached).clone());
            }
        }
        let fresh = self.load_settings_uncached()?;
        if let Ok(mut g) = self.settings_cache.lock() {
            *g = Some(Arc::new(fresh.clone()));
        }
        Ok(fresh)
    }

    /// Invalidate the settings cache — call after any direct settings-row write.
    pub fn invalidate_settings_cache(&self) {
        if let Ok(mut g) = self.settings_cache.lock() {
            *g = None;
        }
    }

    pub(crate) fn load_settings_uncached(&self) -> DomainResult<Settings> {
        let crypto = self.crypto();
        let conn = self.conn();
        let mut stmt = conn
            .prepare_cached(
                "SELECT popup_hotkey, autotext_enabled, clipboard_enabled, autostart, \
                        ai_enabled, ai_base_url, ai_api_key, ai_model, \
                        spellcheck_enabled, case_adapt_enabled, spellcheck_ignore, spellcheck_mode, \
                        spellcheck_hotkey, clipboard_max_length, clipboard_max_entries, \
                        spellcheck_exclude_apps, spellcheck_delivery, start_minimized, \
                        encrypt_at_rest, ai_instructions, ai_selection_hotkey, \
                        ai_temperature, ai_max_tokens, \
                        autotext_exclude_apps, sync_dir, review_sentence, sync_passphrase, \
                        clipboard_exclude_apps \
                 FROM settings WHERE id = 1",
            )
            .map_err(db_err)?;
        let row = stmt
            .query_row(
                [],
                |r| {
                    let ai_api_key_raw: String = r.get(6)?;
                    Ok(Settings {
                        popup_hotkey: r.get(0)?,
                        autotext_enabled: r.get::<_, i64>(1)? != 0,
                        clipboard_enabled: r.get::<_, i64>(2)? != 0,
                        autostart: r.get::<_, i64>(3)? != 0,
                        ai_enabled: r.get::<_, i64>(4)? != 0,
                        ai_base_url: r.get(5)?,
                        ai_api_key: maybe_decrypt(crypto, &ai_api_key_raw).unwrap_or_default(),
                        ai_model: r.get(7)?,
                        spellcheck_enabled: r.get::<_, i64>(8)? != 0,
                        case_adapt_enabled: r.get::<_, i64>(9)? != 0,
                        spellcheck_ignore: r.get(10)?,
                        spellcheck_mode: r.get(11)?,
                        spellcheck_hotkey: r.get(12)?,
                        clipboard_max_length: r.get::<_, i64>(13)? as u32,
                        clipboard_max_entries: r.get::<_, i64>(14)? as u32,
                        spellcheck_exclude_apps: r.get(15)?,
                        spellcheck_delivery: r.get(16)?,
                        start_minimized: r.get::<_, i64>(17)? != 0,
                        encrypt_at_rest: r.get::<_, i64>(18)? != 0,
                        ai_instructions: r.get(19)?,
                        ai_selection_hotkey: r.get(20)?,
                        ai_temperature: r.get(21)?,
                        ai_max_tokens: r.get(22)?,
                        autotext_exclude_apps: r.get(23)?,
                        sync_dir: r.get(24)?,
                        review_sentence: r.get::<_, i64>(25)? != 0,
                        sync_passphrase: maybe_decrypt(crypto, &r.get::<_, String>(26)?)
                            .unwrap_or_default(),
                        clipboard_exclude_apps: r.get(27)?,
                    })
                },
            )
            .optional()
            .map_err(db_err)?;
        match row {
            Some(s) => Ok(s),
            None => {
                let s = Settings::defaults();
                conn.execute(
                    "INSERT INTO settings (id, popup_hotkey, autotext_enabled, clipboard_enabled, \
                     autostart, ai_enabled, ai_base_url, ai_api_key, ai_model, \
                     spellcheck_enabled, case_adapt_enabled, spellcheck_ignore, spellcheck_mode, \
                     spellcheck_hotkey, clipboard_max_length, clipboard_max_entries, \
                     spellcheck_exclude_apps, spellcheck_delivery, start_minimized) \
                     VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)",
                    params![
                        s.popup_hotkey,
                        s.autotext_enabled as i64,
                        s.clipboard_enabled as i64,
                        s.autostart as i64,
                        s.ai_enabled as i64,
                        s.ai_base_url,
                        s.ai_api_key,
                        s.ai_model,
                        s.spellcheck_enabled as i64,
                        s.case_adapt_enabled as i64,
                        s.spellcheck_ignore,
                        s.spellcheck_mode,
                        s.spellcheck_hotkey,
                        s.clipboard_max_length as i64,
                        s.clipboard_max_entries as i64,
                        s.spellcheck_exclude_apps,
                        s.spellcheck_delivery,
                        s.start_minimized as i64
                    ],
                )
                .map_err(db_err)?;
                Ok(s)
            }
        }
    }

    pub fn save_settings(&self, s: &Settings) -> DomainResult<Settings> {
        // Don't envelope an empty key (wasteful and confuses the "no key set" check).
        let ai_api_key = if s.ai_api_key.is_empty() {
            String::new()
        } else {
            maybe_encrypt(self.crypto(), &s.ai_api_key)
        };
        let conn = self.conn();
        conn.execute(
            "INSERT INTO settings (id, popup_hotkey, autotext_enabled, clipboard_enabled, \
             autostart, ai_enabled, ai_base_url, ai_api_key, ai_model, ai_instructions, \
             ai_selection_hotkey, ai_temperature, ai_max_tokens, \
             spellcheck_enabled, case_adapt_enabled, spellcheck_ignore, spellcheck_mode, \
             spellcheck_hotkey, clipboard_max_length, clipboard_max_entries, \
             spellcheck_exclude_apps, spellcheck_delivery, start_minimized, encrypt_at_rest, \
             autotext_exclude_apps, sync_dir, review_sentence, sync_passphrase, \
             clipboard_exclude_apps) \
             VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27, ?28) \
             ON CONFLICT(id) DO UPDATE SET \
                popup_hotkey=excluded.popup_hotkey, \
                autotext_enabled=excluded.autotext_enabled, \
                clipboard_enabled=excluded.clipboard_enabled, \
                autostart=excluded.autostart, \
                ai_enabled=excluded.ai_enabled, \
                ai_base_url=excluded.ai_base_url, \
                ai_api_key=excluded.ai_api_key, \
                ai_model=excluded.ai_model, \
                ai_instructions=excluded.ai_instructions, \
                ai_selection_hotkey=excluded.ai_selection_hotkey, \
                ai_temperature=excluded.ai_temperature, \
                ai_max_tokens=excluded.ai_max_tokens, \
                autotext_exclude_apps=excluded.autotext_exclude_apps, \
                spellcheck_enabled=excluded.spellcheck_enabled, \
                case_adapt_enabled=excluded.case_adapt_enabled, \
                spellcheck_ignore=excluded.spellcheck_ignore, \
                spellcheck_mode=excluded.spellcheck_mode, \
                spellcheck_hotkey=excluded.spellcheck_hotkey, \
                clipboard_max_length=excluded.clipboard_max_length, \
                clipboard_max_entries=excluded.clipboard_max_entries, \
                spellcheck_exclude_apps=excluded.spellcheck_exclude_apps, \
                spellcheck_delivery=excluded.spellcheck_delivery, \
                start_minimized=excluded.start_minimized, \
                encrypt_at_rest=excluded.encrypt_at_rest, \
                sync_dir=excluded.sync_dir, \
                review_sentence=excluded.review_sentence, \
                sync_passphrase=excluded.sync_passphrase, \
                clipboard_exclude_apps=excluded.clipboard_exclude_apps",
            params![
                s.popup_hotkey,
                s.autotext_enabled as i64,
                s.clipboard_enabled as i64,
                s.autostart as i64,
                s.ai_enabled as i64,
                s.ai_base_url,
                ai_api_key,
                s.ai_model,
                s.ai_instructions,
                s.ai_selection_hotkey,
                s.ai_temperature,
                s.ai_max_tokens,
                s.spellcheck_enabled as i64,
                s.case_adapt_enabled as i64,
                s.spellcheck_ignore,
                s.spellcheck_mode,
                s.spellcheck_hotkey,
                s.clipboard_max_length as i64,
                s.clipboard_max_entries as i64,
                s.spellcheck_exclude_apps,
                s.spellcheck_delivery,
                s.start_minimized as i64,
                s.encrypt_at_rest as i64,
                s.autotext_exclude_apps,
                s.sync_dir,
                s.review_sentence as i64,
                maybe_encrypt(self.crypto(), &s.sync_passphrase),
                s.clipboard_exclude_apps,
            ],
        )
        .map_err(db_err)?;
        self.invalidate_settings_cache();
        Ok(s.clone())
    }
}
