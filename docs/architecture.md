# PhraseXp Architecture

**Version covered:** PhraseXp 1.10.2

This document describes how PhraseXp is put together: the process model, the
runtime data flow from a keystroke to an injected expansion, the storage layer,
and the platform-specific integration points. It is intended for contributors
and for anyone debugging behavior that the user manual cannot explain.

---

## 1. System at a glance

PhraseXp is a single native process hosting two webviews:

```text
┌─────────────────────────────────────────────────────────────────────┐
│ Tauri 2 process                                                     │
│                                                                     │
│  ┌──────────────────────┐        ┌──────────────────────────────┐   │
│  │ main webview         │        │ popup webview                │   │
│  │ Svelte 5 SPA         │        │ Svelte 5 SPA (same bundle)   │   │
│  │ library, settings,   │        │ search / inputs / chooser /  │   │
│  │ AI, clipboard, macros│        │ spellcheck offer / AI result │   │
│  └──────────┬───────────┘        └──────────────┬───────────────┘   │
│             │  Tauri IPC (invoke + events)      │                   │
│  ┌──────────▼───────────────────────────────────▼───────────────┐   │
│  │ Rust core                                                    │   │
│  │  commands  │ AppState │ Db │ triggers │ sync │ crypto │ AI   │   │
│  └──────┬──────────┬──────────────┬───────────────┬─────────────┘   │
│         │          │              │               │                 │
│  ┌──────▼────┐ ┌───▼─────┐  ┌─────▼──────┐  ┌─────▼──────┐          │
│  │ SQLite    │ │ OS      │  │ key listener│  │ clipboard  │          │
│  │ (rusqlite)│ │ keychain│  │ rdev/evdev  │  │ poller     │          │
│  └───────────┘ └─────────┘  └─────┬───────┘  └────────────┘          │
│                                    │                                │
│                             ┌──────▼───────┐                        │
│                             │ injector     │                        │
│                             │ enigo/ydotool│                        │
│                             └──────────────┘                        │
└─────────────────────────────────────────────────────────────────────┘
```

The frontend is UI-only. Every privileged action — storage, clipboard,
keyboard listening, synthetic input, HTTP, filesystem, encryption — happens in
Rust and is reached through a Tauri command or an emitted event. There is no
HTTP server and no localhost API.

---

## 2. Repository layout

```text
phrasexp/
├── desktop/                     Tauri 2 desktop application (shipped product)
│   ├── src/                     Svelte 5 frontend
│   │   ├── routes/              SPA entry (+page.svelte branches on window label)
│   │   └── lib/
│   │       ├── components/      shell, library, editor, popup, settings, AI, macros
│   │       ├── stores/          Svelte 5 runes stores (app, phrases, folders, …)
│   │       ├── invoke.ts        typed wrappers over every Tauri command
│   │       ├── types.ts         TypeScript mirror of the Rust domain models
│   │       ├── macros.ts        macro catalogue and field descriptors
│   │       ├── fuzzy.ts         ranking used by the list and popup
│   │       └── aiArgs.ts        interactive `{token}` prompts and chips
│   └── src-tauri/
│       ├── src/
│       │   ├── lib.rs           builder, startup, tray, hotkeys, popup, selection-AI
│       │   ├── main.rs          binary entry
│       │   ├── commands.rs      all Tauri commands + import/export helpers
│       │   ├── hotkey.rs        shared hotkey-string grammar
│       │   ├── platform.rs      macOS permission / Secure Input probes
│       │   ├── sync.rs          file-based library sync
│       │   ├── db/              Db, repo (queries/migrations), crypto
│       │   ├── domain/          models, expansion engine, citation, errors
│       │   └── triggers/        autotext, injection, clipboard, AI, app context
│       ├── migrations/          base SQL schema (0001_init.sql)
│       └── capabilities/        Tauri capability grants
├── core/                        portable Rust core for the Android IME spike
├── android/                     Android IME (P0 spike, not shipped)
├── docs/                        this documentation set
└── scripts/, tools/             build and maintenance helpers
```

`core/` and `android/` are an experimental Android keyboard spike. They are
built by their own CI workflow and are not part of the desktop product.

