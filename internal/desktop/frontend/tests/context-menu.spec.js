import { expect, test } from "@playwright/test";

const menu = (page) => page.locator(".anchor");
const item = (page, label) => menu(page).getByRole("button", { name: label, exact: true });
const labels = (page) => menu(page).getByRole("button").allInnerTexts();
const defaults = (page) => page.evaluate(() => window.defaults);

test.beforeEach(async ({ page }) => {
  await page.goto("/tests/context-menu.html");
  await page.waitForFunction(() => Boolean(window.defaults));
});

test("right clicks prevent webview menu, stay clamped on resize, and dismiss on Escape or outside click", async ({ page }) => {
  for (const id of ["#field", "#prose", "#link", "#chrome", "#terminal", "#claimed"]) {
    await page.locator(id).click({ button: "right" });
    if (id === "#chrome" || id === "#claimed") await expect(menu(page)).toHaveCount(0);
    await page.keyboard.press("Escape");
  }
  expect(await defaults(page)).toEqual({ prevented: 6, allowed: 0 });

  await page.locator("#field").click({ button: "right" });
  await expect(menu(page)).toHaveCount(1);
  await page.mouse.click(600, 420);
  await expect(menu(page)).toHaveCount(0);

  await page.setViewportSize({ width: 640, height: 480 });
  await page.addStyleTag({ content: ":root { --ui-scale: 1.6; } .menu .item { padding-top: 18px; padding-bottom: 18px; }" });
  await page.locator("#field").evaluate((element) => element.dispatchEvent(new MouseEvent("contextmenu", {
    clientX: 635, clientY: 475, bubbles: true, cancelable: true,
  })));
  const inside = () => page.locator(".menu").evaluate((element) => {
    const box = element.getBoundingClientRect();
    return box.left >= 0 && box.top >= 0 && box.right <= innerWidth && box.bottom <= innerHeight;
  });
  await expect.poll(inside).toBe(true);
  await page.setViewportSize({ width: 540, height: 420 });
  await expect.poll(inside).toBe(true);
});

// Breaks if the inspect switch stops handing the click back to the webview.
test("the inspect switch leaves every right click to the webview", async ({ page }) => {
  await page.goto("/tests/context-menu.html?inspect");
  await page.waitForFunction(() => Boolean(window.defaults));
  for (const id of ["#field", "#prose", "#terminal"]) {
    await page.locator(id).click({ button: "right" });
  }
  await expect(menu(page)).toHaveCount(0);
  expect(await defaults(page)).toEqual({ prevented: 0, allowed: 3 });
});

test("fields and prose enable clipboard actions based on selection", async ({ page }) => {
  await page.locator("#field").fill("typed text");
  await page.locator("#field").click({ button: "right" });
  await expect(item(page, "Cut")).toBeDisabled();
  await expect(item(page, "Copy")).toBeDisabled();
  await expect(item(page, "Paste")).toBeEnabled();
  await page.keyboard.press("Escape");

  await page.locator("#field").selectText();
  await page.locator("#field").click({ button: "right" });
  expect(await labels(page)).toEqual(["Cut", "Copy", "Paste", "Select All"]);
  await item(page, "Cut").click();
  await expect(menu(page)).toHaveCount(0);
  await expect(page.locator("#field")).toHaveValue("");
  expect(await page.evaluate(() => window.clipboardText)).toBe("typed text");
  await expect(page.locator("#field")).toBeFocused();

  await page.locator("#field").click({ button: "right" });
  await item(page, "Paste").click();
  await expect(page.locator("#field")).toHaveValue("typed text");

  await page.locator("#prose").click({ button: "right" });
  await expect(menu(page)).toHaveCount(0);
  await page.evaluate(() => window.getSelection().selectAllChildren(document.querySelector("#prose")));
  await page.locator("#prose").click({ button: "right" });
  expect(await labels(page)).toEqual(["Copy"]);
  await item(page, "Copy").click();
  expect(await page.evaluate(() => window.clipboardText)).toBe("Some prose to select.");
});

test("a terminal copies its selection and pastes into the process", async ({ page }) => {
  await page.locator("#terminal").click({ button: "right" });
  expect(await labels(page)).toEqual(["Copy", "Paste", "Select All"]);
  await expect(item(page, "Copy")).toBeDisabled();

  await item(page, "Select All").click();
  await expect.poll(() => page.evaluate(() => window.terminalSelection().trim())).toBe("output");

  await page.locator("#terminal").click({ button: "right" });
  await item(page, "Copy").click();
  await expect.poll(() => page.evaluate(() => window.clipboardText.trim())).toBe("output");

  await page.evaluate(() => (window.clipboardText = "from the clipboard"));
  await page.locator("#terminal").click({ button: "right" });
  await item(page, "Paste").click();
  await expect.poll(() => page.evaluate(() => window.written.join(""))).toContain("from the clipboard");
});

// Relative document links must read the authored href and open in the pane rather than the OS browser.
test("external, relative document, and orphan links offer the right open and copy actions", async ({ page }) => {
  await page.evaluate(() => {
    window.calls = [];
    window.wailsCall = (name, ...args) => window.calls.push([name, ...args]);
  });

  await page.locator("#doc-link").click({ button: "right" });
  expect(await labels(page)).toEqual(["Open Link", "Copy Link"]);
  await item(page, "Open Link").click();
  await expect.poll(() => page.evaluate(() => window.calls)).toEqual([
    ["github.com/kieranajp/qrouton/internal/desktop.Windows.OpenDocument", "notes/child.md"],
  ]);
  expect(await page.evaluate(() => window.openedURL)).toBeUndefined();

  await page.locator("#orphan-link").click({ button: "right" });
  expect(await labels(page)).toEqual(["Copy Link"]);
  await item(page, "Copy Link").click();
  expect(await page.evaluate(() => window.clipboardText)).toBe("child.md");

  await page.locator("#link").click({ button: "right" });
  expect(await labels(page)).toEqual(["Open Link", "Copy Link"]);
  await item(page, "Copy Link").click();
  expect(await page.evaluate(() => window.clipboardText)).toBe("https://example.com/doc");
  await page.locator("#link").click({ button: "right" });
  await item(page, "Open Link").click();
  expect(await page.evaluate(() => window.openedURL)).toBe("https://example.com/doc");
});
