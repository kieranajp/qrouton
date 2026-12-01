import { expect, test } from "@playwright/test";
test.use({ userAgent: "Mozilla/5.0 (X11; Linux x86_64)" });
const rows = [
  { slug: "octopus", name: "Octopus", initials: "OC", terminal: "term-1", repos: [{ name: "web" }], summary: { running: true } },
  { slug: "switcher", name: "Session Switcher", initials: "SS", repos: [{ name: "web" }, { name: "backend" }] },
  { slug: "third", name: "Session Switcher", initials: "SS", repos: [] },
];
async function setup(page) {
  await page.goto("/tests/shell.html");
  await page.evaluate((sessions) => { window.shell.snapshot({ identity: "Octopus", mode: "RPI", terminal: "term-1", sessions }); window.shell.controlShow(); }, rows);
  await expect.poll(() => page.evaluate(() => window.shell.started())).toContainEqual(["Term", "term-1"]);
  await page.evaluate(() => { window.shell.windows("dock", [{ id: "dock", kind: "terminal", label: "shell" }, { id: "doc", kind: "document", label: "Research" }]); });
  await expect(page.locator('[data-terminal-id="term-1"] textarea')).toBeAttached();
  await expect.poll(() => page.evaluate(() => window.shell.started())).toContainEqual(["Windows", "dock"]);
}
const query = (page) => page.getByRole("combobox");
// Catches the switcher falling back to word facts, or dropping the number or icon the rail shows.
test("a switcher row shows doc and todo as icon counts, labelled in full", async ({ page }) => {
  await setup(page);
  await page.evaluate((sessions) => window.shell.snapshot({ sessions: sessions.map((row) => (row.slug === "switcher" ? { ...row, docs: 1, todos: { open: 7 } } : row)) }), rows);
  await page.keyboard.press("Control+k");
  const option = page.getByRole("option", { name: /Session Switcher .* 1 doc · 7 todos/ });
  await expect(option.locator(".fact.docs")).toHaveText("1");
  await expect(option.locator('.fact.docs [data-icon="document"]')).toHaveCount(1);
  await expect(option.locator(".fact.todos")).toHaveText("7");
  await expect(option.locator('.fact.todos [data-icon="clipboard"]')).toHaveCount(1);
  await expect(option.getByRole("img", { name: "7 todos" })).toHaveAttribute("title", "7 todos");
  await expect(option.getByRole("img", { name: "1 doc" })).toHaveAttribute("title", "1 doc");
  const edges = await option.evaluate((el) => ({
    last: Math.max(...[...el.querySelectorAll(".facts .count-icon")].map((count) => count.getBoundingClientRect().right)),
    text: el.querySelector(".text").getBoundingClientRect().right,
  }));
  expect(Math.abs(edges.last - edges.text)).toBeLessThanOrEqual(0.5);
});

for (const mac of [true, false]) {
  test.describe(mac ? "macOS" : "Linux", () => {
    test.use({ userAgent: mac ? "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)" : "Mozilla/5.0 (X11; Linux x86_64)" });
    for (const terminal of ["term-1", "dock"]) {
      test(`chord from ${terminal} owns input, repeats and restores cancellation`, async ({ page }) => {
        await setup(page);
        await page.evaluate((id) => window.shell.focus(id), terminal);
        await page.keyboard.press(mac ? "Control+k" : "Meta+k");
        await expect(query(page)).toHaveCount(0);
        if (mac) await expect.poll(() => page.evaluate(() => window.shell.allWrites().map((entry) => entry[2]))).toContain("\u000b");
        const before = await page.evaluate(() => window.shell.allWrites().length);
        await page.keyboard.down(mac ? "Meta" : "Control");
        await page.keyboard.down("k");
        await page.keyboard.down("k");
        await page.keyboard.up("k");
        await page.keyboard.up(mac ? "Meta" : "Control");
        await expect(query(page)).toBeFocused();
        expect(await page.evaluate(() => window.shell.allWrites().length)).toBe(before);
        await page.keyboard.press("Escape");
        await expect.poll(() => page.evaluate(() => window.shell.focused())).toBe(terminal);
      });
    }
  });
}

