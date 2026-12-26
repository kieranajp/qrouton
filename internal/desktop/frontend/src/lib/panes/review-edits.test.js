import { readFileSync } from "node:fs";
import assert from "node:assert/strict";
import { test } from "node:test";
import { parseSpec, spliceAnswer } from "./spec.js";
import { parseAudit, spliceTriage } from "./audit.js";
import { parseTodo, setState } from "./todo.js";

const cases = JSON.parse(readFileSync(new URL("../../../../../markdown/testdata/review-edits.json", import.meta.url), "utf8"));

for (const { name, kind, before, after, choice, note, index } of cases) {
  for (const newline of ["\n", "\r\n"]) {
    test(`${kind} ${newline === "\n" ? "LF" : "CRLF"} ${name}`, () => {
      const source = before.replaceAll("\n", newline);
      const expected = after.replaceAll("\n", newline);
      if (kind === "SPEC") {
        const updated = spliceAnswer(source, parseSpec(source).open[index], { letter: choice, note });
        assert.equal(updated, expected);
        const saved = parseSpec(updated).open[index].answer;
        assert.deepEqual([saved?.letter, saved?.note], [choice, note]);
      } else if (kind === "AUDIT") {
        const updated = spliceTriage(source, parseAudit(source, ["Evidence"]).findings[index], { choice, note });
        assert.equal(updated, expected);
        const finding = parseAudit(updated, ["Evidence"]).findings[index];
        assert.match(finding.fields.evidence, /^intact\n/);
        assert.deepEqual([finding.triage?.choice, finding.triage?.note], [choice, note]);
      } else {
        assert.equal(kind, "TODO");
        const updated = setState(source, parseTodo(source).items[index], choice, note);
        assert.equal(updated, expected);
        assert.ok(updated);
        const saved = parseTodo(updated).items[index];
        assert.deepEqual([saved.state, saved.note], [choice, note]);
      }
    });
  }
}
