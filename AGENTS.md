# Working on qrouton

qrouton runs a coding CLI in a terminal and gives it a session spanning repos.
The Go daemon owns live sessions. Closing a desktop leaves them running.

## Protect the checkout

- Preserve unrelated edits. Keep one writer at a time in this repo.
- A new session needs an editing repo. Older sessions can have none.
  Use session branches for editing repos.
  Leave reference worktrees detached at their pinned commits and read-only.
- Share bare mirrors under `<root>/.mirrors`. Keep session worktrees under
  `<session>/src`. Cleanup removes them, so validate paths before use.
- Write `qrouton.json` last. Its presence makes a session discoverable.
  For later edits use `session.UpdateManifest` across the whole change.
  Its lock deadlocks on re-entry. Clone and check out before taking it.

## Protect running sessions

- Keep `internal/core` independent of the desktops. GPUI is the default.
  Wails is about to be removed, so add nothing to it or for it.
- Use `workbench.SocketDirectory` for private sockets and locks. Never log
  launch requests or environments. They can contain credentials.
- Replace a daemon only through `Core.Replace`. It blocks new starts before
  checking for live agents, tab processes and starts already in flight.
  `core.StopWork` skips the check for work, only for a user who chose that.
  Agents then stop after the successor has published, never before.
  Never force-stop a shared daemon to test a build.
- One window drives each terminal’s input and size. Opening a tab must
  leave the keyboard where the user put it. Never replay uncertain input.
- Keep provider output opaque. Preserve conversation resume. Never infer
  completion or type into a conversation on the agent’s behalf.
  Only explicit document controls may send their fixed lines.

## Change the source

- Edit `prompts/` and `internal/launch/scripts/`. Launch and eval share
  `prompts.Stamp`. Keep user-owned files and links intact when stamping.
- Edit schemas in `proto/qrouton/v1/` and run `make proto`. Change Go
  bindings or their generator for the Wails bridge. Run `make front`
  before direct Go checks in a fresh checkout or the embeds will be missing.

## Read for the task

- [Build, test and debug](docs/development.md) for toolchains and generated files.
- [Design decisions](docs/decisions.md) for delegation, approvals and terminal control.
- [Sessions](docs/sessions.md) for storage, recovery, upgrades and SSH.
- [GPUI design guide](docs/qrouton-design-guide.md) for visual work.
  New look boards take precedence except for the guide’s Known corrections.

## Before handoff

Match checking to risk. Add one focused regression test for each behaviour
change. Deletions, renames and moved code need no new tests. Move a test only
when it is the sole cover for behaviour we are keeping.

While working, run the tests for the packages you touched. Before handoff,
run `gofmt` on changed Go files and `make check` once from the root. For GPUI
or shared client protocol changes, also run `make gpui-check` once.

Leave package, upgrade and cross-platform checks to CI unless you changed them.
Break code on purpose only to check a test that guards against losing work.
If checking takes longer than the change did, stop and say so.
