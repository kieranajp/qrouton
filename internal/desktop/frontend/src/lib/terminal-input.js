import { toBinary } from "./terminal-painter.js";

const FOCUS_IN = "\x1b[I";
// A hand shakes this much within one click.
const CLICK_PX = 4;

const MOUSE = new Set(["mousedown", "mouseup", "mousemove", "wheel"]);
const fromMouse = () => MOUSE.has(window.event?.type ?? "");

/** @typedef {{write: (binary: string) => void, reply: (binary: string) => void, take: () => void, held: () => boolean}} Input */

/** Sorts the user's input from the terminal's own replies. xterm counts mouse reports, and the wheel, as input.
 * @param {any} term @param {HTMLElement} host @param {Input} to */
export function sortInput(term, host, { write, reply, take, held }) {
  let typed = false;
  /** @type {{x: number, y: number} | undefined} */
  let taking;
  const answer = (binary) => {
    // The click that takes a terminal is not also a click in its program.
    if (!(taking && fromMouse())) reply(binary);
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
      if (term.modes.sendFocusMode && term.textarea === document.activeElement) reply(FOCUS_IN);
    },
    dispose() {
      host.removeEventListener("mousedown", down, true);
      window.removeEventListener("mouseup", up);
      for (const listener of listening) listener.dispose();
    },
  };
}

/** Sends one call at a time, since two in flight may arrive in either order. None may reject.
 * @param {Record<"write" | "reply" | "take", (encoded: string) => Promise<unknown>>} calls */
export function inputSender(calls) {
  /** @type {{kind: "write" | "reply" | "take", binary: string}[]} */
  const waiting = [];
  let sending = false;
  const next = () => {
    const first = waiting.shift();
    sending = first !== undefined;
    if (first) calls[first.kind](btoa(first.binary)).then(next);
  };
  const send = (kind) => (binary = "") => {
    const last = waiting.at(-1);
    if (last && last.kind === kind) last.binary += binary;
    else waiting.push({ kind, binary });
    if (!sending) next();
  };
  return { write: send("write"), reply: send("reply"), take: () => send("take")() };
}