test("accessible search, wrapping, live removal, no results, current no-op and tab containment", async ({ page }) => {
  await setup(page);
  await page.keyboard.press("Control+k");
  await expect(page.getByRole("dialog")).toHaveAttribute("aria-modal", "true");
  await expect(query(page)).toBeFocused();
  await expect(page.getByRole("option", { selected: true })).toContainText("switcher");
  await page.keyboard.press("ArrowUp");
  await expect(page.getByRole("option", { selected: true })).toContainText("Octopus");
  await page.keyboard.press("Enter");
  await expect(query(page)).toHaveCount(0);
  expect(await page.evaluate(() => window.shell.shows())).toEqual([]);
  await page.keyboard.press("Control+k");
  await query(page).fill("swch bcknd");
  await expect(page.getByRole("option")).toHaveCount(1);
  await expect(page.getByRole("option")).toContainText("backend");
  const id = await query(page).getAttribute("aria-activedescendant");
  await expect(page.locator(`[id="${id}"]`)).toHaveAttribute("aria-selected", "true");
  await expect(page.getByRole("option").locator("button")).toHaveCount(0);
  await page.keyboard.press("Shift+Tab");
  await expect(page.getByRole("button", { name: "Close session picker" })).toBeFocused();
  await page.keyboard.press("Tab");
  await expect(query(page)).toBeFocused();
  await query(page).fill("absent");
  await expect(page.getByRole("status")).toHaveText("No matching sessions");
  await page.keyboard.press("Enter");
  expect(await page.evaluate(() => window.shell.shows())).toEqual([]);
  await query(page).fill("");
  await page.evaluate((sessions) => window.shell.snapshot({ sessions: sessions.slice(0, 1) }), rows);
  await expect(page.getByRole("option", { selected: true })).toContainText("Octopus");
});

for (const chromeFirst of [true, false]) test(`successful Show with ${chromeFirst ? "chrome" : "reply"} first waits for destination terminal`, async ({ page }) => {
  await setup(page);
  await page.keyboard.press("Control+k");
  await query(page).fill("backend");
  await page.keyboard.press("Enter");
  await page.keyboard.press("Enter");
  await page.keyboard.press("Escape");
  await expect(page.getByRole("status")).toHaveText("Opening…");
  expect(await page.evaluate(() => window.shell.shows())).toEqual([["switcher"]]);
  if (chromeFirst) {
    await page.evaluate(() => window.shell.snapshot({ slug: "switcher", terminal: "" }));
    await expect(query(page)).toBeVisible();
    await page.evaluate(() => window.shell.finishShow());
  } else {
    await page.evaluate(() => window.shell.finishShow());
    await expect(query(page)).toHaveCount(0);
    await page.evaluate(() => window.shell.snapshot({ slug: "switcher", terminal: "" }));
  }
  await page.evaluate(() => window.shell.snapshot({ terminal: "term-2" }));
  await expect.poll(() => page.evaluate(() => window.shell.focused())).toBe("term-2");
});

test("failure retains query, announces and retries; external navigation ignores stale completion", async ({ page }) => {
  await setup(page);
  await page.keyboard.press("Control+k");
  await query(page).fill("backend");
  await page.keyboard.press("Enter");
  await page.evaluate(() => window.shell.finishShow(false));
  await expect(page.getByRole("alert")).toContainText("could not be opened");
  await expect(query(page)).toHaveValue("backend");
  await expect(query(page)).toBeFocused();
  await page.keyboard.press("Enter");
  await page.evaluate(() => window.shell.snapshot({ slug: "third", terminal: "term-3" }));
  await expect(query(page)).toHaveCount(0);
  await page.evaluate(() => window.shell.finishShow());
  await expect(query(page)).toHaveCount(0);
});

test("background chords are blocked, scale works, covering overlay takes ownership", async ({ page }) => {
  await setup(page);
  await page.keyboard.press("Control+k");
  await page.keyboard.press("Meta+2");
  await page.keyboard.press("Control+,");
  await page.keyboard.press("Control+f");
  await expect(query(page)).toBeFocused();
  expect(await page.evaluate(() => window.shell.shows())).toEqual([]);
  await page.evaluate(() => window.shell.snapshot({ placing: true }));
  await expect(query(page)).toHaveCount(0);
  await page.keyboard.press("Control+k");
  await expect(query(page)).toHaveCount(0);
});

test("destination chrome before rejected Show focuses the authoritative fallback", async ({ page }) => {
  await setup(page);
  await page.keyboard.press("Control+k");
  await page.keyboard.press("Enter");
  await page.evaluate(() => window.shell.snapshot({ slug: "switcher", terminal: "term-2" }));
  await expect(query(page)).toBeFocused();
  await page.evaluate(() => window.shell.finishShow(false));
  await expect.poll(() => page.evaluate(() => window.shell.focused())).toBe("term-2");
});

test("overlay retains a failure arriving while covered, but closes an idle failed search", async ({ page }) => {
  await setup(page);
  await page.keyboard.press("Control+k");
  await query(page).fill("backend");
  await page.keyboard.press("Enter");
  await page.evaluate(() => window.shell.snapshot({ placing: true }));
  await expect(query(page)).toHaveCount(0);
  await page.evaluate(() => window.shell.finishShow(false));
  await page.evaluate(() => window.shell.snapshot({ placing: false }));
  await expect(query(page)).toHaveValue("backend");
  await expect(page.getByRole("alert")).toBeVisible();
  await page.evaluate(() => window.shell.snapshot({ placing: true }));
  await page.evaluate(() => window.shell.snapshot({ placing: false }));
  await expect(query(page)).toHaveCount(0);
});

