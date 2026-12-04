# PhraseXp 1.10: A Local-First Text Expander That Works at the Speed of Thought

*December 4, 2026 · 10 min read*

Most of us type the same things over and over: greetings, signatures, support replies, code snippets, meeting notes, invoice details, links we can never remember. Text expanders exist to make that repetition disappear. PhraseXp is a new take on the idea — a keyboard-first, local-first text expander that runs natively on Linux, Windows, and macOS.

PhraseXp is built with a Rust core and a Tauri 2 / Svelte 5 interface. The Rust side owns storage, global key listening, spellcheck, clipboard capture, AI calls, and OS-level input injection. The result is an app that feels less like a separate tool and more like an extension of your keyboard.

This post walks through what PhraseXp 1.10 can do.

---

## Type less, say more

At its core, PhraseXp turns short abbreviations into full phrases.

Type `br,` in an email and it becomes:

```text
Best regards,
Meeran
```

Type `sig` and get your complete signature. Type `addr` and get a formatted address block. Expansion happens directly in the application you are already using, whether that is a browser, an editor, a terminal, a chat app, or an email client.

A few details make the basics feel polished:

- **Case adaptation.** Type `BR,` and PhraseXp can expand to `BEST REGARDS,`; type `Br,` and get `Best regards,`. The shape of what you typed is preserved.
- **Delimiter-gated expansion.** Set a phrase to trigger only after a delimiter such as Space, Enter, Tab, or punctuation. That means `sig` expands on `sig␣` but never fires in the middle of the word "signature".
- **Regex triggers.** For power users, an abbreviation can be a regular expression, enabling patterns rather than fixed strings.
- **Per-phrase hotkeys.** Bind a phrase to its own global shortcut when typing an abbreviation is not the right fit.
- **App scoping and exclusions.** Restrict a phrase to windows whose title contains a certain substring, or disable expansion entirely in apps such as password managers and terminals.

## A search popup for everything you have saved

Not every phrase has an abbreviation. Sometimes you know what you want but not what you called it.

Press the global popup hotkey — `Control+Alt+Space` by default — and a search window appears near the cursor. Start typing and PhraseXp fuzzy-matches names and abbreviations. `adr` can find "Address block"; an abbreviation prefix gets a ranking boost; ties are broken by how often you use the phrase.

Press Enter and the phrase is typed into the app you came from. If the phrase contains an input form, the popup switches to a small form and asks for the missing values first.

The same popup handles ambiguous triggers: if several phrases share an abbreviation, PhraseXp shows a chooser instead of guessing.

## Nineteen macros that do the boring parts

Static text is only the beginning. PhraseXp phrases can contain dynamic macros that are evaluated at expansion time. There are nineteen segment types in 1.10:

| Macro | What it does |
|---|---|
| `datetime` | Insert the current date and time in any format. |
| `datemath` | Insert a date offset by days — yesterday, next week, a deadline. |
| `inputform` | Ask for text, a selection, or a checkbox at trigger time. |
| `random` | Pick a random number in a range. |
| `math` | Evaluate an arithmetic expression. |
| `clipboard` | Insert the current clipboard contents. |
| `nested` | Insert another phrase's expansion, with cycle protection. |
| `env` | Insert an environment variable. |
| `pick` | Choose one option at random from a list. |
| `file` | Insert the contents of a text file. |
| `image` | Insert a PNG image stored with the library. |
| `ai` | Generate text from a prompt using your configured AI provider. |
| `aiaction` | Run a reusable, editable AI action against the clipboard. |
| `uuid` | Generate a fresh UUID v4. |
| `shell` | Run a command and insert its output, with a timeout and output cap. |
| `cite` | Look up a DOI, URL, or title on Crossref and format it in APA, MLA, or Chicago. |
| `counter` | Insert a persistent, auto-incrementing number — useful for invoices and tickets. |
| `delay` | Pause between segments so slower apps can keep up. |
| `cursor` | Place the caret back at a chosen point in the expansion. |

A single phrase can combine these. A meeting-notes template might insert today's date, ask for the attendees, generate a UUID for the note ID, and leave the cursor in the action-items section. An invoice template might combine a customer input form, a persistent counter, date math, and a total calculated from an expression.

