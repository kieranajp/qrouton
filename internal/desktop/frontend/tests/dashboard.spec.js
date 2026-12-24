import { expect, test } from "@playwright/test";

test.use({ viewport: { width: 1280, height: 800 } });

test.beforeEach(async ({ page }) => {
  await page.goto("/tests/dashboard.html");
  await page.waitForFunction(() => Boolean(window.dashboard));
});

const card = (page, slug) => page.locator(`[data-card="${slug}"]`);
const columns = (page) =>
  page.locator(".column").evaluateAll((nodes) =>
    nodes.map((node) => [...node.querySelectorAll("[data-card]")].map((card) => card.getAttribute("data-card"))),
  );
const NEVER = "0001-01-01T00:00:00Z";
const freshness = (page) => page.locator(".freshness");
const refresh = (page) => page.getByRole("button", { name: "Refresh" });
const push = (page, extra) => page.evaluate((next) => window.pushDashboard(window.dashboardStatus(next)), extra);
const state = (pullState, pullRequests = []) => ({ pullRequests, pullState, repos: [] });

test("header layout, rail order, shortcuts, heads, git totals, author-filtered PR blocks, and todos", async ({ page }) => {
  await expect(page.getByRole("region", { name: "Dashboard" })).toBeVisible();
  await expect(page.getByRole("heading")).toHaveCount(0);
  const edges = await page.locator(".dashboard header").evaluate((header) => ({
    header: header.getBoundingClientRect().right,
    refresh: header.querySelector("button").getBoundingClientRect().right,
    freshness: header.querySelector(".freshness").getBoundingClientRect().right,
    left: header.querySelector("button").getBoundingClientRect().left,
  }));
  expect(Math.abs(edges.header - edges.refresh)).toBeLessThan(1);
  expect(edges.freshness).toBeLessThanOrEqual(edges.left);

  const placed = await columns(page);
  expect(placed).toHaveLength(3);
  expect(placed.map((column) => column[0])).toEqual(["billing", "session-2", "session-3"]);
  await expect(card(page, "billing")).toContainText("⌘1");
  await expect(card(page, "session-3")).toContainText("⌘3");
  await expect(card(page, "session-9")).toContainText("⌘9");
  await expect(card(page, "session-10")).not.toContainText("⌘");

  const billing = card(page, "billing");
  const repos = billing.locator(".repos");
  await expect(repos).toHaveText("acme/web, acme/billing, acme/a-very-long-repository-name-that-overflows");
  expect(await repos.evaluate((node) => node.scrollWidth > node.clientWidth)).toBe(true);
  expect(await repos.evaluate((node) => getComputedStyle(node).textOverflow)).toBe("ellipsis");
  await expect(billing.locator(".head")).not.toContainText("RPI");
  await expect(billing.locator(".age")).toHaveText("3w");
  const titleLines = await billing.locator(".title").evaluate((node) => node.getBoundingClientRect().height / parseFloat(getComputedStyle(node).lineHeight));
  expect(Math.round(titleLines)).toBe(2);

  await expect(card(page, "session-2").locator(".repos")).toHaveText("No editing repositories");
  await expect(card(page, "session-2").locator(".age")).toHaveText("2h");
  await expect(billing.locator(".git")).toHaveText("5 commits · +611 −204");
  await expect(card(page, "session-3").locator(".git")).toHaveText("no commits");

  await expect(billing.getByRole("link")).toHaveCount(2);
  await expect(billing).not.toContainText("Their pull request");
  const [first, second] = await billing.getByRole("link").all();
  await expect(first.getByRole("img", { name: "Open" })).toHaveCount(1);
  await expect(first.locator(".row")).not.toContainText("Open");
  await expect(first.locator(".chip")).toHaveText(["Changes requested", "Checks failing"]);
  await expect(first.locator(".repo")).toHaveText("acme/web#41");
  await expect(first.locator(".when")).toHaveText("41m");
  await expect(second.getByRole("img", { name: "Merged" })).toHaveCount(1);
  await expect(second.locator(".row")).not.toContainText("Merged");
  await expect(second.locator(".chip")).toHaveText(["Approved"]);
  expect(await second.locator(".state").evaluate((node) => getComputedStyle(node).color)).toBe("rgb(198, 160, 246)");
  const row = await first.locator(".row").evaluate((node) => ({ height: node.getBoundingClientRect().height, line: parseFloat(getComputedStyle(node).lineHeight) }));
  expect(row.height).toBeLessThan(row.line * 2);
  const headlineLines = await first.locator(".headline").evaluate((node) => node.getBoundingClientRect().height / parseFloat(getComputedStyle(node).lineHeight));
  expect(Math.round(headlineLines)).toBe(2);

  const todos = card(page, "session-2").locator(".todos");
  await expect(todos.locator(".tally")).toHaveText("3");
  await expect(todos.locator('.tally [data-icon="clipboard"]')).toHaveCount(1);
  await expect(todos.locator(".tally").getByRole("img", { name: "3 todos" })).toHaveAttribute("title", "3 todos");
  await expect(todos.getByRole("button")).toHaveCount(1);
  await expect(todos.locator(".todo .text")).toHaveText(["Apply the migration"]);
  await expect(card(page, "session-3").locator(".todos")).toHaveCount(0);
});

