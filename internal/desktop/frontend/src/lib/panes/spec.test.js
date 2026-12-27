import { readFileSync } from "node:fs";
import assert from "node:assert/strict";
import { test } from "node:test";
import { draftKey, parseSpec, readAnswer, reapply, spliceAnswer } from "./spec.js";

const doc = (...lines) => lines.join("\n");

/** @param {import("./spec.js").Question} question */
const answerOf = (question) => {
  assert.ok(question.answer);
  return question.answer;
};

const OPEN = doc(
  "---",
  "kind: spec",
  "---",
  "",
  "# Retry timeouts",
  "",
  "## End state",
  "",
  "Callers can bound a retry.",
  "",
  "## Open questions",
  "",
  "### Q1 — Per attempt or overall?",
  "",
  "It changes the signature.",
  "",
  "- A. Per attempt",
  "- B. Overall **(recommended: callers care about their own wait)**",
  "",
  "Answer: B",
  "",
  "### Q2: Where does the deadline come from?",
  "",
  "- A. A context",
  "- B. A duration",
  "",
  "Answer: A, because the callers have one",
  "",
  "### Q3 - What happens on expiry?",
  "",
  "- A. Return the last error",
  "- B. Return a timeout error",
  "",
  "Answer:",
  "",
  "### Q4 — Free text?",
  "",
  "- A. Yes",
  "- B. No",
  "",
  "Answer:",
  "",
  "Neither: log it and carry on.",
  "",
  "## Decisions",
  "",
  "**Retries stay bounded.** The attempt count holds.",
  "Rejected: unbounded retries.",
  "",
  "### Q0 — Which package owns it?",
  "",
  "Chosen: account.",
  "Rejected: A. shared-lib: reference only.",
  "",
  "## Risks",
  "",
  "None.",
  "",
);

const ZERO = doc(
  "# Audit log",
  "",
  "## Open questions",
  "",
  "None.",
  "",
  "## Decisions",
  "",
  "**The service writes entries.** The store stays plain.",
  "",
  "**Append before put.** A failed append stops the change.",
  "",
);

const FREEFORM = doc("# Old spec", "", "## Approach", "", "Do the thing.", "", "## Decisions", "", "- use X", "");

test("questions under Open questions are read with their options and answers", () => {
  const spec = parseSpec(OPEN);
  assert.equal(spec.isSpec, true);
  assert.equal(spec.title, "Retry timeouts");
  assert.deepEqual(spec.open.map((q) => [q.id, q.heading]), [
    ["Q1", "Per attempt or overall?"],
    ["Q2", "Where does the deadline come from?"],
    ["Q3", "What happens on expiry?"],
    ["Q4", "Free text?"],
  ]);
  assert.equal(spec.open[0].context, "It changes the signature.");
  assert.equal(spec.answered, 3);
});

test("a recommended option keeps its reason and loses the marker", () => {
  const [, recommended] = parseSpec(OPEN).open[0].options;
  assert.deepEqual(recommended, {
    letter: "B",
    text: "Overall",
    recommended: true,
    reason: "callers care about their own wait",
  });
});

test("a bare letter, prose that opens with one, free text and nothing are told apart", () => {
  const [one, two, three, four] = parseSpec(OPEN).open;
  assert.deepEqual([answerOf(one).letter, answerOf(one).note], ["B", ""]);
  assert.deepEqual([answerOf(two).letter, answerOf(two).note], ["", "A, because the callers have one"]);
  assert.equal(answerOf(three).raw, "");
  assert.deepEqual([answerOf(four).letter, answerOf(four).note], ["", "Neither: log it and carry on."]);
});

test("an answer block spans its own lines only", () => {
  const [one, , three, four] = parseSpec(OPEN).open;
  assert.deepEqual([answerOf(one).from, answerOf(one).to], [20, 20]);
  assert.deepEqual([answerOf(three).from, answerOf(three).to], [34, 34]);
  assert.deepEqual([answerOf(four).from, answerOf(four).to], [41, 43]);
});

test("bold decisions before the first heading share one Decisions page, and each resolved question has its own", () => {
  const spec = parseSpec(OPEN);
  assert.deepEqual(
    spec.decisions.map((d) => [d.kind, d.id, d.label, d.count]),
    [
      ["decision", "", "Decisions", 1],
      ["question", "Q0", "Which package owns it?", 1],
    ],
  );
  assert.equal(spec.decisionCount, 2);
  assert.deepEqual(spec.sections.map((s) => s.name), ["End state", "Risks"]);
});

test("a spec with no open questions is still a spec", () => {
  const spec = parseSpec(ZERO);
  assert.equal(spec.isSpec, true);
  assert.deepEqual(spec.open, []);
  assert.equal(spec.answered, 0);
  assert.deepEqual(spec.decisions.map((d) => [d.label, d.count]), [["Decisions", 2]]);
});