Macros are edited through the same visual editor as ordinary text, so you do not have to hand-write JSON unless you want to.

## AI that uses your key, not your data

PhraseXp includes optional AI features built around an OpenAI-compatible API. Bring your own key from Groq, DeepSeek, OpenAI, or a custom endpoint. Requests go directly from your machine to the provider you configure; there is no PhraseXp account or proxy in the middle.

AI shows up in several places:

- **AI macros inside phrases.** Generate a subject line, rewrite a paragraph, summarize clipboard text, or translate a message as part of an expansion.
- **Reusable AI actions.** Thirteen built-in actions cover grammar, clarity, professional and casual tone, humanizing, academic tone, prompt optimization, shortening, expanding, summarizing, translation, and active/passive voice. All of them are editable, and you can add your own.
- **Selection rewriting.** Select text in any app and press the selection hotkey (`Control+Alt+W` on fresh installs; older installs may still use `Control+Alt+A`). Choose an action, watch the result stream in, then replace, insert, copy, retry, or discard it.
- **Variations.** In the phrase editor, generate several rewrites of a phrase and turn them into a `pick` macro. Each expansion can sound a little different.
- **Review sentence.** An opt-in feature that sends a just-completed sentence to your AI provider for a grammar pass and offers a correction through the spellcheck popup. It is off by default because it sends typed text off-device.

You can also set a global "brand voice" instruction so every AI request follows the same tone and style rules. Temperature and max-token limits are configurable, and the connection can be tested before you rely on it.

## Spellcheck that learns how you write

PhraseXp's spellchecker is independent of the text expander and works as you type.

It ships with a 65,000-word English dictionary. The 25,000 most common words are fuzzy-indexed for fast correction; the rest are recognized so rare but valid words are not flagged. Candidate matching uses a SymSpell symmetric-delete index with Damerau-Levenshtein verification, where a transposition counts as a single edit. Longer words can fall back to Soundex phonetic matching.

Ranking considers word frequency, bigram context, QWERTY keyboard adjacency, and the case you typed. That means `teh` becomes `the`, `adn` becomes `and`, and `a lto` can become `a lot`.

Spellcheck also avoids breaking things that are not prose: URLs, email addresses, file paths, code-like tokens, and abbreviations are left alone. You can add words to an ignore list, exclude apps by window-title substring, choose conservative/normal/aggressive aggressiveness, and toggle the whole feature with `Control+Shift+Space`.

Two details make it pleasant in practice:

- **Offer mode.** Instead of silently replacing a word, PhraseXp can show a small popup with ranked candidates and a live diff. Press `1`–`9` to choose, Enter to accept, Esc to dismiss, Backspace to delete the word, or `d`/`+` to add it to the dictionary.
- **Undo and learning.** Accepted corrections are learned. If you immediately press Left Arrow after a correction, PhraseXp undoes it and stops correcting that word again.

## A library that stays organized

A text expander is only useful if you can find things later. PhraseXp includes:

- **Folders** with create, rename, mute, merge, and delete. Muting a folder stops its phrases from triggering without deleting anything.
- **Tags** and `#tag` search filters.
- **Fuzzy search** across names and abbreviations, with usage-aware ranking.
- **Duplicate finder** that groups phrases with identical first text and lets you delete all but the first.
- **Usage statistics** showing your most-used phrases and phrases that have never been expanded.
- **Version history** with up to 50 snapshots per phrase and one-click restore.
- **Soft delete** for phrases, so deletion can propagate through sync without losing history immediately.
- **Sensitive phrases** whose bodies are masked in the library list and encrypted at rest when encryption is enabled.

## Rich snippets, images, and clipboard history

Phrases can be plain text or Markdown. Markdown phrases are rendered to HTML and pasted as formatted content, with a plain-text fallback for apps that do not accept rich text. Tables, strikethrough, and task lists are supported.

Images can be pasted into a phrase body and inserted as PNGs during expansion. This is useful for screenshots, logos, and small diagrams that you reuse often.

Clipboard history is built in. PhraseXp captures copied text into a bounded local history — 10,000 characters and 100 entries by default, both configurable, with `0` meaning unlimited. You can copy an old entry back to the clipboard or turn it into a phrase. History is text-only and stays on your machine.

## Import, export, and sync without a subscription

