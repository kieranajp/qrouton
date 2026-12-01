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

test.beforeEach(async ({ page }) => {
  await page.goto("/tests/session-rail.html");
  await page.waitForFunction(() => Boolean(window.sessionRail));
});

test("rows name one repository, count the rest, and state their facts at once", async ({ page }) => {
  const selected = page.getByRole("button", {
    name: "Checkout migration · acme/web +1 · Unread · 1 agent · 3 docs",
  });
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

  await expect(page.getByRole("button", { name: /Session 2 · No editing repositories/ })).toContainText(
    "No editing repositories",
  );
});

test("a session that is not running says how long it has been idle", async ({ page }) => {
  const idle = page.getByRole("button", { name: /^Session 2/ });
  await expect(idle).toContainText("Idle · 1d");
  await expect(idle).not.toContainText("Not running");
});

test("session and sticker actions are sibling native buttons with separate names", async ({ page }) => {
  const session = page.getByRole("button", { name: /^Checkout migration ·/ });
  const sticker = page.locator(".row").first().locator(".sticker");
  await expect(session).toBeVisible();
  await expect(sticker).toBeVisible();
  expect(
    await session.evaluate((button, stickerButton) => ({
      sameParent: button.parentElement === stickerButton.parentElement,
      nested: button.contains(stickerButton) || stickerButton.contains(button),
    }), await sticker.elementHandle()),
  ).toEqual({ sameParent: true, nested: false });
  await expect(sticker).toHaveAttribute(
    "title",
    "Set sticker",
  );
});

test("tooltips stay succinct while accessible names keep long session context", async ({ page }) => {
  const longName = "Checkout migration for the international subscription storefront";
  await page.evaluate((name) => window.sessionRail.rename("checkout", name), longName);
  const sticker = page.locator(".row").first().locator(".sticker");
  await expect(sticker).toHaveAttribute("title", "Set sticker");
  await expect(sticker).toHaveAccessibleName(
    `Set sticker for ${longName}; current sticker: No sticker`,
  );

  await sticker.click();
  await expect(sticker).toHaveAttribute("title", "Important");
  await expect(sticker).toHaveAccessibleName(
    `Change sticker for ${longName}; current sticker: Blue star — Important`,
  );
});

test("sticker activation never selects or shows its session", async ({ page }) => {
  const secondSticker = page.getByRole("button", {
    name: "Set sticker for Session 2; current sticker: No sticker",
  });
  await secondSticker.click();
  await expect(secondSticker).toHaveAttribute("aria-busy", "true");
  await expect(
    page.getByRole("button", {
      name: "Change sticker for Session 2; current sticker: Blue star — Important",
    }),
  ).toBeVisible();
  await expect(page.getByRole("button", { name: /^Checkout migration ·/ })).toHaveAttribute(
    "aria-current",
    "page",
  );
  expect(await page.evaluate(() => window.sessionRailBridge.calls())).toEqual([
    { method: "cycle", slug: "session-2" },
  ]);

  await page.getByRole("button", { name: /^Session 2 ·/ }).click();
  await expect(page.getByRole("button", { name: /^Session 2 ·/ })).toHaveAttribute(
    "aria-current",
    "page",
  );
  expect(await page.evaluate(() => window.sessionRailBridge.calls())).toEqual([
    { method: "cycle", slug: "session-2" },
    { method: "show", slug: "session-2" },
  ]);
});

test("pointer sticker activation preserves conversation focus", async ({ page }) => {
  const focus = page.getByRole("button", { name: "Conversation focus" });
  await focus.focus();
  const sticker = page.locator(".row").first().locator(".sticker");
  await sticker.click();
  await expect(focus).toBeFocused();
});

test("Tab reaches the sticker and Enter and Space each queue one activation", async ({ page }) => {
  const session = page.getByRole("button", { name: /^Checkout migration ·/ });
  await session.focus();
  await page.keyboard.press("Tab");
  const sticker = page.locator(".row").first().locator(".sticker");
  await expect(sticker).toBeFocused();

  await page.keyboard.press("Enter");
  await expect(sticker).toHaveAccessibleName(
    "Change sticker for Checkout migration; current sticker: Blue star — Important",
  );
  await page.keyboard.press("Space");
  await expect(sticker).toHaveAccessibleName(
    "Change sticker for Checkout migration; current sticker: Green bookmark — Read later",
  );
  await expect.poll(() => page.evaluate(() => window.sessionRailBridge.calls().length)).toBe(2);
});

test("the exact cycle renders fixed shapes and colours, including clear", async ({ page }) => {
  let sticker = page.getByRole("button", {
    name: "Set sticker for Checkout migration; current sticker: No sticker",
  });
  const states = [
    ["Blue star — Important", "Important", "--sticker-blue", "star"],
    ["Green bookmark — Read later", "Read later", "--sticker-green", "bookmark"],
    ["Orange question mark — Needs follow-up", "Needs follow-up", "--sticker-orange", "question"],
    ["Red exclamation mark — Has bugs", "Has bugs", "--sticker-red", "exclamation"],
  ];
  for (const [current, meaning, colour, id] of states) {
    await sticker.click();
    sticker = page.getByRole("button", { name: `Change sticker for Checkout migration; current sticker: ${current}` });
    await expect(sticker).toHaveAttribute("title", meaning);
    await expect(sticker.locator("svg")).toHaveAttribute("aria-hidden", "true");
    await expect(sticker.locator("svg")).toHaveAttribute("data-sticker", id);
    await expect(sticker.locator(`svg:has([d])`)).toHaveCount(1);
    expect(await sticker.evaluate((button) => getComputedStyle(button).color)).toBe(
      await token(page, colour),
    );
    expect(id).toBeTruthy();
  }

  await sticker.click();
  sticker = page.getByRole("button", {
    name: "Set sticker for Checkout migration; current sticker: No sticker",
  });
  await expect(sticker.locator("svg")).toHaveAttribute("data-sticker", "none");
  await expect(sticker.locator("path")).toHaveAttribute("fill", "none");
  await expect(sticker.locator("path")).toHaveAttribute("stroke", "currentColor");
  await expect(page.getByRole("status")).toHaveText("No sticker");
});

test("rapid activations stay ordered in one per-session queue", async ({ page }) => {
  await page.evaluate(() => window.sessionRailBridge.setDelay(80));
  const sticker = page.locator(".row").first().locator(".sticker");
  await sticker.click();
  await sticker.click();
  await sticker.click();
  await sticker.click();
  await expect(sticker).toHaveAttribute("aria-busy", "true");
  await expect(
    page.getByRole("button", {
      name: "Change sticker for Checkout migration; current sticker: Red exclamation mark — Has bugs",
    }),
  ).not.toHaveAttribute("aria-busy", "true");
  expect(await page.evaluate(() => window.sessionRailBridge.calls())).toEqual([
    { method: "cycle", slug: "checkout" },
    { method: "cycle", slug: "checkout" },
    { method: "cycle", slug: "checkout" },
    { method: "cycle", slug: "checkout" },
  ]);
});

test("committed feedback is anchored to its sticker and uses current meanings", async ({ page }) => {
  await page.evaluate(() => window.sessionRail.setStickerLabels({ star: "Ship today" }));
  const sticker = page.getByRole("button", {
    name: "Set sticker for Checkout migration; current sticker: No sticker",
  });
  await sticker.click();
  const status = page.getByRole("status");
  await expect(status).toHaveText("Ship today");
  await expect(status).toHaveAttribute("aria-live", "polite");
  await expect(status).toHaveAttribute("aria-atomic", "true");
  expect(await status.evaluate((node) => Boolean(node.closest(".row")?.querySelector(".sticker")))).toBe(true);
  await expect(status).toBeHidden({ timeout: 2500 });
});