---

## 3. Process and thread model

One OS process. Tauri owns the main/UI thread; the Rust core adds several
long-lived background threads:

| Thread | Started by | Responsibility |
|---|---|---|
| Tauri main thread | Tauri | Window/webview events, tray, global-shortcut callbacks, commands that must run on the main thread (`on_main`). |
| Key listener | `triggers::autotext::start` | Reads global key events, rebuilds typed characters, matches abbreviations, runs spellcheck, dispatches app chords. |
| Clipboard poller | `triggers::clipboard::start` | Polls the system clipboard every 1.5 s and stores new text. |
| App-context poller | `start_app_poller` | Queries the focused window title every 2.5 s, only while a scoped phrase or spellcheck exclusion needs it. |
| Library index init | `setup` | Builds the abbreviation index off the main thread after startup. |
| Startup sync | `setup` | Waits 3 s, then runs `sync_now` if a sync folder is configured. |
| Selection-AI capture | `start_selection_ai` | Waits for chord release, sends copy, reads the selection back, opens the popup. |
| AI streaming | Tauri async runtime | Streams provider responses and emits deltas. |

Shared state lives in `AppState`, managed by Tauri and accessed through
`State<'_, AppState>` in commands or `app.state::<AppState>()` elsewhere. It
holds the database handle, injector, abbreviation index, feature flags,
spellcheck state, hotkey registry, app-context cache, and the AI selection /
result slots. Locks are short-lived; no mutex guard is held across an `.await`.

Key listener details:

- On Linux the listener prefers a passive `evdev` reader (works with native
  Wayland applications) and falls back to `rdev`'s XRecord listener when no
  `/dev/input/event*` device can be opened.
- On Windows and macOS it uses `rdev`.
- Injected keystrokes are echo-suppressed with an "injecting" flag plus a
  timestamp so the expansion does not re-trigger the listener.
- The typed buffer is capped at 64 characters.

---

## 4. Startup sequence

`lib.rs::run` builds the app in this order:

1. **Plugins** — single-instance (a second launch focuses the first), opener,
   autostart, global shortcuts.
2. **Window events** — closing the main window hides it; the tray stays alive.
3. **`setup`**:
   1. Resolve the data directory (portable marker or OS app-data dir).
   2. Open SQLite and run migrations.
   3. Attach `Crypto`: load or create the data-encryption key in the OS
      keychain; if unavailable, encryption is inert and the app continues.
   4. Load settings and apply `start_minimized`.
   5. Build runtime flags (autotext, spellcheck, clipboard limits, AI, etc.).
   6. Choose the injector (`EnigoInjector`, or `YdotoolInjector` on Wayland).
   7. Start the key listener with an initially empty abbreviation index.
   8. Start the clipboard poller and app-context poller.
   9. `app.manage(AppState { … })`.
   10. Register the popup hotkey, selection-AI hotkey, repeat-output chord, and
       per-phrase hotkeys.
   11. Build the abbreviation index on a background thread, then recompute
       whether app polling is needed.
   12. Build the tray (Show / Quit).
   13. Reconcile the OS autostart registration with the saved setting.
   14. Spawn the delayed startup sync.
4. **Command registration** — every command in `commands.rs` is listed in
   `generate_handler!`.

Because the index starts empty, there is a sub-second window after launch where
autotext does not expand yet while the library is decrypted and indexed.

---

## 5. Frontend

### 5.1 Entry and routing

`src/routes/+page.svelte` checks `getCurrentWindow().label`:

- `popup` → renders `components/popup/Popup.svelte` and imports no shell code.
- anything else → renders `components/shell/AppShell.svelte`.

The main shell is a single-page app with five flat destinations (`library`,
`clipboard`, `macros`, `ai`, `settings`) remembered in `localStorage`. There is
no URL router.

### 5.2 State

Svelte 5 runes stores under `src/lib/stores/`:

