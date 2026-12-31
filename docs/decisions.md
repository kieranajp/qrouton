# Decisions behind qrouton

## Let the work determine the repositories

A person can open a session before they know every service a change
touches. A new session needs [one editing repo](../internal/assembly/check.go).
Sessions that already have none must still open. GPUI can also switch
them to guided without adding one.
[Adding a repo](../internal/assembly/picker_test.go) should leave the agent
running. A change of workflow has its own handoff.

Show the cached repository list immediately. A slow GitHub owner should
leave the rest usable. [Refresh](../internal/core/repos.go) cancels the
previous request, drops events from older generations and lets the user
retry failed owners. [Tests](../internal/core/repos_test.go) cover late
events, timeouts and retaining the displayed list on credential failure.

The [session layout](../internal/sessionpaths/sessionpaths.go) is shared
by several processes. [Assembly](../internal/session/session.go) publishes
the manifest after the worktrees and thoughts link exist. Subsequent
writers take the [manifest lock](../internal/session/manifest.go) across
load, mutation and atomic replacement so concurrent edits survive.
[Cleanup](../internal/session/lifecycle.go) checks the slug before deleting
anything. It refuses a checkout reached through a link inside the session,
because git would delete the worktree the link points at. It also refuses when
permissions hide whether there is a link. A session folder that is itself a
link loses only the link. The manifest goes
last, so a failure before that stays listed and can be retried. Only removing
the folder itself comes after it, and a failure there leaves an unlisted
folder. The session owns the link to its documents, so removing the session
leaves the documents in their own folder.

## Keep the provider in charge of the conversation

People bring a CLI with its own interaction model, credentials and history.
Run it as an interactive child. Render terminal bytes and use
[runner hooks](../internal/launch/runner.go) for activity. Never parse a
model’s prose to decide that it has finished or choose a reply.

Selection and typing are separate. A person may be halfway through a
prompt when an agent opens a document or a build. Show it beside the
conversation, keep the keyboard in place and let background tabs show
their state. [Window tools](../internal/mcpserver/windows.go) and
[GPUI interaction tests](../desktop/tests/interactions.rs) cover that split.

Saving a spec answer, audit decision or to-do updates the document.
[Only an explicit send action](../internal/core/answers_test.go) submits
the fixed line for its kind. Check for a changed file before saving.
When delivery is uncertain, let the user check the terminal before retrying.

## Keep delegation bounded and approval with the user

The [orchestrator](../prompts/orchestrator.md) handles the conversation.
Leads own larger tasks and delegate narrow questions to specialists.
Keep writes serial in this repo. Read-only investigations can run together.

[Agent definitions](../prompts/agents_test.go) give leads inherited tools.
Specialists declare their tools and omit both `Agent` and `Task` to end
the tree there. [Codex launch](../internal/launch/runner_test.go) allows
the two levels below the root and respects a higher setting.

Only the person in the main conversation can approve the next step.
Route questions back to them. A completed plan or a delegate’s report
cannot grant permission to implement. During [research](../prompts/agents/qrouton-research-lead.md),
pass approved questions and safe code pointers. Withhold the ticket, the
intended solution, `qrouton.json` and `.qrouton/brief.md` so researchers
can test the assumptions independently.

## Resume from disk

Reconcile the plan and session brief with the commits and working tree.
The [document creator](../internal/artefact/artefact.go) records provenance.
Keep progress and remaining checks in the plan so a new conversation can
continue even after the provider loses context. Preserve the selected runner
and profile and use the [provider’s resume arguments](../internal/launch/runner.go).
Switching to guided deliberately starts fresh with a written handoff.

[Launch](../internal/launch/assets.go) and [eval](../internal/evalharness/materialize.go)
use [the same stamper](../prompts/stamp.go). A launch selects the session
mode. Evals use the orchestrator and a snapshot of the prompt sources.
Fixtures use real session manifests. The stamper owns `.qrouton/prompts/`
and protects unmarked user files and links outside it. A launch
refuses a link or a file where `.qrouton/`, its `scratch/` or a folder in its
`prompts/` should be, because a link would take prompts or agents' work out
of the session. Provider-specific agent definitions stay separate.

This checkout’s `CLAUDE.md` and `.claude` link to the shared repository
instructions and skills. Expose only the development and eval skills
directly. Workflow templates need [rendering](../prompts/render.go) before
a runner can use them in a generated session.

## Let windows come and go

The [Go core](../internal/core/core.go) owns processes and tabs. Both
desktops connect over [gRPC](../internal/api/server.go). A closing window
releases its client connection and leaves the daemon running. Keep Wails
imports out of core and the [window port](../internal/workbench/workbench.go)
so headless builds and tests can run without desktop libraries.

