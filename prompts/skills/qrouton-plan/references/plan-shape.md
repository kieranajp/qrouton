# The shape of a plan document

Identify the workstream and link the binding research, spec or audit. Open
with what changes from today's behaviour and how. Record agreed constraints
and exclusions, including decisions made in chat. Flag unresolved choices in
`## Blockers` before handing affected work to implementation.

Keep the sections in `plan-template.md`. Each `##` heading gets one screen.
Use `###` for subsections. The reader builds the phase list from
`## Phase 1 — <name>` headings, so omit a separate list.

Set `audit:` to the audit's relative path when the plan comes from one, and
leave it empty otherwise.

## A plan from an audit

Plan only the accepted findings. A finding is accepted only when its
`Triage:` line holds `accept` and nothing else; `accept, but later` is a
note, not a choice. Group the accepted findings into phases by area. Leave
every `changes behaviour` finding out of the fix phases, and list those in
the plan for the user to decide. A finding whose fix needs a design choice
goes under `## Blockers`.

An audit can name its own fields in `fields:`. Read them as part of the
finding. When there is no `Proposed fix:`, `Expected:` is the target. A finding
with no fix and no clear target goes under `## Blockers`. A missing
`Behaviour risk:` does not hold a finding back; only a stated
`changes behaviour` does. Each phase names the findings it covers by ID.

Every fix phase verifies with a typecheck, the tests and a production build.
A phase that deletes code also passes the dead-code check in its production
mode.

Each fix phase reports its net lines, shipped code and tests apart. The
implementation lead fills them in after the phase verifies.

## Fixing duplicates and adding tests

{{fix-discipline}}

## Where a phase ends

A phase ends where the user must act, such as relabelling data, signing off or
checking on a device, or at a clean code boundary someone could ship. Work one
implementation lead would do in one go stays one phase, however many files it
touches. Operational chores, such as moving files, promotion steps and cleanup,
go in the closing checklist, not in a phase of their own. The closing checklist
holds only chores an agent can verify. Human-only rollout steps, such as merging,
applying infrastructure or checking production, go in the session's
todo document instead. When a phase ends on an action only the user can take
outside the conversation, the planning lead returns it under `For you` as a todo
item. A sign-off stays in the conversation.

To add work mid-flight, insert a suffixed phase such as `Phase 5b`. Never
renumber existing phases.

## Writing a phase

Write for someone resuming mid-plan. Name the outcome of this vertical slice,
any prerequisites and what must keep working. Where order matters across
repositories, explain how the intermediate state stays compatible.

Use a table with one row per file. Identify the repository and path, name
the symbol or pattern to follow where useful, and describe the resulting
behaviour. Reserve prose for non-obvious ordering and failure modes.

Under `### Verify`, give unchecked task items with runnable commands and
their working directories. Choose the smallest check that would catch a
regression in the phase's outcome. Name the case and expected result when
the command alone leaves them unclear. Save the full suite for the final
phase unless the repository or audit requires it sooner.

Only `### Verify` checkboxes count towards progress. Put manual observations
under `### See` with the action and what the user should observe.
