# IPC and Data Reference

**Version covered:** PhraseXp 1.10.2

This is the authoritative reference for the Rust ↔ frontend boundary: every
Tauri command, every emitted event, the DTOs they exchange, the settings shape,
the SQLite schema, and the file formats used by import, export, and sync.

The Rust definitions in `desktop/src-tauri/src/` are the source of truth. The
TypeScript mirror is `desktop/src/lib/types.ts`; typed call wrappers are in
`desktop/src/lib/invoke.ts`.

---

## 1. Calling convention

```ts
import { invoke } from "@tauri-apps/api/core";

const folders = await invoke<Folder[]>("list_folders");
const phrase = await invoke<Phrase>("create_phrase", { payload });
```

- The first argument is the command name exactly as registered in
  `lib.rs::generate_handler!`.
- Argument keys are camelCase in JS and snake_case in Rust. Tauri performs the
  conversion: `{ folderId }` → `folder_id`.
- Commands declared `async` return a promise; synchronous commands still cross
  the IPC boundary asynchronously.
- `State<'_, AppState>` and `AppHandle` parameters are injected by Tauri and are
  not passed from JS.
- Optional Rust parameters (`Option<T>`) accept `null` or an omitted key.

### Errors

Errors serialize as:

```json
{ "code": "validation", "message": "phrase body must contain at least one segment" }
```

| `code` | Meaning |
|---|---|
| `not_found` | The requested phrase/folder/action does not exist or is deleted. |
| `folder_not_empty` | Deleting a folder that still has child folders. |
| `missing_input` | An input-form value required for expansion was not supplied. |
| `cycle` | Nested phrase expansion exceeded the depth cap. |
| `reserved_content_type` | `richtext`, `html`, or `word` content types are reserved and rejected. |
| `validation` | Everything else: bad hotkey, unreadable file, shell failure, AI not configured, sync errors, etc. |

The frontend helper `errMsg(e)` extracts `message` for toasts.

---

## 2. Command index

| Group | Commands |
|---|---|
| Folders | `list_folders`, `create_folder`, `delete_folder`, `merge_folders`, `set_folder_enabled` |
| Phrases | `list_phrases`, `get_phrase`, `get_phrases`, `create_phrase`, `update_phrase`, `delete_phrase`, `save_image`, `read_image` |
| Execution | `expand_phrase`, `resolve_phrase`, `inject_phrase` |
| Clipboard | `list_clipboard`, `add_clipboard`, `clear_clipboard` |
| Database | `reset_database`, `folder_counts` |
| AI | `test_ai`, `list_ai_models`, `list_ai_actions`, `save_ai_action`, `delete_ai_action`, `run_ai_action`, `ai_decide`, `ai_cancel`, `ai_variations` |
| Citations | `fetch_citation_metadata`, `format_citation` |
| Sync | `sync_now`, `sync_set_dir`, `sync_set_passphrase`, `sync_status` |
| Export | `export_library`, `export_espanso`, `export_textexpander_csv`, `export_csv` |
| Import | `import_csv`, `import_ahk`, `import_atext`, `import_textexpander`, `import_espanso`, `import_json` |
| Library tools | `find_duplicates`, `list_versions`, `restore_version` |
| Autotext / spellcheck | `autotext_status`, `apply_correction`, `delete_offer_word`, `spellcheck_ignore_word` |
| Settings / crypto | `get_settings`, `set_settings`, `crypto_status` |
| Popup window | `focus_popup`, `resize_popup`, `grab_keyboard`, `release_keyboard` |

60 commands total.

---

## 3. Folders

### `list_folders() → Folder[]`

Returns live folders. The hidden `Deleted` tombstone folder is filtered out.

### `create_folder(payload: FolderCreate) → Folder`

```ts
interface FolderCreate {
  name: string;
  parent_id?: string | null;
}
```

### `delete_folder(folder_id: string) → void`

Fails with `folder_not_empty` if child folders exist. Otherwise the folder's
phrases (live and deleted) are rehomed into the hidden `Deleted` folder, live
phrases are soft-deleted, and the folder row is removed.

