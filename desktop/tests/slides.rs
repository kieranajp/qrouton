use gpui::{AnyWindowHandle, Entity, Modifiers, MouseButton, TestAppContext, VisualTestContext};
use qrouton_rpc::v1::{Document, SessionRow, Tab};
use qrouton_window::{
    commands::Destination,
    session::{self, Mode, State, View},
    terminal::{Size, Terminal},
    window::Workbench,
};
use std::{path::PathBuf, sync::Arc, time::Duration};
use tokio::sync::watch;

const DECK: &str = "---\nmarp: true\n---\n\n# One\n\n<!-- First note -->\n\n---\n\n## Two\n\n[plan](plan.md)\n\n---\n\n## Three\n";

struct Fixture {
    root: Entity<Workbench>,
    views: watch::Sender<Arc<View>>,
    main: AnyWindowHandle,
}

fn tab(id: &str) -> Tab {
    Tab {
        id: id.into(),
        kind: "document".into(),
        label: id.into(),
        ..Default::default()
    }
}

fn setup(cx: &mut TestAppContext) -> (Fixture, &mut VisualTestContext) {
    let (commands, _, _task) = session::channels(PathBuf::new().into(), Mode::Fixture);
    let pane = Terminal::new("provider".into(), "one".into(), Size::default()).pane;
    let mut view = View {
        active: pane.target.id.clone(),
        panes: vec![pane],
        status: State::Connected,
        ..Default::default()
    };
    view.chrome.slug = "first".into();
    view.chrome.terminal = view.active.clone();
    view.chrome.sessions.push(SessionRow {
        slug: "first".into(),
        ..Default::default()
    });
    view.surfaces.tabs = vec![tab("deck"), tab("plan")];
    view.surfaces.selected = "deck".into();
    let markdown = |text: &str| Document {
        text: text.into(),
        format: "markdown".into(),
        ..Default::default()
    };
    let deck = Document {
        deck: true,
        source: "decks/talk.md".into(),
        ..markdown(DECK)
    };
    view.documents.insert("deck".into(), deck.into());
    view.documents
        .insert("plan".into(), markdown("# Plan").into());
    let (views, updates) = watch::channel(Arc::new(view));
    let (root, cx) = cx.add_window_view(|window, cx| Workbench::new(commands, updates, window, cx));
    cx.simulate_resize(gpui::size(gpui::px(1500.), gpui::px(1000.)));
    let main = cx.update(|window, _| window.window_handle());
    let fixture = Fixture { root, views, main };
    fixture.draw(cx);
    (fixture, cx)
}

impl Fixture {
    fn draw(&self, cx: &mut VisualTestContext) {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.run_until_parked();
    }
    fn change(&self, cx: &mut VisualTestContext, change: impl FnOnce(&mut View)) {
        self.views.send_modify(|view| change(Arc::make_mut(view)));
        self.draw(cx);
    }
    fn deck(&self, cx: &mut VisualTestContext, change: impl FnOnce(&mut Document)) {
        self.change(cx, |view| {
            change(Arc::make_mut(view.documents.get_mut("deck").unwrap()))
        });
    }
    fn click(&self, cx: &mut VisualTestContext, id: &'static str) {
        let at = cx
            .debug_bounds(id)
            .unwrap_or_else(|| panic!("missing {id}"))
            .center();
        cx.simulate_click(at, Modifiers::default());
        self.draw(cx);
    }
    fn press(&self, cx: &mut VisualTestContext, keys: &str) {
        cx.simulate_keystrokes(keys);
        self.draw(cx);
    }
    fn wait(&self, cx: &mut VisualTestContext, milliseconds: u64) {
        cx.executor()
            .advance_clock(Duration::from_millis(milliseconds));
        self.draw(cx);
    }
    /// Clicks the slide a second after anything before it.
    fn advance(&self, cx: &mut VisualTestContext) {
        cx.simulate_click(ON_SLIDE, Modifiers::default());
        self.draw(cx);
    }
    /// The speaker notes window, opened from the bar.
    fn notes(&self, cx: &mut VisualTestContext) -> VisualTestContext {
        self.move_pointer(cx);
        self.click(cx, "present-notes");
        self.second(cx).expect("the notes window")
    }
    fn second(&self, cx: &VisualTestContext) -> Option<VisualTestContext> {
        let other = cx.windows().into_iter().find(|w| *w != self.main)?;
        let mut notes = VisualTestContext::from_window(other, cx);
        self.draw(&mut notes);
        Some(notes)
    }
    fn move_pointer(&self, cx: &mut VisualTestContext) {
        cx.simulate_mouse_move(ON_SLIDE, None, Modifiers::default());
        self.draw(cx);
    }
}

