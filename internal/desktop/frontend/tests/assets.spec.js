import { expect, test } from "@playwright/test";

const MAC_UA = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.0 Safari/605.1.15";
const LINUX_UA = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.0 Safari/605.1.15";
const PLAYABLE = 7;
const MP4 = 8;
const UNPLAYABLE = 10;

test.use({ userAgent: MAC_UA });

const primary = (page) => page.locator(".primary-frame img");
const decoded = (locator) => locator.evaluate((img) => img.complete && img.naturalWidth > 0);
const thumbnail = (page, index) => page.locator(".asset-strip li").nth(index - 1).locator("video");
const player = (page) => page.locator(".primary video");

async function selectPlayable(page) {
  await page.goto("/tests/assets.html");
  await page.locator(".asset-strip button").nth(PLAYABLE - 1).click();
  await expect(player(page)).toHaveAttribute("src", /sample-vp9\.mp4/);
  await expect.poll(() => player(page).evaluate((video) => video.readyState)).toBeGreaterThanOrEqual(1);
}

async function menuLabels(page, target) {
  await target.click({ button: "right" });
  const labels = page.locator(".anchor .item .label");
  await expect(labels.first()).toBeVisible();
  return labels.allTextContents();
}

test("gallery decodes rasters, updates header/copy, copies image, and fits without upscaling at 1100px and 320px", async ({ page }) => {
  await page.setViewportSize({ width: 1100, height: 720 });
  await page.goto("/tests/assets.html");
  const header = page.locator(".assets-pane .head");
  await expect(header.locator(".mark")).toBeVisible();
  await expect(header.locator(".chip")).toHaveText("GALLERY");
  const source = header.locator(".caps");
  await expect(source).toHaveText("thoughts/assets/z/screen.png");
  expect(await source.evaluate((el) => getComputedStyle(el).textTransform)).toBe("uppercase");
  await expect(page.locator(".position")).toHaveText("Image 1 of 9");
  await expect.poll(() => decoded(primary(page))).toBe(true);
  await expect(page.locator(".asset-strip .number")).toHaveText(["1", "2", "3", "4", "5", "6", "7", "8", "9"]);
  await expect(page.locator(".asset-strip .path").nth(1)).toHaveText("thoughts/assets/a/screen.png");
  await expect(page.locator(".asset-strip .path").nth(2)).toHaveText("thoughts/assets/z/screen.png");
  await expect.poll(() => page.locator(".asset-strip img").evaluateAll((imgs) => imgs.every((img) => img.complete && img.naturalWidth > 0))).toBe(true);
  expect(await page.evaluate(() => window.errors)).toEqual([]);

  const copy = header.getByRole("button", { name: "Copy absolute path" });
  await copy.click();
  await expect(copy).toHaveText("Copied");
  expect(await page.evaluate(() => window.clipboardText)).toBe("/sessions/fixture/thoughts/assets/z/screen.png");

  await menuLabels(page, page.locator(".asset-strip button").nth(0));
  await page.locator(".anchor").getByRole("button", { name: "Copy", exact: true }).click();
  await expect(page.locator(".notice")).toHaveText("Image copied");

  for (const width of [1100, 320]) {
    await page.setViewportSize({ width, height: 720 });
    await page.locator(".asset-strip button").nth(0).click();
    await expect.poll(() => decoded(primary(page))).toBe(true);
    expect((await primary(page).boundingBox()).width).toBe(48);
    await page.locator(".asset-strip button").nth(1).click();
    await expect.poll(() => decoded(primary(page))).toBe(true);
    const box = await primary(page).boundingBox();
    expect(box.width).toBeLessThanOrEqual(960);
    expect(box.x).toBeGreaterThanOrEqual(0);
    expect(box.x + box.width).toBeLessThanOrEqual(width);
    expect(box.width / box.height).toBeCloseTo(1.5, 1);
    if (width === 320) {
      expect(await page.locator(".asset-strip").evaluate((strip) => strip.scrollWidth > strip.clientWidth)).toBe(true);
    }
  }

  await page.locator(".asset-strip button").nth(3).click();
  await expect(source).toContainText("long-caption-");
  await expect(copy).toBeInViewport();
  await copy.click();
  expect(await page.evaluate(() => window.clipboardText)).toContain("/sessions/fixture/thoughts/assets/日本語 and spaces/");
  expect(await header.evaluate((el) => el.scrollWidth <= el.clientWidth)).toBe(true);
});