### `merge_folders(source_id: string, target_id: string) → number`

Moves every phrase from source to target in one transaction, deletes the source
folder, and returns the number of phrases moved. Fails with `folder_not_empty`
if the source has child folders, and with `validation` if source and target are
the same. Rebuilds the trigger index.

### `set_folder_enabled(folder_id: string, enabled: boolean) → boolean`

Mutes or unmutes a folder. A muted folder's phrases do not trigger and do not
feed the spellcheck vocabulary. Returns the new state.

---

## 4. Phrases

### `list_phrases(folder_id?, q?, include_deleted?, sort?) → PhraseSummary[]`

```ts
list_phrases(
  folder_id?: string | null,
  q?: string | null,
  include_deleted?: boolean,   // default false
  sort?: "name" | "updated" | "created" | "most_used", // default "name"
)
```

`q` is an optional case-insensitive substring filter over the phrase **name** and
**abbreviation** only. The app's library and popup do their tag filtering and
fuzzy subsequence ranking client-side (`desktop/src/lib/fuzzy.ts`), on the list
loaded for the selected folder, so `q` is not sent by the UI. Pass it when
calling the command directly if a plain substring filter is useful.

### `get_phrase(phrase_id: string) → Phrase`

Returns the full phrase including body and triggers. Deleted phrases raise
`not_found`.

### `get_phrases(ids: string[]) → PhraseSummary[]`

Batch fetch for the popup chooser. Preserves the caller's ID order.

### `create_phrase(payload: PhraseCreate) → Phrase`

```ts
interface PhraseCreate {
  folder_id: string;
  name: string;
  abbreviation?: string | null;
  content_type?: "plain" | "markdown";   // default "plain"
  body: Segment[];
  triggers?: TriggerBinding[];
  sensitive?: boolean;
  app_scope?: string | null;
  case_mode?: "adapt" | "always" | "never";
  tags?: string[];
}
```

Rules:

- `body` must contain at least one segment.
- `content_type` must be `plain` or `markdown`; other values raise
  `reserved_content_type`.
- At most one autotext trigger is allowed.
- If an autotext trigger is present, its abbreviation must equal the
  phrase-level abbreviation (or supplies it).
- Saving triggers `library-changed`, rebuilds the abbreviation index, refreshes
  app polling, re-registers hotkeys, and schedules an auto-sync.

### `update_phrase(phrase_id: string, payload: PhraseUpdate) → Phrase`

Same fields as create, all optional. Before applying, the previous body and
triggers are snapshotted into version history (newest 50 retained). Same
post-save side effects.

### `delete_phrase(phrase_id: string) → void`

Soft delete (`deleted_at` set). Stops triggering immediately. Schedules
auto-sync so the tombstone propagates.

### `save_image(data_url: string) → string`

Accepts `data:image/png;base64,…`, writes a UUID-named `.png` under
`<data_dir>/images/`, and returns the absolute path. Other data URLs are
rejected.

### `read_image(path: string) → string`

Returns a PNG data URL for editor preview. Rejects any path outside
`<data_dir>/images/` or with a non-`.png` extension.

---

## 5. Execution

### `expand_phrase(req: ExpandRequest) → ExpandResponse`

```ts
interface ExpandRequest {
  trigger: TriggerRequest;
  inputs?: Record<string, string>;   // default {}
}

interface TriggerRequest {
  type: "autotext" | "hotkey";
  abbreviation?: string | null;
  key?: string | null;
}

interface ExpandResponse {
  phrase_id: string;
  abbreviation: string | null;
  content_type: "plain" | "markdown";
  output: string;
}
```

Resolves the trigger to a live phrase and expands it without injecting. Images
and delays are dropped from `output`; this is the text view used by the Test
panel.

Errors: `not_found` when no phrase matches, `missing_input` when an input-form
field is required and absent.

### `resolve_phrase(trigger: TriggerRequest) → Phrase | null`

Resolves a trigger without expanding. The Test panel uses it to detect
`inputform` fields and collect values first.

