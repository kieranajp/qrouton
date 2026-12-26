// Browser.OpenURL hands the OS whatever scheme reaches it; this predicate is
// the only filter standing between a link and that handoff.

/** localPort is the port of a link to the machine its text was written on, or "".
 * @param {string} url */
export function localPort(url) {
  if (!isAllowedURL(url)) return "";
  const { hostname, port, protocol } = new URL(url);
  if (!["localhost", "127.0.0.1", "0.0.0.0", "[::1]"].includes(hostname)) return "";
  return port || (protocol === "https:" ? "443" : "80");
}

/** @param {string} url */
export function isAllowedURL(url) {
  try {
    return /^https?:$/.test(new URL(url).protocol);
  } catch {
    return false;
  }
}
