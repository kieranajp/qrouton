import { expect, test } from "@playwright/test";

const TABS = [
  { id: "window-1", label: "Overview", kind: "overview", pinned: true },
  { id: "window-2", label: "shell", icon: "shell", kind: "terminal" },
  { id: "window-3", label: "Research", kind: "document" },
];

const selected = (page) => page.locator(".tab.selected .label");

async function open(page, selection = "", mode = "RPI") {
  await page.goto("/tests/shell.html");
  await page.evaluate(
    (mode) =>
      window.shell.chrome({
        identity: "Octopus",
        mode,
        terminal: "term-1",
        branch: "fix/octopus-4b2a",
        repos: [{ name: "acme/web", role: "editing", path: "/sessions/octopus/src/web" }],
      }),
    mode,
  );
  await page.evaluate(
    ([selection, tabs]) => window.shell.windows(selection, tabs),
    /** @type {const} */ ([selection, TABS]),
  );
}

// The conversation and a tab are two Go services behind one terminal.
test("the conversation starts on Term and a tab on Windows", async ({ page }) => {
  await open(page, "window-1");
  await expect.poll(() => page.evaluate(() => window.shell.started())).toEqual([
    ["Term", "term-1"],
    ["Windows", "window-2"],
  ]);
});

// A reload is the page mounting each terminal again; it must ask Go to end nothing.
// The calls are kept in sessionStorage, so one made while the page unloads survives it.
test("a page reload mounts each terminal again and closes nothing", async ({ page }) => {
  await page.addInitScript(() => {
    let inner;
    const record = (name, args) => {
      const calls = JSON.parse(sessionStorage.getItem("calls") ?? "[]");
      sessionStorage.setItem("calls", JSON.stringify([...calls, { name, args }]));
    };
    Object.defineProperty(window, "wailsCall", {
      configurable: true,
      get: () => inner && ((name, ...args) => (record(name, args), inner(name, ...args))),
      set: (fn) => (inner = fn),
    });
  });
  const calls = () => page.evaluate(() => JSON.parse(sessionStorage.getItem("calls") ?? "[]"));
  const started = async () =>
    (await calls()).filter(({ name }) => name.endsWith(".Start")).map(({ name, args }) => [name.split(".").at(-2), args[0]]);
  await open(page, "window-1");
  await expect.poll(started).toEqual([["Term", "term-1"], ["Windows", "window-2"]]);

  await page.reload();
  await page.evaluate(() => window.shell.chrome({ identity: "Octopus", mode: "RPI", terminal: "term-1" }));
  await page.evaluate((tabs) => window.shell.windows("window-1", tabs), TABS);

  await expect.poll(started).toEqual([
    ["Term", "term-1"],
    ["Windows", "window-2"],
    ["Term", "term-1"],
    ["Windows", "window-2"],
  ]);
  const ending = /\.(Windows\.Close|Sessions\.(Show|Reload|Unload|Cleanup|SwitchProfile))$/;
  expect((await calls()).map(({ name }) => name).filter((name) => ending.test(name))).toEqual([]);
});

test("an untouched right pane opens at its wider default", async ({ page }) => {
  await open(page, "window-1");
  await expect(page.locator(".human")).toHaveCSS("width", "640px");
});

test("assistant mode replaces RPI marks with a cube escalation action", async ({ page }) => {
  await open(page, "window-1", "ASSISTANT");
  const header = page.locator(".agent .header");
  await expect(header.getByText("Assistant", { exact: true })).toBeVisible();
  await expect(header.getByLabel("Workflow stages")).toHaveCount(0);

  const escalate = header.getByRole("button", { name: "Escalate", exact: true });
  await expect(escalate).toHaveClass(/\bcube\b/);
  await expect(escalate).toHaveCSS("border-top-style", "solid");

  await escalate.click();
  await expect.poll(() => page.evaluate(() => window.shell.escalations())).toEqual([["octopus"]]);
  await page.evaluate(() =>
    window.shell.chrome({
      identity: "Octopus",
      mode: "ASSISTANT",
      terminal: "term-1",
      picker: true,
      pickerID: "e1",
      repos: [],
    }),
  );
  await expect(page.locator(".dialog").getByRole("button", { name: "Escalate", exact: true })).toBeVisible();
});