### `inject_phrase(phrase_id, inputs?, mode?) → string`

```ts
inject_phrase(
  phrase_id: string,
  inputs?: Record<string, string> | null,
  mode?: "type" | "copy",   // default "type"
)
```

Expands the phrase and either delivers it to the focused application (`type`)
or puts the flattened text on the clipboard (`copy`). Increments usage stats on
success and returns the flattened output.

`copy` is what the phrase card's **Copy** button uses. Images are not included
in copy mode.

---

## 6. Clipboard

### `list_clipboard(limit?) → ClipboardEntry[]`

Default limit 50, newest first.

### `add_clipboard(payload: { text: string }) → ClipboardEntry`

Manually adds an entry and enforces the configured max-entry cap.

### `clear_clipboard() → void`

Deletes all clipboard history.

```ts
interface ClipboardEntry {
  id: string;
  text: string;
  captured_at: string;   // ISO-8601
}
```

---

## 7. Database tools

### `reset_database() → void`

Deletes phrases, folders, clipboard history, and version history. Does not clear
the sync snapshot file. Rebuilds the abbreviation index.

### `folder_counts() → [string, number][]`

Returns `[folder_id, phrase_count]` pairs for live phrases.

---

## 8. AI

### `test_ai() → string`

Sends `"Say hello in one word."` to the configured provider. Returns
`"AI ok — response: …"` or an error such as `AI not configured`.

### `list_ai_models() → string[]`

Fetches `{base_url}/models` with the configured key (10 s timeout). Requires a
non-empty key.

### `list_ai_actions() → AiAction[]`

Returns built-in and custom actions ordered by `sort_order`.

```ts
interface AiAction {
  id: string;
  name: string;
  prompt_template: string;
  sort_order: number;
  builtin: boolean;
  temperature?: number | null;        // 0–2; null = global ai_temperature
}
```

### `save_ai_action(payload: AiAction) → AiAction`

Creates or updates an action. Built-ins can be edited but remain `builtin:
true`.

### `delete_ai_action(action_id: string) → void`

Deletes a custom action. Built-ins cannot be deleted.

### `reorder_ai_actions(ids: string[]) → void`

Persists the popup menu order: each id's position in `ids` becomes its
`sort_order`. Used by drag-and-drop in the selection popup. Unknown ids are
ignored.

### `run_ai_action(action_id, params?) → string`

Runs an action on the selection captured by the selection-AI hotkey. The
selection lives in a Rust-side slot; the command takes it. While running, text
chunks are emitted as `ai-delta` events (the frontend appends them). Resolves
with the full rewrite.

`params` supplies answers for interactive `{token}` placeholders. Every
non-empty `{token}` other than `{clipboard}`/`{selection}` that matches
`[A-Za-z0-9_]+` is required.

Failure restores both the selection copy and the user's prior clipboard.

### `ai_decide(decision, text?) → string`

```ts
decision: "replace" | "insert" | "copy" | "retry" | "discard" | "rerun"
```

Resolves the pending AI result:

| Decision | Behavior |
|---|---|
| `replace` | Paste the result over the selection. |
| `insert` | Move the caret to the selection end and paste after it. |
| `copy` | Put the result on the clipboard. |
| `retry` | Re-run the same action on the same selection. |
| `rerun` | Run the action named by `text` (an action ID) on the same selection. |
| `discard` | Drop the result and restore the prior clipboard. |

Every terminal path restores the prior clipboard. Cancellation emits
`ai-cancelled`.

### `ai_cancel() → void`

Sets the cancellation flag checked by the streaming loop. The in-flight request
stops at the next chunk.

### `ai_variations(text: string, count: number) → string[]`

Generates 1–5 rewording variations (clamped). The editor turns selected
variations into a `pick` macro.

### Built-in actions

