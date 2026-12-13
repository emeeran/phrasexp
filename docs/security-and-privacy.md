# Security and Privacy

**Version covered:** PhraseXp 1.10.2

PhraseXp is a local-first desktop application that listens to global keystrokes
and injects text into other applications. That combination deserves a clear
account of what it stores, what leaves the machine, and what the encryption
does and does not protect.

This document describes the implementation in the current tree. It is not a
third-party audit.

---

## 1. Summary

| Property | Status |
|---|---|
| Cloud account required | No |
| Telemetry / analytics / crash reporting | None |
| Default network traffic | None |
| Data location | Local SQLite in the OS app-data directory (or next to the executable in portable mode) |
| At-rest encryption | Optional, on by default; AES-256-GCM with a key in the OS keychain |
| Encryption coverage | Sensitive phrase bodies, AI API key, sync passphrase, clipboard history |
| Unencrypted by default | Non-sensitive phrase bodies, names, triggers, tags, folders, most settings |
| Content sent off-device | Only AI prompts/selected text when AI is enabled, and citation lookups when a `cite` macro runs |
| Global keyboard access | Yes, by design; the listener matches abbreviations and does not persist raw keystrokes |
| Shell/file/env macros | Authored locally; refused from JSON import and sync |

---

## 2. Threat model

PhraseXp's encryption follows the browser-password-manager model:

**Protects against:**

- Theft of the SQLite file, a disk image, or a backup.
- A cloud-synced data directory being read by the cloud provider or another
  account.
- Another local user reading the database file.
- Casual inspection of an exported or synced snapshot (when a sync passphrase
  is set).

**Does not protect against:**

- Malware or an attacker running code as the same OS user. They can ask the
  keychain for the same key and read the decrypted process memory.
- A compromised AI provider or a network observer of a provider you configured
  over HTTPS (the provider sees the prompt by design).
- Screen capture, keyloggers installed at a lower level, or a compromised
  operating system.
- Data you copy into clipboard history from a password manager. That text is
  stored (encrypted at rest if the feature is on) and may be visible to other
  clipboard consumers while it is current.

---

## 3. Data inventory

### 3.1 Stored locally

| Data | Table / location | Encrypted at rest? |
|---|---|---|
| Folders (names, hierarchy, enabled flag) | `folders` | No |
| Phrase names, abbreviations, triggers, tags, scope, usage counters | `phrases` columns | No |
| Phrase bodies of **sensitive** phrases | `phrases.body_json` | Yes |
| Phrase bodies of ordinary phrases | `phrases.body_json` | No |
| Version snapshots | `phrase_versions` | Inherit the body's state at snapshot time |
| Clipboard history | `clipboard_entries.text` | Yes |
| AI API key | `settings.ai_api_key` | Yes |
| Sync passphrase | `settings.sync_passphrase` | Yes |
| Other settings (hotkeys, feature flags, provider URL/model, limits) | `settings` | No |
| Learned spellcheck pairs | `spellcheck_learned` | No |
| Named counters | `counters` | No |
| AI action prompts | `ai_actions` | No |
| Pasted images | `<data_dir>/images/*.png` | No |

Encryption is per-value envelope encryption: the ciphertext carries an `enc1:`
prefix and lives in the same TEXT column as plaintext would, so schema and copy
paths do not change. A value that fails to decrypt reads as a locked/empty
placeholder rather than corrupting the row.

### 3.2 Where the database lives

- Linux: `~/.local/share/com.phrasexp.app/phrasexp.db`
- macOS: `~/Library/Application Support/com.phrasexp.app/phrasexp.db`
- Windows: `%APPDATA%\com.phrasexp.app\phrasexp.db`
- Portable mode: next to the executable when a `phrasexp.portable` marker is
  present.

### 3.3 Key management

- A random 256-bit data-encryption key (DEK) is created on first use.
- It is stored in the OS credential store: Secret Service (Linux), Keychain
  (macOS), Credential Manager (Windows).
- If no credential store is available (for example a headless Linux session
  without Secret Service), encryption is **inert**. The app still runs, but
  values are stored as plaintext. `crypto_status` reports
  `{"enabled": …, "available": false}` and the UI warns.