- Each terminal has a [single driver](../internal/api/terminals_test.go).
  Keyboard focus can move between terminals without resizing the other one.
  Keep [input ordered](../internal/desktop/input.go). Only a refusal that
  proves non-delivery permits a retry. Terminal replies and mouse reports
  require the original grant and must never take control.
- A window gives its [launcher](../internal/launch/detach.go) one of three
  answers. It is ready, it cannot draw, or it failed because the daemon refused
  it. Only a window that cannot draw, ends or stays silent makes another desktop
  worth trying, since both would meet the same daemon. A
  [fallback](../gpui.go) opens Wails only when nobody named a desktop. Someone
  who names one wants that one or an error.
- A slow viewer must never stall the child. [Pace each viewer](../internal/api/pacing_test.go)
  separately. Acknowledge parsed output, replay retained bytes on reattach
  and reset at a gap with the [saved input modes](../internal/core/modes.go).
  Deliver exit after held output. [Reconnect](../internal/api/reconnect_test.go)
  can reuse an event cursor only within the same server instance.
- The [launcher](../daemon.go) receives credentials in the environment.
  Check [socket ownership](../internal/workbench/socket.go) before sending
  it. During replacement, close admission before checking for work and
  wait for the successor to publish. A failed replacement must reopen
  admission on the old daemon.
- A [restart over running work](../restart.go) stops the agents only once the
  new daemon has published, so a build that cannot start costs nothing. That
  daemon starts no session until the old one’s control socket closes, which
  comes after every runner has gone. Until then a window may not start one
  either, because two runners would write one conversation.
- A daemon that [systemd runs](../daemon_managed.go) and one that a launcher
  starts never displace each other. A login start takes no launch lock, so
  whichever [claims the endpoint](../internal/workbench/socket.go) first keeps
  it and the other exits. Take a ticket or the browser port only inside the
  claim. A launcher whose daemon loses looks again and uses the winner.
- [systemd restarts its own daemon](../internal/service/service_linux.go) for
  a new build. It cannot adopt a process that the old daemon started, and a
  special exit code would leave nothing to recover if the restart failed.
  The old daemon first refuses new work and checks that the new build runs.
- That [startup check](../daemon_managed.go) is a rehearsal: it starts a daemon
  on sockets of its own and stops where it would publish. The
  [running daemon](../daemon_installed.go) uses it to learn what an install
  left behind, so later releases must keep the command and its answer’s fields.
  Never have it publish, take the launch lock, or do a daemon’s background work.
- Nobody’s terminal gives that daemon an environment, so
  [something that needs one](../internal/environ/resolve.go) has the
  [account’s shell](../internal/shellenv/shellenv.go) supply it. Running the
  shell at login would be too early for a desktop’s agent sockets, and a slow
  profile would delay the endpoint. Wait for it before taking a lock or
  setting a time limit. The launch path never waits.
- The [SSH relay](../internal/remote/relay.go) connects to an existing
  daemon. Keep [remote windows](../internal/desktop/remotelink.go) on the
  chosen host. A remote daemon must never direct local file operations
  or restart the local app.
- A [link](../internal/link/server.go) is a process apart from every command
  and window that uses it, so closing one never cuts off another. It ends
  with its last holder. Holders share one `ssh` sign-in, because a password
  asked for each window is unusable, and each client still gets its own
  relay. Only the link retries. Two retry policies could repeat a refused
  sign-in until the host blocks the address. An automatic attempt never
  asks, and a question goes only to the holder who asked for the attempt.
  An attempt that may ask takes over from one that may not, whose refusal
  would stop the link before a person could answer.
- [Changing machine](../desktop/src/machines.rs) opens a new window in a
  process of its own, and the old one goes once that is up. It never touches
  the connection it leaves, so a cancel or a failure costs nothing. The old
  window holds the new host’s link until then, so nobody is asked twice.
  Going back to this computer is always the user’s choice.

## Keep browser starts private

Setting `browserStart.origins` enables the [browser API](../internal/api/browser.go)
on loopback, port 7477 by default. It can start an agent, so keep the Host
check, the live Origin allowlist and the `X-Qrouton-Token` check in order.
The [token](../internal/config/browser.go) lives in `browser-token` beside
`config.json` with mode 0600. Never log it.

`POST /v1/sessions:start` accepts strict JSON up to 128 KiB.
`GET /v1/sessions` and `GET /v1/sessions/{slug}` expose only sessions
started by the [same origin](../internal/api/browser_test.go). Calls
without an Origin have their own scope. An inaccessible session and a
missing one both return 404.