test("a freeform spec is not one", () => {
  assert.equal(parseSpec(FREEFORM).isSpec, false);
});

test("legacy bullets under Open questions fall back to markdown", () => {
  const legacy = doc(
    "# Old spec",
    "",
    "## Open questions",
    "",
    "- Should retries have an overall deadline?",
    "",
    "## Decisions",
    "",
    "- use X",
    "",
  );
  const spec = parseSpec(legacy);
  assert.equal(spec.isSpec, false);
  assert.deepEqual(spec.open, []);
});

test("prose or unrecognised headings under Open questions fall back to markdown", () => {
  assert.equal(parseSpec(doc("## Open questions", "", "Still deciding.", "")).isSpec, false);
  assert.equal(parseSpec(doc("## Open questions", "", "### Retries", "", "Unsure.", "")).isSpec, false);
  assert.equal(parseSpec(doc("## Open questions", "")).isSpec, false);
});

test("None. under Open questions stays structured", () => {
  const spec = parseSpec(ZERO);
  assert.equal(spec.isSpec, true);
  assert.deepEqual(spec.openSection && [spec.openSection.from, spec.openSection.to], [3, 6]);
});

test("Q headings under Open questions stay structured", () => {
  const spec = parseSpec(OPEN);
  assert.equal(spec.isSpec, true);
  assert.equal(spec.open.length > 0, true);
});

test("resolved Q blocks under Decisions stay structured without Open questions", () => {
  const spec = parseSpec(doc("# Spec", "", "## Decisions", "", "### Q1 — Per attempt or overall?", "", "Overall.", ""));
  assert.equal(spec.isSpec, true);
  assert.deepEqual(spec.decisions.map((d) => d.kind), ["question"]);
});

test("a page runs up to the next heading", () => {
  const [first, second] = parseSpec(OPEN).decisions;
  assert.deepEqual([first.from, first.to], [47, 49]);
  assert.deepEqual([second.from, second.to], [50, 54]);
});

const GROUPED = doc(
  "# Bands",
  "",
  "## Decisions",
  "",
  "### Product",
  "",
  "**Grams go.** Four bands.",
  "",
  "**The bars go.** Nothing reads them.",
  "",
  "### Storage",
  "",
  "**Facets carry bands.** On the wire.",
  "",
  "### Q1 \u2014 Per attempt or overall?",
  "",
  "**Chosen:** overall.",
  "",
  "## Open questions",
  "",
  "None.",
  "",
);

test("each heading under Decisions is one page holding its bold decisions", () => {
  const spec = parseSpec(GROUPED);
  assert.deepEqual(
    spec.decisions.map((d) => [d.kind, d.id, d.label, d.count, d.leads]),
    [
      ["group", "", "Product", 2, ["Grams go", "The bars go"]],
      ["group", "", "Storage", 1, ["Facets carry bands"]],
      ["question", "Q1", "Per attempt or overall?", 1, []],
    ],
  );
  const [product, storage, question] = spec.decisions;
  assert.deepEqual([product.from, product.to], [5, 10]);
  assert.deepEqual([storage.from, storage.to], [11, 14]);
  assert.deepEqual([question.from, question.to], [15, 18]);
});

test("the decision count excludes group headings", () => {
  assert.equal(parseSpec(GROUPED).decisionCount, 4);
});

test("bold decisions with no heading under Decisions are one page", () => {
  const spec = parseSpec(ZERO);
  assert.equal(spec.decisions.length, 1);
  assert.deepEqual([spec.decisions[0].from, spec.decisions[0].to], [9, 12]);
});

test("a Decisions section of bullets is one page holding them", () => {
  const text = doc("# Spec", "", "## Open questions", "", "None.", "", "## Decisions", "", "- use X", "- use Y", "");
  const spec = parseSpec(text);
  assert.deepEqual(spec.decisions.map((d) => [d.kind, d.label, d.count, d.leads]), [["decision", "Decisions", 0, []]]);
  assert.deepEqual([spec.decisions[0].from, spec.decisions[0].to], [9, 11]);
  assert.equal(spec.decisionCount, 0);
});

test("content before the first heading stays on the leading page beside bold decisions", () => {
  const text = doc(
    "# Spec",
    "",
    "## Open questions",
    "",
    "None.",
    "",
    "## Decisions",
    "",
    "Intro prose.",
    "",
    "- a bullet",
    "",
    "**Keep it.** Why.",
    "",
    "### Storage",
    "",
    "**Facets.** Wire.",
    "",
  );
  const spec = parseSpec(text);
  assert.deepEqual(
    spec.decisions.map((d) => [d.kind, d.label, d.count, d.from, d.to]),
    [
      ["decision", "Decisions", 1, 9, 14],
      ["group", "Storage", 1, 15, 18],
    ],
  );
});

