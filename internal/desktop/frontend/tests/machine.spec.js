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