test("grid columns respond to width, follow rail reorder, and separate card head from PR links", async ({ page }) => {
  for (const [width, count] of [[870, 2], [400, 1], [1600, 4], [3000, 4], [1180, 3]]) {
    await page.evaluate((next) => window.dashboard.setWidth(next), width);
    await expect.poll(async () => (await columns(page)).length).toBe(count);
  }

  const billing = card(page, "billing");
  await expect(billing.locator("button a, a button")).toHaveCount(0);
  await billing.getByRole("link").first().click();
  expect(await page.evaluate(() => window.openedURL)).toBe("https://github.com/acme/web/pull/41");
  expect(await page.evaluate(() => window.dashboardBridge.opened)).toEqual([]);
  await billing.locator(".head").click();
  expect(await page.evaluate(() => window.dashboardBridge.opened)).toEqual(["billing"]);
  expect(await page.evaluate(() => window.dashboardBridge.calls())).toEqual([]);

  await page.evaluate(() => {
    const rows = window.dashboard.sessions();
    const at = (hours) => new Date(Date.now() - hours * 3600000).toISOString();
    window.dashboard.setSessions([
      { ...rows[2], opened: at(5) },
      { ...rows[0], opened: at(1) },
      { ...rows[1], opened: at(9) },
    ]);
  });
  expect((await columns(page)).map((column) => column[0])).toEqual(["session-3", "billing", "session-2"]);
  await expect(card(page, "session-3")).toContainText("⌘1");
});

test("expanding pull requests keeps column assignment, moves focus, and survives unmount", async ({ page }) => {
  const before = await columns(page);
  const busy = card(page, "session-3");
  await expect(busy.getByRole("link")).toHaveCount(4);
  const more = busy.getByRole("button", { name: "Show 3 more pull requests in Session 3" });
  await more.focus();
  await page.keyboard.press("Enter");
  await expect(busy.getByRole("link")).toHaveCount(7);
  await expect(busy.getByRole("button", { name: /Show \d+ more/ })).toHaveCount(0);
  await expect(busy.getByRole("link").nth(4)).toBeFocused();
  expect(await columns(page)).toEqual(before);

  await page.evaluate(() => window.dashboard.setShown(false));
  await expect(page.locator("[data-card]")).toHaveCount(0);
  await page.evaluate(() => window.dashboard.setShown(true));
  await expect(card(page, "session-3").getByRole("link")).toHaveCount(7);
});

