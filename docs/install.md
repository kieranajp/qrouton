# Install qrouton

Choose a package from the [latest release](https://github.com/kieranajp/qrouton/releases/latest).
The examples use 0.21.0. Substitute the version you downloaded. Each
platform’s checksum file is on the same release page.

## macOS

Use the [Homebrew cask](../Casks/qrouton.rb) on macOS 26 Tahoe or later.
Version 0.21.0 and earlier also run on macOS 12 Monterey to macOS 15 Sequoia.
If Homebrew no longer offers them, download one from the
[releases page](https://github.com/kieranajp/qrouton/releases).

The [trust command](https://docs.brew.sh/Manpage#trust-options-target-) lets
Homebrew load casks and commands from this tap.

```sh
brew tap kieranajp/qrouton https://github.com/kieranajp/qrouton
brew trust --tap kieranajp/qrouton
brew install --cask qrouton
```

For a manual install, unzip `qrouton-0.21.0-macos-universal.zip`, move
`qrouton.app` to Applications and open it. Homebrew also installs the
`qrouton` command. The manual install keeps the executable inside the app
at `/Applications/qrouton.app/Contents/MacOS/qrouton`.

Some builds lack notarisation. If macOS cannot verify the developer, first
check the source and integrity of the download. For a build you trust,
dismiss the warning, open **System Settings → Privacy & Security**, choose
**Open Anyway** and confirm. See [Apple’s guidance](https://support.apple.com/en-us/102445)
for the different warnings.

## Ubuntu desktop

On Ubuntu 24.04 amd64, open a terminal in the download folder and let
APT install the desktop dependencies.

```sh
sudo apt install ./qrouton_0.21.0_amd64.deb
```

Opening qrouton starts its daemon. To have the daemon start when you log in
and come back after a crash, run `qrouton possess enable` once. See
[Keep the daemon running](sessions.md#keep-the-daemon-running).

To upgrade, install the newer package the same way. Accounts, settings and
sessions stay as they are, and running agents carry on. To go back, name the
older package:

```sh
sudo apt install --allow-downgrades ./qrouton_0.21.0_amd64.deb
```

## Which desktop opens

qrouton has two desktops, which share one daemon and the same sessions. In
Ubuntu packages after 0.21.0, the menu entry and `qrouton` open GPUI. If GPUI
cannot start, the older Wails desktop opens instead and says why. The macOS
app holds only Wails for now, so that is what it opens.

To choose Wails yourself, run `qrouton --desktop wails`. On macOS, a copy you
unzipped by hand puts no `qrouton` on your `PATH`. There, use the full path:

```sh
/Applications/qrouton.app/Contents/MacOS/qrouton --desktop wails
```

`qrouton --desktop gpui` opens GPUI or tells you why it cannot.

## Before your first session

Install Git and sign in to a supported agent in your terminal. qrouton
can use Claude Code, Codex CLI, OpenCode or Antigravity CLI. To browse
GitHub repos, run `gh auth login`, set up Git over SSH and add your
GitHub username or organisations during setup. You can also add owners
later in **Settings → GitHub**.

Git 2.43, which Ubuntu 24.04 comes with, is enough. Sessions made with
2.48 or later can also be read from another machine.

**Use a machine and repositories you trust.** The [default commands](../internal/launch/runner.go)
allow agents to run tools without asking each time. Codex also bypasses
its sandbox. A reference role tells the agent to read only. The checkout
still has ordinary filesystem permissions.

In GPUI, **Settings → Agents → Advanced commands (JSON)** accepts a JSON
object of complete commands. In Wails it is **Settings → Advanced → Launch
overrides**. For example, `{"codex":["codex"]}`
uses your Codex permission settings. qrouton still adds its tools and hooks.

Choose **New session**, enter a name, select at least one repo to edit
and choose an agent and mode. [Working with sessions](sessions.md) covers tickets,
shared research and returning to a running agent.

## Linux without a desktop

Install the headless archive on the host where the agent and Git will run.
Choose `amd64` for x86-64 or replace it with `arm64` for 64-bit ARM.
Run only the install step with elevated privileges.

```sh
tar -xzf qrouton_0.21.0_linux_amd64_headless.tar.gz qrouton
sudo install -m 755 qrouton /usr/local/bin/qrouton
qrouton possess
qrouton possess status
```

The daemon needs no desktop libraries. Its checks include the login
shell’s ability to find `qrouton`. On systems with a systemd user manager,
run `loginctl enable-linger` if prompted so it can stay up after logout.
Fix any reported problem and run `qrouton possess` again. Then
[connect over SSH](sessions.md#work-over-ssh) from either desktop, or
[from a terminal](sessions.md#connect-from-a-terminal-or-script). GPUI and
the terminal need OpenSSH 8.7 or later on the computer you connect from.

Where a systemd user manager runs and linger is on, the first
`qrouton possess` also has systemd start the daemon at boot and after a crash.
It says so when it does. `qrouton possess disable` undoes it, and qrouton
does not turn it back on by itself. See
[Keep the daemon running](sessions.md#keep-the-daemon-running).

To remove qrouton, run `qrouton possess disable` and `qrouton possess stop`,
then delete the program. If you delete it first, systemd skips the service.
You can then delete `~/.config/systemd/user/qrouton.service`.

For a local build, follow the [development guide](development.md).
