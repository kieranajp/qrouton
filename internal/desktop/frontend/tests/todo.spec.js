import { expect, test } from "@playwright/test";

const open = async (page) => {
  await page.goto("/tests/todo.html");
  await page.waitForSelector("[data-overview]", { state: "attached" });
};

const item = (page, text) => page.locator(`[data-item="${text}"]`);
const sendButton = (page) => page.locator("[data-send]");
const why = (page) => page.locator(".send .why");
const saves = (page) => page.evaluate(() => window.saves());

test("tally, item fields, copy command, and narrow layout without overflow", async ({ page }) => {
  await page.setViewportSize({ width: 380, height: 800 });
  await open(page);
  await expect(page.locator("[data-tally]")).toHaveText("1 of 3 done");
  await expect(page.locator('[data-section="Before merge"] [data-section-tally]')).toHaveText("1 of 2 done");
  await expect(item(page, "Roll back the cache")).toHaveAttribute("data-state", "skipped");
  const apply = item(page, "Apply the migration");
  await expect(apply.locator("[data-next]")).toHaveCount(1);
  await expect(apply.locator("[data-where]")).toHaveText("Where enclave · production");
  await expect(apply.locator("[data-run] code")).toHaveText("make migrate ENV=production");
  await expect(apply.locator("[data-check] code")).toHaveText("select count(*) from tenants");
  await expect(apply).toContainText("This can run alongside the items above.");
  await expect(item(page, "Announce in the channel").locator("[data-check]")).toHaveText("the post has a link");
  await expect(item(page, "Announce in the channel").locator("[data-check] code")).toHaveCount(0);

  await apply.locator("[data-run]").getByRole("button", { name: "Copy run command" }).click();
  expect(await page.evaluate(() => window.clipboardText)).toBe("make migrate ENV=production");
  await expect(apply.locator("[data-run]").getByRole("button")).toHaveText("Copied");

  const overflow = await page.locator(".sheet").evaluate((el) => el.scrollWidth - el.clientWidth);
  expect(overflow).toBeLessThanOrEqual(0);
});

test("ticking, notes on blur, skip/reopen, and Tell the agent waiting on saves", async ({ page }) => {
  await open(page);
  await page.evaluate(() => window.holdSaves());
  await item(page, "Apply the migration").getByRole("checkbox").click();
  await expect(why(page)).toHaveText("Wait for the save to finish.");
  await expect(sendButton(page)).toBeDisabled();
  await page.evaluate(() => window.releaseSaves());

  await expect.poll(async () => (await saves(page)).length).toBe(1);
  const [[id, , text]] = await saves(page);
  expect(id).toBe("w1");
  const todo = await page.evaluate(() => window.TODO);
  expect(text).toBe(todo.replace("- [ ] Apply the migration", "- [x] Apply the migration"));
  await expect(item(page, "Apply the migration").locator("[data-save]")).toHaveText("Saved");
  await expect(page.locator("[data-tally]")).toHaveText("2 of 3 done");
  await expect(sendButton(page)).toBeEnabled();

  const field = item(page, "Announce in the channel").locator("input.note");
  await field.fill("posted at noon");
  expect((await saves(page)).length).toBe(1);
  await page.locator("[data-tally]").click();
  await expect.poll(async () => (await saves(page)).length).toBe(2);
  expect((await saves(page))[1][2]).toContain("- [ ] Announce in the channel — posted at noon\n");

  await item(page, "Apply the migration").locator("[data-skip]").click();
  await expect.poll(async () => (await saves(page)).length).toBe(3);
  expect((await saves(page))[2][2]).toContain("- [-] Apply the migration\n");
  await expect(page.locator("[data-tally]")).toHaveText("1 of 2 done");

  await item(page, "Roll back the cache").locator("[data-reopen]").click();
  await expect.poll(async () => (await saves(page)).length).toBe(4);
  expect((await saves(page))[3][2]).toContain("- [ ] Roll back the cache — not needed after all\n");
  await expect(page.locator("[data-tally]")).toHaveText("1 of 3 done");

  await sendButton(page).click();
  await expect(why(page)).toHaveText("Typed into the conversation.");
  expect(await page.evaluate(() => window.sends())).toEqual([["w1"]]);
});

