use super::*;
use crate::{
    theme::*,
    ui::{self, ActionIcon, Button, Control, KeySize, MenuItem},
};
use gpui::{Div, MouseButton, Role, div, img, prelude::*, rgb};

fn count(text: String) -> Div {
    key_text(div(), false, false)
        .text_color(rgb(ON_KEY))
        .child(text)
}

impl Workbench {
    pub(crate) fn gallery_menu(&self, stamp: u64, cx: &Context<Self>) -> Div {
        let mut menu = column();
        for (label, op) in [
            ("Copy", Op::Copy),
            ("Copy path", Op::Path),
            ("Show file", Op::Reveal),
        ] {
            menu = menu.child(self.bind_in(
                Layer::Menu,
                Control::menu(label, label, MenuItem::Action),
                Intent::Gallery(stamp, op),
                cx,
            ))
        }
        menu
    }

    fn gallery_navigation(&self, full: bool, cx: &mut Context<Self>) -> Div {
        let g = &self.gallery;
        let doc = self.view.gallery_doc().unwrap();
        let mut pos = count(format!("{} of {}", g.index, doc.assets.len()))
            .min_w(units(54.))
            .text_center();
        let prev = self.bind(
            Control::icon("gallery-prev", "Previous", ActionIcon::Left, None)
                .size(KeySize::Standard),
            self.gallery_intent(Op::Step(-1)),
            cx,
        );
        let next = self.bind(
            Control::icon("gallery-next", "Next", ActionIcon::Right, None).size(KeySize::Standard),
            self.gallery_intent(Op::Step(1)),
            cx,
        );
        if full {
            pos = pos.text_color(rgb(TEXT));
            return row()
                .absolute()
                .bottom(units(30.))
                .left_0()
                .right_0()
                .justify_center()
                .child(
                    row()
                        .id("gallery-bar")
                        .debug_selector(|| "gallery-bar".into())
                        .gap(units(9.))
                        .px(units(12.))
                        .py(units(11.))
                        .rounded(units(RADIUS))
                        .bg(rgb(RAISED))
                        .border_b(units(5.))
                        .border_color(rgb(RAIL))
                        .shadow_lg()
                        .child(prev)
                        .child(pos)
                        .child(next)
                        .child(div().w(units(14.)))
                        .child(self.bind(
                            Control::button("gallery-close", "Close", Button::Neutral),
                            self.gallery_intent(Op::Leave),
                            cx,
                        )),
                );
        }
        let switch = ui::segmented("One", "All", g.all, |control, all| {
            self.bind(control, self.gallery_intent(Op::All(all)), cx)
        });
        row()
            .h(units(54.))
            .gap(units(14.))
            .child(switch)
            .child(div().flex_1())
            .child(pos)
            .child(row().gap(units(6.)).child(prev).child(next))
    }

