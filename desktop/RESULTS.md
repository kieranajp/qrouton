# GPUI draw measurements

Run the benchmark from `desktop`.

```sh
cargo test --locked --release --test interactions workbench_draw -- --nocapture --test-threads=1
```

Linux 7.3.11, Ryzen 5 5600X, Rust 1.100.1, GPUI 0.3 test window at 1908 × 1030. Each run times 21 updates after three warmups. The table gives the median of three runs' medians in microseconds, with the fastest and slowest sample across those runs. Each sample times watch delivery through the GPUI test dispatcher, including one draw and clear. The test asserts the number of grid renders. This excludes terminal parsing, GPU presentation, compositor scheduling and key-to-pixel latency.

Screen updates feed `qrouton\r\n` into the provider and wake the window with the same snapshot. Renames change one session on a fresh snapshot. The long document and Overview workloads include 30 agents and 1,000 paragraphs. The baseline is commit `899e4f80`, where the window draws the gallery itself and the reader and Overview draw through it. It ran the same harness in the same sitting, with a gallery counter added.

| Sessions, pane | Update | Baseline | Panes as entities |
| --- | --- | ---: | ---: |
| 1, document | screen | 327 (310–438) | 323 (302–441) |
| 1, document | rename | 519 (506–634) | 464 (457–610) |
| 30, document | screen | 407 (390–459) | 401 (386–618) |
| 30, document | rename | 1104 (1090–1679) | 1050 (1040–1612) |
| 200, document | screen | 554 (539–680) | 543 (533–656) |
| 200, document | rename | 4163 (4094–8645) | 4046 (3967–7787) |
| 30, long document | screen | 438 (430–456) | 431 (421–463) |
| 30, long document | rename | 1446 (1423–2552) | 1443 (1424–2267) |
| 30, gallery | screen | 533 (523–607) | 455 (445–595) |
| 30, gallery | rename | 1180 (1164–2014) | 1109 (1094–1689) |
| 30, Overview | screen | 425 (416–442) | 419 (409–435) |
| 30, Overview | rename | 1123 (1114–1744) | 1082 (1068–1650) |
| 30, Overview with accessibility | screen | 1032 (1022–1147) | 1022 (1015–1041) |
| 30, Overview with accessibility | rename | 1162 (1151–1331) | 1165 (1155–1216) |

Every group produces 21 root renders and 21 grid renders. GPUI composes the root even when only a child requests paint. A screen update never notifies the root, and with accessibility inactive it renders no rail, gallery, reader or Overview. A rename notifies the root 21 times and repaints the rail. With accessibility inactive it leaves the open pane alone, except for the long document: nothing drains the benchmark's action queue, so the reader's viewport report is refused and retried on every snapshot. Rebuilding 200 rail rows is the expensive case. The rail keeps all rows reachable by Tab, including offscreen sessions.

With accessibility active, every screen update renders the rail and Overview once, without notifying the root. Tests exercise F6 and Enter before and after activation. These are simulated assistive technology requests. Physical screen readers remain untested.

## Pane ownership

`Workbench` coordinates the window. It accepts daemon snapshots and runs every action. It keeps what spans panes or must outlive them:

- focus, popups, confirmation and which pane has the keyboard
- the Find and note editor, unsaved drafts and pending saves
- which tab is selected and which document is kept beside it
- full-screen state

The gallery, reader and Overview are GPUI entities. Each owns its model and draws itself.

| Pane | Owns |
| --- | --- |
| Gallery | the current image, the grid, loaded images and their jobs, and the full-screen control bar's timer |
| Reader | the open documents with their positions, matches, selections and diagrams, and the text drag |
| Overview | the brief, which agent rows are open, the scroll position and the clock that updates ages |

The rail owns its row cache and clock. Each grid tracks one terminal lifetime.