const ON_SLIDE: gpui::Point<gpui::Pixels> = gpui::point(gpui::px(300.), gpui::px(300.));

fn presenting(cx: &mut VisualTestContext) -> bool {
    cx.debug_bounds("presentation").is_some()
}

fn full(cx: &mut VisualTestContext) -> bool {
    cx.update(|window, _| window.is_fullscreen())
}

/// The slide on screen, or 0 in the grid.
fn shown(cx: &mut VisualTestContext) -> usize {
    ["slide-1", "slide-2", "slide-3", "slide-4"]
        .iter()
        .position(|id| cx.debug_bounds(id).is_some())
        .map_or(0, |at| at + 1)
}

fn labels(cx: &mut VisualTestContext) -> Vec<String> {
    let tree = cx.update(|window, cx| {
        window.draw(cx).clear(cx);
        window.debug_a11y_tree_json().expect("accessibility tree")
    });
    let tree: serde_json::Value = serde_json::from_str(&tree).unwrap();
    tree["nodes"]
        .as_object()
        .unwrap()
        .values()
        .filter_map(|node| Some(node["aria"]["label"].as_str()?.to_owned()))
        .collect()
}

#[gpui::test]
fn the_grid_and_the_slide_share_one_place_and_a_tile_opens_its_slide(cx: &mut TestAppContext) {
    let (f, cx) = setup(cx);
    assert_eq!(shown(cx), 1);
    f.click(cx, "slides-next");
    assert_eq!(shown(cx), 2);
    f.click(cx, "plain-document");
    assert_eq!(shown(cx), 0);
    assert!(cx.debug_bounds("slides-tile-3").is_some());
    f.click(cx, "structured-document");
    assert_eq!(shown(cx), 2);
    f.click(cx, "plain-document");
    f.click(cx, "slides-tile-3");
    assert_eq!(shown(cx), 3);
}

#[gpui::test]
fn left_and_right_stop_at_the_ends_and_escape_returns_the_keyboard(cx: &mut TestAppContext) {
    let (f, cx) = setup(cx);
    f.press(cx, "right");
    assert_eq!(shown(cx), 1, "the terminal has the keyboard");
    f.click(cx, "slides-next");
    f.press(cx, "right right right");
    assert_eq!(shown(cx), 3);
    f.press(cx, "left left left left");
    assert_eq!(shown(cx), 1);
    f.press(cx, "escape right");
    assert_eq!(shown(cx), 1);
}

// The tile would open whichever slide has its old number now.
#[gpui::test]
fn a_tile_pressed_before_an_edit_does_nothing(cx: &mut TestAppContext) {
    let (f, cx) = setup(cx);
    f.click(cx, "plain-document");
    let tile = cx.debug_bounds("slides-tile-2").unwrap().center();
    cx.simulate_mouse_down(tile, MouseButton::Left, Modifiers::default());
    f.deck(cx, |doc| {
        doc.text = doc.text.replace("# One", "# New\n\n---\n\n# One")
    });
    cx.simulate_mouse_up(tile, MouseButton::Left, Modifiers::default());
    f.draw(cx);
    assert_eq!(shown(cx), 0);
    assert!(cx.debug_bounds("slides-tile-4").is_some());
}

#[gpui::test]
fn an_edit_or_another_tab_keeps_the_slide_and_a_requested_line_moves_it(cx: &mut TestAppContext) {
    let (f, cx) = setup(cx);
    f.click(cx, "slides-next");
    f.change(cx, |view| view.surfaces.selected = "plan".into());
    assert_eq!(shown(cx), 0);
    f.change(cx, |view| view.surfaces.selected = "deck".into());
    assert_eq!(shown(cx), 2);
    f.deck(cx, |doc| {
        doc.text = doc.text.replace("# One", "# New\n\n---\n\n# One")
    });
    assert_eq!(shown(cx), 3);
    f.deck(cx, |doc| {
        doc.line = 5;
        doc.focus = 1;
    });
    assert_eq!(shown(cx), 1);
    f.click(cx, "slides-next");
    f.deck(cx, |doc| doc.text += "\nMore\n");
    assert_eq!(
        shown(cx),
        2,
        "an ordinary save must not jump to the old line"
    );
}

