# Qrouton design system and style guide

Text copy of the Design guide page. The canvas has the drawn examples: https://claude.ai/artifact/5z3g3drKanQ56BujM2mE9V#page-design-guide

# Start here

This guide explains the design behind the boards on New look, for whoever builds qrouton in GPUI and Rust. The boards show what each screen looks like. This page says why, so you can build the parts nobody drew.

## Which source wins

1. **The boards on New look** decide what a drawn screen contains, how it is laid out and what it says.
2. **This guide** decides values, component behaviour and anything not drawn. Where it corrects a board, the correction is listed under Known corrections, below.
3. **The current app** decides behaviour neither one mentions: what a menu item does, which errors exist, what the server returns.
4. Nothing else on the canvas is a source. Don’t build from App, Logo, Refined or the options pages.

If a board and this guide disagree and it isn’t listed below, build the board and raise it. The guide describes the design as it stands. A new decision replaces the old text in the chapter it belongs to, with its reason.

## The short version

- Qrouton is a dark, solid, slightly toy-like desktop app. Things are blocks. Blocks have a visible bottom edge, called the crust.
- If you can press it, it looks pressable: a raised key, a row that lights up, or a tab. Pressing pushes it down onto its crust.
- Blue means the main action, the selection or keyboard focus. Butter means the agent wants your attention: it is waiting for you, has finished, or is pointing at something. Nothing else gets those two colours.
- One main button per view, at most.
- Space Grotesk for headings and keys, the system font for the interface, JetBrains Mono for anything a machine wrote.
- Separate things with space and with a change of surface before you reach for a line.
- The agent’s conversation stays in the centre. Everything else is beside it.
- Show the state on the thing it belongs to. A session’s problem shows on the session’s row.
- If a control is there to handle a problem nobody has had yet, leave it out.
- There is no light mode. Don’t build a theme system for one.

## Known corrections

A few values on the boards differ from the design. Build these versions.

| Where | On the boards | Build this |
|---|---|---|
| Red text on a key or menu | `#e08995`, which is 3.5:1 on a key | `#f2b0b8` (danger on key), 5:1 |
| Quiet text on a key, like the count in Documents | `#a1a8c5`, 3.8:1 | `#c2c9ea`, 5.5:1 |
| Placeholder text in fields | `#7b819b`, 4.4:1 | `#8d93af`, 5.6:1 |
| Disabled opacity | .38, .40 and .42 | .40 |
| Icon stroke | 1.35 in the window, 1.4 in dialogs | 1.35 |
| Near-duplicate greys | `#eaedfd` and `#edf0fe`; `#3a4460` and `#3c4663`; `#1d2030` and `#1e2131` | The token in the colour chapter |
| Example root folder in Settings | `~/work` | `~/qrouton` |
| Focus ring | Butter in some base styles, overridden to blue | Blue, always |
| Refresh on the Dashboard | An arrow leaving a box | The Refresh icon, because it turns while a check runs |
| A draft whose to-do is gone | “The agent rewrote this item” | “The agent changed or removed an item while you were editing it”, because the app can’t tell which |
| Beside **Add profile…** in Settings | Two sentences about profiles and sign-in | Nothing, or why **Sign in** is off when there is no session |


---

# Principles

Qrouton runs several coding agents at once. The person using it is an engineer with seven things in progress who wants to know which one needs them. The design is calm so that answer can be loud.

## What it should feel like

Think of a good mechanical keyboard: solid, a bit playful, obviously made by someone who cared, and silent until you touch it. The name is a bread joke, and the design takes it literally in a few places: blocks have crusts, each session has a crumb, the logo is a baked Q with a crouton for a tail. The jokes are in the shapes. They are never in the words.

> Drawn on the canvas: The whole personality in one row: solid blocks, a crust along the bottom, square corners, one bright blue.

## Six principles

### Tactile, everywhere

Every control is an object with a top face and an edge. This is the most recognisable thing about qrouton and the easiest to lose, because each exception looks harmless. “Connect Linear” and “Connect GitHub” are keys, even though links would take less room, because a link reads as a different app. A text link is allowed inside a sentence the agent wrote, pointing at another document. The one other text link is the Ollama download address in Settings. It is the second way to install it, and a key there would compete with **Copy** and **Check again**.

### Quiet until it matters

Most of the window is dark grey on purpose. If three things are bright, none of them is. The main action is blue and butter is kept for the agent wanting your attention, so a screen where nothing needs you never looks as if it does.

### Real, not invented

Each panel is one qrouton already has, drawn better. Don’t add a feature to fill a space. An empty area is fine.

### Scan first, read second

An audit is a list with one line per finding, then one finding at a time. Give people a list they can take in at a glance, and put detail one press away.

### Things stay where you left them

Finished to-dos keep their place, ticked. Decided findings keep their place, dimmed. Find takes the space of the file path, so the document doesn’t jump. When something changes, change how it looks and leave where it is.

### Wait for the problem

Build the plain version first and add a control when someone misses it. The to-do list has no way to hide finished items or dismiss a whole section, because nobody has needed one.

## What qrouton is not

- **Not a web app in a window.** No hover cards, toasts sliding in from a corner, marketing gradients or skeleton shimmer. The one exception is the label beside a crumb in the narrow sidebar, because nothing else there shows a session’s name.
- **Not glass.** No blur, translucency or glow. Surfaces are opaque.
- **Not a terminal theme.** Monospace marks machine text. It isn’t decoration.
- **Not a game.** The keys are playful. Progress bars, streaks and celebrations are not coming.


---

# Visual hierarchy

On any screen, someone should be able to answer three questions in this order: does anything need me, what am I looking at, and what can I do next.

## The order of tools

Use the first tool that works. Each one further down costs more attention.

1. **Position.** The most important thing is at the top left of its pane, or alone at the bottom where the action goes.
2. **Space.** More room around something makes it matter more. A pane title has 8 px above it inside the scroll area and at least 22 px before the first group.
3. **Text tone.** Bright, normal, soft, quiet. One step is usually enough.
4. **Weight.** 400 to 500 for a name in a row, 600 for the one thing in a paragraph.
5. **Size.** Only between levels, never inside one. A row doesn’t get a bigger font because it is important.
6. **Surface.** Lift something onto a raised block, or sink it into a well.
7. **Colour.** Last, and only with the meanings in the colour chapter.

## Three levels of text in any block

| Level | Tone | Example in a session row |
|---|---|---|
| What it is | Bright `#edf0fe` or normal `#d3d9f7`, weight 500, or 700 for a session | Webhook retries |
| What describes it | Soft `#a1a8c5`, weight 400 | webhooks +2 |
| What you look up | Quiet `#8d93af`, mono | 2 documents, 11 to-dos |

If a block needs a fourth level, it holds too much. Split it or move something out.

- **Right:** Same size and weight. The undecided finding is brighter, so your eye goes to what’s left.
- **Wrong:** Size, weight and colour all shouting at once, and a badge louder than the finding it describes.

## The main action

- One blue button per view. Settings has none, because nothing there is the point of the screen.
- It sits in the footer at the left of a document pane, next to a short sentence saying what it will do. It sits at the bottom right of a dialog, last.
- When it can’t be used yet, it dims and the sentence beside it says why: “Nothing accepted yet”.
- In a dialog that destroys something there is no blue button. The safe choice is the stronger key and the destructive one is a plain key with red text. A dialog that only asks, such as the one before **Send**, loses nothing. It has the blue button as usual and no red.
- Closing a shell asks only while something is running in it.

## Density

Qrouton is dense where you scan and open where you read. The tab strip, dashboard and lists run at 13 px and the sidebar at 14 with rows of 36 to 44 px. Documents, findings and questions run at 15 px on a 23 px line with 44 px side margins. Mixing the two in one block is what makes a screen feel messy.

## Attention across the whole window

“Needs you” and “Unread” are the only things allowed to interrupt from another part of the window. Both show as butter text on the session’s row, with an optional chime when the agent asks, calls `notify` or finishes its turn. “Needs you” comes first, and adds a butter block in the dashboard’s Waiting for you column and a `!` in the narrow sidebar. Everything else waits until you look at it. There is no louder level above it. Agents would overuse one, and people would learn to ignore the sidebar.


---

# Typography

Three typefaces, each with one job. If you know who wrote the words, you know which font they use.

## Three fonts

| Font | Its job | Where it comes from |
|---|---|---|
| **Space Grotesk**, 700 | Qrouton’s own voice: titles, group headings, session names, and every key. | Bundled. Weight 700 for headings and big keys, 600 for keys, 500 for idle sessions. |
| **System font**, 400 500 600 | The interface and anything you read: labels, buttons, body text, session names in lists. | `.SystemUIFont`. San Francisco on macOS, the desktop’s own font on Linux. |
| **JetBrains Mono**, 400 500 600 | Anything a machine wrote or will read: paths, branches, commands, code, IDs, the agent’s terminal. | Bundled, on both platforms. |

