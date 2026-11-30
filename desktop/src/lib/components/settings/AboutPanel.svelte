<script lang="ts">
  // About panel — version, stack, links.
  import { getVersion } from "@tauri-apps/api/app";
  import { onMount } from "svelte";

  import { api } from "$lib/invoke";
  import type { Diagnostics, SetupReport } from "$lib/types";

  let appVersion = $state("…");
  onMount(async () => {
    appVersion = await getVersion().catch(() => "unknown");
  });

  // Diagnostics (4.3): what to look at — and paste into a bug report — when
  // "I typed it and nothing happened". The report carries no settings values.
  let diag = $state<Diagnostics | null>(null);
  let diagErr = $state("");
  let copied = $state(false);
  async function loadDiagnostics() {
    diagErr = "";
    try {
      diag = await api.diagnostics();
    } catch (e) {
      diagErr = e instanceof Error ? e.message : String(e);
    }
  }
  function report(d: Diagnostics): string {
    const threads = Object.entries(d.status.threads ?? {})
      .map(([n, h]) => `  ${n}: ${h.alive ? "alive" : "down"}, ${h.panics} panic(s)${h.last_panic ? ` — ${h.last_panic}` : ""}`)
      .join("\n");
    return [
      `PhraseXp ${d.version} on ${d.os} (${d.session})`,
      `autotext: enabled=${d.status.enabled} running=${d.status.running} degraded=${!!d.status.degraded}`,
      `threads:\n${threads || "  (none reported)"}`,
      `log: ${d.log_dir ?? "(not initialized)"}`,
      "--- last log lines ---",
      ...d.log_tail,
    ].join("\n");
  }
  // Setup check (7.6): each prerequisite for reading keys and typing on Linux, with
  // the command that fixes a failing one.
  let setup = $state<SetupReport | null>(null);
  let countdown = $state(0);
  async function runSetupCheck() {
    setup = await api.setupCheck().catch(() => null);
  }
  async function testTyping() {
    countdown = 3;
    await api.testInjection(3000).catch(() => {});
    const t = setInterval(() => {
      countdown -= 1;
      if (countdown <= 0) clearInterval(t);
    }, 1000);
  }
  const copy = (text: string) => navigator.clipboard.writeText(text).catch(() => {});

  async function copyReport() {
    if (!diag) return;
    await navigator.clipboard.writeText(report(diag)).catch(() => {});
    copied = true;
    setTimeout(() => (copied = false), 1500);
  }
</script>

<div class="about">
  <img class="about-logo" src="/logo-white.png" alt="PhraseXp" width="56" height="56" />
  <h2>PhraseXp</h2>
  <span class="faint">v{appVersion} · Tauri 2 + Rust + Svelte 5</span>
  <p>Lightweight, local-first text expander. Type an abbreviation to expand it, summon a search popup with a global hotkey, or use macros, Markdown, AI, and spellcheck to automate your typing.</p>
  <div class="divider"></div>
  <p class="about-credit">Developed by <strong>Dawnstar</strong></p>
  <a href="https://github.com/emeeran/phrasexp" target="_blank" rel="noopener">GitHub ↗</a>
</div>

<section class="card diag" aria-labelledby="setup-h">
  <div class="card-h" id="setup-h">Setup check</div>
  <p class="faint">Checks what PhraseXp needs to read your keystrokes and type expansions.</p>
  <div class="row">
    <button type="button" onclick={runSetupCheck}>{setup ? "Check again" : "Run setup check"}</button>
    <button type="button" onclick={testTyping} disabled={countdown > 0}>
      {countdown > 0 ? `Click into a text field… ${countdown}` : "Test typing"}
    </button>
  </div>
  {#if setup}
    {#if setup.checks.length === 0}
      <p class="faint">Nothing to check on this system.</p>
    {:else}
      <p class="faint">Session: {setup.session}</p>
      <ul class="checks">
        {#each setup.checks as c (c.id)}
          <li>
            <span class:ok={c.ok} class:warn={!c.ok && !c.optional} class:faint={!c.ok && c.optional} aria-hidden="true">
              {c.ok ? "✓" : c.optional ? "–" : "✗"}
            </span>
            <span class="sr-only">{c.ok ? "OK" : c.optional ? "Optional, missing" : "Problem"}:</span>
            <strong>{c.label}</strong> — {c.detail}
            {#if c.fix}
              <pre class="fix">{c.fix}</pre>
              <button type="button" class="tiny" onclick={() => copy(c.fix ?? "")}>Copy command</button>
            {/if}
          </li>
        {/each}
      </ul>
    {/if}
  {/if}
</section>

<section class="card diag" aria-labelledby="diag-h">
  <div class="card-h" id="diag-h">Diagnostics</div>
  {#if !diag}
    <button type="button" onclick={loadDiagnostics}>Show diagnostics</button>
    {#if diagErr}<p class="warn" role="alert">{diagErr}</p>{/if}
  {:else}
    <p class:warn={diag.status.degraded}>
      {#if diag.status.degraded}
        Something isn't working right — details below.
      {:else}
        Everything looks healthy.
      {/if}
      Listener: {diag.status.running ? "running" : "stopped"} · {diag.session} session
    </p>
    {#if diag.log_dir}<p class="faint">Log folder: <code>{diag.log_dir}</code></p>{/if}
    <pre class="log" aria-label="Recent log lines">{diag.log_tail.join("\n") || "(log is empty)"}</pre>
    <div class="row">
      <button type="button" onclick={copyReport}>{copied ? "Copied" : "Copy report"}</button>
      <button type="button" onclick={loadDiagnostics}>Refresh</button>
    </div>
  {/if}
</section>

<style>
  .about { display: flex; flex-direction: column; gap: 4px; align-items: center; text-align: center; padding: var(--sp-6) 0; }
  .about h2 { margin: 0; font-family: var(--font-display); font-size: var(--fs-2xl); letter-spacing: var(--tracking-display); }
  .about p { margin: 4px 0; font-size: var(--fs-base); color: var(--text-dim); line-height: 1.5; max-width: 46ch; }
  .about-credit { font-size: var(--fs-md); color: var(--text); }
  .about a { color: var(--accent); font-size: var(--fs-base); }
  .divider { height: 1px; background: var(--border-soft); width: 120px; margin: 8px 0; }
  .about-logo { align-self: center; }
  .diag { margin-top: var(--sp-4); display: flex; flex-direction: column; gap: 8px; }
  .diag .log { max-height: 240px; overflow: auto; font-size: var(--fs-xs); background: var(--surface-1); padding: 8px; border-radius: 6px; white-space: pre-wrap; }
  .diag .warn { color: var(--warn, #c80); }
  .diag .row { display: flex; gap: 8px; }
  .checks { list-style: none; padding: 0; margin: 0; display: flex; flex-direction: column; gap: 8px; }
  .checks .ok { color: var(--ok, #2a2); }
  .fix { font-size: var(--fs-xs); background: var(--surface-1); padding: 6px 8px; border-radius: 6px; white-space: pre-wrap; margin: 4px 0; }
  .sr-only { position: absolute; width: 1px; height: 1px; overflow: hidden; clip: rect(0 0 0 0); }
</style>
