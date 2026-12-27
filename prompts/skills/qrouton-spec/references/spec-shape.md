# The shape of a spec document

Help the user spot a wrong turn while the design is cheap to change. Keep the
proposal short enough to review in one pass.

## The design

Show the design before the questions. Answer these five, and give each answer
that changes its own `##` section between `## Scope` and `## Open questions`:

1. **What exists, how does it relate, and who owns its state?** Draw it. Say in
   one line each what a new or changed thing means and which rules always hold.
2. **What can callers ask it to do?** Show signatures before and after. Prefer
   few, deep operations named in the domain's language. Say what each hides from
   its callers, and which existing operation it could replace or join.
3. **What do outsiders depend on?** Show each new or changed part as they would
   use it, beside its closest existing sibling. Flag duplication, departures
   from the local pattern and any compatibility cost.
4. **What crosses a boundary?** Draw it. For each crossing, say whether the
   sender waits, who owns the contract and what happens when it fails. When
   several services or repositories change, put this section first and give the
   order they can ship in.
5. **What is hard to undo once shipped?** Say what is lost if it is wrong and
   how the change avoids that.

Title each section in the repository's own terms. The same five questions look
different from one repository to the next:

| | Backend service | Mobile app | Terraform |
| --- | --- | --- | --- |
| 1 | entities | domain models, screen state, what is cached | resources, and the state file that owns each |
| 2 | service methods | view model actions, repository methods | module inputs |
| 3 | public API | deep links, shared component props | module outputs, DNS names, IAM roles |
| 4 | calls and events | backend calls, offline sync, push | network paths, IAM trust, cross-stack references |
| 5 | data migrations | stored formats old versions still read | renames and moves that destroy a resource |

These are examples, not headings to copy. Merge two answers when one section
tells both better. Name the questions whose answer does not change together, in
the `**Unchanged:**` line under `## Scope`, so the user can challenge it.

Check the language before you finish. Walk one real scenario through the design
using only the names in it. A step that needs another word means the design is
missing something. Use the term the code already uses, and flag a concept that
goes by two names.

Include other design choices worth challenging, even settled ones.

## Headings

Keep the headings from `spec-template.md` exactly. The workbench gives each
second-level heading one screen, in document order. Set `research:` to the
research document's relative path.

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

A name or an owner the evidence leaves in doubt is a question, not routine
detail, when other parts of the design build on it.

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

Draw what exists and what crosses a boundary whenever either changes. Leave
signatures as code. Use `shape: class` for things with fields and
`shape: sequence_diagram` for messages between parts. Mark new and changed parts
in their labels, because a coloured class is hard to read. Quote any label that
holds braces, such as `"POST /orders/{id}/cancel"`, or the diagram fails.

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