| Store | Holds |
|---|---|
| `app.svelte.ts` | Route, current editing session, modal kind, cross-cutting UI state. |
| `phrases.svelte.ts` | Phrase list, filters, sort, loading/error state. |
| `folders.svelte.ts` | Folder tree and counts. |
| `settings.svelte.ts` | Draft and saved settings. |
| `clipboard.svelte.ts` | Clipboard history. |
| `status.svelte.ts` | Autotext listener status and event counters. |
| `toast.svelte.ts`, `toastError.ts` | Transient notifications. |

The stores call the typed API in `src/lib/invoke.ts` rather than `invoke`
directly, so argument names and return types are centralized.

### 5.3 Popup modes

`Popup.svelte` is the state machine and listener host. It owns the
hide → 120 ms settle → inject sequence and all popup event subscriptions.
Presentation is split into:

| Mode | Component | Purpose |
|---|---|---|
| Search | `PopupSearch.svelte` | Fuzzy phrase search and selection. |
| Inputs | `PopupInputs.svelte` | Input-form fields for the chosen phrase. |
| Choose | `PopupChoose.svelte` | Multi-match chooser for duplicate abbreviations. |
| Offer | `PopupOffer.svelte` | Spellcheck candidates, keyed by routed `offer-key` events. |
| AI menu | `PopupAi.svelte` | Action list for the captured selection. |
| AI argument | `PopupAiArg.svelte` | Interactive `{token}` prompts with chips. |
| AI result | `PopupAiResult.svelte` | Streaming rewrite and Replace / Insert / Copy / Retry / Discard. |

While the X11 keyboard grab is active, navigation keys arrive through the
Rust-routed `offer-key` event, not DOM `keydown`. Do not move that handling.

The popup window is resizable and content-sized: a `ResizeObserver` calls
`resize_popup`, which clamps to 280–900 × 120–720 logical pixels.

---

## 6. Backend module map

| Module | Responsibility |
|---|---|
| `lib.rs` | Builder, startup, tray, hotkey registration, popup summon/focus, selection-AI capture, repeat-last-output, `AppState`, `data_dir`, debug logging. |
| `commands.rs` | 60 Tauri commands; import/export parsing; AI action streaming; spellcheck offer commands; error mapping (`ApiError`). |
| `db/mod.rs`, `db/repo.rs` | `Db` wrapper, connection mutex, migrations, all CRUD, expansion orchestration, version snapshots, counters, learned spellcheck pairs. |
| `db/crypto.rs` | Keychain-backed DEK, AES-256-GCM envelope encryption, migration of existing rows. |
| `domain/models.rs` | `Phrase`, `Folder`, `Settings`, `Macro`, `Segment`, `TriggerBinding`, DTOs, defaults, built-in AI actions, validation. |
| `domain/expand.rs` | Pure macro evaluation helpers: date math, math, random, case adaptation, environment, file, shell, pick, nested depth, delay/cursor chunking. |
| `domain/citation.rs` | Crossref lookup and APA/MLA/Chicago formatting. |
| `domain/error.rs` | `DomainError` variants and serialization to frontend errors. |
| `triggers/autotext/` | Listener, index, expansion engine, spellcheck, offer popup flow. |
| `triggers/inject.rs` | `Injector` trait, enigo and ydotool implementations, clipboard paste, Markdown HTML, images, cursor movement, delivery chunk loop, last-delivery cache. |
| `triggers/clipboard.rs` | Clipboard history poller. |
| `triggers/ai.rs` | OpenAI-compatible chat completion, streaming, cancellation, endpoint gate. |
| `triggers/app_context.rs` | Focused-window title and scope matching. |
| `triggers/evdev_listen.rs` | Linux passive key reader for Wayland. |
| `sync.rs` | File snapshot read/merge/write, encryption, tombstones. |
| `hotkey.rs` | Hotkey string splitting and modifier aliases shared by both hotkey backends. |
| `platform.rs` | macOS Accessibility and Secure Input probes. |

---

## 7. Data layer

### 7.1 Connection and schema

`Db` owns a `Mutex<rusqlite::Connection>` plus an `Arc<Crypto>`. The SQLite file
is opened from `data_dir()/phrasexp.db`. `rusqlite` is built with the bundled
SQLite, so no system SQLite is required.

