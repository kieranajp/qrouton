import { expect, test } from "@playwright/test";

const NEXT = {
  index: 3,
  total: 7,
  title: "Fourth",
  html: '<ul><li>One point</li><li>Another, with <a href="https://example.com/deck">a link</a></li></ul>',
};

const open = async (page, query = "") => {
  await page.goto(`/tests/notes.html${query}`);
  await page.locator(".notes").waitFor();
};

test("an event wins over a late presenter snapshot", async ({ page }) => {
  await open(page, "?pending=1");
  await page.waitForFunction(() => Boolean(window.answerNote));
  await page.evaluate((note) => {
    window.pushNote(note);
    window.answerNote({ index: 0, total: 7, title: "Stale snapshot", html: "" });
  }, NEXT);
  await expect(page.locator(".title")).toHaveText("Fourth");
});

test("failed or blank presenter snapshots stay empty until a step arrives", async ({ page }) => {
  await open(page, "?blank=1");
  expect(await page.evaluate(() => window.shown())).toMatchObject({ counter: "", title: "", body: "" });

  await open(page, "?fail=1");
  await expect(page.locator(".title")).toHaveText("");
  await page.evaluate((note) => window.pushNote(note), NEXT);
  await expect(page.locator(".title")).toHaveText("Fourth");
});

test("notes open on held slide, render steps as markup, clear on note-free slides, and keep drag band", async ({ page }) => {
  await open(page);
  await expect(page.locator(".title")).toHaveText("Third");
  const initial = await page.evaluate(() => window.shown());
  expect(initial.counter).toBe("3 / 7");
  expect(initial.body).toContain("The note the workbench was holding.");

  const band = await page.evaluate(() => {
    const style = getComputedStyle(document.querySelector(".band"));
    return {
      drag: style.getPropertyValue("--wails-draggable").trim(),
      padding: Number.parseFloat(style.paddingLeft),
    };
  });
  expect(band.drag).toBe("drag");
  expect(band.padding).toBeGreaterThan(0);

  await page.evaluate((note) => window.pushNote(note), NEXT);
  await expect(page.locator(".title")).toHaveText("Fourth");
  const stepped = await page.evaluate(() => window.shown());
  expect(stepped.counter).toBe("4 / 7");
  expect(stepped.lists).toBe(2);
  expect(stepped.links).toEqual(["https://example.com/deck"]);
  expect(stepped.body).not.toContain("The note the workbench was holding.");

  await page.evaluate(() => window.pushNote({ index: 4, total: 7, title: "Fifth", html: "" }));
  await expect(page.locator(".title")).toHaveText("Fifth");
  expect(await page.evaluate(() => window.shown())).toMatchObject({ counter: "5 / 7", body: "" });
});
