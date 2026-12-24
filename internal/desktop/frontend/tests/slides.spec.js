import { expect, test } from "@playwright/test";

const open = async (page, query = "") => {
  await page.goto(`/tests/slides.html${query}`);
  await page.locator(".card").first().waitFor();
};

test("cards keep 16:9, ascending spans, unscaled numbers, fixed frame heights under notes, contrast, and rescale on narrow", async ({ page }) => {
  await open(page);
  const cards = await page.evaluate(() => window.cards());
  expect(cards).toHaveLength(7);
  const lines = cards.map((card) => card.line);
  expect(lines[0]).toBe(4);
  expect(lines).toEqual([...lines].sort((a, b) => a - b));
  for (const card of cards) {
    expect(card.frame.width / card.frame.height).toBeCloseTo(16 / 9, 2);
    expect(card.lineEnd).toBeGreaterThanOrEqual(card.line);
  }
  expect(cards[0].notes).toBeGreaterThan(0);
  expect(cards[1].notes).toBe(0);
  expect(cards[2].notes).toBeGreaterThan(cards[0].notes);
  expect(cards[2].frame.height).toBeCloseTo(cards[1].frame.height, 1);

  const info = await page.evaluate(() => {
    const deck = document.querySelector(".deck");
    const frame = document.querySelectorAll(".frame")[1];
    const section = frame.querySelector(".marpit section");
    return {
      paneGround: getComputedStyle(deck).backgroundColor,
      slideBackground: getComputedStyle(section).backgroundColor,
      outlineWidth: getComputedStyle(frame).outlineWidth,
      outlineColor: getComputedStyle(frame).outlineColor,
    };
  });
  expect(info.slideBackground).not.toBe(info.paneGround);
  expect(info.outlineWidth).not.toBe("0px");
  expect(info.outlineColor).not.toBe(info.slideBackground);
  expect(info.outlineColor).not.toBe(info.paneGround);

  const labels = page.locator(".card > .slide-number");
  await expect(labels).toHaveText(Array.from({ length: 7 }, (_, i) => `Slide ${i + 1}`));
  await expect(page.locator(".marpit .slide-number, .slide-number[data-line]")).toHaveCount(0);

  const geometry = () => page.locator(".card").evaluateAll((items) => items.map((card) => {
    const label = card.querySelector(".slide-number").getBoundingClientRect();
    const frame = card.querySelector(".frame").getBoundingClientRect();
    const notes = card.querySelector(".notes")?.getBoundingClientRect();
    return { labelHeight: label.height, labelWidth: label.width, above: label.bottom <= frame.top, notesBelow: !notes || notes.top >= frame.bottom, aspect: frame.width / frame.height };
  }));
  const wide = await geometry();
  const wideScale = await page.evaluate(() => window.slideScale());

  await page.evaluate(() => window.narrow());
  await page.waitForFunction((before) => window.slideScale() < before, wideScale);
  const narrowCards = await page.evaluate(() => window.cards());
  expect(narrowCards[0].frame.width / narrowCards[0].frame.height).toBeCloseTo(16 / 9, 2);
  const scale = await page.evaluate(() => {
    const slide = document.querySelector(".card .marpit");
    return { width: slide.getBoundingClientRect().width, declared: slide.offsetWidth };
  });
  expect(scale.declared).toBe(1280);
  expect(scale.width).toBeCloseTo(narrowCards[0].frame.width, 0);

  await page.setViewportSize({ width: 400, height: 700 });
  const narrow = await geometry();
  for (let i = 0; i < narrow.length; i++) {
    expect(narrow[i].labelHeight).toBe(wide[i].labelHeight);
    expect(narrow[i].labelWidth).toBeGreaterThan(0);
    expect(narrow[i].above).toBe(true);
    expect(narrow[i].notesBelow).toBe(true);
    expect(narrow[i].aspect).toBeCloseTo(16 / 9, 2);
  }
});

