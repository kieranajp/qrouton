import { MACHINE_EVENT } from "../bridge/generated.js";
import { follow } from "../wails.js";
import { cancelConnect, connectTo, viewMachine } from "./calls.js";

/** @typedef {{host: string, recent: string[], connecting: boolean, lost: string}} MachineView */

/** @type {MachineView} */
const HERE = { host: "", recent: [], connecting: false, lost: "" };

export const THIS_COMPUTER = "This computer";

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

  follow(MACHINE_EVENT, viewMachine, (value) => {
    view = value ?? HERE;
  });

  return {
    get view() { return view; },
    get open() { return open; },
    get error() { return error; },
    get status() { return view.connecting ? `Connecting to ${target || THIS_COMPUTER.toLowerCase()}…` : ""; },
    show() {
      error = "";
      open = true;
    },
    /** Escape and Cancel end an attempt first, and close the dialog next. */
    dismiss() {
      if (!view.connecting) {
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
