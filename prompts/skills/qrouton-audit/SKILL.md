---
name: qrouton-audit
description: Internally run an audit, a list of findings the user accepts, rejects or defers. Covers an audit of a repository for four tells (one behaviour or fact expressed more than one way, dead or needlessly defensive code, homegrown code that a well-known library or platform API covers, installed or not, and tests that pass or fail for the wrong reason) through a delegated audit lead, and any other review with findings to triage, such as a security review, an accessibility check, a dependency review or a bug bash. Use when the user asks to audit a repository for these tells, or wants a list of findings to triage.
---

# Run an audit

An audit is Research to the user. It reports and never edits: fixes go through Plan and Implement.

Take one path. When the user wants code checked for the four tells, follow [Audit code for the four tells](#audit-code-for-the-four-tells). For any other review, follow [Audit anything else](#audit-anything-else). Both end with [Hand over the findings](#hand-over-the-findings).

## Audit code for the four tells

Judge the live code only. The audit forms every finding from the target's code, config and docs. Do not read research, specs, plans or audits under `thoughts/` for it, and do not search them with `search_thoughts` or `read_thoughts`. A stale document must not plant or suppress a finding.

1. Settle the target and the tells with the user before starting, even when the request names a repository. Ask one structured question with two parts:
   - the target: one repository from `qrouton.json`, and optionally paths inside it to include or leave out. Offer the whole repository as the default, because the tells are cross-file, and name its main top-level areas so the user can narrow it in one reply;
   - the tells to run, all of them by default, as a multi-select: `duplicated` for one behaviour or fact expressed more than one way, `dead` for dead or needlessly defensive code, `homegrown` for homegrown code a library or the platform covers, and `volkswagen` for tests that pass or fail for the wrong reason.

   Use the runner's structured question tool when it has one, such as `AskUserQuestion` in Claude Code. Otherwise ask in chat.
2. Call `create_artefact` with `kind: audit` and a short title naming the target. Do not name or write an audit path by hand.

   {{session-summary}} Pass `stage` as `research`.
3. Spawn a `qrouton-audit-lead` when available. Otherwise spawn a general subagent and tell it to read the `qrouton-audit-lead` agent definition stamped in this session and follow it as its own instructions. Brief either one with the audit document's path, the target repository and optional path, the chosen tells by slug, and the `editing`/`reference` repo roles. Pass the absolute path of this skill's `references/` folder: `audit-shape.md` is the document shape, and `typescript.md` and `go.md` are worked examples of choosing, running and distrusting a detector. Add no other path under `thoughts/`, and no plan, spec or research.
4. Accept a compact return: the audit path, the finding count per chosen tell, the tools used, and anything the lead could not judge.

## Audit anything else

This path uses no audit lead, detectors or checkers, and may read `thoughts/` when the review needs it.

1. Agree the target and the sections with the user. A section is an area the user will finish before the next, such as a screen, a package or a kind of threat, and the order you list them is the reading order. Propose both in one question. Agree extra fields only when the findings compare or measure something, such as `Expected` and `Actual`.
2. Call `create_artefact` with `kind: audit`, a short title, the `sections`, and `fields` if you agreed any. If it refuses a name, fix the name and call it again.
3. Call `set_summary` with `stage` as `research`, then brief one suitable subagent to do the review and fill the file. Give it the audit's path, the target, the repo roles and the absolute path of `references/custom-audit-shape.md` in this skill's folder, which is the document shape. Add the documents or boards to compare against. It reports and never fixes.
4. Accept a compact return: the audit path, the finding count per section, and anything the agent could not judge.

## Hand over the findings

Open the audit with `open_file`. If the reply lists problems in the audit, have them fixed and open it again. Tell the user what it found in a few sentences, and ask them to triage each finding in the pane: Accept, Reject or Defer, each with an optional note. Triage written in chat goes onto the finding's `Triage:` line, in the forms the shape gives.

Triage does not start Plan. When the user asks to plan the accepted findings, run `qrouton-plan` with the audit's path.

Pass this to the lead or subagent, and hold the returned audit to it:

{{artifact-discipline}}
