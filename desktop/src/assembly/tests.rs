use super::*;
use crate::{
    commands::{Destination, Intent, Layer, Popup, Shortcut},
    machines::Leave,
    session::{Sent, View, channels},
    tabs::Decision,
    terminal::{Size, Terminal},
    window::Keyboard,
};
use gpui::{EntityInputHandler, TestAppContext, VisualTestContext, point, px, size};
use std::{path::PathBuf, sync::Arc};

pub(crate) struct Bench {
    pub root: Entity<Workbench>,
    pub sent: Sent,
    sender: tokio::sync::watch::Sender<Arc<View>>,
    _runtime: tokio::runtime::Runtime,
}

impl Bench {
    /// A session with its agent on the left and a shell in front on the right.
    pub fn open(cx: &mut TestAppContext) -> (Self, &mut VisualTestContext) {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let (mut commands, _, _task) = channels(PathBuf::new().into(), Mode::Normal);
        let sent = Sent::new(&mut commands);
        let mut view = View {
            status: State::Connected,
            rpc: Some(Rpc::unreachable(&runtime)),
            active: "agent".into(),
            ..Default::default()
        };
        view.chrome.slug = "first".into();
        view.chrome.terminal = "agent".into();
        view.chrome.sessions = ["first", "second"]
            .map(|slug| v1::SessionRow {
                slug: slug.into(),
                name: slug.into(),
                ..Default::default()
            })
            .to_vec();
        for id in ["agent", "shell"] {
            let mut terminal = Terminal::new(id.into(), id.into(), Size::default());
            terminal.output(&v1::TerminalOutput {
                terminal_id: id.into(),
                lifetime: id.into(),
                replay: true,
                // Asks for every pointer movement and wheel turn.
                data: "\x1b[?1003h\x1b[?1006h".into(),
                ..Default::default()
            });
            terminal.pane.target.generation = 1;
            view.panes.push(terminal.pane);
        }
        for (id, kind) in [("shell", "terminal"), ("plan", "document")] {
            view.surfaces.tabs.push(v1::Tab {
                id: id.into(),
                kind: kind.into(),
                label: id.into(),
                ..Default::default()
            });
        }
        view.surfaces.selected = "shell".into();
        let (sender, updates) = tokio::sync::watch::channel(Arc::new(view));
        let (root, cx) =
            cx.add_window_view(|window, cx| Workbench::new(commands, updates, window, cx));
        cx.simulate_resize(size(px(1440.), px(900.)));
        let bench = Self {
            root,
            sent,
            sender,
            _runtime: runtime,
        };
        bench.draw(cx);
        (bench, cx)
    }

    pub fn draw(&self, cx: &mut VisualTestContext) {
        for _ in 0..3 {
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear(cx));
        }
    }

    pub fn change(&self, cx: &mut VisualTestContext, change: impl FnOnce(&mut View)) {
        self.sender.send_modify(|view| change(Arc::make_mut(view)));
        self.draw(cx);
    }

    pub fn new_session(&self, cx: &mut VisualTestContext) {
        self.root
            .update(cx, |w, cx| w.sample_draft("", "", vec![], &[], false, cx));
        self.draw(cx);
    }

    /// Puts a deck of three slides in front on the right.
    fn deck(&self, cx: &mut VisualTestContext) {
        let deck = v1::Document {
            deck: true,
            format: "markdown".into(),
            text: "---\nmarp: true\n---\n# One\n\n---\n\n# Two\n\n---\n\n# Three\n".into(),
            ..Default::default()
        };
        self.change(cx, |view| {
            view.documents.insert("plan".into(), deck.into());
            view.surfaces.selected = "plan".into();
        });
    }

    fn dialog(&self, cx: &mut VisualTestContext) -> Entity<Dialog> {
        let dialog = |w: &Workbench, _: &gpui::App| w.assembly.dialog.clone();
        self.root.read_with(cx, dialog).expect("a form")
    }

    fn name_focused(&self, cx: &mut VisualTestContext) -> bool {
        let dialog = self.dialog(cx);
        let name = dialog.read_with(cx, |d, cx| d.name.read(cx).focus.clone());
        cx.update(|window, _| name.is_focused(window))
    }

    fn inside(&self, cx: &mut VisualTestContext) -> bool {
        let frame = self.dialog(cx).read_with(cx, |d, _| d.frame.clone());
        cx.update(|window, cx| frame.contains_focused(window, cx))
    }

    fn cancel(&self, cx: &mut VisualTestContext) {
        cx.simulate_keystrokes("escape");
        self.draw(cx);
        assert!(!self.root.read_with(cx, |w, _| w.form_open()));
    }

    pub fn typed(&mut self, cx: &mut VisualTestContext) -> Vec<String> {
        self.sent.take();
        cx.simulate_input("x");
        self.sent.take()
    }
}

fn slide(cx: &mut VisualTestContext) -> Option<usize> {
    ["slide-1", "slide-2", "slide-3"]
        .iter()
        .position(|id| cx.debug_bounds(id).is_some())
        .map(|at| at + 1)
}

/// The accessibility tree of the last frame.
fn tree(cx: &mut VisualTestContext) -> serde_json::Value {
    cx.update(|window, cx| {
        window.draw(cx).clear(cx);
        serde_json::from_str(&window.debug_a11y_tree_json().unwrap()).unwrap()
    })
}

fn named(node: &serde_json::Value, id: &str) -> bool {
    node["element_id"]
        .as_str()
        .is_some_and(|found| found.contains(&format!("\"{id}\"")))
}

