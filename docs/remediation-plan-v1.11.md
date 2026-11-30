# Remediation & Enhancement Plan — v1.11 → v2.0

Drafted 2026-11-30 against `main` @ `3afad5b` (v1.10.0).
Baseline: `cargo test` 203 passed / 0 failed / 2 ignored. Builds once the Tauri
system libs from `ci.yml` are installed.

Sources:
- `AUDIT.md` (2026-11-21, v1.7). Every open item was re-checked against v1.10, and
  only 2 have since been fixed (`ydotool` exit status, `spawn_sync` coalescing).
- A fresh code review, which found 10 new bugs (marked **NEW** below).
- The open items in `docs/task-list.md`, `docs/backlog-resolution-plan.md`,
  `docs/feature-comparison.md` and `trash2review/docs/task-list.md`.

Paths are relative to `desktop/src-tauri/src/` unless noted. Each item lists the
change and the test that proves it; "regression test" means a unit test that fails
before the fix.

---

## Phase 0 — Gates first (½ day)

Make CI catch breakage before any fix lands, so later phases can't regress quietly.

| # | Item | Change |
|---|---|---|
| 0.1 | Release path runs no tests | `.github/workflows/release.yml`: add `npm run check`, `npm test`, `cargo clippy --all-targets -D warnings`, `cargo test` before the build step (or `needs:` a reusable `ci.yml` job via `workflow_call`). |
| 0.2 | `core/` not linted | `android.yml`: add `cargo clippy -D warnings` for `core/`. |
| 0.3 | Coverage | Add `cargo llvm-cov` (Linux job only) and `vitest --coverage`; report only at first, no gate. |
| 0.4 | Stale lockfile | Regenerate `desktop/package-lock.json` (root says 1.3.1, package says 1.10.0). |
| 0.5 | Pipeline artifacts ship in releases | `.gitattributes` `export-ignore` for `AUDIT.md`, `.pipeline/`, `trash2review/`. |

---

## Phase 1 — Data integrity (P0, ~3–4 days)

These bugs silently lose, corrupt or resurrect user data. Fix them first, one
commit each, each with a regression test.

### 1A. Library storage

| # | Bug | Location | Fix |
|---|---|---|---|
| 1.1 | **Folder move from the editor never saved**: the UI shows the move, the DB keeps the old folder | `db/repo.rs:686` `update_phrase` | Add `folder_id=?N` to the UPDATE; validate that the folder exists. Test: update with a new folder → `get_phrase` shows it. |
| 1.2 | `update_phrase` returns the old `updated_at` | `db/repo.rs:698,703` | Compute `now` once, write it, set it on the returned struct. |
| 1.3 | **NEW: `delete_folder` fails with an FK error** when the folder holds only deleted phrases | `db/repo.rs:385-397` | In one transaction, hard-delete (or re-home to Inbox) the tombstoned phrases, then delete the folder. Test: create, delete phrase, delete folder → Ok. |
| 1.4 | Folder creation errors swallowed during import → phrases point at a missing folder | `commands.rs:1623-1630` | Propagate the error, or fall back to the target folder and count it in the report. |
| 1.5 | `run_migrations` ignores every `ALTER` error | `db/repo.rs:260` | Ignore only `duplicate column name`; fail startup with a named error on anything else. |
| 1.6 | `reset_database` is not atomic, leaves spellcheck/counters, and the next sync resurrects everything | `db/repo.rs:820-831` | Wrap in a transaction; clear every user table; write tombstones, or offer "also clear the sync file". |
| 1.7 | DB `conn.lock().unwrap()` (46 sites): one panic poisons the DB for the whole process | `db/repo.rs` | One `fn conn(&self)` helper using `unwrap_or_else(PoisonError::into_inner)`; replace all sites. |

### 1B. Encryption at rest

| # | Bug | Location | Fix |
|---|---|---|---|
| 1.8 | **Corrupt keychain key silently regenerated**: every `enc1:` row (sensitive bodies, AI key, sync passphrase) becomes unreadable for good | `db/crypto.rs:85-88` | Return a `KeyCorrupt` state and never overwrite. Start with encryption *locked*, surface it in Settings, offer "restore key from backup / reset encrypted data" as an explicit user action. Flip the existing test that asserts regeneration. |
| 1.9 | Encrypt/decrypt-at-rest toggle migration errors swallowed → mixed library, success toast | `commands.rs:2087-2093` | Run in a transaction, propagate the error, and revert the setting on failure. |
| 1.10 | Key backup | — | Add an export/import of the key, wrapped in a passphrase, to Settings → Data. This makes 1.8 recoverable. |