test("a saved chrome label replacement updates an open rail without changing its sticker art", async ({ page }) => {
  let sticker = page.getByRole("button", {
    name: "Set sticker for Checkout migration; current sticker: No sticker",
  });
  await sticker.click();
  sticker = page.getByRole("button", {
    name: "Change sticker for Checkout migration; current sticker: Blue star — Important",
  });
  const before = await sticker.evaluate((button) => ({
    colour: getComputedStyle(button).color,
    shape: button.querySelector("svg")?.dataset.sticker,
  }));

  await page.evaluate(() =>
    window.sessionRailBridge.saveStickerLabels({
      star: "Ship today",
      bookmark: "Read after launch",
      question: "Needs an answer",
      exclamation: "Broken here",
    }),
  );

  sticker = page.getByRole("button", {
    name: "Change sticker for Checkout migration; current sticker: Blue star — Ship today",
  });
  await expect(sticker).toBeVisible();
  expect(
    await sticker.evaluate((button) => ({
      colour: getComputedStyle(button).color,
      shape: button.querySelector("svg")?.dataset.sticker,
    })),
  ).toEqual(before);

  await sticker.click();
  await expect(page.getByRole("status")).toHaveText("Read after launch");
});

test("empty and selected stickers stay usable at minimum and default rail widths", async ({ page }) => {
  const row = page.locator(".row").first();
  const sticker = row.locator(".sticker");
  const name = row.locator(".name");

  for (const width of [160, 200]) {
    await page.evaluate((value) =>
      document.documentElement.style.setProperty("--w-rail", `${value}px`),
    width);
    await expect(sticker).toBeVisible();
    const boxes = await row.evaluate((element) => {
      const rowBox = element.getBoundingClientRect();
      const textBox = element.querySelector(".text").getBoundingClientRect();
      const stickerBox = element.querySelector(".sticker").getBoundingClientRect();
      return {
        topGap: stickerBox.top - rowBox.top,
        rightGap: rowBox.right - stickerBox.right,
        textRight: textBox.right,
        stickerLeft: stickerBox.left,
        stickerWidth: stickerBox.width,
        stickerHeight: stickerBox.height,
      };
    });
    expect(boxes.textRight).toBeLessThanOrEqual(boxes.stickerLeft);
    expect(boxes.topGap).toBeLessThanOrEqual(6);
    expect(boxes.rightGap).toBeLessThanOrEqual(4);
    expect(boxes.stickerWidth).toBe(24);
    expect(boxes.stickerHeight).toBe(24);
    expect(
      await name.evaluate((element) => {
        const style = getComputedStyle(element);
        return [style.overflowX, style.textOverflow, style.whiteSpace];
      }),
    ).toEqual(["hidden", "ellipsis", "nowrap"]);
  }

  await expect(sticker.locator("svg")).toHaveAttribute("data-sticker", "none");
  await expect(sticker.locator("path")).toHaveAttribute("fill", "none");
  await sticker.click();
  await expect(sticker).toHaveAccessibleName(
    "Change sticker for Checkout migration; current sticker: Blue star — Important",
  );
  await expect(sticker.locator("svg")).toHaveAttribute("data-sticker", "star");
  await expect(sticker.locator("path")).toHaveAttribute("fill", "currentColor");
  const feedback = page.getByRole("status");
  await expect(feedback).toHaveText("Important");
  await page.evaluate(() => document.documentElement.style.setProperty("--w-rail", "160px"));
  await sticker.click();
  await expect(feedback).toHaveText("Read later");
  const longMeaning = "Needs follow-up with the international release notes";
  await page.evaluate((question) => window.sessionRail.setStickerLabels({ question }), longMeaning);
  await sticker.click();
  await expect(sticker).toHaveAttribute("title", longMeaning);
  await expect(feedback).toHaveText(longMeaning);
  const [railBox, feedbackBox] = await Promise.all([
    page.locator(".rail").boundingBox(),
    feedback.boundingBox(),
  ]);
  expect(feedbackBox.x).toBeGreaterThanOrEqual(railBox.x);
  expect(feedbackBox.x + feedbackBox.width).toBeLessThanOrEqual(railBox.x + railBox.width);
});

test("feedback flips above a fully visible row at the bottom of the scrollport", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 420 });
  const list = page.getByLabel("Sessions");
  const row = page.locator(".row").nth(8);
  await row.evaluate((element) => {
    const scrollport = element.closest(".session-list");
    const rowBox = element.getBoundingClientRect();
    const scrollBox = scrollport.getBoundingClientRect();
    scrollport.scrollTop += rowBox.bottom - scrollBox.bottom;
  });

  const [listBox, rowBox] = await Promise.all([list.boundingBox(), row.boundingBox()]);
  expect(rowBox.y).toBeGreaterThanOrEqual(listBox.y);
  expect(rowBox.y + rowBox.height).toBeLessThanOrEqual(listBox.y + listBox.height + 1);

  await row.locator(".sticker").click();
  const feedback = row.getByRole("status");
  await expect(feedback).toHaveText("Important");
  const feedbackBox = await feedback.boundingBox();
  expect(feedbackBox.y + feedbackBox.height).toBeLessThanOrEqual(rowBox.y);
  expect(feedbackBox.y).toBeGreaterThanOrEqual(listBox.y);
});

test("an unbroken configured meaning wraps inside 160px feedback", async ({ page }) => {
  const meaning = "NeedsFollowUpBeforeTheInternationalSubscriptionReleaseCanShip";
  await page.evaluate(({ meaning }) => {
    document.documentElement.style.setProperty("--w-rail", "160px");
    window.sessionRail.setStickerLabels({ star: meaning });
  }, { meaning });

  await page.locator(".row").first().locator(".sticker").click();
  const feedback = page.getByRole("status");
  await expect(feedback).toHaveText(meaning);
  const dimensions = await feedback.evaluate((node) => ({
    clientWidth: node.clientWidth,
    scrollWidth: node.scrollWidth,
    clientHeight: node.clientHeight,
    scrollHeight: node.scrollHeight,
  }));
  expect(dimensions.scrollWidth).toBeLessThanOrEqual(dimensions.clientWidth);
  expect(dimensions.scrollHeight).toBeLessThanOrEqual(dimensions.clientHeight);
});

test("a failed mutation keeps the icon and reports an anchored alert", async ({ page }) => {
  await page.evaluate(() => window.sessionRailBridge.failNext());
  const sticker = page.getByRole("button", {
    name: "Set sticker for Checkout migration; current sticker: No sticker",
  });
  await sticker.click();
  const alert = page.getByRole("alert");
  await expect(alert).toHaveText("Sticker could not be changed");
  await expect(sticker).toHaveAccessibleName(
    "Set sticker for Checkout migration; current sticker: No sticker",
  );
  await expect(sticker).not.toHaveAttribute("aria-busy", "true");
  expect(await alert.evaluate((node) => Boolean(node.closest(".row")?.querySelector(".sticker")))).toBe(true);
});

test("the sticker control shares the row context menu", async ({ page }) => {
  const sticker = page.getByRole("button", {
    name: "Set sticker for Checkout migration; current sticker: No sticker",
  });
  await sticker.click({ button: "right" });
  await expect(page.getByRole("button", { name: "Reveal in Finder" })).toBeVisible();
  await expect(page.getByRole("button", { name: "Clean up…" })).toBeVisible();
});