// Catches keys, pastes, input methods or the pointer leaking through a form.
#[gpui::test]
fn keys_typed_over_a_form_never_reach_the_terminal(cx: &mut TestAppContext) {
    let (mut bench, cx) = Bench::open(cx);
    assert_eq!(bench.typed(cx), ["agent x"]);
    let grid = cx.debug_bounds("grid-agent").unwrap();
    let corner = grid.origin + point(px(4.), px(4.));
    let scroll = |cx: &mut VisualTestContext| {
        cx.simulate_mouse_move(corner, None, Default::default());
        cx.simulate_event(gpui::ScrollEvent {
            position: corner,
            delta: gpui::ScrollDelta::Lines(point(0., 3.)),
            ..Default::default()
        });
    };
    scroll(cx);
    assert!(bench.sent.take().contains(&"agent mouse".into()));

    bench.new_session(cx);
    assert!(bench.name_focused(cx));
    cx.simulate_input("Late refunds");
    cx.simulate_keystrokes("ctrl-c up ctrl-shift-v shift-tab enter f6");
    scroll(cx);
    cx.simulate_click(corner, Default::default());
    cx.update(|window, cx| {
        bench.root.update(cx, |w, cx| {
            assert_eq!(w.address().destination, Destination::Blocked);
            w.replace_text_in_range(None, "late commit", window, cx);
            w.replace_and_mark_text_in_range(None, "late preedit", None, window, cx);
            w.paste(gpui::ClipboardItem::new_string("pasted".into()), window, cx);
        })
    });
    assert_eq!(bench.sent.take(), Vec::<String>::new());
    let name = bench.dialog(cx).read_with(cx, |d, _| d.name.clone());
    assert_eq!(
        name.read_with(cx, |field, _| field.text().to_owned()),
        "Late refunds"
    );
}

// Catches a deck behind a form turning its slides, starting a talk or keeping the keyboard.
#[gpui::test]
fn a_deck_behind_a_form_takes_no_input_and_gets_its_keys_back(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::open(cx);
    bench.deck(cx);
    let click = |cx: &mut VisualTestContext, id| {
        let at = cx.debug_bounds(id).unwrap().center();
        cx.simulate_click(at, Default::default());
    };
    click(cx, "slides-next");
    bench.draw(cx);
    assert_eq!(slide(cx), Some(2));

    bench.new_session(cx);
    assert!(bench.name_focused(cx));
    assert!(bench.root.read_with(cx, |w, _| w.layer() == Layer::Form));
    cx.simulate_keystrokes("left right space");
    for id in ["slides-prev", "slides-present", "slide-2"] {
        click(cx, id);
        bench.draw(cx);
        assert_eq!(slide(cx), Some(2), "{id}");
        assert!(cx.debug_bounds("presentation").is_none(), "{id}");
        assert!(bench.name_focused(cx), "{id}");
    }

    bench.cancel(cx);
    cx.simulate_keystrokes("left");
    bench.draw(cx);
    assert_eq!(slide(cx), Some(1));
}

// Catches a form the agent opens behind a talk freezing the slides or taking the talk's keys.
#[gpui::test]
fn a_form_opened_during_a_talk_waits_until_the_talk_stops(cx: &mut TestAppContext) {
    let (mut bench, cx) = Bench::open(cx);
    bench.deck(cx);
    let present = cx.debug_bounds("slides-present").unwrap().center();
    cx.simulate_click(present, Default::default());
    bench.draw(cx);
    bench.new_session(cx);
    assert!(cx.debug_bounds("presentation").is_some());
    assert!(!bench.inside(cx));

    cx.simulate_keystrokes("right");
    bench.draw(cx);
    assert_eq!(slide(cx), Some(2));
    cx.simulate_click(point(px(300.), px(300.)), Default::default());
    bench.draw(cx);
    assert_eq!(slide(cx), Some(3));
    cx.simulate_mouse_move(point(px(310.), px(300.)), None, Default::default());
    bench.draw(cx);
    let back = cx.debug_bounds("present-prev").unwrap().center();
    cx.simulate_click(back, Default::default());
    bench.draw(cx);
    assert_eq!(slide(cx), Some(2));

    bench.sent.take();
    cx.simulate_keystrokes("escape");
    bench.draw(cx);
    assert!(cx.debug_bounds("presentation").is_none());
    assert!(bench.name_focused(cx));
    cx.simulate_input("Late refunds");
    let name = bench.dialog(cx).read_with(cx, |d, _| d.name.clone());
    assert_eq!(
        name.read_with(cx, |field, _| field.text().to_owned()),
        "Late refunds"
    );
    assert!(
        !bench
            .sent
            .take()
            .iter()
            .any(|sent| sent.starts_with("agent"))
    );
    bench.cancel(cx);
    assert_eq!(bench.typed(cx), ["agent x"]);
}

// Catches a control of the session behind taking focus while a form is open.
#[gpui::test]
fn tab_stays_inside_the_form_while_the_session_is_drawn(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::open(cx);
    bench.new_session(cx);
    let grid = cx.debug_bounds("grid-agent").unwrap();
    cx.simulate_click(grid.origin, Default::default());
    bench.draw(cx);
    assert!(bench.name_focused(cx));
    for key in ["tab", "shift-tab"] {
        for step in 0..30 {
            cx.simulate_keystrokes(key);
            assert!(bench.inside(cx), "{key} {step}");
            bench.draw(cx);
            assert!(bench.inside(cx), "{key} {step}");
        }
    }
}

// Catches a new session's terminal staying deaf because a note was written before it.
#[gpui::test]
fn a_session_made_after_a_note_takes_the_keyboard(cx: &mut TestAppContext) {
    for finished in [true, false] {
        let (mut bench, cx) = Bench::open(cx);
        bench.change(cx, |view| view.surfaces.selected = "plan".into());
        bench.root.update(cx, |w, _| {
            (w.keyboard, w.writing) = (Keyboard::Document("plan".into()), true)
        });
        bench.new_session(cx);
        bench.change(cx, |view| {
            view.chrome.slug = "second".into();
            view.surfaces.selected = "shell".into();
        });
        bench.dialog(cx).update(cx, |d, cx| {
            d.finished = finished;
            cx.emit(Closed);
        });
        bench.draw(cx);
        assert_eq!(bench.typed(cx).is_empty(), !finished);
    }
}

