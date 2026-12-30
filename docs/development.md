# Develop qrouton

Run Make from the repository root. Start with `make help`. The
[working agreement](../AGENTS.md) has the handoff checks and the
[design decisions](decisions.md) explain the boundaries behind them.

## Build the desktops

The default desktop is GPUI, and Wails is the fallback. `qrouton` holds Wails
and starts `qrouton-gpui` from its own folder, so you build both.

Use Git, Make, [Go 1.27](../go.mod), Node.js 22 with npm and a C toolchain.
GPUI also needs Rust, protoc and the platform packages in its
[build instructions](../desktop/README.md#build-and-test).
On Ubuntu 24.04, install the [native dependencies used in CI](../.github/actions/setup-linux/action.yml).

```sh
sudo apt install build-essential pkg-config libgtk-4-dev libwebkitgtk-6.0-dev
```

On macOS use Xcode’s command line tools. Then on either platform run

```sh
make build gpui-build
./qrouton
```

This opens GPUI and can attach to your running daemon. Without
`make gpui-build` there is no `./qrouton-gpui`, so it opens Wails and says so.
Build both again after a protocol change, because an old `./qrouton-gpui` is
still the one that opens.

For an isolated setup, follow [Testing first run](first-run.md). Changing the
config path alone still shares the daemon.

## Install from source

`make install` builds and installs `qrouton` and `qrouton-gpui` together in
`~/.local/bin`. Set `BINDIR` to install elsewhere. Run `make uninstall` with
the same destination to remove both executables.

Neither touches the [systemd service](sessions.md#keep-the-daemon-running).
If your service runs the installed binary, an idle daemon takes up a new
build at the next launch. A build without `VERSION` never turns the service
on by itself. Run `qrouton possess enable` from the build you want it to run.

Run `qrouton` to open GPUI, or `qrouton --desktop wails` for Wails.

## Change the right source

| Task | Edit | Rebuild |
| --- | --- | --- |
| Wails page or shared HTML | [Svelte and Vite sources](../internal/desktop/frontend/src/) | `make front` |
| Bound methods, events or page constants | [Go services](../internal/desktop/services.go) or [bridge generator](../internal/desktop/bridge/main.go) | `go generate ./internal/desktop/bridge/` then `make front` |
| Daemon API | [Protobuf schemas](../proto/qrouton/v1/), [Go adapters](../internal/api/) and affected clients | `make proto` then `make proto-check` |
| Session instructions and runner setup | [Prompt sources](../prompts/), [scripts](../internal/launch/scripts/) or [runner definitions](../internal/launch/runner.go) | `make build` |

`make front` installs the locked npm dependencies when needed and builds
the pages into `internal/desktop/assets/` and `internal/share/assets/`.
Go embeds these files at compile time. An empty tree breaks direct Go
commands. The headless server still embeds the shared page.

Commit regenerated Go under `internal/api/gen/` and bridge changes in
`internal/desktop/frontend/src/lib/bridge/generated.js` with their sources.
The bridge also generates the test palette. Leave built pages and the
palette out of Git.
The [page JSON tests](../internal/api/pagejson_test.go) cover the wire format
that Wails reads. Check presence and 64-bit numbers when changing fields.

Keep one owner for each path, label or enum. Derive other copies from it.
In Go put user-facing text in the package’s `strings.go`, define sentinel
errors in `errors.go` and wrap with `%w` so callers can match them.

Default to no comment. Explain a surprising constraint in one line, two
for a real trap. Leave out change history and pointers to other code.
`make comment-check` checks the [mechanical limits](../comment-discipline.json)
for Go and the frontend. Review the wording yourself.

## Choose a test

After `make front`, run the smallest check that exercises the change.

- For a Go package, try `go test ./internal/session -run TestRepoStats`.
  Use `make test` for all Go packages without the race detector.
- For Wails, run `npx playwright install chromium` once in
  `internal/desktop/frontend/`. From the root, run `make front-check`
  for Svelte checks and the unit and browser suites. To run just the
  browser tests, first run `go generate ./internal/desktop/bridge/` from
  the root to restore the fixture palette after a clean. Then run
  `npm run test:browser` in the frontend directory.
- For prompts, start with `go test ./prompts ./internal/launch ./internal/evalharness`.
  [Prompt evaluations](../eval/README.md) run authenticated CLIs, even
  with `--no-judge`. They are opt-in.
- For GPUI or a shared protocol change, run `make gpui-check` for Rust
  tests and a private daemon integration run. For changes to the build
  split, `make gpui-boundary-check` builds the client and server separately.

Tests never reach your own systemd, shell or daemon. `testenv` puts stand-ins
in their place, and a lookup that misses them panics. The `service` job in CI
runs the real ones on a throwaway account.

`make check` checks protobuf generation, comments, Go tests under the race
detector, vet, the desktop build, frontend checks, formatting and whitespace.
`make ci` adds Rust probe and headless checks and needs Rust and Docker.
[CI](../.github/workflows/ci.yml) runs GPUI and Ubuntu packaging separately.

## Inspect the interface

**Wails.** Run `QROUTON_INSPECT=1 ./qrouton --desktop wails` after `make build`. Right-click
to inspect the webview. Production builds omit the inspector. Inspect mode
logs WebGL renderer creation, loss and fallback to
`~/.cache/qrouton/webgl.jsonl` or under `$XDG_CACHE_HOME`.

**GPUI.** Follow the [desktop build instructions](../desktop/README.md#build-and-test)
for Rust, protoc and platform prerequisites. Use `make gpui-run` for a
disposable workbench or [launch the local desktop](../desktop/README.md#create-or-resume-a-session)
with real sessions. The [design guide](qrouton-design-guide.md) describes
the intended interface during migration. The New look boards govern drawn
screens except for [Known corrections](qrouton-design-guide.md#known-corrections).
Use the guide for details the boards omit and preserve existing behaviour
where both are silent.

## Try an upgrade

On Linux, `build/linux/upgrade-sandbox.sh OLD NEW` opens a shell that cannot
reach your daemon, agents or systemd. Each argument is a folder holding
`qrouton`, and `qrouton-gpui` if that build has one. Run `install-new`
inside to replace the old programs as a package manager would. It needs
`bwrap`. Run it with `--self-test` first to check the isolation.

## Check packaging

`make app` builds the macOS app and `make archive` packages it. Add
`WITH_GPUI=1` to put `qrouton-gpui` in the app too, which needs protoc, the
Metal tools, both Rust targets, and either `VERSION` or a clean checkout.
`make app-check` builds and checks the app, given the same variables. A
manual CI run keeps an app with both programs for 14 days.

On Ubuntu 24.04 use `make deb-check`. Add `WITH_GPUI=1` for a package with
both programs, which needs protoc, Rust, the GPUI packages in the
[CI setup](../.github/actions/setup-linux/action.yml) and `cargo-about` 0.9.3.
It collects the notices of the linked crates. A licence missing from
[about.toml](../desktop/about.toml) stops the build. So does a crate update
that changes a licence file listed there.

`build/linux/verify-desktop.sh PACKAGE` needs Docker and a package with both
programs, numbered above 0.21.0. It opens GPUI windows in containers and
upgrades the published 0.21.0 to that package while an agent runs. Screenshots
go beside the package. CI runs it on `main`, on pull requests that touch `desktop/`,
`rpc-rs/`, `proto/`, `build/` or `.github/`, and on a manual run, which also
keeps the package for 14 days. The released `.deb` holds both programs. The
released Mac app leaves GPUI out.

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
