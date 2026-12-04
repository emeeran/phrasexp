# PhraseXp — desktop (Tauri 2 + Rust + Svelte 5)

A lightweight, local-first text expander in the spirit of PhraseExpress. Type an
abbreviation and it expands into a full phrase, or summon a search popup with a
global hotkey. The **Rust core** owns storage, triggers, spellcheck, clipboard
capture, AI calls, and OS-level input injection; a **Svelte 5** webview provides
the UI. Current version: **1.10.0**.

This file is a desktop-focused developer summary. The authoritative documents
live in [`../docs/`](../docs/):

- [User Manual](../docs/user-manual.md)
- [Architecture](../docs/architecture.md)
- [Developer Guide](../docs/developer-guide.md)
- [Security & Privacy](../docs/security-and-privacy.md)
- [IPC & Data Reference](../docs/reference/ipc-and-data.md)

## Features

- **Phrase library** — folders (create / mute / delete / merge), tags, ordered
  body segments (text + macros), soft-delete, sensitive masking, duplicate
  finder with bulk cleanup, usage statistics, and version history with restore.
  Persisted to local SQLite (`phrasexp.db` in the OS app-data dir).
- **Nineteen macros** — `datetime`, `datemath`, `inputform`, `random`, `math`,
  `clipboard`, `nested`, `env`, `pick`, `file`, `image`, `ai`, `aiaction`,
  `uuid`, `shell`, `cite`, `counter`, `delay`, and `cursor`.
- **Two trigger paths:**
  - *Hotkey → popup:* press the global hotkey (default **Ctrl+Alt+Space**) →
    fuzzy popup near the cursor (subsequence search, abbreviation-first ranking,
    usage-count tiebreak) → pick → it types into the focused app.
  - *Silent autotext:* type an abbreviation anywhere → it is erased and the
    expansion is typed. Per-trigger **execute mode**: immediately (default) or
    after a delimiter (Space/Enter/Tab/`,` `.` `;` `:` `!` `?`) — the delimiter
    is erased and re-typed around the expansion, so `sig` inside "signature"
    never fires. Case adaptation is per-phrase (match-typed / always / never)
    with a global default. Regex autotext triggers are also supported.
- **Spellcheck** — a bundled 65K-word dictionary with a SymSpell
  symmetric-delete index, Damerau-Levenshtein verification, Soundex fallback,
  frequency and bigram ranking, and case preservation. Three aggressiveness
  modes (conservative / normal / aggressive), ignore words, per-app exclusions,
  a toggle hotkey (default **Control+Shift+Space**), **Left-arrow undo**, and a
  learned-corrections list.
- **AI integration** — bring-your-own-key, OpenAI-compatible. Groq / DeepSeek /
  OpenAI / custom presets, a model picker with refresh, editable AI actions,
  selection rewriting with replace/insert/copy/retry/discard, and phrase
  variations. Default provider: Groq.
- **Citations** — `cite` macro looks up DOI/URL/title metadata on Crossref and
  formats APA, MLA, or Chicago.
- **Clipboard history** — auto-captures text into a bounded history with
  configurable max entry length and entry count (defaults 10000 chars / 100
  entries; `0` = unlimited).
- **Markdown phrases** — authored as Markdown, delivered as a formatted HTML
  paste (Ctrl+V) with a plain-text fallback.
- **Per-phrase hotkeys & app-scoping** — bind a phrase to a dedicated shortcut,
  and optionally restrict it to windows whose title contains a substring.
- **Import / export / sync** — import CSV, PhraseXp JSON, AutoHotKey, aText,
  TextExpander, or Espanso; export the full library as JSON or text-only
  CSV/TextExpander/Espanso; sync through a folder with last-writer-wins merging
  and optional AES-256-GCM snapshot encryption.
- **Settings** — sectioned sidebar (Features / Spellcheck / Data / Folders /
  Shortcuts / About), dark/light/sepia themes, launch-on-login.
- **Tray** — closing the window hides to tray; the app keeps running.

## Run (development)

```bash
cd desktop
npm install
npm run tauri dev
```

