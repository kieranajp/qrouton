# Develop qrouton

Run Make from the repository root. Start with `make help`. The
[working agreement](../AGENTS.md) has the handoff checks and the
[design decisions](decisions.md) explain the boundaries behind them.

## Build the desktop

Use Git, Make, [Go 1.27](../go.mod) and what the [GPUI build](../desktop/README.md#build-and-test) needs.
On Ubuntu 24.04, install the [native dependencies used in CI](../.github/actions/setup-linux/action.yml).

On macOS use Xcode’s command line tools. Then on either platform run

```sh
make build window-build
./qrouton
```

This can attach to your running daemon. For an isolated setup, follow
[Testing first run](first-run.md). Changing the config path alone still
shares the daemon.

## Install from source

`make install` builds and installs `qrouton` in `~/.local/bin` and the window it
opens, `qrouton-window`, in `~/.local/lib/qrouton`. Set `BINDIR` to move both.
It also removes a `qrouton-gpui` that an earlier build left in that folder.
Close windows from development builds first. One with the old name cannot
reconnect or restart afterwards. Run `make uninstall` with the same destination
to remove both.

Neither touches the [systemd service](sessions.md#keep-the-daemon-running).
If your service runs the installed binary, an idle daemon takes up a new
build at the next launch. A build without `VERSION` never turns the service
on by itself. Run `qrouton possess enable` from the build you want it to run.

## Change the right source

| Task | Edit | Rebuild |
| --- | --- | --- |
| Daemon API | [Protobuf schemas](../proto/qrouton/v1/), [Go adapters](../internal/api/) and affected clients | `make proto` then `make proto-check` |
| Session instructions and runner setup | [Prompt sources](../prompts/), [scripts](../internal/launch/scripts/) or [runner definitions](../internal/launch/runner.go) | `make build` |

Commit regenerated Go under `internal/api/gen/` with its sources.

Keep one owner for each path, label or enum. Derive other copies from it.
In Go put user-facing text in the package’s `strings.go`, define sentinel
errors in `errors.go` and wrap with `%w` so callers can match them.

Default to no comment. Explain a surprising constraint in one line, two
for a real trap. Leave out change history and pointers to other code.
`make comment-check` checks the [mechanical limits](../comment-discipline.json)
for Go. Review the wording yourself.

## Choose a test

Run the smallest check that exercises the change.

- For a Go package, try `go test ./internal/session -run TestRepoStats`.
  Use `make test` for all Go packages without the race detector.
- For prompts, start with `go test ./prompts ./internal/launch ./internal/evalharness`.
  [Prompt evaluations](../eval/README.md) run authenticated CLIs, even
  with `--no-judge`. They are opt-in.
- For GPUI or a shared protocol change, run `make window-check` for Rust
  tests and a private daemon integration run. For changes to how a window
  recovers its daemon, run `make window-crash-check`.

Tests never reach your own systemd, shell or daemon. `testenv` puts stand-ins
in their place, and a lookup that misses them panics. The `service` job in CI
runs the real ones on a throwaway account.

`make check` checks protobuf generation, comments, Go tests under the race
detector, vet, the launcher build, formatting and whitespace. `make ci` adds
the headless check and needs Docker. The race detector needs a C compiler.
[CI](../.github/workflows/ci.yml) runs GPUI and Ubuntu packaging separately.

## Inspect the interface

Follow the [desktop build instructions](../desktop/README.md#build-and-test)
for Rust, protoc and platform prerequisites. Use `make window-run` for a
disposable workbench or [launch the local desktop](../desktop/README.md#create-or-resume-a-session)
with real sessions. The [design guide](qrouton-design-guide.md) describes
the intended interface. The New look boards govern drawn
screens except for [Known corrections](qrouton-design-guide.md#known-corrections).
Use the guide for details the boards omit and preserve existing behaviour
where both are silent.

## Try an upgrade

On Linux, `build/linux/upgrade-sandbox.sh OLD NEW` opens a shell that cannot
reach your daemon, agents or systemd. Each argument is a folder holding
`qrouton`, and `qrouton-window` if that build has one. Run `install-new`
inside to replace the old programs as a package manager would. It needs
`bwrap`. Run it with `--self-test` first to check the isolation.

## Check packaging

`make app` builds the macOS app and `make archive` packages it. They need the
[tools CI installs](../.github/actions/setup-macos-window/action.yml), and either
`VERSION` or a clean checkout. `make app-check` builds and checks the app.
The window sets the oldest macOS the app runs on. Go stamps the launcher with
an older one. CI builds the app for a release and on a manual run, which keeps
it for 14 days. Pull requests only run the Go tests on macOS.

On Ubuntu 24.04 use `make deb-check`, which needs protoc, Rust, the packages in
the [CI setup](../.github/actions/setup-linux/action.yml) and `cargo-about` 0.9.3.
It collects the notices of the linked crates. A licence missing from
[about.toml](../desktop/about.toml) stops the build. So does a crate update
that changes a licence file listed there.

`build/linux/verify-desktop.sh PACKAGE` needs Docker and a package numbered above
0.21.0. It opens windows in containers, upgrades the published 0.21.0 to that
package while an agent runs, and opens a 0.21.0 window on the new daemon.
Screenshots go beside the package. CI runs it on `main`, on pull requests that
touch `desktop/`, `rpc-rs/`, `proto/`, `build/`, `.github/` or the launcher’s own
Go files, and on a manual run, which also keeps the package for 14 days.

For the two static Linux archives use
`make headless`. Packages built without `VERSION` use 0.0.0 and skip update
checks.

## Release

A pre-release starts the [release workflow](../.github/workflows/release.yml).
It builds every package and uploads them to that pre-release, which qrouton
never announces. The `publish` job then waits for your approval. Once
approved, it checks the files, updates the Homebrew cask on `main` and marks
the release as latest, so open windows offer the update.

Set up the approval once. Under **Settings → Environments** create `release`,
tick **Required reviewers**, add yourself and leave **Prevent self-review**
off. `publish` refuses to run without a required reviewer.

1. Run `gh release create vX.Y.Z --prerelease --generate-notes` from an
   up-to-date `main`. GitHub runs the workflow as it was at the tagged commit.
   A commit from before this workflow updates Homebrew without approval.
2. When the builds finish, try the packages from the pre-release.
3. Open the run, choose **Review deployments** and approve or reject `release`.
   After rejecting, run `gh release delete vX.Y.Z --cleanup-tag`.
   `publish` refuses a version older than the one already out.

A normal release builds nothing, but open windows offer it straight away. Run
`gh release edit vX.Y.Z --prerelease`, then re-run all jobs. If `publish` fails,
re-run only the failed jobs. It continues from where it stopped.

To roll back, stop the notice, then revert the cask commit on `main`.

```sh
gh release edit vOLD --latest
gh release edit vX.Y.Z --prerelease
```

Nobody who has updated moves back by themselves. Release a fixed version.
