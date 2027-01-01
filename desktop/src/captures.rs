use crate::{
    commands::{Intent, Popup, SubmenuKind},
    document::Op,
    link,
    machine::Machine,
    machines::Halt,
    session::{self, ChoiceResult, Mode, Rpc, State, View},
    session_menu::{
        Operation, Request,
        clean_up::{Check, Found, Stage},
    },
    settings::Settings,
    setup::Setup,
    slides, strings,
    tabs::Decision,
    terminal::{Size, Terminal},
    window::Workbench,
};
use gpui::{
    AppContext, Context, HeadlessAppContext, MouseDownEvent, MouseMoveEvent, PlatformInput,
    PlatformTextSystem, Render, Window, px, size,
};
use qrouton_rpc::v1;
use std::{
    path::PathBuf,
    sync::{Arc, LazyLock},
    time::{Duration, SystemTime},
};

/// Width, height and interface scale. The first two match the sizes the boards are drawn at.
const SIZES: [(f32, f32, i32); 7] = [
    (1908., 1020., 100),
    (1440., 874., 100),
    (1100., 874., 100),
    (760., 874., 100),
    (640., 874., 100),
    (1440., 874., 150),
    (640., 874., 150),
];

// Bundled fonts install once in a process, so every capture must share one text system.
pub(crate) static TEXT: LazyLock<Arc<dyn PlatformTextSystem>> =
    LazyLock::new(|| gpui_platform::current_platform(true).text_system());

fn capture<V: Render + 'static>(
    name: &str,
    (width, height, scale): (f32, f32, i32),
    build: impl FnOnce(&mut Window, &mut Context<V>) -> V,
    prepare: impl FnOnce(&mut V, &mut Window, &mut Context<V>),
    pointer: Option<Pointer>,
) {
    let folder = PathBuf::from(
        std::env::var_os("QROUTON_CAPTURES").expect("run this through make window-captures"),
    );
    std::fs::create_dir_all(&folder).unwrap();
    let mut cx = HeadlessAppContext::with_platform(
        TEXT.clone(),
        Arc::new(()),
        gpui_platform::current_headless_renderer,
    );
    cx.update(|cx| {
        cx.set_reduce_motion(true);
        crate::theme::install_fonts(cx);
    });
    let window = cx
        .open_window(size(px(width), px(height)), |window, cx| {
            cx.new(|cx| build(window, cx))
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(&mut cx, |view, window, cx| prepare(view, window, cx))
        .unwrap();
    // Tab widths and scroll positions settle one frame after they are measured.
    let settle = |cx: &mut HeadlessAppContext| {
        for _ in 0..3 {
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
                .unwrap();
        }
    };
    settle(&mut cx);
    if let Some(Pointer {
        x,
        y,
        pressed,
        carried,
        wheel,
        rest,
    }) = pointer
    {
        let position = gpui::point(px(x), px(y));
        let hover = MouseMoveEvent {
            position,
            ..Default::default()
        };
        let press = MouseDownEvent {
            position,
            click_count: 1,
            ..Default::default()
        };
        cx.update_window(window.into(), |_, window, cx| {
            window.dispatch_event(PlatformInput::MouseMove(hover), cx);
            if pressed {
                window.dispatch_event(PlatformInput::MouseDown(press), cx);
            }
            if let Some((x, y)) = carried {
                for position in [
                    position + gpui::point(px(0.), px(9.)),
                    gpui::point(px(x), px(y)),
                ] {
                    let carry = MouseMoveEvent {
                        position,
                        pressed_button: Some(gpui::MouseButton::Left),
                        ..Default::default()
                    };
                    window.dispatch_event(PlatformInput::MouseMove(carry), cx);
                }
            }
            if wheel != 0. {
                let turn = gpui::ScrollEvent {
                    position,
                    delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(wheel))),
                    ..Default::default()
                };
                window.dispatch_event(PlatformInput::Scroll(turn), cx);
            }
        })
        .unwrap();
        cx.advance_clock(rest);
        settle(&mut cx);
    }
    let picture = cx.capture_screenshot(window.into()).unwrap();
    let zoom = if scale == 100 { "" } else { "-150pc" };
    let stem = format!("{name}-{width}{zoom}");
    let (w, h) = (picture.width() / 2, picture.height() / 2);
    image::imageops::thumbnail(&picture, w, h)
        .save(folder.join(format!("{stem}.png")))
        .unwrap();
    picture.save(folder.join(format!("{stem}@2x.png"))).unwrap();
}

#[derive(Clone, Copy)]
struct Pointer {
    x: f32,
    y: f32,
    pressed: bool,
    /// Where the button is still down after a drag.
    carried: Option<(f32, f32)>,
    wheel: f32,
    /// How long the pointer stays before the picture.
    rest: Duration,
}

fn window(
    name: &str,
    view: impl Fn() -> View,
    prepare: impl Fn(&mut Workbench, &mut Window, &mut Context<Workbench>),
) {
    draw(name, &SIZES, None, view, prepare);
}

/// Holds the pointer still over a 1440 by 874 window, or holds the button down there.
fn held(
    name: &str,
    (x, y): (f32, f32),
    view: impl Fn() -> View,
    prepare: impl Fn(&mut Workbench, &mut Window, &mut Context<Workbench>),
) {
    for (state, pressed) in [("hover", false), ("press", true)] {
        let pointer = Pointer {
            x,
            y,
            pressed,
            carried: None,
            wheel: 0.,
            rest: Duration::ZERO,
        };
        let name = format!("{state}-{name}");
        draw(&name, &SIZES[1..2], Some(pointer), &view, &prepare);
    }
}

fn draw(
    name: &str,
    sizes: &[(f32, f32, i32)],
    pointer: Option<Pointer>,
    view: impl Fn() -> View,
    prepare: impl Fn(&mut Workbench, &mut Window, &mut Context<Workbench>),
) {
    for &size in sizes {
        let mut view = view();
        view.ui_scale = Some(size.2);
        let (commands, _, daemon) = session::channels(PathBuf::new().into(), Mode::Fixture);
        // A save then fails at once, as it does when the connection has gone.
        drop(daemon);
        let (_sender, updates) = tokio::sync::watch::channel(Arc::new(view));
        capture(
            name,
            size,
            |window, cx| Workbench::new(commands, updates, window, cx),
            &prepare,
            pointer,
        );
    }
}

/// A runtime that is never driven, so requests stay pending and cannot replace the sample data.
fn offline() -> (tokio::runtime::Runtime, Rpc) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let rpc = Rpc::unreachable(&runtime);
    (runtime, rpc)
}

fn ago(minutes: u64) -> Option<prost_types::Timestamp> {
    Some((SystemTime::now() - Duration::from_secs(minutes * 60)).into())
}

