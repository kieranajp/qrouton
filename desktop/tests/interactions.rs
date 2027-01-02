use gpui::{Entity, EntityInputHandler, Keystroke, TestAppContext, VisualTestContext};
use prost::Message;
use qrouton_rpc::v1::{
    AgentNode, ChromeFields, Document, GitHubPullRequest, PullRequestList, RepoStat, SessionRow,
    Tab,
};
use qrouton_window::{
    commands::{Address, Destination, Shortcut, shortcut},
    document::Reader,
    overview::{changes, hierarchy},
    session::{self, ChoiceResult, Mode, State, View},
    terminal::{Size, Terminal},
    window::Workbench,
};
use std::{path::PathBuf, sync::Arc};
use tokio::sync::watch;

struct Views(watch::Sender<Arc<View>>);

impl Views {
    fn send_modify(&self, change: impl FnOnce(&mut View)) {
        self.0.send_modify(|view| change(Arc::make_mut(view)));
    }

    fn repaint(&self) {
        let latest = self.0.borrow().clone();
        self.0.send_replace(latest);
    }
}

fn setup(cx: &mut TestAppContext) -> (Entity<Workbench>, Views, &mut VisualTestContext) {
    let (commands, _, _task) = session::channels(PathBuf::new().into(), Mode::Fixture);
    let mut pane = Terminal::new("provider".into(), "one".into(), Size::default()).pane;
    pane.target.generation = 3;
    let mut view = View {
        active: pane.target.id.clone(),
        panes: vec![pane],
        status: State::Connected,
        ..Default::default()
    };
    view.chrome.slug = "first".into();
    view.chrome.terminal = view.active.clone();
    view.chrome.sessions.push(SessionRow {
        slug: "second".into(),
        ..Default::default()
    });
    view.surfaces.tabs.push(Tab {
        id: "plan".into(),
        kind: "document".into(),
        label: "Plan".into(),
        ..Default::default()
    });
    view.documents.insert(
        "plan".into(),
        Document {
            text: "# Deployment".into(),
            format: "markdown".into(),
            ..Default::default()
        }
        .into(),
    );
    let (sender, updates) = watch::channel(Arc::new(view));
    let (root, cx) = cx.add_window_view(|window, cx| Workbench::new(commands, updates, window, cx));
    (root, Views(sender), cx)
}
const SWITCH: &str = if cfg!(target_os = "macos") {
    "cmd-k"
} else {
    "ctrl-shift-k"
};
const FIND: &str = if cfg!(target_os = "macos") {
    "cmd-f"
} else {
    "ctrl-shift-f"
};

#[gpui::test]
fn coalesced_screen_wakes_repaint_both_panes_without_losing_grants_or_reviving_a_switch(
    cx: &mut TestAppContext,
) {
    use qrouton_rpc::v1::TerminalOutput;
    use std::{cell::Cell, rc::Rc};

    let (root, sender, cx) = setup(cx);
    let mut provider = Terminal::new("provider".into(), "one".into(), Size::default());
    let mut shell = Terminal::new("shell".into(), "two".into(), Size::default());
    let output = |terminal: &mut Terminal, data: &[u8]| {
        terminal.output(&TerminalOutput {
            terminal_id: terminal.pane.target.id.clone(),
            lifetime: terminal.pane.target.lifetime.clone(),
            replay: terminal.next.is_none(),
            offset: terminal.next.unwrap_or_default(),
            data: data.to_vec(),
            ..Default::default()
        });
    };
    output(&mut provider, b"ready");
    output(&mut shell, b"ready");
    provider.pane.target.generation = 4;
    sender.send_modify(|view| {
        view.panes = vec![provider.pane.clone(), shell.pane.clone()];
        view.surfaces.tabs.push(Tab {
            id: "shell".into(),
            kind: "terminal".into(),
            ..Default::default()
        });
        view.surfaces.selected = "shell".into();
    });
    sender.repaint();
    cx.run_until_parked();
    let destination =
        |cx: &mut VisualTestContext| root.read_with(cx, |w, _| w.address().destination);
    assert_eq!(
        destination(cx),
        Destination::Terminal(provider.pane.target.clone())
    );

    let notifications = Rc::new(Cell::new(0));
    let count = notifications.clone();
    let _observe = cx.update(|_, cx| cx.observe(&root, move |_, _| count.set(count.get() + 1)));
    output(&mut provider, b"\x1b[48;2;11;22;33mA");
    sender.repaint();
    output(&mut shell, b"\x1b[48;2;44;55;66mB");
    sender.repaint();
    cx.run_until_parked();
    assert_eq!(notifications.get(), 0);
    cx.update(|window, cx| {
        window.draw(cx).clear(cx);
        for color in [0x0b1621, 0x2c3742] {
            assert!(
                window
                    .painted_quads()
                    .iter()
                    .any(|q| q.background.as_solid() == Some(gpui::rgb(color).into()))
            );
        }
    });
    sender.repaint();
    sender.send_modify(|view| view.panes[0].target.generation = 0);
    cx.run_until_parked();
    assert!(matches!(destination(cx), Destination::Terminal(t) if t.generation == 0));

    cx.simulate_keystrokes(SWITCH);
    cx.simulate_keystrokes("s e c enter");
    let before = notifications.get();
    sender.repaint();
    cx.run_until_parked();
    assert_eq!(notifications.get(), before);
    assert_eq!(destination(cx), Destination::Blocked);
}

// Catches faint text painted at full strength, and a selection or cursor dimmed by it.
// The underline stands in for the glyph, which tests cannot read and which shares its colour.
#[gpui::test]
fn faint_text_is_painted_halfway_to_its_background_except_when_selected_or_under_the_cursor(
    cx: &mut TestAppContext,
) {
    let (_root, sender, cx) = setup(cx);
    let mut provider = Terminal::new("provider".into(), "one".into(), Size::default());
    provider.output(&qrouton_rpc::v1::TerminalOutput {
        terminal_id: "provider".into(),
        lifetime: "one".into(),
        replay: true,
        data: concat!(
            "\x1b[0;4;38;2;200;100;50mA",
            "\x1b[0;4;2mB",
            "\x1b[0;4;2;31mC",
            "\x1b[0;4;2;38;2;200;100;50mD",
            "\x1b[0;4;2;1;38;2;200;100;50mE",
            "\x1b[0;4;2;7;38;2;200;100;50;48;2;0;0;0mF",
            "\x1b[0;4;2;38;2;200;100;50mGH\x1b[D",
        )
        .into(),
        ..Default::default()
    });
    provider.pane.target.generation = 3;
    {
        let mut screen = provider.pane.screen.lock().unwrap();
        screen.select(6, 0, 1);
        screen.drag_to(6, 0);
    }
    sender.send_modify(|view| view.panes[0] = provider.pane);
    cx.run_until_parked();
    let grid = cx.debug_bounds("grid-provider").unwrap();
    let mut underlines = cx.update(|window, cx| {
        window.draw(cx).clear(cx);
        let scale = window.scale_factor();
        window
            .painted_quads()
            .into_iter()
            .filter(|quad| {
                let bounds = quad.bounds.map(|v| gpui::px(v.as_f32() / scale));
                grid.contains(&bounds.origin) && bounds.size.height == gpui::px(1.)
            })
            .map(|quad| (quad.bounds.origin.x, quad.background.as_solid().unwrap()))
            .collect::<Vec<_>>()
    });
    underlines.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    let colours: Vec<_> = underlines.into_iter().map(|(_, colour)| colour).collect();
    let expected = [
        ("plain", 0xc86432),
        ("default", 0x74798e),
        ("palette", 0x83454e),
        ("truecolour", 0x6f3e2b),
        ("bold", 0x6f3e2b),
        ("inverse", 0x643219),
        ("selected", 0xedf0fe),
        ("cursor", 0x1b2238),
    ];
    assert_eq!(colours.len(), expected.len());
    for ((name, colour), painted) in expected.into_iter().zip(colours) {
        assert_eq!(painted, gpui::rgb(colour).into(), "{name}");
    }
}

#[gpui::test]
fn switcher_contains_tab_and_find_and_cancel_restores_the_draft_target(cx: &mut TestAppContext) {
    let (root, _sender, cx) = setup(cx);
    let origin = root.read_with(cx, |w, _| w.address());
    cx.simulate_keystrokes(SWITCH);
    cx.simulate_keystrokes("tab");
    assert!(root.read_with(cx, |w, _| w.selected_session() == Some("")));
    cx.simulate_keystrokes("shift-tab");
    assert!(root.read_with(cx, |w, _| w.selected_session() == Some("second")));
    cx.simulate_keystrokes("s e c");
    cx.simulate_keystrokes(FIND);
    assert_eq!(root.read_with(cx, |w, _| w.query().to_owned()), "sec");
    cx.simulate_keystrokes("escape");
    assert_eq!(root.read_with(cx, |w, _| w.address()), origin);
}

#[gpui::test]
fn composing_search_ignores_escape_until_commit_and_undo_restores_the_preedit_text(
    cx: &mut TestAppContext,
) {
    let (root, _sender, cx) = setup(cx);
    cx.simulate_keystrokes(SWITCH);
    cx.simulate_keystrokes("a");
    cx.update(|window, cx| {
        root.update(cx, |w, cx| {
            w.replace_and_mark_text_in_range(None, "か", None, window, cx);
            w.replace_and_mark_text_in_range(None, "かな", None, window, cx);
        })
    });
    cx.simulate_keystrokes("escape");
    assert_eq!(root.read_with(cx, |w, _| w.query().to_owned()), "aかな");
    cx.update(|window, cx| {
        root.update(cx, |w, cx| {
            w.replace_text_in_range(None, "仮名", window, cx)
        })
    });
    assert_eq!(root.read_with(cx, |w, _| w.query().to_owned()), "a仮名");
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-z"
    } else {
        "ctrl-z"
    });
    assert_eq!(root.read_with(cx, |w, _| w.query().to_owned()), "a");
}

#[gpui::test]
fn a_failed_switch_and_background_failure_leave_the_provider_as_the_typing_target(
    cx: &mut TestAppContext,
) {
    let (root, sender, cx) = setup(cx);
    cx.simulate_keystrokes(SWITCH);
    cx.simulate_keystrokes("s e c enter");
    assert_eq!(
        root.read_with(cx, |w, _| w.address().destination),
        Destination::Blocked
    );
    cx.simulate_accessibility_activation();
    sender.send_modify(|view| {
        view.selection = 1;
        view.notice = Some("Unrelated notification".into());
        view.surfaces.tabs.push(Tab {
            id: "tests".into(),
            kind: "terminal".into(),
            status: "failed".into(),
            ..Default::default()
        });
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("tab escape enter x");
    tree(cx);
    click(cx, "grid-provider");
    assert!(root.read_with(cx, |w, _| w.query() == "sec"
        && w.address().destination == Destination::Blocked));
    sender.send_modify(|view| view.choice = Some(ChoiceResult::Rejected("Unavailable".into())));
    cx.run_until_parked();
    accessible(&tree(cx), "Alert", "Couldn’t open second. Unavailable");
    assert!(root.read_with(cx, |w, _| w.query() == "sec"));
    cx.simulate_keystrokes("escape");
    assert!(
        matches!(root.read_with(cx,|w,_|w.address().destination),Destination::Terminal(t) if t.id=="provider")
    );
}

// Catches the reason for a failed open being lost, or shown after it no longer applies.
#[gpui::test]
fn a_failed_open_keeps_the_switcher_and_can_be_retried(cx: &mut TestAppContext) {
    let (root, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    let asked = |cx: &mut VisualTestContext| {
        root.read_with(cx, |w, _| w.address().destination == Destination::Blocked)
    };
    let reject = |cx: &mut VisualTestContext| {
        assert!(asked(cx));
        sender.send_modify(|view| {
            view.selection += 1;
            view.choice = Some(ChoiceResult::Rejected("Its folder is missing.".into()));
        });
        cx.run_until_parked();
        assert!(!asked(cx));
    };
    let shown = |cx: &mut VisualTestContext| {
        tree(cx)
            .to_string()
            .contains("Couldn’t open second. Its folder is missing.")
    };
    cx.simulate_keystrokes(SWITCH);
    cx.simulate_keystrokes("s e c enter");
    reject(cx);
    assert!(shown(cx));
    assert!(root.read_with(cx, |w, _| w.query() == "sec"));

    // A click tries the session again, and a second refusal is shown again.
    click(cx, "switch-again");
    assert!(!shown(cx));
    reject(cx);
    assert!(shown(cx));

    // Enter does the same.
    cx.simulate_keystrokes("enter");
    assert!(!shown(cx));
    reject(cx);
    assert!(shown(cx));

    cx.simulate_keystrokes("down");
    assert!(!shown(cx));
    cx.simulate_keystrokes("enter");
    reject(cx);
    assert!(shown(cx));
    cx.simulate_keystrokes("backspace");
    assert!(!shown(cx));
    assert!(root.read_with(cx, |w, _| w.query() == "se"));
}

#[gpui::test]
fn removing_the_searched_tab_dismisses_find_and_cannot_retarget_it(cx: &mut TestAppContext) {
    let (root, sender, cx) = setup(cx);
    cx.simulate_keystrokes(FIND);
    assert!(root.read_with(cx, |w, _| w.searching()));
    sender.send_modify(|view| {
        view.documents.clear();
        view.surfaces.tabs.clear();
    });
    cx.run_until_parked();
    assert!(!root.read_with(cx, |w, _| w.searching()));
}

#[gpui::test]
fn closing_the_comparison_dismisses_find_and_rejects_its_delayed_ime_commit(
    cx: &mut TestAppContext,
) {
    let (root, sender, cx) = setup(cx);
    cx.simulate_resize(gpui::size(gpui::px(1440.), gpui::px(900.)));
    cx.run_until_parked();
    root.update(cx, |w, cx| w.compare("plan", cx));
    sender.send_modify(|view| {
        view.surfaces.tabs.push(Tab {
            id: "diff".into(),
            kind: "document".into(),
            ..Default::default()
        });
        view.surfaces.selected = "diff".into();
        view.documents.insert(
            "diff".into(),
            Document {
                format: "diff".into(),
                ..Default::default()
            }
            .into(),
        );
    });
    cx.run_until_parked();
    root.update(cx, |w, cx| w.open_find("plan", cx));
    assert!(root.read_with(cx, |w, _| w.searching()));
    cx.update(|window, cx| {
        root.update(cx, |w, cx| {
            w.replace_and_mark_text_in_range(None, "か", None, window, cx);
            w.compare("plan", cx);
        })
    });
    cx.run_until_parked();
    assert!(!root.read_with(cx, |w, _| w.searching()));
    cx.update(|window, cx| {
        root.update(cx, |w, cx| {
            w.open_find("diff", cx);
            w.replace_text_in_range(None, "仮名", window, cx);
        })
    });
    assert!(root.read_with(cx, |w, _| w.searching() && w.query().is_empty()));
    cx.update(|window, cx| {
        root.update(cx, |w, cx| {
            w.replace_and_mark_text_in_range(None, "x", None, window, cx);
            w.compare("diff", cx);
        })
    });
    sender.send_modify(|view| {
        view.documents.remove("diff");
        view.surfaces.tabs.pop();
        view.surfaces.selected = "plan".into();
    });
    cx.run_until_parked();
    root.update(cx, |w, cx| w.open_find("plan", cx));
    cx.simulate_keystrokes("x s");
    assert_eq!(root.read_with(cx, |w, _| w.query().to_owned()), "s");
}

#[gpui::test]
fn a_deck_has_no_invisible_find_to_intercept_provider_input(cx: &mut TestAppContext) {
    let (root, sender, cx) = setup(cx);
    sender.send_modify(|view| {
        view.documents.insert(
            "plan".into(),
            Document {
                deck: true,
                ..Default::default()
            }
            .into(),
        );
    });
    cx.run_until_parked();
    cx.simulate_keystrokes(FIND);
    assert!(!root.read_with(cx, |w, _| w.searching()));
}

#[gpui::test]
fn delayed_paste_cannot_move_from_find_to_the_switcher(cx: &mut TestAppContext) {
    let (root, _sender, cx) = setup(cx);
    cx.simulate_keystrokes(FIND);
    let find = root.read_with(cx, |w, _| w.address());
    cx.simulate_keystrokes(SWITCH);
    root.update(cx, |w, cx| {
        w.paste_text(&find, "stale", cx);
        w.paste_text(&w.address(), "second", cx);
    });
    assert_eq!(root.read_with(cx, |w, _| w.query().to_owned()), "second");
}

#[test]
fn paste_cannot_cross_a_control_transfer_session_or_connection() {
    let mut pane = Terminal::new("provider".into(), "one".into(), Size::default()).pane;
    pane.target.generation = 3;
    let mut view = View {
        status: State::Connected,
        active: pane.target.id.clone(),
        panes: vec![pane],
        ..Default::default()
    };
    let at = Address::new(
        &view,
        Destination::Terminal(view.current().unwrap().target.clone()),
    );
    assert!(at.valid(&view));
    view.panes[0].target.generation += 1;
    assert!(!at.valid(&view));
    view.panes[0].target.generation -= 1;
    view.chrome.slug = "other".into();
    assert!(!at.valid(&view));
    view.chrome.slug.clear();
    view.epoch += 1;
    assert!(!at.valid(&view));
}

#[test]
fn terminal_control_chords_stay_with_the_process_while_fields_use_native_keys() {
    let key =
        |s: &'static str, terminal, mac| shortcut(&Keystroke::parse(s).unwrap(), terminal, mac);
    for command in ["ctrl-k", "ctrl-f", "ctrl-w", "ctrl-c", "ctrl-q", "ctrl-v"] {
        assert_eq!(key(command, true, false), None);
        assert_eq!(key(command, true, true), None);
    }
    assert_eq!(key("ctrl-k", false, false), Some(Shortcut::Switch));
    assert_eq!(key("ctrl-shift-f", true, false), Some(Shortcut::Find));
    assert_eq!(key("cmd-f", true, true), Some(Shortcut::Find));
    assert_eq!(key("ctrl-shift-q", true, false), Some(Shortcut::Quit));
    for (mac, settings, larger, smaller) in [
        (false, "ctrl-,", "ctrl-=", "ctrl--"),
        (true, "cmd-,", "cmd-=", "cmd--"),
    ] {
        assert_eq!(key(settings, true, mac), Some(Shortcut::Settings));
        assert_eq!(
            key(larger, true, mac),
            Some(Shortcut::Scale(session::Zoom::In))
        );
        assert_eq!(
            key(smaller, true, mac),
            Some(Shortcut::Scale(session::Zoom::Out))
        );
    }
}

#[gpui::test]
fn legacy_digest_and_literal_brief_do_not_confuse_markdown_headings(cx: &mut TestAppContext) {
    let (_, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    let fields =
        ChromeFields::decode(&[0xba, 0x01, 0x05, 0x0a, 0x03, b'#', b' ', b'X'][..]).unwrap();
    sender.send_modify(|view| {
        view.surfaces.tabs.clear();
        view.chrome.session_brief = fields.session_brief;
    });
    cx.run_until_parked();
    accessible(&tree(cx), "Heading", "X");
    sender.send_modify(|view| view.chrome.session_brief.as_mut().unwrap().plain_text = true);
    cx.run_until_parked();
    accessible(&tree(cx), "Paragraph", "# X");
}

#[test]
fn prior_run_ids_cannot_adopt_current_children_or_turn_missing_measurements_into_zero() {
    let node = |id: &str, run: &str, parent: &str, state: &str| AgentNode {
        id: id.into(),
        run: run.into(),
        parent: parent.into(),
        root: parent.is_empty(),
        state: state.into(),
        ..Default::default()
    };
    let nodes = [
        node("lead", "old", "", "done"),
        node("child", "new", "lead", "working"),
        node("lead", "new", "", "working"),
    ];
    let rows = hierarchy(&nodes);
    assert_eq!(
        rows.iter()
            .map(|(level, n)| (*level, n.run.as_str()))
            .collect::<Vec<_>>(),
        [(0, "new"), (1, "new"), (0, "old")]
    );
    let mut repo = RepoStat {
        role: "editing".into(),
        ..Default::default()
    };
    assert!(changes(&repo).contains("unknown"));
    repo.measured = true;
    assert!(changes(&repo).contains("0 commits"));
    repo.role = "reference".into();
    assert_eq!(changes(&repo), "Read-only reference");
}

#[test]
fn new_content_invalidates_the_selection_and_recomputes_unicode_find_results() {
    let doc = |text: &str| {
        Document {
            text: text.into(),
            format: "markdown".into(),
            ..Default::default()
        }
        .into()
    };
    let mut reader = Reader::new(doc("# Å\nÅ\n"));
    reader.find("å", 0);
    reader.find("å", 1);
    assert_eq!(reader.position(), (2, 2));
    reader.at(2, true);
    reader.at(4, false);
    assert_eq!(reader.selected(), "Å");
    reader.refresh(doc("Å"));
    assert_eq!(reader.selected(), "");
    assert_eq!(reader.position(), (1, 1));
}

fn tree(cx: &mut VisualTestContext) -> serde_json::Value {
    cx.update(|window, cx| {
        window.draw(cx).clear(cx);
        serde_json::from_str(&window.debug_a11y_tree_json().expect("accessibility tree")).unwrap()
    })
}

fn accessible<'a>(tree: &'a serde_json::Value, role: &str, label: &str) -> &'a serde_json::Value {
    tree["nodes"]
        .as_object()
        .unwrap()
        .values()
        .map(|node| &node["aria"])
        .find(|a| a["role"] == role && a["label"] == label)
        .unwrap_or_else(|| panic!("missing {role} {label} in {tree}"))
}

/// The test opener keeps the last address, so a check that repeats one needs it replaced.
const UNOPENED: &str = "about:blank";
fn forget_opened(cx: &mut VisualTestContext) {
    cx.update(|_, cx| cx.open_url(UNOPENED));
}

fn focused(cx: &mut VisualTestContext) -> String {
    let t = tree(cx);
    t["nodes"][t["gpui_focus"].as_str().expect("focus")]["aria"]["label"]
        .as_str()
        .unwrap()
        .to_string()
}

fn tab_to(cx: &mut VisualTestContext, label: &str) {
    let count = tree(cx)["nodes"].as_object().unwrap().len();
    for _ in 0..count {
        if focused(cx) == label {
            return;
        }
        cx.simulate_keystrokes("tab");
    }
    panic!("cannot reach {label} by keyboard");
}

fn press(cx: &mut VisualTestContext, key: &'static str) {
    cx.simulate_keystrokes(key);
    cx.simulate_event(gpui::KeyUpEvent {
        keystroke: Keystroke::parse(key).unwrap(),
    });
}

fn context(cx: &mut VisualTestContext, id: &'static str) {
    let point = cx
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("missing {id}"))
        .center();
    cx.simulate_mouse_down(point, gpui::MouseButton::Right, Default::default());
    cx.simulate_mouse_up(point, gpui::MouseButton::Right, Default::default());
}

fn click(cx: &mut VisualTestContext, id: &'static str) {
    let bounds = cx
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("missing {id}"));
    cx.simulate_click(bounds.center(), Default::default());
}

