<p align="center">
  <img src="docs/brand/logo-lockup-descriptor.png" width="362" alt="qrouton — multi-repo agent workspaces">
</p>

# One conversation across all the repos a change touches

A customer taps **Refund** twice. You start in the app, where the button
should disable after the first tap. Then you find the app retries on a
timeout. Now you need to change the payments service and check what the
payment provider’s SDK does with a repeated request.

**qrouton** is a desktop workbench for your coding agent. Add the service
to the same conversation and bring in the SDK for reference. qrouton
creates a Git worktree for each repo, with branches for the app and
service and a pinned commit for the SDK.

[Install qrouton](docs/install.md) for macOS or Ubuntu ·
[Download a release](https://github.com/kieranajp/qrouton/releases/latest)

![The session list on the left, Claude Code fixing a duplicate refund in the centre and the plan on the right with two of its four checks ticked](docs/images/workbench.png)

## Try it with your own agent

Choose **New session**, give the change a name and pick Claude Code,
Codex CLI, OpenCode or Antigravity CLI. You use the CLI itself, with its
usual commands and keyboard shortcuts. Check the [launch permissions](docs/install.md#before-your-first-session)
before starting.

Pick at least one repo to edit. In **Overview**, choose **Add repos** to
bring in more as you discover what you need. Each repo you edit gets a
session branch, so you can leave your everyday checkout exactly as it is.

## See the failure for yourself

> Run the refund test in a tab. Show me what happens when the first
> request succeeds but the response times out.

Watch the requests go out beside the conversation. You can interrupt
the command or open your own shell. Keep typing while the agent opens
a diff across the app and the service, then review both halves of the
fix together.

## Come back to a plan

Choose **Open-ended** for a quick investigation. If the work grows, you
can switch to **Guided (RPI)**. The agent writes down what it found during
**Research**, proposes a **Plan** you can review, then works through the
checks when you ask it to **Implement**.

Close the window and the tests keep running. Come back next week and the
plan is still a Markdown file in the session. Even a fresh conversation
can pick up at the first unchecked step.

Working on another machine? `qrouton connect <host>` reaches its daemon
from a [terminal or script](docs/sessions.md#connect-from-a-terminal-or-script).

[Share research, reconnect or work over SSH](docs/sessions.md) ·
[Build from source](docs/development.md) ·
[Contribute](AGENTS.md)
