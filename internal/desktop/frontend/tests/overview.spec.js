import { expect, test } from "@playwright/test";

const open = async (page, query = "") => {
  await page.goto("/tests/overview.html" + query);
  await page.waitForSelector(".orchestrator .words");
};

const lead = (page, name) => page.getByRole("button", { name: new RegExp(`^${name} · `) });
const box = (locator) => locator.evaluate((el) => el.getBoundingClientRect().toJSON());

test("one tier column: orchestrator, leads in stage order, this session", async ({ page }) => {
  await open(page);
  await expect(page.locator(".tier .label")).toHaveText(["Orchestrator", "Leads", "This session"]);
  await expect(page.locator(".orchestrator")).toContainText("Claude Code");
  await expect(page.locator(".orchestrator")).toContainText("waiting on Implementation");
  await expect(page.locator(".leads .name")).toHaveText(["Research", "Plan", "Implementation"]);

  const [label, body] = await Promise.all([box(page.locator(".leads .label")), box(page.locator(".leads .body"))]);
  expect(body.left).toBeGreaterThan(label.right);
});

test("every tier is divided from the block above by a hairline", async ({ page }) => {
  await open(page);
  const edges = await page.locator(".tier").evaluateAll((tiers) =>
    tiers.map((el) => {
      const style = getComputedStyle(el);
      return { top: style.borderTopWidth, pad: style.paddingTop };
    }),
  );
  expect(edges).toHaveLength(3);
  for (const edge of edges) expect(edge).toEqual({ top: "1px", pad: "12px" });
});

test("the summary heads the pane above the first tier, with no tier label", async ({ page }) => {
  await open(page);
  const summary = page.locator(".summary");
  await expect(summary.locator(".text")).toHaveText(/^Migrating checkout to the PaymentIntent v2 client/);
  await expect(summary.locator(".label")).toHaveCount(0);
  const [block, tier] = await Promise.all([box(summary), box(page.locator(".tier").first())]);
  expect(block.bottom).toBeLessThanOrEqual(tier.top);
  expect(await summary.evaluate((el) => el.nextElementSibling?.classList.contains("orchestrator"))).toBe(true);
});

test("a settled summary names the stage it was written for", async ({ page }) => {
  await open(page);
  await expect(page.locator(".summary .meta")).toHaveText(/^As of Implementation · \d+m ago$/);
  await open(page, "?summary=short");
  await expect(page.locator(".summary .meta")).toHaveText(/^As of Plan · (now|\d+m ago)$/);
});

test("a session without a summary says when one will come", async ({ page }) => {
  await open(page, "?summary=empty");
  await expect(page.locator(".summary .text")).toHaveText("No summary yet");
  await expect(page.locator(".summary .meta")).toHaveText("Written when the first lead starts");
  const ink = (selector) => page.locator(selector).evaluate((el) => getComputedStyle(el).color);
  expect(await ink(".summary .text")).toBe(await ink(".summary .meta"));
});

test("the empty summary holds a short summary's footprint", async ({ page }) => {
  const height = async (query) => {
    await open(page, query);
    return (await box(page.locator(".summary"))).height;
  };
  expect(await height("?summary=empty")).toBe(await height("?summary=short"));
});

test("narrow, the long summary wraps across the full width without ellipsis", async ({ page }) => {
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
  const [line, body] = await Promise.all([box(text), box(page.locator(".orchestrator"))]);
  expect(Math.abs(line.left - body.left)).toBeLessThanOrEqual(1);
  expect(Math.abs(line.right - body.right)).toBeLessThanOrEqual(1);
});

test("only the live lead opens; finished leads keep their document and count", async ({ page }) => {
  await open(page);
  await expect(lead(page, "Implementation")).toHaveAttribute("aria-expanded", "true");
  await expect(lead(page, "Research")).toHaveAttribute("aria-expanded", "false");
  await expect(page.locator(".lead").first()).toContainText("R3");
  await expect(page.locator(".lead").first()).toContainText("2 subagents");
  await expect(page.getByRole("button", { name: /^Codebase Researcher/ })).toHaveCount(0);

  await lead(page, "Research").click();
  await expect(page.getByRole("button", { name: /^Codebase Researcher/ })).toBeVisible();

  await page.getByRole("button", { name: "Open R3-retry.md" }).click();
  await expect.poll(() => page.evaluate(() => window.opened)).toEqual(["thoughts/shared/research/R3-retry.md"]);
});

