# Try Qrouton in GPUI

Run `make trial-run` from the repository root. The trial opens a dashboard on a
private Go daemon. Click **harbour** or **orchard** to see its tabs. Close the
window or use **Quit** to stop the fixture and remove its temporary directories.
The fixture uses a shell that echoes input in place of a coding agent.

Choose **+ New Shell** to start a real interactive shell in the temporary
session. Click a pane to type. If another window controls that terminal you can
select and copy, and Paste stays disabled. Drag the divider to resize. The ×
beside a shell closes just that tab and can stop its process.

Use `make trial-run REPEAT=1` to open three windows in succession on the same
daemon. Run `echo $$` in a shell, close the window and select the same session
and tab. Repeat with **Quit**. The PID should stay the same. In a separate shell,
`exec sh ./burst.sh` exercises scrollback and leaves a final line with exit code 7.
The fixture is removed after the third window closes.

To try the connection error and Retry, run the built client with an unused
socket path.

```sh
trial/target/debug/qrouton-gpui "$PWD/trial/target/missing.grpc"
```

The client requires an absolute `.grpc` path and never discovers or starts a
daemon. Use only a disposable workbench. Showing a session can load it.

## Build and test

Install Go 1.27, Node.js with npm, Make, rustup and protoc. The Go fixture links
the desktop and builds its frontend. The trial has its own Rust 1.100.1 toolchain
and lockfile. Run its Cargo commands from this directory. The probe still builds
on Rust 1.85.

- On Arch Linux the build used `protobuf` 37.1, `gtk3`, `webkit2gtk-4.1`,
  `libxcb`, `libxkbcommon`, `libxkbcommon-x11`, `wayland` and
  `vulkan-icd-loader`. Install a Vulkan driver and a system font. The build
  enables Wayland and X11. The window ran on Wayland under isolated Sway with
  Mesa llvmpipe from `vulkan-swrast`.
- On macOS use a graphical login, Xcode with the Metal tools, and Homebrew
  `protobuf`. Check `xcrun -f metal` and `xcrun -f metallib`. Apple Silicon
  dependencies resolved on Linux. Native compilation and launch still need a Mac.

If protoc cannot find `google/protobuf/timestamp.proto`, set `PROTOC_INCLUDE`
to the directory containing `google/`. Use `/usr/include` on Arch or
`"$(brew --prefix protobuf)/include"` on Homebrew.

From the repository root on either system, run

```sh
(cd trial && cargo fmt --check && cargo build --locked)
make trial-check
make probe-check
make trial-run
```

`trial-check` runs without a display and supplies the private sockets required
by the Rust integration tests. One test waits for the daemon’s 30-second
client identity grace period to expire. Use `cd trial && cargo test --locked --lib`
for a quick check while editing the view.
