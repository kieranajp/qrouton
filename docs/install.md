# Install qrouton

Choose a package from the [latest release](https://github.com/kieranajp/qrouton/releases/latest).
The examples use 0.21.0. Substitute the version you downloaded. Each
platform’s checksum file is on the same release page.

## macOS

Use the [Homebrew cask](../Casks/qrouton.rb) on macOS Monterey or later.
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

## Windows

Windows support is new and less tested than the other two. It needs 64-bit
Windows 10 1809 or later, or Windows 11, and:

- the [WebView2 runtime](https://developer.microsoft.com/microsoft-edge/webview2/),
  which Windows 11 includes
- [Git for Windows](https://git-scm.com/download/win) 2.48 or later
- **Developer Mode** turned on in Windows Settings, because sessions use symlinks
- your coding agent’s native `.exe`. qrouton refuses an npm-installed `.cmd`
  shim, because it mangles the arguments the agent is launched with

Unzip `qrouton-<version>-windows-amd64.zip` and run `qrouton.exe`. The build
isn’t signed, so SmartScreen may warn the first time. For a build you trust,
choose **More info → Run anyway**.

## Before your first session

Install Git and sign in to a supported agent in your terminal. qrouton
can use Claude Code, Codex CLI, OpenCode or Antigravity CLI. To browse
GitHub repos, run `gh auth login`, set up Git over SSH and add your
GitHub username or organisations during setup. You can also add owners
later in **Settings → GitHub**.

**Use a machine and repositories you trust.** The [default commands](../internal/launch/runner.go)
allow agents to run tools without asking each time. Codex also bypasses
its sandbox. A reference role tells the agent to read only. The checkout
still has ordinary filesystem permissions.

In the default desktop, **Settings → Advanced → Launch overrides** accepts
a JSON object of complete commands. For example, `{"codex":["codex"]}`
uses your Codex permission settings. qrouton still adds its tools and hooks.

Choose **New session**, enter a name, select any repos you need and choose
an agent and mode. [Working with sessions](sessions.md) covers tickets,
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
[connect over SSH](sessions.md#work-over-ssh) from the default desktop.

For a local build or the opt-in GPUI desktop, follow the
[development guide](development.md).