Bundle JetBrains Mono and use it on both platforms, even where a board names SF Mono first. SF Mono is only there if someone has installed it, and a different width per machine would move every column of numbers.

## The scale

| Role | Looks like | Size / line | Weight | Use it for |
|---|---|---|---|---|
| title | Provider retry rules | 27 / 33 | 700 | The one title of a pane, dialog step or page |
| question | 1 file | 20 / 27 | 700 | A summary standing in for a title when space is tight |
| field title | Prevent duplicate | 21 / 27 | 700 | The one large input: a new session’s name |
| section | Summary | 18 / 24 | 700 | A confirmation’s title. 19 / 25 for a heading inside a document |
| group | High impact | 17 / 22 | 700 | A heading over a list. Settings uses 16 |
| session name | Webhook retries | 16 / 20 | 700 | The open session, above the agent. 14 / 19 in the sidebar, 500 when idle |
| body | A retry is safe | 15 / 23 | 400, 500 | Documents, findings, questions, rows in a document |
| key | Expand all | 13.5 / 18 | 600 | The words on a key. Strong keys and the main action are 14 at 700. Small keys are 13 |
| ui | Merge the change | 13 / 18 | 400, 500 | Menus, tabs, switches, settings. The default |
| small | Used when you open a file | 12 / 17 | 400 | The line under a setting, a menu’s heading |
| code | refunds/retry.go | 12 / 18 | 400 | Commands and code. 13 / 18 in terminals and code inside a sentence |
| label | webhooks +2 | 11.5 / 17 | 400 | Paths, repos, IDs. 11.5 / 16 in the sidebar |
| tag | R1 | 10 / 15 | 700 mono | Document tags only |

That is the whole scale. If a design seems to need another size, use the nearest role. Session names in the sidebar, the switcher and the dashboard are 14 px, because each row is a heading and a list item at once.

## Choosing a font

- **Did a machine write it, or will one read it?** Mono. `refunds/retry.go`, `fix/refund-retry`, `payments-api#412`, `F37`.
- **Is it naming the place you’re in?** Space Grotesk.
- **Is it a session’s name?** Space Grotesk, wherever it appears. It is the one name people look for all day, and it stops the sidebar reading as a wall of system text.
- **Does pressing it do something?** Space Grotesk. A key is qrouton talking to you, so it shares the titles’ voice, and it never looks like the command beside it.
- **Everything else** is the system font.
- Never put Space Grotesk on a menu row, a tab, a switch or anything under 13 px. Those are for scanning, not for pressing once.
- Never set a sentence in mono, except in the agent’s terminal.

- **Right:** Three voices in one block, and you can tell them apart: qrouton, a person, a machine.
- **Wrong:** All mono looks technical but says nothing. Capitals are never used for headings.

## Rules

- **Weights:** 400, 500 and 600 in the system font, 700 only in Space Grotesk. In Space Grotesk, 700 is for headings, strong keys and the main action, 600 for other keys, and 500 only for an idle session’s name. In the system font, 500 names a thing in a row and 600 picks out one phrase in a sentence.
- **Case:** sentence case everywhere. The only capitals are document tags such as R1.
- **Numbers:** tabular figures, so counts don’t jitter as they change. Set the `tnum` feature on the root text style.
- **Ligatures:** off in mono. `!=` has to look like two characters in a diff.
- **Line length:** about 75 characters at most for body text. The 552 px column in a document pane gives you this.
- **Truncation:** paths and names cut at the end with an ellipsis, and the full text is in a tooltip. Titles wrap to two lines instead. Never cut a count.
- **Interface size** in Settings scales everything together, type and spacing. Build every value as a multiple of one unit from the start.

## Letter-spacing

Space Grotesk is drawn slightly loose, and the boards tighten some headings by 1.5 to 3 percent. GPUI 0.3 has no letter-spacing setting, so the app bundles Qrouton Grotesk, a copy of Space Grotesk Bold with every letter 2.5 percent of the text size closer. It stands in for all three amounts.

- **Use it for:** titles of dialogs, New session, first run and Settings pages; group headings in Settings, the dashboard, audits and to-dos; the open session’s name; the New session name field.
- **Keep normal spacing for:** keys, tabs, session names in the sidebar, switcher and dashboard, document and question titles, the Dashboard title and the Overview summary.

Don’t position letters one at a time instead: selection, accessibility and wrapping all break.


---

# Spacing and rhythm

The spacing isn’t a strict 8 px grid. It is a short list of distances, each with one meaning. Choose by meaning and the number follows.

## The distances

| Value | What it means | Seen in |
|---|---|---|
| `2` | Parts of one control | Between the segments of a switch |
| `3` | Separate blocks in one stack | Session rows in the sidebar. The crust makes the gap look bigger |
| `6` | An icon and a label in a small key; icon keys side by side | Previous and next |
| `7` | An icon and its label | Every key and tab |
| `9` | Keys next to each other; items in a row | Accept, Reject, Defer |
| `14` | Related things in a line; rows’ inner side padding | A button and the sentence beside it |
| `22` | A new part of the same subject | Between groups in a list; padding inside a confirmation |
| `28` | A new subject | Between groups of settings |
| `44` | The reading margin | Left and right of everything in a document pane |

When two values seem to fit, pick the smaller one inside a control and the larger one between things. If you need something else, look for why. A 17 px gap usually means a 14 px gap next to a line-height problem.

## Grouping

- The gap inside a group is always smaller than the gap around it, by at least half again. In the audit list, rows touch, a heading is 4 px above its first row, and groups are 22 px apart.
- A heading belongs to what follows it, so it sits far closer to that than to what came before.
- Try space first, then a change of surface. Use a 1 px line only between rows of equal rank inside one block, such as settings or pull requests. Lines are white at 6 to 8 percent, never a solid grey.

## The layout grid

| Part | Size | Notes |
|---|---|---|
| Sidebar | 262 wide, 66 when narrow, on its own surface `#1d2031` | 10 px side padding, or 9 when narrow |
| Agent | Takes what’s left | 20 px text margin |
| Work pane | 640 at 1440 wide, resizable | 8 px from the window’s top and right, 15 px from the bottom so its crust shows |
| Header line | 50 high | Window buttons, session name and tabs share it |
| Tab strip | 38 high | Reaches the pane’s full width |
| Pane header | 62 high | Holds the file path, or Find |
| Pane footer | 46 for actions, 54 for navigation | Both can show at once |
| Settings | 920 × 690 | Sidebar plus one page |
| New session | 940 × 540 | Two halves: the session, then its repos |
| Session switcher | 440 wide | 84 px from the top, so it doesn’t cover the row you came from |
| Confirmation | 390 to 440 wide | Centred, sized to its text |

## Control heights

| Height | Used for |
|---|---|
| 24 | Small keys inside a row or next to a path |
| 28 | The standard key, menu trigger and icon key |
| 30 | Menu items and small fields |
| 32 | The main button when it stands alone; Dashboard and New session |
| 34 | Search boxes, Settings navigation |
| 36 | List rows you scan |
| 44 | List rows you act on, such as an open to-do |
| 54 | Settings rows with a second line |

## Optical corrections

These look like mistakes in the code. They are deliberate.

- **Text on a tall key sits 1 to 2 px low.** The face is lit from above and the crust adds weight below, so mathematically centred text looks high. Strong keys and main buttons have 2 px of extra top padding. The 28 px key doesn’t need it.
- **Raised things need more room below than above.** Leave the crust’s depth plus 4 px under a key: 7 px under a 3 px crust, 9 to 11 px under a 5 px one. A stack of raised blocks with a 5 px crust has an 11 to 15 px gap that looks like 8.
- **Selected rows and hover fills run 14 px past the text margin.** Row text lines up with the paragraph above it at 44 px, and its background starts at 30 px. If the fill lined up instead, the text would look indented.
- **Icons next to text sit on the text’s centre line,** not the box’s. Beside 11.5 px mono, icons shrink to 12 px and the number tucks 3 px closer.
- **A checkbox is 16 wide and 15 high,** because its 2 px crust makes up the rest.
- **The corner sticker is flush with the row’s corner,** with that one corner rounded to match. Any inset at all looks like a mistake.
- **Pane bottoms stop 15 px short of the window** so the 6 px crust and its shadow are visible.

- **Right:** The words line up down the page. The highlight goes past them.
- **Wrong:** The highlight lines up and the words don’t. Every list looks indented.


---

# Colour and surfaces

The window is built from dark blues that get lighter as they come towards you. Two bright colours carry meaning, and a small set of soft ones identify things.

## Surfaces

Depth is lightness. Darker is further away or cut into the surface. There are no translucent panels, and no soft shadows except under things that float.

