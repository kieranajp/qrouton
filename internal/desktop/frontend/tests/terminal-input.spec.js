import { expect, test } from "@playwright/test";

const open = async (page, ids = ["t1"], hold = true) => {
  await page.goto(`/tests/terminal-input.html?ids=${ids.join(",")}`);
  for (const id of ids) await page.waitForFunction((id) => window.terminalInput?.ready(id), id);
  for (const id of hold ? ids : []) await page.evaluate((id) => window.terminalInput.control(1, 0, 0, id), id);
  await page.evaluate(() => window.terminalInput.forget());
};
const run = (page, name, ...args) => page.evaluate(([name, args]) => window.terminalInput[name](...args), [name, args]);
const sent = (page, id) => run(page, "sent", id);
const kinds = async (page) => [...new Set((await sent(page)).map(([kind]) => kind))];
const text = async (page, kind) => (await sent(page)).filter(([sort]) => sort === kind).map(([, data]) => data).join("");
const focus = (page) => page.locator(".xterm-helper-textarea").first().focus();
const box = (page) => page.locator(".xterm-screen").first().boundingBox();

// Pins xterm's private onUserInput, the only thing that tells typing from an answer.
test("typing, paste, Shift+Enter and composition are input", async ({ page }) => {
  await open(page);
  await focus(page);
  await page.keyboard.type("hi");
  await page.keyboard.press("ArrowUp");
  await run(page, "paste", "pasté");
  await page.keyboard.press("Shift+Enter");
  await expect.poll(() => text(page, "write")).toBe("hi\x1b[Apasté\x1b[200~\n\x1b[201~");

  await run(page, "forget");
  const composing = await page.context().newCDPSession(page);
  await composing.send("Input.imeSetComposition", { text: "に", selectionStart: 1, selectionEnd: 1 });
  await composing.send("Input.insertText", { text: "日" });
  await expect.poll(() => text(page, "write")).toBe("日");
  expect(await kinds(page)).toEqual(["write"]);
});

test("a device query, a colour query and a focus report are replies", async ({ page }) => {
  await open(page);
  await run(page, "print", "\x1b[c\x1b[6n\x1b]11;?\x07\x1b[?1004h");
  await focus(page);
  await expect.poll(() => text(page, "reply")).toContain("\x1b[I");
  expect(await text(page, "reply")).toContain("\x1b[?1;2c\x1b[1;1R\x1b]11;rgb:");
  expect(await kinds(page)).toEqual(["reply"]);
});

