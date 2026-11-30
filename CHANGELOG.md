# Changelog

## 1.12.1 — 2026-11-30

Packaging release: a clean Linux `.deb` build of 1.12.0. No code changes.

## 1.12.0 — 2026-11-30

### Added
- **Non-US keyboard layouts work.** Abbreviations and spellcheck use the characters
  your layout produces: the system's translation on X11, macOS and Windows, and
  xkbcommon with your configured layout on Wayland (7.1).
- **Setup check** (Settings → About) lists what PhraseXp needs on Linux, gives the
  command that fixes each missing piece, and has a "Test typing" button (7.6).
- **Diagnostics view** (Settings → About) shows listener health, recent log lines
  and a "Copy report" button. The status bar and tray tooltip show when something
  is degraded (4.3, 4.4).
- **A warning when a second library exists**, after adding or removing the
  portable-mode marker (4.5).
- **AutoHotkey import** accepts hotstrings with options (`:*:btw::…`).

### Changed
- **Sync encryption uses a random salt per passphrase** (`PHRASEXP-ENC2`). Older
  snapshots still open. **Update every device that shares a sync folder:** older
  versions refuse the new format and never overwrite it (3.6).
- **`PHRASEXP_DEBUG=1` no longer logs what you type**; `PHRASEXP_DEBUG=2` does
  (3.9).

### Fixed
- Citations whose DOI contains `?`, `#` or `;` (3.7).

### Internal
- `commands.rs` and `repo.rs` are split by area (6.1, 6.2).
- Database migrations are numbered, transactional and tracked by `user_version`
  (6.2).
- Storage errors have their own `database` code (6.3).
- Testing:
  - Frontend component, store and module tests (42 → 59).
  - An end-to-end smoke test through tauri-driver runs in CI.
  - New AutoHotkey parser tests.

## 1.11.0 — 2026-11-30

Robustness, security and observability work from `docs/task-list-remediation.md`.

### Changed (behaviour)
- **Every expansion runs on a dedicated worker.** A slow macro (shell, `{cite}`,
  AI, a nested AI phrase) no longer freezes typing, spellcheck or hotkeys (2.1).
- **Clipboard history "Max entries = 0" now means "keep none"**; it used to mean
  unlimited (2.19).
- **Factory reset disconnects sync**, so the library isn't re-imported from the
  sync folder. The folder itself is left untouched (1.6).
- **Saving a phrase checks its abbreviation.** Literal abbreviations over 64 bytes
  and regex abbreviations that don't compile are rejected (2.13, 2.14).

### Added
- **Log file** at `<app data>/logs/phrasexp.log`, rotated at 1 MB (4.1).
- **Desktop notifications** for expansion, sync and keychain failures and for
  thread restarts, at most one a minute per kind (4.2).
- **"Never record from" list** for clipboard history. Copies a password manager
  marks as concealed are skipped automatically (2.18).
- **Folder deletions sync** between devices (1.13).

### Fixed
- Background threads restart after a crash, and the listener status reports
  degraded health (2.7). A crashed expansion can't leave keys swallowed (2.6), and
  echo suppression is capped at 1.5 s (2.5).
- The clipboard is restored after every paste, including failed ones, and images
  are kept. Leaving the AI flow with Esc hands the clipboard back (2.15–2.17).
- Sync:
  - Timestamps are compared as instants (1.14).
  - Folders are applied parents first (1.15).
  - One unreadable row no longer stalls sync (1.16).
- Database:
  - A crash while holding the database lock no longer breaks the database for the
    rest of the session (1.7).
  - Real migration errors stop startup with a message (1.5).
- Encrypt-at-rest toggle errors are reported, and the setting is reverted (1.9).
- Import: a folder that fails to create is replaced by the target folder (1.4).
- Shell and listener:
  - `{cursor}` works with `{delay}` after it (2.12).
  - The spellcheck undo can't fire long after a correction (2.11).
- evdev:
  - Devices are re-opened after suspend/resume (2.8).
  - Duplicate nodes are ignored (2.8).
- Quit waits for an in-flight expansion or sync (2.9).
- The "Never expand in" list now works on its own; it needed another feature to
  enable window-title polling.

### Security
- Strict content security policy for both windows (3.1).
- The AI key and sync passphrase are no longer sent to the webview (3.2).
- Image reads can't escape the images folder (3.3).
- Size limits: images 10 MB, imports 20 MB (3.4).

### CI
- `core/` is linted (0.2).
- Rust and frontend coverage are reported (0.3).
- Audit files are excluded from `git archive` (0.5).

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
