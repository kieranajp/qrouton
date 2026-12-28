use gpui::{Entity, Modifiers, MouseButton, TestAppContext, VisualTestContext};
use qrouton_gpui::{
    session::{self, Mode, State, View},
    terminal::{Size, Terminal},
    window::Workbench,
};
use qrouton_rpc::v1::{Document, SessionRow, Tab};
use std::{path::PathBuf, sync::Arc};
use tokio::sync::watch;

const DECK: &str = "---\nmarp: true\n---\n\n# One\n\n<!-- First note -->\n\n---\n\n## Two\n\n[plan](plan.md)\n\n---\n\n## Three\n";

struct Fixture {
    root: Entity<Workbench>,
    views: watch::Sender<Arc<View>>,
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
    let fixture = Fixture { root, views };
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
fn the_footer_names_wails_and_the_note_follows_the_slide(cx: &mut TestAppContext) {
    let (f, cx) = setup(cx);
    cx.simulate_accessibility_activation();
    f.draw(cx);
    let found = labels(cx);
    let has = |found: &[String], label: &str| found.iter().any(|l| l == label);
    assert!(
        has(&found, "To present, run qrouton --desktop wails."),
        "{found:?}"
    );
    assert!(
        has(&found, "Slide 1, One") && has(&found, "First note"),
        "{found:?}"
    );
    f.click(cx, "slides-next");
    let found = labels(cx);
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
