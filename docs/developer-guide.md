# PhraseXp Developer Guide

**Version covered:** PhraseXp 1.10.2

This guide covers building, testing, extending, and releasing the desktop
application. For the runtime design behind these instructions, see
[Architecture](architecture.md).

---

## 1. Prerequisites

| Tool | Version | Notes |
|---|---|---|
| Rust | stable (2021 edition) | `rustup` recommended. |
| Node.js | 20+ | CI uses Node 20. |
| npm | bundled with Node | Lockfile is `desktop/package-lock.json`. |
| Tauri CLI | installed as a dev dependency (`@tauri-apps/cli`) | Run via `npm run tauri` or `cargo tauri`. |

### Linux build dependencies

Ubuntu/Debian:

```bash
sudo apt install \
  libwebkit2gtk-4.1-dev build-essential curl wget file \
  libxdo-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev
```

Runtime helpers:

```bash
sudo apt install xdotool          # focused-window title (per-app scope)
sudo apt install ydotool          # Wayland input injection
```

Wayland silent autotext also needs read access to `/dev/input`:

```bash
sudo usermod -aG input "$USER"    # then log out and back in
```

### Windows / macOS

No extra packages beyond the Tauri prerequisites. macOS needs Accessibility and
Input Monitoring grants at runtime; those are user permissions, not build
dependencies.

---

## 2. Get running

```bash
git clone https://github.com/emeeran/phrasexp.git
cd phrasexp/desktop
npm install
npm run tauri dev
```

Notes:

- Always run npm commands from `desktop/`, not the repository root. The root has
  no `package.json`.
- The first Rust build compiles the full dependency tree and takes several
  minutes.
- `npm run dev` (bare Vite) serves the frontend but cannot exercise Tauri IPC.
  Use `npm run tauri dev` for real work.
- The dev server runs on `http://localhost:1420`; release builds use the
  `custom-protocol` feature to load embedded assets. Without that feature a
  release binary tries to reach localhost and shows an error page.

Production bundles:

```bash
cd desktop
npm run tauri build
# artifacts under desktop/src-tauri/target/release/bundle/
```

---

## 3. Repository map for developers

| Path | What lives there |
|---|---|
| `desktop/src/routes/+page.svelte` | SPA entry; branches on the window label (`main` vs `popup`). |
| `desktop/src/lib/components/shell/` | Sidebar, header, status bar, app shell. |
| `desktop/src/lib/components/library/` | Folder tree, phrase list, detail pane, test panel. |
| `desktop/src/lib/components/editor/` | Phrase editor, macro fields/picker, triggers, variations. |
| `desktop/src/lib/components/popup/` | All popup modes and AI option parsing. |
| `desktop/src/lib/components/settings/` | Settings sections, data tools, import wizard. |
| `desktop/src/lib/components/ai/`, `macros/`, `clipboard/` | AI page, macro gallery, clipboard page. |
| `desktop/src/lib/stores/` | Svelte 5 runes stores. |
| `desktop/src/lib/invoke.ts` | Typed wrappers for every command. Add new commands here. |
| `desktop/src/lib/types.ts` | TypeScript mirror of Rust DTOs. Keep in sync. |
| `desktop/src/lib/macros.ts` | Macro catalogue, labels, field descriptors, defaults. |
| `desktop/src-tauri/src/lib.rs` | Builder, startup, tray, hotkeys, `AppState`. |
| `desktop/src-tauri/src/commands.rs` | Every command; imports/exports; AI streaming. |
| `desktop/src-tauri/src/db/repo.rs` | Schema migrations and queries. |
| `desktop/src-tauri/src/domain/models.rs` | Canonical data model. |
| `desktop/src-tauri/src/domain/expand.rs` | Macro evaluation helpers. |
| `desktop/src-tauri/src/triggers/` | Listener, injection, clipboard, AI, app context. |
| `desktop/src-tauri/src/sync.rs` | Folder sync. |
| `desktop/src-tauri/capabilities/default.json` | Tauri permission grants. |
| `core/`, `android/` | Android IME spike; independent of the desktop app. |

---

## 4. Build, test, and lint commands

| Command | Working directory | Purpose |
|---|---|---|
| `npm run tauri dev` | `desktop/` | Run the app with hot reload. |
| `npm run tauri build` | `desktop/` | Build installable bundles. |
| `npm run check` | `desktop/` | `svelte-check` + TypeScript. |
| `npm run test` | `desktop/` | Vitest unit tests. |
| `cargo test` | `desktop/src-tauri/` | Rust unit tests. |
| `cargo clippy --all-targets -- -D warnings` | `desktop/src-tauri/` | Lint; warnings are errors in CI. |
| `cargo fmt` | `desktop/src-tauri/` | Format Rust. |
| `cargo test` | `core/` | Host tests for the portable Android core. |