Requires Rust (stable), Node.js 20+, and the Tauri 2 system dependencies. On
Linux (Ubuntu/Debian):

```bash
sudo apt install libwebkit2gtk-4.1-dev build-essential curl wget file \
  libxdo-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev
```

The first build fetches and compiles dependencies (several minutes).

## Build (installable)

```bash
cd desktop
npm run tauri build
# bundles in desktop/src-tauri/target/release/bundle/
```

## Test and lint

```bash
cd desktop && npm run test          # frontend unit tests (Vitest, fuzzy search)
cd desktop && npm run check         # svelte-check + TypeScript
cd desktop/src-tauri && cargo test  # Rust unit tests
cd desktop/src-tauri && cargo clippy --all-targets -- -D warnings
```

See the [Developer Guide](../docs/developer-guide.md) for the full command list,
CI behavior, and release steps.

## Portable mode

By default the database lives in the OS app-data dir
(`~/.local/share/com.phrasexp.app/phrasexp.db` on Linux). To run portably (for
example from a USB stick), create an empty `phrasexp.portable` marker next to
the executable:

```bash
touch /path/to/phrasexp.portable
```

When the marker is present, the database and `images/` directory are read from
and written next to the executable instead of the app-data dir.

## At-rest encryption (optional)

**Settings → Features → Encrypt sensitive data at rest** AES-256-GCM encrypts
sensitive phrase bodies, version snapshots of sensitive phrases, the AI API key,
the sync passphrase, and clipboard history in the database. The random key is
created on first use and held in the OS keychain (`keyring` crate). Enabling or
disabling the setting re-encrypts or decrypts existing rows in place. When the
keychain is unavailable the switch cannot take effect and the UI warns; data
stays plaintext and nothing is lost.

## Platform notes

| Platform | Silent autotext | Hotkey + popup injection | Notes |
|---|---|---|---|
| **Linux / X11** | ✅ `rdev` (XRecord) | ✅ `enigo` (XTest) | Works without extra privileges. `xdotool` enables window-title scoping. |
| **Linux / Wayland** | ✅ `evdev` listener | ✅ `ydotool` (uinput) | Needs membership in the `input` group for `/dev/input` and `ydotool` + `ydotoold` for injection. Falls back to `rdev` when evdev is unavailable. |
| **Windows** | ✅ `rdev` | ✅ `enigo` | Elevated target apps require matching elevation. |
| **macOS** | ✅ `rdev` | ✅ `enigo` | Requires **Accessibility** and **Input Monitoring** permissions. Secure Input pauses listening; frontmost-app detection is not implemented yet. |

## Privacy / trust

The silent-autotext listener is a global key handler by construction. It matches
only registered abbreviations and never writes raw keystrokes to disk. Clipboard
capture stores copied text locally only. Network requests happen only for
features the user opts into: AI calls (the configured provider), citation
lookups (Crossref), and sync through a user-chosen folder. See
[Security & Privacy](../docs/security-and-privacy.md) for the full model.

## Architecture

```text
desktop/
  src/                      Svelte 5 SPA (Library, Popup, AI, Settings)
    lib/                    typed invoke() wrappers, shared types, fuzzy search
  src-tauri/
    src/
      domain/               models, pure expansion logic, citations, errors
      db/                   rusqlite repository, migrations, encryption
      triggers/
        autotext/           listener, abbreviation index, spellcheck, offer flow
        clipboard.rs        arboard poller
        inject.rs           Injector: enigo (X11/Win/macOS) + ydotool (Wayland)
        ai.rs               OpenAI-compatible streaming client
        app_context.rs      focused-window title and scope matching
        evdev_listen.rs     passive Linux key reader for Wayland
      commands.rs           Tauri command surface (frontend ↔ Rust)
      sync.rs               folder snapshot merge and encryption
      lib.rs                app setup: settings, hotkeys, tray, autostart
    capabilities/           scoped IPC permissions
    migrations/0001_init.sql
```

See [Architecture](../docs/architecture.md) for process/thread details and
[IPC & Data Reference](../docs/reference/ipc-and-data.md) for every command and
event.