| ID | Name |
|---|---|
| `ai-grammar` | Grammar check |
| `ai-improve` | Rewrite for clarity |
| `ai-formal` | Professional tone |
| `ai-casual` | Friendly / casual tone |
| `ai-humanize` | Humanize |
| `ai-academic` | Academic tone |
| `ai-prompt-opt` | Optimize prompt |
| `ai-shorten` | Shorter |
| `ai-expand` | Expand |
| `ai-summarize` | Summarize (`{length}`, `{format}`) |
| `ai-translate` | Translate (Tamil ⇄ English) |
| `ai-active-voice` | Active voice |
| `ai-passive-voice` | Passive voice |
| `ai-define` | Define |

Templates can be read from `domain/models.rs::BUILTIN_AI_ACTIONS`. Interactive
tokens known to the UI: `{language}`, `{length}`, `{format}`, `{mode}`.

---

## 9. Citations

### `fetch_citation_metadata(source: string) → CiteMeta`

Looks up a DOI, URL, or title on Crossref. Empty source is a validation error.

```ts
interface CiteMeta {
  authors: { family: string; given: string }[];
  title: string;
  container: string;
  publisher: string;
  year: number | null;
  volume: string;
  issue: string;
  pages: string;
  doi: string;
  url: string;
}
```

### `format_citation(meta: CiteMeta, style: string) → string`

`style` is `apa` (default), `mla`, or `chicago`. Pure formatting; no network.

---

## 10. Sync

### `sync_now() → SyncReport`

```ts
interface SyncReport {
  imported: number;   // phrases only in the file → created locally
  updated: number;    // remote newer → overwrote local
  deleted: number;    // remote tombstone newer → soft-deleted locally
  stored: number;     // phrases written back to the file
  skipped: number;    // rejected remote rows (untrusted macros/invalid)
}
```

Refuses to overwrite a corrupt or undecryptable snapshot. Rebuilds the
abbreviation index on success.

### `sync_set_dir(dir: string) → void`

Sets the sync folder (empty disables) and persists it until this command is
called again. Takes effect on the next sync.

### `sync_set_passphrase(passphrase: string) → void`

Sets or clears the snapshot passphrase. Every device must use the same value.

### `sync_status() → SyncStatus`

```ts
interface SyncStatus {
  dir: string;
  device: string | null;
  exported_at: string | null;
  phrases: number | null;
}
```

Header fields come from the snapshot and are `null` when it is missing,
encrypted, or corrupt.

---

## 11. Export

### `export_library() → LibraryExport`

```ts
interface LibraryExport {
  folders: Folder[];
  phrases: Phrase[];
  sensitive_count: number;
}
```

The full-fidelity backup: folders, bodies, macros, triggers, tags, sensitivity.
Sensitive bodies are plaintext; the UI warns using `sensitive_count`.

### `export_espanso() → { text, exported, skipped }`

Espanso `matches` YAML with `trigger`, `replace`, and `label`.

### `export_textexpander_csv() → { text, exported, skipped }`

CSV with the header `abbreviation,snippet,label`.

### `export_csv() → { text, exported, skipped }`

CSV with `abbreviation,text` per row, no header.

All three format exporters share the same eligibility rule. A phrase is
**skipped** when it:

- has no abbreviation,
- has a regex autotext trigger,
- has any non-text segment (macro or image), or
- has empty text.

Skipped phrases are counted, not silently dropped.

---

## 12. Import

All import commands return the number of phrases created.

### `import_csv(csv_text, folder_id?) → number`

One phrase per row: `abbreviation,text`. Parsed as standard CSV, so quoted
fields may contain commas and newlines. Existing abbreviations are skipped.
Missing folder → an `Imported` folder is created.

### `import_textexpander(csv_text, folder_id?) → number`

CSV with `abbreviation`, `snippet` or `content`, and optional `label` or `name`
columns. Header row is detected case-insensitively.

### `import_espanso(yaml_text, folder_id?) → number`

Parses literal `trigger`/`replace` pairs. Forms, scripts, and clipboard
variables are skipped; nothing executable is imported.

### `import_ahk(ahk_text, folder_id?) → number`

| Hotstring form | Imported as |
|---|---|
| `:*:abbr::text` | Immediate autotext trigger |
| `::abbr::text` | After-delimiter autotext trigger |
| `:x:…` (command) | Skipped |