// Catches Cancel leaving keys with nobody, or with something other than what had them.
#[gpui::test]
fn cancelling_a_form_returns_focus_to_where_it_was(cx: &mut TestAppContext) {
    let (mut bench, cx) = Bench::open(cx);
    bench.new_session(cx);
    bench.cancel(cx);
    assert_eq!(bench.typed(cx), ["agent x"]);

    // A document keeps its keys.
    bench.change(cx, |view| view.surfaces.selected = "plan".into());
    bench
        .root
        .update(cx, |w, _| w.keyboard = Keyboard::Document("plan".into()));
    bench.new_session(cx);
    bench.cancel(cx);
    assert_eq!(bench.typed(cx), Vec::<String>::new());
    assert_eq!(
        bench.root.read_with(cx, |w, _| w.address().destination),
        Destination::Document("plan".into())
    );

    // A control reached by keyboard gets focus back.
    bench.root.update(cx, |w, _| w.keyboard = Keyboard::None);
    cx.simulate_keystrokes("f6");
    let control = cx.update(|window, cx| window.focused(cx)).unwrap();
    assert!(!bench.root.read_with(cx, |w, _| w.focus == control));
    bench.new_session(cx);
    assert!(bench.name_focused(cx));
    bench.cancel(cx);
    assert!(cx.update(|window, _| control.is_focused(window)));
    assert!(bench.root.read_with(cx, |w, _| w.navigating));
}

// Catches keys going nowhere after the tab they went to closed, or another opened over it.
#[gpui::test]
fn cancelling_a_form_types_to_the_agent_once_the_old_tab_has_gone(cx: &mut TestAppContext) {
    let (mut bench, cx) = Bench::open(cx);
    bench.change(cx, |view| view.active = "shell".into());
    assert_eq!(bench.typed(cx), ["shell x"]);
    bench.new_session(cx);
    bench.change(cx, |view| {
        view.surfaces.tabs.retain(|tab| tab.id != "shell");
        view.panes.retain(|pane| pane.target.id != "shell");
        view.surfaces.selected = "plan".into();
        view.selection += 1;
        view.terminal_focus += 1;
        view.active.clear();
    });
    assert!(bench.name_focused(cx));
    assert_eq!(bench.sent.take(), Vec::<String>::new());
    bench.cancel(cx);
    assert_eq!(bench.sent.take(), ["agent activate"]);
    assert_eq!(
        bench
            .root
            .read_with(cx, |w, _| w.view.surfaces.selected.clone()),
        "plan"
    );
    bench.change(cx, |view| view.active = "agent".into());
    assert_eq!(bench.typed(cx), ["agent x"]);
}

// Catches typing being dropped after Cancel until something else redraws the window.
#[gpui::test]
fn keys_reach_the_agent_at_once_when_the_control_that_opened_a_form_has_gone(
    cx: &mut TestAppContext,
) {
    let (mut bench, cx) = Bench::open(cx);
    bench.change(cx, |view| {
        view.surfaces.tabs.push(v1::Tab {
            id: "home".into(),
            kind: "overview".into(),
            ..Default::default()
        });
        view.surfaces.selected = "home".into();
    });
    cx.simulate_accessibility_activation();
    for step in 0.. {
        assert!(step < 60, "no key for adding repositories");
        cx.simulate_keystrokes("f6");
        let tree = tree(cx);
        let focus = tree["gpui_focus"].as_str().unwrap_or_default();
        if named(&tree["nodes"][focus], "add-repos") {
            break;
        }
    }
    bench.new_session(cx);
    bench.change(cx, |view| view.surfaces.selected = "plan".into());
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(bench.typed(cx), ["agent x"]);
}

// Catches a new session leaving keys on the control that opened the form.
#[gpui::test]
fn creating_a_session_types_to_its_agent(cx: &mut TestAppContext) {
    let (mut bench, cx) = Bench::open(cx);
    cx.simulate_keystrokes("f6");
    bench.new_session(cx);
    bench
        .dialog(cx)
        .update(cx, |dialog, cx| dialog.complete(Ok(()), cx));
    bench.draw(cx);
    assert!(!bench.root.read_with(cx, |w, _| w.form_open()));
    assert_eq!(bench.typed(cx), ["agent x"]);
}

// Catches a screen reader hearing the session behind an open form.
#[gpui::test]
fn a_form_hides_the_session_from_a_screen_reader(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::open(cx);
    cx.simulate_accessibility_activation();
    let hidden = |cx: &mut VisualTestContext| {
        let tree = tree(cx);
        let mut nodes = tree["nodes"].as_object().unwrap().values();
        nodes.any(|node| named(node, "content"))
    };
    assert!(!hidden(cx));
    bench.new_session(cx);
    assert!(hidden(cx));
    bench.cancel(cx);
    assert!(!hidden(cx));
}

// Catches a form changing the layout under it, which would resize the running program.
#[gpui::test]
fn opening_a_form_does_not_resize_the_terminal(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::open(cx);
    let before = (
        bench.sent.sizes(),
        cx.debug_bounds("grid-agent"),
        cx.debug_bounds("grid-shell"),
    );
    assert!(before.0.iter().all(Option::is_some));
    bench.new_session(cx);
    let during = (
        bench.sent.sizes(),
        cx.debug_bounds("grid-agent"),
        cx.debug_bounds("grid-shell"),
    );
    assert!(before == during);
    bench.cancel(cx);
    assert!(before.0 == bench.sent.sizes());
}

// Catches a menu or the switcher staying above a form that the agent opened.
#[gpui::test]
fn a_form_the_agent_opens_closes_menus_and_the_switcher(cx: &mut TestAppContext) {
    let (mut bench, cx) = Bench::open(cx);
    let ask = |view: &mut View, picker: &str| {
        view.chrome.picker = !picker.is_empty();
        view.chrome.picker_id = picker.into();
    };
    for (request, switcher) in [("one", false), ("two", true)] {
        bench.root.update(cx, |w, cx| {
            if switcher {
                w.open_switcher(cx);
            } else {
                w.popup = Some(Popup::Identity(None));
                cx.notify();
            }
        });
        bench.draw(cx);
        bench.change(cx, |view| ask(view, request));
        assert!(bench.inside(cx));
        assert!(
            bench
                .root
                .read_with(cx, |w, _| w.popup.is_none() && !w.searching())
        );
        bench.change(cx, |view| ask(view, ""));
        assert_eq!(bench.typed(cx), ["agent x"]);
    }
}

