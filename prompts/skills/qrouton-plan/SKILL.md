---
name: qrouton-plan
description: Internally produce the tactical artifact for the Plan part of qrouton's workflow. Use when the design and scope are sufficiently decided for an implementation lead to execute.
---

# Produce the implementation plan

Delegate plan construction to a `qrouton-planning-lead` when available.

{{session-summary}} Pass `stage` as `plan`.

Read `references/plan-shape.md` and pass its absolute path to the lead along with the relevant research, spec or audit paths, user decisions and `editing`/`reference` repo roles. Call `create_artefact` with `kind: plan` and a short title. Have the lead inspect live code and fill the returned file.

Check the handoff from the perspective of an implementation lead starting without the conversation. Can they tell what to change first, which decisions constrain them and how to prove each phase works? Surface conflicts with live code for review. Resolve blocking decisions before offering implementation.

Pass this to the lead, and hold the returned plan to it:

{{artifact-discipline}}

Require this of the lead's return:

{{return-contract}}

- what happened: the phase outline;
- where the work lives: the plan artifact path;
- how you checked it: the verification each phase carries;
- what stays unresolved: the blockers the lead could not resolve, including, under a `For you` heading, the actions only the user can take, such as the rollout steps.

After the plan lands, copy into the session's todo document only the lead's `For you` items that clear the `qrouton-todo` bar.

{{session-digest}}

Present consequential scope or sequencing choices for review. Explain what the first incomplete phase delivers and offer to have the implementation lead carry it out. Feedback, even with praise, authorizes plan revisions only. After revisions, renew the offer and wait. Run `qrouton-implement` only on an explicit implementation request or unambiguous acceptance of that offer.
