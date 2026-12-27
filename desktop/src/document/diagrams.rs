use super::*;
use crate::{diagrams::Frame, session::Action};
use gpui::{AnyElement, img};

struct Fit {
    width: f32,
    height: f32,
    viewport: f32,
}
fn fitted_size(width: f32, height: f32, area: f32, screen_height: Option<f32>) -> Fit {
    let fit = (area / width)
        .min(screen_height.map_or(1., |h| h / height))
        .max(0.);
    let height = height * fit;
    Fit {
        width: width * fit,
        height,
        viewport: screen_height.unwrap_or(height.max(100.)),
    }
}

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

struct Raster {
    session: String,
    id: String,
    source: String,
    hash: String,
    request: u32,
    line: usize,
}
impl Raster {
    fn install(
        self,
        view: &View,
        workspace: &mut Workspace,
        image: Option<Arc<gpui::RenderImage>>,
    ) -> bool {
        if view.chrome.slug != self.session
            || view
                .diagrams
                .get(&self.id)
                .is_none_or(|d| d.request != self.request)
        {
            return false;
        }
        let Some(reader) = workspace.readers.get_mut(&self.id) else {
            return false;
        };
        let doc = &reader.source.doc;
        if doc.source != self.source || doc.hash != self.hash {
            return false;
        }
        let Some(frame) = reader.drawings.frames.get_mut(&self.line) else {
            return false;
        };
        frame.image = image;
        if frame.image.is_none() {
            frame.failure = Some(strings::DIAGRAM_FAILED.into());
        }
        reader.scroll.remeasure();
        workspace.visible(view, &self.id)
    }
}
impl Workbench {
    pub(crate) fn sync_diagrams(&mut self, cx: &mut Context<Self>) {
        for (id, r) in &mut self.reader.workspace.borrow_mut().readers {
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
                    let target = Raster {
                        session: self.view.chrome.slug.clone(),
                        id: id.clone(),
                        source: r.source.doc.source.clone(),
                        hash: r.source.doc.hash.clone(),
                        request: diagram.request,
                        line,
                    };
                    let diagram = diagram.clone();
                    let view = self.reader.view.downgrade();
                    cx.spawn(async move |_, cx| {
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
                        let _ = view.update(cx, |pane, cx| {
                            let visible = pane.owner.read_with(cx, |main, _| {
                                target.install(&main.view, &mut pane.workspace.borrow_mut(), image)
                            });
                            if visible.unwrap_or(false) {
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
        let r = &self.reader.workspace.borrow().readers[id];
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
        let pane = if full {
            self.width
        } else if let Some(other) = self.reader.workspace.borrow().comparison(&self.view) {
            let partner = if selected {
                Some(other)
            } else {
                self.view.selected_tab()
            };
            let grow = if partner
                .and_then(|id| self.view.documents.get(id))
                .is_some_and(|doc| doc.format == "diff")
            {
                PATCH_GROW
            } else {
                1.
            };
            (self.work_width() - 1.) / (1. + grow)
        } else {
            self.work_width()
        };
        let screen_height = full.then_some((self.height - 70.).max(0.));
        let size = image.size(0);
        let fit = fitted_size(
            size.width.0 as f32 / gpui::SMOOTH_SVG_SCALE_FACTOR,
            size.height.0 as f32 / gpui::SMOOTH_SVG_SCALE_FACTOR,
            pane - 2. * margin,
            screen_height,
        );
        let zoom = 1.25f32.powi(frame.zoom);
        let scroll = if full {
            frame.full_scroll.clone()
        } else {
            frame.scroll.clone()
        };
        let pan = scroll.clone();
        let drag = frame.drag.clone();
        let begin = drag.clone();
        let page = Page::Document(id.to_owned(), self.view.documents[id].hash.clone());
        let content = div()
            .id(("diagram", line))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &gpui::MouseDownEvent, w, cx| {
                    if page.current(this) {
                        this.context_menu(
                            event.position,
                            Popup::Image(page.clone(), line as i32 + 1),
                            w,
                            cx,
                        );
                        cx.stop_propagation();
                    }
                }),
            )
            .w_full()
            .h(units(fit.viewport))
            .flex_none()
            .when(frame.zoom > 0, |d| {
                d.overflow_scroll()
                    .track_scroll(&scroll)
                    .cursor(gpui::CursorStyle::OpenHand)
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
            })
            .child(
                div()
                    .flex_none()
                    .min_w_full()
                    .min_h_full()
                    .flex()
                    .justify_center()
                    .items_center()
                    .w(units(fit.width * zoom))
                    .h(units(fit.height * zoom))
                    .child(
                        img(image.clone())
                            .flex_none()
                            .w(units(fit.width * zoom))
                            .h(units(fit.height * zoom)),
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
        let well = column()
            .w_full()
            .when(!full, |d| d.pt(units(12.)))
            .px(units(margin))
            .bg(rgb(WELL))
            .rounded(units(RADIUS))
            .child(content)
            .child(keys);
        if full {
            well
        } else {
            column().w_full().pt(units(20.)).pb(units(12.)).child(well)
        }
    }
    pub(crate) fn dismiss_diagram(&mut self) -> bool {
        let mut workspace = self.reader.workspace.borrow_mut();
        self.view
            .selected_tab()
            .and_then(|id| workspace.readers.get_mut(id))
            .and_then(|r| r.drawings.full.take())
            .is_some()
    }
    pub(crate) fn expanded_diagram(&self, cx: &mut Context<Self>) -> Option<Div> {
        let id = self.view.selected_tab()?;
        let workspace = self.reader.workspace.borrow();
        let r = workspace.readers.get(id)?;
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
                        frame.full_scroll.set_offset(Default::default());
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

#[test]
fn diagram_fit_keeps_tall_nodes_visible_and_preserves_intrinsic_width() {
    let tall = fitted_size(255., 448., 592., None);
    assert_eq!((tall.width, tall.height), (255., 448.));
    assert!(tall.viewport >= tall.height);
    let narrow = fitted_size(500., 1000., 250., None);
    assert_eq!((narrow.width, narrow.height), (250., 500.));
    assert!(narrow.viewport >= narrow.height);
    let full = fitted_size(500., 1000., 800., Some(600.));
    assert_eq!((full.width, full.height), (300., 600.));
    assert!(full.viewport >= full.height);
}

#[test]
fn raster_for_an_old_hash_cannot_replace_the_new_diagram_at_the_same_line() {
    let mut view = View::default();
    view.diagrams.insert("tab".into(), Default::default());
    let mut ws = Workspace::default();
    let mut reader = Reader::new(Arc::new(Document {
        hash: "new".into(),
        format: "markdown".into(),
        ..Default::default()
    }));
    reader.drawings.frames.insert(0, Frame::default());
    ws.readers.insert("tab".into(), reader);
    let finish = |hash: &str| Raster {
        session: String::new(),
        id: "tab".into(),
        source: String::new(),
        hash: hash.into(),
        request: 0,
        line: 0,
    };
    finish("old").install(&view, &mut ws, None);
    assert!(ws.readers["tab"].drawings.frames[&0].failure.is_none());
    finish("new").install(&view, &mut ws, None);
    assert!(ws.readers["tab"].drawings.frames[&0].failure.is_some());
}
