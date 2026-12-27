import { expect, test } from "@playwright/test";

const TABS = [
  { id: "window-1", label: "Overview", kind: "overview", pinned: true },
  { id: "window-2", label: "shell", icon: "shell", kind: "terminal" },
  { id: "window-3", label: "Research", kind: "document" },
];

const selected = (page) => page.locator(".tab.selected .label");
const ON_DISK = [{ slug: "octopus", name: "Octopus", initials: "OC", terminal: "term-1", repos: [] }];
const dashboard = (page) => page.getByRole("region", { name: "Dashboard" });
const assembly = (page) => page.getByRole("button", { name: "Choose repositories" });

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

test("initial RPI shell starts terminals, opens Overview, omits update button, and scales panes inside 1100px", async ({ page }) => {
  await page.setViewportSize({ width: 1100, height: 760 });
  await open(page);
  await expect.poll(() => page.evaluate(() => window.shell.started())).toEqual([["Term", "term-1"], ["Windows", "window-2"]]);
  await expect(selected(page)).toHaveText("Overview");
  await expect(page.locator(".human .overview")).toBeVisible();
  await expect(page.locator('.tab[title="Overview"]').getByRole("button", { name: "Close tab" })).toHaveCount(0);
  const header = page.locator(".agent .header");
  await expect(header.getByLabel("Workflow stages")).toBeVisible();
  await expect(header.getByText("Assistant", { exact: true })).toHaveCount(0);
  await expect(header.getByRole("button", { name: "Escalate", exact: true })).toHaveCount(0);
  await expect(page.getByRole("button", { name: /Update to/ })).toHaveCount(0);

  const box = (sel) => page.evaluate((sel) => document.querySelector(sel).getBoundingClientRect().toJSON(), sel);
  for (const scale of [1, 1.3, 1.5]) {
    await page.evaluate((s) => document.documentElement.style.setProperty("--ui-scale", String(s)), scale);
    await expect.poll(async () => (await box(".agent")).width).toBeGreaterThanOrEqual(200 * scale);
    expect((await box(".human")).right).toBeLessThanOrEqual(1100);
    if (scale === 1) await expect(page.locator(".human")).toHaveCSS("width", "640px");
    else expect((await box(".human")).width).toBeLessThan(640 * scale);
  }
});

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

  await expect.poll(started).toEqual([["Term", "term-1"], ["Windows", "window-2"], ["Term", "term-1"], ["Windows", "window-2"]]);
  const ending = /\.(Windows\.Close|Sessions\.(Show|Reload|Unload|Cleanup|SwitchProfile))$/;
  expect((await calls()).map(({ name }) => name).filter((name) => ending.test(name))).toEqual([]);
});

test("assistant mode offers Escalate and queues an escalation arriving during an add", async ({ page }) => {
  await open(page, "window-1", "ASSISTANT");
  const header = page.locator(".agent .header");
  await expect(header.getByText("Assistant", { exact: true })).toBeVisible();
  await expect(header.getByLabel("Workflow stages")).toHaveCount(0);
  const escalateBtn = header.getByRole("button", { name: "Escalate", exact: true });
  await expect(escalateBtn).toHaveClass(/\bcube\b/);
  await expect(escalateBtn).toHaveCSS("border-top-style", "solid");
  await escalateBtn.click();
  await expect.poll(() => page.evaluate(() => window.shell.escalations())).toEqual([["octopus"]]);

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
  await expect.poll(() => page.evaluate(() => window.shell.confirms())).toEqual([["octopus", ""], ["octopus", "e1"]]);
});

test("retained shell replay replaces phantom cells and suppresses queries while live queries and typing reply", async ({ page }) => {
  const query = "\x1bP$qm\x1b\\";
  const response = "\x1bP1$r0m\x1b\\";
  await open(page, "window-2");
  await expect.poll(() => page.evaluate(() => window.shell.started())).toContainEqual(["Windows", "window-2"]);
  await page.evaluate(() => window.shell.terminalData("window-2", "orphaned a"));
  await expect.poll(() => page.evaluate(() => window.shell.terminalText())).toContain("orphaned a");

  await page.evaluate(([q]) => window.shell.terminalData("window-2", "Lifesum/4_Qrouton/tweaks-66d9\r\n❯ " + q, true), [query]);
  await expect.poll(() => page.evaluate(() => window.shell.terminalText())).toContain("Lifesum/4_Qrouton/tweaks-66d9\n❯");
  await expect.poll(() => page.evaluate(() => window.shell.terminalText())).not.toContain("orphaned a");

  await page.evaluate(() => window.shell.focusTerminal());
  await page.keyboard.type("x");
  await expect.poll(() => page.evaluate(() => window.shell.writes("window-2"))).toContain("x");
  expect(await page.evaluate(() => window.shell.writes("window-2"))).not.toContain(response);

  await page.evaluate(([q]) => {
    window.shell.terminalData("window-2", q);
    window.shell.terminalData("window-2", q, true);
    window.shell.terminalData("window-2", q);
  }, [query]);
  await expect.poll(() => page.evaluate(() => window.shell.writes("window-2"))).toEqual(["x", response, response]);
});

