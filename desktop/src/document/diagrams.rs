use super::*;
use crate::{diagrams::Frame, session::Action};
use gpui::{AnyElement, img};

impl Reader {
    pub(super) fn shows_drawing(&self, block: &Range<usize>) -> bool {
        let doc = &self.source.doc;
        let range =
            self.source.lines[block.start].span.start..self.source.lines[block.end - 1].span.end;
        overlapping(&self.matches, &range).is_empty()
            && !(doc.line > 0
                && doc.line <= block.end as i32
                && doc.to.max(doc.line) > block.start as i32)
            && self
                .drawings
                .frames
                .get(&block.start)
                .is_some_and(|f| f.image.is_some() && !f.source)
    }
}
impl Workbench {
    pub(crate) fn sync_diagrams(&mut self, cx: &mut Context<Self>) {
        for (id, r) in &mut self.workspace.readers {
            let a = &r.source.artifact;
            if a.diagrams.is_empty() {
                continue;
            }
            let Some(draw) = self.view.diagrams.get(id) else {
                self.commands.send(
                    &self.view,
                    Action::Draw(id.clone(), r.source.doc.hash.clone()),
                );
                continue;
            };
            for block in &a.diagrams {
                let line = block.start;
                if r.drawings.frames.contains_key(&line) {
                    continue;
                }
                let Some(diagram) = draw.drawings.get(&(line as i32 + 1)) else {
                    continue;
                };
                let mut frame = Frame::default();
                if !diagram.error.is_empty() {
                    frame.failure = Some(diagram.error.clone());
                } else {
                    let renderer = cx.svg_renderer().clone();
                    let id = id.clone();
                    let diagram = diagram.clone();
                    cx.spawn(async move |this, cx| {
                        let request = diagram.request;
                        let image = cx
                            .background_executor()
                            .spawn(async move {
                                // D2 embeds webfonts. The local rasterizer resolves system faces only.
                                let svg = diagram.svg.replacen(
                                    "</svg>",
                                    r#"<style>svg text, svg tspan {font-family: 'DejaVu Sans', 'Arial', sans-serif !important;}</style></svg>"#,
                                    1,
                                );
                                renderer
                                    .render_single_frame(svg.as_bytes(), 1.)
                                    .ok()
                            })
                            .await;
                        let _ = this.update(cx, |this, cx| {
                            if this
                                .view
                                .diagrams
                                .get(&id)
                                .is_some_and(|d| d.request == request)
                                && let Some(reader) = this.workspace.readers.get_mut(&id)
                                && let Some(frame) = reader.drawings.frames.get_mut(&line)
                            {
                                frame.image = image;
                                if frame.image.is_none() {
                                    frame.failure = Some("Couldn’t display the diagram.".into());
                                }
                                reader.scroll.remeasure();
                                cx.notify();
                            }
                        });
                    })
                    .detach();
                }
                r.drawings.frames.insert(line, frame);
            }
        }
    }

    pub(super) fn diagram_line(
        &self,
        id: &str,
        i: usize,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let r = &self.workspace.readers[id];
        let block = r.source.artifact.diagrams.iter().find(|b| b.contains(&i))?;
        let start = block.start;
        let doc = &r.source.doc;
        let range = r.source.lines[start].span.start..r.source.lines[block.end - 1].span.end;
        if !overlapping(&r.matches, &range).is_empty()
            || (doc.line > 0 && doc.line <= block.end as i32 && doc.to.max(doc.line) > start as i32)
        {
            return None;
        }
        let frame = r.drawings.frames.get(&start);
        let margin = if compact { 12. } else { READING_MARGIN };
        if let Some(frame) = frame
            && let Some(image) = &frame.image
            && r.shows_drawing(block)
        {
            if i != start {
                return Some(div().h(units(0.)).into_any_element());
            }
            return Some(
                self.drawing(id, start, image, frame, compact, false, cx)
                    .into_any_element(),
            );
        }
        if i != start {
            return None;
        }
        let failed = self.view.diagrams.get(id).is_some_and(|d| d.failed);
        let error = frame
            .and_then(|f| f.failure.as_deref())
            .or(failed.then_some("Couldn’t request this diagram."));
        let mut status = column().w_full().bg(rgb(WELL)).px(units(margin)).py_2();
        if frame.is_some_and(|f| f.source) {
            status = status.child(self.document_control(
                id,
                Control::button(("drawing", start), "Show diagram", Button::Neutral),
                Op::Source(start),
                cx,
            ));
        } else {
            status = status.child(
                small()
                    .text_color(rgb(if error.is_some() { RED } else { DIM }))
                    .child(error.unwrap_or("Drawing diagram…").to_owned()),
            );
        }
        Some(status.into_any_element())
    }

