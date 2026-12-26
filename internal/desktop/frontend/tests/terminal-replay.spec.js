import { expect, test } from "@playwright/test";

const queries = "\x1b[c\x1b[0c\x1b[>c\x1b[>0c\x1b[5n\x1b[6n\x1b[?6n\x1b]11;?\x07\x1b]11;?\x1b\\";
const setup = async (page) => {
  await page.goto("/tests/terminal-rendering.html");
  await page.waitForFunction(() => window.fixture);
  await page.evaluate(() => fixture.create());
};
const completed = (page, count = 1) => expect.poll(() => page.evaluate(() => fixture.terminals[0].completed)).toBe(count);

test("queries reply live, stay silent on replay, preserve background assignments, and exit footers stay deduplicated", async ({ page }) => {
  await setup(page);
  await page.evaluate((queries) => {
    fixture.send(0, "before" + queries);
    fixture.send(0, queries, true);
    fixture.send(0, "", true);
    fixture.send(0, "old", true);
    fixture.send(0, "\x1b[31mhistory" + queries, true);
    fixture.send(0, " live" + queries);
    fixture.done(0);
  }, queries);
  await completed(page);
  const result = await page.evaluate(() => ({
    replies: fixture.terminals[0].replies,
    lines: fixture.lines(0),
    color: fixture.terminals[0].term.buffer.active.getLine(0).getCell(0).getFgColor(),
  }));
  expect(result.replies).toHaveLength(18);
  expect(result.replies.filter((s) => s.endsWith("R"))).toEqual(["\x1b[1;7R", "\x1b[?1;7R", "\x1b[1;13R", "\x1b[?1;13R"]);
  expect(result.lines[0]).toBe("history live");
  expect(result.color).toBe(1);

  await page.evaluate(() => {
    fixture.create();
    fixture.send(1, "\x1b]11;#123456\x07\x1b]11;?\x07", true);
    fixture.send(1, "\x1b]11;?\x07");
    fixture.done(1);
  });
  await expect.poll(() => page.evaluate(() => fixture.terminals[1].completed)).toBe(1);
  expect(await page.evaluate(() => fixture.terminals[1].replies)).toEqual(["\x1b]11;rgb:1212/3434/5656\x1b\\"]);
  await page.evaluate(() => { fixture.send(1, "\x1b]11;?;?\x07", true); fixture.done(1); });
  await expect.poll(() => page.evaluate(() => fixture.terminals[1].completed)).toBe(2);
  expect(await page.evaluate(() => fixture.terminals[1].replies)).toHaveLength(3);

  for (const [id, code] of [[2, 0], [3, 3]]) {
    await page.evaluate(({ id, code }) => {
      fixture.create();
      fixture.send(id, "final marker", true, code);
      fixture.done(id);
    }, { id, code });
    await expect.poll(() => page.evaluate((i) => fixture.terminals[i].completed, id)).toBe(1);
    const lines = await page.evaluate((i) => fixture.lines(i).filter(Boolean), id);
    expect(lines).toEqual(["final marker", `[exited with status ${code}]`]);
    await page.evaluate(({ id, code }) => { fixture.complete(id, code); fixture.done(id); }, { id, code });
    await expect.poll(() => page.evaluate((i) => fixture.terminals[i].completed, id)).toBe(2);
    expect(await page.evaluate((i) => fixture.lines(i).filter(Boolean), id)).toEqual(lines);
  }

  await page.evaluate(() => { fixture.create(); fixture.send(4, "final marker"); fixture.complete(4, 3); fixture.done(4); });
  await expect.poll(() => page.evaluate(() => fixture.terminals[4].completed)).toBe(1);
  for (const count of [2, 3]) {
    await page.evaluate(() => { fixture.send(4, "final marker", true, 3); fixture.done(4); });
    await expect.poll(() => page.evaluate(() => fixture.terminals[4].completed)).toBe(count);
    expect(await page.evaluate(() => fixture.lines(4).filter(Boolean))).toEqual(["final marker", "[exited with status 3]"]);
  }
});

test("held replay keeps typing and other terminals working, and disposal abandons queued output", async ({ page }) => {
  await setup(page);
  await page.evaluate((queries) => {
    fixture.create();
    fixture.hold(0);
    fixture.send(0, "\x1b]778;hold\x07" + queries, true);
    fixture.send(1, queries);
    fixture.done(1);
  }, queries);
  await page.waitForFunction(() => fixture.terminals[0].held && fixture.terminals[1].completed === 1);
  await page.evaluate(() => fixture.terminals[0].term.focus());
  await page.keyboard.type("hello");
  await page.evaluate(() => fixture.terminals[0].term.paste("pasted"));
  expect(await page.evaluate(() => fixture.terminals[0].replies.join(""))).toBe("hellopasted");
  expect(await page.evaluate(() => fixture.terminals[1].replies.length)).toBe(9);
  await page.evaluate(() => { fixture.terminals[0].release(); fixture.done(0); });
  await completed(page);
  expect(await page.evaluate(() => fixture.terminals[0].replies.join(""))).toBe("hellopasted");

  await page.evaluate(() => {
    fixture.create();
    fixture.hold(2);
    fixture.send(2, "\x1b]778;hold\x07", true);
    fixture.send(2, "queued");
    fixture.complete(2, 0);
  });
  await page.waitForFunction(() => fixture.terminals[2].held);
  await page.evaluate(() => {
    const entry = fixture.terminals[2];
    entry.dispose();
    entry.lateWrites = 0;
    entry.term.write = () => { entry.lateWrites++; };
    entry.release();
    fixture.send(2, "late");
    fixture.complete(2, 0);
    fixture.create();
    fixture.send(3, "fresh\x1b[c");
    fixture.done(3);
  });
  await page.waitForFunction(() => fixture.terminals[3].completed === 1);
  expect(await page.evaluate(() => fixture.terminals[2].lateWrites)).toBe(0);
  expect(await page.evaluate(() => fixture.lines(3)[0])).toBe("fresh");
  expect(await page.evaluate(() => fixture.terminals[3].replies)).toEqual(["\x1b[?1;2c"]);
});

// Catches a paste sent line by line after a replay whose output no longer holds the mode.
test("a replay restores the modes its output no longer sets", async ({ page }) => {
  await setup(page);
  await page.evaluate(() => {
    fixture.output(0, "\x1b[?2004h", 0);
    fixture.output(0, "x".repeat(200), 400000, { replay: true, modes: "\x1b[?2004h" });
    fixture.done(0);
  });
  await completed(page);
  await page.evaluate(() => fixture.terminals[0].term.paste("one\ntwo"));
  expect(await page.evaluate(() => fixture.terminals[0].replies)).toEqual(["\x1b[200~one\rtwo\x1b[201~"]);

  await page.evaluate(() => {
    fixture.output(0, "\x1b[?2004l", 0, { replay: true, modes: "\x1b[?2004h" });
    fixture.done(0);
  });
  await completed(page, 2);
  expect(await page.evaluate(() => fixture.terminals[0].term.modes.bracketedPasteMode)).toBe(false);
});