test("tab selection reconciles with Go, handles refusal/unknown ids, and keeps mounted document scroll", async ({ page }) => {
  await open(page, "window-3");
  await expect.poll(() => page.evaluate(() => window.shell.documentState()?.visible)).toBe(true);
  await expect.poll(() => page.evaluate(() => window.shell.contentCalls())).toBe(1);
  await page.evaluate(() => window.shell.scrollDocument(240));
  await expect.poll(() => page.evaluate(() => window.shell.documentState()?.scrollTop)).toBe(240);

  await page.evaluate(() => window.shell.refuseSelect(true));
  await page.getByRole("button", { name: "shell", exact: true }).click();
  await expect.poll(() => page.evaluate(() => window.shell.selects())).toEqual([["octopus", "window-2"]]);
  await expect(selected(page)).toHaveText("Research");

  await page.evaluate(() => window.shell.refuseSelect(false));
  await page.locator('.tab[title="shell"] .select').click();
  await expect(selected(page)).toHaveText("Research");
  await page.evaluate(() => window.shell.acknowledge("window-2"));
  await expect(selected(page)).toHaveText("shell");
  await expect.poll(() => page.evaluate(() => window.shell.documentState()?.visible)).toBe(false);

  await page.getByRole("button", { name: "Research" }).click();
  await page.evaluate(() => window.shell.acknowledge("window-3"));
  await expect.poll(() => page.evaluate(() => window.shell.documentState())).toEqual({ visible: true, scrollTop: 240 });
  expect(await page.evaluate(() => window.shell.contentCalls())).toBe(1);

  await page.evaluate(([tabs]) => window.shell.windows("window-9", tabs), /** @type {const} */ ([TABS]));
  await expect(selected(page)).toHaveCount(0);
});

test("update button appears on push, copies command, links release page, and opens URL-only updates", async ({ page }) => {
  await open(page, "window-1");
  await page.evaluate(() =>
    window.shell.updateStatus({
      available: true, current: "1.0.0", latest: "1.4.0",
      command: "brew upgrade --cask qrouton", url: "https://github.com/kieranajp/qrouton/releases/latest",
    }),
  );
  const tools = page.locator(".tools button:not([title^=Connect])");
  await expect(tools.nth(0)).toHaveText("Update to 1.4.0");
  await expect(tools.nth(1)).toHaveText("Settings");

  await tools.nth(0).click();
  await expect(page.getByText("brew upgrade --cask qrouton")).toBeVisible();
  await page.getByRole("button", { name: "Copy" }).click();
  await expect.poll(() => page.evaluate(() => window.clipboardText)).toBe("brew upgrade --cask qrouton");
  await page.getByRole("link", { name: "Get it from the release page." }).click();
  await expect.poll(() => page.evaluate(() => window.openedURL)).toBe("https://github.com/kieranajp/qrouton/releases/latest");
  await page.keyboard.press("Escape");

  await page.evaluate(() => {
    window.openedURL = "";
    window.shell.updateStatus({ available: true, current: "1.0.0", latest: "2.0.0", url: "https://github.com/kieranajp/qrouton/releases/latest" });
  });
  await page.getByRole("button", { name: "Update to 2.0.0" }).click();
  await expect.poll(() => page.evaluate(() => window.openedURL)).toBe("https://github.com/kieranajp/qrouton/releases/latest");
});

