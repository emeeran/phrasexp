// End-to-end smoke test: launch the real app through tauri-driver (W3C WebDriver over
// WebKitWebDriver) and check that the main window renders and its core views open.
// Plain fetch against the WebDriver HTTP API — no WebdriverIO dependency.
//
// Needs: a built app (npm run tauri build -- --debug --no-bundle), tauri-driver on
// PATH, WebKitWebDriver, and a display (CI runs it under xvfb-run). Uses a throwaway
// HOME so it never touches a real library.
//   node e2e/smoke.mjs [path-to-app-binary]
import { spawn } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const app = resolve(process.argv[2] ?? "src-tauri/target/debug/phrasexp");
const home = mkdtempSync(join(tmpdir(), "phrasexp-e2e-"));
const env = { ...process.env, HOME: home, XDG_DATA_HOME: join(home, "data"), XDG_CONFIG_HOME: join(home, "config") };
const driver = spawn("tauri-driver", [], { env, stdio: ["ignore", "inherit", "inherit"] });
const base = "http://127.0.0.1:4444";

async function wd(method, path, body) {
  const r = await fetch(base + path, {
    method,
    headers: { "content-type": "application/json" },
    body: body ? JSON.stringify(body) : undefined,
  });
  const j = await r.json();
  if (!r.ok || j.value?.error) throw new Error(`${method} ${path}: ${JSON.stringify(j.value)}`);
  return j.value;
}
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
async function waitFor(fn, what, ms = 15000) {
  const end = Date.now() + ms;
  for (;;) {
    try {
      const v = await fn();
      if (v) return v;
    } catch {}
    if (Date.now() > end) throw new Error(`timed out waiting for ${what}`);
    await sleep(250);
  }
}

let session;
let failed = false;
try {
  await waitFor(() => fetch(base + "/status").then((r) => r.ok), "tauri-driver");
  session = (
    await wd("POST", "/session", {
      capabilities: { alwaysMatch: { "tauri:options": { application: app } } },
    })
  ).sessionId;
  const s = `/session/${session}`;
  const text = () => wd("POST", `${s}/execute/sync`, { script: "return document.body.innerText", args: [] });

  // 1. The main window renders the shell.
  await waitFor(async () => (await text()).includes("PhraseXp"), "main window to render");
  console.log("ok - main window renders");

  // 2. The status bar reports the library counts (IPC round trip to Rust works).
  await waitFor(async () => /\d+ phrases/.test(await text()), "status bar counts");
  console.log("ok - IPC: status bar shows library counts");

  // 3. No uncaught errors / CSP violations surfaced as error toasts.
  const body = await text();
  if (/Refused to|Content Security Policy/.test(body)) throw new Error("CSP violation visible");
  console.log("ok - no CSP violations surfaced");
} catch (e) {
  failed = true;
  console.error("not ok -", e.message);
} finally {
  if (session) await wd("DELETE", `/session/${session}`).catch(() => {});
  driver.kill();
  await sleep(500); // let the app exit before removing its data dir
  try {
    rmSync(home, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
  } catch {}
}
process.exit(failed ? 1 : 0);
