import { expect, test } from "@playwright/test";

const open = async (page) => {
  await page.goto("/tests/slides.html");
  await page.locator(".card").first().waitFor();
};

const start = async (page) => {
  await page.evaluate(() => window.present());
  await page.locator(".present").waitFor();
};

const middle = async (page) => {
  await page.waitForFunction(() => window.slideBox().scale !== 1);
  const box = await page.evaluate(() => window.slideBox());
  return { box, x: box.inset.left + box.width / 2, y: box.inset.top + box.height / 2 };
};

test("Present opens on current slide over scrim, excludes preview numbers, fits wide/tall viewports, and keeps scale when hidden", async ({ page }) => {
  await open(page);
  await expect(page.locator(".card > .slide-number")).toHaveCount(7);
  const preview = await page.locator(".card .marpit section").first().innerHTML();

  await start(page);
  await expect(page.locator(".present-counter")).toHaveText("1 / 7");
  expect(await page.evaluate(() => window.presentHeading())).toBe("The fixture deck");
  await expect(page.locator(".present-slide .slide-number")).toHaveCount(0);
  expect(await page.locator(".present-slide section").innerHTML()).toBe(preview);

  const layer = await page.locator(".present").boundingBox();
  const room = page.viewportSize();
  expect(layer).toMatchObject({ width: room.width, height: room.height });

  await page.waitForFunction(() => window.slideBox().scale !== 1);
  const box = await page.evaluate(() => window.slideBox());
  expect(box.pad).toBeGreaterThan(0);
  for (const side of Object.values(box.inset)) expect(side).toBeGreaterThanOrEqual(box.pad);
  expect(Math.abs(box.shows.width - box.slide.width)).toBeLessThan(1.2);
  expect(Math.abs(box.shows.height - box.slide.height)).toBeLessThan(1.2);

  await page.evaluate(() => {
    document.querySelector(".present-stage").style.display = "none";
    document.querySelector(".stack").style.display = "none";
  });
  await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
  expect(await page.evaluate(() => Number(document.querySelector(".present-card").style.getPropertyValue("--present-scale")))).toBe(box.scale);
  await page.evaluate(() => {
    document.querySelector(".present-stage").style.display = "";
    document.querySelector(".stack").style.display = "";
  });
  await page.setViewportSize({ width: Math.round(room.width / 2), height: Math.round(room.height / 2) });
  await page.waitForFunction((was) => window.slideBox().scale < was, box.scale);

  for (const size of [{ width: 1400, height: 600 }, { width: 800, height: 1000 }]) {
    await page.setViewportSize(size);
    await page.waitForFunction(({ w, h }) => {
      const b = window.slideBox();
      return b.room.width === w && b.room.height === h && Math.max(b.width / b.stage.width, b.height / b.stage.height) > 0.99;
    }, { w: size.width, h: size.height });
    const b = await page.evaluate(() => window.slideBox());
    expect(b.declared).toBe(1280);
    expect(b.width / b.height).toBeCloseTo(16 / 9, 2);
    expect(Math.max(b.width / b.stage.width, b.height / b.stage.height)).toBeGreaterThan(0.99);
    const wide = b.inset.left > b.pad + 4;
    expect(wide || b.inset.top > b.pad + 4).toBe(true);
    const x = wide ? (b.pad + b.inset.left) / 2 : b.room.width / 2;
    const y = wide ? b.room.height / 2 : (b.pad + b.inset.top) / 2;
    await page.mouse.click(x, y);
    await expect(page.locator(".present")).toHaveCount(0);
    await start(page);
  }
  await page.keyboard.press("Escape");

  await page.evaluate(() => document.querySelectorAll(".card")[3].scrollIntoView({ block: "start" }));
  await expect(page.locator(".counter")).toHaveText("Slide 4 of 7");
  await start(page);
  await expect(page.locator(".present-counter")).toHaveText("4 / 7");
  expect(await page.evaluate(() => window.presentHeading())).toBe("Fourth");
});

