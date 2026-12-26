import { expect, test } from "@playwright/test";

const status = (page) => page.locator(".dialog .status");
const tab = (page, name) => page.getByRole("tab", { name });
const open = async (page, name) => {
  await tab(page, name).click();
  await expect(tab(page, name)).toHaveAttribute("aria-selected", "true");
};
const root = (page) => page.getByRole("textbox", { name: "Sessions root" });
const save = (page) => page.getByRole("button", { name: "Save" }).click();
const saves = (page) => page.evaluate(() => window.settingsFixture.saves());
const calls = (page) => page.evaluate(() => window.settingsFixture.calls());
const shared = (page) => page.getByRole("group", { name: "Shared thoughts folders" });
const warning = (page) => page.getByText("Sessions already using the old folder keep their documents");
const stickerRows = (page) => page.getByRole("list", { name: "Session stickers" }).getByRole("listitem");
const savedStickers = async (page) => (await saves(page)).map((saved) => saved.stickers);
const gitHubChecks = async (page) => (await calls(page)).filter((call) => call === "GitHubStatus").length;
const profileCalls = (page, method) =>
  page.evaluate((wanted) => window.settingsFixture.profileCalls().filter((call) => call.method === wanted), method);
const claudeProfiles = (page) => page.getByRole("list", { name: "Claude Code profiles" });
const folder = (page) => page.getByRole("status", { name: "Profile folder" });
const hold = (page, method) => page.evaluate((held) => window.settingsFixture.hold(held), method);
const release = (page, method) => page.evaluate((held) => window.settingsFixture.release(held), method);
const addButton = (page) => page.getByRole("button", { name: "Add", exact: true });
const cancelDraft = (page) =>
  page.getByRole("group", { name: /^New .* profile$/ }).getByRole("button", { name: "Cancel", exact: true }).click();
const queueFolders = (page, ...answers) => page.evaluate((queued) => window.settingsFixture.queueFolders(...queued), answers);
const choose = (page) => page.getByRole("button", { name: "Choose…" }).click();

const startAdding = async (page, query = "") => {
  await page.goto(`/tests/settings.html${query}`);
  await open(page, "Agents");
  await page.getByRole("button", { name: "Add Claude Code profile" }).click();
  await page.getByRole("textbox", { name: "Profile name" }).fill("Day Job");
  await expect(folder(page)).toHaveText("~/.claude-day-job");
};

