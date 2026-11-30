# Task List: Remediation v1.10.1 → v1.12

Companion to `remediation-plan-v1.11.md`. Item ids match its tables, so look there
for the background on each one. The list is ordered by release, then by dependency;
check items off as you go.

Effort: XS ≤ ½ day, S ≤ 2 days, M ~ a week.

Gates after every task:
- `cargo test`, `cargo clippy --all-targets -- -D warnings`, `npm test` and
  `npm run check` are all green.
- Bugs are fixed one commit per bug, each with a regression test that fails
  before the fix.
- The matching `AUDIT.md` checkbox is ticked in the same commit.

Paths are relative to `desktop/src-tauri/src/` unless noted.

---

## Release v1.10.1 — hotfix (~3 days)

Data-loss and freeze bugs only. Nothing structural.

- [x] **0.1** `release.yml`: run check, vitest, clippy and `cargo test` before the
  bundle step. Simplest route: make `ci.yml` reusable (`workflow_call`) and add
  `needs:` (XS).
  *Done when:* a tag on a red commit fails before building.
- [x] **1.1** `update_phrase` SQL writes `folder_id` (`db/repo.rs:686`); validate that
  the target folder exists (XS).
  *Test:* update with a new folder, then `get_phrase` returns the new folder.
- [x] **1.3** `delete_folder` with only deleted phrases inside: in one transaction,
  hard-delete those tombstones (or re-home them to Inbox), then delete the folder
  (`db/repo.rs:385-397`) (XS).
  *Test:* create, delete phrase, delete folder → Ok.
- [x] **1.8** Corrupt keychain key: never regenerate. Add a `CryptoState::KeyCorrupt`
  state, start encryption locked, and expose the state to Settings with an explicit
  "reset encrypted data" action (`db/crypto.rs:85-88`) (S).
  *Test:* replace the existing regenerate-on-corrupt test with corrupt → locked and
  the store left unchanged.
- [x] **1.11** Set `LAST_PUSHED_HASH` only after `rename` succeeds (`sync.rs:376-384`) (XS).
  *Test:* a failed write, then a second sync → the write is attempted again.
- [x] **1.12** Passphrase change re-keys the file:
  `sync_change_passphrase(old, new)` decrypts with old, merges, re-seals with new,
  and only then saves the setting. UI: disable "Seal" on empty input, and add an
  explicit "Remove encryption" (`commands.rs:816-821`, `sync.rs:269-276`,
  `desktop/src/lib/components/settings/DataPanel.svelte:149`) (S).
  *Test:* change the passphrase → the next sync succeeds and the file decrypts with
  the new one.
- [x] **1.17** Every sync path (manual, auto, startup) calls `after_library_change`
  when the report shows changes (`commands.rs:874`, `lib.rs:842`) (XS).
  *Test:* applying a remote tombstone removes the abbreviation from the index.
- [x] **2.3** Shell macro drains stdout on a reader thread while waiting, with the
  cap applied inside the reader (`domain/expand.rs:116-150`) (S).
  *Test:* `head -c 200000 /dev/zero | tr '\0' a` returns capped output, not a timeout.
- [x] **2.4** Shell macro: on Unix, spawn in its own process group, join the reader
  with the same deadline, and kill the whole group on timeout
  (`domain/expand.rs:138-153`) (S).
  *Test:* `sleep 30 & echo hi` returns `hi` in under 1 s.
- [x] **2.10** Carry the real delimiter key (Tab vs Return) through delayed mode and
  re-emit it through the active injector (`triggers/autotext/listen.rs:645-650`,
  `triggers/autotext/expand.rs:417-421`) (XS).
  *Test:* a Tab delimiter re-emits Tab.
- [x] Bump the version to 1.10.1, update the changelog (tag not pushed — owner cuts the release).

---

## Release v1.11 (~2 weeks)

### Phase 0 — CI & repo hygiene

- [x] **0.2** `android.yml`: `cargo clippy -D warnings` for `core/` (XS)
- [x] **0.3** Coverage reporting: `cargo llvm-cov` (Linux job) and
  `vitest --coverage`, report only (XS)
- [x] **0.4** Regenerate `desktop/package-lock.json` (its root version says 1.3.1) (XS)
- [x] **0.5** `.gitattributes` `export-ignore` for `AUDIT.md`, `.pipeline/`,
  `trash2review/` (XS)

### Phase 1 — Data integrity (remaining)

