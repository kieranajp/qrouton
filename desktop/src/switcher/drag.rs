//! Dragging a session to another place in the rail.

use super::Rail;
use crate::{
    commands::{Intent, Layer},
    session::{Mode, State},
    session_menu::Operation,
    theme::*,
    ui::Control,
    window::Workbench,
};
use gpui::{
    App, Context, CursorStyle, Div, Empty, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Point, Render, Task, Window, canvas, div, point, prelude::*, px, rgb,
};
use qrouton_rpc::v1::SessionRow;
use std::time::Duration;

/// How far the pointer travels before a press stops being a click.
const TRAVEL: f64 = 5.;
/// How near an end of the list the pointer scrolls it.
const EDGE: Pixels = px(28.);
const FRAME: Duration = Duration::from_millis(16);

pub(super) struct SessionDrag;

/// GPUI draws something under the pointer for every drag. The row shows this one.
struct Nothing;

impl Render for Nothing {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

pub(super) struct Moving {
    source: String,
    press: Point<Pixels>,
    at: Point<Pixels>,
    travelled: bool,
    target: Option<String>,
    epoch: u64,
    _follow: Task<()>,
}

/// What letting go of a session asks for.
#[derive(Debug, PartialEq)]
enum Release {
    Open(String),
    Move { source: String, target: String },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Mark {
    Source,
    Above,
    Below,
}

/// Whether `source` moves down the list to reach `target`, or none if either has gone.
fn downwards<'a>(
    slugs: impl Iterator<Item = &'a str> + Clone,
    source: &str,
    target: &str,
) -> Option<bool> {
    let place = |slug| slugs.clone().position(|other| other == slug);
    Some(place(source)? < place(target)?)
}

pub(super) fn slugs(sessions: &[SessionRow]) -> impl Iterator<Item = &str> + Clone {
    sessions.iter().map(|session| session.slug.as_str())
}

impl Rail {
    pub(crate) fn dragging(&self) -> bool {
        self.moving.is_some()
    }

    /// Whether the button now down, or coming up, has dragged a session.
    pub(crate) fn dragged(&self) -> bool {
        self.dragged
    }

    pub(super) fn pressed(&mut self, at: Point<Pixels>) {
        self.press = at;
    }