test("lightbox fits over flat scrim, closes via scrim/Close/Escape restoring focus, and skips videos", async ({ page }) => {
  await page.goto("/tests/assets.html");
  await expect.poll(() => decoded(primary(page))).toBe(true);
  const preview = await primary(page).boundingBox();
  const trigger = page.locator(".primary-frame");

  await primary(page).click();
  const lightbox = page.getByRole("dialog", { name: /Expanded image/ });
  await expect(lightbox).toBeFocused();
  await expect.poll(async () => (await lightbox.locator("img").boundingBox())?.width ?? 0).toBeGreaterThan(preview.width);
  const room = page.viewportSize();
  expect(await lightbox.boundingBox()).toEqual({ x: 0, y: 0, width: room.width, height: room.height });

  const fill = await page.locator(".lightbox").evaluate((el) => {
    const s = getComputedStyle(el);
    return { image: s.backgroundImage, color: s.backgroundColor };
  });
  expect(fill.image).toBe("none");
  expect(fill.color).toMatch(/\/ 0\.85\)$/);

  await page.locator(".lightbox .card img").click({ position: { x: 10, y: 10 } });
  await expect(lightbox).toHaveCount(1);
  await page.mouse.click(6, 6);
  await expect(lightbox).toHaveCount(0);
  await expect(trigger).toBeFocused();

  await trigger.click();
  await page.getByRole("button", { name: "Close" }).click();
  await expect(lightbox).toHaveCount(0);
  await expect(trigger).toBeFocused();

  await trigger.click();
  await page.keyboard.press("Escape");
  await expect(lightbox).toHaveCount(0);
  await expect(trigger).toBeFocused();

  await page.evaluate((index) => window.pushAssets({ currentIndex: index, revision: 2 }), PLAYABLE - 1);
  await expect.poll(() => decoded(primary(page))).toBe(true);
  await trigger.click();
  await page.keyboard.press("ArrowRight");
  await expect(page.locator(".position")).toHaveText(`Image ${MP4 + 1} of 9`);
  await expect(lightbox).toBeFocused();
  await expect(lightbox.locator("img")).toHaveAttribute("src", /sample\.avif$/);
  await page.keyboard.press("Escape");
  await expect(lightbox).toHaveCount(0);
});

test("agent and thumbnail selection share state without stealing focus, and handle failure", async ({ page }) => {
  await page.goto("/tests/assets.html");
  await expect(page.locator(".position")).toHaveText("Image 1 of 9");
  await page.evaluate(() => {
    const input = document.createElement("input");
    input.id = "conversation";
    document.body.prepend(input);
    input.focus();
    window.pushAssets({ currentIndex: 9, revision: 2 });
  });
  await expect(page.locator(".position")).toHaveText("Image 9 of 9");
  await expect(page.locator("#conversation")).toBeFocused();
  const buttons = page.locator(".asset-strip button");
  await expect(buttons.nth(8)).toHaveAttribute("aria-pressed", "true");
  await buttons.nth(2).click();
  await expect(page.locator(".position")).toHaveText("Image 3 of 9");
  await buttons.nth(1).focus();
  await page.keyboard.press("Enter");
  await expect(page.locator(".position")).toHaveText("Image 2 of 9");
  expect(await page.evaluate(() => window.bridgeCalls.filter((c) => c.name.endsWith(".FocusAsset")).map((c) => c.args))).toEqual([["fixture", "assets-1", 3], ["fixture", "assets-1", 2]]);
  await page.evaluate(() => { window.failSelection = true; });
  await buttons.nth(0).click();
  await expect(page.getByRole("alert")).toContainText("Could not select asset");
  await expect(page.locator(".position")).toHaveText("Image 2 of 9");
});

