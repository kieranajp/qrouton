import { expect, test } from "@playwright/test";

test.use({ viewport: { width: 1280, height: 800 } });

const token = (page, name) =>
  page.evaluate((value) => {
    const probe = document.createElement("span");
    probe.style.color = value;
    document.body.append(probe);
    const colour = getComputedStyle(probe).color;
    probe.remove();
    return colour;
  }, `var(${name})`);

const sessionButton = (page, name) => page.getByRole("button", { name: new RegExp("^" + name + " ·") });
const dashboardRow = (page) => page.getByRole("button", { name: "Dashboard", exact: true });
const railOrder = (page) => page.locator(".session-list .name").allTextContents();
const openRowMenu = (page, name) => page.getByRole("button", { name: new RegExp(`^${name} ·`) }).click({ button: "right" });
const topLevel = (page) => page.locator(".menu > div > button.item");
const profileChoices = (page) => page.locator(".menu .submenu button.item");

const beginDrag = async (page, source, target) => {
  const from = await source.boundingBox();
  const to = await target.boundingBox();
  await page.mouse.move(from.x + from.width / 2, from.y + from.height / 2);
  await page.mouse.down();
  await page.mouse.move(to.x + to.width / 2, to.y + to.height / 2, { steps: 5 });
};

const watchFocus = (page) => page.evaluate(() => {
  window.railFocusEvents = [];
  for (const type of ["focus", "blur"]) {
    document.addEventListener(type, (event) => window.railFocusEvents.push(event.type), true);
  }
});

test.beforeEach(async ({ page }) => {
  await page.goto("/tests/session-rail.html");
  await page.waitForFunction(() => Boolean(window.sessionRail));
});

