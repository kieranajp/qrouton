import { MACHINE_EVENT } from "../bridge/generated.js";
import { copyText, follow, onLocalLink } from "../wails.js";
import { cancelConnect, connectTo, viewMachine } from "./calls.js";

/** @typedef {{host: string, recent: string[], connecting: boolean, lost: string, question: string}} MachineView */

/** @type {MachineView} */
const HERE = { host: "", recent: [], connecting: false, lost: "", question: "" };

export const THIS_COMPUTER = "This computer";

const NOTICE_MS = 6000;

let shared;

/** machine is which machine this window shows, and the dialog that leaves it. */
export function machine() {
  return (shared ??= observing());
}

function observing() {
  let view = $state(HERE);
  let open = $state(false);
  let target = $state("");
  let error = $state("");
  let cancelled = false;
  let notice = $state("");
  let fading;

  onLocalLink((port) => {
    if (!view.host) return false;
    copyText(`ssh -N -L ${port}:localhost:${port} ${view.host}`).then(() => {
      notice = `That link is on ${view.host}. Copied the ssh command that forwards it here.`;
      clearTimeout(fading);
      fading = setTimeout(() => (notice = ""), NOTICE_MS);
    }, () => {});
    return true;
  });

  follow(MACHINE_EVENT, viewMachine, (value) => {
    view = value ?? HERE;
  });

  return {
    get view() { return view; },
    get open() { return open; },
    get error() { return error; },
    get notice() { return notice; },
    get status() { return view.connecting ? `Connecting to ${target || THIS_COMPUTER.toLowerCase()}…` : ""; },
    show() {
      error = "";
      open = true;
    },
    /** Escape and Cancel end an attempt first, and close the dialog next. */
    dismiss() {
      if (!view.connecting && !view.question) {
        open = false;
        return;
      }
      cancelled = true;
      cancelConnect();
    },
    /** A success closes this window. @param {string} host empty for this computer */
    async connect(host) {
      if (view.connecting) return;
      open = true;
      target = host;
      error = "";
      cancelled = false;
      const answer = await connectTo(host);
      if (!answer.ok && !cancelled) error = answer.error?.message ?? String(answer.error);
    },
  };
}