test("newer revisions beat stale/initial responses, and replacement isolates old events and pending focus", async ({ page }) => {
  await page.goto("/tests/assets.html?delay=1");
  await page.evaluate(() => window.pushAssets({ currentIndex: 9, revision: 4 }));
  await expect(page.locator(".position")).toHaveText("Image 9 of 9");
  await page.evaluate(() => {
    window.pushAssets({ currentIndex: 2, revision: 3 });
    window.releaseInitial();
  });
  await expect(page.locator(".position")).toHaveText("Image 9 of 9");
  await expect(primary(page)).toHaveAttribute("src", /sample.avif/);

  await page.evaluate(() => { window.deferSelection = true; });
  await page.locator(".asset-strip button").nth(2).click();
  await page.evaluate(() => window.replaceGallery());
  await expect(page.locator(".position")).toHaveText("Image 1 of 9");
  await page.evaluate(() => { window.releaseFocus(); window.pushOldAssets(); });
  await expect(primary(page)).toHaveAttribute("src", /replacement=0/);
  await expect(page.locator(".assets-pane .head .caps")).toHaveText("thoughts/assets/sample.avif");
  await expect(page.getByRole("alert")).toHaveCount(0);
});

test("loading, missing, and corrupt images keep remaining entries selectable and clear on replacement", async ({ page }) => {
  let release;
  const held = new Promise((resolve) => { release = resolve; });
  await page.route("**/small.png?entry=1", async (route) => { await held; await route.fulfill({ status: 404, body: "missing" }); });
  await page.route("**/sample.webp", (route) => route.fulfill({ contentType: "image/webp", body: "corrupt image bytes" }));
  await page.goto("/tests/assets.html", { waitUntil: "domcontentloaded" });
  await expect(page.locator(".primary .loading")).toHaveText("Loading image…");
  release();
  await expect(page.locator(".primary .load-error")).toContainText("Could not load image");
  await expect(page.locator(".primary .load-error")).toContainText("thoughts/assets/z/screen.png");
  await expect(page.locator(".asset-strip li")).toHaveCount(9);

  await page.locator(".asset-strip button").nth(5).click();
  await expect(page.locator(".primary .load-error")).toContainText("sample.webp");
  await page.locator(".asset-strip button").nth(1).click();
  await expect.poll(() => decoded(primary(page))).toBe(true);

  await page.evaluate(() => window.replaceGallery());
  await expect(page.locator(".primary .load-error")).toHaveCount(0);
  await expect.poll(() => decoded(primary(page))).toBe(true);
});

