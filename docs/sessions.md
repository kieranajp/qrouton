# Working with sessions

## Start with the issue

Give the session a name or paste a Linear, Asana or GitHub issue link.
You can also run `qrouton --ticket "$url"` with the issue URL in `url`.
**Settings → Connections** can add qrouton to **Work on issue** in Linear
Desktop. Opening a ticket opens a window if
none is attached.

Choose **Open-ended** for a conversation or **Guided (RPI)** for Research →
Plan → Implement. To switch later, press **Switch to guided** above the
agent’s terminal, or ask the agent. The agent writes a summary first, and a
fresh conversation starts from it. The [GPUI instructions](../desktop/README.md)
cover what is sent to the agent and the matching build it needs.

## Add repositories as you go

A new session needs at least one repo for editing. Choose
**Overview → Add repos** to bring more into the session without
restarting the conversation.

| Role | Checkout | Use it for |
| --- | --- | --- |
| Editing | Session branch from the chosen base, normally the default branch | Changes you want in the diff |
| Reference | Detached worktree at a pinned commit | Reading a contract or checking a caller |

Each session gets its own worktrees in `src/`. The Git mirrors live under
`.mirrors/` in the sessions root. Roles describe where the agent may edit.
Review the [launch permissions](install.md#before-your-first-session) when
working with sensitive repos.

**Clean up** removes the session files and its worktrees, including
uncommitted edits. It also removes `.qrouton/`, with any scratch work in it.
The dialog lists each repo’s uncommitted files, but not the ones Git ignores.
Commit or copy anything you want to keep first. If the files change after you
have seen the list, nothing is deleted and you are asked again. The branches
and separate thoughts folder survive.

If a file cannot be removed, the session stays listed and you can clean it
up again once the cause is fixed. The exception is the very last step,
removing the session folder itself. If that fails, the session has already
left the list, so delete the folder yourself. Clean up deletes nothing if a
checkout is reached through a symbolic link inside the session, or if a
folder on the way to it cannot be searched.

## Share research with a team

The session’s `thoughts` link points to a folder for this session. By
default that folder is under `<sessions root>/thoughts/`. Research, specs
and plans live under `thoughts/shared/`. qrouton records the author, date,
session and repo revisions when creating a document. Set `author` in
`config.json` to override Git’s `user.name`.

To make these documents searchable across machines, use a sync tool that
keeps complete local files. qrouton reads and writes the local copies.

1. Share a folder such as `~/Sync/thoughts` through [Syncthing](https://syncthing.net/).
   Enable staggered file versioning to keep older copies after remote edits.
2. Open **Settings → Folders and search**, choose **Add shared folder** and
   list the GitHub owners whose repos belong there. A new session uses
   that folder if all its repos map to it. Empty sessions, mixed mappings
   and missing shared folders fall back to the default.
3. Choose **Restart** to apply folder changes. qrouton then offers to move
   documents that belong elsewhere.
   Review the destination before moving. Moving out of a synced folder can
   delete the copies on teammates’ machines.

**Everyone syncing that folder can read the entire session’s thoughts**,
including scratch notes and assets. Check where the link points before
writing private material. Keep one writer per document. qrouton skips
Syncthing conflict copies. Avoid online-only placeholders that download
on search and sync clients whose conflict copies look like new documents.

## Rejoin a running session

Closing the desktop leaves agents, shells and command tabs running in
the daemon. Launch qrouton again and select the session. Closing a shell
tab itself can stop its process. When a provider has exited, resuming
depends on the history available to that CLI and account.

You can attach several windows to one daemon. Each terminal has one
driver. Type, paste or click the terminal to take control at your
window’s size. Other windows follow that size. The shell and agent can
have different drivers.

## Follow an Antigravity session

qrouton adds hooks to Antigravity CLI that report its turns, tools, questions
and subagents. It needs release 1.5.22 or later. With an older one, or before
the first prompt, working and idle come from the terminal.

- Antigravity does not report permission requests, or which agent started
  another.
- Escape sends nothing. The session says **Your turn** once the terminal has
  been silent for 3 seconds, without a chime.
  Escape at a question leaves **Needs you** until your next prompt.
- Your own hooks in `~/.gemini/config/hooks.json` still run. qrouton reads that
  file at each launch and never writes to it. If it holds comments or is not
  valid JSON, only your hooks run.
- A hook you add with `/hooks` inside a session goes to that session’s own copy
  and lasts until its next launch. Add it to your own file to keep it.

## Keep the daemon running

On Linux, a systemd user service can start the daemon at login and bring it
back after a crash. The browser start endpoint then returns without anyone
opening qrouton. A crash still ends the agents that were running.

| Command | What it does |
| --- | --- |
| `qrouton possess enable` | Has systemd run the daemon. An idle daemon moves to the service at once, and a busy one at a later `qrouton possess` |
| `qrouton possess disable` | Stops systemd starting the daemon from the next login. The one running carries on until `qrouton possess stop` |
| `qrouton possess status` | Shows whether the service is on, whether it runs this daemon, and why it last stopped |

With linger on, the first `qrouton possess` from a release turns the service
on, unless you have already chosen. Opening a desktop never does, but desktop
users can run `qrouton possess enable`. The service runs the qrouton that
enabled it. With linger on it also starts at boot.

- **Log.** Run `journalctl --user -u qrouton`.
- **Environment.** When nobody has launched qrouton from a terminal, the first
  agent to start gets its environment from your login shell. qrouton runs that
  shell as an interactive one, then as a plain login shell if that fails or
  takes over 10 seconds. If both fail, agents get systemd’s environment and
  the log says so. A launch from a terminal, including `qrouton possess`,
  replaces it. A launch from a menu does not.
- **Settings.** The service reads `config.json`. Save the sessions root and
  owners there, since it cannot use `QROUTON_ROOT` or `QROUTON_ORGS`.
- **Too many crashes.** After five starts in five minutes systemd gives up.
  `qrouton possess` tries again.

## Upgrade or stop the daemon

Run `qrouton possess status` on the host to see its build and activity,
and `--json` for the same facts about the daemon in a form scripts can read.
This check creates no directories, so it cannot tell you whether it could
create the sessions folder. It exits with status 1 if no daemon is running.

Launching from a terminal refreshes the environment for future agents and
reloads `config.json` (normally in `~/.config/qrouton/`). A launch from
Linear keeps the terminal environment. On a headless host, run
`qrouton possess` to refresh it.

About 30 seconds after an upgrade, the status also names the installed build,
or says why it cannot start. On macOS, a downloaded build appears there once
you have opened it.

To move to the new build, launch again when there are no live agents, tab
processes or session starts. Until then the daemon keeps its current
build, with a copy for sessions in `~/.cache/qrouton/bin/` by default.
Changes to the sessions root and thoughts folders also wait for an idle
daemon. Closing the window alone won’t make a running agent idle.

To move without finishing the work, press **Restart to finish updating** above
**New session**, or run `qrouton possess restart --force`.
It checks and starts the new build first, and stops nothing if that fails.
Then it stops the agents and reopens their sessions, waiting at the prompt.

- **What an agent was doing is lost**, along with an unsent prompt and
  anything running in a tab. All tabs close.
- Claude Code resumes the conversation that the session recorded. The
  other agents resume the last one in that folder, as **Reload** does.
- A session that cannot reopen stays closed. The command names it and says why.
- It refuses while a new sessions folder waits in the settings.
- A daemon that systemd runs refuses. Finish the work and run
  `qrouton possess`.

- `qrouton possess stop` refuses while there is work in progress.
- **`qrouton possess stop --force` ends every running session on the host,
  including agents and shells in other windows.** Save work first.

A stop also keeps the service down until the next `qrouton possess` or login.

If the daemon crashes, an open window starts another, or waits for systemd to.
A crash ends the agents and shells that were running. Choose a session to resume
its conversation. After three failed starts the window gives the reason and
offers **Retry**. `qrouton possess` can also show why the daemon keeps failing.

After `qrouton possess stop`, windows start nothing. Open qrouton again, then
choose **Retry** in any window that was still open. A window on another machine
never starts a daemon there.

The private directory `/tmp/qrouton-sock` and its user subdirectory must
belong to the account running qrouton. Only one account can own that
directory at a time. If another account owns it, have the owner stop
their daemon and remove the directory once it is idle. Deleting a live
socket directory can disconnect every window. For a full filesystem,
free space on the affected volume and retry.

## Work over SSH

1. [Install the headless build](install.md#linux-without-a-desktop) or
   the full app on the host. Run `qrouton possess` there as the account
   that will own the sessions. The SSH relay needs a running daemon.
2. Open **Settings → Machines** and enter an SSH destination, including a
   host alias if you use one. The new window uses the remote machine’s sessions,
   repos and accounts.
3. To return, press the host’s name and choose **Use this computer**.
   Agents on both machines keep running.

qrouton uses the system `ssh` and its keys, jump hosts and host-key rules.
It needs no extra listening port. A connection you start can ask for a
host confirmation, password or passphrase. qrouton never stores the answer.
If a host key changes unexpectedly, verify it before reconnecting.

If the relay cannot find the daemon, check `qrouton possess status` on
that host and confirm that the login shell can find `qrouton`.

### Change machine

The window you are in stays until the new one is up. If you cancel, or the
new window fails, you keep it as it was. Unsaved Settings and answers stop
the change until you agree to lose them. Finish or close **New session**
first.

A second window on the same host shares the first one’s sign-in, and so does
`qrouton connect`. Only the first asks for a password.

When the connection drops, a card covers the window and qrouton tries the
same host again. Those attempts never ask anything. If one is refused,
qrouton stops, because servers block an address that keeps failing.
**Try again** can ask you. A host that takes only a password therefore needs
you after every drop. The card also leads to another machine or back to this
one. qrouton never goes back by itself.

What you type as the connection drops may be lost. The window says so, and
never sends it again. If the host stops answering, the card can take about 20
seconds to appear.

This has not yet been tried from macOS.

A window on another machine has no **Show files**, **Open config.json**,
folder chooser or Linear set-up, because they would act on this computer.
Copy a file’s path to use it on the host. A link to `localhost` copies the
`ssh` command that brings that port here.

### Connect from a terminal or script

`qrouton connect <host>` keeps a connection to a host’s daemon with no
window. It needs OpenSSH 8.7 or later on this computer. The host needs
qrouton 0.21.0 or later and a running daemon, which `connect` never starts.

```console
$ qrouton connect forge
kieran@forge's password:
Connected to forge, qrouton 0.21.0
/tmp/qrouton-sock/1000/link-1-9f2c41d07ab3e6f8.grpc
```

The last line is a local socket that carries gRPC to the daemon. It is all
that goes to standard output, and it appears once the socket works. The
path stays the same for that host name. Press Ctrl-C to let go.

A process of its own holds each host’s `ssh`. Run `connect` again for the
same host and it shares that sign-in, as a GPUI window does. The process
ends with the last of them. **While it runs, any program running as you can
use the socket to reach the host**, without your password. If that process
is killed, its `ssh` can stay signed in until you next connect to the host.

Everything `ssh` prints is passed on unchanged, and its questions are asked
in your terminal. With no terminal it asks nothing, so use a key that needs
no answer. After a lost connection it tries the same host again, up to 30
seconds apart, and those attempts never ask either. It stops if the sign-in
or host key is refused, or if the versions can no longer talk. A `connect`
that finds another one waiting at a prompt gives up after 30 seconds.

`qrouton connect --check <host>` signs in, prints the host and its version
and exits.

| Exit | Meaning |
| --- | --- |
| 0 | Interrupted, or the check passed |
| 1 | Anything not listed here, including an interrupted check |
| 3 | `ssh` refused the sign-in or the host key |
| 4 | The host has no running daemon, or no `qrouton` |
| 5 | The two versions cannot talk |
| 6 | `ssh` could not reach the host |
