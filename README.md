<p align="center">
  <img src="docs/brand/logo-lockup-descriptor.png" width="424" alt="qrouton - multi-repo agent workspaces">
</p>

<p align="center">
  <strong>A harness for your harnesses.</strong>
</p>

<p align="center">
  <a href="https://github.com/kieranajp/qrouton/actions/workflows/ci.yml"><img src="https://github.com/kieranajp/qrouton/actions/workflows/ci.yml/badge.svg" alt="CI status"></a>
  <a href="https://github.com/kieranajp/qrouton/releases/latest"><img src="https://img.shields.io/github/v/release/kieranajp/qrouton?label=release" alt="Latest release"></a>
</p>

<p align="center">
  <a href="https://github.com/kieranajp/qrouton/releases/latest"><strong>Download qrouton for macOS, Ubuntu and Windows</strong></a>
</p>

<p align="center">
  or <code>brew tap kieranajp/qrouton https://github.com/kieranajp/qrouton && brew trust --tap kieranajp/qrouton && brew install --cask qrouton</code>
</p>

A product change touches the app, a service, a shared library and a folder of
architecture notes. Your agent sees one of those, and forgets the lot when the
conversation dies.

qrouton is a desktop workbench that wraps the agent you already use - Claude
Code, Codex CLI, OpenCode or Antigravity CLI - and hands it the whole picture.
It does three things today, with a fourth on the way.

![The qrouton workbench with a session rail, Codex conversation, shell, and rendered plan](docs/images/workbench.png)

## 1. Every repo the work touches, on worktrees

Sessions start empty and pick up repositories as you discover you need them.
Each one gets a git worktree cut from a shared bare mirror, and a role:

| Role | What the agent may do |
| --- | --- |
| **Editing** | Read and write, on a session branch |
| **Reference** | Read a pinned commit, and nothing else |

Reference is the role that earns its keep. You're changing the frontend and the
agent needs the backend's API contract: give it the service read-only and it can
go and look, with no chance of a helpful little fix landing in a repo you
weren't working in.

Repositories can join mid-conversation. Nothing restarts.

![Creating a qrouton session from a ticket, with a branch prefix and repository selection](docs/images/new-session.png)

## 2. The agent shows you things

Most agent output is a wall of text describing something you'd rather just look
at. qrouton gives the agent tools to open a panel beside the conversation, and
the prompts push it to use them:

- test suites, builds, dev servers and log tails in an interactive tab - Ctrl-C
  there reaches the process;
- rendered plans and research documents, opened on the line under discussion;
- d2 diagrams, so a concept gets drawn rather than narrated;
- the current diff, across every repo in the session.

There's a Svelte engine under the bonnet, so a panel can show just about
anything, interactive elements included. A command that exits cleanly takes its
tab with it; one that fails keeps the tab, so the error stays readable. None of
it steals your keyboard.