### `import_atext(atext_text, folder_id?) → number`

Accepts aText JSON backups (detected and delegated to the JSON path) or the
binary `.atext` format. Snippets are grouped into folders.

### `import_json(json_text, folder_id?) → number`

Accepts a PhraseXp JSON export. Behavior:

- Folders are recreated and remapped to fresh IDs.
- Phrases get fresh IDs.
- `nested` macro references are remapped to the new phrase IDs.
- Phrases containing `shell`, `file`, or `env` macros are **skipped**.
- A phrase uses its remapped original folder, else the chosen target folder,
  else is skipped.
- Timestamps are reset to now and `deleted_at` is cleared.

---

## 13. Library tools

### `find_duplicates() → PhraseSummary[][]`

Groups live phrases whose first text segment is identical. The UI treats the
first item in each group as "keep".

### `list_versions(phrase_id: string) → PhraseVersion[]`

```ts
interface PhraseVersion {
  id: string;
  phrase_id: string;
  saved_at: string;
  preview: string;
  // Rust also serializes body: Segment[] and triggers: TriggerBinding[]
}
```

Newest 50 snapshots per phrase.

### `restore_version(phrase_id, version_id) → Phrase`

Snapshots the current state, then applies the selected version. Rebuilds the
index.

---

## 14. Autotext and spellcheck

### `autotext_status() → AutotextStatus`

```ts
interface AutotextStatus {
  enabled: boolean;
  running: boolean;
  events_seen: number;
  abbreviations: number;
  accessibility_granted: boolean | null;  // macOS only
  secure_input_active: boolean | null;    // macOS only
}
```

`events_seen` is a monotonic counter of listener events. `abbreviations` is the
current index size.

### `apply_correction(corrected: string) → boolean`

Accepts an offered spellcheck candidate. Validates it against the pending offer,
applies the correction, and learns the typo → correction pair. Returns `false`
when there is no matching pending offer (for example it went stale).

### `delete_offer_word() → boolean`

Dismisses the pending offer and removes the word from the current text.

### `spellcheck_ignore_word(word: string) → void`

Adds a word to the ignore list (runtime set + persisted settings CSV) and emits
`spellcheck-learned`.

---

## 15. Settings and crypto

### `get_settings() → Settings`

