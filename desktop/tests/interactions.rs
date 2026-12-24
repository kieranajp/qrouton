use gpui::{Entity, EntityInputHandler, Keystroke, TestAppContext, VisualTestContext};
use prost::Message;
use qrouton_gpui::{
    commands::{Address, Destination, Shortcut, shortcut},
    document::Reader,
    overview::{brief_lines, changes, hierarchy},
    session::{self, Mode, State, View},
    terminal::{Size, Terminal},
    window::Workbench,
};
use qrouton_rpc::v1::{AgentNode, ChromeFields, Document, RepoStat, SessionRow, Tab};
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
    assert_eq!(notifications.get(), 1);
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

#[gpui::test]
fn switcher_contains_tab_and_find_and_cancel_restores_the_draft_target(cx: &mut TestAppContext) {
    let (root, _sender, cx) = setup(cx);
    let origin = root.read_with(cx, |w, _| w.address());
    cx.simulate_keystrokes(SWITCH);
    cx.simulate_keystrokes("tab");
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
    sender.send_modify(|view| {
        view.selection = 1;
        view.notice = Some("Unavailable".into());
        view.surfaces.tabs.push(Tab {
            id: "tests".into(),
            kind: "terminal".into(),
            status: "failed".into(),
            ..Default::default()
        });
    });
    cx.run_until_parked();
    assert!(
        matches!(root.read_with(cx,|w,_|w.address().destination),Destination::Terminal(t) if t.id=="provider")
    );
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
    let key = |s, terminal, mac| shortcut(&Keystroke::parse(s).unwrap(), terminal, mac);
    for command in ["ctrl-k", "ctrl-f", "ctrl-w", "ctrl-c"] {
        assert_eq!(key(command, true, false), None);
        assert_eq!(key(command, true, true), None);
    }
    assert_eq!(key("ctrl-k", false, false), Some(Shortcut::Switch));
    assert_eq!(key("ctrl-shift-f", true, false), Some(Shortcut::Find));
    assert_eq!(key("cmd-f", true, true), Some(Shortcut::Find));
}

#[test]
fn legacy_digest_and_literal_brief_do_not_confuse_markdown_headings() {
    let fields =
        ChromeFields::decode(&[0xba, 0x01, 0x05, 0x0a, 0x03, b'#', b' ', b'X'][..]).unwrap();
    let mut brief = fields.session_brief.unwrap();
    assert_eq!(brief_lines(&brief).next(), Some((true, "X")));
    brief.plain_text = true;
    assert_eq!(brief_lines(&brief).next(), Some((false, "# X")));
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

fn focused(cx: &mut VisualTestContext) -> String {
    let t = tree(cx);
    t["nodes"][t["gpui_focus"].as_str().expect("focus")]["aria"]["label"]
        .as_str()
        .unwrap()
        .to_string()
}

fn press(cx: &mut VisualTestContext, key: &'static str) {
    cx.simulate_keystrokes(key);
    cx.simulate_event(gpui::KeyUpEvent {
        keystroke: Keystroke::parse(key).unwrap(),
    });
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
    assert_eq!(focused(cx), qrouton_gpui::strings::TITLE);
    // The test worker is disconnected, so a PTY write produces a queue warning.
    assert!(cx.debug_bounds("workbench-notice").is_some());
    cx.simulate_keystrokes("f6");
    assert_eq!(focused(cx), "Switch session");
    cx.simulate_keystrokes("tab tab");
    assert_eq!(focused(cx), "Settings and Quit");
    cx.simulate_keystrokes("shift-tab");
    assert_eq!(focused(cx), "Switch session");
    press(cx, "enter");
    cx.simulate_keystrokes("tab");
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
    click(cx, "find");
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
        assert_eq!(focused(cx), qrouton_gpui::strings::TITLE);
        assert_eq!(root.read_with(cx, |w, _| w.address()), origin);
        assert!(cx.debug_bounds("workbench-notice").is_none());
    }
}