test("scroll, footer pips/arrows, shortening, single slide, and headingDivider decks update counter cleanly", async ({ page }) => {
  await page.setViewportSize({ width: 900, height: 700 });
  await open(page);
  await expect(page.locator(".counter")).toHaveText("Slide 1 of 7");
  await expect(page.locator(".footer .pip")).toHaveCount(7);
  await expect(page.locator('.pip[aria-current="true"]')).toHaveCount(1);
  await expect(page.locator(".source .counter")).toHaveCount(0);
  await expect(page.locator(".source button", { hasText: "Present" })).toHaveCount(0);
  const previous = page.getByRole("button", { name: "Previous slide" });
  const next = page.getByRole("button", { name: "Next slide" });
  await expect(previous).toBeDisabled();
  await expect(next).toBeEnabled();

  await page.evaluate(() => document.querySelectorAll(".card")[3].scrollIntoView({ block: "start" }));
  await expect(page.locator(".counter")).toHaveText("Slide 4 of 7");
  await expect(page.getByRole("button", { name: "Slide 4", exact: true })).toHaveAttribute("aria-current", "true");

  await next.click();
  await expect(page.locator(".counter")).toHaveText("Slide 5 of 7");
  await previous.click();
  await expect(page.locator(".counter")).toHaveText("Slide 4 of 7");

  await page.evaluate(() => { window.scroller().scrollTop = window.scroller().scrollHeight; });
  await expect(page.locator(".card").nth(5)).toBeInViewport();
  await expect(page.locator(".counter")).toHaveText("Slide 7 of 7");
  await expect(next).toBeDisabled();
  await expect(previous).toBeEnabled();

  await page.evaluate(() => window.shorten());
  await expect(page.locator(".card")).toHaveCount(2);
  await expect(page.locator(".pip")).toHaveCount(2);
  await expect(page.locator(".counter")).toHaveText("Slide 2 of 2");
  await expect(next).toBeDisabled();
  await page.getByRole("button", { name: "Present", exact: true }).click();
  await expect(page.locator(".present-counter")).toHaveText("2 / 2");
  await page.keyboard.press("Escape");

  await page.evaluate(() => window.pushDeck("# Only slide\n"));
  await expect(page.locator(".counter")).toHaveText("Slide 1 of 1");
  await expect(previous).toBeDisabled();
  await expect(next).toBeDisabled();

  await page.evaluate(() => window.pushDeck("---\nmarp: true\nheadingDivider: 2\n---\n\n## First\n\n## Second\n\n## Third\n"));
  await expect(page.locator(".card")).toHaveCount(3);
  await expect(page.locator(".card").nth(1)).not.toHaveAttribute("data-line");
  await page.getByRole("button", { name: "Slide 2", exact: true }).click();
  await expect(page.locator(".counter")).toHaveText("Slide 2 of 3");
  await page.evaluate(() => document.querySelectorAll(".card")[2].scrollIntoView({ block: "start" }));
  await expect(page.locator(".counter")).toHaveText("Slide 3 of 3");
});

test("requested lines reveal and mark their card, then yield to manual scroll", async ({ page }) => {
  await page.setViewportSize({ width: 900, height: 700 });
  await open(page, "?line=39&to=39");
  expect(await page.evaluate(() => [...document.querySelectorAll(".card.marked")].map((card) => Number(card.dataset.line)))).toEqual([38]);
  await expect(page.locator(".card.marked")).toBeInViewport();
  await expect(page.locator(".footer .counter")).toHaveText("Slide 7 of 7");
  await expect(page.locator(".footer [data-line]")).toHaveCount(0);

  await open(page, "?line=13&to=13");
  await expect(page.locator(".counter")).toHaveText("Slide 2 of 7");
  await page.evaluate(() => { window.scroller().scrollTop = 0; });
  await expect(page.locator(".counter")).toHaveText("Slide 1 of 7");
});

