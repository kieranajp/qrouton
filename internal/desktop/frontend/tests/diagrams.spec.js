import { expect, test } from "@playwright/test";

test("pending, drawn, narrow, sizeless, and fitted diagrams lay out inside the measure", async ({ page }) => {
  await page.goto("/tests/diagrams.html");
  const pageWidth = await page.evaluate(() => document.documentElement.scrollWidth);
  const emitted = await page.evaluate(() => window.emitted);
  const narrowSize = await page.evaluate(() => window.narrow);

  const fence = await page.evaluate(() => window.probe());
  expect(fence.found).toBe(true);
  expect(fence.line).toBe("3");

  const waiting = await page.evaluate(() => (window.pending(), window.probe()));
  expect(waiting.pending).toBe(true);
  expect(waiting.code).toBe(true);
  expect(waiting.opacity).toBeLessThan(1);

  const drawn = await page.evaluate(() => (window.draw(), window.probe()));
  expect(drawn.pending).toBe(false);
  expect(drawn.drawn).toBe(true);
  expect(drawn.code).toBe(false);
  expect(drawn.staged).toBe(true);
  expect(drawn.position).toBe("static");
  expect(drawn.line).toBe("3");
  expect(drawn.lineEnd).toBe("6");
  expect(drawn.gutter).toBe('"3"');
  expect(Number.parseFloat(drawn.gutterLine)).toBeGreaterThan(0);
  expect(Number.parseFloat(drawn.styleWidth)).toBeCloseTo(emitted.width, 1);
  expect(Number.parseFloat(drawn.styleHeight)).toBeCloseTo(emitted.height, 1);
  expect(drawn.width).toBeLessThan(emitted.width);
  expect(drawn.width).toBeCloseTo(drawn.boxWidth, 0);
  expect(drawn.height).toBeCloseTo((drawn.boxWidth / emitted.width) * emitted.height, 0);
  expect(drawn.boxHeight).toBeCloseTo(drawn.height, 0);
  expect(drawn.scrolls).toBe(false);
  expect(drawn.block).toBeLessThanOrEqual(drawn.container);
  expect(drawn.page).toBeLessThanOrEqual(drawn.viewport);

  const narrow = await page.evaluate(() => (window.drawNarrow(), window.probe(window.lines.narrow)));
  expect(narrow.staged).toBe(true);
  expect(narrow.width).toBeCloseTo(narrowSize.width, 0);
  expect(narrow.boxHeight).toBeCloseTo(narrowSize.height, 0);
  expect(narrow.slack).toBeGreaterThan(0);
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(pageWidth);

  const sizeless = await page.evaluate(() => (window.drawSizeless(), window.probe()));
  expect(sizeless.drawn).toBe(true);
  expect(Number.parseFloat(sizeless.styleWidth)).toBeCloseTo(1642 * 0.65, 1);
  expect(Number.parseFloat(sizeless.styleHeight)).toBeCloseTo(108 * 0.65, 1);

  const fitted = await page.evaluate(() => (window.drawFitted(), window.probe()));
  expect(fitted.drawn).toBe(true);
  expect(fitted.staged).toBe(false);
  expect(fitted.zoomable).toBe(false);
  expect(fitted.controls).toBe(0);
  expect(fitted.styleWidth).toBe("");
  expect(fitted.styleHeight).toBe("");
  expect(fitted.attrWidth).toBe("1642");
  expect(fitted.attrHeight).toBe("108");
});