// Catches a form taking focus from a confirmation, or Tab reaching the form under it.
#[gpui::test]
fn a_confirmation_over_a_form_keeps_the_keys_until_it_closes(cx: &mut TestAppContext) {
    let (mut bench, cx) = Bench::open(cx);
    bench.root.update(cx, |w, cx| {
        w.confirm_action(
            Decision::Discard {
                leave: Leave::Close,
            },
            cx,
        )
    });
    let keep = bench
        .root
        .read_with(cx, |w, _| w.confirm.as_ref().unwrap().keep.clone());
    cx.update(|window, cx| keep.focus(window, cx));
    bench.new_session(cx);
    assert!(cx.update(|window, _| keep.is_focused(window)));
    for key in ["tab", "tab", "shift-tab", "shift-tab"] {
        cx.simulate_keystrokes(key);
        bench.draw(cx);
        assert!(!bench.inside(cx), "{key}");
    }
    assert!(cx.update(|window, _| keep.is_focused(window)));
    cx.simulate_keystrokes("escape");
    bench.draw(cx);
    assert!(bench.name_focused(cx));
    bench.cancel(cx);
    assert_eq!(bench.typed(cx), ["agent x"]);
}

/// Holds Escape for three repeats. `marked` is false where a repeat arrives as a fresh press.
fn hold_escape(bench: &Bench, marked: bool, cx: &mut VisualTestContext) {
    bench.root.update(cx, |w, _| w.infer_held_keys(!marked));
    for repeat in 0..4 {
        cx.simulate_event(gpui::KeyDownEvent {
            keystroke: gpui::Keystroke::parse("escape").unwrap(),
            is_held: marked && repeat > 0,
            prefer_character_input: false,
        });
        bench.draw(cx);
    }
}

fn release_escape(cx: &mut VisualTestContext) {
    let keystroke = gpui::Keystroke::parse("escape").unwrap();
    cx.simulate_event(gpui::KeyUpEvent { keystroke });
}

// Catches a key that closed something interrupting the agent before it is released.
#[gpui::test]
fn a_key_held_while_something_closes_never_reaches_the_terminal(cx: &mut TestAppContext) {
    let (mut bench, cx) = Bench::open(cx);
    let plan = v1::Document {
        format: "markdown".into(),
        text: "# Plan".into(),
        ..Default::default()
    };
    bench.change(cx, |view| {
        view.documents.insert("plan".into(), plan.into());
        view.surfaces.selected = "plan".into();
    });
    for marked in [true, false] {
        for over in ["form", "dialog", "switcher", "menu", "find", "document"] {
            if over == "form" {
                bench.new_session(cx);
            } else {
                cx.update(|window, cx| {
                    bench.root.update(cx, |w, cx| match over {
                        "dialog" => w.confirm_action(
                            Decision::Discard {
                                leave: Leave::Close,
                            },
                            cx,
                        ),
                        "switcher" => w.open_switcher(cx),
                        "menu" => w.popup = Some(Popup::Identity(None)),
                        "find" => w.run(Intent::Find("plan".into()), window, cx),
                        _ => w.keyboard = Keyboard::Document("plan".into()),
                    });
                    bench.root.update(cx, |_, cx| cx.notify());
                });
            }
            bench.draw(cx);
            let terminal = |cx: &mut VisualTestContext| {
                bench.root.read_with(cx, |w, _| {
                    w.layer() == Layer::Workbench
                        && matches!(w.address().destination, Destination::Terminal(_))
                })
            };
            assert!(!terminal(cx), "{over}");
            bench.sent.take();
            hold_escape(&bench, marked, cx);
            assert!(terminal(cx), "{over}");
            assert_eq!(bench.sent.take(), Vec::<String>::new(), "{over} {marked}");

            release_escape(cx);
            cx.simulate_keystrokes("escape");
            assert_eq!(bench.sent.take(), ["agent \\x1b"], "{over} {marked}");
            release_escape(cx);
        }
    }
}

// Catches one long press clearing a form's search and then closing the form.
#[gpui::test]
fn escape_held_in_a_form_steps_back_once(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::open(cx);
    for marked in [true, false] {
        bench.new_session(cx);
        let search = cx.debug_bounds("search").unwrap().center();
        cx.simulate_click(search, Default::default());
        cx.simulate_input("a");
        bench.draw(cx);
        hold_escape(&bench, marked, cx);
        assert!(bench.root.read_with(cx, |w, _| w.form_open()), "{marked}");
        release_escape(cx);
        cx.simulate_keystrokes("escape");
        assert!(!bench.root.read_with(cx, |w, _| w.form_open()), "{marked}");
        release_escape(cx);
    }
}

// Catches a key held in a terminal no longer repeating there.
#[gpui::test]
fn a_key_held_in_a_terminal_repeats(cx: &mut TestAppContext) {
    let (mut bench, cx) = Bench::open(cx);
    for marked in [true, false] {
        bench.sent.take();
        hold_escape(&bench, marked, cx);
        assert_eq!(bench.sent.take(), ["agent \\x1b"; 4]);
        release_escape(cx);
    }
}

// Catches Escape held to stop a talk also closing or turning back what waited behind it.
#[gpui::test]
fn escape_held_to_stop_a_talk_leaves_what_waited_behind_it(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::open(cx);
    bench.deck(cx);
    for marked in [true, false] {
        for tour in [false, true] {
            let present = cx.debug_bounds("slides-present").unwrap().center();
            cx.simulate_click(present, Default::default());
            bench.draw(cx);
            let rpc = bench.root.read_with(cx, |w, _| w.view.rpc.clone().unwrap());
            let setup = cx.new(|cx| match tour {
                true => crate::setup::Setup::sample(rpc, 2, cx),
                false => crate::setup::Setup::sample_move(rpc, false, cx),
            });
            bench.root.update(cx, |w, cx| {
                w.setup = Some(setup.clone());
                cx.notify();
            });
            bench.draw(cx);
            hold_escape(&bench, marked, cx);
            assert!(cx.debug_bounds("presentation").is_none());
            assert!(bench.root.read_with(cx, |w, _| w.setup.is_some()));
            assert_eq!(setup.read_with(cx, |s, _| s.page), if tour { 2 } else { 0 });
            release_escape(cx);
            bench.root.update(cx, |w, cx| {
                w.setup = None;
                cx.notify();
            });
            bench.draw(cx);
        }
    }
}

