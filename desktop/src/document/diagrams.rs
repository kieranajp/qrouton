use super::*;
use crate::{
    diagrams::{Frame, Picture},
    svg::Drawing,
};
use gpui::{AnyElement, canvas, img};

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
                .is_some_and(|f| f.picture.is_some() && !f.source)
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
        shown: &Shown,
        workspace: &mut Workspace,
        picture: Option<Rc<Picture>>,
    ) -> bool {
        if shown.slug != self.session
            || shown
                .diagrams
                .get(&self.id)
                .is_none_or(|&(request, _)| request != self.request)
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
        frame.picture = picture;
        if frame.picture.is_none() {
            frame.failure = Some(strings::DIAGRAM_FAILED.into());
        }
        reader.scroll.remeasure();
        true
    }
}
impl DocumentPane {
    /// Returns the documents, by ID and hash, whose diagrams the daemon still has to draw.
    pub(crate) fn sync_diagrams(
        &mut self,
        view: &View,
        cx: &mut Context<Self>,
    ) -> Vec<(String, String)> {
        let mut requests = Vec::new();
        for (id, r) in &mut self.workspace.readers {
            let a = &r.source.artifact;
            if a.diagrams.is_empty() {
                continue;
            }
            let Some(draw) = view.diagrams.get(id) else {
                requests.push((id.clone(), r.source.doc.hash.clone()));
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
                    let target = Raster {
                        session: view.chrome.slug.clone(),
                        id: id.clone(),
                        source: r.source.doc.source.clone(),
                        hash: r.source.doc.hash.clone(),
                        request: diagram.request,
                        line,
                    };
                    let diagram = diagram.clone();
                    cx.spawn(async move |this, cx| {
                        let drawing = cx
                            .background_executor()
                            .spawn(async move { Drawing::parse(&diagram.svg) })
                            .await;
                        let _ = this.update(cx, |pane, cx| {
                            let id = target.id.clone();
                            let picture = drawing
                                .ok()
                                .map(|drawing| Rc::new(Picture::new(drawing, cx.entity_id())));
                            if target.install(&pane.shown, &mut pane.workspace, picture)
                                && pane.shows(&id)
                            {
                                cx.notify();
                            }
                        });
                    })
                    .detach();
                }
                r.drawings.frames.insert(line, frame);
                cx.notify();
            }
        }
        requests
    }

    pub(super) fn diagram_line(&self, id: &str, i: usize, compact: bool) -> Option<AnyElement> {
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
            && let Some(picture) = &frame.picture
            && r.shows_drawing(block)
        {
            if i != start {
                return Some(div().h(units(0.)).into_any_element());
            }
            return Some(
                self.drawing(id, start, picture, frame, compact, None)
                    .into_any_element(),
            );
        }
        if i != start {
            return None;
        }
        let failed = self.shown.diagrams.get(id).is_some_and(|d| d.1);
        let error = frame
            .and_then(|f| f.failure.as_deref())
            .or(failed.then_some("Couldn’t request this diagram."));
        let mut status = column().w_full().bg(rgb(WELL)).px(units(margin)).py_2();
        if frame.is_some_and(|f| f.source) {
            status = status.child(self.document_control(
                id,
                Control::button(("drawing", start), "Show diagram", Button::Neutral),
                Op::Source(start),
            ));
        } else {
            status = status.child(
                secondary()
                    .text_color(rgb(if error.is_some() { RED } else { DIM }))
                    .child(error.unwrap_or("Drawing diagram…").to_owned()),
            );
        }
        Some(status.into_any_element())
    }

    /// `window` is the size to fill in full screen.
    fn drawing(
        &self,
        id: &str,
        line: usize,
        picture: &Rc<Picture>,
        frame: &Frame,
        compact: bool,
        window: Option<(f32, f32)>,
    ) -> Div {
        let selected = self.selected(id);
        let full = window.is_some();
        let margin = if compact { 10. } else { READING_MARGIN - 12. };
        let pane = if let Some((width, _)) = window {
            width
        } else if let Some(other) = self.comparison() {
            let partner = if selected {
                Some(other)
            } else {
                self.inputs.selected.as_deref()
            };
            let grow = if partner
                .and_then(|id| self.workspace.readers.get(id))
                .is_some_and(|r| r.source.doc.format == "diff")
            {
                PATCH_GROW
            } else {
                1.
            };
            (self.inputs.width - 1.) / (1. + grow)
        } else {
            self.inputs.width
        };
        let screen_height = window.map(|(_, height)| (height - 70.).max(0.));
        let (width, height) = picture.drawing.size();
        let fit = fitted_size(width, height, pane - 2. * margin, screen_height);
        let zoom = 1.25f32.powi(frame.zoom);
        let scroll = if full {
            frame.full_scroll.clone()
        } else {
            frame.scroll.clone()
        };
        let pan = scroll.clone();
        let drag = frame.drag.clone();
        let begin = drag.clone();
        let hash = &self.workspace.readers[id].source.doc.hash;
        let page = Page::Document(id.to_owned(), hash.clone());
        let stamp = self.inputs.controls.stamp.clone();
        let sink = self.inputs.controls.sink.clone();
        // Full screen covers the pane's copy, which would ask for another size.
        let covered = !full && self.workspace.readers[id].drawings.full == Some(line);
        let shown = (!covered).then(|| picture.clone());
        let content = div()
            .id(("diagram", line))
            .on_mouse_down(
                MouseButton::Right,
                move |event: &gpui::MouseDownEvent, w, cx| {
                    w.prevent_default();
                    cx.stop_propagation();
                    let menu = Event::Menu {
                        stamp: stamp.clone(),
                        at: event.position,
                        on: MenuTarget::Image(page.clone(), line as i32 + 1),
                    };
                    sink(menu, w, cx);
                },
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
                        div()
                            .relative()
                            .flex_none()
                            .w(units(fit.width * zoom))
                            .h(units(fit.height * zoom))
                            .children(picture.image((0, 0)).map(|image| img(image).size_full()))
                            .child(
                                canvas(
                                    move |bounds, window, cx| {
                                        if let Some(shown) = shown {
                                            let width = f32::from(bounds.size.width);
                                            shown.fit((0, 0), width * window.scale_factor(), cx);
                                        }
                                    },
                                    |_, _, _, _| {},
                                )
                                .absolute()
                                .size_full(),
                            ),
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
                        self.document_control(id, key, Op::Zoom(line, step))
                    },
                );
                if step < 0 {
                    keys = keys.child(self.document_control(
                        id,
                        Control::number(("zoom", line), format!("{:.0}%", zoom * 100.), false),
                        Op::Zoom(line, 0),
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
    /// Drawn by the window, which it covers.
    pub(crate) fn expanded_diagram(&self, width: f32, height: f32) -> Option<Div> {
        let id = self.inputs.selected.as_deref()?;
        let r = self.workspace.readers.get(id)?;
        let line = r.drawings.full?;
        let frame = r.drawings.frames.get(&line)?;
        Some(
            column()
                .absolute()
                .inset_0()
                .bg(rgb(WELL))
                .occlude()
                .child(self.drawing(
                    id,
                    line,
                    frame.picture.as_ref()?,
                    frame,
                    true,
                    Some((width, height)),
                )),
        )
    }
}
impl Workspace {
    pub fn dismiss_diagram(&mut self, id: &str) -> bool {
        self.readers
            .get_mut(id)
            .and_then(|r| r.drawings.full.take())
            .is_some()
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
    let shown = Shown::new(&view, None, &Default::default());
    let finish = |hash: &str| Raster {
        session: String::new(),
        id: "tab".into(),
        source: String::new(),
        hash: hash.into(),
        request: 0,
        line: 0,
    };
    finish("old").install(&shown, &mut ws, None);
    assert!(ws.readers["tab"].drawings.frames[&0].failure.is_none());
    finish("new").install(&shown, &mut ws, None);
    assert!(ws.readers["tab"].drawings.frames[&0].failure.is_some());
}
