import { expect, test } from "@playwright/test";

const open = async (page, query = "") => {
  await page.goto("/tests/spec.html" + query);
  await page.waitForSelector("[data-screen], .markdown", { state: "attached" });
};

const shown = (page) => page.evaluate(() => window.shown());
const card = (page, id) => page.locator(`[data-question="${id}"]`);
const sendButton = (page) => page.locator("[data-send]");
const why = (page) => page.locator(".send .why");
const questions = async (page) => {
  await open(page);
  await page.keyboard.press("ArrowRight");
  await expect.poll(() => shown(page)).toEqual(["End state"]);
  await page.keyboard.press("ArrowRight");
  await expect.poll(() => shown(page)).toEqual(["questions"]);
};

test("overview lists sections, open questions then decisions, pips follow the document, cards fit narrow width, and Document view works", async ({ page }) => {
  await page.setViewportSize({ width: 380, height: 800 });
  await open(page);
  await expect.poll(() => shown(page)).toEqual(["overview"]);
  await expect(page.locator("[data-tally]")).toContainText("1 of 3 answered");
  await expect(page.locator('[data-screen="overview"] .caps[data-list]')).toHaveText(["Sections", "Open questions", "Decisions"]);
  await expect(page.locator("[data-section-list] .row")).toHaveText(["End state", "Risks"]);
  await expect(page.locator("[data-decision-list] .row")).toHaveText([/Decisions\s*Keep `?Retry`? as a wrapper\s*Cancellation is cooperative/]);
  const asks = page.locator("[data-open-list] .row");
  await expect(asks).toHaveCount(3);
  await expect(asks.nth(0)).toContainText("Q1");
  await expect(asks.nth(0)).toContainText("Answered");
  await expect(asks.nth(1)).toContainText("Q2");
  await expect(asks.nth(1).locator(".ask-state")).toHaveText("Open");
  expect(await page.evaluate(() => Boolean(document.querySelector("[data-open-list]").compareDocumentPosition(document.querySelector("[data-decision-list]")) & Node.DOCUMENT_POSITION_FOLLOWING))).toBe(true);
  expect(await page.evaluate(() => window.pips())).toEqual(["Overview", "End state", "Open questions", "Decisions", "Risks"]);

  await page.locator('[data-ask="Q3"]').click();
  await expect.poll(() => shown(page)).toEqual(["questions"]);
  await expect.poll(() => page.evaluate(() => window.focusedCard())).toBe("Q3");
  await expect(card(page, "Q3")).toBeInViewport();
  await expect(card(page, "Q3").locator('.option[data-letter="A"] .blocks p')).toHaveText(["Yes", "Callers then get an error at once."]);

  const cards = page.locator('[data-screen="questions"] .card');
  await expect(cards).toHaveCount(3);
  await expect(cards.nth(0).locator(".option")).toHaveCount(3);
  await expect(cards.nth(0).locator(".option.chosen")).toContainText("Overall");
  await expect(cards.nth(0).locator(".badge")).toHaveText("Recommended");
  await expect(cards.nth(0).locator(".reason")).toContainText("caps the caller's wait");
  expect(await page.locator(".deck").evaluate((el) => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(0);

  await page.getByRole("button", { name: "Document" }).click();
  await expect(page.locator(".reading")).toContainText("Per attempt or overall?");
  await expect(page.locator(".reading")).toContainText("Answer: B");
});

test("keyboard navigation, option picking, notes, clearing, and letter-prefixed free text all save accurately", async ({ page }) => {
  await open(page);
  await page.keyboard.press("ArrowRight");
  await expect.poll(() => shown(page)).toEqual(["End state"]);
  await page.keyboard.press("ArrowRight");
  await expect.poll(() => shown(page)).toEqual(["questions"]);
  await expect.poll(() => page.evaluate(() => window.focusedCard())).toBe("Q1");
  await page.keyboard.press("ArrowDown");
  await expect.poll(() => page.evaluate(() => window.focusedCard())).toBe("Q2");
  await page.keyboard.press("j");
  await expect.poll(() => page.evaluate(() => window.focusedCard())).toBe("Q3");
  await page.keyboard.press("k");
  await expect.poll(() => page.evaluate(() => window.focusedCard())).toBe("Q2");
  await page.keyboard.press("ArrowRight");
  await expect.poll(() => shown(page)).toEqual(["Decisions"]);
  await page.keyboard.press("ArrowLeft");
  await expect.poll(() => shown(page)).toEqual(["questions"]);

  await card(page, "Q2").getByRole("button", { name: /The context's error/ }).click();
  await expect.poll(() => page.evaluate(() => window.saves().length)).toBe(1);
  const [[id, sent, text]] = await page.evaluate(() => window.saves());
  expect(id).toBe("w1");
  expect(sent).toMatch(/^h/);
  const openText = await page.evaluate(() => window.OPEN);
  expect(text).toBe(openText.replace("Answer:\n\n### Q3", "Answer: B\n\n### Q3"));
  await expect(card(page, "Q2").locator(".state")).toHaveText("Saved");
  await expect(page.locator(".crumb .count")).toHaveText("2 of 3 answered");

  await page.keyboard.press("ArrowLeft");
  await page.keyboard.press("ArrowLeft");
  await expect.poll(() => shown(page)).toEqual(["overview"]);
  await expect(page.locator('[data-ask="Q2"] .ask-state')).toHaveText("Answered B");
  await expect(page.locator('[data-ask="Q2"]')).toHaveClass(/settled/);
  await expect(page.locator("[data-tally]")).toContainText("2 of 3 answered");

  await page.locator('[data-section-list] .row').first().click();
  await expect.poll(() => shown(page)).toEqual(["End state"]);
  await page.keyboard.press("ArrowRight");
  await page.keyboard.press("j");
  await page.keyboard.press("j");
  await expect.poll(() => page.evaluate(() => window.focusedCard())).toBe("Q3");
  await page.keyboard.press("b");
  await expect.poll(() => page.evaluate(() => window.saves().length)).toBe(2);
  await expect(sendButton(page)).toHaveClass(/primary/);
  await expect(page.locator(".crumb .count")).toHaveText("3 of 3 answered");

  const q3 = card(page, "Q3");
  await q3.locator("textarea").fill("only when the caller asks");
  await expect(q3.locator(".state")).toHaveText("Not saved");
  await page.getByRole("heading", { name: "Open questions" }).click();
  await expect.poll(() => page.evaluate(() => window.saves().at(-1)[2])).toContain("- B. No\n\nAnswer: B\nonly when the caller asks\n\n## Decisions");

  const q1 = card(page, "Q1");
  const overall = q1.getByRole("button", { name: /Overall/ });
  await q1.locator("textarea").fill("B, but only if X");
  await overall.click();
  await expect(overall).toHaveAttribute("aria-pressed", "false");
  const last = () => page.evaluate(() => window.saves().at(-1)[2]);
  await expect.poll(last).toContain("\nAnswer: B, but only if X\n");
  expect((await last()).split("### Q2")[0]).not.toMatch(/^Answer: [A-Z]$/m);
  await page.evaluate((value) => window.pushContent(value), await last());
  await expect(q1.locator("[aria-pressed=true]")).toHaveCount(0);
  await expect(q1.locator("textarea")).toHaveValue("B, but only if X");

  await page.keyboard.press("k");
  await page.keyboard.press("k");
  await page.keyboard.press("b");
  await expect(overall).toHaveAttribute("aria-pressed", "true");
  await page.keyboard.press("b");
  await expect(overall).toHaveAttribute("aria-pressed", "false");
});

test("stale save reloads keeping draft to retry and blocks send; renamed question detaches draft", async ({ page }) => {
  await questions(page);
  const moved = await page.evaluate(() => window.OPEN + "Appended by the agent.\n");
  await page.evaluate((text) => window.staleOnce(text), moved);

  const field = card(page, "Q2").locator("textarea");
  await field.fill("kept draft");
  await field.press("ControlOrMeta+Enter");

  await expect(card(page, "Q2").locator(".message")).toContainText("changed on disk");
  await expect(field).toHaveValue("kept draft");
  await expect(why(page)).toHaveText("An answer did not save. Save it again first.");
  await expect(sendButton(page)).toBeDisabled();

  await field.press("ControlOrMeta+Enter");
  await expect.poll(() => page.evaluate(() => window.saves().length)).toBe(2);
  const saved = await page.evaluate(() => window.saves()[1][2]);
  expect(saved).toContain("Appended by the agent.");
  expect(saved).toContain("Answer: kept draft");
  await expect(card(page, "Q2").locator(".state")).toHaveText("Saved");

  await card(page, "Q3").locator("textarea").fill("my unsaved thought");
  const renamed = await page.evaluate(() =>
    window.OPEN.replace("### Q3 — Is zero attempts an error?", "### Q3 — Should zero attempts fail?"),
  );
  await page.evaluate((text) => window.pushContent(text), renamed);
  await expect(page.locator('[data-orphan="Q3"]')).toContainText("my unsaved thought");
  await expect(page.locator('[data-orphan="Q3"]')).toContainText("Is zero attempts an error?");
  await expect(card(page, "Q3").locator("h2")).toHaveText("Should zero attempts fail?");
  await expect(card(page, "Q3").locator("textarea")).toHaveValue("");
});

test("send waits for at least one saved answer and then makes one bridge call", async ({ page }) => {
  await open(page, "?zero=1");
  await expect(sendButton(page)).toHaveCount(0);

  await page.evaluate(() => window.pushContent(window.OPEN.replace("Answer: B", "Answer:")));
  await expect(sendButton(page)).toBeDisabled();
  await expect(why(page)).toHaveText("Answer at least one question first.");
  await expect(page.locator(".send-button")).toHaveAttribute("title", "Answer at least one question first.");

  await page.keyboard.press("ArrowRight");
  await page.keyboard.press("ArrowRight");
  const field = card(page, "Q1").locator("textarea");
  await field.fill("an unsaved note");
  await expect(sendButton(page)).toBeDisabled();
  await expect(why(page)).toContainText("Save your typed answer first");

  await page.evaluate(() => window.holdSaves());
  await field.press("ControlOrMeta+Enter");
  await expect(why(page)).toHaveText("Wait for the save to finish.");
  await page.evaluate(() => window.releaseSaves());
  await expect(sendButton(page)).toBeEnabled();
  await expect(sendButton(page)).toHaveClass(/outline/);

  await sendButton(page).click();
  await expect(why(page)).toHaveText("Typed into the conversation.");
  expect(await page.evaluate(() => window.sends())).toEqual([["w1"]]);
});

test("zero-open, topic-grouped, plain-bullet, and freeform spec shapes render cleanly", async ({ page }) => {
  await open(page, "?zero=1");
  await expect(page.locator("[data-tally]")).toHaveText("No open questions");
  expect(await page.evaluate(() => window.pips())).toEqual(["Overview", "Decisions"]);
  await expect(page.locator('[data-screen="overview"]')).not.toContainText("None.");
  await expect(page.locator("[data-open-list]")).toHaveCount(0);

  await open(page, "?clef=1");
  expect(await page.evaluate(() => window.pips())).toEqual(["Overview", "Open questions", "Product", "The Clef call", "Storage"]);
  await expect(page.locator('[data-screen="overview"] .caps').first()).toHaveText("Spec · 7 decisions");
  await expect(page.locator("[data-decision-list] .row")).toHaveText([
    /Product · 3 decisions\s*Grams go entirely\s*The bars go\s*A failed estimate shows no dots/,
    /The Clef call · 2 decisions/,
    /Storage · 2 decisions/,
  ]);
  await page.locator("[data-decision-list] .row").nth(1).click();
  await expect.poll(() => shown(page)).toEqual(["The Clef call"]);
  await expect(page.locator('[data-screen="The Clef call"] .markdown strong')).toHaveCount(2);

  await open(page, "?bullets=1");
  expect(await page.evaluate(() => window.pips())).toEqual(["Overview", "Decisions"]);
  await page.locator("[data-decision-list] .row").click();
  await expect.poll(() => shown(page)).toEqual(["Decisions"]);
  await expect(page.locator('[data-screen="Decisions"]')).toContainText("Retries stop after three attempts");

  await open(page, "?freeform=1");
  await expect(page.locator(".pip")).toHaveCount(0);
  await expect(page.locator(".markdown").first()).toContainText("Do the thing the old way.");
});

test("d2 fences draw across question, decision, and section screens and survive saving an answer", async ({ page }) => {
  await open(page, "?d2=1");
  const fence = (screen) => page.locator(`[data-screen="${screen}"] pre.diagram`);

  await page.getByRole("button", { name: "Next open question" }).click();
  await expect(fence("questions")).toHaveCount(1);
  await expect(page.locator('[data-screen="questions"] pre:not(.diagram) code')).toHaveCount(0);
  await page.locator('[data-question="Q2"] .option').first().click();
  await expect.poll(() => page.evaluate(() => window.saves().length)).toBe(1);
  await expect(page.locator('[data-question="Q1"] pre.diagram')).toHaveCount(1);

  await page.getByRole("button", { name: "Next screen" }).click();
  await expect.poll(() => shown(page)).toEqual(["Decisions"]);
  await expect(fence("Decisions")).toHaveCount(1);

  await page.getByRole("button", { name: "Next screen" }).click();
  await expect.poll(() => shown(page)).toEqual(["Risks"]);
  await expect(fence("Risks")).toHaveCount(1);
});

test("a pushed answer cannot be overwritten by blurring a pending note", async ({ page }) => {
  await questions(page);
  const field = card(page, "Q2").locator("textarea");
  await field.fill("local draft");
  await page.evaluate(() => window.pushContent(window.OPEN.replace("Answer:\n\n### Q3", "Answer: B\n\n### Q3")));
  await expect(card(page, "Q2").locator(".message")).toContainText("changed on disk");
  await page.getByRole("heading", { name: "Open questions" }).click();
  await expect(field).toHaveValue("local draft");
  expect(await page.evaluate(() => window.saves())).toEqual([]);
  await field.press("ControlOrMeta+Enter");
  await expect.poll(() => page.evaluate(() => window.saves().length)).toBe(1);
});

test("late echoes from earlier saves never roll back an in-flight answer or reset the reader", async ({ page }) => {
  await questions(page);
  const q = card(page, "Q2");
  const pick = (letter) => q.locator('[data-letter="' + letter + '"]').click();
  await pick("A");
  await expect(q.locator(".state")).toHaveText("Saved");
  await pick("B");
  await expect(q.locator(".state")).toHaveText("Saved");
  await page.evaluate(() => window.holdSaves());
  await pick("A");
  await expect.poll(() => page.evaluate(() => window.saves().length)).toBe(3);
  for (const index of [0, 1, 2]) {
    await page.evaluate((i) => window.echoSave(i), index);
    await expect.poll(() => shown(page)).toEqual(["questions"]);
  }
  await page.evaluate(() => window.releaseSaves());
  await expect(q.locator(".state")).toHaveText("Saved");
  await expect(q.locator(".option.chosen")).toHaveAttribute("data-letter", "A");
});

test("an unclosed fence cannot swallow the next question during save", async ({ page }) => {
  await questions(page);
  const field = card(page, "Q2").locator("textarea");
  await field.fill("```md\nunclosed example");
  await field.press("ControlOrMeta+Enter");
  await expect(card(page, "Q2").locator(".message")).toContainText("code fences");
  expect(await page.evaluate(() => window.saves())).toEqual([]);
  await expect(field).toHaveValue("```md\nunclosed example");
});