test("failed, mixed, escaped, and repeated-pending diagrams settle cleanly without running markup", async ({ page }) => {
  await page.goto("/tests/diagrams.html");
  const lines = await page.evaluate(() => window.lines);
  const probe = (line) => page.evaluate((at) => window.probe(at), line);

  const timeout = await page.evaluate(() => (window.pending(), window.fail(), window.probe()));
  expect(timeout).toMatchObject({ pending: false, drawn: false, code: true, failed: true, error: "diagram took too long to lay out", opacity: 1 });
  expect(timeout.stated).toBeGreaterThan(0);

  await page.evaluate(() => (window.pending(), window.settle()));
  const drawn = await probe(lines.drawn);
  expect(drawn.drawn).toBe(true);
  expect(drawn.height).toBeGreaterThan(0);
  expect(drawn.error).toBe("");

  const broken = await probe(lines.broken);
  const embedded = await probe(lines.embedded);
  for (const failed of [broken, embedded]) {
    expect(failed).toMatchObject({ failed: true, drawn: false, pending: false, code: true });
    expect(failed.stated).toBeGreaterThan(0);
    expect(failed.tall).toBeGreaterThan(0);
  }
  expect(broken.error).toContain("11:5");
  expect(embedded.error).toContain("|md|");
  expect(broken.error).not.toBe(embedded.error);

  const repeated = await page.evaluate(() => {
    window.pending();
    window.fail(window.lines.broken, "11:5: unexpected end of file");
    return window.probe(window.lines.broken);
  });
  expect(repeated).toMatchObject({ pending: false, failed: true, notes: 1 });

  const quoted = '<img src=x onerror="boom()">: not a shape';
  const escaped = await page.evaluate((message) => {
    window.fail(window.lines.broken, message);
    return window.probe(window.lines.broken);
  }, quoted);
  expect(escaped.error).toBe(quoted);
  expect(escaped.markup).toBe(0);
});

test("wheel zooms about pointer, clamps between fitted and 800%, Fit resets, and plain wheel scrolls", async ({ page }) => {
  await page.goto("/tests/diagrams.html");
  await page.evaluate(() => window.draw());

  const box = await page.evaluate(() => window.stageBox());
  const fitted = await page.evaluate(() => window.view());
  const at = { x: box.x + box.width * 0.65, y: box.y + box.height * 0.4 };
  const under = await page.evaluate(([x, y]) => window.contentAt(x, y), [at.x, at.y]);

  await page.mouse.move(at.x, at.y);
  await page.keyboard.down("Control");
  await page.mouse.wheel(0, -240);
  await page.keyboard.up("Control");
  await page.evaluate(() => window.settled());

  const zoomed = await page.evaluate(() => window.view());
  expect(zoomed.scale).toBeGreaterThan(fitted.scale);
  const held = await page.evaluate(([x, y]) => window.contentAt(x, y), [at.x, at.y]);
  expect(held.x).toBeCloseTo(under.x, 0);
  expect(held.y).toBeCloseTo(under.y, 0);
  const staged = await page.evaluate(() => window.probe());
  expect(staged.boxWidth).toBeCloseTo(box.width, 0);
  expect(staged.boxHeight).toBeCloseTo(box.height, 0);

  await page.keyboard.down("Control");
  for (let turn = 0; turn < 8; turn++) await page.mouse.wheel(0, -1200);
  await page.evaluate(() => window.settled());
  expect(await page.evaluate(() => window.view().scale)).toBeCloseTo(8, 3);

  for (let turn = 0; turn < 12; turn++) await page.mouse.wheel(0, 1200);
  await page.keyboard.up("Control");
  await page.evaluate(() => window.settled());
  expect(await page.evaluate(() => window.view().scale)).toBeCloseTo(fitted.base, 3);

  await page.evaluate(() => window.press("Fit the whole diagram"));
  await expect.poll(() => page.evaluate(() => window.view().scale), { intervals: [30, 50, 50] }).toBeCloseTo(fitted.scale, 3);
  expect(await page.evaluate(() => window.view().tx)).toBeCloseTo(0, 3);
  expect(await page.evaluate(() => window.view().ty)).toBeCloseTo(0, 3);

  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  await page.mouse.wheel(0, 200);
  await page.evaluate(() => window.settled());
  expect(await page.evaluate(() => window.scrolled())).toBeGreaterThan(0);
  expect(await page.evaluate(() => window.view())).toEqual(fitted);
});