- [x] **1.2** `update_phrase` returns the `updated_at` it actually wrote
  (`db/repo.rs:698,703`) (XS)
- [x] **1.4** Import: propagate folder-creation errors, or fall back to the target
  folder and count it in the result (`commands.rs:1623-1630`) (XS)
- [x] **1.5** `run_migrations`: ignore only `duplicate column name` and fail startup
  with a named error on anything else (`db/repo.rs:260`) (XS)
- [x] **1.6** `reset_database`: run in a transaction, clear every user table
  including spellcheck/counters, and offer to clear or tombstone the sync file
  (`db/repo.rs:820-831`) (S)
- [x] **1.7** One `Db::conn()` helper that tolerates poisoning; replace all 46
  `conn.lock().unwrap()` (`db/repo.rs`) (S)
- [x] **1.9** Encrypt-at-rest toggle: migrate in a transaction, propagate errors,
  and revert the setting on failure (`commands.rs:2087-2093`) (S)
- [ ] **1.10** Key backup: export/import the key wrapped in a passphrase from
  Settings → Data (S). *Depends on the owner's decision on key-corruption UX.*
- [x] **1.13** Folder tombstones: add a migration for `folders.deleted_at`, use soft
  deletes, propagate them in sync, purge after 30 days (`sync.rs:313-318`,
  `db/repo.rs`) (M).
  *Test:* a folder deleted on A does not come back on A after syncing with B.
- [x] **1.14** LWW compares parsed `DateTime<Utc>`; normalise `now_iso()` to fixed
  milliseconds with a `Z` suffix (`sync.rs:94`, `domain/mod.rs:13`) (S).
  *Tests:* `.000` vs `.500`, an equal-timestamp tie, tombstone vs tombstone.
- [x] **1.15** Apply remote folders parents-first in topological order; reject
  cycles (`sync.rs:313-318`) (S).
  *Test:* a snapshot with the child listed before its parent applies cleanly.
- [x] **1.16** Validate the snapshot per row: skip and count bad phrases; reserve
  "corrupt" for JSON that doesn't parse (`sync.rs:280-287,337-343`) (S).
  *Test:* one bad `content_type` row → the others apply and `skipped = 1`.
- [x] **1.18** Replace `let _ = rebuild_index(..)` with logging, a `phrase-error`
  event and a degraded status flag (`commands.rs:55,806`) (XS)
- [x] **1.19** Two-device convergence test covering edit, delete, move, folder
  delete and a passphrase change (`sync.rs` tests) (S)

### Phase 2 — Expansion engine

- [x] **2.1** Expansion worker: the listener only matches and enqueues to a bounded
  channel, and the worker evaluates and injects. Remove `block_on` from
  `triggers/autotext/expand.rs:218,371` (M).
  *Test:* a phrase with `sleep 3` in a shell macro doesn't delay the next keystroke
  event being processed.
- [x] **2.2** *(superseded by 2.1 — `has_ai` removed)* If 2.1 slips: add `Phrase::may_block()` that recurses through Nested
  with a cycle guard and covers Shell, Cite and File (`triggers/autotext/expand.rs:32-36`)
  (S). *Otherwise close this as superseded by 2.1.*