// An overlay keyed on the session relabels a running add when an escalation
// arrives, then keeps its spent state, leaving both buttons dead.
test("an escalation arriving during an add waits for it, then opens with live buttons", async ({ page }) => {
  await open(page, "window-1", "ASSISTANT");
  await page.getByRole("button", { name: "Add repos", exact: true }).click();
  const dialog = page.locator(".dialog");
  const add = dialog.getByRole("button", { name: "Add repositories" });
  await add.click();
  await expect(add).toBeDisabled();

  await page.evaluate(() =>
    window.shell.chrome({ identity: "Octopus", mode: "ASSISTANT", terminal: "term-1", picker: true, pickerID: "e1", repos: [] }),
  );
  await expect(add).toBeDisabled();
  await expect(dialog.getByRole("button", { name: "Escalate", exact: true })).toHaveCount(0);

  await page.evaluate(() => window.shell.finishAdd());
  const escalate = dialog.getByRole("button", { name: "Escalate", exact: true });
  await expect(escalate).toBeEnabled();
  await expect(dialog.getByRole("button", { name: "Cancel" })).toBeEnabled();
  await escalate.click();
  await expect.poll(() => page.evaluate(() => window.shell.confirms())).toEqual([
    ["octopus", ""],
    ["octopus", "e1"],
  ]);
});

test("RPI mode keeps its workflow marks and has no escalation action", async ({ page }) => {
  await open(page, "window-1", "RPI");
  const header = page.locator(".agent .header");
  await expect(header.getByLabel("Workflow stages")).toBeVisible();
  await expect(header.getByText("Assistant", { exact: true })).toHaveCount(0);
  await expect(header.getByRole("button", { name: "Escalate", exact: true })).toHaveCount(0);
});

test("a retained shell replay replaces phantom cells with its prompt", async ({ page }) => {
  await open(page, "window-2");
  await page.evaluate(() => window.shell.terminalData("window-2", "orphaned a"));
  await expect.poll(() => page.evaluate(() => window.shell.terminalText())).toContain("orphaned a");

  await page.evaluate(() =>
    window.shell.terminalData("window-2", "Lifesum/4_Qrouton/tweaks-66d9\r\n❯ ", true),
  );
  await expect.poll(() => page.evaluate(() => window.shell.terminalText())).toContain(
    "Lifesum/4_Qrouton/tweaks-66d9\n❯",
  );
  await expect.poll(() => page.evaluate(() => window.shell.terminalText())).not.toContain("orphaned a");
});

test("retained terminal queries do not reply while live queries and typing do", async ({ page }) => {
  const query = "\x1bP$qm\x1b\\";
  const response = "\x1bP1$r0m\x1b\\";
  await open(page, "window-2");
  await expect.poll(() => page.evaluate(() => window.shell.started())).toContainEqual([
    "Windows",
    "window-2",
  ]);
  await page.evaluate(() => window.shell.holds("window-2"));
  await page.evaluate(() => window.shell.focusTerminal());

  await page.evaluate(
    ([query]) => window.shell.terminalData("window-2", query, true),
    [query],
  );
  await page.keyboard.type("x");
  await expect.poll(() => page.evaluate(() => window.shell.writes("window-2"))).toContain("x");
  expect(await page.evaluate(() => window.shell.writes("window-2"))).not.toContain(response);

  await page.evaluate(
    ([query]) => {
      window.shell.terminalData("window-2", query);
      window.shell.terminalData("window-2", query, true);
      window.shell.terminalData("window-2", query);
      window.shell.terminalData("window-2", query, true);
    },
    [query],
  );
  await expect.poll(() => page.evaluate(() => window.shell.writes("window-2"))).toEqual([
    "x",
    response,
    response,
  ]);
});

