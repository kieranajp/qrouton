import { expect, test } from "@playwright/test";

const open = async (page, query = "") => {
  await page.goto("/tests/overview.html" + query);
  await page.waitForSelector(".orchestrator .words");
};

const lead = (page, name) => page.getByRole("button", { name: new RegExp(`^${name} · `) });
const box = (locator) => locator.evaluate((el) => el.getBoundingClientRect().toJSON());

test("default overview renders tiers, summary, aligned edges/baselines, lead marks, icons, and repos", async ({ page }) => {
  await open(page);
  await expect(page.locator(".tier .label")).toHaveText(["Orchestrator", "Leads", "This session"]);
  await expect(page.locator(".pulls")).toHaveCount(0);
  await expect(page.locator(".todos")).toHaveCount(0);

  const summary = page.locator(".summary");
  await expect(summary.locator(".text")).toHaveText(/^Migrating checkout to the PaymentIntent v2 client/);
  await expect(summary.locator(".label")).toHaveCount(0);
  await expect(summary.locator(".meta")).toHaveText(/^As of Implementation · \d+m ago$/);
  const [summaryBox, firstTier] = await Promise.all([box(summary), box(page.locator(".tier").first())]);
  expect(summaryBox.bottom).toBeLessThanOrEqual(firstTier.top);
  expect(await summary.evaluate((el) => el.nextElementSibling?.classList.contains("orchestrator"))).toBe(true);

  await expect(page.locator(".orchestrator .provider")).toHaveText("Claude Code");
  await expect(page.locator(".orchestrator")).toContainText("waiting on Implementation");
  await expect(page.locator(".leads .name")).toHaveText(["Research", "Plan", "Implementation"]);

  const [label, body] = await Promise.all([box(page.locator(".leads .label")), box(page.locator(".leads .body"))]);
  expect(body.left).toBeGreaterThan(label.right);
  const [timeBox, orchBody] = await Promise.all([box(page.locator(".orchestrator .time")), box(page.locator(".orchestrator .body"))]);
  expect(Math.abs(timeBox.right - orchBody.right)).toBeLessThanOrEqual(1);

  const square = (name) =>
    lead(page, name).locator(".square").evaluate((el) => {
      const style = getComputedStyle(el);
      return { filled: style.backgroundColor !== "rgba(0, 0, 0, 0)", ringed: style.outlineStyle !== "none" };
    });
  expect(await square("Research")).toEqual({ filled: true, ringed: false });
  expect(await square("Implementation")).toEqual({ filled: false, ringed: true });

  const inset = (name) =>
    lead(page, name).evaluate((toggle) => toggle.getBoundingClientRect().top - toggle.closest(".lead").getBoundingClientRect().top);
  expect(await inset("Implementation")).toBe(await inset("Research"));

  const baseline = (locator) =>
    locator.evaluate((el) => {
      const probe = document.createElement("span");
      probe.style.cssText = "display:inline-block;width:0;height:0;vertical-align:baseline";
      el.prepend(probe);
      const y = probe.getBoundingClientRect().bottom;
      probe.remove();
      return y;
    });
  for (const [l, r] of [[".orchestrator .label", ".orchestrator .provider"], [".leads .label", ".leads .name"], [".session .label", ".session .repo-name"]]) {
    const [a, b] = await Promise.all([baseline(page.locator(l).first()), baseline(page.locator(r).first())]);
    expect(Math.abs(a - b)).toBeLessThanOrEqual(1.5);
  }

  const implementer = page.locator(".agent").filter({ hasText: "Swap PaymentIntent" });
  await expect(implementer).toContainText("now Edit web/checkout/pay.ts");
  await expect(implementer).toContainText("wrote intent.ts, stripe.go");
  await expect(page.locator(".agent").filter({ hasText: "Partial-capture refunds" })).toContainText("thinking");
  await expect(page.locator(".agent.finished")).toContainText("Test Writer");
  await expect(page.locator(".agent.finished")).toContainText("wrote refund.test.ts");
  await expect(page.locator(".agent.finished .head [data-icon]")).toHaveAttribute("data-icon", "succeeded");
  await expect(page.locator(".agent:not(.finished) .head [data-icon=\"running\"]")).toHaveCount(3);
  await expect(lead(page, "Implementation").locator("..").locator('[data-icon="disclosure-open"]')).toHaveCount(1);
  await expect(lead(page, "Research").locator("..").locator('[data-icon="disclosure-closed"]')).toHaveCount(1);

  const session = page.getByRole("region", { name: "This session" });
  await expect(session).toContainText("acme/web");
  await expect(session).toContainText("2 commits");
  await expect(session).toContainText("+74");
  await expect(session).toContainText("read-only");
  const [addBox, sessBody] = await Promise.all([box(session.getByRole("button", { name: "Add repos" })), box(page.locator(".session .body"))]);
  expect(Math.abs(addBox.right - sessBody.right)).toBeLessThanOrEqual(1);
  await session.getByRole("button", { name: "Add repos" }).click();
  await expect.poll(() => page.evaluate(() => window.overviewAdded())).toBe(1);
});

