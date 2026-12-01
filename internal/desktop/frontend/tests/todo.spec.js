import { expect, test } from "@playwright/test";

const open = async (page) => {
  await page.goto("/tests/todo.html");
  await page.waitForSelector("[data-overview]", { state: "attached" });
};

const item = (page, text) => page.locator(`[data-item="${text}"]`);
const sendButton = (page) => page.locator("[data-send]");
const why = (page) => page.locator(".send .why");
const saves = (page) => page.evaluate(() => window.saves());

test("the tally counts open and done items, leaving out the ones not needed", async ({ page }) => {
  await open(page);
  await expect(page.locator("[data-tally]")).toHaveText("1 of 3 done");
  await expect(page.locator('[data-section="Before merge"] [data-section-tally]')).toHaveText("1 of 2 done");
  await expect(item(page, "Roll back the cache")).toHaveAttribute("data-state", "skipped");
  await expect(item(page, "Apply the migration").locator("[data-next]")).toHaveCount(1);
});

test("an item shows its fields and prose", async ({ page }) => {
  await open(page);
  const apply = item(page, "Apply the migration");
  await expect(apply.locator("[data-where]")).toHaveText("Where enclave · production");
  await expect(apply.locator("[data-run] code")).toHaveText("make migrate ENV=production");
  await expect(apply.locator("[data-check] code")).toHaveText("select count(*) from tenants");
  await expect(apply).toContainText("This can run alongside the items above.");
  await expect(item(page, "Announce in the channel").locator("[data-check]")).toHaveText("the post has a link");
  await expect(item(page, "Announce in the channel").locator("[data-check] code")).toHaveCount(0);
});

test("a tick saves the item's line with its box checked", async ({ page }) => {
  await open(page);
  await item(page, "Apply the migration").getByRole("checkbox").click();
  await expect.poll(async () => (await saves(page)).length).toBe(1);
  const [[id, , text]] = await saves(page);
  expect(id).toBe("w1");
  const todo = await page.evaluate(() => window.TODO);
  expect(text).toBe(todo.replace("- [ ] Apply the migration", "- [x] Apply the migration"));
  await expect(item(page, "Apply the migration").locator("[data-save]")).toHaveText("Saved");
  await expect(page.locator("[data-tally]")).toHaveText("2 of 3 done");
});

test("a note saves after a spaced dash when the field loses focus", async ({ page }) => {
  await open(page);
  const field = item(page, "Announce in the channel").locator("input.note");
  await field.fill("posted at noon");
  expect((await saves(page)).length).toBe(0);
  await page.locator("[data-tally]").click();
  await expect.poll(async () => (await saves(page)).length).toBe(1);
  expect((await saves(page))[0][2]).toContain("- [ ] Announce in the channel — posted at noon\n");
});

test("not needed skips an item, and reopening puts it back in the count", async ({ page }) => {
  await open(page);
  await item(page, "Apply the migration").locator("[data-skip]").click();
  await expect.poll(async () => (await saves(page)).length).toBe(1);
  expect((await saves(page))[0][2]).toContain("- [-] Apply the migration\n");
  await expect(page.locator("[data-tally]")).toHaveText("1 of 2 done");
  await item(page, "Roll back the cache").locator("[data-reopen]").click();
  await expect.poll(async () => (await saves(page)).length).toBe(2);
  expect((await saves(page))[1][2]).toContain("- [ ] Roll back the cache — not needed after all\n");
  await expect(page.locator("[data-tally]")).toHaveText("1 of 3 done");
});

test("a refused save reloads the list and keeps the tick to save again", async ({ page }) => {
  await open(page);
  // The agent adds an item above, so the ticked item no longer sits on the line it was read from.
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
  const text = (await saves(page))[1][2];
  expect(text).toBe(moved.replace("- [ ] Apply the migration\n", "- [x] Apply the migration\n"));
  await expect(item(page, "Tag the release").getByRole("checkbox")).not.toBeChecked();
  await expect(apply.locator("[data-save]")).toHaveText("Saved");
  await expect(sendButton(page)).toBeEnabled();
});