test("an unselected session opens on its leftmost tab, the Overview tab", async ({ page }) => {
  await open(page);
  await expect(selected(page)).toHaveText("Overview");
  await expect(page.locator(".human .overview")).toBeVisible();
  await expect(page.locator('.tab[title="Overview"]').getByRole("button", { name: "Close tab" })).toHaveCount(0);
});

test("a click asks Go, and the strip moves when Go answers", async ({ page }) => {
  await open(page);
  await page.getByRole("button", { name: "shell", exact: true }).click();
  await expect.poll(() => page.evaluate(() => window.shell.selects())).toEqual([
    ["octopus", "window-2"],
  ]);
  await expect(selected(page)).toHaveText("Overview");

  await page.evaluate(
    ([tabs]) => window.shell.windows("window-2", tabs),
    /** @type {const} */ ([TABS]),
  );
  await expect(selected(page)).toHaveText("shell");
});

// A refused Select used to leave the strip claiming a tab Go had not selected,
// with nothing left to reconcile it.
test("a refused selection leaves the strip where Go put it", async ({ page }) => {
  await open(page, "window-1");
  await page.evaluate(() => window.shell.refuseSelect(true));
  await page.getByRole("button", { name: "shell", exact: true }).click();
  await expect.poll(() => page.evaluate(() => window.shell.selects().length)).toBe(1);
  await expect(selected(page)).toHaveText("Overview");
});

test("a selection naming no open tab selects none of them", async ({ page }) => {
  await open(page, "window-1");
  await expect(selected(page)).toHaveText("Overview");

  await page.evaluate(
    ([tabs]) => window.shell.windows("window-9", tabs),
    /** @type {const} */ ([TABS]),
  );
  await expect(selected(page)).toHaveCount(0);
});

test("a selected document stays mounted and keeps its scroll through tab selection", async ({ page }) => {
  await open(page, "window-3");
  await expect.poll(() => page.evaluate(() => window.shell.documentState()?.visible)).toBe(true);
  await expect.poll(() => page.evaluate(() => window.shell.contentCalls())).toBe(1);
  await page.evaluate(() => window.shell.scrollDocument(240));
  await expect.poll(() => page.evaluate(() => window.shell.documentState()?.scrollTop)).toBe(240);

  await page.getByRole("button", { name: "Research" }).click();
  await expect.poll(() => page.evaluate(() => window.shell.selects().at(-1))).toEqual([
    "octopus",
    "window-3",
  ]);
  await page.evaluate(() => window.shell.acknowledge("window-3"));
  await expect.poll(() => page.evaluate(() => window.shell.documentState())).toEqual({
    visible: true,
    scrollTop: 240,
  });

  await page.locator('.tab[title="shell"] .select').click();
  await page.evaluate(() => window.shell.acknowledge("window-2"));
  await expect.poll(() => page.evaluate(() => window.shell.documentState()?.visible)).toBe(false);
  await page.getByRole("button", { name: "Research" }).click();
  await page.evaluate(() => window.shell.acknowledge("window-3"));

  await expect.poll(() => page.evaluate(() => window.shell.documentState())).toEqual({
    visible: true,
    scrollTop: 240,
  });
  expect(await page.evaluate(() => window.shell.contentCalls())).toBe(1);
});

test("no update button appears when the workbench is current", async ({ page }) => {
  await open(page, "window-1");
  await expect(page.getByRole("button", { name: /Update to/ })).toHaveCount(0);
});