test("summary empty/short footprints and narrow layout wrap without ellipsis", async ({ page }) => {
  await open(page, "?summary=empty");
  await expect(page.locator(".summary .text")).toHaveText("No summary yet");
  await expect(page.locator(".summary .meta")).toHaveText("Written when the first lead starts");
  const ink = (selector) => page.locator(selector).evaluate((el) => getComputedStyle(el).color);
  expect(await ink(".summary .text")).toBe(await ink(".summary .meta"));
  const emptyHeight = (await box(page.locator(".summary"))).height;

  await open(page, "?summary=short");
  await expect(page.locator(".summary .meta")).toHaveText(/^As of Plan · (now|\d+m ago)$/);
  expect(emptyHeight).toBe((await box(page.locator(".summary"))).height);

  await open(page, "?narrow");
  const text = page.locator(".summary .text");
  const shape = await text.evaluate((el) => {
    const style = getComputedStyle(el);
    return {
      lines: Math.round(el.getBoundingClientRect().height / parseFloat(style.lineHeight)),
      overflow: style.textOverflow,
      clipped: el.scrollWidth > el.clientWidth,
    };
  });
  expect(shape.lines).toBeGreaterThan(2);
  expect(shape.overflow).not.toBe("ellipsis");
  expect(shape.clipped).toBe(false);
  const [line, orch] = await Promise.all([box(text), box(page.locator(".orchestrator"))]);
  expect(Math.abs(line.left - orch.left)).toBeLessThanOrEqual(1);
  expect(Math.abs(line.right - orch.right)).toBeLessThanOrEqual(1);

  const [nLabel, nBody] = await Promise.all([box(page.locator(".leads .label")), box(page.locator(".leads .body"))]);
  expect(nBody.top).toBeGreaterThanOrEqual(nLabel.bottom);
  await expect(page.locator(".lead").first().locator(".count")).toBeHidden();
  const [nAdd, nSess] = await Promise.all([
    box(page.getByRole("region", { name: "This session" }).getByRole("button", { name: "Add repos" })),
    box(page.locator(".session .body")),
  ]);
  expect(Math.abs(nAdd.right - nSess.right)).toBeLessThanOrEqual(1);
});

test("leads expand subagents, badge clicks open documents wide and narrow, and subagents show tool history", async ({ page }) => {
  await open(page);
  await expect(lead(page, "Implementation")).toHaveAttribute("aria-expanded", "true");
  await expect(lead(page, "Research")).toHaveAttribute("aria-expanded", "false");
  await expect(page.locator(".lead").first()).toContainText("R3");
  await expect(page.locator(".lead").first()).toContainText("2 subagents");
  await expect(page.getByRole("button", { name: /^Codebase Researcher/ })).toHaveCount(0);

  const plan = page.locator('[data-agent-id="plan"]');
  await expect(plan.locator(".disclosure")).toHaveCount(0);
  await expect(lead(page, "Plan")).not.toHaveAttribute("aria-expanded");
  const [planTime, researchTime] = await Promise.all([
    box(plan.locator(".facts")),
    box(page.locator('[data-agent-id="research"] .facts')),
  ]);
  expect(Math.abs(planTime.right - researchTime.right)).toBeLessThanOrEqual(1);

  const writer = page.getByRole("button", { name: /^Test Writer/ });
  await writer.click();
  await expect(writer).toHaveAttribute("aria-expanded", "true");
  await expect(page.locator(".message")).toHaveText("Wrote the refund tests.");
  await expect(page.locator(".detail")).toContainText("18.4k tokens");
  await page.getByRole("button", { name: /^Implementer · working/ }).first().click();
  await expect(page.locator(".event")).toContainText("Edit web/checkout/intent.ts");

  for (const query of ["", "?narrow"]) {
    await open(page, query);
    const badge = page.getByRole("button", { name: "Open R3-retry.md" });
    const at = await box(badge);
    const x = at.left + at.width / 2;
    const y = at.top + at.height / 2;
    expect(await page.evaluate(([x, y]) => !!document.elementFromPoint(x, y)?.closest(".document"), [x, y])).toBe(true);
    await page.mouse.click(x, y);
    await expect.poll(() => page.evaluate(() => window.opened)).toEqual(["thoughts/shared/research/R3-retry.md"]);
    await expect(lead(page, "Research")).toHaveAttribute("aria-expanded", "false");

    const research = page.locator('[data-agent-id="research"]');
    const researcher = page.getByRole("button", { name: /^Codebase Researcher/ });
    await research.locator(".disclosure").click();
    await expect(lead(page, "Research")).toHaveAttribute("aria-expanded", "true");
    await expect(researcher).toBeVisible();
    await research.locator(".disclosure").click();
    await expect(lead(page, "Research")).toHaveAttribute("aria-expanded", "false");
    await expect(researcher).toHaveCount(0);
  }
});

