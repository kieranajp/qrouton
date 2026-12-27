# GPUI draw measurements

Run the benchmark from `desktop`.

```sh
cargo test --locked --release --test interactions workbench_draw -- --nocapture --test-threads=1
```

Linux 7.3.9, Ryzen 5 5600X, Rust 1.100.1, GPUI 0.3 test window at 1908 × 1030. Median microseconds (min–max) for 21 updates after three warmups. Each sample times watch delivery through the GPUI test dispatcher, including one draw and clear. The test asserts the number of grid renders. This excludes terminal parsing, GPU presentation, compositor scheduling and key-to-pixel latency.

Screen updates feed `qrouton\r\n` into the provider and wake the window with the same snapshot. Renames change one session on a fresh snapshot. The final three workloads include 30 agents and 1,000 paragraphs, with either the reader or Overview visible. Baseline uses the same harness on the code at `a2913793`, before extracting the grid and rail. Accessibility was added to the harness after that baseline.

| Sessions, pane | Update | Baseline | Grid and rail | All panes |
| --- | --- | ---: | ---: | ---: |
| 1, document | screen | 372 (361–452) | 299 (284–450) | 248 (235–446) |
| 1, document | rename | 434 (415–670) | 447 (436–577) | 435 (426–679) |
| 30, document | screen | 984 (869–1100) | 392 (374–578) | 339 (310–556) |
| 30, document | rename | 1065 (981–1220) | 1031 (996–1884) | 995 (975–1534) |
| 200, document | screen | 6900 (4079–11092) | 524 (502–787) | 460 (446–616) |
| 200, document | rename | 7697 (5707–10887) | 9481 (5304–15116) | 8872 (5780–13304) |
| 30, long document | screen | 1438 (1247–1865) | 788 (730–874) | 373 (355–605) |
| 30, long document | rename | 1417 (1333–1927) | 1577 (1361–2248) | 1598 (1341–3407) |
| 30, Overview | screen | 998 (881–1215) | 381 (364–434) | 369 (346–614) |
| 30, Overview | rename | 996 (950–1451) | 1023 (973–2731) | 1058 (988–3229) |
| 30, Overview with accessibility | screen | — | 960 (884–1280) | 959 (896–1665) |
| 30, Overview with accessibility | rename | — | 1157 (1031–1680) | 1242 (1059–1611) |

Every group produced 21 root renders and 21 grid renders. GPUI composes the root even when only a child requests paint. Before extraction each screen group notified the root 21 times and rendered both siblings 21 times. After extracting the grid and rail, each screen group had zero root notifications and zero rail renders with accessibility inactive. The visible reader or Overview still rendered 21 times. After extracting both, screen groups also had zero reader and Overview renders. Renames notified the root 21 times and repainted the rail. Rebuilding 200 rows remains the expensive case. The rail keeps all rows reachable by Tab, including offscreen sessions.

GPUI builds accessibility nodes on fresh paint. Reusing the cached rail dropped controls and focus from the tree. While `Window::is_a11y_active()` is true the workbench paints panes directly. With accessibility active, 21 screen wakes again rendered the rail and Overview 21 times with zero root notifications. Tests exercise F6 and Enter before and after activation. These are simulated assistive technology requests. Physical screen readers remain untested.

## Pane ownership

The workbench accepts daemon snapshots, routes commands and keeps pending saves and drafts alive across tab closure. ReaderController and DocumentPane share one UI-thread Workspace for tab positions, Find, comparison, selection and diagram requests. Overview and Panel share one Summary for disclosure, scroll and activity. The controller handles let keyboard and menu actions change the same models as the panes. Child entities own repaint scheduling and read the accepted snapshot through a weak workbench handle. The Overview clock stops while hidden. The rail owns its row cache and clock. Each grid tracks one terminal lifetime.

## Before retiring Wails

Keep Wails available until each workflow has a verified replacement. These items record coverage gaps, without setting a switch date.

- [ ] Qualify SSH workspaces, reconnect and host selection against [remote](../internal/remote/). GPUI remote access is untested.
- [x] [Manage accounts in GPUI](README.md#manage-accounts). Private daemon tests use synthetic sign-in terminals. Live provider authentication remains unverified.
- [x] [View galleries](README.md#view-a-gallery) in GPUI. The private daemon test covers navigation and reopening. Videos open externally.
- [ ] Provide [slide presentation and speaker notes](../internal/desktop/frontend/src/lib/panes/) in GPUI.
- [ ] Verify [page sharing](../internal/share/) from a GPUI session. End-to-end sharing is untested.
- [ ] Replace the Wails [update control](../internal/desktop/frontend/src/lib/UpdateButton.svelte) and test upgrade and recovery.
- [ ] Extend [review edit fixtures](../internal/markdown/testdata/review-edits.json) to cover the remaining editor workflows, including external changes and draft recovery. Shared fixtures cover a subset of parity.
- [ ] Qualify [release packaging](../.github/workflows/release.yml), installation and launch on clean Linux and macOS machines.
- [ ] Complete [native checks](README.md) for focus, input methods, scaling, reduced motion and assistive technology on both platforms. Test-window draws alone cannot establish platform readiness.
