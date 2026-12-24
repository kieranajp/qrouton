import { expect, test } from "@playwright/test";

const RUNNING = "rgb(139, 213, 202)";
const ACTION = "rgb(138, 173, 244)";

const open = async (page, query = "") => {
  await page.goto("/tests/plan.html" + query);
  await page.waitForSelector("[data-screen], .markdown", { state: "attached" });
};

const shown = (page) => page.evaluate(() => window.shown());
const follow = (page) => page.getByRole("checkbox", { name: "Follow" });
const marked = (page) => page.evaluate(() => window.markedLines());
const bar = (page) => page.evaluate(() => window.bar());

test("overview counters, keyboard/pip/arrow navigation, Document toggle, single title, and positioned hidden headings", async ({ page }) => {
  await open(page);
  await expect.poll(() => shown(page)).toEqual(["overview"]);
  await expect.poll(() => page.evaluate(() => window.drawnScreens())).toEqual(["overview"]);
  expect(await page.evaluate(() => window.counters())).toEqual([
    "1 Groundwork 2/2",
    "2 The middle 1/2",
    "3 The end 0/1",
  ]);
  await expect(page.locator(".head")).not.toContainText("The fixture plan");
  await expect(page.locator("h1", { hasText: "The fixture plan" })).toHaveCount(1);
  await expect(page.locator('[data-screen="overview"] h1')).toHaveText("The fixture plan");

  const previous = page.locator('button[aria-label="Previous screen"]');
  const next = page.locator('button[aria-label="Next screen"]');
  await expect(page.locator(".counter")).toHaveText("Overview");
  await expect(previous).toBeDisabled();
  await expect(next).toBeEnabled();

  await page.keyboard.press("ArrowRight");
  await expect.poll(() => shown(page)).toEqual(["1"]);
  await expect.poll(() => page.evaluate(() => window.drawnScreens())).toEqual(["1"]);
  await expect(page.locator(".counter")).toHaveText("1 / 3");
  await page.keyboard.press("ArrowLeft");
  await expect.poll(() => shown(page)).toEqual(["overview"]);

  const pip3 = page.locator('.pip[aria-label="Phase 3"]');
  await pip3.click();
  await expect.poll(() => shown(page)).toEqual(["3"]);
  await expect(pip3).toHaveAttribute("aria-current", "true");
  await expect(pip3).toHaveCSS("border-bottom-color", "rgb(138, 173, 244)");
  await expect(page.locator('.pip[aria-label="Phase 1"]')).toHaveCSS("border-bottom-color", "rgba(0, 0, 0, 0)");
  await expect(page.locator(".counter")).toHaveText("3 / 3");
  await expect(next).toBeDisabled();
  await expect(previous).toBeEnabled();

  await previous.click();
  await expect.poll(() => shown(page)).toEqual(["2"]);
  const screen2 = page.locator('[data-screen="2"]');
  await expect(screen2.locator(".markdown:not(.lifted)").first()).toContainText("the deck looks right");
  await expect(screen2.locator(".markdown:not(.lifted)").first()).toContainText("the pips line up");
  await expect(screen2.locator('[data-count="2"]')).toHaveText("1 of 2 met");
  await expect(screen2.locator(".state")).toContainText("Working");
  await expect(screen2.locator(".state .dot")).toHaveCSS("background-color", RUNNING);
  await expect(screen2.locator("pre")).toContainText("func main()");
  await expect(screen2.locator("table tbody tr")).toHaveCount(1);
  await expect(screen2.locator("table")).toContainText("right");

  const hiddenState = await page.evaluate(() => {
    const deck = document.querySelector(".deck");
    const hidden = [...document.querySelectorAll(".lifted, .criteria .markdown h3")];
    return {
      count: hidden.length,
      deck: getComputedStyle(deck).position,
      inside: hidden.every((el) => deck.contains(el) && getComputedStyle(el).position === "absolute"),
    };
  });
  expect(hiddenState.count).toBeGreaterThan(0);
  expect(hiddenState.deck).toBe("relative");
  expect(hiddenState.inside).toBe(true);

  await page.getByRole("button", { name: "Document", exact: true }).click();
  await expect.poll(() => page.evaluate(() => window.mode())).toBe("Document");
  await expect(page.locator(".reading h1").first()).toHaveText("The fixture plan");
  await expect(page.locator("h1", { hasText: "The fixture plan" })).toHaveCount(1);
  await expect(page.locator(".reading h2").first()).toHaveText("Phase 1 — Groundwork");
  await expect(page.locator(".reading")).not.toContainText("## Phase 2");
  await expect(page.locator(".reading pre")).toContainText("func main()");
  await expect(page.locator(".reading input[type=checkbox]").first()).toBeChecked();

  await page.getByRole("button", { name: "Plan", exact: true }).click();
  await expect.poll(() => page.evaluate(() => window.mode())).toBe("Plan");
  await expect.poll(() => shown(page)).toEqual(["2"]);
});

