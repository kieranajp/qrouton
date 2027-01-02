# Use Qrouton in GPUI

## Create or resume a session

Build and open the desktop from the repository root.

```sh
make build window-build
./qrouton
```

You can also run `make install` and launch with `qrouton`
when the install directory is on your `PATH`.
See [Install from source](../docs/development.md#install-from-source).

The launcher starts the daemon if needed. The tour lists your GitHub account
and organisations, and you turn off any you don’t want. If you aren’t signed
in, it gives the command to run. If GitHub can’t list them, type the names
instead. You can finish without GitHub or an agent.

**Start your first session** ends the tour and opens New session. If no
repositories are saved yet, New session fetches them once by itself.
Choose **New session** to start with a name or ticket
and at least one repository to edit. You can add more later. Right-click
a session for **Show files**, **Reload**, account switching when
supported, and **Clean up**. It deletes worktrees and session files, keeping
documents and branches.

**Clean up** first lists the uncommitted files, or one row for each repository
if there are more than eight. Press a row for its files. It names at most 500
in each repository but always counts them all. Files that Git ignores are deleted
without being listed. If a repository can’t be read, the dialog names it, warns
that its files will be lost, and still lets you clean up.

The daemon checks again before it stops the agent, and once more after. If the
files have changed, nothing is deleted and the dialog lists them again. The
dialog stays open until the session has gone. If that fails, it says why and
offers **Try again**, which only checks. Closing the window doesn’t stop a clean
up that has started.

Use a matching daemon and desktop for session creation. Older daemons can
broadcast a ticket to several windows or refuse setup without GitHub.
With an older daemon, Clean up shows repository names only. The window checks them
again before it deletes, and can’t tell if files changed within a repository
already named.

**Switch to guided** opens the session’s repositories. Add any you need, or
none. When you confirm, qrouton sends the agent one line asking for a summary
and presses Enter, so send or clear unfinished text in its terminal first.
It sends nothing while the agent is working or needs you. For Codex and
OpenCode it can only tell whether they are drawing, not whether they are asking
something.

The header says **Writing a summary…** until the agent has finished. You can
answer the agent meanwhile. The wait carries on if you close the window.
**Cancel**, a stopped or reloaded agent, or 30 minutes ends it and leaves the
session as it was. If a repository can’t be cloned, or the agent is working
again by then, the header says why and offers **Try again**. The desktop and daemon must be the same identified build.

Choose a saved session to resume its configured provider. If it is already running, you rejoin the same process.
Type, paste or click the terminal to take control from another window.
GPUI keeps sizing both visible terminals it controls when you switch
focus. Only the focused pane receives typing. Another window can take
control of either terminal independently.
A plain click takes control on release. Double-click selects a word or a web
address, and triple-click a line. Drag to select, copy, scroll or
hold a modifier while clicking to leave the other window in control.
In a terminal you control, a program that asks for the mouse receives left,
middle and right clicks, drags and hover. Hold Shift while dragging to select
text locally, and use Shift+right-click for the terminal’s menu.
While you are scrolled back, the mouse and wheel stay local.
On Linux, text you select in a terminal is ready to paste with a middle-click,
here or in another program. The paste goes to the terminal under the pointer
and gives it the keyboard. Hold Shift if a program there uses the mouse.
Confirming **Send** also takes control of the active provider and presses
Enter. Clear any unfinished terminal input first.

If the connection drops, GPUI looks for the published daemon. If there is none,
it has the `qrouton` beside it start one, up to three times. A daemon that lasts
a minute earns three more starts, and so does **Retry**. If they all fail, the
window gives the launcher’s reason.

Reconnecting to the same daemon restores the terminal as an observer. A new one
opens the dashboard and discards pending input. Choose the session again to
resume its conversation. After `qrouton possess stop` the window starts nothing.
Open qrouton again, then choose **Retry** in the old window. A window on another
machine shows a card instead, never starts a daemon, and keeps trying unless the
host refuses it.

## Work on another machine

Open **Settings > Machines** and connect to a host by any name `ssh` accepts.
Run `qrouton possess` there first. `ssh`’s questions appear in that pane. The
window is swapped for one that shows the host, whose name sits beside
**Documents**. Press the name to come back to this computer or go elsewhere.
[Sessions](../docs/sessions.md#work-over-ssh) covers dropped connections and
what such a window leaves out.

## Update qrouton

When a newer release is out, **Update to 1.8** appears above **New session**.
In the icon rail it is an up arrow. On macOS it opens a panel with the
Homebrew command to copy and a link to the release page. On Linux it opens
the release page. GPUI downloads and installs nothing. A window on
another machine shows no updates for it, because the command would run here.

The daemon looks for a release when the first GPUI window connects, then every
six hours while one stays open. With no GPUI window open it doesn’t look. A
build without a release version never does, so a source build shows no key.

### Finish an update

Once a new version is installed, but qrouton still runs the old one, **Restart to
finish updating** takes the place of that key. It opens a panel that lists every
session with an agent, a shell or a command in it, and says what will stop. The
main menu has it too, or the qrouton menu on macOS.

**Restart now** first asks about unsaved answers and settings. Then it runs
`qrouton possess restart --force` from the `qrouton` beside the window, which goes
on even if you close the window. A new window opens on the same session, and this
one closes once that is up. It names any session that did not reopen.

If the new version cannot start, or the daemon refuses, the panel says why and
the window stays as it was. Other open windows reconnect to the new daemon.

## Review a bug report

When an agent proposes a bug report for qrouton, **Review bug report** appears
under the Agent header. Press it to read the title and body exactly as GitHub
would get them. **Create issue** opens a public issue from the GitHub account on
the daemon’s machine, once the end of the report has been on screen. **Cancel**
or Escape tells the agent and sends nothing.

A report waits 30 minutes. If the connection drops or the session changes
before you choose, the form closes and the key returns while the report is still
waiting. If the reply to **Create issue** is lost, check GitHub before trying again.
Replacing the daemon discards its reports.

## Open another window

Run `./qrouton` again to join the same compatible daemon.
Each window has **New session** and **Settings**. Selecting a running
session leaves its current driver in control. You can also use **+ Shell**
to start a separate shell in that session.

Close the main window or choose **Quit** to leave the provider and shells running.
The × on a shell tab closes the tab and can stop the process. To return, run
`./qrouton` and select the session.

Observers follow the current terminal size when the daemon supplies it.
The protocol lacks historical sizes, so replay after resize may wrap differently.

## Change settings

There is no Save key. A switch, menu or picker saves when you press it. A text
field saves when you press Enter or leave it for another part of Settings.
Looking at another app saves nothing, so half a path never makes a folder.
The JSON box saves when you leave it.

If a value can’t be saved, it stays in its field with the reason and **Save
again**. The same happens if another window changed that setting first. Changes
to different settings, or to different items in one list, are both kept.

**Esc** puts the saved value back. A second **Esc** closes the window. Closing
saves first, and asks only about what can’t be saved. Removing a sticker, owner
or shared folder offers **Undo** until your next change.

A new sessions or thoughts folder needs a restart. The notice under **Sessions
folder** counts what is running, and its key waits until that has stopped.

## Manage accounts

Open **Settings → Agents** and expand an installed provider. **Add profile**
suggests an ID and folder. The profile menu lets you rename the label or
delete the profile. Like every setting, these [save by themselves](#change-settings).

A session keeps its profile ID. Deleting a profile leaves its folder,
login and history intact. To resume a pinned session, add a profile with
the same ID and choose the original folder.

Choose a session before using **Sign in**. Finish the login in the terminal
tab that opens in that session. Return to Settings to see the updated status.
If the connection drops, use **Check again** after signing in.

New session has **Manage accounts** beside the agent. It opens Settings in
its own window and leaves your draft as it is. The Settings shortcut works
there too. An account you add, rename or delete changes in the form at once,
and your choice stays. If you delete the chosen account, the form picks the
first one and says so. Changes made in another desktop window don’t appear.

While a draft is open, Settings can’t sign in or restart the workbench.
Create the session first. You can create it with an account that is signed out.

In a window on another machine, the accounts are that machine’s.

## Follow the work

The sidebar shows activity on a third line. A running agent that has gone
quiet says **Your turn**. A session with no agent running is dimmed, and
shows how long ago it opened. Hover over a name that is cut to see all of it. The
pattern and colour of its icon both come from the session folder name, so
they stay the same after a restart. Two sessions can share a colour.

The Dashboard lists every pull request under its session. Open and draft
ones come first, then merged and closed. A finished one says only that it
merged or closed. Press one to open its page.

A chime plays for a session you are not looking at, once until you type in
it. Two notes mean that its agent finished a turn. Three mean that it needs
you, or called `notify` and is still working 3 seconds later. Turn the chime
off in Settings.

In Overview, **Show more** expands a long Brief. **Show less** restores the
eight-line preview. Repository roles, measured changes and **Add repos**
appear below the Brief, above pull requests and agents. Press a pull request
to open its page. The current stage
shows its five newest agents. Expand a stage or agent for older work, details
and related documents. Stage times sum overlapping intervals and mark
incomplete totals as partial. Earlier runs stay separate.

Overview stays at the left of the tab strip. It becomes a tree icon in
a narrow pane. When tabs overflow, scroll the tabs between Overview and
the controls on the right. **N more** lists only hidden tabs in tab order.
Use a row’s close key to close a tab without opening it.

In a document’s context menu, choose **Keep beside another document**.
Open a second document or diff in a wide window. Choose **Remove comparison**
from the kept document’s menu to return to one pane.
Choose **Raw patch** for the complete diff. In a narrow window the terminal
sits below the tabs.

From a Linux terminal, Ctrl+Shift+K switches sessions and Ctrl+Shift+F
searches the selected document. Outside the terminal use Ctrl+K and Ctrl+F.
On macOS use ⌘K and ⌘F. Escape returns to the previous input target.
Choosing a shell or a running command gives it the keyboard. A tab that an
agent opens never takes it. To return to the agent, click its terminal. From
a command, or a shell that has ended, choosing Overview, a document or a
finished command returns there too, and so does closing the tab you type in.
If a document hides a running shell, or an agent’s tab hides the terminal
you type in, typing pauses until you click the terminal you want to use next.
It also pauses when a shell or command ends while you type in it.

In a document, drag to select text and use Ctrl+C or ⌘C for the original
Markdown. Choose **Copy document** in the document’s context menu for the
entire source. The button beside the path copies the full path. **Copy** inside a
code block copies just its contents. Links to listed documents open in
the workbench. Web links open in your browser and leave the keyboard where
it was. Hover over one to see its full address. Other links copy their
address. In **Files**, Find opens the file containing the current match. Collapse files to scan the change
counts. Copying the whole patch still includes the folded lines.

## View a gallery

An agent can open a gallery or select a numbered entry without taking the
keyboard from your terminal. **One** fits the image in the pane. **All**
shows numbered previews. Choose a preview to return to One. Use Previous
and Next or, with the viewer focused, the left and right arrows. The agent
and other viewers see the same position. Reopening the gallery starts
at the first entry and reads fresh files.

Click a picture or choose **Full screen**. Move the pointer to bring the
controls back. Escape or **Close** returns to the pane. Escape in the
pane returns input to the terminal. Right-click or use Shift+F10 with
the viewer focused for Copy, Copy path and Show file. Pictures copy as
images and videos copy as files when the system clipboard supports it.
In **All**, right-click a preview to act on that file. The selected entry
does not change.
GPUI opens videos in your default player. On Linux, Show file opens the
containing folder.

GPUI reads PNG, JPEG, GIF, WebP and AVIF through the daemon. Images are
limited to 32 MiB, 8,192 pixels per side and 24 million decoded pixels
in total. GIF playback uses up to 120 frames within that budget. Other
formats and clipboard copies use a single frame. Two workers share the
load. GPUI keeps the selected picture and up to 48 visible previews of
at most 344 × 236 pixels each, under 107 MiB of decoded pixel data.

## Read a deck

A Markdown document with `marp: true` in its frontmatter opens as slides.
Save it under the session's `thoughts/shared/` or a repository's
`thoughts/`, then choose it from **Documents**, under Slides.
**Slide** shows one with its speaker note below. **All slides** shows a
numbered grid. Choose a tile to open it. Use Previous and Next or, after
using any of these controls, the left and right arrows. Escape returns
input to the terminal. Each deck tab keeps its place while it is open,
including when slides are added or removed before the current one.

Pictures come from files beside the deck or elsewhere in its session. The
gallery’s formats and limits apply, and SVG works too. GPUI checks for a
newer file each time a slide appears. A video opens in your own player.
Emoji and scripts the bundled fonts lack need a font on your machine.

A slide with too much text shrinks to 70% at most, then its end is cut off
and a warning appears below it.

**Present** fills the screen from the current slide. A click, Right, Space
or Page Down moves on. Left or Page Up goes back, and Home and End go to
the first and last slides. Move the pointer to bring the controls back.
Escape or **Stop presenting** returns to the pane on the slide last shown.
Edits to the deck appear while you present. A lost connection or an agent
opening another tab does not end a talk. Closing the deck’s tab does.

**Speaker notes** opens a second window with the note, the next slide and
the time since you started. The same keys work there, and closing it leaves
the talk running. On macOS it opens on another display if there is one. On
Linux, drag it to the screen your audience can’t see.

To check how a deck draws without opening a window, run this from `desktop/`
on Linux. It needs Go and a GPU, and writes each slide at four widths:

```sh
cargo run --locked --example slides -- path/to/deck.md target/slides
```

## Review decisions

Choose a spec answer, triage an audit finding or mark a to-do to save it
immediately. A note saves when you leave its field or press Enter.
Shift+Enter starts a second line. Choosing a decision while editing a
note saves both together. Only a saved decision moves you to the next
unanswered item.

Tick a to-do’s box to finish it without opening it. Untick a finished one
to reopen it. Its note stays. A to-do that names a pull request, as
`owner/repo#12` or by its GitHub address, shows it at the right in the
colour of its state. Open the to-do to press it and see the page.

If saving fails, the item shows its last saved choice and names yours
beside **Save again**. A change elsewhere in the file leaves your edit
alone, and you can go on typing. Only a change to the same item stops it.
Then choose **Copy it** to keep a separate copy or **Discard it** to drop
the draft. **Reapply** saves it against the current file when the item
still matches. Two items with the same text also stop, because GPUI
can’t tell which one you meant. Drafts stay in this window while you
switch sessions, close tabs or reconnect. A crash or forced quit loses
unsaved edits.

An audit lists its findings by impact. One that names its own `sections:`
lists them by section, in the document's order, and shows each finding's
impact beside it. A notice above the document names anything in the audit
that qrouton cannot match. You can still triage and send.

In an open finding, the left and right arrows go to the previous and next
one, and Escape returns to the list. The keys work while the document has
the keyboard and you are not typing in a note or Find. A note is saved first.

Press a finding's location to open the file at its line in your editor, in a
tab. The path can start at the session's folder or at a repository's root. If
two repositories have the file, nothing opens and the window says so. Files
outside the session never open.

If the agent removes a finding you decided, the audit’s list keeps your
decision and note to copy or discard. The notice goes if the finding
returns, and lasts until you close the window.

If a document leaves the screen while you write in it, keys go nowhere
until you press Escape or click where to type.

Saving never types into the terminal. **Send answers**, **Plan the
accepted fixes** and **Tell the agent** each ask before sending a fixed
line to the agent, whichever terminal has the keyboard. Clear unfinished
text in the agent’s terminal before confirming. Enter
cancels the prompt. After an unconfirmed Send, check the conversation
before trying again. **Tell the agent** stays disabled until the saved
list differs from the initial list or the last confirmed update.

## Menus and window controls

On Linux open **Main menu** at the top of the sidebar. On macOS use the
system menu bar. Ctrl+, on Linux or ⌘, on macOS opens Settings in a separate window. Shell tabs have their own close
button. Use your window manager’s close action on Linux or ⌘W on macOS to
leave the whole workbench. Quit uses Ctrl+Shift+Q in a Linux terminal,
Ctrl+Q elsewhere on Linux and ⌘Q on macOS.

| Action | Linux | macOS |
| --- | --- | --- |
| Copy or paste in a terminal | Ctrl+Shift+C or V | ⌘C or ⌘V |
| Copy or paste in a text field | Ctrl+C or Ctrl+V | ⌘C or ⌘V |
| Zoom in, zoom out, actual size | Ctrl+=, Ctrl+−, Ctrl+0 | ⌘=, ⌘−, ⌘0 |
| Toggle full screen | F11 where supported | ⌃⌘F |

In a terminal, Alt on Linux and Option on macOS change Enter, Backspace,
Escape, Delete, Home, End and the arrows. In an agent that supports it,
Alt+Enter adds a line without submitting. On Linux, Alt with a letter works
too. On macOS, Option with a letter types a character such as `@` or `é`,
so shortcuts such as Option+B do not reach the program.

In a Claude conversation, Ctrl+Enter sends your queued messages and draft now
instead of queueing them. It needs Claude Code 2.1.275 or later. With other
agents, and in shells and commands, Ctrl+Enter is a plain Enter.

Terminal Ctrl+C still interrupts the process. Right-click a terminal or
field for its available edits. In a popup menu use the arrow keys or
type the first letter, then press Enter. Escape returns to the opener.
F6 moves from a terminal to the controls.

Drag a session up or down the sidebar to move it. A line shows where it will
land. Escape cancels. Its right-click menu has Move up and Move down.

Drag the sidebar’s right edge to resize it between 220 and 360 logical
pixels. Pull past the minimum to snap to crumbs. Drag the same edge right to
reopen.
Drag the divider beside the work pane to resize that pane independently.
Each window keeps both preferences across session switches. Below 1100 logical
pixels the sidebar temporarily shows crumbs only. Point at a crumb, or reach it
with Tab, to see its session’s name and status beside it. Below 760 the work pane
stacks above the agent. Widen the window to restore the previous layout.

Zoom changes text, controls and terminal cells for this window. Other
windows keep their zoom. Only the terminal driver can resize the process.
Display scaling remains a system setting.

Drag empty header space to move a floating window. Linux keeps server
decorations where the window manager supplies them. In a client-drawn
frame, GPUI uses the desktop’s button layout and advertised controls.
In a tile the compositor owns the frame and resize edges.

## Try a disposable workbench

Run `make window-run` from the repository root. GPUI opens a dashboard on a
private Go daemon. Choose **Prevent duplicate refunds in Harbour**
to see a plan, research, a patch and a failing command. Close the
window or use **Quit** to stop the fixture and remove its temporary directories.
The fixture echoes input in place of a coding agent. Enter `review` in
Harbour to open a document while keeping the provider keyboard focus.
Enter `gallery` to try portrait and landscape images, a duplicate, a
broken image and a video. The video plays when ffmpeg was available
to generate the sample.

Choose **+ Shell** to start a real interactive shell in the temporary
session. The fixture uses the same keyboard and click controls as a saved session. The ×
beside a shell closes just that tab and can stop its process.

Use `make window-run REPEAT=1` to open three windows in succession on the same
daemon. Run `echo $$` in a shell, close the window and select the same session
and tab. Repeat with **Quit**. The PID should stay the same. In a separate shell,
`exec sh ./burst.sh` exercises scrollback and leaves a final line with exit code 7.
The fixture is removed after the third window closes.

To try the connection error and Retry, run the built client with an unused
socket path.

```sh
desktop/target/debug/qrouton-window --fixture "$PWD/desktop/target/missing.grpc"
```

Use `--fixture` only with a disposable daemon. It requires an absolute
`.grpc` path. Choosing a session in this mode can start its provider.

## Build and test

The window builds from `desktop/`, `rpc-rs/` and `proto/` with rustup,
protoc and native dependencies. For the launcher and tests, also install
Go 1.27 and Make. `make window-check` runs the tests against a private daemon.
The client has its own Rust 1.100.1 toolchain
and lockfile. Run its Cargo commands from this directory.

- On Arch Linux the build used `protobuf` 37.1, `libxcb`, `libxkbcommon`, `libxkbcommon-x11`, `wayland` and
  `vulkan-icd-loader`. Install a Vulkan driver and a system font. The build
  enables Wayland and X11. Isolated Sway and Xvfb with Openbox ran with
  Mesa llvmpipe from `vulkan-swrast`. These checks cover virtual displays.
  Physical input methods and screen readers still need testing.
- On macOS use a graphical login, Xcode with the Metal tools, and Homebrew
  `protobuf`. Check `xcrun -f metal` and `xcrun -f metallib`. Apple Silicon
  dependencies resolved on Linux. Native compilation and launch still need a Mac.

If protoc cannot find `google/protobuf/timestamp.proto`, set `PROTOC_INCLUDE`
to the directory containing `google/`. Use `/usr/include` on Arch or
`"$(brew --prefix protobuf)/include"` on Homebrew.

From the repository root on either system, run

```sh
(cd desktop && cargo fmt --check && cargo build --locked)
make window-check
make window-run
```

`window-check` runs without a display and supplies the private sockets required
by the Rust integration tests. One test waits for the daemon’s 30-second
client identity grace period to expire. Use `cd desktop && cargo test --locked --lib`
for a quick check while editing the view.

`make window-crash-check` kills a private daemon under a window that has no
display, and checks that it comes back.

`qrouton-window --build` prints its build label and protocol as JSON and opens
nothing. A plain `cargo build` can print an older commit, because the label is
set when the client is compiled. `make deb` and `make app` put it
in a package.
[Check packaging](../docs/development.md#check-packaging) lists what each needs.

## Preview shared controls offline

From `desktop/` run `cargo run --locked --example gallery`. The example opens a
local window with sample data. It needs no daemon, credentials or terminal
process. Resize to a narrow tile, hover and hold a button, or press Tab,
Shift+Tab and Enter or Space. The counter reports activations. Try the
disabled Paste, switch tabs, expand Brief and use the arrow keys to select a
session. The search frame shows sample content. Try the real editors in
Find and the switcher with `make window-run` from the repository root.

To compare whole screens before and after a change, run this from the
repository root. It draws them offscreen with sample data, opens no window
and starts no daemon. It needs a Vulkan driver.

```sh
make window-captures CAPTURES="$PWD/desktop/target/captures/before"
```

Each picture’s name gives the screen, the window width and the interface
size if it isn’t 100%. The `@2x` copy is the size the renderer drew.
A person compares the pictures. No check does.

In the workbench, F6 enters the controls from a terminal. Tab and Shift+Tab
move between enabled controls. Escape returns to the typing target.
The terminal keeps Tab and Shift+Tab while it has focus. In the switcher,
Tab and the arrow keys cycle through results.

Compare **Switch session** in the gallery and on the disposable dashboard.
Hold the top edge of the key, drag off and release. The activation count
should stay put. Tab back and press Space once. Try **Copy** and **Reload**
to see feedback without moving the next key.

In Harbour, open a shell and run `echo $$`. Use × to compare the live
confirmation with the gallery. **Keep open** receives focus. Enter keeps
the process running even after Tab moves to **Stop and close**. Check
`echo $$` again. To stop the process, click **Stop and close** or focus
it and press Space. Cancelling a keyboard-opened dialog returns to the
close key. Press Escape again to resume typing.

Use your desktop's display settings to check scaling. On Sway, compare
`swaymsg output <name> scale 1`, `1.5` and `2` on a test output. On macOS,
use Displays and Accessibility → Display → Reduce motion. Linux follows
the desktop portal's reduced-motion setting, with GNOME's animation
setting as a fallback. Motion plays if neither setting is available.
macOS checks the workspace preference once per second.
Native Mac display scaling and motion still need a graphical Mac.

Keep colors, spacing and text metrics in `theme`. Shared controls in `ui` own
roles, focus, layout primitives and activation. Feature modules build their
own rows and bind intents. Use those constructors in the gallery and put
availability checks in `commands`. Screens choose placement, wrapping and breakpoints.

- The rail and tab strip own scrolling. Overview groups agents by run and stage.
- The editor draws its caret, selection and IME underline against the shaped
  search line. The document reader owns gutters and source offsets for hits.
- The terminal has an independent font and line height because changing cell
  width or height resizes the PTY and changes observer scaling and pointer hits.
  Its ANSI palette, cursor and selection paint belong to the terminal.
- Pointer drags, text selection and dismissing overlays use mouse events
  directly. Click activation belongs to shared controls.
