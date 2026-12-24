import { relative } from "../relative.js";

/** @typedef {(typeof import("../bridge/generated.js").CHROME_DEFAULTS)["sessionBrief"]} SessionBrief */

/** The Brief tier's text and its age, or null when there is nothing to show.
 * @param {SessionBrief | undefined} brief @param {number} [now] */
export function briefMeta(brief, now = Date.now()) {
  const text = brief?.text?.trim() ?? "";
  if (!text) return null;
  const meta = relative(brief?.at ?? "", "ago", now);
  return { text, meta };
}