    fn drawing(
        &self,
        id: &str,
        line: usize,
        image: &Arc<gpui::RenderImage>,
        frame: &Frame,
        compact: bool,
        full: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let selected = self.view.selected_tab() == Some(id);
        let margin = if compact { 10. } else { READING_MARGIN - 12. };
        let area = if full { self.width } else { self.work_width() } - 2. * margin;
        let size = image.size(0);
        let w = size.width.0 as f32 / gpui::SMOOTH_SVG_SCALE_FACTOR;
        let h = size.height.0 as f32 / gpui::SMOOTH_SVG_SCALE_FACTOR;
        let fit = (area / w)
            .min(if full { (self.height - 70.) / h } else { 1. })
            .max(0.01);
        let zoom = fit * 1.25f32.powi(frame.zoom);
        let height = if full {
            self.height - 70.
        } else {
            (h * fit).clamp(100., 390.)
        };
        let scroll = frame.scroll.clone();
        let pan = scroll.clone();
        let drag = frame.drag.clone();
        let begin = drag.clone();
        let content = div()
            .id(("diagram", line))
            .w_full()
            .h(units(height))
            .overflow_scroll()
            .track_scroll(&scroll)
            .when(frame.zoom > 0, |d| d.cursor(gpui::CursorStyle::OpenHand))
            .on_mouse_down(MouseButton::Left, move |e, _, _| {
                begin.set(Some(e.position))
            })
            .on_mouse_move(move |e, window, cx| {
                if e.pressed_button == Some(MouseButton::Left) {
                    if let Some(previous) = drag.replace(Some(e.position)) {
                        pan.set_offset(pan.offset() + e.position - previous);
                        window.refresh();
                    }
                    cx.stop_propagation();
                }
            })
            .child(
                div()
                    .min_w_full()
                    .min_h_full()
                    .flex()
                    .justify_center()
                    .items_center()
                    .w(units(w * zoom))
                    .h(units(h * zoom))
                    .child(
                        img(image.clone())
                            .flex_none()
                            .w(units(w * zoom))
                            .h(units(h * zoom)),
                    ),
            );
        let mut keys = row()
            .gap(units(KEY_GAP))
            .px_2()
            .py_2()
            .flex_none()
            .flex_wrap();
        if selected {
            for (name, test, step) in [("−", "out", -1), ("+", "in", 1)] {
                let key =
                    Control::button((test, line), name, Button::Neutral).size(ui::KeySize::Small);
                keys = keys.child(
                    if (step < 0 && frame.zoom == 0) || (step > 0 && frame.zoom >= 10) {
                        key.disabled()
                    } else {
                        self.document_control(id, key, Op::Zoom(line, step), cx)
                    },
                );
                if step < 0 {
                    keys = keys.child(self.document_control(
                        id,
                        Control::number(("zoom", line), format!("{:.0}%", zoom * 100.), false),
                        Op::Zoom(line, 0),
                        cx,
                    ));
                }
            }
            keys = keys.child(div().flex_1());
            if !full {
                keys = keys.child(
                    self.document_control(
                        id,
                        Control::button(("source", line), "Source", Button::Neutral)
                            .size(ui::KeySize::Small),
                        Op::Source(line),
                        cx,
                    ),
                );
            }
            keys = keys.child(
                self.document_control(
                    id,
                    Control::button(
                        ("full", line),
                        if full { "Close" } else { "Full screen" },
                        Button::Neutral,
                    )
                    .size(ui::KeySize::Small),
                    Op::Full(line),
                    cx,
                ),
            );
        }
        column()
            .w_full()
            .px(units(margin))
            .bg(rgb(WELL))
            .rounded(units(RADIUS))
            .child(content)
            .child(keys)
    }
    pub(crate) fn dismiss_diagram(&mut self) -> bool {
        self.view
            .selected_tab()
            .and_then(|id| self.workspace.readers.get_mut(id))
            .and_then(|r| r.drawings.full.take())
            .is_some()
    }
    pub(crate) fn expanded_diagram(&self, cx: &mut Context<Self>) -> Option<Div> {
        let id = self.view.selected_tab()?;
        let r = self.workspace.readers.get(id)?;
        let line = r.drawings.full?;
        let frame = r.drawings.frames.get(&line)?;
        Some(
            column()
                .absolute()
                .inset_0()
                .bg(rgb(WELL))
                .occlude()
                .child(self.drawing(id, line, frame.image.as_ref()?, frame, true, true, cx)),
        )
    }
}
impl Reader {
    pub(super) fn diagram_action(&mut self, op: Op) {
        match op {
            Op::Zoom(i, n) => {
                if let Some(frame) = self.drawings.frames.get_mut(&i) {
                    frame.zoom = if n == 0 {
                        0
                    } else {
                        (frame.zoom + n).clamp(0, 10)
                    };
                    if frame.zoom == 0 {
                        frame.scroll.set_offset(Default::default());
                    }
                }
            }
            Op::Full(i) => {
                self.drawings.full = if self.drawings.full.is_some() {
                    None
                } else {
                    Some(i)
                }
            }
            Op::Source(i) => {
                if let Some(frame) = self.drawings.frames.get_mut(&i) {
                    frame.source = !frame.source;
                }
            }
            _ => (),
        }
    }
}
