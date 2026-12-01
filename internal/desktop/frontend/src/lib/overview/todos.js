import { todoFact } from "../session/rail.js";

/** @typedef {{path: string, title: string, open: number}} TodoDocument */

/** One button per todo document, in the order given. A document with nothing open has no todo count.
 * @param {TodoDocument[] | null | undefined} documents @returns {{path: string, title: string, todos: import("../session/rail.js").Fact | null}[]} */
export function todoButtons(documents) {
  return (documents ?? []).map(({ path, title, open }) => ({ path, title, todos: todoFact(open) }));
}
