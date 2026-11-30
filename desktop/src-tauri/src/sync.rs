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
    device: String,
    exported_at: String,
    folders: Vec<Folder>,
    phrases: Vec<Phrase>,
    /// Folder tombstones, so a folder deleted on one device isn't re-created by the
    /// others. Absent in snapshots from older builds (they ignore it on read).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    deleted_folders: Vec<FolderTombstone>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
struct FolderTombstone {
    id: String,
    deleted_at: String,
}

/// Read form of the snapshot: rows stay raw JSON so one row this build can't parse
/// (a newer `content_type`, a hand edit) is skipped and preserved instead of making
/// the whole file "corrupt" and stalling sync until someone edits it by hand.
#[derive(Debug, Deserialize)]
struct RawSnapshot {
    folders: Vec<serde_json::Value>,
    phrases: Vec<serde_json::Value>,
    #[serde(default)]
    deleted_folders: Vec<FolderTombstone>,
}

/// Tombstones older than this are dropped: by then every active device has synced.
const FOLDER_TOMBSTONE_TTL_DAYS: i64 = 30;

/// Parse a snapshot row by row. Returns the parsed folders and phrases, plus the raw
/// phrase rows that didn't parse (written back untouched so a newer device's data
/// isn't destroyed by an older one) and how many rows were skipped.
fn parse_snapshot_rows(
    raw: RawSnapshot,
) -> (Vec<Folder>, Vec<Phrase>, Vec<serde_json::Value>, Vec<FolderTombstone>, usize) {
    let mut skipped = 0;
    let mut folders = Vec::new();
    for v in raw.folders {
        match serde_json::from_value::<Folder>(v) {
            Ok(f) => folders.push(f),
            Err(e) => {
                crate::debug_log(&format!("sync: skipping unreadable folder row: {e}"));
                skipped += 1;
            }
        }
    }
    let mut phrases = Vec::new();
    let mut opaque = Vec::new();
    for v in raw.phrases {
        match serde_json::from_value::<Phrase>(v.clone()) {
            Ok(p) => phrases.push(p),
            Err(e) => {
                crate::debug_log(&format!("sync: skipping unreadable phrase row: {e}"));
                skipped += 1;
                opaque.push(v);
            }
        }
    }
    (folders, phrases, opaque, raw.deleted_folders, skipped)
}

/// Order folders so every parent comes before its children (FK). A folder whose
/// parent is in neither `known` nor `pending` — or that sits in a cycle — is
/// re-rooted (`parent_id = None`) rather than failing the whole sync.
fn order_folders_parents_first(pending: Vec<Folder>, known: &[Folder]) -> Vec<Folder> {
    let mut placed: std::collections::HashSet<String> = known.iter().map(|f| f.id.clone()).collect();
    let mut out = Vec::with_capacity(pending.len());
    let mut rest = pending;
    loop {
        let before = rest.len();
        let (ready, waiting): (Vec<Folder>, Vec<Folder>) = rest
            .into_iter()
            .partition(|f| f.parent_id.as_ref().is_none_or(|p| placed.contains(p)));
        for f in ready {
            placed.insert(f.id.clone());
            out.push(f);
        }
        rest = waiting;
        if rest.is_empty() {
            break;
        }
        if rest.len() == before {
            // No progress: missing parent or cycle. Re-root one and keep going.
            let mut f = rest.remove(0);
            f.parent_id = None;
            placed.insert(f.id.clone());
            out.push(f);
        }
    }
    out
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
    #[derive(Deserialize)]
    struct Header {
        device: String,
        exported_at: String,
        phrases: Vec<serde_json::Value>,
    }
    match serde_json::from_str::<Header>(&s) {
        Ok(h) => SnapshotHeader {
            device: Some(h.device),
            exported_at: Some(h.exported_at),
            phrase_count: Some(h.phrases.len()),
        },
        Err(_) => missing(),
    }
}