test("a tick whose item text changed meanwhile is detached for the user to redo", async ({ page }) => {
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
});

test("copy writes the item's run command without its backticks", async ({ page }) => {
  await open(page);
  await item(page, "Apply the migration").locator("[data-run]").getByRole("button", { name: "Copy run command" }).click();
  expect(await page.evaluate(() => window.clipboardText)).toBe("make migrate ENV=production");
  await expect(item(page, "Apply the migration").locator("[data-run]").getByRole("button")).toHaveText("Copied");
});

test("tell the agent waits for the save, then makes one bridge call", async ({ page }) => {
  await open(page);
  await page.evaluate(() => window.holdSaves());
  await item(page, "Apply the migration").getByRole("checkbox").click();
  await expect(why(page)).toHaveText("Wait for the save to finish.");
  await expect(sendButton(page)).toBeDisabled();
  await page.evaluate(() => window.releaseSaves());
  await expect(sendButton(page)).toBeEnabled();

  await sendButton(page).click();
  await expect(why(page)).toHaveText("Typed into the conversation.");
  expect(await page.evaluate(() => window.sends())).toEqual([["w1"]]);
});

test("items fit the pane without scrolling sideways", async ({ page }) => {
  await page.setViewportSize({ width: 380, height: 800 });
  await open(page);
  const overflow = await page.locator(".sheet").evaluate((el) => el.scrollWidth - el.clientWidth);
  expect(overflow).toBeLessThanOrEqual(0);
});

// Catches a PR shown twice, a state word beside the icon, or an icon on a PR the dashboard does not track.
test("each pull request is one chip linking to GitHub, with a state icon only when tracked", async ({ page }) => {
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
  // The pane's link handler and the chip's own once both opened it.
  expect(await page.evaluate(() => window.openedURLs)).toHaveLength(1);

  const announce = item(page, "Announce in the channel");
  const untracked = announce.locator("[data-pull]");
  await expect(untracked).toHaveCount(1);
  await expect(untracked).toHaveText("acme/web#7");
  await expect(untracked.getByRole("img")).toHaveCount(0);
  await expect(announce.locator("[data-where]")).toHaveCount(0);
  await untracked.click();
  await expect.poll(() => page.evaluate(() => window.openedURL)).toBe("https://github.com/acme/web/pull/7");
  await expect(item(page, "Apply the migration").locator("[data-where]")).toHaveText("Where enclave · production");
  expect(await saves(page)).toHaveLength(0);
});

