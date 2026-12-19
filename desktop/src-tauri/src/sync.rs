//! File-based library sync — TextExpander-style multi-device, but local-first: the
//! "server" is a folder the user owns (Syncthing, WebDAV mount, git repo, USB stick).
//! One JSON snapshot per device-independent location holds the merged library;
//! merging is per-phrase last-writer-wins on `updated_at`, with soft-deletes
//! propagating as tombstones. Settings, counters, and clipboard history are
//! deliberately local-only.
//!
//! Convergence contract: after `sync_now`, the local DB and the file hold the same
//! phrase set, and applying a snapshot never bumps timestamps (`upsert_synced_phrase`)
//! — so two devices syncing in rotation stabilize instead of ping-ponging copies.

use crate::db::Db;
use crate::domain::error::{DomainError, DomainResult};
use crate::domain::models::{Folder, Phrase};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Name of the snapshot file inside the sync folder.
pub const SYNC_FILE: &str = "phrasexp-library.json";

/// What one sync run did — surfaced in Settings → Data and unit-test assertions.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct SyncReport {
    /// Phrases that existed only in the file → created here.
    pub imported: usize,
    /// Remote copy newer than local → overwrote local (previous row snapshotted).
    pub updated: usize,
    /// Remote tombstone newer than local → soft-deleted here.
    pub deleted: usize,
    /// Phrases in the merged snapshot written back to the file.
    pub stored: usize,
    /// Remote phrases rejected while applying (untrusted macros, invalid rows).
    pub skipped: usize,
}

/// The on-disk snapshot. Tombstones (deleted_at set) ride along so deletions
/// propagate; they are ordinary phrases to every reader.
#[derive(Debug, Serialize, Deserialize)]
struct SyncSnapshot {
    // Every field defaults: a snapshot written by an older/other build that omits a
    // key is still a valid (partial) snapshot, not a parse failure that stops sync.
    #[serde(default)]
    device: String,
    #[serde(default)]
    exported_at: String,
    #[serde(default)]
    folders: Vec<Folder>,
    #[serde(default)]
    phrases: Vec<Phrase>,
}

/// Last-writer-wins: is timestamp `a` strictly newer than `b`? Compared as instants —
/// `to_rfc3339()` emits variable fractional precision, so comparing the strings could
/// rank an older edit above a newer one. Unparseable stamps fall back to the string order.
fn is_newer(a: &str, b: &str) -> bool {
    match (
        chrono::DateTime::parse_from_rfc3339(a),
        chrono::DateTime::parse_from_rfc3339(b),
    ) {
        (Ok(a), Ok(b)) => a > b,
        _ => a > b,
    }
}

/// Order folders so every parent precedes its children (the schema enforces
/// `parent_id REFERENCES folders(id)`; a child applied first aborted the whole sync).
/// A folder whose parent is in neither `known` nor the list is re-rooted.
fn parents_first(mut pending: Vec<Folder>, known: &[Folder]) -> Vec<Folder> {
    let mut have: std::collections::HashSet<String> = known.iter().map(|f| f.id.clone()).collect();
    let mut ordered = Vec::with_capacity(pending.len());
    loop {
        let (ready, rest): (Vec<Folder>, Vec<Folder>) = pending
            .into_iter()
            .partition(|f| f.parent_id.as_ref().is_none_or(|p| have.contains(p)));
        pending = rest;
        if ready.is_empty() {
            break;
        }
        for f in ready {
            have.insert(f.id.clone());
            ordered.push(f);
        }
    }
    // Orphans (missing parent, or a parent cycle): keep the folder, drop the link.
    for mut f in pending {
        f.parent_id = None;
        ordered.push(f);
    }
    ordered
}

/// Header fields of the on-disk snapshot, for the status view. A missing or
/// corrupt snapshot reads as all-None ("never synced") rather than an error —
/// only `sync_now` needs to distinguish corrupt (it must refuse to push).
pub(crate) struct SnapshotHeader {
    pub device: Option<String>,
    pub exported_at: Option<String>,
    pub phrase_count: Option<usize>,
}

