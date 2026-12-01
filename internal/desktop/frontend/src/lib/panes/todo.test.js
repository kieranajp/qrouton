import { readFileSync } from "node:fs";
import assert from "node:assert/strict";
import { test } from "node:test";
import { command, parseTodo, pullRefs, reapply, setState, spliceDraft, todoKey } from "./todo.js";

const doc = (...lines) => lines.join("\n");

const TODO = doc(
  "---",
  "kind: todo",
  "---",
  "",
  "# Rollout",
  "",
  "## Before merge",
  "",
  "- [ ] Apply the migration",
  "  - Run: `make migrate`",
  "1. [x] Merge the branch — live as v2",
  "   1) [-] Roll back",
  "",
);

// Go reads the same cases, so the pane and the agent agree on every item.
test("the shared todo cases parse as Go parses them", () => {
  const url = new URL("../../../../../markdown/testdata/todo-items.json", import.meta.url);
  const cases = JSON.parse(readFileSync(url, "utf8"));
  for (const { name, text, items } of cases) {
    assert.deepEqual(
      parseTodo(text).items.map(({ section, text, note, state, line, where, check, run }) => ({ section, text, note, state, line, where, check, run })),
      items,
      name,
    );
  }
});

test("prose under an item stays apart from its fields, and the title and sections are named", () => {
  const parsed = parseTodo(doc("# Ship it", "", "## Now", "- [ ] Deploy", "  Wait for the canary.", "  - Where: prod", ""));
  assert.equal(parsed.title, "Ship it");
  assert.deepEqual(parsed.sections.map((section) => section.name), ["", "Now"]);
  assert.equal(parsed.items[0].prose, "Wait for the canary.");
  assert.equal(parsed.items[0].to, 6);
  assert.equal(parsed.isTodo, true);
});

test("a document with no task items is not a todo list", () => {
  assert.equal(parseTodo(doc("# Notes", "", "- a plain bullet", "- [ ]", "")).isTodo, false);
});

// A splice that rebuilt the bullet would turn an ordered or nested item into another list.
test("a state change keeps the item's indentation, bullet and note", () => {
  const [, merge, rollback] = parseTodo(TODO).items;
  assert.equal(setState(TODO, merge, "open"), TODO.replace("1. [x] Merge the branch — live as v2", "1. [ ] Merge the branch — live as v2"));
  assert.equal(setState(TODO, rollback, "open"), TODO.replace("   1) [-] Roll back", "   1) [ ] Roll back"));
});

test("a note is written after a spaced em dash, replaced, or dropped when empty", () => {
  const [apply, merge] = parseTodo(TODO).items;
  assert.equal(setState(TODO, apply, "done", "ran it"), TODO.replace("- [ ] Apply the migration", "- [x] Apply the migration — ran it"));
  assert.equal(setState(TODO, merge, "done", "v3 now"), TODO.replace("live as v2", "v3 now"));
  assert.equal(setState(TODO, merge, "skipped", ""), TODO.replace("1. [x] Merge the branch — live as v2", "1. [-] Merge the branch"));
});

// A note holding the separator would move the split, and the item would read back with other text.
test("a written note reads back as the same item and note", () => {
  const [apply] = parseTodo(TODO).items;
  const next = setState(TODO, apply, "done", "one — two\nthree");
  assert.ok(next);
  const [again] = parseTodo(next).items;
  assert.equal(again.text, "Apply the migration");
  assert.equal(again.note, "one – two three");
});

test("a splice refuses a line that no longer holds the item", () => {
  const [apply] = parseTodo(TODO).items;
  assert.equal(setState(TODO.replace("Apply the migration", "Apply both migrations"), apply, "done"), null);
  assert.equal(setState(TODO.replace("- [ ] Apply the migration\n", "\n- [ ] Apply the migration"), apply, "done"), null);
});