test("long tool target truncates, providers/profiles render, and pushed tree replaces drawn one", async ({ page }) => {
  await open(page, "?longdoing");
  const doing = page.locator(".orchestrator .doing");
  await expect(doing).toBeVisible();
  expect(await doing.evaluate((el) => el.scrollWidth > el.clientWidth)).toBe(true);
  expect(await doing.evaluate((el) => getComputedStyle(el).textOverflow)).toBe("ellipsis");
  const [d, time, body] = await Promise.all([box(doing), box(page.locator(".orchestrator .time")), box(page.locator(".orchestrator .body"))]);
  expect(d.right).toBeLessThanOrEqual(time.left);
  expect(time.right).toBeLessThanOrEqual(body.right + 1);

  await open(page, "?tree=profiled");
  await expect(page.locator(".orchestrator .provider")).toHaveText("Claude Code · Lifesum");

  await page.evaluate(() => window.pushTree("opencode"));
  await expect(page.locator(".coverage")).toHaveText(
    "OpenCode reports the root agent only, so working and idle come from its terminal.",
  );
  await expect(page.locator(".orchestrator .words")).toHaveText("working");
  await expect(page.locator(".leads")).toHaveCount(0);
});

test("Codex direct and nested names stay distinct, have no coverage note, and truncate wide and narrow", async ({ page }) => {
  for (const query of ["?tree=codex", "?tree=codex&narrow"]) {
    await open(page, query);
    await expect(page.locator(".coverage")).toHaveCount(0);
    await expect(page.locator('[data-agent-id="codex-direct-a"] .toggle')).toHaveAttribute(
      "aria-label", "Codebase Researcher · /root/review_security · working",
    );
    await expect(page.locator('[data-agent-id="codex-direct-b"] .toggle')).toHaveAttribute(
      "aria-label", "Codebase Researcher · /root/a_very_long_assigned_name_for_security_research_that_should_truncate_in_the_row · working",
    );
    await expect(page.locator('[data-agent-id="codex-direct-unnamed"] .toggle')).toHaveAttribute(
      "aria-label", "Codebase Researcher · working",
    );
    await expect(page.locator('[data-agent-id="codex-direct-finished"] .toggle')).toHaveAttribute(
      "aria-label", "Codebase Researcher · /root/finished_research · done",
    );
    await expect(page.locator('[data-agent-id="codex-direct-a"] .toggle .task-name')).toHaveAttribute("title", "/root/review_security");
    await expect(page.locator('[data-agent-id="codex-nested-named"] .head')).toHaveAttribute(
      "aria-label", "Code Reviewer · /root/review_security/child_work/check_authentication_and_authorization_for_every_privileged_request_and_token_refresh_case · working",
    );
    await expect(page.locator('[data-agent-id="codex-nested-unnamed"] .head')).toHaveAttribute(
      "aria-label", "Code Reviewer · working",
    );
    await expect(page.locator('[data-agent-id="codex-nested-finished"] .head')).toHaveAttribute(
      "aria-label", "Code Reviewer · /root/review_security/child_work/write_tests · done",
    );

    const direct = page.locator('[data-agent-id="codex-direct-b"]');
    const directName = direct.locator(".task-name");
    expect(await directName.evaluate((el) => el.scrollWidth > el.clientWidth)).toBe(true);
    const [nameBox, factsBox] = await Promise.all([box(directName), box(direct.locator(".facts"))]);
    expect(nameBox.right).toBeLessThanOrEqual(factsBox.left);
    await expect(direct.locator(".toggle")).not.toHaveAttribute("aria-expanded");
    await expect(direct.locator(".disclosure")).toHaveCount(0);

    const nested = page.locator('[data-agent-id="codex-nested-named"]');
    expect(await nested.locator(".task-name").evaluate((el) => el.scrollWidth > el.clientWidth)).toBe(true);
    const [nestedNameBox, timeBox] = await Promise.all([box(nested.locator(".task-name")), box(nested.locator(".time"))]);
    expect(nestedNameBox.right).toBeLessThanOrEqual(timeBox.left);
    await expect(nested.locator(".head")).toHaveAttribute("aria-expanded", "false");
    await nested.locator(".head").click();
    await expect(nested.locator(".head")).toHaveAttribute("aria-expanded", "true");

    expect(await page.evaluate(() => ({
      body: document.body.scrollWidth > document.body.clientWidth,
      document: document.documentElement.scrollWidth > document.documentElement.scrollWidth ? true : document.documentElement.scrollWidth > document.documentElement.clientWidth,
    }))).toEqual({ body: false, document: false });
  }
});

