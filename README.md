# PhraseXp

<p align="center">
  <img src="media/phrasexp_logo_teal.png" alt="PhraseXp" width="320">
</p>

**A fast, keyboard-first text expander and productivity tool for developers.**
**Current version: 1.10.7.**

PhraseXp is a cross-platform text expansion tool built with **Rust, Tauri 2, and Svelte**.

> **Documentation:** the [user manual](docs/user-manual.md), [architecture](docs/architecture.md),
> [developer guide](docs/developer-guide.md), [security and privacy](docs/security-and-privacy.md),
> and [IPC/data reference](docs/reference/ipc-and-data.md) cover the current codebase.
> `desktop/HOW_TO_USE.md` is a historical guide kept for reference.

I built it because my preferred text expander, aText Pro, didn't support Linux. After trying several alternatives, I decided to build a tool that combines the features I wanted from **aText, PhraseExpress, and Espanso**, along with developer-focused workflows such as macros, spellcheck, clipboard history, and AI-assisted editing.

## ✨ Features

- ⚡ **Silent autotext** — expand shortcuts automatically as you type

- ⌨️ **Global hotkey popup** — search and insert phrases from anywhere

- 🧩 **Rich macros** — 19 segment types: dates, date math, UUIDs, random values, calculations, clipboard content, nested phrases, input forms, images, shell output, counters, citations, and AI

- ✍️ **As-you-type spellcheck** — fuzzy ranking, learned corrections, offer mode, and per-application exclusions

- 🤖 **AI integration** — use your own OpenAI, Groq, or DeepSeek key, or any OpenAI-compatible endpoint, with editable actions, selection rewriting, and phrase variations

- 📋 **Clipboard history** — quickly retrieve previous clipboard entries

- 📦 **Import / export / sync** — PhraseXp JSON, CSV, TextExpander, Espanso, AutoHotKey, aText, plus folder-based multi-device sync

- 🗂️ **Library tools** — folders, tags, duplicate finder, usage stats, version history, and soft deletes

- 🔐 **Optional encryption** — protect stored data with at-rest encryption

- 🖥️ **Cross-platform** — Linux (primary), Windows, and macOS

- 🔧 **Developer-focused** — snippets, commands, templates, regex triggers, boilerplate, and more

### Platform support

| Capability | Linux | Windows | macOS |
| --- | --- | --- | --- |
| Autotext + spellcheck | ✅ X11; ✅ Wayland via `ydotool` | ✅ | ✅ (needs Accessibility + Input Monitoring grants) |
| Hotkey popup / chooser | ✅ | ✅ | ✅ (popup takes app focus) |
| App-scoped phrases, app exclusions | ✅ | ✅ | ⏳ frontmost-app detection pending (scopes fire globally) |
| Clipboard history | ✅ (native Wayland) | ✅ | ✅ |
| Markdown rich paste | ✅ | ✅ (plain-text fallback if the target ignores HTML) | ✅ |
| At-rest encryption key store | Secret Service | Credential Manager | Keychain |

Known limits (all platforms): the keystroke decoder assumes a **US keyboard
layout**; Secure Input on macOS (password fields) pauses global listening;
elevated Windows windows (admin shells) don't receive synthetic input; and
PhraseXp can't ship in the Mac App Store — the sandbox forbids global event
taps. See `RELEASING.md` for distribution notes.

---

## 🚀 Examples

### Text Expansion

```text
/sig       → Your complete email signature
/ty        → Thank-you response
/followup  → Follow-up email template
```

### Developer Macros

```text
/date      → 15 September 2026
/uuid      → 550e8400-e29b-41d4-a716-446655440000
/calc      → Evaluate an expression
```

Macros can generate dynamic content rather than simply inserting static text.

### AI Editing

Select text anywhere and run a built-in action on it, or write your own:

```text
Grammar check          Rewrite for clarity     Humanize
Professional tone      Friendly / casual tone  Academic tone
Shorter                Expand                  Summarize
Active voice           Passive voice           Define
Optimize prompt        Translate (Tamil ⇄ English)
```

Each action has its own prompt and temperature, both editable. The same
actions can run inside a phrase as an AI macro.

---

## 🛠️ Tech Stack

| Layer            | Technology           |
| ---------------- | -------------------- |
| Desktop          | Tauri 2              |
| Backend          | Rust                 |
| Frontend         | Svelte + Vite        |
| Database         | SQLite / `rusqlite`  |
| Keyboard/Input   | `enigo`, `rdev`      |
| Clipboard        | `arboard`            |
| HTTP             | `reqwest`            |
| Markdown         | `pulldown-cmark`     |
| Expressions      | `meval`              |
| Pattern matching | `regex`              |
| Dates & IDs      | `chrono`, `uuid`     |
| Encryption       | `aes-gcm`, `keyring` |

---

## 💻 Installation

### Download