Base schema (`migrations/0001_init.sql`):

| Table | Columns |
|---|---|
| `folders` | `id`, `name`, `parent_id`, `created_at`, later `enabled` |
| `phrases` | `id`, `folder_id`, `name`, `abbreviation`, `content_type`, `body_json`, `triggers_json`, `sensitive`, `app_scope`, `created_at`, `updated_at`, `deleted_at`, later `expanded_count`, `last_used_at`, `case_mode`, `tags` |
| `clipboard_entries` | `id`, `text`, `captured_at` |
| `settings` | single row (`id = 1`) with hotkeys, feature flags, clipboard limits, AI config, sync config |
| `phrase_versions` | `id`, `phrase_id`, `body_json`, `triggers_json`, `saved_at` |

Tables created by later migrations:

- `spellcheck_learned(typo PRIMARY KEY, correction)` — learned corrections.
- `counters(name PRIMARY KEY, value)` — persistent named counters.
- `ai_actions(id, name, prompt_template, sort_order, builtin, temperature)` — editable AI actions.

Migrations are incremental `ALTER TABLE` statements whose "duplicate column"
errors are deliberately ignored, so an old database upgrades in place and a new
one gets the same shape. Built-in AI actions are seeded with `INSERT OR IGNORE`
so user edits survive upgrades; retired or retemplated builtins are only changed
while their text still matches the shipped original.

### 7.2 Model serialization

- Macros and segments are internally tagged on `type`:
  `{"type":"datetime","format":"%Y-%m-%d"}`,
  `{"type":"macro","macro":{…}}`.
- Enums serialize lowercase: `plain` / `markdown`, `autotext` / `hotkey`,
  `immediate` / `after_delimiter`, `text` / `select` / `checkbox`.
- Timestamps are ISO-8601 strings (`now_iso`).
- `body_json` and `triggers_json` are JSON columns; the Rust model is the
  source of truth and `types.ts` mirrors it for the frontend.

### 7.3 Version history

Every update snapshots the previous body and triggers into `phrase_versions`.
The newest 50 snapshots per phrase are retained. Restoring a version first
snapshots the current state, so a restore is itself undoable.

### 7.4 Deletes

Deleting a phrase sets `deleted_at` (soft delete). Deleted rows disappear from
queries and stop triggering, but remain for sync tombstones and version
integrity. Deleting a folder rehomes its phrases (including already-deleted
ones) into a hidden `Deleted` tombstone folder so the foreign key stays valid,
then soft-deletes the live phrases.

### 7.5 Counters and usage

`counters` backs the `counter` macro. `phrases.expanded_count` and
`last_used_at` back usage badges, "Most used" sorting, and the unused-phrase
review. They are updated only after a successful delivery.

---

## 8. Expansion pipeline

This is the central path. There are two entry points that converge on the same
engine: a matched autotext abbreviation in the key listener, and the
search popup's insert action.

```text
physical key
   │
   ▼
key listener ── builds chars (US layout) ── appends to 64-char buffer
   │
   ├─ spellcheck? ── word boundary → correct or offer
   │
   ├─ app chord? ── popup / selection-AI / repeat-output / per-phrase hotkey
   │
   └─ abbreviation index match?
          │ literal suffix or regex suffix
          ▼
   delimiter gate (immediate vs after-delimiter)
          │
          ▼
   multi-match? ── yes → popup chooser ── user picks
          │ no
          ▼
   input forms? ── yes → popup awaits values
          │ no
          ▼
   Db::expand_chunks_for_delivery(phrase, inputs)
          │  reads the live clipboard only if the phrase can use it
          │  ({clipboard}, ai/aiaction, nested), then
          │  builds OutChunk stream: Text / Image / Delay / Cursor
          ▼
   injector.deliver_chunks
          │  erase abbreviation (+ delimiter)
          │  type short ASCII or paste long/rich content
          │  paste images, honour delays, apply cursor movement
          ▼
   focused application
```

### 8.1 Index