fn session(
    name: &str,
    repos: &[&str],
    sticker: &str,
    state: (&str, i32),
    minutes: u64,
    (docs, todos): (i32, i32),
) -> v1::SessionRow {
    v1::SessionRow {
        name: name.into(),
        slug: name.to_lowercase().replace(' ', "-"),
        sticker: sticker.into(),
        opened: ago(minutes),
        docs,
        repos: repos
            .iter()
            .map(|name| v1::SessionRepo {
                name: (*name).into(),
                role: "editing".into(),
            })
            .collect(),
        todos: Some(v1::TodoRollup {
            open: todos,
            ..Default::default()
        }),
        summary: Some(v1::AgentSummary {
            running: !state.0.is_empty(),
            state: state.0.into(),
            active: state.1,
            coverage: "full".into(),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn base() -> View {
    let mut provider = Terminal::new("provider".into(), "one".into(), Size::default());
    provider.output(&v1::TerminalOutput {
        terminal_id: "provider".into(),
        lifetime: "one".into(),
        replay: true,
        data:
            "Research finished\r\n  The provider deduplicates requests with the same key.\r\n\r\n\
               I need one decision before the plan.\r\n  Which key should retries use?\r\n\r\n> "
                .into(),
        ..Default::default()
    });
    provider.pane.target.generation = 1;
    let mut view = View {
        mode: Mode::Normal,
        status: State::Connected,
        active: "provider".into(),
        panes: vec![provider.pane],
        ..Default::default()
    };
    view.tree.provider_label = "Claude Code".into();
    let chrome = &mut view.chrome;
    chrome.slug = "webhook-retries".into();
    chrome.identity = "Webhook retries".into();
    chrome.branch = "feat/webhook-retries".into();
    chrome.terminal = "provider".into();
    chrome.mode = "RPI".into();
    chrome.stages = Some(v1::Stages {
        research: true,
        plan: true,
        implement: false,
    });
    chrome.stickers = [
        ("star", "blue", "star"),
        ("mark", "green", "bookmark"),
        ("ask", "orange", "question"),
    ]
    .map(|(id, colour, symbol)| v1::Sticker {
        id: id.into(),
        colour: colour.into(),
        symbol: symbol.into(),
        label: id.into(),
    })
    .to_vec();
    chrome.sessions = vec![
        session(
            "Prevent duplicate refunds",
            &["payments-api", "merchant-web"],
            "star",
            ("working", 3),
            20,
            (3, 1),
        ),
        session(
            "Invoice PDF layout",
            &["merchant-web"],
            "ask",
            ("needs_you", 1),
            45,
            (2, 0),
        ),
        session(
            "Rotate staging keys",
            &["infra"],
            "mark",
            ("", 0),
            180,
            (1, 2),
        ),
        session(
            "Webhook retries",
            &["webhooks", "provider-sdk", "infra"],
            "star",
            ("working", 1),
            60,
            (2, 11),
        ),
        session(
            "Design token cleanup",
            &["design-tokens", "merchant-web", "checkout"],
            "mark",
            ("", 0),
            20_160,
            (5, 0),
        ),
    ];
    view
}

fn reading(kind: &str, badge: &str, path: &str, text: &str) -> View {
    let mut view = base();
    view.surfaces.tabs = vec![
        v1::Tab {
            id: "home".into(),
            kind: "overview".into(),
            label: "Overview".into(),
            pinned: true,
            ..Default::default()
        },
        v1::Tab {
            id: "page".into(),
            kind: "document".into(),
            label: "Webhook retries".into(),
            badge: badge.into(),
            source: path.into(),
            format: if kind == "DIFF" { "diff" } else { "markdown" }.into(),
            ..Default::default()
        },
        v1::Tab {
            id: "shell".into(),
            kind: "terminal".into(),
            icon: "shell".into(),
            label: "Shell 1".into(),
            ..Default::default()
        },
    ];
    view.surfaces.selected = "page".into();
    view.chrome.documents = vec![v1::SessionDocument {
        name: badge.into(),
        path: path.into(),
        kind: kind.to_lowercase(),
        id: badge.into(),
        at: ago(12),
        title: "Webhook retries".into(),
    }];
    view.documents.insert(
        "page".into(),
        v1::Document {
            text: text.into(),
            hash: "saved".into(),
            format: if kind == "DIFF" { "diff" } else { "markdown" }.into(),
            source: path.into(),
            path: path.into(),
            kind: (!matches!(kind, "" | "DIFF")).then(|| kind.into()),
            tells: vec!["Tests".into()],
            ..Default::default()
        }
        .into(),
    );
    view
}

fn review(this: &mut Workbench, op: Op, window: &mut Window, cx: &mut Context<Workbench>) {
    this.run(
        Intent::Review("page".into(), "saved".into(), op),
        window,
        cx,
    );
}

const NOTE: &str = "# Retry rules\n\nA retry is **safe** when the provider sees the same `Idempotency-Key`.\n\n\
## Backoff\n\n- Wait 1 s, then double it, whatever [the provider](https://example.com/retries) says about how long to leave it\n- Give up after 24 hours\n  - Tell the merchant\n\n\
| Attempt | Wait | Seconds | Rounded once |\n|---|---|---|---|\n| First | One second | 1 | 1.075163 |\n| Second | Two | 2 | 2.15 |\n\n\
### Checked so far\n\n1. March, all currencies\n2. November\n\n- [x] Refunds\n- [ ] Fees\n\n\
```go\nfunc Backoff(n int) time.Duration {\n\treturn time.Second << n\n}\n```\n";

const PLAN: &str = "# One workbench, several clients\n\n\
Today the desktop starts a core, talks to it over an in-memory connection and takes every child down when it quits.\n\n\
## Phase 1 — Address the session the user clicked\n### Verify\n- [x] One\n\
## Phase 2 — Give a connection a lifetime\n### Verify\n- [x] One\n\
## Phase 3 — Keep each view and its stream independent\n### Verify\n- [ ] One\n\
## Phase 4 — Let a second client watch and take over\n### Verify\n- [ ] One\n\
## Phase 5 — Try the API from Rust while the desktop still hosts it\n### Verify\n- [ ] One\n- [ ] Two\n\
## Phase 6 — Close the desktop and leave the work running\n### Verify\n- [ ] One\n- [ ] Two\n- [ ] Three\n- [ ] Four\n";

const SPEC: &str = "# One workbench, several clients\n\n\
You leave a build running on the laptop in one session, check another on the phone and come back to open a shell.\n\n\
## Open questions\n\n\
### Q1 — Who can type into a terminal?\n\n- A. Everyone at once\n- B. One driver for each terminal (recommended: you can take over when you need to)\n\nAnswer: B\n\n\
### Q2 — Whose viewport should the agent hear about?\n\n- A. The client that is driving\n- B. The last client that moved (recommended: it is the one you are looking at)\n\nAnswer:\n\n\
## Decisions\n\n### What the clients share\n\nA session owns its tabs. A client chooses what to look at.\n\nWatching costs only the output you ask for.\n\n\
### Q3 — Who can copy from a terminal?\n\nChosen: B. Copy goes to the client that asked, through `terminal.Copy`. Every other client keeps its own clipboard, so nothing changes under your hands.\n\n\
Rejected: A. Copy to every client. It would [overwrite a clipboard](https://example.com/clipboard) nobody was looking at.\n\n\
Rejected: C. Ask each time.\n";

const RESEARCH: &str = "# How do retries work today?\n\n## Summary\n\nThe provider deduplicates requests with the same key.\n\n\
## Where are retries sent?\n\nIn `webhooks/send.go`.\n\n## What happens after a restart?\n\nThe queue is read again.\n\n## Open questions\n\n- Does the sandbox deduplicate?\n";

const TODO: &str = "# Ship webhook retries\n\n## Before the release\n\n\
- [x] Merge the signing change\n- [x] Add WEBHOOK_SECRET to staging — Used the new key\n- [-] Clear the staging queue\n\
- [ ] Add WEBHOOK_SECRET to production\n  - Where: Vault, production\n  - Run: `vault kv put secret/webhooks key=@webhook.key`\n  - Check: `vault kv get -field=key secret/webhooks`\n\
- [ ] Merge the retry change\n- [ ] Create the retry queue in production\n\n\
## Release\n\n- [ ] Turn on retries for one merchant\n- [ ] Watch the error rate\n";

const DECK: &str = "---\nmarp: true\n---\n\n# Webhooks that keep trying\n\n<!-- _class: title -->\n\nHow retries work from January\n\n---\n\n\
## What was wrong\n\n- We sent each webhook **once**\n- If the merchant’s server was down, the event was gone\n- Support sent the lost ones again by hand\n\n\
<!--\nStart with what it was like for merchants. They usually noticed before we did.\n\n143 is only the ones someone complained about.\n-->\n\n---\n\n\
<!-- _class: statement -->\n\n# One bad minute lost the event.\n\nWe never tried again.\n\n---\n\n\
## Backoff\n\n| Attempt | Wait |\n|---|---|\n| 1 | 1 s |\n| 2 | 2 s |\n";

const DIFF: &str = "diff --git a/refunds/retry.go b/refunds/retry.go\n--- a/refunds/retry.go\n+++ b/refunds/retry.go\n@@ -10,3 +10,4 @@ func Retry(r Refund) error {\n \tkey := r.ID\n-\treturn send(r)\n+\treturn send(r, WithKey(key))\n+\t// The provider drops a repeat.\n }\n\
diff --git a/refunds/retry_test.go b/refunds/retry_test.go\nnew file mode 100644\n--- /dev/null\n+++ b/refunds/retry_test.go\n@@ -0,0 +1,2 @@\n+package refunds\n+\n";

fn audit() -> String {
    let titles = [
        "Two retry timers can run at once",
        "The backoff is written twice",
        "An unused flag hides the queue",
        "The signing test can’t fail",
    ];
    let mut text = String::from(
        "# Webhook retries\n\n## Summary\n\nStart with F37. Until it’s fixed, nothing tests the signature.\n\n\
         Four tools ran.\n\n## Tests\n\n",
    );
    for n in 1..=38 {
        let impact = ["high", "medium", "low"][n % 3];
        let triage = ["", "accept", "", "defer", "", "reject"][n % 6];
        text.push_str(&format!(
            "### F{n} — {}\nImpact: {impact}\nLocations: `sign/sign_test.go:22`\n\
             Evidence: It compares the signature with itself, so it passes whatever the code does.\n\
             Verdict: Both sides come from the same call, so they can’t differ.\n\
             Proposed fix: Compare it with a signature from the provider’s docs.\n\
             Behaviour risk: Safe. Only the test changes.\nConfidence: high\nTell: tests\n\
             Source: The test file\nTriage: {triage}\n\n",
            titles[n % 4]
        ));
    }
    text
}

const SOURCE: &str = r#"//! How long a refund waits before it is sent again.

use std::time::Duration;

/// Gives up after a day, because the provider forgets the key by then.
const LIMIT: Duration = Duration::from_secs(24 * 60 * 60);

pub struct Retry {
    attempt: u32,
    key: String,
}

impl Retry {
    /// The wait before the next attempt, or nothing once it is time to stop.
    pub fn wait(&self) -> Option<Duration> {
        // One second, then twice as long each time.
        let wait = Duration::from_secs(1) * 2u32.checked_pow(self.attempt)?;
        (wait < LIMIT).then_some(wait)
    }

    pub fn header(&self) -> (&'static str, &str) {
        ("Idempotency-Key", &self.key)
    }
}
"#;
const CODE: &str = "# Retry rules\n\nThe worker sends each event again until it lands.\n\n\
```go\n// Settle rounds once, at the end.\nfunc Settle(amount Money, tries int) (Money, error) {\n\tif tries > 24 {\n\t\treturn nil, errors.New(\"gave up\")\n\t}\n\n\treturn amount.RoundHalfEven(2), nil\n}\n```\n\n\
The page asks for the same thing:\n\n\
```ts\nexport interface Retry { id: string; tries: number }\n\nconst wait = async (retry: Retry): Promise<void> => {\n  await sleep(2 ** retry.tries * 1000); // doubles each time, and never waits longer than the merchant asked for\n};\n```\n\n\
Then try it:\n\n\
```sh\n# Send one event twice\nfor n in 1 2; do\n  curl -s \"$HOST/events\" --data @event.json | jq '.id'\ndone\n```\n\n\
```wat-is-this\nif this is (code) { return \"plain\" } // 42\n```\n";

const TODO_PATH: &str = "thoughts/shared/todos/T1-2026-12-24-webhook-retries.md";
const AUDIT_PATH: &str = "thoughts/shared/audits/A1-2026-12-24-webhook-retries.md";
const SPEC_PATH: &str = "thoughts/shared/specs/S4-2026-12-18-one-workbench-several-clients.md";

#[test]
#[ignore]
fn documents() {
    let research = "thoughts/shared/research/R1-2026-12-20-retries.md";
    let plan = "thoughts/shared/plans/P4-2026-12-19-one-workbench-several-clients.md";
    for (name, kind, badge, path, text) in [
        ("document", "", "", "docs/retries.md", NOTE),
        ("plan", "PLAN", "P4", plan, PLAN),
        ("spec", "SPEC", "S4", SPEC_PATH, SPEC),
        ("research", "RESEARCH", "R1", research, RESEARCH),
        ("todo", "TODO", "T1", TODO_PATH, TODO),
        ("audit", "AUDIT", "A1", AUDIT_PATH, &audit()),
        ("diff", "DIFF", "", "refunds.diff", DIFF),
    ] {
        window(name, || reading(kind, badge, path, text), |_, _, _| ());
    }
}

#[test]
#[ignore]
fn spec_question() {
    window(
        "spec-question",
        || reading("SPEC", "S4", SPEC_PATH, SPEC),
        |this, window, cx| review(this, Op::At(1), window, cx),
    );
    let sizes = [SIZES[1], SIZES[4]];
    let spec = || reading("SPEC", "S4", SPEC_PATH, SPEC);
    draw("spec-decision", &sizes, None, spec, |this, window, cx| {
        review(this, Op::At(3), window, cx)
    });
    draw("spec-lost", &sizes, None, spec, |this, window, cx| {
        review(this, Op::At(1), window, cx);
        write_note(this, "On each client, not on the daemon", window, cx);
        review(this, Op::Pick("A".into()), window, cx);
        rewrite(this, "Whose viewport should", "Which viewport does", cx);
    });
}

/// A phase, and a section with no line above its title. Their titles stand at one height.
#[test]
#[ignore]
fn plan_screens() {
    let plan = format!("{PLAN}## Blockers\n\nNone.\n");
    let path = "thoughts/shared/plans/P4-2026-12-19-one-workbench-several-clients.md";
    for (name, screen) in [("plan-phase", 0), ("plan-blockers", 6)] {
        let view = || reading("PLAN", "P4", path, &plan);
        draw(name, &SIZES[1..2], None, view, |this, window, cx| {
            review(this, Op::At(screen), window, cx)
        });
    }
}

/// A patch of every repository, with a path too long for its row.
#[test]
#[ignore]
fn diffs() {
    let text = format!(
        "\n=== src/merchant-web/ ===\n{}\n=== src/payments-api/ ===\n{DIFF}",
        DIFF.replace(
            "refunds/",
            "packages/dashboard/src/components/refunds/history/"
        )
    );
    let sizes = [SIZES[1], SIZES[4]];
    let view = |label: &'static str, text: String| {
        move || {
            let mut view = reading("DIFF", "", "", &text);
            view.surfaces.tabs[1].label = label.into();
            view
        }
    };
    let one = view("diff:payments-api", DIFF.into());
    draw("diff-repository", &sizes, None, one, |_, _, _| ());
    let all = || view("diff", text.clone());
    draw("diff-repositories", &sizes, None, all(), |_, _, _| ());
    draw("diff-raw", &sizes[..1], None, all(), |this, window, cx| {
        let raw = Intent::Patch(
            "page".into(),
            "saved".into(),
            crate::document::Patch::Raw(true),
        );
        this.run(raw, window, cx);
    });
}

/// A session whose agent has not said what it is doing, at the usual width and tiled.
#[test]
#[ignore]
fn new_session_overview() {
    let sizes = [SIZES[1], (1036., 874., 100), SIZES[4]];
    let view = || {
        let mut view = overview_view();
        view.chrome.session_summary = None;
        view.chrome.session_brief = None;
        view
    };
    draw("overview-new", &sizes, None, view, |_, _, _| ());
}

/// A line the agent points at, and a file that is not Markdown.
#[test]
#[ignore]
fn pointed_note() {
    let sizes = [SIZES[1], SIZES[4]];
    let note = |line: i32, to: i32| {
        move || {
            let mut view = reading("", "", "docs/retries.md", NOTE);
            let doc = Arc::make_mut(view.documents.get_mut("page").unwrap());
            (doc.line, doc.to) = (line, to);
            view
        }
    };
    draw("document-pointed", &sizes, None, note(3, 3), |_, _, _| ());
    draw(
        "document-pointed-list",
        &sizes,
        None,
        note(7, 8),
        |_, _, _| (),
    );
    let file = || {
        let text = "# Limits for the settlement job\n\nsettlement:\n  runs_at: \"02:00\"\n";
        let mut view = reading("", "", "src/ledger/config/settlement.yaml", text);
        Arc::make_mut(view.documents.get_mut("page").unwrap()).format = String::new();
        view.surfaces.tabs[1].format = String::new();
        view
    };
    draw("document-file", &sizes, None, file, |_, _, _| ());
}

/// A source file with a match, with a selection and with a line the agent points at.
#[test]
#[ignore]
fn source_file() {
    let sizes = [SIZES[1], SIZES[4]];
    let file = |line: i32| {
        move || {
            let mut view = reading("", "", "src/refunds/retry.rs", SOURCE);
            let doc = Arc::make_mut(view.documents.get_mut("page").unwrap());
            (doc.format, doc.line, doc.to) = (String::new(), line, line + i32::from(line > 0));
            view.surfaces.tabs[1].format = String::new();
            view.surfaces.tabs[1].label = "retry.rs".into();
            view
        }
    };
    draw("source", &sizes, None, file(0), |_, _, _| ());
    draw("source-found", &sizes, None, file(0), |this, window, cx| {
        this.run(Intent::Find("page".into()), window, cx);
        this.paste_text(&this.address(), "attempt", cx);
    });
    draw("source-pointed", &sizes[..1], None, file(5), |_, _, _| ());
    draw(
        "source-selected",
        &sizes[..1],
        None,
        file(0),
        |this, _, cx| {
            this.reader
                .update(cx, |pane, cx| pane.change(cx, |ws| ws.select_all("page")));
        },
    );
}

/// Code in a page, in a spec's decision and in an open research section.
#[test]
#[ignore]
fn code_blocks() {
    let sizes = [(1440., 1100., 100), (640., 1100., 100), (640., 1100., 150)];
    let page = || reading("", "", "docs/retries.md", CODE);
    draw("code", &sizes, None, page, |_, _, _| ());
    let pointed = || {
        let mut view = page();
        let doc = Arc::make_mut(view.documents.get_mut("page").unwrap());
        (doc.line, doc.to) = (7, 8);
        view
    };
    draw("code-pointed", &sizes[..1], None, pointed, |_, _, _| ());
    for (name, text) in [("code-found", "return"), ("code-fence-found", "wat")] {
        draw(name, &sizes[..1], None, page, |this, window, cx| {
            this.run(Intent::Find("page".into()), window, cx);
            this.paste_text(&this.address(), text, cx);
        });
    }
    draw("code-selected", &sizes[..1], None, page, |this, _, cx| {
        this.reader
            .update(cx, |pane, cx| pane.change(cx, |ws| ws.select_all("page")));
    });
    let block = CODE.split("\n\n").skip(2).take(2).collect::<Vec<_>>();
    let spec = SPEC.replace(
        "Watching costs",
        &format!("{}\n\nWatching costs", block.join("\n\n")),
    );
    draw(
        "code-spec",
        &sizes[..2],
        None,
        || reading("SPEC", "S4", SPEC_PATH, &spec),
        |this, window, cx| review(this, Op::At(2), window, cx),
    );
    let research = RESEARCH
        .replace("same key.", &format!("same key.\n\n{}", block.join("\n\n")))
        .replace("In `webhooks/send.go`.", &block.join("\n\n"));
    draw(
        "code-research",
        &sizes[..2],
        None,
        || reading("RESEARCH", "R1", "retries.md", &research),
        |this, window, cx| review(this, Op::At(1), window, cx),
    );
}

fn deck() -> View {
    let mut view = reading("SLIDES", "", "thoughts/shared/decks/webhooks.md", DECK);
    let doc = Arc::make_mut(view.documents.get_mut("page").unwrap());
    doc.deck = true;
    view
}

fn turn(this: &mut Workbench, op: slides::Op, window: &mut Window, cx: &mut Context<Workbench>) {
    let stamp = this.slides.read(cx).generation();
    this.run(Intent::Slides(stamp, op), window, cx);
}

#[test]
#[ignore]
fn slide_deck() {
    let (_runtime, rpc) = offline();
    let next = slides::Op::Step(1);
    window("slides", deck, |this, window, cx| {
        turn(this, next, window, cx)
    });
    window("slides-grid", deck, |this, window, cx| {
        turn(this, next, window, cx);
        turn(this, slides::Op::All(true), window, cx);
    });
    window("slides-presenting", deck, |this, window, cx| {
        turn(this, next, window, cx);
        turn(this, slides::Op::Present, window, cx);
    });
    let view = || View {
        rpc: Some(rpc.clone()),
        ..deck()
    };
    window("slides-under-form", view, |this, _, cx| {
        draft(this, false, cx)
    });
}

#[test]
#[ignore]
fn audit_finding() {
    window(
        "audit-finding",
        || reading("AUDIT", "A1", AUDIT_PATH, &audit()),
        |this, window, cx| review(this, Op::At(3), window, cx),
    );
    let sizes = [SIZES[1], SIZES[4]];
    let page = |text: String| move || reading("AUDIT", "A1", AUDIT_PATH, &text);
    let details = |this: &mut Workbench, window: &mut Window, cx: &mut Context<Workbench>| {
        review(this, Op::At(3), window, cx);
        review(this, Op::Reasons, window, cx);
    };
    draw("audit-details", &sizes, None, page(audit()), details);
    let long = audit().replace(
        "whatever the code does.\n",
        "whatever the code does.\n\nThe helper signs the body, and the test then calls the same helper.\n",
    );
    draw("audit-long-details", &sizes, None, page(long), details);
    let decided = audit().replace("Triage: \n", "Triage: accept\n");
    draw("audit-decided", &sizes, None, page(decided), |_, _, _| ());
    let none = "# Webhook retries\n\n## Summary\n\nThe agent checked for duplicate code, dead code, \
                hand-written library code and weak tests.\n\n## Tests\n\nNone.\n";
    draw("audit-none", &sizes, None, page(none.into()), |_, _, _| ());
}

#[test]
#[ignore]
fn failed_todo() {
    window(
        "todo-failed",
        || reading("TODO", "T1", TODO_PATH, TODO),
        |this, window, cx| review(this, Op::Pick("done".into()), window, cx),
    );
}

/// A list whose rows name pull requests in each state, and one that nobody has reported.
fn todo_pulls(finished: bool) -> View {
    let mut text = TODO
        .replace("signing change\n", "signing change\n  - Where: harbour/provider-sdk#140\n")
        .replace("retry change\n", "retry change\n  - Where: harbour/webhooks#61\n")
        .replace("Watch the error rate\n", "Watch the error rate\n- [ ] Merge the alert\n  - Where: https://github.com/harbour/infra/pull/77\n- [ ] Merge the runbook harbour/handbook#9\n");
    if finished {
        text = text
            .replace("- [ ]", "- [x]")
            .replace("[x] Merge the alert", "[-] Merge the alert");
    }
    let mut view = reading("TODO", "T1", TODO_PATH, &text);
    let mut items = vec![
        pull("provider-sdk", 140, "Sign every retry", "merged", ""),
        pull("webhooks", 61, "Back off between retries", "open", ""),
        pull("infra", 77, "Alert when a webhook gives up", "draft", ""),
    ];
    for pull in &mut items {
        pull.repo = format!("harbour/{}", pull.repo);
    }
    view.chrome.pull_requests = Some(v1::PullRequestList {
        items,
        ..Default::default()
    });
    view
}

#[test]
#[ignore]
fn todos_with_pull_requests() {
    window("todo-pulls", || todo_pulls(false), |_, _, _| ());
    window(
        "todo-pull-open",
        || todo_pulls(false),
        |this, window, cx| review(this, Op::At(4), window, cx),
    );
    window("todo-finished", || todo_pulls(true), |_, _, _| ());
}

/// Types into the note on screen, without leaving it.
fn write_note(this: &mut Workbench, text: &str, window: &mut Window, cx: &mut Context<Workbench>) {
    review(this, Op::Note, window, cx);
    this.paste_text(&this.address(), text, cx);
}

/// Shows the document as an agent left it.
fn rewrite(this: &mut Workbench, from: &str, to: &str, cx: &mut Context<Workbench>) {
    let mut next = this.view.clone();
    let doc = Arc::make_mut(next.documents.get_mut("page").unwrap());
    let text = doc.text.replacen(from, to, 1);
    assert_ne!(text, doc.text);
    (doc.text, doc.hash) = (text, "rewritten".into());
    this.receive(Arc::new(next), cx);
}

#[test]
#[ignore]
fn unsaved_decisions() {
    let todo = || reading("TODO", "T1", TODO_PATH, TODO);
    let audit = || {
        let text = audit().replacen(
            "Triage: reject",
            "Triage: reject\nOne checks the log line",
            1,
        );
        reading("AUDIT", "A1", AUDIT_PATH, &text)
    };
    let done = || Op::Pick("done".into());
    let typed = "Waiting for Priya to confirm the queue name";
    window("todo-failed-note", todo, |this, window, cx| {
        write_note(this, "Used the new key from 1Password", window, cx);
        review(this, done(), window, cx);
    });
    window("todo-failed-closed", todo, |this, window, cx| {
        review(this, done(), window, cx);
        review(this, Op::At(4), window, cx);
    });
    window("todo-other-changed", todo, |this, window, cx| {
        write_note(this, typed, window, cx);
        rewrite(this, "Watch the error rate", "Watch the retry rate", cx);
    });
    window("todo-moved", todo, |this, window, cx| {
        write_note(this, typed, window, cx);
        rewrite(this, "Vault, production", "Vault, live", cx);
    });
    draw(
        "todo-kept",
        &[SIZES[1], SIZES[4]],
        None,
        todo,
        |this, window, cx| {
            write_note(this, typed, window, cx);
            review(this, Op::Pick("skipped".into()), window, cx);
            rewrite(this, "Vault, production", "Vault, live", cx);
        },
    );
    window("audit-failed", audit, |this, window, cx| {
        review(this, Op::At(3), window, cx);
        write_note(this, "Only the signer", window, cx);
        review(this, Op::Pick("accept".into()), window, cx);
    });
    window("audit-draft-moved", audit, |this, window, cx| {
        review(this, Op::At(3), window, cx);
        write_note(this, "Only the signer", window, cx);
        let line = "Impact: high\nLocations: `sign/sign_test.go:22`\nEvidence: It";
        let text = this.view.documents["page"]
            .text
            .replace(line, &line.replace("22", "31"));
        let whole = this.view.documents["page"].text.clone();
        rewrite(this, &whole, &text, cx);
    });
    window("audit-moved", audit, |this, _, cx| {
        let text = &this.view.documents["page"].text;
        let gone = text[text.find("### F5 ").unwrap()..text.find("### F6 ").unwrap()].to_owned();
        rewrite(this, &gone, "", cx);
    });
    window(
        "spec-failed",
        || reading("SPEC", "S4", SPEC_PATH, SPEC),
        |this, window, cx| {
            review(this, Op::At(1), window, cx);
            write_note(this, "Until we know more", window, cx);
            review(this, Op::Pick("A".into()), window, cx);
        },
    );
}

#[test]
#[ignore]
fn find() {
    window(
        "find",
        || reading("RESEARCH", "R1", "retries.md", RESEARCH),
        |this, window, cx| {
            this.run(Intent::Find("page".into()), window, cx);
            this.paste_text(&this.address(), "retries", cx);
        },
    );
    let sizes = [SIZES[1], SIZES[4]];
    for (name, kind, path, text, query) in [
        (
            "find-title",
            "RESEARCH",
            "retries.md",
            RESEARCH.to_owned(),
            "restart",
        ),
        (
            "find-todo",
            "TODO",
            TODO_PATH,
            TODO.to_owned(),
            "production",
        ),
        ("find-audit", "AUDIT", AUDIT_PATH, audit(), "can’t"),
        (
            "find-audit-location",
            "AUDIT",
            AUDIT_PATH,
            audit(),
            "sign_test",
        ),
    ] {
        let view = || reading(kind, "", path, &text);
        draw(name, &sizes, None, view, |this, window, cx| {
            this.run(Intent::Find("page".into()), window, cx);
            this.paste_text(&this.address(), query, cx);
        });
    }
    let below = Pointer {
        x: 1100.,
        y: 500.,
        pressed: false,
        carried: None,
        wheel: -400.,
        rest: Duration::ZERO,
    };
    let list = || reading("AUDIT", "A1", AUDIT_PATH, &audit());
    draw(
        "audit-scrolled",
        &sizes[..1],
        Some(below),
        list,
        |_, _, _| (),
    );
}

fn pull(repo: &str, number: i32, title: &str, state: &str, review: &str) -> v1::GitHubPullRequest {
    v1::GitHubPullRequest {
        repo: repo.into(),
        number,
        title: title.into(),
        state: state.into(),
        review: review.into(),
        checks_failing: number == 412,
        updated_at: ago(12),
        url: format!("https://github.com/harbour/{repo}/pull/{number}"),
        ..Default::default()
    }
}

fn dashboard_view() -> View {
    let mut view = base();
    view.chrome.slug.clear();
    view.chrome.sessions[1].summary.as_mut().unwrap().reason =
        "Should the total stay on page one?".into();
    view.dashboard = Arc::new(v1::DashboardStatus {
        checked_at: ago(0),
        sessions: [
            (
                "prevent-duplicate-refunds",
                vec![
                    pull(
                        "payments-api",
                        412,
                        "Reuse the refund key on every retry",
                        "open",
                        "",
                    ),
                    pull(
                        "merchant-web",
                        233,
                        "Show one refund to the merchant",
                        "draft",
                        "",
                    ),
                ],
            ),
            (
                "invoice-pdf-layout",
                vec![pull(
                    "merchant-web",
                    229,
                    "Keep the invoice total on page one",
                    "open",
                    "changes-requested",
                )],
            ),
            (
                "webhook-retries",
                vec![pull(
                    "webhooks",
                    61,
                    "Back off between retries",
                    "open",
                    "approved",
                )],
            ),
        ]
        .into_iter()
        .map(|(slug, pull_requests)| {
            let session = v1::DashboardSession {
                pull_requests,
                ..Default::default()
            };
            (slug.into(), session)
        })
        .collect(),
        ..Default::default()
    });
    view
}

#[test]
#[ignore]
fn dashboard() {
    window("dashboard", dashboard_view, |_, _, _| ());
    window("dashboard-states", dashboard_states, |_, _, _| ());
    window("dashboard-progress", dashboard_progress, |_, _, _| ());
}

/// What the Dashboard says about GitHub, and an empty page once nothing is known.
/// The window before its first session, here and on another machine.
#[test]
#[ignore]
fn no_sessions() {
    let sizes = [SIZES[1], SIZES[4]];
    let view = || {
        let mut view = dashboard_view();
        view.chrome.sessions.clear();
        view
    };
    draw("empty-window", &sizes, None, view, |_, _, _| ());
    let forge = Machine::away("forge");
    let remote = || away(&forge, view());
    draw("empty-window-remote", &sizes, None, remote, |_, _, _| ());
}

#[test]
#[ignore]
fn dashboard_github() {
    let sizes = [(1440., 874., 100), (640., 874., 100)];
    let first = || {
        let mut view = dashboard_view();
        view.mode = Mode::Normal;
        view
    };
    let unknown = |d: &mut v1::DashboardStatus, state: &str| {
        d.checked_at = None;
        for session in d.sessions.values_mut() {
            session.pull_requests.clear();
            session.pull_state = state.into();
        }
    };
    let later = |minutes: u64| {
        Some((std::time::SystemTime::now() + Duration::from_secs(minutes * 60)).into())
    };
    draw("dashboard-ready", &sizes, None, first, |_, _, _| ());
    let cases: [(&str, &dyn Fn(&mut v1::DashboardStatus)); 4] = [
        ("first", &|d| {
            unknown(d, "pending");
            d.refreshing = true;
        }),
        ("signed-out", &|d| {
            unknown(d, "pending");
            d.signed_out = true;
        }),
        ("limited", &|d| d.paused_until = later(40)),
        ("failed", &|d| {
            d.failed = true;
            d.checked_at = ago(42);
        }),
    ];
    for (name, change) in cases {
        let view = || {
            let mut view = first();
            change(Arc::make_mut(&mut view.dashboard));
            view
        };
        draw(
            &format!("dashboard-{name}"),
            &sizes,
            None,
            view,
            |_, _, _| (),
        );
    }
}

/// Short tab names beside long titles, with the rest under More tabs.
#[test]
#[ignore]
fn full_tab_strip() {
    let view = || {
        let mut view = overview_view();
        for (label, kind) in [
            ("shell", "terminal"),
            ("Reuse the refund key on every retry", "document"),
            ("go test", "terminal"),
            ("Back off between webhook retries", "document"),
            ("Sign every retry with a new timestamp", "document"),
        ] {
            view.surfaces.tabs.push(v1::Tab {
                id: label.into(),
                label: label.into(),
                kind: kind.into(),
                ..Default::default()
            });
        }
        view.surfaces.selected = "Reuse the refund key on every retry".into();
        view
    };
    window("tab-strip", view, |_, _, _| ());
}

/// Sessions whose pull requests are all merged, live, mixed, all closed, or missing.
fn dashboard_progress() -> View {
    let mut view = base();
    view.chrome.slug.clear();
    let aged = |minutes, pull| v1::GitHubPullRequest {
        updated_at: ago(minutes),
        ..pull
    };
    let sessions = [
        (
            "Ledger rounding",
            "star",
            vec![
                aged(
                    2900,
                    pull("ledger", 88, "Round once, at the end", "merged", "approved"),
                ),
                aged(
                    1500,
                    pull(
                        "payments-api",
                        398,
                        "Store minor units",
                        "merged",
                        "approved",
                    ),
                ),
                aged(
                    1400,
                    pull("merchant-web", 221, "Show the rounded total", "merged", ""),
                ),
            ],
        ),
        (
            "Duplicate refunds",
            "ask",
            vec![
                aged(
                    40,
                    pull(
                        "payments-api",
                        412,
                        "Reuse the refund key on every retry",
                        "open",
                        "",
                    ),
                ),
                aged(
                    12,
                    pull(
                        "merchant-web",
                        233,
                        "Show one refund to the merchant",
                        "draft",
                        "",
                    ),
                ),
            ],
        ),
        (
            "Webhook retries",
            "mark",
            vec![
                aged(
                    600,
                    pull(
                        "webhooks",
                        58,
                        "Log the response body",
                        "merged",
                        "approved",
                    ),
                ),
                aged(
                    700,
                    pull("webhooks", 55, "Retry for ever", "closed", "approved"),
                ),
                aged(
                    25,
                    pull(
                        "webhooks",
                        61,
                        "Back off between retries",
                        "open",
                        "approved",
                    ),
                ),
            ],
        ),
        (
            "Search by postcode",
            "",
            vec![aged(
                9000,
                pull("merchant-web", 190, "Try a map first", "closed", ""),
            )],
        ),
        ("Rotate staging keys", "star", vec![]),
    ];
    view.chrome.sessions = sessions
        .iter()
        .map(|(name, sticker, _)| session(name, &["infra"], sticker, ("", 0), 5, (0, 0)))
        .collect();
    view.dashboard = Arc::new(v1::DashboardStatus {
        checked_at: ago(0),
        sessions: view
            .chrome
            .sessions
            .iter()
            .zip(sessions)
            .map(|(row, (_, _, pull_requests))| {
                let session = v1::DashboardSession {
                    pull_requests,
                    pull_state: "answered".into(),
                    ..Default::default()
                };
                (row.slug.clone(), session)
            })
            .collect(),
        ..Default::default()
    });
    view
}

/// Unread, Needs you and Your turn on plain, tinted and selected rows.
#[test]
#[ignore]
fn attention() {
    for (chosen, slug) in [
        ("unread", "unread-2"),
        ("needs", "needs-you-2"),
        ("turn", "your-turn-2"),
    ] {
        let view = || {
            let mut view = overview_view();
            view.chrome.slug = slug.into();
            view.chrome.sessions = [("", 1), ("star", 2), ("ask", 3)]
                .into_iter()
                .flat_map(|(sticker, n)| {
                    [
                        ("Unread", "your_turn", "unread"),
                        ("Needs you", "needs_you", ""),
                        ("Your turn", "your_turn", ""),
                    ]
                    .map(|(name, state, attention)| {
                        let name = format!("{name} {n}");
                        let mut row = session(&name, &["infra"], sticker, (state, 1), 5, (2, 1));
                        row.summary.as_mut().unwrap().attention = attention.into();
                        row
                    })
                })
                .collect();
            view
        };
        let sizes = [(1440., 874., 100), (640., 874., 100), (1440., 874., 150)];
        draw(
            &format!("attention-{chosen}"),
            &sizes,
            None,
            view,
            |_, _, _| (),
        );
    }
}

const LONG_NAME: &str = "Reconcile every refund the provider sent twice since the last release";

fn mixed_sessions() -> View {
    let mut view = overview_view();
    view.chrome.slug = "webhook-retries".into();
    view.chrome.sessions = [
        ("Prevent duplicate refunds", "star", "working", 3, (3, 1)),
        ("Rotate staging keys", "mark", "", 0, (1, 0)),
        ("Invoice PDF layout", "ask", "needs_you", 1, (2, 0)),
        ("Design token cleanup", "", "", 0, (0, 0)),
        ("Webhook retries", "star", "working", 1, (2, 11)),
        ("Search index", "", "unread", 1, (0, 4)),
        (LONG_NAME, "ask", "", 0, (5, 2)),
        ("Broken import", "mark", "failed", 1, (1, 0)),
        ("Changelog", "", "your_turn", 1, (0, 0)),
        ("Old spike", "star", "", 0, (0, 0)),
    ]
    .map(|(name, sticker, state, active, counts)| {
        let unread = state == "unread";
        let state = if unread { "your_turn" } else { state };
        let repos = ["merchant-web", "infra"];
        let mut row = session(name, &repos, sticker, (state, active), 300, counts);
        if unread {
            row.summary.as_mut().unwrap().attention = "unread".into();
        }
        row
    })
    .to_vec();
    view
}

/// The same list in both widths, then the label beside each kind of row.
#[test]
#[ignore]
fn collapsed_sidebar() {
    let wide = [(1440., 874., 100)];
    draw("sidebar-wide", &wide, None, mixed_sessions, |_, _, _| ());
    let still = [(1440., 874., 100), (640., 874., 100), (1440., 874., 150)];
    draw(
        "sidebar-collapsed",
        &still,
        None,
        mixed_sessions,
        |w, _, _| w.collapse_rail(),
    );
    let label = |name: &str, size: (f32, f32, i32), y: f32, wheel: f32| {
        let pointer = Pointer {
            x: 33.,
            y,
            pressed: false,
            carried: None,
            wheel,
            rest: Duration::from_millis(100),
        };
        draw(
            &format!("label-{name}"),
            &[size],
            Some(pointer),
            mixed_sessions,
            |w, _, _| w.collapse_rail(),
        );
    };
    for (name, y) in [
        ("working", 130.),
        ("idle", 200.),
        ("needs-you", 260.),
        ("selected", 390.),
        ("unread", 470.),
        ("long", 540.),
        ("last", 742.),
    ] {
        for width in [1440., 640.] {
            label(name, (width, 874., 100), y, 0.);
        }
    }
    label("long", (640., 874., 150), 510., -300.);
    label("last-scrolled", (1440., 520., 100), 440., -2000.);
    for (name, x, y) in [("cut-name", 130., 540.), ("key", 23., 24.)] {
        let pointer = Pointer {
            x,
            y,
            pressed: false,
            carried: None,
            wheel: 0.,
            rest: Duration::from_millis(600),
        };
        let name = format!("tooltip-{name}");
        draw(&name, &wide, Some(pointer), mixed_sessions, |_, _, _| ());
    }
}

/// Running agents that have gone quiet, beside ones that say so and sessions with no agent.
#[test]
#[ignore]
fn quiet() {
    let view = || {
        let mut view = overview_view();
        view.chrome.slug = "quiet-and-open".into();
        view.chrome.activity = "idle".into();
        view.chrome.sessions = [
            ("Quiet and open", "star", "idle"),
            ("Not running", "mark", ""),
            ("Quiet", "", "idle"),
            ("Your turn", "ask", "your_turn"),
            ("Working", "", "working"),
            ("Also not running", "", ""),
        ]
        .map(|(name, sticker, state)| session(name, &["infra"], sticker, (state, 1), 300, (2, 1)))
        .to_vec();
        for node in view.tree.nodes.iter_mut().filter(|node| node.root) {
            node.state = "idle".into();
        }
        view
    };
    let sizes = [(1440., 874., 100), (640., 874., 100)];
    draw("quiet", &sizes, None, view, |_, _, _| ());
    let dashboard = || {
        let mut view = view();
        view.chrome.slug.clear();
        view
    };
    draw(
        "quiet-dashboard",
        &sizes[..1],
        None,
        dashboard,
        |_, _, _| (),
    );
}

const LONG_QUESTION: &str = "Should the retry worker keep the refund key across a restart, or ask the provider for a new one each time and reconcile the two afterwards?";

fn pull_states() -> Vec<v1::GitHubPullRequest> {
    let mut pulls = vec![
        pull("payments-api", 412, "Reuse the refund key", "open", ""),
        pull("merchant-web", 233, "Show one refund", "draft", ""),
        pull(
            "merchant-web",
            230,
            "Fix totals",
            "draft",
            "changes-requested",
        ),
        pull(
            "provider-sdk",
            140,
            "Sign every retry, including the ones the provider asked us to send again later",
            "open",
            "approved",
        ),
        pull(
            "payments-api",
            405,
            "Store minor units",
            "merged",
            "approved",
        ),
        pull("webhooks", 58, "Log the response body", "closed", ""),
    ];
    pulls[2].checks_failing = true;
    pulls[4].checks_failing = true;
    pulls
}

fn dashboard_states() -> View {
    let mut view = base();
    view.chrome.slug.clear();
    let asking = [
        ("Long question", LONG_QUESTION, "needs_you"),
        (
            "Several lines",
            "Two choices:\n\n- keep the key\n- make a new one",
            "needs_you",
        ),
        ("No question", "", "needs_you"),
        ("Blank question", " \n\t", "needs_you"),
        (
            "Arabic",
            "هل نحتفظ بالمفتاح نفسه عند إعادة المحاولة؟",
            "needs_you",
        ),
        (
            "Japanese",
            "再試行のたびに同じ返金キーを使い続けてもよろしいですか？それとも毎回新しいキーを作りますか？",
            "needs_you",
        ),
        ("Broke", "exit status 1", "failed"),
        ("Finished work", "All done", "your_turn"),
    ];
    view.chrome.sessions = asking
        .iter()
        .zip(["star", "ask", "mark", "", "star", "ask", "", "mark"])
        .map(|(&(name, reason, state), sticker)| {
            let mut row = session(name, &["infra"], sticker, (state, 1), 5, (0, 0));
            let summary = row.summary.as_mut().unwrap();
            summary.reason = reason.into();
            if state == "your_turn" {
                summary.attention = "unread".into();
            }
            row
        })
        .collect();
    let mut dashboard = v1::DashboardStatus {
        checked_at: ago(0),
        ..Default::default()
    };
    dashboard.sessions.insert(
        "long-question".into(),
        v1::DashboardSession {
            pull_requests: pull_states(),
            ..Default::default()
        },
    );
    view.dashboard = Arc::new(dashboard);
    view
}

fn overview_view() -> View {
    let mut view = reading("", "", "docs/retries.md", NOTE);
    view.surfaces.selected = "home".into();
    let at = |minutes| ago(minutes).unwrap().to_string();
    let chrome = &mut view.chrome;
    chrome.session_summary = Some(v1::SessionSummary {
        text: "Retry failed webhooks without sending one twice.".into(),
        stage: "implement".into(),
        at: at(60),
    });
    chrome.session_brief = Some(v1::SessionBrief {
        text: "# Goal\n\nSend each webhook until the merchant accepts it.\n\n## Direction\n\n- Back off between retries\n- Sign every retry\n".into(),
        at: at(600),
        ..Default::default()
    });
    chrome.repos = [("webhooks", "editing"), ("infra", "reference")]
        .map(|(name, role)| v1::RepoStat {
            name: name.into(),
            role: role.into(),
            commits: 12,
            insertions: 340,
            deletions: 21,
            measured: true,
            ..Default::default()
        })
        .to_vec();
    chrome.pull_requests = Some(v1::PullRequestList {
        items: vec![
            pull(
                "webhooks",
                61,
                "Back off between retries",
                "open",
                "approved",
            ),
            pull("infra", 77, "Alert when a webhook gives up", "draft", ""),
        ],
        ..Default::default()
    });
    let agents = [
        ("", "", "working", true),
        ("locate", "research", "done", false),
        ("planner", "plan", "done", false),
        ("backoff", "implement", "working", false),
        ("test_verifier", "implement", "failed", false),
    ];
    view.tree.nodes = agents
        .iter()
        .enumerate()
        .map(|(n, &(name, stage, state, root))| v1::AgentNode {
            id: n.to_string(),
            run: "run".into(),
            root,
            stage: stage.into(),
            task_name: name.into(),
            state: state.into(),
            started: ago(90),
            finished: (state != "working").then(|| ago(70)).flatten(),
            ..Default::default()
        })
        .collect();
    view
}

#[test]
#[ignore]
fn overview() {
    window("overview", overview_view, |_, _, _| ());
    let states = || {
        let mut view = overview_view();
        view.chrome.session_brief = None;
        view.chrome.pull_requests.as_mut().unwrap().items = pull_states();
        view
    };
    window("overview-states", states, |_, _, _| ());
    let three = || {
        let mut view = states();
        let pulls = view.chrome.pull_requests.as_mut().unwrap();
        pulls.items.truncate(3);
        view
    };
    window("overview-pulls", three, |_, _, _| ());
    draw(
        "overview-narrow",
        &[(386., 1100., 100)],
        None,
        states,
        |_, _, _| (),
    );
}

#[test]
#[ignore]
fn gallery_menu() {
    let (_runtime, rpc) = offline();
    let view = || {
        let mut view = reading("", "", "docs/retries.md", NOTE);
        let id = view.surfaces.selected.clone();
        let tab = view.surfaces.tabs.iter_mut().find(|t| t.id == id).unwrap();
        (tab.label, tab.format) = ("Screens".into(), "assets".into());
        let names = ["before.png", "after.png", "narrow.png", "error.png"];
        let assets = names.iter().zip(1..).map(|(name, i)| v1::DocumentAsset {
            url: format!("/gallery/key/{i}"),
            source: (*name).into(),
            path: format!("/tmp/{name}"),
            kind: "image".into(),
            ..Default::default()
        });
        let gallery = v1::Document {
            format: "assets".into(),
            current_index: 1,
            revision: 1,
            assets: assets.collect(),
            ..Default::default()
        };
        view.documents.insert(id, gallery.into());
        view.rpc = Some(rpc.clone());
        view
    };
    draw(
        "gallery-menu",
        &SIZES[1..2],
        None,
        view,
        |this, window, cx| {
            let generation = this.gallery.update(cx, |gallery, _| {
                for (index, colour) in (1..).zip([0x5a4a3a, 0x3a5a4a, 0x4a3a5a, 0x5a3a3a]) {
                    let [_, b, g, r] = u32::to_be_bytes(colour);
                    let pixel = image::Rgba([b, g, r, 255]);
                    gallery.sample(index, image::RgbaImage::from_pixel(344, 236, pixel));
                }
                gallery.generation()
            });
            this.run(
                Intent::Gallery(generation, crate::gallery::Op::All(true)),
                window,
                cx,
            );
            let at = gpui::point(px(1250.), px(190.));
            this.context_menu(at, Popup::Gallery(generation, 3), window, cx);
        },
    );
}

#[test]
#[ignore]
fn galleries_submenu() {
    let view = || {
        let mut view = overview_view();
        let folders = [
            ("checkout-errors", 12),
            ("header-parity", 48),
            ("platform", 7),
        ];
        let mut galleries: Vec<_> = folders
            .map(|(name, count)| v1::Gallery {
                name: name.into(),
                folder: format!("thoughts/assets/{name}"),
                count,
            })
            .into();
        galleries.push(v1::Gallery {
            name: "Unsorted".into(),
            folder: "thoughts/assets".into(),
            count: 3,
        });
        view.chrome.galleries = galleries;
        view
    };
    window("documents-galleries", view, |this, window, cx| {
        this.run(Intent::Documents, window, cx);
        this.show_submenu(Some(SubmenuKind::Galleries), cx);
    });
}

#[test]
#[ignore]
fn overview_pull() {
    held("overview-pull", (1100., 512.), overview_view, |_, _, _| ());
    draw(
        "focused-overview-pull",
        &SIZES[1..2],
        None,
        overview_view,
        |_, window, cx| {
            window.defer(cx, |window, cx| {
                let key = |key| gpui::Keystroke::parse(key).unwrap();
                window.dispatch_keystroke(key("f6"), cx);
                for _ in 0..24 {
                    window.dispatch_keystroke(key("tab"), cx);
                }
            })
        },
    );
}

#[test]
#[ignore]
fn open_ended() {
    window(
        "open-ended",
        || {
            let mut view = overview_view();
            view.chrome.mode = "assistant".into();
            view.chrome.stages = None;
            view
        },
        |_, _, _| (),
    );
}

#[test]
#[ignore]
fn switcher() {
    window("switcher", overview_view, |this, window, cx| {
        this.run(Intent::Switch, window, cx)
    });
}

#[test]
#[ignore]
fn switch_failed() {
    window("switch-failed", overview_view, |this, window, cx| {
        this.run(Intent::Switch, window, cx);
        this.run(Intent::Choose("invoice-pdf-layout".into()), window, cx);
        let mut next = this.view.clone();
        next.choice = Some(ChoiceResult::Rejected(
            "Its folder is missing. Restore it, then try again.".into(),
        ));
        this.receive(Arc::new(next), cx);
    });
}

#[test]
#[ignore]
fn clean_up() {
    let view = || {
        let mut view = overview_view();
        view.chrome.sessions[3].name = "Settle ledger rounding".into();
        view
    };
    let ask = |stage: fn(&mut Request), check: Check| {
        move |this: &mut Workbench, _: &mut Window, cx: &mut Context<Workbench>| {
            let mut request = Request::new("webhook-retries".into(), Operation::Clean);
            request.check = Some(check.clone());
            stage(&mut request);
            this.confirm_action(Decision::Session(request), cx);
        }
    };
    let repo = |name: &str, total, files: &[(&str, &str)]| v1::UncommittedRepository {
        name: name.into(),
        total,
        files: files
            .iter()
            .map(|(state, path)| v1::UncommittedFile {
                path: (*path).into(),
                state: (*state).into(),
            })
            .collect(),
    };
    let found = |changes: Vec<v1::UncommittedRepository>, unchecked: &[&str]| {
        Ok(Found {
            repositories: changes.iter().map(|repo| repo.name.clone()).collect(),
            changes,
            unchecked: unchecked.iter().map(|name| (*name).into()).collect(),
            state: "sample".into(),
        })
    };
    let few = || {
        vec![
            repo(
                "harbour/ledger",
                2,
                &[
                    ("changed", "settle/round.go"),
                    ("new", "settle/round_test.go"),
                ],
            ),
            repo(
                "harbour/payments-api",
                1,
                &[("changed", "refunds/amount.go")],
            ),
        ]
    };
    let many = || {
        let files = [
            ("changed", "settle/round.go"),
            ("deleted", "settle/legacy/half_even.go"),
            (
                "new",
                "settle/testdata/exports/2026/quarter-four/rounding-differences-by-currency.csv",
            ),
        ];
        vec![
            repo("harbour/ledger", 212, &files),
            repo("harbour/payments-api", 61, &files),
            repo("harbour/merchant-web", 24, &files),
            repo("harbour/infra", 3, &files),
        ]
    };
    let asks: fn(&mut Request) = |_| ();
    window("clean-up-files", view, ask(asks, found(few(), &[])));
    window("clean-up-folded", view, ask(asks, found(many(), &[])));
    window(
        "clean-up-open",
        view,
        ask(
            |request| request.clean.unfold("harbour/ledger"),
            found(many(), &[]),
        ),
    );
    window(
        "clean-up-unchecked",
        view,
        ask(asks, found(few(), &["harbour/webhooks"])),
    );
    window(
        "clean-up-failed",
        view,
        ask(
            |request| {
                request.clean.turn(Stage::Failed {
                    reason:
                        "remove harbour/ledger worktree after git cleanup failed: permission denied"
                            .into(),
                    unheard: false,
                })
            },
            found(few(), &[]),
        ),
    );
}

#[test]
#[ignore]
fn stop() {
    window("stop", overview_view, |this, _, cx| {
        this.confirm_action(
            Decision::Stop {
                id: "shell".into(),
                lifetime: None,
            },
            cx,
        )
    });
}

fn repositories() -> Vec<v1::Repository> {
    [
        "payments-api",
        "merchant-web",
        "webhooks",
        "ledger",
        "infra",
        "design-tokens",
        "checkout",
    ]
    .map(|name| v1::Repository {
        name: name.into(),
        org: "harbour".into(),
        default_branch: "main".into(),
        ..Default::default()
    })
    .to_vec()
}

fn draft(this: &mut Workbench, agent: bool, cx: &mut Context<Workbench>) {
    this.sample_draft(
        "Prevent duplicate refunds",
        "feat/prevent-duplicate-refunds",
        repositories(),
        &["harbour/payments-api", "harbour/webhooks"],
        agent,
        cx,
    );
}

#[test]
#[ignore]
fn forms() {
    let (_runtime, rpc) = offline();
    let view = || View {
        rpc: Some(rpc.clone()),
        ..overview_view()
    };
    window("new-session", view, |this, _, cx| draft(this, false, cx));
    window("new-session-agent", view, |this, _, cx| {
        draft(this, true, cx)
    });
    window("new-session-account-deleted", view, |this, _, cx| {
        draft(this, true, cx);
        this.sample_deleted_account(cx);
    });
    let held = |name: &str, role: &str| v1::HeldRepo {
        id: format!("harbour/{name}"),
        role: role.into(),
        ..Default::default()
    };
    let session = || vec![held("webhooks", "editing"), held("infra", "reference")];
    window("add-repositories", view, |this, _, cx| {
        this.add_repos(cx);
        this.sample_picker(repositories(), session(), cx);
    });
    let two = [SIZES[1], SIZES[4]];
    for (name, github, menu) in [
        ("new-session-linear", false, false),
        ("new-session-github", true, false),
        ("new-session-github-menu", true, true),
    ] {
        draw(name, &two, None, view, |this, _, cx| {
            draft(this, false, cx);
            this.sample_ticket(github, menu, cx);
        });
    }
    draw("new-session-search", &two, None, view, |this, _, cx| {
        draft(this, false, cx);
        this.sample_query("e", cx);
    });
    let news = |name: &str, step: &str, status: &str, percent| v1::AssemblyProgress {
        repo: format!("harbour/{name}"),
        step: step.into(),
        status: status.into(),
        phase: "Receiving objects".into(),
        percent,
        ..Default::default()
    };
    draw("new-session-creating", &two, None, view, |this, _, cx| {
        draft(this, true, cx);
        let ready = news("payments-api", "worktree", "completed", 0);
        let cloning = news("webhooks", "mirror", "advanced", 74);
        this.sample_progress(&[ready, cloning], false, cx);
    });
    draw("new-session-failed", &two, None, view, |this, _, cx| {
        draft(this, true, cx);
        let mut failed = news("webhooks", "mirror", "failed", 0);
        failed.error = "Couldn’t clone: Permission denied (publickey)".into();
        this.sample_progress(&[failed], true, cx);
    });
    draw(
        "add-repositories-picked",
        &two,
        None,
        view,
        |this, _, cx| {
            this.add_repos(cx);
            this.sample_picker(repositories(), session(), cx);
            this.sample_pick("harbour/ledger", cx);
        },
    );
    window("move-documents", view, |this, _, cx| {
        this.setup = Some(cx.new(|cx| Setup::sample_move(rpc.clone(), false, cx)));
    });
    window("move-documents-left", view, |this, _, cx| {
        this.setup = Some(cx.new(|cx| Setup::sample_move(rpc.clone(), true, cx)));
    });
}

#[test]
#[ignore]
fn failed_refresh() {
    let (_runtime, rpc) = offline();
    let view = || View {
        rpc: Some(rpc.clone()),
        ..overview_view()
    };
    let sizes = [SIZES[1], SIZES[4]];
    draw("failed-refresh", &sizes, None, view, |this, _, cx| {
        draft(this, false, cx);
        this.sample_failed_refresh("Get \"https://api.github.com\": no such host", cx);
    });
}

#[test]
#[ignore]
fn switch_to_guided() {
    let (_runtime, rpc) = offline();
    let sizes = [(760., 874., 100), (1440., 874., 100)];
    let phase = |phase: &'static str, error: &'static str| {
        let rpc = rpc.clone();
        move || {
            let mut view = View {
                rpc: Some(rpc.clone()),
                ..overview_view()
            };
            view.chrome.mode = "ASSISTANT".into();
            view.chrome.guided = (!phase.is_empty()).then(|| v1::GuidedSwitch {
                phase: phase.into(),
                error: error.into(),
            });
            view
        }
    };
    let held = |id: &str, role: &str| v1::HeldRepo {
        id: id.into(),
        role: role.into(),
        ..Default::default()
    };
    let refusal = "The agent is still working. Wait for it to finish, then try again.";
    for (name, error) in [("dialog", ""), ("refused", refusal)] {
        let name = format!("guided-{name}");
        draw(&name, &sizes, None, phase("", ""), |this, _, cx| {
            this.switch_guided(cx);
            let held = vec![
                held("harbour/payments-api", "editing"),
                held("harbour/webhooks", "reference"),
            ];
            this.sample_picker(repositories(), held, cx);
            this.sample_refusal(error, cx);
        });
    }
    for (name, view) in [
        ("writing", phase("writing", "")),
        ("switching", phase("switching", "")),
        (
            "failed",
            phase(
                "failed",
                "git clone: Permission denied (publickey). Could not read from the remote repository.",
            ),
        ),
    ] {
        draw(&format!("guided-{name}"), &sizes, None, view, |_, _, _| ());
    }
}

#[test]
#[ignore]
fn pointer() {
    let nothing = |_: &mut Workbench, _: &mut Window, _: &mut Context<Workbench>| ();
    held("session", (130., 283.), overview_view, nothing);
    held("tab", (1130., 27.), overview_view, nothing);
    held("dashboard-heading", (560., 187.), dashboard_view, nothing);
    held("pull-request", (560., 232.), dashboard_view, nothing);
    held("waiting", (1250., 200.), dashboard_view, nothing);
    held(
        "answer",
        (1000., 316.),
        || reading("SPEC", "S4", SPEC_PATH, SPEC),
        |this, window, cx| review(this, Op::At(1), window, cx),
    );
    let (_runtime, rpc) = offline();
    let view = || View {
        rpc: Some(rpc.clone()),
        ..base()
    };
    held("repository", (980., 372.), view, |this, _, cx| {
        draft(this, false, cx)
    });
    held("choice", (500., 460.), view, |this, _, cx| {
        draft(this, true, cx)
    });
}

#[test]
#[ignore]
fn dragged_session() {
    // Up to the first row, down to the last, and down to the one on screen.
    for (name, size, x, from, to) in [
        ("up", SIZES[1], 130., 230., 120.),
        ("down", SIZES[1], 130., 135., 410.),
        ("onto-selected", SIZES[1], 130., 135., 340.),
        ("up", SIZES[4], 36., 230., 120.),
        ("down", SIZES[4], 36., 135., 380.),
    ] {
        let pointer = Pointer {
            x,
            y: from,
            pressed: true,
            carried: Some((x, to)),
            wheel: 0.,
            rest: Duration::ZERO,
        };
        let name = format!("drag-session-{name}");
        draw(&name, &[size], Some(pointer), overview_view, |_, _, _| ());
    }
}

/// The right-click menu, on a session in the middle of the list.
#[test]
#[ignore]
fn session_actions() {
    window("session-menu", overview_view, |this, window, cx| {
        this.run(
            Intent::SessionMenu("rotate-staging-keys".into()),
            window,
            cx,
        )
    });
}

#[test]
#[ignore]
fn settings() {
    let (_runtime, rpc) = offline();
    for (page, name) in [
        "general",
        "agents",
        "connections",
        "folders",
        "machines",
        "stickers",
    ]
    .into_iter()
    .enumerate()
    {
        for (width, scale) in [(920., 100), (640., 100), (920., 150)] {
            let view = v1::SettingsView {
                orgs: vec!["harbour".into()],
                root: "~/qrouton".into(),
                editor: "code --wait {path}".into(),
                chime: true,
                ui_scale: scale,
                ui_scale_steps: vec![100, 125, 150],
                stickers: base().chrome.stickers,
                thoughts: Some(v1::ThoughtsView {
                    derived: "~/qrouton/thoughts".into(),
                    ..Default::default()
                }),
                runners: vec![v1::RunnerLegend {
                    id: "claude".into(),
                    label: "Claude Code".into(),
                    default_command: "claude --dangerously-skip-permissions".into(),
                }],
                ..Default::default()
            };
            capture(
                &format!("settings-{name}"),
                (width, 690., scale),
                |window, cx| {
                    Settings::sample(
                        gpui::WeakEntity::new_invalid(),
                        rpc.clone(),
                        page,
                        scale as f32 / 100.,
                        view,
                        window,
                        cx,
                    )
                },
                |_, _, _| (),
                None,
            );
        }
    }
}

/// What a change leaves behind: saved, refused, waiting for a restart, or undone.
#[test]
#[ignore]
fn settings_changes() {
    let (_runtime, rpc) = offline();
    for (page, name) in [
        (0, "saved"),
        (0, "refused"),
        (3, "blocked"),
        (3, "ready"),
        (5, "undo"),
        (5, "new"),
    ] {
        for (width, scale) in [(920., 100), (640., 100), (920., 150)] {
            let view = v1::SettingsView {
                root: "~/work".into(),
                editor: "code --wait {path}".into(),
                chime: true,
                stickers: base().chrome.stickers,
                ..Default::default()
            };
            capture(
                &format!("settings-change-{name}"),
                (width, 690., scale),
                |window, cx| {
                    let scale = scale as f32 / 100.;
                    let owner = gpui::WeakEntity::new_invalid();
                    Settings::sample(owner, rpc.clone(), page, scale, view, window, cx)
                },
                |settings, _, cx| settings.sample_change(name, cx),
                None,
            );
        }
    }
}

/// An agent's start command, and Linear before and after it is installed.
#[test]
#[ignore]
fn settings_details() {
    let (_runtime, rpc) = offline();
    for (page, name, open) in [
        (1, "agents-open", true),
        (2, "linear", false),
        (2, "linear-installed", true),
    ] {
        for (width, scale) in [(920., 100), (640., 100), (920., 150)] {
            let view = v1::SettingsView {
                orgs: vec!["harbour".into()],
                linear: Some(v1::LinearView {
                    path: "~/.linear/coding-tools.json".into(),
                    snippet: "{\n  \"openIssue\": {\n    \"path\": \"/usr/bin/qrouton\"\n  }\n}"
                        .into(),
                    ..Default::default()
                }),
                runners: vec![v1::RunnerLegend {
                    id: "claude".into(),
                    label: "Claude Code".into(),
                    default_command: "claude --dangerously-skip-permissions".into(),
                }],
                ..Default::default()
            };
            capture(
                &format!("settings-{name}"),
                (width, 690., scale),
                |window, cx| {
                    Settings::sample(
                        gpui::WeakEntity::new_invalid(),
                        rpc.clone(),
                        page,
                        scale as f32 / 100.,
                        view,
                        window,
                        cx,
                    )
                },
                |settings, _, _| {
                    if open {
                        settings.sample_open()
                    }
                },
                None,
            );
        }
    }
}

/// Folders with Ollama missing and documents to move, and a search that finds none of them.
#[test]
#[ignore]
fn settings_folders_to_fix() {
    let (_runtime, rpc) = offline();
    for (name, search) in [("folders-fix", ""), ("folders-none", "zebra")] {
        for (width, scale) in [(920., 100), (640., 100), (920., 150)] {
            let root = "~/work/a/rather/long/path/to/every/session/that/qrouton/makes";
            let view = v1::SettingsView {
                root: if search.is_empty() { "~/qrouton" } else { root }.into(),
                ..Default::default()
            };
            capture(
                &format!("settings-{name}"),
                (width, 1100., scale),
                |window, cx| {
                    let scale = scale as f32 / 100.;
                    let owner = gpui::WeakEntity::new_invalid();
                    Settings::sample(owner, rpc.clone(), 3, scale, view, window, cx)
                },
                |settings, _, cx| settings.sample_folders(search, cx),
                None,
            );
        }
    }
}

#[test]
#[ignore]
fn settings_accounts() {
    let (_runtime, rpc) = offline();
    for state in ["draft", "session", "dashboard"] {
        for (width, scale) in [(920., 100), (640., 100), (920., 150)] {
            capture(
                &format!("settings-agents-{state}"),
                (width, 690., scale),
                |window, cx| {
                    let view = v1::SettingsView {
                        runners: vec![v1::RunnerLegend {
                            id: "claude".into(),
                            label: "Claude Code".into(),
                            default_command: "claude --dangerously-skip-permissions".into(),
                        }],
                        ..Default::default()
                    };
                    Settings::sample(
                        gpui::WeakEntity::new_invalid(),
                        rpc.clone(),
                        1,
                        scale as f32 / 100.,
                        view,
                        window,
                        cx,
                    )
                },
                |settings, _, _| match state {
                    "draft" => settings.sample_draft(),
                    "session" => settings.sample_accounts("harbour"),
                    _ => settings.sample_accounts(""),
                },
                None,
            );
        }
    }
}

#[test]
#[ignore]
fn first_run() {
    let (_runtime, rpc) = offline();
    for page in 0..6 {
        window(
            &format!("first-run-{}", page + 1),
            || View {
                rpc: Some(rpc.clone()),
                ..base()
            },
            |this, _, cx| {
                this.setup = Some(cx.new(|cx| Setup::sample(rpc.clone(), page, cx)));
            },
        );
    }
    window(
        "first-run-no-agent",
        || View {
            rpc: Some(rpc.clone()),
            ..base()
        },
        |this, _, cx| {
            this.setup = Some(cx.new(|cx| Setup::sample_without_agents(rpc.clone(), cx)));
        },
    );
    for (name, state, check) in [
        ("signed-out", "signed-out", ""),
        ("no-cli", "missing", ""),
        ("typed", "cli", "valid"),
    ] {
        window(
            &format!("first-run-{name}"),
            || View {
                rpc: Some(rpc.clone()),
                ..base()
            },
            |this, _, cx| {
                this.setup = Some(cx.new(|cx| Setup::sample_github(rpc.clone(), state, check, cx)));
            },
        );
    }
}

/// The tour's pictures at the sizes that matter, at rest and part of the way through.
#[test]
#[ignore]
fn first_run_pictures() {
    let (_runtime, rpc) = offline();
    let small = [(800., 490., 100)];
    let normal = [(920., 600., 100)];
    let view = || View {
        rpc: Some(rpc.clone()),
        ..base()
    };
    for page in 0..6 {
        for sizes in [small, normal] {
            let name = format!("first-run-{}", page + 1);
            draw(&name, &sizes, None, view, |this, _, cx| {
                this.setup = Some(cx.new(|cx| Setup::sample(rpc.clone(), page, cx)));
            });
        }
    }
    for (page, times) in [
        (1, &[800, 1500][..]),
        (2, &[570]),
        (3, &[700, 1200, 1700]),
        (4, &[1700, 2250, 4150]),
        (5, &[700, 3200, 3600]),
    ] {
        for &ms in times {
            let name = format!("first-run-{}-at-{ms}", page + 1);
            draw(&name, &normal, None, view, |this, _, cx| {
                this.setup = Some(cx.new(|cx| Setup::sample_landing(rpc.clone(), page, ms, cx)));
            });
        }
    }
}

fn away(machine: &Machine, view: View) -> View {
    View {
        machine: machine.clone(),
        ..view
    }
}

fn asking(text: &str) -> link::News {
    link::News {
        status: link::Status::Connecting,
        question: Some(link::Question {
            id: 1,
            text: text.into(),
        }),
    }
}

const TRUST: &str = "The authenticity of host 'forge (192.0.2.7)' can't be established.\n\
ED25519 key fingerprint is SHA256:0123456789abcdefghijklmnopqrstuvwxyzABCDEFG.\n\
Are you sure you want to continue connecting (yes/no/[fingerprint])? ";

#[test]
#[ignore]
fn remote() {
    use link::{Down, News, Reason, Status};
    let forge = Machine::away("forge");
    let nothing = |_: &mut Workbench, _: &mut Window, _: &mut Context<Workbench>| ();
    window(
        "remote-dashboard",
        || away(&forge, dashboard_view()),
        nothing,
    );
    window("remote-session", || away(&forge, overview_view()), nothing);
    window(
        "remote-menu",
        || away(&forge, overview_view()),
        |this, window, cx| this.run(Intent::HostMenu, window, cx),
    );
    window(
        "remote-link",
        || away(&forge, overview_view()),
        |this, _, cx| this.copy_forward(5173, cx),
    );
    let down = |again, reason, text: &str| News {
        status: Status::Down(Down {
            again,
            ..Down::said(reason, text.into())
        }),
        question: None,
    };
    let version = Status::Down(Down {
        build: "0.20.1".into(),
        ..Down::said(Reason::Version, String::new())
    });
    for (name, news) in [
        ("retrying", down(true, Reason::Lost, "")),
        (
            "refused",
            down(false, Reason::Refused, "me@forge: Permission denied."),
        ),
        ("no-daemon", down(false, Reason::NoDaemon, "")),
        (
            "version",
            News {
                status: version,
                question: None,
            },
        ),
        (
            "connecting",
            News {
                status: Status::Connecting,
                question: None,
            },
        ),
        ("password", asking("me@forge's password: ")),
        ("trust", asking(TRUST)),
    ] {
        window(
            &format!("lost-{name}"),
            || away(&forge, overview_view()),
            |this, _, _| this.sample_lost(news.clone()),
        );
    }
}

#[test]
#[ignore]
fn daemon_gone() {
    let reason = "qrouton: the workbench process exited before it was ready — see /tmp/qrouton-sock/1000/workbench-1.log";
    for (name, status) in [
        ("restarting", State::Restarting),
        ("stopped", State::Error(strings::DAEMON_STOPPED.into())),
        (
            "keeps-stopping",
            State::Error(strings::keeps_stopping(reason)),
        ),
    ] {
        let view = || View {
            status: status.clone(),
            panes: Vec::new(),
            ..overview_view()
        };
        draw(
            &format!("daemon-{name}"),
            &[SIZES[1], SIZES[4]],
            None,
            view,
            |_, _, _| (),
        );
    }
}

#[test]
#[ignore]
fn updates() {
    for (name, command) in [("page", ""), ("command", "brew upgrade --cask qrouton")] {
        window(
            &format!("update-{name}"),
            || {
                let mut view = overview_view();
                view.update = v1::UpdateState {
                    running: "0.21.0".into(),
                    release: Some(v1::Release {
                        version: "0.22.0".into(),
                        url: "https://example.com/v0.22.0".into(),
                        command: command.into(),
                    }),
                    ..Default::default()
                };
                view
            },
            |this, window, cx| {
                if !command.is_empty() {
                    this.run(Intent::Update, window, cx);
                }
            },
        );
    }
}

/// The key that finishes an update, its panel in each state, and the card that follows.
#[test]
#[ignore]
fn restarts() {
    let view = |problem: &'static str| {
        move || {
            let mut view = overview_view();
            view.update = v1::UpdateState {
                running: "1.7.0".into(),
                installed: "1.8.0".into(),
                problem: problem.into(),
                ..Default::default()
            };
            let names = [
                "Currency rounding audit",
                "Upgrade Postgres",
                "Rotate staging keys",
            ];
            for name in names {
                let row = session(name, &["ledger"], "", ("idle", 0), 60, (0, 0));
                view.chrome.sessions.push(row);
            }
            view
        }
    };
    let held = |index: usize, agents, working, state: &str, shells, commands: &[&str]| {
        v1::RunningSession {
            slug: view("")().chrome.sessions[index].slug.clone(),
            agents,
            working,
            state: state.into(),
            shells,
            commands: commands.iter().map(|&name| name.into()).collect(),
        }
    };
    let last = view("")().chrome.sessions.len();
    let several = vec![
        held(0, 2, 2, "waiting_agents", 1, &["go test"]),
        held(1, 1, 1, "working", 0, &[]),
        held(2, 1, 1, "working", 0, &[]),
        held(3, 1, 0, "needs_you", 0, &["npm run dev"]),
        held(4, 1, 0, "needs_you", 0, &[]),
    ];
    let mut many = several.clone();
    many.extend([
        held(last - 3, 1, 0, "your_turn", 0, &[]),
        held(last - 1, 1, 0, "idle", 0, &[]),
        held(last - 2, 0, 0, "", 1, &[]),
    ]);
    let sizes = [SIZES[1], SIZES[3], SIZES[4], SIZES[5]];
    draw("restart-key", &sizes, None, view(""), |_, _, _| ());
    for (name, running) in [
        ("several", several.clone()),
        ("many", many),
        ("waiting", vec![held(3, 1, 0, "needs_you", 0, &[])]),
        ("shell", vec![held(last - 2, 0, 0, "", 1, &[])]),
        ("nothing", Vec::new()),
    ] {
        let name = format!("restart-panel-{name}");
        draw(&name, &sizes, None, view(""), |w, window, cx| {
            w.run(Intent::Restart, window, cx);
            w.found_running(w.offer.round, Some(running.clone()));
        });
    }
    let reason = "qrouton 1.8.0: exec format error";
    draw(
        "restart-unfit",
        &sizes,
        None,
        view(reason),
        |w, window, cx| w.run(Intent::Restart, window, cx),
    );
    let refused = "systemd runs this daemon, which cannot restart with work running yet; finish the work, then run qrouton possess";
    for (name, halt) in [
        ("refused", Halt::Refused(refused.into())),
        (
            "unknown",
            Halt::Unknown("workbench unreachable: EOF".into()),
        ),
    ] {
        let name = format!("restart-{name}");
        draw(&name, &sizes, None, view(""), |w, window, cx| {
            w.found_running(w.offer.round, Some(Vec::new()));
            w.halted(0, halt.clone(), window, cx)
        });
    }
    draw("restart-card", &sizes, None, view(""), |w, window, cx| {
        w.restart(window, cx)
    });
}

#[test]
#[ignore]
fn machines() {
    use crate::machines::{Attempt, Step, Swap};
    let (runtime, rpc) = offline();
    let far = Rpc::away(&runtime, Machine::away("studio"));
    let failed = link::Down::said(
        link::Reason::Refused,
        "me@forge: Permission denied (publickey).".into(),
    );
    for (name, rpc, step) in [
        ("connecting", &rpc, Step::Connecting),
        (
            "password",
            &rpc,
            Step::Asked(asking("me@forge's password: ").question.unwrap()),
        ),
        ("trust", &rpc, Step::Asked(asking(TRUST).question.unwrap())),
        ("failed", &rpc, Step::Failed(failed)),
        ("away", &far, Step::Opened),
    ] {
        for (width, scale) in [(920., 100), (640., 100), (920., 150)] {
            capture(
                &format!("settings-machines-{name}"),
                (width, 690., scale),
                |window, cx| {
                    let mut settings = Settings::sample(
                        gpui::WeakEntity::new_invalid(),
                        rpc.clone(),
                        4,
                        scale as f32 / 100.,
                        Default::default(),
                        window,
                        cx,
                    );
                    let swap = Swap {
                        id: 1,
                        machine: Machine::away("forge"),
                        picked: true,
                        restart: None,
                    };
                    let step = step.clone();
                    settings.sample_machines(&["forge", "studio"], Some(Attempt { swap, step }));
                    settings
                },
                |_, _, _| (),
                None,
            );
        }
    }
}

const SCREENS: &str = "# Screens against their boards\n\n## Dashboard\n\n\
### F1 — Refund count is one line too low\n\nExpected: the count beside the heading\nActual: the count under it\nImpact: low\n\nTriage: accept\n\n\
### F2 — Waiting block leaves out the question\n\nExpected: the question the agent asked\nActual: only “Needs you”\nImpact: high\n\nTriage:\n\n\
## Menus\n\n### F3 — Copy path has no icon\n\nImpact: medium\n\nTriage:\n\n\
### F3 — Quit sits above Settings\n\nExpected: Quit last\nImpact: high\n\nTriage: reject\n";

#[test]
#[ignore]
fn audit_by_section() {
    let view = || {
        let mut view = reading("AUDIT", "A1", AUDIT_PATH, SCREENS);
        let page = Arc::make_mut(view.documents.get_mut("page").unwrap());
        page.tells = vec!["Dashboard".into(), "Menus".into()];
        page.fields = vec!["Expected".into(), "Actual".into()];
        page.by_section = true;
        page.problems =
            vec!["F3 is used by two findings, so give one of them a new number.".into()];
        view
    };
    window("audit-sections", view, |_, _, _| ());
    window("audit-sections-finding", view, |this, window, cx| {
        review(this, Op::At(1), window, cx)
    });
}

/// An agent's bug report, from its key to its outcome.
#[test]
#[ignore]
fn bug_reports() {
    use crate::bug_report::tests::{BODY, preview, queue};
    let (_runtime, rpc) = offline();
    let view = |status: &'static str| {
        let rpc = rpc.clone();
        move || {
            let mut view = overview_view();
            view.rpc = Some(rpc.clone());
            queue(&mut view.chrome, status);
            view
        }
    };
    let sizes = [SIZES[1], SIZES[4]];
    draw(
        "bug-report-key",
        &sizes,
        None,
        view("pending"),
        |_, _, _| (),
    );
    let steps = "Reload the session, then look at the tabs.\n".repeat(40);
    let long = format!("{BODY}\n{steps}");
    let failed = "GitHub sign-in is missing. Run gh auth login, then try again.";
    for (name, status, message, body, creating) in [
        ("pending", "pending", "", BODY, false),
        ("long", "pending", "", &long, false),
        ("creating", "pending", "", BODY, true),
        (
            "created",
            "created",
            "Created GitHub issue #12.",
            BODY,
            false,
        ),
        ("failed", "failed", failed, BODY, false),
    ] {
        let name = format!("bug-report-{name}");
        draw(&name, &sizes, None, view(status), |w, _, cx| {
            w.sample_report(preview(status, message, body), creating, cx)
        });
    }
}

const REFUNDS: &str = "# Prevent duplicate refunds\n\n\
A second tap, or a retry after a timeout, must never pay a customer twice.\n\n\
## Phase 1 — Give each refund one key\n### Verify\n- [x] A refund keeps its key after a restart\n- [x] Two refunds never share a key\n\
## Phase 2 — Send the same key on every retry\n\n\
The app makes the key when the customer taps **Refund**. The service passes it to the provider, which drops a repeat.\n\n\
```go\nreq.IdempotencyKey = refund.Key\n```\n\n\
### Verify\n- [x] A retry after a timeout sends the first key\n- [x] The provider’s sandbox pays out once\n\
- [ ] The button stays disabled until the service replies\n- [ ] The refund tests pass in both repos\n\
## Phase 3 — Show what happened\n### Verify\n- [ ] The customer sees one refund\n- [ ] Support can see each attempt\n";

const REFUNDS_AGENT: &str = "\x1b[90m>\x1b[0m \x1b[1mRun the refund test. Show me what happens when the first\r\n  request succeeds but the response times out.\x1b[0m\r\n\r\n\
\x1b[32m●\x1b[0m \x1b[1mRan\x1b[0m go test ./refunds -run Timeout\r\n\
\x1b[90m  └\x1b[0m \x1b[31mFAIL\x1b[0m TestTimeout: paid 2 times, want 1\r\n\r\n\
\x1b[34m●\x1b[0m The first request pays the customer. The app never hears\r\n  back, so it tries again with a new key and the provider\r\n  pays a second time.\r\n\r\n\
\x20 The provider’s SDK drops a repeat with the same key, so\r\n  both attempts need to send the one the app made.\r\n\r\n\
\x1b[90m>\x1b[0m \x1b[1mGo ahead with phase 2.\x1b[0m\r\n\r\n\
\x1b[32m●\x1b[0m \x1b[1mEdited\x1b[0m payments-service/refunds/retry.go\r\n\
\x1b[90m    41\x1b[0m \x1b[31m- req.IdempotencyKey = NewKey()\x1b[0m\r\n\
\x1b[90m    41\x1b[0m \x1b[32m+ req.IdempotencyKey = refund.Key\x1b[0m\r\n\r\n\
\x1b[32m●\x1b[0m \x1b[1mEdited\x1b[0m storefront-app/src/refund.ts\r\n\
\x1b[90m    18\x1b[0m \x1b[32m+ const key = refund.key ?? newKey();\x1b[0m\r\n\
\x1b[90m    19\x1b[0m \x1b[32m+ await send(refund, { key });\x1b[0m\r\n\r\n\
\x1b[32m●\x1b[0m \x1b[1mRan\x1b[0m go test ./refunds\r\n\
\x1b[90m  └\x1b[0m \x1b[32mok\x1b[0m   payments-service/refunds   0.84s\r\n\r\n\
\x1b[34m●\x1b[0m The service now pays once. I’ve ticked the first two\r\n  checks in the plan. Next is the button in the app.\r\n\r\n\
\x1b[33m✱\x1b[0m \x1b[33mDisabling the button while a refund is sent…\x1b[0m\r\n\r\n\
\x1b[90m─────────────────────────────────────────────────────────────\x1b[0m\r\n\
> ";

/// The picture in the repository’s README. Copy `readme-1440@2x.png` to `docs/images/workbench.png`.
#[test]
#[ignore]
fn readme() {
    let path = "thoughts/shared/plans/P1-2026-12-19-prevent-duplicate-refunds.md";
    let view = || {
        let mut view = reading("PLAN", "P1", path, REFUNDS);
        let size = Size { cols: 61, rows: 42 };
        let mut provider = Terminal::new("provider".into(), "one".into(), size);
        provider.output(&v1::TerminalOutput {
            terminal_id: "provider".into(),
            lifetime: "one".into(),
            replay: true,
            data: REFUNDS_AGENT.into(),
            ..Default::default()
        });
        provider.pane.target.generation = 1;
        view.panes = vec![provider.pane];
        let title = "Prevent duplicate refunds";
        view.surfaces.tabs[1].label = title.into();
        let chrome = &mut view.chrome;
        chrome.slug = "prevent-duplicate-refunds".into();
        chrome.identity = title.into();
        chrome.branch = "fix/prevent-duplicate-refunds".into();
        chrome.stages.as_mut().unwrap().implement = true;
        chrome.documents[0].title = title.into();
        chrome.documents.push(v1::SessionDocument {
            name: "R1".into(),
            path: "thoughts/shared/research/R1-2026-12-18-refund-timeouts.md".into(),
            kind: "research".into(),
            id: "R1".into(),
            at: ago(50),
            title: "Refund timeouts".into(),
        });
        let refunds = ["payments-service", "storefront-app", "provider-sdk"];
        let app = ["storefront-app"];
        let service = ["payments-service"];
        chrome.sessions = vec![
            session(title, &refunds, "star", ("working", 1), 20, (2, 0)),
            session(
                "Invoice PDF layout",
                &app,
                "ask",
                ("needs_you", 1),
                45,
                (2, 0),
            ),
            session(
                "Webhook retries",
                &service,
                "star",
                ("working", 3),
                60,
                (3, 2),
            ),
            session("Faster search", &app, "", ("your_turn", 1), 90, (1, 0)),
            session(
                "Rotate staging keys",
                &service,
                "mark",
                ("", 0),
                180,
                (1, 2),
            ),
            session("Checkout copy", &app, "mark", ("", 0), 20_160, (2, 0)),
        ];
        view
    };
    draw(
        "readme",
        &[(1440., 760., 100)],
        None,
        view,
        |this, window, cx| review(this, Op::At(1), window, cx),
    );
}
