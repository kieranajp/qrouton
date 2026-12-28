use crate::{
    theme::*,
    ui::{Action, ActionIcon, Control, KeySize},
};
use gpui::{
    AnyElement, Context, Div, MouseButton, Task, UniformListScrollHandle, div, prelude::*, rgb,
};
use std::{ops::Range, time::Duration};

/// The most tiles one grid asks to load at once.
const VISIBLE: usize = 48;
const ACROSS: f32 = 18.;

/// Up to three tiles across, each at most 172 wide.
#[derive(Clone, Copy)]
pub(crate) struct Grid {
    pub inset: f32,
    pub columns: usize,
    pub tile: f32,
}

impl Grid {
    pub fn new(width: f32, inset: f32) -> Self {
        let available = width - 2. * inset;
        let columns = (((available + ACROSS) / 190.).floor() as usize).clamp(1, 3);
        let gaps = (columns - 1) as f32 * ACROSS;
        Self {
            inset,
            columns,
            tile: ((available - gaps) / columns as f32).clamp(1., 172.),
        }
    }

    pub fn reveal(&self, scroll: &UniformListScrollHandle, index: usize) {
        scroll.scroll_to_item(index / self.columns, gpui::ScrollStrategy::Nearest);
    }

    /// Draws `count` tiles in rows `height` high. `visible` hears which ones are on screen while
    /// they are drawn, so that only those load.
    pub fn draw<T: 'static>(
        self,
        id: &'static str,
        scroll: &UniformListScrollHandle,
        count: usize,
        height: f32,
        visible: fn(&mut T, Range<usize>, &mut Context<T>),
        tile: impl Fn(&mut T, usize, &mut Context<T>) -> AnyElement + 'static,
        cx: &mut Context<T>,
    ) -> Div {
        let columns = self.columns;
        let list = gpui::uniform_list(
            id,
            count.div_ceil(columns),
            cx.processor(move |this, rows: Range<usize>, _, cx| {
                let from = rows.start * columns;
                let shown = from..(rows.end * columns).min(count).min(from + VISIBLE);
                let first = rows.start;
                rows.map(|at| {
                    let mut line = row()
                        .w_full()
                        .h(units(height))
                        .items_start()
                        .gap(units(ACROSS))
                        .px(units(self.inset))
                        .pt(units(8.));
                    if at == first {
                        let owner = cx.weak_entity();
                        let shown = shown.clone();
                        line = line.child(
                            gpui::canvas(
                                move |_, _, cx| {
                                    let _ = owner.update(cx, |this, cx| visible(this, shown, cx));
                                },
                                |_, _, _, _| (),
                            )
                            .absolute()
                            .size_full(),
                        );
                    }
                    for index in at * columns..((at + 1) * columns).min(count) {
                        line = line.child(tile(this, index, cx));
                    }
                    line
                })
                .collect::<Vec<_>>()
            }),
        )
        .track_scroll(scroll)
        .size_full();
        column().flex_1().overflow_hidden().child(list)
    }
}

/// A tile: its picture on a crust, with a number and a name below.
pub(crate) fn tile(
    control: Control,
    width: f32,
    height: f32,
    frame: Div,
    current: bool,
    number: usize,
    name: String,
) -> Control {
    let ink = rgb(if current { BRIGHT } else { DIM });
    let caption = row()
        .mt(units(7.))
        .gap(units(7.))
        .w_full()
        .child(
            LABEL
                .apply(mono(div()))
                .text_color(ink)
                .child(number.to_string()),
        )
        .child(
            CAPTION
                .apply(div())
                .min_w_0()
                .truncate()
                .text_color(ink)
                .child(name),
        );
    control.content(|d| {
        d.flex_col()
            .justify_start()
            .px_0()
            .gap_0()
            .h(units(height))
            .w(units(width))
            .child(frame)
            .child(
                div()
                    .h(units(5.))
                    .w_full()
                    .bg(rgb(if current { BLUE } else { 0x131521 })),
            )
            .child(caption)
    })
}

/// Previous, the position, and next.
pub(crate) struct Stepper {
    pub position: Div,
    pub previous: Action,
    pub next: Action,
}

impl Stepper {
    pub fn new(
        ids: [&'static str; 2],
        labels: [&'static str; 2],
        at: usize,
        count: usize,
        bind: impl Fn(Control, i32) -> Action,
    ) -> Self {
        let key =
            |i: usize, icon| Control::icon(ids[i], labels[i], icon, None).size(KeySize::Standard);
        Self {
            position: key_text(div(), false, false)
                .text_color(rgb(ON_KEY))
                .min_w(units(54.))
                .text_center()
                .child(format!("{at} of {count}")),
            previous: bind(key(0, ActionIcon::Left), -1),
            next: bind(key(1, ActionIcon::Right), 1),
        }
    }

    /// The footer row, after the switch between one and all.
    pub fn row(self, switch: impl IntoElement) -> Div {
        row()
            .h(units(54.))
            .gap(units(14.))
            .child(switch)
            .child(div().flex_1())
            .child(self.position)
            .child(row().gap(units(6.)).child(self.previous).child(self.next))
    }
}

/// The keys over a viewer that fills the window. They hide when the pointer rests.
#[derive(Default)]
pub(crate) struct Bar(Option<Task<()>>);

impl Bar {
    pub fn shown(&self) -> bool {
        self.0.is_some()
    }

    /// Shows the bar for a while. `own` finds it again when the time is up.
    pub fn wake<T: 'static>(&mut self, own: fn(&mut T) -> Option<&mut Self>, cx: &mut Context<T>) {
        if !self.shown() {
            cx.notify();
        }
        self.0 = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(2500))
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Some(bar) = own(this) {
                    bar.0 = None;
                    cx.notify();
                }
            });
        }));
    }

    /// `above` stands over the keys.
    pub fn draw(
        id: &'static str,
        step: Stepper,
        keys: impl IntoIterator<Item = Action>,
        above: Option<AnyElement>,
    ) -> Div {
        column()
            .absolute()
            .bottom(units(30.))
            .left_0()
            .right_0()
            .items_center()
            .gap(units(10.))
            .children(above)
            .child(
                row()
                    .id(id)
                    .debug_selector(|| id.into())
                    .gap(units(9.))
                    .px(units(12.))
                    .py(units(11.))
                    .rounded(units(RADIUS))
                    .bg(rgb(RAISED))
                    .border_b(units(5.))
                    .border_color(rgb(RAIL))
                    .shadow_lg()
                    // A click between the keys is not a click on what they cover.
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(step.previous)
                    .child(step.position.text_color(rgb(TEXT)))
                    .child(step.next)
                    .child(div().w(units(14.)))
                    .children(keys),
            )
    }
}