test("source line spans open their phase, clip at phase boundaries, and win over working agents", async ({ page }) => {
  await open(page, "?line=19&to=21");
  await expect.poll(() => shown(page)).toEqual(["2"]);
  await expect.poll(() => marked(page)).toEqual([19, 21]);
  await expect.poll(() => page.evaluate(() => window.reports.at(-1))).toMatchObject({ available: true, selected: true });
  const intervals = await page.evaluate(() => window.reports.at(-1).intervals);
  expect(intervals.length).toBeGreaterThan(0);
  for (const interval of intervals) {
    expect(interval.line).toBeGreaterThanOrEqual(17);
    expect(interval.to).toBeLessThanOrEqual(38);
  }
  await page.keyboard.press("ArrowRight");
  await expect.poll(() => shown(page)).toEqual(["3"]);
  expect(await marked(page)).toEqual([]);

  await open(page, "?line=7");
  await expect.poll(() => shown(page)).toEqual(["overview"]);
  await expect.poll(() => marked(page)).toEqual([7]);

  await open(page, "?line=36&to=41");
  await expect.poll(() => shown(page)).toEqual(["2"]);
  await expect.poll(() => marked(page)).toEqual([36, 37]);

  await open(page, "?line=41");
  await expect.poll(() => shown(page)).toEqual(["3"]);
  await page.evaluate(() => window.emitChrome({ activity: "working" }));
  await expect.poll(() => bar(page)).toMatchObject({ follow: false });
  expect(await shown(page)).toEqual(["3"]);
  expect(await marked(page)).toEqual([41]);
  await follow(page).check();
  await expect.poll(() => shown(page)).toEqual(["2"]);
});

test("plain markdown fallback renders without screens and leaves arrow keys alone", async ({ page }) => {
  await open(page, "?plain=true");
  await expect(page.locator("[data-screen]")).toHaveCount(0);
  await expect(page.locator(".markdown")).toContainText("No headings open anything here.");
  await page.keyboard.press("ArrowRight");
  await expect(page.locator("[data-screen]")).toHaveCount(0);
  expect(await page.evaluate(() => window.errors)).toEqual([]);
});