// Catches Escape held to answer a question about closing also stopping the talk under it.
#[gpui::test]
fn escape_held_to_dismiss_a_question_leaves_the_talk_running(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::open(cx);
    bench.deck(cx);
    let present = cx.debug_bounds("slides-present").unwrap().center();
    cx.simulate_click(present, Default::default());
    bench.draw(cx);
    for marked in [true, false] {
        bench.root.update(cx, |w, cx| {
            w.confirm_action(
                Decision::Discard {
                    leave: Leave::Close,
                },
                cx,
            )
        });
        bench.draw(cx);
        hold_escape(&bench, marked, cx);
        assert!(bench.root.read_with(cx, |w, _| w.confirm.is_none()));
        assert!(cx.debug_bounds("presentation").is_some());
        release_escape(cx);
    }
}

// Catches a form that comes back after a lost connection without its field focused.
#[gpui::test]
fn a_form_takes_its_field_back_after_the_daemon_reconnects(cx: &mut TestAppContext) {
    let (mut bench, cx) = Bench::open(cx);
    bench.new_session(cx);
    bench.change(cx, |view| view.status = State::Error("gone".into()));
    assert_eq!(bench.typed(cx), Vec::<String>::new());
    bench.change(cx, |view| view.status = State::Connected);
    assert!(bench.name_focused(cx));
    assert_eq!(bench.typed(cx), Vec::<String>::new());

    // A replaced daemon ends the form.
    bench.change(cx, |view| {
        view.rpc.as_mut().unwrap().identity.instance = "replaced".into()
    });
    assert!(!bench.root.read_with(cx, |w, _| w.form_open()));
    assert_eq!(bench.typed(cx), ["agent x"]);
}

// Catches a removed session leaving its form open, or a new session's agent without the keys.
#[gpui::test]
fn a_switch_under_a_form_forgets_the_control_that_opened_it(cx: &mut TestAppContext) {
    let (mut bench, cx) = Bench::open(cx);
    cx.simulate_keystrokes("f6");
    bench.root.update(cx, |w, cx| w.add_repos(cx));
    bench.draw(cx);
    assert!(bench.inside(cx));
    bench.change(cx, |view| {
        view.chrome.sessions.remove(0);
        view.chrome.slug = "second".into();
        view.selection += 1;
    });
    assert!(!bench.root.read_with(cx, |w, _| w.form_open()));
    assert!(!bench.root.read_with(cx, |w, _| w.navigating));
    assert_eq!(bench.typed(cx), ["agent x"]);
}

// Catches New session after the tour staying empty, and an owner with no repositories being
// fetched again and again.
#[gpui::test]
fn an_empty_repository_list_fetches_once(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::open(cx);
    bench.new_session(cx);
    let dialog = bench.dialog(cx);
    let cached = |list: Vec<v1::Repository>, owned, cx: &mut VisualTestContext| {
        dialog.update(cx, |d, cx| {
            d.cached(list, owned, cx);
            d.repos.refreshing
        })
    };
    assert!(!cached(vec![], false, cx));
    assert!(!cached(vec![Default::default()], true, cx));
    assert!(cached(vec![], true, cx));
    dialog.update(cx, |d, _| {
        d.repos.refresh(&v1::RepositoryRefresh {
            generation: 1,
            state: "complete".into(),
            ..Default::default()
        })
    });
    assert!(!cached(vec![], true, cx));
}

// Catches a failed refresh that says nothing or hides its reason, and a notice that stays
// while the next one runs.
#[gpui::test]
fn a_failed_refresh_says_so_until_the_next_one(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::open(cx);
    bench.new_session(cx);
    let dialog = bench.dialog(cx);
    let news = |generation, state: &str, error: &str, cx: &mut VisualTestContext| {
        dialog.update(cx, |d, cx| {
            d.repos.refresh(&v1::RepositoryRefresh {
                generation,
                state: state.into(),
                error: error.into(),
                ..Default::default()
            });
            cx.notify()
        });
        bench.draw(cx);
        cx.debug_bounds("repos-refresh-failed").is_some()
    };
    assert!(
        !news(1, "failed", "502 from GitHub", cx),
        "still refreshing"
    );
    assert!(news(1, "complete", "", cx));
    let reason = dialog.read_with(cx, |d, _| d.repos.refresh_error.clone());
    assert_eq!(reason, "502 from GitHub");
    assert!(!news(2, "started", "", cx));
    assert!(!news(2, "complete", "", cx));
}

// Catches a ticket from another window replacing a form in use, or being lost.
#[gpui::test]
fn a_ticket_waits_for_the_open_form_to_close(cx: &mut TestAppContext) {
    let (mut bench, cx) = Bench::open(cx);
    bench.new_session(cx);
    let first = bench.dialog(cx);
    bench.root.update(cx, |w, cx| {
        w.ticket = Some("LIN-1".into());
        w.offer_ticket(cx);
    });
    bench.draw(cx);
    assert!(bench.dialog(cx) == first);
    cx.simulate_keystrokes("escape");
    bench.draw(cx);
    let second = bench.dialog(cx);
    assert!(second != first && bench.inside(cx));
    second.update(cx, |d, _| d.busy = None);
    bench.cancel(cx);
    assert_eq!(bench.typed(cx), ["agent x"]);
}

// Catches Documents covering Switch to guided, which it did in windows about 1440 wide.
#[gpui::test]
fn switch_to_guided_sits_below_documents_at_every_width(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::open(cx);
    bench.change(cx, |view| view.chrome.mode = "Open-ended".into());
    for width in [640., 760., 1100., 1440., 1908., 2600.] {
        cx.simulate_resize(size(px(width), px(900.)));
        bench.draw(cx);
        let documents = cx.debug_bounds("documents").unwrap();
        let guide = cx.debug_bounds("guide").unwrap();
        assert!(guide.top() >= documents.bottom(), "{width}");
    }
}

fn guided(phase: &str, error: &str) -> Option<v1::GuidedSwitch> {
    Some(v1::GuidedSwitch {
        phase: phase.into(),
        error: error.into(),
    })
}

impl Bench {
    /// The dialog that the header's key opens, on a daemon of the same release.
    fn guide(&self, cx: &mut VisualTestContext) -> Entity<Dialog> {
        self.change(cx, |view| view.chrome.mode = "Open-ended".into());
        click(cx, "guide");
        self.draw(cx);
        let dialog = self.dialog(cx);
        dialog.update(cx, |d, cx| {
            d.busy = None;
            d.ready = true;
            d.rpc.identity.build = "1.2.3".into();
            d.repos.available = repositories(3);
            cx.notify();
        });
        self.draw(cx);
        dialog
    }
}

