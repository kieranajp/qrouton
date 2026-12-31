---
name: qrouton-implement
description: Execute the Implement part of qrouton's workflow through a delegated implementation lead that owns plan execution, specialist workers, verification, and progress artifacts. Use when an approved plan is ready to build, or the user explicitly consents to implementing a bounded concrete request without a tactical plan.
---

# Delegate implementation

Require an explicit implementation request or unambiguous acceptance of a specific offer. A plan, unchecked items, prior stage completion or praise accompanying feedback grants no authority. Reuse authorization already given in this conversation, including on resume.

An ordinary request covers the first incomplete phase, including focused fixes and reverification. Completing the whole plan requires a request for all phases or equivalent wording. Without a tactical plan, strongly recommend one and get explicit consent to proceed without it. A generic implementation request is insufficient. With consent, complete the bounded request as one task.

Spawn one `qrouton-implementation-lead` when available, otherwise a capable general implementation agent.

{{session-summary}} Pass `stage` as `implement`.

Give the lead:

- the approved plan path, or a bounded concrete request with the user’s explicit consent to proceed without a tactical plan;
- whether the user authorized the first incomplete phase or the whole plan;
- `editing` and `reference` repository roles;
- user decisions not already captured in the artifact;
- the requirement to update durable progress and return a compact result.

Have the lead resume from durable progress, coordinate writers, verify each authorized increment, commit verified changes and record results. Review comes once, at the end of the plan or bounded task. Return material conflicts with binding decisions to the user. When authorized for one phase only, the lead stops there. The orchestrator presents its outcome and waits for explicit authorization before starting another.

Require this of the lead's return:

{{return-contract}}

- what happened: the completed phases and the outcome of each;
- where the work lives: the changed repositories and files, and the plan path with its updated status;
- how you checked it: the verification commands and their results;
- what stays unresolved: the remaining risks, failures, or decisions, including, under a `For you` heading, the actions only the user can take.

Copy into the session's todo document only the lead's `For you` items that clear the `qrouton-todo` bar.

Report what now works, what proved it and what remains uncertain. Distinguish a completed phase from a completed plan and name pending phases. Resolve blockers or delegate follow-up checks within scope. Leave raw logs and investigation with the lead. Stop at the authorized boundary.