CI (`.github/workflows/ci.yml`) runs on Ubuntu, Windows, and macOS:

1. `npm ci`
2. `npm run check`
3. `npm test`
4. `cargo clippy --all-targets -- -D warnings`
5. `cargo test`
6. Unsigned bundle build (`deb`, `msi`, `app,dmg`)

The Linux job also asserts that `Cargo.lock` contains the real keyring backend
crates. This guards a subtle regression: the `keyring` crate silently compiles
to an in-memory mock when its per-OS backend features are missing, which would
make at-rest encryption appear to work while storing the key nowhere.

---

## 5. Conventions

### Rust

- Module-level `//!` comments explain the *why* and the platform constraints,
  not just the *what*. Follow that style.
- Return `DomainResult<T>` from domain/db code and convert to `ApiError` at the
  command boundary.
- Never hold a mutex guard across an `.await`. Take the value you need, drop the
  guard, then await.
- Keep pure logic in testable functions. The expansion engine, import parsers,
  ranking, and sync merge are all unit-tested that way.
- Prefer small, named helpers over long inline blocks; the codebase uses
  comments to record invariants (for example why a clipboard restore is
  synchronous).
- Do not silently swallow injector or storage errors that affect user-visible
  state. Usage stats and last-delivery caching depend on honest errors.

### Frontend

- Svelte 5 runes (`$state`, `$derived`, `$effect`) only; no legacy stores.
- Call `api.*` from `src/lib/invoke.ts`, never `invoke()` directly in a
  component. That keeps argument names and return types in one place.
- Keep `types.ts` in sync with `models.rs`. When you change a DTO, update both.
- Popup keyboard handling is special: while the X11 grab is active, navigation
  keys arrive as `offer-key` events. Do not move that logic to DOM `keydown`.
- Prefer derived state over duplicated flags.
- Use the existing `Modal`, `Icon`, `HotkeyInput`, `TagInput`, `Toast`, and
  `EmptyState` components instead of ad-hoc equivalents.

### Documentation

- User-visible behavior changes belong in `docs/user-manual.md`.
- Command/event/schema changes belong in `docs/reference/ipc-and-data.md`.
- Subsystem boundary or data-flow changes belong in `docs/architecture.md`.

---

## 6. Adding a Tauri command

Worked example: a command that returns the number of learned spellcheck pairs.

1. **Implement it in `commands.rs`** with the `#[tauri::command]` attribute:

   ```rust
   #[tauri::command]
   pub fn learned_count(state: State<'_, AppState>) -> Result<usize, ApiError> {
       Ok(state
           .spellcheck_learned
           .lock()
           .map(|m| m.len())
           .unwrap_or(0))
   }
   ```

   Keep the signature `serde`-friendly. `State` and `AppHandle` are injected;
   everything else is an IPC argument.

2. **Register it** in `lib.rs` inside `generate_handler![]`. A command that is
   not listed is not callable, and the frontend error is not obvious.

3. **Add a typed wrapper** in `desktop/src/lib/invoke.ts`:

   ```ts
   learnedCount: () => invoke<number>("learned_count"),
   ```

   Tauri converts camelCase JS argument keys to snake_case Rust parameters.
   Match the Rust parameter names exactly.

4. **Add or update types** in `desktop/src/lib/types.ts` if the command returns
   a struct.

5. **Call it** from a store or component and handle the error path with
   `errMsg(e)` and a toast.

6. **Test it** if it contains logic. Pure helpers in `commands.rs` are tested in
   the same file's `#[cfg(test)]` module. Commands that only marshal state are
   usually covered indirectly.

7. **Update the reference** in `docs/reference/ipc-and-data.md`.

### Capabilities

Commands do not need capability entries, but any *plugin* API the frontend calls
does. Add permissions to `desktop/src-tauri/capabilities/default.json`.
Capabilities apply to both the `main` and `popup` windows.

---

## 7. Adding a macro

Macros touch four places. Missing one produces a macro that serializes but does
not evaluate, or evaluates but cannot be edited.

1. **`domain/models.rs`** — add a variant to `Macro`. Use `#[serde(default)]`
   for optional fields so old stored bodies still deserialize.

   ```rust
   /// Output of a custom generator.
   Widget { flavor: String },
   ```

2. **`domain/expand.rs`** — evaluate the pure part. If the macro needs the
   database, clipboard, or network, handle it in `db/repo.rs::expand_inner`
   instead (like `nested`, `counter`, `ai`, `cite`). If it produces a
   non-text chunk, push an `OutChunk` variant.