- Toggling the setting migrates existing rows between plaintext and ciphertext
  in one pass, so the toggle does not leave old data in a mixed state.
- Losing the keychain entry means encrypted values cannot be recovered. Back up
  the database **and** the keychain entry, or keep a plaintext export if
  disaster recovery matters more than at-rest secrecy.

---

## 4. Global keyboard access

The autotext feature requires a global key listener. This is the most
security-sensitive capability in the product.

What the listener does:

- Reconstructs typed characters from physical key events using a US keyboard
  layout.
- Keeps a rolling buffer capped at 64 characters.
- Compares the end of the buffer against registered abbreviations and regex
  triggers.
- Runs spellcheck on the current word.
- Dispatches configured chords.

What it does **not** do:

- It does not write raw keystrokes to disk.
- It does not send keystrokes over the network.
- It does not keep an unbounded history.

Residual risk:

- With `PHRASEXP_DEBUG=1`, debug logs can include typed buffers and expansion
  content. Treat debug output as sensitive.
- An attacker who can read process memory can observe the buffer.
- The listener is a global hook; on Windows it is subject to the same security
  policy restrictions as other low-level hooks, and on macOS it requires
  Accessibility/Input Monitoring grants.

The listener can be disabled entirely with **Text Expander → Enabled** off. The
spellchecker and clipboard capture are independent and can also be turned off.

---

## 5. Clipboard

PhraseXp uses the clipboard for three distinct purposes:

1. **History capture** — polls every 1.5 s and stores new text, bounded by
   length and entry count. Text only. This is where a copied password would
   land; disable capture or exclude the workflow if that matters.
2. **Injection** — long text, Markdown HTML, and images are placed on the
   clipboard, pasted, and the previous clipboard is restored after 1.5 s
   (history capture skips that window).
3. **Selection-AI capture** — sends copy to capture the selection, then restores
   the prior clipboard on every terminal path.

Risks:

- While PhraseXp holds content on the clipboard (briefly, during paste), other
  clipboard managers or processes can read it.
- Clipboard history is a deliberate plaintext-at-capture feature. It is
  encrypted at rest when at-rest encryption is active, but it is readable to
  anything that can read the running process.
- On Wayland, history capture depends on the compositor's clipboard
  data-control support.

---

## 6. Network egress

PhraseXp has no default network traffic. Two features make requests, and both
are opt-in:

### 6.1 AI

When AI is enabled with an API key, requests go to the configured
OpenAI-compatible base URL. A request contains:

- the selected text or clipboard text used by the action/macro,
- the action's prompt template,
- the global brand voice/system instructions,
- the built-in output contract,
- the configured model and sampling parameters.

It does not contain the phrase library, folder names, settings, clipboard
history, or keystrokes.

Safeguards:

- HTTPS is required, except for loopback addresses (`localhost`, `127.0.0.1`,
  `::1`), so a bearer key is not sent in cleartext to a remote host. Loopback
  HTTP is allowed for local model servers such as Ollama.
- The API key is stored encrypted at rest when the keychain is available.
- Cancellation stops streaming at the next chunk.
- Review-sentence is off by default because it sends typed text without an
  explicit per-use action.

The provider's retention, logging, and training policies are outside
PhraseXp's control. Choose a provider and account settings you trust.

### 6.2 Citations

A `cite` macro contacts Crossref (`api.crossref.org`) with the DOI, URL, or
title to fetch metadata. The query is the citation source, not library content.
No API key is used.

### 6.3 What is never sent

- The phrase library or folder structure.
- Settings, hotkeys, or app lists.
- Clipboard history.
- Learned spellcheck pairs.
- Raw keystrokes.

---

## 7. Sync security

Sync writes a single snapshot file, `phrasexp-library.json`, to a folder you
choose. The folder is the trust boundary.

| Configuration | Snapshot contents |
|---|---|
| No passphrase | Plaintext JSON, including sensitive phrase bodies. |
| Passphrase set | AES-256-GCM ciphertext under a PBKDF2-HMAC-SHA256 key (600,000 iterations). |

