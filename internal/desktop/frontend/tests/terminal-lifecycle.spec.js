import { expect, test } from "@playwright/test";

const lines = (page) => page.evaluate(() => window.terminalLifecycle.lines());
const starts = (page) => page.evaluate(() => window.terminalLifecycle.starts());

test("completed replays during Start and start errors render cleanly", async ({ page }) => {
  for (const code of [0, 3]) {
    await page.goto(`/tests/terminal-lifecycle.html?completed=${code}`);
    await expect.poll(() => lines(page)).toEqual(["final marker", `[exited with status ${code}]`]);
    expect(await starts(page)).toHaveLength(1);
    await page.evaluate(async () => { window.terminalLifecycle.repeatExit(); await window.terminalLifecycle.flush(); });
    await expect.poll(() => lines(page)).toEqual(["final marker", `[exited with status ${code}]`]);
  }

  await page.goto("/tests/terminal-lifecycle.html?start-error");
  await expect.poll(() => lines(page)).toEqual(["[could not start: fixture start failed]"]);
  expect(await starts(page)).toHaveLength(1);
});

test("the terminal component keeps one live completion through replay and remount attachment", async ({ page }) => {
  await page.goto("/tests/terminal-lifecycle.html");
  await expect.poll(() => starts(page)).toHaveLength(1);
  await page.evaluate(() => window.terminalLifecycle.finish(3));
  await expect.poll(() => lines(page)).toEqual(["final marker", "[exited with status 3]"]);

  for (let i = 0; i < 2; i++) {
    await page.evaluate(async () => { window.terminalLifecycle.replay(); await window.terminalLifecycle.flush(); });
    await expect.poll(() => lines(page)).toEqual(["final marker", "[exited with status 3]"]);
  }
  expect(await starts(page)).toHaveLength(1);

  await page.evaluate(() => window.terminalLifecycle.remount());
  await expect.poll(() => starts(page)).toHaveLength(2);
  await expect.poll(() => lines(page)).toEqual(["final marker", "[exited with status 3]"]);
  expect((await starts(page)).map(([, id]) => id)).toEqual(["t1", "t1"]);
});
