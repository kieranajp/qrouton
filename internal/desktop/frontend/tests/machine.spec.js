import { expect, test } from "@playwright/test";

const terminals = [{ id: "dock", kind: "terminal", label: "shell" }];

async function open(page, view = {}, chrome = { identity: "Octopus", mode: "RPI", terminal: "term-1", sessions: [{ slug: "octopus", name: "Octopus", initials: "OC", terminal: "term-1", repos: [] }] }) {
  await page.goto("/tests/shell.html");
  await page.evaluate(([view, chrome, tabs]) => {
    window.shell.machine(view);
    window.shell.chrome(chrome);
    window.shell.windows("dock", tabs);
  }, /** @type {const} */ ([view, chrome, terminals]));
}
const button = (page, name) => page.locator(".titlebar").getByRole("button", { name, exact: true });
const dialog = (page) => page.getByRole("dialog", { name: "Connect to another machine" });
const connects = (page) => page.evaluate(() => window.shell.connects());

// Catches a dialog that connects to the wrong place, hides why it failed, or closes a window that must stay.
test("connecting, failing, cancelling, forgetting and coming back", async ({ page }) => {
  await open(page, { recent: ["vm"] });
  await button(page, "This computer").click();
  await expect(dialog(page).getByRole("textbox")).toBeFocused();
  await expect(dialog(page).getByRole("button", { name: "Connect", exact: true }).last()).toBeDisabled();
  await page.keyboard.type("forge");
  await page.keyboard.press("Enter");
  await expect(dialog(page).getByText("Connecting to forge…")).toBeVisible();
  await page.evaluate(() => window.shell.failConnect("ssh: Could not resolve hostname forge"));
  await expect(dialog(page).getByRole("alert")).toHaveText("ssh: Could not resolve hostname forge");

  await dialog(page).getByRole("button", { name: "Connect to vm" }).click();
  await expect(dialog(page).getByRole("alert")).toHaveCount(0);
  await dialog(page).getByRole("button", { name: "Cancel" }).click();
  await expect(dialog(page).getByRole("button", { name: "Close" })).toBeVisible();
  await expect(dialog(page).getByRole("alert")).toHaveCount(0);
  expect(await connects(page)).toEqual(["forge", "vm"]);

  await dialog(page).getByRole("button", { name: "Forget vm" }).click();
  await expect(dialog(page).getByText("vm", { exact: true })).toHaveCount(0);
  await page.keyboard.press("Escape");
  await expect(dialog(page)).toHaveCount(0);

  await page.evaluate(() => window.shell.machine({ host: "forge", recent: ["forge"] }));
  await button(page, "forge").click();
  await dialog(page).getByRole("button", { name: "Connect to this computer" }).click();
  expect((await connects(page)).at(-1)).toBe("");
});

// Catches keys typed at a lost terminal, which would reach the host late, and a keyboard never given back.
test("a lost link takes the keyboard from a terminal and gives it back", async ({ page }) => {
  await open(page, { host: "forge" });
  await expect(page.locator('[data-terminal-id="term-1"] textarea')).toBeAttached();
  await page.evaluate(() => window.shell.focus("term-1"));
  await page.keyboard.type("a");
  const written = () => page.evaluate(() => window.shell.allWrites().map(([, , text]) => text).join(""));
  await expect.poll(written).toBe("a");

  await page.evaluate(() => window.shell.machine({ lost: "Lost the connection to forge. Trying again…" }));
  const lost = page.getByRole("alertdialog");
  await expect(lost).toContainText("Trying again…");
  await page.keyboard.type("b \n");
  await page.evaluate(() => window.shell.focus("term-1"));
  await page.keyboard.type("c");
  await page.keyboard.press("Control+,");
  await page.keyboard.press("Control+k");
  await expect(page.locator(".layer, .switcher")).toHaveCount(0);
  await expect(button(page, "Settings")).toHaveCount(0);
  await lost.getByRole("button", { name: "Retry" }).click();
  expect(await page.evaluate(() => window.shell.retries())).toBe(1);
  await lost.getByRole("button", { name: "Another host…" }).click();
  await page.keyboard.press("Escape");
  await lost.getByRole("button", { name: "Use this computer" }).click();
  await expect(dialog(page).getByText("Connecting to this computer…")).toBeVisible();
  await page.evaluate(() => window.shell.failConnect("qrouton: no display"));
  await expect(dialog(page).getByRole("alert")).toHaveText("qrouton: no display");
  await dialog(page).getByRole("button", { name: "Close" }).click();

  await page.evaluate(() => window.shell.machine({ lost: "" }));
  await expect(lost).toHaveCount(0);
  await expect.poll(() => page.evaluate(() => window.shell.focused())).toBe("term-1");
  expect(await written()).toBe("a");
});