test("the row context menu leads with Reload and calls it for that row", async ({ page }) => {
  await page.getByRole("button", { name: /^Checkout migration ·/ }).click({ button: "right" });
  const reload = page.getByRole("button", { name: "Reload" });
  await expect(reload).toBeVisible();
  await expect(page.locator(".menu button.item").first()).toHaveText("Reload");
  await reload.click();
  await expect
    .poll(() => page.evaluate(() => window.sessionRailBridge.calls()))
    .toContainEqual({ method: "reload", slug: "checkout" });
});

test("the badge carries the row's state", async ({ page }) => {
  const avatar = (name) => page.getByRole("button", { name }).locator(".avatar");
  const background = (locator) =>
    locator.evaluate((element) => getComputedStyle(element).backgroundColor);

  expect(await background(avatar(/^Checkout migration/))).toBe(await token(page, "--accent-action"));
  expect(await background(avatar(/^Session 2/))).toBe("rgba(0, 0, 0, 0)");
});

// A centred label would sit off the left edge the badges below it share.
test("the Sessions label reads faint and starts on the badges' left edge", async ({ page }) => {
  const caps = page.locator(".caps", { hasText: "Sessions" }).first();
  expect(await caps.evaluate((el) => getComputedStyle(el).color)).toBe(await token(page, "--text-faint"));
  const label = (await caps.boundingBox()).x;
  const badge = (await sessionButton(page, "Session 2").locator(".avatar").boundingBox()).x;
  expect(Math.abs(label - badge)).toBeLessThan(1);
});

// A band the row filled would put its border against the titlebar; a row without border-box runs two pixels past the Dashboard row.
test("the Dashboard row stands clear of the rail's top and matches the session rows' width and left edge", async ({ page }) => {
  const rail = await page.locator(".rail").boundingBox();
  const home = await dashboardRow(page).boundingBox();
  expect(home.y - rail.y).toBeGreaterThanOrEqual(12);
  const row = await page.locator('[data-session-slug="session-2"]').boundingBox();
  expect(row.x).toBeCloseTo(home.x, 0);
  expect(row.width).toBeCloseTo(home.width, 0);
  const tile = await dashboardRow(page).locator(".tile").boundingBox();
  const badge = await sessionButton(page, "Session 2").locator(".avatar").boundingBox();
  expect(tile.x).toBeCloseTo(badge.x, 0);
  expect(tile.width).toBeCloseTo(badge.width, 0);
});

test("a summary without a root state counts subagents the same way", async ({ page }) => {
  await page.evaluate(() => window.sessionRail.stateless());
  const row = page.getByRole("button", { name: /Checkout migration .* 1 agent · 3 docs/ });
  const runningPip = row.locator('[data-icon="running"]');
  await expect(runningPip).toHaveCount(1);
  expect(await runningPip.evaluate((pip) => getComputedStyle(pip).color)).toBe(
    await token(page, "--state-running"),
  );
});

test("a live lead's stage square replaces the running icon", async ({ page }) => {
  const row = page.getByRole("button", { name: /^Checkout migration · / });
  await page.evaluate(() => window.sessionRail.headline({ state: "working", active: 2, stage: "implement" }));
  const square = row.locator(".facts .agents .square");
  await expect(square).toHaveCount(1);
  await expect(row.locator('[data-icon="running"]')).toHaveCount(0);
  expect(await square.evaluate((el) => getComputedStyle(el).backgroundColor)).toBe(
    await page.evaluate(() => {
      const probe = document.createElement("span");
      probe.style.color = "var(--state-success)";
      document.body.append(probe);
      const colour = getComputedStyle(probe).color;
      probe.remove();
      return colour;
    }),
  );

  await page.evaluate(() => window.sessionRail.headline({ state: "working", active: 2 }));
  await expect(row.locator('[data-icon="running"]')).toHaveCount(1);
  await expect(row.locator(".square")).toHaveCount(0);
});

test("the stage square keeps the running icon's footprint", async ({ page }) => {
  const row = page.getByRole("button", { name: /^Checkout migration · / });
  const measure = () =>
    row.evaluate((el) => {
      const fact = el.querySelector(".facts .agents");
      const mark = fact.querySelector(".stage, [data-icon='running']");
      const box = (node) => {
        const { x, y, width, height } = node.getBoundingClientRect();
        return { x, y, width, height };
      };
      return { row: box(el), fact: box(fact), mark: box(mark) };
    });
  await page.evaluate(() => window.sessionRail.headline({ state: "working", active: 2 }));
  await expect(row.locator('[data-icon="running"]')).toHaveCount(1);
  const icon = await measure();
  await page.evaluate(() => window.sessionRail.headline({ state: "working", active: 2, stage: "plan" }));
  await expect(row.locator(".stage")).toHaveCount(1);
  const square = await measure();
  expect(square).toEqual(icon);
  await page.waitForTimeout(900);
  expect(await measure()).toEqual(icon);
});

test("the rail holds sessions only; the repositories moved to the Overview", async ({ page }) => {
  await expect(page.getByLabel("Selected session details")).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Add repos" })).toHaveCount(0);
});

test("the anything-new buttons are cubes that sink when pressed", async ({ page }) => {
  for (const name of ["New session"]) {
    const cube = page.getByRole("button", { name });
    const style = await cube.evaluate((el) => {
      const computed = getComputedStyle(el);
      return { shadow: computed.boxShadow, border: computed.borderTopStyle };
    });
    expect(style.shadow).not.toBe("none");
    expect(style.border).toBe("solid");
  }
});

test("sessions take the rail", async ({ page }) => {
  const sessions = page.getByLabel("Sessions");
  const box = async (locator) =>
    locator.evaluate((element) => ({
      clientHeight: element.clientHeight,
      scrollHeight: element.scrollHeight,
      scrollTop: element.scrollTop,
    }));

  // Sessions is the only greedy child, so it is the list that overflows.
  expect((await box(sessions)).scrollHeight).toBeGreaterThan((await box(sessions)).clientHeight);
  await sessions.evaluate((element) => element.scrollTo(0, element.scrollHeight));
  expect((await box(sessions)).scrollTop).toBeGreaterThan(0);
});

test("New session stays pinned below the scrolling list", async ({ page }) => {
  const sessions = page.getByLabel("Sessions");
  const create = page.getByRole("button", { name: "New session" });
  const viewport = page.viewportSize();

  await expect(create).toBeInViewport();
  const before = await create.boundingBox();
  const list = await sessions.boundingBox();
  expect(before.y).toBeGreaterThanOrEqual(list.y + list.height);

  await sessions.evaluate((element) => element.scrollTo(0, element.scrollHeight));
  expect(await sessions.evaluate((element) => element.scrollTop)).toBeGreaterThan(0);

  await expect(create).toBeInViewport();
  const after = await create.boundingBox();
  expect(after).toEqual(before);
  expect(after.y + after.height).toBeLessThanOrEqual(viewport.height);
});