test("responsive scale, narrow typography, and long section footer truncation", async ({ page }) => {
  await open(page);
  const wide = await page.evaluate(() => window.displays());
  const wideHeading = await page.evaluate(() => window.headingSize());
  await page.setViewportSize({ width: 600, height: 520 });
  const narrowAttr = () => page.evaluate(() => document.documentElement.hasAttribute("data-narrow"));
  await expect.poll(narrowAttr).toBe(false);
  await page.evaluate(() => window.announceScale(150));
  await expect.poll(narrowAttr).toBe(true);
  await page.setViewportSize({ width: 640, height: 520 });
  await expect.poll(narrowAttr).toBe(false);
  await page.evaluate(() => window.announceScale(100));

  await page.setViewportSize({ width: 400, height: 520 });
  const narrow = await page.evaluate(() => window.displays());
  expect(narrow).toHaveLength(wide.length);
  expect(wide.filter((d, i) => d !== "none" && narrow[i] === "none")).toEqual([]);
  expect(await page.evaluate(() => window.headingSize())).toBeLessThanOrEqual(wideHeading);

  const SECTION = "Verification strategy and rollout notes";
  for (const width of [900, 400]) {
    await page.setViewportSize({ width, height: 700 });
    await open(page, "?long=true");
    await page.locator('.pip[aria-label="Phase 3"]').click();
    await expect.poll(() => shown(page)).toEqual(["3"]);
    const phase = await page.evaluate(() => window.footerShape());
    await page.locator(`.pip[aria-label="${SECTION}"]`).click();
    await expect.poll(() => shown(page)).toEqual([SECTION]);
    const section = await page.evaluate(() => window.footerShape());
    expect(section.height).toBe(phase.height);
    expect(section.counterHeight).toBe(phase.counterHeight);
    expect(phase.pipRows).toBe(1);
    expect(section.pipRows).toBe(1);
    expect(section.counterTitle).toBe(SECTION);
  }
  expect((await page.evaluate(() => window.footerShape())).counterClipped).toBe(true);
});

test("live pushes preserve screen, fulfill new epochs, update meters, and support duplicate/suffixed phases", async ({ page }) => {
  await open(page, "?line=19&to=21");
  await expect.poll(() => shown(page)).toEqual(["2"]);
  await page.evaluate(() => window.pushEdited());
  await expect(page.locator('[data-screen="2"]')).toContainText("An edited middle paragraph.");
  await expect.poll(() => shown(page)).toEqual(["2"]);

  await page.keyboard.press("ArrowRight");
  await expect.poll(() => shown(page)).toEqual(["3"]);
  await page.evaluate(() => window.pushFinished());
  await expect(page.locator('[data-count="3"]')).toHaveText("1 of 1 met");
  await expect.poll(() => shown(page)).toEqual(["3"]);

  await open(page, "?line=19");
  await expect.poll(() => shown(page)).toEqual(["2"]);
  await page.evaluate(() => window.pushRequest(41));
  await expect.poll(() => shown(page)).toEqual(["3"]);
  await expect.poll(() => marked(page)).toEqual([41]);

  await page.evaluate(() => window.pushRenumbered());
  await expect.poll(() => page.evaluate(() => window.counters())).toEqual(["1 Groundwork 2/2", "2 The middle 1/2", "1 The end 0/1"]);
  await page.locator('.pip[aria-label="Phase 1"]').last().click();
  await expect.poll(() => page.evaluate(() => window.counter())).toBe("1 / 3");
  await expect.poll(() => page.evaluate(() => window.crumbs())).toContain("Phase 1 of 3");

  await page.evaluate(() => window.pushSuffixed());
  await expect.poll(() => page.evaluate(() => window.counters())).toEqual(["1 Groundwork 2/2", "2 The middle 1/2", "2b The insert 0/1", "3 The end 0/1"]);
  await page.locator('.pip[aria-label="Phase 2b"]').click();
  await expect.poll(() => page.evaluate(() => window.counter())).toBe("2b / 4");
  await expect.poll(() => page.evaluate(() => window.crumbs())).toContain("Phase 2b of 4");
  expect(await page.evaluate(() => window.errors)).toEqual([]);
});

