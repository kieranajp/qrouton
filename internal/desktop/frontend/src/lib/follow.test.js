import assert from "node:assert/strict";
import test from "node:test";
import { followWith } from "./follow.js";

function harness(options = {}) {
  const listeners = new Set();
  const applied = [];
  let answer;
  const subscribe = (_event, fn) => {
    listeners.add(fn);
    return () => listeners.delete(fn);
  };
  const snapshot = () => new Promise((resolve) => (answer = resolve));
  const control = followWith(subscribe, "follow:test", snapshot, (value) => applied.push(value ?? null), options);
  return {
    applied,
    emit: (data) => listeners.forEach((fn) => fn({ data })),
    answer: (value) => answer(value),
    stop: () => control.stop(),
    refresh: () => control.refresh(),
    flush: () => new Promise((resolve) => setImmediate(resolve)),
  };
}

test("an event before the snapshot answers wins", async () => {
  const h = harness();
  h.emit({ value: "live" });
  h.answer({ ok: true, value: { value: "stale" } });
  await h.flush();
  assert.deepEqual(h.applied, [{ value: "live" }]);
});

test("a failed snapshot applies nothing known", async () => {
  const h = harness();
  h.answer({ ok: false, error: new Error("gone") });
  await h.flush();
  assert.deepEqual(h.applied, [null]);
});

test("accepts filters the events that apply", async () => {
  const h = harness({ accepts: (data) => data?.only === "mine" });
  h.emit({ only: "theirs" });
  h.answer({ ok: true, value: { only: "snapshot" } });
  await h.flush();
  assert.deepEqual(h.applied, [{ only: "snapshot" }]);
  h.emit({ only: "mine" });
  assert.deepEqual(h.applied, [{ only: "snapshot" }, { only: "mine" }]);
});

test("nothing applies after stop", async () => {
  const h = harness();
  h.stop();
  h.emit({ value: "late" });
  h.answer({ ok: true, value: { value: "later" } });
  await h.flush();
  assert.deepEqual(h.applied, []);
});

test("settle hears whether an event beat each snapshot", async () => {
  const settled = [];
  const h = harness({ settle: (answer, live) => settled.push({ settled: answer.value, live }) });
  h.answer({ ok: true, value: "first" });
  await h.flush();
  assert.deepEqual(settled, [{ settled: "first", live: false }]);

  h.refresh();
  h.emit("event");
  h.answer({ ok: true, value: "second" });
  await h.flush();
  assert.deepEqual(h.applied, ["event"]);
  assert.deepEqual(settled, [
    { settled: "first", live: false },
    { settled: "second", live: true },
  ]);
});