See [§17](#17-settings-shape).

### `set_settings(payload: Settings) → Settings`

Saves settings and applies runtime side effects:

- Updating feature flags, clipboard limits, hotkeys, spellcheck lists, and app
  exclusions.
- Re-registering hotkeys.
- Recomputing whether app-context polling is needed.
- Reconciling autostart with the OS.
- On an encryption toggle, migrating the whole library between plaintext and
  ciphertext.

The `sync_dir` and `sync_passphrase` fields in `payload` are ignored: sync
configuration is owned by `sync_set_dir` and `sync_set_passphrase`. This keeps a
settings page with a stale full-settings draft from clearing a configured sync
folder when an unrelated setting is saved.

### `crypto_status() → { enabled: boolean; available: boolean }`

`enabled` is the user's setting; `available` is whether a keychain-backed DEK is
loaded. Encryption is only effective when both are true.

---

## 16. Popup window control

### `focus_popup() → void`

Asks the popup window to take keyboard focus. Retries X11 focus internally.

### `resize_popup(width?, height?) → void`

Sizes the popup to its content. Clamps width to 280–900 and height to 120–720
logical pixels. Omitted dimensions are left unchanged.

### `grab_keyboard() → void`

Takes an X11 keyboard grab so all keystrokes route to the popup regardless of
window focus. Retries up to 12 times. Used by the offer and chooser modes.

### `release_keyboard() → void`

Async. First waits (up to 400 ms) until every key routed to the offer popup has
been physically released, then releases the grab, clears offer-key routing, and
on macOS returns activation to the previous app. The wait matters because the
listener reads raw evdev events, which arrive before Xwayland delivers the same
key: ungrabbing immediately would let the dismissing key (Enter, a digit, `A`)
also land in the text app and throw off the correction's backspace count.

---

## 17. Settings shape

```ts
interface Settings {
  popup_hotkey: string;
  autotext_enabled: boolean;
  clipboard_enabled: boolean;
  clipboard_max_length: number;
  clipboard_max_entries: number;
  spellcheck_enabled: boolean;
  case_adapt_enabled: boolean;
  spellcheck_ignore: string;          // comma-separated
  spellcheck_mode: "conservative" | "normal" | "aggressive";
  spellcheck_delivery: "silent" | "offer";
  spellcheck_hotkey: string;
  spellcheck_exclude_apps: string;    // comma-separated substrings
  autotext_exclude_apps: string;      // comma-separated substrings
  review_sentence: boolean;
  autostart: boolean;
  start_minimized: boolean;
  ai_enabled: boolean;
  ai_base_url: string;
  ai_api_key: string;                 // encrypted at rest when available
  ai_model: string;
  ai_selection_hotkey: string;        // empty = disabled
  ai_instructions: string;            // global brand voice
  ai_temperature: number;             // 0–2
  ai_max_tokens: number;              // 0 = provider default
  encrypt_at_rest: boolean;
  sync_dir: string;                   // empty = sync off
  sync_passphrase: string;            // encrypted at rest when available
}
```

Defaults (`Settings::defaults()`):

| Field | Default |
|---|---|
| `popup_hotkey` | `Control+Alt+Space` |
| `autotext_enabled` | `true` |
| `clipboard_enabled` | `true` |
| `clipboard_max_length` | `10000` |
| `clipboard_max_entries` | `100` |
| `spellcheck_enabled` | `true` |
| `case_adapt_enabled` | `true` |
| `spellcheck_ignore` | `""` |
| `spellcheck_mode` | `normal` |
| `spellcheck_delivery` | `silent` |
| `spellcheck_hotkey` | `Control+Shift+Space` |
| `spellcheck_exclude_apps`, `autotext_exclude_apps` | `""` |
| `review_sentence` | `false` |
| `autostart`, `start_minimized` | `false` |
| `ai_enabled` | `false` |
| `ai_base_url` | `https://api.groq.com/openai/v1` |
| `ai_api_key` | `""` |
| `ai_model` | `llama-3.3-70b-versatile` |
| `ai_selection_hotkey` | `Control+Alt+W` (fresh installs) |
| `ai_instructions` | `""` |
| `ai_temperature` | `0.3` |
| `ai_max_tokens` | `0` |
| `encrypt_at_rest` | `true` |
| `sync_dir`, `sync_passphrase` | `""` |

Upgraded databases may retain the legacy selection hotkey `Control+Alt+A`
because the migration adds the column with that default.

Fixed chords (not settings):

| Chord | Action |
|---|---|
| `Control+Alt+R` | Repeat the last successful expansion. |

---

## 18. Events

| Event | Payload | Emitted when |
|---|---|---|
| `library-changed` | none | Phrases/folders changed; refresh cached lists. |
| `phrase-error` | `string` | Expansion, clipboard, or background failure. |
| `popup-shown` | none | The popup was summoned. |
| `ai-selection` | `string` | Selection captured; payload is a ≤120-char preview. |
| `ai-selection-error` | `string` | Selection capture failed. |
| `ai-delta` | `string` | Incremental streamed AI text (append, do not replace). |
| `ai-result-error` | `string` | Streaming failed after selection capture. |
| `ai-cancelled` | none | Request cancelled; popup should stand down. |
| `spellcheck-toggled` | `boolean` | Spellcheck was toggled by hotkey. |
| `spellcheck-learned` | `string` | A correction was learned or a word ignored. |
| `offer-key` | `string` | Routed key while the offer popup holds the grab. |
| `autotext-choose` | `string[]` | Candidate phrase IDs for the multi-match chooser. |

Key names routed by `offer-key`: `up`, `down`, `enter`, `escape`, `backspace`,
`plus`, and `1`–`9`.

---

## 19. Domain shapes

### Macro

Internally tagged on `type`:

```ts
type Macro =
  | { type: "datetime"; format?: string }
  | { type: "datemath"; days_offset?: number; format?: string }
  | { type: "inputform"; field: string; kind?: "text" | "select" | "checkbox"; options?: string[] }
  | { type: "random"; min?: number; max?: number }
  | { type: "math"; expr: string }
  | { type: "clipboard" }
  | { type: "nested"; phrase_id: string }
  | { type: "env"; var: string }
  | { type: "pick"; options: string[] }
  | { type: "file"; path: string }
  | { type: "image"; path: string }
  | { type: "ai"; prompt: string }
  | { type: "aiaction"; action_id: string }
  | { type: "uuid" }
  | { type: "shell"; command: string }
  | { type: "cite"; source: string; style?: "apa" | "mla" | "chicago" }
  | { type: "counter"; name: string }
  | { type: "delay"; ms: number }
  | { type: "cursor" };
```

Defaults: `datetime.format = "%d-%m-%Y %H:%M"`, `datemath.days_offset = 0`,
`datemath.format = "%d-%m-%Y"`, `random.min = 0`, `random.max = 100`,
`cite.style = "apa"`, `delay.ms = 500`.

### Segment

```ts
type Segment =
  | { type: "text"; text: string }
  | { type: "macro"; macro: Macro };
```

The Rust field is `macro_value`, renamed to `macro` for JSON.

### TriggerBinding

```ts
interface TriggerBinding {
  type: "autotext" | "hotkey";
  abbreviation?: string;   // autotext
  key?: string;            // hotkey
  regex?: boolean;         // autotext: abbreviation is a regex
  execute?: "immediate" | "after_delimiter";
}
```

`execute` is omitted when `immediate` (the default).

### Folder / Phrase

```ts
interface Folder {
  id: string;
  name: string;
  parent_id?: string | null;
  created_at: string;
  enabled: boolean;        // default true
}

interface Phrase {
  id: string;
  folder_id: string;
  name: string;
  abbreviation?: string | null;
  content_type: "plain" | "markdown";
  body: Segment[];
  triggers: TriggerBinding[];
  sensitive: boolean;
  app_scope?: string | null;
  expanded_count: number;
  last_used_at?: string | null;
  tags: string[];
  case_mode: "adapt" | "always" | "never";
  created_at: string;
  updated_at: string;
  deleted_at?: string | null;
}
```

### PhraseSummary

```ts
interface PhraseSummary {
  id: string;
  folder_id: string;
  name: string;
  abbreviation: string | null;
  content_type: "plain" | "markdown";
  sensitive: boolean;
  content_preview: string;   // "***" for sensitive phrases
  deleted: boolean;
  expanded_count: number;
  last_used_at: string | null;
  tags: string[];
}
```

---

## 20. SQLite schema

### Base tables (`migrations/0001_init.sql`)

```sql
CREATE TABLE folders (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    parent_id TEXT REFERENCES folders(id),
    created_at TEXT NOT NULL
);

CREATE TABLE phrases (
    id TEXT PRIMARY KEY,
    folder_id TEXT NOT NULL REFERENCES folders(id),
    name TEXT NOT NULL,
    abbreviation TEXT,
    content_type TEXT NOT NULL DEFAULT 'plain',
    body_json TEXT NOT NULL,
    triggers_json TEXT NOT NULL DEFAULT '[]',
    sensitive INTEGER NOT NULL DEFAULT 0,
    app_scope TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    deleted_at TEXT
);

CREATE TABLE clipboard_entries (
    id TEXT PRIMARY KEY,
    text TEXT NOT NULL,
    captured_at TEXT NOT NULL
);

CREATE TABLE settings (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    popup_hotkey TEXT NOT NULL DEFAULT 'Control+Alt+Space',
    autotext_enabled INTEGER NOT NULL DEFAULT 1,
    clipboard_enabled INTEGER NOT NULL DEFAULT 1,
    autostart INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE phrase_versions (
    id TEXT PRIMARY KEY,
    phrase_id TEXT NOT NULL,
    body_json TEXT NOT NULL,
    triggers_json TEXT NOT NULL,
    saved_at TEXT NOT NULL
);
```

### Added by incremental migrations

- `folders.enabled INTEGER NOT NULL DEFAULT 1`
- `settings` columns: `encrypt_at_rest`, `review_sentence`,
  `clipboard_max_length`, `clipboard_max_entries`, `spellcheck_enabled`,
  `case_adapt_enabled`, `spellcheck_ignore`, `spellcheck_mode`,
  `spellcheck_hotkey`, `spellcheck_delivery`, `spellcheck_exclude_apps`,
  `autotext_exclude_apps`, `start_minimized`, `ai_enabled`, `ai_base_url`,
  `ai_api_key`, `ai_model`, `ai_instructions`, `ai_selection_hotkey`,
  `ai_temperature`, `ai_max_tokens`, `sync_dir`, `sync_passphrase`
- `phrases` columns: `expanded_count`, `last_used_at`, `case_mode`, `tags`
- `spellcheck_learned(typo TEXT PRIMARY KEY, correction TEXT NOT NULL)`
- `counters(name TEXT PRIMARY KEY, value INTEGER NOT NULL)`
- `ai_actions(id TEXT PRIMARY KEY, name TEXT, prompt_template TEXT,
  sort_order INTEGER, builtin INTEGER, temperature REAL NULL)`

Migrations append `ALTER TABLE … ADD COLUMN` statements and ignore "duplicate
column" errors, so they are safe to run on every launch.

### Encrypted values

Encrypted TEXT values carry the prefix `enc1:` followed by
`base64(nonce[12] ‖ ciphertext ‖ tag[16])`. Readers branch on the prefix; values
that cannot be decrypted degrade to a locked/empty placeholder.

---

## 21. Sync snapshot format

File name: `phrasexp-library.json`.

Plaintext:

```json
{
  "device": "hostname-or-platform-label",
  "exported_at": "2026-12-04T10:30:00+00:00",
  "folders": [ /* Folder */ ],
  "phrases": [ /* Phrase, including tombstones */ ]
}
```

Encrypted:

```text
PHRASEXP-ENC1:<base64(nonce ‖ ciphertext)>
```

- Cipher: AES-256-GCM.
- Key: PBKDF2-HMAC-SHA256, 600,000 iterations, fixed per-app salt.
- Merge: per-phrase last-writer-wins on `updated_at`.
- Tombstones (`deleted_at` set) propagate deletions.
- Untrusted phrases (`shell`/`file`/`env`) are skipped.
- Settings, counters, clipboard history, and learned corrections are not
  included.

---

## 22. Import/export row formats

### PhraseXp JSON

Same shape as `export_library()`:

```json
{
  "folders": [ ... ],
  "phrases": [ ... ],
  "sensitive_count": 0
}
```

### Plain CSV

```csv
br,Best regards,
sig,"Meeran\nhttps://example.com"
```

Commas inside the text are preserved by CSV quoting; the importer splits on the
first comma only for unquoted legacy input.

### TextExpander CSV

```csv
abbreviation,snippet,label
br,"Best regards,","Sign-off"
```

### Espanso YAML

```yaml
matches:
  - trigger: ":br"
    replace: "Best regards,"
    label: "Sign-off"
```

### AutoHotkey hotstrings

```ahk
:*:br::Best regards,
::sig::Meeran
:x:run::not imported
```

---

## 23. Files and locations

| Path | Contents |
|---|---|
| `<data_dir>/phrasexp.db` | SQLite database. |
| `<data_dir>/images/*.png` | Images pasted into phrase bodies. |
| `<exe_dir>/phrasexp.portable` | Marker enabling portable mode. |
| `<sync_dir>/phrasexp-library.json` | Sync snapshot. |

`<data_dir>` is:

- Linux: `~/.local/share/com.phrasexp.app/`
- macOS: `~/Library/Application Support/com.phrasexp.app/`
- Windows: `%APPDATA%\com.phrasexp.app\`
- Portable: the executable's directory.
