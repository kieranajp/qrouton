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

for (const mac of [true, false]) {
  test.describe(mac ? "macOS" : "Linux", () => {
    test.use({ userAgent: mac ? "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)" : "Mozilla/5.0 (X11; Linux x86_64)" });
    test("chord from conversation and dock terminals owns input, repeats, and restores focus", async ({ page }) => {
      await setup(page);
      for (const terminal of ["term-1", "dock"]) {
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
      }
    });
  });
}

test("row icon counts, scrollbar clearance, and aligned current-row counts in scrolling list", async ({ page }) => {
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

  const many = Array.from({ length: 14 }, (_, at) => ({ slug: `s${at}`, name: `Session ${at}`, initials: "S", repos: [{ name: "web" }], docs: 2, todos: { open: 3 } }));
  await page.evaluate((sessions) => window.shell.snapshot({ slug: "s0", sessions }), many);
  await page.keyboard.press("Control+k");
  await expect(page.getByRole("option")).toHaveCount(15);
  const gap = await page.locator(".results").evaluate((list) => {
    const edge = list.getBoundingClientRect().left + list.clientWidth;
    return {
      scrolls: list.scrollHeight > list.clientHeight,
      worst: Math.min(...[...list.querySelectorAll(".option:not(:has(.home)), .sticker-display")].map((node) => edge - node.getBoundingClientRect().right)),
    };
  });
  expect(gap.scrolls).toBe(true);
  expect(gap.worst).toBeGreaterThan(0);

  const ends = await page.locator(".option").evaluateAll((list) => list.filter((row) => row.querySelector(".facts")).map((row) => ({
    current: row.getAttribute("aria-label").endsWith("Current"),
    right: Math.max(...[...row.querySelectorAll(".facts .count-icon")].map((count) => count.getBoundingClientRect().right)),
  })));
  const current = ends.filter((end) => end.current);
  expect(current).toHaveLength(1);
  for (const end of ends) expect(Math.abs(end.right - current[0].right)).toBeLessThanOrEqual(0.5);
});

test("accessible search, editing, composition, context menu, scrim dismiss, and live updates", async ({ page }) => {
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
  await expect(page.getByRole("listbox")).toHaveAttribute("id", await query(page).getAttribute("aria-controls"));

  await page.keyboard.press("Shift+Tab");
  await expect(page.getByRole("button", { name: "Close session picker" })).toBeFocused();
  await page.keyboard.press("Tab");
  await expect(query(page)).toBeFocused();

  await query(page).dispatchEvent("keydown", { key: "Enter", isComposing: true });
  expect(await page.evaluate(() => window.shell.shows())).toEqual([]);

  const box = await query(page).boundingBox();
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  await page.mouse.down();
  await page.mouse.move(4, 4);
  await page.mouse.up();
  await expect(query(page)).toBeVisible();

  await query(page).fill("absent");
  await expect(page.getByRole("status")).toHaveText("No matching sessions");
  await page.keyboard.press("Enter");
  expect(await page.evaluate(() => window.shell.shows())).toEqual([]);
  await query(page).fill("backend");
  await page.evaluate((sessions) => window.shell.snapshot({ sessionSummary: "refreshed", sessions: sessions.slice(0, 2) }), rows);
  await expect(query(page)).toBeFocused();

  await query(page).evaluate((node) => node.select());
  await query(page).click({ button: "right" });
  const copy = page.getByRole("button", { name: "Copy", exact: true });
  await expect(copy).toBeVisible();
  await expect(copy).toBeEnabled();
  expect(await copy.evaluate((node) => { const b = node.getBoundingClientRect(); return node.contains(document.elementFromPoint(b.x + b.width / 2, b.y + b.height / 2)); })).toBe(true);
  await page.mouse.click(box.x + 10, box.y + 10);

  await page.getByRole("option", { name: /Session Switcher/ }).click();
  expect(await page.evaluate(() => window.shell.shows())).toEqual([["switcher"]]);
});

