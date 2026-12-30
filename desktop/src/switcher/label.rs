//! A session's name beside its crumb, while the sidebar is too narrow for its row.

use super::{Rail, drag::slugs};
use crate::{commands::Layer, theme::*, window::Workbench};
use gpui::{
    AnyElement, App, AvailableSpace, Context, FocusHandle, MouseDownEvent, MouseExitEvent,
    MouseMoveEvent, Task, Window, canvas, deferred, point, prelude::*, px, rgb, size,
};
use std::{collections::HashMap, time::Duration};

/// Long enough that crossing the sidebar shows nothing.
const REST: Duration = Duration::from_millis(80);
const WIDTH: f32 = 360.;

#[derive(Default)]
pub(super) struct Label {
    over: Option<String>,
    shown: bool,
    rest: Option<Task<()>>,
    keys: HashMap<String, FocusHandle>,
}

impl Label {
    fn hide(&mut self) {
        self.shown = false;
        self.rest = None;
    }

    pub fn key(&self, slug: &str) -> Option<&FocusHandle> {
        self.keys.get(slug)
    }
}

impl Rail {
    fn point(&mut self, over: Option<String>, cx: &mut Context<Self>) {
        let label = &mut self.label;
        if label.over == over {
            return;
        }
        label.over = over;
        if label.over.is_none() {
            label.hide();
        } else if !label.shown && label.rest.is_none() {
            label.rest = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(REST).await;
                let _ = this.update(cx, |rail, cx| {
                    rail.label.shown = true;
                    cx.notify();
                });
            }));
        }
        cx.notify();
    }

    /// The session to name, once what covers or moves the list has been allowed for.
    pub(super) fn named(&mut self, main: &Workbench, window: &Window, cx: &App) -> Option<usize> {
        let sessions = &main.view.chrome.sessions;
        self.label
            .keys
            .retain(|slug, _| slugs(sessions).any(|other| other == slug));
        for slug in slugs(sessions) {
            if !self.label.keys.contains_key(slug) {
                let key = cx.focus_handle().tab_stop(true);
                self.label.keys.insert(slug.to_owned(), key);
            }
        }
        let covered = main.popup.is_some() || main.layer() != Layer::Workbench;
        if main.wide_rail() || covered || self.dragging() {
            self.label.over = None;
            self.label.hide();
            return None;
        }
        // A wheel turn moves the rows under a still pointer.
        if self.label.over.is_some() {
            let over = self.row_at(window.mouse_position()).cloned();
            if self.label.rest.is_some() && over.is_some() {
                self.label.over = over;
            } else if self.label.over != over {
                self.label.over = None;
                self.label.hide();
            }
        }
        let slug = if window.last_input_was_keyboard() {
            slugs(sessions).find(|slug| self.label.keys[*slug].is_focused(window))
        } else {
            self.label.over.as_deref().filter(|_| self.label.shown)
        }?;
        slugs(sessions).position(|other| other == slug)
    }

    /// Draws the label level with its row and wholly inside the window.
    pub(super) fn label(&self, index: usize, selected: bool, opening: bool) -> impl IntoElement {
        let (rows, scroll) = (self.rows.clone(), self.scroll.clone());
        let place = move |window: &mut Window, cx: &mut App| -> Option<AnyElement> {
            let list = scroll.bounds();
            let mut row = scroll.bounds_for_item(index)?;
            row.origin.y += scroll.offset().y;
            if !list.intersects(&row) {
                return None;
            }
            let edge = pixels(window, PAD);
            let left = list.right() + pixels(window, SIDE - RING_OFFSET + GAP);
            let view = window.viewport_size();
            let width = pixels(window, WIDTH).min(view.width - left - edge);
            let depth = |depth| pixels(window, depth);
            let mut label = interface(rows.get(index)?.label(selected, opening))
                .debug_selector(|| "session-label".into())
                .text_color(rgb(TEXT))
                .max_w(width)
                .shadow(vec![
                    gpui::BoxShadow::new(px(0.), depth(12.), gpui::black().opacity(0.4))
                        .blur_radius(depth(22.)),
                    gpui::BoxShadow::new(px(0.), depth(KEY_DEPTH), rgb(MENU_EDGE).into()),
                ])
                .into_any_element();
            let free = size(AvailableSpace::MaxContent, AvailableSpace::MaxContent);
            let drawn = label.layout_as_root(free, window, cx);
            let lowest = view.height - drawn.height - edge;
            let top = row.top().min(lowest).max(edge);
            label.prepaint_at(point(left, top), window, cx);
            Some(label)
        };
        deferred(
            canvas(
                move |_, window, cx| place(window, cx),
                |_, label, window, cx| {
                    if let Some(mut label) = label {
                        label.paint(window, cx);
                    }
                },
            )
            .absolute()
            .size_0(),
        )
    }
}