3. **`desktop/src/lib/macros.ts`** — add the label, group, icon, and field
   descriptors. The editor renders macro fields from this catalogue.

4. **`desktop/src/lib/components/editor/MacroFields.svelte`** and
   `MacroPicker.svelte` — add any special-case editor UI (a file picker, an
   option list, a phrase picker) and place the macro in a picker group.

5. **`types.ts`** — mirror the new variant in the `Macro` union.

6. **Tests** — add a case to `domain/expand.rs` (pure) or `db/repo.rs`
   (stateful). Cover defaults and malformed input.

7. **Docs** — add a row to the macro table in `docs/user-manual.md` and the
   reference.

Keep untrusted macros in mind: if the macro reads files, environment variables,
or runs processes, it must be covered by `Phrase::has_untrusted_macros` so
imports and sync refuse it.

---

## 8. Adding a setting

1. **`domain/models.rs`** — add the field to `Settings` with a `#[serde(default =
   "...")]` function, and set the default in `Settings::defaults()`.
2. **`db/repo.rs` migrations** — add an `ALTER TABLE settings ADD COLUMN …`
   statement to the migration list. Existing DBs get the column; new DBs get the
   base schema plus the same ALTERs, which are harmless.
3. **Save/load plumbing** — `load_settings` and `save_settings` enumerate columns
   explicitly. Add the field to both the SELECT/INSERT column lists, the
   `params![]`, and the `ON CONFLICT DO UPDATE` clause. This is the most common
   place to forget a field.
4. **Runtime flags** — if the setting affects a background thread, add an
   `Arc<Atomic*>`/`Arc<Mutex<_>>` to `AppState`, initialize it in `setup`, and
   apply changes in `set_settings`. Recompute derived flags such as
   `app_poll_needed`.
5. **UI** — add the control to the relevant `components/settings/*Panel.svelte`
   and include it in the settings store's draft/save path.
6. **Migration of intent** — if enabling the setting requires rewriting existing
   rows (like at-rest encryption), do it in `set_settings` and provide a
   `*_status` command so the UI can warn when the feature cannot actually work.
7. **Docs** — add the row to the settings reference in the user manual and the
   JSON shape in the IPC reference.

---

## 9. Adding an event

Backend:

```rust
use tauri::Emitter;
let _ = app.emit("my-event", payload);
```

Frontend:

```ts
import { listen } from "@tauri-apps/api/event";

const unlisten = await listen<Payload>("my-event", (event) => {
  // update state
});
```

Rules:

- Register listeners in `onMount` and call `unlisten` on teardown.
- Events are process-wide. If only the popup should react, check the window
  label or keep the listener in `Popup.svelte`.
- Add the event to the table in `docs/reference/ipc-and-data.md`.

---

## 10. Database migrations

There is no migration framework. `Db::open` runs:

1. The base schema (`migrations/0001_init.sql`).
2. An ordered list of `ALTER TABLE` / `CREATE TABLE IF NOT EXISTS` statements.
   Errors are ignored so re-running is safe.

When changing the schema:

- Append new statements; never edit or reorder existing ones. Users have
  databases at every historical shape.
- Make new columns nullable or give them a default.
- If you need a data backfill, write it as idempotent SQL or a guarded Rust
  pass, and make it safe to run on every launch.
- Update the schema section of the IPC reference.

---

## 11. Debugging

### Runtime tracing

```bash
PHRASEXP_DEBUG=1 npm run tauri dev
```

This logs webview URLs, key events, buffer matches, injections, clipboard
captures, app-context polling, and popup shows to stderr.

**Privacy:** debug output can contain typed buffers and expansion content. Do
not leave it on during normal use and scrub logs before sharing.

### Common symptoms

| Symptom | Likely cause |
|---|---|
| Release build shows a localhost error page | Built without the `custom-protocol` feature. Use the Tauri build, not a bare `cargo build --release`. |
| Autotext never fires, header says `blocked` | Listener has no input access: Wayland `input` group, macOS grants, Windows policy. |
| Autotext fires but nothing is typed | Injection path: ydotool/ydotoold on Wayland, elevation mismatch on Windows, permissions on macOS. |
| Encryption toggle cannot be enabled | Keychain unavailable (`crypto_status.available == false`). |
| Hotkeys do nothing on Wayland | The global-shortcut plugin is X11-only; PhraseXp routes chords through its key listener, which needs evdev access. |
| `no such column` on startup | A migration was edited instead of appended, or a settings column was added to the model but not the load/save SQL. |
| Popup receives no keys on GNOME | Focus-stealing prevention; the popup uses an X11 grab and retries focus. Check the grab log lines. |

### Inspecting the database