Every surface and every grey carries the same lavender blue, at the strength Catppuccin Macchiato uses. It is what gives qrouton its character, so there are no neutral greys and no warm whites. For a new shade, keep the hue at 276 in OKLCH and take the strength from its nearest neighbour in the tables below.

| Colour | Token | Use |
|---|---|---|
| `#0f111b` | `well_deep` | The search box at the top of a dialog |
| `#11131d` | `strip` | Behind the tabs, hatched; the shadow inside a well |
| `#161925` | `ground` | The window: agent, dialogs |
| `#1d2031` | `sidebar` | The sidebar, one step up from the agent so the two read as separate places |
| `#181b28` | `well` | Fields, code and commands in a document |
| `#1d202f` | `terminal` | Shells; pull request lists on the dashboard |
| `#1e2131` | `footer` | Pane footers; the crust under raised blocks in a pane |
| `#26293c` | `pane` | Documents, dashboard, settings pages |
| `#2f3247` | `hover` | A row under the pointer in a pane |
| `#34384d` | `raised` | A block that holds the current item; confirmations |
| `#383c52` | `menu` | Menus |
| `#44485f` | `key` | The standard key |
| `#4e536a` | `key_strong` | Keys that matter more: New session, Keep it |

## Text

| Colour | Token | Use |
|---|---|---|
| `#edf0fe` | `text_bright` | Titles and the selected thing. Nearly white, with a trace of lavender |
| `#d3d9f7` | `text` | Normal text. 10.3:1 on a pane |
| `#c2c9ea` | `text_on_key` | Secondary text on a key or menu |
| `#a1a8c5` | `text_soft` | Descriptions, counts, hints. 6.1:1 on a pane |
| `#8d93af` | `text_quiet` | Paths, line numbers, placeholders, finished items. 4.7:1, so not on raised blocks or keys |
| `#7b819b` | `mark` | Chevrons, plus signs, strike-through lines. Never words |

## Meaning

| Colour | Token | Use |
|---|---|---|
| `#8aadf4` | `accent` | The main action, selection, focus, ticks and the current match. Text on it is `#1b2238`, its crust `#56739f`, its hover `#a3c0f8` |
| `#a9c3f7` | `accent_text` | Small blue words, like Accepted |
| `#3a4460` | `accent_soft` | The chosen option in a set |
| `#eed49f` | `attention` | The agent wants your attention: it is waiting for you, has finished, or is pointing at a line. Also a setting that needs fixing. Its block is `#4b4534` with a butter crust |
| `#e08995` | `danger` | Failed, removed lines, will be lost |
| `#f2b0b8` | `danger_on_key` | Red words on a key or menu |
| `#a0c795` | `good` | Passed, added lines, nothing left to do |

## Identity

Soft colours that tell things apart. They have no meaning beyond that, and always sit in a small area: a tag, a sticker, a crumb.

> Drawn on the canvas: Document tags keep their colour everywhere. The sidebar row is tinted 10 percent with its sticker’s colour, which is chosen by the person.

## Restraint

- **Blue and butter are never decoration.** If you want something to look nicer, change its spacing.
- **Butter is the scarcest colour.** A screen where nothing wants your attention has none on it, apart from the logo.
- **Green is not a button colour.** It reports a result. Pressing something that will turn out well is still blue.
- **Red is for loss and failure,** not for “important” and not for a cancel button.
- **Colour never works alone.** “Checks failing” is written out. A decided finding says Accepted. Selection has a crust as well as a tint.
- **Tint a surface at 10 to 12 percent, no more.** Any stronger and a sidebar of seven stickered rows looks like a flag.
- **Slides are the exception.** They are the person’s content, not the interface, so a whole slide can be crouton orange, `#f5a97f`. The app around them keeps to the rules above.
- **New colours** are taken from the identity set. If a sixth document type appears, keep the same softness as the five here, and check that dark text reads on it.

## The crust

The crust is the bottom edge of a solid block: a darker band of the same colour, with a 1 px contact shadow under it. It has no blur. Depth shows how much something matters and how far it travels when pressed.

> Drawn on the canvas: The same edge in five jobs. A blue crust says selected and a butter one says look here. An ordinary one is a darker version of its own face.

- A crust belongs to things that are pressed, picked up or lifted. Text, wells and rows at rest have none.
- A pane’s crust is lighter than its face, because it catches light against the dark window. A key’s crust is darker.
- Wells are the reverse: a 2 or 3 px dark band along the inside top.
- Never use a crust and a soft shadow on the same thing, except for menus and dialogs, which float.

## Corners

Nearly square. 1 px for tags, 2 px for fields and tiles, 3 px for every key, row, block, menu and pane. Only things that behave like a window (Settings, New session, first run, the switcher) use 10 px. A pill or a circle always looks foreign here; the only circles are the window buttons, which belong to the desktop.


---

# Component language

Every control is one of six kinds of thing. When you need a new one, decide which kind it is first, and most of its design is already settled.

## The six kinds

| Kind | Looks like | Behaves like |
|---|---|---|
| Key | A raised block with a crust | You press it and something happens |
| Row | Flat text on a surface that lights up under the pointer | You pick it, and it opens or becomes current |
| Tab | Joined to the pane it controls | You switch what the pane shows |
| Well | Cut into the surface, dark along the top | You type in it, or copy from it |
| Block | Raised and wider than its text | It holds one current thing and its controls |
| Tag | Small, flat, coloured, mono | It names something. Pressing it is up to the row it sits in |

## Keys

> Drawn on the canvas: Press any of these. The face drops by exactly the depth of its crust, so the bottom edge stays still.

| Part | Standard key | Strong key | Main action |
|---|---|---|---|
| Face | `key` `#44485f` | `key_strong` `#4e536a` | `accent` `#8aadf4` |
| Hover face | `#4e526a` | `#5a5f77` | `#a3c0f8` |
| Crust | 3 px `#2e3246` | 5 px `#34384d` | 5 px `#56739f` |
| Label | `#dee3f9`, 13.5 at 600 | `#edf0fe`, 14 at 700 | `#1b2238`, 14 at 700 |
| Side padding | 11 | 11 | 16 |
| Pressed | Drops 3 px, face `#3b3f55` | Drops 5 px | Drops 5 px |

- Labels are a verb, or a verb and its object: Accept, Refresh, Plan the accepted fixes. One to four words.
- An icon goes before the label, and only when it speeds up recognition: a plus on New session, a chevron on a menu. Most keys have none.
- An icon key needs a tooltip and an accessible name. Use one only for actions people already know by shape: close, copy, previous, next, find.
- A key that opens a menu stays pressed while the menu is open.
- A key can also be a choice. Accept, Reject and Defer are three plain keys, and the chosen one turns blue. All three look the same beforehand, so the design doesn’t suggest an answer.

## Rows

- A row is one line you scan. The name is on the left, details are mono on the right, and it cuts rather than wraps.
- Hover fills the row. In lists inside a document the fill runs 14 px past the text on both sides.
- A row that opens something ends in a small chevron. A row that does something has a key on it instead.
- A current row in navigation becomes raised, with a 5 px blue crust. Give it 7 px of extra margin below so the crust has room.
- Finished or decided rows stay put, drop to `text_quiet`, and say what happened on the right. A done to-do is struck through. One that wasn’t needed has a dash and no strike, because it wasn’t done.

## Tabs and switches

> Drawn on the canvas: The switch changes how one document is shown. Tabs change which document you’re looking at. The selected tab has its blue edge along the top, because its bottom has to join the pane.

- A switch has two or three choices. More than that is a menu.
- Tabs cut their names, then collapse: once there are more than five, the rest move into a counted key with a menu. Overview is always first and never hidden, and neither is a failing test run.
- A middle click closes a tab.
- The document tag goes before the tab’s name. Tools without a tag, such as a shell or a diff, have an icon.

## Fields

> Drawn on the canvas: Anything you type in or copy from is cut into the surface.

- The placeholder says what to type. Labels go above or to the left, and a field in a row can rely on its row for its label.
- There is no border. The inside shadow along the top is what makes it a field. Focus adds the blue ring.
- Save as people type or leave the field. Only the session form has a submit step. If saving fails, keep the text and put “Couldn’t save this” with Save again under it.

## Blocks

When you open an item in a list, it becomes a raised block in the same place: 14 px wider than the text on each side, `raised` fill, 5 px blue crust, with its controls inside. One is open at a time. When you finish it, the next one opens.

## Menus

One component for every menu: Documents, more tabs, the session’s name, right-clicks and the main menu on Linux. Section 15 of New look draws each one with its states, and labels every part.