Important properties:

- Every device sharing the folder must use the **same passphrase**. A mismatch
  is a named decryption error; it never silently treats the snapshot as empty
  and overwrites the folder.
- A corrupt or unreadable snapshot is refused, not replaced.
- The passphrase is stored encrypted in the local settings when at-rest
  encryption is available.
- The snapshot includes folders, phrases, triggers, tags, and tombstones.
  Settings, counters, clipboard history, and learned corrections stay local.
- The KDF uses a fixed per-application salt and relies on the passphrase for
  entropy. Use a strong, unique passphrase; a weak one is brute-forceable
  offline.

Phrases arriving from a snapshot that contain `shell`, `file`, or `env` macros
are rejected. That prevents a hostile or compromised sync folder from turning
into command execution on every device.

---

## 8. Imports and other untrusted input

The JSON import path and the sync path are treated as untrusted:

- `shell`, `file`, and `env` macros are refused. These can execute commands or
  read arbitrary paths and must be authored locally.
- Imported phrase and folder IDs are remapped to fresh UUIDs.
- Nested-phrase references are remapped to the new IDs.
- Other formats (CSV, AutoHotKey, aText, TextExpander, Espanso) only produce
  inert text phrases and literal triggers.

The import wizard parses CSV and PhraseXp JSON client-side for preview, but the
authoritative import runs in Rust.

---

## 9. Exports and backups

| Export | Contents | Security note |
|---|---|---|
| PhraseXp JSON | Folders, phrases, macros, triggers, tags, sensitivity flags | Plaintext, including sensitive bodies. The UI warns with a count. |
| Espanso YAML / TextExpander CSV / Plain CSV | Literal abbreviation → text only | Macros, images, and regex triggers are skipped. |

Exports are not encrypted by PhraseXp. Store them accordingly, or put them in an
encrypted archive. The same applies to a plaintext sync snapshot.

---

## 10. Application hardening

- The Tauri app loads only bundled frontend assets. There is no remote page and
  no embedded browser navigation to arbitrary sites.
- Capabilities in `desktop/src-tauri/capabilities/default.json` grant only the
  window, opener, and global-shortcut permissions the app uses. There are no
  shell or filesystem plugin permissions exposed to the webview.
- The webview cannot open arbitrary files: `read_image` rejects paths outside
  the app's `images/` directory and requires a `.png` extension.
- Import and sync sanitize the executable macro set (see above).
- The AI endpoint gate blocks cleartext remote HTTP.
- SQL uses bound parameters throughout.
- The current `tauri.conf.json` sets `"csp": null`. The frontend is fully
  bundled and renders user content as text, but a CSP would add defense in
  depth if a rendering bug ever allowed markup injection. Treat that as a
  hardening opportunity, not a claim that one exists today.

---

## 11. Privacy controls checklist

For a privacy-sensitive setup:

1. **Disable what you do not need.** Settings → Features: turn off Clipboard
   Capture and, if you do not need it, Spellchecker.
2. **Enable at-rest encryption** and confirm the UI does not warn about a
   missing keychain.
3. **Use a sync passphrase** for any folder that leaves the machine.
4. **Keep `Review sentence (AI)` off** unless you accept sending typed
   sentences to the provider.
5. **Add exclusions.** Use spellcheck **Exclude apps**, autotext **Never expand
   in**, and per-phrase app scope for password managers, banking, and terminals.
6. **Do not run with `PHRASEXP_DEBUG=1`** during normal use.
7. **Protect exports.** A JSON backup contains sensitive bodies in plaintext.
8. **Review clipboard history** and clear it if you copy secrets.
9. **Audit AI actions** — custom prompts and brand voice are sent to the
   provider with every AI call.
10. **Back up the keychain entry** if losing encrypted data would be
    unacceptable.

---

## 12. Reporting a security issue

Do not open a public issue for a vulnerability that could expose user data or
enable code execution. Contact the maintainer privately through the repository's
security contact or a direct message, include reproduction steps and the
version, and allow time for a fix before disclosure.
