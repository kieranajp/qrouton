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
use std::path::PathBuf;
use tokio::sync::watch;

fn setup(
    cx: &mut TestAppContext,
) -> (
    Entity<Workbench>,
    watch::Sender<View>,
    &mut VisualTestContext,
) {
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
    let (sender, updates) = watch::channel(view);
    let (root, cx) = cx.add_window_view(|window, cx| Workbench::new(commands, updates, window, cx));
    (root, sender, cx)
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