#[gpui::test]
fn terminal_tab_stays_in_the_pty_and_f6_reaches_the_switcher_without_stealing_its_tab(
    cx: &mut TestAppContext,
) {
    let (root, _sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    let origin = root.read_with(cx, |w, _| w.address());
    let t = tree(cx);
    assert_eq!(accessible(&t, "Tab", "Plan")["selected"], true);
    accessible(&t, "Button", "Find in document");
    cx.simulate_keystrokes("tab");
    assert_eq!(focused(cx), qrouton_window::strings::TITLE);
    // The test worker is disconnected, so a PTY write produces a queue warning.
    assert!(cx.debug_bounds("workbench-notice").is_some());
    cx.simulate_keystrokes("f6");
    assert_eq!(focused(cx), "Switch session");
    if cfg!(target_os = "linux") {
        tab_to(cx, "Main menu");
        cx.simulate_keystrokes("shift-tab");
    }
    assert_eq!(focused(cx), "Switch session");
    press(cx, "enter");
    cx.simulate_keystrokes("tab tab");
    let t = tree(cx);
    accessible(&t, "SearchInput", "Search sessions");
    let result = accessible(&t, "ListBoxOption", "second");
    assert_eq!(result["selected"], true);
    assert_eq!(result["position_in_set"], 2);
    assert_eq!(result["size_of_set"], 2);
    assert_eq!(
        t["nodes"][t["active_descendant_focus"]
            .as_str()
            .expect("active result")]["aria"],
        *result
    );
    cx.simulate_keystrokes("escape");
    assert_eq!(root.read_with(cx, |w, _| w.address()), origin);
    click(cx, "find-plan");
    let t = tree(cx);
    for label in ["Previous match", "Next match", "Close Find"] {
        accessible(&t, "Button", label);
    }
    click(cx, "end-find");
    assert_eq!(root.read_with(cx, |w, _| w.address()), origin);
    cx.simulate_keystrokes("f6");
    cx.simulate_keystrokes(SWITCH);
    assert!(root.read_with(cx, |w, _| w.searching()));
    cx.simulate_keystrokes("escape");
    assert_eq!(root.read_with(cx, |w, _| w.address()), origin);
}

fn running_job(cx: &mut TestAppContext) -> (Entity<Workbench>, Views, &mut VisualTestContext) {
    let (root, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    sender.send_modify(|v| {
        v.surfaces.tabs.push(Tab {
            id: "job".into(),
            label: "Tests".into(),
            kind: "terminal".into(),
            status: "running".into(),
            ..Default::default()
        });
        v.panes
            .push(Terminal::new("job".into(), "original".into(), Size::default()).pane);
        v.surfaces.selected = "job".into();
    });
    cx.run_until_parked();
    tree(cx);
    (root, sender, cx)
}

/// Catches keys vanishing without a word once the command being typed in has ended.
#[gpui::test]
fn an_ended_command_says_that_input_is_paused(cx: &mut TestAppContext) {
    let (_root, sender, cx) = running_job(cx);
    let mut paused = |change: fn(&mut View)| {
        sender.send_modify(change);
        cx.run_until_parked();
        tree(cx);
        cx.debug_bounds("input-paused").is_some()
    };
    assert!(!paused(|v| v.active = "job".into()));
    assert!(paused(|v| v.panes[1].exit = Some(0)));
    assert!(!paused(|v| v.active = "provider".into()));
    // An agent that has ended may leave no terminal to click.
    assert!(!paused(|v| v.panes[0].exit = Some(0)));
    assert!(paused(|v| v.active.clear()));
}

#[gpui::test]
fn round_trip_between_owned_grids_expires_paste_and_preedit_even_when_updates_coalesce(
    cx: &mut TestAppContext,
) {
    use gpui::{px, size};
    let (root, sender, cx) = running_job(cx);
    sender.send_modify(|v| v.panes[1].target.generation = 4);
    cx.simulate_resize(size(px(1440.), px(900.)));
    cx.run_until_parked();
    tree(cx);
    let agent = cx.debug_bounds("grid-provider").unwrap();
    let job = cx.debug_bounds("grid-job").unwrap();
    let paste = root.read_with(cx, |w, _| w.address());
    cx.update(|window, cx| {
        root.update(cx, |w, cx| {
            w.replace_and_mark_text_in_range(None, "か", None, window, cx)
        })
    });
    for id in ["job", "provider"] {
        sender.send_modify(|v| {
            v.active = id.into();
            v.terminal_focus += 1;
        });
    }
    cx.run_until_parked();
    assert_ne!(root.read_with(cx, |w, _| w.address()), paste);
    cx.update(|window, cx| {
        root.update(cx, |w, cx| {
            assert!(w.marked_text_range(window, cx).is_none());
            w.replace_text_in_range(None, "仮", window, cx);
        })
    });
    cx.run_until_parked();
    tree(cx);
    assert_eq!(cx.debug_bounds("grid-provider").unwrap(), agent);
    assert_eq!(cx.debug_bounds("grid-job").unwrap(), job);
    cx.simulate_resize(size(px(1800.), px(1020.)));
    cx.run_until_parked();
    tree(cx);
    assert_ne!(cx.debug_bounds("grid-provider").unwrap().size, agent.size);
    assert_ne!(cx.debug_bounds("grid-job").unwrap().size, job.size);
}

// Catches a question about a shell with nothing in it, or none about one that is busy.
#[gpui::test]
fn an_idle_shell_closes_at_once_and_a_busy_one_asks(cx: &mut TestAppContext) {
    let (_root, sender, cx) = running_job(cx);
    for (status, asks) in [("running", true), ("idle", false)] {
        sender.send_modify(|view| {
            let tab = view.surfaces.tabs.iter_mut().find(|tab| tab.id == "job");
            tab.unwrap().status = status.into();
        });
        cx.run_until_parked();
        click(cx, "close-job");
        tree(cx);
        assert_eq!(cx.debug_bounds("stop").is_some(), asks, "{status}");
        if asks {
            press(cx, "escape");
        }
    }
}

#[gpui::test]
fn confirmation_starts_safe_and_enter_keeps_the_process_even_after_tab(cx: &mut TestAppContext) {
    let (root, _sender, cx) = running_job(cx);
    let origin = root.read_with(cx, |w, _| w.address());
    for (traverse, key) in [(false, "enter"), (true, "enter"), (true, "escape")] {
        click(cx, "close-job");
        let t = tree(cx);
        accessible(&t, "AlertDialog", "Stop and close Tests?");
        for name in ["Stop and close", "Keep open"] {
            let actions = accessible(&t, "Button", name)["on_action"]
                .as_array()
                .unwrap();
            assert!(actions.iter().any(|a| a == "Click"));
        }
        assert!(accessible(&t, "Button", "Close tab")["on_action"].is_null());
        assert_eq!(focused(cx), "Keep open");
        assert_eq!(
            root.read_with(cx, |w, _| w.address().destination),
            Destination::Blocked
        );
        if traverse {
            cx.simulate_keystrokes("tab");
            assert_eq!(focused(cx), "Stop and close");
            cx.simulate_keystrokes("tab");
            assert_eq!(focused(cx), "Keep open");
            cx.simulate_keystrokes("shift-tab");
            assert_eq!(focused(cx), "Stop and close");
        }
        press(cx, key);
        assert_eq!(focused(cx), qrouton_window::strings::TITLE);
        assert_eq!(root.read_with(cx, |w, _| w.address()), origin);
        assert!(cx.debug_bounds("workbench-notice").is_none());
    }
}

#[gpui::test]
fn cancelling_a_keyboard_close_returns_to_the_close_key_before_typing(cx: &mut TestAppContext) {
    let (_root, _sender, cx) = running_job(cx);
    cx.simulate_keystrokes("f6");
    tab_to(cx, "Close tab");
    for key in ["escape", "enter"] {
        press(cx, "enter");
        assert_eq!(focused(cx), "Keep open");
        press(cx, key);
        assert_eq!(focused(cx), "Close tab");
    }
    cx.simulate_keystrokes("escape");
    assert_eq!(focused(cx), qrouton_window::strings::TITLE);
    assert!(cx.debug_bounds("workbench-notice").is_none());
}

#[gpui::test]
fn holding_space_while_tabbing_from_keep_cannot_arm_stop(cx: &mut TestAppContext) {
    let (_root, _sender, cx) = running_job(cx);
    click(cx, "close-job");
    cx.simulate_keystrokes("space tab");
    assert_eq!(focused(cx), "Stop and close");
    let space = Keystroke::parse("space").unwrap();
    cx.simulate_event(gpui::KeyDownEvent {
        keystroke: space.clone(),
        is_held: true,
        prefer_character_input: false,
    });
    cx.simulate_event(gpui::KeyUpEvent { keystroke: space });
    assert_eq!(focused(cx), "Stop and close");
    assert!(cx.debug_bounds("workbench-notice").is_none());
}

#[gpui::test]
fn an_enter_held_across_dialog_removal_cannot_submit_the_terminal_draft(cx: &mut TestAppContext) {
    let (_root, sender, cx) = running_job(cx);
    click(cx, "close-job");
    cx.simulate_keystrokes("enter");
    sender.send_modify(|v| {
        v.surfaces.tabs.pop();
    });
    cx.run_until_parked();
    assert_eq!(focused(cx), qrouton_window::strings::TITLE);
    let enter = Keystroke::parse("enter").unwrap();
    let repeat = gpui::KeyDownEvent {
        keystroke: enter.clone(),
        is_held: true,
        prefer_character_input: false,
    };
    cx.simulate_event(repeat.clone());
    tree(cx);
    assert!(cx.debug_bounds("workbench-notice").is_none());
    cx.simulate_event(gpui::KeyUpEvent { keystroke: enter });
    cx.simulate_event(repeat);
    tree(cx);
    assert!(cx.debug_bounds("workbench-notice").is_some());
}

#[gpui::test]
fn releasing_stop_cannot_close_a_hidden_removed_or_replaced_terminal(cx: &mut TestAppContext) {
    let (root, sender, cx) = running_job(cx);
    let origin = root.read_with(cx, |w, _| w.address());
    for change in ["replaced", "hidden", "removed"] {
        sender.send_modify(|v| v.surfaces.selected = "job".into());
        cx.run_until_parked();
        tree(cx);
        click(cx, "close-job");
        cx.simulate_keystrokes("tab");
        assert_eq!(focused(cx), "Stop and close");
        cx.simulate_keystrokes("space");
        sender.send_modify(|v| match change {
            "removed" => {
                v.surfaces.tabs.pop();
            }
            "hidden" => v.surfaces.selected = "plan".into(),
            _ => v.panes[1].target.lifetime = "replacement".into(),
        });
        cx.run_until_parked();
        tree(cx);
        cx.simulate_event(gpui::KeyUpEvent {
            keystroke: Keystroke::parse("space").unwrap(),
        });
        assert_eq!(root.read_with(cx, |w, _| w.address()), origin);
        assert_eq!(focused(cx), qrouton_window::strings::TITLE);
        assert!(cx.debug_bounds("stop").is_none());
        assert!(cx.debug_bounds("workbench-notice").is_none());
    }
}

#[gpui::test]
fn key_top_edge_stays_clickable_but_dragging_out_cancels_the_press(cx: &mut TestAppContext) {
    let (root, _sender, cx) = running_job(cx);
    click(cx, "close-job");
    tree(cx);
    let keep = cx.debug_bounds("keep").unwrap();
    let top = gpui::point(keep.center().x, keep.top() + gpui::px(0.5));
    let outside = cx.debug_bounds("stop").unwrap().center();
    let left = gpui::MouseButton::Left;
    for release in [outside, top] {
        cx.simulate_mouse_down(top, left, Default::default());
        tree(cx);
        assert_eq!(
            root.read_with(cx, |w, _| w.address().destination),
            Destination::Blocked
        );
        cx.simulate_mouse_move(release, Some(left), Default::default());
        cx.simulate_mouse_up(release, left, Default::default());
        tree(cx);
        assert_eq!(cx.debug_bounds("keep").is_some(), release == outside);
        assert!(cx.debug_bounds("workbench-notice").is_none());
    }
}

#[gpui::test]
fn document_copy_reports_success_in_place_and_preserves_the_typing_target(cx: &mut TestAppContext) {
    let (root, _sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    let origin = root.read_with(cx, |w, _| w.address());
    tree(cx);
    context(cx, "document-source-plan");
    tree(cx);
    click(cx, "copy-document");
    accessible(&tree(cx), "Status", "Copied");
    assert_eq!(
        cx.read_from_clipboard().unwrap().text().as_deref(),
        Some("# Deployment")
    );
    assert_eq!(root.read_with(cx, |w, _| w.address()), origin);
}

#[gpui::test]
fn comparison_copy_and_find_use_each_pane_and_escape_restores_the_opener(cx: &mut TestAppContext) {
    use gpui::{px, size};
    let (root, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    cx.simulate_resize(size(px(1908.), px(1030.)));
    sender.send_modify(|view| {
        let doc = Arc::make_mut(view.documents.get_mut("plan").unwrap());
        doc.source = "plans/deploy.md".into();
        doc.path = "/work/session/plans/deploy.md".into();
        view.surfaces.tabs.push(Tab {
            id: "other".into(),
            kind: "document".into(),
            label: "Details".into(),
            ..Default::default()
        });
        view.documents.insert(
            "other".into(),
            Document {
                text: "# Other".into(),
                format: "markdown".into(),
                source: "plans/other.md".into(),
                ..Default::default()
            }
            .into(),
        );
    });
    cx.run_until_parked();
    let origin = root.read_with(cx, |w, _| w.address());
    cx.simulate_keystrokes("f6");
    tab_to(cx, "Copy path");
    context(cx, "document-source-plan");
    cx.simulate_keystrokes("down escape");
    assert_eq!(focused(cx), "Copy path");
    context(cx, "document-source-plan");
    cx.simulate_keystrokes("home");
    assert_eq!(focused(cx), "Keep beside another document");
    press(cx, "enter");
    sender.send_modify(|view| view.surfaces.selected = "other".into());
    cx.run_until_parked();
    tree(cx);
    for (find, more, path, full, source, id, first) in [
        (
            "find-plan",
            "document-source-plan",
            "copy-path-plan",
            "/work/session/plans/deploy.md",
            "# Deployment",
            "plan",
            "document-plan-0",
        ),
        (
            "find-other",
            "document-source-other",
            "copy-path-other",
            "plans/other.md",
            "# Other",
            "other",
            "document-other-0",
        ),
    ] {
        click(cx, path);
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().as_deref(),
            Some(full)
        );
        tree(cx);
        context(cx, more);
        cx.simulate_keystrokes("end");
        assert_eq!(focused(cx), "Copy document");
        press(cx, "enter");
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().as_deref(),
            Some(source)
        );
        tree(cx);
        let y = cx.debug_bounds(first).unwrap().top();
        click(cx, find);
        tree(cx);
        assert_eq!(cx.debug_bounds(first).unwrap().top(), y);
        assert_eq!(
            root.read_with(cx, |w, _| w.address().destination),
            Destination::Search(Some(id.into()))
        );
        cx.simulate_keystrokes("escape");
        assert_eq!(root.read_with(cx, |w, _| w.address()), origin);
        tree(cx);
    }
    context(cx, "document-source-plan");
    accessible(&tree(cx), "MenuItem", "Remove comparison");
    click(cx, "compare");
    tree(cx);
    assert!(cx.debug_bounds("document-source-plan").is_none());
    assert!(cx.debug_bounds("document-source-other").is_some());
}

#[gpui::test]
fn comparison_changes_cancel_a_held_copy_without_retargeting_it(cx: &mut TestAppContext) {
    use gpui::{px, size};
    let (root, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    cx.simulate_resize(size(px(1440.), px(900.)));
    cx.run_until_parked();
    root.update(cx, |w, cx| w.compare("plan", cx));
    sender.send_modify(|view| {
        view.surfaces.tabs.push(Tab {
            id: "other".into(),
            kind: "document".into(),
            ..Default::default()
        });
        view.surfaces.selected = "other".into();
        view.documents.insert(
            "other".into(),
            Document {
                format: "markdown".into(),
                text: "Replacement".into(),
                ..Default::default()
            }
            .into(),
        );
    });
    cx.run_until_parked();
    let hold = |cx: &mut VisualTestContext| {
        tree(cx);
        context(cx, "document-source-other");
        cx.simulate_keystrokes("end space");
        assert_eq!(focused(cx), "Copy document");
    };
    let release = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        tree(cx);
        assert!(cx.debug_bounds("popover").is_none());
        cx.simulate_event(gpui::KeyUpEvent {
            keystroke: Keystroke::parse("space").unwrap(),
        });
        assert!(cx.read_from_clipboard().is_none());
    };
    hold(cx);
    cx.simulate_resize(size(px(960.), px(860.)));
    release(cx);
    hold(cx);
    sender.send_modify(|v| {
        Arc::make_mut(v.documents.get_mut("other").unwrap()).source = "replacement.md".into()
    });
    release(cx);
    hold(cx);
    sender.send_modify(|v| v.surfaces.tabs.retain(|t| t.id != "other"));
    release(cx);
}

#[gpui::test]
fn held_copy_path_cannot_copy_a_replacement_in_the_same_tab(cx: &mut TestAppContext) {
    let (_, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    let replace = |name: &str| {
        sender.send_modify(|view| {
            let doc = Arc::make_mut(view.documents.get_mut("plan").unwrap());
            doc.source = format!("plans/{name}.md");
            doc.path = format!("/work/{}", doc.source);
        })
    };
    replace("first");
    cx.run_until_parked();
    cx.simulate_keystrokes("f6");
    tab_to(cx, "Copy path");
    cx.simulate_keystrokes("space");
    replace("other");
    cx.run_until_parked();
    tree(cx);
    cx.simulate_event(gpui::KeyUpEvent {
        keystroke: Keystroke::parse("space").unwrap(),
    });
    assert!(cx.read_from_clipboard().is_none());
}

#[gpui::test]
fn idle_terminal_menu_without_a_selection_skips_copy_and_unavailable_paste(
    cx: &mut TestAppContext,
) {
    let (_root, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    sender.send_modify(|v| {
        v.panes[0].target.generation = 0;
    });
    cx.run_until_parked();
    tree(cx);
    let pos = cx.debug_bounds("grid-provider").unwrap().center();
    cx.simulate_mouse_down(pos, gpui::MouseButton::Right, Default::default());
    cx.simulate_mouse_up(pos, gpui::MouseButton::Right, Default::default());
    let t = tree(cx);
    let paste = accessible(&t, "MenuItem", "Paste");
    assert_eq!(paste["description"], "Unavailable");
    assert!(paste["on_action"].is_null());
    assert!(accessible(&t, "MenuItem", "Copy")["on_action"].is_null());
    click(cx, "Paste");
    cx.simulate_keystrokes("tab");
    assert_eq!(focused(cx), "Select all");
    press(cx, "space");
    tree(cx);
    assert!(cx.debug_bounds("Paste").is_none());
}

#[gpui::test]
fn pointer_and_keyboard_toggle_the_same_brief_once_per_gesture(cx: &mut TestAppContext) {
    let (_root, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    sender.send_modify(|v| {
        v.surfaces.tabs.clear();
        v.chrome.session_brief = Some(qrouton_rpc::v1::SessionBrief {
            text: "# Goal\n\nKeep receipt IDs stable.".into(),
            ..Default::default()
        });
    });
    cx.run_until_parked();
    let expanded = |cx: &mut VisualTestContext| {
        accessible(&tree(cx), "Button", "Session brief")["expanded"]
            .as_bool()
            .unwrap()
    };
    assert!(expanded(cx));
    accessible(&tree(cx), "Heading", "Goal");
    click(cx, "brief");
    assert!(!expanded(cx));
    cx.simulate_keystrokes("shift-f6 shift-tab");
    assert_eq!(focused(cx), "Session brief");
    cx.simulate_keystrokes("enter");
    assert!(!expanded(cx));
    cx.simulate_event(gpui::KeyUpEvent {
        keystroke: Keystroke::parse("enter").unwrap(),
    });
    assert!(expanded(cx));
}

#[gpui::test]
fn keyboard_focus_reveals_rail_items_below_the_viewport(cx: &mut TestAppContext) {
    let (_root, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    cx.simulate_resize(gpui::size(gpui::px(520.), gpui::px(450.)));
    sender.send_modify(|v| {
        v.chrome.sessions = (0..12)
            .map(|i| SessionRow {
                slug: format!("project-{i}"),
                ..Default::default()
            })
            .collect();
    });
    cx.run_until_parked();
    tree(cx);
    let id = "session-project-11";
    assert!(cx.debug_bounds(id).unwrap().bottom() > gpui::px(450.));
    cx.simulate_keystrokes("f6");
    tab_to(cx, "project-11, Unknown");
    tree(cx);
    let end = cx.debug_bounds(id).unwrap();
    assert!(
        end.bottom() <= cx.debug_bounds("new-session").unwrap().top(),
        "{end:?}"
    );
}

#[gpui::test]
fn switcher_keeps_the_highlight_and_active_descendant_on_the_same_live_session(
    cx: &mut TestAppContext,
) {
    let (root, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    cx.simulate_keystrokes(SWITCH);
    assert!(root.read_with(cx, |w, _| w.selected_session() == Some("second")));
    sender.send_modify(|v| {
        v.chrome.sessions.insert(
            0,
            SessionRow {
                slug: "new".into(),
                ..Default::default()
            },
        )
    });
    for position in [3, 2] {
        cx.run_until_parked();
        let t = tree(cx);
        let selected = accessible(&t, "ListBoxOption", "second");
        assert_eq!(selected["selected"], true);
        assert_eq!(selected["position_in_set"], position);
        assert_eq!(
            t["nodes"][t["active_descendant_focus"].as_str().unwrap()]["aria"],
            *selected
        );
        if position == 3 {
            sender.send_modify(|v| v.chrome.sessions.reverse());
        }
    }
    cx.simulate_keystrokes("enter");
    assert_eq!(
        root.read_with(cx, |w, _| w.address().destination),
        Destination::Blocked
    );
}

#[gpui::test]
fn switcher_cannot_submit_a_replacement_after_removal_until_navigation_or_a_query_edit(
    cx: &mut TestAppContext,
) {
    let (root, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    cx.simulate_keystrokes(SWITCH);
    for slug in ["third", "second"] {
        sender.send_modify(|v| v.chrome.sessions[0].slug = slug.into());
        cx.run_until_parked();
        cx.simulate_keystrokes("left enter");
        assert!(root.read_with(cx, |w, _| w.searching() && w.selected_session().is_none()));
        let t = tree(cx);
        assert!(t["active_descendant_focus"].is_null());
        assert_ne!(accessible(&t, "ListBoxOption", slug)["selected"], true);
    }
    cx.simulate_keystrokes("up");
    assert!(root.read_with(cx, |w, _| w.selected_session() == Some("second")));
    cx.simulate_keystrokes("down");
    assert!(root.read_with(cx, |w, _| w.selected_session() == Some("")));
    cx.simulate_keystrokes("z tab enter");
    assert!(root.read_with(cx, |w, _| w.searching() && w.selected_session().is_none()));
    cx.simulate_keystrokes("backspace s e c");
    assert!(root.read_with(cx, |w, _| w.selected_session() == Some("second")));
}

#[gpui::test]
fn replacing_find_clears_matches_and_undo_and_rejects_a_paste_into_a_reopened_field(
    cx: &mut TestAppContext,
) {
    let (root, _sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    tree(cx);
    click(cx, "document-plan-0");
    let origin = root.read_with(cx, |w, _| w.address());
    assert_eq!(origin.destination, Destination::Document("plan".into()));
    cx.simulate_keystrokes(FIND);
    cx.simulate_keystrokes("d e p");
    assert_eq!(
        accessible(&tree(cx), "Status", "Find matches")["value"],
        "1 of 1"
    );
    let find = root.read_with(cx, |w, _| w.address());
    assert_eq!(find.destination, Destination::Search(Some("plan".into())));
    cx.simulate_keystrokes(SWITCH);
    cx.simulate_keystrokes(FIND);
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-z"
    } else {
        "ctrl-z"
    });
    assert_eq!(
        root.read_with(cx, |w, _| w.address().destination),
        Destination::Search(None)
    );
    assert!(root.read_with(cx, |w, _| w.query().is_empty()));
    cx.simulate_keystrokes("escape");
    assert_eq!(root.read_with(cx, |w, _| w.address()), origin);
    assert_eq!(focused(cx), qrouton_window::strings::TITLE);
    assert!(!root.read_with(cx, |w, _| w.searching()));
    assert!(cx.debug_bounds("end-find").is_none());
    cx.simulate_keystrokes(FIND);
    let reopened = tree(cx);
    assert_eq!(
        accessible(&reopened, "Button", "Next match")["description"],
        "Unavailable"
    );
    assert!(
        !reopened["nodes"]
            .as_object()
            .unwrap()
            .values()
            .any(|node| node["aria"]["label"] == "Find matches")
    );
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-z"
    } else {
        "ctrl-z"
    });
    root.update(cx, |w, cx| w.paste_text(&find, "stale", cx));
    assert!(root.read_with(cx, |w, _| w.query().is_empty()));
}

#[gpui::test]
fn hiding_a_comparison_cancels_preedit_without_redirecting_it_to_the_provider(
    cx: &mut TestAppContext,
) {
    let (root, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    cx.simulate_resize(gpui::size(gpui::px(1440.), gpui::px(900.)));
    cx.run_until_parked();
    root.update(cx, |w, cx| w.compare("plan", cx));
    sender.send_modify(|view| {
        view.surfaces.tabs.push(Tab {
            id: "other".into(),
            kind: "document".into(),
            ..Default::default()
        });
        view.surfaces.selected = "other".into();
        view.documents
            .insert("other".into(), Document::default().into());
    });
    cx.run_until_parked();
    let origin = root.read_with(cx, |w, _| w.address());
    root.update(cx, |w, cx| w.open_find("plan", cx));
    cx.update(|window, cx| {
        root.update(cx, |w, cx| {
            w.replace_and_mark_text_in_range(None, "か", None, window, cx)
        })
    });
    cx.simulate_resize(gpui::size(gpui::px(1060.), gpui::px(900.)));
    cx.run_until_parked();
    cx.simulate_keystrokes(SWITCH);
    tree(cx);
    click(cx, "grid-provider");
    assert!(root.read_with(cx, |w, _| w.query() == "か"));
    cx.simulate_resize(gpui::size(gpui::px(520.), gpui::px(680.)));
    cx.run_until_parked();
    tree(cx);
    assert_eq!(root.read_with(cx, |w, _| w.address()), origin);
    cx.update(|window, cx| {
        root.update(cx, |w, cx| {
            w.replace_text_in_range(None, "仮名", window, cx)
        })
    });
    tree(cx);
    assert!(cx.debug_bounds("workbench-notice").is_none());
    cx.simulate_resize(gpui::size(gpui::px(1440.), gpui::px(900.)));
    cx.run_until_parked();
    root.update(cx, |w, cx| w.open_find("plan", cx));
    assert!(root.read_with(cx, |w, _| w.searching() && w.query().is_empty()));
    let divider = cx.debug_bounds("divider").unwrap().center();
    let end = gpui::point(gpui::px(1100.), divider.y);
    cx.simulate_mouse_down(divider, gpui::MouseButton::Left, Default::default());
    cx.simulate_mouse_move(end, Some(gpui::MouseButton::Left), Default::default());
    cx.simulate_mouse_up(end, gpui::MouseButton::Left, Default::default());
    cx.run_until_parked();
    assert_eq!(root.read_with(cx, |w, _| w.address()), origin);
}

/// Catches the unread square losing its butter, in the full rail or the collapsed one.
#[gpui::test]
fn the_unread_square_is_butter_in_both_rails(cx: &mut TestAppContext) {
    use qrouton_rpc::v1::AgentSummary;
    let (_, sender, cx) = setup(cx);
    sender.send_modify(|view| {
        view.chrome.sessions[0].summary = Some(AgentSummary {
            running: true,
            attention: "unread".into(),
            state: "your_turn".into(),
            ..Default::default()
        });
    });
    let butter = gpui::Hsla::from(gpui::rgb(0xeed49f));
    let lefts = [1440., 640.].map(|width| {
        cx.simulate_resize(gpui::size(gpui::px(width), gpui::px(874.)));
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let square = cx.debug_bounds("unread").unwrap();
        let (quads, scale) = cx.update(|window, _| (window.painted_quads(), window.scale_factor()));
        assert!(
                quads
                    .iter()
                    .any(|q| q.background.as_solid() == Some(butter)
                        && q.bounds == square.scale(scale)),
                "no butter square at {width} wide"
            );
        square.left()
    });
    assert_ne!(lefts[0], lefts[1], "both widths drew the same rail");
}

#[gpui::test]
fn rail_tile_and_switcher_follow_the_same_session_attention_until_the_daemon_clears_it(
    cx: &mut TestAppContext,
) {
    use qrouton_rpc::v1::{AgentSummary, Sticker};
    let (root, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    sender.send_modify(|view| {
        let session = &mut view.chrome.sessions[0];
        session.name = "Invoices".into();
        session.sticker = "star".into();
        session.summary = Some(AgentSummary {
            running: true,
            attention: "unread".into(),
            state: "needs_you".into(),
            active: 3,
            coverage: "full".into(),
            ..Default::default()
        });
        view.chrome.stickers.push(Sticker {
            id: "star".into(),
            symbol: "star".into(),
            label: "Important".into(),
            ..Default::default()
        });
    });
    cx.run_until_parked();
    cx.simulate_keystrokes(SWITCH);
    for (state, expected) in [
        ("failed", "Failed"),
        ("needs_you", "Needs you"),
        ("working", "Unread"),
    ] {
        sender.send_modify(|view| {
            view.chrome.sessions[0].summary.as_mut().unwrap().state = state.into()
        });
        cx.run_until_parked();
        let t = tree(cx);
        let row = accessible(&t, "Button", &format!("Invoices, {expected}"));
        let option = accessible(&t, "ListBoxOption", "Invoices");
        assert_eq!(option["description"], row["description"]);
        let description = option["description"].as_str().unwrap();
        assert!(description.contains(expected) && description.contains("Important"));
    }
    cx.simulate_keystrokes("escape");
    cx.simulate_resize(gpui::size(gpui::px(520.), gpui::px(680.)));
    cx.run_until_parked();
    tree(cx);
    click(cx, "session-second");
    assert_eq!(
        root.read_with(cx, |w, _| w.address().destination),
        Destination::Blocked
    );
    sender.send_modify(|view| {
        view.selection += 1;
        view.choice = Some(ChoiceResult::Opened);
        view.chrome.slug = "second".into();
        let summary = view.chrome.sessions[0].summary.as_mut().unwrap();
        summary.attention.clear();
        summary.state = "idle".into();
    });
    cx.run_until_parked();
    assert_eq!(
        accessible(&tree(cx), "Button", "Invoices, 2 agents")["selected"],
        true
    );
    sender.send_modify(|view| {
        view.chrome.sessions[0].summary.as_mut().unwrap().coverage = "root".into()
    });
    cx.run_until_parked();
    accessible(&tree(cx), "Button", "Invoices, Your turn");
}

#[gpui::test]
fn dragging_at_zoom_keeps_the_other_edge_and_terminal_target_and_cancels_on_capture_loss(
    cx: &mut TestAppContext,
) {
    use gpui::{MouseButton, point, px, size};
    let (root, sender, cx) = running_job(cx);
    let origin = root.read_with(cx, |w, _| w.address());
    for percent in [100, 125, 150] {
        let scale = percent as f32 / 100.;
        sender.send_modify(|v| v.ui_scale = Some(percent));
        cx.simulate_resize(size(px(1908. * scale), px(1030. * scale)));
        cx.run_until_parked();
        tree(cx);
        for (moving, fixed, dx) in [
            ("rail-divider", "divider", 64.),
            ("divider", "rail-divider", -48.),
            ("rail-divider", "divider", -64.),
            ("divider", "rail-divider", 48.),
        ] {
            let start = cx.debug_bounds(moving).unwrap().center();
            let stationary = cx.debug_bounds(fixed).unwrap();
            let end = start + point(px(dx * scale), px(0.));
            cx.simulate_mouse_down(start, MouseButton::Left, Default::default());
            cx.simulate_mouse_move(end, Some(MouseButton::Left), Default::default());
            cx.simulate_mouse_up(end, MouseButton::Left, Default::default());
            cx.run_until_parked();
            tree(cx);
            assert_eq!(cx.debug_bounds(moving).unwrap().center(), end);
            assert_eq!(cx.debug_bounds(fixed).unwrap(), stationary);
            assert_eq!(focused(cx), qrouton_window::strings::TITLE);
            assert_eq!(root.read_with(cx, |w, _| w.address()), origin);
            assert!(cx.debug_bounds("workbench-notice").is_none());
        }
        let rail = cx.debug_bounds("rail-divider").unwrap();
        cx.simulate_mouse_down(rail.center(), MouseButton::Left, Default::default());
        cx.simulate_mouse_move(rail.center(), None, Default::default());
        cx.simulate_mouse_move(
            rail.center() + point(px(50.), px(0.)),
            Some(MouseButton::Left),
            Default::default(),
        );
        cx.simulate_mouse_up(rail.center(), MouseButton::Left, Default::default());
        cx.run_until_parked();
        tree(cx);
        assert_eq!(cx.debug_bounds("rail-divider").unwrap(), rail);
    }
}

#[gpui::test]
fn resizing_and_extreme_drags_keep_both_terminals_reachable_and_restore_the_split(
    cx: &mut TestAppContext,
) {
    use gpui::{MouseButton, point, px, size};
    fn drag(cx: &mut VisualTestContext, x: gpui::Pixels) {
        let start = cx.debug_bounds("divider").unwrap().center();
        let end = point(x, start.y);
        cx.simulate_mouse_down(start, MouseButton::Left, Default::default());
        cx.simulate_mouse_move(end, Some(MouseButton::Left), Default::default());
        cx.simulate_mouse_up(end, MouseButton::Left, Default::default());
        cx.run_until_parked();
    }
    let (root, sender, cx) = running_job(cx);
    let origin = root.read_with(cx, |w, _| w.address());
    let mut split = None;
    for width in [1440., 640., 520., 1440., 980.] {
        cx.simulate_resize(size(px(width), px(680.)));
        cx.run_until_parked();
        tree(cx);
        let provider = cx.debug_bounds("grid-provider").unwrap();
        let job = cx.debug_bounds("grid-job").unwrap();
        assert!(provider.size.width > px(0.) && job.size.width > px(0.));
        assert!(provider.size.height > px(0.) && job.size.height > px(0.));
        if width <= 640. {
            assert!(job.bottom() <= provider.top());
        } else {
            assert!(provider.right() <= job.left());
            if width == 1440. {
                if let Some(saved) = split {
                    assert_eq!(provider.size.width, saved);
                } else {
                    drag(cx, provider.center().x);
                    let moved = cx.debug_bounds("grid-provider").unwrap();
                    assert!(moved.size.width < provider.size.width);
                    split = Some(moved.size.width);
                }
            } else {
                for edge in [px(0.), px(width)] {
                    drag(cx, edge);
                    let left = cx.debug_bounds("grid-provider").unwrap();
                    let right = cx.debug_bounds("grid-job").unwrap();
                    let documents = cx.debug_bounds("documents").unwrap();
                    let shell = cx.debug_bounds("shell").unwrap();
                    assert!(left.size.width > documents.size.width);
                    assert!(right.size.width > shell.size.width);
                    assert!(documents.right() <= right.left() && shell.right() <= px(width));
                    assert!(left.right() <= right.left() && right.right() <= px(width));
                    cx.simulate_resize(size(px(1440.), px(680.)));
                    cx.run_until_parked();
                    tree(cx);
                    assert!(cx.debug_bounds("grid-provider").unwrap().size.width > left.size.width);
                    assert!(cx.debug_bounds("grid-job").unwrap().size.width > right.size.width);
                    cx.simulate_resize(size(px(width), px(680.)));
                    cx.run_until_parked();
                    tree(cx);
                }
            }
        }
        for (id, selector) in [("job", "grid-job"), ("provider", "grid-provider")] {
            click(cx, selector);
            if id == "job" {
                // Activating the other terminal reaches the disconnected worker.
                tree(cx);
                assert!(cx.debug_bounds("workbench-notice").is_some());
            }
            let view = sender.0.borrow();
            let pane = view.panes.iter().find(|p| p.target.id == id).unwrap();
            assert!(
                pane.screen.lock().unwrap().term.selection.take().is_some(),
                "{id} did not receive the click"
            );
        }
        assert_eq!(root.read_with(cx, |w, _| w.address()), origin);
    }
}

#[gpui::test]
fn the_first_and_last_documents_remain_reachable_above_a_stacked_provider(cx: &mut TestAppContext) {
    use gpui::{px, size};
    let (_root, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    sender.send_modify(|view| {
        view.chrome.documents = (1..=34)
            .map(|i| qrouton_rpc::v1::SessionDocument {
                name: format!("Plan {i}"),
                path: format!("plan-{i}"),
                ..Default::default()
            })
            .collect();
    });
    cx.simulate_resize(size(px(640.), px(900.)));
    cx.run_until_parked();
    tree(cx);
    click(cx, "documents");
    tree(cx);
    let menu_bottom = cx.debug_bounds("popover").unwrap().bottom();
    let first = cx.debug_bounds("document-plan-1").unwrap();
    assert!(first.top() >= px(0.) && first.bottom() <= menu_bottom);
    tab_to(cx, "Plan 34");
    tree(cx);
    let last = cx.debug_bounds("document-plan-34").unwrap();
    assert!(last.top() >= px(0.) && last.bottom() <= menu_bottom);
}

#[gpui::test]
fn same_kind_tabs_use_matching_document_titles_and_show_each_badge_once(cx: &mut TestAppContext) {
    use gpui::{px, size};
    let (_root, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    cx.simulate_resize(size(px(1908.), px(1030.)));
    sender.send_modify(|view| {
        view.surfaces.tabs.clear();
        for (id, name) in [
            ("S1", "shared/specs/s1_2026-12-24-merchant-ledger.MARKDOWN"),
            ("S10", "S10 API lifecycle"),
            ("S11", "S11.md"),
        ] {
            let source = if id == "S1" {
                format!("src/shop/thoughts/{name}")
            } else {
                format!("thoughts/shared/specs/{id}.md")
            };
            view.surfaces.tabs.push(Tab {
                id: id.into(),
                kind: "document".into(),
                label: "Spec".into(),
                artifact: "SPEC".into(),
                ..Default::default()
            });
            view.chrome
                .documents
                .push(qrouton_rpc::v1::SessionDocument {
                    path: source.clone(),
                    name: name.into(),
                    id: id.into(),
                    ..Default::default()
                });
            view.documents.insert(
                id.into(),
                Document {
                    format: "markdown".into(),
                    source,
                    ..Default::default()
                }
                .into(),
            );
        }
        view.chrome
            .repository_documents
            .push(qrouton_rpc::v1::RepositoryDocuments {
                documents: vec![view.chrome.documents.remove(0)],
                ..Default::default()
            });
    });
    cx.run_until_parked();
    let strip = tree(cx);
    for title in ["S1 Merchant ledger", "S10 API lifecycle", "S11"] {
        accessible(&strip, "Tab", title);
    }
    assert!(cx.debug_bounds("tabs-menu").is_none());
}

#[gpui::test]
fn overflow_tab_key_grows_at_ten_hidden_tabs_without_clipping_the_selection(
    cx: &mut TestAppContext,
) {
    use gpui::{px, size};
    let (_root, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    cx.simulate_resize(size(px(1908.), px(1030.)));
    let mut previous = px(0.);
    for hidden in [9, 10] {
        sender.send_modify(|view| {
            let tabs = &mut view.surfaces;
            tabs.tabs = (0..hidden + 3)
                .map(|i| Tab {
                    id: format!("item-{i}"),
                    label: format!("Document {i}"),
                    kind: "document".into(),
                    ..Default::default()
                })
                .collect();
            tabs.tabs[0].pinned = true;
            tabs.tabs[0].kind = "overview".into();
            tabs.selected = "item-11".into();
        });
        cx.run_until_parked();
        let strip = tree(cx);
        assert_eq!(
            accessible(&strip, "Button", "More tabs")["description"],
            hidden.to_string()
        );
        let key = cx.debug_bounds("tabs-menu").unwrap();
        assert!(
            key.size.width > previous && key.right() <= cx.debug_bounds("shell").unwrap().left()
        );
        assert!(cx.debug_bounds("close-item-11").unwrap().right() <= key.left());
        previous = key.size.width;
    }
}

#[gpui::test]
fn overflow_keeps_the_leading_tabs_and_selection_and_only_flags_individual_failures(
    cx: &mut TestAppContext,
) {
    use gpui::{px, size};
    let (_root, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    sender.send_modify(|view| {
        let tabs = &mut view.surfaces;
        tabs.tabs = vec![Tab {
            id: "home".into(),
            kind: "overview".into(),
            label: "Overview".into(),
            pinned: true,
            ..Default::default()
        }];
        tabs.tabs.extend((1..=15).map(|i| Tab {
            id: format!("report-{i}"),
            kind: "document".into(),
            label: format!("Report {i} on settlement and reconciliation"),
            ..Default::default()
        }));
        tabs.tabs.push(Tab {
            id: "failed-run".into(),
            label: "Refund tests".into(),
            kind: "terminal".into(),
            status: "failed".into(),
            ..Default::default()
        });
        tabs.selected = "report-15".into();
    });
    for width in [1440., 960., 760., 520., 360.] {
        cx.simulate_resize(size(px(width), px(680.)));
        cx.run_until_parked();
        let strip = tree(cx);
        accessible(&strip, "Tab", "Overview");
        assert_eq!(
            accessible(&strip, "Tab", "Report 15 on settlement and reconciliation")["selected"],
            true
        );
        let visible = strip["nodes"]
            .as_object()
            .unwrap()
            .values()
            .filter(|n| n["aria"]["role"] == "Tab")
            .count();
        assert!(visible <= 5);
        let viewport = cx.debug_bounds("tabs").unwrap();
        for id in ["report-15", "close-report-15"] {
            let item = cx.debug_bounds(id).unwrap();
            assert!(
                item.right() <= viewport.right() && item.left() >= viewport.left(),
                "{id} clipped at {width} {item:?} within {viewport:?}"
            );
        }
        assert!(cx.debug_bounds("failed-run").is_some());
        for id in ["report-1", "report-2", "report-3"]
            .into_iter()
            .take(visible - 3)
        {
            assert!(cx.debug_bounds(id).is_some());
        }
        let trigger = "More tabs";
        let hidden = accessible(&strip, "Button", trigger)["description"]
            .as_str()
            .unwrap()
            .parse::<usize>()
            .unwrap();
        assert_eq!(visible + hidden, sender.0.borrow().surfaces.tabs.len());
        cx.simulate_keystrokes("f6");
        tab_to(cx, trigger);
        press(cx, "enter");
        let menu = tree(cx);
        assert_eq!(accessible(&menu, "Button", trigger)["expanded"], true);
        let items = menu["nodes"]
            .as_object()
            .unwrap()
            .values()
            .filter(|n| n["aria"]["role"] == "MenuItem")
            .count();
        assert_eq!(items, hidden);
        assert!(cx.debug_bounds("menu-failed-run").is_none());
        assert!(cx.debug_bounds("menu-report-15").is_none());
        assert!(cx.debug_bounds("menu-close-home").is_none());
        tab_to(cx, "Report 13 on settlement and reconciliation");
        cx.simulate_keystrokes("down");
        assert_eq!(focused(cx), "Report 14 on settlement and reconciliation");
        cx.simulate_keystrokes("tab");
        assert_eq!(
            focused(cx),
            "Close Report 14 on settlement and reconciliation"
        );
        tree(cx);
        let last = cx.debug_bounds("menu-report-14").unwrap();
        let panel = cx.debug_bounds("popover").unwrap();
        assert!(last.top() >= panel.top() && last.bottom() <= panel.bottom());
        cx.simulate_keystrokes("escape");
    }
}

#[gpui::test]
fn switcher_remembers_the_last_successful_visit_through_failure_and_forgets_removed_sessions(
    cx: &mut TestAppContext,
) {
    let (root, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    sender.send_modify(|view| {
        for slug in ["third", "first"] {
            view.chrome.sessions.push(SessionRow {
                slug: slug.into(),
                ..Default::default()
            });
        }
    });
    cx.run_until_parked();
    cx.simulate_keystrokes(SWITCH);
    let t = tree(cx);
    assert!(
        accessible(&t, "ListBoxOption", "first")["description"]
            .as_str()
            .unwrap()
            .contains("Current")
    );
    click(cx, "option-third");
    cx.simulate_keystrokes("enter");
    assert!(root.read_with(cx, |w, _| w.selected_session() == Some("third")));
    sender.send_modify(|view| {
        view.selection = 1;
        view.choice = Some(ChoiceResult::Opened);
        view.chrome.slug = "third".into();
        view.chrome.terminal = "new-provider".into();
        view.active = view.chrome.terminal.clone();
        view.panes[0].target.id = view.active.clone();
    });
    cx.run_until_parked();
    assert!(
        matches!(root.read_with(cx, |w,_|w.address().destination),Destination::Terminal(t) if t.id=="new-provider")
    );
    // A repeat from a blocked Enter must not submit the new provider’s draft.
    let enter = Keystroke::parse("enter").unwrap();
    cx.simulate_event(gpui::KeyDownEvent {
        keystroke: enter.clone(),
        is_held: true,
        prefer_character_input: false,
    });
    tree(cx);
    assert!(cx.debug_bounds("workbench-notice").is_none());
    cx.simulate_event(gpui::KeyUpEvent { keystroke: enter });
    cx.simulate_keystrokes(SWITCH);
    assert!(root.read_with(cx, |w, _| w.selected_session() == Some("first")));
    cx.simulate_keystrokes("s e c enter");
    sender.send_modify(|view| view.notice = Some("Late view".into()));
    cx.run_until_parked();
    assert!(root.read_with(cx, |w, _| w.address().destination == Destination::Blocked));
    sender.send_modify(|view| {
        view.selection = 2;
        view.choice = Some(ChoiceResult::Rejected("Busy".into()));
    });
    cx.run_until_parked();
    cx.simulate_keystrokes(SWITCH);
    assert!(root.read_with(cx, |w, _| w.selected_session() == Some("first")));
    cx.simulate_keystrokes("escape");
    sender.send_modify(|view| {
        view.chrome.sessions.pop();
    });
    cx.run_until_parked();
    sender.send_modify(|view| {
        view.chrome.sessions.push(SessionRow {
            slug: "first".into(),
            ..Default::default()
        });
    });
    cx.run_until_parked();
    cx.simulate_keystrokes(SWITCH);
    assert!(root.read_with(cx, |w, _| w.selected_session() == Some("second")));
}

#[gpui::test]
fn switcher_reveals_the_last_choice_after_resize_and_ignores_enter_without_results(
    cx: &mut TestAppContext,
) {
    let (root, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    sender.send_modify(|view| {
        view.chrome.sessions = (0..300)
            .map(|i| SessionRow {
                slug: format!("item-{i}"),
                ..Default::default()
            })
            .collect();
    });
    cx.simulate_resize(gpui::size(gpui::px(520.), gpui::px(680.)));
    cx.run_until_parked();
    cx.simulate_keystrokes(SWITCH);
    for resize in [false, true] {
        if resize {
            cx.simulate_resize(gpui::size(gpui::px(520.), gpui::px(340.)));
        } else {
            cx.simulate_keystrokes("up up");
        }
        cx.run_until_parked();
        let t = tree(cx);
        let option = accessible(&t, "ListBoxOption", "item-299");
        assert_eq!(option["selected"], true);
        assert_eq!(
            t["nodes"][t["active_descendant_focus"].as_str().unwrap()]["aria"],
            *option
        );
        let viewport = cx.debug_bounds("choices").unwrap();
        let last = cx.debug_bounds("option-item-299").unwrap();
        assert!(
            last.top() >= viewport.top() && last.bottom() <= viewport.bottom(),
            "{last:?} outside {viewport:?}"
        );
    }
    cx.simulate_keystrokes("z enter");
    let t = tree(cx);
    assert_eq!(
        accessible(&t, "Status", "Session results")["value"],
        "No matching sessions"
    );
    assert!(root.read_with(cx, |w, _| w.query() == "z"
        && w.selected_session().is_none()));
    cx.simulate_keystrokes("escape");
    sender.send_modify(|view| view.chrome.sessions.clear());
    cx.run_until_parked();
    cx.simulate_keystrokes(SWITCH);
    let t = tree(cx);
    assert_eq!(
        accessible(&t, "Status", "Session results")["value"],
        "No sessions yet"
    );
    assert_eq!(
        accessible(&t, "ListBoxOption", "Dashboard")["selected"],
        true
    );
}

#[gpui::test]
fn switcher_keeps_ime_and_click_positions_together_after_horizontal_scrolling(
    cx: &mut TestAppContext,
) {
    let (root, _sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    cx.simulate_keystrokes(SWITCH);
    let query = "long phrase ".repeat(20);
    root.update(cx, |w, cx| w.paste_text(&w.address(), &query, cx));
    tree(cx);
    let frame = cx.debug_bounds("search").unwrap();
    let index = query.len() - 3;
    let pos = cx.update(|window, cx| {
        root.update(cx, |w, cx| {
            w.bounds_for_range(index..index, frame, window, cx)
                .unwrap()
                .center()
        })
    });
    assert!(frame.contains(&pos));
    cx.simulate_click(pos, Default::default());
    cx.simulate_keystrokes("x");
    let mut expected = query;
    expected.insert(index, 'x');
    assert!(root.read_with(cx, |w, _| w.query() == expected));
}

#[gpui::test]
fn brief_preserves_link_labels_and_rejects_a_release_over_rewritten_content(
    cx: &mut TestAppContext,
) {
    use gpui::{MouseButton, point};
    let (root, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    let origin = root.read_with(cx, |w, _| w.address());
    let show = |url: &str| {
        sender.send_modify(|view| {
            view.surfaces.tabs.clear();
            view.chrome.session_brief = Some(qrouton_rpc::v1::SessionBrief {
                text: format!(
                    "# Goal\n\n- Run `cargo test`\n\n[Spec](https://one.example)  \n[Spec details]({url})"
                ),
                ..Default::default()
            });
        })
    };
    show("https://two.example");
    cx.run_until_parked();
    let t = tree(cx);
    accessible(&t, "Heading", "Goal");
    accessible(&t, "ListItem", "Run cargo test");
    accessible(&t, "Paragraph", "Spec\nSpec details");
    let bounds = cx.debug_bounds("brief-line-2").unwrap();
    let inset = bounds.size.height / 4.;
    let first = point(bounds.left() + inset, bounds.top() + inset);
    let p = point(first.x, bounds.bottom() - inset);
    cx.simulate_click(p, Default::default());
    assert_eq!(cx.opened_url().as_deref(), Some("https://two.example"));
    forget_opened(cx);
    cx.simulate_mouse_down(p, MouseButton::Left, Default::default());
    show("https://changed.example");
    cx.run_until_parked();
    tree(cx);
    cx.simulate_mouse_up(p, MouseButton::Left, Default::default());
    assert_eq!(cx.opened_url().as_deref(), Some(UNOPENED));
    cx.simulate_mouse_down(p, MouseButton::Right, Default::default());
    cx.simulate_mouse_up(p, MouseButton::Right, Default::default());
    accessible(&tree(cx), "MenuItem", "Copy link");
    cx.simulate_keystrokes("escape");
    assert_eq!(cx.opened_url().as_deref(), Some(UNOPENED));
    cx.simulate_mouse_down(first, MouseButton::Left, Default::default());
    cx.simulate_mouse_up(p, MouseButton::Left, Default::default());
    assert_eq!(cx.opened_url().as_deref(), Some(UNOPENED));
    let outside = cx.debug_bounds("brief-line-0").unwrap().center();
    cx.simulate_mouse_down(p, MouseButton::Left, Default::default());
    cx.simulate_mouse_up(outside, MouseButton::Left, Default::default());
    cx.simulate_mouse_down(outside, MouseButton::Left, Default::default());
    cx.simulate_mouse_up(p, MouseButton::Left, Default::default());
    assert_eq!(cx.opened_url().as_deref(), Some(UNOPENED));
    show("../notes.md");
    sender.send_modify(|v| {
        v.chrome.documents.push(qrouton_rpc::v1::SessionDocument {
            path: "notes.md".into(),
            name: "Notes".into(),
            ..Default::default()
        })
    });
    cx.run_until_parked();
    tree(cx);
    let mark = cx.debug_bounds("reference-mark-5").unwrap();
    assert_eq!(mark.size.width, gpui::px(31.));
    let p = point(mark.right() + gpui::px(11.), mark.center().y);
    cx.simulate_mouse_down(p, MouseButton::Right, Default::default());
    cx.simulate_mouse_up(p, MouseButton::Right, Default::default());
    let open = tree(cx);
    assert_ne!(
        accessible(&open, "MenuItem", "Open link")["description"],
        qrouton_window::strings::UNAVAILABLE
    );
    cx.simulate_keystrokes("escape");
    cx.simulate_mouse_down(p, MouseButton::Left, Default::default());
    sender.send_modify(|v| v.chrome.documents.clear());
    cx.run_until_parked();
    tree(cx);
    cx.simulate_mouse_up(p, MouseButton::Left, Default::default());
    assert_eq!(cx.opened_url().as_deref(), Some(UNOPENED));

    cx.simulate_mouse_down(first, MouseButton::Right, Default::default());
    cx.simulate_mouse_up(first, MouseButton::Right, Default::default());
    tree(cx);
    click(cx, "copy-link");
    assert_eq!(
        cx.read_from_clipboard().unwrap().text().as_deref(),
        Some("https://one.example")
    );
    assert_eq!(root.read_with(cx, |w, _| w.address()), origin);
}

// Catches a link to the host's own server opening this computer's instead, and a
// host name that is missing or in the wrong place.
#[gpui::test]
fn a_remote_window_names_its_host_and_never_opens_a_localhost_link(cx: &mut TestAppContext) {
    use qrouton_window::machine::Machine;
    let (_root, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    let show = |machine: Machine, url: &str| {
        sender.send_modify(|view| {
            view.machine = machine;
            view.surfaces.tabs.clear();
            view.chrome.session_brief = Some(qrouton_rpc::v1::SessionBrief {
                text: format!("[Preview]({url})"),
                ..Default::default()
            });
        })
    };
    let copied = |cx: &mut VisualTestContext| cx.read_from_clipboard().unwrap().text().unwrap();
    const LOCAL: &str = "http://localhost:5173/app";
    const COMMAND: &str = "ssh -N -L 5173:localhost:5173 forge";

    show(Machine::default(), LOCAL);
    cx.run_until_parked();
    tree(cx);
    assert!(cx.debug_bounds("machine").is_none());
    let link = |cx: &mut VisualTestContext| {
        let line = cx.debug_bounds("brief-line-0").unwrap();
        gpui::point(line.left() + gpui::px(8.), line.center().y)
    };
    let open = |cx: &mut VisualTestContext| {
        let at = link(cx);
        cx.simulate_mouse_down(at, gpui::MouseButton::Right, Default::default());
        cx.simulate_mouse_up(at, gpui::MouseButton::Right, Default::default());
        tree(cx);
        click(cx, "open-link");
        cx.run_until_parked();
        tree(cx);
    };
    show(Machine::away("forge"), LOCAL);
    cx.run_until_parked();
    tree(cx);
    let host = cx.debug_bounds("machine").unwrap();
    let documents = cx.debug_bounds("documents").unwrap();
    assert!(
        host.right() <= documents.left()
            && (host.center().y - documents.center().y).abs() < gpui::px(3.)
    );
    let at = link(cx);
    cx.simulate_click(at, Default::default());
    assert_eq!(copied(cx), COMMAND);
    tree(cx);
    assert!(cx.debug_bounds("link-elsewhere").is_some());
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(6001));
    cx.run_until_parked();
    tree(cx);
    assert!(cx.debug_bounds("link-elsewhere").is_none());
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("other".into()));
    open(cx);
    assert_eq!(copied(cx), COMMAND);
    assert_eq!(cx.opened_url(), None);

    show(Machine::away("forge"), "https://two.example");
    cx.run_until_parked();
    tree(cx);
    open(cx);
    assert_eq!(cx.opened_url().as_deref(), Some("https://two.example"));
    show(Machine::default(), LOCAL);
    cx.run_until_parked();
    tree(cx);
    let at = link(cx);
    cx.simulate_click(at, Default::default());
    assert_eq!(cx.opened_url().as_deref(), Some(LOCAL));
    forget_opened(cx);
    open(cx);
    assert_eq!(cx.opened_url().as_deref(), Some(LOCAL));

    show(Machine::away("forge"), "mailto:me@example.com");
    cx.run_until_parked();
    tree(cx);
    let at = link(cx);
    cx.simulate_click(at, Default::default());
    assert_eq!(copied(cx), "mailto:me@example.com");

    show(Machine::away("forge"), LOCAL);
    sender.send_modify(|view| {
        view.status = State::Error("Not connected to forge.\n\nssh: no".into())
    });
    cx.run_until_parked();
    tree(cx);
    assert!(cx.debug_bounds("machine").is_some() && cx.debug_bounds("retry").is_none());
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(1001));
    cx.run_until_parked();
    tree(cx);
    assert!(cx.debug_bounds("lost-card").is_some());
}

#[gpui::test]
fn find_disables_empty_navigation_and_reveals_matches_after_resize_and_refresh(
    cx: &mut TestAppContext,
) {
    use gpui::{px, size};
    let (root, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    let origin = root.read_with(cx, |w, _| w.address());
    let content = |suffix: &str| {
        sender.send_modify(|view| {
            let doc = Arc::make_mut(view.documents.get_mut("plan").unwrap());
            doc.text = format!(
                "# Receipt\n{}Second receipt\n{}\n{}",
                "intermediate\n".repeat(300),
                suffix,
                "after\n".repeat(300)
            );
        })
    };
    content("");
    cx.run_until_parked();
    cx.simulate_keystrokes(FIND);
    let status = |cx: &mut VisualTestContext| {
        accessible(&tree(cx), "Status", "Find matches")["value"].clone()
    };
    for query in ["", "nothing"] {
        if !query.is_empty() {
            cx.simulate_input(query);
            assert_eq!(status(cx), "No matches");
        }
        let t = tree(cx);
        for name in ["Previous match", "Next match"] {
            let action = accessible(&t, "Button", name);
            assert_eq!(action["description"], "Unavailable");
            assert!(action["on_action"].is_null());
        }
    }
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-a"
    } else {
        "ctrl-a"
    });
    cx.simulate_input("receipt");
    assert_eq!(status(cx), "1 of 2");
    cx.simulate_keystrokes("shift-enter");
    assert_eq!(status(cx), "2 of 2");
    accessible(&tree(cx), "Paragraph", "Second receipt");
    content("third receipt");
    cx.simulate_resize(size(px(520.), px(680.)));
    cx.run_until_parked();
    assert_eq!(status(cx), "2 of 3");
    accessible(&tree(cx), "Paragraph", "Second receipt");
    click(cx, "next");
    assert_eq!(status(cx), "3 of 3");
    accessible(&tree(cx), "Paragraph", "third receipt");
    cx.simulate_keystrokes("enter");
    assert_eq!(status(cx), "1 of 3");
    accessible(&tree(cx), "Heading", "Receipt");
    cx.simulate_keystrokes("escape");
    assert_eq!(root.read_with(cx, |w, _| w.address()), origin);
}

#[gpui::test]
fn find_reveals_hidden_patch_metadata_without_losing_the_readers_view_choice(
    cx: &mut TestAppContext,
) {
    let (_root, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    let text = "diff --git a/a b/a\nindex abc..def\n@@ -1 +1 @@\n-old\n+new";
    sender.send_modify(|view| {
        let doc = Arc::make_mut(view.documents.get_mut("plan").unwrap());
        doc.format = "diff".into();
        doc.text = text.into();
    });
    cx.run_until_parked();
    tree(cx);
    assert!(cx.debug_bounds("document-plan-1").is_none());
    cx.simulate_keystrokes(FIND);
    cx.simulate_input("abc");
    accessible(&tree(cx), "Paragraph", "index abc..def");
    accessible(&tree(cx), "Paragraph", "a");
    cx.simulate_keystrokes("escape");
    tree(cx);
    assert!(cx.debug_bounds("document-plan-1").is_none());
    click(cx, "plain-document");
    cx.simulate_keystrokes(FIND);
    cx.simulate_input("new");
    cx.simulate_keystrokes("escape");
    accessible(&tree(cx), "Paragraph", "index abc..def");
    context(cx, "document-source-plan");
    tree(cx);
    click(cx, "copy-document");
    assert_eq!(
        cx.read_from_clipboard().unwrap().text().as_deref(),
        Some(text)
    );
}

#[gpui::test]
fn searching_marked_markdown_can_reveal_heading_syntax_without_clearing_the_agent_mark(
    cx: &mut TestAppContext,
) {
    let (_root, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    sender.send_modify(|view| {
        let doc = Arc::make_mut(view.documents.get_mut("plan").unwrap());
        doc.line = 1;
        doc.text = "# Ångström `Å`".into();
    });
    cx.run_until_parked();
    cx.simulate_keystrokes(FIND);
    cx.simulate_input("# Å");
    let t = tree(cx);
    assert_eq!(accessible(&t, "Status", "Find matches")["value"], "1 of 1");
    assert_eq!(
        accessible(&t, "Heading", "# Ångström `Å`")["description"],
        "Agent pointed here"
    );
    cx.simulate_keystrokes("escape");
    assert_eq!(
        accessible(&tree(cx), "Heading", "Ångström Å")["description"],
        "Agent pointed here"
    );
}

#[cfg(target_os = "linux")]
#[gpui::test]
fn main_menu_switch_matches_the_shortcut_and_escape_restores_the_invoking_key(
    cx: &mut TestAppContext,
) {
    let (root, _sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    tree(cx);
    click(cx, "app");
    assert_eq!(
        accessible(&tree(cx), "Button", "Main menu")["expanded"],
        true
    );
    click(cx, "switch-menu");
    let switcher = root.read_with(cx, |w, _| w.address().destination);
    assert_eq!(switcher, Destination::Search(None));
    cx.simulate_keystrokes("escape");
    cx.simulate_keystrokes(SWITCH);
    assert_eq!(root.read_with(cx, |w, _| w.address().destination), switcher);
    cx.simulate_keystrokes("escape f6");
    tab_to(cx, "Main menu");
    press(cx, "enter");
    cx.simulate_keystrokes("f");
    assert_eq!(focused(cx), "Full screen");
    cx.simulate_keystrokes("up");
    assert_eq!(focused(cx), "Settings…");
    cx.simulate_keystrokes("escape");
    assert_eq!(focused(cx), "Main menu");
    cx.simulate_keystrokes("ctrl-k");
    assert_eq!(root.read_with(cx, |w, _| w.address().destination), switcher);
}

#[gpui::test]
fn native_edit_actions_follow_the_field_and_never_paste_into_an_idle_terminal(
    cx: &mut TestAppContext,
) {
    use qrouton_window::platform;
    let (root, sender, cx) = setup(cx);
    cx.update(|window, cx| {
        platform::install_menus(cx);
        window.refresh();
    });
    cx.run_until_parked();
    cx.update(|window, cx| {
        assert!(window.is_action_available(&platform::Settings, cx));
        assert!(window.is_action_available(&platform::NewSession, cx));
    });
    cx.dispatch_action(platform::Find);
    cx.simulate_keystrokes("o l d");
    assert_eq!(root.read_with(cx, |w, _| w.query().to_owned()), "old");
    cx.dispatch_action(platform::SelectAll);
    cx.update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string("new".into())));
    cx.dispatch_action(platform::Paste);
    assert_eq!(root.read_with(cx, |w, _| w.query().to_owned()), "new");
    cx.dispatch_action(platform::Undo);
    assert_eq!(root.read_with(cx, |w, _| w.query().to_owned()), "old");
    let center = cx.debug_bounds("search").unwrap().center();
    cx.simulate_mouse_down(center, gpui::MouseButton::Right, Default::default());
    cx.simulate_mouse_up(center, gpui::MouseButton::Right, Default::default());
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-v"
    } else {
        "ctrl-v"
    });
    assert_eq!(root.read_with(cx, |w, _| w.query().to_owned()), "new");
    cx.dispatch_action(platform::Switch);
    cx.dispatch_action(platform::Paste);
    assert_eq!(root.read_with(cx, |w, _| w.query().to_owned()), "new");
    cx.update(|window, cx| {
        assert!(!window.is_action_available(&platform::Find, cx));
        assert!(!window.is_action_available(&platform::NewShell, cx));
    });
    cx.simulate_keystrokes("escape");
    sender.send_modify(|v| v.panes[0].target.generation = 0);
    cx.run_until_parked();
    cx.update(|window, cx| {
        assert!(!window.is_action_available(&platform::Copy, cx));
        assert!(!window.is_action_available(&platform::Paste, cx));
        assert!(window.is_action_available(&platform::CloseWindow, cx));
    });
    cx.dispatch_action(platform::Paste);
    cx.run_until_parked();
    assert!(cx.debug_bounds("workbench-notice").is_none());
}

#[gpui::test]
fn changing_ui_scale_reflows_the_workbench_and_keeps_find_clicks_at_the_caret(
    cx: &mut TestAppContext,
) {
    use gpui::{px, size};
    let (root, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    cx.simulate_resize(size(px(940.), px(800.)));
    cx.run_until_parked();
    cx.simulate_keystrokes(FIND);
    cx.simulate_keystrokes("a b c");
    tree(cx);
    assert!(cx.debug_bounds("divider").is_some());
    sender.send_modify(|view| view.ui_scale = Some(150));
    cx.run_until_parked();
    tree(cx);
    assert!(cx.debug_bounds("divider").is_none());
    let field = cx.debug_bounds("search").unwrap();
    let caret = cx.update(|window, cx| {
        root.update(cx, |w, cx| {
            w.bounds_for_range(1..1, field, window, cx)
                .unwrap()
                .center()
        })
    });
    assert!(field.contains(&caret));
    cx.simulate_keystrokes("f6");
    cx.simulate_click(caret, Default::default());
    cx.simulate_keystrokes("x");
    assert_eq!(root.read_with(cx, |w, _| w.query().to_owned()), "axbc");
    cx.simulate_keystrokes("escape");
    assert!(matches!(
        root.read_with(cx, |w, _| w.address().destination),
        Destination::Terminal(_)
    ));
}

#[gpui::test]
fn a_note_survives_failed_save_tab_closure_session_switch_and_reconnect_without_crossing_sessions(
    cx: &mut TestAppContext,
) {
    let (root, sender, cx) = setup(cx);
    cx.simulate_resize(gpui::size(gpui::px(1440.), gpui::px(900.)));
    cx.simulate_accessibility_activation();
    let spec = Document {
        line: 5,
        format: "markdown".into(),
        kind: Some("SPEC".into()),
        source: "thoughts/shared/specs/S1.md".into(),
        text: "## Open questions\n\n### Q1 — Key?\n\nAnswer:\n".into(),
        hash: "same".into(),
        ..Default::default()
    };
    let open = |view: &mut View| {
        view.surfaces.tabs = vec![Tab {
            id: "plan".into(),
            kind: "document".into(),
            label: "Spec".into(),
            ..Default::default()
        }];
        view.documents.insert("plan".into(), spec.clone().into());
    };
    sender.send_modify(open);
    cx.run_until_parked();
    click(cx, "review-note");
    cx.simulate_keystrokes("n o t e");
    assert_eq!(root.read_with(cx, |w, _| w.query().to_owned()), "note");
    assert!(cx.debug_bounds("save-review").is_none());
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    accessible(&tree(cx), "Button", "Try again");
    sender.send_modify(|view| {
        view.documents.clear();
        view.surfaces.tabs.clear();
    });
    cx.run_until_parked();
    sender.send_modify(|view| {
        view.chrome.slug = "second".into();
        open(view);
    });
    cx.run_until_parked();
    click(cx, "review-note");
    assert_eq!(root.read_with(cx, |w, _| w.query().to_owned()), "");
    // An untouched field cannot splice its old text into a fresher answer.
    sender.send_modify(|view| {
        let changed = Arc::make_mut(view.documents.get_mut("plan").unwrap());
        changed.hash = "remote".into();
        changed.text = changed.text.replace("Answer:", "Answer: Changed");
    });
    cx.run_until_parked();
    assert!(!root.read_with(cx, |w, _| w.searching()));
    click(cx, "review-note");
    assert_eq!(root.read_with(cx, |w, _| w.query().to_owned()), "Changed");
    sender.send_modify(|view| {
        open(view);
        view.chrome.slug = "first".into();
        view.epoch += 1;
    });
    cx.run_until_parked();
    click(cx, "review-note");
    assert_eq!(root.read_with(cx, |w, _| w.query().to_owned()), "note");
    sender.send_modify(|view| {
        let changed = Arc::make_mut(view.documents.get_mut("plan").unwrap());
        changed.hash = "new".into();
        changed.text = "## Decisions\n".into();
    });
    cx.run_until_parked();
    assert!(!root.read_with(cx, |w, _| w.searching()));
    assert!(cx.debug_bounds("reapply").is_none());
    click(cx, "copy-draft");
    assert_eq!(
        cx.read_from_clipboard().unwrap().text().as_deref(),
        Some("note")
    );
    click(cx, "discard-draft");
    assert!(cx.debug_bounds("copy-draft").is_none());
}

fn observe(sender: &Views) {
    let mut provider = Terminal::new("provider".into(), "one".into(), Size::default());
    provider.output(&qrouton_rpc::v1::TerminalOutput {
        terminal_id: "provider".into(),
        lifetime: "one".into(),
        data: b"ready".to_vec(),
        replay: true,
        ..Default::default()
    });
    sender.send_modify(|view| {
        view.panes[0] = provider.pane;
    });
}

#[gpui::test]
fn only_a_plain_release_on_the_same_ordinary_observer_requests_control(cx: &mut TestAppContext) {
    use gpui::{Modifiers, MouseButton::Left, point, px};
    let (_root, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    observe(&sender);
    cx.run_until_parked();
    tree(cx);
    let at = cx.debug_bounds("grid-provider").unwrap().center();
    let far = at + point(px(30.), px(0.));
    cx.simulate_click(
        at,
        Modifiers {
            shift: true,
            ..Default::default()
        },
    );
    cx.simulate_mouse_down(at, Left, Default::default());
    cx.simulate_mouse_move(far, Some(Left), Default::default());
    cx.simulate_mouse_up(far, Left, Default::default());
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-c"
    } else {
        "ctrl-shift-c"
    });
    cx.simulate_event(gpui::ScrollEvent {
        position: at,
        delta: gpui::ScrollDelta::Lines(point(0., 1.)),
        ..Default::default()
    });
    cx.simulate_mouse_down(at, Left, Default::default());
    sender.send_modify(|view| view.panes[0].target.revision += 1);
    cx.run_until_parked();
    tree(cx);
    cx.simulate_mouse_up(at, Left, Default::default());
    cx.simulate_mouse_down(at, Left, Default::default());
    tree(cx);
    // The test window has a closed command queue, so dispatch shows a notice.
    assert!(cx.debug_bounds("workbench-notice").is_none());
    cx.simulate_mouse_up(at, Left, Default::default());
    tree(cx);
    assert!(cx.debug_bounds("workbench-notice").is_some());
}

// Catches a grid that ignores the click count, or a second click that takes control again.
#[gpui::test]
fn a_second_click_selects_a_word_and_does_not_ask_for_control(cx: &mut TestAppContext) {
    use gpui::{MouseButton::Left, point, px};
    let (_root, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    observe(&sender);
    cx.run_until_parked();
    tree(cx);
    let at = cx.debug_bounds("grid-provider").unwrap().origin + point(px(20.), px(9.));
    cx.simulate_event(gpui::MouseDownEvent {
        position: at,
        button: Left,
        click_count: 2,
        ..Default::default()
    });
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-c"
    } else {
        "ctrl-shift-c"
    });
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied.as_deref(), Some("ready"));
    // New output can clear the selection before the button comes up.
    let screen = sender.0.borrow().panes[0].screen.clone();
    screen.lock().unwrap().term.selection = None;
    cx.simulate_mouse_up(at, Left, Default::default());
    tree(cx);
    // The test window has a closed command queue, so asking for control shows a notice.
    assert!(cx.debug_bounds("workbench-notice").is_none());
}

#[gpui::test]
fn ordinary_observer_accepts_ime_commit_but_cancels_preedit_on_transfer(cx: &mut TestAppContext) {
    use qrouton_window::platform;
    let (root, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    cx.update(|_, cx| platform::install_menus(cx));
    observe(&sender);
    cx.run_until_parked();
    tree(cx);
    cx.update(|window, cx| {
        assert!(window.is_action_available(&platform::Paste, cx));
    });
    cx.simulate_keystrokes(FIND);
    cx.simulate_keystrokes("a escape");
    let mark = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            root.update(cx, |w, cx| {
                w.replace_and_mark_text_in_range(None, "か", None, window, cx);
                assert!(w.marked_text_range(window, cx).is_some());
            })
        })
    };
    let commit = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            root.update(cx, |w, cx| w.replace_text_in_range(None, "仮", window, cx))
        })
    };
    mark(cx);
    sender.send_modify(|view| view.panes[0].target.revision += 1);
    cx.run_until_parked();
    commit(cx);
    mark(cx);
    let mut own = Terminal::new("provider".into(), "one".into(), Size::default());
    own.pane.target.revision = 1;
    own.acquired(qrouton_rpc::v1::AcquireControlResponse {
        generation: 2,
        revision: 2,
    });
    sender.send_modify(|view| view.panes[0] = own.pane);
    cx.run_until_parked();
    tree(cx);
    assert!(cx.debug_bounds("workbench-notice").is_none());
    commit(cx);
    tree(cx);
    assert!(cx.debug_bounds("workbench-notice").is_some());
}

fn review_spec<'a>(
    cx: &'a mut TestAppContext,
    answer: &str,
) -> (Entity<Workbench>, Views, &'a mut VisualTestContext) {
    let (root, sender, cx) = setup(cx);
    cx.simulate_resize(gpui::size(gpui::px(1440.), gpui::px(900.)));
    cx.simulate_accessibility_activation();
    observe(&sender);
    sender.send_modify(|view| {
        let doc = Arc::make_mut(view.documents.get_mut("plan").unwrap());
        doc.kind = Some("SPEC".into());
        doc.source = "thoughts/shared/specs/S1.md".into();
        doc.hash = "base".into();
        doc.text = format!(
            "## Open questions\n\n### Q1 — Key?\n\n- A. First\n- B. Second\n\nAnswer: {answer}\n"
        );
    });
    cx.run_until_parked();
    tree(cx);
    click(cx, "chapter-0");
    (root, sender, cx)
}

#[gpui::test]
fn send_enter_cancels_even_on_send_and_changed_provider_invalidates_held_space(
    cx: &mut TestAppContext,
) {
    let (root, sender, cx) = review_spec(cx, "A");
    cx.simulate_keystrokes("f6");
    tab_to(cx, "Send answers");
    press(cx, "space");
    assert_eq!(focused(cx), "Cancel");
    let prompt = tree(cx);
    let dialog = accessible(&prompt, "AlertDialog", "Send and press Enter?");
    assert!(
        dialog["description"]
            .as_str()
            .unwrap()
            .contains("unfinished input")
    );
    // Sending loses nothing, so its key is the main one and comes last.
    let (keep, send) = (cx.debug_bounds("keep"), cx.debug_bounds("confirm-send"));
    assert!(keep.unwrap().right() < send.unwrap().left());
    cx.simulate_keystrokes("tab");
    assert_eq!(focused(cx), "Send");
    press(cx, "enter");
    assert_eq!(focused(cx), "Send answers");
    press(cx, "space");
    assert_eq!(focused(cx), "Cancel");
    cx.simulate_keystrokes("tab space");
    sender.send_modify(|view| view.panes[0].target.lifetime = "replacement".into());
    cx.run_until_parked();
    tree(cx);
    assert!(cx.debug_bounds("confirm-send").is_none());
    cx.simulate_event(gpui::KeyUpEvent {
        keystroke: Keystroke::parse("space").unwrap(),
    });
    assert_ne!(
        root.read_with(cx, |w, _| w.address().destination),
        Destination::Blocked
    );
    cx.run_until_parked();
    accessible(&tree(cx), "Status", "Not sent");
    click(cx, "send-review");
    assert_eq!(focused(cx), "Cancel");
    press(cx, "escape");
    assert!(cx.debug_bounds("confirm-send").is_none());
}

#[gpui::test]
fn close_and_quit_keep_drafts_and_isolate_the_note_and_switcher(cx: &mut TestAppContext) {
    let (root, _, cx) = review_spec(cx, "");
    click(cx, "review-note");
    cx.simulate_keystrokes("a");
    assert!(!cx.simulate_close());
    assert_eq!(focused(cx), "Keep editing");
    cx.update(|window, cx| {
        root.update(cx, |w, cx| {
            w.replace_text_in_range(None, "leaked", window, cx)
        })
    });
    cx.simulate_keystrokes("tab");
    assert_eq!(focused(cx), "Discard and close");
    press(cx, "enter");
    assert_eq!(root.read_with(cx, |w, _| w.query().to_owned()), "a");
    let quit = if cfg!(target_os = "macos") {
        "cmd-q"
    } else {
        "ctrl-q"
    };
    cx.simulate_keystrokes("f6");
    tab_to(cx, "Spec");
    cx.simulate_keystrokes(quit);
    assert_eq!(focused(cx), "Keep editing");
    press(cx, "escape");
    assert_eq!(focused(cx), "Spec");
    press(cx, "escape");
    cx.simulate_keystrokes(SWITCH);
    cx.simulate_keystrokes("s");
    cx.simulate_keystrokes(quit);
    assert_eq!(focused(cx), "Keep editing");
    cx.simulate_keystrokes("tab");
    assert_eq!(focused(cx), "Discard and quit");
    press(cx, "enter");
    assert_eq!(root.read_with(cx, |w, _| w.query().to_owned()), "s");
    cx.simulate_keystrokes("escape");
    click(cx, "review-note");
    assert_eq!(root.read_with(cx, |w, _| w.query().to_owned()), "a");
}

#[gpui::test]
fn scrolled_note_keeps_utf16_selection_and_ime_on_the_painted_rows(cx: &mut TestAppContext) {
    let (root, _, cx) = review_spec(cx, "");
    click(cx, "review-note");
    root.update(cx, |w, cx| {
        w.paste_text(&w.address(), "old\r\n😀abc\nxyz", cx)
    });
    tree(cx);
    let frame = cx.debug_bounds("review-field").unwrap();
    let (first, last) = cx.update(|window, cx| {
        root.update(cx, |w, cx| {
            let first = w
                .bounds_for_range(6..6, frame, window, cx)
                .unwrap()
                .center();
            let last = w
                .bounds_for_range(12..12, frame, window, cx)
                .unwrap()
                .center();
            assert_eq!(w.character_index_for_point(first, window, cx), Some(6));
            assert_eq!(w.character_index_for_point(last, window, cx), Some(12));
            (first, last)
        })
    });
    assert!(frame.contains(&first) && frame.contains(&last) && first.y < last.y);
    cx.simulate_mouse_down(first, gpui::MouseButton::Left, Default::default());
    cx.simulate_mouse_move(last, Some(gpui::MouseButton::Left), Default::default());
    cx.simulate_mouse_up(last, gpui::MouseButton::Left, Default::default());
    cx.update(|window, cx| {
        root.update(cx, |w, cx| {
            assert_eq!(
                w.selected_text_range(false, window, cx).unwrap().range,
                6..12
            );
            w.replace_and_mark_text_in_range(None, "日\n本", Some(3..3), window, cx);
            assert_eq!(w.marked_text_range(window, cx), Some(6..9));
            w.replace_text_in_range(None, "あ\nい", window, cx);
        })
    });
    assert_eq!(
        root.read_with(cx, |w, _| w.query().to_owned()),
        "old\n😀あ\nいz"
    );
    tree(cx);
    cx.simulate_keystrokes("up home x");
    assert_eq!(
        root.read_with(cx, |w, _| w.query().to_owned()),
        "old\nx😀あ\nいz"
    );
}

#[gpui::test]
fn background_close_targets_the_running_job_without_selecting_it(cx: &mut TestAppContext) {
    let (root, sender, cx) = running_job(cx);
    sender.send_modify(|view| view.surfaces.selected = "plan".into());
    cx.run_until_parked();
    accessible(&tree(cx), "Button", "Close Tests");
    let origin = root.read_with(cx, |w, _| w.address());
    click(cx, "close-job");
    accessible(&tree(cx), "AlertDialog", "Stop and close Tests?");
    press(cx, "escape");
    assert_eq!(root.read_with(cx, |w, _| w.address()), origin);
    assert_eq!(accessible(&tree(cx), "Tab", "Plan")["selected"], true);
}

#[gpui::test]
fn keyboard_view_switch_keeps_selected_view_and_follow_dimensions_with_reduced_motion(
    cx: &mut TestAppContext,
) {
    let (_, sender, cx) = review_spec(cx, "");
    cx.update(|_, cx| cx.set_reduce_motion(true));
    assert_eq!(accessible(&tree(cx), "Tab", "Spec")["selected"], true);
    cx.simulate_keystrokes("f6");
    tab_to(cx, "Spec");
    cx.simulate_keystrokes("right");
    assert_eq!(focused(cx), "Document");
    press(cx, "space");
    assert_eq!(accessible(&tree(cx), "Tab", "Document")["selected"], true);
    click(cx, "plain-document");
    assert_eq!(accessible(&tree(cx), "Tab", "Document")["selected"], true);
    click(cx, "structured-document");
    assert_eq!(accessible(&tree(cx), "Tab", "Spec")["selected"], true);
    sender.send_modify(|view| {
        let doc = Arc::make_mut(view.documents.get_mut("plan").unwrap());
        doc.kind = Some("PLAN".into());
        doc.hash = "plan".into();
        doc.text = "## Phase 1 — Setup\n\n- [ ] Test\n".into();
    });
    cx.run_until_parked();
    tree(cx);
    assert_eq!(
        accessible(&tree(cx), "CheckBox", "Follow")["toggled"],
        "False"
    );
    let before = cx.debug_bounds("follow").unwrap();
    click(cx, "follow");
    assert_eq!(
        accessible(&tree(cx), "CheckBox", "Follow")["toggled"],
        "True"
    );
    assert_eq!(cx.debug_bounds("follow").unwrap(), before);
}

#[gpui::test]
fn copy_path_code_and_a_dragged_unicode_selection_keep_distinct_source_bytes(
    cx: &mut TestAppContext,
) {
    use gpui::{MouseButton, point, px};
    let (_root, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    sender.send_modify(|view| {
        let doc = Arc::make_mut(view.documents.get_mut("plan").unwrap());
        doc.source = "notes/α.md".into();
        doc.text = "**Å &amp; β**\r\n\r\n```rs\r\nlet a = \"β\";\r\n  a\r\n```".into();
    });
    cx.run_until_parked();
    accessible(&tree(cx), "Paragraph", "Å & β");
    let line = cx.debug_bounds("document-plan-0").unwrap();
    let left = point(line.left() + px(44.5), line.center().y);
    let right = point(line.right() - px(50.), line.center().y);
    cx.simulate_mouse_down(left, MouseButton::Left, Default::default());
    cx.simulate_mouse_move(right, Some(MouseButton::Left), Default::default());
    cx.simulate_mouse_up(right, MouseButton::Left, Default::default());
    for (key, expected) in [
        ("selection", "Å &amp; β"),
        ("copy-path-plan", "notes/α.md"),
        ("copy-code-2", "let a = \"β\";\r\n  a\r\n"),
        (
            "copy-document",
            "**Å &amp; β**\r\n\r\n```rs\r\nlet a = \"β\";\r\n  a\r\n```",
        ),
    ] {
        tree(cx);
        match key {
            "selection" => cx.simulate_keystrokes(if cfg!(target_os = "macos") {
                "cmd-c"
            } else {
                "ctrl-c"
            }),
            "copy-document" => {
                context(cx, "document-source-plan");
                tree(cx);
                click(cx, key);
            }
            _ => click(cx, key),
        }
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().as_deref(),
            Some(expected),
            "{key}"
        );
    }
}

#[gpui::test]
fn find_expands_the_matching_file_and_folds_preserve_the_raw_crlf_patch(cx: &mut TestAppContext) {
    let (_root, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    let text = "diff --git a/a b/a\r\nnew file mode 100644\r\n@@ -0,0 +1 @@\r\n+added Å\r\ndiff --git a/b b/b\r\ndeleted file mode 100644\r\n@@ -4 +0,0 @@\r\n-deleted β Å\r\n";
    sender.send_modify(|view| {
        let doc = Arc::make_mut(view.documents.get_mut("plan").unwrap());
        doc.format = "diff".into();
        doc.text = text.into();
    });
    cx.run_until_parked();
    tree(cx);
    click(cx, "collapse-files");
    let t = tree(cx);
    assert_eq!(accessible(&t, "Button", "Expand a")["expanded"], false);
    assert!(cx.debug_bounds("document-plan-3").is_none());
    cx.simulate_keystrokes(FIND);
    cx.simulate_input("Å");
    let t = tree(cx);
    accessible(&t, "Paragraph", "+added Å");
    assert_eq!(accessible(&t, "Button", "Expand b")["expanded"], false);
    assert!(cx.debug_bounds("document-plan-7").is_none());
    cx.simulate_keystrokes("escape");
    tree(cx);
    click(cx, "collapse-files");
    cx.simulate_keystrokes(FIND);
    cx.simulate_input("β");
    let t = tree(cx);
    accessible(&t, "Paragraph", "-deleted β Å");
    assert_eq!(accessible(&t, "Button", "Collapse b")["expanded"], true);
    assert!(cx.debug_bounds("document-plan-3").is_none());
    cx.simulate_keystrokes("escape");
    tree(cx);
    click(cx, "file-4");
    tree(cx);
    assert!(cx.debug_bounds("document-plan-7").is_none());
    click(cx, "expand-files");
    accessible(&tree(cx), "Paragraph", "+added Å");
    context(cx, "document-source-plan");
    tree(cx);
    click(cx, "copy-document");
    assert_eq!(
        cx.read_from_clipboard().unwrap().text().as_deref(),
        Some(text)
    );
}

#[gpui::test]
fn audit_finding_values_render_markdown_and_keep_review_actions(cx: &mut TestAppContext) {
    use gpui::{point, px, size};
    let (_, sender, cx) = setup(cx);
    cx.simulate_resize(size(px(1440.), px(900.)));
    cx.simulate_accessibility_activation();
    sender.send_modify(|v| {
        Arc::make_mut(v.documents.get_mut("plan").unwrap()).tells = vec!["Duplicates".into()]
    });
    let url = "https://html.spec.whatwg.org/multipage/canvas.html#dom-context-2d-ispointinpath-dev";
    let evidence = format!("Evidence: [HTML Standard]({url}) defines `evenodd`.");
    let audit = format!(
        "# Review\n## Duplicates\n### F1 — Other\nImpact: low\nTriage:\n\
         ### F4 — Hit testing\nImpact: high\nLocations: `map.js:160`\n{evidence}\n\
         More **evidence**.\nVerdict: **Fails** step 2.\nProposed fix: Use `Path2D`.\n\
         Source: *Canvas* API\nTriage:"
    );
    show_structured(&sender, cx, "AUDIT", &audit);
    click(cx, "finding-0");
    let detail = tree(cx);
    let rendered = "HTML Standard defines evenodd.";
    for label in [rendered, "More evidence.", "Use Path2D."] {
        accessible(&detail, "Paragraph", label);
    }
    for hidden in ["document-plan-10", "document-plan-12"] {
        assert!(cx.debug_bounds(hidden).is_none());
    }
    let line = cx.debug_bounds("document-plan-8").unwrap();
    cx.simulate_click(
        point(line.left() + px(8.), line.center().y),
        Default::default(),
    );
    assert_eq!(cx.opened_url().as_deref(), Some(url));
    accessible(&detail, "Button", "Open map.js:160");
    click(cx, "why-finding");
    let detail = tree(cx);
    accessible(&detail, "Button", "Hide details");
    for label in ["Fails step 2.", "Canvas API"] {
        accessible(&detail, "Paragraph", label);
    }

    for (query, expected) in [
        ("evenodd", rendered.to_owned()),
        ("ispointinpath", evidence),
    ] {
        cx.simulate_keystrokes(FIND);
        cx.simulate_input(query);
        let found = tree(cx);
        assert_eq!(
            accessible(&found, "Status", "Find matches")["value"],
            "1 of 1"
        );
        accessible(&found, "Paragraph", &expected);
        cx.simulate_keystrokes("escape");
        let restored = tree(cx);
        accessible(&restored, "Paragraph", rendered);
        assert_eq!(accessible(&restored, "Button", "4")["selected"], true);
    }
}

#[gpui::test]
fn the_audit_opens_ranked_with_every_number_and_keyboard_triage_uses_the_original_finding(
    cx: &mut TestAppContext,
) {
    let (_root, sender, cx) = review_spec(cx, "");
    let mut audit = String::from("# Review\n## Duplicated\n");
    for i in 1..=10 {
        let rank = if i == 10 { "high" } else { "low" };
        audit.push_str(&format!(
            "### F{i} — Issue {i}\nImpact: {rank}\nTriage:\n\n"
        ));
    }
    sender.send_modify(|v| {
        let doc = Arc::make_mut(v.documents.get_mut("plan").unwrap());
        doc.kind = Some("AUDIT".into());
        doc.tells = vec!["Duplicated".into()];
        doc.hash = "audit".into();
        doc.text = audit.clone();
    });
    cx.run_until_parked();
    let list = tree(cx);
    accessible(&list, "Button", "F10    Issue 10");
    accessible(&list, "Button", "10");
    accessible(&list, "Status", "Nothing accepted yet");
    cx.simulate_keystrokes("f6");
    tab_to(cx, "10");
    press(cx, "space");
    let detail = tree(cx);
    assert_eq!(accessible(&detail, "Button", "10")["selected"], true);
    accessible(&detail, "Button", "1");
    cx.simulate_keystrokes("f6");
    tab_to(cx, "Accept");
    press(cx, "space");
    cx.run_until_parked();
    accessible(&tree(cx), "Button", "Save again");
    sender.send_modify(|v| {
        let doc = Arc::make_mut(v.documents.get_mut("plan").unwrap());
        doc.hash = "changed".into();
        doc.text = audit.split("### F10").next().unwrap().into();
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("reapply").is_none());
    click(cx, "copy-draft");
    assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), "Accept");
}

#[gpui::test]
fn audit_jump_skips_saved_findings_and_returns_focus_to_the_same_key_after_reranking(
    cx: &mut TestAppContext,
) {
    let (_, sender, cx) = review_spec(cx, "");
    sender.send_modify(|v| {
        Arc::make_mut(v.documents.get_mut("plan").unwrap()).tells = vec!["Duplicates".into()]
    });
    let mut audit =
        String::from("# Review\n## Duplicates\n### F9 — Fixed\nImpact: high\nTriage: accept\n");
    for i in 10..36 {
        audit.push_str(&format!(
            "### F{i} — Other\nImpact: medium\nTriage: defer\n"
        ));
    }
    let source = format!("{audit}### F37 — Last\nImpact: high\nTriage:\n");
    show_structured(&sender, cx, "AUDIT", &source);
    accessible(&tree(cx), "Status", "1 accepted, 1 to decide");
    cx.simulate_keystrokes("f6");
    tab_to(cx, "High impact · 1 to decide");
    press(cx, "space");
    assert_eq!(focused(cx), "37");
    show_structured(
        &sender,
        cx,
        "AUDIT",
        &source.replace("Last\nImpact: high", "Last\nImpact: low"),
    );
    assert_eq!(accessible(&tree(cx), "Button", "37")["selected"], true);
    click(cx, "review-index");
    assert_eq!(focused(cx), "F37    Last");
    press(cx, "space");
    show_structured(&sender, cx, "AUDIT", &audit);
    accessible(&tree(cx), "Button", "F9    Fixed");
    cx.simulate_keystrokes("f6");
    tab_to(cx, "High impact · Decided");
    press(cx, "space");
    assert_eq!(focused(cx), "9");
}

const SCREENS: &str = "# Screens\n## Summary\nCompared.\n## Menus\n### F1 — Low menu\nImpact: low\nTriage: reject\n\
### F2 — High menu\nImpact: high\nExpected: a blue key\nTriage:\n\
## Empty\nNone.\n## Settings\n### F3 — First setting\nTriage:\n### F3 — Second setting\nImpact: medium\nTriage: accept\n";

fn show_screens(sender: &Views, cx: &mut VisualTestContext) {
    sender.send_modify(|v| {
        let doc = Arc::make_mut(v.documents.get_mut("plan").unwrap());
        doc.tells = ["Menus", "Empty", "Settings"].map(Into::into).into();
        doc.fields = vec!["Expected".into()];
        doc.by_section = true;
    });
    show_structured(sender, cx, "AUDIT", SCREENS);
}

/// Catches section headings, counts or impact labels missing from a grouped audit's list.
#[gpui::test]
fn audit_sections_head_the_list_and_jump_to_their_first_undecided_finding(cx: &mut TestAppContext) {
    let (_, sender, cx) = review_spec(cx, "");
    show_screens(&sender, cx);
    let list = tree(cx);
    accessible(&list, "Button", "Menus · 1 to decide");
    accessible(&list, "Button", "Settings · 1 to decide");
    assert!(!list.to_string().contains("Empty ·"));
    for (row, description) in [
        ("F1    Low menu", "Low impact · Rejected"),
        ("F2    High menu", "High impact"),
        ("F3    Second setting", "Medium impact · Accepted"),
    ] {
        assert_eq!(accessible(&list, "Button", row)["description"], description);
    }
    assert!(accessible(&list, "Button", "F3    First setting")["description"].is_null());
    accessible(&list, "Status", "1 accepted, 2 to decide");
    cx.simulate_keystrokes("f6");
    tab_to(cx, "Settings · 1 to decide");
    press(cx, "space");
    let detail = tree(cx);
    accessible(&detail, "Status", "Settings · 2 of 2");
    accessible(&detail, "Label", "F3");
    let threes = detail["nodes"].as_object().unwrap().values();
    assert_eq!(threes.filter(|n| n["aria"]["label"] == "3").count(), 2);
}

/// Catches the impact label reaching audits whose groups already say it.
#[gpui::test]
fn audit_rows_show_no_impact_when_grouped_by_it(cx: &mut TestAppContext) {
    let (_, sender, cx) = review_spec(cx, "");
    show_screens(&sender, cx);
    sender.send_modify(|v| {
        Arc::make_mut(v.documents.get_mut("plan").unwrap()).by_section = false;
    });
    show_structured(
        &sender,
        cx,
        "AUDIT",
        &SCREENS.replace("Compared", "Checked"),
    );
    let list = tree(cx);
    accessible(&list, "Button", "High impact · 1 to decide");
    assert!(accessible(&list, "Button", "F2    High menu")["description"].is_null());
}

/// Catches navigation stopping at a section's edge, or a position counted across the whole audit.
#[gpui::test]
fn audit_navigation_counts_within_a_section_and_crosses_into_the_next(cx: &mut TestAppContext) {
    let (_, sender, cx) = review_spec(cx, "");
    show_screens(&sender, cx);
    click(cx, "finding-0");
    for place in [
        "Menus · 1 of 2 · High impact",
        "Menus · 2 of 2 · Low impact",
        "Settings · 1 of 2 · Medium impact",
        "Settings · 2 of 2",
        "Menus · 1 of 2 · High impact",
    ] {
        let detail = tree(cx);
        accessible(&detail, "Status", place);
        click(cx, "Next");
        cx.run_until_parked();
    }
}

/// Catches a declared field hidden with the reasons, or read as part of the field above it.
#[gpui::test]
fn audit_custom_fields_stay_visible_while_the_reasons_are_closed(cx: &mut TestAppContext) {
    let (_, sender, cx) = review_spec(cx, "");
    show_screens(&sender, cx);
    click(cx, "finding-0");
    tree(cx);
    assert!(cx.debug_bounds("why-finding").is_none());
    let sure = SCREENS.replace("Impact: high", "Confidence: low\nImpact: high");
    show_structured(&sender, cx, "AUDIT", &sure);
    let detail = tree(cx);
    accessible(&detail, "Paragraph", "a blue key");
    assert!(cx.debug_bounds("document-plan-8").is_none());
    click(cx, "why-finding");
    tree(cx);
    assert!(cx.debug_bounds("document-plan-8").is_some());
    assert!(cx.debug_bounds("document-plan-9").is_none());
}

// Catches a search, a pointed line or a copy that lands on the row the line has in the file.
#[gpui::test]
fn a_finding_reads_evidence_first_and_find_still_lands_on_its_line(cx: &mut TestAppContext) {
    let (_, sender, cx) = review_spec(cx, "");
    let proof: String = (1..=40).map(|n| format!("\nProof {n}.\n")).collect();
    let text = format!(
        "# Review\n## Tests\n### F1 — Retry\nTell: tests\nLocations: map.js:160\n\
         Evidence: It passes.\n{proof}Verdict: rot\n\nIt never fails.\nExpected: a failure\n\
         Proposed fix: Use a signature.\nBehaviour risk: safe\nImpact: high\nTriage:\n"
    );
    let line = |start: &str| text.lines().position(|l| l.starts_with(start)).unwrap();
    let send = |at: usize| {
        sender.send_modify(|v| {
            let doc = Arc::make_mut(v.documents.get_mut("plan").unwrap());
            doc.kind = Some("AUDIT".into());
            doc.tells = vec!["Tests".into()];
            doc.fields = vec!["Expected".into()];
            doc.hash = format!("audit {at}");
            doc.text = text.clone();
            doc.line = at as i32;
        });
    };
    let row = |n: usize| &*Box::leak(format!("document-plan-{n}").into_boxed_str());
    let shown = |cx: &mut VisualTestContext, id: &'static str| {
        tree(cx);
        tree(cx);
        let top = cx.debug_bounds("finding-index").unwrap().bottom();
        let bottom = cx.debug_bounds("review-note").unwrap().top();
        cx.debug_bounds(id)
            .is_some_and(|b| b.size.height > gpui::px(0.) && b.top() >= top && b.bottom() <= bottom)
    };
    send(0);
    cx.run_until_parked();
    click(cx, "finding-0");
    assert!(shown(cx, row(line("Evidence"))));
    assert!(!shown(cx, "location-0"));

    for (query, id) in [
        ("map.js", "location-0"),
        ("proof 40", row(line("Proof 40"))),
        ("a failure", row(line("Expected"))),
        ("never fails", row(line("It never"))),
    ] {
        search(cx, query);
        assert!(shown(cx, id), "{query}");
        press(cx, "escape");
    }
    click(cx, "review-index");
    let pointed = line("Expected");
    send(pointed + 1);
    cx.run_until_parked();
    assert!(shown(cx, row(pointed)));
    let above = cx.debug_bounds(row(line("Behaviour"))).unwrap();
    assert!(above.top() < cx.debug_bounds(row(pointed)).unwrap().top());

    let doc = sender.0.borrow().documents["plan"].clone();
    let mut reader = Reader::new(doc);
    let at = |word: &str| text.find(word).unwrap();
    // The reader moves up from the fix to the end of the evidence, which the file keeps apart.
    reader.at(at("a signature"), true);
    reader.at(at("40."), false);
    assert_eq!(
        reader.selected(),
        "40.\nLocations: map.js:160\nProposed fix: Use "
    );
    reader.select_all();
    assert_eq!(reader.selected(), text);
}

// Catches a broken or half-written audit that looks like a good result.
#[gpui::test]
fn an_audit_with_problems_never_says_nothing_to_fix(cx: &mut TestAppContext) {
    let (_, sender, cx) = review_spec(cx, "");
    let good = "# Review\n## Summary\n\nNo weak tests.\n\nMore.\n## Tests\nNone.\n";
    for (text, problem, clean) in [
        (good, None, true),
        (good, Some("No heading is called Tests."), false),
        ("# Review\n## Summary\n\n## Tests\n", None, false),
        ("# Review\n## Tests\nNone.\n", None, false),
    ] {
        sender.send_modify(|v| {
            let doc = Arc::make_mut(v.documents.get_mut("plan").unwrap());
            doc.problems = problem.into_iter().map(String::from).collect();
            doc.hash = format!("{clean} {}", text.len());
        });
        show_structured(&sender, cx, "AUDIT", text);
        let page = tree(cx).to_string();
        assert_eq!(cx.debug_bounds("nothing-to-fix").is_some(), clean, "{text}");
        if text == good {
            assert_eq!(page.contains("More."), !clean, "{problem:?}");
            assert!(page.contains("No weak tests."));
        }
    }
}

/// Catches the notice missing from a view, or taking the keyboard or the text's space.
#[gpui::test]
fn audit_problems_show_above_every_view_without_taking_the_keyboard(cx: &mut TestAppContext) {
    let (_, sender, cx) = review_spec(cx, "");
    let problems: Vec<String> = (0..40)
        .map(|n| format!("No heading is called \"Screen {n}\"."))
        .collect();
    let label = format!(
        "{} {}",
        qrouton_window::strings::AUDIT_PROBLEMS,
        problems.join(" ")
    );
    cx.simulate_keystrokes("f6");
    let before = focused(cx);
    sender.send_modify(|v| {
        Arc::make_mut(v.documents.get_mut("plan").unwrap()).problems = problems;
    });
    show_screens(&sender, cx);
    assert_eq!(focused(cx), before);
    let check = |cx: &mut VisualTestContext| {
        accessible(&tree(cx), "Alert", &label);
        let notice = cx.debug_bounds("audit-problems").unwrap();
        assert!(notice.size.height < gpui::px(200.));
    };
    check(cx);
    let notice = cx.debug_bounds("audit-problems").unwrap();
    let last = cx.debug_bounds("audit-problem-39").unwrap();
    assert!(last.top() > notice.bottom());
    cx.simulate_event(gpui::ScrollEvent {
        position: notice.center(),
        delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(-5000.))),
        ..Default::default()
    });
    tree(cx);
    assert!(cx.debug_bounds("audit-problem-39").unwrap().bottom() <= notice.bottom());
    click(cx, "finding-0");
    check(cx);
    accessible(&tree(cx), "Status", "Menus · 1 of 2 · High impact");
    click(cx, "plain-document");
    check(cx);
    accessible(&tree(cx), "Paragraph", "Compared.");
    for width in [900., 1440.] {
        cx.simulate_resize(gpui::size(gpui::px(width), gpui::px(900.)));
        check(cx);
        let notice = cx.debug_bounds("audit-problems").unwrap();
        assert!(cx.debug_bounds("document-plan-0").unwrap().top() >= notice.bottom());
    }
    click(cx, "structured-document");
    show_structured(&sender, cx, "AUDIT", "# Screens\n## Menus\nNone.\n");
    check(cx);
    accessible(&tree(cx), "Status", "No findings");
    sender.send_modify(|v| {
        Arc::make_mut(v.documents.get_mut("plan").unwrap())
            .problems
            .clear();
    });
    cx.run_until_parked();
    tree(cx);
    assert!(cx.debug_bounds("audit-problems").is_none());
}