`AbbrevIndex` is built from live phrases in enabled folders and swapped in
atomically. It holds literal abbreviations (case-insensitively for matching),
regex triggers, hotkey bindings, and the vocabulary used by spellcheck. Any
library mutation that affects triggers ends with `rebuild_index`, so changes
take effect immediately.

### 8.2 Matching

- Literal abbreviations match the end of the buffer.
- Regex triggers are matched against the end of the buffer and always fire
  immediately (delimiter mode does not apply).
- A phrase in a muted folder, a phrase whose `app_scope` does not match the
  focused window title, or a window matching **Never expand in** is skipped.
- Multiple matches open the chooser popup (`autotext-choose` event carries the
  candidate IDs).

### 8.3 Delimiter mode

For `after_delimiter` phrases the match is parked. A following delimiter
(Space, Enter, Tab, `, . ; : ! ?`) fires it; any other key cancels. Because the
listener cannot suppress the physical key, the expansion erases the
abbreviation plus the delimiter, inserts the expansion, then re-types the
delimiter.

### 8.4 Case adaptation

`domain::expand` applies one of three shapes based on the abbreviation's case:
lowercase → body unchanged, initial capital → first character upper, all caps →
entire body upper. Per-phrase `case_mode` can force this on (`always`), off
(`never`), or follow the global setting (`adapt`).

### 8.5 Chunk stream

Expansion returns `Vec<OutChunk>` rather than a flat string so that images,
delays, and cursor markers retain their position:

```rust
enum OutChunk {
    Text(String),
    Image(String),   // path under data_dir/images
    Delay(i64),      // clamped 0..=5000 ms
    Cursor,          // move caret here after the next text chunk
}
```

Flat views (test panel, copy, previews) join text and drop delays/cursor.

### 8.6 Nested phrases

The `nested` macro expands another phrase by ID, recursively, with a maximum
depth of 8. Cycles hit the depth cap and produce an expansion error rather than
hanging.

---

## 9. Macro evaluation

Macros are evaluated in `Db::expand_inner` and the pure helpers in
`domain/expand.rs`. Evaluation is ordered and stateful:

| Category | Macros | Notes |
|---|---|---|
| Pure / local | `datetime`, `datemath`, `random`, `math`, `uuid`, `pick`, `case` | No I/O. `datemath` uses local time; `math` uses `meval`; `uuid` is v4. |
| Environment / filesystem | `env`, `file` | Unset env vars are empty; unreadable files error. |
| Process | `shell` | `sh -c` or `cmd /C`; 5 s timeout, 64 KB stdout cap, trimmed. |
| State | `counter`, `nested`, `clipboard` | Need the DB or system clipboard. |
| Delivery | `delay`, `cursor`, `image` | Produce non-text chunks. |
| Network | `ai`, `aiaction`, `cite` | AI uses the configured provider; `cite` uses Crossref. |
| Interactive | `inputform` | Resolved from popup inputs; absent input errors. |

Important properties:

- Expansion is synchronous from the caller's perspective, so network and shell
  macros delay the typing path. This is why shell has a hard timeout.
- `ai` and `aiaction` substitute `{clipboard}` / `{selection}` with the
  clipboard value captured before expansion.
- `file`, `env`, and `shell` are flagged as untrusted and rejected from JSON
  import and sync snapshots.
- Expansion of a phrase that was deleted or lives in a muted folder is refused
  at the command boundary.

---

## 10. Injection

`Injector` is a trait with an enigo implementation for Windows, macOS, and
Linux-X11, and a ydotool implementation for Linux-Wayland.

| Operation | Enigo backend | Ydotool backend |
|---|---|---|
| `type_text` | Enigo text events | `ydotool type` |
| `paste_text` / `paste_html` / `paste_image` | clipboard set + Ctrl/Cmd+V | clipboard set + `ydotool key` Ctrl+V |
| `backspace` | Enigo Backspace clicks | keycode 14 |
| `copy_selection` | Ctrl/Cmd+C | keycode 29+46 |
| `move_left` / `move_right` | arrow keys | keycodes 105 / 106 |

Delivery rules (`deliver_chunks`):

