import { toBinary } from "./terminal-painter.js";

const FOCUS_IN = "\x1b[I";
// A hand shakes this much within one click.
const CLICK_PX = 4;

const MOUSE = new Set(["mousedown", "mouseup", "mousemove", "wheel"]);
const FOCUS = new Set(["focus", "focusin", "blur", "focusout"]);
const during = (events) => events.has(window.event?.type ?? "");
const fromMouse = () => during(MOUSE);

/** A reply is live when the user caused it now, rather than output being drawn.
 * @typedef {{write: (binary: string) => void, reply: (binary: string, live: boolean) => void, take: () => void, held: () => boolean}} Input */

/** Sorts the user's input from the terminal's own replies. xterm counts mouse reports, and the wheel, as input.
 * @param {any} term @param {HTMLElement} host @param {Input} to */
export function sortInput(term, host, { write, reply, take, held }) {
  let typed = false;
  /** @type {{x: number, y: number} | undefined} */
  let taking;
  const answer = (binary) => {
    // The click that takes a terminal is not also a click in its program.
    if (!(taking && fromMouse())) reply(binary, fromMouse() || during(FOCUS));
  };
  const listening = [
    term._core.coreService.onUserInput(() => (typed = true)),
    term.onData((data) => {
      const input = typed && !fromMouse();
      typed = false;
      (input ? write : answer)(toBinary(data));
    }),
    term.onBinary(answer),
  ];

  const down = (event) => {
    const plain = event.button === 0 && !(event.altKey || event.ctrlKey || event.metaKey || event.shiftKey);
    taking = plain && !held() ? { x: event.clientX, y: event.clientY } : undefined;
  };
  // On the window, so xterm has already settled the selection and its reports.
  const up = (event) => {
    if (!taking) return;
    const still = Math.hypot(event.clientX - taking.x, event.clientY - taking.y) <= CLICK_PX;
    taking = undefined;
    if (still && !term.hasSelection()) take();
  };
  host.addEventListener("mousedown", down, true);
  window.addEventListener("mouseup", up);

  return {
    /** Tells a program that asked for focus reports about the focus it could not see. */
    focused() {
      if (term.modes.sendFocusMode && term.textarea === document.activeElement) reply(FOCUS_IN, true);
    },
    dispose() {
      host.removeEventListener("mousedown", down, true);
      window.removeEventListener("mouseup", up);
      for (const listener of listening) listener.dispose();
    },
  };
}

/** @typedef {{lifetime: string, generation: string}} Grant */
/** @typedef {{kind: "write" | "take", binary: string} | {kind: "reply", binary: string, grant: Grant}} Sending */

/** @param {Sending} a @param {Sending} b */
const together = (a, b) =>
  a.kind === b.kind &&
  (a.kind !== "reply" || b.kind !== "reply" || (a.grant.generation === b.grant.generation && a.grant.lifetime === b.grant.lifetime));

/** Sends one call at a time, since two in flight may arrive in either order. None may reject.
 * @param {{write: (encoded: string) => Promise<unknown>, reply: (encoded: string, grant: Grant) => Promise<unknown>, take: () => Promise<unknown>}} calls */
export function inputSender(calls) {
  /** @type {Sending[]} */
  const waiting = [];
  let sending = false;
  /** @param {Sending} next */
  const call = (next) => {
    if (next.kind === "take") return calls.take();
    return next.kind === "reply" ? calls.reply(btoa(next.binary), next.grant) : calls.write(btoa(next.binary));
  };
  const advance = () => {
    const first = waiting.shift();
    sending = first !== undefined;
    if (first) call(first).then(advance);
  };
  /** @param {Sending} next */
  const send = (next) => {
    const last = waiting.at(-1);
    if (last && together(last, next)) last.binary += next.binary;
    else waiting.push(next);
    if (!sending) advance();
  };
  return {
    write: (/** @type {string} */ binary) => send({ kind: "write", binary }),
    take: () => send({ kind: "take", binary: "" }),
    /** An answer made while holding nothing is dropped here. @param {string} binary @param {Grant} grant */
    reply(binary, grant) {
      if (grant.generation !== "0") send({ kind: "reply", binary, grant });
    },
  };
}
