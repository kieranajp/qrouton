import { expect, test } from "@playwright/test";

const setup = async (page, count = 1) => {
  await page.goto("/tests/terminal-rendering.html");
  await page.waitForFunction(() => window.fixture);
  await page.evaluate((count) => { for (let i = 0; i < count; i++) fixture.create(); }, count);
};

// Catches a hidden tab that stops drawing, which would hold its output back for good.
test("a hidden terminal draws and acknowledges", async ({ page }) => {
  await setup(page);
  await page.evaluate(() => {
    fixture.hide(0);
    fixture.output(0, "line\r\n".repeat(30000), 0);
  });
  await expect.poll(() => page.evaluate(() => fixture.terminals[0].acks.at(-1) ?? 0)).toBeGreaterThan(180000 - 65536);
});

// Catches a jump that resets a busy TUI's modes or prints a sequence cut in half.
test("a jump keeps bracketed paste and the alternate screen", async ({ page }) => {
  await setup(page);
  await page.evaluate(() => {
    fixture.output(0, "\x1b[?2004h\x1b[?1049h\x1b[31mred\x1b[", 0);
    fixture.output(0, "31mplain", 5000, { reset: true });
    fixture.done(0);
  });
  await expect.poll(() => page.evaluate(() => fixture.terminals[0].completed)).toBe(1);
  const state = await page.evaluate(() => {
    const { term } = fixture.terminals[0];
    return { screen: term.buffer.active.type, paste: term.modes.bracketedPasteMode, line: fixture.lines(0)[0],
      colour: term.buffer.active.getLine(0).getCell(4).isFgDefault() };
  });
  expect(state).toEqual({ screen: "alternate", paste: true, line: "red31mplain", colour: true });
});

// Catches a page that buries one terminal behind another's flood: the paced flood
// keeps a window in flight throughout, while the other answers a query each 50 ms.
test("a terminal answers promptly while another draws a paced flood", async ({ page }) => {
  await setup(page, 2);
  const seen = await page.evaluate(async () => {
    const WINDOW = 131072;
    const flood = fixture.terminals[0];
    const block = "y".repeat(78) + "\r\n";
    let sent = 0;
    let acked = 0;
    let most = 0;
    let flooding = true;
    const send = () => {
      while (flooding && sent - acked < WINDOW) {
        fixture.output(0, block.repeat(400), sent);
        sent += block.length * 400;
        most = Math.max(most, sent - acked);
      }
    };
    flood.acked = (offset) => { acked = offset; if (sent - acked <= WINDOW / 2) send(); };
    send();
    const waits = [];
    const quiet = fixture.terminals[1];
    for (const end = performance.now() + 3000; performance.now() < end && (sent <= (1 << 20) || waits.length < 12);) {
      const began = performance.now();
      const answers = quiet.replies.length;
      fixture.send(1, "\x1b[6n");
      while (quiet.replies.length === answers) await new Promise((resolve) => setTimeout(resolve));
      waits.push(performance.now() - began);
      await new Promise((resolve) => setTimeout(resolve, 25));
    }
    flooding = false;
    fixture.output(0, "last line", sent);
    fixture.done(0);
    while (flood.completed === 0) await new Promise((resolve) => setTimeout(resolve));
    waits.sort((a, b) => a - b);
    return { slowest: waits.at(-1), middle: waits[waits.length >> 1], count: waits.length, sent, most, last: fixture.lines(0).filter(Boolean).at(-1) };
  });
  expect(seen.sent).toBeGreaterThan(1 << 20);
  expect(seen.slowest).toBeLessThan(1000);
  expect(seen.last).toBe("last line");
});