```bash
sqlite3 ~/.local/share/com.phrasexp.app/phrasexp.db
```

Useful queries:

```sql
SELECT id, name, abbreviation, deleted_at FROM phrases;
SELECT * FROM settings;
SELECT * FROM counters;
SELECT * FROM ai_actions ORDER BY sort_order;
```

Sensitive bodies, the AI key, and clipboard text are ciphertext when at-rest
encryption is active. Do not expect readable values there.

---

## 12. Release process

Releases are tag-driven. Full signing details are in
[`RELEASING.md`](../RELEASING.md); the short version:

1. Bump the version in:
   - `desktop/src-tauri/Cargo.toml`
   - `desktop/src-tauri/tauri.conf.json`
   - `desktop/package.json` and `desktop/package-lock.json` (dev-only, but keep them consistent)
   - `desktop/src-tauri/Cargo.lock` (the `phrasexp` package entry)
2. Commit and tag:

   ```bash
   git tag v1.10.2
   git push origin main --tags
   ```

3. The `release` workflow builds:
   - Linux: `.deb` and AppImage
   - Windows: MSI and NSIS
   - macOS: `.app` and `.dmg`
4. It opens a **draft** GitHub release with artifacts attached. Review and
   publish.

Signing is environment-driven:

- macOS: `APPLE_CERTIFICATE`, `APPLE_CERTIFICATE_PASSWORD`,
  `APPLE_SIGNING_IDENTITY`, `APPLE_ID`, `APPLE_PASSWORD`, `APPLE_TEAM_ID`.
- Windows: `CSC_LINK`, `CSC_KEY_PASSWORD`, plus the certificate thumbprint in
  `tauri.conf.json`.
- Linux: unsigned (no apt repository/GPG infrastructure).

Without secrets the builds are unsigned; Gatekeeper and SmartScreen warn.
macOS builds cannot be distributed through the Mac App Store because the
sandbox forbids global event taps.

---

## 13. Android IME spike

`core/` is a portable Rust core and `android/` is a minimal IME that exercises
it. They have their own workflow (`.github/workflows/android.yml`) which:

1. Runs `cargo test` in `core/`.
2. Installs `cargo-ndk` and builds the `.so` for arm64 and x86_64.
3. Assembles a debug APK with Gradle.

This is a P0 spike, not a shipped product. Changes there do not affect the
desktop application, and the desktop CI does not build it.

---

## 14. Gotchas worth knowing

- **Two windows, one bundle.** `+page.svelte` decides what to render from the
  window label. Importing shell code into the popup path bloats the popup and
  can start main-only listeners.
- **Single instance.** A second launch focuses the first window. If you need to
  test cold-start behavior, quit from the tray first; closing the window only
  hides it.
- **Closing hides.** `CloseRequested` on `main` is prevented and the window is
  hidden. Tests and screenshots must account for a still-running process.
- **The listener buffer is 64 chars.** Long test abbreviations silently never
  match.
- **The decoder is US-layout.** Non-US layouts produce different characters and
  are a known limitation, not a bug to fix in one file.
- **Echo suppression.** Injected keys are observed by the listener. If you
  change injection or expansion, preserve the injecting flag/timestamp logic or
  expansions will re-trigger themselves.
- **Clipboard paste is synchronous.** The 200 ms settle and restore must stay
  synchronous; a detached restore lets two rapid expansions clobber each other.
- **Keyring backends are feature-gated.** Check `Cargo.toml` per-target keyring
  sections before touching dependency features.
- **Two hotkey backends.** OS global shortcuts are used where reliable; on
  Linux the key listener routes chords because the plugin is X11-only. Parse
  strings with `hotkey.rs::split_chord` so both agree on aliases.
- **Untrusted boundaries.** JSON import and sync must reject `shell`, `file`,
  and `env` macros. Any new macro with side effects must join that check.

---

## 15. Where to start reading

For a new contributor, this order gives the best mental model:

1. `domain/models.rs` — what a phrase, trigger, macro, and setting are.
2. `desktop/src/lib/types.ts` — the same shapes on the frontend.
3. `triggers/autotext/index.rs` and `expand.rs` — matching and expansion.
4. `db/repo.rs::expand_inner` — where stateful macros resolve.
5. `triggers/inject.rs` — how output reaches the focused app.
6. `commands.rs` — the boundary between UI and core.
7. `lib.rs` — startup, hotkeys, tray, and AI selection.
8. `desktop/src/lib/components/popup/Popup.svelte` — the most stateful UI.

For behavior questions, the [User Manual](user-manual.md) is authoritative for
users; for data shapes and commands, the
[IPC & Data Reference](reference/ipc-and-data.md) is authoritative.
