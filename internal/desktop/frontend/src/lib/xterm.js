import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { WebglAddon } from "@xterm/addon-webgl";
import "@xterm/xterm/css/xterm.css";
import { WEB_GL_LOG_RECORD } from "./bridge/generated.js";
import { resolveToken } from "./css-token.js";
import { latestPerFrame } from "./frame.js";
import { macOS } from "./platform.js";
import { terminalSize } from "./scale.js";
import { uiScale } from "./scale.svelte.js";
import { sortInput } from "./terminal-input.js";
import { opensSettings, opensSwitcher, position, scaleAction } from "./shortcuts.js";
import { terminalRenderer } from "./terminal-renderer.js";
import { Call, call } from "./wails.js";
import { webglWatcher } from "./webgl-log.js";
import { toBinary } from "./terminal-painter.js";
export { inputSender } from "./terminal-input.js";
export { createTerminalPainter, encode } from "./terminal-painter.js";

const token = (name) =>
  resolveToken((property) => getComputedStyle(document.documentElement).getPropertyValue(property), name);

/** @param {number} percent */
export const terminalFontSize = (percent) => terminalSize(parseFloat(token("--terminal-size")), percent);

const terminalFont = () => `${token("--terminal-size")} ${token("--font-terminal")}`;

// xterm measures its cell and builds the WebGL glyph atlas at open(), so a face
// arriving afterwards stays cached as tofu until something rebuilds it. Bold is
// a face of its own that the unprefixed shorthand would not fetch.
export const fontsReady = () =>
  Promise.all(["", "bold "].map((weight) => document.fonts.load(weight + terminalFont())))
    .catch((e) => console.warn("fonts", e));

// The agent reads a lone LF as submit, but an LF inside a bracketed paste as a
// literal newline.
const SHIFT_ENTER = toBinary("\x1b[200~\n\x1b[201~");

// Below this a terminal scrolls rather than shrinking further.
const SMALLEST_FONT = 9;
const FONT_STEP = 0.5;

const mounted = new WeakMap();

const watchWebGL = webglWatcher(window.location.search, (...record) => call(Call.ByName(WEB_GL_LOG_RECORD, new Date().toISOString(), ...record)));

/** terminalAt is the terminal a node sits inside, and undefined outside one. */
export function terminalAt(node) {
  for (let element = node; element; element = element.parentElement) {
    const term = mounted.get(element);
    if (term) return term;
  }
  return undefined;
}

/**
 * @param {HTMLElement} host
 * @param {{input: import("./terminal-input.js").Input, background?: string, terminal?: string, pane?: string}} options
 */
export function mount(host, { input, background = "--surface-app", terminal = "", pane = "" }) {
  let ownFont = terminalFontSize(uiScale());
  const term = new Terminal({
    fontFamily: token("--font-terminal"),
    fontSize: ownFont,
    allowProposedApi: true,
    macOptionIsMeta: true,
    theme: {
      background: token(background),
      foreground: token("--text-primary"),
      cursor: token("--caret"),
    },
  });
  const fit = new FitAddon();
  term.loadAddon(fit);
  term.open(host);
  mounted.set(host, term);
  const renderer = terminalRenderer({
    term,
    // WebKitGTK leaves the WebGL canvas unpresented until something else dirties
    // the layer, so on Linux a keystroke stays unpainted until the next event
    // arrives and nothing repaints an idle terminal. The DOM renderer gives up
    // GPU throughput but paints when it is told to.
    enabled: macOS,
    create: () => new WebglAddon(),
    watch: (addon) => watchWebGL({ host, addon, terminal, pane }),
  });
  fit.fit();

  term.attachCustomKeyEventHandler((event) => {
    if (event.type !== "keydown") return true;
    // Returning false without preventing the default leaves the keystroke to
    // bubble, which is how the session shortcut reaches the page from in here.
    if (opensSwitcher(event, macOS) || position(event) || opensSettings(event, macOS) || scaleAction(event, macOS)) return false;
    if (event.key === "Enter" && event.shiftKey) {
      // Returning false stops xterm's keydown handling but not the browser's
      // own keypress, which would append a CR and submit.
      event.preventDefault();
      event.stopPropagation();
      input.write(SHIFT_ENTER);
      return false;
    }
    return true;
  });
  const sorted = sortInput(term, host, input);

  /** The holder's size, while this window only watches.
   * @type {{cols: number, rows: number} | undefined} */
  let watched;
  let { cols, rows } = term;
  const setFont = (size) => {
    if (term.options.fontSize !== size) term.options.fontSize = size;
  };
  const room = () => {
    const size = fit.proposeDimensions();
    return size && size.cols > 0 && size.rows > 0 ? size : undefined;
  };
  // The fit addon would resize the terminal, so the font moves instead.
  const shrink = ({ cols, rows }) => {
    const { scrollLeft, scrollTop } = host;
    host.toggleAttribute("data-overflowing", false);
    setFont(ownFont);
    const own = room();
    if (!own) return;
    const floor = Math.min(SMALLEST_FONT, ownFont);
    const guess = ownFont * Math.min(1, (own.cols + 1) / cols, (own.rows + 1) / rows);
    let size = Math.max(floor, Math.floor(guess / FONT_STEP) * FONT_STEP);
    const fits = () => {
      setFont(size);
      const { cols: wide, rows: high } = room() ?? { cols: 0, rows: 0 };
      return wide >= cols && high >= rows;
    };
    while (!fits() && size > floor) size = Math.max(floor, size - FONT_STEP);
    if (fits()) return;
    host.toggleAttribute("data-overflowing", true);
    host.scrollTo(scrollLeft, scrollTop);
  };
  // Reporting is a SIGWINCH to the child, and a drag fires far more often than
  // it crosses a cell.
  const refit = (report) => {
    if (watched) setFont(ownFont);
    else fit.fit();
    const own = watched ? room() : term;
    if (watched) shrink(watched);
    // A hidden pane measures nothing, and its grid may still be another window's.
    if (!own || !room() || (own.cols === cols && own.rows === rows)) return;
    ({ cols, rows } = own);
    report(cols, rows);
  };
  /** Draws at the holder's size, or at this window's own when there is none. */
  const watch = (size) => {
    watched = size;
    if (!size) {
      host.toggleAttribute("data-overflowing", false);
      setFont(ownFont);
      term.resize(cols, rows);
      return;
    }
    term.resize(size.cols, size.rows);
    shrink(size);
  };
  const owns = (size) => size.cols === cols && size.rows === rows;
  const scale = (percent) => {
    ownFont = terminalFontSize(percent);
    if (!watched) setFont(ownFont);
  };
  const dispose = () => {
    mounted.delete(host);
    sorted.dispose();
    renderer.dispose();
    term.dispose();
  };
  return { term, fit, refit, watch, owns, scale, focused: sorted.focused, dispose, show: renderer.show, hide: renderer.hide };
}

export function watchSize(host, resize) {
  let live = true;
  const scheduled = latestPerFrame(() => resize());
  const notify = () => {
    if (live) scheduled.schedule();
  };
  const observer = new ResizeObserver(notify);
  observer.observe(host);
  window.addEventListener("resize", notify);
  return () => {
    live = false;
    scheduled.cancel();
    observer.disconnect();
    window.removeEventListener("resize", notify);
  };
}
