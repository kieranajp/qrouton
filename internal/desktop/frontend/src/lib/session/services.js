import {
  PTY_DATA_EVENT,
  PTY_EXIT_EVENT,
  TERM_ACK,
  TERM_REPLY,
  TERM_RESIZE,
  TERM_START,
  TERM_TAKE,
  TERM_WRITE,
  WINDOW_DATA_EVENT,
  WINDOW_EXIT_EVENT,
  WINDOWS_ACK,
  WINDOWS_REPLY,
  WINDOWS_RESIZE,
  WINDOWS_START,
  WINDOWS_TAKE,
  WINDOWS_WRITE,
} from "../bridge/generated.js";

/** @typedef {{pane: string, start: string, write: string, reply: string, take: string, resize: string, ack: string, data: string, exit: string}} PTY */

/** @type {PTY} */
export const conversationPTY = {
  pane: "conversation",
  start: TERM_START,
  write: TERM_WRITE,
  reply: TERM_REPLY,
  take: TERM_TAKE,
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
  reply: WINDOWS_REPLY,
  take: WINDOWS_TAKE,
  resize: WINDOWS_RESIZE,
  ack: WINDOWS_ACK,
  data: WINDOW_DATA_EVENT,
  exit: WINDOW_EXIT_EVENT,
};