test("General, keyboard tablist, editor presets, chime, UI scale, and Advanced controls", async ({ page }) => {
  await page.goto("/tests/settings.html");
  await expect(page.getByRole("tab")).toHaveText(["General", "GitHub", "Folders", "Search", "Stickers", "Agents", "Advanced"]);
  await expect(tab(page, "General")).toHaveAttribute("aria-selected", "true");
  await expect(page.getByRole("tabpanel")).toContainText("Editor command");
  await expect(page.getByText("Written to config.json")).toBeVisible();
  await expect(status(page)).toHaveText("");
  expect(await gitHubChecks(page)).toBe(0);

  await tab(page, "General").focus();
  await page.keyboard.press("ArrowDown");
  await expect(tab(page, "GitHub")).toBeFocused();
  await expect(tab(page, "GitHub")).toHaveAttribute("aria-selected", "true");
  await page.keyboard.press("End");
  await expect(tab(page, "Advanced")).toBeFocused();
  await page.keyboard.press("ArrowDown");
  await expect(tab(page, "General")).toBeFocused();
  await page.keyboard.press("ArrowUp");
  await expect(tab(page, "Advanced")).toBeFocused();
  await page.keyboard.press("Home");
  await expect(tab(page, "General")).toHaveAttribute("aria-selected", "true");
  await expect(tab(page, "GitHub")).toHaveAttribute("tabindex", "-1");

  const presets = page.getByRole("group", { name: "Start from" }).getByRole("button");
  await expect(presets).toHaveText(["nvim +{line} {path}", "zed {path}:{line}", "code -g {path}:{line}", "cursor -g {path}:{line}", "subl {path}:{line}"]);
  await page.getByRole("button", { name: "zed {path}:{line}" }).click();
  await expect(page.getByRole("textbox", { name: "Editor command" })).toHaveValue("zed {path}:{line}");
  await expect(page.getByRole("button", { name: "zed {path}:{line}" })).toHaveAttribute("aria-pressed", "true");
  await page.getByRole("textbox", { name: "Editor command" }).fill("zed --wait {path}");
  await expect(page.getByRole("button", { name: "zed {path}:{line}" })).toHaveAttribute("aria-pressed", "false");

  const chime = page.getByRole("checkbox", { name: "Chime when an agent is waiting for you" });
  await expect(chime).toBeChecked();
  await chime.uncheck();

  const scale = page.getByRole("group", { name: "UI scale" }).getByRole("button");
  await expect(scale).toHaveText(["80%", "90%", "100%", "110%", "120%", "130%", "140%", "150%"]);
  await expect(page.getByRole("button", { name: "130%" })).toHaveAttribute("aria-pressed", "true");
  await page.evaluate(() => window.settingsFixture.announceScale(90));
  await expect(page.getByRole("button", { name: "90%" })).toHaveAttribute("aria-pressed", "true");
  await page.getByRole("button", { name: "150%" }).click();

  await open(page, "Advanced");
  await expect(page.locator(".legend .term")).toHaveText(["claude", "codex", "opencode", "agy"]);
  await expect(page.getByRole("textbox", { name: "Launch overrides" })).toBeVisible();
  await expect(page.getByRole("textbox", { name: "Linear custom script" })).toHaveCount(0);
  await page.getByRole("button", { name: "Open config.json" }).click();
  await expect.poll(() => calls(page)).toContain("OpenConfig");
  await expect(page.getByLabel("Linear entry", { exact: true })).toContainText("{{issue.identifier}}");
  await page.getByRole("button", { name: "Install Linear integration" }).click();
  await expect(page.getByText("Installed in ~/.linear/coding-tools.json")).toBeVisible();
  expect(await calls(page)).toContain("InstallLinear");
  await page.getByRole("button", { name: "Copy the Linear entry" }).click();
  await expect.poll(() => page.evaluate(() => window.clipboardText)).toContain('"openIssue"');

  await save(page);
  await expect.poll(() => saves(page)).toHaveLength(1);
  const saved = (await saves(page))[0];
  expect(saved).toMatchObject({ chime: false, uiScale: 150, editor: "zed --wait {path}" });
  expect(Object.keys(saved)).not.toContain("linear");
});

test("load failure, pinned root, restart footer, and Linear replace notice", async ({ page }) => {
  await page.goto("/tests/settings.html?fail=Load");
  await expect(status(page)).toContainText("Settings could not be read");
  await expect(status(page)).toContainText("permission denied");
  await open(page, "Folders");
  await expect(root(page)).toHaveValue("");

  await page.goto("/tests/settings.html?pinned=root&restart=1&linear=replaces");
  await open(page, "Folders");
  await expect(root(page)).toHaveValue("/sessions");
  await expect(page.locator(".dialog")).toContainText("Set by QROUTON_ROOT for this run. Save writes the file's value.");
  await open(page, "GitHub");
  await expect(page.locator(".dialog")).not.toContainText("QROUTON_ORGS");
  await open(page, "Advanced");
  await expect(page.getByRole("button", { name: "Install Linear integration, replacing the current entry" })).toBeVisible();
  await expect(page.getByText("already has a different openIssue entry")).toBeVisible();

  const footer = page.getByText("Saved. Quit and restart to use the new folders.");
  await expect(footer).toHaveCount(0);
  await save(page);
  await expect(footer).toBeVisible();
  await page.getByRole("button", { name: "Quit and restart" }).click();
  await expect.poll(() => calls(page)).toContain("Relaunch");
});

