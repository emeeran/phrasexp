# PhraseXp — Feature Review

**Overall:** PhraseXp is a genuinely substantial product, not a toy — a Rust core doing real OS-level work (evdev/rdev listening, enigo/ydotool injection, envelope encryption, Crossref lookups) behind a Svelte UI, with 168+ unit tests and a documented security model. It competes most directly with Espanso (cross-platform, local), aText (macOS), and PhraseExpress (Windows/enterprise), and it's differentiated by bundling an expander, spellchecker, clipboard manager, and BYO-key AI into one local app.

## Top 5 features

1. **Silent autotext with real polish** — case adaptation (`BR,`→`BEST REGARDS,`), delimiter-gated triggering (`sig␣` but not inside "signature"), regex triggers, multi-match chooser, and app-scoping/exclusions. Core loop is fast and native.
2. **Global fuzzy-search popup** — one hotkey finds any phrase by name/abbreviation with usage-aware ranking, then types it into the app you came from; also hosts input forms and the multi-match chooser.
3. **19-type macro engine** — datetime/datemath, input forms (text/select/checkbox), math, random, UUID, persistent counters, nested phrases, shell output, file/env, image, pick-random, delay, caret reposition, Crossref citations, and AI. Genuinely composable in one phrase.
4. **Built-in as-you-type spellchecker** — SymSpell + Damerau-Levenshtein + Soundex, bigram/QWERTY/case-aware ranking, silent or offer-popup modes, learned corrections, per-app exclusions. Fully local, 65K-word dictionary.
5. **Local-first library + data tools** — folders/tags, duplicate finder, usage stats, 50-deep version history, soft deletes, clipboard history, at-rest AES-256-GCM encryption via OS keychain, and 6-format import/export.



## Top 5 unique advantages over competitors

1. **Real local spellchecker bundled in an expander** — none of Espanso, TextExpander, aText, or PhraseExpress ship a learning, local, configurable spellchecker. This is the clearest technical differentiator.
2. **BYO-key, OpenAI-compatible AI with no account or proxy** — AI macros, 13 editable actions, streaming selection-rewrite (replace/insert/retry), and AI-generated `pick` variations, all direct-to-provider. TextExpander/Text Blaze are cloud/subscription; Espanso has no built-in AI; PhraseExpress needs third-party glue.
3. **Best-in-class migration story** — imports PhraseXp JSON, CSV, TextExpander CSV, Espanso YAML, **AutoHotkey hotstrings**, and **aText JSON/binary `.atext`**. That last two are rare; most rivals only import their own format or CSV.
4. **Serverless, passphrase-encrypted sync with tombstones** — point it at any folder (Syncthing/WebDAV/git/USB), last-writer-wins per phrase, deletions propagate, AES-256-GCM snapshot option. Competitors' sync is either subscription cloud (TextExpander) or a SQL/SCP server (PhraseExpress).
5. **Developer-power combo on Linux/Wayland as a first-class target** — regex triggers, shell/citation/counter macros, delay + cursor placement, evdev+ydotool Wayland support, portable mode, and repeat-last-output. aText is macOS-only, PhraseExpress is Windows-centric, and the big ones don't prioritize Linux/Wayland.

One honesty caveat: the docs claim delimiter-gated expansion is unmatched, but Espanso's `word: true` is close — so I'd lead with spellcheck, BYO-key AI, import breadth, and encrypted serverless sync, which are harder to dispute.

Also worth flagging from `AUDIT.md`: four serious blockers (untrusted macro execution via import/sync, tombstone sync bug, silent injection failures, corrupt-snapshot wipe) were real and are marked fixed, but several High items remain open — notably no persistent error log for the tray-hidden app, folder\_id dropped on phrase move, and plaintext sensitive bodies in sync snapshots. None are architectural, but they're the gap between "impressive" and "shippable."