- `menu` fill, 3 px corners, 6 px padding, a 5 px crust `#24273a` and a soft shadow. No border.
- Rows are 30 px high with 9 px side padding, one line each. A long name is cut, with the rest in a tooltip. Names never wrap.
- The row under the pointer or the arrow keys gets `#4e536a` and bright text. The one you’re looking at gets `#444960` and weight 500. No blue in either.
- Headings are 12 px, sentence case, and stay at the top while their rows scroll.
- Actions have an icon on every row or on none. Shortcuts appear only here, on the right, in quiet mono. They never appear on keys.
- Order: things you do often, then things about files, then a line, then the destructive one in `danger_on_key`, with an ellipsis if it asks first.
- A submenu overlaps its parent by 4 px, and opens on hover or the right arrow. Near the bottom of the window it lines up with the bottom of its row instead.
- Draw menus in qrouton’s own style on both platforms. The macOS menu bar is the real one.

| Behaviour | Rule |
|---|---|
| Placing | A key’s menu starts 6 px under the key and lines up with the key’s nearer edge, never with the pointer. A right-click menu starts at the pointer. Both move to stay 8 px inside the window |
| Closing | A click outside, Escape, or the key again. That click does nothing else. Focus goes back to where it was |
| Keyboard | Down opens a focused key’s menu with the first row chosen. Arrows, Home and End move. Without a search box, letters jump to a name |
| Search box | Documents and more tabs have one when there are more than 12 rows. It has the focus when the menu opens, so you can just type |
| Long lists | The list scrolls, and the last row is cut so you can tell there is more. The search box and the repositories don’t scroll |

| Menu | What is in it |
|---|---|
| Right-click a session | Reload, Switch profile, Unload, Show files, then Clean up. The row stays lit so you can see which session it is for. The same in the narrow sidebar |
| The session’s name | Branch and folder, which copy when pressed and say “Copied” for 1.4 seconds. Then Show files, Reload, Switch profile, Unload and Clean up. It is never the main menu. An open-ended session has no branch row |
| Documents | Grouped by type, always in this order: Research, Specs, Plans, Explainers, Audits, To-dos, Slides, Notes. The highest number comes first, and slides and notes go from the newest. A deck filed as another type, such as a numbered spec, stays with that type. Empty groups are left out. Below them, Galleries is a submenu of the session’s asset folders, each with its number of files. Each repository’s own documents are in a submenu at the bottom, grouped the same way |
| Document names | The document’s title. Never its file name, its date or its number again. Only a document with no title and no number shows its file name, without the extension |
| More tabs | Only the tabs that aren’t in the strip, in tab order. The close button shows on hover, and a middle click closes a tab, as in the strip. The menu stays open so you can close several |
| Right-click a tab | Move left, Move right, then Close tab. The same in the strip and in the list |

## Dialogs

- **Confirmation:** `raised` fill, 3 px corners. The title asks the question by name, “Clean up Settle ledger rounding?”. The text says what goes and what stays. The safe key is on the right, stronger, and has the focus.
- **Tasks,** such as New session: a window-like panel with 10 px corners, over a dimmed window. The work behind stays visible, because people check it while filling the form in.
- A dialog opens at once. If it has to look something up, it says so and keeps the risky key disabled until it knows. If the lookup fails, it warns about what may be lost and enables the key.
- Long lists inside a dialog fold. Up to about eight files, show them all. Beyond that, show one line per repo with a count, and open it to scroll its files.

## Slides

Slides use the same parts at projector size: solid blocks, crusts and the same three fonts. They are 1280 by 720 and always scaled as a whole.

- Headings are Space Grotesk at 66 px, 92 on the title slide and 112 on a statement. Body text is the system font at 37, card text 30. Letter spacing stays normal.
- A slide has 572 px between its top and bottom margins. Pictures and diagrams shrink into the room the text leaves. If the text is still too tall, all type and gaps go to 90%, 80%, then 70%. After that the end is cut off, and the pane says so.
- Blocks have a 10 px crust, a callout 9, and the title slide’s crumb 14. A callout says what kind it is with the colour of its crust: grey, green or butter.
- Orange marks the one thing a slide is about: a card, a box in a diagram, or the whole of a statement slide. One per slide.
- The title slide shows a crumb made from the deck’s title, in the same way as a session’s. It is always orange.
- Content and `alt` slides show their number in the bottom right corner. Position is always “4 of 10”, with no loaves.
- Emoji are drawn in colour. Each takes 1.25 times the size of the text around it, so lines break in the same places on every machine.
- A diagram grows to twice its own size or until it fills the width. On an `alt` or statement slide it stands on a block of the ordinary slide colour, because its grey lines are too faint there.
- Next to a slide in the app, speaker notes are body text. They often hold the argument the slide is too short for.

## The states every component needs

| State | What to draw |
|---|---|
| Rest | As designed |
| Hover | Face one step lighter. No movement, no delay |
| Pressed | Face down onto its crust, slightly darker |
| Focus, by keyboard | 2 px blue ring, 2 px away |
| Selected or chosen | Blue crust, or a blue face for a small key |
| Disabled | 40 percent opacity, and words nearby saying why |
| Working | The words change: “Reloading…”. The control stays its size |
| Failed | What went wrong in plain words, then a key to fix it or try again |
| Empty | One line saying so. Add a key only if there is something to do about it |

## Making a new component

1. Find the kind it belongs to in the table at the top.
2. Look in the shared components chapter. If something there is close, add an option to it.
3. Take heights, spacing and type from the existing roles. Needing a new value is a warning sign.
4. Draw every state in the table above, and the longest name you can find in your own repos.
5. Put it next to the sidebar and a document pane. If your eye goes to it first, and it isn’t waiting for you, make it quieter.


---

# Shared components

Several parts of qrouton appear in more than one place. Build each of these once. Separate copies drift apart as soon as only one of them is changed.

**The rule:** where something appears changes its width and what’s around it. It doesn’t change its anatomy, its states or its data. If a screen seems to need its own version, add a named option to the shared one.

## Session row

> Drawn on the canvas: Selected, waiting for you, idle.

The most important one to share, because it carries the most state: name, repos, what the agents are doing, document and to-do counts, sticker, selection, and short messages such as “Reloading…”. All of it should come from one session model that every place reads.

| Where | What differs |
|---|---|
| Sidebar | The full row. Can be dragged, has the right-click menu, and pressing the sticker changes it |
| Session switcher | The full row, always three lines, in a wider list. Keyboard highlight looks like selection |
| Dashboard, pull request groups | Heading form: one line, 24 px crumb, name at 14 px, same tint and sticker |
| Dashboard, waiting and to-dos | Compact form: 24 to 28 px crumb and name only |
| Narrow sidebar | Tile form: the crumb, at the same height as in the full row, so narrowing the sidebar moves no crumb. Under it on the left, a butter `!` when it needs you, a small butter square when it is unread, or a red cross when it failed. Under it on the right, the sticker. Pointing at a tile, or reaching it with the keyboard, shows the full row’s words in a label beside it |

- Build the crumb, sticker and status text as parts, and the four forms as arrangements of them. A colour or wording change then happens once.
- A **live** session has three lines: name, repo, status. An **idle** one, with no agent running, has two, with the repo and its age on the second, and its crumb at half strength. Live sessions stand out and a long list stays short.
- A pulsing 8 px teal square sits before the status while agents work.
- The repo is shown without its owner, unless two repos share a name. Screen readers always get the full name. A row has a tooltip only when its name is cut, and it holds the name alone. Document counts have a pink icon `#cfa9e0` and to-dos an orange one `#e6b08c`.
- The **crumb** is generated from the session’s folder name: a 3 by 5 pattern mirrored to 5 by 5, always eight cells. Keep the exact pattern the boards use, or every session changes its face. It is the function called `crumb` in the script of the Agent working board. The ink also comes from the folder name. It is one of eight and carries no meaning, so two sessions can share one.
- **Status text** has one source and one order: failed message, Needs you, Unread, agents working, Your turn, idle with its age.
- **A running agent that has gone quiet** says Your turn. Some agents don’t report what they are doing, so silence is the only sign that they have finished.

## Search box

> Drawn on the canvas: 34 high, `well_deep`, icon at 11 px, text at 36 px.

| Where | What differs |
|---|---|
| New session, repositories | Results below, with arrow keys moving through them while you type |
| Session switcher | The same, over sessions |
| Find in a document | A match count inside on the right, previous, next and close keys beside it, highlights in the document |

Share the behaviour as well as the look: it takes focus when it opens, arrows move the highlight without leaving the field, and Enter chooses. Escape closes the switcher and Find. In New session it clears the search, because closing would throw the form away.

## Document pane frame

Research, spec, plan, to-dos and audits all sit in one frame. It owns the header, Find, scrolling, the 44 px margins, the footer, the switch to the plain document, and what happens when the file changes on disk. A document type supplies its contents and its footer action, and nothing else.

The header is the document’s tag, its path from the folder down with the full one in a tooltip, a key to copy it, then Find on the right. A note has no number, so it shows its icon and “Note” instead of a tag.

