import { expect, test } from "@playwright/test";

// Checks task wrapping alignment and cloned borders across line-broken inline code.
test("wrapped tasks align with their first line and inline code keeps cloned borders", async ({ page }) => {
  await page.goto("/tests/markdown.html");
  const layout = await page.evaluate(() => window.taskLayout());

  expect(layout.display).toBe("block");
  expect(layout.task).toBeLessThanOrEqual(layout.paragraph + layout.line);
  expect(layout.lines).toBeGreaterThan(1);
  expect(Math.abs(layout.lastStart - layout.firstStart)).toBeLessThan(1);
  expect(layout.codeBreak).toBe("clone");
});
