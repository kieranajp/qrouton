import assert from "node:assert/strict";
import test from "node:test";
import { summaryFacts } from "../session/rail.js";
import { todoButtons } from "./todos.js";

const doc = (title, open, path = `thoughts/shared/todos/${title}.md`) => ({ path, title, open });

// Catches a button per open item instead of per document, or documents reordered.
test("one button per document, in the order given", () => {
  const buttons = todoButtons([doc("Rollout", 3), doc("Keys", 1)]);
  assert.deepEqual(buttons.map((button) => button.title), ["Rollout", "Keys"]);
  assert.deepEqual(buttons.map((button) => button.path), ["thoughts/shared/todos/Rollout.md", "thoughts/shared/todos/Keys.md"]);
});

// Catches the count drifting from the rail's number, icon or wording, or a zero count drawn.
test("the count is the rail's todo fact and is absent when nothing is open", () => {
  const todos = todoButtons([doc("A", 1), doc("B", 2), doc("C", 0)]).map((button) => button.todos);
  assert.deepEqual(todos, [
    summaryFacts({ running: false }, 0, "", { open: 1 }).find((f) => f.kind === "todos"),
    summaryFacts({ running: false }, 0, "", { open: 2 }).find((f) => f.kind === "todos"),
    null,
  ]);
  assert.deepEqual(todos[1], { kind: "todos", label: "2 todos", count: 2, icon: "clipboard" });
});

// Catches the row drawing for a session that reports no documents.
test("no documents, or none reported, make no buttons", () => {
  assert.deepEqual(todoButtons([]), []);
  assert.deepEqual(todoButtons(undefined), []);
});
