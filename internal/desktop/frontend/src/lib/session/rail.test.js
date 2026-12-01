import assert from "node:assert/strict";
import test from "node:test";
import { docsLabel, repositoryLine, rowLabel, summaryFacts } from "./rail.js";

test("summary facts preserve attention, agent, and document order", () => {
  const facts = summaryFacts(
    { attention: "unread", active: 3, coverage: "full", running: true },
    2,
  );
  assert.deepEqual(facts, [
    { kind: "unread", label: "Unread", mark: "dot" },
    { kind: "agents", label: "", active: true },
    { kind: "subagents", label: "2 subagents", count: 2, icon: "agent" },
    { kind: "docs", label: "2 docs", count: 2, icon: "document" },
  ]);
  assert.equal(rowLabel("Checkout", [{ name: "acme/web" }], facts),
    "Checkout · acme/web · Unread · 2 subagents · 2 docs");
});

test("unsupported attention stays quiet while root activity remains explicit", () => {
  assert.deepEqual(
    summaryFacts({ attention: "unknown", active: 1, coverage: "root", running: true }),
    [{ kind: "agents", label: "Root active", active: true }],
  );
});

test("a session that is not running states how long it has been idle", () => {
  assert.deepEqual(summaryFacts({ running: false }, 0, "3d"), [
    { kind: "agents", label: "Idle · 3d" },
  ]);
  assert.deepEqual(summaryFacts({ running: false }), [{ kind: "agents", label: "Idle" }]);
});

test("a running session with unreadable coverage claims nothing about it", () => {
  assert.deepEqual(summaryFacts({ attention: "mystery", coverage: "mystery", running: true }), []);
});

test("one repository is named and the rest are counted", () => {
  assert.deepEqual(repositoryLine([{ name: "lifesum/lsx" }]), {
    name: "lifesum/lsx",
    extra: "",
  });
  assert.deepEqual(
    repositoryLine([{ name: "lifesum/gympass-users" }, { name: "lifesum/lsx" }]),
    { name: "lifesum/gympass-users", extra: "+1" },
  );
  assert.deepEqual(repositoryLine([]), { name: "No editing repositories", extra: "" });
});

test("a row's headline names the root's state, and its live agents", () => {
  const running = { running: true, coverage: "full", attention: "none" };
  assert.deepEqual(summaryFacts({ ...running, state: "working", active: 3, tool: "Bash" }), [
    { kind: "agents", label: "Working", active: true },
    { kind: "subagents", label: "2 subagents", count: 2, icon: "agent" },
  ]);
  assert.deepEqual(summaryFacts({ ...running, state: "working", active: 1 }), [
    { kind: "agents", label: "Thinking", active: true },
  ]);
  assert.deepEqual(summaryFacts({ ...running, state: "waiting_agents", active: 2 }), [
    { kind: "agents", label: "", active: true },
    { kind: "subagents", label: "1 subagent", count: 1, icon: "agent" },
  ]);
  assert.deepEqual(summaryFacts({ ...running, state: "waiting_agents", active: 3 }), [
    { kind: "agents", label: "", active: true },
    { kind: "subagents", label: "2 subagents", count: 2, icon: "agent" },
  ]);
  assert.deepEqual(summaryFacts({ running: true, coverage: "root", state: "waiting_agents", active: 3 }), [
    { kind: "agents", label: "Waiting on agents", active: true },
  ]);
  assert.deepEqual(summaryFacts({ ...running, state: "your_turn", active: 1, attention: "unread" }), [
    { kind: "unread", label: "Unread", mark: "dot" },
    { kind: "agents", label: "Your turn", active: false },
  ]);
  assert.deepEqual(summaryFacts({ running: true, coverage: "root", state: "idle", active: 1 }), [
    { kind: "agents", label: "Idle", active: false },
  ]);
});

test("needs you is an alert mark whose title carries the reason", () => {
  assert.deepEqual(
    summaryFacts({ running: true, coverage: "full", attention: "unread", state: "needs_you", reason: "Which branch?", active: 1 }),
    [{ kind: "attention", label: "Needs you", mark: "alert", title: "Needs you: Which branch?" }],
  );
});

test("a runner without tool hooks reads working, never thinking", () => {
  assert.deepEqual(summaryFacts({ running: true, coverage: "full", attention: "unknown", state: "working", active: 2, tools: false }), [
    { kind: "agents", label: "Working", active: true },
    { kind: "subagents", label: "1 subagent", count: 1, icon: "agent" },
  ]);
});

test("a busy row carries its live stage on the agents fact", () => {
  assert.deepEqual(
    summaryFacts({ running: true, state: "working", active: 1, coverage: "full", stage: "plan" }),
    [{ kind: "agents", label: "Thinking", active: true, stage: "plan" }],
  );
});

test("a busy row with no stage carries none", () => {
  const [fact] = summaryFacts({ running: true, state: "working", active: 1, coverage: "full" });
  assert.equal("stage" in fact, false);
});

test("rows that are not busy drop a stage they were given", () => {
  for (const summary of [
    { running: true, state: "needs_you", stage: "plan" },
    { running: false, stage: "plan" },
  ]) {
    for (const fact of summaryFacts(summary)) assert.equal("stage" in fact, false);
  }
});

// Catches the todo fact going missing, or sitting before the docs.
test("open todos sit after the docs", () => {
  assert.deepEqual(summaryFacts({ running: false }, 2, "", { open: 3 }), [
    { kind: "agents", label: "Idle" },
    { kind: "docs", label: "2 docs", count: 2, icon: "document" },
    { kind: "todos", label: "3 todos", count: 3, icon: "clipboard" },
  ]);
  assert.deepEqual(summaryFacts({ running: false }, 0, "", { open: 1 }), [
    { kind: "agents", label: "Idle" },
    { kind: "todos", label: "1 todo", count: 1, icon: "clipboard" },
  ]);
});

// Catches a fact for a session whose todos are all done, or a row without todos throwing.
test("a session with no open todos, or none reported, has no todo fact", () => {
  assert.deepEqual(summaryFacts({ running: false }, 0, "", { open: 0 }), [{ kind: "agents", label: "Idle" }]);
  assert.deepEqual(summaryFacts({ running: false }, 0, ""), [{ kind: "agents", label: "Idle" }]);
});

// Catches the label regressing to "new docs", the singular breaking, or a
// zero count drawing a fact.
test("the document count reads 'N docs', singular for one, and hides at zero", () => {
  assert.equal(docsLabel(1), "1 doc");
  assert.equal(docsLabel(12), "12 docs");
  assert.deepEqual(summaryFacts({}, 1).filter((fact) => fact.kind === "docs"), [{ kind: "docs", label: "1 doc", count: 1, icon: "document" }]);
  assert.equal(summaryFacts({}, 0).some((fact) => fact.kind === "docs"), false);
});

// Catches the count flipping between subagents and all active agents depending on whether the root state is known.
test("the agent count is subagents only, whether or not the root state is known, and hides at zero", () => {
  const count = (summary) => summaryFacts({ running: true, coverage: "full", ...summary }).find((f) => f.kind === "subagents");
  assert.equal(count({ state: "working", active: 3 })?.count, 2);
  assert.equal(count({ active: 3 })?.count, 2);
  assert.equal(count({ active: 3 })?.label, "2 subagents");
  assert.equal(count({ active: 2 })?.label, "1 subagent");
  assert.equal(count({ state: "working", active: 1 }), undefined);
  assert.equal(count({ active: 1 }), undefined);
  assert.equal(count({ active: 0 }), undefined);
});