test("footer stays fixed with one row of pips across wide, narrow, and independently narrowed panes", async ({ page }) => {
  for (const setup of [
    async () => { await page.setViewportSize({ width: 900, height: 700 }); await open(page); },
    async () => { await page.setViewportSize({ width: 400, height: 700 }); await open(page); },
    async () => { await page.setViewportSize({ width: 900, height: 700 }); await open(page); await page.evaluate(() => window.narrow()); },
  ]) {
    await setup();
    const before = await page.evaluate(() => window.footerShape());
    expect(before).toMatchObject({ gap: 0, left: 0, outerScroll: 0, outerOverflows: false, innerOverflows: true, pipRows: 1, controlsFit: true });
    expect(before.width).toBe(before.paneWidth);
    expect(before.scrollerBottom).toBe(before.footerTop);
    await page.getByRole("button", { name: "Slide 7", exact: true }).click();
    await expect(page.locator(".counter")).toHaveText("Slide 7 of 7");
    expect(await page.evaluate(() => window.footerShape())).toEqual(before);
  }
});

test("find reveals slides and long-note endings through the reader scroller", async ({ page }) => {
  await open(page);
  await page.keyboard.press("Control+f");
  const field = page.getByLabel("Find in document");
  await field.fill("Body copy on the seventh");
  await expect(page.locator("mark[data-document-find].current")).toBeInViewport();
  await expect(page.locator(".counter")).toHaveText("Slide 7 of 7");
  expect(await page.evaluate(() => window.footerShape())).toMatchObject({ outerScroll: 0, gap: 0 });
  await page.evaluate(() => { window.scroller().scrollTop = 0; });
  await expect(page.locator(".counter")).toHaveText("Slide 1 of 7");
  await field.press("Escape");
  await expect(page.locator(".preview")).toBeFocused();

  await page.evaluate(() => window.pushDeck(`# First\n\n---\n\n## Notes\n\n<!-- ${"Long notes. ".repeat(800)} unique ending -->\n\n---\n\n# Last\n`));
  await page.keyboard.press("Control+f");
  await page.getByLabel("Find in document").fill("unique ending");
  await expect(page.locator(".counter")).toHaveText("Slide 2 of 3");
  await expect(page.locator("mark[data-document-find].current")).toBeInViewport();
});

test("relative media resolves over asset route and d2 fences wait, draw fitted without pan/zoom, or fail cleanly", async ({ page }) => {
  await open(page);
  await page.evaluate(() =>
    window.pushDeck('<img src="./shot.png">\n<video src="./clip.mp4"></video>\n\n![](../shared/plate.png)\n'),
  );
  await page.locator(".card video").waitFor({ state: "attached" });
  expect(await page.evaluate(() =>
    [...document.querySelectorAll(".card section img, .card section video")].map((el) => el.getAttribute("src")),
  )).toEqual(["/deck/tok/shot.png", "/deck/tok/clip.mp4", "/deck/tok/../shared/plate.png"]);

  await page.evaluate(() => window.pushDiagramDeck());
  await page.locator(".card pre[data-line]").waitFor();
  expect(await page.evaluate(() => window.diagram())).toMatchObject({ line: "7", lineEnd: "9", pending: true, code: true });

  const drawn = await page.evaluate(() => (window.drawDiagram(), window.diagram()));
  expect(drawn).toMatchObject({ drawn: true, pending: false, code: false, staged: false, zoomable: false, controls: 0, styleWidth: "" });
  expect(drawn.width).toBeGreaterThan(0);
  expect(drawn.width).toBeLessThanOrEqual(drawn.slideWidth);
  expect(drawn.height).toBeLessThanOrEqual(drawn.slideHeight);
  expect(drawn.viewBox).toContain(drawn.attrWidth);

  const failed = await page.evaluate(() => (window.failDiagram("5:1: <b> is not a shape"), window.diagram()));
  expect(failed).toMatchObject({ failed: true, pending: false, error: "5:1: <b> is not a shape" });
});
