import "../src/tokens/scale.css";
import "../src/tokens/typography.css";
import "../src/tokens/spacing.css";
import "../src/tokens/effects.css";
import { mount } from "svelte";
import Session from "../src/Session.svelte";
import { decode } from "../src/lib/terminal-painter.js";
import { encode, terminalAt } from "../src/lib/xterm.js";
import { emitWailsEvent } from "./wails-runtime.js";

import { CHROME_DEFAULTS, CHROME_EVENT, MACHINE_ANSWER, MACHINE_CANCEL, MACHINE_CONNECT, MACHINE_EVENT, MACHINE_FORGET, MACHINE_RETRY, PICKER_CONFIRM, SESSIONS_SHOW, SESSIONS_SHOW_DASHBOARD, SESSIONS_UNCOMMITTED, TERM_WRITE, WINDOWS_OPEN_DOCUMENT_AT, WINDOWS_WRITE } from "../src/lib/bridge/generated.js";
const calls = [];
let adding;
let snapshot = { ...CHROME_DEFAULTS, slug: "octopus" };
let showPending = [];
let cleanupPending;
let controlShow = false;
let controlCleanup = false;
let refuseSelect = false;
let currentTabs = [];
let machine = { host: "", recent: [], connecting: false, lost: "", question: "" };
let connecting;
const showMachine = (patch) => { window.machineView = machine = { ...machine, ...patch }; emitWailsEvent(MACHINE_EVENT, machine); };
const failConnect = (reason) => { connecting.reject(new Error(reason)); showMachine({ connecting: false, question: "" }); };
let updateStatus = { available: false, current: "", latest: "", command: "", url: "" };
const DOCUMENT = {
  text: ["# Reader", "", ...Array.from({ length: 80 }, (_, i) => `Paragraph ${i + 1}.`)].join("\n\n"),
  format: "markdown",
  source: "thoughts/shared/research/R1-reader.md",
  path: "/sessions/octopus/thoughts/shared/research/R1-reader.md",
  kind: "NOTE",
  line: 0,
  to: 0,
  viewportEpoch: 1,
};

window.wailsCall = (name, ...args) => {
  calls.push({ name, args });
  if (name === SESSIONS_SHOW && controlShow) return new Promise((resolve, reject) => showPending.push({ resolve, reject }));
  if (name === MACHINE_CONNECT) {
    showMachine({ connecting: true });
    return new Promise((resolve, reject) => (connecting = { resolve, reject }));
  }
  if (name === MACHINE_ANSWER) return showMachine({ question: "" });
  if (name === MACHINE_CANCEL) return machine.connecting ? failConnect("context canceled") : showMachine({ question: "" });
  if (name === MACHINE_FORGET) return showMachine({ recent: machine.recent.filter((host) => host !== args[0]) });
  if (name === SESSIONS_UNCOMMITTED) return controlCleanup ? new Promise((resolve) => cleanupPending = resolve) : [];
  if (name.endsWith("Windows.Select") && refuseSelect) {
    return Promise.reject(new Error("no such window"));
  }
  if (name.endsWith("Windows.Surfaces")) return { session: "octopus", selected: "", tabs: [] };
  if (name.endsWith("Windows.Content")) return DOCUMENT;
  if (name.endsWith("Windows.RenderDiagrams")) return [];
  if (name.endsWith("Windows.OpenShell")) return "window-9";
  if (name === PICKER_CONFIRM) return new Promise((resolve) => (adding = resolve));
  if (name.endsWith("Picker.Load")) return { branch: "fix/octopus-4b2a", repos: [] };
  if (name.endsWith("Orgs.List") || name.endsWith("Repositories.Cached")) return [];
  if (name.endsWith("Updates.Status")) return updateStatus;
  return undefined;
};

mount(Session, { target: document.querySelector("#fixture") });

// What paints over what, at the one point the titlebar's menu and the pane
// chrome below it both cover. A pane header and a tab strip each carry a
// stacking order of their own, so the titlebar has to outrank the panes.
window.overlapOwner = () => {
  const menu = document.querySelector(".menu").getBoundingClientRect();
  const chrome = document.querySelector(".header, .strip").getBoundingClientRect();
  if (menu.bottom <= chrome.top) return "no overlap";
  const y = (Math.max(menu.top, chrome.top) + Math.min(menu.bottom, chrome.bottom)) / 2;
  const hit = document.elementFromPoint(menu.left + menu.width / 2, y);
  if (hit?.closest(".menu")) return "menu";
  return hit?.closest(".header, .strip") ? "pane chrome" : (hit?.tagName ?? "nothing");
};

