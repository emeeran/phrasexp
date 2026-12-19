# PhraseXp Documentation

PhraseXp is a local-first, keyboard-driven text expander for Linux, Windows, and
macOS. It is a **Tauri 2** desktop application: a Rust core owns storage, global
key listening, spellcheck, clipboard capture, AI calls, and native input
injection; a **Svelte 5** webview provides the interface.

This directory is the documentation hub. The documents are written for the
current codebase (**PhraseXp 1.10.2**) and are organized by audience.

## Start here

| I want to… | Read |
|---|---|
| Install PhraseXp and use it | [User Manual](user-manual.md) |
| Understand how the app is built | [Architecture](architecture.md) |
| Build, test, or contribute | [Developer Guide](developer-guide.md) |
| Call the backend from the frontend, or inspect data formats | [IPC & Data Reference](reference/ipc-and-data.md) |
| Understand the privacy and security model | [Security & Privacy](security-and-privacy.md) |
| See why an expansion or feature is not working | [Troubleshooting](user-manual.md#16-troubleshooting) |

## What PhraseXp does

- **Autotext expansion** — type an abbreviation such as `br,` in any app and it
  is replaced with the phrase, with optional case adaptation and
  delimiter-gated expansion.
- **Search popup** — press a global hotkey, fuzzy-search the library, and insert
  the selected phrase into the focused application.
- **Dynamic macros** — nineteen segment types, including dates, date math,
  random values, counters, clipboard contents, nested phrases, input forms,
  citations, images, shell output, and AI transformations.
- **AI assistance** — bring-your-own-key OpenAI-compatible providers (Groq,
  DeepSeek, OpenAI, custom), editable AI actions, selection rewriting, and AI
  macro segments.
- **Spellcheck** — a local 65K-word dictionary with fuzzy matching, phonetic
  fallback, learned corrections, and optional offer popups.
- **Clipboard history** — bounded text capture with copy-back and
  save-as-phrase.
- **Local-first data** — SQLite storage, optional AES-256-GCM encryption with
  the key in the OS keychain, JSON/CSV/format import and export, and
  folder-based multi-device sync with last-writer-wins merging.

## Documentation map

```
docs/
├── README.md                    ← you are here
├── user-manual.md               ← end-user guide (installation → troubleshooting)
├── architecture.md              ← system design, runtime flows, storage, platforms
├── developer-guide.md           ← setup, tests, conventions, extending, releasing
├── security-and-privacy.md      ← threat model and data-handling details
├── reference/
│   └── ipc-and-data.md          ← Tauri commands, events, DTOs, schema, file formats
├── feature-comparison.md        ← positioning vs PhraseExpress and QuillBot
├── scope-*.md                   ← historical feature scoping documents
├── task-list*.md                ← historical planning documents
└── backlog-resolution-plan.md   ← historical planning document
```

Repository-level documents:

- [`README.md`](../README.md) — project overview and quick start.
- [`RELEASING.md`](../RELEASING.md) — release workflow and code-signing notes.
- [`AUDIT.md`](archive/AUDIT.md) — production-readiness audit (2026-11-21). It records
  fixed blockers and open follow-ups; treat it as the authoritative source for
  known engineering risks rather than a general user guide.
- [`desktop/README.md`](../desktop/README.md) — desktop-specific summary and
  architecture sketch.
- [`desktop/HOW_TO_USE.md`](../desktop/HOW_TO_USE.md) — historical user guide;
  superseded by [`docs/user-manual.md`](user-manual.md).

## Quick facts

| Item | Value |
|---|---|
| Product name | PhraseXp |
| Version in tree | 1.10.2 (`desktop/src-tauri/Cargo.toml`, `tauri.conf.json`, `package.json`) |
| Desktop stack | Tauri 2, Rust 2021, Svelte 5, Vite 6, TypeScript |
| Storage | SQLite via `rusqlite` (bundled), optional AES-256-GCM at-rest encryption |
| Key listening | `rdev` (X11/macOS/Windows) plus an `evdev` fallback on Wayland |
| Input injection | `enigo` (X11/Windows/macOS) and `ydotool` (Wayland) |
| Clipboard | `arboard` (including native Wayland data-control) |
| AI | OpenAI-compatible HTTP via `reqwest` with streaming |
| Default database location | `~/.local/share/com.phrasexp.app/phrasexp.db` on Linux (OS app-data dir elsewhere) |
| Portable mode | `phrasexp.portable` marker next to the executable |

## Build and test at a glance

```bash
cd desktop
npm install
npm run tauri dev          # development app

cd desktop/src-tauri
cargo test                 # Rust unit tests
cargo clippy -- -D warnings

cd desktop
npm run test               # frontend (vitest)
npm run check              # svelte-check / TypeScript
npm run tauri build        # installable bundles
```

See the [Developer Guide](developer-guide.md) for prerequisites, platform
dependencies, release steps, and debugging.

## Keeping documentation accurate

When changing behavior:

1. Update the relevant section of the [User Manual](user-manual.md) if the change
   is user-visible.
2. Update the [IPC & Data Reference](reference/ipc-and-data.md) if commands,
   events, settings, macros, or storage change.
3. Update the [Architecture](architecture.md) document if a subsystem boundary or
   data flow changes.
4. Update [`AUDIT.md`](archive/AUDIT.md) only for audit findings, not feature docs.

The existing `scope-*.md` and `task-list*.md` files are historical planning
artifacts; they are intentionally not rewritten here.