// Catches a fresh install that can never reach another machine.
for (const [name, chrome] of /** @type {const} */ ([
  ["first run", { slug: "", welcoming: true, sessions: [] }],
  ["the gated form", { slug: "", sessions: [] }],
])) {
  test(`the machine button works over ${name}`, async ({ page }) => {
    await open(page, {}, chrome);
    await expect(page.locator(".layer")).toBeVisible();
    await button(page, "This computer").click();
    await page.keyboard.type("forge");
    await dialog(page).getByRole("button", { name: "Connect", exact: true }).click();
    expect(await connects(page)).toEqual(["forge"]);
  });
}

// Catches a button that would act on this computer with a path from the host,
// or one lost from local windows along with it.
for (const host of ["", "forge"]) {
  test(`${host ? "a host's" : "a local"} window ${host ? "hides" : "shows"} what acts on this computer`, async ({ page, browser }) => {
    const there = host ? 0 : 1;
    await page.addInitScript((host) => { window.machineView = { host, recent: [], connecting: false, lost: "", question: "" }; }, host);

    await page.goto("/tests/settings.html");
    await page.getByRole("tab", { name: "Advanced" }).click();
    await expect(page.getByRole("textbox", { name: "Launch overrides" })).toBeVisible();
    await expect(page.getByRole("button", { name: "Open config.json" })).toHaveCount(there);
    await expect(page.getByRole("button", { name: "Install Linear integration" })).toHaveCount(there);
    await page.getByRole("tab", { name: "Agents" }).click();
    await page.getByRole("button", { name: "Add Claude Code profile" }).click();
    await expect(page.getByRole("textbox", { name: "Profile name" })).toBeVisible();
    await expect(page.getByRole("button", { name: "Choose…" })).toHaveCount(there);

    await page.goto("/tests/session-rail.html");
    await page.locator(".row").first().locator(".sticker").click({ button: "right" });
    await expect(page.getByRole("button", { name: "Reload" })).toBeVisible();
    await expect(page.getByRole("button", { name: "Reveal in Finder" })).toHaveCount(there);

    const mac = await browser.newContext({ userAgent: "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)", baseURL: new URL(page.url()).origin });
    const gallery = await mac.newPage();
    await gallery.addInitScript((host) => { window.machineView = { host, recent: [], connecting: false, lost: "", question: "" }; }, host);
    await gallery.goto("/tests/assets.html");
    await gallery.locator(".asset-strip button").first().click({ button: "right" });
    await expect(gallery.locator(".anchor .item .label")).toHaveText(host ? ["Copy Path"] : ["Copy", "Copy Path", "Reveal"]);
    await mac.close();

    await page.goto("/tests/firstrun.html");
    const advance = () => page.locator(".layer").press("Enter");
    for (let i = 0; i < 3; i++) await advance();
    await page.getByPlaceholder("Add an org or username…").fill("acme");
    await page.keyboard.press("Enter");
    for (const asked of ["Where should sessions live?", "Where should thoughts go?"]) {
      await advance();
      await expect(page.locator("h1")).toHaveText(asked);
      await expect(page.locator(".dialog input").first()).toBeVisible();
      await expect(page.getByRole("button", { name: "Choose…" })).toHaveCount(there);
    }

    await open(page, { host }, { identity: "Octopus", mode: "RPI", terminal: "term-1", root: "/sessions/octopus" });
    await page.getByRole("button", { name: /Octopus/ }).click();
    await expect(page.locator(".menu").getByText("Copy workspace path")).toBeVisible();
    await expect(page.locator(".menu").getByText("Open workspace in Finder")).toHaveCount(there);
  });
}