/// Read the snapshot header from `dir` (best-effort).
pub(crate) fn read_snapshot_header(dir: &std::path::Path) -> SnapshotHeader {
    let missing = || SnapshotHeader {
        device: None,
        exported_at: None,
        phrase_count: None,
    };
    let Ok(s) = std::fs::read_to_string(dir.join(SYNC_FILE)) else {
        return missing();
    };
    match serde_json::from_str::<SyncSnapshot>(&s) {
        Ok(s) => SnapshotHeader {
            device: Some(s.device),
            exported_at: Some(s.exported_at),
            phrase_count: Some(s.phrases.len()),
        },
        Err(_) => missing(),
    }
}

/// Merge remote against local, last-writer-wins per phrase on `updated_at`
/// (ISO-8601 strings compare correctly as plain text). Returns the phrases that
/// must be applied to the local DB, the merged phrase set that belongs in the
/// file, and the counts. Pure — unit-tested without a DB.
fn merge_lww(remote: &[Phrase], local: &[Phrase]) -> (Vec<Phrase>, Vec<Phrase>, SyncReport) {
    let mut report = SyncReport::default();
    let local_by_id: std::collections::HashMap<&str, &Phrase> =
        local.iter().map(|p| (p.id.as_str(), p)).collect();
    let mut to_apply = Vec::new();
    let mut merged: Vec<Phrase> = local.to_vec();
    for r in remote {
        match local_by_id.get(r.id.as_str()) {
            None => {
                // Only in the file → create here, and it belongs in the merge.
                report.imported += 1;
                to_apply.push(r.clone());
                merged.push(r.clone());
            }
            Some(l) => {
                if is_newer(&r.updated_at, &l.updated_at) {
                    if r.deleted_at.is_some() && l.deleted_at.is_none() {
                        report.deleted += 1;
                    } else if l.deleted_at.is_none() {
                        report.updated += 1;
                    }
                    to_apply.push(r.clone());
                    // Replace the local entry with the newer remote copy.
                    if let Some(slot) = merged.iter_mut().find(|p| p.id == r.id) {
                        *slot = r.clone();
                    }
                }
            }
        }
    }
    (to_apply, merged, report)
}

/// True when the phrase's folder exists among `folders` — phrases referencing a
/// folder neither side knows would violate the FK on insert.
fn folder_known(folders: &[Folder], folder_id: &str) -> bool {
    folders.iter().any(|f| f.id == folder_id)
}

/// Best-effort device label for the snapshot header (informational only).
fn device_name() -> String {
    std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .unwrap_or_else(|_| "unknown".into())
}

