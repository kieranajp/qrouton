import { expect, test } from "@playwright/test";

const status = (page) => page.locator(".dialog .status");
const name = (page) => page.locator(".pair input").first();

const opened = async (page, search = "") => {
  await page.goto("/tests/assembly-bridge.html" + search);
  await expect(page.locator(".dialog")).toBeVisible();
};

const toAgentStep = async (page) => {
  await name(page).fill("thing");
  await page.getByRole("button", { name: "Choose repositories" }).click();
  await page.locator(".rows").getByRole("button", { name: "Editing", exact: true }).click();
  await page.getByRole("button", { name: "Choose an agent" }).click();
  await expect(page.getByText("Who runs it, and how?")).toBeVisible();
};

test("refused and empty agent lists explain why on the agent step", async ({ page }) => {
  await opened(page, "?fail=Runners");
  await expect(status(page)).toHaveText("no agent command");
  await toAgentStep(page);
  await expect(status(page)).toHaveText("no agent command");

  await opened(page, "?runners=none");
  await toAgentStep(page);
  await expect(status(page)).toContainText("No agent was found on your PATH");
});

test("typing previews once without Check until advance, description never crosses bridge, and ticket fetch fills fields", async ({ page }) => {
  await opened(page);
  await expect.poll(() => page.evaluate(() => window.bridge.count("Preview"))).toBeGreaterThan(0);
  const settled = await page.evaluate(() => window.bridge.count("Preview"));

  const ticket = "https://linear.app/issue/LIF-2841";
  await page.locator(".field").filter({ hasText: "TICKET" }).locator("input").fill(ticket);
  await page.getByRole("button", { name: "Fetch" }).click();
  await expect(name(page)).toHaveValue("Stage 2 blocker: Verifier 401s the Gympass partner integration");
  await expect(page.getByPlaceholder("short change summary")).toHaveValue("verifier-401s-gympass-partner");
  await expect(page.locator("textarea")).toHaveValue("The verifier rejects the partner response.");
  await expect.poll(() => page.evaluate(({ ticket }) =>
    window.bridge.calls().some(({ name, args }) =>
      name.endsWith(".Preview") && args[0]?.ticket === ticket && args[0]?.branchDescription === "verifier-401s-gympass-partner"),
  { ticket })).toBe(true);

  await opened(page);
  await expect.poll(() => page.evaluate(() => window.bridge.count("Preview"))).toBeGreaterThan(0);
  const fresh = await page.evaluate(() => window.bridge.count("Preview"));

  await page.locator("textarea").first().pressSequentially("done looks like this", { delay: 5 });
  await page.waitForTimeout(250);
  expect(await page.evaluate(() => window.bridge.count("Preview"))).toBe(fresh);
  expect(await page.evaluate(() => window.bridge.count("Check"))).toBe(0);

  await name(page).pressSequentially("rename workbench", { delay: 5 });
  await expect.poll(() => page.evaluate(() => window.bridge.count("Preview"))).toBeGreaterThan(fresh);
  expect(await page.evaluate(() => window.bridge.count("Check"))).toBe(0);
  expect(await page.evaluate(() => window.bridge.count("Preview"))).toBeLessThanOrEqual(fresh + 3);

  await page.getByRole("button", { name: "Choose repositories" }).click();
  await expect.poll(() => page.evaluate(() => window.bridge.count("Check"))).toBe(1);
});