const SECRETS = [
  "# Rollout",
  "",
  "- [ ] Set the `AUTH_*` deploy secrets from the [runbook](https://example.com/runbook)",
  "  - Check: the pod starts and `kubectl get pods` shows it running",
  "",
  "  | Variable | staging |",
  "  |---|---|",
  "  | `AUTH_ISSUER` | `staging.example.com` |",
  "",
].join("\n");

test("PR chips link once with tracked state icons, and Markdown fields/links render without ticking", async ({ page }) => {
  await open(page);
  const merge = item(page, "Merge acme/api#12");
  const tracked = merge.locator("[data-pull]");
  await expect(tracked).toHaveCount(1);
  await expect(tracked).toHaveText("acme/api#12");
  await expect(tracked).toHaveAttribute("href", "https://github.com/acme/api/pull/12");
  await expect(tracked.getByRole("img", { name: "Merged" })).toHaveCount(1);
  await expect(merge.locator("[data-where]")).toHaveCount(0);
  await tracked.click();
  await expect.poll(() => page.evaluate(() => window.openedURL)).toBe("https://github.com/acme/api/pull/12");
  expect(await page.evaluate(() => window.openedURLs)).toHaveLength(1);

  const announce = item(page, "Announce in the channel");
  const untracked = announce.locator("[data-pull]");
  await expect(untracked).toHaveCount(1);
  await expect(untracked).toHaveText("acme/web#7");
  await expect(untracked.getByRole("img")).toHaveCount(0);
  await untracked.click();
  await expect.poll(() => page.evaluate(() => window.openedURL)).toBe("https://github.com/acme/web/pull/7");

  await page.evaluate((text) => window.pushContent(text), SECRETS);
  const secrets = item(page, "Set the `AUTH_*` deploy secrets from the [runbook](https://example.com/runbook)");
  await expect(secrets.locator(".row .inline-markdown code")).toHaveText("AUTH_*");
  await expect(secrets.locator(".row .inline-markdown")).toHaveText("Set the AUTH_* deploy secrets from the runbook");
  await expect(secrets.locator("[data-check] code")).toHaveText("kubectl get pods");
  await expect(secrets.locator("[data-check] [data-copy-code]")).toHaveCount(0);
  await expect(secrets.locator("[data-prose] table th")).toHaveText(["Variable", "staging"]);
  await expect(secrets.locator("[data-prose] table td code")).toHaveText(["AUTH_ISSUER", "staging.example.com"]);
  await expect(secrets).not.toContainText("|---|");

  const at = page.url();
  await secrets.getByRole("link", { name: "runbook" }).click();
  await expect.poll(() => page.evaluate(() => window.openedURLs.at(-1))).toBe("https://example.com/runbook");
  expect(page.url()).toBe(at);
  await expect(secrets.getByRole("checkbox")).not.toBeChecked();
  expect(await saves(page)).toHaveLength(0);
});

test("opening at a line scrolls both Todo and Document views, and survives late initial read", async ({ page }) => {
  await page.setViewportSize({ width: 900, height: 360 });
  await open(page);
  const announce = item(page, "Announce in the channel");
  const line = Number(await announce.getAttribute("data-line"));
  await expect(announce).not.toBeInViewport();

  await page.evaluate((at) => window.focusLine(at, 1), line);
  await expect(announce).toHaveClass(/marked/);
  await expect(announce).toBeInViewport();

  await page.evaluate(() => document.querySelectorAll("*").forEach((el) => (el.scrollTop = 0)));
  await expect(announce).not.toBeInViewport();
  await page.evaluate((at) => window.focusLine(at, 2), line);
  await expect(announce).toBeInViewport();

  await open(page);
  await page.getByRole("button", { name: "Document", exact: true }).click();
  const docAnnounce = page.locator(".reading").getByText("Announce in the channel");
  await expect(docAnnounce).not.toBeInViewport();
  await page.evaluate((at) => window.focusLine(at, 1), line);
  await expect(docAnnounce).toBeInViewport();

  await page.goto("/tests/todo.html?hold");
  await expect.poll(() => page.evaluate(() => window.calls.filter((call) => call.name.endsWith(".Content")).length)).toBe(1);
  const heldLine = (await page.evaluate(() => window.TODO)).split("\n").indexOf("- [ ] Announce in the channel") + 1;
  await page.evaluate((at) => window.focusLine(at, 1), heldLine);
  await expect(item(page, "Announce in the channel")).toHaveClass(/marked/);
  await page.evaluate(() => window.releaseContent());
  await expect(page.locator('[data-document-source$="T1-held.md"]')).toHaveCount(1);
  await expect(item(page, "Announce in the channel")).toHaveClass(/marked/);
});