test("a row's headline says what its root is doing", async ({ page }) => {
  const row = () => page.getByRole("button", { name: /^Checkout migration/ });
  const headline = (summary) => page.evaluate((s) => window.sessionRail.headline(s), summary);

  await headline({ state: "working", active: 3, tool: "Bash" });
  await expect(row().locator(".fact.agents")).toHaveText("2 agents");
  await expect(row().locator(".fact.tool")).toHaveCount(0);
  await expect(row()).not.toContainText("Bash");

  await headline({ state: "waiting_agents", active: 3 });
  await expect(row().locator(".fact.agents")).toHaveText("2 agents");
  await expect(row()).not.toContainText("Waiting on agents");
  await headline({ state: "waiting_agents", active: 2 });
  await expect(row().locator(".fact.agents")).toHaveText("1 agent");
  await headline({ state: "working", active: 1, tool: "Bash" });
  await expect(row().locator(".fact.agents")).toHaveText("Working");
  await headline({ state: "working", active: 1 });
  await expect(row().locator(".fact.agents")).toHaveText("Thinking");

  await headline({ state: "needs_you", reason: "Which branch should I cut from?", active: 1, attention: "unread" });
  const attention = row().locator(".fact.attention");
  await expect(attention.getByRole("img", { name: "Needs you" })).toBeVisible();
  await expect(attention).toHaveAttribute("title", "Needs you: Which branch should I cut from?");
  expect(await attention.evaluate((el) => getComputedStyle(el).color)).toBe(await token(page, "--attention-needs-you"));
  await expect(attention.locator('[data-icon="alert"]')).toHaveCount(1);

  await headline({ state: "your_turn", active: 1 });
  await expect(row().locator(".fact.agents")).toHaveText(/Your turn/);

  await headline({ state: "idle", active: 1, coverage: "root" });
  await expect(row().locator(".fact.agents")).toHaveText(/Idle/);
});

// Catches a squeezed status: the unread dot or needs-you mark shrunk out of sight, a count shrunk or drawn over another
// (the agent words truncate instead), or the facts wrapping onto a second line at the default rail width.
test("attention mark, agents, docs and todos share one line at the rail's width with every piece whole", async ({ page }) => {
  const row = page.getByRole("button", { name: /^Checkout migration/ });
  await expect.poll(() => page.locator(".rail").evaluate((el) => el.getBoundingClientRect().width)).toBe(200);
  const cases = [];
  for (const [state, docs, todos] of [["waiting_agents", 3, 5], ["waiting_agents", 14, 12], ["working", 14, 12]]) {
    cases.push({ state, docs, todos, attention: "unread", mark: "Unread", subagents: true });
  }
  for (const [docs, todos] of [[3, 5], [14, 12]]) {
    cases.push({ state: "needs_you", docs, todos, attention: "unread", mark: "Needs you", subagents: false });
  }
  for (const { state, docs, todos, attention, mark, subagents } of cases) {
    await page.evaluate(([state, docs, todos, attention]) => {
      window.sessionRail.headline({ state, active: 3, attention });
      window.sessionRail.counts(docs, todos);
    }, [state, docs, todos, attention]);
    await expect(row.getByRole("img", { name: mark, exact: true })).toBeVisible();
    if (subagents) await expect(row.locator(".fact.agents")).toContainText("2 agents");
    await expect(row.getByRole("img", { name: `${docs} docs` })).toHaveText(String(docs));
    await expect(row.getByRole("img", { name: `${todos} todos` })).toHaveText(String(todos));
    const layout = await row.locator(".facts").evaluate((facts) => {
      const box = (node) => node.getBoundingClientRect().toJSON();
      return {
        facts: box(facts),
        tops: [...facts.querySelectorAll(".fact")].map((fact) => box(fact).top),
        pieces: [...facts.querySelectorAll("svg, .number, .label, .unread-dot")].map((piece) => box(piece)).filter((piece) => piece.width > 0),
        marks: [...facts.querySelectorAll(".unread-dot, .alert svg")].map((piece) => box(piece).width),
        counts: [...facts.querySelectorAll(".count-icon")].map((count) => ({ width: count.getBoundingClientRect().width, needs: count.scrollWidth })),
      };
    });
    expect(new Set(layout.tops).size).toBe(1);
    const markColour = await row.locator(".fact.unread, .fact.attention").evaluate((el) => getComputedStyle(el).color);
    expect(markColour).toBe(await token(page, mark === "Unread" ? "--attention-unread" : "--attention-needs-you"));
    expect(markColour).toBe(mark === "Unread" ? "rgb(238, 212, 159)" : "rgb(237, 135, 150)");
    expect(layout.marks).toHaveLength(1);
    expect(layout.marks[0]).toBeGreaterThanOrEqual(6);
    for (const [at, piece] of layout.pieces.entries()) {
      expect(piece.left).toBeGreaterThanOrEqual(layout.facts.left - 0.5);
      expect(piece.right, `${mark} ${state} ${docs}/${todos}`).toBeLessThanOrEqual(layout.facts.right + 1);
      if (at > 0) expect(piece.left).toBeGreaterThanOrEqual(layout.pieces[at - 1].right - 0.5);
    }
    expect(layout.counts).toHaveLength(2);
    for (const count of layout.counts) expect(count.width).toBeGreaterThanOrEqual(count.needs - 0.5);
  }
});

// Catches the agent count drifting back into the right-hand group as an icon, or the pulse standing with no word beside it.
test("agent words sit left beside the mark, and the right-hand group holds only doc and todo counts", async ({ page }) => {
  const row = page.getByRole("button", { name: /^Checkout migration/ });
  const headline = (summary) => page.evaluate((s) => window.sessionRail.headline(s), summary);
  const geometry = () =>
    row.locator(".facts").evaluate((facts) => {
      const mark = facts.querySelector(".fact.agents .stage, .fact.agents [data-icon='running']").getBoundingClientRect();
      const label = facts.querySelector(".fact.agents .label").getBoundingClientRect();
      const counts = [...facts.querySelectorAll(".count-icon")];
      return {
        gap: label.left - mark.right,
        words: facts.querySelector(".fact.agents .label").textContent,
        counts: counts.map((count) => count.getAttribute("aria-label")),
        firstCountLeft: Math.min(...counts.map((count) => count.getBoundingClientRect().left)),
        labelRight: label.right,
        markLeft: mark.left,
        factsLeft: facts.getBoundingClientRect().left,
      };
    });
  await expect.poll(() => page.locator(".rail").evaluate((el) => el.getBoundingClientRect().width)).toBe(200);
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
    const g = await geometry();
    expect(g.words).toBe(words);
    expect(g.gap, words).toBeLessThanOrEqual(4.5);
    expect(g.markLeft, words).toBeCloseTo(g.factsLeft, 0);
    expect(g.counts, words).toEqual(["3 docs", "5 todos"]);
    expect(g.labelRight, words).toBeLessThanOrEqual(g.firstCountLeft - 3.5);
  }
});

// Catches the agent words pushing a count out of sight or over a neighbour in the crowded 200px case; they truncate instead.
test("crowded rows truncate the agent words and keep every count whole and flush under the star", async ({ page }) => {
  const row = page.getByRole("button", { name: /^Checkout migration/ });
  await expect.poll(() => page.locator(".rail").evaluate((el) => el.getBoundingClientRect().width)).toBe(200);
  await page.evaluate(() => {
    window.sessionRail.headline({ state: "working", active: 12, attention: "unread" });
    window.sessionRail.counts(14, 12);
  });
  await expect(row.locator(".fact.agents .label")).toHaveText("11 agents");
  const layout = await row.evaluate((item) => {
    const label = item.querySelector(".fact.agents .label");
    const counts = [...item.querySelectorAll(".facts .count-icon")].map((count) => {
      const box = count.getBoundingClientRect();
      return { left: box.left, right: box.right, width: box.width, needs: count.scrollWidth };
    });
    return {
      label: label.getBoundingClientRect().toJSON(),
      counts,
      sticker: item.closest(".row").querySelector(".sticker").getBoundingClientRect().right,
    };
  });
  expect(layout.counts).toHaveLength(2);
  for (const count of layout.counts) expect(count.width).toBeGreaterThanOrEqual(count.needs - 0.5);
  expect(layout.label.right).toBeLessThanOrEqual(layout.counts[0].left - 3.5);
  expect(layout.counts[0].right).toBeLessThanOrEqual(layout.counts[1].left - 3.5);
  expect(Math.abs(layout.counts[1].right - layout.sticker)).toBeLessThanOrEqual(0.5);
  expect(layout.label.width).toBeGreaterThan(0);
});