test("scroll stays inside pane above footer, survives checkbox pushes, and resets only when changing screens", async ({ page }) => {
  await page.setViewportSize({ width: 700, height: 420 });
  await open(page);
  const deck = await page.evaluate(() => window.scrollers());
  expect(deck.pane.overflows).toBe(true);
  expect(deck.port.overflows).toBe(false);
  expect(deck.pane.bottom).toBe(deck.footerTop);

  await page.getByRole("button", { name: "Document", exact: true }).click();
  await expect(page.locator(".reading")).toBeVisible();
  const reading = await page.evaluate(() => window.scrollers());
  expect(reading.port.overflows).toBe(false);
  expect(reading.pane.bottom).toBe(reading.footerTop);

  await open(page, "?tall=true");
  await page.locator('.pip[aria-label="Phase 2"]').click();
  await page.evaluate(() => window.scrollTo_(360));
  await expect.poll(() => page.evaluate(() => window.scrollTop_())).toBe(360);
  await page.evaluate(() => window.pushStableTall());
  await expect(page.locator('[data-screen="2"] input[type="checkbox"]').nth(1)).toBeChecked();
  expect(await page.evaluate(() => window.scrollTop_())).toBe(360);

  await page.evaluate(() => window.emitChrome({ activity: "working" }));
  await follow(page).check();
  await expect.poll(() => shown(page)).toEqual(["2"]);
  await page.evaluate(() => window.scrollTo_(360));
  await page.evaluate(() => window.pushStableTall());
  expect(await page.evaluate(() => window.scrollTop_())).toBe(360);

  await open(page, "?tallboth=true");
  await page.locator('.pip[aria-label="Phase 2"]').click();
  await page.evaluate(() => window.scrollTo_(360));
  await page.keyboard.press("ArrowRight");
  await expect.poll(() => shown(page)).toEqual(["3"]);
  expect(await page.evaluate(() => window.scrollTop_())).toBe(0);
  await page.evaluate(() => window.scrollTo_(360));
  await page.locator('.pip[aria-label="Phase 2"]').click();
  await expect.poll(() => shown(page)).toEqual(["2"]);
  expect(await page.evaluate(() => window.scrollTop_())).toBe(0);
  await page.evaluate(() => window.scrollTo_(360));
  await page.locator('.pip[aria-label="Phase 2"]').click();
  expect(await page.evaluate(() => window.scrollTop_())).toBe(360);
});

test("Follow bar tracks working agent, unticks on navigation/uncheck, advances with meter, and turns green when done", async ({ page }) => {
  await open(page);
  expect(await bar(page)).toBeNull();

  await page.evaluate(() => window.emitChrome({ activity: "working" }));
  await expect.poll(() => bar(page)).toMatchObject({ says: "Agent is on phase 2 · The middle", dot: RUNNING, follow: false });
  expect(await shown(page)).toEqual(["overview"]);

  await follow(page).check();
  await expect.poll(() => shown(page)).toEqual(["2"]);
  await expect.poll(() => bar(page)).toMatchObject({ says: "Following the agent · The middle", follow: true, followFill: ACTION });

  await page.keyboard.press("ArrowRight");
  await expect.poll(() => shown(page)).toEqual(["3"]);
  await expect.poll(() => bar(page)).toMatchObject({ says: "Agent is on phase 2 · The middle", follow: false });

  await follow(page).check();
  await expect.poll(() => shown(page)).toEqual(["2"]);
  await follow(page).uncheck();
  await page.evaluate(() => window.pushSecondMet());
  await expect.poll(() => bar(page)).toMatchObject({ says: "Agent is on phase 3 · The end", follow: false });
  expect(await shown(page)).toEqual(["2"]);

  await follow(page).check();
  await expect.poll(() => shown(page)).toEqual(["3"]);
  await page.evaluate(() => window.pushFinished());
  await expect.poll(() => bar(page)).toMatchObject({ says: "Every phase met", dot: "rgb(166, 218, 149)", follow: null });
  await expect.poll(() => shown(page)).toEqual(["3"]);
});