It should also own unsaved edits. The to-do list and the audit handle “the agent changed this while you were editing” the same way: keep what the person wrote, say what happened in a butter block, and offer Copy it and Discard it. Write that once.

## Viewer

Slides and the gallery are the same part with different contents: one at a time, all as a grid, and full screen. Build it once.

| Part | Slides | Gallery |
|---|---|---|
| One at a time | The slide, then its speaker note | The picture fitted inside a well that never changes size, so nothing jumps between a tall and a wide one |
| All | Grid of three, numbered, with titles | The same grid, with file names |
| Footer action | Present, the main action | Full screen, Copy and Show file, all plain keys |
| Full screen | A click moves on | A click does nothing |
| The bar | Previous, position, next, Speaker notes, Stop presenting | Previous, position, next, Close |

- The bar hides 2.5 seconds after the pointer stops and comes back when it moves. Arrow keys work whether or not it is showing.
- Speaker notes are a second window, 520 by 720, so an audience never sees them. They show the time since Present, the slide’s title at 27 px, its note at 20, then the next slide with its title. On the last slide they say “Last slide”.
- A problem with a slide shows in the pane or the notes. The audience sees at most a plain sentence in its place.
- If something can’t be shown, say so in the same space and offer a way to open it. A video says “Videos open outside qrouton” with Open in your video player.
- A diagram opened full screen uses the same bar, with zoom keys where the position goes.

## Written document

Notes use it directly, and it is also the plain document behind research, specs, plans, to-dos and audits. One component turns Markdown into the page, wherever it appears.

| Part | How it looks |
|---|---|
| Text | System font, 15 on 23, paragraphs 13 px apart. Section headings are Space Grotesk, 19 on 25, with 34 px and a thin blue line above. The level below is the same font at 15. No capitals |
| Line numbers | Mono at 11, in the left margin, beside the first line of each block. They match the file, so a person and the agent can talk about line 33 |
| A line the agent points at | A butter block, its line number on a butter tab in the margin, and a small butter tag saying “Agent pointed here”. The document scrolls to it. It stays until the agent points somewhere else or you close the tab. Pointing never marks the session as “Needs you” |
| Code | A well with a Copy key. Names inside a sentence get a small well of their own |
| Tables | Thin lines between rows, none at the sides. Numbers line up on the right |
| Quotes | A darker block with no coloured edge |
| Checkboxes | The same box as to-dos, but it can’t be pressed. The file is the agent’s |
| Plain text files | The same frame, all mono at 13 on 22, with every line numbered |

## Plan, spec and research

These three are read a screen at a time, with the plain document one press away on the switch in the footer. They are drawn with real documents at the start of section 8, Inside a session. All three keep the frame, margins and text sizes of a written document.

| Part | What it does |
|---|---|
| Overview | The first screen of a plan or spec: what it is, title, opening paragraphs, then rows to open. A row is a number, a name that can wrap, its state and an arrow |
| Plan row | An 8 px square and a count of checks. Green is met, teal is where the agent is, an outline is not started. The agent’s row is raised and its name is bold |
| Phase | Number and state above the title, the opening, the files, then the checks with “1 of 3 met”. A phase with none says “No checks stated” |
| Files in a phase | A path with what changes under it, full width, not a two-column table. The folder is quiet and the file name bright, so seventeen of them can be scanned |
| Checks | The agent ticks them, so they don’t press. Long commands wrap inside the code background |
| Agent bar | Above the footer in a plan: which phase the agent is on, a key to go there, and Follow. Follow moves the screen when the agent moves on. When every phase is met it says so, and the key and Follow go |
| Spec overview | Open questions first, with how many are answered and a key to the next one. Decisions follow, each with its answer under it. With nothing open it says “No open questions” and the Send bar goes |
| Question | One to a screen: context, lettered options, the reason under the recommended one, and a note that can also be the whole answer. Its state sits top right: Open, Saving, Saved in S4, or Not saved with a Try again key |
| Send answers | The main key on every spec screen while questions are open. It sends what has been answered. If it can’t send, the reason is beside it |
| Decision | The chosen answer in the selection colour, then what was rejected and why, quieter. Code and the user’s own words sit in blocks |
| Lost answer | If the agent renames or removes a question you answered, the overview says so in butter and keeps your words with Copy and Discard |
| Research | One scrolling page, not screens. The summary is always open in a block. Sections fold, and Expand all and Collapse all are in the footer |
| Position | Little loaves, grouped as overview, phases or questions, then the rest. Colour is the state and a blue underline is where you are. Past about twelve, the numbers do the job alone |

## Moving documents

The dialog at launch and the block in Settings share one list of sessions, and the same words.

- Group by where the documents are going, and say what that changes for other people. Moving into a shared folder lets everyone who syncs it read them. Moving out stops that, and usually deletes teammates’ copies.
- Everything that can move starts ticked. With more than eight sessions, a search box and Select all appear above the list, as in Settings.
- A session that can’t move is listed without a checkbox, with the reason and what to do about it. The reasons are a running agent, a missing folder, a folder on another disk, a folder of the same name already there, a broken link, documents kept outside the thoughts folders, and a move that was interrupted.
- If everything moves, the dialog closes. If something doesn’t, it stays and lists only those, starting with the fact that nothing was lost.
- If a folder change is waiting for a restart, wait for the restart before asking.

## Diagram

- It sits in a well as wide as a highlighted line, and opens fitted to the width. It never opens larger than it was drawn.
- Zoom keys, the zoom level and Full screen sit in a row under the drawing, so nothing covers it. The level is also a key that fits the diagram again.
- Drag to move it once it is zoomed in. The well keeps its size, so the text below stays where it is.
- Boxes are blocks with a crust, lines are grey, and orange marks the one box the diagram is about. These are the slide colours, so a diagram looks the same in both.
- While it is being drawn, the well shows its source, dimmed. If it can’t be drawn, the source stays, with the reason above it and the line at fault in red.

## The others worth sharing

| Component | Used in | Watch out for |
|---|---|---|
| Key, in all its variants | Everywhere | One component with a size and a strength. Pressing, focus and disabled live here and nowhere else |
| Stepper: previous, next, position | Spec, plan, audit, slides, speaker notes, gallery, first run, New session | Little loaves show position up to about twelve steps. Past that, use numbers, as the audit does |
| Item that opens in place | To-dos, research sections, diff files | One open at a time for to-dos. Sections and files can all be open |
| Decision keys and a note | Audit findings, spec questions, to-dos | The note saves with the decision. Choosing moves on to the next undecided one |
| Command with Copy | To-dos, first run, Settings, errors | Copy becomes “Copied” for 1.4 seconds and the key keeps its width |
| Menu | Session menu, Documents, more tabs, organisations, Linux main menu | One component, placed at a control or at the pointer, and kept inside the window |
| Confirmation | Clean up, delete a profile | Focus on the safe key. Enter must never destroy anything |
| Notice block | File changed, setting needs fixing, GitHub signed out | Butter block, one bold line, one normal line, up to two keys |
| Document mark | Tabs, Documents, more tabs, document headers, references in text | One table gives each type its tag or icon and its colour. In a list every tag is 31 px wide, P1 to P99, and icons are centred in the same width |
| Repo row | New session, adding repos later, switching to guided, Settings | Its Edit key turns green when you’ll change that repo. It looks the same after the session starts |
| Pull request line | Dashboard, session overview | One wording for each status, shared by both. A finished one says only Merged or Closed. The dashboard also draws finished ones quieter |
| Slide | Slides pane, All slides, presenting, the next slide in speaker notes | Draw it once at 1280 by 720 and scale it. Never lay it out again at another size |
| Agent tree | Session overview | Its status words must match the session row’s |

## What not to share

- Don’t build one “list” component for everything. Session rows, findings and pull requests look alike at rest and share almost no behaviour. Share the row’s measurements and hover as constants.
- Don’t build a “card”. Qrouton has blocks with specific jobs. A generic card invites grids of boxes.
- Two uses are a coincidence until a change has to be made in both. The parts listed above have passed that test.


---

# Interaction and motion

Motion in qrouton is mechanical. Things press, slide a short way and stop. It answers what you did, and in daily use it almost never happens by itself. The first run is where it gets to play.

## Pressing

> Drawn on the canvas: Press and hold. The face goes down at once and comes back with a slight overshoot.

- Down in 40 ms, up in 130 ms with a small bounce. Going down has to feel immediate. If only one half can be animated, animate the release.
- The face moves by exactly the depth of the crust and the crust disappears, so the bottom edge doesn’t move. Nothing around the key shifts.
- The area you can press stays still while the face moves. Otherwise the key can slide out from under the pointer at its top edge and flicker.
- Act on release, inside the key. Moving off before letting go cancels.

## When to move something

