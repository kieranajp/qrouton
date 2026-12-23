---
kind: plan
title: One workbench, several clients
audit:
---

# One workbench, several clients

Today the desktop starts a core, talks to it over an in-memory connection and takes every child down when it quits. Give the same core two independent clients first. Once a Rust probe and the desktop agree on who can do what, move the core into its own process. This implements [One workbench, several clients](../specs/client-server.md) for [#104](https://github.com/kieranajp/qrouton/issues/104).

## Decisions

- One daemon per user per host owns sessions, tabs, files and PTYs. Each client owns navigation and scale. The host can forget who's watching when the stream goes away.
- Q1 B. Each terminal has one driver and any number of observers. Taking over a conversation leaves the shell beside it alone.
- Q2. Leave viewport reports alone, including the reset when another client fetches the document.
- Every path and command below starts at the qrouton repository root. Add the named tests in the phase that runs them. After each schema edit run `make proto` and include the generated Go changes under `internal/api/gen/`. Keep the Wails signatures and page payloads stable.

### Out of scope

No frontend changes, GPUI or mobile app, remote listener, authentication scheme or service installation. Keep the agent's newline-JSON socket and the opaque interactive runner. Use isolated roots, test commands and temporary sockets for every process test.

## Phase 1 — Address the session the user clicked

Give the desktop an explicit target while it still has the only connection. Existing clients can keep calling OpenDocumentAt. An explicit empty slug or an unloaded target must never fall back to another session.

| qrouton file | Change |
| --- | --- |
| `proto/qrouton/v1/windows.proto` | Add session to OpenShell and OpenDocument, plus optional one-based line to OpenDocument. Keep field numbers. |
| `internal/core/windows.go` | Resolve the loaded owner once by slug. Share showDocument with OpenDocumentAt and preserve the no-line behaviour. |
| `internal/core/core.go` | Pass the resolved owner into shell.another. Remove the lookup of reg.Current from newShell. |
| `internal/api/windows.go` | Forward the target. Make session optional during migration. Only an absent field on the old protocol uses the legacy lookup. Reject an explicitly empty slug. |
| `internal/desktop/inprocess.go` | Give the adapters one local view, initialised on open and updated on successful navigation, including dashboard and fallback after unload. |
| `internal/desktop/services.go` | Capture the slug from this view at entry to OpenShell and OpenDocument. Never query CurrentSession to decide where a click lands. |
| `internal/desktop/session_surface_test.go` | Delay dispatch until after a switch. Check the original shell cwd and document owner, then repeat after unload and expect refusal. |

### Verify

- [x] `make proto-check front && go test ./internal/core ./internal/api ./internal/desktop`

Verified on Linux at `a1ef0b5`. The desktop takes its target from the chrome snapshot and subsequent events. The dispatch tests switch sessions after capturing the slug and before the server sees it. Both calls still land in the original session, or fail if it has unloaded.

## Phase 2 — Give a connection a lifetime

Keep the existing protocol until the terminal calls are ready. Make a second subscription for the same client replace the first atomically. An old stream's deferred cleanup must never retire its replacement.

| qrouton file | Change |
| --- | --- |
| `proto/qrouton/v1/workbench.proto` | Return an instance id per server lifetime. Document the client metadata key and how to reuse the issued id during grace. |
| `internal/api/handshake.go` | Bind one live stream per id. Expire unused Hellos and disconnected ids on a short, testable timer. Cancel expiry on valid resubscribe. Keep both protocol numbers in mismatch errors. |
| `internal/api/events.go` | On stream exit or overflow immediately discard interests and fail that stream's outstanding calls. Preserve only the id and its control during grace. |
| `internal/api/client.go` | Route clipboard, reveal and open-text requests to the initiating client. Fail unavailable locally even without error text. Keep chime fan-out. |
| `internal/api/sessions.go` | Pass the caller's client handle to Reveal, RevealPath and CopyAsset. |
| `internal/core/session.go` | Keep path and asset validation here. Invoke the supplied client after validation. |
| `internal/api/settings.go` | Bind OpenConfig to the same caller handle. |
| `internal/core/settings.go` | Check and call OpenText on that handle, retaining the existing timeout. |
| `internal/api/assets.go` | Reuse Stat and versioned Read for transferable assets. Refuse an unavailable host-only action instead of sending a local path to another client. |
| `internal/api/client_test.go` | Connect A then B. Copy from A, drop A mid-call and check prompt failure, no delivery to B and rejection of late answers. |
| `internal/api/handshake_test.go` | Exercise stream replacement, reconnect, expiry and mismatch with an injected clock. |

### Verify

- [x] `make proto-check front && go test -race ./internal/api ./internal/core`

Verified on Linux, including `./internal/desktop` under the race detector. Hello advertises 30 seconds of grace. The desktop renews expired ids for all adapters and drops the cursor on a changed server instance. Tests cover two callers, replacement, cancellation, overflow and late answers. A client without a clipboard reads an asset through the existing Stat and Read calls and gets a refusal if its version changes.

## Phase 3 — Keep each view and its stream independent

Use the client id to project shared state. Leave global session creation, unload and tab order on the host. For a fresh view, subscribe before taking its snapshot.

| qrouton file | Change |
| --- | --- |
| `proto/qrouton/v1/events.proto` | Add a slug interest update and a snapshot reply with its covered sequence. Include session summaries, watched details and surfaces. Document that sequence gaps are ordinary. |
| `proto/qrouton/v1/profiles.proto` | Extend SignIn with the target session. |
| `internal/api/profiles.go` | Forward the slug with runner and profile. |
| `internal/core/profiles.go` | Resolve the named owner instead of sessions.Current. |
| `internal/api/sessions.go` | Show loads the requested session and reports it only to that caller. Dashboard clears just that caller's interest. |
| `internal/api/handshake.go` | Scope CurrentSession and OpenSession to the calling connection. |
| `internal/api/windows.go` | Keep Select and Surfaces specific to the requesting view. |
| `internal/core/session.go` | Separate loading from revealing. A client switching away cannot mark another client's session seen or choose its fallback. |
| `internal/core/registry.go` | Share tab membership and order. Project selection separately and invalidate closed ids. |
| `internal/core/chrome.go` | Build summaries for all sessions and details by watched slug. Keep cache-first startup. |
| `internal/core/agent_tree.go` | Schedule work for watched sessions and drop stale results after unload. |
| `internal/core/core.go` | Suppress a chime only when a live focused client watches that session. |
| `internal/api/hub.go` | Maintain the latest published state and its sequence under the publication lock. Copy the snapshot there. Filter backlog and live events alike. Bound queues by count and bytes, including held events during coalescing. |
| `internal/api/events.go` | Restore watched slugs in the subscribe request before selecting backlog entries. Register changed interests before returning the snapshot. Overflow still ends the stream with ResourceExhausted. |
| `internal/desktop/events.go` | Buffer while fetching the snapshot on first connect, interest change or Resync. Apply state newer than its watermark. Handle targeted calls separately so the watermark cannot swallow them. |
| `internal/desktop/services.go` | Remember tab choice, history and scale locally. Supply the session to remaining view-dependent calls, including profile sign-in. |
| `internal/api/hub_test.go` | Interleave two slug interests, a snapshot race and a slow reader. Check summaries reach both and overflow costs only the slow reader its stream. |

### Verify

- [x] `make proto-check front && go test -race ./internal/core ./internal/api ./internal/desktop`

Verified on Linux with the race detector. Two clients can watch different sessions or choose different tabs in one. One desktop follows host launches. The stream remembers the view for a connection, and the desktop supplies the slug it last saw on reconnect. A snapshot covers chrome, tabs and trees. Calls and terminal bytes still pass through.

## Phase 4 — Let a second client watch and take over

Ship the changed calls and the Go adapter together. Bump the protocol checked by Hello before accepting the new Attach semantics. Reject incompatible clients before any mutation. Preserve hidden session starts and agent-launched tabs.

| qrouton file | Change |
| --- | --- |
| `proto/qrouton/v1/events.proto` | Notify attached clients when control changes. On reattach, send the caller its current grant, if any, through the same stream. |
| `proto/qrouton/v1/terminals.proto` | Implement Q1's six calls. Retire the Attach size field and reserve its number and name. Include the terminal lifetime in discovery and replay. |
| `proto/qrouton/v1/windows.proto` | Include lifetime in SessionTerminal and conversation generation on the spec, audit and todo sends. |
| `internal/api/windows.go` | Forward caller and generation on all three sends and drop the old session fallback. |
| `internal/api/handshake.go` | Advance ProtocolVersion. On grace expiry release only generations still owned by the expired id. Reject older protocols before issuing an id. |
| `internal/api/terminals.go` | Attach an observer even before launch. Serialise acquire, release, write and resize per terminal with the operation itself. Validate live caller, lifetime and generation. An explicit takeover fences old writes before returning. |
| `internal/core/session.go` | Separate conversation replay from starting and sizing the supervisor. |
| `internal/core/terminals.go` | Apply the same split to tabs. Preserve exit replay and sizing before a repaint. |
| `internal/core/stream.go` | Register interest and enqueue replay under the existing ordering lock. A concurrent live write lands exactly once. |
| `internal/api/hub.go` | Send live bytes and exits only to attached clients. Detach and terminal retirement clear interest. |
| `internal/core/answers.go` | Guard sendFixedLine with the same conversation control check. Preserve the fixed text and explicit button press. |
| `internal/desktop/attached.go` | Track lifetime and generation per mount. Invalidate the cached generation on a control change event. A late release must never clear a newer grant. |
| `internal/desktop/services.go` | Mount as observer, then acquire without takeover. Keep watching on contention. Send the captured generation with writes, sizes and fixed sends. |
| `internal/desktop/events.go` | Reattach mounted terminals. Preserve full-ring replay for a fresh page. Never reacquire by force. |
| `internal/api/terminals_test.go` | Cover idle watch, driver-only size, A to B to A, stale write and release, independent shell, exit, grace and ring wrap. |

### Verify

- [x] `make proto-check front && go test -race ./internal/api ./internal/core ./internal/desktop`

Verified on Linux with protocol 2. Attaching leaves an idle terminal idle. The tests fence delayed input after A takes back control from B, keep a neighbouring shell independent and check a stream lost while the PTY changes size.

## Phase 5 — Try the API from Rust while the desktop still hosts it

Expose the same gRPC server on a temporary private Unix listener for the probe. Keep bufconn for Go tests. No second core, separate protocol or UI toolkit.

| qrouton file | Change |
| --- | --- |
| `internal/api/server.go` | Separate service registration from listener and dialling. Run both listeners against the same hub and instance. Await both on close. |
| `.gitignore` | Exclude /probe/target/ only. |
| `probe/Cargo.toml` | Name the binary qrouton-probe. Add a small tonic, prost and Tokio executable. Commit its lockfile. |
| `probe/build.rs` | Compile the checked-in schemas from ../proto, including imports. Pin the compiler or document its prerequisite. |
| `probe/src/main.rs` | Dial the socket, Hello, identify every call and subscribe. Exercise watch, acquire, resize, write, release and detach. Print machine-checkable results. |
| `probe/src/client.rs` | Resume by instance and sequence. On expiry repeat Hello and bootstrap. Track next byte by terminal lifetime, discard on reset and handle exit. Never retry a write automatically. |
| `internal/desktop/probe_test.go` | Run the Go adapters with the renderer double alongside the real Rust process. Compare shell cwd, PTY width, ownership and retained bytes after forcing backlog eviction. Gate this test on the explicit probe command below. |

### Verify

- [x] `cargo test --locked --manifest-path probe/Cargo.toml && cargo build --locked --manifest-path probe/Cargo.toml`
- [x] `make front && QROUTON_TEST_PROBE="$PWD/probe/target/debug/qrouton-probe" go test -count=1 -run '^TestRustProbe$' -v ./internal/desktop` — require PASS, never SKIP.

Rust 1.85 and protoc 3.21 built the probe from the checked-in schemas. Both Rust tests and TestRustProbe passed. The probe resumed at the next retained byte after backlog eviction. Taking over changed the conversation width and left the desktop driving its shell.

## Phase 6 — Close the desktop and leave the work running

Move ownership once the two-client test passes. Publish readiness after both sockets answer. Only explicit daemon shutdown stops the core.

| qrouton file | Change |
| --- | --- |
| `internal/workbench/socket.go` | Keep the published control socket. Give gRPC a short private sibling ending in .grpc so the legacy .sock scan ignores it. Detect an old desktop without a daemon and preserve its refusal path. |
| `main.go` | Under WithLaunchLock reuse a compatible daemon or start one detached and await readiness. Replace the blanket live-workbench refusal. Preserve ticket forwarding, including launch with no desktop attached. |
| `internal/api/server.go` | Own the core, vault, browser endpoint and listeners for the daemon lifetime. Unpublish only this process's descriptor on shutdown. |
| `internal/desktop/inprocess.go` | Dial the daemon. Closing cancels translation and closes the client connection alone. Rebuild identified clients after a changed instance or expired id. |
| `internal/desktop/desktop.go` | Remove server construction, publication and teardown from Run. Leave native actions and the window here. |
| `internal/core/settings.go` | Separate applying host configuration from requesting a desktop relaunch. Never restart a busy daemon on mismatch. |
| `internal/core/firstrun.go` | Keep pending tickets across a client relaunch without dropping running children. |
| `internal/workbench/workbench_test.go` | Check old descriptors, sibling socket, concurrent discovery and stale publication. |
| `main_test.go` | Launch an isolated daemon and desktop subprocess with the probe. Kill only the fixture desktop. Assert the same child PID, replay and control after reconnect, incompatible Hello and closing both clients. Tear down the fixture daemon explicitly. |

### Verify

- [x] `make front && go test -race ./internal/workbench ./internal/api ./internal/desktop .`
- [x] `cargo build --locked --manifest-path probe/Cargo.toml && QROUTON_TEST_PROBE="$PWD/probe/target/debug/qrouton-probe" go test -count=1 -v -run '^TestDaemonSurvivesDesktop$' .` — require the original child to accept input after takeover.
- [x] `GOCACHE=/tmp/qrouton-go-cache make check`

Verified on Linux with the real Rust process and a headless desktop. Killing the desktop left the original child accepting input after takeover and reconnect. Quitting normally let another desktop type into both the conversation and the shell without waiting for grace. The daemon refuses to replace itself while a session is running or starting.

### See

- [ ] Watch a running conversation at a narrower width. The desktop keeps its columns. Take over the conversation and type into the desktop's neighbouring shell. Close and reopen the desktop. Both children should still be there.

Review then changed three things. A build mismatch replaces an idle daemon, still never a busy one. A window whose daemon dies finds or starts the next, at most three times. A terminal launch refreshes the environment and applies edits to `config.json`.

## Closing checklist

- [x] Run `git diff --check` and confirm no changes under `internal/desktop/frontend/`.
- [x] Check the probe build directory is ignored, the lockfile is tracked and the fixture left no listeners or children.
- [x] Update the lifecycle and dependency notes in `AGENTS.md` to match what ships.

## Review

Read the branches in order. Each pull request starts at the preceding one.

| Change | Pull request | Implementation |
| --- | --- | --- |
| Explicit session targets | [#135](https://github.com/kieranajp/qrouton/pull/135) | `a1ef0b5` |
| Connection lifetime | [#136](https://github.com/kieranajp/qrouton/pull/136) | `5128c91`, `ff351ed` |
| Independent views | [#137](https://github.com/kieranajp/qrouton/pull/137) | `92d6d8a` |
| Terminal control | [#138](https://github.com/kieranajp/qrouton/pull/138) | `7f77f54` |
| Rust probe | [#139](https://github.com/kieranajp/qrouton/pull/139) | `137733f` |
| Daemon lifetime | [#140](https://github.com/kieranajp/qrouton/pull/140) | `1048061` |

The desktop connection lives in [connection.go](../../internal/desktop/connection.go). The [process test](../../daemon_survival_test.go) uses the [Rust probe](../../probe/README.md). The full Linux check passed on rerun, including all 658 browser tests. The first run failed the stage icon and diagram viewport measurements. No frontend files changed. The native window check above remains open.

## Blockers

No open design questions. Verification requires the Go toolchain declared in go.mod, the desktop build prerequisites and Rust with Cargo. Check `go version` and `cargo --version` before running their respective phases.