test("a group with no bold decisions has a count of 0", () => {
  const spec = parseSpec(doc("# Spec", "", "## Decisions", "", "### Notes", "", "- just a bullet", "", "## Open questions", "", "None.", ""));
  assert.deepEqual(spec.decisions.map((d) => [d.kind, d.label, d.count]), [["group", "Notes", 0]]);
  assert.equal(spec.decisionCount, 0);
});

test("the spec this pane was built from reads as fully resolved", () => {
  const spec = parseSpec(INTEGRAL);
  assert.equal(spec.isSpec, true);
  assert.deepEqual(spec.open, []);
  const questions = spec.decisions.filter((d) => d.kind === "question");
  assert.deepEqual(questions.map((q) => q.id), ["Q1", "Q2", "Q3", "Q4", "Q5"]);
  assert.equal(spec.decisions.filter((d) => d.kind === "decision").length, 1);
  assert.equal(spec.decisionCount, 18);
});

const INTEGRAL = doc(
  "---",
  "kind: spec",
  "title: Spec by default, answered in place",
  "research: ../research/R1-2026-10-08-artifact-panes-and-spec-routing.md",
  "status: answered",
  "---",
  "",
  "# Spec by default, answered in place",
  "",
  "## End state",
  "",
  "Between Research and Plan, the orchestrator writes a spec unless the work is small or every choice is already explicit. The spec puts each open question in the file, with options and a recommendation. A spec under `specs/` opens in a SpecPane. Its overview shows \"n of m answered\", and every open question sits on one screen as a card. The user types answers into the cards, and the pane saves them into the file without losing anyone's edits. A Send button tells the agent the answers are in. The agent then folds each answered question into `## Decisions`, keeping what was asked, what was chosen and what was rejected. The user still sees three stages: Research, Plan, Implement.",
  "",
  "Code paths below are relative to `src/qrouton`.",
  "",
  "## Scope",
  "",
  "**In:**",
  "",
  "- A spec document shape, written into the spec skill as a reference file.",
  "- Orchestrator routing that makes the spec the default, with a high bar for asking questions.",
  "- Routing evals for the spec route, including a spec with no open questions.",
  "- SpecPane, its `spec.js` parser and tests, registered for `ARTIFACT_KINDS.SPEC`.",
  "- A Go binding that writes answers back to the spec file, with a stale check.",
  "- A Send button that types one fixed line into the conversation.",
  "",
  "**Out:**",
  "",
  "- Migrating the ~60 existing freeform specs. They keep rendering in MarkdownPane.",
  "- Answer editing for plans, research or notes.",
  "- Reading or parsing the runner's replies. qrouton never learns whether the agent acted on Send.",
  "- A file watcher. The one-second stat poll stays (`internal/desktop/documents.go:148-149`).",
  "",
  "## Decisions",
  "",
  "**Answers live in the spec file.** No sidecar and no hidden state. The agent writes every question into the document, even when the user answers in chat. Answering in chat still works; the agent then records the answer in the file.",
  "Rejected: questions asked only in chat with outcomes written afterwards. The sensible-milestones spec did this and lost what was asked and what was recommended (research, \"The resolved form\").",
  "",
  "**Answered questions keep the record.** A resolved question keeps its question text, the chosen option, and each rejected option with its reason.",
  "Rejected: bare decision lines, which drop what the choice beat.",
  "",
  "**Lifecycle is open → answered → resolved.** The pane only moves a question from open to answered, by writing its answer block. The agent moves an answered question into `## Decisions`. The pane never edits Decisions.",
  "Rejected: a pane that folds answers itself. That would make qrouton decide what an answer means, and free text needs judgement.",
  "",
  "**Free text is a full answer.** A letter, a letter with a note, and text that names no letter are all answers. The parser reads a leading option letter if there is one and keeps the rest as a note. Any non-empty answer counts as answered. In app-review, 11 of 29 answers were not a bare letter (research, app-review counts).",
  "Rejected: forcing a letter, which would have refused a third of app-review's answers.",
  "",
  "**SpecPane builds on PlanPane's reader deck.** Screen 0 is an overview with \"n of m answered\" and the list of decisions. The next pip holds every open question, as cards on one screen. After it, each decision gets its own pip, as PlanPane gives each phase one (`internal/desktop/frontend/src/lib/panes/PlanPane.svelte:116-125`). That covers both resolved `### Q<n>` blocks and bold-led decisions. Other H2 sections follow as reader screens. Only answer blocks are editable. The Document toggle shows the full text through `MarkdownPane bare`. A spec that doesn't follow the format falls back to MarkdownPane, as PlanPane does when it finds no H2 (`PlanPane.svelte:140-141`).",
  "Rejected:",
  "",
  "- All decisions on one screen. A long Decisions section reads as a wall, and a single decision can't be pointed at.",
  "- Migrating old specs into the new format. Most hold only the resolved form, so there is nothing to answer.",
  "",
  "**The staleness token is a SHA-256 of the bytes Go read.** Go adds a `hash` field to the document payload (`internal/desktop/documents.go:19-33`), on the first fetch and on every push. The pane sends that hash back with its save. Go re-reads the file, hashes it, and refuses with a sentinel `ErrDocumentChanged` if the hash differs. Otherwise it replaces the file through `atomicfile.Replace` (`internal/atomicfile/atomicfile.go:16`), keeping the file's existing mode. When the pane gets `ErrDocumentChanged`, it takes the fresh text, re-parses, and lays its unsaved answers back over the matching questions.",
  "Rejected:",
  "",
  "- Size and mtime as the token. The poll already uses them and misses an edit that keeps both (research, \"Change detection\").",
  "- The existing `Revision` counter. It is a per-push sequence for image galleries, not a property of the file, so it cannot detect a write the poll has not seen yet (`internal/desktop/frontend/src/lib/DocumentPane.svelte:34-35`).",
  "- A diff-and-merge on save. It is more code for a case the pane already handles by reloading.",
  "",
  "**The pane splices; Go compares and swaps.** `spec.js` rewrites the answer block in the text it rendered and sends the whole new text. Go knows nothing about the question format. The binding accepts only an open document window whose kind is `SPEC`, so it cannot write arbitrary files.",
  "Rejected: Go splicing answers by question id. That needs a second Markdown parser in Go, kept in step with `spec.js`.",
  "",
  "**Unsaved answers are keyed by question id and question text.** After a reload, a draft goes back onto the question with the same id and heading. If the agent renamed or removed that question, the pane shows the draft as detached, with its text, and does not drop it.",
  "Rejected: keying by id alone. The agent can renumber, and a draft would land on the wrong question.",
  "",
  "**The Send button types a fixed line plus Enter.** A bound Go method writes the line through the conversation's existing write path (`internal/desktop/session.go:159-164`), so agent state sees it as user input. The line lives in `internal/desktop/strings.go` and names the spec's session-relative path. Nothing in it depends on the model's output. Send is disabled while answers are unsaved or the save failed. The label says what it does, for example \"Type 'answers are in' into the conversation\".",
  "Accepted risk: a half-typed draft in the runner's input box is submitted with the line, because qrouton cannot see that buffer.",
  "Rejected: the page building the line and calling `Term.Write`. The copy would move into Svelte, against the `strings.go` rule (`AGENTS.md:56`). Also rejected: a line with no path, which leaves the agent guessing when a session has several specs.",
  "",
  "**RPI stays.** The orchestrator presents spec questions as \"design questions\" within Plan, never as a fourth stage.",
  "Rejected: a visible Spec stage, which adds a step to every piece of work the user tracks.",
  "",
  "**Spec by default, with a high bar for questions.** The orchestrator skips the spec only when the work is small or every choice is already explicit. A question goes in only when a wrong guess means rework. A spec with zero open questions is valid. Answering questions does not authorise the Plan stage; the user still asks for it.",
  "Rejected: today's rule, which routes to a spec only when \"a material choice\" stays open and never defines material (`prompts/orchestrator.md:21-29`).",
  "",
  "**SpecPane is a rich, interactive answering surface.** Each open question is a card. It shows the question, its context, and each option as a large selectable choice. The recommended option is visibly marked, with its reason. One click picks an option and saves. Each card also has a free-text field for a note, or for an answer that names no option. The overview shows \"n of m answered\" and moves the reader to the next open question. Keyboard shortcuts pick options and move between cards. Answered cards show the chosen option and stay editable until the agent folds them. When every question is answered, Send becomes the obvious next step.",
  "Rejected: a form that mirrors the Markdown, where the user types after `Answer:` in a text box. It is no better than nvim.",
  "",
  "**The pane ignores `status:`.** Counts come from parsing the questions. Free-prose status goes stale (research, app-review still \"awaiting decisions\" after 29 answers).",
  "Rejected: driving the overview from frontmatter status.",
  "",
  "### Q1 — Which question format should specs use?",
  "",
  "Answer (in chat): \"No, richer UI than this even. Currently I cannot answer on the spec in the sidebar: I had to nvim the .md file in the example I gave you. This has to be inline and has to be a rich UI that encourages interaction.\"",
  "",
  "Chosen: SpecPane is where the user answers, and it must invite answering. The Markdown is the storage format the pane reads and writes. A plain editor stays a fallback, not the intended path. The storage format is the hybrid: a `### Q1 — …` heading, a context paragraph, lettered options with `**(recommended: reason)**`, and one `Answer:` block running to the next heading. The heading gives the pane a stable id and a boundary (`internal/desktop/frontend/src/lib/panes/sections.js:39`). The `Answer:` block holds a letter, a letter with a note, or free text, which matches how app-review's 29 answers were actually written.",
  "",
  "Rejected:",
  "",
  "- A. GFM task list with `- [ ] Other:` and `> Note:`. A tick plus a note spans two places in the file, and the pane would have to keep both in step. The checkboxes buy nothing once the pane draws the options.",
  "- B. App-review's bold `**1. …?**` questions under topic H3s. The pane would pair questions and answers by regex rather than by heading, and the numbers carry no stable id.",
  "- Answering in a plain editor as the main path. App-review shows the cost: the user had to open the file in nvim to answer.",
  "",
  "### Q2 — What shape does a resolved question take in `## Decisions`?",
  "",
  "The agreed record is the question, the chosen option, and the rejected options with reasons. The parser needs a fixed shape so it can count only open questions and give each decision its own pip.",
  "",
  "Answer: A",
  "",
  "Chosen: move the whole `### Q<n> — …` block under `## Decisions`, keeping its id and heading. Replace the options with a `Chosen:` line and one `Rejected:` line per option, each with its reason. Keep any note. This block follows that shape.",
  "",
  "Rejected:",
  "",
  "- B. Rewrite as `### D1 — <decision>` with an `Asked as Q1:` line. It matches older D-id specs, but numbering restarts and the question becomes secondary.",
  "- C. Leave the question in place with a `Settled:` line, as app-review did. App-review's Q29 settled Q10 while Q10 still read `Answer: A`, so the page contradicted itself.",
  "",
  "### Q3 — How should routing evals tell spec routing from plan routing?",
  "",
  "`first_delegation` matches lead names, and both skills delegate to `qrouton-planning-lead` (`internal/evalharness/grade.go:303-321`, `prompts/skills/qrouton-spec/SKILL.md:12-13`).",
  "",
  "Answer: A",
  "",
  "Chosen: assert on the artifact. A spec case uses `artifact_exists thoughts/shared/specs/*.md` with `artifact_absent thoughts/shared/plans/*.md`, and the skip case uses the reverse. Both check kinds exist already (`grade.go:75-118`), so the harness needs no change.",
  "",
  "Rejected:",
  "",
  "- B. A `qrouton-spec-lead`. It is a new agent definition to keep in step with the planning lead, added only for grading.",
  "- C. A `skill_invoked` check kind. It needs per-runner transcript parsing for skill calls, which the harness does not do.",
  "",
  "### Q4 — How does a document become a SpecPane?",
  "",
  "Kind comes from the path alone (`internal/status/status.go:420-425`). Existing specs split their frontmatter between `kind:`, `type:` and nothing, and the desktop never reads it.",
  "",
  "Answer: A, yep, similar to Plan. Also, similar to Plan, decisions can go to new pages in there. Keep the open questions on their own pip.",
  "",
  "Chosen: path kind `SPEC`, then `spec.js` checks the format. A spec gets SpecPane when it has an `## Open questions` H2 with `### Q<n> — ` headings, or a `## Decisions` H2 holding resolved Q blocks. Anything else falls back to MarkdownPane, as PlanPane falls back. The page layout follows from the note: the open questions share one pip, and each decision gets its own.",
  "",
  "Rejected:",
  "",
  "- B. A frontmatter key such as `format: questions`. Go would have to start reading frontmatter for kind, and a missing key silently gives the old pane.",
  "- C. Path kind plus the frontmatter key. Two things to keep right for one outcome.",
  "",
  "### Q5 — What does SpecPane show when no question is open?",
  "",
  "Every spec ends here once its answers are folded in, and a zero-question spec starts here.",
  "",
  "Answer: \"I think that is also answered by 4?\"",
  "",
  "Chosen: yes, by Q4's layout. The spec stays in SpecPane. The overview reads \"No open questions\" and lists the decisions. The open-questions pip is dropped, each decision keeps its own pip, and Send is hidden. The pane does not change when the last answer is folded in.",
  "",
  "Rejected: B. Falling back to MarkdownPane, which swaps the pane under the user at that moment.",
  "",
  "## Phases",
  "",
  "Each phase ships on its own and passes `make check`.",
  "",
  "1. **Format and prompts.** Add `prompts/skills/qrouton-spec/references/spec-shape.md` with the chosen format. Rewrite the orchestrator's spec and plan rows to make the spec the default, with the skip conditions, the question bar and the \"design questions within Plan\" wording. Add eval scenarios and fixtures: research with an open choice routes to a spec; small, explicit work routes straight to a plan; a large, settled piece of work yields a zero-question spec.",
  "2. **Read-only SpecPane.** Add `panes/spec.js` and its Vitest file, `SpecPane.svelte`, and the `KINDS` entry for `ARTIFACT_KINDS.SPEC` (`internal/desktop/frontend/src/lib/panes/index.js:20-23`). Add a Playwright spec with a fixture covering the overview, the open-questions pip, one pip per decision, the zero-question case and the MarkdownPane fallback.",
  "3. **Answer writes.** Add `hash` to the document payload. Add the bound compare-and-swap method, `ErrDocumentChanged` in `internal/desktop/errors.go`, and Go tests against `t.TempDir()` for a clean write, a stale write, a non-spec window and mode preservation. Make the cards editable, with reload-and-reapply on a stale save.",
  "4. **Send.** Add the bound Send method and its line in `internal/desktop/strings.go`. Add the button with its plain label and its disabled states. Add an `AGENTS.md` invariant beside the focus rule: qrouton writes into the conversation only when the user presses a control that says so, and only a fixed line it never adapts to the model's output; Send is that one case and sets no precedent for reading replies or choosing when to speak. Go test the bytes written; Playwright test the bridge call.",
  "",
  "## Done when",
  "",
  "- `make check` passes after each phase.",
  "- In a real session, a spec written by the agent renders in SpecPane.",
  "- The user answers in the pane and the answers land in the file.",
  "- The agent edits the spec while answers are unsaved; the save is refused, the pane reloads, and no answer is lost.",
  "- After Send, the agent folds every answered question into `## Decisions` in the agreed shape, and the overview reads \"No open questions\".",
  "",
  "## Risks and dependencies",
  "",
  "- **Check-then-replace gap.** Go hashes, then renames. An agent write landing between the two is lost. The gap is milliseconds, and agents don't take qrouton's `flock`, so `WithLock` would not close it. Accepted.",
  "- **The agent's own stale edit.** If the pane saves while the agent holds an older read, the agent's next edit may fail or overwrite answers, depending on the runner's edit tool. The spec-shape reference tells the agent to re-read the spec before folding.",
  "- **Missed pushes.** The poll can miss an edit that keeps size and mtime (`internal/desktop/documents.go:188`). The hash check catches it at save time. The pane may still show old text until then.",
  "- **Phase 1 changes routing for every session.** A loose question bar would put trivial work through a spec. The skip-case eval guards it.",
  "",
);
const outside = (before, after, question) => {
  const a = before.split("\n");
  const b = after.split("\n");
  const head = a.slice(0, question.answer.from - 1);
  assert.deepEqual(b.slice(0, head.length), head);
  const tail = a.slice(question.answer.to);
  assert.deepEqual(b.slice(b.length - tail.length), tail);
};