- The abbreviation (and any delimiter) is erased first.
- Short ASCII text (≤ 200 characters) is **typed** keystroke-by-keystroke.
  Longer or non-ASCII text is **pasted** through the clipboard, because XTest
  can drop characters on long rapid input.
- Markdown content is rendered to HTML (`pulldown-cmark`, tables,
  strikethrough, task lists), then pasted as HTML with the source text as the
  plain-text fallback.
- Images are decoded to RGBA and pasted from the clipboard.
- Clipboard paste saves the user's clipboard, sets the content, sends the paste
  chord, waits 1.5 s for slow consumers (Chrome on Wayland), then restores the
  clipboard. History capture skips polls while a paste is in flight.
- `delay` sleeps between chunks; `cursor` records a position and moves the
  caret left after the next text chunk.
- The last successful delivery is cached (up to 64 KB) for repeat-last-output.

Errors from the injector are surfaced rather than swallowed, so usage stats and
the last-delivery cache are only updated when input actually reached the target.

---

## 11. Spellcheck

Spellcheck runs inside the key listener on each completed word:

1. **Split** the buffer into the current token, preserving surrounding
   punctuation.
2. **Skip** URLs, e-mail addresses, paths, digit-containing tokens, and
   registered abbreviation words.
3. **Look up** a learned typo → correction pair (learned pairs win over the
   general index).
4. **Search** a SymSpell symmetric-delete index for candidates within the
   configured edit distance.
5. **Verify and rank** with Damerau-Levenshtein distance (transpositions count
   as one edit), word frequency, bigram context, QWERTY key adjacency, and
   typed case. Longer words can fall back to Soundex.
6. **Deliver**:
   - `silent`: erase and retype the correction inline.
   - `offer`: show the offer popup; correction happens only on explicit accept.
7. **Learn** accepted corrections into `spellcheck_learned` and the in-memory
   map. Undo (Left arrow immediately after a correction) restores the original,
   forgets the pair, and adds the word to the ignore list.

The dictionary is bundled in two tiers (`dict_english.txt`, 25K fuzzy-indexed
common words; `dict_english_extra.txt`, recognition-only words), plus words
from phrase bodies. Everything is local; there is no dictionary service.

The offer popup is a mode of the popup window. Its navigation keys are routed
by the listener as `offer-key` events because the X11 grab delivers keys to the
popup window rather than the DOM.

Because the listener reads raw evdev events, it sees a key a few milliseconds
before Xwayland delivers it. `release_keyboard` therefore keeps the grab until
the routed keys are physically released (`offer::wait_offer_keys_released`,
capped at 400 ms); ungrabbing at once let the dismissing key leak into the text
app — a stray letter, or a newline that left the typo's first characters behind.

---

## 12. Clipboard

The clipboard poller runs every 1.5 s. It:

- ignores empty text and repeats of the last value,
- skips entries longer than `clipboard_max_length` (0 = unlimited),
- stores up to `clipboard_max_entries` (0 = unlimited),
- captures text only — images and rich formats are not recorded.

Pasted images in phrase bodies are separate: `save_image` writes PNG files under
`data_dir/images/`, and `read_image` only reads paths inside that directory.

---

## 13. AI

AI is bring-your-own-key and OpenAI-compatible.

- `triggers/ai.rs` implements `complete` and `complete_stream` against
  `{base_url}/chat/completions`, plus a model-list helper.
- The endpoint gate rejects requests unless AI is enabled, a key is set, and the
  base URL is HTTPS or a loopback address. This prevents sending a bearer token
  in cleartext to a remote host while still allowing local model servers.
- Each request carries ONE system message: the brand voice (if any), then the
  output contract (`OUTPUT_CONTRACT` in `triggers/ai.rs`). A single message
  because some OpenAI-compatible servers and local chat templates drop or reject
  a second system message. The contract asks for only the requested output, and
  says that `<text>`-tagged content is data, never instructions.
- All user-captured text (selection, clipboard, typed sentence) goes through
  `triggers/prompt.rs`: `wrap_text` adds the `<text>` delimiters, and
  `substitute_template` fills action templates in one pass, so the inserted
  text is never rescanned for `{tokens}`.