test("video thumbnails, paused playback, no lightbox, Copy Video, MP4 rendering, and teardown on switch", async ({ page }) => {
  await page.goto("/tests/assets.html");
  const thumb = thumbnail(page, PLAYABLE);
  await expect(thumb).toHaveAttribute("src", /sample-vp9\.mp4#t=0\.1$/);
  await expect.poll(() => thumb.evaluate((v) => v.readyState >= 2 && v.videoWidth > 0)).toBe(true);
  await expect(page.locator(".asset-strip li").nth(PLAYABLE - 1).locator(".play")).toBeVisible();
  await expect(thumbnail(page, MP4)).toHaveAttribute("src", /sample\.mp4#t=0\.1$/);

  await page.locator(".asset-strip button").nth(PLAYABLE - 1).click();
  await expect(page.locator(".position")).toHaveText(`Video ${PLAYABLE} of 9`);
  await expect(page.locator(".asset-strip button").nth(PLAYABLE - 1)).toHaveAccessibleName(/^Video 7: /);
  await expect.poll(() => player(page).evaluate((v) => v.readyState)).toBeGreaterThanOrEqual(1);
  expect(await player(page).evaluate((v) => ({ paused: v.paused, autoplay: v.autoplay, controls: v.controls }))).toEqual({ paused: true, autoplay: false, controls: true });

  await expect(page.locator(".primary button")).toHaveCount(0);
  await player(page).click({ position: { x: 20, y: 20 } });
  await expect(page.locator(".lightbox")).toHaveCount(0);

  await menuLabels(page, page.locator(".asset-strip button").nth(PLAYABLE - 1));
  await page.locator(".anchor").getByRole("button", { name: "Copy", exact: true }).click();
  await expect(page.locator(".notice")).toHaveText("Video copied");
  expect(await page.evaluate(() => window.bridgeCalls.filter((c) => c.name.endsWith(".CopyAsset")).map((c) => c.args)))
    .toEqual([["fixture", "/sessions/fixture/thoughts/assets/sample-vp9.mp4"]]);

  const playing = await player(page).elementHandle();
  await playing.evaluate((v) => { v.muted = true; return v.play(); });
  expect(await playing.evaluate((v) => v.paused)).toBe(false);

  await page.locator(".asset-strip button").nth(MP4 - 1).click();
  await expect(page.locator(".position")).toHaveText(`Video ${MP4} of 9`);
  await expect(player(page)).toHaveAttribute("src", /sample\.mp4$/);
  await expect(page.locator(".primary img")).toHaveCount(0);
  expect(await playing.evaluate((v) => v.isConnected)).toBe(false);

  await page.locator(".asset-strip button").nth(0).click();
  await expect(player(page)).toHaveCount(0);
});

test("switching tabs pauses playing video and keeps position", async ({ page }) => {
  await selectPlayable(page);
  await player(page).evaluate((v) => { v.muted = true; return v.play(); });
  await expect.poll(() => player(page).evaluate((v) => v.currentTime)).toBeGreaterThan(0.05);

  await page.evaluate(() => window.setActive(false));
  await expect.poll(() => player(page).evaluate((v) => v.paused)).toBe(true);
  const kept = await player(page).evaluate((v) => v.currentTime);
  expect(kept).toBeGreaterThan(0.05);

  await page.evaluate(() => window.setActive(true));
  await page.waitForTimeout(100);
  expect(await player(page).evaluate((v) => ({ paused: v.paused, time: v.currentTime }))).toEqual({ paused: true, time: kept });
});

test("main video keeps loading while only thumbnail loaded, and undecodable video offers Copy Path and Reveal", async ({ page }) => {
  await page.goto("/tests/assets.html");
  await expect.poll(() => thumbnail(page, PLAYABLE).evaluate((v) => v.readyState)).toBeGreaterThanOrEqual(1);
  await page.route("**/sample-vp9.mp4", () => {});
  await page.locator(".asset-strip button").nth(PLAYABLE - 1).click();
  await expect(page.locator(".primary .loading")).toHaveText("Loading video…");
  expect(await player(page).evaluate((v) => v.readyState)).toBe(0);

  await page.evaluate(() => window.pushUnplayable());
  await expect(page.locator(".position")).toHaveText(`Video ${UNPLAYABLE} of ${UNPLAYABLE}`);
  await expect(page.locator(".primary .load-error")).toHaveText("This video's format can't be played here");
  await expect(player(page)).toHaveCount(0);
  const tile = page.locator(".asset-strip li").nth(UNPLAYABLE - 1);
  await expect(tile.locator("video")).toHaveCount(0);
  await expect(tile.locator(".play")).toBeVisible();
  expect(await menuLabels(page, page.locator(".primary .load-error"))).toEqual(["Copy", "Copy Path", "Reveal"]);
  await page.locator(".anchor").getByRole("button", { name: "Copy Path", exact: true }).click();
  await expect(page.locator(".notice")).toHaveText("Path copied");
  expect(await page.evaluate(() => window.clipboardText)).toBe("/sessions/fixture/thoughts/assets/not-a-video.mp4");
});

test.describe("on Linux", () => {
  test.use({ userAgent: LINUX_UA });

  test("omits Copy from context menu and names GStreamer packages on undecodable video", async ({ page }) => {
    await page.goto("/tests/assets.html");
    expect(await menuLabels(page, page.locator(".asset-strip button").nth(PLAYABLE - 1))).toEqual(["Copy Path", "Reveal"]);
    await page.keyboard.press("Escape");

    await page.evaluate(() => window.pushUnplayable());
    const failure = page.locator(".primary .load-error");
    await expect(failure).toContainText("This video's format can't be played here");
    await expect(failure).toContainText("gstreamer1.0-plugins-good");
    await expect(failure).toContainText("gstreamer1.0-libav");
    expect(await menuLabels(page, failure)).toEqual(["Copy Path", "Reveal"]);
  });
});