test("document cancellation and find ownership preserve the reader", async ({ page }) => {
  await setup(page);
  await page.evaluate(() => window.shell.acknowledge("doc"));
  const reader = page.locator('.human .body[tabindex="-1"]');
  await reader.focus();
  await page.keyboard.press("Control+k");
  await expect(query(page)).toBeFocused();
  await page.keyboard.press("Meta+f");
  await expect(page.locator('.find')).toHaveCount(0);
  await page.keyboard.press("Escape");
  await expect(reader).toBeFocused();
});

test("rail menus, asynchronous cleanup inspection and confirmation reserve opening", async ({ page }) => {
  await setup(page);
  const row = page.locator('[data-session-slug="octopus"]');
  await row.click({ button: "right" });
  await page.keyboard.press("Control+k");
  await expect(query(page)).toHaveCount(0);
  await page.evaluate(() => window.shell.inspectCleanup());
  await page.getByText("Clean up…", { exact: true }).click();
  await page.keyboard.press("Control+k");
  await expect(query(page)).toHaveCount(0);
  await page.evaluate(() => window.shell.finishCleanup());
  await expect(page.getByRole("dialog")).toBeVisible();
  await page.keyboard.press("Control+k");
  await expect(query(page)).toHaveCount(0);
});

test("composition, text editing, live chrome and pointer activation keep query ownership", async ({ page }) => {
  await setup(page);
  await page.keyboard.press("Control+k");
  await query(page).fill("backend");
  await query(page).dispatchEvent("keydown", { key: "Enter", isComposing: true });
  expect(await page.evaluate(() => window.shell.shows())).toEqual([]);
  await page.keyboard.press("Home");
  await page.keyboard.type("x");
  await expect(query(page)).toHaveValue("xbackend");
  await page.keyboard.press("Backspace");
  await page.keyboard.press("End");
  await page.evaluate(() => window.shell.snapshot({ sessionSummary: "refreshed" }));
  await expect(query(page)).toBeFocused();
  await expect(page.getByRole("option")).toContainText("backend");
  await expect(page.getByRole("listbox")).toHaveAttribute("id", await query(page).getAttribute("aria-controls"));
  await expect(page.getByRole("option", { selected: true })).toHaveCount(1);
  await page.getByRole("option").click();
  expect(await page.evaluate(() => window.shell.shows())).toEqual([["switcher"]]);
});

test("a terminal focus queued before opening cannot take the query", async ({ page }) => {
  await setup(page);
  await page.evaluate(() => {
    window.shell.snapshot({ terminal: "term-queued" });
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "k", ctrlKey: true, bubbles: true }));
  });
  await expect(query(page)).toBeFocused();
  await page.evaluate(() => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))));
  await expect(query(page)).toBeFocused();
});

test("query context menu is visible above the picker", async ({ page }) => {
  await setup(page);
  await page.keyboard.press("Control+k");
  await query(page).fill("backend");
  await query(page).evaluate((node) => node.select());
  await query(page).click({ button: "right" });
  const copy = page.getByRole("button", { name: "Copy", exact: true });
  await expect(copy).toBeVisible();
  await expect(copy).toBeEnabled();
  const receivesPointer = await copy.evaluate((node) => { const box = node.getBoundingClientRect(); return node.contains(document.elementFromPoint(box.x + box.width / 2, box.y + box.height / 2)); });
  expect(receivesPointer).toBe(true);
});

test("a press in the panel released on the scrim keeps the switcher open, a press and release on the scrim closes it", async ({ page }) => {
  await setup(page);
  await page.keyboard.press("Control+k");
  const box = await query(page).boundingBox();
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  await page.mouse.down();
  await page.mouse.move(4, 4);
  await page.mouse.up();
  await expect(query(page)).toBeVisible();
  await page.mouse.move(4, 4);
  await page.mouse.down();
  await page.mouse.up();
  await expect(query(page)).toHaveCount(0);
});