Move something only when the movement shows where it went, or that it answered a press. Everything else changes at once.

- **A change of place** moves: a repository going into the list you’ve picked.
- **A change of content** doesn’t: another session, another tab, search results, a number, a status.
- **Start from where things are.** If someone acts again halfway through, carry on from the current position. Never queue movements and never make anyone wait for one.
- **One movement at a time.** Things that move together share a start, a length and a curve.

## Timings

| What | How long | How it moves |
|---|---|---|
| Press down | 40 ms | Straight down |
| Release | 130 ms | Slight overshoot, then rest |
| Hover fill | 100 to 140 ms | Fade only |
| Something appearing over or between other things: a menu, a dialog, a block | 220 ms | Up 5 px while fading in, fast then slow |
| Something going to a new place in a list | 200 ms | Fast then slow, no overshoot. The rows around it close or open at the same time |
| A sidebar row being chosen, and the one you left | 130 ms | The blue crust grows, the old one shrinks |
| Another session, another tab | Instant | The new contents are there in the next frame, with no fade |
| A dialog changing size between steps | 240 ms | Fast then slow |
| Progress filling a crust | 250 ms a step | Steady |
| An agent working | 2.4 s, repeating | A slow fade between full and 35 percent |
| Closing anything | Instant | No exit animation |

Nothing you press in daily use takes longer than 250 ms. The dashboard’s own changes can take a little longer, because nobody is waiting on them. The first run has its own section below.

## Picking and switching

These two, the first run and the dashboard each have a board in section 14 of New look, with Play and a quarter-speed switch.

- **Picking repositories.** The row you pick slides up into the picked list, above the rows it passes, while the others close the gap. Removing one sends it back the same way. Nothing scales or pops, and typing in the search box never moves a row.
- **Switching sessions.** The agent, the tabs and the document change in the same frame. Only the sidebar moves. If a session takes longer than 150 ms to open, its row says “Opening…” and the current session stays on screen until the new one is ready.

## The first run

The dark half of the first run is a stage, and the one place in qrouton where motion is there to be enjoyed. It plays once, when someone has a minute to look. The text, the buttons and the light half stay still.

The orange square from the logo plays the agent. It hops from block to block, squashes a little when it lands, and turns butter while it waits for an answer. It has no face, and it doesn’t appear anywhere else in the app.

| Step | What happens | Length |
|---|---|---|
| 1 The problem | Four repositories drop in. Three go dark, the agent lands on the one it can see, bumps into the next and goes back | 4.3 s |
| 2 One session | The session rises, three repositories fly into it one by one and get their Edit or Read only tag, and the agent reads each | 3.1 s |
| 3 Your repositories | They stack up from the bottom and the agent lands on top. Turning an organisation off makes its repositories fall away | 1.6 s |
| 4 Worktrees | One clone drops in, three worktrees slide out from under it, and two agents work side by side | 3.5 s |
| 5 The loop | The agent moves from Research to Plan, turns butter while it asks you, then goes on to Implement | 4.4 s |
| 6 Thoughts | Documents drop into the folder. A later session starts, and its agent hops up and brings back the old research | 5 s |

- **Landing** is the same press as a key: the block goes down onto its crust and comes back up. Blocks fall for about 300 ms and settle in 170.
- **Blocks don’t tilt** as they fall, though the boards draw it. GPUI 0.3 can only rotate icons.
- **Text types out** at 13 to 17 ms a character, only in the terminal blocks.
- **Every scene ends on the still picture** drawn on its board, so stopping at any point loses nothing.
- **Next works at any point.** It stops the scene and starts the next one. Back shows the finished picture without playing it.
- The timing of every piece is in the script of the First run boards, under `SCENES`, as a start and a length in milliseconds.

## The dashboard

It shows how far each session has got. **Pull requests** lists all of them under their session: open and draft first, then merged and closed, newest update first in each part. Finished ones are quieter, but their state is as easy to read. The count beside the heading says how many are open.

People leave the dashboard open, so its movement answers one question: what just changed?

- **Opening it** brings the groups in from the top, 30 ms apart, in 430 ms. Everything can be pressed straight away.
- **A new pull request** opens a gap in its session and fades in, 260 ms. A changed one takes its place in the order at once. Both rows are lit for 1.4 seconds.
- **A merged one** turns purple and says Merged for 1.6 seconds. Then its row closes in 240 ms and opens again among the finished ones, 260 ms. If that is where it already was, it stays still.
- **A session that needs you** opens a gap in Waiting for you and drops in with the same landing as the first run, 520 ms.
- **One change at a time.** If a refresh brings several, play them in order about a second apart. With more than five, show them all at once with only the light.
- **Never move a row from under the pointer.** While the pointer is over a list, update text in place and hold anything that opens or closes until it leaves.
- Counts change at once. Nothing plays for changes made while the dashboard was closed.

## What never moves

- Lists don’t animate when items finish or their status changes. The item changes in place. The dashboard is the exception, described above.
- Numbers don’t count up.
- No bounce, shake or pulse to get attention. “Needs you” is still.
- A spinner appears only for a refresh someone asked for. For anything longer, say what is happening in words.

## Reduced motion

When the desktop asks for less motion, show every end state straight away, including the press and the first run. The working square stays solid. GPUI has a switch for this but doesn’t read the desktop’s setting by itself, so the app has to pass it on.

## Feedback

- **Every press answers within 100 ms,** even if the answer is “Reloading…”.
- **The answer appears where you pressed:** on the key, on the row, or beside it. There are no toasts. When there is nothing useful to say, the result is the feedback.
- **Short confirmations** such as “Copied” last 1.4 seconds. Row messages last about 2 seconds, then the normal status returns.
- **Long work shows real steps.** Creating a session fills each repo’s crust as it is cloned, and names the one that failed.

## Focus

- Keyboard focus is a 2 px blue ring, 2 px outside the control. Show it only when someone is using the keyboard.
- Fields show focus whenever they have it, however they got it.
- Leave room for the ring. A row at the edge of a scrolling area needs 3 px of padding or it is cut off.
- Opening a pane, dialog or Find moves focus into it. Closing puts focus back where it was.
- The agent’s terminal keeps the keyboard unless someone moves it. Opening a document must not take it. This one is easy to break and people notice straight away.

## Selection

- Exactly one session or the dashboard is selected in the sidebar.
- Selected and keyboard-highlighted look the same in the switcher, because there Enter acts on what looks selected.
- Right-clicking a row highlights it without selecting it.
- Selection never depends on hover. Moving the pointer away changes nothing.

## Attention

| State | Row | Elsewhere | Sound |
|---|---|---|---|
| Needs you | “Needs you” in butter, 500 weight | Block on the dashboard | A three-note chime, if switched on, and never for the session you’re looking at |
| Unread | A brighter name, and “Unread” in butter with a small butter square | “Unread” in butter on the dashboard | A two-note chime on the same terms, when the agent finishes its turn |
| `notify` while working | “Working” | The agent’s message, in a tab | The three-note chime on the same terms, once it has worked on for 3 seconds |
| Your turn | “Your turn”, bright. A running agent that has gone quiet says this too | None | None |
| Working | “Working” or the number of agents, with a pulsing teal square | The stage’s square fades slowly | None |
| Failed test or agent | Normal | Red tab in that session | None |
| Idle, no agent running | Two lines, the age beside the repo, the crumb at half strength | None | None |

Unread means an agent finished and you haven’t looked yet. It clears when you open the session. It is butter in the sidebar and on the Dashboard so that you don’t miss it. If a session both needs you and is unread, show only Needs you.

A session chimes once until you type in it. If that chime was for `notify`, the end of the turn is silent.

A new kind of interruption needs a very good reason. Agents will use any channel they are given until it means nothing.

## When the window isn’t active

Dim nothing. People leave qrouton on a second screen and read it while typing somewhere else. Only the window buttons and the text cursor follow the desktop’s inactive style.


---

# Iconography

Three kinds of small picture: thin line icons for actions, solid pixel shapes for identity, and the logo. They never swap jobs.

## Line icons

> Drawn on the canvas: Drawn at one and a half times size so you can see the construction.

- Drawn on a 16 px square with a 1.35 px line, round ends and round joins. No fills.
- Shapes stay about 2 px clear of the edge. Outlines sit on half pixels so straight lines are crisp.
- One idea each. If it needs a label to be understood, use the label and drop the icon.
- They take the colour of the text beside them, or one step quieter. An icon is only blue on New session and Shell, which make something.

| Size | Where |
|---|---|
| 16 | Alone in a key, search boxes, Dashboard |
| 15 | Beside a label in a key or menu |
| 14 | Section arrows, tabs, dashboard to-dos |
| 13 | Chevrons at the end of a row or in a key |
| 12 | Beside 11.5 px mono; closing a tab |
| 11, line 2.2 | The tick in a checkbox, thicker because it stands on blue |