#[gpui::test]
fn a_finished_group_can_reopen_its_last_nested_task_and_return_focus_to_the_group(
    cx: &mut TestAppContext,
) {
    let (_, sender, cx) = review_spec(cx, "");
    let list = "# Tasks\n## Prepare\n- [ ] Other\n\n## Ship\n- [-] Parent\n  - [x] Child\n    - Run: `make check`\n";
    sender.send_modify(|v| Arc::make_mut(v.documents.get_mut("plan").unwrap()).line = 5);
    show_structured(&sender, cx, "TODO", list);
    cx.simulate_keystrokes("f6");
    tab_to(cx, "Ship · Nothing left to do");
    press(cx, "space");
    assert_eq!(focused(cx), "Not needed · Parent");
    tab_to(cx, "Done · Child");
    press(cx, "space");
    accessible(&tree(cx), "Button", "Copy");
    cx.simulate_keystrokes("f6");
    tab_to(cx, "Done · Child");
    press(cx, "space");
    assert_eq!(focused(cx), "Ship · Nothing left to do");
    show_structured(&sender, cx, "TODO", &list.replace("[x]", "[ ]"));
    assert_eq!(focused(cx), "Ship · 1 left");
    press(cx, "space");
    assert_eq!(focused(cx), "Child");
    accessible(&tree(cx), "Status", "1 of 3 finished");
    show_structured(&sender, cx, "TODO", list);
    click(cx, "open");
    cx.run_until_parked();
    accessible(&tree(cx), "Button", "Reopen");
    accessible(&tree(cx), "Status", "Couldn’t save this");
    accessible(&tree(cx), "Button", "Save again");
    accessible(&tree(cx), "Status", "2 of 3 finished");
    accessible(&tree(cx), "Button", "Ship · Nothing left to do");
}

