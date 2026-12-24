import "../src/tokens/index.css";
import { mount } from "svelte";
import { TERMINAL_CONTROL_EVENT } from "../src/lib/bridge/generated.js";
import { decode, encode } from "../src/lib/terminal-painter.js";
import Terminal from "../src/lib/session/Terminal.svelte";
import { tabPTY as pty } from "../src/lib/session/services.js";
import { terminalAt } from "../src/lib/xterm.js";
import { emitWailsEvent } from "./wails-runtime.js";

const ids = new URLSearchParams(location.search).get("ids")?.split(",") ?? ["t1"];
const calls = [];
let slow = [];
let holding = false;

window.wailsCall = async (name, id, ...args) => {
  const kind = Object.keys(pty).find((key) => pty[key] === name) ?? name;
  const data = args.at(-1);
  calls.push({ kind, id, data, cols: args[0], rows: args[1], grant: kind === "reply" ? args[1] : undefined, text: ["write", "reply"].includes(kind) ? new TextDecoder().decode(decode(data)) : undefined });
  if (holding && ["write", "reply", "take"].includes(kind)) await new Promise((resolve) => slow.push(resolve));
};

const terminal = (id) => terminalAt(document.querySelector(`[data-terminal-id="${id}"]`));
const cell = (term) => term._core._renderService.dimensions.css.cell;

window.terminalInput = {
  ready: (id = "t1") => calls.some((call) => call.kind === "start" && call.id === id),
  forget: () => (calls.length = 0),
  sent: (id = "t1") => calls.filter((call) => call.id === id && ["write", "reply", "take"].includes(call.kind)).map(({ kind, text }) => (text === undefined ? [kind] : [kind, text])),
  sizes: (id = "t1") => calls.filter((call) => call.id === id && call.kind === "resize").length,
  hold: (on) => {
    holding = on;
    for (const resolve of slow.splice(0)) resolve();
  },
  // The grant is a number while this window holds the terminal, and false otherwise.
  control: (grant, cols = 0, rows = 0, id = "t1", by = grant || 99) =>
    emitWailsEvent(TERMINAL_CONTROL_EVENT + id, {
      lifetime: "life",
      generation: String(+grant),
      revision: String(Math.max(+grant, cols ? +by : 0)),
      size: cols ? { cols, rows } : null,
      sizeRevision: cols ? String(+by) : "0",
    }),
  // A takeover's size comes before the grant, at the revision still in force.
  announce: (cols, rows, by, revision, id = "t1") =>
    emitWailsEvent(TERMINAL_CONTROL_EVENT + id, { lifetime: "life", generation: "0", revision: String(revision), size: { cols, rows }, sizeRevision: String(by) }),
  all: (steps) => steps.forEach(([name, ...args]) => window.terminalInput[name](...args)),
  announceNobody: (id = "t1") => emitWailsEvent(TERMINAL_CONTROL_EVENT + id, { lifetime: "life", generation: "0", revision: "0", size: null, sizeRevision: "0" }),
  reported: (id = "t1") => {
    const { cols, rows } = calls.findLast((call) => call.id === id && call.kind === "resize");
    return [cols, rows];
  },
  grants: (id = "t1") => calls.filter((call) => call.id === id && call.kind === "reply").map(({ grant, text }) => [grant, text]),
  output: (text, offset, rest = {}, id = "t1") => emitWailsEvent(pty.data + id, { encoded: encode(text), offset: String(offset), lifetime: "life", ...rest }),
  lines: (id = "t1") => {
    const buffer = terminal(id).buffer.active;
    return Array.from({ length: buffer.length }, (_, row) => buffer.getLine(row).translateToString(true)).filter(Boolean);
  },
  print: (text, id = "t1") =>
    new Promise((resolve) => {
      const guard = terminal(id).parser.registerOscHandler(777, () => {
        guard.dispose();
        resolve();
        return true;
      });
      emitWailsEvent(pty.data + id, { encoded: encode(text + "\x1b]777;done\x07") });
    }),
  view: (id = "t1") => {
    const term = terminal(id);
    const host = document.querySelector(`[data-terminal-id="${id}"]`);
    const screen = host.querySelector(".xterm-screen").getBoundingClientRect();
    return {
      cols: term.cols,
      rows: term.rows,
      font: term.options.fontSize,
      drawn: Math.round(term.cols * cell(term).width),
      screen: Math.round(screen.width),
      host: host.clientWidth,
      scrolls: host.scrollWidth > host.clientWidth,
    };
  },
  hide: (on) => (document.querySelector("#fixture").style.display = on ? "none" : "flex"),
  resizeWindow: (width) => (document.querySelector("#fixture").style.width = `${width}px`),
  paste: (text, id = "t1") => terminal(id).paste(text),
};

for (const id of ids) mount(Terminal, { target: document.querySelector("#fixture"), props: { id, pty, active: true } });