test("initial rail renders rows, facts, sibling buttons, badges, alignment, scroll, and pinned New session", async ({ page }) => {
  const selected = page.getByRole("button", { name: "Checkout migration · acme/web +1 · Unread · 1 agent · 3 docs" });
  await expect(selected).toHaveAttribute("aria-current", "page");
  await expect(selected).toContainText("acme/web");
  await expect(selected).toContainText("+1");
  await expect(selected).not.toContainText("a-very-long-editing-repository-name");
  await expect(selected.getByRole("img", { name: "Unread" })).toBeVisible();
  await expect(selected.locator(".fact.unread")).toHaveAttribute("title", "Unread");
  await expect(selected.locator(".fact.agents")).toHaveText("1 agent");

  const docs = selected.locator(".fact.docs");
  await expect(docs).toHaveText("3");
  await expect(docs.locator('[data-icon="document"]')).toHaveCount(1);
  await expect(docs.getByRole("img", { name: "3 docs" })).toHaveAttribute("title", "3 docs");
  await expect(docs).toHaveCSS("color", await token(page, "--state-guided"));
  await expect(docs.locator("svg")).toHaveCSS("color", await token(page, "--state-guided"));
  const docGeo = await docs.evaluate((el) => {
    const num = el.querySelector(".number").getBoundingClientRect();
    const icon = el.querySelector("svg").getBoundingClientRect();
    return { gap: num.left - icon.right, iconFirst: icon.left < num.left, centre: Math.abs((num.top + num.bottom) / 2 - (icon.top + icon.bottom) / 2), size: icon.width };
  });
  expect(docGeo.iconFirst).toBe(true);
  expect(docGeo.gap).toBeLessThanOrEqual(3);
  expect(docGeo.centre).toBeLessThanOrEqual(2);
  expect(docGeo.size).toBe(12);
  await expect(selected.locator(".fact.todos")).toHaveCount(0);

  const idle = page.getByRole("button", { name: /^Session 2/ });
  await expect(idle).toContainText("No editing repositories");
  await expect(idle).toContainText("Idle · 1d");
  await expect(idle).not.toContainText("Not running");
  const todos = idle.locator(".fact.todos");
  await expect(todos).toHaveText("7");
  await expect(todos.locator('[data-icon="clipboard"]')).toHaveCount(1);
  await expect(todos.getByRole("img", { name: "7 todos" })).toHaveAttribute("title", "7 todos");
  await expect(todos).toHaveCSS("color", await token(page, "--artifact-todo"));

  const sticker = page.locator(".row").first().locator(".sticker");
  expect(await selected.evaluate((btn, s) => ({ sameParent: btn.parentElement === s.parentElement, nested: btn.contains(s) || s.contains(btn) }), await sticker.elementHandle())).toEqual({ sameParent: true, nested: false });
  await expect(sticker).toHaveAttribute("title", "Set sticker");

  expect(await selected.locator(".avatar").evaluate((el) => getComputedStyle(el).backgroundColor)).toBe(await token(page, "--accent-action"));
  expect(await idle.locator(".avatar").evaluate((el) => getComputedStyle(el).backgroundColor)).toBe("rgba(0, 0, 0, 0)");

  const caps = page.locator(".caps", { hasText: "Sessions" }).first();
  expect(await caps.evaluate((el) => getComputedStyle(el).color)).toBe(await token(page, "--text-faint"));
  expect(Math.abs((await caps.boundingBox()).x - (await idle.locator(".avatar").boundingBox()).x)).toBeLessThan(1);

  const rail = await page.locator(".rail").boundingBox();
  const home = await dashboardRow(page).boundingBox();
  const row2 = await page.locator('[data-session-slug="session-2"]').boundingBox();
  expect(home.y - rail.y).toBeGreaterThanOrEqual(12);
  expect(row2.x).toBeCloseTo(home.x, 0);
  expect(row2.width).toBeCloseTo(home.width, 0);
  const tile = await dashboardRow(page).locator(".tile").boundingBox();
  const badge = await idle.locator(".avatar").boundingBox();
  expect(tile.x).toBeCloseTo(badge.x, 0);
  expect(tile.width).toBeCloseTo(badge.width, 0);

  await expect(page.getByLabel("Selected session details")).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Add repos" })).toHaveCount(0);

  const create = page.getByRole("button", { name: "New session" });
  expect(await create.evaluate((el) => ({ shadow: getComputedStyle(el).boxShadow !== "none", border: getComputedStyle(el).borderTopStyle }))).toEqual({ shadow: true, border: "solid" });

  const sessions = page.getByLabel("Sessions");
  const before = await create.boundingBox();
  const listBox = await sessions.boundingBox();
  expect(before.y).toBeGreaterThanOrEqual(listBox.y + listBox.height);
  expect(await sessions.evaluate((el) => el.scrollHeight > el.clientHeight)).toBe(true);
  await sessions.evaluate((el) => el.scrollTo(0, el.scrollHeight));
  expect(await sessions.evaluate((el) => el.scrollTop)).toBeGreaterThan(0);
  expect(await create.boundingBox()).toEqual(before);
});

test("sticker activation preserves selection/focus, handles keyboard/tooltips, and queues rapid clicks in order", async ({ page }) => {
  const longName = "Checkout migration for the international subscription storefront";
  await page.evaluate((name) => window.sessionRail.rename("checkout", name), longName);
  const firstSticker = page.locator(".row").first().locator(".sticker");
  await expect(firstSticker).toHaveAttribute("title", "Set sticker");
  await expect(firstSticker).toHaveAccessibleName(`Set sticker for ${longName}; current sticker: No sticker`);

  const focus = page.getByRole("button", { name: "Conversation focus" });
  await focus.focus();
  await page.evaluate(() => window.sessionRailBridge.setDelay(40));
  const secondSticker = page.getByRole("button", { name: "Set sticker for Session 2; current sticker: No sticker" });
  await secondSticker.click();
  await expect(secondSticker).toHaveAttribute("aria-busy", "true");
  await expect(focus).toBeFocused();
  await expect(page.getByRole("button", { name: "Change sticker for Session 2; current sticker: Blue star — Important" })).toBeVisible();
  await expect(page.getByRole("button", { name: new RegExp(`^${longName} ·`) })).toHaveAttribute("aria-current", "page");

  await page.getByRole("button", { name: new RegExp(`^${longName} ·`) }).focus();
  await page.keyboard.press("Tab");
  await expect(firstSticker).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(firstSticker).toHaveAttribute("title", "Important");
  await expect(firstSticker).toHaveAccessibleName(`Change sticker for ${longName}; current sticker: Blue star — Important`);
  await page.keyboard.press("Space");
  await expect(firstSticker).toHaveAccessibleName(`Change sticker for ${longName}; current sticker: Green bookmark — Read later`);
  await page.keyboard.press("Enter");
  await page.keyboard.press("Enter");
  await expect(firstSticker).toHaveAccessibleName(`Change sticker for ${longName}; current sticker: Red exclamation mark — Has bugs`);
  await expect(firstSticker).not.toHaveAttribute("aria-busy", "true");
});