test("splicing a letter into an empty answer touches that line only", () => {
  const question = parseSpec(OPEN).open[2];
  const after = spliceAnswer(OPEN, question, { letter: "B", note: "" });
  outside(OPEN, after, question);
  assert.equal(after.split("\n").length, OPEN.split("\n").length);
  assert.equal(answerOf(parseSpec(after).open[2]).letter, "B");
});

test("splicing replaces a whole multi-line answer and reads back the same", () => {
  const question = parseSpec(OPEN).open[3];
  const after = spliceAnswer(OPEN, question, { letter: "A", note: "Log it first.\r\nThen carry on." });
  outside(OPEN, after, question);
  assert.ok(!after.includes("\r"));
  const read = answerOf(parseSpec(after).open[3]);
  assert.deepEqual([read.letter, read.note], ["A", "Log it first.\nThen carry on."]);
  assert.deepEqual(parseSpec(after).open.map((q) => answerOf(q).raw), parseSpec(OPEN).open.map((q, at) => (at === 3 ? read.raw : answerOf(q).raw)));
});

test("a free-text answer splices without a letter", () => {
  const question = parseSpec(OPEN).open[0];
  const after = spliceAnswer(OPEN, question, { letter: "", note: "Neither, honestly" });
  outside(OPEN, after, question);
  const read = answerOf(parseSpec(after).open[0]);
  assert.deepEqual([read.letter, read.note], ["", "Neither, honestly"]);
});