test("Stickers load, edit, add, duplicate-validate, remove, clear, and surface validation errors", async ({ page }) => {
  await page.goto("/tests/settings.html");
  await open(page, "Stickers");
  const stickers = page.getByRole("list", { name: "Session stickers" });
  await expect(stickers.getByRole("textbox", { name: "Blue star meaning" })).toHaveValue("Important");
  await stickers.getByRole("textbox", { name: "Blue star meaning" }).fill("Priority");

  await page.getByRole("button", { name: "Add sticker" }).click();
  await expect(stickerRows(page)).toHaveCount(5);
  const meaning = page.getByRole("textbox", { name: "Sapphire star meaning" });
  await expect(meaning).toBeFocused();
  await meaning.fill("Ship it");
  await page.getByRole("group", { name: "Colour" }).getByRole("button", { name: "pink" }).click();
  await page.getByRole("group", { name: "Symbol" }).getByRole("button", { name: "heart" }).click();
  await expect(page.getByRole("textbox", { name: "Pink heart meaning" })).toHaveValue("Ship it");

  await page.getByRole("button", { name: "Edit Green bookmark" }).click();
  await page.getByRole("group", { name: "Colour" }).getByRole("button", { name: "blue" }).click();
  await page.getByRole("group", { name: "Symbol" }).getByRole("button", { name: "star", exact: true }).click();
  await expect(stickerRows(page).nth(1)).toContainText("another sticker already uses this colour and symbol");
  await save(page);
  await expect(status(page)).toHaveText("another sticker already uses this colour and symbol");

  await page.getByRole("button", { name: "Remove Read later" }).click();
  await save(page);
  await expect.poll(async () => (await savedStickers(page)).at(-1)?.map((item) => [item.id, item.colour, item.symbol, item.label])).toEqual([
    ["star", "blue", "star", "Priority"],
    ["question", "orange", "question", "Needs follow-up"],
    ["exclamation", "red", "exclamation", "Has bugs"],
    ["", "pink", "heart", "Ship it"],
  ]);

  for (const label of ["Priority", "Needs follow-up", "Has bugs", "Ship it"]) {
    await page.getByRole("button", { name: `Remove ${label}` }).click();
  }
  await expect(stickerRows(page)).toHaveCount(0);
  await save(page);
  await expect.poll(async () => (await savedStickers(page)).at(-1)).toEqual([]);

  await page.goto("/tests/settings.html?invalid=stickers");
  await open(page, "Stickers");
  await page.getByRole("textbox", { name: "Orange question mark meaning" }).fill("   ");
  await open(page, "General");
  await save(page);
  await expect(tab(page, "Stickers")).toHaveAttribute("aria-selected", "true");
  await expect(tab(page, "Stickers")).toHaveAccessibleName("Stickers has an error");
  await expect(status(page)).toHaveText("cannot be empty");
});

test("Folders manage shared roots, missing flags, warnings, refusal routing, and placement checks", async ({ page }) => {
  await page.goto("/tests/settings.html");
  await open(page, "Folders");
  const names = shared(page).getByRole("textbox", { name: "Shared folder name" });
  await expect(names).toHaveCount(2);
  await expect(names.first()).toHaveAttribute("readonly", "");
  await expect(page.getByRole("textbox", { name: "Default thoughts folder" })).toHaveAttribute("placeholder", "/sessions/thoughts");
  await expect(page.getByText("· missing")).toHaveCount(1);

  await shared(page).getByRole("textbox", { name: "Shared folder orgs" }).first().fill("acme, more");
  await expect(warning(page)).toHaveCount(0);
  await shared(page).getByRole("textbox", { name: "Shared folder path" }).nth(1).fill("/sync/club-now");
  await expect(page.getByText("· missing")).toHaveCount(0);
  await expect(warning(page)).toBeVisible();

  await shared(page).getByRole("button", { name: "Add shared folder" }).click();
  await expect(names.nth(2)).toBeEditable();
  await names.nth(2).fill("team");
  await shared(page).getByRole("textbox", { name: "Shared folder path" }).nth(2).fill("/sync/team");
  await shared(page).getByRole("textbox", { name: "Shared folder orgs" }).nth(2).fill("team-org");
  await shared(page).getByRole("button", { name: "Remove club" }).click();
  await save(page);
  await expect.poll(async () => (await saves(page)).map((s) => s.thoughts)).toEqual([
    { default: "", roots: [{ id: "work", path: "/sync/work", orgs: "acme, more" }, { id: "team", path: "/sync/team", orgs: "team-org" }] },
  ]);

  const beforeClose = await page.evaluate(() => window.settingsFixture.closes());
  await page.getByRole("button", { name: "Check session placement" }).click();
  await expect.poll(() => page.evaluate(() => window.placementChecks)).toBe(1);
  await expect.poll(() => page.evaluate(() => window.settingsFixture.closes())).toBe(beforeClose + 1);

  await page.goto("/tests/settings.html?invalid=thoughts&fail=Check");
  await save(page);
  await expect(tab(page, "Folders")).toHaveAttribute("aria-selected", "true");
  await expect(page.locator(".note.failed")).toHaveText("an org maps to two thoughts roots");
  await page.getByRole("button", { name: "Check session placement" }).click();
  await expect(page.getByText("permission denied")).toBeVisible();
  expect(await page.evaluate(() => window.settingsFixture.closes())).toBe(0);
});

