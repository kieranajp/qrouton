import { expect, test } from "@playwright/test";

const deck = `---
marp: true
theme: no-such-theme
---

<!-- _class: title -->

# Opening

<!-- the note under the opening -->

---

## Second

<video src="./demo.mp4"></video>
<img src="./shot.png">

![](./shot.png)

---

## Third
`;

const diagramDeck = `---
marp: true
---

## First

\`\`\`d2
a -> b
\`\`\`

---

## Second

\`\`\`go
x := 1
\`\`\`
`;

test("marp slide contract: sections, directives, scoped theme, media, d2 spans, and allowlist", async ({ page }) => {
  await page.goto("/tests/slide-contract.html");
  const render = (markdown) => page.evaluate((source) => window.deck(source), markdown);

  const rendered = await render(deck);
  expect(rendered.children.map((child) => child.tag)).toEqual(["section", "section", "section"]);
  expect(rendered.html).not.toContain("<svg");
  expect(rendered.html).not.toContain("foreignObject");
  expect(rendered.children[0].classes).toContain("title");
  expect(rendered.comments).toEqual([["the note under the opening"], [], []]);
  expect(rendered.css).not.toContain(":root");
  expect(rendered.css).toContain("div.marpit > :where(section)");
  expect(rendered.css).toContain("var(--surface-app)");
  expect(rendered.media).toEqual([
    { tag: "video", src: "./demo.mp4" },
    { tag: "img", src: "./shot.png" },
    { tag: "img", src: "./shot.png" },
  ]);

  const diagrams = await render(diagramDeck);
  expect(diagrams.fences).toEqual([
    { language: "language-d2", line: "7", lineEnd: "9", source: "a -> b\n" },
    { language: "language-go", line: null, lineEnd: null, source: "x := 1\n" },
  ]);

  const escaped = await render('```d2\nx: "<script>boom()</script>"\n```\n');
  expect(escaped.html).not.toContain("<script>");
  expect(escaped.fences[0].source).toContain("<script>boom()</script>");

  const sanitized = await render(`<div class="cols" style="flex: 2" onclick="boom()">x</div>\n`);
  expect(sanitized.html).toContain('<div class="cols">');
  expect(sanitized.html).not.toContain("onclick");
  expect(sanitized.html).not.toContain("flex: 2");
});