// The daemon can read a file halfway through a save as empty.
#[gpui::test]
fn a_deck_that_loses_its_flag_is_read_as_a_document_until_it_returns(cx: &mut TestAppContext) {
    let (f, cx) = setup(cx);
    f.click(cx, "slides-next");
    f.deck(cx, |doc| {
        doc.deck = false;
        doc.text.clear();
    });
    assert!(cx.debug_bounds("slides").is_none());
    assert!(cx.debug_bounds("document-source-deck").is_some());
    f.deck(cx, |doc| {
        doc.deck = true;
        doc.text = DECK.into();
    });
    assert_eq!(shown(cx), 2);
}

#[gpui::test]
fn the_note_and_the_hint_beside_present_follow_the_slide(cx: &mut TestAppContext) {
    let (f, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    f.draw(cx);
    let found = labels(cx);
    let has = |found: &[String], label: &str| found.iter().any(|l| l == label);
    assert!(has(&found, "Present"), "{found:?}");
    let described = |cx: &mut VisualTestContext, hint: &str| {
        let tree = cx.update(|window, _| window.debug_a11y_tree_json().unwrap());
        tree.contains(hint)
    };
    assert!(!described(cx, "Full screen, from slide"));
    assert!(
        has(&found, "Slide 1, One") && has(&found, "First note"),
        "{found:?}"
    );
    f.click(cx, "slides-next");
    let found = labels(cx);
    assert!(described(cx, "Full screen, from slide 2"));
    assert!(
        has(&found, "Slide 2, Two") && !has(&found, "First note"),
        "{found:?}"
    );
}

#[gpui::test]
fn a_link_on_a_slide_copies_its_address(cx: &mut TestAppContext) {
    let (f, cx) = setup(cx);
    f.click(cx, "slides-next");
    f.click(cx, "slide-link-0");
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied.as_deref(), Some("plan.md"));
}

// Catches a slide that copies a web address, or a click on one that takes the keyboard.
#[gpui::test]
fn a_web_link_on_a_slide_opens(cx: &mut TestAppContext) {
    let (f, cx) = setup(cx);
    f.deck(cx, |doc| {
        doc.text = "---\nmarp: true\n---\n\n[site](https://one.example)\n".into()
    });
    let origin = f.root.read_with(cx, |w, _| w.address());
    f.press(cx, "f6");
    let focused = |cx: &mut VisualTestContext| cx.update(|window, cx| window.focused(cx));
    let control = focused(cx);
    f.click(cx, "slide-link-0");
    assert!(focused(cx) == control);
    assert_eq!(cx.opened_url().as_deref(), Some("https://one.example"));
    assert!(cx.read_from_clipboard().is_none());
    assert_eq!(f.root.read_with(cx, |w, _| w.address()), origin);
}

#[gpui::test]
fn an_unrelated_snapshot_leaves_the_slides_cached(cx: &mut TestAppContext) {
    let (f, cx) = setup(cx);
    let draws = |cx: &mut VisualTestContext| f.root.read_with(cx, |w, _| w.draw_counts());
    let start = draws(cx);
    f.views
        .send_modify(|view| Arc::make_mut(view).chrome.sessions[0].name = "Renamed".into());
    cx.run_until_parked();
    let end = draws(cx);
    assert!(end.root > start.root);
    assert_eq!(end.slides, start.slides);
}

#[gpui::test]
fn an_edit_leaves_the_grid_where_the_user_scrolled_it(cx: &mut TestAppContext) {
    let (f, cx) = setup(cx);
    f.deck(cx, |doc| {
        doc.text = format!("---\nmarp: true\n---\n{}", "\n# Slide\n\n---\n".repeat(90))
    });
    f.click(cx, "plain-document");
    let tile = cx.debug_bounds("slides-tile-1").unwrap().center();
    cx.simulate_event(gpui::ScrollEvent {
        position: tile,
        delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(-3000.))),
        ..Default::default()
    });
    f.draw(cx);
    assert!(cx.debug_bounds("slides-tile-1").is_none());
    f.deck(cx, |doc| doc.text += "\nMore\n");
    assert!(cx.debug_bounds("slides-tile-1").is_none());
}