test("an update button reads the latest release and sits before Settings", async ({ page }) => {
  await open(page, "window-1");
  await page.evaluate(() =>
    window.shell.updateStatus({ available: true, current: "1.0.0", latest: "1.4.0", command: "brew upgrade --cask qrouton" }),
  );
  const tools = page.locator(".tools button");
  await expect(tools.nth(0)).toHaveText("Update to 1.4.0");
  await expect(tools.nth(1)).toHaveText("Settings");
});

test("a click with a command shows it, and Copy puts it on the clipboard", async ({ page }) => {
  await open(page, "window-1");
  await page.evaluate(() =>
    window.shell.updateStatus({ available: true, current: "1.0.0", latest: "1.4.0", command: "brew upgrade --cask qrouton" }),
  );
  await page.getByRole("button", { name: "Update to 1.4.0" }).click();
  await expect(page.getByText("brew upgrade --cask qrouton")).toBeVisible();

  await page.getByRole("button", { name: "Copy" }).click();
  await expect.poll(() => page.evaluate(() => window.clipboardText)).toBe("brew upgrade --cask qrouton");
});

test("a command panel with a url also offers the release page link", async ({ page }) => {
  await open(page, "window-1");
  await page.evaluate(() =>
    window.shell.updateStatus({
      available: true,
      current: "1.0.0",
      latest: "1.4.0",
      command: "brew upgrade --cask qrouton",
      url: "https://github.com/kieranajp/qrouton/releases/latest",
    }),
  );
  await page.getByRole("button", { name: "Update to 1.4.0" }).click();
  await page.getByRole("link", { name: "Get it from the release page." }).click();
  await expect.poll(() => page.evaluate(() => window.openedURL)).toBe(
    "https://github.com/kieranajp/qrouton/releases/latest",
  );
});

test("a click with a url opens the release page", async ({ page }) => {
  await open(page, "window-1");
  await page.evaluate(() =>
    window.shell.updateStatus({ available: true, current: "1.0.0", latest: "1.4.0", url: "https://github.com/kieranajp/qrouton/releases/latest" }),
  );
  await page.getByRole("button", { name: "Update to 1.4.0" }).click();
  await expect.poll(() => page.evaluate(() => window.openedURL)).toBe(
    "https://github.com/kieranajp/qrouton/releases/latest",
  );
});

test("an update status pushed after load shows the button without a reload", async ({ page }) => {
  await open(page, "window-1");
  await expect(page.getByRole("button", { name: /Update to/ })).toHaveCount(0);
  await page.evaluate(() =>
    window.shell.updateStatus({ available: true, current: "1.0.0", latest: "2.0.0", command: "brew upgrade --cask qrouton" }),
  );
  await expect(page.getByRole("button", { name: "Update to 2.0.0" })).toBeVisible();
});

// The menu dropped behind the agent pane's header, which carries a stacking
// order of its own: the titlebar has to outrank the panes it sits above.
test("the session name's menu paints over the pane chrome below it", async ({ page }) => {
  await open(page, "window-1");
  await page.getByRole("button", { name: /Octopus/ }).click();

  const menu = page.locator(".menu");
  await expect(menu).toBeVisible();
  await expect(menu).toContainText("fix/octopus-4b2a");

  // The overlap is measured with the menu open, so it is checked before the menu closes below.
  expect(await page.evaluate(() => window.overlapOwner())).toBe("menu");
});

// Two editing repos once split the path items into a submenu per worktree, none of which was the session.
test("the session name's menu acts on the workspace however many repos it edits", async ({ page }) => {
  await open(page, "window-1");
  await page.getByRole("button", { name: /Octopus/ }).click();
  await expect(page.locator(".menu").getByRole("button", { name: "Copy workspace path" })).toBeDisabled();
  await page.keyboard.press("Escape");

  await page.evaluate(() =>
    window.shell.chrome({
      identity: "Octopus",
      mode: "RPI",
      terminal: "term-1",
      branch: "fix/octopus-4b2a",
      root: "/sessions/octopus",
      repos: [
        { name: "acme/web", role: "editing", path: "/sessions/octopus/src/web" },
        { name: "acme/api", role: "editing", path: "/sessions/octopus/src/api" },
      ],
    }),
  );
  await page.getByRole("button", { name: /Octopus/ }).click();

  const menu = page.locator(".menu");
  await expect(menu.getByRole("button", { name: "Copy workspace path" })).toBeEnabled();
  await expect(menu.getByRole("button", { name: "Open workspace in Finder" })).toBeEnabled();
  await expect(menu.locator(".submenu-caret")).toHaveCount(0);
  await expect(menu).not.toContainText("worktree");
});

