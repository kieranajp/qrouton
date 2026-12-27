import { expect, test } from "@playwright/test";

const latest = (page) => page.evaluate(() => window.reports.at(-1));
const waitForReport = (page, count) =>
  page.waitForFunction((minimum) => window.reports.length >= minimum, count);

test("viewport measures multiline blocks, edges, gaps, merged nested intervals, hidden roots, and inactive state", async ({ page }) => {
  await page.goto("/tests/viewport.html");
  await expect.poll(() => latest(page)).toMatchObject({
    available: true, selected: true, intervals: expect.arrayContaining([{ line: 3, to: 5 }]),
  });

  await page.evaluate(() => window.scrollToTargetEdges());
  await expect.poll(() => latest(page)).toEqual({
    seq: expect.any(Number), available: true, selected: true,
    intervals: [{ line: 3, to: 5 }, { line: 8, to: 8 }],
  });

  await page.evaluate(() => window.scrollToGap());
  await expect.poll(() => latest(page)).toEqual({
    seq: expect.any(Number), available: true, selected: true, intervals: [],
  });

  await page.evaluate(() => window.scrollToNested());
  await expect.poll(() => latest(page)).toEqual({
    seq: expect.any(Number), available: true, selected: true, intervals: [{ line: 20, to: 24 }],
  });

  await page.evaluate(() => window.setSelected(false));
  await expect.poll(() => latest(page)).toEqual({
    seq: expect.any(Number), available: false, selected: false, intervals: [],
  });

  await page.evaluate(() => window.setSelected(true));
  await page.locator("#root").evaluate((root) => (root.style.display = "none"));
  await page.evaluate(() => window.measure());
  await expect.poll(() => latest(page)).toEqual({
    seq: expect.any(Number), available: false, selected: true, intervals: [],
  });
});

test("hidden/unselected mounts reveal on activation, and reactivation keeps manual scroll position", async ({ page }) => {
  await page.goto("/tests/viewport.html?hidden=true&selected=false");
  await waitForReport(page, 1);
  await expect.poll(() => latest(page)).toMatchObject({ available: false, selected: false });
  await page.evaluate(() => window.activate());
  await expect.poll(() => page.evaluate(() => window.reveals)).toBe(1);
  await expect.poll(() => latest(page)).toMatchObject({
    available: true, selected: true, intervals: expect.arrayContaining([{ line: 3, to: 5 }]),
  });

  await page.evaluate(() => window.scrollAway());
  const scrolled = await page.evaluate(() => window.scrollTop_());
  expect(scrolled).toBeGreaterThan(0);
  await page.evaluate(() => window.deactivate());
  await page.evaluate(() => window.activate());
  await expect.poll(() => latest(page)).toMatchObject({ available: true, selected: true });
  expect(await page.evaluate(() => window.reveals)).toBe(1);
  expect(await page.evaluate(() => window.scrollTop_())).toBe(scrolled);

  await page.goto("/tests/viewport.html?selected=false");
  await waitForReport(page, 1);
  await page.evaluate(() => window.setSelected(true));
  await expect.poll(() => page.evaluate(() => window.reveals)).toBe(1);
  await expect.poll(() => latest(page)).toMatchObject({
    available: true, selected: true, intervals: expect.arrayContaining([{ line: 3, to: 5 }]),
  });
});

test("reflow recovers displaced target once, resize respects manual scroll, and deactivation cancels stale work", async ({ page }) => {
  await page.goto("/tests/viewport.html");
  await expect.poll(() => page.evaluate(() => window.reveals)).toBe(1);
  await page.waitForTimeout(50);
  await page.evaluate(() => window.moveTargetWithReflow());
  await expect.poll(() => page.evaluate(() => window.reveals)).toBe(2);
  await page.waitForTimeout(50);
  expect(await page.evaluate(() => window.reveals)).toBe(2);

  await page.evaluate(() => window.scrollToNested());
  await expect.poll(() => latest(page)).toMatchObject({ intervals: [{ line: 20, to: 24 }] });
  await page.evaluate(() => window.resizeAfterScroll());
  await page.waitForTimeout(50);
  expect(await page.evaluate(() => window.reveals)).toBe(2);
  await expect.poll(() => latest(page)).not.toMatchObject({ intervals: expect.arrayContaining([{ line: 3, to: 5 }]) });

  const before = await page.evaluate(() => ({ reports: window.reports.length, reveals: window.reveals }));
  await page.evaluate(() => {
    window.setSelected(false);
    window.setSelected(true);
    window.setSelected(false);
  });
  await expect.poll(() => latest(page)).toMatchObject({ available: false, selected: false, intervals: [] });
  await page.waitForTimeout(50);
  expect(await page.evaluate(() => window.reveals)).toBe(before.reveals);
  expect(await page.evaluate(() => window.reports.length)).toBe(before.reports + 1);
});

test("swapping in a diagram updates surrounding intervals while zooming and panning report nothing", async ({ page }) => {
  await page.goto("/tests/viewport.html");
  await waitForReport(page, 1);
  await page.evaluate(() => window.scrollToDiagram());
  await page.waitForFunction(() => window.reports.at(-1)?.intervals?.[0]?.line === 30);
  await expect.poll(() => latest(page)).toMatchObject({
    available: true, intervals: [{ line: 30, to: 30 }, { line: 32, to: 35 }, { line: 37, to: 37 }],
  });

  const code = await page.evaluate(() => window.diagramHeight());
  await page.evaluate(() => window.drawDiagram());
  await expect.poll(() => page.evaluate(() => window.diagramHeight())).toBeGreaterThan(code);
  await expect.poll(() => latest(page)).toMatchObject({
    available: true, intervals: [{ line: 30, to: 30 }, { line: 32, to: 35 }],
  });
  await page.waitForTimeout(60);

  const state = () => page.evaluate(() => ({
    reports: window.reports.length,
    last: JSON.stringify(window.reports.at(-1)),
    box: window.diagramBox(),
    transform: window.diagramTransform(),
    scrollTop: document.querySelector("#root").scrollTop,
  }));
  const before = await state();

  const stage = await page.evaluate(() => window.stageBox());
  await page.mouse.move(stage.x + stage.width / 2, stage.y + 30);
  await page.keyboard.down("Control");
  await page.mouse.wheel(0, -300);
  await page.keyboard.up("Control");
  await page.evaluate(() => window.settled());
  await page.waitForTimeout(60);

  const zoomed = await state();
  expect(zoomed.transform).not.toBe(before.transform);
  expect(zoomed.scrollTop).toBe(before.scrollTop);
  expect(zoomed.box).toEqual(before.box);
  expect(zoomed.reports).toBe(before.reports);
  expect(zoomed.last).toBe(before.last);

  await page.evaluate(() => window.scrollPastDiagram());
  await expect.poll(() => latest(page)).toMatchObject({
    available: true, intervals: [{ line: 32, to: 35 }, { line: 37, to: 37 }],
  });
});
