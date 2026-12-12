# Try the workbench from Rust

The probe speaks the same gRPC protocol as the desktop. It builds its client from
[the schemas](../proto/qrouton/v1). You'll need Rust 1.85 or newer and `protoc`
with its standard includes (tested with 3.21). Set `PROTOC_INCLUDE` if they live
outside the compiler's usual search path.

From the repo root, with the [desktop prerequisites](../README.md) installed, run

```sh
cargo test --locked --manifest-path probe/Cargo.toml
cargo build --locked --manifest-path probe/Cargo.toml
make front
QROUTON_TEST_PROBE="$PWD/probe/target/debug/qrouton-probe" \
  go test -count=1 -run '^TestRustProbe$' -v ./internal/desktop
```

[The test](../internal/desktop/probe_test.go) opens a private socket on the
test server. It runs the probe as a second client, drives the same PTY and
checks the bytes it missed while disconnected.

## Talk to a running server

Read `socket` from `/tmp/qrouton-sock/$(id -u)/active-workbench.json` and
replace the final `.sock` with `.grpc`. Leave the control socket to the agent.

Run `probe/target/debug/qrouton-probe SOCKET [PROTOCOL]`. It connects before
reading stdin and prints one JSON reply per line of input. An incompatible
protocol prints the server's refusal and exits unsuccessfully.

| Command | What it does |
| --- | --- |
| `hello` | Print the instance and client ids. |
| `show SLUG` | Load a session and watch it. |
| `watch SLUG` | Switch to a loaded session. Omit the slug for the dashboard. |
| `list` | List this session's terminals. |
| `attach ID` | Observe a terminal. The probe follows one at a time. |
| `read` | Wait up to ten seconds for replay, live bytes or exit. Offsets count bytes even when displayed text has replacement characters. |
| `acquire COLS ROWS [takeover]` | Start an idle PTY or take control. Use `takeover` to displace another driver. |
| `resize COLS ROWS` | Change the PTY size. |
| `write TEXT` | Send a line, including a final newline, once. |
| `release` | Give up control and keep watching. |
| `detach` | Stop watching the terminal. |
| `disconnect` | Drop the connection and remember the cursors. |
| `reconnect` | Resume the event stream and attached terminal. A new server instance starts on the dashboard. |

For example, to observe a terminal in an already loaded `octopus` session, start
the probe and enter these lines. Replace `ID` with a terminal id from `list`.

```text
hello
watch octopus
list
attach ID
read
disconnect
reconnect
read
detach
```

The first read shows retained output. Let the terminal print something while
disconnected. The second read should start at the first reply's `next` offset,
unless the terminal has already discarded those bytes and sets `reset`.