- [x] **2.5** *(hard cap done; event counting not feasible — rdev can't tell echoes from real keys)* `quiet_clear`: put a hard 1.5 s overall deadline on it, and count
  expected synthetic events so real keys pass through once the count is reached
  (`triggers/autotext/expand.rs:454-463`, `triggers/autotext/listen.rs:478-489`) (M).
  *Test:* echoes that never stop still release within 1.5 s.
- [x] **2.6** An RAII guard clears `inj_flag` on drop, panics included (XS).
  *Test:* a panic in the worker → the flag is false afterwards.
- [x] **2.7** A `spawn_supervised(name, f)` helper that wraps a thread in
  `catch_unwind`, logs, restarts with backoff (at most 5 times) and updates a shared
  health struct. Convert every thread spawn (about 26) (M).
  *Test:* a panicking closure is restarted and its health shows the restart count.
- [x] **2.8** evdev: dedupe devices by `phys`/`uniq` and prune `opened` when a
  reader exits (`triggers/evdev_listen.rs:57-68,140-152`) (S)
- [x] **2.9** Tray Quit: set a shutdown flag, drain the worker and sync for up to
  2 s, then exit (`lib.rs:805`) (S)
- [x] **2.11** Stale-correction undo: clear `last_correction` on the next
  word/keystroke, and add a 5 s recency bound (`triggers/autotext/listen.rs:595-631`) (XS).
  *Test:* Left arrow after another word does nothing.
- [x] **2.12** Honour a trailing `{cursor}` at the end of the chunks
  (`triggers/inject.rs:398-425`) (XS)
- [x] **2.13** `validate()` rejects abbreviations longer than 64 characters with a
  clear message (`domain/models.rs`) (XS)
- [x] **2.14** Reject invalid regex abbreviations on save, and log them at index
  build (`triggers/autotext/index.rs:119`) (XS). *Test included.*
- [x] **2.15** `ClipboardGuard`: snapshot text and image, restore on `Drop`; use it
  in paste injection (`triggers/inject.rs:302-310`) (S).
  *Test:* a fake clipboard plus a failing paste → the clipboard is restored.
- [x] **2.16** Use `ClipboardGuard` in selection-AI capture (`lib.rs:243-246`) (XS)
- [x] **2.17** `ai_decide`: guard the replace/insert paths; Esc in AI mode calls
  `ai_decide(dismiss)` (`commands.rs:557-562`,
  `desktop/src/lib/components/popup/Popup.svelte:456-462`) (S)
- [x] **2.18** Clipboard history: honour password-manager "concealed" hints
  (`x-kde-passwordManagerHint`, `ExcludeClipboardContentFromMonitorProcessing`,
  `org.nspasteboard.ConcealedType`), add an app exclude list, and log capture
  failures (`triggers/clipboard.rs:24-56`) (M)
- [x] **2.19** `clipboard_max_entries = 0` means history is off; cap
  `spellcheck_learned` at 5,000 entries, evicting the least recently used
  (`db/repo.rs:772,1594`) (XS)

### Phase 3 — Security (first half)

- [x] **3.1** Set a strict CSP in `tauri.conf.json:36`; manually smoke-test both
  windows (main + popup), images, and AI streaming (S)
- [x] **3.2** `get_settings` returns `has_api_key` / `has_sync_passphrase` booleans,
  with set-only commands for the secrets; update the Settings UI
  (`commands.rs:2005-2007`) (S)
- [x] **3.3** `read_image`: `canonicalize()` both paths before `starts_with`
  (`commands.rs:231-239`) (XS). *Test:* a `..` path is rejected.
- [x] **3.4** Size caps: images 10 MB, imports 20 MB, rejected with a named error
  (`commands.rs:208` + importers) (XS)

### Phase 4 — Observability (first half)

- [x] **4.1** Add `tracing` + `tracing-appender` writing a rotating file log
  (3 × 1 MB) to the app-data dir. Route `debug_log`, every `eprintln!` (including
  `commands.rs:1966,1971`) and every best-effort `let _ =` error through it (M)
- [x] **4.2** OS notifications for expansion failure, key locked/corrupt, sync
  failure and listener restart; at most one per minute per kind (S)

- [x] Bump the version to 1.11.0, update the changelog (tag not pushed — owner cuts the release).

---

## Release v1.12 (~2–3 weeks)

### Phase 3 — Security (second half)

- [ ] **3.5** Sync with no passphrase: redact sensitive bodies by default, and
  prompt for a passphrase during first sync setup (`sync.rs:356-360`) (S).
  *Depends on the owner's decision.*
- [x] **3.6** `PHRASEXP-ENC2` format with a random 16-byte salt in the header; keep
  reading `ENC1` (`sync.rs:139-176`) (S). *Test:* ENC1 still decrypts.
- [x] **3.7** Percent-encode the DOI path segment (`domain/citation.rs:158`) (XS)
- [x] **3.8** Crypto status fails closed (`available: false`) on IPC error
  (`desktop/src/lib/components/settings/featuresPanel.svelte:14`) (XS)
- [x] **3.9** Document `PHRASEXP_DEBUG`, and redact typed buffers unless it is set
  to `2` (`lib.rs:110`) (XS)

### Phase 4 — Observability (second half)

- [x] **4.3** Settings → About → Diagnostics: listener health, injector backend,
  the last 200 log lines, and "Copy report" with secrets redacted (S)
- [x] **4.4** `autotext_status` reads supervisor health; the tray icon shows a
  degraded state (XS)
- [x] **4.5** *(warns + notifies with both paths; an interactive chooser would need a blocking startup dialog)* Portable mode: when a DB exists at the other location, ask which one
  to use (`lib.rs:142-155`) (S)

### Phase 5 — Test debt

- [x] AHK importer test suite (`commands.rs:1335`) (S)
- [x] Remove the duplicate `describe("argPromptFor")`
  (`desktop/src/lib/aiArgs.test.ts:58`) (XS)
- [x] *(Popup Esc paths + PhraseEditor folder payload done; PopupAiResult and ImportWizard not yet)* Add `@testing-library/svelte` and component tests for `Popup.svelte` (mode
  switching, Esc paths), `PopupAiResult`, `PhraseEditor` (folder change sends
  `folder_id`), `ImportWizard` (M)
- [x] Unit tests for `diff.ts`, `dates.ts`, the stores and `invoke.ts` (S)
- [x] *(plain WebDriver HTTP instead of WebdriverIO; launch + render + IPC + CSP; typing into another app not covered)* E2E smoke test: `tauri-driver` + WebdriverIO under Xvfb on the Linux CI job,
  covering launch, create phrase, and expansion into a text field (M)

### Phase 6 — Maintainability (start)

- [x] **6.1** Split `commands.rs` into `commands/{library,folders,ai,import,export,sync,settings,clipboard,system}.rs`
  and move the importers to `io/importers/` (pure move, one PR) (M)
- [x] **6.2** Split `repo.rs` by aggregate; move to numbered, transactional
  migrations in `db/schema.rs` tracked by `user_version` (M)
- [x] **6.3** Add a `DomainError::Database` variant; update the frontend error
  `code` handling (S)

### Phase 7 — First enhancements

- [x] **7.1** Keyboard-layout-aware capture: get the OS-translated character (XKB on
  Linux, `ToUnicodeEx` on Windows, `UCKeyTranslate` on macOS) instead of
  `key_to_char` (`triggers/autotext/listen.rs:306`); keep keycodes for hotkeys (M).
  *Test:* AZERTY/QWERTZ fixtures.
- [x] **7.6** Wayland setup wizard: detect the session type, check `/dev/uinput`
  permissions and `ydotoold`, show copy-paste fixes and a test-expansion button (S)

- [x] Bump the version to 1.12.0, update the changelog (tag not pushed — owner cuts the release).

---

## Backlog (v2.0, see plan Phase 6–7)

- [ ] **6.4** Split `Popup.svelte` per mode; split `DataPanel.svelte` into Sync,
  Backup and Stats panels
- [ ] **6.5** Replace `serde_yaml` and `meval`; bump `rusqlite`, `rand` 0.9,
  `pulldown-cmark`, `windows-sys`, TypeScript and Vite; `cargo update` for `nom`;
  evaluate replacing `rdev`
- [ ] **6.6** A `ListenerCtx` struct to replace the 23-argument `start()`
- [ ] **6.7** Refresh `feature-comparison.md`, the README roadmap, and the
  `HOW_TO_USE.md` macro reference
- [ ] **6.8** Review `trash2review/`: delete or restore each file, then remove the folder
- [ ] **7.2** Forms v2: date picker, defaults, remembered values, dropdown from a
  file, multi-line and required fields
- [ ] **7.3** Conditional macros (`{if}…{else}…{/if}`)
- [ ] **7.4** Snippet packs: a signed, versioned `.phrasepack`; import shows a diff;
  untrusted macros stay blocked
- [ ] **7.5** FTS5 full-text search (sensitive bodies excluded)
- [ ] **7.7** Ghost-text suggestions and abbreviation coaching, off by default
- [ ] **7.8** Rich HTML/RTF authoring, with a plain-text fallback
- [ ] **7.9** Locale-aware dates and numbers; i18n scaffold when there is demand
- [ ] **7.10** Performance: re-measure the baseline, XFixes/inotify instead of
  pollers, the 120 ms popup delay, a virtualised PhraseList
- [ ] **7.11** Accessibility pass 2: ARIA on 24 components, popup announcements,
  remove the 3 a11y-ignore suppressions
- [ ] **7.12** Empty and loading states for MacrosPage, FoldersPanel and ImportWizard
- [ ] **7.13** Android: invest in it (move the engine into `core/`) or archive it.
  *Owner decision.*

## Owner decisions (block the marked tasks)

- [ ] Key-corruption UX: is key backup (1.10) in the hotfix or in v1.11?
- [ ] Sync without a passphrase: redact sensitive bodies by default (3.5)?
- [ ] Android: invest or archive (7.13)?
- [ ] Teams: are snippet packs enough, or is a shared server in scope (7.4)?