test("sticker cycle renders exact shapes/colours/tints, custom stickers, live label updates, and error alert", async ({ page }) => {
  const row = page.locator(".row").first();
  const tint = (name) =>
    row.evaluate((node, name) => {
      const probe = document.createElement("span");
      const colour = getComputedStyle(node).getPropertyValue("--sticker-tint");
      probe.style.backgroundColor = name ? `color-mix(in srgb, var(--sticker-${name}) 9%, transparent)` : "transparent";
      document.body.append(probe);
      const expected = getComputedStyle(probe).backgroundColor;
      probe.remove();
      const style = getComputedStyle(node);
      return { image: style.backgroundImage, expected, border: style.borderTopColor, colour };
    }, name);

  expect((await tint()).image).toBe("none");
  let sticker = page.getByRole("button", { name: "Set sticker for Checkout migration; current sticker: No sticker" });
  for (const [current, meaning, colour, varName, id] of [
    ["Blue star — Important", "Important", "blue", "--sticker-blue", "star"],
    ["Green bookmark — Read later", "Read later", "green", "--sticker-green", "bookmark"],
    ["Orange question mark — Needs follow-up", "Needs follow-up", "orange", "--sticker-orange", "question"],
    ["Red exclamation mark — Has bugs", "Has bugs", "red", "--sticker-red", "exclamation"],
  ]) {
    await sticker.click();
    sticker = page.getByRole("button", { name: `Change sticker for Checkout migration; current sticker: ${current}` });
    await expect(sticker).toHaveAttribute("title", meaning);
    await expect(sticker.locator("svg")).toHaveAttribute("aria-hidden", "true");
    await expect(sticker.locator("svg")).toHaveAttribute("data-sticker", id);
    expect(await sticker.evaluate((b) => getComputedStyle(b).color)).toBe(await token(page, varName));
    const state = await tint(colour);
    expect(state.image).toContain(state.expected);
    expect(state.border).toBe(await token(page, "--accent-action"));
  }

  await sticker.click();
  sticker = page.getByRole("button", { name: "Set sticker for Checkout migration; current sticker: No sticker" });
  await expect(sticker.locator("svg")).toHaveAttribute("data-sticker", "none");
  expect((await tint()).image).toBe("none");
  await expect(page.getByRole("status")).toHaveText("No sticker");

  await page.evaluate(() => window.sessionRailBridge.failNext());
  await sticker.click();
  const alert = page.getByRole("alert");
  await expect(alert).toHaveText("Sticker could not be changed");
  await expect(sticker).not.toHaveAttribute("aria-busy", "true");
  expect(await alert.evaluate((n) => Boolean(n.closest(".row")?.querySelector(".sticker")))).toBe(true);

  await sticker.click();
  await page.evaluate(() => window.sessionRailBridge.saveStickerLabels({ star: "Ship today", bookmark: "Read after launch", question: "Needs an answer", exclamation: "Broken here" }));
  sticker = page.getByRole("button", { name: "Change sticker for Checkout migration; current sticker: Blue star — Ship today" });
  await expect(sticker).toBeVisible();
  await sticker.click();
  await expect(page.getByRole("status")).toHaveText("Read after launch");

  await page.evaluate(() => {
    window.sessionRailBridge.saveStickers([{ id: "a1b2c3d4", colour: "pink", symbol: "heart", label: "Ship it" }]);
    window.sessionRail.stickerChanged("checkout", "a1b2c3d4");
  });
  sticker = page.getByRole("button", { name: "Change sticker for Checkout migration; current sticker: Pink heart — Ship it" });
  await expect(sticker.locator("svg")).toHaveAttribute("data-sticker", "heart");
  expect(await sticker.evaluate((b) => getComputedStyle(b).color)).toBe("rgb(245, 189, 230)");
  await page.evaluate(() => window.sessionRailBridge.saveStickers([]));
  await expect(page.locator(".row").first().locator(".sticker svg")).toHaveAttribute("data-sticker", "none");
});