    fn begin(&mut self, source: String, epoch: u64, at: Point<Pixels>, cx: &mut Context<Self>) {
        let follow = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(FRAME).await;
                if !this.update(cx, |rail, cx| rail.follow(cx)).unwrap_or(false) {
                    break;
                }
            }
        });
        self.moving = Some(Moving {
            source,
            press: self.press,
            at,
            travelled: false,
            target: None,
            epoch,
            _follow: follow,
        });
        self.carry(at, cx);
    }

    fn carry(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(moving) = &mut self.moving else {
            return;
        };
        moving.at = at;
        moving.travelled |= (at - moving.press).magnitude() >= TRAVEL;
        self.dragged = moving.travelled;
        self.aim();
        cx.notify();
    }

    /// The session whose row, as last drawn, is at a point. Each row reaches halfway into the gaps.
    pub(super) fn row_at(&self, at: Point<Pixels>) -> Option<&String> {
        let gap = self.gap / 2.;
        // A wheel turn can leave the offset past an end until the list is next laid out.
        let offset = self.scroll.offset().y;
        let y = at.y - offset.clamp(-self.scroll.max_offset().y, px(0.));
        let holds = |row: gpui::Bounds<Pixels>| row.top() - gap <= y && y < row.bottom() + gap;
        let index = (0..self.drawn.len())
            .find(|index| self.scroll.bounds_for_item(*index).is_some_and(holds))?;
        self.drawn
            .get(index)
            .filter(|_| self.scroll.bounds().contains(&at))
    }

    /// Points at the row under the pointer.
    fn aim(&mut self) {
        let Some(moving) = &self.moving else {
            return;
        };
        let target = moving
            .travelled
            .then(|| self.row_at(moving.at))
            .flatten()
            .filter(|slug| **slug != moving.source)
            .cloned();
        self.moving.as_mut().unwrap().target = target;
    }

    /// Scrolls while the pointer is held near an end of the list. False once the drag is over.
    fn follow(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(moving) = &self.moving else {
            return false;
        };
        let (viewport, at) = (self.scroll.bounds(), moving.at);
        if !moving.travelled || !viewport.contains(&at) {
            return true;
        }
        let (above, below) = (at.y - viewport.top(), viewport.bottom() - at.y);
        let step = if above < EDGE {
            (EDGE - above) / 2.
        } else if below < EDGE {
            (below - EDGE) / 2.
        } else {
            px(0.)
        };
        let from = self.scroll.offset();
        let y = (from.y + step).clamp(-self.scroll.max_offset().y, px(0.));
        let target = moving.target.clone();
        self.scroll.set_offset(point(from.x, y));
        self.aim();
        if y != from.y || self.moving.as_ref().unwrap().target != target {
            cx.notify();
        }
        true
    }

    fn release(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) -> Option<Release> {
        self.carry(at, cx);
        let moving = self.moving.take()?;
        if !moving.travelled {
            return Some(Release::Open(moving.source));
        }
        Some(Release::Move {
            source: moving.source,
            target: moving.target?,
        })
    }

    pub(crate) fn cancel_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.moving.take().is_some() {
            cx.stop_active_drag(window);
            cx.notify();
        }
    }

    /// Ends a drag whose session or place has gone, or that something now covers.
    pub(super) fn check_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(moving) = &self.moving else {
            return;
        };
        let stands = self.owner.upgrade().is_some_and(|main| {
            let main = main.read(cx);
            let has = |slug: &String| slugs(&main.view.chrome.sessions).any(|s| s == slug);
            main.can_move_sessions()
                && main.view.epoch == moving.epoch
                && has(&moving.source)
                && moving.target.as_ref().is_none_or(has)
        });
        if !cx.has_active_drag() {
            self.moving = None;
        } else if !stands {
            self.moving = None;
            window.defer(cx, |window, cx| {
                cx.stop_active_drag(window);
            });
        }
    }

    pub(super) fn mark(&self, slug: &str, sessions: &[SessionRow]) -> Option<Mark> {
        let moving = self.moving.as_ref().filter(|moving| moving.travelled)?;
        if moving.source == slug {
            return Some(Mark::Source);
        }
        let target = moving.target.as_deref().filter(|target| *target == slug)?;
        Some(match downwards(slugs(sessions), &moving.source, target)? {
            true => Mark::Below,
            false => Mark::Above,
        })
    }
}

/// Fades the row on the move, or draws a line in the gap where it will land.
pub(super) fn marked(row: Div, mark: Option<Mark>) -> Div {
    let line = || {
        div()
            .absolute()
            .left_0()
            .right_0()
            .h(units(ROW_GAP))
            .bg(rgb(BRIGHT))
    };
    match mark {
        None => row,
        Some(Mark::Source) => row.opacity(0.4),
        Some(Mark::Above) => row.child(line().top(units(-ROW_GAP))),
        Some(Mark::Below) => row.child(line().bottom(units(-ROW_GAP))),
    }
}

impl Workbench {
    pub(super) fn can_move_sessions(&self) -> bool {
        self.view.mode == Mode::Normal
            && matches!(self.view.status, State::Connected)
            && self.layer() == Layer::Workbench
            && self.switching.is_none()
            && !self.discarded_preedit
            && !self.composing()
    }

    pub(super) fn draggable(&self, item: Control, slug: &str) -> Control {
        let (rail, epoch, slug) = (self.rail.clone(), self.view.epoch, slug.to_owned());
        item.content(|el| {
            el.on_drag(SessionDrag, move |_, _, window, cx: &mut App| {
                let at = window.mouse_position();
                rail.update(cx, |rail, cx| rail.begin(slug.clone(), epoch, at, cx));
                cx.new(|_| Nothing)
            })
        })
    }

