import { cpSync, globSync } from "node:fs";
import { resolve } from "node:path";
import { defineConfig } from "vite";
import { svelte } from "@sveltejs/vite-plugin-svelte";

const root = import.meta.dirname;
const outDir = resolve(root, "node_modules/.cache/playwright-dist");
const inputs = globSync("tests/*.html", { cwd: root }).map((file) => resolve(root, file));

const copyFixtures = {
  name: "qrouton-copy-test-fixtures",
  closeBundle() {
    cpSync(resolve(root, "tests/fixtures"), resolve(outDir, "tests/fixtures"), { recursive: true });
  },
};

export default defineConfig({
  // Matches the app build: Marp Core's inlined twemoji reads Node's `global`.
  define: { global: "globalThis" },
  logLevel: "warn",
  plugins: [svelte(), copyFixtures],
  resolve: {
    alias: { "/wails/runtime.js": resolve(root, "tests/wails-runtime.js") },
  },
  build: {
    outDir,
    emptyOutDir: true,
    minify: false,
    sourcemap: false,
    rollupOptions: {
      input: inputs,
      output: {
        manualChunks(id) {
          if (id.includes("marp")) return "marp";
          if (id.includes("xterm")) return "xterm";
          if (id.includes("node_modules")) return "vendor";
        },
      },
    },
  },
});
