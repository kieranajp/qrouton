import { expect, test } from "@playwright/test";

const review = (page) => page.getByRole("button", { name: "Review bug report", exact: true });
const create = (page) => page.getByRole("button", { name: "Create issue", exact: true });
const confirms = (page) => page.evaluate(() => window.bugs.calls("BugReports.Confirm"));
const cancels = (page) => page.evaluate(() => window.bugs.calls("BugReports.Cancel"));
const terminal = (page) => page.locator(".agent .host:visible textarea");

test.beforeEach(async ({ page }) => { await page.goto("/tests/bug-report.html"); });

test("arrival leaves typing alone, Cancel and Escape restore focus, and keyboard review requires Create issue", async ({ page }) => {
  await expect(terminal(page)).toBeFocused();
  await page.keyboard.type("before");
  await page.evaluate(() => window.bugs.queue("second", "background"));
  await expect(review(page)).toHaveCount(0);
  await expect(terminal(page)).toBeFocused();
  await page.evaluate(() => window.bugs.queue("first", "one"));
  await expect(review(page)).toBeVisible();
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await expect(terminal(page)).toBeFocused();
  await page.keyboard.type("after");
  expect(await confirms(page)).toEqual([]);
  expect((await page.evaluate(() => window.bugs.calls("Term.Write"))).length).toBeGreaterThan(0);

  await review(page).click();
  await expect(create(page)).toBeEnabled();
  await page.getByRole("button", { name: "Cancel", exact: true }).click();
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await expect(terminal(page)).toBeFocused();
  expect(await cancels(page)).toEqual([["first", "one"]]);

  await page.evaluate(() => window.bugs.queue("first", "two"));
  await review(page).focus();
  await page.keyboard.press("Enter");
  await expect(create(page)).toBeEnabled();
  await page.keyboard.press("Escape");
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await expect(terminal(page)).toBeFocused();
  expect(await cancels(page)).toEqual([["first", "one"], ["first", "two"]]);

  await page.evaluate(() => window.bugs.queue("first", "three"));
  await review(page).focus();
  await page.keyboard.press("Enter");
  await expect(create(page)).toBeEnabled();
  expect(await confirms(page)).toEqual([]);
  await create(page).focus();
  await page.keyboard.press("Enter");
  await expect.poll(() => confirms(page)).toEqual([["first", "three"]]);
});

test("escaped preview scrolls at narrow width without fetching remote images, and double submit posts once", async ({ page }) => {
  const remote = [];
  page.on("request", (request) => { if (request.url().includes("report.invalid")) remote.push(request.url()); });
  await page.evaluate(() => window.bugs.queue());
  await review(page).click();
  await page.setViewportSize({ width: 440, height: 660 });
  const dialog = page.getByRole("dialog");
  await expect(dialog).toContainText("kieranajp/qrouton");
  await expect(dialog).toContainText("A complete bug title one");
  await expect(dialog.locator("pre")).toContainText('<img src="https://report.invalid/track">');
  await expect(dialog.locator("img")).toHaveCount(0);
  expect(await dialog.locator(".payload").evaluate((el) => el.scrollHeight > el.clientHeight)).toBe(true);
  await dialog.locator(".payload").evaluate((el) => { el.scrollTop = el.scrollHeight; });
  await expect(dialog.locator("pre")).toContainText("final evidence");
  const bounds = await dialog.boundingBox();
  expect(bounds.x).toBeGreaterThanOrEqual(16);
  expect(bounds.y).toBeGreaterThanOrEqual(16);
  expect(bounds.x + bounds.width).toBeLessThanOrEqual(424);
  expect(bounds.y + bounds.height).toBeLessThanOrEqual(644);
  expect(remote).toEqual([]);

  await create(page).evaluate((el) => { el.click(); el.click(); });
  await expect.poll(() => confirms(page)).toEqual([["first", "one"]]);
  await expect(page.getByRole("status")).toContainText("Creating");
  await page.keyboard.press("Escape");
  expect(await cancels(page)).toEqual([]);
  await page.evaluate(() => window.bugs.finish("created"));
  await review(page).click();
  const link = page.getByRole("link", { name: "https://github.com/kieranajp/qrouton/issues/42" });
  await expect(link).toBeVisible();
  await link.click();
  expect(await page.evaluate(() => window.openedURL)).toBe("https://github.com/kieranajp/qrouton/issues/42");
});

test("session switching discards late load and cancel replies from another session", async ({ page }) => {
  await page.evaluate(() => { window.bugs.queue(); window.bugs.delay(true); });
  await review(page).click();
  await expect.poll(() => page.evaluate(() => window.bugs.calls("BugReports.Load").length)).toBe(1);
  await page.evaluate(() => { window.bugs.select("second"); window.bugs.queue("second", "two"); window.bugs.delay(false); });
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await review(page).click();
  await expect(page.getByRole("dialog")).toContainText("A complete bug title two");
  await page.evaluate(() => window.bugs.release());
  await expect(page.getByRole("dialog")).not.toContainText("A complete bug title one");

  await page.evaluate(() => window.bugs.delayCancel());
  await page.getByRole("button", { name: "Cancel", exact: true }).click();
  await page.evaluate(() => { window.bugs.select("first"); window.bugs.queue("first", "three"); });
  await review(page).click();
  await expect(page.getByRole("dialog")).toContainText("A complete bug title three");
  await page.evaluate(() => window.bugs.releaseCancel());
  await expect(create(page)).toBeEnabled();
  await create(page).click();
  expect(await confirms(page)).toEqual([["first", "three"]]);
  expect(await cancels(page)).toContainEqual(["second", "two"]);
});

test("terminal outcomes disable resubmission and late confirm cannot replace created", async ({ page }) => {
  for (const [id, state, expected] of [
    ["a", "expired", "No issue was sent"],
    ["b", "failed", "No GitHub token"],
    ["c", "unknown", "inspect GitHub before retrying"],
  ]) {
    await page.evaluate((id) => window.bugs.queue("first", id), id);
    await review(page).click();
    await expect(create(page)).toBeEnabled();
    await page.evaluate((state) => window.bugs.finish(state), state);
    await expect(create(page)).toHaveCount(0);
    await expect(page.getByRole("status")).toContainText(expected);
    await page.keyboard.press("Escape");
  }
  expect(await confirms(page)).toEqual([]);

  await page.evaluate(() => { window.bugs.queue("first", "d"); window.bugs.delayConfirm(); });
  await review(page).click();
  await create(page).click();
  await expect(page.getByRole("status")).toContainText("Creating");
  await page.evaluate(() => window.bugs.finish("created"));
  await expect(page.getByRole("status")).toContainText("Created GitHub issue #42");
  await page.evaluate(() => window.bugs.releaseConfirm());
  await expect(page.getByRole("status")).toContainText("Created GitHub issue #42");
  expect(await confirms(page)).toEqual([["first", "d"]]);
});

test("a lost confirmation reply reports uncertainty and disables another submission", async ({ page }) => {
  await page.evaluate(() => { window.bugs.queue(); window.bugs.failConfirm(); });
  await review(page).click();
  await create(page).click();
  await expect(page.getByRole("status")).toContainText("inspect GitHub before retrying");
  await expect(create(page)).toHaveCount(0);
  expect(await confirms(page)).toEqual([["first", "one"]]);
});