impl Workbench {
    /// Lies over the list to follow the pointer from row to row, gaps included.
    pub(super) fn label_tracker(&self) -> impl IntoElement + use<> {
        let rail = self.rail.clone();
        canvas(
            |bounds, window, _| window.insert_hitbox(bounds, gpui::HitboxBehavior::Normal),
            move |_, area, window, _| {
                let (pressed, left) = (rail.clone(), rail.clone());
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase != gpui::DispatchPhase::Capture {
                        return;
                    }
                    let inside = area.is_hovered(window) && !cx.has_active_drag();
                    if inside && event.pressed_button.is_some() {
                        return;
                    }
                    rail.update(cx, |rail, cx| {
                        let over = inside.then(|| rail.row_at(event.position).cloned());
                        rail.point(over.flatten(), cx);
                    });
                });
                window.on_mouse_event(move |_: &MouseDownEvent, phase, _, cx| {
                    if phase == gpui::DispatchPhase::Capture {
                        pressed.update(cx, |rail, cx| {
                            rail.label.hide();
                            cx.notify();
                        });
                    }
                });
                window.on_mouse_event(move |_: &MouseExitEvent, _, _, cx| {
                    left.update(cx, |rail, cx| rail.point(None, cx));
                });
            },
        )
        .absolute()
        .inset_0()
        .size_full()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{assembly::tests::Bench, machine::Machine};
    use gpui::{Bounds, Modifiers, MouseButton, Pixels, TestAppContext, VisualTestContext};
    use qrouton_rpc::v1;

    const LONG: &str = "Reconcile every refund the provider sent twice since the last release";
    const LEFT: MouseButton = MouseButton::Left;

    fn open(cx: &mut TestAppContext) -> (Bench, &mut VisualTestContext) {
        let (bench, cx) = wide(cx);
        bench.root.update(cx, |w, cx| {
            w.collapse_rail();
            cx.notify();
        });
        bench.draw(cx);
        (bench, cx)
    }

    /// Live, idle, stickered and selected sessions.
    fn wide(cx: &mut TestAppContext) -> (Bench, &mut VisualTestContext) {
        let (bench, cx) = Bench::open(cx);
        cx.update(|_, cx| cx.set_reduce_motion(true));
        bench.change(cx, |view| {
            view.chrome.slug = "c".into();
            view.chrome.stickers.push(v1::Sticker {
                id: "star".into(),
                symbol: "star".into(),
                label: "Later".into(),
                ..Default::default()
            });
            view.chrome.sessions = [
                ("a", "Refunds", "working", "star"),
                ("b", LONG, "", "star"),
                ("c", "Invoices", "needs_you", ""),
                ("d", "Search", "", ""),
                ("e", "Imports", "failed", "star"),
                ("f", "Changelog", "your_turn", ""),
            ]
            .map(|(slug, name, state, sticker)| v1::SessionRow {
                slug: slug.into(),
                name: name.into(),
                sticker: sticker.into(),
                docs: 7,
                summary: Some(v1::AgentSummary {
                    running: !state.is_empty(),
                    state: state.into(),
                    ..Default::default()
                }),
                ..Default::default()
            })
            .to_vec();
        });
        (bench, cx)
    }

    fn part(cx: &mut VisualTestContext, kind: &str, slug: &str) -> Bounds<Pixels> {
        let id: &'static str = Box::leak(format!("{kind}-{slug}").into_boxed_str());
        cx.debug_bounds(id).unwrap()
    }

    fn label(cx: &mut VisualTestContext) -> Option<Bounds<Pixels>> {
        cx.debug_bounds("session-label")
    }

    fn rest(bench: &Bench, cx: &mut VisualTestContext, slug: &str, time: Duration) {
        let at = part(cx, "session", slug).center();
        cx.simulate_mouse_move(at, None, Modifiers::default());
        cx.executor().advance_clock(time);
        bench.draw(cx);
    }

    // Catches the label covering the sidebar, or showing the slug or a zero count.
    #[gpui::test]
    fn a_collapsed_session_names_itself_beside_its_tile(cx: &mut TestAppContext) {
        let (bench, cx) = open(cx);
        assert!(label(cx).is_none());
        rest(&bench, cx, "a", REST);
        let (row, beside) = (part(cx, "session", "a"), label(cx).unwrap());
        let sidebar = cx.debug_bounds("rail-divider").unwrap().right();
        assert!(beside.left() >= sidebar);
        assert_eq!(beside.top(), row.top());
        assert!(cx.debug_bounds("session-count-7").is_some());
        assert!(cx.debug_bounds("session-count-0").is_none());
        assert!(cx.debug_bounds("session-place").is_none());
        bench.change(cx, |view| {
            view.chrome.sessions[0].repos.push(v1::SessionRepo {
                name: "one/api".into(),
                role: "editing".into(),
            })
        });
        assert!(cx.debug_bounds("session-place").is_some());
        let away = point(px(700.), row.center().y);
        cx.simulate_mouse_move(away, None, Modifiers::default());
        bench.draw(cx);
        assert!(label(cx).is_none());
    }

    // Catches the delay returning between rows, or in the gap between two.
    #[gpui::test]
    fn moving_down_a_collapsed_list_does_not_wait_again(cx: &mut TestAppContext) {
        let (bench, cx) = open(cx);
        rest(&bench, cx, "a", REST / 2);
        assert!(label(cx).is_none());
        rest(&bench, cx, "b", REST / 2);
        for slug in ["b", "c", "d", "e", "f"] {
            rest(&bench, cx, slug, Duration::ZERO);
            let row = part(cx, "session", slug);
            assert_eq!(label(cx).expect(slug).top(), row.top(), "{slug}");
            let gap = point(row.center().x, row.bottom() + px(0.5));
            cx.simulate_mouse_move(gap, None, Modifiers::default());
            bench.draw(cx);
            assert!(label(cx).is_some(), "below {slug}");
        }
    }

    // Catches a label staying with a row that was wheeled away, or leaving the window.
    #[gpui::test]
    fn the_last_label_of_a_long_list_stays_inside_the_window(cx: &mut TestAppContext) {
        let (bench, cx) = open(cx);
        bench.change(cx, |view| {
            view.chrome.sessions = (0..40)
                .map(|n| v1::SessionRow {
                    slug: format!("s{n}"),
                    name: LONG.repeat(6),
                    ..Default::default()
                })
                .collect();
        });
        for (width, scale) in [(1440., 100), (640., 100), (640., 150)] {
            cx.simulate_resize(size(px(width), px(600.)));
            bench.change(cx, |view| view.ui_scale = Some(scale));
            rest(&bench, cx, "s0", REST);
            let list = bench
                .root
                .read_with(cx, |w, cx| w.rail.read(cx).scroll.bounds());
            let position = point(list.center().x, list.bottom() - px(20.));
            cx.simulate_mouse_move(position, None, Modifiers::default());
            for turn in [-9000., 9000.] {
                cx.simulate_event(gpui::ScrollEvent {
                    position,
                    delta: gpui::ScrollDelta::Pixels(point(px(0.), px(turn))),
                    ..Default::default()
                });
                bench.draw(cx);
                let rows = (0..40).map(|n| part(cx, "session", &format!("s{n}")));
                let row = rows
                    .into_iter()
                    .find(|row| row.contains(&position))
                    .unwrap();
                let shown = label(cx).unwrap();
                let lowest = px(600. - PAD * scale as f32 / 100.) - shown.size.height;
                assert!(shown.right() <= px(width));
                assert_eq!(shown.top(), row.top().min(lowest));
                assert!(shown.top() < row.top(), "too short to reach the foot");
            }
        }
    }

    // Catches a label over the terminal while someone types, and one that never comes back.
    #[gpui::test]
    fn typing_hides_the_label_and_a_wheel_turn_after_a_press_does_not_lose_it(
        cx: &mut TestAppContext,
    ) {
        let (bench, cx) = open(cx);
        rest(&bench, cx, "a", REST);
        cx.simulate_keystrokes("x");
        bench.draw(cx);
        assert!(label(cx).is_none());
        cx.simulate_resize(size(px(1440.), px(400.)));
        rest(&bench, cx, "a", REST);
        assert!(label(cx).is_some());
        let position = part(cx, "session", "a").center();
        cx.simulate_mouse_down(position, LEFT, Modifiers::default());
        cx.simulate_event(gpui::ScrollEvent {
            position,
            delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-90.))),
            ..Default::default()
        });
        bench.draw(cx);
        cx.simulate_mouse_move(position + point(px(1.), px(0.)), None, Modifiers::default());
        cx.executor().advance_clock(REST);
        bench.draw(cx);
        assert!(label(cx).is_some());
    }

    // Catches a tooltip that only repeats a name in full view.
    #[gpui::test]
    fn a_whole_name_has_no_tooltip(cx: &mut TestAppContext) {
        let (bench, cx) = Bench::open(cx);
        bench.change(cx, |view| view.chrome.sessions[1].name = LONG.into());
        for (slug, cut) in [("first", false), ("second", true)] {
            rest(&bench, cx, slug, Duration::from_millis(600));
            let row = part(cx, "session", slug);
            let tooltip = cx.debug_bounds("tooltip");
            assert_eq!(tooltip.is_some(), cut, "{slug}");
            assert!(tooltip.is_none_or(|tip| tip.top() >= row.bottom()));
            assert!(label(cx).is_none());
        }
    }

    // Catches a label left behind by a press, a drag or a menu.
    #[gpui::test]
    fn dragging_or_opening_a_menu_hides_the_label(cx: &mut TestAppContext) {
        let (bench, cx) = open(cx);
        let (from, to) = (part(cx, "session", "b"), part(cx, "session", "e"));
        rest(&bench, cx, "b", REST);
        assert!(label(cx).is_some());
        cx.simulate_mouse_down(from.center(), LEFT, Modifiers::default());
        bench.draw(cx);
        assert!(label(cx).is_none());
        for at in [from.center() + point(px(0.), px(9.)), to.center()] {
            cx.simulate_mouse_move(at, Some(LEFT), Modifiers::default());
            cx.executor().advance_clock(REST);
            bench.draw(cx);
            assert!(label(cx).is_none());
        }
        cx.simulate_mouse_up(to.center(), LEFT, Modifiers::default());
        rest(&bench, cx, "d", REST);
        assert!(label(cx).is_some());
        // Set directly, because a click would hide the label by itself.
        bench.root.update(cx, |w, cx| {
            w.popup = Some(crate::commands::Popup::App);
            cx.notify();
        });
        bench.draw(cx);
        assert!(label(cx).is_none());
    }

    // Catches a keyboard user having no way to see a name.
    #[gpui::test]
    fn keyboard_focus_on_a_tile_shows_its_label(cx: &mut TestAppContext) {
        let (bench, cx) = open(cx);
        let key = bench
            .root
            .read_with(cx, |w, cx| w.rail.read(cx).label.keys["d"].clone());
        cx.update(|window, cx| key.focus(window, cx));
        cx.simulate_keystrokes("tab shift-tab");
        bench.draw(cx);
        let row = part(cx, "session", "d");
        assert_eq!(label(cx).unwrap().top(), row.top());
    }

    // Catches a screen reader losing what the shorter labels leave out.
    #[gpui::test]
    fn a_session_is_still_described_in_full(cx: &mut TestAppContext) {
        let (bench, cx) = wide(cx);
        cx.simulate_accessibility_activation();
        for width in [640., 1440.] {
            cx.simulate_resize(size(px(width), px(900.)));
            bench.draw(cx);
            let tree = cx.update(|window, cx| {
                window.draw(cx).clear(cx);
                window.debug_a11y_tree_json().unwrap()
            });
            assert!(tree.contains("Refunds, a, Working, 7 documents, 0 to-dos, Later"));
        }
    }

    // Catches the crumbs jumping, or drifting further apart down the list.
    #[gpui::test]
    fn collapsing_the_sidebar_leaves_every_crumb_where_it_was(cx: &mut TestAppContext) {
        let (bench, cx) = wide(cx);
        cx.simulate_resize(size(px(1800.), px(900.)));
        let tops = |cx: &mut VisualTestContext| {
            ["a", "b", "c", "d", "e", "f"].map(|slug| part(cx, "crumb", slug).top())
        };
        let drag = |cx: &mut VisualTestContext, x: f32| {
            let from = cx.debug_bounds("rail-divider").unwrap().center();
            let to = point(px(x), from.y);
            cx.simulate_mouse_down(from, LEFT, Modifiers::default());
            cx.simulate_mouse_move(to, Some(LEFT), Modifiers::default());
            cx.simulate_mouse_up(to, LEFT, Modifiers::default());
            bench.draw(cx);
        };
        for (remote, scale) in [(false, 100), (true, 100), (false, 150)] {
            bench.change(cx, |view| {
                view.ui_scale = Some(scale);
                view.machine = match remote {
                    true => Machine::away("devbox"),
                    false => Machine::default(),
                };
            });
            let before = tops(cx);
            drag(cx, 40.);
            assert!(bench.root.read_with(cx, |w, _| !w.wide_rail()));
            assert_eq!(tops(cx), before, "remote {remote}, {scale} percent");
            drag(cx, 262. * scale as f32 / 100.);
            assert!(bench.root.read_with(cx, |w, _| w.wide_rail()));
            assert_eq!(tops(cx), before);
        }
    }
}
