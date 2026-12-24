import { expect, test } from "@playwright/test";

const mirror = (session, status, extra = {}) => ({ session, step: "mirror", status, repo: "acme/api", percent: 0, ...extra });

async function add(page) {
  await page.goto("/tests/picker.html");
  await expect(page.locator(".rows .name")).toHaveText(["acme/api"]);
  await page.getByRole("button", { name: "Add repositories" }).click();
  await expect(page.locator(".rows")).toHaveCount(0);
}

// A picker that drops the slug filter would draw another session's assembly; Escape must stay live while busy.
test("progress filters by session and Escape aborts a running add", async ({ page }) => {
  await add(page);
  await page.evaluate((events) => events.forEach(window.picker.progress), [
    mirror("octopus", "started"),
    mirror("squid", "started"),
    mirror("octopus", "advanced", { phase: "Receiving objects", percent: 40 }),
  ]);

  const steps = page.locator(".progress .step");
  await expect(steps).toHaveCount(2);
  await expect(steps.nth(1).locator(".detail")).toHaveText("Receiving objects");
  await expect(steps.nth(1).locator(".percent")).toHaveText("40%");

  await page.keyboard.press("Escape");
  await expect.poll(() => page.evaluate(() => window.picker.aborts())).toEqual([["octopus"]]);
});

// Cancel must abort once, refusal returns to the list with the reason, and a retry starts fresh and can abort again.
test("Cancel aborts a running add, refusal returns to list, and retry resets rows and abort guard", async ({ page }) => {
  await add(page);
  const cancel = page.getByRole("button", { name: "Cancel" });
  await expect(page.getByRole("button", { name: "Add repositories" })).toBeDisabled();
  await expect(cancel).toBeEnabled();

  await page.evaluate((event) => window.picker.progress(event), mirror("octopus", "failed", { error: "stalled" }));
  await expect(page.locator(".progress .step")).toHaveCount(1);

  await cancel.click();
  await cancel.click();
  await expect.poll(() => page.evaluate(() => window.picker.aborts())).toEqual([["octopus"]]);
  await expect(page.locator(".progress")).toHaveCount(1);

  await page.evaluate(() => window.picker.refuse("adding repositories was cancelled"));
  await expect(page.locator(".rows .name")).toHaveText(["acme/api"]);
  await expect(page.locator(".footer .status")).toHaveText("adding repositories was cancelled");
  expect(await page.evaluate(() => window.picker.closeRequests())).toBe(0);

  await page.getByRole("button", { name: "Add repositories" }).click();
  await expect.poll(() => page.evaluate(() => window.picker.confirms())).toBe(2);
  await expect(page.locator(".progress")).toHaveCount(1);
  await expect(page.locator(".progress .step")).toHaveCount(0);
  await cancel.click();
  await expect.poll(() => page.evaluate(() => window.picker.aborts().length)).toBe(2);
});

// An abort that reaches Go before the add registers stops nothing, and a dead Cancel would strand that add.
test("Cancel stays live when an abort finds no add running yet", async ({ page }) => {
  await add(page);
  await page.evaluate(() => window.picker.abortFinds(false));
  const cancel = page.getByRole("button", { name: "Cancel" });
  await cancel.click();
  await expect.poll(() => page.evaluate(() => window.picker.aborts().length)).toBe(1);
  await page.evaluate(() => window.picker.abortFinds(true));
  await cancel.click();
  await expect.poll(() => page.evaluate(() => window.picker.aborts().length)).toBe(2);
});
