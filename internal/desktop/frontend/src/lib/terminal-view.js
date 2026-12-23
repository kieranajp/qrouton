/** @typedef {{cols: number, rows: number}} Size */
/** @typedef {{lifetime: string, generation: string, revision: string, size?: Size | null, sizeRevision?: string}} Control */

/** Tracks who holds a terminal now, and whose size the output being drawn was laid out for.
 * @param {{watch: (size: Size) => void, own: () => void, focused: () => void}} on */
export function createTerminalView({ watch, own, focused }) {
  let lifetime = "";
  /** This window's grant, or "0". @type {string | undefined} */
  let generation;
  // The newest grant anyone is known to have had.
  let newest = "0";
  // The grant behind the output being drawn, which lags the one held now.
  let drawing = "";
  // The grant this window last went back to its own size under.
  let settled = "";
  let answering = false;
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
  const under = () => (drawing === generation || BigInt(drawing) > BigInt(newest) ? drawing : "0");
  /** @param {{size?: Size | null, revision: string}} change */
  const sized = ({ size, revision }) => {
    if (!size) return;
    drawing = revision;
    if (holds() && revision === generation) return settle();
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
      regained = holds() && (regained || (!had && !first));
    },
    /** Takes up the same change once the output before it is drawn. @param {Control} change */
    reached(change) {
      if (change.size) sized({ size: change.size, revision: change.sizeRevision ?? "" });
      // A daemon that names no size leaves every window at its own.
      else settle();
    },
    /** Marks the replay to a first driver, which answers what nobody could before. @param {boolean} on */
    first(on) {
      answering = on;
    },
    held: () => generation !== "0",
    /** The grant to answer under: the one held now for the user's own doing, or the one the output was written for. It is "0" for none.
     * @param {boolean} live */
    grant: (live) => ({ lifetime, generation: (live || answering || !drawing ? generation : under()) ?? "0" }),
  };
}
