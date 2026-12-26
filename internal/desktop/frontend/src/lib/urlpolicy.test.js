import assert from "node:assert/strict";
import test from "node:test";
import { isAllowedURL, localPort } from "./urlpolicy.js";

test("http and https are allowed", () => {
  assert.equal(isAllowedURL("http://example.com"), true);
  assert.equal(isAllowedURL("https://example.com/doc"), true);
});

test("javascript, file, and data schemes are refused", () => {
  assert.equal(isAllowedURL("javascript:alert(1)"), false);
  assert.equal(isAllowedURL("file:///etc/passwd"), false);
  assert.equal(isAllowedURL("data:text/html,<script>alert(1)</script>"), false);
});

test("a relative path has no scheme to trust", () => {
  assert.equal(isAllowedURL("notes/child.md"), false);
});

// Catches a dev server's link sent to the wrong machine, or another site's kept from the browser.
test("a link to localhost gives its port, and any other gives none", () => {
  assert.equal(localPort("http://localhost:3000/path"), "3000");
  assert.equal(localPort("https://127.0.0.1/"), "443");
  assert.equal(localPort("http://[::1]:8080"), "8080");
  assert.equal(localPort("http://localhost"), "80");
  assert.equal(localPort("http://0.0.0.0:5173/"), "5173");
  for (const url of ["https://localhost.example.com:3000", "file://localhost/etc", "notes/child.md"]) assert.equal(localPort(url), "");
});