test("committed feedback anchors, auto-hides, stays inside 160px/200px rail, wraps long words, and flips at scrollport bottom", async ({ page }) => {
  await page.clock.install();
  await page.evaluate(() => window.sessionRail.setStickerLabels({ star: "Ship today" }));
  const row = page.locator(".row").first();
  const sticker = row.locator(".sticker");
  for (const width of [160, 200]) {
    await page.evaluate((w) => document.documentElement.style.setProperty("--w-rail", `${w}px`), width);
    const boxes = await row.evaluate((el) => {
      const r = el.getBoundingClientRect();
      const t = el.querySelector(".text").getBoundingClientRect();
      const s = el.querySelector(".sticker").getBoundingClientRect();
      return { topGap: s.top - r.top, rightGap: r.right - s.right, textRight: t.right, stickerLeft: s.left, w: s.width, h: s.height };
    });
    expect(boxes.textRight).toBeLessThanOrEqual(boxes.stickerLeft);
    expect(boxes.topGap).toBeLessThanOrEqual(6);
    expect(boxes.rightGap).toBeLessThanOrEqual(4);
    expect(boxes.w).toBe(24);
    expect(boxes.h).toBe(24);
  }

  await sticker.click();
  const status = page.getByRole("status");
  await expect(status).toHaveText("Ship today");
  await expect(status).toHaveAttribute("aria-live", "polite");
  await expect(status).toHaveAttribute("aria-atomic", "true");
  await page.clock.fastForward(2500);
  await expect(status).toBeHidden();

  const unbroken = "NeedsFollowUpBeforeTheInternationalSubscriptionReleaseCanShip";
  await page.evaluate((m) => {
    document.documentElement.style.setProperty("--w-rail", "160px");
    window.sessionRail.setStickerLabels({ bookmark: m });
  }, unbroken);
  await sticker.click();
  await expect(status).toHaveText(unbroken);
  const dims = await status.evaluate((n) => ({ cw: n.clientWidth, sw: n.scrollWidth, ch: n.clientHeight, sh: n.scrollHeight }));
  expect(dims.sw).toBeLessThanOrEqual(dims.cw);
  expect(dims.sh).toBeLessThanOrEqual(dims.ch);
  const [railBox, fbBox] = await Promise.all([page.locator(".rail").boundingBox(), status.boundingBox()]);
  expect(fbBox.x).toBeGreaterThanOrEqual(railBox.x);
  expect(fbBox.x + fbBox.width).toBeLessThanOrEqual(railBox.x + railBox.width);

  await page.setViewportSize({ width: 1280, height: 420 });
  const list = page.getByLabel("Sessions");
  const bottomRow = page.locator(".row").nth(8);
  await bottomRow.evaluate((el) => {
    const sp = el.closest(".session-list");
    sp.scrollTop += el.getBoundingClientRect().bottom - sp.getBoundingClientRect().bottom;
  });
  const [listBox, rowBox] = await Promise.all([list.boundingBox(), bottomRow.boundingBox()]);
  await bottomRow.locator(".sticker").click();
  const flipped = bottomRow.getByRole("status");
  await expect(flipped).toHaveText("Ship today");
  const flippedBox = await flipped.boundingBox();
  expect(flippedBox.y + flippedBox.height).toBeLessThanOrEqual(rowBox.y);
  expect(flippedBox.y).toBeGreaterThanOrEqual(listBox.y);
});