test("clearing the letter keeps the note as a free-text answer", () => {
  const question = parseSpec(OPEN).open[0];
  assert.equal(answerOf(question).letter, "B");
  const note = "Neither: use an absolute caller deadline instead.";
  const withBoth = spliceAnswer(OPEN, question, { letter: "B", note });
  const cleared = spliceAnswer(withBoth, parseSpec(withBoth).open[0], { letter: "", note });
  const read = answerOf(parseSpec(cleared).open[0]);
  assert.deepEqual([read.letter, read.note], ["", note]);
  assert.match(cleared, new RegExp(`\\nAnswer: ${note}\\n`));
  outside(OPEN, cleared, question);
});

test("clearing the letter of an empty note leaves the question unanswered", () => {
  const question = parseSpec(OPEN).open[0];
  const after = spliceAnswer(OPEN, question, { letter: "", note: "" });
  const read = parseSpec(after).open[0];
  assert.equal(answerOf(read).raw, "");
  assert.equal(parseSpec(after).answered, parseSpec(OPEN).answered - 1);
});

test("a question with no answer line gains one after its options", () => {
  const text = doc("## Open questions", "", "### Q1 — Pick", "", "- A. One", "- B. Two", "", "## Decisions", "");
  const question = parseSpec(text).open[0];
  const after = spliceAnswer(text, question, { letter: "A", note: "" });
  assert.equal(after, doc("## Open questions", "", "### Q1 — Pick", "", "- A. One", "- B. Two", "", "Answer: A", "", "## Decisions", ""));
});

