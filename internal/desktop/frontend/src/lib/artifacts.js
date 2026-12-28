import { ARTIFACT_KINDS } from "./bridge/generated.js";

// One rule for every place a document names itself: a filled block of the kind's
// hue, short where space is short and long in a document head. A kind no
// taxonomy claims is the neutral sixth case, not an absence.

const KINDS = {
  [ARTIFACT_KINDS.PLAN]: { tone: "var(--artifact-plan)", short: "PLAN", long: "PLAN" },
  [ARTIFACT_KINDS.SPEC]: { tone: "var(--artifact-spec)", short: "SPEC", long: "SPEC" },
  [ARTIFACT_KINDS.RESEARCH]: { tone: "var(--artifact-research)", short: "RSCH", long: "RESEARCH" },
  [ARTIFACT_KINDS.AUDIT]: { tone: "var(--artifact-audit)", short: "AUDT", long: "AUDIT" },
  [ARTIFACT_KINDS.TODO]: { tone: "var(--artifact-todo)", short: "TODO", long: "TODO" },
  [ARTIFACT_KINDS.NOTE]: { tone: "var(--artifact-note)", short: "NOTE", long: "NOTE" },
  [ARTIFACT_KINDS.SLIDES]: { tone: "var(--artifact-note)", short: "DECK", long: "SLIDES" },
  [ARTIFACT_KINDS.EXPLAINER]: { tone: "var(--artifact-explainer)", short: "EXPL", long: "EXPLAINER" },
};

const NEUTRAL = { tone: "var(--surface-raised)", short: "DOC", long: "DOCUMENT" };

/** @param {string | undefined} kind */
const entry = (kind) => KINDS[kind ?? ""] ?? NEUTRAL;

/** @param {string | undefined} kind */
export const artifactTone = (kind) => entry(kind).tone;

/** Crust on a hue, secondary on the neutral block: a tag is legible either way.
 * @param {string | undefined} kind */
export const artifactInk = (kind) =>
  entry(kind) === NEUTRAL ? "var(--text-secondary)" : "var(--text-on-accent)";

/**
 * @param {string | undefined} kind
 * @param {{id?: string, long?: boolean}} [options]
 */
export function artifactLabel(kind, { id = "", long = false } = {}) {
  if (long) return entry(kind).long;
  return id || entry(kind).short;
}
