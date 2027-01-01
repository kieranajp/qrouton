<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/brand/logo-lockup-dark.svg">
    <img src="docs/brand/logo-lockup-light.svg" width="280" alt="qrouton">
  </picture>
</p>

<p align="center">
  <a href="https://github.com/kieranajp/qrouton/releases/latest"><img src="https://img.shields.io/github/v/release/kieranajp/qrouton" alt="Latest release"></a>
  <a href="https://github.com/kieranajp/qrouton/actions/workflows/ci.yml?query=branch%3Amain"><img src="https://github.com/kieranajp/qrouton/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI on main"></a>
  <a href="https://github.com/kieranajp/qrouton/actions/workflows/coverage.yml"><img src="https://raw.githubusercontent.com/kieranajp/qrouton/badges/coverage.svg" alt="Go test coverage"></a>
</p>

# Finally, a harness for your harness

qrouton is a desktop app for giving a coding agent work that touches more
than one repo. You pick the repos for a task, and it checks them out
together and starts your agent there. The agent runs in its normal CLI,
and it can open plans, diffs and test runs in tabs beside the chat.

It works with Claude Code, Codex CLI, OpenCode and Antigravity CLI, on
macOS and Ubuntu.

[Install qrouton](#install) ·
[Download the latest release](https://github.com/kieranajp/qrouton/releases/latest)

![qrouton with its list of sessions on the left, a Claude Code chat in the middle and a plan open in a tab on the right](docs/images/workbench.png)

## Every repo the task touches

You start a session by choosing at least one repo to edit. Each repo you
edit gets its own Git worktree and branch, so your usual checkout stays as
it is and several sessions can work on the same repo at once.

You can also add repos that the agent only needs to read. Those are pinned
to a commit. If the agent is changing your frontend, for example, it can
look at the API’s code to see what it sends back.

If you find out later that you need another repo, open **Overview**, choose
**Add repos** and carry on in the same chat.

## The agent shows you things

qrouton gives the agent tools to open things for you to look at: plans,
diffs, screenshots, test runs, dev servers. They open in tabs and don’t take
the keyboard, so you can keep typing. When a command finishes, its tab stays
open and shows whether it passed.

You can read a plan one phase at a time. If the agent has questions about a
design, you can answer them in the document and send them back. You can open
your own shell in a tab too.

The sidebar shows which sessions are working and which are waiting for you.
If you close the window, the agents and shells keep running, and they’re
there when you open qrouton again.

## Research, plan, implement

When you start a session you choose how it runs:

- **Open-ended** is a normal chat with your agent, with the repos and tabs
  set up for you.
- **Guided** takes the work through research, a plan and then
  implementation. It’s meant for bigger changes to code that already exists.

In a guided session, the agent works out what it needs to know and sends
other agents to read the code. They aren’t shown the ticket, so that they
report what the code does today without being steered by the change you want.
The agent then writes a plan for you to review. Unless you tell it to do the
whole plan, it stops after each phase and waits for you to say go.

The research and plans are saved as Markdown files. You can clear the chat,
or come back next week, and the agent can carry on from the files. It can
also search the research from your earlier sessions, and you can
[share those files with your team](docs/sessions.md#share-research-with-a-team).

## Install

**macOS 26 Tahoe or later**, with Homebrew:

```sh
brew tap kieranajp/qrouton https://github.com/kieranajp/qrouton
brew trust --tap kieranajp/qrouton
brew install --cask qrouton
```

**Ubuntu 24.04 (amd64)**: download the `.deb` from the
[latest release](https://github.com/kieranajp/qrouton/releases/latest) and
run this in the same folder:

```sh
sudo apt install ./qrouton_*_amd64.deb
```

You also need Git, and an agent CLI that you’ve already signed in to. To
pick from your GitHub repos, run `gh auth login` and set up Git over SSH.

**By default, agents can run commands without asking you first, and Codex
runs without its sandbox.** Use a machine and repos you trust, or
[change the permissions](docs/install.md#before-your-first-session) before
you start.

The [install guide](docs/install.md) covers older versions of macOS and Linux
servers with no desktop.

## Find out more

- [Working with sessions](docs/sessions.md): tickets from Linear, Asana and
  GitHub, updates, and running agents on another machine over SSH
- [Build from source](docs/development.md)
- [Design decisions](docs/decisions.md)
- [Contribute](AGENTS.md)

## Support qrouton

qrouton is free. If you find it useful, you can
[buy me a coffee on Ko-fi](https://ko-fi.com/kieranajp).

## Licence

Copyright © 2026 Kieran Patel.

qrouton is free software under the [GNU GPL](LICENSE), version 3 or later.
You can use it, change it and share it. If you share a changed version, you
have to share its source under the GPL too.

The bundled fonts have [their own licences](desktop/assets/fonts/).

## Why “qrouton”?

It’s based on a workflow called QRSPI, which stands for questions, research,
spec, plan, implement and is pronounced “crispy”. Croutons are small and
crispy.