PhraseXp is designed to fit into an existing workflow rather than lock you in.

**Import** supports:

- PhraseXp JSON backups
- Plain CSV
- TextExpander CSV
- Espanso YAML
- AutoHotkey hotstrings
- aText JSON backups and binary `.atext` files

**Export** supports:

- A full-fidelity PhraseXp JSON backup with folders, macros, triggers, tags, and sensitivity
- Text-only CSV, TextExpander CSV, and Espanso YAML for moving snippets to other tools

Format exports intentionally skip macros, images, and regex triggers because those have no honest representation in the target format. PhraseXp reports how many snippets were exported and how many were skipped.

**Sync** is folder-based. Point PhraseXp at a directory — a Syncthing or WebDAV mount, a git repository, a USB drive, or any shared folder — and it keeps a `phrasexp-library.json` snapshot in sync across devices. Merging is per-phrase last-writer-wins on `updated_at`, deletions propagate as tombstones, and unknown folders get a `Synced` placeholder. If you want the snapshot encrypted, set a passphrase and PhraseXp seals it with AES-256-GCM under a PBKDF2-HMAC-SHA256 key. Every device sharing the folder must use the same passphrase.

The sync path is stored until you change it. Saving unrelated settings will not clear or revert it.

## Local-first by default

PhraseXp stores everything in SQLite in your OS application-data directory. There is no account, no mandatory cloud, and no telemetry service in the middle of your typing.

Optional at-rest encryption protects sensitive phrase bodies, version snapshots of sensitive phrases, the AI API key, the sync passphrase, and clipboard history. The data-encryption key lives in the OS keychain: Secret Service on Linux, Keychain on macOS, and Credential Manager on Windows. If the keychain is unavailable, the app still runs, but encryption is inert and the UI says so.

Network traffic only happens for features you explicitly enable:

- AI requests to the provider you configure
- Citation lookups to Crossref when a `cite` macro runs
- Sync through the folder you choose

Imported and synced content is treated as untrusted. Phrases containing `shell`, `file`, or `env` macros are refused from JSON import and from sync, so a shared library cannot silently become an execution vector.

## Cross-platform, with real platform notes

PhraseXp runs on Linux, Windows, and macOS.

- **Linux X11** uses `rdev` for listening and `enigo` for injection, with no extra privileges.
- **Linux Wayland** can use a passive `evdev` listener and `ydotool` for injection. This requires membership in the `input` group and a running `ydotoold`.
- **Windows** uses `rdev` and `enigo`. Elevated target apps need PhraseXp to run at the same elevation.
- **macOS** requires Accessibility and Input Monitoring permissions. Secure Input pauses global listening, and frontmost-application detection for per-app scoping is not implemented yet.

The keystroke decoder currently assumes a US keyboard layout on all platforms. That is an honest limitation, not a hidden one.

PhraseXp also has a system tray, optional launch-on-login, start-minimized mode, and a portable mode triggered by placing a `phrasexp.portable` marker next to the executable.

## Who is it for?

PhraseXp is for people who type for a living: developers, support teams, writers, researchers, accountants, sales teams, and anyone who maintains a personal library of reusable text.

It is especially appealing if you:

- want your snippets and clipboard history to stay on your machine
- work across Linux, Windows, and macOS
- like the idea of AI assistance but want to use your own provider and key
- need more than static text replacement — forms, dates, counters, citations, images, and shell output
- have an existing snippet library in TextExpander, Espanso, AutoHotkey, aText, or CSV

## Getting started

Install the bundle for your platform, or build from source:

```bash
git clone https://github.com/emeeran/phrasexp.git
cd phrasexp/desktop
npm install
npm run tauri dev
```

On first launch, PhraseXp creates its local database, starts the tray icon, and opens the Library. Create a phrase, give it an abbreviation, and try it in another app. Then open the Macros page to see what else a phrase can do.

The full documentation is in the repository:

- [User Manual](../docs/user-manual.md)
- [Architecture](../docs/architecture.md)
- [Developer Guide](../docs/developer-guide.md)
- [Security & Privacy](../docs/security-and-privacy.md)
- [IPC & Data Reference](../docs/reference/ipc-and-data.md)

PhraseXp 1.10 is a text expander for people who want their tools to keep up — locally, privately, and without getting in the way.