test("headlines, stage square footprint, unread dot gap, and crowded 200px fact layout", async ({ page }) => {
  const row = page.getByRole("button", { name: /^Checkout migration/ });
  const headline = (s) => page.evaluate((v) => window.sessionRail.headline(v), s);

  await page.evaluate(() => window.sessionRail.stateless());
  await expect(row.locator('[data-icon="running"]')).toHaveCount(1);

  const measure = () =>
    row.evaluate((el) => {
      const fact = el.querySelector(".facts .agents");
      const mark = fact.querySelector(".stage, [data-icon='running']");
      const box = (n) => { const { x, y, width, height } = n.getBoundingClientRect(); return { x, y, width, height }; };
      return { row: box(el), fact: box(fact), mark: box(mark) };
    });
  await headline({ state: "working", active: 2 });
  const iconBox = await measure();
  await headline({ state: "working", active: 2, stage: "implement" });
  await expect(row.locator(".facts .agents .square")).toHaveCount(1);
  await expect(row.locator('[data-icon="running"]')).toHaveCount(0);
  expect(await measure()).toEqual(iconBox);
  await page.waitForTimeout(100);
  expect(await measure()).toEqual(iconBox);

  await headline({ state: "your_turn", active: 0, attention: "unread" });
  const gap = await row.locator(".facts").evaluate((f) => f.querySelector(".fact.agents .label").getBoundingClientRect().left - f.querySelector(".unread-dot").getBoundingClientRect().right);
  expect(gap).toBeCloseTo(4, 0);

  for (const [summary, words] of [
    [{ state: "working", active: 3, tool: "Bash" }, "2 agents"],
    [{ state: "waiting_agents", active: 2 }, "1 agent"],
    [{ state: "working", active: 1, tool: "Bash" }, "Working"],
    [{ state: "working", active: 1 }, "Thinking"],
    [{ state: "waiting_agents", active: 1, coverage: "root" }, "Waiting on agents"],
  ]) {
    await headline(summary);
    await page.evaluate(() => window.sessionRail.counts(3, 5));
    await expect(row.locator(".fact.agents .label")).toHaveText(words);
    const g = await row.locator(".facts").evaluate((facts) => {
      const mark = facts.querySelector(".fact.agents .stage, .fact.agents [data-icon='running']").getBoundingClientRect();
      const label = facts.querySelector(".fact.agents .label").getBoundingClientRect();
      const counts = [...facts.querySelectorAll(".count-icon")];
      return { gap: label.left - mark.right, markLeft: mark.left, factsLeft: facts.getBoundingClientRect().left, labelRight: label.right, firstCountLeft: Math.min(...counts.map((c) => c.getBoundingClientRect().left)), counts: counts.map((c) => c.getAttribute("aria-label")) };
    });
    expect(g.gap, words).toBeLessThanOrEqual(4.5);
    expect(g.markLeft, words).toBeCloseTo(g.factsLeft, 0);
    expect(g.counts, words).toEqual(["3 docs", "5 todos"]);
    expect(g.labelRight, words).toBeLessThanOrEqual(g.firstCountLeft - 3.5);
  }

  await headline({ state: "needs_you", reason: "Which branch?", active: 1, attention: "unread" });
  await expect(row.locator(".fact.attention")).toHaveAttribute("title", "Needs you: Which branch?");
  await expect(row.locator('.fact.attention [data-icon="alert"]')).toHaveCount(1);

  await headline({ state: "working", active: 12, attention: "unread" });
  await page.evaluate(() => window.sessionRail.counts(14, 12));
  await expect(row.locator(".fact.agents .label")).toHaveText("11 agents");
  const crowded = await row.evaluate((item) => {
    const facts = item.querySelector(".facts");
    const label = item.querySelector(".fact.agents .label").getBoundingClientRect().toJSON();
    const counts = [...item.querySelectorAll(".facts .count-icon")].map((c) => ({ left: c.getBoundingClientRect().left, right: c.getBoundingClientRect().right, width: c.getBoundingClientRect().width, needs: c.scrollWidth }));
    return {
      tops: [...facts.querySelectorAll(".fact")].map((f) => f.getBoundingClientRect().top),
      label,
      counts,
      sticker: item.closest(".row").querySelector(".sticker").getBoundingClientRect().right,
    };
  });
  expect(new Set(crowded.tops).size).toBe(1);
  for (const c of crowded.counts) expect(c.width).toBeGreaterThanOrEqual(c.needs - 0.5);
  expect(crowded.label.right).toBeLessThanOrEqual(crowded.counts[0].left - 3.5);
  expect(crowded.counts[0].right).toBeLessThanOrEqual(crowded.counts[1].left - 3.5);
  expect(Math.abs(crowded.counts[1].right - crowded.sticker)).toBeLessThanOrEqual(0.5);
});

