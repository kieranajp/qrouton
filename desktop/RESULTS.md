# GPUI draw measurements

Run the benchmark from `desktop`.

```sh
cargo test --locked --release --test interactions workbench_draw -- --nocapture --test-threads=1
```

Linux 7.3.9, Ryzen 5 5600X, Rust 1.100.1, GPUI 0.3 test window at 1908 × 1030. Median microseconds (min–max) for 21 updates after three warmups. Each sample times watch delivery through the GPUI test dispatcher, including one draw and clear. The test asserts the number of grid renders. This excludes terminal parsing, GPU presentation, compositor scheduling and key-to-pixel latency.

Screen updates feed `qrouton\r\n` into the provider and wake the window with the same snapshot. Renames change one session on a fresh snapshot. The final three workloads include 30 agents and 1,000 paragraphs, with either the reader or Overview visible. Baseline uses the same harness on the code at `a2913793`, before extracting the grid and rail. Accessibility was added to the harness after that baseline.

| Sessions, pane | Update | Baseline | Grid and rail |
| --- | --- | ---: | ---: |
| 1, document | screen | 372 (361–452) | 299 (284–450) |
| 1, document | rename | 434 (415–670) | 447 (436–577) |
| 30, document | screen | 984 (869–1100) | 392 (374–578) |
| 30, document | rename | 1065 (981–1220) | 1031 (996–1884) |
| 200, document | screen | 6900 (4079–11092) | 524 (502–787) |
| 200, document | rename | 7697 (5707–10887) | 9481 (5304–15116) |
| 30, long document | screen | 1438 (1247–1865) | 788 (730–874) |
| 30, long document | rename | 1417 (1333–1927) | 1577 (1361–2248) |
| 30, Overview | screen | 998 (881–1215) | 381 (364–434) |
| 30, Overview | rename | 996 (950–1451) | 1023 (973–2731) |
| 30, Overview with accessibility | screen | — | 960 (884–1280) |
| 30, Overview with accessibility | rename | — | 1157 (1031–1680) |

Every group produced 21 root renders and 21 grid renders. GPUI composes the root even when only a child requests paint. Before extraction each screen group notified the root 21 times and rendered both siblings 21 times. After extracting the grid and rail, each screen group had zero root notifications and zero rail renders with accessibility inactive. The visible reader or Overview still rendered 21 times. Renames notified the root 21 times and repainted the rail. Rebuilding 200 rows remains the expensive case. The rail keeps all rows reachable by Tab, including offscreen sessions.

GPUI builds accessibility nodes on fresh paint. Reusing the cached rail dropped controls and focus from the tree. While `Window::is_a11y_active()` is true the workbench paints panes directly. With accessibility active, 21 screen wakes again rendered the rail and Overview 21 times with zero root notifications. Tests exercise F6 and Enter before and after activation. These are simulated assistive technology requests. Physical screen readers remain untested.