// Catches the copy step coming back, a switch that needs a repository, and a second press asking twice.
#[gpui::test]
fn switch_to_guided_opens_on_repositories_and_asks_once_with_none_picked(cx: &mut TestAppContext) {
    let (mut bench, cx) = Bench::open(cx);
    cx.simulate_accessibility_activation();
    let dialog = bench.guide(cx);
    let shown = tree(cx).to_string();
    assert!(shown.contains("repo-00") && !shown.contains("Copy request"));
    assert!(cx.debug_bounds("guided-warning").is_some());
    bench.sent.take();
    dialog.update(cx, |d, cx| {
        d.ask("1.2.3", cx);
        d.next(cx);
    });
    bench.draw(cx);
    assert_eq!(bench.sent.take(), ["first guide"]);
}

// Catches the agent's terminal being taken from another window for a switch that can't happen.
#[gpui::test]
fn a_mismatched_build_is_refused_before_control_is_taken(cx: &mut TestAppContext) {
    let (mut bench, cx) = Bench::open(cx);
    let dialog = bench.guide(cx);
    bench.sent.take();
    dialog.update(cx, |d, cx| d.ask("1.2.4", cx));
    bench.draw(cx);
    assert_eq!(bench.sent.take(), Vec::<String>::new());
    assert!(dialog.read_with(cx, |d, _| d.busy.is_none()
        && d.error == strings::guided_mismatch(None)));
}

// Catches a refusal that loses the picks, and a lost reply that reads as nothing sent.
#[gpui::test]
fn a_refused_switch_keeps_its_picks_and_a_lost_reply_says_so(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::open(cx);
    let dialog = bench.guide(cx);
    let refused = "The agent is still working.";
    for (answer, says) in [
        (Some(Err(Status::failed_precondition(refused))), refused),
        (Some(Err(Status::unavailable("gone"))), strings::MAYBE_ASKED),
        (
            Some(Err(Status::deadline_exceeded("slow"))),
            strings::MAYBE_ASKED,
        ),
        (None, strings::MAYBE_ASKED),
    ] {
        dialog.update(cx, |d, cx| {
            d.repos.input = Default::default();
            d.repos.toggle("harbour/repo-01".into());
            d.busy = Some(Busy::Asking);
            d.answered(answer, cx);
            assert_eq!(d.error, says);
            d.busy = None;
            assert_eq!(d.repos.input.repos[0].id, "harbour/repo-01");
        });
    }
    dialog.update(cx, |d, cx| {
        d.busy = Some(Busy::Asking);
        d.answered(Some(Ok(())), cx);
    });
    bench.draw(cx);
    assert!(!bench.root.read_with(cx, |w, _| w.form_open()));
}

// Catches a window that can't see or stop a switch, or hides why one failed.
#[gpui::test]
fn the_header_follows_a_switch_and_closes_a_dialog_for_the_same_one(cx: &mut TestAppContext) {
    use crate::session_menu::Operation;
    let (bench, cx) = Bench::open(cx);
    cx.simulate_accessibility_activation();
    bench.guide(cx);
    bench.change(cx, |view| view.chrome.guided = guided("writing", ""));
    assert!(!bench.root.read_with(cx, |w, _| w.form_open()));
    assert!(cx.debug_bounds("guide").is_none());
    click(cx, "stop-switch");
    let asked = |w: &Workbench, _: &gpui::App| w.asked.last().cloned();
    let stop = Some(("first".to_owned(), Operation::StopSwitch));
    assert!(bench.root.read_with(cx, asked) == stop);

    bench.change(cx, |view| view.chrome.guided = guided("switching", ""));
    assert!(cx.debug_bounds("stop-switch").is_none() && cx.debug_bounds("guide").is_none());

    bench.root.update(cx, |w, _| w.asked.clear());
    bench.change(cx, |view| {
        view.chrome.guided = guided("failed", "Couldn’t clone")
    });
    assert!(tree(cx).to_string().contains("Couldn’t clone"));
    click(cx, "switch-again");
    bench.draw(cx);
    let dialog = bench.dialog(cx);
    assert!(dialog.read_with(cx, |d, _| d.asks && d.error == "Couldn’t clone"));
    assert!(bench.root.read_with(cx, asked) == stop);
}

fn account(id: &str, profile: &str) -> v1::Runner {
    v1::Runner {
        id: id.into(),
        label: id.into(),
        profile: profile.into(),
        profile_label: profile.into(),
        installed: true,
    }
}

impl Bench {
    /// The second step of a draft with every field filled, and `work` chosen of three accounts.
    fn filled_draft(&self, cx: &mut VisualTestContext) -> Entity<Dialog> {
        self.new_session(cx);
        let dialog = self.dialog(cx);
        dialog.update(cx, |d, cx| {
            for (field, text) in [
                (&d.name, "Late refunds"),
                (&d.description, "Refunds arrive twice."),
                (&d.branch, "late-refunds"),
            ] {
                field.update(cx, |field, cx| field.set(text.into(), cx));
            }
            d.ticket = "https://github.com/harbour/payments/issues/4".into();
            d.prefixes = vec!["feat".into(), "fix".into()];
            d.prefix = 1;
            d.repos.toggle("harbour/payments".into());
            d.guided = false;
            d.runners = vec![
                account("codex", ""),
                account("codex", "work"),
                account("codex", "home"),
            ];
            d.runner = 1;
            d.agent_step = true;
            d.focus = Some(d.agent_focus.clone());
            cx.notify();
        });
        self.draw(cx);
        dialog
    }

    /// How many times the form has asked for the accounts.
    pub fn asked(&self, cx: &mut VisualTestContext) -> u64 {
        self.dialog(cx).read_with(cx, |d, _| d.asked)
    }

    fn accounts_changed(&self, cx: &mut VisualTestContext) {
        self.root.update(cx, |w, cx| w.accounts_changed(cx));
        self.draw(cx);
    }

