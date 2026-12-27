import { expect, test } from "@playwright/test";
import { NO_EDITING_REPO } from "./draft-check.js";
import { ASSEMBLY_PROGRESS_EVENT, PROFILES_STATUS, REFRESH_STATES, REPOS_REFRESH_EVENT, SIGN_IN_STATES } from "../src/lib/bridge/generated.js";

async function begin(page) {
  await page.goto("/tests/assembly.html");
  await page.waitForFunction(() => window.assembly?.calls().some(({ name }) => name.endsWith(".Begin")));
  await page.evaluate(() => window.assembly.resolveBegin({ ticket: "", entropy: "4f3a", generation: 7 }));
}

async function openBranches(page) {
  await begin(page);
  await page.getByRole("button", { name: "Choose repositories" }).click();
  await page.locator(".rows").getByRole("button", { name: "Editing", exact: true }).click();
  await page.locator(".rows button.base").click();
}

test("draft lifecycle gates visibility, updates orgs live, and keeps selected repos first past display cap", async ({ page }) => {
  await page.goto("/tests/assembly.html");
  await page.waitForFunction(() => window.assembly?.calls().some(({ name }) => name.endsWith(".Begin")));
  expect(await page.evaluate(() => window.assembly.visible())).toBe(false);

  await page.evaluate(() => window.assembly.resolveBegin({ ticket: "", entropy: "4f3a", generation: 7 }));
  await expect.poll(() => page.evaluate(() => window.assembly.visible())).toBe(true);
  await expect.poll(() => page.evaluate(() =>
    window.assembly.calls().some(({ name, args }) => name.endsWith(".Preview") && args[0]?.entropy === "4f3a"),
  )).toBe(true);

  await page.getByRole("button", { name: "Choose repositories" }).click();
  await expect(page.locator(".controls .segment")).toHaveText(["acme"]);
  await page.evaluate(() => window.assembly.emit("orgs:changed", ["acme", "other"]));
  await expect(page.locator(".controls .segment")).toHaveText(["acme", "other"]);
  await expect.poll(() => page.evaluate(() =>
    window.assembly.calls().filter(({ name }) => name.endsWith("Repositories.Refresh")).length,
  )).toBe(1);

  await page.evaluate(([event, state]) => window.assembly.emit(event, {
    generation: 1,
    state,
    repos: Array.from({ length: 60 }, (_, i) => ({ org: "acme", name: `repo${String(i).padStart(2, "0")}`, default_branch: "main" })),
  }), [REPOS_REFRESH_EVENT, REFRESH_STATES.COMPLETE]);

  const search = page.getByRole("textbox", { name: "Search repositories" });
  const clear = page.getByRole("button", { name: "Clear repository search" });
  const names = page.locator(".rows .name");
  await expect(names).toHaveCount(50);
  await search.fill("repo59");
  await expect(names).toHaveText(["acme/repo59"]);
  await page.locator(".rows").getByRole("button", { name: "Editing", exact: true }).click();
  await clear.click();
  await expect(search).toHaveValue("");
  await expect(search).toBeFocused();
  await expect(names.first()).toHaveText("acme/repo59");

  await search.fill("repo58");
  await page.locator(".rows").getByRole("button", { name: "Reference", exact: true }).click();
  await search.focus();
  await search.press("Tab");
  await clear.press("Enter");
  await expect(names.nth(0)).toHaveText("acme/repo58");
  await expect(names.nth(1)).toHaveText("acme/repo59");
  await expect(page.locator(".roles")).toHaveText("1 editing · 1 reference");

  await page.locator(".rows .row").first().getByRole("button", { name: "Off", exact: true }).click();
  await expect(names.first()).toHaveText("acme/repo59");

  await page.evaluate(() => window.assembly.close());
  await expect.poll(() => page.evaluate(() =>
    window.assembly.calls().some(({ name, args }) => name.endsWith(".End") && args[0] === 7),
  )).toBe(true);
});