const TWINS = ["# Rollout", "", "## Ship", "", "- [ ] Merge the PR", "  - Where: backend", "- [ ] Merge the PR", "  - Where: frontend", ""].join("\n");
const twin = (page, where) => item(page, "Merge the PR").filter({ has: page.locator("[data-where]", { hasText: where }) });

test("refused saves reload and keep ticks/notes across moved, swapped, identical, and agent-ticked items", async ({ page }) => {
  await open(page);
  const moved = await page.evaluate(() => window.TODO.replace("- [ ] Apply the migration\n", "- [ ] Tag the release\n- [ ] Apply the migration\n"));
  await page.evaluate((text) => window.staleOnce(text), moved);
  const apply = item(page, "Apply the migration");
  await apply.getByRole("checkbox").click();
  await expect(apply.locator(".message")).toContainText("changed on disk");
  await expect(apply.getByRole("checkbox")).toBeChecked();
  await expect(sendButton(page)).toBeDisabled();
  await expect(why(page)).toHaveText("A change did not save. Save it again first.");
  await apply.locator("[data-retry]").click();
  await expect.poll(async () => (await saves(page)).length).toBe(2);
  expect((await saves(page))[1][2]).toBe(moved.replace("- [ ] Apply the migration\n", "- [x] Apply the migration\n"));
  await expect(item(page, "Tag the release").getByRole("checkbox")).not.toBeChecked();
  await expect(sendButton(page)).toBeEnabled();

  const ticked = moved.replace("- [ ] Announce in the channel", "- [x] Announce in the channel");
  await page.evaluate((text) => window.staleOnce(text), ticked);
  const announce = item(page, "Announce in the channel");
  await announce.locator("input.note").fill("posted at noon");
  await page.locator("[data-tally]").click();
  await expect(announce.locator(".message")).toContainText("changed on disk");
  await expect(announce.getByRole("checkbox")).toBeChecked();
  await announce.locator("[data-retry]").click();
  await expect.poll(async () => (await saves(page)).length).toBe(4);
  expect((await saves(page))[3][2]).toBe(ticked.replace("- [x] Announce in the channel", "- [x] Announce in the channel — posted at noon"));

  await page.evaluate((text) => window.pushContent(text), TWINS);
  const swapped = TWINS.replace("Where: backend", "Where: @@").replace("Where: frontend", "Where: backend").replace("Where: @@", "Where: frontend");
  await page.evaluate((text) => window.staleOnce(text), swapped);
  await twin(page, "backend").getByRole("checkbox").click();
  await expect(twin(page, "backend").locator(".message")).toContainText("changed on disk");
  await expect(twin(page, "frontend").getByRole("checkbox")).not.toBeChecked();
  await twin(page, "backend").locator("[data-retry]").click();
  await expect.poll(async () => (await saves(page)).length).toBe(6);
  expect((await saves(page))[5][2]).toBe(swapped.replace("- [ ] Merge the PR\n  - Where: backend", "- [x] Merge the PR\n  - Where: backend"));

  const prosed = (a, b) => ["# Rollout", "", "## Ship", "", "- [ ] Apply the deploy credential", `  ${a}`, "- [ ] Apply the deploy credential", `  ${b}`, ""].join("\n");
  const origProse = prosed("For the API service.", "For the web service.");
  const swapProse = prosed("For the web service.", "For the API service.");
  await page.evaluate((text) => window.pushContent(text), origProse);
  await page.evaluate((text) => window.staleOnce(text), swapProse);
  const api = item(page, "Apply the deploy credential").filter({ hasText: "For the API service." });
  await api.getByRole("checkbox").click();
  await expect(api.locator(".message")).toContainText("changed on disk");
  await api.locator("[data-retry]").click();
  await expect.poll(async () => (await saves(page)).length).toBe(8);
  expect((await saves(page))[7][2]).toBe(swapProse.replace("- [ ] Apply the deploy credential\n  For the API service.", "- [x] Apply the deploy credential\n  For the API service."));

  const same = ["# Rollout", "", "## Ship", "", "- [ ] Restart the worker", "- [ ] Restart the worker", ""].join("\n");
  const shifted = same.replace("## Ship\n\n", "## Ship\n\n- [ ] Drain the queue\n");
  await page.evaluate((text) => window.pushContent(text), same);
  await page.evaluate((text) => window.staleOnce(text), shifted);
  await item(page, "Restart the worker").nth(1).getByRole("checkbox").click();
  await expect(item(page, "Restart the worker").nth(1).locator(".message")).toContainText("changed on disk");
  await item(page, "Restart the worker").nth(1).locator("[data-retry]").click();
  await expect.poll(async () => (await saves(page)).length).toBe(10);
  expect((await saves(page))[9][2]).toBe(shifted.replace("- [ ] Restart the worker\n- [ ] Restart the worker\n", "- [ ] Restart the worker\n- [x] Restart the worker\n"));
});