    /// Answers the form's latest request for the accounts.
    fn answer(&self, runners: Vec<v1::Runner>, cx: &mut VisualTestContext) {
        self.dialog(cx).update(cx, |d, cx| {
            d.refreshed(d.asked, Ok(runners), cx);
            cx.notify();
        });
        self.draw(cx);
    }
}

fn chosen(dialog: &Entity<Dialog>, cx: &mut VisualTestContext) -> (String, String) {
    let draft = dialog.read_with(cx, |d, cx| d.draft(cx));
    (draft.runner, draft.profile)
}

fn click(cx: &mut VisualTestContext, id: &'static str) {
    let at = cx.debug_bounds(id).expect(id).center();
    cx.simulate_click(at, Default::default());
}

fn repositories(count: usize) -> Vec<v1::Repository> {
    (0..count)
        .map(|n| v1::Repository {
            org: "harbour".into(),
            name: format!("repo-{n:02}"),
            ..Default::default()
        })
        .collect()
}

// Catches an issue's repository taking over the session's list, or losing the number typed.
#[gpui::test]
fn choosing_an_issue_repository_leaves_the_session_list_alone(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::open(cx);
    for (count, search) in [(12, false), (13, true)] {
        bench.new_session(cx);
        let dialog = bench.dialog(cx);
        dialog.update(cx, |d, cx| {
            d.repos.available = repositories(count);
            d.repos.toggle("harbour/repo-07".into());
            d.repos.toggle("harbour/repo-03".into());
            d.search
                .update(cx, |field, cx| field.set("repo".into(), cx));
            d.choose_source(Source::GitHub, cx);
            cx.notify();
        });
        bench.draw(cx);
        let list = |cx: &mut VisualTestContext| {
            dialog.read_with(cx, |d, _| (d.repos.input.clone(), d.query.clone()))
        };
        let before = list(cx);
        cx.simulate_input("42");
        let number = |cx: &mut VisualTestContext| {
            assert!(bench.name_focused(cx), "{count}");
            dialog.read_with(cx, |d, cx| {
                assert!(d.menu.is_none());
                assert_eq!(d.name.read(cx).text(), "42");
                d.github.clone()
            })
        };

        // Load asks for the repository. Escape leaves the menu and nothing else.
        click(cx, "load");
        bench.draw(cx);
        assert!(dialog.read_with(cx, |d, _| matches!(d.menu, Some(Menu::Issue(_)))));
        assert_eq!(cx.debug_bounds("menu-search").is_some(), search);
        let offered = dialog.read_with(cx, |d, cx| d.issue_repos(cx));
        assert_eq!(
            offered[..3],
            ["harbour/repo-07", "harbour/repo-03", "harbour/repo-00"]
        );
        cx.simulate_keystrokes("escape");
        bench.draw(cx);
        assert_eq!(number(cx), None);

        click(cx, "issue-repo");
        bench.draw(cx);
        if search {
            cx.simulate_input("-11");
            bench.draw(cx);
            cx.simulate_keystrokes("enter");
        } else {
            click(cx, "issue-harbour/repo-03");
        }
        bench.draw(cx);
        let chosen = if search {
            "harbour/repo-11"
        } else {
            "harbour/repo-03"
        };
        assert_eq!(number(cx).as_deref(), Some(chosen));
        assert!(list(cx) == before, "{count}");
        dialog.update(cx, |d, cx| d.choose_source(Source::Name, cx));
        // The first press clears the search on the right.
        for _ in 0..2 {
            bench.draw(cx);
            cx.simulate_keystrokes("escape");
        }
        bench.draw(cx);
        assert!(!bench.root.read_with(cx, |w, _| w.form_open()));
    }
}

// Catches keys that can't be pressed on a repository the session already edits.
#[gpui::test]
fn an_edited_repository_offers_no_role(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::open(cx);
    bench.root.update(cx, |w, cx| w.add_repos(cx));
    let dialog = bench.dialog(cx);
    dialog.update(cx, |d, cx| {
        d.busy = None;
        d.ready = true;
        d.repos.available = repositories(4);
        let held = |id: &str, role: &str| v1::HeldRepo {
            id: id.into(),
            role: role.into(),
            ..Default::default()
        };
        d.repos.loaded(vec![
            held("harbour/repo-00", "editing"),
            held("harbour/repo-01", "reference"),
        ]);
        d.repos.toggle("harbour/repo-02".into());
        cx.notify();
    });
    bench.draw(cx);
    for label in ["Edit", "Read only"] {
        let shown = |id: &str, cx: &mut VisualTestContext| {
            let key = format!("{label}-harbour/{id}");
            cx.debug_bounds(String::leak(key)).is_some()
        };
        assert!(!shown("repo-00", cx));
        assert!(shown("repo-01", cx) && shown("repo-02", cx));
    }
    click(cx, "Edit-harbour/repo-01");
    click(cx, "Read only-harbour/repo-02");
    click(cx, "pick-harbour/repo-00");
    bench.draw(cx);
    dialog.read_with(cx, |d, _| {
        assert_eq!(d.repos.input.upgrades, ["harbour/repo-01"]);
        assert_eq!(d.repos.input.repos.len(), 1);
        assert_eq!(d.repos.input.repos[0].role, "reference");
    });
}

const SETTINGS: &str = if cfg!(target_os = "macos") {
    "cmd-,"
} else {
    "ctrl-,"
};

