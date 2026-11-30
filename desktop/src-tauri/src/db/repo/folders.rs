//! Folder storage.

use super::*;

impl Db {
    // ----------------------------------------------------------------------- //
    // Folders
    // ----------------------------------------------------------------------- //
    pub fn create_folder(&self, folder: &Folder) -> DomainResult<Folder> {
        let conn = self.conn();
        if let Some(parent) = &folder.parent_id {
            if !row_exists(&conn, "SELECT 1 FROM folders WHERE id = ?1", parent)? {
                return Err(DomainError::NotFound(format!(
                    "parent folder {parent} not found"
                )));
            }
            guard_no_cycle(&conn, &folder.id, parent)?;
        }
        conn.execute(
            "INSERT INTO folders (id, name, parent_id, created_at, enabled) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![folder.id, folder.name, folder.parent_id, folder.created_at, folder.enabled as i64],
        )
        .map_err(db_err)?;
        Ok(folder.clone())
    }

    /// True when any live phrase carries a non-empty `app_scope` — the poller's
    /// wake condition, checked without decrypting/parsing the whole library.
    pub fn has_scoped_phrase(&self) -> DomainResult<bool> {
        let conn = self.conn();
        let exists: bool = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM phrases \
                 WHERE deleted_at IS NULL AND app_scope IS NOT NULL AND app_scope != '')",
                [],
                |r| r.get(0),
            )
            .map_err(db_err)?;
        Ok(exists)
    }

    pub fn list_folders(&self) -> DomainResult<Vec<Folder>> {
        let conn = self.conn();
        let mut stmt = conn
            .prepare("SELECT id, name, parent_id, created_at, enabled FROM folders")
            .map_err(db_err)?;
        let rows = stmt.query_map([], row_to_folder).map_err(db_err)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(db_err)?);
        }
        Ok(out)
    }

    /// Enable/disable a folder. Disabled folders' phrases are retained but don't trigger.
    /// Returns the new state, or None if the folder doesn't exist.
    pub fn set_folder_enabled(&self, id: &str, enabled: bool) -> DomainResult<Option<bool>> {
        let conn = self.conn();
        let rows = conn
            .execute(
                "UPDATE folders SET enabled = ?1 WHERE id = ?2",
                params![enabled as i64, id],
            )
            .map_err(db_err)?;
        Ok(if rows > 0 { Some(enabled) } else { None })
    }

    pub fn delete_folder(&self, id: &str) -> DomainResult<bool> {
        let conn = self.conn();
        if !row_exists(&conn, "SELECT 1 FROM folders WHERE id = ?1", id)? {
            return Ok(false);
        }
        // Refuse if active (non-deleted) phrases reference it.
        let has_active = row_exists(
            &conn,
            "SELECT 1 FROM phrases WHERE folder_id = ?1 AND deleted_at IS NULL LIMIT 1",
            id,
        )?;
        if has_active {
            return Err(DomainError::FolderNotEmpty(format!(
                "folder {id} still contains active phrases"
            )));
        }
        if row_exists(&conn, "SELECT 1 FROM folders WHERE parent_id = ?1 LIMIT 1", id)? {
            return Err(DomainError::FolderNotEmpty(format!(
                "folder {id} still contains subfolders"
            )));
        }
        // Tombstoned phrases still reference the folder (FK on), so a folder the user
        // emptied used to fail with a raw "FOREIGN KEY constraint failed". Purge them
        // with their version history in the same transaction as the folder delete.
        let tx = conn.unchecked_transaction().map_err(db_err)?;
        tx.execute(
            "DELETE FROM phrase_versions WHERE phrase_id IN \
             (SELECT id FROM phrases WHERE folder_id = ?1 AND deleted_at IS NOT NULL)",
            params![id],
        )
        .map_err(db_err)?;
        tx.execute(
            "DELETE FROM phrases WHERE folder_id = ?1 AND deleted_at IS NOT NULL",
            params![id],
        )
        .map_err(db_err)?;
        tx.execute("DELETE FROM folders WHERE id = ?1", params![id])
            .map_err(db_err)?;
        record_folder_tombstone(&tx, id)?;
        tx.commit().map_err(db_err)?;
        Ok(true)
    }

    /// Folder tombstones (id, deleted_at), for sync.
    pub fn list_folder_tombstones(&self) -> DomainResult<Vec<(String, String)>> {
        let conn = self.conn();
        let mut stmt = conn
            .prepare("SELECT id, deleted_at FROM folder_tombstones")
            .map_err(db_err)?;
        let rows = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(db_err)?;
        rows.collect::<Result<_, _>>().map_err(db_err)
    }

    /// Store tombstones learned from a sync snapshot (keeps the older stamp on conflict).
    pub fn add_folder_tombstones(&self, stones: &[(String, String)]) -> DomainResult<()> {
        let conn = self.conn();
        for (id, at) in stones {
            conn.execute(
                "INSERT INTO folder_tombstones (id, deleted_at) VALUES (?1, ?2) \
                 ON CONFLICT(id) DO NOTHING",
                params![id, at],
            )
            .map_err(db_err)?;
        }
        Ok(())
    }

    /// Forget a tombstone (the folder came back with live content).
    pub fn clear_folder_tombstone(&self, id: &str) -> DomainResult<()> {
        self.conn()
            .execute("DELETE FROM folder_tombstones WHERE id = ?1", params![id])
            .map_err(db_err)?;
        Ok(())
    }

    /// Drop tombstones older than `cutoff` (RFC 3339).
    pub fn purge_folder_tombstones(&self, cutoff: &str) -> DomainResult<()> {
        let stale: Vec<String> = self
            .list_folder_tombstones()?
            .into_iter()
            .filter(|(_, at)| crate::domain::ts_newer(cutoff, at))
            .map(|(id, _)| id)
            .collect();
        let conn = self.conn();
        for id in stale {
            conn.execute("DELETE FROM folder_tombstones WHERE id = ?1", params![id])
                .map_err(db_err)?;
        }
        Ok(())
    }

    /// Merge `source` into `target`: every phrase (including soft-deleted ones, so
    /// an undelete never lands in a ghost folder) moves to `target`, then `source`
    /// is deleted. No phrase_versions snapshots — content is unchanged.
    /// Returns the number of phrases moved. `Ok(None)` = source folder not found;
    /// `Err(NotFound)` = target missing; `Err(FolderNotEmpty)` = source has child
    /// folders (nesting is flat today, but the check keeps this future-proof).
    pub fn merge_folders(&self, source_id: &str, target_id: &str) -> DomainResult<Option<u32>> {
        let mut conn = self.conn();
        if !row_exists(&conn, "SELECT 1 FROM folders WHERE id = ?1", source_id)? {
            return Ok(None);
        }
        if !row_exists(&conn, "SELECT 1 FROM folders WHERE id = ?1", target_id)? {
            return Err(DomainError::NotFound(format!(
                "target folder {target_id} not found"
            )));
        }
        if source_id == target_id {
            return Err(DomainError::Validation(
                "cannot merge a folder into itself".into(),
            ));
        }
        let has_children = row_exists(
            &conn,
            "SELECT 1 FROM folders WHERE parent_id = ?1 LIMIT 1",
            source_id,
        )?;
        if has_children {
            return Err(DomainError::FolderNotEmpty(format!(
                "folder {source_id} still contains child folders"
            )));
        }
        let tx = conn.transaction().map_err(db_err)?;
        // Bump updated_at on the moved phrases so other devices' live copies (still in
        // the old folder) lose the LWW comparison and the move propagates.
        let moved = tx
            .execute(
                "UPDATE phrases SET folder_id = ?1, updated_at = ?2 WHERE folder_id = ?3",
                params![target_id, now_iso(), source_id],
            )
            .map_err(db_err)? as u32;
        tx.execute("DELETE FROM folders WHERE id = ?1", params![source_id])
            .map_err(db_err)?;
        record_folder_tombstone(&tx, source_id)?;
        tx.commit().map_err(db_err)?;
        Ok(Some(moved))
    }
}
