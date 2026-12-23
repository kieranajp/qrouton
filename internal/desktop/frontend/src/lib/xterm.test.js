import assert from "node:assert/strict";
import test from "node:test";
import { TERMINAL_ACK_BYTES as STEP } from "./bridge/generated.js";
import { terminalSize } from "./scale.js";
import { createTerminalPainter, encode } from "./terminal-painter.js";

const key = (kind, id) => [kind, id.prefix ?? "", id.intermediates ?? "", id.final].join(":");

function terminalDouble() {
  const handlers = new Map();
  const writes = [];
  const disposed = [];
  const register = (kind, id, callback) => {
    const idKey = key(kind, id);
    handlers.set(idKey, callback);
    return {
      dispose() {
        disposed.push(idKey);
        handlers.delete(idKey);
      },
    };
  };
  return {
    parser: {
      registerCsiHandler: (id, callback) => register("csi", id, callback),
      registerDcsHandler: (id, callback) => register("dcs", id, callback),
      // An OSC is identified by a number rather than a prefix/final pair, so it
      // borrows the final slot to share one key.
      registerOscHandler: (identifier, callback) => register("osc", { final: String(identifier) }, callback),
    },
    write(data, callback) {
      writes.push({ data, callback });
    },
    handlers,
    writes,
    disposed,
  };
}

function pendingTerminal() {
  const term = terminalDouble();
  term.complete = () => {
    const write = term.writes.find(({ callback }) => callback);
    assert.ok(write, "expected a pending write callback");
    const callback = write.callback;
    write.callback = undefined;
    callback();
  };
  return term;
}

const text = (data) => typeof data === "string" ? data : new TextDecoder().decode(data);
const handler = (term, kind, id) => term.handlers.get(key(kind, id));

test("the painter serializes live and replay chunks by write completion", () => {
  const term = pendingTerminal();
  const painter = createTerminalPainter(term, async () => {});
  const decrqss = handler(term, "dcs", { intermediates: "$", final: "q" });

  painter.paint({ encoded: encode("live-1") });
  painter.paint({ encoded: encode("replay-1"), replay: true });
  painter.paint({ encoded: encode("live-2") });
  painter.paint({ encoded: encode("replay-2"), replay: true });

  assert.deepEqual(term.writes.map(({ data }) => text(data)), ["live-1"]);
  assert.equal(decrqss("m", []), false);

  term.complete();
  assert.deepEqual(term.writes.map(({ data }) => text(data)), ["live-1", "\x1bc"]);
  assert.equal(decrqss("m", []), true);

  term.complete();
  assert.deepEqual(term.writes.map(({ data }) => text(data)), ["live-1", "\x1bc", "replay-1"]);
  assert.equal(decrqss("m", []), true);

  term.complete();
  assert.deepEqual(term.writes.map(({ data }) => text(data)), ["live-1", "\x1bc", "replay-1", "live-2"]);
  assert.equal(decrqss("m", []), false);

  term.complete();
  assert.deepEqual(term.writes.map(({ data }) => text(data)), ["live-1", "\x1bc", "replay-1", "live-2", "\x1bc"]);
  assert.equal(decrqss("m", []), true);

  term.complete();
  term.complete();
  assert.deepEqual(term.writes.map(({ data }) => text(data)), ["live-1", "\x1bc", "replay-1", "live-2", "\x1bc", "replay-2"]);
  assert.equal(decrqss("m", []), false);
});

test("the replay guards consume only xterm response requests", () => {
  const term = pendingTerminal();
  const painter = createTerminalPainter(term, async () => {});
  painter.paint({ encoded: encode("retained"), replay: true });

  const cases = [
    [{ final: "c" }, [0], true],
    [{ final: "c" }, [1], false],
    [{ prefix: ">", final: "c" }, [0], true],
    [{ prefix: ">", final: "c" }, [1], false],
    [{ intermediates: "$", final: "p" }, [4], true],
    [{ prefix: "?", intermediates: "$", final: "p" }, [2004], true],
    [{ final: "n" }, [5], true],
    [{ final: "n" }, [6], true],
    [{ final: "n" }, [7], false],
    [{ prefix: "?", final: "n" }, [6], true],
    [{ prefix: "?", final: "n" }, [5], false],
    [{ final: "t" }, [18], true],
    [{ final: "t" }, [14, 2], false],
    [{ final: "t" }, [8, 30, 100], false],
  ];
  for (const [id, params, expected] of cases) {
    assert.equal(handler(term, "csi", id)(params), expected, JSON.stringify({ id, params }));
  }
  assert.equal(handler(term, "dcs", { intermediates: "$", final: "q" })("m", []), true);
  assert.equal(handler(term, "osc", { final: "11" })("?"), true);
  assert.equal(handler(term, "osc", { final: "11" })("#123456"), false);
  assert.equal(handler(term, "osc", { final: "11" })("?;?"), false);

  term.complete();
  term.complete();
  for (const [id, params] of cases) {
    assert.equal(handler(term, "csi", id)(params), false, JSON.stringify({ id, params }));
  }
  assert.equal(handler(term, "dcs", { intermediates: "$", final: "q" })("m", []), false);
  assert.equal(handler(term, "osc", { final: "11" })("?"), false);
  painter.dispose();
});

