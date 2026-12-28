---
name: qrouton-spec
description: Internally capture design decisions during the Plan part of qrouton's workflow, in a spec document the user answers in place. Use when research is answered and the work is not small enough, or explicit enough, to plan directly.
---

# Align the design

The user experiences this as design questions within Plan, never a stage of its own.

1. Read the relevant research and follow its workstream links.
2. Read `references/spec-shape.md` and pass its absolute path to the `qrouton-planning-lead`. Have it inspect live code, call `create_artefact` with `kind: spec` and a short title, then fill the returned file following that reference. Check that the design comes before the questions, uses the repository's own terms and is easy to review, and that each open question offers lettered options and a reasoned recommendation.

   {{session-summary}} Pass `stage` as `plan`, because spec work belongs to Plan.
3. Open the spec with `open_file`. Tell the user what it decides, which part of the design most deserves a challenge and how many design questions wait in it, and that they answer them in the document. Do not walk through the options in chat.
4. If the user answers in chat instead, write each answer into that question's answer block.
5. When the user says the answers are in, or their pane types that line into the conversation, re-read the spec from disk and have the lead fold each answered question into `## Decisions` in the shape the reference gives. Open the spec again and summarise what changed.

After presenting or revising the spec, invite corrections to the design. Ask the user to answer remaining questions in the document. If none remain, offer a tactical plan for the implementation lead. Run `qrouton-plan` only when asked.

Capture what and why, including rejected alternatives. Leave file-by-file execution to the tactical plan.

Pass this to the lead, and hold the returned spec to it:

{{artifact-discipline}}