test("drafts go back on the question with the same id and heading", () => {
  const drafts = new Map([
    [draftKey({ id: "Q2", heading: "Where does the deadline come from?" }), { id: "Q2", heading: "Where does the deadline come from?", note: "kept" }],
    [draftKey({ id: "Q3", heading: "What happens on expiry?" }), { id: "Q3", heading: "What happens on expiry?", note: "renamed" }],
    [draftKey({ id: "Q9", heading: "Gone" }), { id: "Q9", heading: "Gone", note: "removed" }],
  ]);
  const renamed = OPEN.replace("### Q3 - What happens on expiry?", "### Q3 - What happens when time runs out?");
  const { questions, detached } = reapply(parseSpec(renamed), drafts);
  assert.ok(questions[1].draft);
  assert.equal(questions[1].draft.note, "kept");
  assert.equal(questions[2].draft, null);
  assert.deepEqual(detached.map((draft) => draft.note), ["renamed", "removed"]);
});

const answered = (...lines) => {
  const text = doc("## Open questions", "", "### Q1 — Pick", "", "- A. One", "- B. Two", "", ...lines, "", "## Decisions", "");
  return { text, question: parseSpec(text).open[0] };
};
const reads = (question) => [question.answer.letter, question.answer.note];

test("a letter alone on the Answer line is a pick, and the lines below are its note", () => {
  assert.deepEqual(reads(answered("Answer: B").question), ["B", ""]);
  assert.deepEqual(reads(answered("Answer: B  ").question), ["B", ""]);
  assert.deepEqual(reads(answered("Answer: B", "but only if the deadline is per caller").question), [
    "B",
    "but only if the deadline is per caller",
  ]);
  assert.deepEqual(reads(answered("Answer: B", "", "- one", "- two").question), ["B", "- one\n- two"]);
});