test("a first replay answers queries as if live, a later one does not", () => {
  const term = pendingTerminal();
  const painter = createTerminalPainter(term, async () => {});
  const cursorReport = () => handler(term, "csi", { final: "n" })([6]);

  painter.paint({ encoded: encode("first"), replay: true, first: true });
  assert.equal(cursorReport(), false);
  term.complete();
  assert.equal(cursorReport(), false);
  term.complete();

  painter.paint({ encoded: encode("again"), replay: true });
  assert.equal(cursorReport(), true);
  term.complete();
  term.complete();
  assert.equal(cursorReport(), false);
  painter.dispose();
});

test("live completion waits for final bytes and duplicate exit events add no footer", () => {
  const term = pendingTerminal();
  const painter = createTerminalPainter(term, async () => {});

  painter.paint({ encoded: encode("final marker") });
  painter.complete(0);
  painter.complete(0);
  assert.deepEqual(term.writes.map(({ data }) => text(data)), ["final marker"]);

  term.complete();
  assert.deepEqual(term.writes.map(({ data }) => text(data)), ["final marker", "\r\n\x1b[2m[exited with status 0]\x1b[0m\r\n"]);
  painter.paint({ encoded: encode("after") });
  assert.equal(term.writes.length, 2);
  term.complete();
  assert.equal(text(term.writes[2].data), "after");
  term.complete();
  painter.dispose();
});

test("completed replays restore one footer after bytes, including exit zero", () => {
  for (const code of [0, 3]) {
    const term = pendingTerminal();
    const painter = createTerminalPainter(term, async () => {});
    const footer = "\r\n\x1b[2m[exited with status " + code + "]\x1b[0m\r\n";

    painter.paint({ encoded: encode("final marker"), replay: true, exit_code: code });
    assert.deepEqual(term.writes.map(({ data }) => text(data)), ["\x1bc"]);
    term.complete();
    assert.deepEqual(term.writes.map(({ data }) => text(data)), ["\x1bc", "final marker"]);
    term.complete();
    assert.deepEqual(term.writes.map(({ data }) => text(data)), ["\x1bc", "final marker", footer]);
    term.complete();
    painter.complete(code);
    assert.equal(term.writes.length, 3);

    painter.paint({ encoded: encode("final marker"), replay: true, exit_code: code });
    term.complete();
    term.complete();
    term.complete();
    assert.deepEqual(term.writes.map(({ data }) => text(data)), ["\x1bc", "final marker", footer, "\x1bc", "final marker", footer]);
    painter.dispose();
  }
});

test("disposal prevents queued completion and makes its active callback inert", () => {
  for (const duringFooter of [false, true]) {
    const term = pendingTerminal();
    const painter = createTerminalPainter(term, async () => {});
    painter.paint({ encoded: encode("final marker") });
    painter.complete(3);
    painter.paint({ encoded: encode("queued") });
    if (duringFooter) term.complete();
    const writes = term.writes.length;

    painter.dispose();
    term.complete();
    painter.complete(3);
    assert.equal(term.writes.length, writes);
    assert.equal(term.handlers.size, 0);
  }
});

test("disposing clears queued output and makes write callbacks inert", () => {
  const term = pendingTerminal();
  const painter = createTerminalPainter(term, async () => {});

  painter.paint({ encoded: encode("retained"), replay: true });
  painter.paint({ encoded: encode("queued") });
  painter.dispose();
  term.complete();
  painter.paint({ encoded: encode("ignored") });

  assert.deepEqual(term.writes.map(({ data }) => text(data)), ["\x1bc"]);
  assert.equal(term.handlers.size, 0);
  assert.equal(term.disposed.length, 9);
});