test("reduced motion keeps the live lead's ring steady", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await open(page);
  const animated = await lead(page, "Implementation")
    .locator(".square")
    .evaluate((el) => getComputedStyle(el).animationName);
  expect(animated).toBe("none");
});

test("todos and pull requests tiers render in order, colour by state, and open documents/URLs", async ({ page }) => {
  await open(page, "?todos=rows&pulls=rows");
  await expect(page.locator(".tier .label")).toHaveText(["Todos", "Pull requests", "Orchestrator", "Leads", "This session"]);
  expect(await page.locator(".summary").evaluate((el) => el.nextElementSibling?.classList.contains("todos"))).toBe(true);

  const buttons = page.locator(".todos").getByRole("button");
  await expect(buttons).toHaveCount(3);
  await expect(buttons.nth(0)).toHaveText(/^\s*Rollout\s+3\s*$/);
  await expect(buttons.nth(1)).toHaveText(/^\s*Keys\s+1\s*$/);
  await expect(buttons.nth(0).locator('[data-icon="clipboard"]')).toHaveCount(1);
  await expect(buttons.nth(0).getByRole("img", { name: "3 todos" })).toHaveAttribute("title", "3 todos");
  await expect(buttons.nth(1).getByRole("img", { name: "1 todo" })).toHaveAttribute("title", "1 todo");
  await expect(buttons.nth(2)).toHaveText("Wrapped up");
  await expect(buttons.nth(2).locator(".count")).toHaveCount(0);
  await expect(buttons.nth(0).locator(".count")).toHaveCSS("color", await page.evaluate(() => {
    const probe = document.createElement("span");
    probe.style.color = "var(--artifact-todo)";
    document.body.append(probe);
    const colour = getComputedStyle(probe).color;
    probe.remove();
    return colour;
  }));

  await page.getByRole("button", { name: /^Keys/ }).click();
  await expect.poll(() => page.evaluate(() => window.opened)).toEqual(["thoughts/shared/todos/T2-keys.md"]);
  expect(await page.evaluate(() => window.calls.some((call) => call.method === "OpenDocumentAt"))).toBe(false);

  await expect(page.locator(".pulls .title")).toHaveText([
    "Swap PaymentIntent for the v2 client",
    "Partial-capture refunds",
    "Retire the v1 client",
    "Draft the refund endpoint",
    "Abandon the batch refunds",
  ]);
  await expect(page.locator(".pulls .number")).toHaveText(["#41", "#7", "#39", "#12", "#9"]);
  const order = await page.locator(".pulls .pull").first().evaluate((row) => [...row.children].map((child) => child.getAttribute("class")?.split(" ")[0]));
  expect(order).toEqual(["icon", "number", "title", "repo"]);
  await expect(page.locator(".pulls .repo")).toHaveText(["web", "payments", "web", "api", "api"]);
  await expect(page.locator(".pulls .pull").first()).toHaveAttribute("title", "acme/web");

  const ink = (state) => page.locator(`.pulls .pull[data-state="${state}"] .icon`).first().evaluate((svg) => getComputedStyle(svg).color);
  expect(await ink("open")).toBe("rgb(166, 218, 149)");
  expect(await ink("merged")).toBe("rgb(198, 160, 246)");
  expect(await ink("draft")).toBe("rgb(128, 135, 162)");
  expect(await ink("closed")).toBe("rgb(237, 135, 150)");

  await page.getByRole("link", { name: /Partial-capture refunds/ }).click();
  await expect.poll(() => page.evaluate(() => window.openedURL)).toBe("https://github.com/acme/payments/pull/7");
  expect(page.url()).toContain("/tests/overview.html");

  await open(page, "?pulls=signedout");
  await expect(page.locator(".pulls .note")).toHaveText("GitHub is not signed in");
  await expect(page.locator(".pulls .pull")).toHaveCount(0);
  const noteInk = (selector) => page.locator(selector).evaluate((el) => getComputedStyle(el).color);
  expect(await noteInk(".pulls .note")).toBe(await noteInk(".summary .meta"));
});

