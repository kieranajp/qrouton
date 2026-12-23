import {
  PTY_DATA_EVENT,
  PTY_EXIT_EVENT,
  TERM_ACK,
  TERM_RESIZE,
  TERM_START,
  TERM_WRITE,
  WINDOW_DATA_EVENT,
  WINDOW_EXIT_EVENT,
  WINDOWS_ACK,
  WINDOWS_RESIZE,
  WINDOWS_START,
  WINDOWS_WRITE,
} from "../bridge/generated.js";

/** @typedef {{pane: string, start: string, write: string, resize: string, ack: string, data: string, exit: string}} PTY */

/** @type {PTY} */
export const conversationPTY = {
  pane: "conversation",
  start: TERM_START,
  write: TERM_WRITE,
  resize: TERM_RESIZE,
  ack: TERM_ACK,
  data: PTY_DATA_EVENT,
  exit: PTY_EXIT_EVENT,
};

/** @type {PTY} */
export const tabPTY = {
  pane: "tab",
  start: WINDOWS_START,
  write: WINDOWS_WRITE,
  resize: WINDOWS_RESIZE,
  ack: WINDOWS_ACK,
  data: WINDOW_DATA_EVENT,
  exit: WINDOW_EXIT_EVENT,
};