#[gpui::test]
fn unchanged_tasks_disable_send_and_a_failed_choice_keeps_the_saved_progress(
    cx: &mut TestAppContext,
) {
    let (_root, sender, cx) = review_spec(cx, "");
    sender.send_modify(|v| {
        let doc = Arc::make_mut(v.documents.get_mut("plan").unwrap());
        doc.kind = Some("TODO".into());
        doc.hash = "tasks".into();
        doc.text = "# Rollout\n## Ship\n- [ ] First\n  - Run: `make check`\n- [ ] Next\n".into();
    });
    cx.run_until_parked();
    let first = tree(cx);
    accessible(&first, "Status", "Nothing new to tell it");
    assert!(accessible(&first, "Button", "Tell the agent")["on_action"].is_null());
    click(cx, "done");
    cx.run_until_parked();
    let failed = tree(cx);
    accessible(&failed, "Status", "Couldn’t save this");
    accessible(&failed, "Status", "0 of 2 finished");
    accessible(&failed, "Button", "Done");
    accessible(&failed, "Button", "Not needed");
    assert!(accessible(&failed, "Button", "Tell the agent")["on_action"].is_null());
    click(cx, "save-review");
    cx.run_until_parked();
    accessible(&tree(cx), "Button", "Save again");
}

// Catches the box acting as the row, or losing the keyboard.
#[gpui::test]
fn space_on_a_todo_checkbox_ticks_it_without_opening_it(cx: &mut TestAppContext) {
    let (_root, sender, cx) = review_spec(cx, "");
    let list = "# Tasks\n- [ ] Open\n- [ ] Closed\n- [-] Skipped\n";
    show_structured(&sender, cx, "TODO", list);
    cx.simulate_keystrokes("f6");
    tab_to(cx, "Closed");
    let role = |cx: &mut VisualTestContext| {
        let t = tree(cx);
        t["nodes"][t["gpui_focus"].as_str().unwrap()]["aria"]["role"].clone()
    };
    assert_eq!(role(cx), "CheckBox");
    let first = tree(cx);
    assert_eq!(accessible(&first, "CheckBox", "Closed")["toggled"], "False");
    let skipped = accessible(&first, "CheckBox", "Skipped");
    assert_eq!(skipped["description"], "Not needed");
    press(cx, "space");
    cx.run_until_parked();
    let ticked = tree(cx);
    assert_eq!(accessible(&ticked, "Button", "Open")["selected"], true);
    let row = accessible(&ticked, "Button", "Closed");
    assert_eq!(row["selected"], false);
    assert_eq!(row["description"], "Not saved");
    assert_eq!(
        (focused(cx).as_str(), role(cx)),
        ("Closed", "CheckBox".into())
    );
    let target = cx.debug_bounds("tick-2").unwrap().size;
    assert!(target.width >= gpui::px(24.) && target.height >= gpui::px(24.));
}

// Catches a state made up for a pull request that GitHub has not described.
#[gpui::test]
fn an_unknown_pull_request_claims_no_state(cx: &mut TestAppContext) {
    let (_root, sender, cx) = review_spec(cx, "");
    let list = "- [ ] Mine\n- [ ] Known\n  - Where: Acme/web#12\n- [ ] Unknown\n  - Where: acme/web#13\n- [ ] Blank\n  - Where: acme/web#14\n";
    show_structured(&sender, cx, "TODO", list);
    let says = |cx: &mut VisualTestContext, title: &str| {
        accessible(&tree(cx), "Button", title)["description"].clone()
    };
    assert_eq!(says(cx, "Known"), "Acme/web#12");
    let known = |state: &str, number| GitHubPullRequest {
        repo: "acme/web".into(),
        number,
        state: state.into(),
        ..Default::default()
    };
    sender.send_modify(|v| {
        v.chrome.pull_requests = Some(PullRequestList {
            items: vec![known("merged", 12), known("", 14)],
            ..Default::default()
        });
    });
    cx.run_until_parked();
    assert_eq!(says(cx, "Known"), "Acme/web#12 · Merged");
    assert_eq!(says(cx, "Unknown"), "acme/web#13");
    assert_eq!(says(cx, "Blank"), "acme/web#14");
    // The open item's reference is a key of its own.
    click(cx, "review-line-3");
    assert!(says(cx, "Unknown").is_null());
    accessible(&tree(cx), "Button", "acme/web#13");
    click(cx, "task-pull");
    assert_eq!(
        cx.opened_url().unwrap(),
        "https://github.com/acme/web/pull/13"
    );
}

/// Types into Find, which the last keys must have left closed.
fn search(cx: &mut VisualTestContext, query: &str) {
    cx.simulate_keystrokes(FIND);
    cx.simulate_input(query);
    cx.run_until_parked();
}

// Catches a found to-do losing its keys, and a tick that lands on the item that was open.
#[gpui::test]
fn a_todo_found_by_a_search_can_be_ticked_and_opened(cx: &mut TestAppContext) {
    let (_root, sender, cx) = review_spec(cx, "");
    let list = "# Tasks\n## Ship\n- [ ] First\n- [ ] Second — for Priya\n  - Run: `make check`\n- [ ] Third\n";
    for (query, title) in [
        ("second", "Second"),
        ("priya", "Second"),
        ("make", "Second"),
    ] {
        show_structured(&sender, cx, "TODO", list);
        search(cx, query);
        let found = tree(cx);
        accessible(&found, "Button", "Ship · 3 left");
        assert_eq!(accessible(&found, "Button", title)["selected"], true);
        accessible(&found, "Button", "Not needed");
        accessible(&found, "Button", "Copy");
        assert!(cx.debug_bounds("document-plan-3").is_none(), "{query}");
        // The heading of a group keeps its count too.
        cx.simulate_keystrokes("escape");
    }
    search(cx, "third");
    click(cx, "tick-3");
    cx.run_until_parked();
    let ticked = tree(cx);
    let says = |title: &str| accessible(&ticked, "Button", title)["description"].to_string();
    assert!(says("Second").contains("Not saved"), "{}", says("Second"));
    assert!(!says("Third").contains("Not saved"));
    assert!(!says("First").contains("Not saved"));
    cx.simulate_keystrokes("escape");
    search(cx, "ship");
    accessible(&tree(cx), "Button", "Ship · 3 left");
    click(cx, "review-line-2");
    assert_eq!(accessible(&tree(cx), "Button", "First")["selected"], true);
}

// Catches a draft lost to Find, and letters typed there that answer a to-do or enter its note.
#[gpui::test]
fn opening_find_keeps_a_note_and_typing_there_answers_nothing(cx: &mut TestAppContext) {
    let (root, _sender, cx) = typing(cx, "for Priya");
    cx.simulate_keystrokes(FIND);
    cx.simulate_input("mine x");
    assert_eq!(note(&root, cx), "mine x");
    cx.simulate_keystrokes("space");
    cx.run_until_parked();
    let page = tree(cx);
    accessible(&page, "Status", "0 of 2 finished");
    assert_eq!(accessible(&page, "CheckBox", "Mine")["toggled"], "False");
    assert_eq!(accessible(&page, "CheckBox", "Theirs")["toggled"], "False");
    cx.simulate_keystrokes("escape");
    tree(cx);
    click(cx, "review-note");
    assert_eq!(note(&root, cx), "for Priya");
    assert!(cx.debug_bounds("workbench-notice").is_none());
}

// Catches sections left open behind a search, and one closed that someone had opened.
#[gpui::test]
fn find_opens_one_section_at_a_time(cx: &mut TestAppContext) {
    let (_, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    let text = "# Research\n## Summary\nAlways\n## Input\nsun\n## Output\nsecond\n## Rest\nsecond\n## Mine\nhand";
    show_structured(&sender, cx, "RESEARCH", text);
    click(cx, "section-4");
    let open = |cx: &mut VisualTestContext| {
        let page = tree(cx);
        ["Input", "Output", "Rest", "Mine"]
            .map(|title| accessible(&page, "Button", title)["expanded"] == true)
    };
    assert_eq!(open(cx), [false, false, false, true]);
    cx.simulate_keystrokes(FIND);
    cx.simulate_keystrokes("s");
    assert_eq!(open(cx), [false, false, false, true]);
    cx.simulate_keystrokes("enter enter enter");
    assert_eq!(open(cx), [true, false, false, true]);
    cx.simulate_keystrokes("e c");
    assert_eq!(open(cx), [false, true, false, true]);
    assert_eq!(
        accessible(&tree(cx), "Button", "Rest")["description"],
        "1 match"
    );
    cx.simulate_keystrokes("enter");
    assert_eq!(open(cx), [false, false, true, true]);
    cx.simulate_keystrokes("x");
    assert_eq!(open(cx), [false, false, false, true]);
    cx.simulate_keystrokes("backspace escape");
    assert_eq!(open(cx), [false, true, false, true]);
    // A title that matches is still the key that opens its section.
    search(cx, "rest");
    assert_eq!(open(cx), [false, true, true, true]);
}

// Catches the numbers scrolling away with the list, or showing over the plain document.
#[gpui::test]
fn finding_numbers_stay_put_while_the_audit_scrolls(cx: &mut TestAppContext) {
    let (_, sender, cx) = review_spec(cx, "");
    show_screens(&sender, cx);
    let rows = "### F9 — Filler\nTriage:\n".repeat(60);
    show_structured(&sender, cx, "AUDIT", &format!("{SCREENS}{rows}"));
    let index = cx.debug_bounds("finding-index").unwrap();
    let title = cx.debug_bounds("document-plan-0").unwrap();
    cx.simulate_event(gpui::ScrollEvent {
        position: title.center(),
        delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(-30.))),
        ..Default::default()
    });
    tree(cx);
    assert!(cx.debug_bounds("document-plan-0").unwrap().top() < title.top());
    assert_eq!(cx.debug_bounds("finding-index").unwrap(), index);
    click(cx, "plain-document");
    tree(cx);
    assert!(cx.debug_bounds("finding-index").is_none());
}