#[gpui::test]
fn a_link_on_the_part_that_is_cut_off_cannot_be_clicked(cx: &mut TestAppContext) {
    let (f, cx) = setup(cx);
    f.deck(cx, |doc| {
        doc.text = format!(
            "---\nmarp: true\n---\n\n## Long\n\n{}- [hidden](hidden.md)\n",
            "- Line\n".repeat(12)
        )
    });
    assert!(cx.debug_bounds("slides-warning-0").is_some());
    let link = cx.debug_bounds("slide-link-0").unwrap();
    assert!(link.top() > cx.debug_bounds("slide-1").unwrap().bottom());
    f.click(cx, "slide-link-0");
    assert!(cx.read_from_clipboard().is_none());
}

#[gpui::test]
fn escape_and_stop_return_to_the_slide_last_shown_in_the_pane_and_the_grid(
    cx: &mut TestAppContext,
) {
    let (f, cx) = setup(cx);
    f.click(cx, "slides-next");
    f.click(cx, "slides-present");
    assert!(presenting(cx) && full(cx));
    assert!(cx.debug_bounds("slides").is_none());
    assert_eq!(shown(cx), 2);
    f.press(cx, "right escape");
    assert!(!presenting(cx) && !full(cx));
    assert_eq!(shown(cx), 3);

    f.click(cx, "plain-document");
    f.click(cx, "slides-present");
    f.press(cx, "home right");
    f.click(cx, "present-stop");
    assert!(!presenting(cx) && !full(cx));
    assert!(
        cx.debug_bounds("slides-tile-1").is_some(),
        "the grid is back"
    );
    f.click(cx, "structured-document");
    assert_eq!(shown(cx), 2);
}

#[gpui::test]
fn a_click_advances_to_the_end_and_keys_leave_the_bar_hidden(cx: &mut TestAppContext) {
    let (f, cx) = setup(cx);
    f.click(cx, "slides-present");
    f.wait(cx, 2501);
    for expected in [2, 3, 3] {
        f.advance(cx);
        assert_eq!(shown(cx), expected);
    }
    for (keys, expected) in [
        ("left", 2),
        ("pageup", 1),
        ("left", 1),
        ("space", 2),
        ("pagedown", 3),
        ("right", 3),
        ("home", 1),
        ("end", 3),
    ] {
        f.press(cx, keys);
        assert_eq!(shown(cx), expected, "{keys}");
    }
    assert!(cx.debug_bounds("present-bar").is_none());
}

// The bar would cover the slide for the whole talk, or never come back.
#[gpui::test]
fn the_bar_hides_when_the_pointer_rests_and_returns_when_it_moves(cx: &mut TestAppContext) {
    let (f, cx) = setup(cx);
    f.click(cx, "slides-present");
    assert!(cx.debug_bounds("present-bar").is_some());
    f.wait(cx, 2400);
    f.move_pointer(cx);
    f.wait(cx, 2400);
    assert!(cx.debug_bounds("present-bar").is_some());
    f.wait(cx, 101);
    assert!(cx.debug_bounds("present-bar").is_none());
    f.move_pointer(cx);
    let bar = cx.debug_bounds("present-bar").unwrap();
    let gap = bar.origin + gpui::point(gpui::px(3.), gpui::px(3.));
    cx.simulate_click(gap, Modifiers::default());
    f.draw(cx);
    assert_eq!(shown(cx), 1, "the bar is not the slide");
}

#[gpui::test]
fn the_second_half_of_a_double_click_on_present_does_not_advance(cx: &mut TestAppContext) {
    let click = |cx: &mut VisualTestContext, count| {
        cx.simulate_event(gpui::MouseDownEvent {
            position: ON_SLIDE,
            button: MouseButton::Left,
            click_count: count,
            ..Default::default()
        });
        cx.simulate_event(gpui::MouseUpEvent {
            position: ON_SLIDE,
            button: MouseButton::Left,
            click_count: count,
            ..Default::default()
        });
    };
    let (f, cx) = setup(cx);
    f.click(cx, "slides-present");
    click(cx, 2);
    f.draw(cx);
    assert_eq!(shown(cx), 1);
    // Quick clicks after it are meant.
    click(cx, 3);
    click(cx, 4);
    f.draw(cx);
    assert_eq!(shown(cx), 3);
    f.press(cx, "home");
    click(cx, 1);
    click(cx, 2);
    f.draw(cx);
    assert_eq!(shown(cx), 3);
}