### 1C. Sync

| # | Bug | Location | Fix |
|---|---|---|---|
| 1.11 | **NEW: "already pushed" hash recorded before the write**: one failed write makes every later sync a silent no-op | `sync.rs:376-384` | Set `LAST_PUSHED_HASH` only after `rename` succeeds. Test: inject a write failure → the next sync retries. |
| 1.12 | **NEW: changing the passphrase breaks sync for good** (old file can't be decrypted, no re-key); an empty "Seal" silently clears the passphrase | `commands.rs:816-821`, `sync.rs:269-276`, `DataPanel.svelte:149` | `sync_change_passphrase(old, new)`: decrypt with old, merge, re-encrypt with new, then save the setting. UI: require explicit "Remove encryption"; disable Seal on empty input. |
| 1.13 | **NEW: deleted folders come back** (no folder tombstones) | `sync.rs:313-318` | Add `deleted_at` to folders (migration), propagate like phrase tombstones, purge after N days. |
| 1.14 | LWW compares RFC-3339 *strings* with variable precision | `sync.rs:94`, `domain/mod.rs:13` | Parse to `DateTime<Utc>` for comparison; normalise `now_iso()` to fixed millis + `Z`. Tests: `.000` vs `.500`, tie behaviour, tombstone vs tombstone. |
| 1.15 | Child folder upserted before its parent → FK abort | `sync.rs:313-318` | Sort remote folders parents-first (topological order); detect cycles. |
| 1.16 | One schema-bad phrase rejects the whole snapshot as "corrupt" | `sync.rs:280-287,337-343` | Deserialize phrases as `serde_json::Value`, validate each one, skip and count bad rows; keep "corrupt" for unparseable JSON only. |
| 1.17 | **NEW: auto/startup sync never rebuilds the abbreviation index**: deleted phrases keep expanding, new ones don't fire | `commands.rs:874`, `lib.rs:842` | Call `after_library_change` (index rebuild + phrase-cache invalidation) whenever `report` shows changes, on every sync path. |
| 1.18 | `let _ = rebuild_index(..)` → stale index after a "successful" save | `commands.rs:55,806` | Log and emit `phrase-error`; keep the old index but mark status degraded. |
| 1.19 | Two-device round-trip test missing | `sync.rs` tests | A↔B convergence test: edit, delete, move, folder delete, passphrase. |

---

## Phase 2 — Expansion engine robustness (P0/P1, ~4–5 days)

The headline failure, "I typed my abbreviation and nothing happened (or the app
froze)", comes from this phase's items.

### 2A. Nothing slow on the key-listener thread

| # | Bug | Location | Fix |
|---|---|---|---|
| 2.1 | Shell, Cite and Nested→AI macros run *synchronously on the listener thread* (`block_on`) | `triggers/autotext/expand.rs:218,371` | Every expansion goes to a dedicated expansion worker (bounded channel). The listener only detects matches and enqueues. This removes the `has_ai` special case entirely. |
| 2.2 | `has_ai` checks only the top-level body | `triggers/autotext/expand.rs:32-36` | Superseded by 2.1. If 2.1 slips, add `Phrase::may_block()` that recurses through Nested (with cycle guard) and includes Shell/Cite/File. |
| 2.3 | **NEW: shell stdout read only after exit** → any output over ~64 KB deadlocks until the timeout; `SHELL_OUTPUT_CAP` is dead code | `domain/expand.rs:116-150` | Drain stdout on a reader thread while waiting; cap inside the reader. Test: `yes \| head -c 200000` returns truncated output, not a timeout. |
| 2.4 | **NEW: backgrounded grandchild (`cmd &`) holds the pipe open** → the read blocks forever | `domain/expand.rs:138-153` | The reader thread from 2.3 is joined with the same deadline. On Unix spawn in its own process group (`process_group(0)`) and kill the group on timeout. Test: `sleep 30 & echo hi` returns `hi` in < 1 s. |

### 2B. Echo suppression and listener lifecycle