// Catches the new-docs fact reverting to words, losing its token colour, or the icon drifting from its number or trailing it.
test("the new-docs fact is a document icon then a number in the guided colour, tight together", async ({ page }) => {
  const fact = page.getByRole("button", { name: /^Checkout migration/ }).locator(".fact.docs");
  await expect(fact).toHaveCSS("color", await token(page, "--state-guided"));
  await expect(fact.locator("svg")).toHaveCSS("color", await token(page, "--state-guided"));
  const geometry = await fact.evaluate((el) => {
    const number = el.querySelector(".number").getBoundingClientRect();
    const icon = el.querySelector("svg").getBoundingClientRect();
    const box = el.getBoundingClientRect();
    return { gap: number.left - icon.right, iconFirst: icon.left < number.left, centre: Math.abs((number.top + number.bottom) / 2 - (icon.top + icon.bottom) / 2), size: icon.width, height: box.height };
  });
  expect(geometry.iconFirst).toBe(true);
  expect(geometry.gap).toBeLessThanOrEqual(3);
  expect(geometry.centre).toBeLessThanOrEqual(2);
  expect(geometry.size).toBe(12);
});

// Catches the todo fact reverting to words, drifting off the todo token, or the cards and rail disagreeing on its look.
test("the todo fact is a clipboard icon then a number in the todo colour, labelled in full", async ({ page }) => {
  const row = page.getByRole("button", { name: /^Session 2 · .* 7 todos$/ });
  const fact = row.locator(".fact.todos");
  await expect(fact).toHaveText("7");
  await expect(fact.locator('[data-icon="clipboard"]')).toHaveCount(1);
  await expect(fact.getByRole("img", { name: "7 todos" })).toHaveAttribute("title", "7 todos");
  await expect(fact).toHaveCSS("color", await token(page, "--artifact-todo"));
  await expect(fact.locator("svg")).toHaveCSS("color", await token(page, "--artifact-todo"));
  await expect(page.getByRole("button", { name: /^Checkout migration/ }).locator(".fact.todos")).toHaveCount(0);
});

test("attention is an alert mark and docs an icon count that share a line a normal gap apart", async ({ page }) => {
  const row = () => page.getByRole("button", { name: /^Checkout migration/ });
  const headline = (summary) => page.evaluate((s) => window.sessionRail.headline(s), summary);
  await expect.poll(() => page.locator(".rail").evaluate((el) => el.getBoundingClientRect().width)).toBe(200);
  await headline({ state: "needs_you", active: 1, attention: "unread" });
  const facts = row().locator(".facts");
  await expect(facts.locator(".fact")).toHaveText(["", "3"]);
  await expect(facts.locator(".fact.attention").getByRole("img", { name: "Needs you" })).toBeVisible();
  await expect(facts.locator(".fact.docs [data-icon]")).toHaveCount(1);

  const layout = await facts.evaluate((el) => {
    const line = parseFloat(getComputedStyle(el).fontSize) * 2;
    const item = el.closest(".item").getBoundingClientRect();
    return {
      line,
      left: el.getBoundingClientRect().left,
      item,
      facts: [...el.querySelectorAll(".fact")].map((fact) => {
        const box = fact.getBoundingClientRect();
        return { left: box.left, right: box.right, top: box.top, bottom: box.bottom, height: box.height, clipped: fact.scrollWidth > fact.clientWidth };
      }),
    };
  });
  for (const fact of layout.facts) {
    expect(fact.height).toBeLessThan(layout.line);
    expect(fact.clipped).toBe(false);
    expect(fact.bottom).toBeLessThanOrEqual(layout.item.bottom);
  }
  expect(layout.facts[0].left).toBeCloseTo(layout.left, 0);
  expect(layout.facts[1].top).toBeCloseTo(layout.facts[0].top, 0);
  expect(layout.facts[1].left - layout.facts[0].right).toBeGreaterThanOrEqual(3.5);
});

// Catches counts left-packing after the status word, which starts them at a different x on every row.
test("each row's count group ends flush with the sticker's right edge", async ({ page }) => {
  const row = page.getByRole("button", { name: /^Checkout migration/ });
  for (const [docs, todos] of [[1, 0], [4, 6], [7, 10], [14, 12], [3, 0]]) {
    await page.evaluate(([docs, todos]) => window.sessionRail.counts(docs, todos), [docs, todos]);
    await expect(row.getByRole("img", { name: `${docs} ${docs === 1 ? "doc" : "docs"}` })).toBeVisible();
    const edges = await row.evaluate((item) => {
      const group = item.closest(".row");
      const counts = [...item.querySelectorAll(".facts .count-icon")].map((count) => count.getBoundingClientRect().right);
      const word = item.querySelector(".facts .fact.agents .label, .facts .fact.unread");
      return {
        last: Math.max(...counts),
        sticker: group.querySelector(".sticker").getBoundingClientRect().right,
        wordRight: word ? word.getBoundingClientRect().right : 0,
        firstCount: Math.min(...[...item.querySelectorAll(".facts .count-icon")].map((count) => count.getBoundingClientRect().left)),
      };
    });
    expect(Math.abs(edges.last - edges.sticker), `${docs}/${todos}`).toBeLessThanOrEqual(0.5);
    expect(edges.firstCount - edges.wordRight, `${docs}/${todos}`).toBeGreaterThanOrEqual(3.5);
  }
});

// Catches the unread dot crowding the status word again (a negative margin once left it 2px away).
test("the unread dot sits 4px before the status word", async ({ page }) => {
  const row = page.getByRole("button", { name: /^Checkout migration/ });
  await page.evaluate(() => window.sessionRail.headline({ state: "your_turn", active: 0, attention: "unread" }));
  const gap = await row.locator(".facts").evaluate((facts) => {
    const dot = facts.querySelector(".unread-dot").getBoundingClientRect();
    const word = facts.querySelector(".fact.agents .label").getBoundingClientRect();
    return word.left - dot.right;
  });
  expect(gap).toBeCloseTo(4, 0);
});

test("a user-defined sticker draws its own colour and symbol, and a removed one draws none", async ({ page }) => {
  await page.evaluate(() => {
    window.sessionRailBridge.saveStickers([{ id: "a1b2c3d4", colour: "pink", symbol: "heart", label: "Ship it" }]);
    window.sessionRail.stickerChanged("checkout", "a1b2c3d4");
  });
  let sticker = page.getByRole("button", {
    name: "Change sticker for Checkout migration; current sticker: Pink heart — Ship it",
  });
  await expect(sticker.locator("svg")).toHaveAttribute("data-sticker", "heart");
  expect(await sticker.evaluate((button) => getComputedStyle(button).color)).toBe("rgb(245, 189, 230)");

  await page.evaluate(() => window.sessionRailBridge.saveStickers([]));
  sticker = page.getByRole("button", {
    name: "Set sticker for Checkout migration; current sticker: No sticker",
  });
  await expect(sticker.locator("svg")).toHaveAttribute("data-sticker", "none");
});