test("GitHub tab checks lazily, edits orgs, and renders missing/signed-out/rejected/unreachable/env states", async ({ page }) => {
  await page.goto("/tests/settings.html");
  expect(await gitHubChecks(page)).toBe(0);
  await open(page, "GitHub");
  await expect(page.getByText("Signed in as kieranajp via the GitHub CLI")).toBeVisible();
  await open(page, "General");
  await open(page, "GitHub");
  expect(await gitHubChecks(page)).toBe(1);

  await page.getByRole("textbox", { name: "Orgs" }).fill("second-org");
  await page.getByRole("button", { name: "Add" }).click();
  await page.getByRole("button", { name: "Remove acme" }).click();
  await save(page);
  await expect.poll(async () => (await saves(page)).map((s) => s.orgs)).toEqual([["second-org"]]);

  await page.goto("/tests/settings.html?gh=missing");
  await open(page, "GitHub");
  await expect(page.getByText("The GitHub CLI isn't installed")).toBeVisible();
  await page.getByRole("button", { name: "Copy brew install gh" }).click();
  await expect.poll(() => page.evaluate(() => window.clipboardText)).toBe("brew install gh");
  await page.getByRole("link", { name: "cli.github.com" }).click();
  await expect.poll(() => page.evaluate(() => window.openedURL)).toBe("https://cli.github.com");
  await page.getByRole("button", { name: "Check again" }).click();
  await expect.poll(() => gitHubChecks(page)).toBe(2);

  for (const [query, text, absent] of [
    ["?gh=env", "Signed in as kieranajp via GITHUB_TOKEN", null],
    ["?gh=signed-out", "The GitHub CLI isn't signed in", "Copy brew install gh"],
    ["?gh=cli&check=rejected", "GitHub rejected the token from the GitHub CLI", null],
    ["?gh=env&check=rejected", "Set GITHUB_TOKEN to a working token", "Copy gh auth refresh"],
    ["?gh=cli&check=unreachable", "Couldn't reach GitHub to check the sign-in", null],
  ]) {
    await page.goto(`/tests/settings.html${query}`);
    await open(page, "GitHub");
    await expect(page.getByText(text)).toBeVisible();
    if (absent) await expect(page.getByRole("button", { name: absent })).toHaveCount(0);
  }
});

test("Search tab renders Ollama actions and 150% scale keeps every text field wide enough", async ({ page }) => {
  await page.setViewportSize({ width: 1100, height: 760 });
  await page.goto("/tests/settings.html?ollama=unreachable");
  await open(page, "Search");
  await expect(page.getByText("Ollama isn't installed")).toBeVisible();
  await page.getByRole("button", { name: "Copy brew install ollama" }).click();
  await expect.poll(() => page.evaluate(() => window.clipboardText)).toBe("brew install ollama");
  await page.getByRole("link", { name: "ollama.com/download" }).click();
  await expect.poll(() => page.evaluate(() => window.openedURL)).toBe("https://ollama.com/download");
  await page.getByRole("button", { name: "Check again" }).click();
  await expect.poll(async () => (await calls(page)).filter((c) => c === "Check").length).toBe(2);

  await page.evaluate(() => document.documentElement.style.setProperty("--ui-scale", "1.5"));
  const measured = [];
  for (const name of ["General", "GitHub", "Folders", "Search", "Stickers", "Agents", "Advanced"]) {
    await open(page, name);
    if (name === "Stickers") await page.getByRole("button", { name: "Add sticker" }).click();
    const fields = page.getByRole("tabpanel").locator("input:not([type=checkbox]):not([type=radio]), textarea");
    for (const field of await fields.all()) {
      measured.push(name);
      const box = await field.boundingBox();
      expect(box?.width ?? 0, name).toBeGreaterThanOrEqual(120);
    }
  }
  expect(new Set(measured)).toEqual(new Set(["General", "GitHub", "Folders", "Stickers", "Advanced"]));
});

