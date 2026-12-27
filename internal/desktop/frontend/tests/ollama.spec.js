import { expect, test } from "@playwright/test";

const calls = (page) => page.evaluate(() => window.calls);

test("missing model downloads with progress, cancels, retries on failure, and quiets when ready", async ({ page }) => {
  await page.goto("/tests/ollama.html?state=missing");
  await expect(page.getByText("all-minilm:22m-l6-v2-fp16")).toBeVisible();
  await page.getByRole("button", { name: "Download model" }).click();
  await expect.poll(() => calls(page)).toContain("Pull");

  await page.evaluate(() =>
    window.emitOllama({ state: "pulling", detail: "pulling abc", completed: 23e6, total: 46e6 }),
  );
  await expect(page.getByRole("progressbar")).toHaveAttribute("aria-valuenow", "50");
  await expect(page.getByText("23.0 MB of 46.0 MB")).toBeVisible();
  await expect(page.getByText("If qrouton restarts, resume it in Settings.")).toBeVisible();

  await page.evaluate(() =>
    window.emitOllama({ state: "pulling", detail: "pulling abc", completed: 46e6, total: 46e6 }),
  );
  await expect(page.getByRole("progressbar")).toHaveAttribute("aria-valuenow", "100");
  await page.getByRole("button", { name: "Cancel" }).click();
  await expect.poll(() => calls(page)).toContain("CancelPull");

  await page.evaluate(() => window.emitOllama({ state: "failed", reason: "disk full" }));
  await expect(page.getByText("The download failed: disk full")).toBeVisible();
  await page.getByRole("button", { name: "Try again" }).click();
  await expect.poll(async () => (await calls(page)).filter((c) => c === "Pull").length).toBe(2);

  await page.evaluate(() => window.emitOllama({ state: "ready" }));
  await expect(page.getByText("Semantic search is ready.")).toBeVisible();
  await expect(page.getByRole("button")).toHaveCount(0);
});

test("unreachable Ollama distinguishes missing from stopped and re-checks", async ({ page }) => {
  await page.goto("/tests/ollama.html?state=unreachable");
  await expect(page.getByText("search will be keyword-only")).toBeVisible();
  await page.getByRole("button", { name: "Get Ollama" }).click();
  await expect.poll(() => page.evaluate(() => window.openedURL)).toBe("https://ollama.com/download");
  await expect(page.getByRole("button", { name: "Check again" })).toBeVisible();

  await page.evaluate(() => window.emitOllama({ state: "unreachable", installed: true }));
  await expect(page.getByText("Ollama is installed but not running.")).toBeVisible();
  await expect(page.getByRole("button", { name: "Get Ollama" })).toHaveCount(0);
  await page.getByRole("button", { name: "Check again" }).click();
  await expect.poll(async () => (await calls(page)).filter((c) => c === "Check").length).toBe(2);
});