test("base branch menu loads lazily, searches case-insensitively, handles failure, and passes chosen base to Create", async ({ page }) => {
  await openBranches(page);
  const menu = page.locator(".anchor .menu");
  const search = menu.getByRole("textbox", { name: "Search branches" });
  await expect(menu.getByRole("button")).toHaveText(["main", "Listing branches…"]);
  await search.fill("FEAT");
  await expect(menu.getByRole("button", { name: "Listing branches…" })).toBeDisabled();

  await page.evaluate(() => window.assembly.resolveBranches({
    branches: ["main", "z/Feature", "release", "a/feature", "FEATURE/last"], default: "main",
  }));
  await expect(menu.getByRole("button")).toHaveText(["z/Feature", "a/feature", "FEATURE/last"]);
  await search.fill("absent");
  await expect(menu.getByRole("button")).toHaveText(["No matching branches"]);
  await expect(menu.getByRole("button")).toBeDisabled();
  await search.fill("");
  await expect(menu.locator("button.active")).toHaveText("main");

  await page.locator(".rows button.base").click();
  await expect(menu).toHaveCount(0);
  await page.locator(".rows button.base").click();
  await expect(search).toHaveValue("");
  await menu.getByRole("button", { name: "release", exact: true }).click();
  await expect(page.locator(".rows button.base")).toHaveText("release");
  await expect(page.locator(".rows button.base")).toBeFocused();

  await page.getByRole("button", { name: "Choose an agent" }).click();
  await page.getByRole("button", { name: "Create session" }).click();
  await expect.poll(() => page.evaluate(() =>
    window.assembly.calls().some(({ name, args }) =>
      name.endsWith("Assembly.Create") &&
      args[0]?.repos?.some((r) => r.id === "acme/api" && r.role === "editing" && r.base === "release")),
  )).toBe(true);

  await openBranches(page);
  await page.evaluate(() => window.assembly.resolveBranches({ branches: ["main"], default: "main", error: "listing failed" }));
  await expect(menu.getByRole("button")).toHaveText(["main", "Couldn't list branches"]);
  await expect(menu.getByRole("button", { name: "Couldn't list branches" })).toBeDisabled();
  await menu.getByRole("button", { name: "main", exact: true }).click();
  await expect(page.locator(".anchor")).toHaveCount(0);
});

test("long branch list caps popup height, keeps search visible while scrolling, and handles keyboard Escape/Tab", async ({ page }) => {
  await page.setViewportSize({ width: 1100, height: 650 });
  await openBranches(page);
  const menu = page.locator(".anchor .menu");
  const search = menu.getByRole("textbox", { name: "Search branches" });
  const base = page.locator(".rows button.base");
  const before = await menu.boundingBox();
  await page.evaluate(() => window.assembly.resolveBranches({
    branches: ["main", ...Array.from({ length: 60 }, (_, i) => `topic/${i}`)], default: "main",
  }));
  await expect(menu.getByRole("button")).toHaveCount(61);
  const after = await menu.boundingBox();
  expect(after.y).toBe(before.y);
  expect(after.height).toBeLessThanOrEqual(300);
  expect(await menu.evaluate((n) => n.scrollHeight > n.clientHeight)).toBe(true);
  await menu.getByRole("button", { name: "topic/59", exact: true }).scrollIntoViewIfNeeded();
  const inputBox = await search.boundingBox();
  expect(inputBox.y).toBeGreaterThanOrEqual(after.y);
  expect(inputBox.y + inputBox.height).toBeLessThan(after.y + after.height);

  await expect(search).toBeFocused();
  await search.press("Enter");
  await expect(search).toBeFocused();
  await search.press("Tab");
  await expect(menu.getByRole("button", { name: "main", exact: true })).toBeFocused();
  await page.keyboard.press("Shift+Tab");
  await expect(search).toBeFocused();
  await search.press("Escape");
  await expect(menu).toHaveCount(0);
  await expect(base).toBeFocused();
  expect(await page.evaluate(() => window.assembly.closeRequests())).toBe(0);

  await base.press("Enter");
  await search.fill("topic/59");
  await search.press("Tab");
  await page.keyboard.press("Enter");
  await expect(base).toHaveText("topic/59");
  await expect(base).toBeFocused();

  await base.press("Space");
  await search.fill("topic/0");
  await search.press("Tab");
  await page.keyboard.press("Tab");
  await expect(page.locator(".rows").getByRole("button", { name: "Off", exact: true })).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(menu).toHaveCount(0);
  await expect(base).toBeFocused();
  expect(await page.evaluate(() => window.assembly.closeRequests())).toBe(0);
});

const PROFILED = [
  { id: "claude", label: "Claude Code", profile: "", profileLabel: "", installed: true },
  { id: "claude", label: "Claude Code", profile: "lifesum", profileLabel: "Lifesum", installed: true },
  { id: "codex", label: "Codex", profile: "", profileLabel: "", installed: true },
];
const STATUSES = [
  { runner: "claude", profile: "", state: SIGN_IN_STATES.SIGNED_IN, email: "k@example.com" },
  { runner: "claude", profile: "lifesum", state: SIGN_IN_STATES.SIGNED_OUT },
  { runner: "codex", profile: "", state: SIGN_IN_STATES.SIGNED_IN },
];

