import { AGENT_ATTENTION, AGENT_COVERAGE, AGENT_STATES } from "../bridge/generated.js";
import { stateWords } from "../overview/tree.js";

/** @typedef {{attention?: string, active?: number, coverage?: string, running?: boolean, tools?: boolean,
 * state?: string, reason?: string, tool?: string, stage?: string}} Summary */
/** @typedef {{kind: string, label: string, active?: boolean, stage?: string, title?: string, count?: number, mark?: "dot" | "alert", icon?: import("../core/icons.js").IconName}} Fact */
/** @typedef {{open?: number}} Todos */

/** @type {string[]} */
const BUSY = [AGENT_STATES.WORKING, AGENT_STATES.WAITING_AGENTS];

/** @param {string} words */
const capital = (words) => words.charAt(0).toUpperCase() + words.slice(1);

/** @param {number} open */
export const todoLabel = (open) => `${open} ${open === 1 ? "todo" : "todos"}`;

/** @param {number} count @returns {Fact} */
const subagentsFact = (count) => ({
  kind: "subagents",
  label: `${count} ${count === 1 ? "subagent" : "subagents"}`,
  count,
  icon: "agent",
});

/** @param {number} docs */
export const docsLabel = (docs) => `${docs} ${docs === 1 ? "doc" : "docs"}`;

/** The one description of the open-todo count, drawn alike by the rail, the cards and the overview.
 * @param {number | undefined} open @returns {Fact | null} */
export const todoFact = (open = 0) =>
  open > 0 ? { kind: "todos", label: todoLabel(open), count: open, icon: "clipboard" } : null;

/** A row's headline: root state, live agents, documents, open todos.
 * @param {Summary} summary @param {number} docs @param {string} [idleAge] @param {Todos} [todos] @returns {Fact[]} */
export function summaryFacts(summary = {}, docs = 0, idleAge = "", todos = {}) {
  /** @type {Fact[]} */
  const facts = [];
  const state = summary.running ? (summary.state ?? "") : "";
  if (state === AGENT_STATES.NEEDS_YOU) {
    facts.push({
      kind: "attention",
      label: "Needs you",
      mark: "alert",
      title: summary.reason ? `Needs you: ${summary.reason}` : "Needs you",
    });
  } else if (summary.running && summary.attention === AGENT_ATTENTION.UNREAD) {
    facts.push({ kind: "unread", label: "Unread", mark: "dot" });
  }

  if (!summary.running) {
    facts.push({ kind: "agents", label: idleAge ? `Idle · ${idleAge}` : "Idle" });
  } else if (state && state !== AGENT_STATES.NEEDS_YOU) {
    const subagents = Math.max(0, (summary.active ?? 0) - 1);
    const known = summary.coverage === AGENT_COVERAGE.FULL && subagents > 0;
    const words = capital(stateWords({ state, tool: summary.tool }, summary.tools ?? true));
    const active = BUSY.includes(state);
    facts.push({
      kind: "agents",
      label: known && state === AGENT_STATES.WAITING_AGENTS ? "" : words,
      active,
      ...(active && summary.stage ? { stage: summary.stage } : {}),
    });
    if (known) facts.push(subagentsFact(subagents));
  } else if (!state && summary.coverage === AGENT_COVERAGE.FULL) {
    const subagents = Math.max(0, (summary.active ?? 0) - 1);
    facts.push({ kind: "agents", label: "", active: true, ...(summary.stage ? { stage: summary.stage } : {}) });
    if (subagents > 0) facts.push(subagentsFact(subagents));
  } else if (!state && summary.coverage === AGENT_COVERAGE.ROOT) {
    facts.push({
      kind: "agents",
      label: "Root active",
      active: true,
      ...(summary.stage ? { stage: summary.stage } : {}),
    });
  }

  if (docs > 0) facts.push({ kind: "docs", label: docsLabel(docs), count: docs, icon: "document" });
  const todo = todoFact(todos.open);
  if (todo) facts.push(todo);
  return facts;
}

/** @param {{name?: string}[]} repos */
export function repositoryLine(repos = []) {
  if (!repos.length) return { name: "No editing repositories", extra: "" };
  return { name: repos[0].name ?? "", extra: repos.length > 1 ? `+${repos.length - 1}` : "" };
}

/**
 * @param {string} name
 * @param {{name?: string}[]} repos
 * @param {{label: string}[]} facts
 */
export function rowLabel(name, repos, facts) {
  const line = repositoryLine(repos);
  return [name, [line.name, line.extra].filter(Boolean).join(" "), ...facts.map((fact) => fact.label)]
    .filter(Boolean)
    .join(" · ");
}