const OPEN = /** @type {const} */ ("open");
const DONE = /** @type {const} */ ("done");
const at = (section, text, where = "") => ({ section, text, where, check: "", run: "", prose: "", nth: 0, twins: 1 });

test("pending changes reattach by section, text and fields, and the rest detach", () => {
  const parsed = parseTodo(TODO);
  const [apply] = parsed.items;
  const kept = { key: todoKey(apply), section: apply.section, text: apply.text, was: OPEN, state: DONE, note: "" };
  const gone = { key: todoKey(at("Before merge", "Old text")), section: "Before merge", text: "Old text", was: OPEN, state: DONE, note: "" };
  const laid = reapply(parsed, new Map([[kept.key, kept], [gone.key, gone]]));
  assert.equal(laid.items[0].draft, kept);
  assert.equal(laid.items[1].draft, null);
  assert.deepEqual(laid.detached, [gone]);
});

// The same text under another section is another item, so it must not take the draft.
test("a key names the section as well as the text", () => {
  assert.notEqual(todoKey(at("A", "Ship")), todoKey(at("B", "Ship")));
});

// Catches a draft following its place among same-label items onto one bound for another repository.
test("a key tells same-label items apart by their fields, and by place only among exact twins", () => {
  const twins = doc("- [ ] Merge", "  - Where: api", "- [ ] Merge", "  - Where: web", "- [ ] Merge", "  - Where: web", "");
  const [api, web, again] = parseTodo(twins).items;
  assert.notEqual(todoKey(api), todoKey(web));
  assert.deepEqual([web.nth, web.twins, again.nth, again.twins], [0, 2, 1, 2]);
  const swapped = doc("- [ ] Merge", "  - Where: web", "- [ ] Merge", "  - Where: api", "");
  assert.equal(parseTodo(swapped).items.filter((item) => todoKey(item) === todoKey(api)).length, 1);
  assert.equal(parseTodo(swapped).items.some((item) => todoKey(item) === todoKey(web)), false);
});

// Catches a draft following its place among same-label items told apart only by their prose.
test("a key tells same-label items apart by their prose, whatever its spacing, and loses an item whose prose changed", () => {
  const [staging, production] = parseTodo(doc("- [ ] Rotate the key", "  Staging only.", "- [ ] Rotate the key", "  Production only.", "")).items;
  assert.notEqual(todoKey(staging), todoKey(production));
  assert.deepEqual([staging.twins, production.twins], [1, 1]);
  const swapped = parseTodo(doc("- [ ] Rotate the key", "  Production only.", "- [ ] Rotate the key", "    Staging   only.  ", "")).items;
  assert.deepEqual(swapped.map((item) => todoKey(item) === todoKey(staging)), [false, true]);
  const [edited] = parseTodo(doc("- [ ] Rotate the key", "  Staging and production.", "")).items;
  assert.notEqual(todoKey(edited), todoKey(staging));
});

// Catches a PR shown twice, a bare #n linked to a guessed repository, or a tracked PR missing its state.
test("each pull request an item names is one GitHub link, tracked or not, and Where keeps only the rest", () => {
  const pulls = [{ repo: "acme/api", number: 12, title: "API" }];
  const api = { repo: "acme/api", number: 12, url: "https://github.com/acme/api/pull/12", pull: pulls[0] };
  const web = { repo: "acme/web", number: 7, url: "https://github.com/acme/web/pull/7", pull: null };
  assert.deepEqual(pullRefs({ where: "https://github.com/acme/api/pull/12", text: "Merge acme/api#12 then acme/web#7" }, pulls), {
    refs: [api, web],
    where: "",
  });
  assert.deepEqual(pullRefs({ where: "acme/web#7 (staging)", text: "Merge #12" }, pulls), { refs: [web], where: "(staging)" });
  assert.deepEqual(pullRefs({ where: "Phase 3 (acme/web#7)", text: "Merge" }, pulls), { refs: [web], where: "Phase 3" });
  assert.deepEqual(pullRefs({ where: "enclave · production", text: "Merge" }, null), { refs: [], where: "enclave · production" });
});

