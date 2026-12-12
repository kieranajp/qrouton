# The shape of a spec document

Help the user spot a wrong turn while the design is cheap to change. Keep the
proposal short enough to review in one pass. Consider each area that changes.

- **Domain model** — show how entities relate, who owns their state and which invariants matter.
- **Service methods** — show new or changed signatures. Prefer deep modules with small
  interfaces and explain what complexity they hide from callers.
- **Public APIs** — show each new or changed signature as a caller would use it.
  Flag departures from local conventions and any compatibility cost.

Show only what matters, once, wherever it helps the reader. Include other design
choices worth challenging, even settled ones. Use a worked example or small
diagram when it makes the behaviour clearer.

Keep the headings from `spec-template.md` exactly. The workbench gives each
second-level heading one screen. Add sections as needed. Set `research:` to
the research document's relative path.

An open question replaces the `None.` and looks like this:

```markdown
### Q1 — <the question>

<the context the user needs to answer it: what depends on it, what the evidence says; a small d2 diagram if the options differ in shape>

- A. <option>
- B. <option> **(recommended: <why this one>)**
- C. <option>

Answer:
```

## Questions

A question goes in only when a wrong guess means rework. Routine
implementation detail, anything the research already settles, and anything
cheap to change later are decisions you make and record under `## Decisions`.
Most specs carry few questions. Many carry none.

Keep `## Open questions` even when nothing is open, with `None.` under it. The
workbench uses the heading to show the spec as answerable.

Each open question has:

- a `### Q<n> — <question>` heading. The id never changes once written;
- a context paragraph;
- lettered options as list items, `- A. <text>`;
- exactly one option marked `**(recommended: <reason>)**` at its end;
- an empty `Answer:` line, last in the block.

An option letter counts as picked only when the `Answer:` line holds that one
letter and nothing else. Never infer a letter from prose.

```markdown
Answer: B
but only if the deadline is per caller
```

That is a pick of B with a note, which runs on the following lines up to the
next heading. Anything else on the `Answer:` line is free text with no letter:
`Answer: B, but only if X`, `Answer: B (I think so)`, `Answer: yes`. Free text
may continue onto later lines, and it counts as answered with no option
selected. A note with no letter goes on the `Answer:` line itself, or, when its
first line is a single letter, on the lines after an empty `Answer:`.

When the user answers in chat, write their answer into that question's
`Answer:` block in these forms: the letter alone on the line with any note
beneath it, or their words as given with no letter. If they say "B, but only if
X", record `Answer: B, but only if X`, not `Answer: B`.

## Diagrams

For diagrams, use a top-level d2 fence with real names from the code. A question's context
can include a small diagram per option when their structures differ.

````markdown
```d2
direction: right
caller -> Retry: attempts
Retry -> client.Do: one try each
```
````

## Folding answers

When the user says the answers are in, re-read the spec from disk first. The
user's pane writes answers into the file, so any copy you hold is stale. Then
move each answered question into `## Decisions`:

```markdown
### Q1 — <the question, unchanged>

<the note or free-text answer, if any>

Chosen: <the option taken, and why. Carry the note or free text verbatim>
Rejected: A. <option>: <why it lost>
Rejected: C. <option>: <why it lost>
```

Never reduce a free-text answer to a letter: "B, but only if X" is decided as
that, caveat included. Keep the id and the heading text. Remove the options and
the `Answer:` line, and leave unanswered questions where they are. When the
last one moves, put `None.` under `## Open questions`.

Answering questions does not start Plan. The user still asks for it.