**Data goes down as pushes.** `Workbench` observes itself. After each of its notifies it hands every pane the window-wide values the pane draws, such as width, scale, copy feedback and whether a menu covers it. Each accepted snapshot also gives a pane the parts of the snapshot it shows. A push redraws a pane only when one of these differs from the last. For a listed document without a title, Overview gets the loaded document's heading and not its text, so editing the body does not redraw it. Drafts and link targets are shared by `Arc`, and a new `Arc` means a change.

`Workbench` pushes again while it draws, because layout can change the width or close an empty menu. GPUI ignores a notify made during a draw, so a pane defers that notify until the draw ends. A new width needs none, because it moves the pane's bounds.

**Actions come back as events.** A pane never reads or updates `Workbench`. It emits the intent of the control that was pressed, with the epoch, selection and session the control was drawn against. Find and review controls add the editor's generation. `Workbench::press` in `commands.rs` compares these with live state, moves focus and runs the intent. Controls that the window draws itself go through the same method, so mouse and keyboard presses share one guard. Shortcuts and native menus resolve against live state and join at `run`. Links, text selection, note and field presses, and context menus have their own events, which `pane.rs` checks before acting.

GPUI delivers an event after the pane's update ends, so `Workbench` can update the pane that emitted it. On a mouse press GPUI would move focus before that delivery. A pane holds the change back when the handler still needs the old focus.

**Panes are cached, except for accessibility.** `layout::pane` reuses a pane's last paint until the pane is notified, its bounds change or the whole window refreshes, as it does when focus moves. GPUI builds the accessibility tree from fresh paint, so a cached pane would drop out of it. While `Window::is_a11y_active()` is true, `layout::pane` draws every pane on screen afresh in each frame.

The Overview clock redraws ages each minute, or each second while a working agent's time shows seconds. It stops whenever the window is not showing Overview and starts again when Overview returns.

## Before retiring Wails

Keep Wails available until each workflow has a verified replacement. These items record coverage gaps, without setting a switch date.

- [x] [Work on another machine](README.md#work-on-another-machine) in GPUI, with host selection and reconnect. Checked from Linux on Wayland to an Ubuntu 24.04 virtual machine: a password shared by two windows, an unknown host, a changed host key, a minute without network, a minute suspended, a daemon upgrade and the way back. **GPUI remote access has not run on macOS.** A daemon that freezes while its host stays up goes unnoticed.
- [x] [Manage accounts in GPUI](README.md#manage-accounts). Private daemon tests use synthetic sign-in terminals. Live provider authentication remains unverified.
- [x] [View galleries](README.md#view-a-gallery) in GPUI. The private daemon test covers navigation and reopening. Videos open externally.
- [x] [Present slides with speaker notes](README.md#read-a-deck) in GPUI. Window tests cover the keys, edits during a talk and both windows. macOS and two monitors remain unverified.
- [ ] Verify [page sharing](../internal/share/) from a GPUI session. End-to-end sharing is untested.
- [ ] Replace the Wails [update control](../internal/desktop/frontend/src/lib/UpdateButton.svelte) and test upgrade and recovery.
- [ ] Extend [review edit fixtures](../internal/markdown/testdata/review-edits.json) to cover the remaining editor workflows, including external changes and draft recovery. Shared fixtures cover a subset of parity.
- [ ] Qualify [release packaging](../.github/workflows/release.yml), installation and launch on clean Linux and macOS machines. **Linux is done in CI.** The released `.deb` holds both programs, and plain `qrouton` opens GPUI. CI installs it in an Ubuntu 24.04 container with only its required packages. A window opens there under Xvfb with software OpenGL, from a terminal launch and the menu entry's command, with and without system fonts. Where GPUI crashes or is missing, Wails opens in its place and draws. With no EGL driver it opens too, but stays blank, because WebKit needs one as well. Settings, an account and a session written by 0.21.0 survive the upgrade, and a running agent keeps its process. Wayland, real graphics drivers and a desktop environment remain unverified. **macOS is open.** The released app still holds only Wails.
- [ ] Complete [native checks](README.md) for focus, input methods, scaling, reduced motion and assistive technology on both platforms. Test-window draws alone cannot establish platform readiness.
