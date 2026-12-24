import { TERMINAL_ACK_BYTES } from "./bridge/generated.js";

const encoder = new TextEncoder();
const CHUNK = 0x8000;

// String.fromCharCode(...bytes) spreads the array as call arguments, which
// throws past ~128KB; chunking keeps every paste size working.
export const toBinary = (text) => {
  const bytes = encoder.encode(text);
  let binary = "";
  for (let i = 0; i < bytes.length; i += CHUNK) {
    binary += String.fromCharCode(...bytes.subarray(i, i + CHUNK));
  }
  return binary;
};

export const encode = (text) => btoa(toBinary(text));

export function decode(encoded) {
  const raw = atob(encoded);
  const buffer = new Uint8Array(raw.length);
  for (let i = 0; i < raw.length; i++) buffer[i] = raw.charCodeAt(i);
  return buffer;
}

const WINDOW_REPORTS = new Set([11, 13, 14, 15, 16, 18, 19, 20, 21]);

const first = (params) => params[0] ?? 0;
const reportsWindowState = (params) =>
  WINDOW_REPORTS.has(first(params)) && !(first(params) === 14 && params[1] === 2);

// Slices let xterm yield to the other terminals between parses.
const SLICE = 16 * 1024;
// CAN abandons a sequence the skipped bytes cut short. Modes stay as they are.
const JUMP = "\x18\x1b[m";

/** @param {any} term @param {(lifetime: string, offset: number) => Promise<unknown>} ack never rejects
 * @param {{sized: (change: any) => void, replay: (on: boolean, first: boolean) => void}} [view] */
export function createTerminalPainter(term, ack, view = { sized: () => {}, replay: () => {} }) {
  let replaying = false;
  let writing = false;
  let live = true;
  let completed = false;
  let lifetime = "";
  let position = 0;
  let acked = 0;
  let acking = 0;
  const queue = [];
  const guards = [
    term.parser.registerCsiHandler({ final: "c" }, (params) => replaying && first(params) === 0),
    term.parser.registerCsiHandler({ prefix: ">", final: "c" }, (params) => replaying && first(params) === 0),
    term.parser.registerCsiHandler({ intermediates: "$", final: "p" }, () => replaying),
    term.parser.registerCsiHandler({ prefix: "?", intermediates: "$", final: "p" }, () => replaying),
    term.parser.registerCsiHandler({ final: "n" }, (params) => replaying && [5, 6].includes(first(params))),
    term.parser.registerCsiHandler({ prefix: "?", final: "n" }, (params) => replaying && first(params) === 6),
    term.parser.registerCsiHandler({ final: "t" }, (params) => replaying && reportsWindowState(params)),
    term.parser.registerDcsHandler({ intermediates: "$", final: "q" }, () => replaying),
    // A lone "?" is the background query; any other payload sets the colour, and
    // a multi-parameter form is left to xterm so its replies stay correct.
    term.parser.registerOscHandler(11, (data) => replaying && data === "?"),
  ];

  const finish = () => {
    if (!live) return;
    writing = false;
    next();
  };

  const complete = (code) => {
    if (completed) return finish();
    completed = true;
    term.write("\r\n\x1b[2m[exited with status " + code + "]\x1b[0m\r\n", finish);
  };

  const sendAck = () => {
    acked = position;
    acking++;
    ack(lifetime, position).then(() => {
      acking--;
      ackIfDue();
    });
  };

  const ackIfDue = () => {
    if (live && acking === 0 && position - acked >= TERMINAL_ACK_BYTES) sendAck();
  };

  const draw = (chunk, done) => {
    const bytes = decode(chunk.encoded);
    // The offset is a uint64, which protojson writes as a string.
    const start = chunk.offset === undefined ? undefined : Number(chunk.offset);
    if (start !== undefined) {
      if (chunk.replay || chunk.lifetime !== lifetime) acked = start;
      lifetime = chunk.lifetime;
      position = start;
    }
    const sizes = [...(chunk.sizes ?? [])];
    const until = () => (sizes.length > 0 ? Number(sizes[0].offset) - (start ?? 0) : Infinity);
    const slice = (from) => {
      if (!live) return;
      while (until() <= from) view.sized(sizes.shift());
      if (from >= bytes.length) return done();
      const part = bytes.subarray(from, Math.min(from + SLICE, until()));
      term.write(part, () => {
        if (!live) return;
        if (start !== undefined) {
          position = start + from + part.length;
          ackIfDue();
        }
        slice(from + part.length);
      });
    };
    slice(0);
  };

  const next = () => {
    if (!live || writing || queue.length === 0) return;
    writing = true;
    const chunk = queue.shift();
    if (typeof chunk.complete === "number") return complete(chunk.complete);
    if (chunk.run) {
      chunk.run();
      return finish();
    }
    if (!chunk.replay) {
      if (chunk.reset) term.write(JUMP);
      draw(chunk, () => {
        if (chunk.encoded === "" && chunk.offset !== undefined) sendAck();
        finish();
      });
      return;
    }

    completed = false;
    replaying = !chunk.first;
    view.replay(true, !!chunk.first);
    term.write("\x1bc", () => {
      if (!live) return;
      draw(chunk, () => {
        replaying = false;
        view.replay(false, false);
        if (typeof chunk.exit_code === "number") complete(chunk.exit_code);
        else finish();
      });
    });
  };

  return {
    paint(chunk) {
      if (!live) return;
      queue.push(chunk);
      next();
    },
    complete(code) {
      if (!live) return;
      queue.push({ complete: code });
      next();
    },
    /** Runs once everything before it is drawn. */
    after(run) {
      if (!live) return;
      queue.push({ run });
      next();
    },
    dispose() {
      if (!live) return;
      live = false;
      replaying = false;
      queue.length = 0;
      for (const guard of guards) guard.dispose();
    },
  };
}