window.shell = {
  machine: showMachine,
  failConnect,
  connects: () => calls.filter(({ name }) => name === MACHINE_CONNECT).map(({ args }) => args[0]),
  answers: () => calls.filter(({ name }) => name === MACHINE_ANSWER).map(({ args }) => args[0]),
  cancels: () => calls.filter(({ name }) => name === MACHINE_CANCEL).length,
  retries: () => calls.filter(({ name }) => name === MACHINE_RETRY).length,
  snapshot: (patch) => { snapshot = { ...snapshot, ...patch }; emitWailsEvent(CHROME_EVENT, snapshot); },
  controlShow: () => { controlShow = true; },
  finishShow: (success = true) => { const pending = showPending.shift(); if (success) pending.resolve(); else pending.reject(new Error("refused")); },
  shows: () => calls.filter(({ name }) => name === SESSIONS_SHOW).map(({ args }) => args),
  dashboards: () => calls.filter(({ name }) => name === SESSIONS_SHOW_DASHBOARD).length,
  opensAt: () => calls.filter(({ name }) => name === WINDOWS_OPEN_DOCUMENT_AT).map(({ args }) => args),
  allWrites: () => calls.filter(({ name }) => name === TERM_WRITE || name === WINDOWS_WRITE).map(({ name, args }) => [name, args[0], new TextDecoder().decode(decode(args[1]))]),
  focus: (id) => terminalAt(document.querySelector(`[data-terminal-id="${id}"]`))?.focus(),
  focused: () => document.activeElement?.closest("[data-terminal-id]")?.getAttribute("data-terminal-id"),
  inspectCleanup: () => { controlCleanup = true; },
  finishCleanup: () => cleanupPending?.([]),
  chrome: (fields) => emitWailsEvent("chrome:update", { slug: "octopus", ...fields }),
  agentTree: (tree) => emitWailsEvent("agents:tree:octopus", tree),
  windows: (selected, tabs) => {
    currentTabs = tabs;
    emitWailsEvent("window:open", { session: "octopus", selected, tabs });
  },
  acknowledge: (selected) =>
    emitWailsEvent("window:open", { session: "octopus", selected, tabs: currentTabs }),
  terminalData: (id, text, replay = false) =>
    emitWailsEvent("window:data:" + id, { encoded: encode(text), replay }),
  terminalText: () => {
    const term = terminalAt(document.querySelector(".human .host"));
    if (!term) return "";
    const lines = [];
    for (let i = 0; i < term.buffer.active.length; i++) {
      lines.push(term.buffer.active.getLine(i)?.translateToString(true) ?? "");
    }
    return lines.join("\n");
  },
  focusTerminal: () => terminalAt(document.querySelector(".human .host"))?.focus(),
  writes: (id) =>
    calls
      .filter(({ name, args }) => /Windows\.(Write|Reply)$/.test(name) && args[0] === id)
      .map(({ args }) => new TextDecoder().decode(decode(args[1]))),
  refuseSelect: (refuse) => (refuseSelect = refuse),
  selects: () =>
    calls.filter(({ name }) => name.endsWith("Windows.Select")).map(({ args }) => args),
  finishAdd: () => adding?.(),
  confirms: () => calls.filter(({ name }) => name === PICKER_CONFIRM).map(({ args }) => args.slice(0, 2)),
  escalations: () =>
    calls.filter(({ name }) => name.endsWith("Picker.Escalate")).map(({ args }) => args),
  started: () =>
    calls
      .filter(({ name }) => name.endsWith(".Start"))
      .map(({ name, args }) => [name.split(".").at(-2), args[0]]),
  contentCalls: () => calls.filter(({ name }) => name.endsWith("Windows.Content")).length,
  documentState: () => {
    const body = document.querySelector('.human [data-document-source="thoughts/shared/research/R1-reader.md"]')?.closest(".body");
    return body && {
      visible: getComputedStyle(body.closest(".pane")).display !== "none",
      scrollTop: body.scrollTop,
    };
  },
  scrollDocument: (top) => {
    const body = document.querySelector('.human [data-document-source="thoughts/shared/research/R1-reader.md"]')?.closest(".body");
    body.scrollTop = top;
  },
  updateStatus: (status) => {
    updateStatus = { available: false, current: "", latest: "", command: "", url: "", ...status };
    emitWailsEvent("update:status", updateStatus);
  },
};