    /// Follows the pointer anywhere in the window, over whatever is under it.
    pub(super) fn drag_tracker(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let (rail, main) = (self.rail.clone(), cx.weak_entity());
        let (moved, down) = (rail.clone(), rail.clone());
        canvas(
            |_, _, _| (),
            move |_, _, window, _| {
                window.on_mouse_event(move |_: &MouseDownEvent, phase, _, cx| {
                    if phase == gpui::DispatchPhase::Capture {
                        down.update(cx, |rail, _| rail.dragged = false);
                    }
                });
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase != gpui::DispatchPhase::Capture || !moved.read(cx).dragging() {
                        return;
                    }
                    if event.pressed_button == Some(MouseButton::Left) {
                        cx.set_active_drag_cursor_style(CursorStyle::ClosedHand, window);
                        moved.update(cx, |rail, cx| rail.carry(event.position, cx));
                    } else {
                        moved.update(cx, |rail, cx| rail.cancel_drag(window, cx));
                    }
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                    if phase != gpui::DispatchPhase::Capture
                        || event.button != MouseButton::Left
                        || !rail.read(cx).dragging()
                    {
                        return;
                    }
                    let drawn = rail.read(cx).drawn.clone();
                    let release = rail.update(cx, |rail, cx| rail.release(event.position, cx));
                    let _ = main.update(cx, |main, cx| {
                        if let Some(release) = release {
                            main.release_session(release, &drawn, window, cx);
                        }
                    });
                });
            },
        )
        .absolute()
        .size_0()
    }

    fn release_session(
        &mut self,
        release: Release,
        drawn: &[String],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_move_sessions() {
            return;
        }
        match release {
            Release::Open(slug) => self.run(Intent::Choose(slug), window, cx),
            Release::Move { source, target } => {
                // A list that changed since it was drawn may put the session on the other side.
                let shown = downwards(drawn.iter().map(String::as_str), &source, &target);
                let now = downwards(slugs(&self.view.chrome.sessions), &source, &target);
                if now.is_some() && shown == now {
                    let intent = Intent::Session(source, Operation::MoveTo(target));
                    self.run(intent, window, cx);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assembly::tests::Bench;
    use gpui::{
        Bounds, KeyDownEvent, KeyUpEvent, Keystroke, TestAppContext, VisualTestContext, size,
    };
    use qrouton_rpc::v1;

    const LEFT: MouseButton = MouseButton::Left;

    /// Sessions "a" to "e", with "c" on screen.
    fn open(cx: &mut TestAppContext) -> (Bench, &mut VisualTestContext) {
        let (bench, cx) = Bench::open(cx);
        bench.change(cx, |view| {
            view.chrome.slug = "c".into();
            view.chrome.sessions = ["a", "b", "c", "d", "e"].map(session).to_vec();
            view.chrome.stickers.push(v1::Sticker {
                id: "star".into(),
                symbol: "star".into(),
                ..Default::default()
            });
        });
        (bench, cx)
    }

    fn session(slug: &str) -> SessionRow {
        SessionRow {
            slug: slug.into(),
            name: slug.into(),
            ..Default::default()
        }
    }

    fn row(cx: &mut VisualTestContext, slug: &str) -> Bounds<Pixels> {
        let id: &'static str = Box::leak(format!("session-{slug}").into_boxed_str());
        cx.debug_bounds(id).unwrap()
    }

    fn grab(bench: &Bench, cx: &mut VisualTestContext, slug: &str) {
        let at = row(cx, slug).center();
        cx.simulate_mouse_move(at, None, Default::default());
        cx.simulate_mouse_down(at, LEFT, Default::default());
        cx.simulate_mouse_move(at + point(px(0.), px(8.)), Some(LEFT), Default::default());
        bench.draw(cx);
        assert!(bench.rail(cx, |rail, _| rail.dragging()));
    }

    fn carry(bench: &Bench, cx: &mut VisualTestContext, at: Point<Pixels>) {
        cx.simulate_mouse_move(at, Some(LEFT), Default::default());
        bench.draw(cx);
    }

    fn drop_at(bench: &Bench, cx: &mut VisualTestContext, at: Point<Pixels>) {
        cx.simulate_mouse_up(at, LEFT, Default::default());
        bench.draw(cx);
        assert!(!bench.rail(cx, |rail, _| rail.dragging()));
        assert!(!cx.update(|_, cx| cx.has_active_drag()));
    }

    impl Bench {
        fn rail<T>(
            &self,
            cx: &mut VisualTestContext,
            read: impl FnOnce(&Rail, &[SessionRow]) -> T,
        ) -> T {
            self.root
                .read_with(cx, |w, cx| read(w.rail.read(cx), &w.view.chrome.sessions))
        }

        fn marks(&self, cx: &mut VisualTestContext) -> Vec<(String, Mark)> {
            self.rail(cx, |rail, sessions| {
                slugs(sessions)
                    .filter_map(|slug| Some((slug.to_owned(), rail.mark(slug, sessions)?)))
                    .collect()
            })
        }

        /// The moves asked for since the last call. No drag may ask for anything else.
        fn moves(&self, cx: &mut VisualTestContext) -> Vec<(String, String)> {
            let asked = self.root.update(cx, |w, _| std::mem::take(&mut w.asked));
            let moves = asked.into_iter().map(|(slug, operation)| match operation {
                Operation::MoveTo(target) => (slug, target),
                _ => panic!("{slug} was asked for something else"),
            });
            moves.collect()
        }

        fn unmoved(&mut self, cx: &mut VisualTestContext) {
            assert_eq!(self.moves(cx), []);
            assert_eq!(self.sent.take(), Vec::<String>::new());
            self.root
                .read_with(cx, |w, _| assert!(w.switching.is_none()));
            assert_eq!(self.typed(cx), ["agent x"]);
        }
    }

    // Catches a drop on the wrong session, or a line drawn on the side it won't land.
    #[gpui::test]
    fn a_session_lands_where_the_line_was_drawn(cx: &mut TestAppContext) {
        let (mut bench, cx) = open(cx);
        for width in [1440., 640.] {
            cx.simulate_resize(size(px(width), px(900.)));
            bench.draw(cx);
            for (source, target, mark) in [
                ("d", "b", Mark::Above),
                ("b", "d", Mark::Below),
                ("e", "a", Mark::Above),
                ("a", "e", Mark::Below),
                ("c", "d", Mark::Below),
                ("d", "c", Mark::Above),
            ] {
                let area = row(cx, target);
                // The sticker covers the last of these.
                let corner = area.top_right() + point(px(-3.), px(3.));
                for at in [area.center(), area.origin + point(px(2.), px(2.)), corner] {
                    grab(&bench, cx, source);
                    bench.sent.take();
                    carry(&bench, cx, at);
                    let mut marks = [(source.into(), Mark::Source), (target.into(), mark)];
                    marks.sort_by(|a: &(String, _), b| a.0.cmp(&b.0));
                    assert_eq!(bench.marks(cx), marks, "{width}");
                    drop_at(&bench, cx, at);
                    assert_eq!(bench.marks(cx), []);
                    assert_eq!(bench.moves(cx), [(source.into(), target.into())]);
                    bench.unmoved(cx);
                }
            }
        }
    }

    // Catches a drag abandoned anywhere else moving, opening or typing something.
    #[gpui::test]
    fn a_drop_outside_the_list_or_on_its_own_row_does_nothing(cx: &mut TestAppContext) {
        let (mut bench, cx) = open(cx);
        let own = row(cx, "b").center();
        let below = row(cx, "e").center() + point(px(0.), px(120.));
        let dashboard = cx.debug_bounds("dashboard").unwrap().center();
        let agent = cx.debug_bounds("grid-agent").unwrap().center();
        let other = row(cx, "d").center();
        let beside = point(agent.x, other.y);
        for at in [own, below, dashboard, agent, beside] {
            grab(&bench, cx, "b");
            bench.sent.take();
            carry(&bench, cx, other);
            carry(&bench, cx, at);
            assert_eq!(bench.marks(cx), [("b".into(), Mark::Source)]);
            drop_at(&bench, cx, at);
            bench.unmoved(cx);
        }
    }

    // Catches Escape, or a window that loses the pointer, leaving a drag to land later.
    #[gpui::test]
    fn escape_or_losing_the_window_cancels_a_drag(cx: &mut TestAppContext) {
        let (mut bench, cx) = open(cx);
        let to = row(cx, "d").center();
        let escape = Keystroke::parse("escape").unwrap();
        for way in ["escape", "window", "button"] {
            grab(&bench, cx, "b");
            carry(&bench, cx, to);
            bench.sent.take();
            match way {
                "escape" => {
                    for is_held in [false, true, true] {
                        cx.simulate_event(KeyDownEvent {
                            keystroke: escape.clone(),
                            is_held,
                            prefer_character_input: false,
                        });
                    }
                    let keystroke = escape.clone();
                    cx.simulate_event(KeyUpEvent { keystroke });
                }
                "window" => {
                    cx.update(|window, _| window.activate_window());
                    cx.run_until_parked();
                    cx.deactivate_window();
                }
                _ => cx.simulate_mouse_move(to, None, Default::default()),
            }
            bench.draw(cx);
            assert_eq!(bench.marks(cx), [], "{way}");
            drop_at(&bench, cx, to);
            assert_eq!(bench.moves(cx), [], "{way}");
            let typed = bench.sent.take();
            assert!(!typed.iter().any(|sent| sent.contains("x1b")), "{way}");
            bench.unmoved(cx);
        }
    }

    // Catches a drop using the list as it was before the daemon changed it.
    #[gpui::test]
    fn a_drag_follows_the_sessions_as_the_list_changes(cx: &mut TestAppContext) {
        let (mut bench, cx) = open(cx);
        let order = |bench: &Bench, cx: &mut VisualTestContext, order: &[&str]| {
            let sessions = order.iter().map(|slug| session(slug)).collect();
            bench.change(cx, |view| view.chrome.sessions = sessions);
        };
        let start = ["a", "b", "c", "d", "e"];
        // The list becomes this, and the drop asks for this.
        type Change<'a> = (&'a [&'a str], Option<&'a str>);
        let changes: [Change; 6] = [
            // One appears above, so the pointer is now over another.
            (&["new", "a", "b", "c", "d", "e"], Some("c")),
            // One appears below.
            (&["a", "b", "c", "d", "e", "new"], Some("d")),
            // Another window moves the target past the source.
            (&["a", "d", "b", "c", "e"], Some("c")),
            // The session, or the place it was going, goes away.
            (&["a", "c", "d", "e"], None),
            (&["a", "b", "c", "e"], None),
            (&[], None),
        ];
        for (list, target) in changes {
            order(&bench, cx, &start);
            let to = row(cx, "d").center();
            grab(&bench, cx, "b");
            carry(&bench, cx, to);
            order(&bench, cx, list);
            cx.executor().advance_clock(FRAME);
            bench.draw(cx);
            let shown = bench.marks(cx).into_iter().find(|(slug, _)| slug != "b");
            assert_eq!(shown.map(|(slug, _)| slug).as_deref(), target, "{list:?}");
            drop_at(&bench, cx, to);
            let expected = target.map(|target| ("b".into(), target.into()));
            assert_eq!(bench.moves(cx), Vec::from_iter(expected), "{list:?}");
        }
        order(&bench, cx, &start);
        bench.unmoved(cx);
    }

    // Catches a drop landing on the other side when the order changes before the next frame.
    #[gpui::test]
    fn a_drop_that_would_land_elsewhere_than_drawn_does_nothing(cx: &mut TestAppContext) {
        let (bench, cx) = open(cx);
        let drawn = ["a", "b", "c", "d", "e"].map(String::from);
        for (list, moves) in [
            (vec!["b", "a", "c", "d", "e"], 1),
            (vec!["a", "d", "c", "b", "e"], 0),
            (vec!["a", "c", "d", "e"], 0),
        ] {
            bench.change(cx, |view| {
                view.chrome.sessions = list.iter().map(|slug| session(slug)).collect()
            });
            let release = Release::Move {
                source: "b".into(),
                target: "d".into(),
            };
            cx.update(|window, cx| {
                bench
                    .root
                    .update(cx, |w, cx| w.release_session(release, &drawn, window, cx))
            });
            assert_eq!(bench.moves(cx).len(), moves, "{list:?}");
        }
    }

    // Catches a drag landing under a form, or in a list from another daemon.
    #[gpui::test]
    fn a_form_or_a_new_daemon_ends_a_drag(cx: &mut TestAppContext) {
        let (mut bench, cx) = open(cx);
        let to = row(cx, "d").center();
        for form in [false, true] {
            grab(&bench, cx, "b");
            carry(&bench, cx, to);
            if form {
                bench.new_session(cx);
            } else {
                bench.change(cx, |view| view.epoch += 1);
            }
            assert_eq!(bench.marks(cx), []);
            drop_at(&bench, cx, to);
            assert_eq!(bench.moves(cx), []);
            if !form {
                bench.unmoved(cx);
            }
        }
    }

    // Catches sessions beyond the end of a long list being out of reach.
    #[gpui::test]
    fn holding_near_an_end_scrolls_a_long_list(cx: &mut TestAppContext) {
        let (bench, cx) = open(cx);
        let slugs = Vec::from_iter((0..60).map(|n| format!("s{n}")));
        bench.change(cx, |view| {
            view.chrome.sessions = slugs.iter().map(|slug| session(slug)).collect()
        });
        grab(&bench, cx, "s1");
        let list = bench.rail(cx, |rail, _| rail.scroll.bounds());
        let foot = point(list.center().x, list.bottom() - px(4.));
        carry(&bench, cx, foot);
        let hold = |cx: &mut VisualTestContext, frames| {
            for _ in 0..frames {
                cx.executor().advance_clock(FRAME);
            }
            bench.draw(cx);
        };
        hold(cx, 400);
        let marks = bench.marks(cx);
        assert_eq!(marks.last().unwrap(), &("s59".into(), Mark::Below));
        // Beside the list nothing scrolls.
        carry(
            &bench,
            cx,
            point(list.right() + px(200.), list.top() + px(4.)),
        );
        let offset = bench.rail(cx, |rail, _| rail.scroll.offset());
        hold(cx, 20);
        assert_eq!(bench.rail(cx, |rail, _| rail.scroll.offset()), offset);
        let head = point(list.center().x, list.top() + px(4.));
        carry(&bench, cx, head);
        hold(cx, 400);
        assert_eq!(bench.marks(cx)[0], ("s0".into(), Mark::Above));
        drop_at(&bench, cx, head);
        assert_eq!(bench.moves(cx), [("s1".into(), "s0".into())]);
    }

    // Catches the keyboard moving a session the wrong way or past an end.
    #[gpui::test]
    fn the_menu_moves_a_session_one_place(cx: &mut TestAppContext) {
        let (mut bench, cx) = open(cx);
        for (slug, up, down) in [
            ("a", None, Some("b")),
            ("c", Some("b"), Some("d")),
            ("e", Some("d"), None),
        ] {
            for (id, target) in [("session-Move up", up), ("session-Move down", down)] {
                let at = row(cx, slug).center();
                cx.simulate_mouse_down(at, MouseButton::Right, Default::default());
                cx.simulate_mouse_up(at, MouseButton::Right, Default::default());
                bench.draw(cx);
                let item = cx.debug_bounds(id).unwrap().center();
                cx.simulate_click(item, Default::default());
                bench.draw(cx);
                let expected = target.map(|target| (slug.into(), target.into()));
                assert_eq!(bench.moves(cx), Vec::from_iter(expected), "{slug} {id}");
                cx.simulate_keystrokes("escape escape");
                bench.draw(cx);
                bench.sent.take();
            }
        }
        bench.unmoved(cx);
    }
}
