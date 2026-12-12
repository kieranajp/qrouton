---
name: qrouton-research
description: Internally execute the Research part of qrouton's workflow through a delegated research lead and ticket-blind specialists. Use after research questions are sufficiently framed.
---

# Run research

Delegate the investigation; keep its exploratory output out of the orchestrator context.

1. Read the approved research document: it carries the questions as headings with nothing answered under them. Do not include `qrouton.json`, a ticket, or solution framing in the delegated brief.
2. When `search_thoughts` is available, search the thoughts root for each approved question before delegating, always with `kinds: ["research"]`. Only research artifacts may reach the lead: specs, plans and notes carry intended solutions, whatever their workstream or ticket. The scores are rank evidence, not relevance, so read a hit with `read_thoughts` and keep it only when it bears on the question. Pass a reference, not content: the artifact ID, heading breadcrumb, line range, and the approved question it bears on. Add nothing else: no summary, no staleness note, no comment on its claims, and no reason why the hit matters to the ticket. The lead verifies prior research against live code without being told. No hits, an unavailable channel and a list of irrelevant neighbours all mean the same thing: pass nothing and let the lead investigate fresh.
3. Spawn a `qrouton-research-lead` when available, otherwise a general subagent. Give it only that document's path/content, the thoughts references you kept with the plain instruction to read them with `read_thoughts` (the lead has it; do not hedge on its availability), safe context pointers, the `editing`/`reference` repo rules, and the instruction to fill it in where it stands.

   {{session-summary}} Pass `stage` as `research`.
4. Instruct the lead to split independent questions among ticket-blind leaf specialists, wait for their findings, verify important claims against live code, and synthesize one artifact. Specialists must not spawn agents. The lead must not ask the orchestrator to carry worker details or paste worker reports into the artifact.
5. Research describes what is; it does not recommend a solution.
6. Read `references/research-shape.md` and pass its absolute path to the lead. Have it answer in place with inline evidence and a standalone summary.
7. Accept a compact return with the outcome, artifact path, major findings and unresolved questions. In chat, relate the findings to the original request and flag assumptions the evidence challenges or leaves unverified. Keep that comparison out of the indexed document. Invite the user to design the solution or, for small work or fully explicit choices, to proceed to tactical planning.

   {{session-digest}}

Before spawning, inspect the exact brief for ticket or intended-solution leakage.
Sparse, contradictory, or unexpectedly minimal code is still a valid research finding. Complete the delegated investigation and artifacts so the evidence gap is durable; do not replace Research with an informal direct inspection or an implementation proposal.

Continue only when the user asks for it. Run `qrouton-spec` next by default. Run `qrouton-plan` next only when the work is small or the user has made every choice explicit.

Pass this to the lead and its specialists:

{{evidence-discipline}}

A citation on every sentence is not the goal; a citation on every material claim is.

Pass this to the lead, and hold the returned artifact to it:

{{artifact-discipline}}