    fn gallery_well(&self, full: bool, cx: &mut Context<Self>) -> Div {
        let mut well = column()
            .flex_1()
            .relative()
            .items_center()
            .justify_center()
            .overflow_hidden()
            .bg(rgb(if full { WELL_DEEP } else { WELL }))
            .when(!full, |d| {
                d.rounded(units(RADIUS)).child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .right_0()
                        .h(units(3.))
                        .bg(rgb(0x11131d)),
                )
            });
        let item = self.gallery.current();
        let message = match item.map(|a| &a.content) {
            Some(Ok(Some(image))) => {
                let image = img(image.clone())
                    .id(format!("gallery-image-{}", image.id.0))
                    .size_full();
                if full {
                    return well.child(image);
                }
                return well.child(
                    self.bind(
                        Control::feature("gallery-image", "Open full screen")
                            .quiet_when(true)
                            .content(|d| d.size_full().px_0().child(image)),
                        self.gallery_intent(Op::Full),
                        cx,
                    ),
                );
            }
            Some(Err(message)) => *message,
            Some(Ok(None)) => "Videos open outside qrouton",
            None => "Loading…",
        };
        well = well.child(
            Metrics(15., 23.)
                .apply(div())
                .text_center()
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(rgb(BRIGHT))
                .child(message),
        );
        if item.is_some_and(|a| matches!(a.content, Ok(None))) {
            well = well.child(div().mt(units(16.)).child(self.bind(
                Control::button(
                    "gallery-player",
                    "Open in your video player",
                    Button::Neutral,
                ),
                self.gallery_intent(Op::Play),
                cx,
            )))
        }
        well
    }

    fn gallery_grid(&mut self, inset: f32, cx: &mut Context<Self>) -> Div {
        let available = self.work_width() - 2. * inset;
        let cols = (((available + 18.) / 190.).floor() as usize).clamp(1, 3);
        let tile = ((available - (cols - 1) as f32 * 18.) / cols as f32).clamp(1., 172.);
        let len = self.view.gallery_doc().unwrap().assets.len();
        if std::mem::take(&mut self.gallery.reveal) {
            self.gallery.grid.scroll_to_item(
                (self.gallery.index as usize - 1) / cols,
                gpui::ScrollStrategy::Nearest,
            );
        }
        let list = gpui::uniform_list(
            "gallery-grid",
            len.div_ceil(cols),
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                let visible =
                    range.start * cols..(range.end * cols).min(len).min(range.start * cols + 48);
                let first = range.start;
                range
                    .map(|row_ix| {
                        let mut line = row()
                            .w_full()
                            .h(units(167.))
                            .items_start()
                            .gap(units(18.))
                            .px(units(inset))
                            .pt(units(8.));
                        if row_ix == first {
                            let owner = cx.weak_entity();
                            let visible = visible.clone();
                            line = line.child(
                                gpui::canvas(
                                    move |_, _, cx| {
                                        let _ = owner.update(cx, |this, cx| {
                                            this.gallery.prune(
                                                |(index, thumb)| {
                                                    !thumb
                                                        || visible.contains(&(index as usize - 1))
                                                },
                                                cx,
                                            );
                                            for i in visible {
                                                this.fetch_image(i as i32 + 1, true, cx)
                                            }
                                        });
                                    },
                                    |_, _, _, _| (),
                                )
                                .absolute()
                                .size_full(),
                            );
                        }
                        for i in row_ix * cols..((row_ix + 1) * cols).min(len) {
                            let index = i as i32 + 1;
                            let current = this.gallery.index == index;
                            let item = &this.view.gallery_doc().unwrap().assets[i];
                            let label = item
                                .source
                                .rsplit('/')
                                .next()
                                .unwrap_or_default()
                                .to_owned();
                            let mut frame = column()
                                .h(units(118.))
                                .w_full()
                                .items_center()
                                .justify_center()
                                .bg(rgb(WELL))
                                .rounded(units(RADIUS))
                                .when(current, |d| d.border_2().border_color(rgb(BLUE)));
                            frame = if item.kind == "video" {
                                frame.child(icon(Icon::Play, QUIET).size(units(26.)))
                            } else {
                                match this.gallery.images.get(&(index, true)).map(|l| &l.content) {
                                    Some(Ok(Some(image))) => {
                                        frame.child(img(image.clone()).size_full())
                                    }
                                    Some(Err(_)) => frame.child(icon(Icon::Warning, GOLD)),
                                    _ => frame.child(small().child("…")),
                                }
                            };
                            let caption = row()
                                .mt(units(7.))
                                .gap(units(7.))
                                .w_full()
                                .child(
                                    LABEL
                                        .apply(mono(div()))
                                        .text_color(rgb(if current { BRIGHT } else { DIM }))
                                        .child(index.to_string()),
                                )
                                .child(
                                    Metrics(12., 17.)
                                        .apply(div())
                                        .min_w_0()
                                        .truncate()
                                        .text_color(rgb(if current { BRIGHT } else { DIM }))
                                        .child(label.clone()),
                                );
                            let control = Control::feature(
                                format!("gallery-tile-{index}"),
                                format!("{} {index}, {label}", item.kind),
                            )
                            .content(|d| {
                                d.flex_col()
                                    .justify_start()
                                    .px_0()
                                    .gap_0()
                                    .h(units(147.))
                                    .w(units(tile))
                                    .child(frame)
                                    .child(div().h(units(5.)).w_full().bg(rgb(if current {
                                        BLUE
                                    } else {
                                        0x131521
                                    })))
                                    .child(caption)
                            });
                            line = line.child(this.bind(
                                control,
                                this.gallery_intent(Op::Choose(index)),
                                cx,
                            ));
                        }
                        line
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.gallery.grid)
        .size_full();
        column().flex_1().overflow_hidden().child(list)
    }

    pub(crate) fn gallery_panel(&mut self, cx: &mut Context<Self>) -> Div {
        let Some(doc) = self.view.gallery_doc() else {
            let error = self
                .view
                .selected_tab()
                .and_then(|id| self.view.document_errors.get(id))
                .cloned()
                .unwrap_or_else(|| "Loading gallery…".into());
            return column().p_4().child(error);
        };
        let index = self.gallery.index;
        let item = doc.assets[index as usize - 1].clone();
        self.fetch_image(index, false, cx);
        let g = &self.gallery;
        let mut panel = column()
            .flex_1()
            .relative()
            .overflow_hidden()
            .id(format!("gallery-{}", g.generation))
            .debug_selector(|| "gallery".into())
            .role(Role::Group)
            .aria_label("Gallery")
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                    if this.layer() == Layer::Workbench && !this.composing() {
                        this.context_menu(
                            event.position,
                            Popup::Gallery(this.gallery.generation),
                            window,
                            cx,
                        )
                    }
                }),
            );
        if let Some(full) = &g.full {
            panel = panel
                .on_mouse_move(cx.listener(|this, _, _, cx| this.wake_gallery(cx)))
                .child(self.gallery_well(true, cx));
            if full.timer.is_some() {
                panel = panel.child(self.gallery_navigation(true, cx))
            }
        } else {
            let inset = if self.work_width() >= 550. { 44. } else { 14. };
            let copied = |op| g.copied.as_ref().is_some_and(|(active, _)| *active == op);
            let header = row()
                .flex_none()
                .h(units(64.))
                .pt(units(12.))
                .px(units(inset))
                .gap(units(10.))
                .child(
                    LABEL
                        .apply(mono(div()))
                        .flex_none()
                        .text_color(rgb(ON_KEY))
                        .child("Gallery"),
                )
                .child(
                    Metrics(12., 17.)
                        .apply(mono(div()))
                        .min_w_0()
                        .truncate()
                        .text_color(rgb(QUIET))
                        .id("gallery-source")
                        .role(Role::Label)
                        .aria_label(item.source.clone())
                        .tooltip(move |_, cx| {
                            cx.new(|_| ui::Tooltip(item.path.clone().into())).into()
                        })
                        .child(item.source),
                )
                .child(
                    self.bind(
                        Control::icon(
                            "gallery-path",
                            "Copy path",
                            ActionIcon::Copy(copied(Op::Path)),
                            None,
                        )
                        .size(KeySize::Small),
                        self.gallery_intent(Op::Path),
                        cx,
                    ),
                );
            let small = self.work_width() < 360.;
            let mut keys = row()
                .flex_none()
                .flex_wrap()
                .gap(units(if small { 5. } else { 9. }))
                .pt(units(14.))
                .pb(units(4.));
            for (id, label, op) in [
                ("gallery-full", "Full screen", Op::Full),
                (
                    "gallery-copy",
                    if copied(Op::Copy) {
                        "Copied"
                    } else if item.kind == "video" {
                        "Copy video"
                    } else {
                        "Copy image"
                    },
                    Op::Copy,
                ),
                ("gallery-show", "Show file", Op::Reveal),
            ] {
                let key = Control::button(id, label, Button::Neutral).size(if small {
                    KeySize::Small
                } else {
                    KeySize::Standard
                });
                keys = keys.child(self.bind(key, self.gallery_intent(op), cx));
            }
            let footer = column()
                .flex_none()
                .bg(rgb(RAIL))
                .pl(units(inset))
                .pr(units(20.))
                .child(keys)
                .child(self.gallery_navigation(false, cx));
            let content = if g.all {
                self.gallery_grid(inset, cx)
            } else {
                column()
                    .flex_1()
                    .px(units(inset))
                    .pt(units(8.))
                    .pb(units(20.))
                    .child(self.gallery_well(false, cx))
            };
            panel = panel.child(header).child(content).child(footer);
        }
        if let Some(error) = self.gallery.error {
            panel = panel.child(
                small()
                    .absolute()
                    .top(units(6.))
                    .left(units(14.))
                    .bg(rgb(WELL))
                    .text_color(rgb(GOLD))
                    .id("gallery-error")
                    .role(Role::Alert)
                    .aria_label(error)
                    .child(error),
            )
        }
        column().flex_1().child(panel)
    }
}