Installers for every release are on the
[Releases page](https://github.com/emeeran/phrasexp/releases/latest):

| Platform | File |
| --- | --- |
| Ubuntu / Debian | `PhraseXp_<version>_amd64.deb` (`sudo apt install ./PhraseXp_<version>_amd64.deb`) |
| Other Linux | `PhraseXp_<version>_amd64.AppImage` (`chmod +x`, then run it) |
| Windows | `PhraseXp_<version>_x64-setup.exe` or `PhraseXp_<version>_x64_en-US.msi` |
| macOS (Apple Silicon) | `PhraseXp_<version>_aarch64.dmg` |

### Runtime requirements

On Linux, PhraseXp needs `webkit2gtk-4.1` (the `.deb` pulls it in) and
`libxtst6` (present on standard desktop installs; install it if it is missing).
On Wayland it also needs `ydotool` with the `ydotoold` daemon running.

Windows and macOS need no extra runtime packages; the installer covers them.
macOS additionally requires **Accessibility** and **Input Monitoring** grants
(System Settings → Privacy & Security) — without them macOS silently ignores
the listener; the app surfaces this state in its header.

### Build from Source

Prerequisites: Rust (stable), Node.js 20+, and the Tauri 2 system packages for
your platform. On Linux (Ubuntu/Debian):

```bash
sudo apt install libwebkit2gtk-4.1-dev build-essential curl wget file \
  libxdo-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev
```

Then:

```bash
git clone https://github.com/emeeran/phrasexp.git
cd phrasexp/desktop
npm install
npm run tauri dev
```

For a production build:

```bash
cd desktop
npm run tauri build
```

> The root directory has no `package.json`; all npm/Tauri commands run from
> `desktop/`. See the [developer guide](docs/developer-guide.md) for tests,
> linting, release steps, and platform-specific notes.

---

## 🏗️ Architecture

```text
Svelte UI
   │
   │ Tauri IPC
   ▼
Rust Core
   ├── Text Expansion
   ├── Hotkeys
   ├── Macros
   ├── Spellcheck
   ├── Clipboard
   ├── AI Integration
   └── Encryption
        │
        ▼
   SQLite / Keyring
```

The Rust core handles operating-system integration and performance-sensitive functionality, while Tauri and Svelte provide the desktop UI.

---

## 📚 Documentation

| Document | Audience |
| --- | --- |
| [User Manual](docs/user-manual.md) | Installation, phrases, triggers, macros, AI, spellcheck, sync, troubleshooting |
| [Architecture](docs/architecture.md) | Runtime model, expansion pipeline, storage, injection, platforms |
| [Developer Guide](docs/developer-guide.md) | Setup, tests, conventions, extending, releasing |
| [Security & Privacy](docs/security-and-privacy.md) | Threat model, data inventory, encryption, network egress |
| [IPC & Data Reference](docs/reference/ipc-and-data.md) | Tauri commands, events, DTOs, schema, file formats |

---

## 🔒 Privacy & Security

PhraseXp is designed around local-first usage.

- Phrase data is stored locally.

- AI requests use the provider and API key you configure.

- Optional encryption is available for stored data.

- API credentials can be stored using the system keyring.

Review the implementation and documentation for the exact security model before using PhraseXp for sensitive information.

---

## 🗺️ Roadmap

Shipped in the current line:

- [x] Folder-based phrase management with tags, mute, merge, and duplicate cleanup
- [x] 19 macro types, including AI, citations, shell, images, counters, delays, and cursor placement
- [x] Import/export (PhraseXp JSON, CSV, TextExpander, Espanso, AutoHotKey, aText)
- [x] Folder-based multi-device sync with last-writer-wins merging and optional snapshot encryption
- [x] AI actions, selection rewriting, and phrase variations
- [x] Spellcheck with offer mode, learned corrections, and exclusions
- [x] Version history, usage statistics, and soft deletes
- [x] Cross-platform CI and tag-driven release bundles

Open areas:

- [ ] Frontmost-application detection on macOS for per-app scoping
- [ ] Interactive sync conflict resolution (beyond last-writer-wins)
- [ ] Broader non-US keyboard layout support
- [ ] Further Wayland hardening across compositors
- [ ] A counter-reset control and other small library-management polish
- [ ] Expanded AI workflows
- [ ] Continued documentation upkeep

---

## 🤝 Contributing

Contributions are welcome.

If you find a bug, have a feature request, or want to improve PhraseXp:

1. Open an issue describing the problem or proposal.

2. Fork the repository.

3. Create a feature branch.

4. Make your changes and add tests where appropriate.

5. Submit a pull request.

Please check existing issues before opening a new one.

---

## ⭐ Support the Project

If PhraseXp is useful to you, consider **starring the repository** and sharing feedback.

⭐ [Star PhraseXp on GitHub](https://github.com/emeeran/phrasexp)

---

## 📄 License

MIT, as declared in `desktop/package.json`.
