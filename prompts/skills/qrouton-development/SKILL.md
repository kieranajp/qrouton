---
name: qrouton-development
description: Implement or debug qrouton's Go daemon and launcher, its GPUI window, prompt assets, build or release tooling, and repository checks. Do not use for operating qrouton on an unrelated project.
---

# Develop qrouton

Read the nearest `AGENTS.md` before changing code. Keep dependency direction and generated-source ownership intact: change prompt sources under `prompts/`, and the schemas in `proto/` rather than the Go generated from them.

Start verification at the touched boundary: focused Go package tests, or `cd desktop && cargo test --locked --lib` for the window. Use `make comment-check` for the mechanical comment gate; it checks shape, not whether prose earns its place.

Before handoff, run the repository gate:

```sh
make check
```

Build and release commands remain those in the Makefile and packaging scripts; do not infer that a release path runs the full repository gate.