test("leading, deep, sections-only, surrounding-section, and finished decks map screens, meters, and footer floor", async ({ page }) => {
  await open(page, "?leading=true");
  await page.evaluate(() => window.emitChrome({ activity: "working" }));
  await expect.poll(() => bar(page)).toMatchObject({ says: "Agent is on phase 1 · Write the greeting" });
  await page.keyboard.press("ArrowRight");
  await expect.poll(() => shown(page)).toEqual(["Decisions"]);
  await page.evaluate(() => window.pushLeading("second"));
  await expect.poll(() => bar(page)).toMatchObject({ says: "Agent is on phase 2 · Turn it into a script" });
  await follow(page).check();
  await page.evaluate(() => window.pushLeading("last"));
  await expect.poll(() => bar(page)).toMatchObject({ says: "Following the agent · Count to three", follow: true });
  await expect.poll(() => shown(page)).toEqual(["3"]);
  expect(await page.evaluate(() => window.counter())).toBe("3 / 3");
  await page.keyboard.press("ArrowRight");
  await expect.poll(() => shown(page)).toEqual(["Blockers"]);
  expect(await page.evaluate(() => window.counter())).toBe("Blockers");

  await open(page, "?deep=true");
  await page.evaluate(() => window.emitChrome({ activity: "working" }));
  await expect.poll(() => bar(page)).toMatchObject({ says: "Agent is on phase 1 · Write the greeting" });

  await open(page, "?sections=true");
  await page.evaluate(() => window.emitChrome({ activity: "working" }));
  await expect.poll(() => shown(page)).toEqual(["overview"]);
  expect(await bar(page)).toBeNull();

  await open(page, "?around=true");
  expect(await page.evaluate(() => window.pipKinds())).toEqual([
    { label: "Overview", outline: true },
    { label: "Decisions", outline: true },
    { label: "Phase 1", outline: false },
    { label: "Phase 2", outline: false },
    { label: "Blockers", outline: true },
  ]);
  await page.locator('.pip[aria-label="Decisions"]').click();
  expect(await page.evaluate(() => window.counter())).toBe("Decisions");
  await expect(page.locator('[data-screen="Decisions"] .criteria, [data-screen="Decisions"] .crumb')).toHaveCount(0);
  await page.locator('.pip[aria-label="Phase 1"]').click();
  expect(await page.evaluate(() => window.counter())).toBe("1 / 2");
  await expect(page.locator('[data-screen="1"] .criteria')).toHaveCount(1);
  await page.locator('.pip[aria-label="Blockers"]').click();
  await expect(page.locator('[data-screen="Blockers"]')).toContainText("of the blockers");

  await page.getByRole("button", { name: "Document", exact: true }).click();
  await expect(page.locator('button[aria-label="Next screen"]')).toHaveCount(0);
  await page.locator('.pip[aria-label="Blockers"]').click();
  await expect.poll(() => page.evaluate(() => window.counter())).toBe("Blockers");
  await page.evaluate(() => window.scrollTo_(0));
  await expect.poll(() => page.evaluate(() => window.counter())).toBe("Overview");

  await open(page, "?done=true");
  await expect.poll(() => shown(page)).toEqual(["overview"]);
  await expect.poll(() => bar(page)).toMatchObject({ says: "Every phase met", follow: null });
  for (let phase = 1; phase <= 6; phase++) {
    await page.keyboard.press("ArrowRight");
    await expect.poll(() => shown(page)).toEqual([String(phase)]);
    expect(await page.evaluate(() => window.counter())).toBe(`${phase} / 6`);
  }
  const shortGap = await page.evaluate(() => window.footerGap());
  expect(shortGap).toEqual({ gap: 0, left: 0, width: shortGap.pane, pane: shortGap.pane });
  await page.locator('.pip[aria-label="Overview"]').click();
  const longGap = await page.evaluate(() => window.footerGap());
  expect(longGap).toEqual({ gap: 0, left: 0, width: longGap.pane, pane: longGap.pane });
  expect(await page.evaluate(() => window.errors)).toEqual([]);
});