test("row context menu orders Reload/Switch/Unload, fits viewport edge, tracks active state, and unloads cleanly", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 420 });
  await page.locator(".row").first().locator(".sticker").click({ button: "right" });
  await expect(topLevel(page)).toHaveText(["Reload", "Switch profile", "Unload", "Reveal in Finder", "Clean up…"]);
  await page.getByRole("button", { name: "Reload" }).click();
  await expect.poll(() => page.evaluate(() => window.sessionRailBridge.calls())).toContainEqual({ method: "reload", slug: "checkout" });

  await page.getByRole("button", { name: /^Checkout migration ·/ }).evaluate((b) =>
    b.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, clientX: 1275, clientY: 415 })),
  );
  const box = await page.locator(".menu").boundingBox();
  expect(box.y).toBeGreaterThanOrEqual(8);
  expect(box.y + box.height).toBeLessThanOrEqual(420);
  expect(box.x + box.width).toBeLessThanOrEqual(1280);
  await page.keyboard.press("Escape");

  const row2 = page.getByRole("button", { name: /^Session 2 ·/ });
  await row2.click({ button: "right" });
  const unload = page.getByRole("button", { name: "Unload", exact: true });
  await expect(unload).toBeDisabled();
  await page.evaluate(() => window.sessionRail.load("session-2"));
  await expect(unload).toBeEnabled();
  await unload.click();
  await expect(page.locator(".menu")).toBeHidden();
  await expect(page.getByRole("button", { name: "Conversation focus" })).toBeFocused();
  await expect(row2.locator(".name")).toHaveCSS("color", await token(page, "--text-secondary"));
  await expect(page.getByRole("button", { name: /^Checkout migration ·/ })).toHaveAttribute("aria-current", "page");

  await page.evaluate(() => window.sessionRailBridge.failNextUnload());
  const checkout = page.getByRole("button", { name: /^Checkout migration ·/ });
  await checkout.click({ button: "right" });
  await page.getByRole("button", { name: "Unload", exact: true }).click();
  await expect(page.getByRole("alert")).toHaveText("Session could not be unloaded");
  await expect(checkout).toHaveAttribute("aria-current", "page");

  await checkout.click({ button: "right" });
  await page.getByRole("button", { name: "Unload", exact: true }).click();
  await expect(dashboardRow(page)).toHaveAttribute("aria-current", "page");
  await expect(page.locator('.session-list [aria-current="page"]')).toHaveCount(0);
  await expect(checkout.locator(".name")).toHaveCSS("color", await token(page, "--text-secondary"));
  await checkout.click();
  await expect(checkout).toHaveAttribute("aria-current", "page");
});

test("Switch profile submenu lists/disables current, switches rows, hides when inapplicable, and reports failures", async ({ page }) => {
  await openRowMenu(page, "Checkout migration");
  await topLevel(page).nth(1).hover();
  await expect(profileChoices(page).locator(".label")).toHaveText(["Default", "Work", "Home"]);
  const current = profileChoices(page).filter({ hasText: "Work" });
  await expect(current).toBeDisabled();
  await expect(current).toHaveClass(/active/);
  await expect(current.locator(".meta")).toHaveText("current");
  await current.evaluate((b) => b.click());
  expect(await page.evaluate(() => window.sessionRailBridge.calls())).toEqual([]);
  await page.keyboard.press("Escape");

  await openRowMenu(page, "Session 3");
  await topLevel(page).nth(1).hover();
  await expect(profileChoices(page).filter({ hasText: "Default" })).toBeDisabled();
  await profileChoices(page).filter({ hasText: "Work" }).click();
  await expect(page.locator(".menu")).toBeHidden();
  expect(await page.evaluate(() => window.sessionRailBridge.calls())).toEqual([{ method: "switchProfile", slug: "session-3", profile: "work" }]);

  await page.evaluate(() => window.sessionRailBridge.failNextSwitch());
  await openRowMenu(page, "Checkout migration");
  await topLevel(page).nth(1).hover();
  await profileChoices(page).filter({ hasText: "Home" }).click();
  await expect(page.getByRole("alert")).toHaveText("Profile could not be switched");

  await page.evaluate((m) => window.sessionRailBridge.failNextSwitch(m), "send the session one message before switching its profile");
  await openRowMenu(page, "Checkout migration");
  await topLevel(page).nth(1).hover();
  await profileChoices(page).filter({ hasText: "Home" }).click();
  await expect(page.getByRole("alert")).toHaveText("Send one message, then switch profile");

  const withoutSwitch = ["Reload", "Unload", "Reveal in Finder", "Clean up…"];
  await openRowMenu(page, "Session 2");
  await expect(topLevel(page)).toHaveText(withoutSwitch);
  await page.keyboard.press("Escape");
  await page.evaluate(() => window.sessionRail.setProfiles([{ runner: "claude", profiles: [] }]));
  await openRowMenu(page, "Checkout migration");
  await expect(topLevel(page)).toHaveText(withoutSwitch);
});

