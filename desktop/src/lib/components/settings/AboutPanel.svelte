<script lang="ts">
  // About panel — version, stack, links.
  import { getVersion } from "@tauri-apps/api/app";
  import { onMount } from "svelte";

  import { api } from "$lib/invoke";
  import type { Diagnostics } from "$lib/types";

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
</style>