// Catches a key meant for a finding reaching the agent, and one meant for the agent moving a finding.
#[gpui::test]
fn finding_keys_step_and_escape_returns_to_the_list(cx: &mut TestAppContext) {
    let (root, sender, cx) = review_spec(cx, "");
    show_screens(&sender, cx);
    let at = |cx: &mut VisualTestContext, place: &str| {
        accessible(&tree(cx), "Status", place);
    };
    let listed = |cx: &mut VisualTestContext| cx.debug_bounds("review-index").is_none();
    let quiet = |cx: &mut VisualTestContext| cx.debug_bounds("workbench-notice").is_none();
    let (first, second) = (
        "Menus · 1 of 2 · High impact",
        "Menus · 2 of 2 · Low impact",
    );
    click(cx, "finding-0");
    at(cx, first);
    press(cx, "left");
    at(cx, first);
    press(cx, "right");
    at(cx, second);
    // A held key goes on to the last finding and stops there.
    for _ in 0..5 {
        cx.simulate_event(gpui::KeyDownEvent {
            keystroke: Keystroke::parse("right").unwrap(),
            is_held: true,
            prefer_character_input: false,
        });
    }
    at(cx, "Settings · 2 of 2");
    press(cx, "ctrl-left");
    at(cx, "Settings · 2 of 2");
    for _ in 0..3 {
        press(cx, "left");
    }
    at(cx, first);

    // A note takes the arrows, and Escape leaves it before the finding.
    click(cx, "review-note");
    cx.simulate_input("ab");
    press(cx, "left");
    cx.simulate_input("c");
    assert_eq!(note(&root, cx), "acb");
    at(cx, first);
    press(cx, "escape");
    at(cx, first);
    assert!(!listed(cx));

    // So does Find.
    search(cx, "high menu");
    press(cx, "right");
    press(cx, "escape");
    assert!(!listed(cx));
    assert_eq!(note(&root, cx), "");

    // A key that has the focus does not cost Escape a second press.
    cx.simulate_keystrokes("f6");
    tab_to(cx, "Accept");
    press(cx, "escape");
    tree(cx);
    assert!(listed(cx));
    cx.simulate_input("q");
    assert!(quiet(cx));

    click(cx, "finding-0");
    tree(cx);
    press(cx, "escape");
    tree(cx);
    assert!(listed(cx));
    cx.simulate_input("q");
    assert!(quiet(cx));
    // Escape in the list leaves the document. A repeat of it goes no further.
    cx.simulate_keystrokes("escape");
    cx.simulate_event(gpui::KeyDownEvent {
        keystroke: Keystroke::parse("escape").unwrap(),
        is_held: true,
        prefer_character_input: false,
    });
    assert!(quiet(cx));

    // The terminal has the keyboard now, so its arrows leave the finding alone.
    click(cx, "finding-0");
    tree(cx);
    click(cx, "grid-provider");
    press(cx, "right");
    at(cx, first);
    assert!(!quiet(cx));
}

// Catches a kept draft that is cut short, or named by the word the file uses.
#[gpui::test]
fn a_kept_draft_names_its_item_and_never_an_internal_choice(cx: &mut TestAppContext) {
    let (_root, sender, cx) = typing(cx, "ask Priya");
    let gone = LIST.replace("Mine", "Rewritten");
    let says = |cx: &mut VisualTestContext| {
        let page = tree(cx);
        let reason = "The agent changed or removed an item while you were editing it";
        accessible(&page, "Alert", reason)["description"].clone()
    };
    cx.simulate_keystrokes("enter");
    show_structured(&sender, cx, "TODO", &gone);
    click(cx, "copy-draft");
    let copied = |cx: &mut VisualTestContext| cx.read_from_clipboard().unwrap().text().unwrap();
    assert_eq!(copied(cx), "ask Priya");
    assert_eq!(says(cx), "Mine. Your note is safe: “ask Priya”");
    click(cx, "discard-draft");
    show_structured(&sender, cx, "TODO", LIST);
    click(cx, "review-line-1");
    tree(cx);
    click(cx, "skipped");
    cx.run_until_parked();
    show_structured(&sender, cx, "TODO", &gone);
    assert_eq!(says(cx), "Mine. Your choice is safe: Not needed");
    click(cx, "copy-draft");
    assert_eq!(copied(cx), "Not needed");
}

const LIST: &str = "# Tasks\n- [ ] Mine\n- [ ] Theirs\n";

/// Opens a to-do list with a note open on its first item, beside a terminal that takes keys.
fn typing<'a>(
    cx: &'a mut TestAppContext,
    note: &str,
) -> (Entity<Workbench>, Views, &'a mut VisualTestContext) {
    let (root, sender, cx) = setup(cx);
    cx.simulate_resize(gpui::size(gpui::px(1440.), gpui::px(900.)));
    cx.simulate_accessibility_activation();
    show_structured(&sender, cx, "TODO", LIST);
    click(cx, "review-note");
    cx.simulate_input(note);
    (root, sender, cx)
}

fn note(root: &Entity<Workbench>, cx: &mut VisualTestContext) -> String {
    root.read_with(cx, |w, _| w.query().to_owned())
}

// Catches the note closing under the person, and keys reaching a terminal.
#[gpui::test]
fn typing_a_note_continues_while_the_file_changes(cx: &mut TestAppContext) {
    let (root, sender, cx) = typing(cx, "abd");
    cx.simulate_keystrokes("left");
    show_structured(&sender, cx, "TODO", &LIST.replace("Theirs", "Changed"));
    cx.simulate_input("c");
    assert_eq!(note(&root, cx), "abcd");
    // A composition carries on too.
    cx.update(|window, cx| {
        root.update(cx, |w, cx| {
            w.replace_and_mark_text_in_range(None, "か", None, window, cx)
        })
    });
    show_structured(&sender, cx, "TODO", &format!("Intro\n\n{LIST}"));
    cx.update(|window, cx| {
        root.update(cx, |w, cx| w.replace_text_in_range(None, "仮", window, cx))
    });
    assert_eq!(note(&root, cx), "abc仮d");
    // Its own item goes, as when a file is read half-written, and comes back.
    show_structured(&sender, cx, "TODO", "# Tasks\n");
    accessible(&tree(cx), "Button", "Copy it");
    cx.simulate_input("e");
    show_structured(&sender, cx, "TODO", LIST);
    assert!(cx.debug_bounds("copy-draft").is_none());
    accessible(&tree(cx), "Button", "Done");
    cx.simulate_input("f");
    assert_eq!(note(&root, cx), "abc仮efd");
    // The agent rewrites it for good.
    show_structured(&sender, cx, "TODO", &LIST.replace("Mine", "Rewritten"));
    cx.simulate_input("g");
    click(cx, "copy-draft");
    assert_eq!(
        cx.read_from_clipboard().unwrap().text().unwrap(),
        "abc仮efgd"
    );
    assert!(cx.debug_bounds("workbench-notice").is_none());
}

// Catches keys meant for a note reaching the agent once the note is taken off the screen.
#[gpui::test]
fn an_interrupted_note_never_types_into_the_terminal(cx: &mut TestAppContext) {
    type Change = fn(&mut View);
    let changes: [(&str, Change); 7] = [
        ("another tab", |v| {
            v.surfaces.tabs.push(Tab {
                id: "other".into(),
                kind: "overview".into(),
                ..Default::default()
            });
            v.surfaces.selected = "other".into();
        }),
        ("closed", |v| {
            v.surfaces.tabs.retain(|t| t.id != "plan");
            v.documents.remove("plan");
        }),
        ("reconnected", |v| v.epoch += 1),
        ("another session", |v| v.chrome.slug = "second".into()),
        ("another session and epoch", |v| {
            v.chrome.slug = "second".into();
            v.epoch += 1;
        }),
        ("restarted", |v| v.instance = "next".into()),
        ("lost", |v| v.status = State::Error("gone".into())),
    ];
    for (n, (name, change)) in changes.into_iter().chain(changes).enumerate() {
        let (root, sender, cx) = typing(cx, "ab");
        // Enter finishes the note. What follows may still be meant for the page.
        if n >= changes.len() {
            cx.simulate_keystrokes("enter");
        }
        sender.send_modify(change);
        cx.run_until_parked();
        tree(cx);
        cx.simulate_input("cd");
        cx.simulate_keystrokes("enter");
        if name == "lost" {
            sender.send_modify(|v| {
                v.status = State::Connected;
                v.epoch += 1;
            });
            cx.run_until_parked();
            tree(cx);
            cx.simulate_input("ef");
            cx.simulate_keystrokes("enter");
        }
        assert!(cx.debug_bounds("workbench-notice").is_none(), "{name}");
        // Keys reach the terminal again once the person leaves the note.
        if name == "reconnected" {
            accessible(&tree(cx), "Button", "Save again");
        }
        cx.simulate_keystrokes("escape enter");
        tree(cx);
        assert!(cx.debug_bounds("workbench-notice").is_some(), "{name}");
        // The text is still held, and closing the window asks about it.
        assert!(!cx.simulate_close(), "{name}");
        accessible(&tree(cx), "Button", "Discard and close");
        drop(root);
    }
}

// Catches the notice being out of reach, or copying less than the decision.
#[gpui::test]
fn a_removed_finding_offers_its_decision_to_copy_or_discard(cx: &mut TestAppContext) {
    let (_root, sender, cx) = review_spec(cx, "");
    sender.send_modify(|v| {
        Arc::make_mut(v.documents.get_mut("plan").unwrap()).tells = vec!["Duplicated".into()]
    });
    let audit = "# Review\n## Duplicated\n### F1 — One\nTriage: reject\nNot ours\n\n### F2 — Two\nTriage:\n";
    for rest in [
        "# Review\n## Duplicated\n### F2 — Two\nTriage:\n",
        "# Review\n",
        "",
    ] {
        show_structured(&sender, cx, "AUDIT", audit);
        assert!(cx.debug_bounds("copy-lost-0").is_none());
        show_structured(&sender, cx, "AUDIT", rest);
        accessible(&tree(cx), "Alert", "A finding you decided was removed");
        click(cx, "copy-lost-0");
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().unwrap(),
            "F1 — One\nRejected\nNot ours"
        );
    }
    // It stays in reach when the agent points at the title, and under front matter alone.
    for (rest, line) in [
        ("# Review\n## Duplicated\n### F2 — Two\nTriage:\n", 1),
        ("---\nkind: audit\n---\n\nNothing left.\n", 0),
        ("---\nkind: audit\n---", 0),
    ] {
        show_structured(&sender, cx, "AUDIT", audit);
        sender.send_modify(|v| {
            Arc::make_mut(v.documents.get_mut("plan").unwrap()).line = line;
        });
        show_structured(&sender, cx, "AUDIT", rest);
        click(cx, "copy-lost-0");
    }
    click(cx, "discard-lost-0");
    tree(cx);
    assert!(cx.debug_bounds("copy-lost-0").is_none());
}

// Catches a frozen window: two keys on screen with one ID redraw each other for ever.
#[gpui::test]
fn two_failed_items_each_keep_their_own_way_to_save(cx: &mut TestAppContext) {
    let (_root, sender, cx) = review_spec(cx, "");
    show_structured(&sender, cx, "TODO", "# Tasks\n- [ ] One\n- [ ] Two\n");
    click(cx, "done");
    cx.run_until_parked();
    cx.simulate_keystrokes("f6");
    tab_to(cx, "Two");
    // Past the box, which has the same name.
    cx.simulate_keystrokes("tab");
    press(cx, "space");
    tree(cx);
    click(cx, "done");
    for key in ["save-review", "save-others", "save-review"] {
        cx.run_until_parked();
        let row = tree(cx);
        assert_eq!(
            accessible(&row, "Button", "One")["description"],
            "Not saved"
        );
        click(cx, key);
    }
}

// Catches a second press clearing the choice instead of trying it again.
#[gpui::test]
fn a_failed_choice_shows_the_saved_one_and_accept_still_accepts(cx: &mut TestAppContext) {
    let (_root, sender, cx) = review_spec(cx, "");
    sender.send_modify(|v| {
        Arc::make_mut(v.documents.get_mut("plan").unwrap()).tells = vec!["Duplicated".into()]
    });
    let audit = "# Review\n## Duplicated\n### F1 — One\nTriage: defer\n\n### F2 — Two\nTriage:\n";
    show_structured(&sender, cx, "AUDIT", audit);
    click(cx, "finding-0");
    tree(cx);
    for _ in 0..2 {
        click(cx, "accept");
        cx.run_until_parked();
        let failed = tree(cx);
        assert_eq!(accessible(&failed, "Button", "Defer")["selected"], true);
        assert_ne!(accessible(&failed, "Button", "Accept")["selected"], true);
        let failure = accessible(&failed, "Status", "Couldn’t save this");
        assert_eq!(failure["description"], "You chose Accept");
        accessible(&failed, "Button", "Save again");
        assert!(cx.debug_bounds("save-others").is_none());
    }
    click(cx, "review-index");
    let list = tree(cx);
    let row = accessible(&list, "Button", "F1    One");
    assert_eq!(row["description"], "Not saved");
    accessible(&list, "Button", "Save again");
}

