import { Call, call } from "../wails.js";

/** @param {import("./services.js").PTY} pty @param {string} id @param {number} cols @param {number} rows */
export const startPTY = (pty, id, cols, rows) => call(Call.ByName(pty.start, id, cols, rows));

/** @param {import("./services.js").PTY} pty @param {string} id @param {string} data */
export const writePTY = (pty, id, data) => call(Call.ByName(pty.write, id, data));

/** @param {import("./services.js").PTY} pty @param {string} id @param {string} data @param {import("../terminal-input.js").Grant} grant */
export const replyPTY = (pty, id, data, grant) => call(Call.ByName(pty.reply, id, grant.lifetime, grant.generation, data));

/** @param {import("./services.js").PTY} pty @param {string} id */
export const takePTY = (pty, id) => call(Call.ByName(pty.take, id));

/** @param {import("./services.js").PTY} pty @param {string} id @param {number} cols @param {number} rows */
export const resizePTY = (pty, id, cols, rows) => call(Call.ByName(pty.resize, id, cols, rows));

/** @param {import("./services.js").PTY} pty @param {string} id @param {string} lifetime @param {number} offset */
export const ackPTY = (pty, id, lifetime, offset) => call(Call.ByName(pty.ack, id, lifetime, offset));