test("keyboard, remote keys, Space, and HUD arrows step the deck, clamp at ends, keep focus, and push notes once per step", async ({ page }) => {
  await open(page);
  await start(page);
  await page.waitForFunction(() => window.shows.length > 0);
  const [opening] = await page.evaluate(() => window.shows);
  expect(opening).toMatchObject({ index: 0, total: 7, title: "The fixture deck" });
  expect(opening.html).toContain("The note under the opener");

  await page.evaluate(() => (window.shows.length = 0));
  await page.keyboard.press("ArrowRight");
  await expect(page.locator(".present-counter")).toHaveText("2 / 7");
  expect(await page.evaluate(() => window.shows)).toEqual([{ index: 1, total: 7, title: "Second", html: "" }]);

  await page.keyboard.press("ArrowLeft");
  await page.keyboard.press("ArrowLeft");
  await expect(page.locator(".present-counter")).toHaveText("1 / 7");
  await page.keyboard.press("PageDown");
  await expect(page.locator(".present-counter")).toHaveText("2 / 7");
  await page.keyboard.press("PageUp");
  await expect(page.locator(".present-counter")).toHaveText("1 / 7");

  const back = page.locator('.present-hud [aria-label="Previous slide"]');
  const on = page.locator('.present-hud [aria-label="Next slide"]');
  await expect(back).toBeDisabled();
  await expect(on).toBeEnabled();

  await page.evaluate(() => (window.shows.length = 0));
  await on.click();
  await expect(page.locator(".present-counter")).toHaveText("2 / 7");
  expect(await page.evaluate(() => window.shows)).toEqual([{ index: 1, total: 7, title: "Second", html: "" }]);
  expect(await page.evaluate(() => window.layerHasFocus())).toBe(true);

  await back.focus();
  await page.keyboard.press(" ");
  await expect(page.locator(".present-counter")).toHaveText("1 / 7");
  await expect(back).toBeDisabled();
  expect(await page.evaluate(() => window.layerHasFocus())).toBe(true);
  await page.keyboard.press(" ");
  await expect(page.locator(".present-counter")).toHaveText("2 / 7");

  await page.keyboard.press("End");
  await expect(page.locator(".present-counter")).toHaveText("7 / 7");
  await page.keyboard.press("ArrowRight");
  await expect(page.locator(".present-counter")).toHaveText("7 / 7");
  await expect(on).toBeDisabled();
  await page.keyboard.press("Home");
  await expect(page.locator(".present-counter")).toHaveText("1 / 7");
});

test("Escape and scrim clicks dismiss and restore focus, while slide clicks and cross-boundary drags stay open", async ({ page }) => {
  await open(page);
  await start(page);
  const { box, x, y } = await middle(page);

  await page.locator(".present-slide").click({ position: { x: 40, y: 40 } });
  await expect(page.locator(".present")).toHaveCount(1);

  await page.mouse.move(x, y);
  await page.mouse.down();
  await page.mouse.move(6, box.room.height / 2);
  await page.mouse.up();
  await expect(page.locator(".present")).toHaveCount(1);

  await page.mouse.move(6, box.room.height / 2);
  await page.mouse.down();
  await page.mouse.move(x, y);
  await page.mouse.up();
  await expect(page.locator(".present")).toHaveCount(1);

  await page.mouse.click(6, 6);
  await expect(page.locator(".present")).toHaveCount(0);

  await start(page);
  await page.keyboard.press("Escape");
  await expect(page.locator(".present")).toHaveCount(0);
  expect(await page.evaluate(() => window.focusedLabel())).toBe("Present");
  await expect(page.locator(".counter")).toHaveText("Slide 1 of 7");
});

test("Notes window follows open/close and closes on Escape, tab deactivate, and tab close", async ({ page }) => {
  await open(page);
  await start(page);
  await page.evaluate(() => window.notes());
  await page.waitForFunction(() => window.opens.length === 1);
  await expect(page.locator(".present-hud [aria-pressed]")).toHaveAttribute("aria-pressed", "true");

  await page.evaluate(() => window.closeNotesWindow());
  await expect(page.locator(".present-hud [aria-pressed]")).toHaveAttribute("aria-pressed", "false");
  await expect(page.locator(".present")).toHaveCount(1);
  expect(await page.evaluate(() => window.closes.length)).toBe(0);

  await page.evaluate(() => window.notes());
  await page.waitForFunction(() => window.opens.length === 2);
  await page.keyboard.press("Escape");
  await expect(page.locator(".present")).toHaveCount(0);
  await page.waitForFunction(() => window.closes.length === 1);

  await start(page);
  await page.evaluate(() => window.notes());
  await page.waitForFunction(() => window.opens.length === 3);
  await page.evaluate(() => window.deactivate());
  await expect(page.locator(".present")).toHaveCount(0);
  await page.waitForFunction(() => window.closes.length === 2);

  await open(page);
  await start(page);
  await page.evaluate(() => window.notes());
  await page.waitForFunction(() => window.opens.length === 1);
  await page.evaluate(() => window.closeTab());
  await expect(page.locator(".present")).toHaveCount(0);
  await page.waitForFunction(() => window.closes.length === 1);
});

test("app shortcuts and find are blocked under presentation, and shortening the deck clamps position", async ({ page }) => {
  await open(page);
  await page.keyboard.press("Control+Comma");
  expect(await page.evaluate(() => window.appKeys.length)).toBeGreaterThan(0);

  await start(page);
  await page.evaluate(() => (window.appKeys.length = 0));
  await page.keyboard.press("Control+Comma");
  await page.keyboard.press("Meta+1");
  await page.keyboard.press("Control+f");
  await expect(page.locator(".find")).toHaveCount(0);
  await page.keyboard.press("End");
  expect(await page.evaluate(() => window.appKeys)).toEqual([]);
  await expect(page.locator(".present-counter")).toHaveText("7 / 7");

  await page.evaluate(() => window.shorten());
  await expect(page.locator(".present-counter")).toHaveText("2 / 2");
  expect(await page.evaluate(() => window.presentHeading())).toBe("Last");
});