// drainAll finishes every pending write, including those each one starts.
const drainAll = (term) => {
  while (term.writes.some(({ callback }) => callback)) term.complete();
};
const settle = () => new Promise((resolve) => setTimeout(resolve));

function ackingPainter() {
  const term = pendingTerminal();
  const acks = [];
  const answers = [];
  const painter = createTerminalPainter(term, (lifetime, offset) => {
    acks.push([lifetime, offset]);
    return new Promise((resolve) => answers.push(resolve));
  });
  const paint = (offset, size, rest = {}) =>
    painter.paint({ encoded: encode("x".repeat(size)), offset: String(offset), lifetime: "life", ...rest });
  return { term, painter, acks, answers, paint };
}

test("output is acknowledged once per step, only when parsed and one call at a time", async () => {
  const { term, acks, answers, paint } = ackingPainter();
  paint(0, STEP);
  paint(STEP, 3 * STEP);
  for (let left = STEP - 16384; left > 0; left -= 16384) term.complete();
  assert.deepEqual(acks, []);
  term.complete();
  assert.deepEqual(acks, [["life", STEP]]);
  drainAll(term);
  assert.equal(acks.length, 1);
  answers.shift()({ ok: false });
  await settle();
  assert.deepEqual(acks, [["life", STEP], ["life", 4 * STEP]]);
  answers.shift()({ ok: true });
  await settle();
  assert.equal(acks.length, 2);
});

test("an empty chunk is answered with the position even while a call is in flight", () => {
  const { term, acks, paint } = ackingPainter();
  paint(0, STEP);
  paint(STEP, 10);
  paint(STEP + 10, 0);
  drainAll(term);
  assert.deepEqual(acks, [["life", STEP], ["life", STEP + 10]]);
});

test("a message of the page's own moves no position and asks for no answer", () => {
  const { term, acks, painter, paint } = ackingPainter();
  paint(1000, STEP - 1);
  painter.paint({ encoded: encode("could not start") });
  painter.paint({ encoded: "" });
  paint(1000 + STEP - 1, 1);
  drainAll(term);
  assert.deepEqual(acks, [["life", 1000 + STEP]]);
});

test("a replay counts from where it starts, though the page had drawn past it", () => {
  const { term, acks, paint, answers } = ackingPainter();
  paint(0, 100, { replay: true });
  paint(5 * STEP, 10, { reset: true });
  drainAll(term);
  assert.deepEqual(acks, [["life", 5 * STEP + 10]]);
  answers.shift()();
  return settle().then(() => {
    paint(STEP, STEP, { replay: true });
    drainAll(term);
    assert.deepEqual(acks.slice(1), [["life", 2 * STEP]]);
  });
});

test("a jump cancels the cut sequence without resetting the terminal", () => {
  const { term, paint } = ackingPainter();
  paint(0, 1);
  paint(500, 1, { reset: true });
  drainAll(term);
  assert.deepEqual(term.writes.map(({ data }) => text(data)), ["x", "\x18\x1b[m", "x"]);
});

test("a sliced replay stays guarded to its last slice, then draws its footer", () => {
  const { term, paint } = ackingPainter();
  const guarded = () => handler(term, "csi", { final: "n" })([6]);
  paint(0, 40000, { replay: true, exit_code: 0 });
  const sizes = [];
  while (term.writes.some(({ callback }) => callback)) {
    const { data } = term.writes.at(-1);
    sizes.push(data.length);
    assert.equal(guarded(), !text(data).includes("exited"));
    term.complete();
  }
  assert.deepEqual(sizes.slice(0, 4), [2, 16384, 16384, 7232]);
  assert.equal(sizes.length, 5);
});

test("a disposed painter acknowledges nothing", async () => {
  const { term, painter, acks, answers, paint } = ackingPainter();
  paint(0, 2 * STEP);
  while (acks.length === 0) term.complete();
  drainAll(term);
  painter.dispose();
  answers.shift()({ ok: true });
  await settle();
  assert.equal(acks.length, 1);
  const late = ackingPainter();
  late.paint(0, STEP);
  late.painter.dispose();
  drainAll(late.term);
  assert.deepEqual(late.acks, []);
});

test("the terminal font takes each scale step to the half pixel", () => {
  const steps = [80, 90, 100, 110, 120, 130, 140, 150].map((percent) => terminalSize(13, percent));
  assert.deepEqual(steps, [10.5, 11.5, 13, 14.5, 15.5, 17, 18, 19.5]);
});