When an icon shrinks, its line shrinks with it. That is right down to 12 px. Below that, draw it with a thicker line, as the tick does.

## Tab icons

The shape says what a tab is. For a command, a small box holds how it is going. The same marks are used in the tab strip, more tabs, Documents and document headers. Section 16 of New look draws them all.

| Tab | Mark | Colour |
|---|---|---|
| Research, spec, plan, explainer, audit, to-dos | Its tag: R7, S2, P12, E1, A2, T1 | The type’s colour |
| Note | A sheet with a turned corner | `#d9c2c0` |
| Overview | A small tree | `text_soft` |
| Shell | A bare prompt, because it is yours | `text_soft` |
| Changes | A page with plus and minus | `text_soft` |
| Gallery | A picture | `#c8cf9a` |
| Slides | A screen on a stand | `text_soft` |
| Command, running | A box with a square in it, which pulses | `#8fcdd0` |
| Command, exited 0 | A box with a tick | `#a0c795` |
| Command, exited with anything else | A box with a cross | `#e08995` |
| Command, waiting for you | A box with an exclamation mark | `#eed49f` |
| Command, stopped | A box with a dash | `text_quiet` |

- Every numbered type uses its tag, never an icon. A note is any document without a number of its own. If a numbered type has a file with no number, it gets a plain page in the type’s colour.
- A tab always has exactly one mark. The state never sits beside the icon as a second one.
- Shape and colour both change with the state, so nobody has to tell red from green.
- Only the mark is coloured. The tab’s name keeps its normal colour and says what ran, such as “go test”, not “Failed”.
- More tabs adds the word: Running, Finished, “Exited 1”, Needs you, Stopped. In the strip it is in the tooltip.
- A shell that has ended takes the box too, with its result.
- A failed command, or one waiting for you, is never moved into more tabs.

## Optical alignment

- Chevrons look too far right when centred in a key beside text. Pull them 2 px towards the label.
- The down chevron looks low. It is drawn half a pixel above centre.
- Play-like and arrow shapes are centred by weight, not by their box.
- Check at 100 and 200 percent. If a line looks grey at 100, it is off the half pixel.

## Crumbs

> Drawn on the canvas: Each session gets its own, made from its folder name.

A mirrored pixel pattern tells sessions apart at a glance, even when their names share initials, and it fits the bread. Cells must land on whole pixels, so size it in multiples of five: 10, 15, 20, 30. Never smooth it.

The ink comes from the folder name too, never from the repo. It is one of eight and carries no meaning, so two sessions can share one.

## Stickers

Stickers are the person’s own marks, chosen in Settings: a star, a question mark, a bookmark, an exclamation mark, each in one colour. They are solid, dark on their colour, and sit in the row’s top right corner, 20 by 19 px with a 3 px crust. In the narrow sidebar they sit in the bottom right corner, and an idle session’s is 15 by 11 px with a 2 px crust, so that it clears the crumb. They mean whatever the person decides, so the app never sets one or reads anything into it.

The butter `!` that marks a waiting session in the narrow sidebar is the app’s. Keep the two apart: the app’s mark goes on the bottom left corner and the person’s on the bottom right.

## The logo

> Drawn on the canvas: A baked Q whose tail is a crouton. The small ones mark a document’s type at the top of its pane.

The mark is always butter and orange next to the session’s name, on every screen including the first run. It stays there even when a larger logo is on the same screen, so its place never depends on what else is showing.


---

# Platform adaptation

Qrouton looks like itself inside the window and behaves like the desktop at its edges. The test: would someone be annoyed if this worked differently from their other apps? If so, follow the desktop.

## Who decides what

| Qrouton’s own, the same everywhere | The desktop decides |
|---|---|
| Keys, rows, tabs, blocks, menus drawn in the window | The interface font, except on keys |
| Colours and the dark theme | Window buttons: which ones, which side, what they look like |
| Space Grotesk and JetBrains Mono | Moving, resizing, tiling and full screen |
| Crumbs, stickers, tags, icons | The menu bar on macOS |
| Layout, spacing and motion | Shortcut modifiers, text editing keys, copy and paste |
| The words on screen | File pickers, notifications, opening links and files |
| Switches, checkboxes and dropdown keys | Scrollbar behaviour, reduced motion, text cursor blinking |

Dropdowns are drawn as qrouton keys, but once open they should work like the desktop’s own: type to jump, arrows, Escape.

## macOS

- Real menus in the menu bar: qrouton, File, Edit, View, Session, Window, Help. Everything in a right-click menu is also in Session, for the open one.
- Window buttons at the top left, inside the sidebar’s 50 px header. No separate title bar. In the narrow sidebar they fill that header, so there is no Switch session key: use Cmd+K or the Session menu.
- Settings is its own window, opened with ⌘ and comma.
- Drag the window by any empty part of the header line.

## Linux with a desktop, such as GNOME

- Qrouton draws its own frame, with minimise, maximise and close as 24 px circles at the right end of the tab strip. Follow the desktop’s setting if someone has moved them left or removed some. On the left they get a bar of their own above the sidebar, because a narrow sidebar cannot hold them.
- A main menu key at the top of the sidebar holds Switch session, Settings, Full screen, About and Quit. There is no menu bar.
- Shortcuts use Ctrl where macOS uses ⌘, except in the terminal, where Ctrl belongs to the shell. Copy and paste there are Ctrl Shift C and V.

## Linux with tiling, such as Hyprland or Sway

- No window buttons, no rounded window corners, no shadow. The compositor draws the border and does the rest.
- Settings is an ordinary second window and tiles like one. Don’t force it to float.
- Assume any size at any moment, and never ask to be resized.

## Getting narrower

| Width | What changes |
|---|---|
| Over about 1100 | Sidebar with full rows, agent, work pane |
| About 760 to 1100 | The sidebar becomes 66 px of crumbs. Documents shows only its icon and count |
| Under about 760 | The work pane goes above the agent. Dialogs fill the tile and stack their halves |

The agent never goes away and never becomes a tab. If there is room for one thing, it is the conversation. The widths are starting points. Move them when real use says so.

## Things that differ in words

- “Show files”, not “Reveal in Finder”, so the menu is the same on both.
- Install commands match the system. `brew install` on macOS; on Linux, name the package and let people use their own manager.
- The default folder is `~/qrouton` everywhere.


---

# Design judgement

The treatments that don’t belong in qrouton are mostly reasonable ideas from other apps. Here are the likeliest ones, each beside the version to build.

## Nearly right

- **Right:** Two plain keys. They look like the rest of qrouton.
- **Wrong:** Tidy, and it saves space, but it’s a web page. Nothing here says you can press it.

- **Right:** Three equal choices. The chosen one turns blue afterwards.
- **Wrong:** Traffic lights push you towards Accept, thirty-eight times in a row.

- **Right:** The dangerous key says what happens. The safe one is stronger and has the focus.
- **Wrong:** The brightest thing on screen is the mistake, and “Confirm” doesn’t say what you’re confirming.

- **Right:** Two words in butter. In a dark sidebar that is plenty.
- **Wrong:** Fill, outline, glow, dot and an exclamation mark all say the same thing. With three sessions waiting, the sidebar is a fire.

- **Right:** One block per session, one line per pull request. You can run your eye down each column.
- **Wrong:** A wall of cards. With seven sessions open it is impossible to scan.

- **Right:** A heading, some space, a setting.
- **Wrong:** A box in a box, with a tiny capital label. Every line on it is there to do what space would do.

## Mistakes that look like care

| It seems helpful to… | But… | So |
|---|---|---|
| Add a filter, a hide button or a bulk action to a new list | Nobody has a long list yet, and each control is one more thing to read | Ship the list. Add it when someone asks twice |
| Show every field you have | People stop reading at the second | Show what is needed to decide. Put the rest behind one key |
| Show shortcuts on keys | It fills the window with grey letters for people who already know them | Menus only |
| List every to-do from every agent on the dashboard | Agents write a lot of to-dos | One line per session, with a count |
| Remove finished things to tidy up | A slip can’t be undone, and the list jumps | Dim them where they are |
| Explain a control with a sentence under it | If it needs that, its name is wrong | Rename it. Keep second lines for consequences |
| Add an empty-state picture | It’s charming once | One line of text |
| Give a rare case its own layout | Two layouts to maintain, and both drift | The same layout with different words |
| Hide something on one screen because it’s already shown elsewhere | Now there is a rule, and it will have a bug | Show it every time |

## Questions to ask before you call it done

- Cover the colours with your hand. Is it still clear what is selected, what is pressable and what’s wrong?
- Blur your eyes. Is the first thing you see the thing that needs you, or the thing you’re reading?
- Is every pressable thing raised, a row, or a tab?
- Is there more than one blue block? Which one is the point of the screen?
- What does it look like with 300 of them? With none? With a 60-character name?
- What is on screen while it loads, when it fails, and when the agent changes it halfway through?
- Can you do all of it from the keyboard, and does the focus end up somewhere sensible?
- What could you take away?