// Catches a host's dev server opened as if it ran here.
test("a localhost link opens locally, and copies its ssh command in a host's window", async ({ page }) => {
  const follow = async (url) => {
    await page.evaluate((url) => { window.shell.updateStatus({ available: true, latest: "2.0.0", url }); }, url);
    await page.getByRole("button", { name: "Update to 2.0.0" }).click();
  };
  const opened = () => page.evaluate(() => window.openedURLs ?? []);
  await open(page);
  await follow("http://localhost:3000/docs");
  await expect.poll(opened).toEqual(["http://localhost:3000/docs"]);
  await page.evaluate(() => window.shell.machine({ host: "forge" }));
  await follow("http://127.0.0.1:3000/docs");
  await expect(page.getByRole("status").filter({ hasText: "That link is on forge" })).toBeVisible();
  expect(await page.evaluate(() => window.clipboardText)).toBe("ssh -N -L 3000:localhost:3000 forge");
  await follow("https://example.com/");
  await expect.poll(opened).toEqual(["http://localhost:3000/docs", "https://example.com/"]);
});

const HOST_KEY = "The authenticity of host 'forge (<no hostip for proxy command>)' can't be established.\nED25519 key fingerprint is SHA256:abc.\nAre you sure you want to continue connecting (yes/no/[fingerprint])? ";
const PASSPHRASE = "Enter passphrase for key '/home/you/.ssh/id_ed25519': ";

// Catches an answer sent without the user meaning it, a passphrase on show or
// left in the box, and a question in only one of the two places it can be asked.
for (const where of ["the dialog", "the lost-link screen"]) {
  test(`ssh asks its questions in ${where}`, async ({ page }) => {
    const lost = where !== "the dialog";
    await open(page, lost ? { host: "forge", lost: "Permission denied (publickey)." } : {});
    if (!lost) {
      await button(page, "This computer").click();
      await page.keyboard.type("forge");
      await page.keyboard.press("Enter");
    }
    const asked = page.getByRole("group", { name: "ssh asks" });
    const answers = () => page.evaluate(() => window.shell.answers());
    await page.evaluate((question) => window.shell.machine({ question }), HOST_KEY);
    await expect(asked).toContainText("SHA256:abc");
    await expect(asked.getByLabel("Answer")).toHaveCount(0);
    await page.keyboard.press("Enter");
    expect(await answers()).toEqual([]);
    await asked.getByRole("button", { name: "Trust" }).click();
    await expect(asked).toHaveCount(0);

    await page.evaluate((question) => window.shell.machine({ question }), PASSPHRASE);
    await expect(asked.getByLabel("Answer")).toHaveAttribute("type", "password");
    await expect(asked.getByLabel("Answer")).toBeFocused();
    await page.keyboard.type("open sesame");
    await page.keyboard.press("Enter");
    expect(await answers()).toEqual(["yes", "open sesame"]);

    await page.evaluate((question) => window.shell.machine({ question }), PASSPHRASE);
    await expect(asked.getByLabel("Answer")).toHaveValue("");
    await (lost ? asked : dialog(page)).getByRole("button", { name: "Cancel" }).click();
    await expect(asked).toHaveCount(0);
    expect(await page.evaluate(() => window.shell.cancels())).toBe(1);
    expect(await answers()).toHaveLength(2);
    if (!lost) await expect(dialog(page).getByRole("textbox")).toBeFocused();
  });
}

// Catches a late question taking the rest of a host's name as its answer.
test("a question that comes while another host is typed leaves the keyboard alone", async ({ page }) => {
  await open(page, { host: "forge", lost: "Permission denied (publickey)." });
  await page.getByRole("alertdialog").getByRole("button", { name: "Another host…" }).click();
  await page.keyboard.type("v");
  await page.evaluate((question) => window.shell.machine({ question }), PASSPHRASE);
  await page.keyboard.type("m");
  await expect(dialog(page).getByRole("textbox")).toHaveValue("vm");
  await dialog(page).getByRole("button", { name: "Close" }).click();
  await expect(dialog(page)).toHaveCount(0);
  await expect(page.getByRole("group", { name: "ssh asks" })).toBeVisible();
});