test("zoomed diagram drags within edges, click expands fullscreen, and drag or control press does not", async ({ page }) => {
  await page.goto("/tests/diagrams.html");
  await page.evaluate(() => window.draw());
  const box = await page.evaluate(() => window.stageBox());
  const at = { x: box.x + box.width / 2, y: box.y + box.height / 2 };
  const resting = await page.evaluate(() => window.probe());

  expect(await page.evaluate(() => window.cursor())).toBe("auto");
  await page.mouse.click(at.x, at.y);
  expect(await page.evaluate(() => window.expanded)).toEqual([await page.evaluate(() => window.emitted)]);

  await page.mouse.move(at.x, at.y);
  await page.mouse.down();
  await page.mouse.move(at.x - 60, at.y - 10, { steps: 4 });
  expect(await page.evaluate(() => window.cursor())).toBe("auto");
  await page.mouse.up();
  await page.evaluate(() => window.settled());
  expect(await page.evaluate(() => window.view())).toMatchObject({ tx: 0, ty: 0 });

  await page.mouse.move(at.x, at.y);
  await page.keyboard.down("Control");
  await page.mouse.wheel(0, -600);
  await page.keyboard.up("Control");
  await page.evaluate(() => window.settled());
  expect(await page.evaluate(() => window.cursor())).toBe("grab");
  const zoomed = await page.evaluate(() => window.view());

  await page.mouse.down();
  await page.mouse.move(at.x - 40, at.y - 8, { steps: 4 });
  expect(await page.evaluate(() => window.cursor())).toBe("grabbing");
  await page.mouse.up();
  await page.evaluate(() => window.settled());
  const panned = await page.evaluate(() => window.view());
  expect(panned.tx).toBeLessThan(zoomed.tx);
  expect(panned.ty).toBeLessThan(zoomed.ty);
  expect(await page.evaluate(() => window.selected())).toBe("");
  expect(await page.evaluate(() => window.expanded.length)).toBe(1);

  await page.mouse.move(at.x, at.y);
  await page.mouse.down();
  await page.mouse.move(at.x + 4000, at.y + 4000, { steps: 4 });
  await page.mouse.up();
  await page.evaluate(() => window.settled());
  expect(await page.evaluate(() => window.view())).toMatchObject({ tx: 0, ty: 0 });

  await page.mouse.move(at.x, at.y);
  await page.mouse.down();
  await page.mouse.move(at.x - 8000, at.y - 8000, { steps: 4 });
  await page.mouse.up();
  await page.evaluate(() => window.settled());
  const edge = await page.evaluate(() => window.view());
  const emitted = await page.evaluate(() => window.emitted);
  expect(edge.tx).toBeCloseTo(box.width - emitted.width * edge.scale, 0);
  expect(edge.ty).toBeCloseTo(box.height - emitted.height * edge.scale, 0);

  const after = await page.evaluate(() => window.probe());
  expect(after.boxWidth).toBe(resting.boxWidth);
  expect(after.boxHeight).toBe(resting.boxHeight);
});