// Catches a Check sentence that opens and closes with code being offered as one broken command.
test("a lone code span is a command, a bare Run value is one too, and anything holding code among prose is not", () => {
  assert.equal(command("run", "`make migrate`"), "make migrate");
  assert.equal(command("check", "``a` b``"), "a` b");
  assert.equal(command("run", "make migrate"), "make migrate");
  assert.equal(command("check", "the post has a link"), null);
  assert.equal(command("check", "`kubectl get pods` shows `Running`"), null);
  assert.equal(command("run", "`make a` then `make b`"), null);
  assert.equal(command("check", "# `heading`"), null);
});

// Catches a table under an item flattened into one line per row, or cut off where a field sits beside it.
test("prose under an item keeps its blank lines and table, dedented, without its fields or nested todos", () => {
  const parsed = parseTodo(
    doc(
      "## Deploy",
      "- [ ] Set the `AUTH_*` deploy secrets",
      "  - Check: the new pod starts.",
      "",
      "  | Variable | staging |",
      "  |---|---|",
      "  | `AUTH_ISSUER` | `staging.lykon.io` |",
      "",
      "  - [ ] Rotate the old key",
      "    Before the cutover.",
      "  ```sh",
      "  make secrets",
      "  ```",
      "- [ ] Next item",
      "",
    ),
  );
  const [secrets, rotate, next] = parsed.items;
  assert.equal(secrets.text, "Set the `AUTH_*` deploy secrets");
  assert.equal(secrets.check, "the new pod starts.");
  assert.equal(
    secrets.prose,
    doc("| Variable | staging |", "|---|---|", "| `AUTH_ISSUER` | `staging.lykon.io` |", "", "```sh", "make secrets", "```"),
  );
  assert.equal(rotate.prose, "Before the cutover.");
  assert.equal(next.line, 14);
  assert.equal(next.prose, "");
  assert.equal(parseTodo(doc("- [ ] Deploy", "  Wait for the canary.", "", "  Then watch the logs.", "")).items[0].prose, "Wait for the canary.\n\nThen watch the logs.");
});

// Items sharing a section and text once shared a key, so ticking the second wrote the first.
test("ticking the second of two items with the same text writes the second line", () => {
  const text = doc("## Deploy", "- [ ] Restart the worker", "  - Where: eu", "- [ ] Restart the worker", "  - Where: us", "");
  const second = parseTodo(text).items[1];
  assert.equal(second.where, "us");
  const draft = { key: todoKey(second), section: second.section, text: second.text, was: OPEN, state: DONE };
  assert.equal(spliceDraft(text, draft), text.replace("- [ ] Restart the worker\n  - Where: us", "- [x] Restart the worker\n  - Where: us"));
});

// A tick saved after the agent wrote a note must not wipe that note.
test("a tick with no typed note keeps the note on disk, and a typed one replaces it", () => {
  const [merge] = parseTodo(doc("- [ ] Merge", "")).items;
  const tick = { key: todoKey(merge), section: merge.section, text: merge.text, was: OPEN, state: DONE };
  const agent = doc("- [x] Merge — live as v2.94.0", "");
  assert.equal(spliceDraft(agent, tick), agent);
  assert.equal(spliceDraft(agent, { ...tick, note: "" }), doc("- [x] Merge", ""));
  assert.equal(spliceDraft(agent, { ...tick, note: "shipped" }), doc("- [x] Merge — shipped", ""));
});

// Catches a note-only draft writing back the box it was typed against, reopening what the agent ticked.
test("a note with no box of its own keeps the box on disk", () => {
  const [merge] = parseTodo(doc("- [ ] Merge", "")).items;
  const note = { key: todoKey(merge), section: merge.section, text: merge.text, was: OPEN, note: "shipped" };
  assert.equal(spliceDraft(doc("- [x] Merge", ""), note), doc("- [x] Merge — shipped", ""));
});