for (const scale of [1, 1.3, 1.5]) {
  test(`an untouched layout at ${scale * 100}% keeps the conversation one rail wide inside 1100px`, async ({ page }) => {
    await page.setViewportSize({ width: 1100, height: 760 });
    await open(page, "window-1");
    await page.evaluate((scale) => document.documentElement.style.setProperty("--ui-scale", String(scale)), scale);

    const box = (selector) => page.evaluate((selector) => document.querySelector(selector).getBoundingClientRect().toJSON(), selector);
    const minimum = 200 * scale;
    await expect.poll(async () => (await box(".agent")).width).toBeGreaterThanOrEqual(minimum);
    expect((await box(".human")).right).toBeLessThanOrEqual(1100);
    if (scale === 1) await expect(page.locator(".human")).toHaveCSS("width", "640px");
    else expect((await box(".human")).width).toBeLessThan(640 * scale);
  });
}

const agentNode = (id, parent, target) => ({
  id, run: "1", parent, root: !parent, placed: true, type: parent ? "explorer" : "", description: "",
  state: "working", reason: "", tool: "Bash", target, started: "2026-09-01T12:00:00Z",
  finished: "0001-01-01T00:00:00Z", toolCount: 1, tokens: 0, lastMessage: "", files: [], tools: [],
});
const agentTree = (target) => ({
  provider: "claude", providerLabel: "Claude Code", coverage: "",
  nodes: [agentNode("root", "", target), agentNode("c1", "root", target)],
});

// A chrome update or a new tree changes the rows in place: rebuilding them is
// a visible flicker on every refresh.
test("the Overview keeps its rows through chrome and tree updates", async ({ page }) => {
  await open(page, "window-1");
  await page.evaluate((tree) => window.shell.agentTree(tree), agentTree("sleep 1"));
  const row = page.getByRole("button", { name: /^Explorer/ });
  await expect(row).toContainText("Bash sleep 1");
  await row.evaluate((el) => (window.agentRow = el));

  await page.evaluate(() =>
    window.shell.chrome({ identity: "Octopus", mode: "RPI", terminal: "term-1", repos: [], activity: "working" }),
  );
  await page.evaluate((tree) => window.shell.agentTree(tree), agentTree("sleep 20"));
  await expect(row).toContainText("Bash sleep 20");
  expect(await row.evaluate((el) => el === window.agentRow)).toBe(true);
  await expect(page.locator(".human .orchestrator")).toContainText("Bash sleep 20");
});

const ON_DISK = [{ slug: "octopus", name: "Octopus", initials: "OC", terminal: "term-1", repos: [] }];
const dashboard = (page) => page.getByRole("region", { name: "Dashboard" });
const assembly = (page) => page.getByRole("button", { name: "Choose repositories" });

test("showing the dashboard releases the keyboard from the hidden agent terminal", async ({ page }) => {
  await page.goto("/tests/shell.html");
  await page.evaluate((sessions) => window.shell.snapshot({ identity: "Octopus", mode: "RPI", terminal: "term-1", sessions }), ON_DISK);
  await expect(page.locator('[data-terminal-id="term-1"] textarea')).toBeAttached();
  await page.evaluate(() => window.shell.focus("term-1"));
  await expect.poll(() => page.evaluate(() => window.shell.focused())).toBe("term-1");
  // Kept rendered, so Chromium's own release of a hidden element's focus cannot stand in for the page's, which WebKit needs.
  await page.addStyleTag({ content: ".work.hidden { display: contents !important; } .agent .pane:has([data-terminal-id]) { display: flex !important; }" });
  await page.evaluate(() => window.shell.snapshot({ slug: "", terminal: "" }));
  await expect(dashboard(page)).toBeVisible();
  await expect.poll(() => page.evaluate(() => Boolean(document.activeElement?.closest(".work")))).toBe(false);
});