test("anything else on the Answer line is free text with no letter", () => {
  for (const first of ["B, but caveat", "B, because the callers have one", "B (I think so)", "B. Overall", "B - overall", "yes", "Z", "b"]) {
    const { question } = answered(`Answer: ${first}`);
    assert.deepEqual(reads(question), ["", first]);
    assert.equal(answerOf(question).raw, first);
  }
  assert.deepEqual(reads(answered("Answer: B, but", "only per caller").question), ["", "B, but\nonly per caller"]);
  assert.deepEqual(reads(answered("Answer:", "B").question), ["", "B"]);
  assert.deepEqual(reads(answered("Answer:", "", "Neither, log it.").question), ["", "Neither, log it."]);
});

test("a letter with no such option is free text", () => {
  assert.deepEqual(reads(answered("Answer: C").question), ["", "C"]);
});

test("every form written by spliceAnswer reads back as it was given", () => {
  const forms = [
    { letter: "B", note: "" },
    { letter: "B", note: "only if the deadline is per caller" },
    { letter: "B", note: "line one\nline two" },
    { letter: "", note: "" },
    { letter: "", note: "Neither, log it." },
    { letter: "", note: "B, but only if X" },
    { letter: "", note: "B, because X\nand more" },
    { letter: "", note: "B\nnot a pick" },
    { letter: "", note: "B" },
    { letter: "", note: "A\n\n- caveat" },
  ];
  for (const form of forms) {
    for (const start of ["Answer:", "Answer: A", "Answer: A, old\nmore"]) {
      const { text, question } = answered(start);
      const after = spliceAnswer(text, question, form);
      const read = answerOf(parseSpec(after).open[0]);
      assert.deepEqual([read.letter, read.note], [form.letter, form.note], JSON.stringify(form));
      const again = spliceAnswer(after, parseSpec(after).open[0], { letter: read.letter, note: read.note });
      assert.equal(again, after);
    }
  }
});

test("splicing writes a letter on its own line and the note beneath it", () => {
  const { text, question } = answered("Answer:");
  assert.match(spliceAnswer(text, question, { letter: "B", note: "per caller" }), /\nAnswer: B\nper caller\n/);
  assert.match(spliceAnswer(text, question, { letter: "", note: "B, but per caller" }), /\nAnswer: B, but per caller\n/);
  assert.match(spliceAnswer(text, question, { letter: "", note: "B\nper caller" }), /\nAnswer:\nB\nper caller\n/);
});

test("a missing answer line goes after the block's last line, not inside its prose", () => {
  const text = doc("## Open questions", "", "### Q1 — Pick", "", "- A. One", "- B. Two", "", "Some trailing context.", "", "## Decisions", "");
  const after = spliceAnswer(text, parseSpec(text).open[0], { letter: "B", note: "" });
  assert.equal(after, doc("## Open questions", "", "### Q1 — Pick", "", "- A. One", "- B. Two", "", "Some trailing context.", "", "Answer: B", "", "## Decisions", ""));
  assert.equal(answerOf(parseSpec(after).open[0]).note, "");
});