test("open refusals from rail and dashboard show reason on their row", async ({ page }) => {
  await page.evaluate(() => window.sessionRailBridge.failNextShow("no supported coding agent is installed"));
  await sessionButton(page, "Session 2").click();
  await expect(page.getByRole("alert")).toHaveText("Session could not be opened: no supported coding agent is installed");
  expect(await page.getByRole("alert").evaluate((n) => n.closest(".row")?.querySelector(".name")?.textContent)).toBe("Session 2");
  await expect(sessionButton(page, "Checkout migration")).toHaveAttribute("aria-current", "page");

  await page.evaluate(() => window.sessionRailBridge.failNextShow());
  await page.evaluate(() => window.sessionRail.openElsewhere("session-3"));
  await expect(page.getByRole("alert")).toHaveText("Session could not be opened");
  expect(await page.getByRole("alert").evaluate((n) => n.closest(".row")?.querySelector(".name")?.textContent)).toBe("Session 3");
});

test("pointer drag reorders without focus events, waits for commit, remaps shortcuts, and reports refusal", async ({ page }) => {
  const focus = page.getByRole("button", { name: "Conversation focus" });
  await focus.focus();
  await watchFocus(page);

  await page.evaluate(() => window.sessionRailBridge.deferReorder());
  const checkout = sessionButton(page, "Checkout migration");
  const second = sessionButton(page, "Session 2");
  await beginDrag(page, second, checkout);
  await expect(page.locator(".row.over")).toHaveCount(1);
  await expect(page.locator(".row.dragging")).toHaveCSS("opacity", "0.4");
  await page.mouse.up();
  await expect(page.locator(".row.over, .row.dragging")).toHaveCount(0);
  expect((await railOrder(page)).slice(0, 2)).toEqual(["Checkout migration", "Session 2"]);
  await page.evaluate(() => window.sessionRailBridge.completeReorder());
  await expect.poll(async () => (await railOrder(page)).slice(0, 2)).toEqual(["Session 2", "Checkout migration"]);
  await expect(second.locator(".avatar")).toHaveText("⌘1");
  await expect(checkout.locator(".avatar")).toHaveText("⌘2");
  await expect(focus).toBeFocused();
  expect(await page.evaluate(() => window.railFocusEvents)).toEqual([]);

  await page.evaluate(() => window.sessionRailBridge.failNextReorder());
  const beforeRefusal = await railOrder(page);
  await checkout.dragTo(second);
  await expect(page.getByRole("group", { name: "Checkout migration actions" }).getByRole("alert")).toHaveText("Session could not be moved");
  expect(await railOrder(page)).toEqual(beforeRefusal);

  await page.keyboard.press("Meta+1");
  await expect(second).toHaveAttribute("aria-current", "page");
});