test("Unload follows Reload and the expanded menu fits near the viewport edge", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 420 });
  await page.getByRole("button", { name: /^Checkout migration ·/ }).evaluate((button) => {
    button.dispatchEvent(new MouseEvent("contextmenu", {
      bubbles: true, clientX: 1275, clientY: 415,
    }));
  });
  await expect(page.locator(".menu > div > button.item")).toHaveText([
    "Reload", "Switch profile", "Unload", "Reveal in Finder", "Clean up…",
  ]);
  await expect(page.getByRole("button", { name: "Unload", exact: true })).toBeEnabled();
  const box = await page.locator(".menu").boundingBox();
  expect(box.y).toBeGreaterThanOrEqual(8);
  expect(box.y + box.height).toBeLessThanOrEqual(420);
  expect(box.x + box.width).toBeLessThanOrEqual(1280);
});

test("Unload stays disabled for inactive rows and tracks an open menu's current terminal", async ({ page }) => {
  const row = page.getByRole("button", { name: /^Session 2 ·/ });
  await row.click({ button: "right" });
  const unload = page.getByRole("button", { name: "Unload", exact: true });
  await expect(unload).toBeDisabled();
  await unload.evaluate((button) => button.click());
  expect(await page.evaluate(() => window.sessionRailBridge.calls())).toEqual([]);
  await page.evaluate(() => window.sessionRail.load("session-2"));
  await expect(unload).toBeEnabled();
  await page.evaluate(() => window.sessionRail.unloaded("session-2"));
  await expect(unload).toBeDisabled();
  await page.keyboard.press("Escape");
  await expect(page.locator(".menu")).toBeHidden();
  await expect(page.getByRole("button", { name: "Conversation focus" })).toBeFocused();
});

test("unloading a background row sends its slug, dims it and preserves selection and focus", async ({ page }) => {
  await page.evaluate(() => window.sessionRail.load("session-2"));
  const row = page.getByRole("button", { name: /^Session 2 ·/ });
  await row.click({ button: "right" });
  await page.getByRole("button", { name: "Unload", exact: true }).click();
  await expect(page.locator(".menu")).toBeHidden();
  await expect(page.getByRole("button", { name: "Conversation focus" })).toBeFocused();
  await expect(row.locator(".name")).toHaveCSS("color", await token(page, "--text-secondary"));
  await expect(row).toContainText("Idle · 1d");
  await expect(page.getByRole("button", { name: /^Checkout migration ·/ })).toHaveAttribute(
    "aria-current", "page",
  );
  expect(await page.evaluate(() => window.sessionRailBridge.calls())).toEqual([
    { method: "unload", slug: "session-2" },
  ]);
});

test("unloading the selected row lands on the dashboard and leaves a dimmed resumable row", async ({ page }) => {
  await page.getByRole("button", { name: /^Session 2 ·/ }).click();
  await page.getByRole("button", { name: /^Checkout migration ·/ }).click();
  const checkout = page.getByRole("button", { name: /^Checkout migration ·/ });
  const second = page.getByRole("button", { name: /^Session 2 ·/ });
  await checkout.click({ button: "right" });
  await page.getByRole("button", { name: "Unload", exact: true }).click();
  await expect(page.getByRole("button", { name: "Dashboard", exact: true })).toHaveAttribute("aria-current", "page");
  await expect(page.locator('.session-list [aria-current="page"]')).toHaveCount(0);
  await expect(checkout.locator(".name")).toHaveCSS("color", await token(page, "--text-secondary"));
  await expect(second).toBeVisible();
  await expect(page.getByRole("button", { name: "Conversation focus" })).toBeFocused();
  await checkout.click();
  await expect(checkout).toHaveAttribute("aria-current", "page");
  await checkout.click({ button: "right" });
  await expect(page.getByRole("button", { name: "Unload", exact: true })).toBeEnabled();
});

test("an Unload refusal leaves the row loaded and returns focus with row feedback", async ({ page }) => {
  await page.evaluate(() => window.sessionRailBridge.failNextUnload());
  const row = page.getByRole("button", { name: /^Checkout migration ·/ });
  await row.click({ button: "right" });
  await page.getByRole("button", { name: "Unload", exact: true }).click();
  await expect(page.getByRole("button", { name: "Conversation focus" })).toBeFocused();
  await expect(page.getByRole("alert")).toHaveText("Session could not be unloaded");
  await expect(row).toHaveAttribute("aria-current", "page");
  expect(await page.getByRole("alert").evaluate((node) => node.closest(".row")?.querySelector(".name")?.textContent)).toBe("Checkout migration");
  await row.click({ button: "right" });
  await expect(page.getByRole("button", { name: "Unload", exact: true })).toBeEnabled();
});

// Catches a rejected open (bad runner, no agent installed) vanishing, leaving the click looking dead.
test("a row click whose open is refused shows the reason on that row", async ({ page }) => {
  await page.evaluate(() => window.sessionRailBridge.failNextShow("no supported coding agent is installed"));
  await sessionButton(page, "Session 2").click();
  await expect(page.getByRole("alert")).toHaveText("Session could not be opened: no supported coding agent is installed");
  expect(await page.getByRole("alert").evaluate((node) => node.closest(".row")?.querySelector(".name")?.textContent)).toBe("Session 2");
  await expect(sessionButton(page, "Checkout migration")).toHaveAttribute("aria-current", "page");
});

// Catches the dashboard cards opening a session by a path that skips the rail's failure notice.
test("an open started outside the rail reports its refusal on the rail row", async ({ page }) => {
  await page.evaluate(() => window.sessionRailBridge.failNextShow());
  await page.evaluate(() => window.sessionRail.openElsewhere("session-3"));
  await expect(page.getByRole("alert")).toHaveText("Session could not be opened");
  expect(await page.getByRole("alert").evaluate((node) => node.closest(".row")?.querySelector(".name")?.textContent)).toBe("Session 3");
});

const sessionButton = (page, name) => page.getByRole("button", { name: new RegExp("^" + name + " ·") });
const railOrder = (page) => page.locator(".session-list .name").allTextContents();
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

test("pointer dragging moves loaded and dimmed sessions without any focus or blur events", async ({ page }) => {
  const focus = page.getByRole("button", { name: "Conversation focus" });
  await focus.focus();
  await watchFocus(page);
  const checkout = sessionButton(page, "Checkout migration");
  const third = sessionButton(page, "Session 3");
  await checkout.dragTo(third);
  await expect.poll(() => railOrder(page)).toEqual([
    "Session 2", "Session 3", "Checkout migration",
    ...Array.from({ length: 9 }, (_, i) => "Session " + (i + 4)),
  ]);
  await third.dragTo(sessionButton(page, "Session 2"));
  await expect.poll(() => railOrder(page)).toEqual([
    "Session 3", "Session 2", "Checkout migration",
    ...Array.from({ length: 9 }, (_, i) => "Session " + (i + 4)),
  ]);
  await expect(focus).toBeFocused();
  await expect(checkout).toHaveAttribute("aria-current", "page");
  expect(await page.evaluate(() => window.railFocusEvents)).toEqual([]);
  expect(await page.evaluate(() => window.sessionRailBridge.calls())).toEqual([
    { method: "reorder", slug: "checkout", targetSlug: "session-3" },
    { method: "reorder", slug: "session-3", targetSlug: "session-2" },
  ]);
});