test("Agents profiles add, rename (button and Enter), delete with pinned count, and show env warning", async ({ page }) => {
  await page.goto("/tests/settings.html?credential=1");
  await open(page, "Agents");
  await expect(page.getByRole("region", { name: "Claude Code" })).toContainText("ANTHROPIC_API_KEY from qrouton's environment");
  await expect(page.getByRole("region", { name: "Codex CLI" })).not.toContainText("environment");

  await page.getByRole("button", { name: "Add Claude Code profile" }).click();
  await page.getByRole("textbox", { name: "Profile name" }).fill("Day Job");
  await expect(folder(page)).toHaveText("~/.claude-day-job");
  await page.getByRole("textbox", { name: "Profile name" }).press("Enter");
  await expect(claudeProfiles(page).getByRole("listitem", { name: "Day Job" })).toContainText("~/.claude-day-job");
  expect(await profileCalls(page, "Add")).toEqual([{ method: "Add", args: [{ runner: "claude", label: "Day Job", dir: "~/.claude-day-job" }] }]);
  expect(await saves(page)).toEqual([]);
  expect(await page.evaluate(() => window.settingsFixture.closes())).toBe(0);

  await page.getByRole("button", { name: "Rename Lifesum" }).click();
  await page.getByRole("textbox", { name: "New name for Lifesum" }).fill("Lifesum Health");
  await page.getByRole("textbox", { name: "New name for Lifesum" }).press("Enter");
  await expect(claudeProfiles(page).getByRole("listitem", { name: "Lifesum Health" })).toBeVisible();
  expect(await profileCalls(page, "Rename")).toEqual([{ method: "Rename", args: ["claude", "work", "Lifesum Health"] }]);

  await page.getByRole("button", { name: "Delete Lifesum Health" }).click();
  const confirm = claudeProfiles(page).locator(".confirm");
  await expect(confirm).toContainText("2 sessions are pinned to it");
  await expect(confirm).toContainText("/home/k/.claude-work stays");
  await page.getByRole("button", { name: "Delete profile" }).click();
  await expect(claudeProfiles(page).getByRole("listitem", { name: "Lifesum Health" })).toHaveCount(0);
  expect(await profileCalls(page, "Delete")).toEqual([{ method: "Delete", args: ["claude", "work"] }]);

  await page.goto("/tests/settings.html?uncounted=1");
  await open(page, "Agents");
  await page.getByRole("button", { name: "Delete Lifesum" }).click();
  await expect(claudeProfiles(page).locator(".confirm")).toContainText("qrouton couldn't count the sessions using it");
  await expect(claudeProfiles(page).locator(".confirm")).not.toContainText("No sessions use it");
});

test("Agents folder picker supports custom/long paths, rename preservation, cancel, failure, and chooser=off", async ({ page }) => {
  await startAdding(page);
  await queueFolders(page, "");
  await choose(page);
  await expect.poll(() => profileCalls(page, "ChooseFolder")).toHaveLength(1);
  await expect(folder(page)).toHaveText("~/.claude-day-job");
  await page.getByRole("textbox", { name: "Profile name" }).fill("Night Job");
  await expect(folder(page)).toHaveText("~/.claude-night-job");

  await queueFolders(page, { error: "the folder picker could not open" });
  await choose(page);
  await expect(page.getByText("the folder picker could not open")).toBeVisible();

  const longPath = "/Users/k/Library/CloudStorage/GoogleDrive-k@example.com/My Drive/Agent profiles/claude-lifesum-work";
  await queueFolders(page, longPath);
  await choose(page);
  await expect(folder(page)).toHaveText(longPath);
  expect(await folder(page).evaluate((o) => o.scrollWidth <= o.clientWidth)).toBe(true);

  await page.getByRole("textbox", { name: "Profile name" }).fill("After Pick");
  await expect(folder(page)).toHaveText(longPath);
  await addButton(page).click();
  expect((await profileCalls(page, "Add"))[0].args[0]).toEqual({ runner: "claude", label: "After Pick", dir: longPath });

  await startAdding(page, "?chooser=off");
  await expect(page.getByRole("button", { name: "Choose…" })).toHaveCount(0);
  await addButton(page).click();
  expect((await profileCalls(page, "Add"))[0].args[0].dir).toBe("~/.claude-day-job");
});