| # | Bug | Location | Fix |
|---|---|---|---|
| 2.5 | `quiet_clear` phase 2 unbounded; user keys refresh the echo timer → typing swallowed indefinitely | `triggers/autotext/expand.rs:454-463`, `listen.rs:478-489` | Hard overall deadline (e.g. 1.5 s). Count expected synthetic events (we know how many we inject) instead of a timing heuristic. Pass through real keys once the count is reached. |
| 2.6 | `inj_flag` stuck `true` forever if the worker panics between set and clear | `expand.rs` | An RAII guard that clears the flag on drop. |
| 2.7 | No `catch_unwind` at any of ~26 thread spawns; dead listener still reports `running: true` | `lib.rs`, `triggers/*` | `spawn_supervised(name, f)` helper: catch_unwind, log, restart with backoff (max N), and update a shared health struct read by `autotext_status`. |
| 2.8 | evdev: duplicate nodes double-deliver; `opened` never pruned after suspend/resume | `triggers/evdev_listen.rs:57-68,140-152` | Dedupe by device `phys`/`uniq`; prune `opened` when a reader thread exits. |
| 2.9 | Tray Quit is a bare `exit(0)` mid-injection | `lib.rs:805` | Set a shutdown flag, wait ≤ 2 s for the expansion worker and sync to drain, then exit. |

### 2C. Correctness of what gets typed

| # | Bug | Location | Fix |
|---|---|---|---|
| 2.10 | **NEW: Tab delimiter retyped as Return** in delayed mode (submits forms) | `listen.rs:645-650`, `expand.rs:417-421` | Carry the actual delimiter key through; re-emit it via the active injector (not raw enigo) so ydotool works. |
| 2.11 | Stale-correction undo: Left arrow long after a correction backspaces arbitrary text | `listen.rs:595-631` | Clear `last_correction` on any subsequent word/keystroke, plus a 5 s recency bound. |
| 2.12 | Trailing `{cursor}` with no following text ignored | `triggers/inject.rs:398-425` | Handle `cursor_pending` at end of chunks (move left 0 → no-op is fine, but caret placement after the final text must work). |
| 2.13 | Abbreviations > 64 chars can never fire | `listen.rs:23`, `models.rs` | Add the limit to `validate()` with a clear message. |
| 2.14 | Invalid regex abbreviations dropped silently | `triggers/autotext/index.rs:119` | Validate on save (reject); log at index build; add a test. |

### 2D. Clipboard safety

| # | Bug | Location | Fix |
|---|---|---|---|
| 2.15 | Clipboard not restored when `paste()` errors; only text is saved (images destroyed) | `triggers/inject.rs:302-310` | A `ClipboardGuard` that snapshots text + image and restores on `Drop`, so every path is covered. |
| 2.16 | Selection-AI: `copy_selection` failure returns after `clear()` without restore | `lib.rs:243-246` | Use the same `ClipboardGuard`. |
| 2.17 | **NEW: `ai_decide` replace/insert `?`-return before `restore_clipboard`; Esc in AI mode strands the selection and old clipboard** | `commands.rs:557-562`, `Popup.svelte:456-462` | Guard on the Rust side; Esc calls `ai_decide(dismiss)`, which restores. |
| 2.18 | Clipboard history captures password-manager copies; capture failures silent | `triggers/clipboard.rs:24-56` | Honour `x-kde-passwordManagerHint` / `ExcludeClipboardContentFromMonitorProcessing` / `org.nspasteboard.ConcealedType`; add an app exclude list (reuse `autotext_exclude_apps` UI); log failures. |
| 2.19 | `clipboard_max_entries = 0` = unbounded; `spellcheck_learned` unbounded | `db/repo.rs:772,1594` | 0 means "off"; cap learned words (e.g. 5 000, LRU). |

---

## Phase 3 — Security hardening (P1, ~2 days)

| # | Item | Location | Fix |
|---|---|---|---|
| 3.1 | `csp: null` | `tauri.conf.json:36` | Strict CSP: `default-src 'self'; img-src 'self' asset: data:; style-src 'self' 'unsafe-inline'; connect-src ipc: http://ipc.localhost`. Verify both windows still work. |
| 3.2 | `get_settings` sends the decrypted AI key **and sync passphrase** to the webview | `commands.rs:2005-2007` | Return `has_api_key: bool` / `has_sync_passphrase: bool`; set-only commands for secrets. |
| 3.3 | `read_image` path traversal (`images/../../x.png`) | `commands.rs:231-239` | `canonicalize()` both sides before `starts_with`. Test with `..`. |
| 3.4 | No size caps on `save_image` / import payloads | `commands.rs:208`, importers | e.g. 10 MB image, 20 MB import; reject with a named error. |
| 3.5 | Sync snapshot is plaintext by default (sensitive bodies included) | `sync.rs:356-360` | When no passphrase is set, write sensitive phrases' bodies as redacted (or skip them) unless the user opts in; prompt for a passphrase on first sync setup. |
| 3.6 | PBKDF2 uses a fixed app-wide salt | `sync.rs:139-176` | `ENC2` format: random 16-byte salt in the header; keep reading `ENC1`. |
| 3.7 | DOI unencoded in Crossref URL | `domain/citation.rs:158` | Percent-encode the path segment. |
| 3.8 | Features panel crypto status fails *open* | `desktop/src/lib/components/settings/featuresPanel.svelte:14` | Default to `available: false` on IPC error. |
| 3.9 | `PHRASEXP_DEBUG` logs typed buffers, undocumented | `lib.rs:110` | Document it; redact the buffer contents unless `PHRASEXP_DEBUG=2`. |