test("drag cancels on Escape/pointercancel/lostpointercapture/blur and mid-drag row removal", async ({ page }) => {
  const checkout = sessionButton(page, "Checkout migration");
  for (const cancellation of ["Escape", "pointercancel", "lostpointercapture", "window blur"]) {
    await beginDrag(page, checkout, sessionButton(page, "Session 2"));
    await expect(page.locator(".row.over")).toHaveCount(1);
    if (cancellation === "Escape") await page.keyboard.press("Escape");
    else if (cancellation === "window blur") await page.evaluate(() => window.dispatchEvent(new Event("blur")));
    else if (cancellation === "pointercancel") {
      await checkout.evaluate((b) => b.dispatchEvent(new PointerEvent("pointercancel", { pointerId: 1 })));
    } else {
      await checkout.evaluate((b) => b.releasePointerCapture(1));
      const target = await sessionButton(page, "Session 2").boundingBox();
      await page.mouse.move(target.x + target.width / 2 + 1, target.y + target.height / 2);
    }
    await expect(page.locator(".row.over, .row.dragging")).toHaveCount(0);
    await page.mouse.up();
  }
  expect(await page.evaluate(() => window.sessionRailBridge.calls())).toEqual([]);

  await beginDrag(page, checkout, sessionButton(page, "Session 2"));
  await expect(page.locator(".row.over")).toHaveCount(1);
  await page.evaluate(() => window.sessionRail.remove("session-2"));
  await expect(page.locator(".row.over, .row.dragging")).toHaveCount(0);
  await page.mouse.up();

  await beginDrag(page, checkout, sessionButton(page, "Session 3"));
  await expect(page.locator(".row.over")).toHaveCount(1);
  await page.evaluate(() => window.sessionRail.remove("checkout"));
  await expect(page.locator(".row.over, .row.dragging")).toHaveCount(0);
  await page.mouse.up();
  expect(await page.evaluate(() => window.sessionRailBridge.calls())).toEqual([]);
});

test("clicks, small gestures, sticker drags, drop-probe overshoots, edge auto-scroll, and Dashboard row stay safe", async ({ page }) => {
  const focus = page.getByRole("button", { name: "Conversation focus" });
  await focus.focus();
  await watchFocus(page);

  const checkout = sessionButton(page, "Checkout migration");
  const second = sessionButton(page, "Session 2");
  expect(await checkout.evaluate((b) => b.draggable)).toBe(false);

  for (const probe of ["Input", "Textarea", "Editable"]) {
    const target = page.getByRole("textbox", { name: probe + " drop probe" });
    await checkout.dragTo(target);
    if (probe === "Editable") await expect(target).toHaveText("Editable unchanged");
    else await expect(target).toHaveValue(probe + " unchanged");
  }
  await beginDrag(page, second, dashboardRow(page));
  await expect(page.locator(".row.over")).toHaveCount(0);
  await page.mouse.up();
  expect(await page.evaluate(() => window.railFocusEvents)).toEqual([]);

  await beginDrag(page, dashboardRow(page), sessionButton(page, "Session 3"));
  await expect(page.locator(".row.dragging, .row.over")).toHaveCount(0);
  await page.mouse.up();
  expect(await page.evaluate(() => window.sessionRailBridge.calls())).toEqual([]);

  await page.locator(".row").first().locator(".sticker").dragTo(second);
  expect(await page.evaluate(() => window.sessionRailBridge.calls())).toEqual([]);
  await focus.focus();
  await watchFocus(page);

  const secondBox = await second.boundingBox();
  await page.mouse.move(secondBox.x + 20, secondBox.y + 20);
  await page.mouse.down();
  await page.mouse.move(secondBox.x + 22, secondBox.y + 20);
  await page.mouse.up();
  await expect(second).toHaveAttribute("aria-current", "page");
  await expect(focus).toBeFocused();
  expect(await page.evaluate(() => window.railFocusEvents)).toEqual([]);

  await dashboardRow(page).click();
  await expect(dashboardRow(page)).toHaveAttribute("aria-current", "page");
  await expect(dashboardRow(page).locator('[data-icon="dashboard"]')).toHaveCount(1);
  await expect(page.locator('.session-list [aria-current="page"]')).toHaveCount(0);

  await checkout.focus();
  await page.keyboard.press("Enter");
  await expect(checkout).toHaveAttribute("aria-current", "page");
  await expect(checkout).toBeFocused();

  await page.setViewportSize({ width: 1280, height: 420 });
  const from = await checkout.boundingBox();
  const list = page.getByLabel("Sessions", { exact: true });
  const box = await list.boundingBox();
  await page.mouse.move(from.x + 20, from.y + 20);
  await page.mouse.down();
  await page.mouse.move(box.x + 40, box.y + box.height - 5, { steps: 5 });
  await expect.poll(() => list.evaluate((el) => el.scrollTop)).toBeGreaterThan(100);
  await page.mouse.move(box.x + box.width + 40, box.y + 40);
  await expect(page.locator(".row.over")).toHaveCount(0);
  await page.mouse.up();
});
