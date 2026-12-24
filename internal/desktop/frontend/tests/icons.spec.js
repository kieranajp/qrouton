import { expect, test } from "@playwright/test";

const SECONDARY = "rgb(165, 173, 203)";

test("icons draw as hidden 16px SVGs with expected geometry and colour rules", async ({ page }) => {
  await page.goto("/tests/icons.html");
  await page.waitForSelector("svg[data-icon]");

  const all = await page.locator("svg[data-icon]").evaluateAll((svgs) =>
    svgs.map((svg) => {
      const box = svg.getBoundingClientRect();
      return {
        name: svg.dataset.icon,
        hidden: svg.getAttribute("aria-hidden"),
        viewBox: svg.getAttribute("viewBox"),
        width: box.width,
        height: box.height,
        color: getComputedStyle(svg).color,
      };
    }),
  );
  expect(all).toHaveLength(39);
  for (const svg of all) {
    expect(svg.hidden, svg.name).toBe("true");
    expect(svg.viewBox, svg.name).toBe("0 0 16 16");
    expect(svg.width, svg.name).toBe(16);
    expect(svg.height, svg.name).toBe(16);
  }

  const byName = Object.fromEntries(all.map((svg) => [svg.name, svg.color]));
  expect(byName.new).toBe("rgb(238, 212, 159)");
  expect(byName.agent).toBe("rgb(138, 173, 244)");
  expect(byName.shell).toBe("rgb(138, 173, 244)");
  expect(byName.pending).toBe("rgb(110, 115, 141)");
  expect(byName.excluded).toBe("rgb(128, 135, 162)");
  expect(byName.document).toBe(SECONDARY);
  expect(byName.command).toBe(SECONDARY);
  expect(byName.tree).toBe(SECONDARY);

  const icon = (name) => page.locator(`svg[data-icon="${name}"]`);
  const closePath = icon("close").locator("path");
  await expect(closePath).toHaveAttribute("fill", "none");
  await expect(closePath).toHaveAttribute("stroke", "currentColor");
  await expect(closePath).toHaveAttribute("stroke-width", "1.5");
  await expect(closePath).toHaveAttribute("stroke-linecap", "square");
  await expect(closePath).toHaveAttribute("stroke-linejoin", "miter");

  const refPaths = icon("reference").locator("path");
  await expect(refPaths).toHaveCount(2);
  await expect(refPaths.nth(0)).toHaveAttribute("stroke", "currentColor");
  await expect(refPaths.nth(1)).toHaveAttribute("fill", "currentColor");

  const treePaths = icon("tree").locator("path");
  await expect(treePaths.nth(0)).toHaveAttribute("stroke", "currentColor");
  await expect(treePaths.nth(1)).toHaveAttribute("fill", "var(--ctp-teal)");
  expect(await treePaths.nth(1).evaluate((path) => getComputedStyle(path).fill)).toBe("rgb(139, 213, 202)");
});
