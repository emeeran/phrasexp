# Changelog

## 1.10.1 — 2026-11-30 (hotfix)

Data-loss and freeze fixes from `docs/task-list-remediation.md`.

### Fixed
- **Folder moves are saved.** Moving a phrase to another folder in the editor looked
  successful, but the folder was never written to the database (1.1, 1.2).
- **Deleting an emptied folder works.** It used to fail with a database
  foreign-key error when the folder still held deleted phrases (1.3).
- **A damaged encryption key is never overwritten.** Encrypted data is locked and a
  banner explains how to recover; replacing the key is now an explicit, confirmed
  action. Editing a locked phrase is refused so its ciphertext can't be lost (1.8).
  The encryption status in Settings now fails closed (3.8).
- **Sync retries a failed write.** One failed write used to make every later
  unchanged sync silently skip writing (1.11).
- **Changing the sync passphrase re-seals the snapshot.** Before, sync stopped
  working permanently after a passphrase change. "Seal" is disabled when the field
  is empty; removing encryption is a separate, confirmed button (1.12).
- **Phrases changed by background sync take effect immediately.** Auto and startup
  sync now rebuild the abbreviation index, like manual sync (1.17).
- **Shell macros no longer hang.** Large output (over 64 KB) and commands that
  start a background process (`cmd &`) used to block expansion. Output is now
  capped, and a timeout kills the whole process group (2.3, 2.4).
- **A Tab delimiter is re-typed as Tab.** Delayed mode used to send Return, which
  could submit forms. It now goes through ydotool on Wayland (2.10).

### CI
- Tag releases run the full check and test suite before building bundles (0.1).
- `package-lock.json` version fields corrected (0.4).