// Catches a second open at the same item leaving the pane where the user scrolled, since only a reload re-scrolled it.
test("each open at a line scrolls the pane back to that item, even at the same line", async ({ page }) => {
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

// Catches Markdown shown as raw source in an item: pipe rows, backticks, or a link that navigates the pane.
test("an item's text, fields and prose render as Markdown, and a link opens outside without ticking", async ({ page }) => {
  await open(page);
  await page.evaluate((text) => window.pushContent(text), SECRETS);
  const secrets = item(page, "Set the `AUTH_*` deploy secrets from the [runbook](https://example.com/runbook)");
  await expect(secrets.locator(".row .inline-markdown code")).toHaveText("AUTH_*");
  await expect(secrets.locator(".row .inline-markdown")).toHaveText("Set the AUTH_* deploy secrets from the runbook");

  const check = secrets.locator("[data-check]");
  await expect(check.locator("code")).toHaveText("kubectl get pods");
  await expect(check.locator("[data-copy-code]")).toHaveCount(0);

  const table = secrets.locator("[data-prose] table");
  await expect(table.locator("th")).toHaveText(["Variable", "staging"]);
  await expect(table.locator("td code")).toHaveText(["AUTH_ISSUER", "staging.example.com"]);
  await expect(secrets).not.toContainText("|---|");

  const at = page.url();
  await secrets.getByRole("link", { name: "runbook" }).click();
  await expect.poll(() => page.evaluate(() => window.openedURLs)).toEqual(["https://example.com/runbook"]);
  expect(page.url()).toBe(at);
  await expect(secrets.getByRole("checkbox")).not.toBeChecked();
  expect(await saves(page)).toHaveLength(0);
});

// Catches an open at a line leaving Document view where it was, since only a reload re-scrolled it.
test("an open at a line scrolls Document view to that item too", async ({ page }) => {
  await page.setViewportSize({ width: 900, height: 360 });
  await open(page);
  const line = Number(await item(page, "Announce in the channel").getAttribute("data-line"));
  await page.getByRole("button", { name: "Document", exact: true }).click();
  const announce = page.locator(".reading").getByText("Announce in the channel");
  await expect(announce).not.toBeInViewport();

  await page.evaluate((at) => window.focusLine(at, 1), line);
  await expect(announce).toBeInViewport();
});

// Catches a first read taken before the open landing after it and restoring the unaimed line.
test("an open at a line keeps its item marked when the first read lands after it", async ({ page }) => {
  await page.goto("/tests/todo.html?hold");
  await expect.poll(() => page.evaluate(() => window.calls.filter((call) => call.name.endsWith(".Content")).length)).toBe(1);
  const line = (await page.evaluate(() => window.TODO)).split("\n").indexOf("- [ ] Announce in the channel") + 1;

  await page.evaluate((at) => window.focusLine(at, 1), line);
  const announce = item(page, "Announce in the channel");
  await expect(announce).toHaveClass(/marked/);
  await page.evaluate(() => window.releaseContent());
  await expect(page.locator('[data-document-source$="T1-held.md"]')).toHaveCount(1);
  await expect(announce).toHaveClass(/marked/);
});

const TWINS = ["# Rollout", "", "## Ship", "", "- [ ] Merge the PR", "  - Where: backend", "- [ ] Merge the PR", "  - Where: frontend", ""].join("\n");
const twin = (page, where) => item(page, "Merge the PR").filter({ has: page.locator("[data-where]", { hasText: where }) });

// Catches a pending tick following the occurrence number onto a same-label item for another repo.
test("a tick stays on its item when the agent swaps two items with the same label", async ({ page }) => {
  await open(page);
  await page.evaluate((text) => window.pushContent(text), TWINS);
  const swapped = TWINS.replace("Where: backend", "Where: @@").replace("Where: frontend", "Where: backend").replace("Where: @@", "Where: frontend");
  await page.evaluate((text) => window.staleOnce(text), swapped);

  await twin(page, "backend").getByRole("checkbox").click();
  await expect(twin(page, "backend").locator(".message")).toContainText("changed on disk");
  await expect(twin(page, "backend").getByRole("checkbox")).toBeChecked();
  await expect(twin(page, "frontend").getByRole("checkbox")).not.toBeChecked();

  await twin(page, "backend").locator("[data-retry]").click();
  await expect.poll(async () => (await saves(page)).length).toBe(2);
  expect((await saves(page))[1][2]).toBe(swapped.replace("- [ ] Merge the PR\n  - Where: backend", "- [x] Merge the PR\n  - Where: backend"));
});

const prosed = (label, first, second) => ["# Rollout", "", "## Ship", "", `- [ ] ${label}`, `  ${first}`, `- [ ] ${label}`, `  ${second}`, ""].join("\n");

for (const [label, chosen, other] of [
  ["Apply the deploy credential", "For the API service.", "For the web service."],
  ["Rotate the key", "Staging only.", "Production only."],
]) {
  // Catches a pending tick following its place onto a same-label item told apart only by its prose.
  test(`a tick stays on "${chosen}" when the agent swaps it with a same-label item`, async ({ page }) => {
    await open(page);
    const original = prosed(label, chosen, other);
    const swapped = prosed(label, other, chosen);
    await page.evaluate((text) => window.pushContent(text), original);
    await page.evaluate((text) => window.staleOnce(text), swapped);
    const pick = (prose) => item(page, label).filter({ hasText: prose });

    await pick(chosen).getByRole("checkbox").click();
    await expect(pick(chosen).locator(".message")).toContainText("changed on disk");
    await expect(pick(chosen).getByRole("checkbox")).toBeChecked();
    await expect(pick(other).getByRole("checkbox")).not.toBeChecked();

    await pick(chosen).locator("[data-retry]").click();
    await expect.poll(async () => (await saves(page)).length).toBe(2);
    expect((await saves(page))[1][2]).toBe(swapped.replace(`- [ ] ${label}\n  ${chosen}`, `- [x] ${label}\n  ${chosen}`));
  });
}

// Catches a tick on one of two identical items detaching, or moving to the other, when the agent only adds an item above.
test("a tick on the second of two identical items stays there while their count holds", async ({ page }) => {
  await open(page);
  const same = ["# Rollout", "", "## Ship", "", "- [ ] Restart the worker", "- [ ] Restart the worker", ""].join("\n");
  const moved = same.replace("## Ship\n\n", "## Ship\n\n- [ ] Drain the queue\n");
  await page.evaluate((text) => window.pushContent(text), same);
  await page.evaluate((text) => window.staleOnce(text), moved);

  await item(page, "Restart the worker").nth(1).getByRole("checkbox").click();
  await expect(item(page, "Restart the worker").nth(1).locator(".message")).toContainText("changed on disk");
  await item(page, "Restart the worker").nth(1).locator("[data-retry]").click();
  await expect.poll(async () => (await saves(page)).length).toBe(2);
  expect((await saves(page))[1][2]).toBe(moved.replace("- [ ] Restart the worker\n- [ ] Restart the worker\n", "- [ ] Restart the worker\n- [x] Restart the worker\n"));
});

// Catches a tick on one of two identical items guessing a place once the agent adds a third.
test("a tick on one of identical items is detached when their count changes", async ({ page }) => {
  await open(page);
  const same = ["# Rollout", "", "## Ship", "", "- [ ] Restart the worker", "- [ ] Restart the worker", ""].join("\n");
  await page.evaluate((text) => window.pushContent(text), same);
  await page.evaluate((text) => window.staleOnce(text), same.replace("- [ ] Restart the worker\n", "- [ ] Restart the worker\n- [ ] Restart the worker\n"));

  await item(page, "Restart the worker").nth(1).getByRole("checkbox").click();
  await expect(page.locator('[data-orphan="Restart the worker"]')).toHaveText(/- \[x\] Restart the worker/);
  await expect(item(page, "Restart the worker").getByRole("checkbox", { checked: true })).toHaveCount(0);
});

// Catches a pending tick landing on whichever same-label item now holds its place once its own fields changed.
test("a tick is detached when its item's fields changed and no item matches it", async ({ page }) => {
  await open(page);
  await page.evaluate((text) => window.pushContent(text), TWINS);
  await page.evaluate((text) => window.staleOnce(text), TWINS.replace("Where: backend", "Where: api"));

  await twin(page, "backend").getByRole("checkbox").click();
  await expect(page.locator('[data-orphan="Merge the PR"]')).toHaveText(/- \[x\] Merge the PR/);
  await expect(why(page)).toHaveText("Copy or discard the detached changes first.");
  await expect(twin(page, "api").getByRole("checkbox")).not.toBeChecked();
  await expect(twin(page, "frontend").getByRole("checkbox")).not.toBeChecked();
});

// Catches a retried note writing back the state the item had when typing began, reopening what the agent closed.
test("saving a note again keeps the tick the agent made meanwhile", async ({ page }) => {
  await open(page);
  const ticked = await page.evaluate(() => window.TODO.replace("- [ ] Announce in the channel", "- [x] Announce in the channel"));
  await page.evaluate((text) => window.staleOnce(text), ticked);

  const announce = item(page, "Announce in the channel");
  await announce.locator("input.note").fill("posted at noon");
  await page.locator("[data-tally]").click();
  await expect(announce.locator(".message")).toContainText("changed on disk");
  await expect(announce.getByRole("checkbox")).toBeChecked();

  await announce.locator("[data-retry]").click();
  await expect.poll(async () => (await saves(page)).length).toBe(2);
  expect((await saves(page))[1][2]).toBe(ticked.replace("- [x] Announce in the channel", "- [x] Announce in the channel — posted at noon"));
});

// Catches the copy and discard controls vanishing with the item list when the agent removes the last item.
test("a tick detached by the last item going away can still be copied or discarded", async ({ page }) => {
  await open(page);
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
