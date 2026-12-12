---
kind: spec
title: One workbench, several clients
research:
---

# One workbench, several clients

## End state

You leave a build running on the laptop in one session, check another on the phone and come back to open a shell. The shell opens beside the build. The phone can watch the build without making the terminal forty columns wide. Close both and the agent carries on.

## Scope

**In:** The part of [the split](https://github.com/kieranajp/qrouton/issues/104) worth settling before a second client depends on the wire. One user, one daemon per host, several clients. Prove it locally with the existing desktop and a small Rust client speaking gRPC over a Unix socket.

**Out:** The GPUI and mobile interfaces, remote access and authentication, and changes to the agent's control socket. The runner stays an opaque interactive child.

## Open questions

None.

## Decisions

### Q1 — Who can type into a terminal?

Chosen: B. Give each terminal one driver. Anyone can watch. Only the driver can type or resize the PTY. The user can explicitly take over the conversation on the phone while the laptop keeps driving the shell beside it.

Rejected: A. Let everyone write and resize. A PTY has one size. Even [attaching with a size](../../proto/qrouton/v1/terminals.proto) can make a running editor repaint.

Rejected: C. Give the whole session one driver. Answering the agent would take every terminal in the session with it.

```text
Attach(terminal_id, optional from_offset) -> ()
Detach(terminal_id) -> ()
AcquireControl(terminal_id, size, takeover) -> generation
Write(terminal_id, generation, data) -> ()
Resize(terminal_id, generation, size) -> ()
ReleaseControl(terminal_id, generation) -> ()
```

An observer can attach before the first byte. Only acquiring control can start an idle terminal through this interface. A takeover invalidates the previous generation before accepting input. Delayed keystrokes from the old driver fail even if it has since taken control back.

### Q2 — Whose viewport should the agent hear about?

> 2 really doesn't matter in practice. I've never had a situation where current viewport state mattered

Chosen: Leave [viewport reporting](../../internal/core/documents.go) as it stands. A second client opening the document can clear the measurement. The split can live with that.

Rejected: Tracking each client's visible lines to pick the driver's view or show the agent every view. Neither solves a problem we've encountered.

### What the clients share

**A session owns its tabs. A client chooses what to look at.** Keep the worktree, agent, PTYs, tab list and documents on the host. Each client remembers its own session, selected tab, navigation history and scale. The daemon needs to know which session a focused client is watching to decide whether to chime. It can forget that on disconnect.

[OpenShell](../../internal/core/core.go) looks up the session on screen when the call lands. Follow [OpenDocumentAt](../../internal/core/windows.go) instead. Pass the slug the caller had when the user clicked. An unloaded session fails the call.

```text
OpenShell(session) -> window_id
OpenDocument(session, name, optional line) -> window_id
```

Rejected: Serialising calls to Show and OpenShell. Another client can still get a Show between them.

**Watching costs only the output you ask for.** Keep one ordered stream per client. Everyone gets the session list and attention changes. Subscribe to details by slug. [The hub](../../internal/api/hub.go) already targets replay. Target live bytes and exits at attached clients too, and bound each queue by bytes as well as event count.

Rejected: Filtering on the phone. The build has already crossed the wire and competed with the request for attention.

**Copy goes to the client that asked.** Route user actions by the caller's client id. If it can't fulfil the request, say so. Use [versioned asset reads](../../proto/qrouton/v1/assets.proto) for a file on another machine. A chime can still reach every interested client.

Rejected: [The newest capable client](../../internal/api/client.go). Opening a second desktop changes whose clipboard gets overwritten.

**A client can leave without taking its work with it.** Hello returns a daemon instance id alongside the client id. Resume a stream by sequence only within that instance. On first connection, Resync or a new instance, subscribe first, buffer events, then fetch a snapshot carrying the sequence it covers. Apply later events in order. Reattach terminals by byte offset within the same terminal lifetime.

Drop subscriptions and fail outstanding client calls when the stream goes away. Hold control for a short grace period so a reconnect with the same client id can reclaim it. An explicit takeover still wins. When the grace period ends, retire the id and release any control it still holds. A protocol mismatch leaves the daemon running and tells the user which versions disagree.

Rejected: Restarting the daemon to suit a new desktop. [Shutdown](../../internal/core/core.go) stops every session.

## How we'll know

Keep the Wails bindings stable while its Go adapter supplies explicit targets. Negotiate the new attachment rules before changing what an existing Attach means. Run the Rust probe alongside the desktop. Show a different session on each. Open a shell from the desktop and check its working directory. Have the probe watch the conversation at a different width. The PTY must keep its size and refuse the probe’s input. Take over the conversation from the probe. The desktop must still drive the shell, and a delayed write from the desktop to the conversation must fail.

Drop the probe mid-build, reconnect past the event backlog and compare the replay with the retained bytes. Kill the desktop. The probe must still find the same child running and be able to take control. Connect a client speaking an incompatible protocol and check the child again.