test("reorder waits for committed chrome and remaps shortcuts to displayed positions", async ({ page }) => {
  await page.evaluate(() => window.sessionRailBridge.deferReorder());
  const checkout = sessionButton(page, "Checkout migration");
  const second = sessionButton(page, "Session 2");
  await beginDrag(page, second, checkout);
  await expect(page.locator(".row.over")).toHaveCount(1);
  await expect(page.locator(".row.dragging")).toHaveCSS("opacity", "0.4");
  await page.mouse.up();
  await expect(page.locator(".row.over, .row.dragging")).toHaveCount(0);
  expect((await railOrder(page)).slice(0, 2)).toEqual(["Checkout migration", "Session 2"]);
  await expect.poll(() => page.evaluate(() => window.sessionRailBridge.calls())).toContainEqual(
    { method: "reorder", slug: "session-2", targetSlug: "checkout" },
  );
  await page.evaluate(() => window.sessionRailBridge.completeReorder());
  await expect.poll(() => railOrder(page)).toEqual([
    "Session 2", "Checkout migration", ...Array.from({ length: 10 }, (_, i) => "Session " + (i + 3)),
  ]);
  await expect(second.locator(".avatar")).toHaveText("⌘1");
  await expect(checkout.locator(".avatar")).toHaveText("⌘2");
  await page.keyboard.press("Meta+1");
  await expect(second).toHaveAttribute("aria-current", "page");
});

test("same-row gestures, external pointer releases and sticker gestures do not reorder", async ({ page }) => {
  const checkout = sessionButton(page, "Checkout migration");
  const box = await checkout.boundingBox();
  await page.mouse.move(box.x + 20, box.y + 20);
  await page.mouse.down();
  await page.mouse.move(box.x + 30, box.y + 20);
  await page.mouse.up();
  const second = sessionButton(page, "Session 2");
  await second.dispatchEvent("pointerup", { pointerId: 1, isPrimary: true });
  const sticker = page.locator(".row").first().locator(".sticker");
  expect(await checkout.evaluate((button) => button.draggable)).toBe(false);
  await sticker.dragTo(second);
  expect(await page.evaluate(() => window.sessionRailBridge.calls())).toEqual([]);
  await sticker.click();
  await expect.poll(() => page.evaluate(() => window.sessionRailBridge.calls())).toEqual([
    { method: "cycle", slug: "checkout" },
  ]);
});

for (const cancellation of ["Escape", "pointercancel", "lostpointercapture", "window blur"]) {
  test(cancellation + " cancels the pointer gesture and clears feedback", async ({ page }) => {
    const checkout = sessionButton(page, "Checkout migration");
    await beginDrag(page, checkout, sessionButton(page, "Session 2"));
    await expect(page.locator(".row.over")).toHaveCount(1);
    if (cancellation === "Escape") await page.keyboard.press("Escape");
    else if (cancellation === "window blur") await page.evaluate(() => window.dispatchEvent(new Event("blur")));
    else if (cancellation === "pointercancel") {
      await checkout.evaluate((button) => button.dispatchEvent(new PointerEvent("pointercancel", { pointerId: 1 })));
    } else {
      await checkout.evaluate((button) => button.releasePointerCapture(1));
      const target = await sessionButton(page, "Session 2").boundingBox();
      await page.mouse.move(target.x + target.width / 2 + 1, target.y + target.height / 2);
    }
    await expect(page.locator(".row.over, .row.dragging")).toHaveCount(0);
    await page.mouse.up();
    expect(await page.evaluate(() => window.sessionRailBridge.calls())).toEqual([]);
  });
}

for (const removed of ["checkout", "session-2"]) {
  test("removing " + removed + " during a gesture cancels the move", async ({ page }) => {
    await beginDrag(page, sessionButton(page, "Checkout migration"), sessionButton(page, "Session 2"));
    await expect(page.locator(".row.over")).toHaveCount(1);
    await page.evaluate((slug) => window.sessionRail.remove(slug), removed);
    await expect(page.locator(".row.over, .row.dragging")).toHaveCount(0);
    await page.mouse.up();
    expect(await page.evaluate(() => window.sessionRailBridge.calls())).toEqual([]);
  });
}

test("a refused reorder retains order, selection and focus and reports on the source", async ({ page }) => {
  await page.evaluate(() => window.sessionRailBridge.failNextReorder());
  const focus = page.getByRole("button", { name: "Conversation focus" });
  await focus.focus();
  await watchFocus(page);
  const initial = await railOrder(page);
  await sessionButton(page, "Session 2").dragTo(sessionButton(page, "Checkout migration"));
  await expect(page.getByRole("group", { name: "Session 2 actions" }).getByRole("alert")).toHaveText("Session could not be moved");
  expect(await railOrder(page)).toEqual(initial);
  await expect(sessionButton(page, "Checkout migration")).toHaveAttribute("aria-current", "page");
  await expect(focus).toBeFocused();
  expect(await page.evaluate(() => window.railFocusEvents)).toEqual([]);
});

test("session clicks preserve focus without blur while keyboard activation remains accessible", async ({ page }) => {
  const focus = page.getByRole("button", { name: "Conversation focus" });
  await focus.focus();
  await watchFocus(page);
  const second = sessionButton(page, "Session 2");
  await second.click();
  await expect(focus).toBeFocused();
  await expect(second).toHaveAttribute("aria-current", "page");
  expect(await page.evaluate(() => window.railFocusEvents)).toEqual([]);
  const checkout = sessionButton(page, "Checkout migration");
  await checkout.focus();
  await page.keyboard.press("Enter");
  await expect(checkout).toHaveAttribute("aria-current", "page");
  await expect(checkout).toBeFocused();
});

test("a drag with no previously focused control leaves the body focused", async ({ page }) => {
  await page.evaluate(() => document.activeElement instanceof HTMLElement && document.activeElement.blur());
  await watchFocus(page);
  await sessionButton(page, "Session 2").dragTo(sessionButton(page, "Checkout migration"));
  await expect.poll(async () => (await railOrder(page))[0]).toBe("Session 2");
  expect(await page.evaluate(() => document.activeElement === document.body)).toBe(true);
  expect(await page.evaluate(() => window.railFocusEvents)).toEqual([]);
});

for (const probe of ["Input", "Textarea", "Editable"]) {
  test("overshooting onto " + probe + " does not insert text or change focus", async ({ page }) => {
    const focus = page.getByRole("button", { name: "Conversation focus" });
    await focus.focus();
    await watchFocus(page);
    const target = page.getByRole("textbox", { name: probe + " drop probe" });
    await sessionButton(page, "Checkout migration").dragTo(target);
    if (probe === "Editable") await expect(target).toHaveText("Editable unchanged");
    else await expect(target).toHaveValue(probe + " unchanged");
    await expect(focus).toBeFocused();
    expect(await page.evaluate(() => window.railFocusEvents)).toEqual([]);
    expect(await page.evaluate(() => window.sessionRailBridge.calls())).toEqual([]);
    await expect(page.locator(".row.over, .row.dragging")).toHaveCount(0);
  });
}

test("dragging near the list edge scrolls the list and leaving it clears the target", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 420 });
  const source = sessionButton(page, "Checkout migration");
  const from = await source.boundingBox();
  const list = page.getByLabel("Sessions", { exact: true });
  const box = await list.boundingBox();
  await page.mouse.move(from.x + 20, from.y + 20);
  await page.mouse.down();
  await page.mouse.move(box.x + 40, box.y + box.height - 5, { steps: 5 });
  await expect.poll(() => list.evaluate((element) => element.scrollTop)).toBeGreaterThan(100);
  await page.mouse.move(box.x + box.width + 40, box.y + 40);
  await expect(page.locator(".row.over")).toHaveCount(0);
  await page.mouse.up();
  await expect(page.locator(".row.dragging")).toHaveCount(0);
  expect(await page.evaluate(() => window.sessionRailBridge.calls())).toEqual([]);
});