test("overlay stays out of document, shows on hover or zoom, steps symmetrically, and works after drag", async ({ page }) => {
  await page.goto("/tests/diagrams.html");
  const stamped = await page.evaluate(() => window.stamped());
  await page.evaluate(() => (window.draw(), window.drawNarrow()));

  expect(await page.evaluate(() => window.stamped())).toBe(stamped);
  expect(await page.evaluate(() => window.overlay().stamped)).toBe(0);
  expect(await page.evaluate(() => window.overlay(window.lines.narrow).level)).toBe("100%");
  const fitted = await page.evaluate(() => window.view());
  expect(Number.parseInt(await page.evaluate(() => window.overlay().level), 10)).toBeLessThan(100);

  expect(await page.evaluate(() => window.overlay().opacity)).toBe(0);
  await page.locator('pre[data-line="3"] .diagram-stage').hover();
  await expect.poll(() => page.evaluate(() => window.overlay().opacity), { intervals: [30, 50] }).toBe(1);

  const pollOpts = { intervals: [30, 50, 50] };
  expect(await page.evaluate(() => window.press("Zoom in"))).toEqual({ stepping: true, duration: "0.12s" });
  await expect.poll(() => page.evaluate(() => window.view().scale), pollOpts).toBeCloseTo(fitted.scale * Math.SQRT2, 3);

  await page.evaluate(() => window.press("Zoom out"));
  await expect.poll(() => page.evaluate(() => window.view().scale), pollOpts).toBeCloseTo(fitted.scale, 3);

  await page.evaluate(() => (window.press("Zoom in"), window.press("Zoom in")));
  await expect.poll(() => page.evaluate(() => window.view().scale), pollOpts).toBeCloseTo(fitted.scale * 2, 3);

  const box = await page.evaluate(() => window.stageBox());
  const at = { x: box.x + box.width / 2, y: box.y + box.height / 2 };
  await page.mouse.move(at.x, at.y);
  await page.mouse.down();
  await page.mouse.move(at.x - 120, box.y + box.height + 200, { steps: 4 });
  await page.mouse.up();
  await page.evaluate(() => window.settled());
  await expect.poll(() => page.evaluate(() => window.overlay().opacity), pollOpts).toBe(1);

  await page.click('pre[data-line="3"] button[aria-label="Zoom in"]');
  await expect.poll(() => page.evaluate(() => window.view().scale), pollOpts).toBeCloseTo(fitted.scale * 2 * Math.SQRT2, 3);

  await page.evaluate(() => window.press("Fit the whole diagram"));
  await expect.poll(() => page.evaluate(() => window.view().scale), pollOpts).toBeCloseTo(fitted.scale, 3);
  expect(await page.evaluate(() => window.overlay().level)).toBe(`${Math.round(fitted.scale * 100)}%`);

  await page.evaluate(() => document.body.focus());
  await page.keyboard.press("Tab");
  expect(await page.evaluate(() => window.focused())).toBe(false);
});

test("reduced motion steps without animation", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.goto("/tests/diagrams.html");
  await page.evaluate(() => window.draw());

  expect(await page.evaluate(() => matchMedia("(prefers-reduced-motion: reduce)").matches)).toBe(true);
  expect(await page.evaluate(() => window.press("Zoom in"))).toEqual({ stepping: true, duration: "0s" });
});

test("narrower pane keeps zoom multiplier and refits underneath it", async ({ page }) => {
  await page.goto("/tests/diagrams.html");
  await page.evaluate(() => window.draw());
  const box = await page.evaluate(() => window.stageBox());

  await page.mouse.move(box.x + box.width * 0.8, box.y + box.height * 0.7);
  await page.keyboard.down("Control");
  await page.mouse.wheel(0, -600);
  await page.keyboard.up("Control");
  await page.evaluate(() => window.settled());
  const zoomed = await page.evaluate(() => window.view());
  const multiplier = zoomed.scale / zoomed.base;
  expect(multiplier).toBeGreaterThan(1);

  await page.evaluate(() => window.resize(360));
  const resized = await page.evaluate(() => window.view());
  expect(resized.base).toBeLessThan(zoomed.base);
  expect(resized.scale / resized.base).toBeCloseTo(multiplier, 3);
  const emitted = await page.evaluate(() => window.emitted);
  const narrowed = await page.evaluate(() => window.stageBox());
  expect(resized.tx).toBeLessThanOrEqual(0.5);
  expect(resized.tx).toBeGreaterThanOrEqual(narrowed.width - emitted.width * resized.scale - 0.5);
});

test("drawn-then-failed and teardown remove stages and ignore wheel zoom", async ({ page }) => {
  await page.goto("/tests/diagrams.html");
  await page.evaluate(() => (window.draw(), window.drawNarrow()));
  expect(await page.evaluate(() => window.probe().controls)).toBe(1);

  const box = await page.evaluate(() => window.stageBox());
  const failed = await page.evaluate(() => (window.fail(), window.probe()));
  expect(failed).toMatchObject({ failed: true, staged: false, zoomable: false, controls: 0 });

  await page.evaluate(() => window.teardownAll());
  for (const line of [3, 24]) {
    expect(await page.evaluate((at) => window.probe(at), line)).toMatchObject({ staged: false, controls: 0, zoomable: false });
  }

  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  await page.keyboard.down("Control");
  await page.mouse.wheel(0, -400);
  await page.keyboard.up("Control");
  await page.evaluate(() => window.settled());
  expect(await page.evaluate(() => window.probe().staged)).toBe(false);
});