test("brief renders safe Markdown, read-only checklists, legacy digests, and preserves collapsed state on updates", async ({ page }) => {
  await open(page, "?pulls=rows&brief=lines");
  const brief = page.locator(".summary + .brief");
  await expect(page.locator(".brief + .pulls")).toHaveCount(1);
  await expect(brief.locator("h2")).toHaveText("Intent");
  await expect(brief.locator("strong")).toHaveText("refunds");
  await expect(brief.locator("li")).toHaveText("Keep retries bounded.");
  await expect(brief.locator("script, img")).toHaveCount(0);
  await expect(brief.locator(".meta")).toHaveText(/^\d+m ago$/);
  await brief.locator("summary").click();
  await expect(brief.locator("h2")).toBeHidden();
  await brief.locator("summary").click();
  await expect(brief.locator("h2")).toBeVisible();

  await page.evaluate(() => window.pushBrief("- [x] Deploy\n- [ ] Verify"));
  const tasks = page.locator(".brief").getByRole("checkbox");
  await expect(tasks).toHaveCount(2);
  await expect(tasks.first()).toBeChecked();
  await expect(tasks.last()).not.toBeChecked();
  await expect(tasks.first()).toBeDisabled();
  await expect(tasks.last()).toBeDisabled();

  await brief.locator("summary").click();
  await page.evaluate(() => window.pushBrief("Revised"));
  await expect(brief.locator("p")).toHaveText("Revised");
  await expect(brief.locator("p")).toBeHidden();
  await page.evaluate(() => window.pushBrief(""));
  await expect(page.locator(".brief")).toHaveCount(0);

  await open(page, "?brief=legacy");
  expect(await page.locator(".brief .prose").innerText()).toBe("Changed <button> to <a>.\nWaiting on approval.");
  await expect(page.locator(".brief .more")).toHaveCount(0);
});

test("long brief clamps to preview height and toggles full view", async ({ page }) => {
  await open(page, "?pulls=rows&brief=long");
  const brief = page.locator(".brief");
  const prose = brief.locator(".prose");
  const toggle = brief.getByRole("button", { name: "Show more" });

  await expect(toggle).toBeVisible();
  await expect(toggle).toHaveAttribute("aria-expanded", "false");
  const clamped = await prose.evaluate((el) => ({ client: el.clientHeight, scroll: el.scrollHeight }));
  expect(clamped.scroll).toBeGreaterThan(clamped.client);

  await toggle.click();
  const collapse = brief.getByRole("button", { name: "Show less" });
  await expect(collapse).toHaveAttribute("aria-expanded", "true");
  const expanded = await prose.evaluate((el) => ({ client: el.clientHeight, scroll: el.scrollHeight }));
  expect(expanded.client).toBeGreaterThan(clamped.client);
  expect(expanded.client).toBe(expanded.scroll);

  await collapse.click();
  await expect(brief.getByRole("button", { name: "Show more" })).toBeVisible();
  expect((await prose.evaluate((el) => el.clientHeight))).toBe(clamped.client);

  await brief.getByRole("button", { name: "Show more" }).click();
  await page.evaluate(() => window.pushBrief("Short update."));
  await expect(brief.locator(".more")).toHaveCount(0);

  await brief.locator("summary").click();
  await page.evaluate(() => window.pushBrief(Array.from({ length: 14 }, (_, i) => `- Line ${i + 1}`).join("\n")));
  await brief.locator("summary").click();
  await expect(brief.getByRole("button", { name: "Show more" })).toBeVisible();
});