const agentStep = async (page, init, arg) => {
  if (init) await page.addInitScript(init, arg);
  await begin(page);
  await page.getByRole("button", { name: "Choose repositories" }).click();
  await page.locator(".rows").getByRole("button", { name: "Editing", exact: true }).click();
  await page.getByRole("button", { name: "Choose an agent" }).click();
  return page.locator(".group").first().locator(".card");
};
const created = (page) =>
  page.evaluate(() => window.assembly.calls().find(({ name }) => name.endsWith("Assembly.Create"))?.args[0]);

// Catches the wizard advancing past the repository step, or not saying why it stopped.
test("a draft with no editing repository stops at the repository step and says why", async ({ page }) => {
  await begin(page);
  await page.getByRole("button", { name: "Choose repositories" }).click();
  const heading = page.getByText("Which repositories?");
  const status = page.locator(".footer .status");
  const next = page.getByRole("button", { name: "Choose an agent" });
  await expect(heading).toBeVisible();
  await expect(status).not.toHaveText(NO_EDITING_REPO);

  await next.click();
  await expect(status).toHaveText(NO_EDITING_REPO);
  await expect(heading).toBeVisible();

  await page.locator(".rows").getByRole("button", { name: "Editing", exact: true }).click();
  await next.click();
  await expect(page.getByText("Who runs it, and how?")).toBeVisible();
});

test("unprofiled agent step skips status probe and creates progress filtered by session slug", async ({ page }) => {
  await page.addInitScript(() => (window.previewBranch = "feat/api-cleanup-4f3a"));
  const tiles = await agentStep(page);
  await expect(tiles.locator(".title")).toHaveText(["Claude Code", "Codex", "OpenCode", "Antigravity"]);
  await expect(tiles.first()).toHaveClass(/selected/);
  await expect(page.locator(".badge")).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Manage accounts" })).toHaveCount(0);
  expect(await page.evaluate((n) => window.assembly.calls().some((c) => c.name === n), PROFILES_STATUS)).toBe(false);
  await expect(page.locator(".footer .status")).toHaveText("1 repo into api-cleanup-4f3a");

  await page.getByRole("button", { name: "Create session" }).click();
  await expect.poll(() => created(page)).toMatchObject({ runner: "claude", profile: "" });

  await page.evaluate((name) => {
    window.assembly.emit(name, { session: "api-cleanup-4f3a", step: "scaffold", status: "completed", percent: 0 });
    window.assembly.emit(name, { session: "squid", step: "scaffold", status: "completed", percent: 0 });
    window.assembly.emit(name, { session: "api-cleanup-4f3a", step: "mirror", status: "started", repo: "acme/api", percent: 0 });
  }, ASSEMBLY_PROGRESS_EVENT);
  await expect(page.locator(".progress .step .label")).toHaveText(["scaffold", "acme/api mirror"]);
});

test("profiled agent tiles show badges, refresh after Manage accounts, and drop deleted selection", async ({ page }) => {
  const tiles = await agentStep(page, ([rows, statuses]) => {
    window.runnerRows = rows;
    window.profileStatuses = statuses;
  }, [PROFILED, STATUSES]);
  await expect(tiles.locator(".title")).toHaveText(["Claude Code", "Claude Code · Lifesum", "Codex"]);
  await expect(tiles.nth(0)).toContainText("Signed in as k@example.com");
  await expect(tiles.nth(1)).toContainText("Signed out");
  await expect(tiles.nth(2).locator(".badge")).toHaveCount(0);

  await tiles.nth(1).click();
  await page.getByRole("button", { name: "Manage accounts" }).click();
  expect(await page.evaluate(() => window.assembly.settingsRequests())).toEqual(["agents"]);

  await page.evaluate(() => window.assembly.setSettingsOpen(true));
  await page.evaluate((rows) => {
    window.runnerRows = [rows[0], rows[1], { id: "claude", label: "Claude Code", profile: "personal", profileLabel: "Personal", installed: true }, rows[2]];
  }, PROFILED);
  await page.evaluate(() => window.assembly.setSettingsOpen(false));
  await expect(tiles.locator(".title")).toHaveText(["Claude Code", "Claude Code · Lifesum", "Claude Code · Personal", "Codex"]);
  await expect(tiles.nth(1)).toHaveClass(/selected/);

  await page.evaluate(() => window.assembly.setSettingsOpen(true));
  await page.evaluate(() => { window.runnerRows = window.runnerRows.filter((r) => r.profile !== "lifesum"); });
  await page.evaluate(() => window.assembly.setSettingsOpen(false));
  await expect(tiles.locator(".title")).toHaveText(["Claude Code", "Claude Code · Personal", "Codex"]);
  await expect(tiles.nth(0)).toHaveClass(/selected/);

  await tiles.nth(1).click();
  await page.getByRole("button", { name: "Create session" }).click();
  await expect.poll(() => created(page)).toMatchObject({ runner: "claude", profile: "personal" });
});