## When you’re unsure

Choose the quieter one. Choose the one that already exists. Choose the one with fewer states. If two still seem equal, choose the one that would look more at home beside the sidebar.


---

# Words

The words are part of the design, and they are where a careful screen most easily goes wrong. Write the way you’d tell a colleague sitting next to you.

## Rules

- Say what happens, with ordinary verbs. “Deletes its worktrees”, not “Performs cleanup”.
- Name the thing. “Clean up Settle ledger rounding?”, not “Are you sure?”.
- A key and its result use the same word. Refresh leads to “Updated just now”. Copy leads to “Copied”.
- One idea per line. If a second sentence only reassures, delete it.
- No “please”, “oops”, “successfully”, “simply” or exclamation marks.
- No bread jokes in the text.
- Numbers are digits: 3 files, 11 to-dos.
- Use the user’s words for their things: repo, worktree, branch, pull request. Don’t explain them, except in the first run.

## In practice

| Situation | Not this | This |
|---|---|---|
| Save failed | An error occurred while saving your changes | Couldn’t save this |
| Profile can’t switch yet | Conversation not initialised | Send it a message first |
| Nothing in an audit | Great news! No issues were found | Nothing to fix |
| A disabled key | (nothing) | Nothing accepted yet |
| Checking failed | Unable to determine uncommitted changes status | Couldn’t check for uncommitted files. Any that are there will be lost. |
| Agent finished asking | Your input is required | Needs you |
| Ticket missing | 404 Not Found | No ticket called PAY-212 |

## Errors

Say what didn’t happen, then why if you know, then what to do. Put the key that fixes it next to the words. Show the raw message only when it would help someone search for it, in mono, under the plain one.

## Same word every time

| Use | Not |
|---|---|
| session | workspace, project, task |
| repo in running text, repository in headings | codebase |
| document | artifact, file (a file is something in a repo) |
| to-do | todo, task, action item |
| Needs you | Waiting, Blocked, Attention |
| finished, for work an agent or person did | completed, done (Done is a key) |
| clean up | delete session, archive |
| switch to guided | escalate, upgrade, RPI |


---

# Handover notes

What to know before building in GPUI: behaviour to follow, things GPUI affects, what has no board yet, and questions still open.

## Behaviour to build

Where the current app does something different, follow this table.

| Area | What it does |
|---|---|
| Switching sessions | The switcher, on ⌘K or Ctrl K, is the only shortcut for this. Super or ⌘ with 1 to 9 does nothing |
| Notifications | Only an optional chime, when an agent needs you, calls `notify` or finishes its turn. There is no red bell or notifications tab |
| First run | A tour of the problem, sessions, repos, worktrees, the loop and thoughts, shown once. It checks for a coding agent and for GitHub, and can be passed without either |
| Folders | Sessions go in `~/qrouton` by default |
| Tickets | A new session accepts a ticket number as well as a link, for Linear and GitHub |
| Dashboard | Groups pull requests by session, in the sidebar’s order. To-dos are a count per session, and pressing one opens that session’s list |
| To-dos | Finished items stay in place. If the agent rewrites the list while you’re typing, your note is kept |
| Audits | A list, then one finding at a time, with a number index above and no charts. Findings are grouped by impact, or by section in an audit that names its own sections. Planning needs at least one accepted finding |
| Find | Searches the whole document, including closed sections, other questions and every finding, and opens what holds the match |
| Clean up | Lists up to eight uncommitted files under their repos, and folds longer lists to a row for each repo. The safe key has the focus, so Enter never deletes. The dialog opens while it is still checking. If a repo can’t be checked, it says so in butter and allows Clean up. If the files have changed since, nothing is deleted and they are listed again. The dialog stays until the session has gone, and shows why if that fails |
| Open-ended sessions | The three stages are replaced by “Open-ended” and a Switch to guided key. Switching opens the repos dialog, where adding repos is optional. The old agent writes a summary first, whoever asked for the switch, and the new one starts from it |
| Updates | A key above New session, shown only when there is a newer version. On macOS it opens a panel with the Homebrew command. On Linux it opens the release page. A restart that is waiting takes its place |
| Gallery | The same viewer as slides. There is no thumbnail strip, because All does that job. Copy and Show file are keys as well as menu items |
| Moving documents | When the thoughts folders change, the next launch asks once about sessions whose documents are in the wrong one. Leave them means it doesn’t ask again until the folders change. Settings shows the same thing under Thoughts folder, checked each time it opens, so there is no Check key |
| Documents and diagrams | Text is in the system font with mono kept for code. Diagram keys are always visible, in a row under the drawing |
| Slides | One slide at a time with its note, or all of them as a grid. Presenting fills the screen, a click moves on, and the controls hide when the pointer is still. Speaker notes show the note, the next slide and the time. Decks are the same Markdown, with the same four layouts and five components |
| Bug reports | When an agent proposes one, a Review bug report key takes a row under the Agent header. It never opens by itself or takes the keyboard. The form shows the whole title and body as plain mono text, because creating it makes a public issue. Cancel has the focus, and Create issue waits until the end has been on screen. This does not wait for telemetry, because agents already tell people to choose that key |
| Session menu | “Show files” opens the session’s folder, with the same wording on both platforms |
| Sidebar | Each session is marked by its crumb, never by initials |

## Finishing an update

Installing a new version and switching to it are two moments, and they never look alike. “Update to 1.8” means it’s out. “Restart to finish updating” means it’s installed, but qrouton is still running the old one.

- Both sit above New session, and only one shows at a time. If a restart is waiting, it wins, even when a newer version is out.
- The restart key has its own icon and stands alone, with “1.8 is installed” in its tooltip. It opens a panel when pressed, never by itself. On macOS it is also in the qrouton menu, and on Linux in the main menu.
- The panel lists every session with something open: working first, then those that need you, then the rest. It stays up to date while it’s open. Pressing a row goes to that session. If nothing is running, there is no list.
- Under the list are at most two lines of consequences. “5 agents will be stopped, and their sessions will reopen waiting for your input”, and “1 shell will close”. Helpers are counted but don’t come back, so the line names the sessions. Neither ends in a full stop. Leave out a line that has nothing to count.
- No version is named under the title. Where a version is shown, a build without a release gives the first 8 characters of its hash.
- Later is the stronger key and has the focus. It closes the panel, and the restart key stays. Enter never restarts.

| Moment | What to show |
|---|---|
| After Restart now | The window dims behind one card, with nothing to press. The new version is checked first, and nothing stops until it has started |
| The new version won’t start | Nothing has been stopped, and the panel says so, with the reason in mono, Try again and Close |
| The daemon refuses | The same panel, titled “qrouton didn’t restart”, with the daemon’s own reason |
| Nobody knows how it ended | The panel says that agents may have been stopped. Never say that nothing was |
| Coming back | A new window opens on the same session, without its shells and commands, and the old one closes after it. A line at the bottom names any session that did not reopen |

## What GPUI affects

- **Crusts and wells** are shadows with no blur, outside for a crust and inside for a well. Both exist in GPUI 0.3. Check they stay sharp at 100, 150 and 200 percent.
- **Pressing** moves the face, not the layout and not the area that catches the pointer.
- **Letter-spacing** isn’t available. Tight headings use a second font, described under Typography.
- **Balanced line breaks** for titles aren’t either. Titles are short, so leave it.
- **Focus rings** need drawing. There is no outline outside a box by default.
- **Video** has no built-in player. The gallery shows images only, and a video offers Open in your video player. The playback boards on the Later page are not part of this build.
- **Sticker tints** can be mixed once per sticker and stored, instead of blended every frame.
- **Accessibility** roles and names are supported in 0.3. Set them as each component is built. Adding them later never happens.

## Later

These are not part of this build. Leave them out, and don’t design a stand-in.

- **Video playback** in the gallery. The boards are on the Later page.
- **The crouton on a marketing website.** The first-run scenes are the starting point. In the app it stays in the first run only.

## Open questions

This guide picks an answer for each of these so nobody is blocked, but they haven’t been agreed.

| Question | What the guide assumes |
|---|---|
| An inactive window | Nothing dims |
| Widths where the layout changes | 1100 and 760 |
| How many uncommitted files before the list folds | Eight |
| Which session the switcher highlights first | The last one used |

## Keeping this alive

- Change the guide in the same piece of work that changes the design.
- Write the reason down. “Butter only for attention, because on buttons it makes everything look urgent” is worth more than the hex value.
- Write in the present. Say what the design is and why, and leave out what it used to be.
- When a rule gets in the way twice, question the rule.
- Delete rules that no longer describe the app.