test("Agents async pick and add guard against in-flight submission and cancelled drafts", async ({ page }) => {
  await startAdding(page);
  await hold(page, "ChooseFolder");
  await choose(page);
  await expect(addButton(page)).toBeDisabled();
  await expect(page.getByRole("button", { name: "Choose…" })).toBeDisabled();
  await page.getByRole("textbox", { name: "Profile name" }).press("Enter");
  expect(await profileCalls(page, "Add")).toEqual([]);

  await cancelDraft(page);
  await page.getByRole("button", { name: "Add Claude Code profile" }).click();
  await page.getByRole("textbox", { name: "Profile name" }).fill("Night Job");
  await expect(folder(page)).toHaveText("~/.claude-night-job");
  await queueFolders(page, "/Users/k/.claude-old");
  await release(page, "ChooseFolder");
  await page.waitForTimeout(50);
  await expect(folder(page)).toHaveText("~/.claude-night-job");

  await hold(page, "Add");
  await addButton(page).click();
  await cancelDraft(page);
  await page.getByRole("button", { name: "Add Codex CLI profile" }).click();
  await page.getByRole("textbox", { name: "Profile name" }).fill("Side Job");
  await release(page, "Add");
  await page.waitForTimeout(50);
  await expect(page.getByRole("group", { name: "New Codex CLI profile" })).toBeVisible();
  await expect(page.getByRole("textbox", { name: "Profile name" })).toHaveValue("Side Job");
  await expect(addButton(page)).toBeEnabled();
});

test("Agents Sign in disables without a session, deduplicates double-click, and re-probes on tab exit", async ({ page }) => {
  await page.goto("/tests/settings.html");
  await open(page, "Agents");
  await expect(page.getByText("Start or open a session to sign in")).toBeVisible();
  await expect(page.getByRole("button", { name: "Sign in to Claude Code · Default" })).toBeDisabled();
  await expect(claudeProfiles(page).getByRole("listitem", { name: "Default" })).toContainText("Signed in as k@example.com");
  await expect(claudeProfiles(page).getByRole("listitem", { name: "Lifesum" })).toContainText("Signed out");

  await page.goto("/tests/settings.html?shown=1");
  await open(page, "Agents");
  const lifesum = claudeProfiles(page).getByRole("listitem", { name: "Lifesum" });
  await page.getByRole("button", { name: "Sign in to Claude Code · Lifesum" }).dblclick();
  await expect(lifesum).toContainText("Signing in…");
  await page.evaluate(() => window.settingsFixture.endSignIn("window-9"));
  await expect.poll(() => profileCalls(page, "Status")).toHaveLength(2);
  expect(await profileCalls(page, "SignIn")).toEqual([{ method: "SignIn", args: ["claude", "work"] }]);
  await expect(lifesum).toContainText("Signed out");
});

test("conflicts keep an editable draft and restart saves refresh the next baseline", async ({ page }) => {
  const editor = page.getByRole("textbox", { name: "Editor command" });
  const baselines = () => page.evaluate(() => window.settingsFixture.baselines());
  await page.goto("/tests/settings.html?invalid=conflict");
  await editor.fill("zed {path}");
  await page.getByRole("button", { name: "150%" }).click();
  await page.evaluate(() => window.settingsFixture.announceScale(90));
  await save(page);
  await expect(status(page)).toContainText("Reload Settings");
  await expect(editor).toHaveValue("zed {path}");
  await expect(editor).toBeEditable();
  expect((await baselines())[0]).toMatchObject({ editor: "", uiScale: 130 });
  expect((await saves(page))[0].uiScale).toBe(150);

  await page.goto("/tests/settings.html?restart=1");
  await open(page, "Folders");
  await root(page).fill("/moved");
  await save(page);
  await open(page, "General");
  await expect(editor).toHaveValue("updated {path}");
  await editor.fill("vim {path}");
  await save(page);
  await expect.poll(baselines).toHaveLength(2);
  expect((await baselines())[1].editor).toBe("updated {path}");
  expect((await saves(page))[1].editor).toBe("vim {path}");
});