test("a finished lead's chevron opens and closes its subagents", async ({ page }) => {
  for (const query of ["", "?narrow"]) {
    await open(page, query);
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

test("a lead with no subagents has no chevron and claims no expansion", async ({ page }) => {
  await open(page);
  const plan = page.locator('[data-agent-id="plan"]');
  await expect(plan.locator(".disclosure")).toHaveCount(0);
  await expect(lead(page, "Plan")).not.toHaveAttribute("aria-expanded");
  const [planTime, researchTime] = await Promise.all([
    box(plan.locator(".facts")),
    box(page.locator('[data-agent-id="research"] .facts')),
  ]);
  expect(Math.abs(planTime.right - researchTime.right)).toBeLessThanOrEqual(1);
});

test("a click on a lead's badge lands on the badge and opens its document", async ({ page }) => {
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
  }
});

test("same-type direct children keep their own assigned names and fallback labels", async ({ page }) => {
  await open(page, "?tree=codex");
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
});

test("nested names stay with their UUIDs, including finished rows", async ({ page }) => {
  await open(page, "?tree=codex");
  await expect(page.locator('[data-agent-id="codex-nested-named"] .head')).toHaveAttribute(
    "aria-label", "Code Reviewer · /root/review_security/child_work/check_authentication_and_authorization_for_every_privileged_request_and_token_refresh_case · working",
  );
  await expect(page.locator('[data-agent-id="codex-nested-unnamed"] .head')).toHaveAttribute(
    "aria-label", "Code Reviewer · working",
  );
  await expect(page.locator('[data-agent-id="codex-nested-finished"] .head')).toHaveAttribute(
    "aria-label", "Code Reviewer · /root/review_security/child_work/write_tests · done",
  );
});

test("a lead's square fills once done and rings while live", async ({ page }) => {
  await open(page);
  const square = (name) =>
    lead(page, name).locator(".square").evaluate((el) => {
      const style = getComputedStyle(el);
      return { filled: style.backgroundColor !== "rgba(0, 0, 0, 0)", ringed: style.outlineStyle !== "none" };
    });
  expect(await square("Research")).toEqual({ filled: true, ringed: false });
  expect(await square("Implementation")).toEqual({ filled: false, ringed: true });
});

test("a live lead's row sits as far below its top as a finished lead's", async ({ page }) => {
  await open(page);
  const inset = (name) =>
    lead(page, name).evaluate((toggle) => toggle.getBoundingClientRect().top - toggle.closest(".lead").getBoundingClientRect().top);
  expect(await inset("Implementation")).toBe(await inset("Research"));
});

test("each section label shares a baseline with its first row", async ({ page }) => {
  await open(page);
  const baseline = (locator) =>
    locator.evaluate((el) => {
      const probe = document.createElement("span");
      probe.style.cssText = "display:inline-block;width:0;height:0;vertical-align:baseline";
      el.prepend(probe);
      const y = probe.getBoundingClientRect().bottom;
      probe.remove();
      return y;
    });
  const pairs = [
    [".orchestrator .label", ".orchestrator .provider"],
    [".leads .label", ".leads .name"],
    [".session .label", ".session .repo-name"],
  ];
  for (const [label, row] of pairs) {
    const [a, b] = await Promise.all([baseline(page.locator(label).first()), baseline(page.locator(row).first())]);
    expect(Math.abs(a - b)).toBeLessThanOrEqual(1.5);
  }
});

test("each subagent says what it is doing now and what it wrote", async ({ page }) => {
  await open(page);
  const implementer = page.locator(".agent").filter({ hasText: "Swap PaymentIntent" });
  await expect(implementer).toContainText("now Edit web/checkout/pay.ts");
  await expect(implementer).toContainText("wrote intent.ts, stripe.go");
  await expect(page.locator(".agent").filter({ hasText: "Partial-capture refunds" })).toContainText("thinking");
  const finished = page.locator(".agent.finished");
  await expect(finished).toContainText("Test Writer");
  await expect(finished).toContainText("wrote refund.test.ts");
});

test("a subagent's state is a Mitre icon and a lead's caret a disclosure", async ({ page }) => {
  await open(page);
  await expect(page.locator(".agent.finished .head [data-icon]")).toHaveAttribute("data-icon", "succeeded");
  await expect(page.locator(".agent:not(.finished) .head [data-icon]")).toHaveCount(3);
  for (const icon of await page.locator(".agent:not(.finished) .head [data-icon]").all()) {
    await expect(icon).toHaveAttribute("data-icon", "running");
  }
  await expect(lead(page, "Implementation").locator("..").locator('[data-icon="disclosure-open"]')).toHaveCount(1);
  await expect(lead(page, "Research").locator("..").locator('[data-icon="disclosure-closed"]')).toHaveCount(1);
});

test("clicking a subagent expands its tool history and outcome", async ({ page }) => {
  await open(page);
  const writer = page.getByRole("button", { name: /^Test Writer/ });
  await writer.click();
  await expect(writer).toHaveAttribute("aria-expanded", "true");
  await expect(page.locator(".message")).toHaveText("Wrote the refund tests.");
  await expect(page.locator(".detail")).toContainText("18.4k tokens");

  await page.getByRole("button", { name: /^Implementer · working/ }).first().click();
  await expect(page.locator(".event")).toContainText("Edit web/checkout/intent.ts");
});

test("this session lists the repositories and adds more", async ({ page }) => {
  await open(page);
  const session = page.getByRole("region", { name: "This session" });
  await expect(session).toContainText("acme/web");
  await expect(session).toContainText("2 commits");
  await expect(session).toContainText("+74");
  await expect(session).toContainText("read-only");
  await session.getByRole("button", { name: "Add repos" }).click();
  await expect.poll(() => page.evaluate(() => window.overviewAdded())).toBe(1);
});

test("add repos sits on the body column's right edge, wide and narrow", async ({ page }) => {
  for (const query of ["", "?narrow"]) {
    await open(page, query);
    const [button, body] = await Promise.all([
      box(page.getByRole("region", { name: "This session" }).getByRole("button", { name: "Add repos" })),
      box(page.locator(".session .body")),
    ]);
    expect(Math.abs(button.right - body.right)).toBeLessThanOrEqual(1);
  }
});

test("the orchestrator's time sits on the body column's right edge", async ({ page }) => {
  await open(page);
  const [time, body] = await Promise.all([box(page.locator(".orchestrator .time")), box(page.locator(".orchestrator .body"))]);
  expect(Math.abs(time.right - body.right)).toBeLessThanOrEqual(1);
});

test("a long root tool target truncates inside the row, left of the time", async ({ page }) => {
  await open(page, "?longdoing");
  const doing = page.locator(".orchestrator .doing");
  await expect(doing).toBeVisible();
  expect(await doing.evaluate((el) => el.scrollWidth > el.clientWidth)).toBe(true);
  expect(await doing.evaluate((el) => getComputedStyle(el).textOverflow)).toBe("ellipsis");
  const [d, time, body] = await Promise.all([box(doing), box(page.locator(".orchestrator .time")), box(page.locator(".orchestrator .body"))]);
  expect(d.right).toBeLessThanOrEqual(time.left);
  expect(time.right).toBeLessThanOrEqual(body.right + 1);
});

test("narrow, each label heads its tier and finished leads drop their count", async ({ page }) => {
  await open(page, "?narrow");
  const [label, body] = await Promise.all([box(page.locator(".leads .label")), box(page.locator(".leads .body"))]);
  expect(body.top).toBeGreaterThanOrEqual(label.bottom);
  await expect(page.locator(".lead").first().locator(".count")).toBeHidden();
});

test("a provider that reports only the root shows its note and says working", async ({ page }) => {
  await open(page, "?tree=opencode");
  await expect(page.locator(".coverage")).toHaveText(
    "OpenCode reports the root agent only, so working and idle come from its terminal.",
  );
  await expect(page.locator(".orchestrator .words")).toHaveText("working");
  await expect(page.locator(".leads")).toHaveCount(0);
});

test("Codex has no coverage sentence", async ({ page }) => {
  await open(page, "?tree=codex");
  await expect(page.locator(".coverage")).toHaveCount(0);
  await expect(page.locator("body")).not.toContainText("Codex CLI reports its agents starting and stopping");
});

test("narrow long names truncate while state and disclosure controls remain usable", async ({ page }) => {
  for (const query of ["?tree=codex", "?tree=codex&narrow"]) {
    await open(page, query);
    const direct = page.locator('[data-agent-id="codex-direct-b"]');
    const directName = direct.locator(".task-name");
    await expect(directName).toBeVisible();
    expect(await directName.evaluate((el) => el.scrollWidth > el.clientWidth)).toBe(true);
    const [nameBox, factsBox] = await Promise.all([box(directName), box(direct.locator(".facts"))]);
    expect(nameBox.right).toBeLessThanOrEqual(factsBox.left);
    await expect(direct.locator(".square")).toBeVisible();
    await expect(direct.locator(".facts")).toBeVisible();
    await expect(direct.locator(".toggle")).not.toHaveAttribute("aria-expanded");
    await expect(direct.locator(".disclosure")).toHaveCount(0);

    const nested = page.locator('[data-agent-id="codex-nested-named"]');
    const nestedName = nested.locator(".task-name");
    expect(await nestedName.evaluate((el) => el.scrollWidth > el.clientWidth)).toBe(true);
    const [nestedNameBox, timeBox] = await Promise.all([box(nestedName), box(nested.locator(".time"))]);
    expect(nestedNameBox.right).toBeLessThanOrEqual(timeBox.left);
    await expect(nested.locator(".time")).toBeVisible();
    await expect(nested.locator(".head")).toHaveAttribute("aria-expanded", "false");
    await nested.locator(".head").click();
    await expect(nested.locator(".head")).toHaveAttribute("aria-expanded", "true");

    const overflow = await page.evaluate(() => ({
      body: document.body.scrollWidth > document.body.clientWidth,
      document: document.documentElement.scrollWidth > document.documentElement.clientWidth,
    }));
    expect(overflow).toEqual({ body: false, document: false });
  }
});

test("a pushed tree replaces the drawn one", async ({ page }) => {
  await open(page);
  await expect(lead(page, "Implementation")).toBeVisible();
  await page.evaluate(() => window.pushTree("opencode"));
  await expect(page.locator(".coverage")).toBeVisible();
  await expect(page.locator(".leads")).toHaveCount(0);
});

test("reduced motion keeps the live lead's ring steady", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await open(page);
  const animated = await lead(page, "Implementation")
    .locator(".square")
    .evaluate((el) => getComputedStyle(el).animationName);
  expect(animated).toBe("none");
});

test("pull requests sit between the summary and the orchestrator, in arrival order", async ({ page }) => {
  await open(page, "?pulls=rows");
  await expect(page.locator(".tier .label")).toHaveText(["Pull requests", "Orchestrator", "Leads", "This session"]);
  expect(await page.locator(".summary").evaluate((el) => el.nextElementSibling?.classList.contains("pulls"))).toBe(true);
  await expect(page.locator(".pulls .title")).toHaveText([
    "Swap PaymentIntent for the v2 client",
    "Partial-capture refunds",
    "Retire the v1 client",
    "Draft the refund endpoint",
    "Abandon the batch refunds",
  ]);
  await expect(page.locator(".pulls .number")).toHaveText(["#41", "#7", "#39", "#12", "#9"]);
});

// The repo and state were missing, so two repos' rows and a merged pull request looked alike.
test("a pull request row reads icon, number, title, then repo, coloured by state", async ({ page }) => {
  await open(page, "?pulls=rows");
  const order = await page.locator(".pulls .pull").first().evaluate((row) => [...row.children].map((child) => child.getAttribute("class")?.split(" ")[0]));
  expect(order).toEqual(["icon", "number", "title", "repo"]);
  await expect(page.locator(".pulls .repo")).toHaveText(["web", "payments", "web", "api", "api"]);
  await expect(page.locator(".pulls .pull").first()).toHaveAttribute("title", "acme/web");

  const ink = (state) => page.locator(`.pulls .pull[data-state="${state}"] .icon`).first().evaluate((svg) => getComputedStyle(svg).color);
  expect(await ink("open")).toBe("rgb(166, 218, 149)");
  expect(await ink("merged")).toBe("rgb(198, 160, 246)");
  expect(await ink("draft")).toBe("rgb(128, 135, 162)");
  expect(await ink("closed")).toBe("rgb(237, 135, 150)");
});

test("clicking a pull request opens it on GitHub", async ({ page }) => {
  await open(page, "?pulls=rows");
  await page.getByRole("link", { name: /Partial-capture refunds/ }).click();
  await expect.poll(() => page.evaluate(() => window.openedURL)).toBe("https://github.com/acme/payments/pull/7");
  expect(page.url()).toContain("/tests/overview.html");
});

test("a session with no pull requests has no Pull requests tier", async ({ page }) => {
  await open(page);
  await expect(page.locator(".pulls")).toHaveCount(0);
});

test("without a working GitHub credential the tier says so in one faint line", async ({ page }) => {
  await open(page, "?pulls=signedout");
  await expect(page.locator(".pulls .note")).toHaveText("GitHub is not signed in");
  await expect(page.locator(".pulls .pull")).toHaveCount(0);
  const ink = (selector) => page.locator(selector).evaluate((el) => getComputedStyle(el).color);
  expect(await ink(".pulls .note")).toBe(await ink(".summary .meta"));
});

test("the brief below the headline renders safe Markdown and collapses", async ({ page }) => {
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
});

test("brief checklists distinguish completed and open work without allowing edits", async ({ page }) => {
  await open(page);
  await page.evaluate(() => window.pushBrief("- [x] Deploy\n- [ ] Verify"));
  const tasks = page.locator(".brief").getByRole("checkbox");
  await expect(tasks).toHaveCount(2);
  await expect(tasks.first()).toBeChecked();
  await expect(tasks.last()).not.toBeChecked();
  await expect(tasks.first()).toBeDisabled();
  await expect(tasks.last()).toBeDisabled();
});

test("legacy digests keep literal tags and visible line breaks", async ({ page }) => {
  await open(page, "?brief=legacy");
  const prose = page.locator(".brief .prose");
  expect(await prose.innerText()).toBe("Changed <button> to <a>.\nWaiting on approval.");
});

test("the brief follows status updates without reopening a collapsed section", async ({ page }) => {
  await open(page);
  const brief = page.locator(".brief");
  await expect(brief).toHaveCount(0);
  await page.evaluate(() => window.pushBrief("First"));
  await brief.locator("summary").click();
  await page.evaluate(() => window.pushBrief("Revised"));
  await expect(brief.locator("p")).toHaveText("Revised");
  await expect(brief.locator("p")).toBeHidden();
  await page.evaluate(() => window.pushBrief(""));
  await expect(brief).toHaveCount(0);
});

test("the orchestrator names its profile beside the runner, and the default profile names the runner alone", async ({ page }) => {
  await open(page, "?tree=profiled");
  await expect(page.locator(".orchestrator .provider")).toHaveText("Claude Code · Lifesum");

  await open(page);
  await expect(page.locator(".orchestrator .provider")).toHaveText("Claude Code");
});

// Catches an empty Todos row drawn for a session with no todo documents.
test("a session with no todo documents has no todo row", async ({ page }) => {
  await open(page);
  await expect(page.locator(".todos")).toHaveCount(0);
  await expect(page.locator(".tier .label")).toHaveText(["Orchestrator", "Leads", "This session"]);
});

// Catches a button per open item instead of per document, a count that drifts from the rail's wording or colour, or a finished document dropped.
test("one button per todo document, titled and counted like the rail, with no count when nothing is open", async ({ page }) => {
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
});

// Catches a button opening the wrong document, or opening it at a line as a todo item did.
test("a todo button opens its document", async ({ page }) => {
  await open(page, "?todos=rows");
  await page.getByRole("button", { name: /^Keys/ }).click();
  await expect.poll(() => page.evaluate(() => window.opened)).toEqual(["thoughts/shared/todos/T2-keys.md"]);
  expect(await page.evaluate(() => window.calls.some((call) => call.method === "OpenDocumentAt"))).toBe(false);
});