// xterm calls each of these user input, so counted as such they would take the
// terminal from whoever is using it.
test("mouse movement and the wheel are replies, even on the alternate screen", async ({ page }) => {
  await open(page);
  const { x, y } = await box(page);
  await run(page, "print", "\x1b[?1003h\x1b[?1006h");
  await page.mouse.move(x + 40, y + 40);
  await page.mouse.move(x + 80, y + 80);
  await page.mouse.wheel(0, 200);
  await expect.poll(() => text(page, "reply")).toMatch(/\x1b\[<35;.*\x1b\[<65;/);

  await run(page, "print", "\x1b[?1003l\x1b[?1000h\x1b[?1006l");
  await run(page, "forget");
  await page.mouse.wheel(0, 200);
  await expect.poll(() => text(page, "reply")).not.toBe("");

  await run(page, "print", "\x1b[?1000l\x1b[?1049h");
  await run(page, "forget");
  await page.mouse.wheel(0, 200);
  await expect.poll(() => text(page, "reply")).toContain("\x1b[B");
  expect(await kinds(page)).toEqual(["reply"]);
});

test("two windows on one terminal give one answer, and it does not count as typing", async ({ page }) => {
  await open(page, ["t1", "t2"]);
  await run(page, "control", true, 80, 10, "t1");
  await run(page, "control", false, 80, 10, "t2");
  for (const id of ["t1", "t2"]) await run(page, "print", "\x1b[c", id);
  await expect.poll(() => sent(page, "t1")).toEqual([["reply", "\x1b[?1;2c"]]);
  expect(await sent(page, "t2")).toEqual([]);
});

test("one call is in flight at a time, and what waits goes together in order", async ({ page }) => {
  await open(page);
  await focus(page);
  await run(page, "hold", true);
  await page.keyboard.type("abc");
  await run(page, "print", "\x1b[c");
  await page.keyboard.type("de");
  await expect.poll(() => sent(page)).toEqual([["write", "a"]]);
  await run(page, "hold", false);
  await expect.poll(() => sent(page)).toEqual([["write", "a"], ["write", "bc"], ["reply", "\x1b[?1;2c"], ["write", "de"]]);
});

test("a plain click takes the terminal and never reaches its program", async ({ page }) => {
  await open(page);
  await run(page, "control", false, 80, 10);
  await run(page, "print", "\x1b[?1000h\x1b[?1006h");
  const { x, y } = await box(page);
  await page.mouse.click(x + 40, y + 40);
  await expect.poll(() => sent(page)).toEqual([["take"]]);

  await run(page, "control", true, 80, 10);
  await run(page, "forget");
  await page.mouse.click(x + 40, y + 40);
  await expect.poll(() => text(page, "reply")).toMatch(/^\x1b\[<0;.*M\x1b\[<0;.*m$/);
  expect(await kinds(page)).toEqual(["reply"]);
});

test("selecting text, a right click or a drag takes nothing", async ({ page }) => {
  await open(page);
  await run(page, "control", false, 80, 10);
  await run(page, "print", "some words to select");
  const { x, y } = await box(page);
  const drag = async () => {
    await page.mouse.move(x + 4, y + 6);
    await page.mouse.down();
    await page.mouse.move(x + 90, y + 6, { steps: 4 });
    await page.mouse.up();
  };
  await drag();
  await page.mouse.click(x + 40, y + 40, { button: "right" });
  await run(page, "print", "\x1b[?1002h\x1b[?1006h");
  await drag();
  await focus(page);
  await page.keyboard.press("z");
  await expect.poll(async () => (await sent(page)).filter(([kind]) => kind !== "reply")).toEqual([["write", "z"]]);
});

test("taking the terminal tells a program that asked about focus, once", async ({ page }) => {
  await open(page);
  const own = await run(page, "view");
  await run(page, "control", false, 80, 10);
  await focus(page);
  await run(page, "print", "\x1b[?1004h");
  await run(page, "forget");
  await run(page, "control", 2, own.cols, own.rows);
  await run(page, "control", 2, own.cols, own.rows);
  await run(page, "print", "");
  await expect.poll(() => sent(page)).toEqual([["reply", "\x1b[I"]]);
});

test("a watching window draws the holder's size, shrinks to nine pixels, then scrolls", async ({ page }) => {
  await open(page);
  const view = () => run(page, "view");
  const own = await view();
  expect(own.font).toBe(13);

  await run(page, "control", false, own.cols + 10, own.rows);
  await expect.poll(async () => (await view()).cols).toBe(own.cols + 10);
  const near = await view();
  expect(near.rows).toBe(own.rows);
  expect(near.font).toBeLessThan(13);
  expect(near.font).toBeGreaterThan(9);
  expect(near.screen).toBeLessThanOrEqual(near.host);
  expect(near.scrolls).toBe(false);

  await run(page, "control", false, own.cols * 3, own.rows);
  await expect.poll(view).toMatchObject({ cols: own.cols * 3, font: 9, scrolls: true });

  await run(page, "control", false, 40, 5);
  await expect.poll(view).toMatchObject({ cols: 40, rows: 5, font: 13, scrolls: false });
  expect(await run(page, "sizes")).toBe(0);

  await run(page, "control", true, own.cols, own.rows);
  await expect.poll(view).toEqual(own);
});

test("a watching window goes on reporting the size it would use itself", async ({ page }) => {
  await open(page);
  const own = await run(page, "view");
  await run(page, "control", false, own.cols * 2, own.rows);
  await run(page, "resizeWindow", 600);
  await expect.poll(() => run(page, "sizes")).toBe(1);
  await expect.poll(() => run(page, "view")).toMatchObject({ cols: own.cols * 2, font: 9 });
  const [cols, rows] = await run(page, "reported");
  await run(page, "control", 2, cols, rows);
  const after = await run(page, "view");
  expect(after.font).toBe(13);
  expect(after.cols).toBeLessThan(own.cols);
  expect(await run(page, "sizes")).toBe(1);
});

test("a holder ignores its own size coming back, and a daemon that names none", async ({ page }) => {
  await open(page);
  const own = await run(page, "view");
  await run(page, "control", true, own.cols, own.rows);
  await run(page, "control", true, 40, 5);
  await run(page, "control", false);
  await run(page, "print", "");
  expect(await run(page, "view")).toEqual(own);
});

test("a hidden terminal that takes over reports no size but its own", async ({ page }) => {
  await open(page);
  const own = await run(page, "view");
  await run(page, "control", false, 40, 5);
  await expect.poll(() => run(page, "view")).toMatchObject({ cols: 40 });
  await run(page, "hide", true);
  await run(page, "control", true, own.cols, own.rows);
  await run(page, "print", "");
  expect(await run(page, "view")).toMatchObject({ cols: own.cols, rows: own.rows });
  await run(page, "hide", false);
  await page.waitForTimeout(100);
  expect(await run(page, "sizes")).toBe(0);
});

const QUERY = "\x1b[c";
const ANSWER = "\x1b[?1;2c";
const at = (offset, cols, revision, rows = 10) => ({ offset: String(offset), size: { cols, rows }, revision: String(revision) });

test("held output is drawn at the size each part was written for", async ({ page }) => {
  await open(page);
  // Cursor addressing does not reflow, so it shows which grid it met.
  await run(page, "output", "\x1b[2J\x1b[1;999Hx\x1b[2;999Hy", 1000, { replay: true, sizes: [at(0, 30, 98), at(1000 + 13, 40, 98)] });
  await run(page, "print", "");
  const rows = await run(page, "lines");
  expect(rows.map((row) => row.search(/[xy]/))).toEqual([29, 39]);
});

test("a window that takes over keeps the old size until the output reaches its own", async ({ page }) => {
  await open(page);
  const own = await run(page, "view");
  await run(page, "control", false, 60, 10);
  await run(page, "control", 5, 60, 10, "t1", 4);
  await run(page, "print", "");
  expect((await run(page, "view")).cols).toBe(60);
  await run(page, "output", QUERY + "old" + QUERY, 0, { sizes: [at(QUERY.length + 3, own.cols, 5, own.rows)] });
  await run(page, "print", "");
  expect(await run(page, "view")).toEqual(own);
  // The first query was written for whoever held it before, who has answered.
  await expect.poll(() => run(page, "grants")).toEqual([["5", ANSWER]]);
});

test("a reply waiting behind a call keeps the grant it was made under", async ({ page }) => {
  await open(page);
  await run(page, "control", 1, 80, 10);
  await focus(page);
  await run(page, "hold", true);
  await page.keyboard.type("a");
  await run(page, "print", QUERY);
  await run(page, "control", false, 60, 10, "t1", 2);
  await run(page, "print", QUERY);
  await run(page, "control", 3, 80, 10);
  await run(page, "print", QUERY);
  await run(page, "hold", false);
  await expect.poll(() => run(page, "grants")).toEqual([["1", ANSWER], ["3", ANSWER]]);
});

// What a tab asks before its first driver comes both live and in the replay.
test("the first driver answers once what a tab asked before and during its first drive", async ({ page }) => {
  await open(page, ["t1"], false);
  // All at once, so the grant arrives before any of the output is drawn.
  await run(page, "all", [
    ["announceNobody"],
    ["output", QUERY, 0],
    ["announce", 80, 10, 1, 0],
    ["output", QUERY, QUERY.length],
    ["control", 1, 80, 10],
    ["output", QUERY + QUERY, 0, { replay: true, first: true, sizes: [at(QUERY.length, 80, 1)] }],
  ]);
  await run(page, "print", "");
  const answers = async () => (await run(page, "grants")).flatMap(([grant, text]) => text.split(ANSWER).slice(1).map(() => grant));
  await expect.poll(answers).toEqual(["1", "1"]);
});

test("a driver's replay is drawn at each size it had, and ends at its own", async ({ page }) => {
  await open(page);
  const own = await run(page, "view");
  await run(page, "control", 3, own.cols, own.rows);
  const text = "\x1b[2J\x1b[1;999Hx\x1b[2;999Hy";
  await run(page, "output", text, 0, { replay: true, sizes: [at(0, 30, 3), at(13, own.cols, 3, own.rows)] });
  await run(page, "print", "");
  expect((await run(page, "lines")).map((row) => row.search(/[xy]/))).toEqual([29, own.cols - 1]);
  expect(await run(page, "view")).toEqual(own);
});

test("a daemon that names a size but not whose it is leaves the driver answering", async ({ page }) => {
  await open(page);
  const own = await run(page, "view");
  await run(page, "control", false, 60, 10, "t1", 0);
  await run(page, "control", 2, own.cols, own.rows, "t1", 0);
  await run(page, "control", 2, 40, 5, "t1", 0);
  await run(page, "print", QUERY);
  expect(await run(page, "view")).toEqual(own);
  await expect.poll(() => run(page, "grants")).toEqual([["2", ANSWER]]);
});

test("an answer to a repaint the grant has yet to follow goes out under that grant", async ({ page }) => {
  await open(page);
  await run(page, "control", false, 60, 10, "t1", 1);
  await page.evaluate(() => window.terminalInput.announce(80, 10, 2, 1));
  await run(page, "print", QUERY);
  await expect.poll(() => run(page, "grants")).toEqual([["2", ANSWER]]);
});