#[gpui::test]
fn an_edit_during_a_talk_keeps_the_slide_and_a_shorter_deck_shows_its_last(
    cx: &mut TestAppContext,
) {
    let (f, cx) = setup(cx);
    f.click(cx, "slides-next");
    f.click(cx, "slides-present");
    f.deck(cx, |doc| {
        doc.text = doc.text.replace("# One", "# New\n\n---\n\n# One");
        doc.line = 5;
        doc.focus = 1;
    });
    assert_eq!(
        shown(cx),
        3,
        "a line the agent asks for does not move a talk"
    );
    // The daemon keeps sending the document while another tab is selected.
    f.change(cx, |view| view.surfaces.selected = "plan".into());
    f.deck(cx, |doc| {
        doc.text = "---\nmarp: true\n---\n\n# Only\n\n---\n\n# Last\n".into()
    });
    assert_eq!(shown(cx), 2);
    f.press(cx, "escape");
    f.change(cx, |view| view.surfaces.selected = "deck".into());
    assert_eq!(shown(cx), 2);
}

#[gpui::test]
fn a_talk_outlasts_a_bad_save_a_lost_connection_and_another_tab(cx: &mut TestAppContext) {
    let (f, cx) = setup(cx);
    f.click(cx, "slides-present");
    let going = |cx: &mut VisualTestContext, from: usize, what: &str| {
        assert!(presenting(cx) && full(cx), "{what}");
        assert_eq!(shown(cx), from, "{what}");
        f.advance(cx);
        assert_eq!(shown(cx), from + 1, "{what}: a click");
        f.press(cx, "left");
        assert_eq!(shown(cx), from, "{what}: a key");
    };
    let good = f.views.borrow().documents["deck"].clone();
    f.deck(cx, |doc| doc.text.clear());
    going(cx, 1, "an empty save");
    f.deck(cx, |doc| doc.deck = false);
    going(cx, 1, "a cleared flag");
    f.change(cx, |view| {
        view.documents.insert("deck".into(), good.clone());
    });
    f.change(cx, |view| view.status = State::Error("gone".into()));
    going(cx, 1, "a lost connection");
    let connected = f.views.borrow().clone();
    f.change(cx, |view| view.surfaces = Default::default());
    going(cx, 1, "a lost connection with no tabs");
    f.change(cx, |view| {
        view.status = State::Connected;
        view.epoch += 1;
        view.chrome = Default::default();
        view.surfaces = Default::default();
        view.documents.clear();
    });
    going(cx, 1, "an empty dashboard after a restart");
    f.change(cx, |view| {
        view.chrome = connected.chrome.clone();
        view.surfaces = connected.surfaces.clone();
    });
    going(cx, 1, "the session back, before its documents");
    f.change(cx, |view| {
        view.documents = connected.documents.clone();
        view.surfaces.selected = "plan".into();
    });
    going(cx, 1, "another tab");
}

// The agent can change the tab between the press and the release.
#[gpui::test]
fn a_press_that_spans_a_change_of_tab_still_advances(cx: &mut TestAppContext) {
    let (f, cx) = setup(cx);
    f.click(cx, "slides-present");
    cx.simulate_mouse_down(ON_SLIDE, MouseButton::Left, Modifiers::default());
    f.change(cx, |view| {
        view.surfaces.selected = "plan".into();
        view.selection += 1;
    });
    cx.simulate_mouse_up(ON_SLIDE, MouseButton::Left, Modifiers::default());
    f.draw(cx);
    assert_eq!(shown(cx), 2);
}

#[gpui::test]
fn closing_the_tab_or_leaving_the_session_ends_the_talk_and_its_notes(cx: &mut TestAppContext) {
    let (f, cx) = setup(cx);
    for close_tab in [true, false] {
        f.click(cx, "slides-present");
        f.notes(cx);
        let before = f.views.borrow().clone();
        f.change(cx, |view| {
            if close_tab {
                view.surfaces.tabs.remove(0);
                view.surfaces.selected = "plan".into();
            } else {
                view.chrome.slug = "second".into();
            }
        });
        assert!(!presenting(cx) && !full(cx), "close_tab={close_tab}");
        assert!(f.second(cx).is_none(), "close_tab={close_tab}");
        f.views.send_replace(before);
        f.draw(cx);
    }
}

