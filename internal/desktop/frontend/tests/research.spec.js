import { expect, test } from "@playwright/test";

const LOADER = "How does the loader stamp a skill?";
const KIND = "Where does the kind come from?";
const OPEN = "Open Questions";

const open = async (page, query = "") => {
  await page.goto("/tests/research.html" + query);
  await page.waitForSelector(".item, .markdown", { state: "attached" });
};

const opened = (page) => page.evaluate(() => window.opened());
const marked = (page) => page.evaluate(() => window.markedLines());
const row = (page, name) => page.locator(`.item[data-item="${name}"]`);

test("summary is pinned, questions toggle by click/keyboard/bulk, blocks render, and hidden headings stay clipped", async ({ page }) => {
  await page.setViewportSize({ width: 900, height: 400 });
  await open(page);

  await expect(page.locator(".pinned")).toContainText("What it all came to");
  expect(await page.evaluate(() => window.items())).toEqual([
    { name: LOADER, open: false },
    { name: KIND, open: false },
    { name: OPEN, open: false },
  ]);
  expect(await page.evaluate(() => window.counter())).toBe("3 sections");
  await expect(page.locator(".items")).not.toContainText("Summary");
  await expect(page.locator(".footer")).toBeVisible();
  await expect(page.locator(".bar, .pip, .dot")).toHaveCount(0);
  await expect.poll(() => page.evaluate(() => window.drawnItems())).toEqual([]);

  await row(page, KIND).locator("summary").click();
  await expect.poll(() => opened(page)).toEqual([KIND]);
  await expect(row(page, KIND)).toContainText("From the path segment");
  await expect.poll(() => page.evaluate(() => window.drawnItems())).toEqual([KIND]);

  await row(page, LOADER).locator("summary").click();
  await expect.poll(() => opened(page)).toEqual([LOADER, KIND]);

  const summary = row(page, KIND).locator("summary");
  await summary.focus();
  await page.keyboard.press("Enter");
  await expect.poll(() => opened(page)).toEqual([LOADER]);
  await page.keyboard.press("Space");
  await expect.poll(() => opened(page)).toEqual([LOADER, KIND]);

  await page.getByRole("button", { name: "Expand all" }).click();
  await expect.poll(() => opened(page)).toEqual([LOADER, KIND, OPEN]);
  await expect(row(page, LOADER).locator("pre")).toContainText("func main()");
  await expect(row(page, KIND).locator("table tbody tr")).toHaveCount(1);
  await expect(row(page, KIND).locator("table")).toContainText("right");

  // Regression: an unpositioned scroller lets hidden .lifted headings escape its clip and grow the document.
  const state = await page.evaluate(() => {
    const el = document.scrollingElement;
    const lifted = [...document.querySelectorAll(".lifted")];
    return {
      count: lifted.length,
      allInSheet: lifted.map((box) => box.offsetParent?.className ?? null),
      overflow: el.scrollHeight - el.clientHeight,
    };
  });
  expect(state.count).toBeGreaterThan(0);
  expect(state.allInSheet.every((c) => c?.startsWith("sheet"))).toBe(true);
  expect(state.overflow).toBe(0);

  await page.getByRole("button", { name: "Collapse all" }).click();
  await expect.poll(() => opened(page)).toEqual([]);
});

test("document view preserves accordion state, names research once per view, and pushed edits keep open questions", async ({ page }) => {
  await open(page);
  await expect(page.locator(".head")).not.toContainText("The fixture research");
  await expect(page.locator("h1", { hasText: "The fixture research" })).toHaveCount(1);

  await row(page, KIND).locator("summary").click();
  await expect.poll(() => opened(page)).toEqual([KIND]);

  await page.getByRole("button", { name: "Document", exact: true }).click();
  await expect.poll(() => page.evaluate(() => window.mode())).toBe("Document");
  await expect(page.locator(".reading h1").first()).toHaveText("The fixture research");
  await expect(page.locator("h1", { hasText: "The fixture research" })).toHaveCount(1);
  await expect(page.locator(".reading h2").first()).toHaveText("Summary");
  await expect(page.locator(".reading")).toContainText("Nothing outstanding.");
  await expect(page.locator(".reading")).not.toContainText("## Open Questions");
  await expect(page.locator(".reading pre")).toContainText("func main()");
  await expect(page.locator(".item")).toHaveCount(0);

  await page.getByRole("button", { name: "Research", exact: true }).click();
  await expect.poll(() => page.evaluate(() => window.mode())).toBe("Research");
  await expect.poll(() => opened(page)).toEqual([KIND]);

  await row(page, LOADER).locator("summary").click();
  await page.evaluate(() => window.pushEdited());
  await expect(row(page, LOADER)).toContainText("It now walks the folder");
  await expect.poll(() => opened(page)).toEqual([LOADER, KIND]);
  expect(await page.evaluate(() => window.errors)).toEqual([]);
});

test("source line spans open only their containing question and mark lines within it", async ({ page }) => {
  await open(page, "?line=15&to=15");
  await expect.poll(() => opened(page)).toEqual([LOADER]);
  await expect.poll(() => marked(page)).toEqual([15]);
  await expect.poll(() => page.evaluate(() => window.reports.at(-1))).toMatchObject({ available: true, selected: true });

  await open(page, "?line=15&to=23");
  await expect.poll(() => opened(page)).toEqual([LOADER]);
  await expect.poll(() => marked(page)).toEqual([15, 17]);

  await open(page, "?line=7");
  expect(await opened(page)).toEqual([]);
  await expect.poll(() => marked(page)).toEqual([7]);
});

test("plain markdown fallback and unanswered questions brief render cleanly", async ({ page }) => {
  await open(page, "?plain=true");
  await expect(page.locator(".item")).toHaveCount(0);
  await expect(page.locator(".markdown")).toContainText("No headings open anything here.");
  expect(await page.evaluate(() => window.errors)).toEqual([]);

  await open(page, "?unanswered=true");
  await expect(page.locator(".pinned")).toContainText("What is being looked at");
  expect(await page.evaluate(() => window.items())).toEqual([
    { name: LOADER, open: false },
    { name: KIND, open: false },
    { name: OPEN, open: false },
  ]);
  expect(await page.evaluate(() => window.counter())).toBe("3 sections");
  await row(page, LOADER).locator("summary").click();
  await expect(row(page, LOADER).locator("blockquote")).toContainText("prompts/loader.go");
});