for (const chromeFirst of [true, false]) {
  test(`successful Show with ${chromeFirst ? "chrome" : "reply"} first waits for destination terminal`, async ({ page }) => {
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
}

test("show failure retains query and retries, external nav ignores stale reply, and destination chrome wins on reject", async ({ page }) => {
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

  await page.keyboard.press("Control+k");
  await query(page).fill("backend");
  await page.keyboard.press("Enter");
  await page.evaluate(() => window.shell.snapshot({ slug: "switcher", terminal: "term-2" }));
  await expect(query(page)).toBeFocused();
  await page.evaluate(() => window.shell.finishShow(false));
  await expect.poll(() => page.evaluate(() => window.shell.focused())).toBe("term-2");
});

test("background chords blocked, covering overlay retains active failure, and closes idle failed search", async ({ page }) => {
  await setup(page);
  await page.keyboard.press("Control+k");
  await page.keyboard.press("Meta+2");
  await page.keyboard.press("Control+,");
  await page.keyboard.press("Control+f");
  await expect(query(page)).toBeFocused();
  expect(await page.evaluate(() => window.shell.shows())).toEqual([]);

  await query(page).fill("backend");
  await page.keyboard.press("Enter");
  await page.evaluate(() => window.shell.snapshot({ placing: true }));
  await expect(query(page)).toHaveCount(0);
  await page.keyboard.press("Control+k");
  await expect(query(page)).toHaveCount(0);

  await page.evaluate(() => window.shell.finishShow(false));
  await page.evaluate(() => window.shell.snapshot({ placing: false }));
  await expect(query(page)).toHaveValue("backend");
  await expect(page.getByRole("alert")).toBeVisible();
  await page.evaluate(() => window.shell.snapshot({ placing: true }));
  await page.evaluate(() => window.shell.snapshot({ placing: false }));
  await expect(query(page)).toHaveCount(0);
});

test("reader focus, queued terminal focus, rail menus/cleanup, and scrim click keep ownership clean", async ({ page }) => {
  await setup(page);
  await page.evaluate(() => window.shell.acknowledge("doc"));
  const reader = page.locator('.human .body[tabindex="-1"]');
  await reader.focus();
  await expect(reader).toBeFocused();
  await page.keyboard.press("Control+k");
  await expect(query(page)).toBeFocused();
  await page.keyboard.press("Meta+f");
  await expect(page.locator(".find")).toHaveCount(0);
  await page.keyboard.press("Escape");
  await expect(reader).toBeFocused();

  await page.evaluate(() => {
    window.shell.snapshot({ terminal: "term-queued" });
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "k", ctrlKey: true, bubbles: true }));
  });
  await expect(query(page)).toBeFocused();
  await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
  await expect(query(page)).toBeFocused();
  await page.mouse.move(4, 4);
  await page.mouse.down();
  await page.mouse.up();
  await expect(query(page)).toHaveCount(0);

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

test("Dashboard entry switches without unmounting conversation, and leaving closes open session menu", async ({ page }) => {
  await setup(page);
  await page.locator(".titlebar").getByRole("button", { name: "Octopus" }).click();
  await expect(page.locator(".titlebar .menu")).toBeVisible();
  await page.evaluate(() => window.shell.snapshot({ slug: "", terminal: "" }));
  await expect(page.getByRole("region", { name: "Dashboard" })).toBeVisible();
  await expect(page.locator(".agent")).toBeHidden();
  await expect(page.locator(".human")).toBeHidden();
  await expect(page.locator('[data-terminal-id="term-1"]')).toBeAttached();

  await page.keyboard.press("Control+k");
  await expect(page.getByRole("option").first()).toHaveAccessibleName("Dashboard · Current");
  await expect(page.getByRole("option", { selected: true })).toContainText("Octopus");
  await page.keyboard.press("Enter");
  expect(await page.evaluate(() => window.shell.shows())).toEqual([["octopus"]]);

  await page.evaluate(() => window.shell.finishShow());
  await page.evaluate(() => window.shell.snapshot({ slug: "octopus", terminal: "term-1" }));
  await expect(page.locator(".titlebar").getByRole("button", { name: "Octopus" })).toHaveAttribute("aria-expanded", "false");
  await expect(page.locator(".titlebar .menu")).toHaveCount(0);
  expect((await page.evaluate(() => window.shell.started())).filter(([kind]) => kind === "Term")).toEqual([["Term", "term-1"]]);

  await page.keyboard.press("Control+k");
  await expect(page.getByRole("option").first()).toHaveAccessibleName("Dashboard");
  await query(page).fill("dashboard");
  await expect(page.getByRole("option")).toHaveCount(1);
  await page.keyboard.press("Enter");
  await expect.poll(() => page.evaluate(() => window.shell.dashboards())).toBe(1);
});