---

## Phase 4 — Observability (P1, ~2 days)

The app lives in the tray, so today every error goes to stderr nobody sees.

| # | Item | Change |
|---|---|---|
| 4.1 | Persistent log | Route `debug_log`, every `eprintln!` (incl. `grab_keyboard` at `commands.rs:1966,1971`) and every `let _ =` best-effort error through one `log` facade → rotating file in the app-data dir (`tracing` + `tracing-appender`, 3 × 1 MB). Info level always on, debug opt-in. |
| 4.2 | Errors users actually see | OS notification (Tauri notification plugin) for: expansion failure, keychain locked/corrupt (1.8), sync failure, listener restart (2.7). Throttle to 1/min per kind. |
| 4.3 | Diagnostics view | Settings → About → "Diagnostics": listener health, injector backend, last 200 log lines, "Copy report" button (with secrets redacted). |
| 4.4 | Honest status | `autotext_status` reads the supervisor health struct from 2.7; tray icon shows a degraded state. |
| 4.5 | Portable-mode marker removal moves the DB silently | `lib.rs:142-155`: detect a DB at the other location and ask which one to use. |

---

## Phase 5 — Test debt & code hygiene (P2, ~3 days, can run alongside 3–4)

- **Rust:**
  - AHK importer suite (`commands.rs:1335`).
  - Sync tie/tombstone/round-trip tests (1.14, 1.19).
  - Regex-index test (2.14).
  - Clipboard-guard tests behind a fake clipboard trait.
- **Frontend:**
  - Add `@testing-library/svelte`.
  - Component tests for `Popup.svelte` (mode switching, Esc paths), `PopupAiResult`, `PhraseEditor` (folder change → payload carries `folder_id`), `ImportWizard`.
  - Unit tests for `diff.ts`, `dates.ts`, stores, `invoke.ts`.
- Remove the duplicate `describe("argPromptFor")` (`desktop/src/lib/aiArgs.test.ts:58`).
- **E2E smoke:** `tauri-driver` + WebdriverIO on Linux CI under Xvfb. Launch, create phrase, expand into a text field (xdotool), assert. One happy path is enough to start.

---

## Phase 6 — Maintainability (P2, ~1 week, incremental)

| # | Item | Change |
|---|---|---|
| 6.1 | `commands.rs` (2.5 k lines, 60 commands) | Split into `commands/{library,folders,ai,import,export,sync,settings,clipboard,system}.rs`; importers → `io/importers/*.rs` with per-format tests. Pure move, no behaviour change, one PR. |
| 6.2 | `repo.rs` (2.9 k lines) | Split by aggregate (`phrases`, `folders`, `settings`, `clipboard`, `stats`, `spellcheck`); move schema + migrations to `db/schema.rs` with numbered, transactional migrations (`user_version`). |
| 6.3 | `DomainError::Database` variant | Stop flattening SQL errors into `Validation` (deferred in AUDIT). Do it alongside 6.2. |
| 6.4 | Large Svelte components | Split `Popup.svelte` (725) per mode; `DataPanel.svelte` → `SyncPanel`, `BackupPanel`, `StatsPanel`. |
| 6.5 | Unmaintained/old deps | Replace `serde_yaml` (→ `serde_yml` or `serde-saphyr`) and `meval` (→ `evalexpr`). Bump `rusqlite`, `rand` 0.9, `pulldown-cmark`, `windows-sys`, TypeScript, Vite. Evaluate `rdev` replacement (see 7.1). `cargo update` for the `nom` future-incompat. |
| 6.6 | 23-arg listener `start()` | A `ListenerCtx` struct; do it while touching 2.1/2.7. |
| 6.7 | Docs drift | Refresh `feature-comparison.md` (says v1.4.1 and "JSON-only export"), README roadmap, `HOW_TO_USE.md` macro reference (uuid, counter, shell, image, cite, env, file); update `AUDIT.md` checkboxes as items close. |
| 6.8 | `trash2review/` | Human review pass: delete or restore each parked file, then remove the folder. |

---

## Phase 7 — Enhancements (roadmap, ranked by value ÷ effort)