test("a question's context knows the file line it starts on", () => {
  const spec = parseSpec(doc("## Open questions", "", "### Q1 — Pick", "", "Shape:", "", "- A. One", "", "Answer:", ""));
  assert.equal(spec.open[0].contextFrom, 5);
});

/** @param {...string} body */
const optionsOf = (...body) => parseSpec(doc("## Open questions", "", "### Q1 — Which?", "", ...body)).open[0];

test("a hard-wrapped option keeps its continuation line", () => {
  const [a] = optionsOf("- A. Run it inside the app, sharing its", "  process and lifetime.", "- B. Elsewhere", "").options;
  assert.equal(a.text, "Run it inside the app, sharing its\nprocess and lifetime.");
});

test("a second paragraph stays in its option", () => {
  const [a, b] = optionsOf("- A. First paragraph.", "", "  Second paragraph.", "- B. Other", "").options;
  assert.equal(a.text, "First paragraph.\n\nSecond paragraph.");
  assert.equal(b.text, "Other");
});

test("sub-bullets stay in their option and do not become options", () => {
  const { options } = optionsOf("- A. A binary that:", "  - starts at login", "  - survives close", "- B. Other", "");
  assert.deepEqual(options.map((option) => option.letter), ["A", "B"]);
  assert.equal(options[0].text, "A binary that:\n- starts at login\n- survives close");
});

test("an indented B. inside option A does not become option B", () => {
  const { options } = optionsOf("- A. Either of:", "  - B. a nested choice", "  - C. another", "");
  assert.deepEqual(options.map((option) => option.letter), ["A"]);
  assert.match(options[0].text, /- B\. a nested choice/);
});

test("a recommended marker on a later line sets the badge and leaves the text", () => {
  const [a] = optionsOf("- A. One line,", "  then more. **(recommended:", "  simplest path)**", "- B. Other", "").options;
  assert.deepEqual(a, { letter: "A", text: "One line,\nthen more.", recommended: true, reason: "simplest path" });
});

test("an Answer line straight after the last option is the answer, not option text", () => {
  const question = optionsOf("- A. One", "- B. Two", "Answer: B", "");
  assert.equal(question.options[1].text, "Two");
  assert.equal(answerOf(question).letter, "B");
});

test("the unanswered repro spec yields three options with full bodies", () => {
  const [question] = parseSpec(
    doc(
      "## Open questions",
      "",
      "### Q1 — Where should the daemon live?",
      "",
      "Context paragraph for the question.",
      "",
      "- A. Run the daemon inside the desktop app, sharing its process and",
      "  lifetime, so that closing the window stops every agent.",
      "",
      "  A second paragraph that explains the trade-off in more detail.",
      "- B. A separate binary with these properties:",
      "  - starts at login",
      "  - survives window close",
      "- C. One line option. **(recommended: simplest)**",
      "",
      "Answer:",
      "",
    ),
  ).open;
  assert.equal(question.context, "Context paragraph for the question.");
  assert.deepEqual(
    question.options.map((option) => [option.letter, option.text, option.reason]),
    [
      ["A", "Run the daemon inside the desktop app, sharing its process and\nlifetime, so that closing the window stops every agent.\n\nA second paragraph that explains the trade-off in more detail.", ""],
      ["B", "A separate binary with these properties:\n- starts at login\n- survives window close", ""],
      ["C", "One line option.", "simplest"],
    ],
  );
});

// Options were once read from any line, so a list introduced by a plain item still has to yield them.
test("options nested under a plain intro item are still options", () => {
  const question = optionsOf("- Options:", "  - A. One", "  - B. Two", "", "Answer: A", "");
  assert.deepEqual(question.options.map((option) => [option.letter, option.text]), [["A", "One"], ["B", "Two"]]);
  assert.equal(answerOf(question).letter, "A");
});

// The marker's leading whitespace once swallowed a blank line, merging two paragraphs.
test("a marker opening a paragraph keeps the paragraph break before it", () => {
  const [a] = optionsOf("- A. One", "", "  **(recommended: x)** Because", "- B. Two", "").options;
  assert.equal(a.text, "One\n\nBecause");
  assert.equal(a.reason, "x");
});

test("the shared fenced example survives replacing the real answer with a code block", () => {
  const text = readFileSync(new URL("../../../../../markdown/testdata/review-spec.md", import.meta.url), "utf8");
  const [first] = parseSpec(text).open;
  assert.equal(first.answer?.letter, "A");
  const note = "```md\nAnswer: Still an example\n```";
  const updated = spliceAnswer(text, first, { letter: "", note });
  assert.equal(updated, text.replace("Answer (choose): A\nFirst line\nSecond line", "Answer:\n" + note));
  const [one, two] = parseSpec(updated).open;
  assert.equal(one.answer?.note, note);
  assert.equal(two.id, "Q2");
});
