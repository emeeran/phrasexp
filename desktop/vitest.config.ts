import { defineConfig } from "vitest/config";
import { svelte } from "@sveltejs/vite-plugin-svelte";
import { fileURLToPath } from "node:url";

// Standalone test config — deliberately NOT the app's vite.config.js (whose
// sveltekit() plugin needs the full .svelte-kit context and dev-server flags).
// The svelte plugin compiles components and .svelte.ts stores for tests. Component
// tests opt into jsdom per file (`// @vitest-environment jsdom`); everything else
// stays in node.
export default defineConfig({
  plugins: [svelte()],
  resolve: {
    // Svelte 5's client build (mount) instead of its server build.
    conditions: ["browser"],
    alias: {
      $lib: fileURLToPath(new URL("./src/lib", import.meta.url)),
    },
  },
  test: {
    environment: "node",
    include: ["src/**/*.test.ts"],
  },
});