test("session name menu paints over pane chrome and acts on workspace across multiple repos", async ({ page }) => {
  await open(page, "window-1");
  await page.getByRole("button", { name: /Octopus/ }).click();
  const menu = page.locator(".menu");
  await expect(menu).toBeVisible();
  await expect(menu).toContainText("fix/octopus-4b2a");
  expect(await page.evaluate(() => window.overlapOwner())).toBe("menu");
  await expect(menu.getByRole("button", { name: "Copy workspace path" })).toBeDisabled();
  await page.keyboard.press("Escape");

  await page.evaluate(() =>
    window.shell.chrome({
      identity: "Octopus", mode: "RPI", terminal: "term-1", branch: "fix/octopus-4b2a", root: "/sessions/octopus",
      repos: [
        { name: "acme/web", role: "editing", path: "/sessions/octopus/src/web" },
        { name: "acme/api", role: "editing", path: "/sessions/octopus/src/api" },
      ],
    }),
  );
  await page.getByRole("button", { name: /Octopus/ }).click();
  await expect(menu.getByRole("button", { name: "Copy workspace path" })).toBeEnabled();
  await expect(menu.getByRole("button", { name: "Open workspace in Finder" })).toBeEnabled();
  await expect(menu.locator(".submenu-caret")).toHaveCount(0);
  await expect(menu).not.toContainText("worktree");
});

const agentNode = (id, parent, target) => ({
  id, run: "1", parent, root: !parent, placed: true, type: parent ? "explorer" : "", description: "",
  state: "working", reason: "", tool: "Bash", target, started: "2026-09-01T12:00:00Z",
  finished: "0001-01-01T00:00:00Z", toolCount: 1, tokens: 0, lastMessage: "", files: [], tools: [],
});
const agentTree = (target) => ({
  provider: "claude", providerLabel: "Claude Code", coverage: "",
  nodes: [agentNode("root", "", target), agentNode("c1", "root", target)],
});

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

test("dashboard releases hidden terminal focus, shows plain titlebar, and gates new-session dialog by session presence", async ({ page }) => {
  await page.goto("/tests/shell.html");
  await page.evaluate((sessions) => window.shell.snapshot({ identity: "Octopus", mode: "RPI", terminal: "term-1", sessions }), ON_DISK);
  await expect(page.locator('[data-terminal-id="term-1"] textarea')).toBeAttached();
  await page.evaluate(() => window.shell.focus("term-1"));
  await expect.poll(() => page.evaluate(() => window.shell.focused())).toBe("term-1");
  await page.addStyleTag({ content: ".work.hidden { display: contents !important; } .agent .pane:has([data-terminal-id]) { display: flex !important; }" });
  await page.evaluate(() => window.shell.snapshot({ slug: "", identity: "", terminal: "" }));

  await expect(dashboard(page)).toBeVisible();
  await expect.poll(() => page.evaluate(() => Boolean(document.activeElement?.closest(".work")))).toBe(false);
  const titlebar = page.locator(".titlebar .identity");
  await expect(titlebar).toHaveText("Dashboard");
  await expect(titlebar.getByRole("button")).toHaveCount(0);
  await expect(assembly(page)).toHaveCount(0);

  await page.getByRole("button", { name: "New session" }).click();
  await expect(assembly(page)).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(assembly(page)).toHaveCount(0);
  await expect(dashboard(page)).toBeVisible();

  await page.evaluate(() => window.shell.snapshot({ slug: "octopus", identity: "Octopus", terminal: "term-1" }));
  await expect(titlebar.getByRole("button", { name: "Octopus" })).toBeVisible();

  await page.evaluate(() => window.shell.snapshot({ slug: "", terminal: "", sessions: [] }));
  await expect(assembly(page)).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(assembly(page)).toBeVisible();
  await expect(page.getByRole("button", { name: "Cancel" })).toHaveCount(0);
});

test("a refused new-session draft can be dismissed on the dashboard and retried on an empty install", async ({ page }) => {
  await page.goto("/tests/shell.html");
  await page.evaluate((sessions) => {
    const call = window.wailsCall;
    let attempts = 0;
    window.wailsCall = (name, ...args) => {
      if (name.endsWith("Assembly.Begin") && ++attempts <= 2) {
        return Promise.reject(new Error("Another window has the draft"));
      }
      return call(name, ...args);
    };
    window.shell.snapshot({ slug: "", sessions });
  }, ON_DISK);
  const failure = page.getByRole("alert").filter({ hasText: "Another window has the draft" });
  const cancel = page.getByRole("button", { name: "Cancel" });
  await page.getByRole("button", { name: "New session" }).click();
  await expect(failure).toBeVisible();
  await cancel.click();
  await expect(failure).toHaveCount(0);

  await page.evaluate(() => window.shell.snapshot({ sessions: [] }));
  await expect(failure).toBeVisible();
  await expect(cancel).toHaveCount(0);
  await page.keyboard.press("Escape");
  await expect(failure).toBeVisible();
  await page.getByRole("button", { name: "Try again" }).click();
  await expect(assembly(page)).toBeVisible();
  await expect(failure).toHaveCount(0);
});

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