#[gpui::test]
fn the_notes_move_the_slides_and_escape_there_stops(cx: &mut TestAppContext) {
    let (f, cx) = setup(cx);
    f.click(cx, "slides-present");
    let mut notes = f.notes(cx);
    f.click(&mut notes, "notes-next");
    assert_eq!(shown(cx), 2);
    f.press(&mut notes, "right right");
    assert_eq!(shown(cx), 3);
    assert!(notes.debug_bounds("notes-last").is_some());
    assert!(notes.debug_bounds("notes-next-slide").is_none());
    f.press(&mut notes, "home");
    notes.simulate_keystrokes("escape");
    f.draw(cx);
    assert!(!presenting(cx) && !full(cx));
    assert_eq!(shown(cx), 1);
    assert!(f.second(cx).is_none());
}

#[gpui::test]
fn the_notes_show_the_note_the_next_slide_and_the_time_since_present(cx: &mut TestAppContext) {
    let (f, cx) = setup(cx);
    f.click(cx, "slides-present");
    f.wait(cx, 3000);
    let mut notes = f.notes(cx);
    notes.simulate_accessibility_activation();
    let has = |cx: &mut VisualTestContext, label: &str| {
        let found = labels(cx);
        assert!(found.iter().any(|l| l == label), "{label}: {found:?}");
    };
    has(&mut notes, "One");
    has(&mut notes, "Next, Two");
    has(&mut notes, "Time since you started, 0:03");
    f.wait(&mut notes, 59_000);
    has(&mut notes, "Time since you started, 1:02");
    f.deck(cx, |doc| doc.deck = false);
    f.draw(&mut notes);
    has(
        &mut notes,
        "This file is no longer a deck. Showing the last version.",
    );
    // The clock belongs to the talk, not to its window.
    notes.update(|window, _| window.remove_window());
    let mut notes = f.notes(cx);
    notes.simulate_accessibility_activation();
    has(&mut notes, "Time since you started, 1:02");
}

#[gpui::test]
fn closing_the_notes_leaves_the_talk_running_and_they_open_again(cx: &mut TestAppContext) {
    let (f, cx) = setup(cx);
    f.click(cx, "slides-present");
    let mut notes = f.notes(cx);
    notes.simulate_close();
    notes.update(|window, _| window.remove_window());
    f.draw(cx);
    assert!(presenting(cx));
    assert!(f.second(cx).is_none());
    f.notes(cx);
    f.click(cx, "present-notes");
    assert!(presenting(cx));
    assert!(f.second(cx).is_none(), "the key closes them again");
}

// The window opens later, and nothing would be left to close it.
#[gpui::test]
fn stopping_before_the_notes_arrive_leaves_no_window_behind(cx: &mut TestAppContext) {
    let (f, cx) = setup(cx);
    f.click(cx, "slides-present");
    let position = cx.debug_bounds("present-notes").unwrap().center();
    let button = MouseButton::Left;
    // Each update ends before the window that was asked for can open.
    cx.update(|window, cx| {
        let down = gpui::MouseDownEvent {
            position,
            button,
            click_count: 1,
            ..Default::default()
        };
        window.dispatch_event(gpui::PlatformInput::MouseDown(down), cx);
        let up = gpui::MouseUpEvent {
            position,
            button,
            click_count: 1,
            ..Default::default()
        };
        window.dispatch_event(gpui::PlatformInput::MouseUp(up), cx);
    });
    cx.update(|window, cx| {
        assert_eq!(cx.windows().len(), 1, "the notes must not be open yet");
        window.dispatch_keystroke(gpui::Keystroke::parse("escape").unwrap(), cx);
    });
    f.draw(cx);
    assert!(!presenting(cx));
    assert_eq!(cx.windows().len(), 1);
}

#[gpui::test]
fn a_talk_keeps_the_computer_awake_and_ends_without_a_guard(cx: &mut TestAppContext) {
    let (f, cx) = setup(cx);
    f.click(cx, "slides-present");
    assert_eq!(cx.active_idle_sleep_preventions(), 1);
    f.press(cx, "escape");
    assert_eq!(cx.active_idle_sleep_preventions(), 0);
    cx.set_idle_sleep_prevention_fails(true);
    f.click(cx, "slides-present");
    assert!(presenting(cx));
}

// Keys would reach the agent's terminal behind the slides.
#[gpui::test]
fn a_talk_keeps_the_keyboard_from_the_terminal_and_gives_it_back(cx: &mut TestAppContext) {
    let (f, cx) = setup(cx);
    let terminal = |cx: &mut VisualTestContext| {
        let at = f.root.read_with(cx, |w, _| w.address().destination);
        matches!(at, Destination::Terminal(_))
    };
    assert!(terminal(cx));
    f.click(cx, "slides-present");
    f.press(cx, "a enter ctrl-k f11");
    f.change(cx, |view| view.surfaces.selected = "plan".into());
    assert!(presenting(cx) && full(cx));
    assert!(!terminal(cx));
    f.press(cx, "escape");
    assert!(terminal(cx));
}