test("per-card pull states, partial failures, and Refresh busy state", async ({ page }) => {
  await push(page, { checkedAt: NEVER, viewer: "", sessions: { billing: state("pending"), "session-2": state("none") } });
  await expect(card(page, "billing").locator(".note")).toHaveText("Checking GitHub…");
  await expect(card(page, "session-2").locator(".note")).toHaveText("No branch to check");
  await push(page, { checkedAt: NEVER, viewer: "", signedOut: true, sessions: { billing: state("pending"), "session-2": state("none") } });
  await expect(card(page, "billing").locator(".note")).toHaveCount(0);
  await expect(card(page, "session-2").locator(".note")).toHaveText("No branch to check");
  await push(page, { checkedAt: new Date().toISOString(), sessions: { billing: state("answered"), "session-2": state("unavailable") } });
  await expect(card(page, "billing").locator(".note")).toHaveText("No pull requests");
  await expect(card(page, "session-2").locator(".note")).toHaveText("Couldn't load pull requests");

  await push(page, {
    sessions: { billing: state("unavailable", [{ repo: "acme/web", number: 41, title: "Kept", url: "https://github.com/acme/web/pull/41", state: "open", author: "octocat" }]) },
  });
  await expect(card(page, "billing").locator("a")).toHaveCount(1);
  await expect(card(page, "billing").locator(".note")).toHaveText("Couldn't load every repository");

  await refresh(page).click();
  expect(await page.evaluate(() => window.dashboardBridge.calls().map((call) => call.method))).toEqual(["Refresh"]);
  await push(page, { refreshing: true });
  await expect(refresh(page)).toBeDisabled();
  await expect(refresh(page)).toHaveAttribute("aria-busy", "true");
  expect(await refresh(page).locator(".icon").evaluate((node) => getComputedStyle(node).animationName)).not.toBe("none");
  await push(page, {});
  await expect(refresh(page)).toBeEnabled();
});

test("a card's todo shows its session before opening at line, and opens nothing when refused", async ({ page }) => {
  await page.evaluate(() => window.dashboardBridge.refuseNextShow());
  await card(page, "session-2").getByRole("button", { name: /Apply the migration/ }).click();
  await expect.poll(() => page.evaluate(() => window.dashboardBridge.calls().map((call) => call.method))).toEqual(["Show"]);

  await card(page, "session-2").getByRole("button", { name: /Apply the migration/ }).click();
  await expect
    .poll(() => page.evaluate(() => window.dashboardBridge.calls().map((call) => [call.method, ...call.args])))
    .toEqual([
      ["Show", "session-2"],
      ["Show", "session-2"],
      ["OpenDocumentAt", "session-2", "thoughts/shared/todos/T1-rollout.md", 14],
    ]);
});

test.describe("the header line", () => {
  const NOON = Date.parse("2026-11-20T06:30:00Z");
  test.use({ timezoneId: "Asia/Kolkata" });
  test.beforeEach(async ({ page }) => {
    await page.clock.install({ time: NOON });
    await page.reload();
    await page.waitForFunction(() => Boolean(window.dashboard));
  });

  test("freshness formats time/date, ages on its own, and reflects failure, rate limit, and signed-out states", async ({ page }) => {
    await push(page, { checkedAt: "2026-11-20T06:20:00Z" });
    await expect(freshness(page)).toHaveText("As of 11:50");
    await push(page, { checkedAt: "2026-11-18T12:00:00Z" });
    await expect(freshness(page)).toHaveText("As of 18 Nov 17:30");
    await push(page, { checkedAt: "2026-11-20T06:30:00Z" });
    await expect(freshness(page)).toHaveText("Updated just now");

    await page.clock.fastForward("02:00");
    await expect(freshness(page)).toHaveText("As of 12:00");

    await push(page, { failed: true, checkedAt: "2026-11-20T06:20:00Z" });
    await expect(freshness(page)).toHaveText("Couldn't reach GitHub · showing 11:50");
    expect(await freshness(page).evaluate((node) => getComputedStyle(node).color)).toBe("rgb(245, 169, 127)");
    await push(page, { failed: true, checkedAt: NEVER });
    await expect(freshness(page)).toHaveText("Couldn't reach GitHub");

    await push(page, { pausedUntil: "2026-11-20T06:42:00Z" });
    await expect(freshness(page)).toHaveText("GitHub rate limit · next try 12:12");
    await expect(refresh(page)).toBeDisabled();

    await push(page, { signedOut: true, failed: true });
    await expect(freshness(page)).toContainText("GitHub is not signed in");
    await expect(card(page, "billing").getByRole("link")).toHaveCount(2);
    await freshness(page).getByRole("button", { name: "GitHub settings" }).click();
    expect(await page.evaluate(() => window.dashboardBridge.settings)).toEqual(["github"]);
  });
});