![An agent-opened document window showing a plan's phase and acceptance criteria](docs/images/agent-window.png)

## 3. A guided workflow, when the work deserves one

qrouton ships a Research → Plan → Implement loop: research establishes what's
true, planning turns that into a tactical design, implementation executes it and
verifies each phase. I mainly built this bit to keep a workflow consistent
across a team.

It doesn't impose the loop, because the loop isn't right for every task. You
choose at the start: a plain agent session, or the guided one. Start plain, and
when the work turns out to be bigger than it looked, escalate mid-conversation -
the agent will suggest it when it reckons the time has come. Research, specs and
plans land in `thoughts/shared/` as files, so the thinking outlives the
conversation that produced it.

Two things qrouton does enforce, in both modes: worktrees, and heavy delegation
to subagents, so the context you're talking to stays lean.

### Sharing research with your team

Point a thoughts folder at a directory a sync tool keeps in step between your
machines, and your teammates' agents can search and read each other's research,
specs and plans. qrouton ships no sync code. Syncthing is the tool I document
and use; anything that keeps plain local files in step should work.

1. Install [Syncthing](https://syncthing.net) on each machine and share one
   folder, say `~/Sync/thoughts`, between them.
2. In **Settings > Folders**, add a shared folder that points at it and lists
   your org. A session whose repos all belong to that org keeps its documents
   there, one folder per session, so only one person writes to any file.
3. In Syncthing, turn on staggered file versioning for that folder. It keeps the
   old copy when another machine overwrites a file.
4. Everything under a synced folder is visible to the team: `assets/`, scratch
   notes, whatever an agent left in the session's thoughts folder. Keep private
   work in a session whose repos route to your default folder.
5. After you add or change a shared folder and relaunch, open **Settings >
   Folders** and press **Check session placement**. It offers to move sessions
   that now sit in the wrong folder. qrouton also runs it once, on the first
   launch after upgrading.

Don't use a File Provider drive such as Google Drive, Dropbox or iCloud. They
stream files as online-only placeholders that search can trigger a download of,
and they name conflict copies in ways qrouton can't recognise. qrouton ignores
Syncthing's conflict copies, so a clash doesn't show up as a second document.

New research, specs and plans are created through qrouton, which numbers them
and stamps the author, date, session and repository revisions into the
frontmatter. Set `author` in `config.json` to choose the name; otherwise it
uses your git `user.name`.

## 4. Next

- **Artefact hosting in a knowledge graph.** Sharing a synced folder works
  today, but it is still plain files and search. A graph of research across
  sessions and repos is the part that is planned.
- **Cross-family subagents.** Start a session on Opus today and every subagent
  beneath it is an Anthropic model. A specialist doing a bounded lookup has no
  business being tied to the orchestrator's family.

Both are planned. Neither is built.

## Odds and ends

Paste a Linear, Asana or GitHub ticket into a new session and it names and
describes itself, seeding the branch from the issue where the provider has an
identifier to seed it with. Linear Desktop can hand an issue straight to qrouton
through **Work on issue**, and `qrouton --ticket <url>` does the same for any of
the three from a terminal. Reopen a session weeks later and the repos, branches,
mode and agent conversation come back.

## Closing the workbench

Close the window and your agents, shells and tabs keep running. Open qrouton
again to attach to the same daemon. A ticket sent from Linear or the terminal
opens a window if none is attached.

Each launch from a terminal also gives the daemon that terminal's environment,
for agents started from then on, and applies any edits to `config.json`. A
launch by another program, such as Linear, never replaces a terminal's
environment.

After an upgrade, the next launch moves an idle daemon to the new build. Idle
means no agent, tab process or session start is running. Otherwise qrouton says
it is still on the old build. Its agents keep using a copy of that build in
`~/.cache/qrouton/bin`. A new sessions root or a change to thoughts folders
waits for an idle daemon in the same way.

If the daemon dies, an open window looks for the next one, or starts it. After
three failed starts it tells you why and stops trying.

Open as many windows as you like on one daemon. Typing, pasting or clicking in
a terminal takes it, at that window's size. The others show it at the same size,
with the text shrunk to fit.

To stop the daemon, run `qrouton possess stop`. It refuses while an agent, a tab
or a session start is running. `--force` stops anyway, and **ends every session
on the host.** A window still open says the daemon was stopped and starts no
other, but it picks up the next one you start. A daemon too old to be told to
stop is replaced by `qrouton possess` once it is idle.

qrouton refuses a `/tmp/qrouton-sock` that another user owns or could write to,
and says how to fix it. So only one account on a machine can run qrouton. If
another account owns it, have them run `qrouton possess stop` and then remove
it. Their agents may still be running, and removing it yourself would cut them
off from every window.

## A Linux machine with no desktop

A daemon needs no window and no desktop libraries. Download
`qrouton_<version>_linux_amd64_headless.tar.gz`, or `arm64`, from
[Releases](https://github.com/kieranajp/qrouton/releases/latest), then:

```sh
sudo tar -xzf qrouton_<version>_linux_amd64_headless.tar.gz -C /usr/local/bin qrouton
qrouton possess
```

`possess` checks the machine, starts the daemon with this terminal's environment
and returns. If a check fails it prints the command that fixes it, and starts
nothing. Run it again after an upgrade, or to refresh the environment later
agents get. `qrouton possess status` shows the daemon and runs the same checks,
but makes nothing, so it cannot tell whether the sessions folder could be made.
It exits with 1 when no daemon is running. On a machine with systemd,
`loginctl enable-linger` keeps the daemon running after you log out.

To use it from another computer, open qrouton there, click **This computer** in the
title bar and type any host `ssh` accepts. The window is replaced by one on that
machine, whose sessions, repositories and accounts it then uses. The same button
brings you back. Agents carry on in both places.

qrouton runs the system `ssh`, so aliases, keys and jump hosts work as they do in a
terminal, and it opens no port of its own. If `ssh` asks about a new host, or for a
passphrase or password, the window asks you. qrouton never stores the answer.
Host keys are checked as your `ssh` config says. By default a changed key is refused,
and the app offers no way past it. If the link drops, the window says so and
keeps trying that host. It never falls back on this computer by itself.

## macOS installation

Downloaded builds aren't notarised, so macOS blocks the first launch with
"Apple could not verify qrouton is free of malware." To allow it: open qrouton
once, dismiss the warning, go to **System Settings → Privacy & Security**,
scroll to Security, click **Open Anyway** next to the qrouton message,
authenticate, then open it again. Only needed once per install.

Or, from a terminal:

```sh
xattr -dr com.apple.quarantine /Applications/qrouton.app
```

## Ubuntu installation

On Ubuntu 24.04 amd64, download the `.deb` from
[Releases](https://github.com/kieranajp/qrouton/releases/latest), then install it
with the command below. Replace `<version>` with the downloaded version:

```sh
sudo apt install ./qrouton_<version>_amd64.deb
```

## Windows installation

Windows support is new and less tested than the other two. It needs 64-bit
Windows 10 1809 or later, or Windows 11, and:

- the [WebView2 runtime](https://developer.microsoft.com/microsoft-edge/webview2/),
  which Windows 11 includes
- [Git for Windows](https://git-scm.com/download/win) 2.48 or later
- **Developer Mode** turned on in Windows Settings, because sessions use symlinks
- your coding agent's native `.exe`; an npm-installed `.cmd` shim is refused,
  because it mangles the arguments qrouton launches the agent with

Download `qrouton-<version>-windows-amd64.zip` from
[Releases](https://github.com/kieranajp/qrouton/releases/latest), unzip it and
run `qrouton.exe`. The build isn't signed, so SmartScreen may warn the first
time: choose **More info → Run anyway**.

Building, testing and configuring this thing are documented in
[`AGENTS.md`](./AGENTS.md), for the agent. A release is cut by creating a
GitHub release: [`release.yml`](./.github/workflows/release.yml) builds and
uploads the packages and bumps the Homebrew cask. Prompt sources live in
[`prompts/`](./prompts) and the design history in
[`thoughts/shared/`](./thoughts/shared/).