#[gpui::test]
fn closing_or_quitting_during_a_talk_still_asks_about_unsaved_answers(cx: &mut TestAppContext) {
    let (f, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    f.change(cx, |view| {
        view.surfaces.selected = "plan".into();
        let doc = Arc::make_mut(view.documents.get_mut("plan").unwrap());
        doc.kind = Some("SPEC".into());
        doc.source = "thoughts/shared/specs/S1.md".into();
        doc.hash = "base".into();
        doc.text =
            "## Open questions\n\n### Q1 — Key?\n\n- A. First\n- B. Second\n\nAnswer: \n".into();
    });
    f.click(cx, "chapter-0");
    f.click(cx, "review-note");
    f.press(cx, "a");
    f.change(cx, |view| view.surfaces.selected = "deck".into());
    f.click(cx, "slides-present");
    let asks = |cx: &mut VisualTestContext| labels(cx).iter().any(|l| l == "Keep editing");
    let quit = if cfg!(target_os = "macos") {
        "cmd-q"
    } else {
        "ctrl-q"
    };
    let mut notes = f.notes(cx);
    f.press(&mut notes, quit);
    f.draw(cx);
    assert!(asks(cx), "asked for in the notes");
    cx.simulate_click(ON_SLIDE, Modifiers::default());
    f.draw(cx);
    assert!(!asks(cx) && presenting(cx));
    assert_eq!(
        shown(cx),
        1,
        "a click beside the question is not one on the slide"
    );
    f.press(cx, quit);
    assert!(asks(cx));
    f.press(cx, "right escape");
    assert!(!asks(cx) && presenting(cx));
    assert_eq!(shown(cx), 1);
    assert!(!cx.simulate_close());
    f.press(cx, "escape right");
    assert_eq!(shown(cx), 2);
}

// Both clicks are judged before a redraw can disable the key.
#[gpui::test]
fn two_presses_before_a_redraw_neither_pass_the_end_nor_start_twice(cx: &mut TestAppContext) {
    let (f, cx) = setup(cx);
    let twice = |cx: &mut VisualTestContext, id: &'static str| {
        let position = cx.debug_bounds(id).unwrap().center();
        cx.update(|window, cx| {
            for _ in 0..2 {
                let button = MouseButton::Left;
                let down = gpui::MouseDownEvent {
                    position,
                    button,
                    click_count: 1,
                    ..Default::default()
                };
                window.dispatch_event(gpui::PlatformInput::MouseDown(down), cx);
                let up = gpui::MouseUpEvent {
                    position,
                    button,
                    click_count: 1,
                    ..Default::default()
                };
                window.dispatch_event(gpui::PlatformInput::MouseUp(up), cx);
            }
        });
        f.draw(cx);
    };
    twice(cx, "slides-present");
    assert!(presenting(cx) && full(cx));
    f.press(cx, "right");
    f.move_pointer(cx);
    twice(cx, "present-next");
    assert_eq!(shown(cx), 3);
    f.press(cx, "escape");
    assert!(!presenting(cx) && !full(cx));
    let at = f.root.read_with(cx, |w, _| w.address().destination);
    assert!(matches!(at, Destination::Terminal(_)));
}

// Typing would go nowhere, with no slides on screen to take it.
#[gpui::test]
fn a_talk_that_ends_without_its_deck_leaves_the_keyboard_to_the_terminal(cx: &mut TestAppContext) {
    for closed in [true, false] {
        let mut cx = cx.new_app();
        let (f, cx) = setup(&mut cx);
        f.click(cx, "slides-next");
        f.click(cx, "slides-present");
        if closed {
            f.change(cx, |view| view.surfaces.selected = "plan".into());
            f.change(cx, |view| {
                view.surfaces.tabs.remove(0);
            });
        } else {
            f.deck(cx, |doc| doc.deck = false);
            f.press(cx, "escape");
        }
        assert!(!presenting(cx));
        let at = f.root.read_with(cx, |w, _| w.address().destination);
        assert!(matches!(at, Destination::Terminal(_)), "closed={closed}");
    }
}
