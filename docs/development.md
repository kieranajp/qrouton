# Develop qrouton

Run Make from the repository root. Start with `make help`. The
[working agreement](../AGENTS.md) has the handoff checks and the
[design decisions](decisions.md) explain the boundaries behind them.

## Build the default desktop

Use Git, Make, [Go 1.27](../go.mod), Node.js 22 with npm and a C toolchain.
On Ubuntu 24.04, install the [native dependencies used in CI](../.github/actions/setup-linux/action.yml).

```sh
sudo apt install build-essential pkg-config libgtk-4-dev libwebkitgtk-6.0-dev
```

On macOS use Xcode’s command line tools. Then on either platform run

```sh
make build
./qrouton
```

This launches Wails and can attach to your running daemon. For an isolated
setup, follow [Testing first run](first-run.md). Changing the config path
alone still shares the daemon.

## Install from source

`make install` builds and installs `qrouton` and `qrouton-gpui` together in
`~/.local/bin`. Set `BINDIR` to install elsewhere. Run `make uninstall` with
the same destination to remove both executables.

Run `qrouton --desktop gpui` to open GPUI from the installed launcher.
Plain `qrouton` opens Wails. In addition to the Wails toolchain above,
installation requires Rust, protoc and the platform packages listed in the
[GPUI build instructions](../desktop/README.md#build-and-test).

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

`make check` checks protobuf generation, comments, Go tests under the race
detector, vet, the desktop build, frontend checks, formatting and whitespace.
`make ci` adds Rust probe and headless checks and needs Rust and Docker.
[CI](../.github/workflows/ci.yml) runs GPUI and Ubuntu packaging separately.

## Inspect the interface

**Wails.** Run `QROUTON_INSPECT=1 ./qrouton` after `make build`. Right-click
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

## Check packaging

`make app` builds the macOS app and `make archive` packages it. On Ubuntu
24.04 use `make deb-check`. For the two static Linux archives use
`make headless`. `make windows` cross-compiles the Windows zip from any host,
and `make windows-check` drives it on Windows. Packages built without `VERSION` use 0.0.0 and skip update
checks. Creating a GitHub release triggers the [release workflow](../.github/workflows/release.yml),
which publishes packages and updates the Homebrew cask.

## Work on Windows support

Put what Windows and the Unixes answer differently in
[`internal/hostos`](../internal/hostos/) or a `_windows.go` file.

- A tab is a ConPTY and a job object holding its process tree. A daemon that
  crashes takes its sessions with it.
- `qrouton.exe` stays a console program, because its own subcommands run
  inside terminals. The daemon and each window get a hidden console.
- The socket directory is private by its access list, since file modes say
  nothing there. The daemon has no SIGTERM to be sent, so
  `qrouton possess stop` is its only clean stop.
- GPUI has no Windows build, so `--desktop` is absent.

Most Go tests assume `/bin/sh`. CI’s Windows jobs vet every package except
core and desktop, run the tests of what differs, then start a session in the
packaged app with a stand-in agent.
