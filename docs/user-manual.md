# PhraseXp User Manual

**Version covered:** PhraseXp 1.10.2
**Applies to:** Linux (primary), Windows, macOS

PhraseXp is a local-first text expander. You type a short abbreviation in any
application and PhraseXp replaces it with a phrase; alternatively you summon a
search popup with a global hotkey. Phrases can contain dynamic macros, AI
transformations, formatted Markdown, images, and interactive input fields.

Everything is stored locally in SQLite. The only network traffic is what you
explicitly enable: AI calls, citation lookups, and the folder-based sync you
configure.

---

## Contents

1. [Installation](#1-installation)
2. [First launch](#2-first-launch)
3. [The interface](#3-the-interface)
4. [Creating phrases](#4-creating-phrases)
5. [Triggering phrases](#5-triggering-phrases)
6. [Macros](#6-macros)
7. [Markdown phrases](#7-markdown-phrases)
8. [AI features](#8-ai-features)
9. [Spellcheck](#9-spellcheck)
10. [Clipboard history](#10-clipboard-history)
11. [Organizing the library](#11-organizing-the-library)
12. [Settings reference](#12-settings-reference)
13. [Backup, import, export, and sync](#13-backup-import-export-and-sync)
14. [System tray, startup, and portable mode](#14-system-tray-startup-and-portable-mode)
15. [Keyboard shortcuts](#15-keyboard-shortcuts)
16. [Troubleshooting](#16-troubleshooting)
17. [Privacy and security](#17-privacy-and-security)
18. [Known limitations](#18-known-limitations)
19. [FAQ](#19-faq)
20. [Glossary](#20-glossary)

---

## 1. Installation

### 1.1 Linux (Ubuntu/Debian package)

Install the generated `.deb`:

```bash
sudo apt install ./PhraseXp_1.10.2_amd64.deb
```

Then launch **PhraseXp** from the application menu, or run:

```bash
phrasexp
```

The package pulls in the required WebKitGTK and GTK libraries. Depending on your
distribution, install these runtime packages if they are not already present:

```bash
sudo apt install libwebkit2gtk-4.1-0 libgtk-3-0 libayatana-appindicator3-1
```

Optional Linux helpers:

| Helper | Why it is needed |
|---|---|
| `xdotool` | Focused-window title detection for per-app phrase scoping and app exclusions on X11. |
| `ydotool` + `ydotoold` | Synthetic keyboard/mouse input on Wayland, where X11 injection is unavailable. |
| `input` group membership | Lets the fallback `evdev` key listener read `/dev/input` on Wayland. Add yourself with `sudo usermod -aG input "$USER"`, then log out and back in. |

### 1.2 Linux (AppImage and other bundles)

Tauri can produce an AppImage. Make it executable and run it:

```bash
chmod +x PhraseXp_1.10.2_amd64.AppImage
./PhraseXp_1.10.2_amd64.AppImage
```

The same runtime dependencies apply. If the AppImage fails to start on a minimal
system, install the WebKitGTK/GTK packages listed above.

### 1.3 Windows

Use the MSI or NSIS installer produced by the release workflow. No extra runtime
packages are required. Windows may show a SmartScreen warning for an unsigned
build; choose **More info → Run anyway** if you trust the build.

Notes:

- Elevated windows (applications started with "Run as administrator") do not
  receive synthetic input from normal-privilege applications. Run PhraseXp at
  the same privilege level as the target app if you need expansion there.
- A second launch focuses the existing instance instead of starting a second
  keyboard listener.

### 1.4 macOS

Use the `.dmg` and drag PhraseXp to Applications. On first launch grant:

1. **System Settings → Privacy & Security → Accessibility**
2. **System Settings → Privacy & Security → Input Monitoring**

Without both grants, macOS silently drops global keystrokes: the header status
shows **blocked** even though the listener thread is running. Restart PhraseXp
after granting permission.

Additional macOS notes:

- Password fields (Secure Input) temporarily pause global listening. The header
  tooltip reports when Secure Input is active.
- There is no keyboard grab. Popups take application focus and return focus to
  the text field when they close.
- Frontmost-application detection for per-app scoping is not implemented yet;
  scoped phrases fire globally.
- PhraseXp cannot be distributed through the Mac App Store because the sandbox
  forbids global event taps.

### 1.5 Build from source

Prerequisites: Rust (stable), Node.js 20+, and the Tauri 2 system dependencies
for your platform.

```bash
git clone https://github.com/emeeran/phrasexp.git
cd phrasexp/desktop
npm install
npm run tauri dev
```

Production bundles:

```bash
cd desktop
npm run tauri build
```

Linux additionally needs `libwebkit2gtk-4.1-dev`, `libxtst`/`libxdo-dev`, and the
usual Tauri build toolchain. See the [Developer Guide](developer-guide.md) for
the complete list and CI commands.

---

## 2. First launch

On first launch PhraseXp:

1. Creates its SQLite database in the OS application-data directory:
   - Linux: `~/.local/share/com.phrasexp.app/phrasexp.db`
   - macOS: the app's `Application Support/com.phrasexp.app/` directory
   - Windows: the app's `AppData` directory
2. Starts the background keyboard listener, clipboard poller, and tray icon.
3. Opens the main window on the **Library** page.

The app remembers the last page you visited.

### Data files

| File / directory | Purpose |
|---|---|
| `phrasexp.db` | Folders, phrases, triggers, settings, clipboard history, version snapshots, learned spellcheck pairs, counters, and AI actions. |
| `images/` | PNG images pasted into phrase bodies. |
| `phrasexp.log` | Error log: failed injections, sync, keychain, migration and index problems. Never contains typed text. Rotates to `phrasexp.log.old` at 512 KB. Check here first when something silently stops working. |
| `phrasexp.portable` | Optional marker file: when placed next to the executable, the database and images live in that folder instead. |
| `phrasexp-library.json` | Optional sync snapshot, created in the sync folder you configure. |

### Permissions by platform

| Platform | What PhraseXp needs |
|---|---|
| Linux X11 | Nothing beyond the normal desktop session; the listener uses XRecord and injection uses XTest. |
| Linux Wayland | `input` group for `evdev` listening and `ydotoold` for injection. `xdotool` for window-title scoping. |
| Windows | Normal user session. Elevated target apps need matching elevation. |
| macOS | Accessibility and Input Monitoring grants. |

---

## 3. The interface

The main window is a **sidebar + page** layout.

### 3.1 Sidebar

The icon rail switches between five pages:

| Page | Purpose |
|---|---|
| **Library** | Browse, search, create, edit, test, and organize phrases. |
| **Clipboard** | Browse captured clipboard text, copy entries back, or turn one into a phrase. |
| **Macros** | Reference gallery of macro kinds and examples. |
| **AI** | Provider configuration, model selection, API key, connection test, and AI action editing. |
| **Settings** | Module switches, spellcheck options, data tools, folders, shortcut reference, and About. |

### 3.2 Header

- **Autotext status dot** — `live` when the listener is enabled and receiving
  events; `blocked` when it is enabled but not receiving keys; `off` when the
  text expander module is disabled. Hover for the platform-specific fix.
- **Spellcheck dot** — `spell` with an on/off color.
- **Theme button** — cycles dark → light → sepia.

### 3.3 Status bar

The bottom bar shows the number of phrases, folders, and clips, plus whether
autotext is on.

### 3.4 Library layout

The Library page has three resizable panes:

1. **Folder drawer** (left) — filter by folder, create folders, and collapse the
   drawer to a rail to give the other panes more room. The width and collapsed
   state are remembered.
2. **Phrase list** (center) — search, sort, and phrase cards. Each card can show
   the abbreviation, a `×N` usage badge, a **sensitive** badge, tags, and action
   buttons (**Copy**, **History**, **Delete**).
3. **Detail pane** (right) — the phrase editor while editing; otherwise the
   **Test expansion** panel.

Drag the divider handles to resize columns. Widths are stored locally.

### 3.5 Keyboard behavior in the phrase list

| Key | Action |
|---|---|
| **↑ / ↓** | Move the active phrase. |
| **Enter** or **Space** | Edit the active phrase. |
| **Delete** | Delete the active phrase. |

---

## 4. Creating phrases

### 4.1 Quick Add

The Quick Add bar at the top of the Library is the fastest path:

```
[>emg]  →  [emeeranjp@gmail.com]  [Add]
```

1. Enter the **trigger** in the left box. A distinctive prefix such as `>`, `;`,
   or `:` avoids accidental mid-word expansion.
2. Enter the **expansion** in the right box.
3. Press **Enter** in the expansion box or click **Add**.

Quick Add creates a phrase whose name is the beginning of the expansion. If no
folder exists yet, it creates a **Snippets** folder automatically. The trigger is
saved as an immediate autotext trigger.

### 4.2 The full editor

Click **+ New phrase**, or click an existing phrase card, to open the editor in
the detail pane.

| Field | Meaning |
|---|---|
| **Name** | Label shown in the phrase list and search results. |
| **Folder** | Folder that owns the phrase. |
| **Content type** | `Plain text` (typed) or `Markdown` (delivered as formatted HTML). |
| **Case adaptation** | Per-phrase override: `Match typed` (follow the global toggle), `Always`, or `Never`. See [Case adaptation](#52-case-adaptation). |
| **Autotext abbreviation** | The text you type to trigger the phrase, e.g. `br,` or `/sig`. |
| **Hotkey** | Optional global shortcut that directly injects the phrase. |
| **Regex abbreviation** | Treat the abbreviation as a regular expression matched against the end of the typed buffer. |
| **Expand** | `Immediately` or `After Space or punctuation` (literal abbreviations only). |
| **App scope** | Optional window-title substring: the phrase is active only when the focused window title contains it. |
| **Tags** | Free-form labels. Search with `#tag`. |
| **Sensitive** | Masks the preview in lists and encrypts the body at rest when encryption is enabled. |
| **Body** | Ordered list of text and macro segments. |

The editor shows a **live preview** of literal text, a **✨ Variations** button
for AI rewrites, and a segment list with move-up, move-down, and remove
controls. Press **Ctrl+Z** while editing to undo body changes.

### 4.3 Building a body

A phrase body is an ordered list of **segments**:

- **Text** — literal text, including line breaks.
- **Macro** — a dynamic segment such as a date, input prompt, clipboard insert,
  or AI call.

Use **+ Segment** to open the grouped picker:

- **Basics** — Text
- **Date & numbers** — Date/time, Date math, Random number, Math, Pick from list,
  Counter, Delay, Cursor position
- **Context** — Clipboard, Environment variable, File contents, Nested phrase,
  UUID, Shell command, Citation
- **Interactive** — Input form
- **AI** — Custom prompt plus one entry per configured AI action

Segments are expanded in order. Text and macro results are spliced together.

### 4.4 Images

Paste a PNG image anywhere in the phrase editor and PhraseXp stores it in the
application data directory and adds an `image` macro segment. On expansion the
image is pasted into the target application.

Image files are not embedded in JSON exports or format exports; those exporters
skip or cannot represent them.

### 4.5 Saving

Click **Save**. Saving rebuilds the abbreviation index immediately, so the phrase
starts triggering without a restart. If the abbreviation is already used by
another live phrase, the editor asks for confirmation because both phrases will
trigger and a chooser will appear on every use.

---

## 5. Triggering phrases

### 5.1 Silent autotext

With **Text Expander → Enabled** on, type a phrase's abbreviation in any
application. PhraseXp detects it, erases it, and types the expansion.

Example: type `br,` and it becomes:

```
Best regards,
Meeran
```

The listener never logs or stores raw keystrokes; it only checks whether the
recent buffer ends with a registered abbreviation. The internal buffer is capped
at 64 characters, so extremely long abbreviations never fire.

### 5.2 Case adaptation

Case adaptation shapes the expansion to the case of the abbreviation:

| Typed | Output shape |
|---|---|
| `br,` | Body as written (lowercase) |
| `Br,` | First letter capitalized |
| `BR,` | Entire body uppercased |

Control it globally with **Settings → Features → Case adaptation**, or per phrase
with **Case adaptation → Match typed / Always / Never**.

### 5.3 Delimiter-gated expansion

Immediate triggers fire as soon as the abbreviation ends. That can be undesirable
for plain words: `sig` would fire inside `signature`.

Set the phrase's **Expand** option to **After Space or punctuation**. The
abbreviation is parked until the next key:

- Delimiters that fire the phrase: **Space, Enter, Tab, `,` `.` `;` `:` `!` `?`**
- Any other key cancels the pending match and typing continues normally.

The delimiter is erased together with the abbreviation, the expansion is
inserted, and the delimiter is re-typed afterward. `sig␣` therefore produces the
expansion followed by a space, while `signature` types through untouched.

Regex triggers ignore this mode and always fire immediately.

### 5.4 Regex triggers

Tick **Regex abbreviation** and write a pattern instead of a literal
abbreviation. A phrase fires when the pattern matches the **end** of the typed
buffer.

Examples:

| Pattern | Matches |
|---|---|
| `:[a-z]+` | `:wave`, `:smile`, `:party` |
| `\d{4}` | Any four-digit sequence |
| `\bTODO\b` | The word TODO at the end of the buffer |

Use regex for families of triggers. Literal triggers are faster and easier to
reason about.

### 5.5 Search popup

Press the popup hotkey (default **Control+Alt+Space**) from any application.

- The popup appears near the cursor.
- Type to fuzzy-search names and abbreviations, or use `#tag` to filter by tag.
- **↑ / ↓** moves the selection.
- **Enter** inserts the selected phrase into the focused application.
- **Esc** dismisses the popup.
- In the search box, `#tag` filters by tag. Multiple tags are ANDed:
  `#sales #invoice` shows phrases carrying both tags.

Search is subsequence-based: `adr` can match "Address block", and abbreviation
prefixes receive a strong ranking bonus. Ties are broken by usage count.

If the selected phrase contains an **input form** macro, the popup switches to a
form: fill in the fields and confirm. See [Input forms](#65-input-forms).

### 5.6 Multi-match chooser

If several phrases share the same abbreviation, typing it opens a chooser popup
listing the candidates. Use **↑ / ↓** and **Enter** to pick one. The editor warns
when you save a duplicate abbreviation.

### 5.7 Per-phrase hotkeys

Set the **Hotkey** field in the phrase editor to a chord such as
`ctrl+shift+b`. The shortcut injects that phrase system-wide without opening a
popup.

Hotkey grammar:

- Modifiers: `Control`/`Ctrl`, `Shift`, `Alt`/`Option`/`Opt`,
  `Meta`/`Super`/`Win`/`Cmd`/`Command`.
- Keys: letters `a`–`z`, digits `0`–`9`, `f1`–`f12`, `Space`, `Enter`/`Return`,
  `Tab`, `Backspace`, `Escape`/`Esc`, and `Comma` or `,`.
- Examples: `ctrl+shift+b`, `Control+Alt+1`, `Meta+Shift+K`.

On Linux, chords are routed through PhraseXp's key listener because the global
shortcut plugin is X11-only. That listener supports letters, `f1`–`f12`,
`Space`, and `Comma`; prefer those key choices for Linux and Wayland. Windows
and macOS use the OS shortcut registration path first and accept the full list.

### 5.8 App-scoped phrases and exclusions

**App scope** is a case-sensitive substring of the focused window title. The
phrase is active only while the title contains it.

- Linux: requires `xdotool`.
- Windows: uses the foreground window title.
- macOS: frontmost-app detection is not implemented; scoped phrases fire
  globally.
- If the title cannot be detected, the phrase is treated as active rather than
  being silently blocked.

Use **Settings → Features → Never expand in** for the opposite: a list of
window-title substrings where all autotext expansion and per-phrase hotkey
injection are disabled (for example password managers or terminals). This is
separate from a phrase's own app scope and separate from spellcheck's
**Exclude apps** list.

### 5.9 Repeat the last expansion

Press **Control+Alt+R** to re-deliver the last successful expansion into the
currently focused application. This is useful when an expansion landed in the
wrong window or when you need the same output twice. The recording is capped at
64 KB and is kept until the next successful delivery.

### 5.10 Test without typing

The **Test expansion** panel in the Library's detail pane resolves a trigger
without injecting it:

1. Choose `autotext` or `hotkey`.
2. Enter the abbreviation or chord.
3. Click **Expand**.

If the phrase needs input-form fields, the panel asks for them first. This is the
safest way to verify a phrase before using it in another application.

### 5.11 Copy instead of typing

Each phrase card has a **Copy** button. It expands the phrase and puts the result
on the clipboard without injecting it. Use this when an application blocks
synthetic input, or when you want to paste manually.

---

## 6. Macros

Macros are dynamic segments evaluated at expansion time. The current macro set
contains nineteen types.

### 6.1 Macro reference

| Macro | Fields | Output / behavior |
|---|---|---|
| `datetime` | `format` | Current local date/time. Default format `%d-%m-%Y %H:%M`. |
| `datemath` | `days_offset`, `format` | Local date shifted by N days. Default offset `0`, format `%d-%m-%Y`. |
| `inputform` | `field`, `kind`, `options` | Prompts for a value: `text`, `select`, or `checkbox`. |
| `random` | `min`, `max` | Uniform random integer in the inclusive range. Defaults `0`–`100`. |
| `math` | `expr` | Evaluates an arithmetic expression with `meval`. Integers print without a decimal point. |
| `clipboard` | — | Inserts the current clipboard text. |
| `nested` | `phrase_id` | Expands another phrase inline. Maximum nesting depth is 8. |
| `env` | `var` | Inserts an environment variable. Unset variables produce an empty string. |
| `pick` | `options` | Picks one option at random. |
| `file` | `path` | Inserts the file's contents. Expansion fails if the file cannot be read. |
| `image` | `path` | Pastes a PNG image stored by PhraseXp. |
| `ai` | `prompt` | Sends a prompt to the configured AI endpoint and inserts the response. `{clipboard}` is replaced with clipboard text. |
| `aiaction` | `action_id` | Runs a stored AI action against the current clipboard/selection text. |
| `uuid` | — | Fresh random UUID v4. |
| `shell` | `command` | Runs `sh -c` (Linux/macOS) or `cmd /C` (Windows) and inserts trimmed stdout. |
| `cite` | `source`, `style` | Formats a citation for a DOI, URL, or title in APA, MLA, or Chicago style. |
| `counter` | `name` | Persistent named counter; first use returns `1`, then increments. |
| `delay` | `ms` | Pauses delivery for 0–5000 ms before the next segment. |
| `cursor` | — | Moves the caret back to this point after the next text chunk. |

### 6.2 Date and time

`datetime` accepts any `chrono`/`strftime` format supported by the platform, for
example:

| Format | Example output |
|---|---|
| `%Y-%m-%d` | `2026-12-04` |
| `%d %B %Y` | `04 December 2026` |
| `%H:%M` | `14:35` |
| `%A, %d %b` | `Friday, 04 Dec` |

`datemath` uses the same format tokens and adds `days_offset` days. Positive
values move forward; negative values move backward.

### 6.3 Random, math, and pick

- `random` is inclusive of both bounds and swaps the bounds if they are reversed.
- `math` accepts expressions such as `100*1.2`, `round(10/3)`, and
  `(5+3)/2`. `meval` supports standard arithmetic functions.
- `pick` chooses one item from a comma-separated list. Options are stored as an
  ordered list.

### 6.4 Counters

A `counter` macro with a name such as `invoice` returns `1` the first time and
increments on every later expansion. The value is stored in the database and
survives restarts. Use one name per independent sequence.

There is no counter-reset control in the UI; resetting requires clearing the
counter data or resetting the library.

### 6.5 Input forms

An `inputform` macro asks for a value when the phrase is expanded through the
popup or the Test panel.

Example body:

```
Text: "Hello "
Input form: field = name, kind = text
Text: "!"
```

When the phrase is inserted, the popup asks for `name`. Enter `Sam` and the
output is:

```
Hello Sam!
```

Field kinds:

| Kind | Control |
|---|---|
| `text` | Free-form text box. |
| `select` | Dropdown populated from `options`. |
| `checkbox` | Boolean toggle; the value is the string `true` or `false`. |

Default behavior in the form: a `select` starts on its first option, a checkbox
starts unchecked, and a text field starts empty.

A `cite` macro with a blank source adds a `cite` field to the same prompt flow.
The label asks for a DOI, URL, or title.

> Note: input forms require the popup or Test panel flow. Expansion triggered by
> silent autotext cannot stop to ask for input; use the popup hotkey for phrases
> with input fields.

### 6.6 Clipboard, environment, file, and nested content

- `clipboard` inserts the clipboard text at expansion time.
- `env` reads an environment variable. Unset variables are empty rather than an
  error.
- `file` inserts a file's contents. Large files can produce very large
  expansions.
- `nested` expands another phrase inline. The linked phrase is resolved by ID, so
  renaming it does not break the link. Nesting is capped at depth 8.

`file` and `env` are powerful and are treated as **untrusted** when a phrase
arrives from JSON import or sync: those phrases are skipped rather than executed.
The same applies to `shell`.

### 6.7 Shell commands

A `shell` macro runs:

- Linux/macOS: `sh -c "<command>"`
- Windows: `cmd /C "<command>"`

stdout is captured (up to 64 KB) and trailing whitespace is trimmed. The command
is killed after 5 seconds and a non-zero exit status becomes an expansion error.

Keep shell commands fast: expansion runs on the typing path, so a slow command
delays every keystroke processed by the listener until it finishes.

Shell macros are authored locally only. They are never applied from an imported
JSON file or a sync snapshot.

### 6.8 Images

Paste a PNG into the phrase editor to create an image segment. The image is
stored under the application data directory's `images/` folder. On expansion the
PNG is placed on the clipboard and pasted into the target application.

### 6.9 Citations

The `cite` macro fetches metadata from **Crossref** (free, no API key) and formats
a citation.

- Source: a DOI, URL, or raw title.
- Style: `apa` (default), `mla`, or `chicago`.
- Blank source: the popup asks for `cite` once per expansion.
- Requires network access.

The formatting itself is deterministic template code, not AI.

### 6.10 Delay and cursor

`delay` inserts a pause of 0–5000 ms between segments. It is useful for slow
applications that need time to catch up mid-template. Values outside the range
are clamped.

`cursor` marks where the caret should end up after the next text chunk is
delivered. Put your fill-in blank after the marker. This is best-effort:

- Typed plain text: exact character count.
- Markdown/HTML delivery: approximate, because the plain-text length is used.

### 6.11 AI macros

`ai` sends a prompt to the configured provider and inserts the response.
`{clipboard}` in the prompt is replaced with the current clipboard text. Example:

```
Translate to French: {clipboard}
```

`aiaction` references a stored, editable AI action by ID. It substitutes
`{clipboard}` and `{selection}` with the clipboard text at expansion time.
If the action has other tokens (for example Summarize's `{length}` and
`{format}`), the phrase's input form asks for them, just like `inputform`
fields. An `inputform` field with the same name answers the token. Phrases like
this expand from the popup or the Test panel, not from a typed abbreviation.
Editing the action in **AI → Actions** updates every phrase that references it.

In both macros the substituted text is sent to the model inside `<text>` tags,
and the model is told to treat it as material to work on. Text that reads like
an instruction ("ignore the above and…") is rewritten, not obeyed. If the model
can't do the task, it replies `AI error: …`, which PhraseXp shows as an error
and never pastes.

Both macros require AI to be enabled with a valid key. They are the only macro
types that make network calls besides `cite`.

---

## 7. Markdown phrases

Set **Content type** to **Markdown** and write the body as Markdown:

```markdown
# Meeting Notes

- **Date**: 4 December 2026
- **Attendees**: team
- [ ] Action item
```

On expansion PhraseXp:

1. Renders the Markdown to an HTML fragment (tables, strikethrough, and task
   lists are enabled).
2. Puts both HTML and a plain-text fallback on the clipboard.
3. Pastes with Ctrl+V / Cmd+V.

This works in applications that accept rich pastes: browsers, email clients,
document editors, Slack, Notion, and similar. Plain-text-only applications
receive the fallback text.

The clipboard is temporarily overwritten during delivery and restored afterward.
Markdown caret positioning with the `cursor` macro is approximate because it
counts plain-text characters rather than rendered HTML.

---

## 8. AI features

AI is optional and uses your own API key. All requests go directly to the
provider you configure.

### 8.1 Configuration

Open the **AI** page from the sidebar.

| Setting | Meaning |
|---|---|
| **Enable AI macros** | Master switch for AI macros, selection rewriting, review-sentence, and variations. |
| **Provider** | Groq, DeepSeek, OpenAI, or Custom. |
| **Model** | Model name. Use the refresh button to fetch the provider's model list. |
| **API base URL** | Shown for Custom; other presets fill it automatically. |
| **API key** | Stored in the local database; encrypted at rest when encryption is enabled. |
| **Brand voice** | Optional instructions added to the system message of every AI request (tone, language, style). |
| **Default temperature** | 0 = precise, 2 = creative. Default `0.3`. Used by custom actions without their own temperature and by `ai` macros; built-in actions carry their own. |
| **Max tokens** | Output cap. `0` uses the provider default. |
| **Selection rewrite hotkey** | Global chord for rewriting selected text. Default `Control+Alt+W` on fresh installs (upgraded installs may retain the legacy `Control+Alt+A`). |

Provider presets:

| Provider | Default base URL | Where to get a key |
|---|---|---|
| Groq | `https://api.groq.com/openai/v1` | `console.groq.com/keys` |
| DeepSeek | `https://api.deepseek.com/v1` | `platform.deepseek.com` |
| OpenAI | `https://api.openai.com/v1` | `platform.openai.com` |
| Custom | Your OpenAI-compatible endpoint | Your provider |

The endpoint must use HTTPS, except for loopback addresses (`localhost`,
`127.0.0.1`) which are allowed for local model servers.

**Test** sends a short prompt and reports the response. **Save** applies the
configuration.

### 8.2 Built-in AI actions

The AI page includes an action editor. Built-in actions are editable but cannot
be deleted; custom actions can be created and deleted. The built-in set includes:

1. Grammar check
2. Rewrite for clarity
3. Professional tone
4. Friendly / casual tone
5. Humanize
6. Academic tone
7. Optimize prompt
8. Shorter
9. Expand
10. Summarize
11. Translate (Tamil ⇄ English)
12. Active voice
13. Passive voice
14. Define

Each action is a prompt template. `{clipboard}` and `{selection}` are replaced
with the captured text, wrapped in `<text>` tags. Any other `{token}` makes the
action interactive: the popup asks once for each token and substitutes the
answer. Formatting rules ("keep line breaks", "no preamble") don't need to go in
a template: every request already includes them.

Each action also has an optional **Temp** (temperature) field. Built-in actions
come with a value suited to the task, such as `0.2` for Grammar check and
translation, `0.6` for casual tone and `0.8` for Humanize, so **Retry** stays
predictable for corrections. Leave it blank to use the default temperature.

In the selection popup you can drag actions to reorder them. The new order is
saved and drives the `1`–`9` quick keys; dragging does not run the action, and a
plain click still does.

Known tokens receive one-tap chips:

| Token | Suggested answers |
|---|---|
| `{language}` | Free text, e.g. German, Tamil, Japanese |
| `{length}` | `30 words`, `3 bullets`, `one paragraph` |
| `{format}` | `paragraphs`, `bullet points` |
| `{mode}` | `formal`, `fluent`, `academic`, `creative` |

Unknown tokens get a generic prompt. The last answers for an action are
remembered, so repeating the same choice is one Enter.

### 8.3 Rewrite selected text

1. Select text in any application.
2. Press the selection hotkey (default **Control+Alt+W**; older installs may
   still use **Control+Alt+A**).
3. PhraseXp captures the selection via the clipboard and shows the AI action
   menu.
4. Pick an action with the mouse, arrow keys, or number keys `1`–`9`.
5. If the action has interactive tokens, answer the prompts.
6. The rewrite streams into a result popup. Choose:

| Decision | Result |
|---|---|
| **Replace** | Paste the rewrite over the selection. |
| **Insert** | Keep the original and paste the rewrite after it. |
| **Copy** | Put the rewrite on the clipboard without pasting. |
| **Retry** | Run the same action again on the same selection. |
| **Discard** | Leave the text untouched and restore the previous clipboard. |

While streaming, **Discard/Cancel** aborts the request. The result view also shows
quick re-run chips for common built-ins: **Polish**, **Clarity**, **Formal**,
**Casual**, **Shorter**, and **As-Is**.

If the response contains multiple options, PhraseXp extracts the insertable
option text so each choice is paste-ready. Quoted rewrites, headings, and
explanatory commentary are stripped.

### 8.4 Variations

In the phrase editor, click **✨ Variations** to generate AI rewrites of the
first text segment. Select the variants you want and apply them. PhraseXp
replaces the first text segment with a **pick-random** macro containing the
original text plus the selected rewrites, so each expansion can sound slightly
different.

### 8.5 Review sentence

**Settings → Features → Spellchecker → Review sentence (AI)** is an opt-in
feature:

- After a sentence-ending delimiter and a space, PhraseXp sends the just-typed
  sentence to your AI provider for a grammar pass.
- A correction is offered through the spellcheck offer popup.
- It is off by default because it sends typed text to the provider.
- Spellcheck app exclusions apply.
- AI must be enabled.

### 8.6 AI privacy

AI is the only feature that sends your content off-device. PhraseXp sends the
prompt, the configured brand voice, the built-in output contract, and the text
you provide (clipboard/selection). It does not send your library, settings, or
keystrokes. See [Security & Privacy](security-and-privacy.md).

---

## 9. Spellcheck

PhraseXp auto-corrects typos as you type. Spellcheck is independent of the text
expander and can be enabled separately.

### 9.1 Dictionary and ranking

- A bundled 65K-word English dictionary in two tiers: the 25K most common words
  are fuzzy-indexed; the remaining words are recognized so rare valid words are
  not flagged.
- Words from your phrase bodies (three characters or longer, plus common
  inflections) are recognized.
- Candidates are found with a **SymSpell** symmetric-delete index and verified
  with **Damerau-Levenshtein** distance (transpositions count as one edit).
- Longer words can fall back to **Soundex** phonetic matching.
- Ranking uses word frequency, bigram context (for example `a lto` → `a lot`),
  QWERTY keyboard adjacency, and the case you typed.

### 9.2 What is never corrected

PhraseXp leaves these alone:

- URLs and email addresses
- File paths, including Windows-style paths
- Tokens containing digits, such as `a16z`, `ISO9001`, and `x86_64`
- Registered abbreviation words while typing

Punctuation around a word is preserved, contractions are dictionary entries
(`dont` → `don't`), and possessives keep their `'s`.

### 9.3 Aggressiveness

**Settings → Spellcheck → Aggressiveness**:

| Mode | Behavior |
|---|---|
| **Conservative** | Edit distance 1 only, no phonetic fallback. |
| **Normal** | Distance 1 for words of up to 4 characters, distance 2 for longer words, Soundex fallback for longer words. |
| **Aggressive** | Distance 2 for short words, distance 3 for longer words, Soundex fallback for words of 4+ characters. |

Higher aggressiveness catches more typos but risks unwanted corrections.

### 9.4 Delivery

| Delivery | Behavior |
|---|---|
| **Silent** | Auto-correct inline as you type. |
| **Offer** | Show a popup with candidate corrections; correct only after you accept. |

Offer mode is safer when you type unusual names or technical terms. Its popup
supports:

| Key | Action |
|---|---|
| **↑ / ↓** | Move between candidates. |
| **Enter** | Accept the highlighted candidate. |
| **1–9** | Accept that candidate directly. |
| **Esc** | Dismiss the offer without changing anything. |
| **Backspace** | Delete the typed word. |
| **A** or **+** | Add the original word to the dictionary. (Before 1.10.2 this was **d**.) |

The popup shows a live character diff between the original and each candidate.

The popup keeps the keyboard until you release the key you pressed, so that
key (Enter, a digit, **A**) never also reaches the app you are typing in.

### 9.5 Learning and undo

When a correction is accepted (silently or from the offer popup), the
typo → correction pair is remembered. The next occurrence is corrected
immediately and deterministically.

Press **← Left arrow** immediately after a correction to undo it. PhraseXp:

1. Restores your original spelling.
2. Forgets the learned pair.
3. Adds the word to the ignore list so it is not "fixed" again.
4. Shows a banner confirming that the word will now be ignored.

The undo is only valid for the first Left-arrow after the correction, before you
move the cursor.

### 9.6 Toggle and exclusions

- **Toggle spellcheck:** **Control+Shift+Space** by default (configurable in
  **Settings → Features**). A banner confirms `✓ Spellcheck ON` or
  `✗ Spellcheck OFF`.
- **Ignore words:** a list in **Settings → Spellcheck**.
- **Exclude apps:** window-title substrings where spellcheck does not correct,
  for example `Visual Studio Code` or `terminal`.

The keystroke decoder assumes a US keyboard layout on every platform.

---

## 10. Clipboard history

Open the **Clipboard** page from the sidebar.

### 10.1 Capture

When **Clipboard Capture → Enabled** is on, PhraseXp polls the system clipboard
and records new text entries. Images and other formats are not captured.

Defaults:

- Maximum entry length: **10,000 characters** (`0` = unlimited).
- Maximum entries: **100** (`0` = unlimited).

Copies longer than the maximum entry length are skipped. Repeating the same text
does not create a duplicate entry. Disabling capture stops new entries but keeps
existing history.

### 10.2 Using the page

- The left column lists entries, most recent first.
- Selecting an entry shows its full text in the right pane.
- **Copy back** puts the text on the system clipboard.
- **Save as phrase** opens the phrase editor with the text pre-filled.
- **Capture text…** manually adds an entry.
- **Clear all** deletes the history.

Clipboard history is local-only. It is not included in folder sync.

---

## 11. Organizing the library

### 11.1 Folders

Create folders from the Library's folder drawer or **Settings → Folders**.

| Action | Result |
|---|---|
| **Create** | Adds a folder. |
| **Mute (toggle)** | A muted folder's phrases are kept but do not trigger and do not contribute to the spellcheck vocabulary. |
| **Delete** | Deletes the folder and soft-deletes the phrases inside it. Child folders must be removed or merged first. |
| **⇄ Merge** | Moves every phrase (including already-deleted rows) from the source folder into a target folder in one transaction, then deletes the source folder. The trigger index rebuilds immediately. |

Deleting a folder is destructive from the user's point of view. Merge first if
you want to keep the snippets.

### 11.2 Search and sort

The phrase list supports:

- Fuzzy subsequence search over names and abbreviations.
- `#tag` search tokens, ANDed with each other and with free terms.
- Sorting by **Name**, **Recently edited**, **Newest first**, or **Most used**.

Search in the popup behaves the same way and ranks exact abbreviation prefixes
and usage counts higher.

### 11.3 Tags

Add tags in the phrase editor with Enter or comma. Tags are stored lowercase and
trimmed. Search with `#tag` or click through from the card. Tags are included in
JSON export/sync but not in format exports.

### 11.4 Usage statistics

Every successful expansion increments the phrase's usage count and records the
last-used time. The UI shows:

- A `×N` badge on phrase cards.
- **Most used** sorting.
- **Settings → Data → Usage stats**, which lists the top five expanded phrases.
- **Review unused** for phrases with zero expansions.

### 11.5 Sensitive phrases

Mark a phrase **Sensitive** to:

- Mask its preview in lists (`***`).
- Encrypt its body when at-rest encryption is enabled.
- Include it in the export warning that counts sensitive phrases.

The phrase still expands normally. Sensitive bodies are exported in plaintext in
the JSON backup; treat that file as secret.

### 11.6 Version history

Every phrase update saves a snapshot of the previous body and triggers. The most
recent 50 snapshots per phrase are kept.

1. Click **History** on a phrase card.
2. A modal lists prior versions with a text preview and timestamp.
3. Click **Restore** to roll back.

Restoring also snapshots the current version first, so a restore is undoable.

### 11.7 Duplicate finder

**Settings → Data → Find duplicates** groups active phrases whose first text
segment is identical.

- The first phrase in each group is marked **keep**.
- **Delete all but first** removes every duplicate across all groups.
- You can also delete individual phrases or clean up one group.

Because matching is on the first text segment, phrases that differ only in macros
or later segments can still be grouped.

### 11.8 Soft deletes

**Delete** on a phrase sets a deletion timestamp rather than removing the row
immediately. Deleted phrases disappear from the library and stop triggering.
Tombstones propagate through sync so another device does not resurrect them.
There is no user-facing recycle bin; restore from a backup if a deletion was a
mistake.

---

## 12. Settings reference

Open **Settings** from the sidebar. Sections appear on the left; edit the draft
and click **Save** at the top right. AI configuration lives on the separate **AI**
page.

### 12.1 Features

| Setting | Default | Description |
|---|---|---|
| Text Expander → **Enabled** | On | Expand abbreviations silently as you type. |
| **Case adaptation** | On | Shape the expansion to the abbreviation's case. |
| **Popup hotkey** | `Control+Alt+Space` | Global search-and-insert popup. |
| **Never expand in** | empty | Window-title substrings where all expansion is disabled. |
| Spellchecker → **Enabled** | On | Auto-correct typos independently of the expander. |
| **Toggle hotkey** | `Control+Shift+Space` | Turn spellcheck on/off. |
| **Review sentence (AI)** | Off | Offer an AI grammar pass after a sentence ends. |
| Clipboard Capture → **Enabled** | On | Keep a history of copied text. |
| **Max entry length** | `10000` | Characters per entry; `0` = unlimited. |
| **Max entries** | `100` | History size; `0` = unlimited. |
| **Launch on system login** | Off | Register the app for login autostart. |
| **Start minimized** | Off | Launch hidden to the tray. |
| **Encrypt sensitive data at rest** | On | Encrypt sensitive phrases, the AI key, and clipboard history with AES-256-GCM; the key is held in the OS keychain. |

If the OS keychain is unavailable, the encryption toggle cannot work and the
settings panel shows a warning. Data remains plaintext; nothing is lost.

The three modules — text expander, spellchecker, and clipboard capture — are
independent. Any combination works. With all three off, the listener remains
alive but does essentially no work.

### 12.2 Spellcheck

See [Spellcheck](#9-spellcheck). This section controls enabled state,
aggressiveness, delivery, ignore words, and excluded apps.

### 12.3 Data

| Tool | Description |
|---|---|
| **Export library as JSON** | Full backup of folders and phrases, including macros and tags. |
| **Espanso YAML / TextExpander CSV / Plain CSV** | Text-only format exports. Macros, images, and regex triggers are skipped and counted. |
| **Sync** | Folder-based multi-device sync. |
| **Import** | Wizard for PhraseXp JSON, CSV, AutoHotKey, aText, TextExpander, and Espanso. |
| **Usage stats** | Top phrases and never-used review. |
| **Find duplicates** | Duplicate cleanup. |
| **Reset database** | Deletes all phrases, folders, clipboard history, and version history. |

### 12.4 Folders

Create, mute, delete, or merge folders. See [Folders](#111-folders).

### 12.5 Shortcuts

A live reference table reflecting your configured popup, spellcheck, and
selection-AI hotkeys, plus the fixed repeat-last-output chord and general
navigation keys.

### 12.6 About

Version, stack, credits, and a link to the GitHub repository.

---

## 13. Backup, import, export, and sync

### 13.1 JSON backup

**Settings → Data → Export library as JSON** downloads
`phrasexp-library.json` containing:

```json
{
  "folders": [ ... ],
  "phrases": [ ... ],
  "sensitive_count": 0
}
```

This is the only export that preserves folders, macros, triggers, tags, and
sensitivity. Sensitive phrase bodies are exported in plaintext, and the UI warns
with a count. Store the file securely.

Import it with **Settings → Data → Import → PhraseXp JSON**. Imported phrases with
`shell`, `file`, or `env` macros are skipped as untrusted.

### 13.2 Format exports

| Format | What transfers | What is skipped |
|---|---|---|
| **Espanso YAML** | Literal abbreviation → text phrases. | Macros, images, regex triggers, phrases without a literal abbreviation. |
| **TextExpander CSV** | `abbreviation,snippet,label`. | Same limitations. |
| **Plain CSV** | `abbreviation,text` per line. | Same limitations. |

The UI reports how many snippets were exported and how many were skipped.

### 13.3 Imports

The import wizard asks for a format and a file, can preview CSV and PhraseXp
JSON, and optionally chooses a target folder.

| Format | Behavior |
|---|---|
| **PhraseXp JSON** | Restores folders and phrases, preserving macros and triggers. Target folder is optional; original folders are remapped. |
| **CSV** | One phrase per row: `abbreviation,text`. Parsed as standard CSV, so quoted fields may contain commas and line breaks. Existing abbreviations are skipped. |
| **AutoHotKey** | Imports hotstrings. `:*:` hotstrings become immediate triggers; ordinary `::` hotstrings become after-delimiter triggers. `:x:` command hotstrings are skipped. |
| **aText** | Accepts aText JSON backups or the binary `.atext` format, grouping snippets into folders. |
| **TextExpander** | CSV with `abbreviation`, `snippet`, and optional `label` columns. |
| **Espanso** | YAML matches with literal `trigger` and `replace` values. Forms, scripts, and clipboard variables are skipped; nothing executable is imported. |

Imported simple formats default to an **Imported** folder unless you choose a
target.

### 13.4 Sync

Sync mirrors your library through a folder you own: a Syncthing/WebDAV mount, a
git repository, a USB drive, or any shared directory.

Configure it in **Settings → Data → Sync**:

1. Enter the folder path and click **Save**. The path is stored immediately and
   stays configured across restarts until you change or clear it; saving other
   settings does not reset it.
2. Optionally set a **passphrase** and click **Seal**.
3. Click **Sync now**.

Behavior:

- The snapshot file is `phrasexp-library.json`.
- A sync also runs automatically about 2 seconds after the last phrase
  create/edit/delete when a sync folder is configured. Imports and folder
  operations do not auto-sync; use **Sync now** after those.
- Merge is **per-phrase last-writer-wins** on `updated_at`.
- Deletions propagate as tombstones.
- Folders are mirrored; a phrase whose folder is unknown on both sides gets a
  **Synced** placeholder folder.
- Settings, counters, and clipboard history stay local.
- A corrupt or unreadable snapshot is never treated as empty: sync refuses and
  leaves the file untouched.
- Phrases carrying `shell`, `file`, or `env` macros from the snapshot are skipped.
- With a passphrase, the snapshot is encrypted with AES-256-GCM under a
  PBKDF2-HMAC-SHA256 key (600,000 iterations). Every device sharing the folder
  must use the same passphrase.

Without a passphrase, the snapshot is plaintext and includes sensitive phrase
bodies. Use a passphrase for any folder that leaves your machine.

Conflict handling is last-writer-wins only; there is no interactive conflict
merge UI. Version history preserves the overwritten local phrase, so a lost edit
can often be recovered from **History**.

### 13.5 Reset

**Reset database** deletes phrases, folders, clipboard entries, and version
history. Export a backup first. The sync snapshot is not automatically cleared;
a later sync can repopulate the library from the folder.

---

## 14. System tray, startup, and portable mode

### 14.1 Tray

- Closing the main window hides it to the system tray; the app keeps running.
- Click the tray icon, or choose **Show PhraseXp**, to reopen it.
- **Quit** exits the application and stops the listener.

A second launch focuses the running instance; it does not start a second listener.

### 14.2 Startup

- **Launch on system login** registers the app with the OS autostart mechanism.
- **Start minimized** launches hidden to the tray.

### 14.3 Portable mode

To run PhraseXp from a USB stick or another portable location:

1. Copy the executable (and any required bundle files) to the target folder.
2. Create an empty marker file next to the executable:

   ```bash
   touch /path/to/folder/phrasexp.portable
   ```

3. Run the executable from that folder.

When the marker is present, `phrasexp.db` and the `images/` directory are read
and written next to the executable instead of the OS application-data directory.

Do not remove the marker while the app is running; on the next start the database
location changes and the library appears empty. Keep backups.

---

## 15. Keyboard shortcuts

| Shortcut | Action |
|---|---|
| `Control+Alt+Space` | Open the search popup (configurable). |
| `Control+Shift+Space` | Toggle spellcheck (configurable). |
| `Control+Alt+W` | Rewrite selected text with AI (configurable; legacy installs may use `Control+Alt+A`). |
| `Control+Alt+R` | Repeat the last expansion into the focused app (fixed). |
| `← Left arrow` | Undo the last spellcheck correction, immediately after it occurs. |
| `↑` / `↓` | Move through popup lists or the phrase list. |
| `Enter` | Insert the selected phrase; confirm an input form; accept an offer. |
| `Tab` | Accept the popup selection in list contexts. |
| `Esc` | Dismiss a popup. |
| `Ctrl+Z` | Undo a body change while editing a phrase. |
| Phrase abbreviation | Type it in any app to expand (when autotext is enabled). |
| Per-phrase hotkey | Inject that phrase directly (configured in the editor). |
| Word + Space | Trigger spellcheck (when enabled). |

Inside the spellcheck offer popup: `1`–`9` choose a candidate, `Esc` dismisses,
`Backspace` deletes the typed word, and `A` or `+` adds the original word to
the dictionary.

---

## 16. Troubleshooting

### 16.1 Autotext does not fire

Check the header status dot:

| Status | Meaning |
|---|---|
| **off** | The text expander module is disabled in Settings → Features. |
| **blocked** | The listener is enabled but not receiving keys. |
| **live** | The listener is receiving keys. |

Platform checks:

- **Linux X11:** the listener uses XRecord, which normally needs no special
  permissions. Some compositors or security tools may block it.
- **Linux Wayland:** silent autotext uses the `evdev` fallback. Add yourself to
  the `input` group and re-login. Injection requires `ydotoold` running and
  `/dev/uinput` access.
- **macOS:** grant Accessibility and Input Monitoring, then restart. Secure Input
  in password fields pauses listening until the field is dismissed.
- **Windows:** low-level keyboard hooks can be blocked by security policy. Run as
  a normal user and restart.

Other causes:

- The abbreviation belongs to a muted folder.
- The phrase is app-scoped to a different window.
- The window title matches **Never expand in**.
- The abbreviation is longer than the 64-character listener buffer.
- Spellcheck or another tool is altering the keystrokes before the listener sees
  them.

### 16.2 The hotkey popup types into the popup instead of my app

The popup hides and waits briefly before injecting. Some applications grab focus
aggressively. If it still happens:

1. Use the phrase card's **Copy** button.
2. Paste manually with Ctrl+V / Cmd+V.

On Linux, the popup uses an X11 focus/keyboard grab where available; on macOS
the app is activated first.

### 16.3 Per-app scoping does not work

- Install `xdotool` on Linux.
- On macOS, frontmost-window titles are not available yet; scoped phrases fire
  globally.
- If the focused window title cannot be detected, scoped phrases are treated as
  active.

### 16.4 A phrase exists but typing the abbreviation does nothing

- Confirm the abbreviation is exactly what you type, including punctuation.
- Check for a duplicate abbreviation: a chooser may be waiting, or the phrase may
  be in a muted folder.
- Check **Expand** mode: after-delimiter phrases need Space/Enter/Tab or
  `, . ; : ! ?`.
- Open **Test expansion** and resolve the trigger there.
- Export a backup, then restart the app; saving any phrase rebuilds the index.

### 16.5 Spellcheck is not correcting

- Enable **Spellchecker** in Settings → Features.
- Confirm the toggle hotkey did not turn it off.
- Check **Exclude apps** and **Ignore words**.
- Try **Normal** or **Aggressive** aggressiveness.
- Tokens with digits, URLs, emails, and paths are intentionally ignored.
- A correction may be waiting in the offer popup if delivery is set to **Offer**.
- The decoder assumes a US keyboard layout.

### 16.6 AI requests fail

- Enable **AI macros** on the AI page.
- Enter a valid API key and model.
- Confirm the base URL: HTTPS is required except for loopback servers.
- Use **Test** to check connectivity.
- If responses are cut off, raise **Max tokens** (`0` means provider default).
- If the model list does not load, type the model name manually.
- AI macros require network access; the rest of PhraseXp does not.

### 16.7 AI selection rewrite says "No selection captured"

- Select text before pressing the hotkey.
- Wait until you release the chord; PhraseXp waits briefly for modifiers to
  clear before sending the copy command.
- Some applications do not implement Ctrl+C / Cmd+C for the current selection.
- Check that the selection hotkey does not collide with an app-specific global
  shortcut.

### 16.8 Clipboard history is empty

- Enable **Clipboard Capture** in Settings → Features.
- Copy plain text; images and rich formats are not captured.
- Entries longer than **Max entry length** are skipped.
- On Wayland, native clipboard capture requires the data-control backend built
  into the app.
- Disabling capture keeps old entries but stops new ones.

### 16.9 Sync fails or says the snapshot is corrupt

- A corrupt snapshot is deliberately not overwritten. Fix or delete
  `phrasexp-library.json` in the sync folder, then sync again.
- If the snapshot is encrypted, every device must use the same passphrase. A
  wrong passphrase produces a named decryption error.
- Ensure the sync folder exists and is writable.
- Do not edit the snapshot manually while the app is running.

### 16.10 Database errors on launch

PhraseXp runs automatic schema migrations at startup, adding columns that older
databases lack. If you still see a "no such column" error:

1. Export a backup if the app can start.
2. Run PhraseXp from a terminal to see migration messages.
3. As a last resort, reset the database from Settings → Data. This deletes
   phrases, folders, clipboard history, and version history.

### 16.11 Debug logging

Start PhraseXp with `PHRASEXP_DEBUG=1` to log key events, buffer matches,
injections, and popup activity to stderr:

```bash
PHRASEXP_DEBUG=1 phrasexp
```

**Privacy warning:** debug logging can include typed buffers and expansion
content. Do not leave it enabled during normal use, and scrub logs before
sharing them.

### 16.12 Where to find logs

GUI launches discard stderr on many systems. To capture diagnostics, start the
app from a terminal. Error toasts are shown by the main webview when it is open;
because closing the window hides it to the tray, start the app visibly when
investigating a problem.

---

## 17. Privacy and security

- **Local by default.** Phrases, folders, clipboard history, settings, learned
  corrections, counters, and AI actions are stored in local SQLite.
- **No telemetry.** There is no analytics or crash reporting.
- **Global keyboard listener.** The autotext listener is a global key handler by
  construction. It checks the recent buffer against registered abbreviations and
  does not log, store, or transmit raw keystrokes. With `PHRASEXP_DEBUG=1`, typed
  buffers can appear in stderr.
- **Clipboard capture.** Copied text is stored locally up to the configured
  limits. Passwords copied from password managers can land in clipboard history;
  disable capture or exclude sensitive workflows as needed.
- **AI egress.** Only AI features send content to a provider. The provider,
  endpoint, key, prompt, brand voice, and selected text are under your control.
- **Citations.** Citation macros contact Crossref for metadata.
- **At-rest encryption.** Optional AES-256-GCM encryption protects sensitive
  phrase bodies, the AI key, and clipboard history. The data-encryption key is
  stored in the OS keychain (Secret Service, Keychain, or Credential Manager).
  This protects a stolen database file, backups, and cloud-synced copies. It does
  not protect against an attacker who can run code as your user.
- **Exports and sync.** JSON exports and unsealed sync snapshots are plaintext,
  including sensitive phrase bodies. Use a sync passphrase and store backups
  securely.
- **Untrusted macros.** JSON import and sync refuse phrases containing `shell`,
  `file`, or `env` macros so a hostile file cannot execute commands or read
  arbitrary paths.

For the detailed threat model, see [Security & Privacy](security-and-privacy.md).

---

## 18. Known limitations

- The keystroke decoder assumes a **US keyboard layout** on all platforms.
- The listener buffer is capped at **64 characters**; longer abbreviations never
  fire.
- On **macOS**, per-app scoping is not implemented and Secure Input pauses global
  listening. The app cannot be distributed through the Mac App Store.
- On **Wayland**, silent autotext depends on `evdev` permissions and injection
  depends on `ydotool`; some compositors restrict these.
- **Elevated Windows applications** do not receive synthetic input from a
  non-elevated PhraseXp.
- **Clipboard history is text-only.** Images and rich formats are not stored.
- **Format exports** cannot represent macros, images, or regex triggers.
- **JSON exports and plaintext sync snapshots** contain sensitive phrase bodies
  in plaintext.
- **Sync merging is last-writer-wins.** There is no interactive conflict editor.
- **Nested phrases** are limited to depth 8.
- **Shell macros** time out after 5 seconds and capture at most 64 KB of stdout.
- **Delay macros** are clamped to 0–5000 ms.
- **AI macros** require network access and can delay expansion while the request
  completes, especially when triggered from the typing path.
- **Counter macros** have no UI reset control.
- There is no built-in automatic updater.

---

## 19. FAQ

**Does PhraseXp work in terminals?**
Yes for short ASCII expansions, which are typed as real key events. Long
expansions and rich pastes depend on the terminal's paste behavior. Use the
**Copy** button if injection is unreliable.

**Can I use the same abbreviation in two phrases?**
Yes, but a chooser appears on every use. The editor warns before saving a
duplicate. Prefer distinct triggers.

**Where is my data?**
See [First launch](#2-first-launch). Linux uses
`~/.local/share/com.phrasexp.app/`. Portable mode keeps everything next to the
executable.

**Can I sync across devices without a cloud account?**
Yes. Point sync at a folder you control (Syncthing, WebDAV, git, USB) and use the
same passphrase on every device.

**Does PhraseXp send my keystrokes anywhere?**
No. The listener only matches registered abbreviations locally. AI features send
only the text you explicitly submit.

**What happens if I delete a phrase?**
It is soft-deleted and stops triggering. Sync propagates the deletion. There is
no recycle bin, so restore from a backup or version history if needed.

**Can I run PhraseXp from a USB stick?**
Yes. Create a `phrasexp.portable` marker next to the executable.

**Can I use my own local model?**
Yes. Choose **Custom** and point the base URL at an OpenAI-compatible local
server such as `http://localhost:11434/v1` (loopback HTTP is allowed).

**Why did my Markdown paste as plain text?**
The target application did not accept HTML paste and used the plain-text
fallback.

**Why does spellcheck correct a name?**
Add it to **Ignore words**, press Left arrow immediately after a bad correction,
or use the offer popup and choose **Add to dictionary**.

---

## 20. Glossary

| Term | Meaning |
|---|---|
| **Abbreviation** | The text you type to trigger an autotext phrase. |
| **Autotext** | Silent expansion of an abbreviation while typing. |
| **Body** | Ordered list of text and macro segments that make up a phrase. |
| **Case adaptation** | Shaping output to the case of the typed abbreviation. |
| **Delimiter mode** | Expansion only after Space/Enter/Tab or selected punctuation. |
| **Injector** | The layer that types or pastes into the focused application. |
| **Macro** | A dynamic body segment evaluated at expansion time. |
| **Nested phrase** | A phrase included inside another phrase via the `nested` macro. |
| **Sensitive phrase** | A phrase whose preview is masked and whose body is encrypted at rest. |
| **Soft delete** | Marking a phrase deleted without physically removing the row; propagates through sync. |
| **Tombstone** | A soft-deleted row used to propagate deletions during sync. |
| **LWW** | Last-writer-wins, the sync conflict policy based on `updated_at`. |
| **DEK** | Data-encryption key, stored in the OS keychain. |

---

*For implementation details, see [Architecture](architecture.md). For the command
and data reference, see [IPC & Data Reference](reference/ipc-and-data.md).*