fn snapshot_timestamp() -> String {
    // Same clock style the repo layer stamps — UTC RFC-3339 via chrono.
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

/// Serializes sync runs (auto-sync threads + manual "Sync now" + startup sync can
/// otherwise interleave read-modify-write of the snapshot file).
static SYNC_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Content hash of the last snapshot we wrote (folders+phrases only; see the
/// skip-write check in `sync_now`). None until this process pushes once — a fresh
/// process always writes once so the file can't be stale vs an external edit.
static LAST_PUSHED_HASH: std::sync::Mutex<Option<u64>> = std::sync::Mutex::new(None);

// -- Snapshot encryption (3.1) ----------------------------------------------- //
// A passphrase-set snapshot is sealed with AES-256-GCM under a PBKDF2-HMAC-SHA256
// key (600k iterations, fixed per-app salt — the passphrase itself is the secret).
// File form: `PHRASEXP-ENC1:<base64(nonce ‖ ciphertext)>`. Legacy plaintext
// snapshots still read fine; a device without the passphrase refuses an encrypted
// snapshot rather than treating it as empty (which would overwrite the folder with
// a local-only library).

const SYNC_ENC_PREFIX: &str = "PHRASEXP-ENC1:";
const SYNC_KDF_ITERS: u32 = 600_000;

/// Derived key cache: PBKDF2 at 600k iterations costs ~half a second — doing that
/// on every auto-sync is absurd. One entry keyed by a hash of the passphrase;
/// cleared when the passphrase changes (hash collision across different
/// passphrases is astronomically unlikely and self-corrects on next derive).
static DERIVED_KEY: std::sync::Mutex<Option<(u64, [u8; 32])>> = std::sync::Mutex::new(None);

fn derive_key(passphrase: &str) -> [u8; 32] {
    use std::hash::{Hash, Hasher};
    let mut h = std::hash::DefaultHasher::new();
    passphrase.hash(&mut h);
    let pkey = h.finish();
    if let Ok(g) = DERIVED_KEY.lock() {
        if let Some((k, key)) = g.as_ref() {
            if *k == pkey {
                return *key;
            }
        }
    }
    let mut key = [0u8; 32];
    pbkdf2::pbkdf2_hmac::<sha2::Sha256>(
        passphrase.as_bytes(),
        b"phrasexp-sync-v1",
        SYNC_KDF_ITERS,
        &mut key,
    );
    if let Ok(mut g) = DERIVED_KEY.lock() {
        *g = Some((pkey, key));
    }
    key
}

fn encrypt_snapshot(json: &str, passphrase: &str) -> DomainResult<String> {
    use aes_gcm::aead::{Aead, KeyInit, Payload};
    let cipher = aes_gcm::Aes256Gcm::new_from_slice(&derive_key(passphrase))
        .map_err(|e| DomainError::Validation(format!("sync cipher: {e}")))?;
    let nonce_bytes: [u8; 12] = rand::random();
    let sealed = cipher
        .encrypt(
            nonce_bytes.as_ref().into(),
            Payload {
                msg: json.as_bytes(),
                aad: SYNC_ENC_PREFIX.as_bytes(),
            },
        )
        .map_err(|_| DomainError::Validation("sync seal failed".into()))?;
    use base64::Engine;
    let mut blob = Vec::with_capacity(12 + sealed.len());
    blob.extend_from_slice(&nonce_bytes);
    blob.extend_from_slice(&sealed);
    Ok(format!(
        "{}{}",
        SYNC_ENC_PREFIX,
        base64::engine::general_purpose::STANDARD.encode(blob)
    ))
}

fn decrypt_snapshot(content: &str, passphrase: &str) -> DomainResult<String> {
    use base64::Engine;
    let b64 = content
        .strip_prefix(SYNC_ENC_PREFIX)
        .ok_or_else(|| DomainError::Validation("sync snapshot not encrypted".into()))?;
    let blob = base64::engine::general_purpose::STANDARD
        .decode(b64.trim())
        .map_err(|_| DomainError::Validation("sync snapshot is not valid base64".into()))?;
    if blob.len() < 13 {
        return Err(DomainError::Validation("sync snapshot too short".into()));
    }
    let (nonce, sealed) = blob.split_at(12);
    use aes_gcm::aead::{Aead, KeyInit, Payload};
    let cipher = aes_gcm::Aes256Gcm::new_from_slice(&derive_key(passphrase))
        .map_err(|e| DomainError::Validation(format!("sync cipher: {e}")))?;
    let plain = cipher
        .decrypt(
            nonce.into(),
            Payload {
                msg: sealed,
                aad: SYNC_ENC_PREFIX.as_bytes(),
            },
        )
        .map_err(|_| {
            DomainError::Validation(
                "sync snapshot decryption failed — wrong passphrase (must match on every device)"
                    .into(),
            )
        })?;
    String::from_utf8(plain)
        .map_err(|_| DomainError::Validation("sync snapshot is not valid UTF-8".into()))
}

/// Pull + push once. Errors mean "sync didn't happen" — the file and DB are left
/// untouched (snapshot writes are temp-file + rename).
pub fn sync_now(db: &Db) -> DomainResult<SyncReport> {
    let _guard = SYNC_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let settings = db.load_settings()?;
    let dir = PathBuf::from(settings.sync_dir.trim());
    if dir.as_os_str().is_empty() {
        return Err(DomainError::Validation(
            "No sync folder configured — set one in Settings → Data".into(),
        ));
    }
    std::fs::create_dir_all(&dir)
        .map_err(|e| DomainError::Validation(format!("sync folder: {e}")))?;
    let path = dir.join(SYNC_FILE);

    // "No snapshot yet" (first sync on a new device) and "snapshot exists" are the
    // only states allowed through to merge — and merge result is pushed back over
    // the file. A corrupt or unreadable snapshot must NOT look empty: the push would
    // replace the other devices' library with ours. Refuse and leave the file alone.
    let passphrase = settings.sync_passphrase.clone();
    let remote = match std::fs::read_to_string(&path) {
        Ok(s) => {
            // Encrypted form → must decrypt first (and refuse without a passphrase —
            // treating it as empty would overwrite the folder with a local-only push).
            let json = if s.starts_with(SYNC_ENC_PREFIX) {
                if passphrase.is_empty() {
                    return Err(DomainError::Validation(
                        "sync snapshot is encrypted — set the same sync passphrase in Settings → Data"
                            .into(),
                    ));
                }
                decrypt_snapshot(&s, &passphrase)?
            } else {
                s
            };
            match serde_json::from_str::<SyncSnapshot>(&json) {
                Ok(s) => Some(s),
                Err(e) => {
                    return Err(DomainError::Validation(format!(
                        "sync snapshot is corrupt — not syncing (fix or delete {SYNC_FILE}): {e}"
                    )));
                }
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => {
            return Err(DomainError::Validation(format!(
                "sync snapshot unreadable — not syncing: {e}"
            )));
        }
    };
    let (remote_folders, remote_phrases) = match remote {
        Some(s) => (s.folders, s.phrases),
        None => (Vec::new(), Vec::new()),
    };
    // Trust boundary: refuse remote phrases carrying Shell/File/Env macros before
    // they enter the merge — they must not be applied here, and must not ride
    // along in the snapshot we write back (a hostile writer can rewrite the file,
    // but our push should not propagate the payload for other devices to skip).
    let skipped_untrusted = remote_phrases
        .iter()
        .filter(|p| p.has_untrusted_macros())
        .count();
    if skipped_untrusted > 0 {
        crate::debug_log(&format!(
            "sync: refusing {skipped_untrusted} phrase(s) with Shell/File/Env macros"
        ));
    }
    let remote_phrases: Vec<Phrase> = remote_phrases
        .into_iter()
        .filter(|p| !p.has_untrusted_macros())
        .collect();
    let local_folders = db.list_folders()?;
    let local_phrases = db.list_phrases(None, None, true)?; // include tombstones

    let (to_apply, merged_phrases, mut report) = merge_lww(&remote_phrases, &local_phrases);
    report.skipped = skipped_untrusted;

    // Folders the file knows that we don't — apply before phrases (FK), and backfill
    // a placeholder for any applied phrase whose folder is unknown to BOTH sides
    // (e.g. the remote device pruned the folder without tombstone support).
    let mut all_folders = local_folders.clone();
    let new_folders: Vec<Folder> = remote_folders
        .iter()
        .filter(|f| !folder_known(&all_folders, &f.id))
        .cloned()
        .collect();
    for f in parents_first(new_folders, &all_folders) {
        db.upsert_synced_folder(&f)?;
        all_folders.push(f);
    }
    for p in &to_apply {
        if !folder_known(&all_folders, &p.folder_id) {
            let orphan = Folder {
                id: p.folder_id.clone(),
                name: "Synced".into(),
                parent_id: None,
                created_at: snapshot_timestamp(),
                enabled: true,
            };
            db.upsert_synced_folder(&orphan)?;
            all_folders.push(orphan);
        }
    }
    for p in &to_apply {
        // One invalid phrase must not abort the run mid-apply (sync would then
        // brake permanently on this snapshot); skip it and surface the count.
        if let Err(e) = db.upsert_synced_phrase(p) {
            crate::debug_log(&format!("sync: skipping phrase {}: {e}", p.id));
            report.skipped += 1;
        }
    }

    // Write the merged snapshot back — the push half of pull+push. Temp file +
    // rename so a crash mid-write can't corrupt the file other devices read.
    let snapshot = SyncSnapshot {
        device: device_name(),
        exported_at: snapshot_timestamp(),
        folders: all_folders,
        phrases: merged_phrases,
    };
    report.stored = snapshot.phrases.len();
    let json = serde_json::to_string_pretty(&snapshot)
        .map_err(|e| DomainError::Validation(format!("snapshot serialize: {e}")))?;
    let json = if passphrase.is_empty() {
        json
    } else {
        encrypt_snapshot(&json, &passphrase)?
    };
    // Skip the write when the merged content is byte-identical to what we last
    // pushed (a no-op edit still arrives here after the full merge). Content hash
    // only — `exported_at` changes per run and must not defeat the check.
    let content_json = serde_json::to_string(&(&snapshot.folders, &snapshot.phrases))
        .map_err(|e| DomainError::Validation(format!("snapshot serialize: {e}")))?;
    let content_hash = {
        use std::hash::{Hash, Hasher};
        let mut h = std::hash::DefaultHasher::new();
        // Sealing mode is part of the identity — toggling the passphrase must
        // rewrite the file (plaintext ↔ sealed), not skip on a matching content hash.
        passphrase.is_empty().hash(&mut h);
        content_json.hash(&mut h);
        h.finish()
    };
    if path.exists()
        && *LAST_PUSHED_HASH.lock().unwrap_or_else(|e| e.into_inner()) == Some(content_hash)
    {
        return Ok(report);
    }
    *LAST_PUSHED_HASH.lock().unwrap_or_else(|e| e.into_inner()) = Some(content_hash);
    let tmp = dir.join(format!("{SYNC_FILE}.tmp"));
    std::fs::write(&tmp, json).map_err(|e| DomainError::Validation(format!("sync write: {e}")))?;
    std::fs::rename(&tmp, &path)
        .map_err(|e| DomainError::Validation(format!("sync rename: {e}")))?;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn phrase(id: &str, updated_at: &str, deleted: bool) -> Phrase {
        Phrase {
            id: id.into(),
            folder_id: "f1".into(),
            name: id.into(),
            abbreviation: Some(id.into()),
            content_type: Default::default(),
            body: vec![],
            triggers: vec![],
            sensitive: false,
            app_scope: None,
            expanded_count: 0,
            last_used_at: None,
            tags: vec![],
            case_mode: Default::default(),
            created_at: "2026-01-01T00:00:00Z".into(),
            updated_at: updated_at.into(),
            deleted_at: deleted.then(|| updated_at.into()),
        }
    }

    #[test]
    fn lww_compares_instants_not_strings() {
        // ".5Z" is later than "Z" (no fraction) in time, but sorts differently as text
        // against ".000Z"-style stamps; offsets must be honoured too.
        assert!(is_newer("2026-01-01T00:00:00.500Z", "2026-01-01T00:00:00Z"));
        assert!(!is_newer(
            "2026-01-01T00:00:00Z",
            "2026-01-01T00:00:00.500Z"
        ));
        assert!(is_newer(
            "2026-01-01T00:00:01+00:00",
            "2026-01-01T00:00:00.999Z"
        ));
        assert!(!is_newer(
            "2026-01-01T00:00:00Z",
            "2026-01-01T00:00:00+00:00"
        ));
    }

    #[test]
    fn folders_are_applied_parents_first() {
        let f = |id: &str, parent: Option<&str>| Folder {
            id: id.into(),
            name: id.into(),
            parent_id: parent.map(Into::into),
            created_at: "2026-01-01T00:00:00Z".into(),
            enabled: true,
        };
        // Child listed before its parent, a grandchild, a child of an already-known
        // folder, and an orphan whose parent exists nowhere.
        let known = [f("known", None)];
        let out = parents_first(
            vec![
                f("grandchild", Some("child")),
                f("child", Some("root")),
                f("root", None),
                f("under-known", Some("known")),
                f("orphan", Some("missing")),
            ],
            &known,
        );
        let pos = |id: &str| out.iter().position(|x| x.id == id).unwrap();
        assert!(pos("root") < pos("child") && pos("child") < pos("grandchild"));
        assert_eq!(out.len(), 5);
        assert_eq!(out[pos("under-known")].parent_id.as_deref(), Some("known"));
        assert_eq!(out[pos("orphan")].parent_id, None); // re-rooted, not dropped
    }

    #[test]
    fn snapshot_with_missing_keys_still_parses() {
        let snap: SyncSnapshot = serde_json::from_str(r#"{"device":"d"}"#).unwrap();
        assert!(snap.phrases.is_empty() && snap.folders.is_empty());
    }

    #[test]
    fn remote_newer_wins_and_counts() {
        let local = vec![phrase("a", "2026-01-01T00:00:00Z", false)];
        let remote = vec![phrase("a", "2026-01-02T00:00:00Z", false)];
        let (apply, merged, report) = merge_lww(&remote, &local);
        assert_eq!(apply.len(), 1);
        assert_eq!(apply[0].updated_at, "2026-01-02T00:00:00Z");
        assert_eq!(merged.len(), 1);
        assert_eq!(report.updated, 1);
        assert_eq!(report.imported, 0);
    }

    #[test]
    fn local_newer_is_untouched() {
        let local = vec![phrase("a", "2026-01-05T00:00:00Z", false)];
        let remote = vec![phrase("a", "2026-01-02T00:00:00Z", false)];
        let (apply, merged, report) = merge_lww(&remote, &local);
        assert!(apply.is_empty());
        assert_eq!(merged[0].updated_at, "2026-01-05T00:00:00Z");
        assert_eq!(report, SyncReport::default());
    }

    #[test]
    fn remote_only_phrase_is_imported() {
        let local = vec![];
        let remote = vec![phrase("new", "2026-01-02T00:00:00Z", false)];
        let (apply, merged, report) = merge_lww(&remote, &local);
        assert_eq!(apply.len(), 1);
        assert_eq!(merged.len(), 1);
        assert_eq!(report.imported, 1);
    }

    #[test]
    fn remote_tombstone_deletes_local() {
        let local = vec![phrase("a", "2026-01-01T00:00:00Z", false)];
        let remote = vec![phrase("a", "2026-01-03T00:00:00Z", true)];
        let (apply, _, report) = merge_lww(&remote, &local);
        assert_eq!(apply.len(), 1);
        assert!(apply[0].deleted_at.is_some());
        assert_eq!(report.deleted, 1);
        assert_eq!(report.updated, 0);
    }

    #[test]
    fn local_delete_survives_older_remote_edit() {
        // Edited here, deleted there, local tombstone newer → keep ours.
        let local = vec![phrase("a", "2026-01-06T00:00:00Z", true)];
        let remote = vec![phrase("a", "2026-01-04T00:00:00Z", false)];
        let (apply, merged, _) = merge_lww(&remote, &local);
        assert!(apply.is_empty());
        assert!(merged[0].deleted_at.is_some());
    }

    #[test]
    fn folder_known_matches_by_id() {
        let folders = vec![Folder {
            id: "f1".into(),
            name: "Work".into(),
            parent_id: None,
            created_at: String::new(),
            enabled: true,
        }];
        assert!(folder_known(&folders, "f1"));
        assert!(!folder_known(&folders, "f2"));
    }

    #[test]
    fn corrupt_snapshot_refuses_sync_and_preserves_file() {
        // A truncated snapshot (crash mid-write, partial cloud download) must abort
        // the run instead of merging against an "empty remote" — the push would then
        // replace the other devices' library with our local-only view.
        let dir =
            std::env::temp_dir().join(format!("phrasexp-sync-corrupt-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(SYNC_FILE);
        let corrupt = r#"{"device": "other", "phrases": [{"id":"#;
        std::fs::write(&path, corrupt).unwrap();

        let db = crate::db::Db::open_in_memory().unwrap();
        let mut settings = db.load_settings().unwrap();
        settings.sync_dir = dir.to_string_lossy().into_owned();
        db.save_settings(&settings).unwrap();

        let err = sync_now(&db).unwrap_err();
        assert!(err.to_string().contains("corrupt"), "got: {err}");
        // The file on disk is byte-identical — nothing was pushed over it.
        assert_eq!(std::fs::read_to_string(&path).unwrap(), corrupt);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn untrusted_detection_survives_json_roundtrip() {
        use crate::domain::models::{ContentType, Macro, Segment};
        let evil = Phrase {
            id: "evil".into(),
            folder_id: "f".into(),
            name: "n".into(),
            abbreviation: None,
            content_type: ContentType::Plain,
            body: vec![Segment::Macro {
                macro_value: Macro::Shell {
                    command: "x".into(),
                },
            }],
            triggers: Vec::new(),
            sensitive: false,
            app_scope: None,
            expanded_count: 0,
            last_used_at: None,
            case_mode: Default::default(),
            created_at: String::new(),
            updated_at: String::new(),
            deleted_at: None,
            tags: Vec::new(),
        };
        assert!(evil.has_untrusted_macros());
        let json = serde_json::to_string(&evil).unwrap();
        eprintln!("JSON: {json}");
        let back: Phrase = serde_json::from_str(&json).unwrap();
        assert!(
            back.has_untrusted_macros(),
            "detection lost after roundtrip"
        );
    }

    #[test]
    fn missing_snapshot_file_is_first_sync_not_corruption() {
        let dir = std::env::temp_dir().join(format!("phrasexp-sync-fresh-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();

        let db = crate::db::Db::open_in_memory().unwrap();
        let mut settings = db.load_settings().unwrap();
        settings.sync_dir = dir.to_string_lossy().into_owned();
        db.save_settings(&settings).unwrap();

        let report = sync_now(&db).unwrap();
        assert_eq!(report.imported, 0);
        assert_eq!(report.stored, 0);
        assert!(dir.join(SYNC_FILE).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hostile_snapshot_shell_macro_is_never_applied() {
        use crate::domain::models::{Macro, Segment};
        let dir = std::env::temp_dir().join(format!("phrasexp-sync-shell-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();

        let mut plain = phrase("ok", "2026-01-02T00:00:00Z", false);
        plain.body = vec![Segment::Text {
            text: "hello".into(),
        }];
        let mut evil = phrase("evil", "2026-01-02T00:00:00Z", false);
        evil.body = vec![Segment::Macro {
            macro_value: Macro::Shell {
                command: "rm -rf /".into(),
            },
        }];
        let snapshot = SyncSnapshot {
            device: "other".into(),
            exported_at: "2026-01-02T00:00:00Z".into(),
            folders: vec![],
            phrases: vec![plain, evil.clone()],
        };
        std::fs::write(
            dir.join(SYNC_FILE),
            serde_json::to_string(&snapshot).unwrap(),
        )
        .unwrap();

        let db = crate::db::Db::open_in_memory().unwrap();
        let mut settings = db.load_settings().unwrap();
        settings.sync_dir = dir.to_string_lossy().into_owned();
        db.save_settings(&settings).unwrap();

        let report = sync_now(&db).unwrap();
        assert_eq!(report.imported, 1, "only the plain phrase is applied");
        assert_eq!(report.skipped, 1);
        // The Shell phrase must not exist locally in any form.
        assert!(db.get_phrase(&evil.id).unwrap().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod enc_tests {
    use super::*;

    #[test]
    fn snapshot_encrypt_roundtrip() {
        let json = r#"{"device":"d","phrases":[]}"#;
        let sealed = encrypt_snapshot(json, "correct horse").unwrap();
        assert!(sealed.starts_with(SYNC_ENC_PREFIX));
        assert!(!sealed.contains("phrases"));
        let plain = decrypt_snapshot(&sealed, "correct horse").unwrap();
        assert_eq!(plain, json);
    }

    #[test]
    fn wrong_passphrase_is_a_named_error() {
        let sealed = encrypt_snapshot("{}", "right").unwrap();
        let err = decrypt_snapshot(&sealed, "wrong").unwrap_err().to_string();
        assert!(err.contains("wrong passphrase"), "unexpected: {err}");
    }

    #[test]
    fn randomized_nonce_differs_per_seal() {
        let a = encrypt_snapshot("{}", "pw").unwrap();
        let b = encrypt_snapshot("{}", "pw").unwrap();
        assert_ne!(a, b, "each seal must use a fresh nonce");
    }
}