/// Merge remote against local, last-writer-wins per phrase on `updated_at`
/// (compared as parsed instants — see `ts_newer`; ties keep the local copy). Returns the phrases that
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
                if crate::domain::ts_newer(&r.updated_at, &l.updated_at) {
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

/// True while a sync run holds the lock (used to delay Quit until the write lands).
pub fn is_running() -> bool {
    matches!(SYNC_LOCK.try_lock(), Err(std::sync::TryLockError::WouldBlock))
}

/// Content hash of the last snapshot we wrote (folders+phrases only; see the
/// skip-write check in `sync_now`). None until this process pushes once — a fresh
/// process always writes once so the file can't be stale vs an external edit.
static LAST_PUSHED_HASH: std::sync::Mutex<Option<u64>> = std::sync::Mutex::new(None);

// -- Snapshot encryption (3.1, 3.6) ------------------------------------------ //
// A passphrase-set snapshot is sealed with AES-256-GCM under a PBKDF2-HMAC-SHA256
// key (600k iterations). File forms:
//   `PHRASEXP-ENC2:<base64(salt16 ‖ nonce12 ‖ ciphertext)>` — written now; random
//     salt per passphrase, so one precomputed dictionary can't attack every user.
//   `PHRASEXP-ENC1:<base64(nonce12 ‖ ciphertext)>` — legacy, fixed app-wide salt;
//     still read, rewritten as ENC2 on the next push.
// The prefix is the AEAD associated data. Legacy plaintext snapshots still read; a
// device without the passphrase refuses an encrypted snapshot rather than treating
// it as empty (which would overwrite the folder with a local-only library).

const SYNC_ENC_PREFIX: &str = "PHRASEXP-ENC2:";
const SYNC_ENC1_PREFIX: &str = "PHRASEXP-ENC1:";
const SYNC_ENC1_SALT: &[u8] = b"phrasexp-sync-v1";
const SYNC_SALT_LEN: usize = 16;
const SYNC_KDF_ITERS: u32 = 600_000;

/// True for any encrypted snapshot form.
fn is_sealed(content: &str) -> bool {
    content.starts_with(SYNC_ENC_PREFIX) || content.starts_with(SYNC_ENC1_PREFIX)
}

/// Derived key cache: PBKDF2 at 600k iterations costs ~half a second, too much for
/// every auto-sync. One entry: (hash of passphrase, salt, key). Re-sealing reuses the
/// cached salt, so the key is derived once per passphrase, not once per write.
struct CachedKey {
    pass_hash: u64,
    salt: Vec<u8>,
    key: [u8; 32],
}
static DERIVED_KEY: std::sync::Mutex<Option<CachedKey>> = std::sync::Mutex::new(None);

fn pass_hash(passphrase: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::hash::DefaultHasher::new();
    passphrase.hash(&mut h);
    h.finish()
}

fn derive_key(passphrase: &str, salt: &[u8]) -> [u8; 32] {
    let ph = pass_hash(passphrase);
    if let Ok(g) = DERIVED_KEY.lock() {
        if let Some(c) = g.as_ref().filter(|c| c.pass_hash == ph && c.salt == salt) {
            return c.key;
        }
    }
    let mut key = [0u8; 32];
    pbkdf2::pbkdf2_hmac::<sha2::Sha256>(passphrase.as_bytes(), salt, SYNC_KDF_ITERS, &mut key);
    if let Ok(mut g) = DERIVED_KEY.lock() {
        *g = Some(CachedKey { pass_hash: ph, salt: salt.to_vec(), key });
    }
    key
}

/// Salt for a new seal: the cached one for this passphrase (no re-derive), or fresh.
fn seal_salt(passphrase: &str) -> Vec<u8> {
    let ph = pass_hash(passphrase);
    if let Ok(g) = DERIVED_KEY.lock() {
        if let Some(c) = g.as_ref().filter(|c| c.pass_hash == ph && c.salt.len() == SYNC_SALT_LEN) {
            return c.salt.clone();
        }
    }
    rand::random::<[u8; SYNC_SALT_LEN]>().to_vec()
}

fn encrypt_snapshot(json: &str, passphrase: &str) -> DomainResult<String> {
    use aes_gcm::aead::{Aead, KeyInit, Payload};
    let salt = seal_salt(passphrase);
    let cipher = aes_gcm::Aes256Gcm::new_from_slice(&derive_key(passphrase, &salt))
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
    let mut blob = Vec::with_capacity(SYNC_SALT_LEN + 12 + sealed.len());
    blob.extend_from_slice(&salt);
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
    let (prefix, b64, salt_len) = if let Some(b) = content.strip_prefix(SYNC_ENC_PREFIX) {
        (SYNC_ENC_PREFIX, b, SYNC_SALT_LEN)
    } else if let Some(b) = content.strip_prefix(SYNC_ENC1_PREFIX) {
        (SYNC_ENC1_PREFIX, b, 0)
    } else {
        return Err(DomainError::Validation("sync snapshot not encrypted".into()));
    };
    let blob = base64::engine::general_purpose::STANDARD
        .decode(b64.trim())
        .map_err(|_| DomainError::Validation("sync snapshot is not valid base64".into()))?;
    if blob.len() < salt_len + 13 {
        return Err(DomainError::Validation("sync snapshot too short".into()));
    }
    let (salt, rest) = blob.split_at(salt_len);
    let salt = if salt_len == 0 { SYNC_ENC1_SALT } else { salt };
    let (nonce, sealed) = rest.split_at(12);
    use aes_gcm::aead::{Aead, KeyInit, Payload};
    let cipher = aes_gcm::Aes256Gcm::new_from_slice(&derive_key(passphrase, salt))
        .map_err(|e| DomainError::Validation(format!("sync cipher: {e}")))?;
    let plain = cipher
        .decrypt(
            nonce.into(),
            Payload {
                msg: sealed,
                aad: prefix.as_bytes(),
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
    sync_locked(db, &[])
}

/// Change the snapshot passphrase *and* re-seal the existing file under it. Saving only
/// the setting used to break sync permanently: the next run tried to open the file
/// sealed with the old passphrase using the new one. The file is read with whichever
/// of {new, old} opens it (new covers joining a folder another device already sealed),
/// then written back under `new`. On any failure the old setting is restored.
/// `new == ""` removes encryption (the next write is plaintext).
pub fn change_passphrase(db: &Db, new: &str) -> DomainResult<Option<SyncReport>> {
    let _guard = SYNC_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut settings = db.load_settings()?;
    let old = std::mem::replace(&mut settings.sync_passphrase, new.to_string());
    if old == new {
        return Ok(None);
    }
    db.save_settings(&settings)?;
    // No folder configured → nothing to re-seal yet.
    if settings.sync_dir.trim().is_empty() {
        return Ok(None);
    }
    match sync_locked(db, &[new, &old]) {
        Ok(r) => Ok(Some(r)),
        Err(e) => {
            settings.sync_passphrase = old;
            db.save_settings(&settings)?;
            Err(e)
        }
    }
}

/// One sync run; caller holds `SYNC_LOCK`. `read_with` lists passphrases to try when
/// opening an encrypted snapshot (empty → the configured one).
fn sync_locked(db: &Db, read_with: &[&str]) -> DomainResult<SyncReport> {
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
            let json = if is_sealed(&s) {
                let candidates: Vec<&str> = if read_with.is_empty() {
                    vec![passphrase.as_str()]
                } else {
                    read_with.to_vec()
                };
                let candidates: Vec<&str> = candidates.into_iter().filter(|p| !p.is_empty()).collect();
                if candidates.is_empty() {
                    return Err(DomainError::Validation(
                        "sync snapshot is encrypted — set the same sync passphrase in Settings → Data"
                            .into(),
                    ));
                }
                let mut opened = None;
                let mut last_err = None;
                for pw in candidates {
                    match decrypt_snapshot(&s, pw) {
                        Ok(j) => {
                            opened = Some(j);
                            break;
                        }
                        Err(e) => last_err = Some(e),
                    }
                }
                match opened {
                    Some(j) => j,
                    None => return Err(last_err.expect("at least one candidate tried")),
                }
            } else {
                s
            };
            match serde_json::from_str::<RawSnapshot>(&json) {
                Ok(s) => Some(s),
                Err(e) => {
                    return Err(DomainError::Validation(format!(
                        "sync snapshot is corrupt — not syncing (fix or delete {SYNC_FILE}): {e}"
                    )));
                }
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => {
            return Err(DomainError::Validation(format!(
                "sync snapshot unreadable — not syncing: {e}"
            )));
        }
    };
    let (remote_folders, remote_phrases, opaque_phrases, remote_tombs, unreadable) = match remote {
        Some(raw) => parse_snapshot_rows(raw),
        None => (Vec::new(), Vec::new(), Vec::new(), Vec::new(), 0),
    };
    // Trust boundary: refuse remote phrases carrying Shell/File/Env macros before
    // they enter the merge — they must not be applied here, and must not ride
    // along in the snapshot we write back (a hostile writer can rewrite the file,
    // but our push should not propagate the payload for other devices to skip).
    let skipped_untrusted = remote_phrases.iter().filter(|p| p.has_untrusted_macros()).count();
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
    report.skipped = skipped_untrusted + unreadable;

    // Folders. A remote folder we deleted here stays deleted — unless a live phrase
    // we're about to apply lives in it (someone kept using it), which resurrects it.
    let local_tombs: std::collections::HashMap<String, String> =
        db.list_folder_tombstones()?.into_iter().collect();
    let live_target = |id: &str| to_apply.iter().any(|p| p.deleted_at.is_none() && p.folder_id == id);
    let mut all_folders = local_folders.clone();
    let mut new_folders = Vec::new();
    for f in &remote_folders {
        if folder_known(&all_folders, &f.id) || new_folders.iter().any(|n: &Folder| n.id == f.id) {
            continue;
        }
        if local_tombs.contains_key(&f.id) && !live_target(&f.id) {
            continue;
        }
        new_folders.push(f.clone());
    }
    // Parents before children (FK); cycles/missing parents are re-rooted.
    for f in order_folders_parents_first(new_folders, &all_folders) {
        db.upsert_synced_folder(&f)?;
        db.clear_folder_tombstone(&f.id)?;
        all_folders.push(f);
    }
    // Backfill a placeholder for any applied *live* phrase whose folder is unknown to
    // both sides. Tombstoned phrases of a deleted folder don't need a home here.
    for p in &to_apply {
        if p.deleted_at.is_none() && !folder_known(&all_folders, &p.folder_id) {
            let orphan = Folder {
                id: p.folder_id.clone(),
                name: "Synced".into(),
                parent_id: None,
                created_at: snapshot_timestamp(),
                enabled: true,
            };
            db.upsert_synced_folder(&orphan)?;
            db.clear_folder_tombstone(&orphan.id)?;
            all_folders.push(orphan);
        }
    }
    for p in &to_apply {
        if !folder_known(&all_folders, &p.folder_id) {
            continue; // tombstone of a phrase in a folder deleted everywhere
        }
        // One invalid phrase must not abort the run mid-apply (sync would then
        // brake permanently on this snapshot); skip it and surface the count.
        if let Err(e) = db.upsert_synced_phrase(p) {
            crate::debug_log(&format!("sync: skipping phrase {}: {e}", p.id));
            report.skipped += 1;
        }
    }
    // Remote folder deletions: apply when the folder is now empty here; a folder that
    // still has live phrases or subfolders here wins (it stays, and is pushed back).
    for t in &remote_tombs {
        if folder_known(&all_folders, &t.id) && !local_tombs.contains_key(&t.id) {
            // Err = not empty here → keep it.
            if let Ok(true) = db.delete_folder(&t.id) {
                all_folders.retain(|f| f.id != t.id);
            }
        }
    }
    db.add_folder_tombstones(
        &remote_tombs
            .iter()
            .filter(|t| !folder_known(&all_folders, &t.id))
            .map(|t| (t.id.clone(), t.deleted_at.clone()))
            .collect::<Vec<_>>(),
    )?;
    let cutoff = (chrono::Utc::now() - chrono::Duration::days(FOLDER_TOMBSTONE_TTL_DAYS))
        .to_rfc3339_opts(chrono::SecondsFormat::Micros, true);
    db.purge_folder_tombstones(&cutoff)?;
    let mut deleted_folders: Vec<FolderTombstone> = db
        .list_folder_tombstones()?
        .into_iter()
        .filter(|(id, _)| !folder_known(&all_folders, id))
        .map(|(id, deleted_at)| FolderTombstone { id, deleted_at })
        .collect();
    deleted_folders.sort_by(|a, b| a.id.cmp(&b.id));

    // Write the merged snapshot back — the push half of pull+push. Temp file +
    // rename so a crash mid-write can't corrupt the file other devices read.
    let snapshot = SyncSnapshot {
        device: device_name(),
        exported_at: snapshot_timestamp(),
        folders: all_folders,
        phrases: merged_phrases,
        deleted_folders,
    };
    // Rows this build couldn't read ride along untouched (unless we now hold a
    // parsed copy with the same id).
    let known_ids: std::collections::HashSet<&str> =
        snapshot.phrases.iter().map(|p| p.id.as_str()).collect();
    let opaque_phrases: Vec<serde_json::Value> = opaque_phrases
        .into_iter()
        .filter(|v| v.get("id").and_then(|i| i.as_str()).is_none_or(|i| !known_ids.contains(i)))
        .collect();
    report.stored = snapshot.phrases.len() + opaque_phrases.len();
    let mut value = serde_json::to_value(&snapshot)
        .map_err(|e| DomainError::Validation(format!("snapshot serialize: {e}")))?;
    if let Some(arr) = value.get_mut("phrases").and_then(|v| v.as_array_mut()) {
        arr.extend(opaque_phrases.iter().cloned());
    }
    let json = serde_json::to_string_pretty(&value)
        .map_err(|e| DomainError::Validation(format!("snapshot serialize: {e}")))?;
    let json = if passphrase.is_empty() {
        json
    } else {
        encrypt_snapshot(&json, &passphrase)?
    };
    // Skip the write when the merged content is byte-identical to what we last
    // pushed (a no-op edit still arrives here after the full merge). Content hash
    // only — `exported_at` changes per run and must not defeat the check.
    let content_json = serde_json::to_string(&(
        &snapshot.folders,
        &snapshot.phrases,
        &snapshot.deleted_folders,
        &opaque_phrases,
    ))
        .map_err(|e| DomainError::Validation(format!("snapshot serialize: {e}")))?;
    let content_hash = {
        use std::hash::{Hash, Hasher};
        let mut h = std::hash::DefaultHasher::new();
        // Sealing mode is part of the identity — toggling the passphrase must
        // rewrite the file (plaintext ↔ sealed), not skip on a matching content hash.
        passphrase.hash(&mut h);
        content_json.hash(&mut h);
        h.finish()
    };
    if path.exists() && *LAST_PUSHED_HASH.lock().unwrap_or_else(|e| e.into_inner()) == Some(content_hash)
    {
        return Ok(report);
    }
    let tmp = dir.join(format!("{SYNC_FILE}.tmp"));
    std::fs::write(&tmp, json).map_err(|e| DomainError::Validation(format!("sync write: {e}")))?;
    std::fs::rename(&tmp, &path)
        .map_err(|e| DomainError::Validation(format!("sync rename: {e}")))?;
    // Record only once the file is really on disk: recording before the write made one
    // failed write turn every later unchanged sync into a silent no-op.
    *LAST_PUSHED_HASH.lock().unwrap_or_else(|e| e.into_inner()) = Some(content_hash);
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
    fn lww_tie_keeps_local_and_mixed_formats_compare_as_instants() {
        let local = vec![phrase("a", "2026-01-01T00:00:00.000Z", false)];
        let tie = vec![phrase("a", "2026-01-01T00:00:00+00:00", false)];
        let (apply, _, report) = merge_lww(&tie, &local);
        assert!(apply.is_empty(), "equal instants: local wins");
        assert_eq!(report, SyncReport::default());

        // .500 is newer than .000 even though the text sorts the other way.
        let newer = vec![phrase("a", "2026-01-01T00:00:00.500+00:00", false)];
        let (apply, _, report) = merge_lww(&newer, &local);
        assert_eq!(apply.len(), 1);
        assert_eq!(report.updated, 1);
    }

    #[test]
    fn tombstone_meeting_tombstone_applies_newer_without_counting() {
        let local = vec![phrase("a", "2026-01-01T00:00:00Z", true)];
        let remote = vec![phrase("a", "2026-01-02T00:00:00Z", true)];
        let (apply, merged, report) = merge_lww(&remote, &local);
        assert_eq!(apply.len(), 1);
        assert_eq!(merged[0].updated_at, "2026-01-02T00:00:00Z");
        assert_eq!((report.deleted, report.updated, report.imported), (0, 0, 0));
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

    fn temp_sync_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "phrasexp-sync-{tag}-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// In-memory DB with folder `f1`, one phrase `id`, and `dir` as its sync folder.
    fn seeded_db(dir: &std::path::Path, id: &str) -> Db {
        use crate::domain::models::Segment;
        let db = Db::open_in_memory().unwrap();
        db.create_folder(&Folder {
            id: "f1".into(),
            name: "F".into(),
            parent_id: None,
            created_at: "2026-01-01T00:00:00Z".into(),
            enabled: true,
        })
        .unwrap();
        let mut p = phrase(id, "2026-01-01T00:00:00Z", false);
        p.body = vec![Segment::Text { text: format!("body-{id}") }];
        db.create_phrase(&p).unwrap();
        let mut settings = db.load_settings().unwrap();
        settings.sync_dir = dir.to_string_lossy().into_owned();
        db.save_settings(&settings).unwrap();
        db
    }

    fn folder(id: &str, parent: Option<&str>) -> Folder {
        Folder {
            id: id.into(),
            name: id.into(),
            parent_id: parent.map(Into::into),
            created_at: "2026-01-01T00:00:00Z".into(),
            enabled: true,
        }
    }

    fn text_phrase(id: &str, folder_id: &str) -> Phrase {
        let mut p = phrase(id, "2026-01-01T00:00:00Z", false);
        p.folder_id = folder_id.into();
        p.body = vec![crate::domain::models::Segment::Text { text: id.into() }];
        p
    }

    fn sync_db(dir: &std::path::Path) -> Db {
        let db = Db::open_in_memory().unwrap();
        let mut s = db.load_settings().unwrap();
        s.sync_dir = dir.to_string_lossy().into_owned();
        db.save_settings(&s).unwrap();
        db
    }

    #[test]
    fn parents_first_ordering_handles_children_cycles_and_missing_parents() {
        let ordered = order_folders_parents_first(
            vec![
                folder("child", Some("parent")),
                folder("parent", None),
                folder("x", Some("y")),
                folder("y", Some("x")),
                folder("lost", Some("nowhere")),
            ],
            &[],
        );
        let pos = |id: &str| ordered.iter().position(|f| f.id == id).unwrap();
        assert!(pos("parent") < pos("child"));
        assert_eq!(ordered.len(), 5);
        // Every folder's parent is placed before it (or it was re-rooted).
        for (i, f) in ordered.iter().enumerate() {
            if let Some(p) = &f.parent_id {
                assert!(ordered[..i].iter().any(|g| &g.id == p), "{} before parent", f.id);
            }
        }
    }

    #[test]
    fn snapshot_with_child_folder_listed_first_applies() {
        let dir = temp_sync_dir("fk");
        let snapshot = SyncSnapshot {
            device: "other".into(),
            exported_at: "2026-01-02T00:00:00Z".into(),
            folders: vec![folder("kid", Some("dad")), folder("dad", None)],
            phrases: vec![text_phrase("p-kid", "kid")],
            deleted_folders: vec![],
        };
        std::fs::write(dir.join(SYNC_FILE), serde_json::to_string(&snapshot).unwrap()).unwrap();
        let db = sync_db(&dir);
        let report = sync_now(&db).unwrap();
        assert_eq!(report.imported, 1);
        assert_eq!(db.list_folders().unwrap().len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn one_unreadable_row_is_skipped_and_preserved() {
        let dir = temp_sync_dir("badrow");
        let good = serde_json::to_value(text_phrase("good", "f1")).unwrap();
        let mut bad = serde_json::to_value(text_phrase("future", "f1")).unwrap();
        bad["content_type"] = serde_json::json!("hologram");
        let file = serde_json::json!({
            "device": "newer-build",
            "exported_at": "2026-01-02T00:00:00Z",
            "folders": [serde_json::to_value(folder("f1", None)).unwrap()],
            "phrases": [good, bad],
        });
        std::fs::write(dir.join(SYNC_FILE), file.to_string()).unwrap();
        let db = sync_db(&dir);
        let report = sync_now(&db).unwrap();
        assert_eq!((report.imported, report.skipped), (1, 1));
        let back = std::fs::read_to_string(dir.join(SYNC_FILE)).unwrap();
        assert!(back.contains("hologram"), "newer device's row must survive our push");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn two_devices_converge_on_edit_delete_move_and_folder_delete() {
        let dir = temp_sync_dir("converge");
        let a = sync_db(&dir);
        let b = sync_db(&dir);
        a.create_folder(&folder("inbox", None)).unwrap();
        a.create_folder(&folder("old", None)).unwrap();
        a.create_phrase(&text_phrase("keep", "inbox")).unwrap();
        a.create_phrase(&text_phrase("gone", "inbox")).unwrap();
        a.create_phrase(&text_phrase("mover", "old")).unwrap();
        sync_now(&a).unwrap();
        sync_now(&b).unwrap();
        assert_eq!(b.list_phrases(None, None, false).unwrap().len(), 3);

        // On A: edit, delete, move "mover" out of "old", delete "old".
        let mut keep = a.get_phrase("keep").unwrap().unwrap();
        keep.name = "edited".into();
        a.update_phrase(&keep).unwrap();
        a.soft_delete_phrase("gone").unwrap();
        let mut mover = a.get_phrase("mover").unwrap().unwrap();
        mover.folder_id = "inbox".into();
        a.update_phrase(&mover).unwrap();
        assert!(a.delete_folder("old").unwrap());
        sync_now(&a).unwrap();

        // B pulls; then both sync again in rotation — nothing comes back.
        sync_now(&b).unwrap();
        sync_now(&a).unwrap();
        sync_now(&b).unwrap();
        for db in [&a, &b] {
            let live = db.list_phrases(None, None, false).unwrap();
            let names: std::collections::BTreeSet<_> = live.iter().map(|p| p.name.as_str()).collect();
            assert_eq!(names, ["edited", "mover"].into_iter().collect());
            assert!(live.iter().all(|p| p.folder_id == "inbox"));
            let folders: Vec<_> = db.list_folders().unwrap().into_iter().map(|f| f.id).collect();
            assert_eq!(folders, vec!["inbox".to_string()], "deleted folder resurrected");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn failed_write_is_retried_on_the_next_unchanged_sync() {
        let dir = temp_sync_dir("retry");
        let db = seeded_db(&dir, "retry-a");
        sync_now(&db).unwrap();
        // Local change, then make the temp-file write fail once.
        let mut p = phrase("retry-b", "2026-01-01T00:00:00Z", false);
        p.body = vec![crate::domain::models::Segment::Text { text: "b".into() }];
        db.create_phrase(&p).unwrap();
        let tmp = dir.join(format!("{SYNC_FILE}.tmp"));
        std::fs::create_dir_all(&tmp).unwrap();
        assert!(sync_now(&db).is_err());
        std::fs::remove_dir_all(&tmp).unwrap();
        // Same content as the failed run → must still be written this time.
        sync_now(&db).unwrap();
        let on_disk = std::fs::read_to_string(dir.join(SYNC_FILE)).unwrap();
        assert!(on_disk.contains("retry-b"), "failed push was never retried");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn changing_the_passphrase_reseals_the_file() {
        let dir = temp_sync_dir("rekey");
        let db = seeded_db(&dir, "rekey-a");
        change_passphrase(&db, "old-pass").unwrap();
        let sealed = std::fs::read_to_string(dir.join(SYNC_FILE)).unwrap();
        assert!(decrypt_snapshot(&sealed, "old-pass").is_ok());

        change_passphrase(&db, "new-pass").unwrap();
        let resealed = std::fs::read_to_string(dir.join(SYNC_FILE)).unwrap();
        assert!(decrypt_snapshot(&resealed, "new-pass").is_ok());
        assert!(decrypt_snapshot(&resealed, "old-pass").is_err());
        sync_now(&db).expect("sync keeps working after a passphrase change");

        // Removing encryption writes plaintext.
        change_passphrase(&db, "").unwrap();
        let plain = std::fs::read_to_string(dir.join(SYNC_FILE)).unwrap();
        assert!(!is_sealed(&plain));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn joining_a_sealed_folder_with_its_passphrase_imports() {
        let dir = temp_sync_dir("join");
        let a = seeded_db(&dir, "join-a");
        change_passphrase(&a, "shared").unwrap();

        let b = Db::open_in_memory().unwrap();
        let mut s = b.load_settings().unwrap();
        s.sync_dir = dir.to_string_lossy().into_owned();
        b.save_settings(&s).unwrap();
        assert!(sync_now(&b).is_err(), "sealed file without passphrase must refuse");
        let report = change_passphrase(&b, "shared").unwrap().unwrap();
        assert_eq!(report.imported, 1);

        // A wrong passphrase is refused and the setting rolls back.
        let c = seeded_db(&dir, "join-c");
        assert!(change_passphrase(&c, "wrong").is_err());
        assert_eq!(c.load_settings().unwrap().sync_passphrase, "");
        let _ = std::fs::remove_dir_all(&dir);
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
        body: vec![Segment::Macro { macro_value: Macro::Shell { command: "x".into() } }],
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
    assert!(back.has_untrusted_macros(), "detection lost after roundtrip");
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
        plain.body = vec![Segment::Text { text: "hello".into() }];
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
            deleted_folders: vec![],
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
    fn legacy_enc1_snapshots_still_decrypt_and_enc2_salts_differ_per_passphrase() {
        use aes_gcm::aead::{Aead, KeyInit, Payload};
        use base64::Engine;
        // Build an ENC1 blob the way 1.10 did (fixed salt, nonce ‖ ct).
        let mut key = [0u8; 32];
        pbkdf2::pbkdf2_hmac::<sha2::Sha256>(b"old", SYNC_ENC1_SALT, SYNC_KDF_ITERS, &mut key);
        let nonce = [7u8; 12];
        let ct = aes_gcm::Aes256Gcm::new_from_slice(&key)
            .unwrap()
            .encrypt(nonce.as_ref().into(), Payload { msg: b"{\"x\":1}", aad: SYNC_ENC1_PREFIX.as_bytes() })
            .unwrap();
        let mut blob = nonce.to_vec();
        blob.extend(ct);
        let enc1 = format!("{SYNC_ENC1_PREFIX}{}", base64::engine::general_purpose::STANDARD.encode(blob));
        assert!(is_sealed(&enc1));
        assert_eq!(decrypt_snapshot(&enc1, "old").unwrap(), "{\"x\":1}");

        // ENC2: a different passphrase gets a different salt.
        let salt_of = |s: &str| {
            let b = base64::engine::general_purpose::STANDARD
                .decode(s.strip_prefix(SYNC_ENC_PREFIX).unwrap())
                .unwrap();
            b[..SYNC_SALT_LEN].to_vec()
        };
        let a = encrypt_snapshot("{}", "pass-a").unwrap();
        let b = encrypt_snapshot("{}", "pass-b").unwrap();
        assert_ne!(salt_of(&a), salt_of(&b));
        assert_eq!(decrypt_snapshot(&a, "pass-a").unwrap(), "{}");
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