test("pointer movement below the drag threshold stays a click", async ({ page }) => {
  const second = sessionButton(page, "Session 2");
  const box = await second.boundingBox();
  await page.mouse.move(box.x + 20, box.y + 20);
  await page.mouse.down();
  await page.mouse.move(box.x + 22, box.y + 20);
  await expect(page.locator(".row.dragging, .row.over")).toHaveCount(0);
  await page.mouse.up();
  await expect(second).toHaveAttribute("aria-current", "page");
  expect(await page.evaluate(() => window.sessionRailBridge.calls())).toEqual([
    { method: "show", slug: "session-2" },
  ]);
});

const openRowMenu = (page, name) => page.getByRole("button", { name: new RegExp(`^${name} ·`) }).click({ button: "right" });
const topLevel = (page) => page.locator(".menu > div > button.item");
const profileChoices = (page) => page.locator(".menu .submenu button.item");

// Catches the switch going missing from a claude row, or dropping the default profile.
test("a claude row's menu offers Switch profile under Reload, listing Default and each named profile", async ({ page }) => {
  await openRowMenu(page, "Checkout migration");
  await expect(topLevel(page).nth(1)).toHaveText("Switch profile");
  await topLevel(page).nth(1).hover();
  await expect(profileChoices(page).locator(".label")).toHaveText(["Default", "Work", "Home"]);
});

// Catches the current profile being offered as a switch, which would restart the session for nothing.
test("the current profile is marked, reads current and cannot be picked", async ({ page }) => {
  await openRowMenu(page, "Checkout migration");
  await topLevel(page).nth(1).hover();
  const current = profileChoices(page).filter({ hasText: "Work" });
  await expect(current).toBeDisabled();
  await expect(current).toHaveClass(/active/);
  await expect(current.locator(".meta")).toHaveText("current");
  await current.evaluate((button) => button.click());
  expect(await page.evaluate(() => window.sessionRailBridge.calls())).toEqual([]);
});

// Catches a pick reaching the wrong session or the wrong profile.
test("picking another profile switches that row to it", async ({ page }) => {
  await openRowMenu(page, "Checkout migration");
  await page.keyboard.press("Escape");
  await openRowMenu(page, "Session 3");
  await topLevel(page).nth(1).hover();
  await expect(profileChoices(page).filter({ hasText: "Default" })).toBeDisabled();
  await profileChoices(page).filter({ hasText: "Work" }).click();
  await expect(page.locator(".menu")).toBeHidden();
  expect(await page.evaluate(() => window.sessionRailBridge.calls())).toEqual([
    { method: "switchProfile", slug: "session-3", profile: "work" },
  ]);
});

// Catches the switch being offered where there is no profile to go to, or no way to carry the conversation.
test("a codex row and a claude row with no named profiles offer no switch", async ({ page }) => {
  const withoutSwitch = ["Reload", "Unload", "Reveal in Finder", "Clean up…"];
  await openRowMenu(page, "Session 2");
  await expect(topLevel(page)).toHaveText(withoutSwitch);
  await page.keyboard.press("Escape");
  await page.evaluate(() => window.sessionRail.setProfiles([{ runner: "claude", profiles: [] }]));
  await openRowMenu(page, "Checkout migration");
  await expect(topLevel(page)).toHaveText(withoutSwitch);
});

// Catches a failed switch going unreported, and the no-conversation refusal reading as a generic failure.
test("a failed switch shows the row notice, and an unrecorded conversation asks for a message", async ({ page }) => {
  await page.evaluate(() => window.sessionRailBridge.failNextSwitch());
  await openRowMenu(page, "Checkout migration");
  await topLevel(page).nth(1).hover();
  await profileChoices(page).filter({ hasText: "Home" }).click();
  await expect(page.getByRole("alert")).toHaveText("Profile could not be switched");

  await page.evaluate((message) => window.sessionRailBridge.failNextSwitch(message), "send the session one message before switching its profile");
  await openRowMenu(page, "Checkout migration");
  await topLevel(page).nth(1).hover();
  await profileChoices(page).filter({ hasText: "Home" }).click();
  await expect(page.getByRole("alert")).toHaveText("Send one message, then switch profile");
});

const dashboardRow = (page) => page.getByRole("button", { name: "Dashboard", exact: true });

test("the Dashboard row leads the rail and is selected only while no session is shown", async ({ page }) => {
  const box = await dashboardRow(page).boundingBox();
  const first = await sessionButton(page, "Checkout migration").boundingBox();
  expect(box.y).toBeLessThan(first.y);
  await expect(dashboardRow(page)).not.toHaveAttribute("aria-current", "page");
  await expect(sessionButton(page, "Checkout migration")).toHaveAttribute("aria-current", "page");

  await dashboardRow(page).click();
  expect(await page.evaluate(() => window.sessionRailBridge.calls())).toEqual([{ method: "showDashboard" }]);
  await expect(dashboardRow(page)).toHaveAttribute("aria-current", "page");
  await expect(dashboardRow(page).locator('[data-icon="dashboard"]')).toHaveCount(1);
  await expect(page.locator('.session-list [aria-current="page"]')).toHaveCount(0);

  await sessionButton(page, "Session 2").click();
  await expect(dashboardRow(page)).not.toHaveAttribute("aria-current", "page");
});

// Inside the drag hit-test, the Dashboard row could be dragged into the list or reorder a session onto itself.
test("the Dashboard row neither starts a drag nor takes a drop", async ({ page }) => {
  await expect(dashboardRow(page)).not.toHaveAttribute("data-session-slug");
  await beginDrag(page, sessionButton(page, "Session 2"), dashboardRow(page));
  await expect(page.locator(".row.over")).toHaveCount(0);
  await page.mouse.up();

  await beginDrag(page, dashboardRow(page), sessionButton(page, "Session 3"));
  await expect(page.locator(".row.dragging, .row.over")).toHaveCount(0);
  await page.mouse.up();

  expect((await page.evaluate(() => window.sessionRailBridge.calls())).filter((call) => call.method === "reorder")).toEqual([]);
  expect((await railOrder(page)).slice(0, 3)).toEqual(["Checkout migration", "Session 2", "Session 3"]);
});

test("a stickered row is tinted by its sticker colour, an unstickered one is not, and selection keeps its border", async ({ page }) => {
  const tint = (row, name) =>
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

  const row = page.locator(".row").first();
  expect((await tint(row)).image).toBe("none");

  for (const [colour, id] of [["blue", "star"], ["green", "bookmark"], ["orange", "question"], ["red", "exclamation"]]) {
    await row.locator(".sticker").click();
    await expect(row.locator(".sticker svg")).toHaveAttribute("data-sticker", id);
    const state = await tint(row, colour);
    expect(state.colour.trim()).not.toBe("");
    expect(state.expected).not.toBe("rgba(0, 0, 0, 0)");
    expect(state.image).toContain(state.expected);
    expect(state.border).toBe(await token(page, "--accent-action"));
  }

  await row.locator(".sticker").click();
  await expect(row.locator(".sticker svg")).toHaveAttribute("data-sticker", "none");
  expect((await tint(row)).image).toBe("none");
});
