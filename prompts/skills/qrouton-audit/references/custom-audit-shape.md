# The shape of an audit with its own sections

Use this for a review that is not about the four tells. The workbench groups
the findings by section, and the user accepts, rejects or defers each one.

`create_artefact` writes the skeleton when you pass it `sections`, and `fields`
if the findings need them. Set `target:` to what was reviewed, and put quotes
round it when it holds a colon. Replace each blockquote with content.

```markdown
---
target: kieranajp/qrouton desktop
sections: [Dashboard, "Settings: general"]
fields: [Expected, Actual]
---

## Summary

Two screens compared with their boards. The dashboard hides the question an
agent asked, so the user cannot answer it from there.

## Dashboard

### F1 — Waiting block leaves out the question

Locations: desktop/src/dashboard.rs:588
Expected: the question the agent asked
Actual: the words "Needs you"
Impact: high

Triage:

## Settings: general

None.
```

## Sections

- Each name in `sections:` is the text of one `##` heading, without its
  Markdown formatting. Letter case does not matter.
- A name cannot be `Summary` and cannot repeat. Put quotes round one that holds
  a colon, a comma or ` #`.
- Put the sections in the order the user should read them. The list follows it.
- A section with no findings says `None.`. If you did not review a section,
  remove both its name and its heading.
- To add or rename a section, change the name and the heading together.

`## Summary` comes first. It names every high-impact finding, because one can
sit in the last section.

## Findings

Only the `### F<n> — <title>` heading and an empty `Triage:` line are needed.
Number findings once across the whole document and never give two the same
number. A number never changes once written, unless two findings share it: then
renumber all but the first. Write one finding per defect, and keep every finding
under a named section.

Add the fields that help the user decide, and leave out the rest:

- `Locations:` as one or more `path:line`, comma-separated;
- `Evidence:` with what shows the problem;
- `Proposed fix:` in a sentence or two;
- `Behaviour risk:` as `safe`, `needs a test first` or `changes behaviour`;
- `Impact:` as `high`, `medium` or `low`. It orders the findings within their
  section. A finding without one comes last;
- `Confidence:` as `high`, `medium` or `low`;
- any name listed in `fields:`, spelled exactly as it is there. A field that is
  not listed is read as part of the field above it. A name cannot hold a colon,
  repeat, or be `Triage`.

Give a finding a `Proposed fix:` or a field that states the target, such as
`Expected:`. Without either, a plan has nothing to aim at.

## Triage

{{triage-line}}