test("unmatchable stale ticks detach for Copy/Discard when renamed, re-counted, re-fielded, or removed", async ({ page }) => {
  await open(page);
  const renamed = await page.evaluate(() => window.TODO.replace("Apply the migration", "Apply both migrations"));
  await page.evaluate((text) => window.staleOnce(text), renamed);
  await item(page, "Apply the migration").getByRole("checkbox").click();
  await expect(page.locator('[data-orphan="Apply the migration"]')).toHaveText(/- \[x\] Apply the migration/);
  await expect(item(page, "Apply both migrations").getByRole("checkbox")).not.toBeChecked();
  await expect(sendButton(page)).toBeDisabled();
  await page.locator('[data-orphan="Apply the migration"]').getByRole("button", { name: "Copy" }).click();
  expect(await page.evaluate(() => window.clipboardText)).toBe("- [x] Apply the migration");
  await page.locator('[data-orphan="Apply the migration"]').getByRole("button", { name: "Discard" }).click();
  await expect(page.locator("[data-detached]")).toHaveCount(0);
  await expect(sendButton(page)).toBeEnabled();

  const same = ["# Rollout", "", "## Ship", "", "- [ ] Restart the worker", "- [ ] Restart the worker", ""].join("\n");
  await page.evaluate((text) => window.pushContent(text), same);
  await page.evaluate((text) => window.staleOnce(text), same.replace("- [ ] Restart the worker\n", "- [ ] Restart the worker\n- [ ] Restart the worker\n"));
  await item(page, "Restart the worker").nth(1).getByRole("checkbox").click();
  await expect(page.locator('[data-orphan="Restart the worker"]')).toHaveText(/- \[x\] Restart the worker/);
  await expect(item(page, "Restart the worker").getByRole("checkbox", { checked: true })).toHaveCount(0);
  await page.locator('[data-orphan="Restart the worker"]').getByRole("button", { name: "Discard" }).click();

  await page.evaluate((text) => window.pushContent(text), TWINS);
  await page.evaluate((text) => window.staleOnce(text), TWINS.replace("Where: backend", "Where: api"));
  await twin(page, "backend").getByRole("checkbox").click();
  await expect(page.locator('[data-orphan="Merge the PR"]')).toHaveText(/- \[x\] Merge the PR/);
  await expect(why(page)).toHaveText("Copy or discard the detached changes first.");
  await page.locator('[data-orphan="Merge the PR"]').getByRole("button", { name: "Discard" }).click();

  await page.evaluate((text) => window.pushContent(text), "# Rollout\n\n- [ ] Ship it\n");
  await page.evaluate((text) => window.staleOnce(text), "# Rollout\n\nNothing left to do.\n");
  await item(page, "Ship it").getByRole("checkbox").click();
  const orphan = page.locator('[data-orphan="Ship it"]');
  await expect(orphan).toHaveText(/- \[x\] Ship it/);
  await orphan.getByRole("button", { name: "Copy" }).click();
  expect(await page.evaluate(() => window.clipboardText)).toBe("- [x] Ship it");
  await orphan.getByRole("button", { name: "Discard" }).click();
  await expect(page.locator("[data-detached]")).toHaveCount(0);
});