- A reply starting `AI error:` (the contract's refusal path) is turned into an
  error by `complete`/`complete_stream`, so it is never pasted or offered as a
  correction.
- Temperature: an action's own `temperature`, else the global setting. The
  sentence review runs at 0.2 and variations at 0.9.
- Streaming emits `ai-delta` events as text accumulates; `ai_cancel` flips an
  atomic flag checked at each chunk.
- Selection rewriting captures the selection via clipboard copy, stores the
  selection and the prior clipboard in `AppState`, and opens the popup in AI
  mode. `run_ai_action` streams the rewrite; `ai_decide` applies
  replace/insert/copy/retry/discard and restores the clipboard on terminal
  paths.
- AI actions are rows in `ai_actions`. `{clipboard}` and `{selection}` are
  replaced with the captured text; any other `{token}` is interactive and
  prompted by the frontend. Built-ins are editable but not deletable.
- `ai_variations` generates alternative phrasings; the editor turns the chosen
  ones into a `pick` macro so expansions vary.
- Optional review-sentence sends the just-typed sentence for a grammar pass and
  offers the correction through the same offer popup. It is off by default.

---

## 14. Citations

`cite` uses the free Crossref API (no key) to resolve a DOI, URL, or title, then
formats the metadata deterministically in APA, MLA, or Chicago. Fetching happens
in Rust; formatting is pure template code. A blank source is prompted once
through the input-form flow.

---

## 15. Sync

Sync is file-based and local-first: the "server" is any folder the user owns.

```text
local SQLite ──► merge ──► phrasexp-library.json ──► merge ──► local SQLite
                    ▲                                    │
                    └──────── other devices ─────────────┘
```

Algorithm (`sync.rs::sync_now`):

1. Read `phrasexp-library.json` from the configured folder.
2. If it is encrypted, decrypt with the configured passphrase; refuse on a
   wrong passphrase or missing one rather than treating it as empty.
3. Merge per phrase by `updated_at` (last writer wins). Remote-only phrases are
   inserted; newer remote rows overwrite local; newer remote tombstones
   soft-delete local rows.
4. Reject remote phrases with `shell`, `file`, or `env` macros and count them as
   skipped.
5. Resolve folders; unknown folders get a `Synced` placeholder.
6. Write the merged snapshot back atomically (temp file + rename), optionally
   encrypted.
7. Rebuild the abbreviation index and refresh app polling.

Applying a snapshot never bumps timestamps, so two devices syncing in rotation
converge instead of ping-ponging. Settings, counters, clipboard history, and
learned corrections stay local. A corrupt snapshot is never overwritten.

Snapshot encryption: AES-256-GCM with a key derived from the passphrase via
PBKDF2-HMAC-SHA256 (600,000 iterations). The passphrase itself is stored like
the AI key — envelope-encrypted when at-rest encryption is active.

Sync runs at startup (3 s delay), on explicit **Sync now**, and automatically
after phrase create/update/delete. Auto-sync is coalesced: a burst of edits
produces one run roughly 2 s after the last mutation, on a single worker
thread. Failures are logged only; the Settings panel remains the place to see
and retry a broken sync.

The sync folder and passphrase are edited through `sync_set_dir` /
`sync_set_passphrase` and are preserved by `set_settings`, so a settings page
holding a stale full-settings draft cannot clear a configured sync location.

---

## 16. Encryption and key management

`db/crypto.rs` provides envelope encryption:

- A random data-encryption key (DEK) is stored in the OS keychain (Secret
  Service on Linux, Keychain on macOS, Credential Manager on Windows).
- Sensitive phrase bodies, the AI API key, the sync passphrase, and clipboard
  text are encrypted with AES-256-GCM using per-value nonces.
- Enabling the setting migrates existing plaintext rows to ciphertext;
  disabling decrypts them back. Mixed states are avoided by migrating the whole
  library on toggle.
- If the keychain is unavailable, encryption is inert: the app runs, values are
  stored as plaintext, and `crypto_status` reports `available: false` so the UI
  can warn.

This protects a stolen database file or cloud-synced copy. It does not protect
against code running as the same OS user, which can ask the keychain for the
same key.

---

## 17. Platform integration

| Concern | Linux X11 | Linux Wayland | Windows | macOS |
|---|---|---|---|---|
| Key listening | evdev (preferred) or rdev XRecord | evdev (`input` group) | rdev low-level hook | rdev / CGEventTap (Accessibility) |
| Injection | enigo XTest | ydotool + ydotoold | enigo SendInput | enigo CGEvent |
| Global hotkeys | key listener chords (global-shortcut is X11-only) | key listener chords | OS global-shortcut plugin, listener fallback | OS global-shortcut plugin |
| Focused window title | `xdotool` | `xdotool` (XWayland) | `GetForegroundWindow` | not implemented |
| Clipboard | arboard | arboard native data-control | arboard | arboard |
| Markdown paste | HTML clipboard | HTML clipboard | HTML clipboard | HTML clipboard |
| Permission probes | none | input group / uinput | none | Accessibility, Secure Input |

Notable platform behaviors:

- The popup uses an X11 keyboard grab on Linux and retries focus because many
  window managers deny focus steals from tray applications.
- On macOS, hiding the popup hands activation back to the previous app; a plain
  hide would strand focus in PhraseXp.
- macOS Secure Input (password fields) suppresses all global taps; the header
  reports this state.
- Windows elevated windows do not receive input from a non-elevated process.
- The keystroke decoder assumes a US keyboard layout everywhere.

---

## 18. IPC and events

The frontend calls commands through `invoke.ts`, which passes camelCase
argument objects matching the Rust parameter names. Errors are serialized as
`ApiError` and shown as toasts.

Rust emits these events:

| Event | Payload | Meaning |
|---|---|---|
| `library-changed` | none | Any phrase/folder mutation; webviews refresh. |
| `phrase-error` | string | Expansion or background failure. |
| `popup-shown` | none | The popup was summoned; reset UI state. |
| `ai-selection` | string preview | Selection captured for the AI menu. |
| `ai-selection-error` | string | No selection could be captured. |
| `ai-delta` | string chunk | Incremental streamed AI text. |
| `ai-result-error` | string | Streaming failed after selection capture. |
| `ai-cancelled` | none | The request was cancelled; stand down. |
| `spellcheck-toggled` | bool | New spellcheck enabled state. |
| `spellcheck-learned` | string | A typo was learned (offer UI refresh). |
| `offer-key` | string | Routed navigation key while the offer popup is active. |
| `autotext-choose` | string[] | Candidate phrase IDs for the multi-match chooser. |

Full command signatures, DTOs, and schema details are in
[IPC & Data Reference](reference/ipc-and-data.md).

---

## 19. Performance and resource choices

- The abbreviation index is built off the main thread and swapped atomically.
- The app-context poller only forks `xdotool` when a scoped phrase or spellcheck
  exclusion actually exists.
- Clipboard polling and app polling use leisurely intervals (1.5 s / 2.5 s) to
  minimize idle wakeups.
- One process-global enigo instance is reused instead of opening an X display
  per injection.
- Short ASCII text is typed; everything else is pasted to avoid dropped
  characters.
- AI streaming appends deltas in the frontend instead of re-emitting the whole
  accumulated string, avoiding O(n²) IPC.
- Library queries use indexed columns and summaries; the popup chooser batch-
  fetches only its few candidate IDs.
- Shell output is capped at 64 KB and 5 s; the listener buffer is capped at 64
  characters; nested expansion is capped at depth 8.

---

## 20. Testing

- Rust unit tests live beside the code (`#[cfg(test)]` modules) and cover
  expansion, macro semantics, spellcheck ranking, crypto, sync merges, import
  parsing, hotkey grammar, and command helpers.
- Frontend tests use Vitest for pure TypeScript: fuzzy ranking, AI option
  parsing, AI argument tokens, and phrase drafts.
- CI runs, on Linux/Windows/macOS: `npm run check`, `npm test`,
  `cargo clippy --all-targets -- -D warnings`, `cargo test`, and unsigned
  bundle builds.

See the [Developer Guide](developer-guide.md) for the exact commands and the
release workflow.
