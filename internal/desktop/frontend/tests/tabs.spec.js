import { expect, test } from "@playwright/test";

const PLAN_LAVENDER = "rgb(183, 189, 248)";
const RESEARCH_SKY = "rgb(145, 215, 227)";
const RUNNING_TEAL = "rgb(139, 213, 202)";
const SUCCESS_GREEN = "rgb(166, 218, 149)";

const open = async (page, query = "") => {
  await page.goto("/tests/tabs.html" + query);
  await page.waitForSelector(".tab");
};

const titles = (page) => page.evaluate(() => window.labels().map((tab) => tab.text));

test("tabs render badges, run dots, icons, and Overview's home styling", async ({ page }) => {
  await open(page);

  await expect.poll(() => page.evaluate(() => window.labels())).toEqual([
    { text: "Overview", title: "Overview", badge: "", badgeColour: "" },
    { text: "Shell", title: "Shell", badge: "", badgeColour: "" },
    { text: "Pane smoke test", title: "P002 Pane smoke test", badge: "P002", badgeColour: PLAN_LAVENDER },
    { text: "Pane selection", title: "R001 Pane selection", badge: "R001", badgeColour: RESEARCH_SKY },
    { text: "Findings", title: "Findings", badge: "", badgeColour: "" },
  ]);
  await expect.poll(() => page.evaluate(() => window.dots())).toEqual([
    "", RUNNING_TEAL, "", "", SUCCESS_GREEN,
  ]);

  const findings = page.locator('.tab[title="Findings"]');
  await expect(findings.locator('.select [data-icon="document"]')).toHaveCount(1);
  await expect(page.locator('.tab[title="Shell"] .select [data-icon="document"]')).toHaveCount(0);

  const home = page.locator('.tab[title="Overview"]');
  const style = await home.evaluate((el) => {
    const tab = getComputedStyle(el);
    const label = getComputedStyle(el.querySelector(".label"));
    return {
      grow: tab.flexGrow,
      divider: tab.borderRightWidth,
      caps: label.textTransform,
      tree: Boolean(el.querySelector('.select [data-icon="tree"]')),
      width: el.getBoundingClientRect().width,
    };
  });
  expect(style).toMatchObject({ grow: "0", divider: "3px", caps: "uppercase", tree: true });
  expect(await page.locator('.tab[title="Shell"]').evaluate((el) => getComputedStyle(el).borderRightWidth)).toBe("1px");
  expect(style.width).toBeLessThan(140);
});

test("tabs reorder on drag and close on middle click while Overview stays pinned", async ({ page }) => {
  await open(page);
  const overview = page.locator('.tab[title="Overview"]');
  await expect(overview.getByRole("button", { name: "Close tab" })).toHaveCount(0);
  await expect(overview).toHaveAttribute("draggable", "false");
  await overview.click({ button: "middle" });
  await page.locator(".tab").nth(2).dragTo(overview);
  await expect.poll(() => titles(page)).toEqual(["Overview", "Shell", "Pane smoke test", "Pane selection", "Findings"]);

  await page.locator(".tab").nth(1).dragTo(page.locator(".tab").nth(3));
  await expect.poll(() => titles(page)).toEqual(["Overview", "Pane smoke test", "Pane selection", "Shell", "Findings"]);

  await page.locator(".tab").nth(1).click({ button: "middle" });
  await expect.poll(() => titles(page)).toEqual(["Overview", "Pane selection", "Shell", "Findings"]);
});

test("overflow menu keeps hidden tab ids and run colours", async ({ page }) => {
  await open(page, "?narrow");
  await page.getByRole("button", { name: /more tabs/ }).click();
  await expect.poll(() => page.evaluate(() => window.menuLabels())).toContain("P002 Pane smoke test");
  await expect.poll(() => page.evaluate(() => window.menuDots())).toContain(SUCCESS_GREEN);
});

test("a tab too narrow for a readable label goes to the overflow menu", async ({ page }) => {
  await open(page, "?commands");

  const labels = await page.evaluate(() =>
    [...document.querySelectorAll(".tab:not(.home) .label")].map((label) => ({
      width: label.getBoundingClientRect().width,
      whole: label.scrollWidth <= label.clientWidth,
    })),
  );
  expect(labels).toHaveLength(3);
  for (const label of labels) expect(label.whole || label.width >= 36).toBe(true);
  await expect(page.getByRole("button", { name: /^2 more tabs/ })).toBeVisible();
  const widest = await page.evaluate(() =>
    Math.max(...[...document.querySelectorAll(".tab:not(.home)")].map((tab) => tab.getBoundingClientRect().width)),
  );
  expect(widest).toBeLessThanOrEqual(160);
});
