---
name: qrouton-slides
description: Author a deck-shaped Markdown artifact that qrouton renders as slides. Use when asked to write a presentation, deck, or talk for a qrouton session. Do not use to read or summarise a deck that already exists.
---

# Write a deck

A deck is one Markdown file under `thoughts/`, opened with `open_file` like any other artifact. What
makes it slides is its frontmatter:

```markdown
---
marp: true
---
```

Nothing else selects the pane. A deck keeps whatever artifact kind its path gives it, so a spec can
be deck-shaped and stay a spec.

Slides are separated by `---` alone on a line, with a blank line before it. The pane draws each one
at 16:9, in qrouton's own colours, with its speaker notes as prose beneath.

Start the file with the deck's `#` title, above any comment. The Documents list takes its name from it.

## The vocabulary is closed

You get **four layouts** and **five components**, and standard Markdown. There is nothing else.

| Layout | For | You write |
| --- | --- | --- |
| content | The default: heading and body. | nothing |
| title | Deck or section opener, with an object picked by the deck's title. | `<!-- _class: title -->` |
| statement | One sentence on a slide that is orange all over. The punchline slide. | `<!-- _class: statement -->` |
| alt | Inverted ground, to break rhythm between runs of content. | `<!-- _class: alt -->` |

| Component | For | You write |
| --- | --- | --- |
| cols | Two side-by-side columns. | `<div class="cols">` with two child `<div>`s; add `wide-left` or `wide-right` to unbalance |
| shot | A framed image or video with optional caption. | `<figure class="shot">` holding an `<img>` or `<video>` and an optional `<figcaption>` |
| cards | A row of equal-width cards. | `<div class="cards">` with child `<div>`s; `accent` turns one orange |
| callout | A block whose bottom edge says what kind it is: grey, green or butter. | `<div class="callout note\|good\|warn">` |
| note | A small muted aside, no box. | `<p class="note">` |

Worked examples of every one are in `references/vocabulary.md` beside this file. Read it before
writing a deck that uses anything past a heading and a list.

## Where the line sits

An unrecognised class loses its layout. Its contents appear as plain text, one under the other. So:

- **No new class names.** A shape that recurs across decks earns a name in the theme first, which is
  a change to qrouton, not to your deck.
- **No bespoke layouts, and no per-deck `<style>` block.** The GPUI desktop ignores the block.
- **No inline `style` attribute.** Marp's HTML allowlist strips it; `cols wide-left` is what replaces
  the one legitimate use.
- **No `theme:` or `paginate:`.** Wails obeys them and the GPUI desktop ignores them, so the deck would
  look different in each.
- **One orange thing on a slide:** a card, a diagram box, or the whole of a statement slide.
- **No background-image directives**, and no colour, font or size of your own. Every value in the
  theme is a token the app serves, which is why a deck matches the workbench it opens in.

"Can I have a custom layout for this one slide" is a documented no.

## Notes and media

A plain HTML comment is a speaker note, rendered under its card:

```markdown
<!-- Why this slide is here, in a sentence or two. -->
```

Present the deck from the pane's Present control and those notes open in a window of their own,
which the presenter drags to a second display to keep them off a screen share. That works in both desktops.
A note can hold paragraphs, lists, bold text and emoji. Pictures and diagrams don't show there.

An underscore-prefixed comment is a directive to Marp and is not shown: `<!-- _class: title -->`,
`<!-- _paginate: false -->`.

Images and video are relative to the deck: `<img src="./shot.png">`, `<video src="./clip.mp4">`,
`![alt](./shot.png)`. Keep them beside the deck and inside the session. Pictures from the web don't load.
Write alt text, which stands in for a picture that is missing.

A chart is a PNG or SVG file beside the deck. Never write inline `<svg>`, which only a browser can draw.

Video plays in Wails only. The GPUI desktop offers to open it in the reader's own player, so use a still
picture when the slide needs one.

A top-level ```d2 fence is drawn as a diagram on the slide, fitted to the room the slide has left.
Draw a shape when the shape is the argument — a call sequence, a boundary, a state machine — and
keep it to three or four boxes across. More than that shrinks until nothing on it can be read. Mark the
one important box with `class: accent`, put a second line in a label with `\n`, and leave colours out.

## Before you hand it over

- One idea per slide: a heading and about six short lines. Past that the type shrinks, and past nine or
  so the end is cut off. That is two slides.
- Write the note. In a reading pane there is no second screen, so the note is the argument the slide
  is too short to carry.
- Open it with `open_file` and look at it. Contents stacked as plain text mean
  you invented a class name.
