import assert from "node:assert/strict";
import test from "node:test";
import { briefMeta } from "./brief.js";

const now = Date.parse("2026-10-11T15:00:00Z");

test("a brief keeps its lines and says how old it is", () => {
  assert.deepEqual(briefMeta({ plainText: false, text: "Plan written.\nWaiting on approval.\n", at: "2026-10-11T14:56:00Z" }, now), {
    text: "Plan written.\nWaiting on approval.",
    meta: "4m ago",
  });
});

test("a brief written this minute reads now, without ago", () => {
  assert.equal(briefMeta({ plainText: false, text: "Plan written.", at: "2026-10-11T14:59:40Z" }, now)?.meta, "just now");
});

test("no brief, or a blank one, shows nothing", () => {
  assert.equal(briefMeta(undefined, now), null);
  assert.equal(briefMeta({ plainText: false, text: "", at: "" }, now), null);
  assert.equal(briefMeta({ plainText: false, text: " \n ", at: "2026-10-11T14:56:00Z" }, now), null);
});