| Rank | Feature | Why | Effort | Notes |
|---|---|---|---|---|
| 1 | **Keyboard-layout-aware capture** | `key_to_char` (`listen.rs:306`) is US-QWERTY only: AZERTY/QWERTZ/Dvorak users get broken abbreviations and spellcheck | M | Use the OS-translated char (rdev `event.name` / XKB `xkb_state_key_get_utf8`, `ToUnicodeEx` on Windows, `UCKeyTranslate` on macOS); keep keycodes for hotkeys. |
| 2 | **Forms v2** | Biggest gap vs PhraseExpress: date picker, defaults, "remember last value", dropdown from file/CSV, multi-line, required fields | M | Extend `InputKind`; render in the existing form popup. |
| 3 | **Conditional macros** | `{if field == "x"}…{else}…{/if}` on form values / app context / date | M | Evaluate in `domain/expand.rs`; no general scripting language. |
| 4 | **Snippet packs** | Serverless answer to team libraries: export a folder as a signed, versioned `.phrasepack`; import shows a diff; untrusted macros stay blocked (reuses `has_untrusted_macros`) | M | Optional "subscribe to a pack in the sync folder" for teams on Syncthing/git. |
| 5 | **FTS5 full-text search** (`task-list.md` 3.7) | Body-text search for big libraries; also speeds the popup | S–M | Contentless FTS5 table maintained by triggers; sensitive bodies excluded. |
| 6 | **Wayland setup wizard** (W2) | ydotool/uinput setup is the top install hurdle on Ubuntu 24 | S | Detect session type, check `/dev/uinput` perms and `ydotoold`, give copy-paste fixes and a test-expansion button. |
| 7 | **Inline suggestions / ghost text** | "You typed the full text of phrase X — its abbreviation is `;sig`" coaching, then optional prefix autocomplete | M | Off by default; reuses the abbreviation index. |
| 8 | **Rich HTML/RTF authoring** | `ContentType::Html` exists but the editor doesn't expose it; formatted email signatures are a core use case | M–L | Paste as HTML + plain-text fallback on the clipboard. |
| 9 | **Locale-aware dates & i18n scaffold** | Dates use one `toLocaleString`; strings inline | M | Start with date/number locale (cheap); extract strings to `svelte-i18n` only when non-English demand appears (per backlog plan). |
| 10 | **Performance follow-ups** (`task-list.md`) | Remaining items: re-measure baseline, replace pollers with XFixes/inotify, remove fixed 120 ms popup delay, virtualised PhraseList, drop `block_on` in `expand_chunks_with_clip` | S each | 2.1 covers part of this. |
| 11 | **Accessibility pass 2** | 24 components without ARIA, incl. all popup modes, MacroFields, TriggerFields, HotkeyInput; 3 a11y-ignore suppressions | M | Screen-reader announcements for popup mode changes; focus traps; label every input. |
| 12 | **Empty/loading states** | MacrosPage, FoldersPanel, ImportWizard have none | S | Reuse `EmptyState`/`Skeleton`. |
| 13 | **Android IME** | `core/` is a 35-line JNI spike; IME has no engine | L | Product decision first: commit (move `domain`/`db`/`autotext` into `core/` per `scope-android-ime.md`) or archive. |

Deliberately **not** proposed: plagiarism/AI-detection (conflicts with local-first,
per `feature-comparison.md`) and mouse/program automation (scope creep beyond a text
expander).

---

## Sequencing & releases

| Release | Contents | Est. |
|---|---|---|
| **v1.10.1** (hotfix) | 0.1, 1.1, 1.3, 1.8, 1.11, 1.12, 1.17, 2.3, 2.4, 2.10 | ~3 days |
| **v1.11** | rest of Phase 0–2, 3.1–3.4, 4.1–4.2 | ~2 weeks |
| **v1.12** | rest of Phase 3–5, 6.1–6.3, 7.1, 7.6 | ~2–3 weeks |
| **v2.0** | Phase 6 remainder, 7.2–7.5, 7.11 | ~4–6 weeks |

Rules for every item: one commit per fix with its regression test; clippy
`-D warnings` and both test suites green; tick the matching `AUDIT.md` box in the
same commit.

## Decisions needed from the owner

1. **Key corruption UX (1.8):** lock the encrypted data and offer reset, or also add key backup (1.10) in the hotfix?
2. **Sync without a passphrase (3.5):** redact sensitive bodies by default (safer, but they then don't sync) or keep the current behaviour with a stronger warning?
3. **Android (7.13):** invest or archive `core/` + `android/`?
4. **Team features:** are snippet packs (7.4) enough, or is a real shared-library server in scope?
