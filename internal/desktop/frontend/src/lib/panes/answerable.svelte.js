import { outline } from "./sections.js";
import { untrack } from "svelte";
import { SvelteMap } from "svelte/reactivity";
import { freshContent, saveAnswers } from "./spec-calls.js";

/** The text drafts splice into, the drafts not yet saved, and each one's save state.
 * `splice` returns null once the draft's block is gone from the text.
 * @template D
 * @param {{id: () => string, doc: () => {text: string, hash?: string, viewportEpoch?: number}, splice: (text: string, key: string, draft: D) => string | null, reloaded: string}} of */
export function answerable({ id, doc, splice, reloaded }) {
  // The last push, or the pane's own save, or what it fetched after a refused one, whichever came last.
  let source = $state(untrack(() => ({ text: doc().text, hash: doc().hash ?? "" })));
  let epoch = $state(untrack(() => doc().viewportEpoch ?? 0));
  let pushed = untrack(() => doc().hash ?? doc().text);
  /** The stream can trail several successful save replies. @type {string[]} */
  const echoes = [];
  let revision = 0;
  let writing = "";
  function conflict() {
    revision++;
    for (const key of pending.keys()) saves.set(key, { state: "reloaded", message: reloaded });
  }
  $effect(() => {
    const { text } = doc();
    const hash = doc().hash ?? "";
    const at = doc().viewportEpoch ?? 0;
    untrack(() => {
      if (at > epoch) epoch = at;
      if ((hash || text) === pushed) return;
      pushed = hash || text;
      const echo = echoes.indexOf(hash);
      if (echo !== -1) {
        echoes.splice(0, echo + 1);
        return;
      }
      echoes.length = 0;
      if (text !== writing && hash !== source.hash) {
        conflict();
      }
      source = { text, hash };
    });
  });

  /** @type {SvelteMap<string, D>} */
  const pending = new SvelteMap();
  /** @type {SvelteMap<string, {state: string, message?: string}>} */
  const saves = new SvelteMap();
  let queue = Promise.resolve();

  /** @param {string} key */
  async function save(key) {
    const draft = pending.get(key);
    if (draft === undefined) return;
    const text = splice(source.text, key, draft);
    if (text === null) return;
    if (text === source.text) {
      pending.delete(key);
      saves.delete(key);
      return;
    }
    if (outline(source.text) !== outline(text)) {
      saves.set(key, { state: "failed", message: "Check note headings and code fences before saving." });
      return;
    }
    const hash = source.hash;
    saves.set(key, { state: "saving" });
    const started = revision;
    writing = text;
    const saved = await saveAnswers(id(), hash, text);
    writing = "";
    if (started !== revision) return;
    if (saved.ok) {
      if (pushed !== saved.value) echoes.push(saved.value);
      source = { text, hash: saved.value };
      if (pending.get(key) === draft) pending.delete(key);
      saves.set(key, { state: pending.has(key) ? "unsaved" : "saved" });
      return;
    }
    // Go refuses a stale hash; a fresh read tells that apart from a real failure.
    const fresh = await freshContent(id());
    if (started !== revision) return;
    if (fresh.ok && fresh.value.hash !== hash) {
      conflict();
      source = { text: fresh.value.text, hash: fresh.value.hash };
      epoch = Math.max(epoch, fresh.value.viewportEpoch ?? 0);
      return;
    }
    saves.set(key, { state: "failed", message: `Could not save: ${saved.error?.message ?? saved.error}` });
  }

  return {
    get source() {
      return source;
    },
    get epoch() {
      return epoch;
    },
    pending,
    saves,
    /** @param {string} key @param {D} draft */
    put(key, draft) {
      pending.set(key, draft);
    },
    /** @param {string} key @param {D} draft */
    type(key, draft) {
      pending.set(key, draft);
      if (saves.get(key)?.state !== "reloaded") saves.set(key, { state: "unsaved" });
    },
    /** Saves run one at a time, so each splices into the text the last one left.
     * @param {string} key */
    commit(key, explicit = true) {
      if (!key || !pending.has(key) || (!explicit && saves.get(key)?.state === "reloaded")) return;
      const at = revision;
      queue = queue.then(() => at === revision ? save(key) : undefined);
    },
    /** @param {string} key */
    discard(key) {
      pending.delete(key);
      saves.delete(key);
    },
    /** What still stands between the drafts and the file: a save in flight, one that did not land, or a typed draft. */
    get waiting() {
      const states = [...saves.values()].map((save) => save.state);
      if (states.includes("saving")) return "saving";
      if (states.includes("failed") || states.includes("reloaded")) return "failed";
      return pending.size > 0 ? "typed" : "";
    },
  };
}