#[gpui::test]
fn cancelling_a_keyboard_close_returns_to_the_close_key_before_typing(cx: &mut TestAppContext) {
    let (_root, _sender, cx) = running_job(cx);
    cx.simulate_keystrokes("f6");
    let stops = tree(cx)["nodes"].as_object().unwrap().len();
    for _ in 0..stops {
        if focused(cx) == "Close tab" {
            break;
        }
        cx.simulate_keystrokes("tab");
    }
    assert_eq!(focused(cx), "Close tab");
    for key in ["escape", "enter"] {
        press(cx, "enter");
        assert_eq!(focused(cx), "Keep open");
        press(cx, key);
        assert_eq!(focused(cx), "Close tab");
    }
    cx.simulate_keystrokes("escape");
    assert_eq!(focused(cx), qrouton_gpui::strings::TITLE);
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
    assert_eq!(focused(cx), qrouton_gpui::strings::TITLE);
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
        assert_eq!(focused(cx), qrouton_gpui::strings::TITLE);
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
    click(cx, "copy-document");
    accessible(&tree(cx), "Button", "Copied");
    assert_eq!(
        cx.read_from_clipboard().unwrap().text().as_deref(),
        Some("# Deployment")
    );
    assert_eq!(root.read_with(cx, |w, _| w.address()), origin);
}

#[gpui::test]
fn held_enter_cannot_release_a_replacement_grant(cx: &mut TestAppContext) {
    let (_root, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    let mut term = Terminal::new("provider".into(), "one".into(), Size::default());
    term.output(&qrouton_rpc::v1::TerminalOutput {
        terminal_id: "provider".into(),
        lifetime: "one".into(),
        data: vec![b'x'],
        replay: true,
        ..Default::default()
    });
    term.pane.target.generation = 3;
    sender.send_modify(|v| v.panes[0] = term.pane);
    cx.run_until_parked();
    tree(cx);
    cx.simulate_keystrokes("f6 tab tab");
    assert_eq!(focused(cx), "Release");
    cx.simulate_keystrokes("enter");
    sender.send_modify(|v| v.panes[0].target.generation += 1);
    cx.run_until_parked();
    tree(cx);
    cx.simulate_event(gpui::KeyUpEvent {
        keystroke: Keystroke::parse("enter").unwrap(),
    });
    assert_eq!(focused(cx), qrouton_gpui::strings::TITLE);
    assert!(cx.debug_bounds("workbench-notice").is_none());
    cx.simulate_keystrokes("f6 tab tab");
    assert_eq!(focused(cx), "Release");
    press(cx, "enter");
    tree(cx);
    assert!(cx.debug_bounds("workbench-notice").is_some());
}

#[gpui::test]
fn observer_menu_keeps_copy_and_excludes_unavailable_paste_from_click_and_traversal(
    cx: &mut TestAppContext,
) {
    let (_root, sender, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    sender.send_modify(|v| {
        v.panes[0].target.generation = 0;
        v.panes[0].started = true;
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
    click(cx, "Paste");
    cx.simulate_keystrokes("tab");
    assert_eq!(focused(cx), "Copy");
    cx.simulate_keystrokes("tab");
    assert_eq!(focused(cx), "Copy");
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
            text: "hello".into(),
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
    click(cx, "brief");
    assert!(!expanded(cx));
    cx.simulate_keystrokes("shift-f6");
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
    for _ in 0..15 {
        cx.simulate_keystrokes("tab");
    }
    assert_eq!(focused(cx), "project-11, Unknown");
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
    assert!(root.read_with(cx, |w, _| w.selected_session() == Some("")));
    cx.simulate_keystrokes("tab");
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
    cx.simulate_keystrokes("tab");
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
    assert_eq!(focused(cx), qrouton_gpui::strings::TITLE);
    assert!(!root.read_with(cx, |w, _| w.searching()));
    assert!(cx.debug_bounds("end-find").is_none());
    cx.simulate_keystrokes(FIND);
    assert_eq!(
        accessible(&tree(cx), "Status", "Find matches")["value"],
        "0 of 0"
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
