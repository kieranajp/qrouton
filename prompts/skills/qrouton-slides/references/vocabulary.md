# The nine names, worked

One example per layout and per component. Everything here renders; anything not here does not.

## The file

```markdown
---
marp: true
---

# The deck's title

<!-- _class: title -->

## The line under it

<!-- The opener. A note is a plain HTML comment and renders beneath the card. -->

---

## The first real slide

Body copy.
```

`marp: true` is the whole of the frontmatter a deck needs. Leave out `theme:`, `size:` and `paginate:`.
Wails obeys them, and the GPUI desktop ignores them.

Put the title first. The Documents list names the deck after it, and calls the deck Untitled if a comment
comes before it.

A slide break is `---` alone on a line with a blank line above it. Inside a fenced code block it is
just text, and directly under a line of prose it is a Markdown heading underline, not a break.

## Layouts

A layout is chosen with an underscore-prefixed comment, which applies to its own slide only.

### content

The default. Write nothing.

```markdown
## What changed

- The runner now resumes its own conversation
- `--resume` is no longer passed by the launcher

A closing sentence.
```

Headings, lists, tables, blockquotes, links, `code` spans and fenced code blocks all render. A table
is the right shape for a paired list; there is no component for one.

### title

```markdown
# Seven weeks, 377 commits

<!-- _class: title -->

## What came out of it
```

A large title on the left with a quiet line under it. On the right is an object picked by the deck's
title. Use it for the deck's opener and for section breaks inside a long deck.

### statement

```markdown
<!-- _class: statement -->

# Oops.

Seven weeks. 377 commits. 54,000 lines.
```

One sentence in dark type on a slide that is orange all over. The paragraph under it is optional. If
you find yourself writing three of these in a row, they are content slides.

### alt

```markdown
<!-- _class: alt -->

## Last time, briefly

- The recap nobody needs but everybody wants
```

An inverted ground and nothing else. Its job is rhythm: one after a run of four or five content
slides, not every other slide.

## Components

Components compose inside any layout.

### cols

```markdown
<div class="cols wide-left"><div>

The argument, which needs the room.

</div><div>

The aside, which does not.

</div></div>
```

Exactly two children. `cols` alone splits them evenly; `wide-left` and `wide-right` give the named
side roughly twice the width. Leave a blank line inside each `<div>` so Markdown inside it is still
parsed as Markdown.

### shot

```markdown
<figure class="shot">
  <img src="./claude-design.png">
  <figcaption>The picker, mid-assembly</figcaption>
</figure>
```

Video is the same shape:

```markdown
<figure class="shot">
  <video src="./iter-tui.mp4" autoplay loop muted playsinline></video>
</figure>
```

Video plays in Wails only. The GPUI desktop opens it in the reader's own player.

The path is relative to the deck. The caption is optional and quiet. A chart is the same shape, from a PNG
or SVG file.

### cards

```markdown
<div class="cards">
<div>Research</div>
<div class="accent">Plan</div>
<div>Implement</div>
</div>
```

A row of equal-width cards. `accent` turns exactly one orange — if two are important, none are. An `<h3>`
in a card sets its name in the heading face, with the text below it.

### callout

```markdown
<div class="callout note">The neutral aside.</div>

<div class="callout good">The thing that survived.</div>

<div class="callout warn">The thing to watch.</div>
```

Each is a block that stands on a coloured edge: grey for `note`, green for `good` and butter for `warn`.
A bare `<div class="callout">` is grey too.

### note

```markdown
<p class="note">Verdict at the time: very cool, and not for us.</p>
```

A small muted aside with no box. Use it for the line that qualifies a slide without belonging in its
body.

## Diagrams

A top-level d2 fence draws on the slide:

````markdown
## How a window opens

```d2
direction: right
agent: "Agent\nasks for a window"
workbench: Workbench {class: accent}
agent -> workbench: opens
workbench -> pane: draws
```
````

Boxes, lines and text already match the deck, so leave colours and sizes alone.

- `class: accent` turns one box orange. Define nothing. Mark the box the slide is about, once per slide.
- `\n` in a quoted label starts a smaller second line under the name: `"Queue\nwaits its turn"`. Write a dollar
  sign there as `\$`.
- Three or four boxes across is the most a slide reads well at. More than that shrinks the text, so split the
  diagram or run it down the slide.

The source shows on the slide until the drawing lands, and the reason shows there if it fails. The
diagram is fitted, so it never pans or zooms the way one in a reading pane does, and a diagram too
tall for the slide shrinks until it fits rather than spilling over the edge. `|md|` blocks, remote
images and scripts are stripped.

## Things that will not work

| You write | What happens |
| --- | --- |
| `<div class="ledger">` | Its contents as plain text, one under the other |
| `style="flex: 1.9"` | Ignored; use `cols wide-left` |
| `<style>` in the deck | Changes Wails and nothing in the GPUI desktop |
| `theme: something` | The same |
| `<svg>` in the deck | A box that says it can't be shown |
| `<img src="https://…">` | A box with the reason; keep media beside the deck |
| `aria-label` on anything | Dropped by the allowlist |