#[gpui::test]
fn reader_groups_sections_without_counting_blank_lines_or_splitting_paragraphs(
    cx: &mut TestAppContext,
) {
    use gpui::px;
    let (_root, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    sender.send_modify(|view| {
        let doc = Arc::make_mut(view.documents.get_mut("plan").unwrap());
        doc.text = "# Title\n\nFirst\ncontinued\n\n\nSecond\n\n## Topic\n\nBody".into();
    });
    cx.run_until_parked();
    accessible(&tree(cx), "Heading", "Topic");
    let [title, first, continued, second, topic, body] = [
        "document-plan-0",
        "document-plan-2",
        "document-plan-3",
        "document-plan-6",
        "document-plan-8",
        "document-plan-10",
    ]
    .map(|id| cx.debug_bounds(id).unwrap());
    assert_eq!(first.top() - title.bottom(), px(13.));
    assert_eq!(continued.top(), first.bottom());
    assert_eq!(second.top() - continued.bottom(), px(13.));
    assert_eq!(topic.top() - second.bottom(), px(34. + 1. + 24.));
    assert_eq!(body.top() - topic.bottom(), px(8.));
}

#[gpui::test]
fn reader_find_after_zoom_reaches_marked_syntax_beyond_a_marked_blank_line(
    cx: &mut TestAppContext,
) {
    use gpui::{px, size};
    let (_root, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    cx.simulate_resize(size(px(1440.), px(860.)));
    sender.send_modify(|view| {
        let doc = Arc::make_mut(view.documents.get_mut("plan").unwrap());
        doc.text = format!(
            "Intro\n\n{}## Target\n\nDetails",
            "paragraph\n\n".repeat(80)
        );
        doc.line = 2;
        doc.to = 163;
    });
    cx.run_until_parked();
    tree(cx);
    assert!(cx.debug_bounds("document-plan-1").unwrap().size.height > px(0.));
    assert!(cx.debug_bounds("document-plan-162").is_none());
    sender.send_modify(|view| view.ui_scale = Some(150));
    cx.run_until_parked();
    cx.simulate_keystrokes(FIND);
    cx.simulate_input("## Target");
    let t = tree(cx);
    assert_eq!(
        accessible(&t, "Heading", "## Target")["description"],
        "Agent pointed here"
    );
    let target = cx.debug_bounds("document-plan-162").unwrap();
    assert!(target.top() >= cx.debug_bounds("search").unwrap().bottom());
    assert!(target.bottom() <= px(860.));
    cx.simulate_keystrokes("escape");
    assert_eq!(
        accessible(&tree(cx), "Heading", "Target")["description"],
        "Agent pointed here"
    );
}

#[gpui::test]
fn rail_keeps_idle_rows_short_through_hover_and_selection_while_switcher_searches_full_names(
    cx: &mut TestAppContext,
) {
    use gpui::{px, size};
    use qrouton_rpc::v1::{AgentSummary, SessionRepo};
    let (root, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    cx.simulate_resize(size(px(1440.), px(480.)));
    sender.send_modify(|view| {
        view.chrome.sessions = (0..12)
            .map(|i| SessionRow {
                slug: format!("project-{i}"),
                name: format!("Session {i}"),
                repos: vec![SessionRepo {
                    name: if i == 0 { "north/api" } else { "south/api" }.into(),
                    ..Default::default()
                }],
                summary: Some(AgentSummary {
                    running: i % 2 != 0,
                    state: if i % 2 == 0 { "idle" } else { "needs_you" }.into(),
                    ..Default::default()
                }),
                ..Default::default()
            })
            .collect()
    });
    cx.run_until_parked();
    tree(cx);
    let idle = cx.debug_bounds("session-project-0").unwrap();
    let live = cx.debug_bounds("session-project-1").unwrap();
    assert_eq!((idle.size.height, live.size.height), (px(54.), px(71.)));
    cx.simulate_mouse_move(idle.center(), None, Default::default());
    tree(cx);
    assert_eq!(cx.debug_bounds("session-project-0").unwrap(), idle);
    click(cx, "session-project-0");
    sender.send_modify(|v| {
        v.selection += 1;
        v.choice = Some(ChoiceResult::Opened);
        v.chrome.slug = "project-0".into();
    });
    cx.run_until_parked();
    let t = tree(cx);
    assert_eq!(
        accessible(&t, "Button", "Session 0, Idle")["selected"],
        true
    );
    assert_eq!(
        cx.debug_bounds("session-project-0").unwrap().size.height,
        idle.size.height
    );
    cx.simulate_keystrokes("f6");
    tab_to(cx, "Session 11, Needs you");
    tree(cx);
    assert!(
        cx.debug_bounds("session-project-11").unwrap().bottom()
            <= cx.debug_bounds("new-session").unwrap().top()
    );
    cx.simulate_keystrokes("escape");
    cx.simulate_keystrokes(SWITCH);
    cx.simulate_keystrokes("n o r t h");
    let t = tree(cx);
    assert!(root.read_with(cx, |w, _| w.selected_session() == Some("project-0")));
    assert!(
        accessible(&t, "ListBoxOption", "Session 0")["description"]
            .as_str()
            .unwrap()
            .contains("north/api")
    );
    assert_eq!(
        cx.debug_bounds("option-project-0").unwrap().size.height,
        live.size.height
    );
}

fn drag_rail_to(cx: &mut VisualTestContext, x: f32) {
    use gpui::{MouseButton, point, px};
    let start = cx.debug_bounds("rail-divider").unwrap().center();
    let end = point(px(x), start.y);
    cx.simulate_mouse_down(start, MouseButton::Left, Default::default());
    cx.simulate_mouse_move(end, Some(MouseButton::Left), Default::default());
    cx.simulate_mouse_up(end, MouseButton::Left, Default::default());
    cx.run_until_parked();
    tree(cx);
}

#[gpui::test]
fn dragging_the_rail_to_icons_and_back_keeps_terminal_focus_and_wide_header(
    cx: &mut TestAppContext,
) {
    use gpui::{px, size};
    let (root, sender, cx) = running_job(cx);
    let origin = root.read_with(cx, |w, _| w.address());
    for percent in [100, 125, 150] {
        let scale = percent as f32 / 100.;
        sender.send_modify(|v| v.ui_scale = Some(percent));
        cx.simulate_resize(size(px(960. * scale), px(860. * scale)));
        cx.run_until_parked();
        tree(cx);
        assert!(cx.debug_bounds("rail-divider").is_none());
        let icons = f32::from(cx.debug_bounds("dashboard").unwrap().center().x) * 2. / scale;
        cx.simulate_resize(size(px(1908. * scale), px(1030. * scale)));
        cx.run_until_parked();
        tree(cx);
        let work = cx.debug_bounds("divider").unwrap();
        let documents = cx.debug_bounds("documents").unwrap();
        for (x, rail) in [(125., icons), (icons + 10., 220.), (260., 262.)] {
            drag_rail_to(cx, x * scale);
            assert_eq!(
                cx.debug_bounds("rail-divider").unwrap().right(),
                px(rail * scale)
            );
            assert_eq!(cx.debug_bounds("divider").unwrap(), work);
            assert_eq!(cx.debug_bounds("documents").unwrap(), documents);
            assert_eq!(focused(cx), qrouton_window::strings::TITLE);
            assert_eq!(root.read_with(cx, |w, _| w.address()), origin);
        }
    }
}

#[gpui::test]
fn the_rail_shows_whole_rows_or_only_crumbs(cx: &mut TestAppContext) {
    use gpui::{px, size};
    let (_, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    cx.simulate_resize(size(px(1440.), px(860.)));
    let year = std::time::Duration::from_secs(31_536_000);
    for idle in [false, true] {
        sender.send_modify(|view| {
            let row = &mut view.chrome.sessions[0];
            row.summary = Some(qrouton_rpc::v1::AgentSummary {
                state: if idle { "" } else { "needs_you" }.into(),
                running: !idle,
                ..Default::default()
            });
            row.opened = Some((std::time::SystemTime::now() - year).into());
            row.docs = 123;
            row.todos = Some(qrouton_rpc::v1::TodoRollup {
                open: 456,
                ..Default::default()
            });
        });
        cx.run_until_parked();
        tree(cx);
        drag_rail_to(cx, 220.);
        let row = cx.debug_bounds("session-second").unwrap();
        let docs = cx.debug_bounds("session-count-123").unwrap();
        let tasks = cx.debug_bounds("session-count-456").unwrap();
        assert_eq!(docs.top(), tasks.top());
        assert!(docs.right() <= tasks.left() && tasks.right() <= row.right());
        let height = row.size.height;
        for x in [200., 160.] {
            drag_rail_to(cx, x);
            assert!(cx.debug_bounds("session-count-123").is_none(), "{x}");
            let edge = cx.debug_bounds("rail-divider").unwrap();
            let row = cx.debug_bounds("session-second").unwrap();
            assert_eq!(row.size.width, edge.right() - px(18.));
            assert_eq!(row.size.height, height);
            let state = if idle { "Idle" } else { "Needs you" };
            accessible(&tree(cx), "Button", &format!("second, {state}"));
            drag_rail_to(cx, f32::from(edge.center().x) + 12.);
            let edge = cx.debug_bounds("rail-divider").unwrap();
            assert_eq!(edge.right(), px(220.), "{x}");
        }
    }
}

#[gpui::test]
fn copy_wrapped_code_in_both_directions_preserves_unicode_and_delimiters(cx: &mut TestAppContext) {
    use gpui::{MouseButton::Left, point, px, size};
    let (_, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    let code = "e\u{301}中β".repeat(18);
    sender.send_modify(|view| {
        let doc = Arc::make_mut(view.documents.get_mut("plan").unwrap());
        doc.text = format!("prefix `{code}` tail");
    });
    for width in [960., 1400.] {
        cx.simulate_resize(size(px(width), px(860.)));
        cx.run_until_parked();
        tree(cx);
        let first = cx.debug_bounds("inline-8").unwrap();
        let row = cx.debug_bounds("document-plan-0").unwrap();
        assert!(first.bottom() + first.size.height < row.bottom());
        let left = point(first.left() + px(1.), first.center().y);
        let right = point(row.right() - px(50.), row.bottom() - px(9.));
        for (start, end) in [(left, right), (right, left)] {
            cx.simulate_mouse_down(start, Left, Default::default());
            cx.simulate_mouse_move(end, Some(Left), Default::default());
            cx.simulate_mouse_up(end, Left, Default::default());
            tree(cx);
            cx.simulate_keystrokes(if cfg!(target_os = "macos") {
                "cmd-c"
            } else {
                "ctrl-c"
            });
            assert_eq!(
                cx.read_from_clipboard().unwrap().text().unwrap(),
                format!("{code}` tail")
            );
        }
    }
}

#[gpui::test]
fn find_and_copy_linked_table_code_after_comparison_resize(cx: &mut TestAppContext) {
    use gpui::{MouseButton::Left, point, px, size};
    let (root, sender, cx) = setup(cx);
    cx.update(|_, cx| qrouton_window::platform::install_menus(cx));
    cx.simulate_accessibility_activation();
    cx.simulate_resize(size(px(1908.), px(900.)));
    cx.run_until_parked();
    root.update(cx, |w, cx| w.compare("plan", cx));
    sender.send_modify(|view| {
        let doc = Arc::make_mut(view.documents.get_mut("plan").unwrap());
        doc.text = "A | B\n--|--\n`α\\|β` | [`link`](https://example.test)".into();
        doc.line = 3;
        view.surfaces.tabs.push(Tab {
            id: "other".into(),
            kind: "document".into(),
            ..Default::default()
        });
        view.surfaces.selected = "other".into();
        view.documents
            .insert("other".into(), Document::default().into());
    });
    cx.run_until_parked();
    root.update(cx, |w, cx| w.open_find("plan", cx));
    cx.simulate_input("link");
    cx.simulate_resize(size(px(1440.), px(900.)));
    cx.run_until_parked();
    let t = tree(cx);
    assert_eq!(accessible(&t, "Status", "Find matches")["value"], "1 of 1");
    assert_eq!(
        accessible(&t, "Paragraph", "α|β  link")["description"],
        "Agent pointed here"
    );
    cx.simulate_keystrokes("escape");
    tree(cx);
    let first = cx.debug_bounds("inline-13").unwrap();
    let second = cx.debug_bounds("inline-25").unwrap();
    let left = point(first.left() + px(1.), first.center().y);
    let right = point(second.right() - px(1.), second.center().y);
    cx.simulate_mouse_down(left, Left, Default::default());
    cx.simulate_mouse_move(right, Some(Left), Default::default());
    cx.simulate_mouse_up(right, Left, Default::default());
    tree(cx);
    cx.dispatch_action(qrouton_window::platform::Copy);
    cx.run_until_parked();
    assert_eq!(
        cx.read_from_clipboard().unwrap().text().as_deref(),
        Some("α\\|β` | [`link")
    );
    click(cx, "inline-25");
    assert_eq!(cx.opened_url().as_deref(), Some("https://example.test"));
}

fn show_structured(sender: &Views, cx: &mut VisualTestContext, kind: &str, text: &str) {
    sender.send_modify(|v| {
        let doc = Arc::make_mut(v.documents.get_mut("plan").unwrap());
        doc.kind = Some(kind.into());
        doc.hash.push('x');
        doc.text = text.to_owned();
    });
    cx.run_until_parked();
    tree(cx);
}
#[gpui::test]
fn plan_follow_tracks_saved_checks_until_manual_navigation_and_hides_when_met(
    cx: &mut TestAppContext,
) {
    let (_, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    cx.simulate_resize(gpui::size(gpui::px(1908.), gpui::px(1030.)));
    let plan = "# Release\n## Notes\nOther\n## Phase 3b — First\n### Verify\n- [ ] One\n## Phase 4b — Next\n### Verify\n- [ ] Two";
    show_structured(&sender, cx, "PLAN", plan);
    accessible(&tree(cx), "Button", "3b First 0 of 1 met");
    cx.simulate_keystrokes("f6");
    tab_to(cx, "Follow");
    press(cx, "space");
    accessible(&tree(cx), "ListItem", "One");
    let next = plan.replace("[ ] One", "[x] One");
    show_structured(&sender, cx, "PLAN", &next);
    accessible(&tree(cx), "ListItem", "Two");
    click(cx, "marker-1");
    let current = tree(cx);
    assert_eq!(
        accessible(&current, "Button", "2 of 4 · 3b First 1 of 1 met")["selected"],
        true
    );
    assert_eq!(
        accessible(&current, "CheckBox", "Follow")["toggled"],
        "False"
    );
    sender.send_modify(|v| {
        v.tree.nodes.push(AgentNode {
            id: "unrelated".into(),
            state: "running".into(),
            ..Default::default()
        })
    });
    cx.run_until_parked();
    accessible(&tree(cx), "ListItem", "One");
    show_structured(&sender, cx, "PLAN", plan);
    accessible(&tree(cx), "ListItem", "One");
    click(cx, "go-phase");
    show_structured(&sender, cx, "PLAN", &plan.replace("[ ]", "[x]"));
    assert!(cx.debug_bounds("follow").is_none() && cx.debug_bounds("go-phase").is_none());
    click(cx, "review-index");
}

// Catches larger keys or text pushing Send, the step keys or the view switch out of the pane,
// or onto a line of their own at the narrowest pane that uses the full sizes.
#[gpui::test]
fn document_footers_keep_every_control_at_640_wide_and_150_percent(cx: &mut TestAppContext) {
    let (_, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    cx.simulate_resize(gpui::size(gpui::px(640.), gpui::px(874.)));
    observe(&sender);
    sender.send_modify(|v| {
        Arc::make_mut(v.documents.get_mut("plan").unwrap()).tells = vec!["Tests".into()];
    });
    let plan = "# Release\n## Phase 1 — First\n### Verify\n- [ ] One\n## Phase 2 — Next\n";
    let spec = "# Release\n## Open questions\n### Q1 — Key?\n- A. One\n- B. Two\n\nAnswer: A\n\n### Q2 — When?\nAnswer:\n";
    let todo = "# Release\n- [ ] Merge the signing change\n- [ ] Turn on retries\n";
    let audit = "# Release\n## Tests\n### F1 — One\nImpact: high\nTriage: accept\n### F2 — Two\nImpact: low\nTriage:\n";
    let research = "# Release\n## Sent\nYes\n";
    let switch = ["structured-document", "plain-document"];
    for scale in [100, 150] {
        sender.send_modify(|v| v.ui_scale = Some(scale));
        for (kind, text, open, upper, last) in [
            (
                "PLAN",
                plan,
                None,
                &["go-phase", "follow"][..],
                &["Previous", "Next"][..],
            ),
            ("SPEC", spec, None, &["send-review"], &["Previous", "Next"]),
            ("TODO", todo, None, &["send-review"], &[]),
            ("AUDIT", audit, None, &["send-review"], &[]),
            (
                "AUDIT",
                audit,
                Some("finding-0"),
                &["accept", "reject", "defer"],
                &["review-index", "Previous", "Next"],
            ),
            (
                "RESEARCH",
                research,
                None,
                &[],
                &["expand-sections", "collapse-sections"],
            ),
        ] {
            show_structured(&sender, cx, kind, text);
            if let Some(id) = open {
                click(cx, id);
                tree(cx);
            }
            let strip = cx.debug_bounds("tabs").unwrap();
            let agent = cx.debug_bounds("grid-provider").unwrap();
            let line = cx.debug_bounds(switch[0]).unwrap().center().y;
            let last = last.iter().chain(&switch);
            for (&id, ends) in upper
                .iter()
                .map(|id| (id, false))
                .chain(last.map(|id| (id, true)))
            {
                let control = cx
                    .debug_bounds(id)
                    .unwrap_or_else(|| panic!("{kind} lost {id} at {scale}"));
                assert!(
                    control.left() >= strip.left()
                        && control.right() <= gpui::px(640. - 12.)
                        && control.top() >= strip.bottom()
                        && control.bottom() <= agent.top(),
                    "{kind} pushed {id} to {control:?} at {scale}"
                );
                assert!(
                    !ends || scale > 100 || control.top() < line && line < control.bottom(),
                    "{kind} wrapped {id} to {control:?}"
                );
            }
        }
    }
}

#[gpui::test]
fn plan_all_fifteen_markers_remain_clickable_when_narrow(cx: &mut TestAppContext) {
    let (_, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    let mut plan = (1..=8)
        .map(|i| format!("## Phase {i} — More\n"))
        .collect::<String>();
    for i in 1..=6 {
        plan.push_str(&format!("## Other {i}\n"));
    }
    for width in [1908., 674., 394.] {
        cx.simulate_resize(gpui::size(gpui::px(width), gpui::px(1030.)));
        show_structured(&sender, cx, "PLAN", &plan);
        for (i, id) in [
            "marker-1",
            "marker-2",
            "marker-3",
            "marker-4",
            "marker-5",
            "marker-6",
            "marker-7",
            "marker-8",
            "marker-9",
            "marker-10",
            "marker-11",
            "marker-12",
            "marker-13",
            "marker-14",
        ]
        .iter()
        .enumerate()
        {
            click(cx, id);
            accessible(&tree(cx), "Group", &format!("{} of 15", i + 2));
        }
        click(cx, "review-index");
        accessible(&tree(cx), "Group", "1 of 15");
    }
}

#[gpui::test]
fn plan_overflow_scrolls_the_selected_marker_into_view_on_jump_and_resize(cx: &mut TestAppContext) {
    let (_, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    cx.simulate_resize(gpui::size(gpui::px(1908.), gpui::px(1030.)));
    let plan = (1..=80)
        .map(|i| format!("## Phase {i} — Next\n"))
        .collect::<String>();
    show_structured(&sender, cx, "PLAN", &plan);
    sender.send_modify(|v| Arc::make_mut(v.documents.get_mut("plan").unwrap()).line = 80);
    cx.run_until_parked();
    for width in [1908., 394.] {
        cx.simulate_resize(gpui::size(gpui::px(width), gpui::px(1030.)));
        tree(cx);
        tree(cx);
        let marker = cx.debug_bounds("marker-79").unwrap();
        cx.simulate_click(marker.center(), Default::default());
        accessible(&tree(cx), "Group", "80 of 81");
        click(cx, "Next");
        accessible(&tree(cx), "Group", "81 of 81");
    }
}
#[gpui::test]
fn research_preserves_independent_expansion_on_edit_switch_find_and_requested_line(
    cx: &mut TestAppContext,
) {
    let (_, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    let text = "# Research\n## Summary\nAlways\n## Input\nFirst\n## Output\nSecond\n## Open questions\n- Why";
    show_structured(&sender, cx, "RESEARCH", text);
    click(cx, "section-1");
    tree(cx);
    click(cx, "section-2");
    tree(cx);
    click(cx, "plain-document");
    tree(cx);
    click(cx, "structured-document");
    show_structured(&sender, cx, "RESEARCH", &text.replace("First", "Edited"));
    let open = tree(cx);
    accessible(&open, "Paragraph", "Edited");
    accessible(&open, "Paragraph", "Second");
    click(cx, "collapse-sections");
    accessible(&tree(cx), "Paragraph", "Always");
    assert!(cx.debug_bounds("document-plan-4").is_none());
    cx.simulate_keystrokes(FIND);
    cx.simulate_keystrokes("s e c o n d");
    accessible(&tree(cx), "Paragraph", "Second");
    cx.simulate_keystrokes("escape");
    sender.send_modify(|v| Arc::make_mut(v.documents.get_mut("plan").unwrap()).line = 5);
    cx.run_until_parked();
    accessible(&tree(cx), "Paragraph", "Edited");
    click(cx, "expand-sections");
    accessible(&tree(cx), "ListItem", "Why");
    sender.send_modify(|v| Arc::make_mut(v.documents.get_mut("plan").unwrap()).line = 4);
    cx.run_until_parked();
    click(cx, "collapse-sections");
    tree(cx);
    click(cx, "section-1");
    accessible(&tree(cx), "Paragraph", "Edited");
}
#[gpui::test]
fn spec_round_trip_restores_question_and_settled_decisions_cannot_send(cx: &mut TestAppContext) {
    let (_, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    cx.simulate_resize(gpui::size(gpui::px(1908.), gpui::px(1030.)));
    let decisions = "## Decisions\n### Q3 — Retry?\nChosen: Repeat\nRejected: Never";
    let text = format!(
        "# Test\n## Open questions\n### Q1 — Key?\nAnswer: Yes\n### Q2 — Timeout?\nAnswer:\n{decisions}"
    );
    show_structured(&sender, cx, "SPEC", &text);
    click(cx, "next-question");
    accessible(&tree(cx), "Status", "Open");
    click(cx, "marker-3");
    for query in ["Repeat", "chosen", "hosen: Rep", "rejected", "rejected: n"] {
        search(cx, query);
        let found = tree(cx);
        let count = accessible(&found, "Status", "Find matches")["value"].clone();
        assert_eq!(count, "1 of 1", "{query}");
        let raw = query.contains(':');
        let row = if query.contains("rej") {
            "Rejected"
        } else {
            "Chosen"
        };
        assert_eq!(
            found.to_string().contains(&format!("{row}: ")),
            raw,
            "{query}"
        );
        press(cx, "escape");
    }
    accessible(&tree(cx), "Paragraph", "Repeat");
    assert!(cx.debug_bounds("review-note").is_none());
    click(cx, "back-question");
    accessible(&tree(cx), "Status", "Open");
    click(cx, "review-note");
    cx.simulate_keystrokes("n o t e escape");
    cx.run_until_parked();
    accessible(&tree(cx), "Status", "Not saved");
    click(cx, "retry-answer");
    cx.run_until_parked();
    accessible(&tree(cx), "Button", "Try again");
    show_structured(&sender, cx, "SPEC", &text.replace("Timeout?", "Different?"));
    assert!(cx.debug_bounds("reapply").is_none());
    click(cx, "copy-draft");
    assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), "note");
    click(cx, "discard-draft");
    tree(cx);
    click(cx, "marker-3");
    tree(cx);
    assert!(cx.debug_bounds("back-question").is_none());
    show_structured(&sender, cx, "SPEC", decisions);
    click(cx, "review-index");
    tree(cx);
    assert!(cx.debug_bounds("send-review").is_none());
    click(cx, "chapter-0");
    accessible(&tree(cx), "Paragraph", "Rejected Never");
}

#[gpui::test]
fn phase_file_copy_keeps_source_bytes_and_plain_view_keeps_table(cx: &mut TestAppContext) {
    use gpui::{MouseButton::Left, point, px};
    let (_, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    let text =
        "## Phase 3b — Fix\n\nFile|Change\n---|---\n`src/été.rs`|Edit\n\n### Verify\n- [ ] Check";
    show_structured(&sender, cx, "PLAN", text);
    click(cx, "chapter-0");
    tree(cx);
    let path = cx.debug_bounds("file-path-4").unwrap();
    let start = point(path.left() + px(1.), path.center().y);
    let end = point(path.right() - px(1.), path.center().y);
    cx.simulate_mouse_down(start, Left, Default::default());
    cx.simulate_mouse_move(end, Some(Left), Default::default());
    cx.simulate_mouse_up(end, Left, Default::default());
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-c"
    } else {
        "ctrl-c"
    });
    assert_eq!(
        cx.read_from_clipboard().unwrap().text().unwrap(),
        "src/été.rs"
    );
    click(cx, "plain-document");
    accessible(&tree(cx), "Paragraph", "File  Change");
    click(cx, "structured-document");
    tree(cx);
    assert!(cx.debug_bounds("file-path-4").is_some());
}

#[gpui::test]
fn brief_preview_measures_exact_lines_and_reflows_on_resize(cx: &mut TestAppContext) {
    use gpui::{px, size};
    let (_, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    cx.simulate_resize(size(px(1908.), px(1030.)));
    let show = |text: String| {
        sender.send_modify(|v| {
            v.surfaces.tabs.clear();
            v.chrome.session_brief = Some(qrouton_rpc::v1::SessionBrief {
                text,
                plain_text: true,
                ..Default::default()
            });
        })
    };
    let preview = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        tree(cx);
        tree(cx);
        cx.debug_bounds("brief-preview").is_some()
    };
    show(["short"; 8].join("\n"));
    assert!(!preview(cx));
    show(["short"; 9].join("\n"));
    assert!(preview(cx));
    show("longer words wrapping over multiple lines ".repeat(6));
    assert!(!preview(cx));
    cx.simulate_resize(size(px(360.), px(820.)));
    assert!(preview(cx));
    cx.simulate_resize(size(px(1908.), px(1030.)));
    assert!(!preview(cx));
}

fn show_brief(sender: &Views, cx: &mut VisualTestContext, tab: &str, lines: usize) {
    sender.send_modify(|v| {
        v.surfaces.tabs[0].kind = tab.into();
        v.chrome.session_brief = Some(qrouton_rpc::v1::SessionBrief {
            text: vec!["short"; lines].join("\n"),
            plain_text: true,
            ..Default::default()
        });
    });
    cx.run_until_parked();
}

#[gpui::test]
fn show_more_appears_without_another_redraw_when_a_visible_brief_grows(cx: &mut TestAppContext) {
    let (_, sender, cx) = setup(cx);
    cx.simulate_resize(gpui::size(gpui::px(1908.), gpui::px(1030.)));
    show_brief(&sender, cx, "overview", 8);
    assert!(cx.debug_bounds("brief-line-0").is_some());
    assert!(cx.debug_bounds("brief-preview").is_none());
    show_brief(&sender, cx, "overview", 9);
    assert!(cx.debug_bounds("brief-preview").is_some());
}

#[gpui::test]
fn show_more_appears_without_another_redraw_when_overview_opens_on_a_long_brief(
    cx: &mut TestAppContext,
) {
    let (_, sender, cx) = setup(cx);
    cx.simulate_resize(gpui::size(gpui::px(1908.), gpui::px(1030.)));
    show_brief(&sender, cx, "document", 9);
    assert!(cx.debug_bounds("brief-line-0").is_none());
    show_brief(&sender, cx, "overview", 9);
    assert!(cx.debug_bounds("brief-line-0").is_some());
    assert!(cx.debug_bounds("brief-preview").is_some());
}

#[gpui::test]
fn brief_preview_keeps_hidden_copy_out_of_keyboard_navigation(cx: &mut TestAppContext) {
    let (_, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    cx.simulate_resize(gpui::size(gpui::px(1908.), gpui::px(1030.)));
    sender.send_modify(|v| {
        v.surfaces.tabs = vec![Tab {
            id: "workbench-0".into(),
            kind: "overview".into(),
            label: "Overview".into(),
            ..Default::default()
        }];
        v.chrome.session_brief = Some(qrouton_rpc::v1::SessionBrief {
            text: format!(
                "{}\n\n```\ncargo test\n```",
                ["A short paragraph"; 8].join("\n\n")
            ),
            ..Default::default()
        });
    });
    cx.run_until_parked();
    tree(cx);
    tree(cx);
    cx.simulate_keystrokes("shift-f6");
    assert_eq!(focused(cx), "Add repos");
    cx.simulate_keystrokes("shift-tab");
    assert_eq!(focused(cx), "Show more");
    assert!(cx.debug_bounds("copy-code-8").is_none());
    press(cx, "enter");
    tree(cx);
    assert!(cx.debug_bounds("copy-code-8").is_some());
    cx.simulate_keystrokes("shift-f6 shift-tab shift-tab");
    assert_eq!(focused(cx), "Copy");
    click(cx, "brief-preview");
    tree(cx);
    assert!(cx.debug_bounds("copy-code-8").is_none());
    click(cx, "brief-preview");
    tree(cx);
    assert!(cx.debug_bounds("copy-code-8").is_some());
}

#[gpui::test]
fn overview_puts_repositories_after_brief_before_pull_requests_and_agents(cx: &mut TestAppContext) {
    use qrouton_rpc::v1::{GitHubPullRequest, PullRequestList, SessionBrief, SessionSummary};

    let (_, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    cx.simulate_resize(gpui::size(gpui::px(1908.), gpui::px(1030.)));
    sender.send_modify(|v| {
        v.mode = Mode::Normal;
        v.surfaces.tabs.clear();
        v.chrome.session_summary = Some(SessionSummary {
            text: "Session summary".into(),
            ..Default::default()
        });
        v.chrome.session_brief = Some(SessionBrief {
            text: "Session brief".into(),
            ..Default::default()
        });
        v.chrome.repos = vec![RepoStat {
            name: "workbench".into(),
            role: "editing".into(),
            ..Default::default()
        }];
        v.chrome.pull_requests = Some(PullRequestList {
            items: [24, 25]
                .into_iter()
                .map(|number| GitHubPullRequest {
                    repo: "workbench".into(),
                    number,
                    title: format!("Update {number}"),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        });
        v.tree.nodes = (1..=2)
            .map(|id| AgentNode {
                id: id.to_string(),
                run: "run".into(),
                stage: "plan".into(),
                state: "done".into(),
                started: Some((std::time::UNIX_EPOCH + std::time::Duration::from_secs(id)).into()),
                ..Default::default()
            })
            .collect();
    });

    let assert_order = |cx: &mut VisualTestContext, preceding| {
        cx.run_until_parked();
        tree(cx);
        let mut bounds = |id| {
            cx.debug_bounds(id)
                .unwrap_or_else(|| panic!("missing Overview element {id}"))
        };
        let add_repos = bounds("add-repos");
        assert!(bounds(preceding).bottom() <= add_repos.top());
        for id in ["pr-workbench-24", "pr-workbench-25"] {
            let pull_request = bounds(id);
            assert!(
                add_repos.bottom() <= pull_request.top(),
                "{id} precedes Add repos"
            );
            for agent in ["group-run-Plan", "agent-run-1", "agent-run-2"] {
                assert!(
                    pull_request.bottom() <= bounds(agent).top(),
                    "{agent} precedes {id}"
                );
            }
        }
        add_repos.top()
    };

    assert_order(cx, "brief-line-0");
    sender.send_modify(|v| v.chrome.repos.clear());
    let add_repos_top = assert_order(cx, "brief-line-0");
    sender.send_modify(|v| {
        v.chrome.pull_requests = None;
        v.tree.nodes.clear();
    });
    cx.run_until_parked();
    tree(cx);
    assert_eq!(cx.debug_bounds("add-repos").unwrap().top(), add_repos_top);

    sender.send_modify(|v| v.chrome.session_brief = None);
    cx.run_until_parked();
    tree(cx);
    assert!(
        cx.debug_bounds("summary").unwrap().bottom() <= cx.debug_bounds("add-repos").unwrap().top()
    );
}

/// Catches Overview and the Dashboard wording one pull request differently, or an Overview at an
/// ordinary width showing marks in place of its review.
#[gpui::test]
fn overview_and_dashboard_describe_a_pull_request_alike(cx: &mut TestAppContext) {
    use qrouton_rpc::v1::{DashboardSession, DashboardStatus, GitHubPullRequest, PullRequestList};

    let (_, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    let items = [("draft", "changes-requested", true), ("open", "", false)]
        .into_iter()
        .zip(24..)
        .map(
            |((state, review, checks_failing), number)| GitHubPullRequest {
                repo: "harbour/workbench".into(),
                number,
                title: format!("Update {number}"),
                state: state.into(),
                review: review.into(),
                checks_failing,
                url: format!("https://github.com/harbour/workbench/pull/{number}"),
                ..Default::default()
            },
        )
        .collect::<Vec<_>>();
    let labels = [
        "Draft harbour/workbench #24 · Update 24 · Changes requested · Checks failing",
        "Open harbour/workbench #25 · Update 25 · In review",
    ];
    sender.send_modify(|v| {
        v.mode = Mode::Normal;
        v.surfaces.tabs.clear();
        v.chrome.pull_requests = Some(PullRequestList {
            items: items.clone(),
            ..Default::default()
        });
        v.dashboard = std::sync::Arc::new(DashboardStatus {
            sessions: [(
                "second".to_owned(),
                DashboardSession {
                    pull_requests: items,
                    ..Default::default()
                },
            )]
            .into(),
            ..Default::default()
        });
    });
    for (width, words) in [(386., false), (1440., true)] {
        cx.simulate_resize(gpui::size(gpui::px(width), gpui::px(1030.)));
        for slug in ["first", ""] {
            sender.send_modify(|v| v.chrome.slug = slug.into());
            cx.run_until_parked();
            let tree = tree(cx);
            for label in labels {
                accessible(&tree, "Button", label);
            }
            assert_eq!(
                cx.debug_bounds("review-24").is_some(),
                words,
                "{slug:?} at {width}"
            );
        }
    }
}

/// Catches the heading repeating beside each pull request, or missing.
#[gpui::test]
fn overview_puts_its_pull_requests_under_one_heading(cx: &mut TestAppContext) {
    use qrouton_rpc::v1::{GitHubPullRequest, PullRequestList};
    let (_, sender, cx) = setup(cx);
    show_overview(&sender, cx);
    let rows = ["pr-harbour/web-1", "pr-harbour/web-2", "pr-harbour/web-3"];
    for (count, heading) in [
        (0, None),
        (1, Some("tier-Pull request")),
        (3, Some("tier-Pull requests")),
    ] {
        sender.send_modify(|v| {
            v.chrome.pull_requests = Some(PullRequestList {
                items: (1..=count)
                    .map(|number| GitHubPullRequest {
                        repo: "harbour/web".into(),
                        number,
                        title: "Fix totals".into(),
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            })
        });
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        for name in ["tier-Pull request", "tier-Pull requests"] {
            let shown = cx.debug_bounds(name).is_some();
            assert_eq!(shown, heading == Some(name), "{name} with {count}");
        }
        let rows: Vec<_> = rows[..count as usize]
            .iter()
            .map(|id| cx.debug_bounds(id).unwrap())
            .collect();
        // A repeated heading would report the place of its last copy.
        if let Some(heading) = heading.map(|name| cx.debug_bounds(name).unwrap()) {
            assert!(heading.right() <= rows[0].center().x);
            assert!((rows[0].top()..rows[0].center().y).contains(&heading.top()));
        }
        for pair in rows.windows(2) {
            assert_eq!(pair[0].left(), pair[1].left());
            assert_eq!(pair[0].bottom(), pair[1].top());
        }
    }
}

// Catches a row in Overview that a click or Tab cannot reach, or one with no page that says it
// is a button.
#[gpui::test]
fn a_pull_request_in_overview_opens_by_mouse_and_keyboard(cx: &mut TestAppContext) {
    use qrouton_rpc::v1::{GitHubPullRequest, PullRequestList};
    let (root, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    let page = |number| format!("https://github.com/harbour/web/pull/{number}");
    let items = ["open", "merged", "draft"]
        .into_iter()
        .zip(1..)
        .map(|(state, number)| GitHubPullRequest {
            repo: "harbour/web".into(),
            number,
            title: "Fix totals".into(),
            state: state.into(),
            url: if state == "draft" {
                "https://example.com/pull/3".into()
            } else {
                page(number)
            },
            ..Default::default()
        })
        .collect();
    sender.send_modify(|v| {
        v.chrome.pull_requests = Some(PullRequestList {
            items,
            ..Default::default()
        })
    });
    show_overview(&sender, cx);
    let origin = root.read_with(cx, |w, _| w.address());
    accessible(&tree(cx), "Group", "Draft harbour/web #3 · Fix totals");
    click(cx, "pr-harbour/web-3");
    assert_eq!(cx.opened_url(), None);
    for (row, number) in [("pr-harbour/web-1", 1), ("pr-harbour/web-2", 2)] {
        click(cx, row);
        assert_eq!(cx.opened_url(), Some(page(number)));
    }
    assert_eq!(root.read_with(cx, |w, _| w.address()), origin);
    for (label, number) in [
        ("Open harbour/web #1 · Fix totals · In review", 1),
        ("Merged harbour/web #2 · Fix totals", 2),
    ] {
        cx.simulate_keystrokes("f6");
        tab_to(cx, label);
        press(cx, "enter");
        assert_eq!(cx.opened_url(), Some(page(number)));
    }
}

/// Catches a finished pull request that is hidden, drawn above live work or can’t be opened, or
/// that says more than its state.
#[gpui::test]
fn the_dashboard_lists_finished_pull_requests_and_opens_their_pages(cx: &mut TestAppContext) {
    use qrouton_rpc::v1::{DashboardSession, DashboardStatus, GitHubPullRequest, PullRequestList};

    let (_, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    cx.simulate_resize(gpui::size(gpui::px(1440.), gpui::px(874.)));
    let states = ["closed", "merged", "draft", "open"];
    let pull_requests: Vec<_> = states
        .iter()
        .zip(1..)
        .map(|(state, number)| GitHubPullRequest {
            repo: "harbour/web".into(),
            number,
            title: "Fix totals".into(),
            state: (*state).into(),
            review: "approved".into(),
            url: format!("https://github.com/harbour/web/pull/{number}"),
            ..Default::default()
        })
        .collect();
    sender.send_modify(|v| {
        v.mode = Mode::Normal;
        v.chrome.slug.clear();
        v.surfaces.tabs.clear();
        v.chrome.pull_requests = Some(PullRequestList {
            items: pull_requests.clone(),
            ..Default::default()
        });
        let session = DashboardSession {
            pull_requests,
            ..Default::default()
        };
        v.dashboard = std::sync::Arc::new(DashboardStatus {
            sessions: [("second".to_owned(), session)].into(),
            ..Default::default()
        });
    });
    cx.run_until_parked();
    let rows = [3, 4, 1, 2].map(|number: i32| {
        let row = format!("pr-second-harbour/web-{number}");
        (number, cx.debug_bounds(row.leak()).unwrap())
    });
    assert!(rows.windows(2).all(|p| p[0].1.bottom() <= p[1].1.top()));
    for (number, row) in rows {
        cx.simulate_click(row.center(), Default::default());
        let page = format!("https://github.com/harbour/web/pull/{number}");
        assert_eq!(cx.opened_url(), Some(page));
    }
    for slug in ["", "first"] {
        sender.send_modify(|v| v.chrome.slug = slug.into());
        cx.run_until_parked();
        let tree = tree(cx);
        for label in [
            "Closed harbour/web #1 · Fix totals",
            "Merged harbour/web #2 · Fix totals",
            "Open harbour/web #4 · Fix totals · Approved",
        ] {
            accessible(&tree, "Button", label);
        }
    }
}

/// Catches the sidebar and Overview wording a quiet agent differently, or a rail
/// row that shrinks when its agent goes quiet.
#[gpui::test]
fn a_quiet_agent_is_your_turn_in_the_sidebar_and_overview(cx: &mut TestAppContext) {
    use qrouton_rpc::v1::{AgentNode, AgentSummary};

    let (_, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    cx.simulate_resize(gpui::size(gpui::px(1440.), gpui::px(874.)));
    let mut show = |running, state: &str| {
        sender.send_modify(|v| {
            v.mode = Mode::Normal;
            v.surfaces.tabs.clear();
            v.chrome.sessions[0].name = "Invoices".into();
            v.chrome.sessions[0].summary = Some(AgentSummary {
                running,
                state: state.into(),
                ..Default::default()
            });
            v.tree.provider_label = "Antigravity".into();
            v.tree.nodes = vec![AgentNode {
                id: "root".into(),
                root: true,
                state: state.into(),
                ..Default::default()
            }];
        });
        cx.run_until_parked();
        let tree = tree(cx);
        (tree, cx.debug_bounds("session-second").unwrap().size.height)
    };
    let (_, working) = show(true, "working");
    let (quiet, height) = show(true, "idle");
    assert_eq!(height, working);
    accessible(&quiet, "Button", "Invoices, Your turn");
    accessible(&quiet, "Button", "Antigravity · Your turn ");
    let (stopped, height) = show(false, "done");
    assert!(height < working);
    accessible(&stopped, "Button", "Invoices, Idle");
}

/// Catches an agent’s long or many-lined question resizing its block or hiding the session’s name.
#[gpui::test]
fn a_long_question_keeps_its_waiting_block_the_same_size(cx: &mut TestAppContext) {
    use qrouton_rpc::v1::AgentSummary;

    let (_, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    cx.simulate_resize(gpui::size(gpui::px(1440.), gpui::px(874.)));
    let long = "Should the worker keep the refund key?\n\n".repeat(20);
    sender.send_modify(|v| {
        v.mode = Mode::Normal;
        v.chrome.slug.clear();
        v.chrome.sessions = [("short", "Keep it?"), ("long", &long)]
            .map(|(slug, reason)| SessionRow {
                name: format!("The {slug} one"),
                slug: slug.into(),
                summary: Some(AgentSummary {
                    running: true,
                    state: "needs_you".into(),
                    reason: reason.into(),
                    ..Default::default()
                }),
                ..Default::default()
            })
            .to_vec();
    });
    cx.run_until_parked();
    let tree = tree(cx);
    accessible(&tree, "Button", "Keep it? · The short one");
    let question = long.split_whitespace().collect::<Vec<_>>().join(" ");
    accessible(&tree, "Button", &format!("{question} · The long one"));
    let short = cx.debug_bounds("wait-short").unwrap();
    let long = cx.debug_bounds("wait-long").unwrap();
    assert_eq!((short.left(), short.size), (long.left(), long.size));
    let mut name = |slug: &str, block: gpui::Bounds<gpui::Pixels>| {
        let name = cx.debug_bounds(format!("wait-name-{slug}").leak()).unwrap();
        assert!(name.bottom() < block.bottom());
        name.top() - block.top()
    };
    assert_eq!(name("short", short), name("long", long));
}

#[gpui::test]
fn overview_keeps_stage_choices_on_refresh_and_resets_them_across_sessions(
    cx: &mut TestAppContext,
) {
    use qrouton_rpc::v1::{AgentNode, GitHubPullRequest, PullRequestList};
    let (_, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    cx.simulate_resize(gpui::size(gpui::px(1908.), gpui::px(1030.)));
    sender.send_modify(|v| {
        v.surfaces.tabs = vec![Tab {
            id: "workbench-0".into(),
            kind: "overview".into(),
            label: "Overview".into(),
            ..Default::default()
        }];
        v.chrome.pull_requests = Some(PullRequestList {
            items: vec![GitHubPullRequest {
                state: "draft".into(),
                number: 24,
                title: "Add references".into(),
                ..Default::default()
            }],
            ..Default::default()
        });
        v.tree.nodes = (1..=6)
            .map(|id| AgentNode {
                id: id.to_string(),
                run: "run".into(),
                stage: "plan".into(),
                state: "done".into(),
                started: Some((std::time::UNIX_EPOCH + std::time::Duration::from_secs(id)).into()),
                ..Default::default()
            })
            .collect();
    });
    cx.run_until_parked();
    accessible(&tree(cx), "Group", "Draft #24 · Add references");
    assert!(cx.debug_bounds("agent-run-1").is_none());
    click(cx, "more-run-Plan");
    tree(cx);
    assert!(cx.debug_bounds("agent-run-1").is_some());
    click(cx, "group-run-Plan");
    sender.send_modify(|v| {
        v.tree.nodes[0].reason = "Finished".into();
        v.chrome.pull_requests = None;
    });
    cx.run_until_parked();
    assert!(!tree(cx).to_string().contains("Add references"));
    assert!(cx.debug_bounds("agent-run-6").is_none());
    cx.simulate_keystrokes("shift-f6");
    assert!(focused(cx).starts_with("Plan · 6 agents"));
    press(cx, "enter");
    tree(cx);
    assert!(cx.debug_bounds("agent-run-1").is_some());
    sender.send_modify(|v| v.chrome.slug = "second".into());
    cx.run_until_parked();
    tree(cx);
    assert!(cx.debug_bounds("agent-run-6").is_some());
    assert!(cx.debug_bounds("agent-run-1").is_none());
}

#[gpui::test]
fn brief_preview_clips_link_hits_within_a_single_overflowing_paragraph(cx: &mut TestAppContext) {
    let (_, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    cx.simulate_resize(gpui::size(gpui::px(1908.), gpui::px(1030.)));
    sender.send_modify(|v| {
        v.surfaces.tabs.clear();
        v.chrome.session_brief = Some(qrouton_rpc::v1::SessionBrief {
            text: format!(
                "[Visible](https://visible.example)  \n{}[Hidden](https://hidden.example)",
                "line  \n".repeat(9)
            ),
            ..Default::default()
        });
    });
    cx.run_until_parked();
    tree(cx);
    tree(cx);
    let bounds = cx.debug_bounds("brief-line-0").unwrap();
    let inset = bounds.size.height / 20.;
    let visible = gpui::point(bounds.left() + inset, bounds.top() + inset);
    let hidden = gpui::point(visible.x, bounds.bottom() - inset);
    cx.simulate_click(visible, Default::default());
    assert_eq!(cx.opened_url().as_deref(), Some("https://visible.example"));
    cx.simulate_click(hidden, Default::default());
    assert_eq!(cx.opened_url().as_deref(), Some("https://visible.example"));
    click(cx, "brief-preview");
    tree(cx);
    cx.simulate_click(hidden, Default::default());
    assert_eq!(cx.opened_url().as_deref(), Some("https://hidden.example"));
}

#[gpui::test]
fn checkbox_box_label_and_space_toggle_once_and_release_outside_cancels(cx: &mut TestAppContext) {
    use gpui::{MouseButton::Left, div, point, prelude::*, px};
    use qrouton_window::ui::Control;
    struct Choices(usize);
    impl Render for Choices {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            cx: &mut gpui::Context<Self>,
        ) -> impl IntoElement {
            div()
                .w(px(250.))
                .flex()
                .flex_col()
                .child(
                    Control::checkbox_row("move", "Documents", self.0 % 2 == 1).on_activate(
                        cx.listener(|this, _, _, cx| {
                            this.0 += 1;
                            cx.notify()
                        }),
                    ),
                )
                .child(Control::checkbox_row("blocked", "Unavailable", true).disabled())
        }
    }
    let (choices, cx) = cx.add_window_view(|_, _| Choices(0));
    cx.simulate_accessibility_activation();
    let t = tree(cx);
    let node = accessible(&t, "CheckBox", "Documents");
    assert_eq!(node["toggled"], "False");
    assert!(
        node["on_action"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a == "Click")
    );
    assert!(accessible(&t, "CheckBox", "Unavailable")["on_action"].is_null());
    let bounds = cx.debug_bounds("move").unwrap();
    let tick = point(bounds.left() + px(15.), bounds.center().y);
    cx.simulate_click(tick, Default::default());
    assert_eq!(choices.read_with(cx, |v, _| v.0), 1);
    assert_eq!(
        accessible(&tree(cx), "CheckBox", "Documents")["toggled"],
        "True"
    );
    cx.simulate_click(point(bounds.left() + px(45.), tick.y), Default::default());
    assert_eq!(choices.read_with(cx, |v, _| v.0), 2);
    cx.simulate_mouse_down(tick, Left, Default::default());
    cx.simulate_mouse_up(
        point(bounds.right() + px(30.), tick.y),
        Left,
        Default::default(),
    );
    click(cx, "blocked");
    assert_eq!(choices.read_with(cx, |v, _| v.0), 2);
    cx.update(|window, cx| window.focus_next(cx));
    assert_eq!(focused(cx), "Documents");
    press(cx, "space");
    assert_eq!(choices.read_with(cx, |v, _| v.0), 3);
}

fn double_click_field(cx: &mut VisualTestContext, id: &'static str) {
    let position = cx.debug_bounds(id).unwrap().center();
    let button = gpui::MouseButton::Left;
    cx.simulate_event(gpui::MouseDownEvent {
        position,
        button,
        click_count: 2,
        modifiers: Default::default(),
        first_mouse: false,
    });
    cx.simulate_mouse_up(position, button, Default::default());
}

#[gpui::test]
fn double_click_selects_the_whole_find_and_switcher_query_for_replacement(cx: &mut TestAppContext) {
    let (root, _sender, cx) = setup(cx);
    for command in [FIND, SWITCH] {
        cx.simulate_keystrokes(command);
        cx.simulate_keystrokes("a b c");
        double_click_field(cx, "search");
        cx.simulate_keystrokes("x");
        assert_eq!(root.read_with(cx, |w, _| w.query().to_owned()), "x");
        cx.simulate_keystrokes("escape");
    }
}

#[gpui::test]
fn double_click_selects_all_note_lines_without_dismissing_the_editor(cx: &mut TestAppContext) {
    let (root, _sender, cx) = review_spec(cx, "");
    click(cx, "review-note");
    cx.simulate_keystrokes("a shift-enter b");
    assert_eq!(root.read_with(cx, |w, _| w.query().to_owned()), "a\nb");
    double_click_field(cx, "review-field");
    cx.simulate_keystrokes("x");
    assert_eq!(root.read_with(cx, |w, _| w.query().to_owned()), "x");
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-z"
    } else {
        "ctrl-z"
    });
    assert_eq!(root.read_with(cx, |w, _| w.query().to_owned()), "a\nb");
}

#[gpui::test]
fn workbench_draw_measures_coalesced_terminal_wakes_and_session_changes(cx: &mut TestAppContext) {
    use qrouton_rpc::v1::TerminalOutput;
    use std::{cell::Cell, rc::Rc, time::Instant};
    let (root, sender, cx) = setup(cx);
    cx.simulate_resize(gpui::size(gpui::px(1908.), gpui::px(1030.)));
    let notifications = Rc::new(Cell::new(0));
    let count = notifications.clone();
    let _observe = cx.update(|_, cx| cx.observe(&root, move |_, _| count.set(count.get() + 1)));
    let draws = |cx: &mut VisualTestContext| root.read_with(cx, |w, _| w.draw_counts());
    let mut provider = Terminal::new("provider".into(), "one".into(), Size::default());
    let output = |provider: &mut Terminal, replay| {
        provider.output(&TerminalOutput {
            terminal_id: provider.pane.target.id.clone(),
            lifetime: provider.pane.target.lifetime.clone(),
            replay,
            offset: provider.next.unwrap_or_default(),
            data: b"qrouton\r\n".to_vec(),
            ..Default::default()
        })
    };
    output(&mut provider, true);
    let paint = |cx: &mut VisualTestContext| {
        let start = Instant::now();
        // GPUI's test dispatcher draws and clears dirty windows before it parks.
        cx.run_until_parked();
        start.elapsed().as_micros()
    };
    for (sessions, agents, kind, accessible) in [
        (1, 0, "document", false),
        (30, 0, "document", false),
        (200, 0, "document", false),
        (30, 30, "document", false),
        (30, 0, "gallery", false),
        (30, 30, "overview", false),
        (30, 30, "overview", true),
    ] {
        if accessible {
            cx.simulate_accessibility_activation();
        }
        sender.send_modify(|v| {
            v.chrome.sessions = (0..sessions)
                .map(|i| SessionRow {
                    slug: if i == 0 {
                        "first".into()
                    } else {
                        format!("session-{i}")
                    },
                    ..Default::default()
                })
                .collect();
            v.tree.nodes = (0..agents)
                .map(|i| AgentNode {
                    id: i.to_string(),
                    run: "run".into(),
                    stage: "plan".into(),
                    state: "done".into(),
                    ..Default::default()
                })
                .collect();
            v.surfaces.tabs.truncate(1);
            if kind == "gallery" {
                v.surfaces.tabs.push(Tab {
                    id: "photos".into(),
                    kind: "document".into(),
                    format: "assets".into(),
                    ..Default::default()
                });
                v.surfaces.selected = "photos".into();
                v.documents
                    .insert("photos".into(), gallery_document().into());
            } else {
                v.surfaces.tabs[0].kind = kind.into();
                v.surfaces.selected = "plan".into();
            }
            v.panes[0] = provider.pane.clone();
            Arc::make_mut(v.documents.get_mut("plan").unwrap()).text = if agents > 0 {
                "# Long plan\n\n".to_owned() + &"Read and verify the deployment.\n\n".repeat(1000)
            } else {
                "# Deployment".into()
            };
        });
        for _ in 0..3 {
            sender.repaint();
            paint(cx);
        }
        for structural in [false, true] {
            let start = draws(cx);
            notifications.set(0);
            let mut timings = Vec::new();
            for i in 0..if cfg!(debug_assertions) { 3 } else { 21 } {
                if structural {
                    sender.send_modify(|v| v.chrome.sessions[0].name = format!("renamed-{i}"));
                } else {
                    output(&mut provider, false);
                    sender.repaint();
                }
                timings.push(paint(cx));
            }
            timings.sort_unstable();
            let end = draws(cx);
            let sibling = (
                end.rail - start.rail,
                end.reader - start.reader,
                end.overview - start.overview,
            );
            println!(
                "{sessions}/{agents}/{kind} a11y={accessible} structural={structural} n={} us={} ({}..{}) notified={} root={} grids={} rail/reader/overview={sibling:?} gallery={}",
                timings.len(),
                timings[timings.len() / 2],
                timings[0],
                timings.last().unwrap(),
                notifications.get(),
                end.root - start.root,
                end.terminals - start.terminals,
                end.gallery - start.gallery
            );
            assert_eq!(end.terminals - start.terminals, timings.len());
            if structural {
                assert!(sibling.0 > 0);
            } else {
                assert_eq!(notifications.get(), 0);
                let visible = if accessible { timings.len() } else { 0 };
                assert_eq!(sibling, (visible, 0, visible));
            }
        }
    }
}

// Catches a tab left looking pressed after a drag that ends where it began.
#[gpui::test]
fn dropping_a_tab_on_itself_lets_it_back_up(cx: &mut TestAppContext) {
    let (_, sender, cx) = setup(cx);
    cx.simulate_resize(gpui::size(gpui::px(1440.), gpui::px(900.)));
    cx.update(|_, cx| cx.set_reduce_motion(true));
    sender.send_modify(|view| {
        view.surfaces.tabs.push(Tab {
            id: "other".into(),
            kind: "document".into(),
            label: "Other".into(),
            ..Default::default()
        });
        view.surfaces.selected = "plan".into();
    });
    cx.run_until_parked();
    let start = cx.debug_bounds("other").unwrap().center();
    let end = gpui::point(start.x + gpui::px(8.), start.y);
    let away = gpui::point(gpui::px(700.), gpui::px(700.));
    let left = gpui::MouseButton::Left;
    cx.simulate_mouse_move(away, None, Default::default());
    let resting = fills(cx);
    cx.simulate_mouse_move(start, None, Default::default());
    let hovered = fills(cx);
    cx.simulate_mouse_down(start, left, Default::default());
    assert_ne!(fills(cx), hovered);
    cx.simulate_mouse_move(end, Some(left), Default::default());
    cx.simulate_mouse_up(end, left, Default::default());
    cx.simulate_mouse_move(away, None, Default::default());
    assert_eq!(fills(cx), resting);
    cx.simulate_mouse_move(start, None, Default::default());
    assert_eq!(fills(cx), hovered);
}

fn fills(cx: &mut VisualTestContext) -> Vec<gpui::Hsla> {
    cx.run_until_parked();
    cx.update(|window, cx| {
        window.draw(cx).clear(cx);
        let quads = window.painted_quads();
        let solid = quads.iter().filter_map(|quad| quad.background.as_solid());
        solid.collect()
    })
}

// Catches a hover fade redrawing the document beside the rail as well as the rail.
#[gpui::test]
fn workbench_draw_keeps_the_document_cached_while_rows_and_keys_light(cx: &mut TestAppContext) {
    let (root, sender, cx) = setup(cx);
    cx.simulate_resize(gpui::size(gpui::px(1440.), gpui::px(900.)));
    sender.repaint();
    cx.run_until_parked();
    let draws = |cx: &mut VisualTestContext| root.read_with(cx, |w, _| w.draw_counts());
    let hover = |cx: &mut VisualTestContext, x, y| {
        cx.simulate_mouse_move(gpui::point(x, y), None, Default::default());
        cx.run_until_parked();
        draws(cx)
    };
    // GPUI redraws everything when the pointer takes over from the keyboard.
    hover(cx, gpui::px(700.), gpui::px(700.));
    for id in ["session-second", "switch"] {
        let before = hover(cx, gpui::px(700.), gpui::px(700.));
        let target = cx.debug_bounds(id).unwrap().center();
        let after = hover(cx, target.x, target.y);
        assert!(after.rail > before.rail, "{id} did not light");
        assert_eq!(after.reader, before.reader, "{id} redrew the document");
    }
}

#[gpui::test]
fn workbench_draw_preserves_keyboard_switching_before_and_after_accessibility_activation(
    cx: &mut TestAppContext,
) {
    let (root, sender, cx) = setup(cx);
    for accessibility in [false, true] {
        if accessibility {
            cx.simulate_accessibility_activation();
        }
        for _ in 0..3 {
            sender.repaint();
            cx.run_until_parked();
        }
        cx.simulate_keystrokes("f6");
        if accessibility {
            assert_eq!(focused(cx), "Switch session");
        }
        press(cx, "enter");
        assert!(root.read_with(cx, |w, _| w.searching()));
        cx.simulate_keystrokes("escape");
        assert!(!root.read_with(cx, |w, _| w.searching()));
    }
}

#[gpui::test]
fn outside_release_or_pressing_another_grid_stops_the_previous_drag(cx: &mut TestAppContext) {
    use gpui::{MouseButton::Left, point, px};
    let (_, sender, cx) = running_job(cx);
    let screen = sender.0.borrow().panes[0].screen.clone();
    let start = cx.debug_bounds("grid-provider").unwrap().center();
    let job = cx.debug_bounds("grid-job").unwrap().center();
    let end = point(start.x + px(56.), start.y);
    for outside in [true, false] {
        cx.simulate_mouse_down(start, Left, Default::default());
        if outside {
            cx.simulate_mouse_up(point(px(-4.), px(-4.)), Left, Default::default());
        } else {
            cx.simulate_mouse_down(job, Left, Default::default());
        }
        cx.simulate_mouse_move(end, Some(Left), Default::default());
        let empty = screen
            .lock()
            .unwrap()
            .term
            .selection
            .as_ref()
            .unwrap()
            .is_empty();
        assert!(empty, "outside release={outside}");
        cx.simulate_mouse_up(end, Left, Default::default());
    }
}

#[gpui::test]
fn workbench_draw_repaints_cached_plan_progress_scale_and_agent_activity(cx: &mut TestAppContext) {
    let (root, sender, cx) = setup(cx);
    let read = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        root.read_with(cx, |w, _| w.draw_counts())
    };
    cx.simulate_resize(gpui::size(gpui::px(1600.), gpui::px(900.)));
    sender.send_modify(|view| {
        let doc = Arc::make_mut(view.documents.get_mut("plan").unwrap());
        doc.kind = Some("PLAN".into());
        doc.hash = "one".into();
        doc.text = "# Release\n## Phase 1 — Setup\n### Verify\n- [ ] Ready".into();
    });
    let plan = read(cx);
    assert!(plan.reader > 0);
    sender.send_modify(|view| {
        let doc = Arc::make_mut(view.documents.get_mut("plan").unwrap());
        doc.text = doc.text.replace("[ ]", "[x]");
        doc.hash = "two".into();
    });
    let progress = read(cx);
    assert!(progress.reader > plan.reader);
    assert_eq!(progress.overview, plan.overview);
    sender.send_modify(|view| view.ui_scale = Some(125));
    let scaled = read(cx);
    assert!(scaled.reader > progress.reader);
    assert!(scaled.rail > progress.rail);
    sender.send_modify(|view| view.surfaces.tabs.clear());
    let opened = read(cx);
    assert!(opened.overview > scaled.overview);
    sender.send_modify(|view| {
        view.tree.nodes.push(AgentNode {
            id: "active".into(),
            run: "run".into(),
            stage: "plan".into(),
            state: "working".into(),
            ..Default::default()
        })
    });
    let activity = read(cx);
    assert!(activity.overview > opened.overview);
    assert_eq!(activity.reader, scaled.reader);
}

#[gpui::test]
fn reader_repaints_for_a_new_linked_document_but_not_other_agent_activity(cx: &mut TestAppContext) {
    let (root, sender, cx) = setup(cx);
    let read = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        root.read_with(cx, |w, _| w.draw_counts())
    };
    sender.send_modify(|view| {
        let doc = Arc::make_mut(view.documents.get_mut("plan").unwrap());
        doc.text = "[Spec](spec.md)".into();
    });
    let start = read(cx);
    sender.send_modify(|view| {
        view.tree.nodes.push(AgentNode {
            id: "active".into(),
            run: "run".into(),
            state: "working".into(),
            ..Default::default()
        })
    });
    let activity = read(cx);
    assert!(activity.root > start.root);
    assert_eq!(activity.reader, start.reader);
    assert!(cx.debug_bounds("reference-mark-0").is_none());
    sender.send_modify(|view| {
        view.tree.nodes[0]
            .documents
            .push(qrouton_rpc::v1::SessionDocument {
                path: "spec.md".into(),
                ..Default::default()
            })
    });
    assert!(read(cx).reader > activity.reader);
    assert!(cx.debug_bounds("reference-mark-0").is_some());
}

#[gpui::test]
fn repository_search_uses_switcher_and_find_semantics_and_height(cx: &mut TestAppContext) {
    let (_root, _views, workbench) = setup(cx);
    workbench.simulate_accessibility_activation();
    for (key, label) in [(SWITCH, "Search sessions"), (FIND, "Find")] {
        workbench.simulate_keystrokes(key);
        accessible(&tree(workbench), "SearchInput", label);
        assert_eq!(
            workbench.debug_bounds("search").unwrap().size.height,
            gpui::px(34.)
        );
        workbench.simulate_keystrokes("escape");
    }
    let (_input, form) =
        cx.add_window_view(|_, cx| qrouton_window::ui::Input::search("Search repositories", cx));
    form.simulate_accessibility_activation();
    accessible(&tree(form), "SearchInput", "Search repositories");
}

#[gpui::test]
fn title_uses_current_workspace_and_branch_without_stealing_the_switch_shortcut(
    cx: &mut TestAppContext,
) {
    let (root, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    tree(cx);
    click(cx, "title");
    let empty = tree(cx);
    assert_eq!(
        accessible(&empty, "Button", "Session actions")["expanded"],
        true
    );
    assert!(cx.debug_bounds("copy-branch").is_none());
    for label in ["Copy Folder", "Show files"] {
        assert_eq!(
            accessible(&empty, "MenuItem", label)["description"],
            qrouton_window::strings::UNAVAILABLE
        );
    }
    assert!(cx.debug_bounds("branch").is_none());
    sender.send_modify(|view| {
        view.chrome.branch = "feature/example".into();
        view.chrome.root = "/a real path/first".into();
    });
    cx.run_until_parked();
    accessible(&tree(cx), "Label", "feature/example");
    click(cx, "copy-branch");
    assert_eq!(
        cx.read_from_clipboard().unwrap().text().unwrap(),
        "feature/example"
    );
    tree(cx);
    assert!(cx.debug_bounds("copied").is_some());
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(1401));
    cx.run_until_parked();
    tree(cx);
    assert!(cx.debug_bounds("copied").is_none());
    click(cx, "copy-workspace");
    assert_eq!(
        cx.read_from_clipboard().unwrap().text().unwrap(),
        "/a real path/first"
    );
    cx.simulate_keystrokes("escape f6");
    tab_to(cx, "Session actions");
    press(cx, "enter");
    cx.simulate_keystrokes("down escape");
    assert_eq!(focused(cx), "Session actions");
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-k"
    } else {
        "ctrl-k"
    });
    assert!(root.read_with(cx, |w, _| w.searching()));
}

#[gpui::test]
fn documents_keep_ages_on_session_rows_and_return_from_scrolled_repository_menus(
    cx: &mut TestAppContext,
) {
    use gpui::{px, size};
    use qrouton_rpc::v1::{RepositoryDocuments, SessionDocument};
    let (_, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    let doc = |i| SessionDocument {
        name: format!("Document {i}"),
        path: format!("file-{i}"),
        at: Some((std::time::UNIX_EPOCH + std::time::Duration::from_secs(2_000_000_000)).into()),
        ..Default::default()
    };
    sender.send_modify(|view| {
        view.chrome.repository_documents = vec![
            RepositoryDocuments {
                name: "project".into(),
                documents: (1..=35).map(doc).collect(),
            },
            RepositoryDocuments {
                name: "empty".into(),
                documents: vec![],
            },
        ];
    });
    cx.simulate_resize(size(px(640.), px(900.)));
    cx.run_until_parked();
    tree(cx);
    click(cx, "documents");
    tree(cx);
    assert!(cx.debug_bounds("document-file-1").is_none());
    assert!(cx.debug_bounds("repository-empty").is_none());
    let row = cx.debug_bounds("repository-project").unwrap();
    cx.simulate_mouse_move(row.center(), None, Default::default());
    let submenu = tree(cx);
    assert_eq!(
        accessible(&submenu, "MenuItem", "Document 1")["description"],
        "0m"
    );
    let first = cx.debug_bounds("document-file-1").unwrap();
    assert!(first.left() >= px(0.) && first.right() <= px(632.) && first.left() < row.left());
    cx.simulate_mouse_move(first.center(), None, Default::default());
    tree(cx);
    click(cx, "document-file-1");
    tree(cx);
    assert!(cx.debug_bounds("popover").is_none());
    sender.send_modify(|view| view.chrome.documents.push(doc(0)));
    cx.run_until_parked();
    cx.simulate_keystrokes("f6");
    tab_to(cx, "Documents");
    press(cx, "enter");
    assert_eq!(
        accessible(&tree(cx), "MenuItem", "Document 0")["description"],
        "0m"
    );
    cx.simulate_keystrokes("down down");
    assert_eq!(focused(cx), "In project");
    cx.simulate_keystrokes("right");
    assert_eq!(focused(cx), "Document 1");
    sender.send_modify(|view| {
        view.chrome.repository_documents[0]
            .documents
            .insert(0, doc(36))
    });
    cx.run_until_parked();
    assert_eq!(focused(cx), "Document 1");
    cx.simulate_keystrokes("end");
    assert_eq!(focused(cx), "Document 35");
    tree(cx);
    assert!(
        cx.debug_bounds("document-file-35").unwrap().bottom()
            <= cx.debug_bounds("submenu").unwrap().bottom()
    );
    cx.simulate_keystrokes("left");
    assert_eq!(focused(cx), "In project");
    press(cx, "enter");
    cx.run_until_parked();
    assert_eq!(focused(cx), "Document 36");
    cx.simulate_keystrokes("escape");
    assert_eq!(focused(cx), "In project");
    cx.simulate_keystrokes("escape");
    assert_eq!(focused(cx), "Documents");
}

// Catches a click lost because the pointer slipped a little while the button was down.
#[gpui::test]
fn a_small_movement_still_opens_the_session(cx: &mut TestAppContext) {
    use gpui::{Modifiers, MouseButton::Left, point, px};
    for (slip, opens) in [(0., true), (4., true), (12., false)] {
        let (root, _sender, cx) = setup(cx);
        cx.simulate_accessibility_activation();
        tree(cx);
        let row = cx.debug_bounds("session-second").unwrap().center();
        let end = row + point(px(slip), px(0.));
        cx.simulate_mouse_down(row, Left, Modifiers::default());
        cx.simulate_mouse_move(end, Some(Left), Modifiers::default());
        cx.simulate_mouse_up(end, Left, Modifiers::default());
        let destination = root.read_with(cx, |w, _| w.address().destination);
        assert_eq!(destination == Destination::Blocked, opens, "{slip}");
    }
}

// Catches a drag taking the keyboard from the agent, or opening the session it moves or meets.
#[gpui::test]
fn a_dragged_session_keeps_the_typing_target(cx: &mut TestAppContext) {
    use gpui::{Modifiers, MouseButton::Left};
    let (root, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    sender.send_modify(|view| {
        view.chrome.sessions.push(SessionRow {
            slug: "third".into(),
            ..Default::default()
        })
    });
    cx.run_until_parked();
    tree(cx);
    let from = cx.debug_bounds("session-second").unwrap().center();
    let to = cx.debug_bounds("session-third").unwrap().center();
    let typing = |cx: &mut VisualTestContext| {
        assert_eq!(focused(cx), qrouton_window::strings::TITLE);
        root.read_with(cx, |w, _| w.address().destination)
    };
    let before = typing(cx);
    assert!(matches!(&before, Destination::Terminal(target) if target.id == "provider"));
    cx.simulate_mouse_down(from, Left, Modifiers::default());
    assert_eq!(typing(cx), before);
    cx.simulate_mouse_move(to, Some(Left), Modifiers::default());
    assert_eq!(typing(cx), before);
    cx.simulate_mouse_up(to, Left, Modifiers::default());
    assert_eq!(typing(cx), before);
}

// Catches a drag's release closing the note being typed, or the next click elsewhere leaving it open.
#[gpui::test]
fn a_dragged_session_leaves_a_note_open(cx: &mut TestAppContext) {
    use gpui::{Modifiers, MouseButton::Left};
    let (root, sender, cx) = review_spec(cx, "");
    sender.send_modify(|view| {
        view.chrome.sessions = ["second", "third"]
            .map(|slug| SessionRow {
                slug: slug.into(),
                ..Default::default()
            })
            .to_vec()
    });
    cx.run_until_parked();
    click(cx, "review-note");
    cx.simulate_keystrokes("a");
    let from = cx.debug_bounds("session-second").unwrap().center();
    let to = cx.debug_bounds("session-third").unwrap().center();
    let blank = to + gpui::point(gpui::px(0.), gpui::px(200.));
    for (end, cancel, note) in [(to, false, "ab"), (blank, true, "abb")] {
        cx.simulate_mouse_down(from, Left, Modifiers::default());
        cx.simulate_mouse_move(to, Some(Left), Modifiers::default());
        if cancel {
            press(cx, "escape");
            cx.simulate_mouse_move(end, Some(Left), Modifiers::default());
        }
        cx.simulate_mouse_up(end, Left, Modifiers::default());
        cx.run_until_parked();
        cx.simulate_keystrokes("b");
        assert_eq!(root.read_with(cx, |w, _| w.query().to_owned()), note);
    }
    cx.simulate_click(blank, Modifiers::default());
    cx.run_until_parked();
    assert_eq!(root.read_with(cx, |w, _| w.query().to_owned()), "");
}

#[gpui::test]
fn rail_sticker_clicks_leave_selection_alone_and_profiles_belong_to_the_context_row(
    cx: &mut TestAppContext,
) {
    use gpui::{MouseButton, px, size};
    use qrouton_rpc::v1::{Profile, RunnerProfiles, Sticker};
    let (root, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    sender.send_modify(|view| {
        view.chrome.sessions[0].runner = "codex".into();
        view.chrome.sessions[0].name = "Second".into();
        view.chrome.stickers.push(Sticker {
            id: "star".into(),
            symbol: "star".into(),
            ..Default::default()
        });
        view.chrome.profiles.push(RunnerProfiles {
            runner: "codex".into(),
            profiles: vec![Profile {
                id: "work".into(),
                label: "Work".into(),
            }],
        });
    });
    for width in [1400., 640.] {
        cx.simulate_resize(size(px(width), px(860.)));
        cx.run_until_parked();
        tree(cx);
        let row = cx.debug_bounds("session-second").unwrap();
        let corner = cx.debug_bounds("sticker-second").unwrap();
        if width > 1000. {
            assert_eq!(corner.top_right(), row.top_right());
        } else {
            assert_eq!(corner.bottom_right(), row.bottom_right());
        }
        click(cx, "sticker-second");
        assert!(root.read_with(cx, |w, _| matches!(
            w.address().destination,
            Destination::Terminal(_)
        )));
        cx.simulate_mouse_down(row.center(), MouseButton::Right, Default::default());
        cx.simulate_mouse_up(row.center(), MouseButton::Right, Default::default());
        let menu = tree(cx);
        assert!(cx.debug_bounds("session-Change sticker").is_none());
        assert!(cx.debug_bounds("session-Add repositories…").is_none());
        assert_eq!(
            accessible(&menu, "MenuItem", "Unload")["description"],
            qrouton_window::strings::UNAVAILABLE
        );
        for label in ["Reload", "Show files", "Switch profile", "Clean up…"] {
            accessible(&menu, "MenuItem", label);
        }
        cx.simulate_keystrokes("down down right");
        assert_eq!(focused(cx), if width > 1000. { "Work" } else { "Default" });
        cx.simulate_keystrokes("escape escape");
        sender.send_modify(|view| {
            view.chrome.sessions[0].sticker = "star".into();
            view.chrome.sessions[0].profile = "old".into();
            view.chrome.profiles.clear();
        });
    }
}

#[gpui::test]
fn failed_and_waiting_tabs_keep_their_command_names_and_daemon_order(cx: &mut TestAppContext) {
    use gpui::{px, size};
    let (_, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    cx.simulate_resize(size(px(1908.), px(900.)));
    sender.send_modify(|view| {
        let tabs = &mut view.surfaces;
        tabs.tabs = [
            ("Overview", ""),
            ("Build", "failed"),
            ("Test", "waiting"),
            ("Lint", "failed"),
        ]
        .into_iter()
        .map(|(label, status)| Tab {
            id: label.into(),
            label: label.into(),
            status: status.into(),
            pinned: status.is_empty(),
            kind: if status.is_empty() {
                "overview"
            } else {
                "terminal"
            }
            .into(),
            ..Default::default()
        })
        .collect();
    });
    for selected in ["Lint", "Build", "Test"] {
        sender.send_modify(|view| view.surfaces.selected = selected.into());
        cx.run_until_parked();
        let strip = tree(cx);
        accessible(&strip, "Tab", "Build · Failed");
        accessible(&strip, "Tab", "Test · Needs you");
        accessible(&strip, "Tab", "Lint · Failed");
        let [build, test, lint] = ["tab-caption-Build", "tab-caption-Test", "tab-caption-Lint"]
            .map(|id| cx.debug_bounds(id).unwrap());
        assert!(build.right() < test.left() && test.right() < lint.left());
    }
}

#[gpui::test]
fn crowded_tabs_protect_the_active_caption_and_keep_moves_out_of_the_dropdown(
    cx: &mut TestAppContext,
) {
    use gpui::{px, size};
    let (_, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    cx.simulate_resize(size(px(1908.), px(900.)));
    for shell in [false, true] {
        sender.send_modify(|view| {
            let tabs = &mut view.surfaces;
            tabs.tabs = (0..24)
                .map(|i| Tab {
                    id: format!("tab{i}"),
                    label: match i {
                        0 => "Overview".into(),
                        1 if shell => "shell".into(),
                        1 => "Qrouton desktop design and layout".into(),
                        2 => "Release".into(),
                        _ => format!("Shared components and document tools {i}"),
                    },
                    pinned: i == 0,
                    badge: if i == 1 && !shell {
                        "S2".into()
                    } else {
                        String::new()
                    },
                    kind: match i {
                        0 => "overview",
                        1 if shell => "terminal",
                        _ => "document",
                    }
                    .into(),
                    icon: if i == 1 && shell {
                        "shell".into()
                    } else {
                        String::new()
                    },
                    ..Default::default()
                })
                .collect();
            tabs.selected = "tab1".into();
        });
        cx.run_until_parked();
        let strip = tree(cx);
        let active = cx.debug_bounds("tab1").unwrap();
        assert_eq!(active.size.height, px(38.));
        assert!(
            active.size.width >= px(if shell { 68. } else { 162. }),
            "{active:?}"
        );
        if !shell {
            assert_eq!(
                accessible(&strip, "Button", "More tabs")["description"],
                "21"
            );
            assert!(active.size.width > cx.debug_bounds("tab2").unwrap().size.width);
        }
        click(cx, "tabs-menu");
        tree(cx);
        for id in ["Move left", "Move right"] {
            assert!(cx.debug_bounds(id).is_none());
        }
        cx.simulate_keystrokes("escape");
    }
    sender.send_modify(|view| {
        let tabs = &mut view.surfaces;
        let active = &mut tabs.tabs[23];
        active.label = "Api".into();
        active.badge = "P2".into();
        tabs.selected = active.id.clone();
    });
    cx.run_until_parked();
    accessible(&tree(cx), "Tab", "P2 Api");
    let crowded = cx.debug_bounds("tab-caption-Api").unwrap().size.width;
    sender.send_modify(|view| drop(view.surfaces.tabs.drain(1..23)));
    cx.run_until_parked();
    tree(cx);
    assert_eq!(
        crowded,
        cx.debug_bounds("tab-caption-Api").unwrap().size.width
    );
}

/// Catches a short name cut to an ellipsis because a long title beside it took the room.
#[gpui::test]
fn a_short_tab_name_stays_whole_beside_long_titles(cx: &mut TestAppContext) {
    use gpui::{px, size};
    let (_, sender, cx) = setup(cx);
    let names = |view: &mut View, long: usize| {
        let short = ["shell", "go test"].map(|name| (name.to_owned(), "terminal"));
        let titles = (0..long).map(|i| {
            (
                format!("Reuse the refund key on every retry {i}"),
                "document",
            )
        });
        view.surfaces.tabs = titles
            .chain(short)
            .map(|(label, kind)| Tab {
                id: label.clone(),
                label,
                kind: kind.into(),
                ..Default::default()
            })
            .collect();
        view.surfaces.selected = view.surfaces.tabs[0].id.clone();
    };
    cx.simulate_resize(size(px(1908.), px(900.)));
    sender.send_modify(|view| names(view, 1));
    cx.run_until_parked();
    let captions = ["tab-caption-shell", "tab-caption-go test"];
    let whole = captions.map(|id| cx.debug_bounds(id).unwrap().size.width);
    cx.simulate_resize(size(px(1440.), px(900.)));
    for long in 1..4 {
        sender.send_modify(|view| names(view, long));
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        for (id, whole) in captions.into_iter().zip(whole) {
            if let Some(caption) = cx.debug_bounds(id) {
                assert_eq!(caption.size.width, whole, "{id} beside {long}");
            }
        }
        if long == 1 {
            assert!(cx.debug_bounds(captions[0]).is_some());
        }
    }
}

#[gpui::test]
fn settings_switch_announces_its_value_and_disabled_switch_skips_keyboard_focus(
    cx: &mut TestAppContext,
) {
    use gpui::{div, prelude::*};
    use qrouton_window::ui::Control;
    struct Switches(bool);
    impl Render for Switches {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            cx: &mut gpui::Context<Self>,
        ) -> impl IntoElement {
            div()
                .on_key_down(|e, w, cx| {
                    if e.keystroke.key == "tab" {
                        w.focus_next(cx)
                    }
                })
                .child(Control::switch("unavailable", "Unavailable", false).disabled())
                .child(
                    Control::switch("chime", "Chime", self.0).on_activate(cx.listener(
                        |this, _, _, cx| {
                            this.0 = !this.0;
                            cx.notify()
                        },
                    )),
                )
        }
    }
    let (root, cx) = cx.add_window_view(|_, _| Switches(false));
    cx.simulate_accessibility_activation();
    cx.update(|w, cx| w.focus_next(cx));
    assert_eq!(focused(cx), "Chime");
    let before = tree(cx);
    press(cx, "space");
    assert!(root.read_with(cx, |v, _| v.0));
    assert_eq!(accessible(&before, "Switch", "Chime")["toggled"], "False");
    assert_eq!(accessible(&tree(cx), "Switch", "Chime")["toggled"], "True");
}

#[gpui::test]
fn overview_and_documents_share_group_order_titles_tag_columns_and_ages(cx: &mut TestAppContext) {
    use gpui::{px, size};
    let (_, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    cx.simulate_resize(size(px(1908.), px(1080.)));
    sender.send_modify(|v| {
        v.surfaces.tabs = vec![Tab {
            id: "home".into(),
            kind: "overview".into(),
            label: "Overview".into(),
            pinned: true,
            ..Default::default()
        }];
        v.chrome.documents = [
            ("plan", "P1", "first"),
            ("spec", "S3", "details"),
            ("research", "R2", "notes"),
            ("plan", "P99", "last"),
        ]
        .into_iter()
        .map(|(kind, id, title)| qrouton_rpc::v1::SessionDocument {
            id: id.into(),
            kind: kind.into(),
            path: title.into(),
            name: format!("{id}-2026-12-26-legacy.md"),
            title: format!("{}{}", title[..1].to_uppercase(), &title[1..]),
            at: Some(std::time::SystemTime::now().into()),
        })
        .collect();
    });
    cx.run_until_parked();
    for menu in [false, true] {
        if menu {
            sender.send_modify(|v| {
                v.surfaces.tabs[0].kind = "document".into();
                v.surfaces.tabs[0].id = "plan".into();
            });
            cx.run_until_parked();
            tree(cx);
            click(cx, "documents");
        }
        let t = tree(cx);
        for heading in ["Research", "Specs", "Plans"] {
            accessible(&t, "Heading", heading);
        }
        let [r, s, p99, p1] = [
            "document-title-Notes",
            "document-title-Details",
            "document-title-Last",
            "document-title-First",
        ]
        .map(|name| cx.debug_bounds(name).unwrap());
        assert!(r.top() < s.top() && s.top() < p99.top() && p99.top() < p1.top());
        assert_eq!(p1.left(), p99.left());
        assert_eq!(
            cx.debug_bounds("document-tag-P1").unwrap().size.width,
            cx.debug_bounds("document-tag-P99").unwrap().size.width
        );
        assert_eq!(
            cx.debug_bounds("document-tag-P1").unwrap().size.width,
            gpui::px(31.)
        );
        assert_eq!(
            accessible(&t, if menu { "MenuItem" } else { "Button" }, "First")["description"],
            "0m"
        );
    }
}

#[gpui::test]
fn documents_autofocus_at_thirteen_and_search_titles_and_ids_across_same_named_repos(
    cx: &mut TestAppContext,
) {
    use gpui::{px, size};
    use qrouton_rpc::v1::{RepositoryDocuments, SessionDocument};
    let (_, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    cx.simulate_resize(size(px(1908.), px(1030.)));
    cx.update(|_, cx| cx.set_reduce_motion(true));
    let entry = |id: &str, path: &str, title: &str| SessionDocument {
        id: id.into(),
        kind: "plan".into(),
        path: path.into(),
        title: title.into(),
        ..Default::default()
    };
    sender.send_modify(|view| {
        view.chrome.documents = (0..10)
            .map(|i| entry(&format!("P{i}"), &format!("plan-{i}"), "Session"))
            .collect();
        view.chrome.repository_documents = ["one", "two"]
            .into_iter()
            .map(|repo| RepositoryDocuments {
                name: "api".into(),
                documents: vec![entry("P79", &format!("src/{repo}-api/thoughts/doc"), repo)],
            })
            .collect();
    });
    cx.run_until_parked();
    tree(cx);
    click(cx, "documents");
    tree(cx);
    assert!(cx.debug_bounds("menu-search").is_none());
    cx.simulate_keystrokes("end right");
    assert_eq!(focused(cx), "two");
    cx.simulate_keystrokes("left");
    assert_eq!(focused(cx), "In two-api");
    let second = cx.debug_bounds("repository-two-api").unwrap();
    cx.simulate_mouse_move(second.center(), None, Default::default());
    tree(cx);
    assert!(
        cx.debug_bounds("document-src/two-api/thoughts/doc")
            .is_some()
    );
    assert!(
        cx.debug_bounds("document-src/one-api/thoughts/doc")
            .is_none()
    );
    cx.simulate_keystrokes("escape escape");
    sender.send_modify(|v| {
        v.chrome
            .documents
            .push(entry("P11", "long", &"wide ".repeat(80)))
    });
    cx.run_until_parked();
    tree(cx);
    click(cx, "documents");
    assert_eq!(focused(cx), "Find a document");
    let field = cx.debug_bounds("menu-search").unwrap();
    assert_eq!(field.size.height, px(32.));
    context(cx, "menu-search");
    let edit = tree(cx);
    assert_eq!(
        accessible(&edit, "MenuItem", "Cut")["description"],
        qrouton_window::strings::UNAVAILABLE
    );
    cx.simulate_keystrokes("enter escape");
    assert_eq!(focused(cx), "Find a document");
    assert_eq!(
        cx.debug_bounds("document-long").unwrap().size.height,
        px(30.)
    );
    assert_eq!(cx.debug_bounds("popover").unwrap().size.width, px(400.));
    cx.simulate_keystrokes("p 7 9");
    assert_eq!(focused(cx), "Find a document");
    for repo in ["one", "two"] {
        accessible(&tree(cx), "MenuItem", repo);
    }
    assert!(cx.debug_bounds("document-long").is_none());
    assert!(cx.debug_bounds("repository-one-api").is_none());
    cx.simulate_keystrokes("x");
    tree(cx);
    assert!(cx.debug_bounds("menu-list").is_none());
    assert_eq!(cx.debug_bounds("menu-search").unwrap(), field);
    cx.simulate_keystrokes("backspace backspace backspace backspace t w o");
    accessible(&tree(cx), "MenuItem", "two");
    assert!(
        cx.debug_bounds("document-src/one-api/thoughts/doc")
            .is_none()
    );
    cx.simulate_keystrokes("enter");
    tree(cx);
    assert!(cx.debug_bounds("popover").is_none());
}

// Catches a session with only galleries that cannot open the menu or loses it, and galleries
// counted as documents.
#[gpui::test]
fn galleries_alone_keep_the_documents_menu_open_and_out_of_its_count(cx: &mut TestAppContext) {
    use gpui::{px, size};
    use qrouton_rpc::v1::Gallery;
    let (_, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    cx.simulate_resize(size(px(1908.), px(1030.)));
    let count = |cx: &mut VisualTestContext| {
        accessible(&tree(cx), "Button", "Documents")["description"].clone()
    };
    assert_eq!(count(cx), qrouton_window::strings::UNAVAILABLE);
    sender.send_modify(|view| {
        view.chrome.galleries = ["header-parity", "platform"]
            .map(|name| Gallery {
                name: name.into(),
                folder: format!("thoughts/assets/{name}"),
                count: 7,
            })
            .to_vec()
    });
    cx.run_until_parked();
    assert_eq!(count(cx), "0");
    click(cx, "documents");
    tree(cx);
    assert!(cx.debug_bounds("menu-search").is_none());
    let row = cx.debug_bounds("galleries").unwrap();
    cx.simulate_mouse_move(row.center(), None, Default::default());
    let submenu = tree(cx);
    assert_eq!(
        accessible(&submenu, "MenuItem", "platform")["description"],
        "7"
    );
    // Catches a gallery's row lit by a tab that only has a source of the same name, or not by its own.
    for (source, gallery, lit) in [
        ("thoughts/assets/platform", "", None),
        ("", "thoughts/assets/platform", Some(true)),
    ] {
        sender.send_modify(|view| {
            view.surfaces.tabs[0].source = source.into();
            view.surfaces.tabs[0].gallery = gallery.into();
            view.surfaces.selected = "plan".into();
        });
        cx.run_until_parked();
        let row = accessible(&tree(cx), "MenuItem", "platform").clone();
        assert_eq!(row["selected"].as_bool().filter(|on| *on), lit, "{row}");
    }
    sender.send_modify(|view| view.chrome.galleries.truncate(1));
    cx.run_until_parked();
    tree(cx);
    assert!(cx.debug_bounds("submenu").is_some());
    sender.send_modify(|view| {
        view.chrome.galleries.clear();
        view.chrome.documents.push(Default::default());
    });
    cx.run_until_parked();
    tree(cx);
    assert!(cx.debug_bounds("popover").is_some());
    assert!(cx.debug_bounds("submenu").is_none());
    sender.send_modify(|view| view.chrome.documents.clear());
    cx.run_until_parked();
    tree(cx);
    tree(cx);
    assert!(cx.debug_bounds("popover").is_none());
}

// Catches a gallery that a search finds being left out, or drawn under "No documents match".
#[gpui::test]
fn documents_search_lists_galleries_below_the_documents(cx: &mut TestAppContext) {
    use gpui::{px, size};
    use qrouton_rpc::v1::{Gallery, SessionDocument};
    let (_, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    cx.simulate_resize(size(px(1908.), px(1030.)));
    sender.send_modify(|view| {
        view.chrome.documents = (0..11)
            .map(|i| SessionDocument {
                path: format!("note-{i}"),
                title: format!("Retry {i}"),
                ..Default::default()
            })
            .collect();
        view.chrome.galleries = ["retry-screens", "platform"]
            .map(|name| Gallery {
                name: name.into(),
                folder: name.into(),
                count: 7,
            })
            .to_vec()
    });
    cx.run_until_parked();
    tree(cx);
    click(cx, "documents");
    assert_eq!(focused(cx), "Find a document");
    cx.simulate_keystrokes("r e t r y");
    let found = tree(cx);
    accessible(&found, "Heading", "Galleries");
    accessible(&found, "MenuItem", "retry-screens");
    let gallery = cx.debug_bounds("gallery-retry-screens").unwrap();
    assert!(gallery.top() > cx.debug_bounds("document-note-0").unwrap().top());
    assert!(cx.debug_bounds("gallery-platform").is_none());
    cx.simulate_keystrokes("- s");
    let found = tree(cx);
    accessible(&found, "MenuItem", "retry-screens");
    assert!(cx.debug_bounds("document-note-0").is_none());
    cx.simulate_keystrokes("x");
    tree(cx);
    assert!(cx.debug_bounds("menu-list").is_none());
}

#[gpui::test]
fn keyboard_highlight_stays_below_the_sticky_heading_while_search_stays_fixed(
    cx: &mut TestAppContext,
) {
    use gpui::{px, size};
    let (_, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    cx.simulate_resize(size(px(1908.), px(1030.)));
    cx.update(|_, cx| cx.set_reduce_motion(true));
    sender.send_modify(|view| {
        view.chrome.documents = (1..=42)
            .map(|i| qrouton_rpc::v1::SessionDocument {
                id: format!("P{i}"),
                kind: "plan".into(),
                path: format!("plan-{i}"),
                title: format!("Plan {i}"),
                ..Default::default()
            })
            .collect();
    });
    cx.run_until_parked();
    tree(cx);
    click(cx, "documents");
    tree(cx);
    let search = cx.debug_bounds("menu-search").unwrap();
    assert_eq!(cx.debug_bounds("menu-list").unwrap().size.height, px(560.));
    cx.simulate_keystrokes("end");
    assert_eq!(focused(cx), "Plan 1");
    for _ in 0..22 {
        cx.simulate_keystrokes("up");
        tree(cx);
    }
    assert_eq!(focused(cx), "Plan 23");
    let sticky = cx.debug_bounds("sticky-heading").unwrap();
    assert!(cx.debug_bounds("document-plan-23").unwrap().top() >= sticky.bottom());
    assert_eq!(cx.debug_bounds("menu-search").unwrap(), search);
    assert_eq!(search.bottom() + px(6.), sticky.top());
    cx.simulate_keystrokes("home");
    assert_eq!(focused(cx), "Plan 42");
}

#[gpui::test]
fn command_status_boxes_use_the_real_result_and_pin_document_notifications(
    cx: &mut TestAppContext,
) {
    use gpui::{px, size};
    let (_, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    cx.simulate_resize(size(px(1908.), px(1030.)));
    sender.send_modify(|view| {
        view.surfaces.tabs = (0..15)
            .map(|i| Tab {
                id: format!("r-{i}"),
                kind: if i == 0 {
                    "overview"
                } else if i == 14 {
                    "document"
                } else {
                    "terminal"
                }
                .into(),
                pinned: i == 0,
                label: format!("Run {i}"),
                status: match i {
                    11 => "succeeded",
                    12 | 13 => "failed",
                    14 => "waiting",
                    _ => "running",
                }
                .into(),
                stopped: i == 12,
                exit_code: (i == 13).then_some(137),
                ..Default::default()
            })
            .collect();
        view.surfaces.selected = "r-1".into();
    });
    cx.run_until_parked();
    let t = tree(cx);
    accessible(&t, "Tab", "Run 13 · Exited 137");
    accessible(&t, "Tab", "Run 14 · Needs you");
    click(cx, "tabs-menu");
    let t = tree(cx);
    for (name, result) in [
        ("Run 9", "Running"),
        ("Run 11", "Finished"),
        ("Run 12", "Stopped"),
    ] {
        assert_eq!(accessible(&t, "MenuItem", name)["description"], result);
    }
    assert!(cx.debug_bounds("menu-r-14").is_none());
    context(cx, "menu-r-12");
    let t = tree(cx);
    for label in ["Move left", "Move right", "Close tab"] {
        accessible(&t, "MenuItem", label);
    }
    assert_eq!(cx.debug_bounds("popover").unwrap().size.width, px(176.));
    cx.simulate_keystrokes("escape");
    tree(cx);
    context(cx, "r-0");
    let t = tree(cx);
    for label in ["Move left", "Move right", "Close tab"] {
        assert_eq!(
            accessible(&t, "MenuItem", label)["description"],
            qrouton_window::strings::UNAVAILABLE
        );
    }
}

#[gpui::test]
fn gallery_push_preserves_terminal_focus_and_grid_owns_keys_until_escape(cx: &mut TestAppContext) {
    let (root, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    let terminal = root.read_with(cx, |w, _| w.address());
    sender.send_modify(|v| {
        v.surfaces.tabs.push(Tab {
            id: "photos".into(),
            kind: "document".into(),
            label: "GPUI critique".into(),
            format: "assets".into(),
            ..Default::default()
        });
        v.surfaces.selected = "photos".into();
        v.documents.insert(
            "photos".into(),
            Document {
                format: "assets".into(),
                current_index: 1,
                revision: 1,
                assets: (1..=4)
                    .map(|i| qrouton_rpc::v1::DocumentAsset {
                        source: format!("image-{i}.png"),
                        kind: "image".into(),
                        url: format!("/gallery/abc/{i}"),
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            }
            .into(),
        );
    });
    cx.run_until_parked();
    let t = tree(cx);
    accessible(&t, "Label", "image-1.png");
    assert_eq!(root.read_with(cx, |w, _| w.address()), terminal);
    assert!(cx.debug_bounds("document-source-photos").is_none());
    cx.simulate_keystrokes("right");
    assert!(cx.debug_bounds("workbench-notice").is_some());
    sender.send_modify(|v| {
        let doc = Arc::make_mut(v.documents.get_mut("photos").unwrap());
        doc.current_index = 2;
        doc.revision = 2;
    });
    cx.run_until_parked();
    accessible(&tree(cx), "Label", "image-2.png");
    assert_eq!(root.read_with(cx, |w, _| w.address()), terminal);
    click(cx, "plain-document");
    let t = tree(cx);
    assert_eq!(accessible(&t, "Tab", "All")["selected"], true);
    assert_eq!(
        root.read_with(cx, |w, _| w.address().destination),
        Destination::Blocked
    );
    let tile = cx.debug_bounds("gallery-tile-1").unwrap();
    assert_eq!(tile.size.width, gpui::px(172.));
    cx.simulate_keystrokes("shift-f10");
    accessible(&tree(cx), "MenuItem", "Copy path");
    cx.simulate_keystrokes("escape");
    click(cx, "gallery-tile-2");
    assert_eq!(accessible(&tree(cx), "Tab", "One")["selected"], true);
    cx.simulate_keystrokes("right");
    accessible(&tree(cx), "Alert", "Couldn’t change the gallery selection.");
    cx.simulate_keystrokes("escape");
    assert_eq!(root.read_with(cx, |w, _| w.address()), terminal);
    context(cx, "gallery");
    accessible(&tree(cx), "MenuItem", "Show file");
    sender.send_modify(|v| v.surfaces.selected = "plan".into());
    cx.run_until_parked();
    tree(cx);
    assert!(cx.debug_bounds("gallery").is_none());
    assert!(cx.debug_bounds("Show file").is_none());
}

// Pane events arrive after GPUI has moved focus to the window for the same mouse press.
#[gpui::test]
fn closing_a_gallery_menu_returns_focus_to_the_control_that_had_it(cx: &mut TestAppContext) {
    let (_, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    sender.send_modify(|v| {
        v.surfaces.tabs.push(Tab {
            id: "photos".into(),
            kind: "document".into(),
            format: "assets".into(),
            ..Default::default()
        });
        v.surfaces.selected = "photos".into();
        v.documents
            .insert("photos".into(), gallery_document().into());
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("f6");
    tab_to(cx, "All");
    context(cx, "gallery");
    accessible(&tree(cx), "MenuItem", "Copy path");
    cx.simulate_keystrokes("escape");
    assert_eq!(focused(cx), "All");
}

// The menu opens after the press, so the press itself must not move focus.
#[gpui::test]
fn closing_a_link_or_diagram_menu_returns_focus_to_the_control_that_had_it(
    cx: &mut TestAppContext,
) {
    use qrouton_window::diagrams::Diagrams;
    let (_, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    cx.simulate_resize(gpui::size(gpui::px(1440.), gpui::px(900.)));
    sender.send_modify(|v| {
        v.chrome.documents.push(qrouton_rpc::v1::SessionDocument {
            path: "spec.md".into(),
            ..Default::default()
        });
        let doc = Arc::make_mut(v.documents.get_mut("plan").unwrap());
        doc.source = "plan.md".into();
        doc.text = "[Spec](spec.md)\n\n```d2\na -> b\n```".into();
        let mut diagrams = Diagrams::default();
        assert!(diagrams.accept(qrouton_rpc::v1::RenderedDiagram {
            line: 3,
            svg: r#"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200"/>"#.into(),
            ..Default::default()
        }));
        v.diagrams.insert("plan".into(), diagrams);
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("f6");
    tab_to(cx, "Copy path");
    let link = cx.debug_bounds("reference-mark-0").unwrap();
    let diagram = cx.debug_bounds("full-2").unwrap();
    for (at, item) in [
        (link.right() + gpui::px(8.), link.center().y, "Copy link"),
        (diagram.left(), diagram.top() - gpui::px(60.), "Copy"),
    ]
    .map(|(x, y, item)| (gpui::point(x, y), item))
    {
        cx.simulate_mouse_down(at, gpui::MouseButton::Right, Default::default());
        cx.simulate_mouse_up(at, gpui::MouseButton::Right, Default::default());
        accessible(&tree(cx), "MenuItem", item);
        cx.simulate_keystrokes("escape");
        assert_eq!(focused(cx), "Copy path", "{item}");
    }
}

// The reader holds back the focus change GPUI makes on a press, so the window has to make it.
#[gpui::test]
fn pressing_document_text_takes_the_keyboard_from_a_focused_control(cx: &mut TestAppContext) {
    use gpui::MouseButton::{Left, Right};
    let (root, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    sender.send_modify(|v| {
        Arc::make_mut(v.documents.get_mut("plan").unwrap()).source = "plan.md".into();
    });
    cx.run_until_parked();
    for button in [Left, Right] {
        cx.simulate_keystrokes("f6");
        tab_to(cx, "Copy path");
        let line = cx.debug_bounds("document-plan-0").unwrap().center();
        cx.simulate_mouse_down(line, button, Default::default());
        cx.simulate_mouse_up(line, button, Default::default());
        assert_eq!(focused(cx), "Qrouton");
        if button == Right {
            accessible(&tree(cx), "MenuItem", "Copy");
            cx.simulate_keystrokes("escape");
        }
        assert_eq!(
            root.read_with(cx, |w, _| w.address().destination),
            Destination::Document("plan".into())
        );
    }
}

// The window closes an emptied menu while drawing, when GPUI ignores a notify.
#[gpui::test]
fn a_menu_closed_during_a_draw_leaves_the_reader_with_live_controls(cx: &mut TestAppContext) {
    let (root, sender, cx) = setup(cx);
    let spec = qrouton_rpc::v1::SessionDocument {
        path: "spec.md".into(),
        ..Default::default()
    };
    sender.send_modify(|v| {
        // The agent still lists the document, so removing it changes nothing the reader draws.
        v.tree.nodes.push(AgentNode {
            documents: vec![spec.clone()],
            ..Default::default()
        });
        v.chrome.documents.push(spec);
    });
    cx.run_until_parked();
    click(cx, "documents");
    cx.run_until_parked();
    sender.send_modify(|v| v.chrome.documents.clear());
    cx.run_until_parked();
    click(cx, "find-plan");
    assert!(root.read_with(cx, |w, _| w.searching()));
}

fn show_overview(sender: &Views, cx: &mut VisualTestContext) {
    cx.simulate_resize(gpui::size(gpui::px(1440.), gpui::px(900.)));
    sender.send_modify(|v| {
        v.surfaces.tabs.insert(
            0,
            Tab {
                id: "home".into(),
                kind: "overview".into(),
                label: "Overview".into(),
                pinned: true,
                ..Default::default()
            },
        );
        v.surfaces.selected = "home".into();
    });
    cx.run_until_parked();
}

#[gpui::test]
fn editing_a_listed_document_redraws_overview_only_when_its_shown_heading_changes(
    cx: &mut TestAppContext,
) {
    let (root, sender, cx) = setup(cx);
    sender.send_modify(|v| {
        Arc::make_mut(v.documents.get_mut("plan").unwrap()).source = "plan.md".into();
        v.chrome.documents.push(qrouton_rpc::v1::SessionDocument {
            path: "plan.md".into(),
            name: "plan.md".into(),
            ..Default::default()
        });
    });
    show_overview(&sender, cx);
    let edit = |cx: &mut VisualTestContext, text: &str| {
        let start = root.read_with(cx, |w, _| w.draw_counts());
        sender.send_modify(|v| {
            let doc = Arc::make_mut(v.documents.get_mut("plan").unwrap());
            doc.text = text.into();
            doc.hash = text.into();
        });
        cx.run_until_parked();
        let end = root.read_with(cx, |w, _| w.draw_counts());
        assert!(end.root > start.root);
        end.overview - start.overview
    };
    assert!(cx.debug_bounds("document-title-Deployment").is_some());
    assert_eq!(edit(cx, "# Deployment\n\nNew body"), 0);
    assert_eq!(edit(cx, "# Rollback\n\nNew body"), 1);
    assert!(cx.debug_bounds("document-title-Rollback").is_some());
}

#[gpui::test]
fn a_document_an_agent_adds_turns_a_brief_link_into_one_that_opens_it(cx: &mut TestAppContext) {
    let (_, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    sender.send_modify(|v| {
        v.tree.nodes.push(AgentNode {
            id: "lead".into(),
            run: "run".into(),
            ..Default::default()
        });
        v.chrome.session_brief = Some(qrouton_rpc::v1::SessionBrief {
            text: "[Spec](../spec.md)".into(),
            ..Default::default()
        });
    });
    show_overview(&sender, cx);
    let link = |cx: &mut VisualTestContext| {
        let t = tree(cx);
        let line = accessible(&t, "Paragraph", "Spec");
        line["description"].as_str().unwrap().to_owned()
    };
    assert_eq!(link(cx), "Copy link address · ../spec.md");
    assert!(cx.debug_bounds("reference-mark-0").is_none());
    sender.send_modify(|v| {
        v.tree.nodes[0]
            .documents
            .push(qrouton_rpc::v1::SessionDocument {
                path: "spec.md".into(),
                ..Default::default()
            })
    });
    cx.run_until_parked();
    assert_eq!(link(cx), "Open document · ../spec.md");
    assert!(cx.debug_bounds("reference-mark-0").is_some());
}

// The menu opens after the press, so the press itself must not move focus.
#[gpui::test]
fn closing_a_brief_link_menu_returns_focus_to_the_control_that_had_it(cx: &mut TestAppContext) {
    let (_, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    sender.send_modify(|v| {
        v.chrome.session_brief = Some(qrouton_rpc::v1::SessionBrief {
            text: "[A link](https://one.example)".into(),
            ..Default::default()
        })
    });
    show_overview(&sender, cx);
    cx.simulate_keystrokes("f6");
    tab_to(cx, "Session brief");
    let line = cx.debug_bounds("brief-line-0").unwrap();
    let at = gpui::point(line.left() + gpui::px(8.), line.center().y);
    cx.simulate_mouse_down(at, gpui::MouseButton::Right, Default::default());
    cx.simulate_mouse_up(at, gpui::MouseButton::Right, Default::default());
    accessible(&tree(cx), "MenuItem", "Copy link");
    cx.simulate_keystrokes("escape");
    assert_eq!(focused(cx), "Session brief");
}

// Catches a click that opens a page and then sends typing somewhere else.
#[gpui::test]
fn a_web_link_opens_and_leaves_the_typing_target(cx: &mut TestAppContext) {
    let (root, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    sender.send_modify(|v| {
        let doc = Arc::make_mut(v.documents.get_mut("plan").unwrap());
        doc.source = "plan.md".into();
        doc.text = "[`A link`](https://one.example)\n\nPlain".into();
        v.chrome.session_brief = Some(qrouton_rpc::v1::SessionBrief {
            text: "[`A link`](https://two.example)".into(),
            ..Default::default()
        });
    });
    cx.run_until_parked();
    let press = |cx: &mut VisualTestContext, url| {
        assert_eq!(
            accessible(&tree(cx), "Paragraph", "A link")["description"],
            format!("Open link · {url}")
        );
        forget_opened(cx);
        click(cx, "inline-2");
        assert_eq!(cx.opened_url().as_deref(), Some(url));
    };
    let origin = root.read_with(cx, |w, _| w.address());
    assert!(matches!(origin.destination, Destination::Terminal(_)));
    press(cx, "https://one.example");
    assert_eq!(root.read_with(cx, |w, _| w.address()), origin);
    // A press refused while composing must not bring back what an earlier press displaced.
    click(cx, "document-plan-2");
    let document = root.read_with(cx, |w, _| w.address());
    assert_eq!(document.destination, Destination::Document("plan".into()));
    cx.update(|window, cx| {
        root.update(cx, |w, cx| {
            w.open_find("plan", cx);
            w.replace_and_mark_text_in_range(None, "か", None, window, cx);
        })
    });
    forget_opened(cx);
    click(cx, "inline-2");
    assert_eq!(cx.opened_url().as_deref(), Some(UNOPENED));
    cx.update(|window, cx| root.update(cx, |w, cx| w.unmark_text(window, cx)));
    cx.simulate_keystrokes("escape");
    assert_eq!(
        root.read_with(cx, |w, _| w.address().destination),
        document.destination
    );
    click(cx, "grid-provider");
    assert_eq!(root.read_with(cx, |w, _| w.address()), origin);
    cx.simulate_keystrokes("f6");
    tab_to(cx, "Copy path");
    press(cx, "https://one.example");
    assert_eq!(focused(cx), "Copy path");

    show_overview(&sender, cx);
    cx.simulate_keystrokes("f6");
    tab_to(cx, "Session brief");
    press(cx, "https://two.example");
    assert_eq!(focused(cx), "Session brief");
    assert_eq!(root.read_with(cx, |w, _| w.address()), origin);
}

// Catches a scheme that could run something, and a web address refused for its capitals.
#[gpui::test]
fn an_unsafe_link_never_opens(cx: &mut TestAppContext) {
    let (_, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    show_overview(&sender, cx);
    let show = |url: &str, cx: &mut VisualTestContext| {
        sender.send_modify(|v| {
            v.chrome.session_brief = Some(qrouton_rpc::v1::SessionBrief {
                text: format!("[A link](<{url}>)"),
                ..Default::default()
            })
        });
        cx.run_until_parked();
        tree(cx);
        let line = cx.debug_bounds("brief-line-0").unwrap();
        gpui::point(line.left() + gpui::px(8.), line.center().y)
    };
    for url in [
        "file:///etc/passwd",
        "FILE:///etc/passwd",
        "javascript:alert(1)",
        "javascript://example.com/%0aalert(1)",
        "vscode://open",
        "https:one.example",
        "https://",
        "https://one.example/a b",
        "https://one.example/&#10;b",
        "https://one.example/&#27;b",
    ] {
        let at = show(url, cx);
        cx.simulate_click(at, Default::default());
        assert_eq!(cx.opened_url(), None, "{url:?}");
        let copied = cx.read_from_clipboard().and_then(|item| item.text());
        let written = url.replace("&#10;", "\n").replace("&#27;", "\u{1b}");
        assert_eq!(copied, Some(written), "{url:?}");
        cx.simulate_mouse_down(at, gpui::MouseButton::Right, Default::default());
        cx.simulate_mouse_up(at, gpui::MouseButton::Right, Default::default());
        assert_eq!(
            accessible(&tree(cx), "MenuItem", "Open link")["description"],
            qrouton_window::strings::UNAVAILABLE
        );
        click(cx, "open-link");
        assert_eq!(cx.opened_url(), None, "{url:?}");
        cx.simulate_keystrokes("escape");
    }
    let at = show("HTTPS://One.example/a", cx);
    cx.simulate_click(at, Default::default());
    assert_eq!(cx.opened_url().as_deref(), Some("HTTPS://One.example/a"));
}

// A pane left with the old selection would have every press refused as stale.
#[gpui::test]
fn overview_controls_work_after_the_selection_changes(cx: &mut TestAppContext) {
    let (_, sender, cx) = setup(cx);
    sender.send_modify(|v| {
        v.chrome.session_brief = Some(qrouton_rpc::v1::SessionBrief {
            text: "Brief".into(),
            ..Default::default()
        })
    });
    show_overview(&sender, cx);
    sender.send_modify(|v| v.selection += 1);
    cx.run_until_parked();
    assert!(cx.debug_bounds("brief-line-0").is_some());
    click(cx, "brief");
    cx.run_until_parked();
    assert!(cx.debug_bounds("brief-line-0").is_none());
}

#[gpui::test]
fn keyboard_focus_scrolls_overview_to_a_document_below_the_fold(cx: &mut TestAppContext) {
    let (_, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    sender.send_modify(|v| {
        v.chrome.documents = (1..=40)
            .map(|i| qrouton_rpc::v1::SessionDocument {
                title: format!("Plan {i}"),
                path: format!("plan-{i}"),
                ..Default::default()
            })
            .collect()
    });
    show_overview(&sender, cx);
    let bottom = gpui::px(900.);
    assert!(cx.debug_bounds("document-plan-40").unwrap().top() > bottom);
    cx.simulate_keystrokes("f6");
    tab_to(cx, "Plan 40");
    tree(cx);
    let last = cx.debug_bounds("document-plan-40").unwrap();
    assert!(last.top() > gpui::px(0.) && last.bottom() <= bottom);
}

// The window closes an emptied menu while drawing, when GPUI ignores a notify.
#[gpui::test]
fn a_menu_closed_during_a_draw_leaves_overview_with_live_controls(cx: &mut TestAppContext) {
    let (_, sender, cx) = setup(cx);
    sender.send_modify(|v| {
        v.chrome.session_brief = Some(qrouton_rpc::v1::SessionBrief {
            text: "Brief".into(),
            ..Default::default()
        });
        v.surfaces.tabs = (0..12)
            .map(|i| Tab {
                id: format!("job-{i}"),
                kind: "terminal".into(),
                label: format!("Job {i}"),
                ..Default::default()
            })
            .collect();
    });
    show_overview(&sender, cx);
    click(cx, "tabs-menu");
    cx.run_until_parked();
    assert!(cx.debug_bounds("popover").is_some());
    sender.send_modify(|v| v.surfaces.tabs.truncate(1));
    cx.run_until_parked();
    assert!(cx.debug_bounds("popover").is_none());
    click(cx, "brief");
    cx.run_until_parked();
    assert!(cx.debug_bounds("brief-line-0").is_none());
}

fn gallery_document() -> Document {
    Document {
        format: "assets".into(),
        current_index: 1,
        revision: 1,
        assets: (1..=4)
            .map(|i| qrouton_rpc::v1::DocumentAsset {
                source: format!("image-{i}.png"),
                kind: "image".into(),
                url: format!("/gallery/abc/{i}"),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    }
}

const RELEASE_PAGE: &str = "https://example.com/v1.8.0";

fn release(sender: &Views, cx: &mut VisualTestContext, command: &str) {
    sender.send_modify(|view| {
        view.update = qrouton_rpc::v1::UpdateState {
            running: "1.7.0".into(),
            release: Some(qrouton_rpc::v1::Release {
                version: "1.8.0".into(),
                url: RELEASE_PAGE.into(),
                command: command.into(),
            }),
            ..Default::default()
        }
    });
    cx.run_until_parked();
}

// Catches a key shown with nothing to update to, and an icon rail that loses the key's name.
#[gpui::test]
fn update_key_needs_a_release_and_keeps_its_name_in_both_rails(cx: &mut TestAppContext) {
    use gpui::{px, size};
    let (_root, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    for (width, key) in [(1440., None), (960., Some(48.))] {
        sender.send_modify(|view| view.update = Default::default());
        cx.simulate_resize(size(px(width), px(860.)));
        cx.run_until_parked();
        tree(cx);
        assert!(cx.debug_bounds("update").is_none());
        release(&sender, cx, "");
        accessible(&tree(cx), "Button", "Update to 1.8");
        let update = cx.debug_bounds("update").unwrap();
        let new_session = cx.debug_bounds("new-session").unwrap();
        assert_eq!(update.size.width, key.map_or(new_session.size.width, px));
        assert_eq!(update.left(), new_session.left());
        assert_eq!(new_session.top() - update.bottom(), px(8.));
    }
}

// Catches a panel that copies the wrong text, opens over its key, or strands the keyboard.
#[gpui::test]
fn update_panel_copies_the_command_and_escape_returns_to_its_key(cx: &mut TestAppContext) {
    let (_root, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    cx.simulate_resize(gpui::size(gpui::px(1440.), gpui::px(860.)));
    release(&sender, cx, "brew upgrade --cask qrouton");
    cx.simulate_keystrokes("f6");
    tab_to(cx, "Update to 1.8");
    press(cx, "enter");
    let t = tree(cx);
    accessible(&t, "Dialog", "Update qrouton");
    assert_eq!(accessible(&t, "Button", "Update to 1.8")["expanded"], true);
    let panel = cx.debug_bounds("update-panel").unwrap();
    let key = cx.debug_bounds("update").unwrap();
    assert!(panel.bottom() <= key.top() && panel.size.width == gpui::px(330.));
    cx.simulate_keystrokes("tab");
    assert_eq!(focused(cx), "Copy");
    press(cx, "enter");
    assert_eq!(
        cx.read_from_clipboard().unwrap().text().as_deref(),
        Some("brew upgrade --cask qrouton")
    );
    accessible(&tree(cx), "Button", "Copied");
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(1500));
    cx.run_until_parked();
    accessible(&tree(cx), "Button", "Copy");
    assert!(cx.opened_url().is_none());
    cx.simulate_keystrokes("escape");
    assert!(cx.debug_bounds("update-panel").is_none());
    assert_eq!(focused(cx), "Update to 1.8");
    press(cx, "enter");
    tree(cx);
    click(cx, "release-page");
    assert_eq!(cx.opened_url().as_deref(), Some(RELEASE_PAGE));
    tree(cx);
    assert!(cx.debug_bounds("update-panel").is_none());
}

// Catches a panel with no command in it, which is what Linux would show.
#[gpui::test]
fn update_key_without_a_command_opens_the_release_page_and_no_panel(cx: &mut TestAppContext) {
    let (_root, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    release(&sender, cx, "");
    tree(cx);
    click(cx, "update");
    assert_eq!(cx.opened_url().as_deref(), Some(RELEASE_PAGE));
    tree(cx);
    assert!(cx.debug_bounds("update-panel").is_none());
}

// Catches a panel that outlives its release and goes on holding the keyboard.
#[gpui::test]
fn update_panel_closes_when_its_release_goes(cx: &mut TestAppContext) {
    let (root, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    release(&sender, cx, "brew upgrade --cask qrouton");
    tree(cx);
    click(cx, "update");
    accessible(&tree(cx), "Dialog", "Update qrouton");
    sender.send_modify(|view| view.update.release = None);
    cx.run_until_parked();
    tree(cx);
    assert!(cx.debug_bounds("update").is_none());
    cx.simulate_keystrokes(SWITCH);
    assert!(root.read_with(cx, |w, _| w.searching()));
}

// Catches a version check that cannot read this build, or that opens a window.
#[test]
fn build_names_the_release_and_protocol_on_one_line() {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_qrouton-window"))
        .arg("--build")
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("DISPLAY")
        .output()
        .unwrap();
    let said = String::from_utf8(output.stdout).unwrap();
    assert!(
        output.status.success() && said.lines().count() == 1,
        "{said}"
    );
    let said: serde_json::Value = serde_json::from_str(&said).unwrap();
    let mine = qrouton_window::session::DESKTOP;
    assert_eq!(
        said,
        serde_json::json!({"build": mine.build, "protocol": mine.protocol})
    );
}

// Catches a start with no display that tells its launcher a window is open.
#[cfg(target_os = "linux")]
#[test]
fn a_start_with_no_display_says_so_to_its_launcher() {
    let dir = tempfile::tempdir().unwrap();
    let ready = tempfile::Builder::new()
        .prefix("window-")
        .rand_bytes(0)
        .suffix("7")
        .tempfile_in(dir.path())
        .unwrap();
    let status = std::process::Command::new(env!("CARGO_BIN_EXE_qrouton-window"))
        .arg(dir.path().join("host.grpc"))
        .args(["window-7", "--start", "", "--launcher", "/bin/qrouton"])
        .env_remove("WAYLAND_DISPLAY")
        .env("DISPLAY", "")
        .status()
        .unwrap();
    let said = std::fs::read_to_string(ready.path()).unwrap();
    assert_eq!(status.code(), Some(1));
    assert!(said.starts_with("cannot draw: "), "{said}");
}

fn show_markdown(sender: &Views, cx: &mut VisualTestContext, text: &str, lines: (i32, i32)) {
    sender.send_modify(|view| {
        let doc = Arc::make_mut(view.documents.get_mut("plan").unwrap());
        doc.text = text.into();
        (doc.line, doc.to) = lines;
    });
    cx.run_until_parked();
}

// A gap between rows cuts the block into strips, and an overlap hides a line the agent pointed at.
#[gpui::test]
fn code_rows_touch_and_the_lines_an_agent_points_at_stay_whole(cx: &mut TestAppContext) {
    let (_root, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    let text = "```go\na\n\nb\nc\n```\nafter";
    for lines in [(0, 0), (4, 5)] {
        show_markdown(&sender, cx, text, lines);
        tree(cx);
        assert!(cx.debug_bounds("document-plan-0").is_none());
        let rows = ["code-row-1", "code-row-2", "code-row-3", "code-row-4"]
            .map(|id| cx.debug_bounds(id).unwrap());
        for pair in rows.windows(2) {
            let apart = pair[1].top() - pair[0].bottom();
            assert!(apart >= gpui::px(0.), "{lines:?} {apart}");
            assert!(lines.0 > 0 || apart == gpui::px(0.), "{apart}");
        }
    }
}

// Find would count a match that nobody can see.
#[gpui::test]
fn find_still_reveals_a_match_on_the_fence_line(cx: &mut TestAppContext) {
    let (_root, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    show_markdown(&sender, cx, "one\n\n```typescript\nlet a;\n```", (0, 0));
    tree(cx);
    assert!(cx.debug_bounds("document-plan-2").is_none());
    cx.simulate_keystrokes(FIND);
    cx.simulate_input("typescript");
    accessible(&tree(cx), "Paragraph", "```typescript");
    let fence = cx.debug_bounds("document-plan-2").unwrap();
    let code = cx.debug_bounds("document-plan-3").unwrap();
    assert_eq!(fence.bottom(), code.top());
}

// Without the space, the next rule touches the last line of the section.
#[gpui::test]
fn an_open_research_section_leaves_room_before_the_next(cx: &mut TestAppContext) {
    let (_root, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    let text = "# Research\n## Input\nFirst\n## Output\nSecond";
    show_structured(&sender, cx, "RESEARCH", text);
    let apart = |cx: &mut VisualTestContext, above| {
        let above = cx.debug_bounds(above).unwrap();
        cx.debug_bounds("section-1").unwrap().top() - above.bottom()
    };
    let closed = apart(cx, "section-0");
    click(cx, "section-0");
    tree(cx);
    let open = apart(cx, "document-plan-2");
    assert!(
        (open - closed - gpui::px(18.)).abs() < gpui::px(1.),
        "{closed} {open}"
    );
}

// The bar that stands in for a diagram would float above its source.
#[gpui::test]
fn a_diagram_that_is_not_drawn_yet_touches_its_source(cx: &mut TestAppContext) {
    let (_root, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    // A blank line opens a gap above the code, unless the bar is there.
    let gap = |cx: &mut VisualTestContext, language: &str| {
        let [tight, loose] = ["", "\n"].map(|blank| {
            let text = format!("one\n{blank}```{language}\na -> b\n```");
            show_markdown(&sender, cx, &text, (0, 0));
            tree(cx);
            let row = ["code-row-2", "code-row-3"][blank.len()];
            cx.debug_bounds(row).unwrap().top()
        });
        loose - tight
    };
    assert_eq!(gap(cx, "d2"), gpui::px(0.));
    assert!(gap(cx, "sh") > gpui::px(0.));
}

// Catches a new session with no title, or one that repeats its branch under each repository.
#[gpui::test]
fn a_session_without_a_summary_shows_its_name_and_one_branch(cx: &mut TestAppContext) {
    let (_root, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    sender.send_modify(|view| {
        view.surfaces.tabs = vec![Tab {
            id: "home".into(),
            kind: "overview".into(),
            label: "Overview".into(),
            pinned: true,
            ..Default::default()
        }];
        view.surfaces.selected = "home".into();
        view.chrome.branch = "feat/retries".into();
        view.chrome.sessions.push(SessionRow {
            slug: "first".into(),
            name: "Webhook retries".into(),
            ..Default::default()
        });
    });
    cx.run_until_parked();
    let t = tree(cx);
    accessible(&t, "Heading", "Webhook retries");
    assert!(cx.debug_bounds("tier-Branch").is_none());
    sender.send_modify(|view| {
        view.chrome.session_summary = Some(qrouton_rpc::v1::SessionSummary {
            text: "Retry failed webhooks.".into(),
            ..Default::default()
        });
    });
    cx.run_until_parked();
    tree(cx);
    assert!(cx.debug_bounds("session-title").is_none());
    assert!(cx.debug_bounds("tier-Branch").is_some());
}

// Catches a copy that loses the end of a path, because the row shows less than the file has.
#[gpui::test]
fn a_path_cut_at_its_start_is_still_copied_whole(cx: &mut TestAppContext) {
    use gpui::{Modifiers, MouseButton::Left, point, px, size};
    let (_root, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    cx.simulate_resize(size(px(1000.), px(900.)));
    let path = format!("{}é/retry.go", "packages/dashboard/src/".repeat(8));
    let text = format!("diff --git a/{path} b/{path}\n@@ -1 +1 @@\n+x\n");
    sender.send_modify(|view| {
        let doc = Arc::make_mut(view.documents.get_mut("plan").unwrap());
        (doc.format, doc.text) = ("diff".into(), text);
    });
    cx.run_until_parked();
    tree(cx);
    let row = cx.debug_bounds("document-plan-0").unwrap();
    let facts = cx.debug_bounds("file-facts-0").unwrap();
    assert!(row.right() <= facts.left(), "the path covers the counts");
    let y = row.top() + px(10.);
    let (from, to) = (point(row.left(), y), point(row.right() - px(1.), y));
    cx.simulate_mouse_down(from, Left, Modifiers::default());
    cx.simulate_mouse_move(to, Left, Modifiers::default());
    cx.simulate_mouse_up(to, Left, Modifiers::default());
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-c"
    } else {
        "ctrl-c"
    });
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    assert!(copied.is_some_and(|text| text.ends_with("é/retry.go") && path.ends_with(&text)));
}