test("the Dashboard entry leads the list, answers to its name, and ⌘K then Enter still switches session", async ({ page }) => {
  await setup(page);
  await page.keyboard.press("Control+k");
  await expect(page.getByRole("option").first()).toHaveAccessibleName("Dashboard");
  await expect(page.getByRole("option", { selected: true })).toContainText("switcher");
  await page.keyboard.press("Escape");

  await page.keyboard.press("Control+k");
  await query(page).fill("dashboard");
  await expect(page.getByRole("option")).toHaveCount(1);
  await expect(page.getByRole("option", { selected: true })).toHaveAccessibleName("Dashboard");
  await page.keyboard.press("Enter");
  await expect.poll(() => page.evaluate(() => window.shell.dashboards())).toBe(1);
  await page.evaluate(() => window.shell.snapshot({ slug: "", terminal: "" }));
  await expect(query(page)).toHaveCount(0);
  await expect(page.getByRole("region", { name: "Dashboard" })).toBeVisible();
  expect(await page.evaluate(() => window.shell.shows())).toEqual([]);

  await page.keyboard.press("Control+k");
  await expect(page.getByRole("option").first()).toHaveAccessibleName("Dashboard · Current");
  await expect(page.getByRole("option", { selected: true })).toContainText("Octopus");
  await page.keyboard.press("Enter");
  expect(await page.evaluate(() => window.shell.shows())).toEqual([["octopus"]]);
});

// Hiding the panes by unmounting them would end the conversation's terminal and its scrollback.
test("the dashboard covers the panes without unmounting the conversation", async ({ page }) => {
  await setup(page);
  await page.evaluate(() => window.shell.snapshot({ slug: "", terminal: "" }));
  await expect(page.getByRole("region", { name: "Dashboard" })).toBeVisible();
  await expect(page.locator(".agent")).toBeHidden();
  await expect(page.locator(".human")).toBeHidden();
  await expect(page.locator('[data-terminal-id="term-1"]')).toBeAttached();
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await page.evaluate(() => window.shell.snapshot({ slug: "octopus", terminal: "term-1" }));
  await expect(page.getByRole("region", { name: "Dashboard" })).toHaveCount(0);
  await expect(page.locator(".agent")).toBeVisible();
  expect((await page.evaluate(() => window.shell.started())).filter(([kind]) => kind === "Term")).toEqual([["Term", "term-1"]]);
});

// The dashboard unmounts the open session menu without closing it, which left ⌘K blocked and the menu waiting for the next session.
test("leaving a session with its menu open closes the menu, so ⌘K opens and no menu comes back", async ({ page }) => {
  await setup(page);
  await page.locator(".titlebar").getByRole("button", { name: "Octopus" }).click();
  await expect(page.locator(".titlebar .menu")).toBeVisible();
  await page.evaluate(() => window.shell.snapshot({ slug: "", terminal: "" }));
  await expect(page.getByRole("region", { name: "Dashboard" })).toBeVisible();
  await page.keyboard.press("Control+k");
  await expect(query(page)).toBeFocused();
  await page.keyboard.press("Escape");
  await page.evaluate(() => window.shell.snapshot({ slug: "octopus", terminal: "term-1" }));
  await expect(page.locator(".titlebar").getByRole("button", { name: "Octopus" })).toHaveAttribute("aria-expanded", "false");
  await expect(page.locator(".titlebar .menu")).toHaveCount(0);
});

async function longList(page) {
  const many = Array.from({ length: 14 }, (_, at) => ({ slug: `s${at}`, name: `Session ${at}`, initials: "S", repos: [{ name: "web" }], docs: 2, todos: { open: 3 } }));
  await setup(page);
  await page.evaluate((sessions) => window.shell.snapshot({ slug: "s0", sessions }), many);
  await page.keyboard.press("Control+k");
  await expect(page.getByRole("option")).toHaveCount(15);
}

// Catches rows, their highlight or the sticker column running under the list's scrollbar.
test("a scrolling switcher list keeps every row and sticker clear of the scrollbar", async ({ page }) => {
  await longList(page);
  const gap = await page.locator(".results").evaluate((list) => {
    const edge = list.getBoundingClientRect().left + list.clientWidth;
    const scrolls = list.scrollHeight > list.clientHeight;
    return { scrolls, gutter: list.offsetWidth - list.clientWidth, worst: Math.min(...[...list.querySelectorAll(".option:not(:has(.home)), .sticker-display")].map((node) => edge - node.getBoundingClientRect().right)) };
  });
  expect(gap.scrolls).toBe(true);
  expect(gap.worst).toBeGreaterThan(0);
});

// Catches the Current label pushing that row's counts left of every other row's.
test("the current row's counts end where every other row's do", async ({ page }) => {
  await longList(page);
  const ends = await page.locator(".option").evaluateAll((rows) => rows.filter((row) => row.querySelector(".facts")).map((row) => ({ current: row.getAttribute("aria-label").endsWith("Current"), right: Math.max(...[...row.querySelectorAll(".facts .count-icon")].map((count) => count.getBoundingClientRect().right)) })));
  const current = ends.filter((end) => end.current);
  expect(current).toHaveLength(1);
  for (const end of ends) expect(Math.abs(end.right - current[0].right)).toBeLessThanOrEqual(0.5);
});
