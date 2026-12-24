/** @typedef {{cols: number, rows: number}} Size */
/** @typedef {{lifetime: string, generation: string, revision: string, size?: Size | null, sizeRevision?: string}} Control */

/** Tracks who holds a terminal now, and whose size the output being drawn was laid out for.
 * @param {{watch: (size: Size) => void, own: () => void, owns: (size: Size) => boolean, focused: () => void, tab: boolean}} on */
export function createTerminalView({ watch, own, owns, focused, tab }) {
  let lifetime = "";
  /** This window's grant, or "0". @type {string | undefined} */
  let generation;
  // The newest grant anyone is known to have had.
  let newest = "0";
  // The grant behind the output being drawn, which lags the one held now.
  let drawing = "";
  // The grant this window last went back to its own size under.
  let settled = "";
  let replaying = false;
  // Set for the part of a first replay from before anyone drove.
  let unasked = false;
  // A daemon that says whose grant each size is, which an older one does not.
  let versioned = false;
  let regained = false;

  const holds = () => generation !== undefined && generation !== "0";
  const settle = () => {
    if (!holds() || settled === generation) return;
    settled = generation ?? "";
    own();
    if (regained) focused();
    regained = false;
  };
  // A size can arrive before the grant behind it is announced, and may yet be ours.
  const under = () => {
    if (unasked || !versioned) return generation;
    // What was drawn since the first drive also came live, and was answered then.
    if (replaying) return "0";
    // A tab replays this to its first driver, who answers it then.
    if (!drawing) return tab ? "0" : generation;
    return drawing === generation || BigInt(drawing) > BigInt(newest) ? drawing : "0";
  };
  /** @param {{size?: Size | null, revision: string}} change */
  const sized = ({ size, revision }) => {
    if (!size) return;
    unasked = false;
    if (revision === "0") {
      if (holds()) return settle();
      settled = "";
      return watch(size);
    }
    drawing = revision;
    const ours = holds() && revision === generation;
    // The window is already at its own size, which this only echoes.
    if (ours && settled === generation && !replaying) return;
    if (ours && owns(size)) {
      settled = "";
      return settle();
    }
    settled = "";
    watch(size);
  };

  return {
    sized,
    /** Hears a change as it arrives, whatever is still to be drawn. @param {Control} change */
    told(change) {
      const had = holds();
      const first = generation === undefined;
      ({ lifetime, generation, revision: newest } = change);
      versioned ||= (change.sizeRevision ?? "0") !== "0";
      regained = holds() && (regained || (!had && !first));
    },
    /** Takes up the same change once the output before it is drawn. @param {Control} change */
    reached(change) {
      if (change.size) sized({ size: change.size, revision: change.sizeRevision ?? "0" });
      // A daemon that names no size leaves every window at its own.
      else settle();
    },
    /** A replay starts over, at whatever sizes it carries. @param {boolean} on @param {boolean} first */
    replay(on, first) {
      replaying = on;
      unasked = on && first;
    },
    held: () => generation !== "0",
    /** The grant to answer under: the one held now for the user's own doing, or the one the output was written for. It is "0" for none.
     * @param {boolean} live */
    grant: (live) => ({ lifetime, generation: (live ? generation : under()) ?? "0" }),
  };
}
