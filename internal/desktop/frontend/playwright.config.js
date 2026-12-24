import { defineConfig } from "@playwright/test";

const port = process.env.QROUTON_TEST_PORT || "4178";

export default defineConfig({
  testDir: "./tests",
  fullyParallel: true,
  workers: process.env.CI ? "100%" : undefined,
  outputDir: "./node_modules/.cache/playwright-results",
  use: { baseURL: `http://127.0.0.1:${port}` },
  webServer: {
    command: "node scripts/playwright-server.js",
    url: `http://127.0.0.1:${port}/tests/viewport.html`,
    reuseExistingServer: false,
  },
});