// Catches a draft lost to Settings, or edits in Settings lost to Manage accounts.
#[gpui::test]
fn settings_opens_over_a_draft_and_leaves_it_alone(cx: &mut TestAppContext) {
    let (mut bench, cx) = Bench::open(cx);
    // A report that waits for review must not get in the way.
    bench.change(cx, |view| {
        crate::bug_report::tests::queue(&mut view.chrome, "pending")
    });
    let dialog = bench.filled_draft(cx);
    let draft = |cx: &mut VisualTestContext| {
        let state = |d: &Dialog, cx: &gpui::App| (d.draft(cx), d.agent_step, d.replaced);
        dialog.read_with(cx, state)
    };
    let before = draft(cx);
    assert!(
        before.0.runner == "codex" && before.0.repos.len() == 1 && before.0.mode == "assistant"
    );
    bench.sent.take();

    cx.simulate_keystrokes(SETTINGS);
    bench.draw(cx);
    let handle = bench.root.read_with(cx, |w, _| w.settings).expect("opened");
    let settings = handle.root(cx).unwrap();
    assert!(settings.read_with(cx, |s, _| s.page == Page::General));
    settings.update(cx, |s, cx| s.edit_for_test(cx));
    assert!(bench.inside(cx));

    click(cx, "manage-accounts");
    bench.draw(cx);
    assert!(bench.root.read_with(cx, |w, _| w.settings) == Some(handle));
    assert!(settings.read_with(cx, |s, cx| s.page == Page::Agents && s.dirty_for_test(cx)));

    handle
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    bench.draw(cx);
    assert!(bench.dialog(cx) == dialog && bench.inside(cx));
    assert!(draft(cx) == before);
    assert_eq!(bench.sent.take(), Vec::<String>::new());

    click(cx, "manage-accounts");
    bench.draw(cx);
    let again = bench.root.read_with(cx, |w, _| w.settings).unwrap();
    assert!(again != handle);
    let page = |s: &crate::settings::Settings, _: &gpui::App| s.page == Page::Agents;
    assert!(again.root(cx).unwrap().read_with(cx, page));
}

// Catches a choice kept by its place in the list, or a menu left open over a changed list.
#[gpui::test]
fn a_new_account_appears_and_the_choice_stays(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::open(cx);
    let dialog = bench.filled_draft(cx);
    let before = dialog.read_with(cx, |d, cx| d.draft(cx));
    let old = dialog.read_with(cx, |d, _| d.asked);
    bench.accounts_changed(cx);
    assert_eq!(dialog.read_with(cx, |d, _| d.asked), old + 1);
    click(cx, "runner");
    bench.draw(cx);
    assert!(dialog.read_with(cx, |d, _| matches!(d.menu, Some(Menu::Runners))));

    // A reply to an older request changes nothing.
    dialog.update(cx, |d, cx| d.refreshed(old, Ok(vec![]), cx));
    assert_eq!(dialog.read_with(cx, |d, _| d.runners.len()), 3);

    let mut renamed = account("codex", "work");
    renamed.profile_label = "Client".into();
    bench.answer(
        vec![
            account("claude", ""),
            account("codex", ""),
            account("codex", "fresh"),
            renamed,
            account("codex", "home"),
        ],
        cx,
    );
    assert!(before.profile == "work" && dialog.read_with(cx, |d, cx| d.draft(cx)) == before);
    assert!(dialog.read_with(cx, |d, _| d.menu.is_none() && !d.replaced));

    click(cx, "runner");
    bench.draw(cx);
    click(cx, "runner-codex/fresh");
    bench.draw(cx);
    assert_eq!(chosen(&dialog, cx), ("codex".into(), "fresh".into()));
}

// Catches a session created with an account that has gone, or with another one unannounced.
#[gpui::test]
fn deleting_the_chosen_account_falls_back_and_says_so(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::open(cx);
    let dialog = bench.filled_draft(cx);
    bench.accounts_changed(cx);
    bench.answer(vec![account("codex", ""), account("codex", "home")], cx);
    assert_eq!(chosen(&dialog, cx), ("codex".into(), String::new()));
    assert!(cx.debug_bounds("account-deleted").is_some());

    click(cx, "runner");
    bench.draw(cx);
    click(cx, "runner-codex/home");
    bench.draw(cx);
    assert!(cx.debug_bounds("account-deleted").is_none());
}

// Catches a session made with an account other than the one it was sent with, or a failed
// one that comes back with a stale list.
#[gpui::test]
fn an_account_change_during_creation_changes_nothing(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::open(cx);
    for busy in [Busy::Checking, Busy::Working] {
        let dialog = bench.filled_draft(cx);
        let before = dialog.read_with(cx, |d, cx| d.draft(cx));
        bench.accounts_changed(cx);
        dialog.update(cx, |d, _| d.busy = Some(busy));
        // One reply was on its way, and another change follows.
        bench.answer(vec![account("claude", "")], cx);
        let asked = dialog.read_with(cx, |d, _| d.asked);
        bench.accounts_changed(cx);
        dialog.read_with(cx, |d, cx| {
            assert!(d.draft(cx) == before && !d.replaced && d.asked == asked)
        });

        dialog.update(cx, |d, cx| {
            d.complete(Err(Status::unknown("clone failed")), cx);
            cx.notify();
        });
        bench.draw(cx);
        assert_eq!(dialog.read_with(cx, |d, _| d.asked), asked + 1);
        bench.answer(vec![account("claude", "")], cx);
        assert_eq!(chosen(&dialog, cx), ("claude".into(), String::new()));
        assert!(dialog.read_with(cx, |d, _| d.replaced && d.error == "clone failed"));
        bench.cancel(cx);
    }
}

// Catches the shortcut being let through over every form.
#[gpui::test]
fn settings_stays_shut_during_the_welcome_tour(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::open(cx);
    let rpc = bench.root.read_with(cx, |w, _| w.view.rpc.clone().unwrap());
    let shut = |over: &str, cx: &mut VisualTestContext| {
        bench.draw(cx);
        assert!(bench.root.read_with(cx, |w, _| w.form_open()), "{over}");
        cx.simulate_keystrokes(SETTINGS);
        bench.draw(cx);
        bench.root.read_with(cx, |w, cx| {
            assert!(!w.command_allowed(Shortcut::Settings, cx), "{over}");
            assert!(w.settings.is_none(), "{over}");
        });
    };
    // A draft can wait under either of these.
    bench.new_session(cx);
    for tour in [true, false] {
        let setup = cx.new(|cx| match tour {
            true => crate::setup::Setup::sample(rpc.clone(), 2, cx),
            false => crate::setup::Setup::sample_move(rpc.clone(), false, cx),
        });
        bench.root.update(cx, |w, cx| {
            w.setup = Some(setup);
            cx.notify();
        });
        shut(if tour { "tour" } else { "documents" }, cx);
        bench.root.update(cx, |w, cx| {
            w.setup = None;
            cx.notify();
        });
        bench.draw(cx);
    }
    bench.cancel(cx);
    bench.change(cx, |view| {
        crate::bug_report::tests::queue(&mut view.chrome, "pending")
    });
    bench.root.update(cx, |w, cx| w.open_report(cx));
    shut("report", cx);
}
