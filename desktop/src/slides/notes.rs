use super::{Op, Slides, presentation::PREVIEW};
use crate::{
    commands::Shortcut, frame, platform, setup::traverse, shortcuts, strings::slides as words,
    theme::*, ui::Control, viewer::Stepper, window::Workbench,
};
use gpui::{
    AnyWindowHandle, App, Context, Entity, FocusHandle, KeyDownEvent, Role, WeakEntity, Window,
    WindowButton, div, prelude::*, px, rgb,
};
use std::time::Duration;

/// The speaker notes window. The talk it shows belongs to `Slides`.
pub(crate) struct Notes {
    slides: Entity<Slides>,
    owner: WeakEntity<Workbench>,
    main: AnyWindowHandle,
    focus: FocusHandle,
}

fn clock(elapsed: Duration) -> String {
    let seconds = elapsed.as_secs();
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

impl Notes {
    pub fn new(
        slides: Entity<Slides>,
        owner: WeakEntity<Workbench>,
        main: AnyWindowHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        cx.on_focus_lost(window, |this, window, cx| this.focus.focus(window, cx))
            .detach();
        focus.focus(window, cx);
        cx.observe(&slides, |_, _, cx| cx.notify()).detach();
        let id = window.window_handle().window_id();
        cx.on_release(move |this, cx| {
            this.slides
                .update(cx, |slides, cx| slides.notes_closed(id, cx))
        })
        .detach();
        cx.spawn(async move |this, cx| {
            while let Ok(Some(elapsed)) = this.update(cx, |this, cx| {
                cx.notify();
                this.slides.read(cx).elapsed(cx)
            }) {
                let left = Duration::from_secs(elapsed.as_secs() + 1) - elapsed;
                cx.background_executor().timer(left).await;
            }
        })
        .detach();
        Self {
            slides,
            owner,
            main,
            focus,
        }
    }

    /// Runs something in the workbench, which is busy with neither window by then.
    fn ask(
        &self,
        ask: impl FnOnce(&mut Workbench, &mut Window, &mut Context<Workbench>) + 'static,
        cx: &mut App,
    ) {
        let (main, owner) = (self.main, self.owner.clone());
        cx.defer(move |cx| {
            let _ = main.update(cx, |_, window, cx| {
                owner.update(cx, |this, cx| ask(this, window, cx))
            });
        });
    }

    fn turn(&self, op: Op, cx: &mut App) {
        if op == Op::Stop {
            return self.ask(|this, window, cx| this.stop_presenting(window, cx), cx);
        }
        self.slides.update(cx, |slides, cx| slides.turn(op, cx));
    }

    fn quit(&self, cx: &mut App) {
        let quit = |this: &mut Workbench, window: &mut Window, cx: &mut Context<Workbench>| {
            this.invoke(Shortcut::Quit, window, cx);
            // Its question about unsaved answers is in the other window.
            window.activate_window();
        };
        self.ask(quit, cx);
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let stroke = &e.keystroke;
        let control = !self.focus.is_focused(window);
        if traverse(e, window, cx) || control && matches!(stroke.key.as_str(), "enter" | "space") {
            return;
        }
        if let Some(op) = self.slides.read(cx).talk_key(stroke) {
            if op == Op::Stop {
                let held = stroke.key.clone();
                self.ask(|this, _, _| this.held_control = Some(held), cx);
            }
            self.turn(op, cx);
        } else if let Some(Shortcut::Quit) =
            shortcuts::shortcut(stroke, false, cfg!(target_os = "macos"))
        {
            self.quit(cx);
        } else {
            return;
        }
        window.prevent_default();
        cx.stop_propagation();
    }
}

impl Render for Notes {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let scale = self.slides.read(cx).scale();
        set_scale(window, scale);
        let width = f32::from(window.viewport_size().width) / scale;
        let surface = interface(column())
            .size_full()
            .bg(rgb(PANEL))
            .text_color(rgb(TEXT))
            .id("notes")
            .debug_selector(|| "notes".into())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_action(|_: &platform::CloseWindow, window, _| window.remove_window())
            .on_action(cx.listener(|this, _: &platform::Quit, _, cx| this.quit(cx)));
        let page = self
            .slides
            .update(cx, |slides, cx| slides.page(width, window, cx));
        let Some(page) = page else {
            return surface;
        };
        let side = || row().flex_none().w(units(90.));
        let close = Control::window_button(WindowButton::Close, false)
            .on_activate(|_, window, _| window.remove_window());
        let time = clock(page.elapsed);
        let header = row()
            .flex_none()
            .h(units(50.))
            .pl(units(18.))
            .pr(units(20.))
            .bg(rgb(CHROME))
            .child(side().when(!cfg!(target_os = "macos"), |d| d.child(close)))
            .child(
                div()
                    .flex_1()
                    .text_center()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(rgb(ON_KEY))
                    .child(words::NOTES),
            )
            .child(
                side()
                    .justify_end()
                    .id("notes-time")
                    .debug_selector(|| "notes-time".into())
                    .role(Role::Label)
                    .aria_label(format!("{}, {time}", words::ELAPSED))
                    .child(BODY.apply(mono(div())).text_color(rgb(DIM)).child(time)),
            );
        let stale = page.stale.then(|| {
            row()
                .mb(units(16.))
                .gap(units(8.))
                .id("notes-stale")
                .debug_selector(|| "notes-stale".into())
                .role(Role::Alert)
                .aria_label(words::NOT_A_DECK)
                .text_color(rgb(GOLD))
                .child(icon(Icon::Warning, GOLD))
                .child(div().min_w_0().child(words::NOT_A_DECK))
        });
        let (drawn, spoken) = page.words;
        let body = column()
            .flex_1()
            .min_h_0()
            .id(("notes-page", page.at))
            .overflow_y_scroll()
            .child(
                column()
                    .flex_none()
                    .px(units(30.))
                    .pt(units(26.))
                    .pb(units(24.))
                    .children(stale)
                    .child(
                        div()
                            .id("notes-words")
                            .role(Role::Label)
                            .aria_label(page.title)
                            .aria_description(spoken)
                            .child(drawn),
                    ),
            );
        let label = |text| div().text_color(rgb(DIM)).child(text);
        let mut next = row()
            .gap(units(18.))
            .pl(units(30.))
            .pr(units(20.))
            .pt(units(20.))
            .pb(units(14.))
            .id("notes-upcoming")
            .role(Role::Label);
        if let Some((slide, name, title)) = page.next {
            let picture = div()
                .flex_none()
                .w(units(PREVIEW))
                .rounded(units(RADIUS))
                .shadow(vec![gpui::BoxShadow::new(
                    px(0.),
                    pixels(window, 5.),
                    rgb(0x11131d).into(),
                )])
                .debug_selector(|| "notes-next-slide".into())
                .child(slide);
            next = next
                .aria_label(words::upcoming(&name))
                .child(picture)
                .child(
                    column()
                        .min_w_0()
                        .child(label(words::NEXT))
                        .child(div().mt(units(3.)).child(title)),
                );
        } else {
            next = next
                .debug_selector(|| "notes-last".into())
                .aria_label(words::LAST)
                .child(label(words::LAST));
        }
        let can = |by: i32| (page.at as i32 + by) as usize;
        let step = Stepper::new(
            ["notes-prev", "notes-next"],
            ["Previous slide", "Next slide"],
            page.at + 1,
            page.count,
            |control, by| {
                if page.at as i32 + by < 0 || can(by) >= page.count {
                    return control.disabled();
                }
                control.on_activate(cx.listener(move |this, _, _, cx| this.turn(Op::Step(by), cx)))
            },
        );
        let footer = column().flex_none().bg(rgb(RAIL)).child(next).child(
            row()
                .h(units(54.))
                .gap(units(6.))
                .pl(units(30.))
                .pr(units(20.))
                .pb(units(4.))
                .child(step.position.flex_1().text_left().text_color(rgb(DIM)))
                .child(step.previous)
                .child(step.next),
        );
        surface
            .child(frame::header(header))
            .child(body)
            .child(footer)
            .children(frame::Frame::read(window, cx).edges())
    }
}

#[test]
fn the_clock_counts_minutes_past_an_hour() {
    assert_eq!(clock(Duration::from_millis(252_900)), "4:12");
    assert_eq!(clock(Duration::from_secs(3_905)), "65:05");
}