// An identity button with no session would open a menu of disabled items under an empty name.
test("on the dashboard the titlebar says Dashboard as plain text, and a session brings back its name and menu", async ({ page }) => {
  await page.goto("/tests/shell.html");
  await page.evaluate((sessions) => window.shell.snapshot({ slug: "", identity: "", terminal: "", sessions }), ON_DISK);
  const titlebar = page.locator(".titlebar .identity");
  await expect(titlebar).toHaveText("Dashboard");
  await expect(titlebar.getByRole("button")).toHaveCount(0);
  await page.evaluate(() => window.shell.snapshot({ slug: "octopus", identity: "Octopus", terminal: "term-1" }));
  await expect(titlebar.getByRole("button", { name: "Octopus" })).toBeVisible();
});

// Gated, Escape would trap the user in the dialog; opening unasked, it would cover the dashboard on every cold start.
test("with sessions on disk the dialog waits to be asked, and Escape returns to the dashboard", async ({ page }) => {
  await page.goto("/tests/shell.html");
  await page.evaluate((sessions) => window.shell.snapshot({ slug: "", terminal: "", sessions }), ON_DISK);
  await expect(page.locator('[data-session-slug="octopus"]')).toBeVisible();
  await expect(dashboard(page)).toBeVisible();
  await expect(assembly(page)).toHaveCount(0);
  await page.getByRole("button", { name: "New session" }).click();
  await expect(assembly(page)).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(assembly(page)).toHaveCount(0);
  await expect(dashboard(page)).toBeVisible();
});

test("with no sessions the dialog opens itself and Escape keeps it", async ({ page }) => {
  await page.goto("/tests/shell.html");
  await page.evaluate(() => window.shell.snapshot({ slug: "", terminal: "", sessions: [] }));
  await expect(assembly(page)).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(assembly(page)).toBeVisible();
  await expect(page.getByRole("button", { name: "Cancel" })).toHaveCount(0);
});

// Catches the rail's show no longer reporting success, so a dashboard todo opens nothing, or one opening before or without its session.
test("a dashboard todo shows its session through the rail, then opens at its line", async ({ page }) => {
  await page.goto("/tests/shell.html");
  const todo = { text: "Announce it", section: "Ship", where: "", path: "thoughts/shared/todos/T1-x.md", line: 9 };
  const sessions = [{ ...ON_DISK[0], todos: { open: 1, items: [todo] } }];
  await page.evaluate((rows) => window.shell.snapshot({ slug: "", identity: "", terminal: "", sessions: rows }), sessions);
  await page.evaluate(() => window.shell.controlShow());
  const item = dashboard(page).getByRole("button", { name: /Announce it/ });

  await item.click();
  await expect.poll(() => page.evaluate(() => window.shell.shows())).toEqual([["octopus"]]);
  expect(await page.evaluate(() => window.shell.opensAt())).toEqual([]);
  await page.evaluate(() => window.shell.finishShow());
  await expect.poll(() => page.evaluate(() => window.shell.opensAt())).toEqual([["octopus", todo.path, todo.line]]);

  await item.click();
  await expect.poll(() => page.evaluate(() => window.shell.shows().length)).toBe(2);
  await page.evaluate(() => window.shell.finishShow(false));
  await page.waitForTimeout(100);
  expect(await page.evaluate(() => window.shell.opensAt())).toHaveLength(1);
});
