import { MACHINE_ANSWER, MACHINE_CANCEL, MACHINE_CONNECT, MACHINE_FORGET, MACHINE_RETRY, MACHINE_VIEW } from "../bridge/generated.js";
import { call, Call } from "../wails.js";

export const viewMachine = () => call(Call.ByName(MACHINE_VIEW));
/** An empty host is this computer. @param {string} host */
export const connectTo = (host) => call(Call.ByName(MACHINE_CONNECT, host));
export const cancelConnect = () => call(Call.ByName(MACHINE_CANCEL));
/** @param {string} text */
export const answerQuestion = (text) => call(Call.ByName(MACHINE_ANSWER, text));
export const retryLink = () => call(Call.ByName(MACHINE_RETRY));
/** @param {string} host */
export const forgetHost = (host) => call(Call.ByName(MACHINE_FORGET, host));
