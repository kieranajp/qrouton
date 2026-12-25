use crate::{theme::*, ui, window::Workbench};
use gpui::{
    Bounds, ElementInputHandler, MouseButton, Pixels, Point, ShapedLine, TextAlign, TextRun,
    UTF16Selection, canvas, fill, point, prelude::*, px, rgb, size,
};
use std::{cell::RefCell, ops::Range, rc::Rc};
use unicode_segmentation::UnicodeSegmentation;

#[derive(Default)]
pub(crate) enum Editor {
    #[default]
    Closed,
    Switcher {
        field: Field,
        model: crate::switcher::Switcher,
    },
    Note {
        field: Field,
        document: String,
        key: String,
    },
    Find {
        field: Field,
        document: String,
    },
}

impl Editor {
    pub fn field(&self) -> Option<&Field> {
        match self {
            Self::Closed => None,
            Self::Note { field, .. } | Self::Switcher { field, .. } | Self::Find { field, .. } => {
                Some(field)
            }
        }
    }

    pub fn field_mut(&mut self) -> Option<&mut Field> {
        match self {
            Self::Closed => None,
            Self::Note { field, .. } | Self::Switcher { field, .. } | Self::Find { field, .. } => {
                Some(field)
            }
        }
    }

    pub fn composing(&self) -> bool {
        self.field().is_some_and(Field::composing)
    }

    pub fn switcher(&self) -> Option<&crate::switcher::Switcher> {
        match self {
            Self::Switcher { model, .. } => Some(model),
            _ => None,
        }
    }

    pub fn finding(&self) -> Option<&str> {
        match self {
            Self::Find { document, .. } => Some(document),
            _ => None,
        }
    }
}

#[derive(Default, Clone)]
struct Edit {
    text: String,
    anchor: usize,
    caret: usize,
}

struct Row {
    start: usize,
    line: ShapedLine,
}

#[derive(Default)]
struct Layout {
    text: String,
    rows: Vec<Row>,
    origin: Point<Pixels>,
    height: Pixels,
    first: usize,
}

// RTL glyphs can arrive in decreasing source order.
fn wrap_ends(text: &str, glyphs: impl Iterator<Item = usize>) -> Vec<usize> {
    let mut breaks = glyphs.collect::<Vec<_>>();
    if !breaks.is_empty() {
        breaks.sort_unstable();
        breaks.dedup();
        let mut starts = text.grapheme_indices(true).map(|(i, _)| i).peekable();
        breaks.retain(|&i| {
            while starts.next_if(|&start| start < i).is_some() {}
            i != 0 && starts.peek() == Some(&i)
        });
    }
    breaks.push(text.len());
    breaks
}

#[test]
fn descending_wrap_points_preserve_graphemes_in_source_order() {
    assert_eq!(
        wrap_ends("aאבּד", [7, 5, 3, 3, 1, 0].into_iter()),
        [1, 3, 7, 9]
    );
}

impl Layout {
    fn shape(
        text: &str,
        label: &'static str,
        note: bool,
        width: Pixels,
        window: &gpui::Window,
    ) -> Option<Vec<Row>> {
        let shown = if text.is_empty() { label } else { text };
        let run = TextRun {
            len: shown.len(),
            font: window.text_style().font(),
            color: rgb(if text.is_empty() { QUIET } else { TEXT }).into(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let font_size = pixels(window, SEARCH.0);

        let mut rows = vec![];
        let shape = |start: usize, slice: &str| Row {
            start,
            line: window.text_system().shape_line(
                slice.to_owned().into(),
                font_size,
                &[TextRun {
                    len: slice.len(),
                    ..run.clone()
                }],
                None,
            ),
        };
        if note {
            let width = (width - px(2.)).max(px(1.));
            let Ok(lines) = window.text_system().shape_text(
                shown.to_owned().into(),
                font_size,
                std::slice::from_ref(&run),
                Some(width),
                None,
            ) else {
                return None;
            };
            let mut start = 0;
            for line in lines {
                let mut from = 0;
                let glyphs = line
                    .wrap_boundaries()
                    .iter()
                    .map(|b| line.runs()[b.run_ix].glyphs[b.glyph_ix].index);
                for end in wrap_ends(&shown[start..start + line.len()], glyphs) {
                    rows.push(shape(start + from, &shown[start + from..start + end]));
                    from = end;
                }
                start += line.len() + 1;
            }
        } else {
            rows.push(shape(0, shown));
        }
        Some(rows)
    }

    fn row(&self, index: usize) -> usize {
        self.rows
            .partition_point(|row| row.start <= index)
            .saturating_sub(1)
    }

    fn location(&self, index: usize) -> Point<Pixels> {
        let n = self.row(index);
        let row = &self.rows[n];
        self.origin
            + point(
                row.line.x_for_index(index - row.start),
                self.height * n as f32,
            )
    }

    fn position(&self, p: Point<Pixels>) -> usize {
        if self.rows.is_empty() || self.text.is_empty() {
            return 0;
        }
        let offset = p - self.origin;
        let n = ((offset.y / self.height) as usize).min(self.rows.len() - 1);
        let row = &self.rows[n];
        let line = &row.line;
        // GPUI snaps past the last glyph as soon as the pointer crosses its left edge.
        let mut index = line.closest_index_for_x(offset.x);
        if index == line.len()
            && let Some((last, _)) = line.text.grapheme_indices(true).next_back()
            && offset.x < (line.x_for_index(last) + line.width) / 2.
        {
            index = last;
        }
        row.start + index
    }

    fn span(&self, range: Range<usize>, n: usize) -> Bounds<Pixels> {
        let row = &self.rows[n];
        let start = range.start.saturating_sub(row.start);
        let end = range.end.saturating_sub(row.start);
        let x = row.line.x_for_index(start);
        let width = row.line.x_for_index(end) - x;
        let newline = end > row.line.text.len()
            && self.text[row.start + row.line.text.len()..].starts_with('\n');
        Bounds::new(
            self.origin + point(x, self.height * n as f32),
            size(width + if newline { px(4.) } else { px(0.) }, self.height),
        )
    }
}

#[derive(Default)]
pub struct Field {
    note: bool,
    edit: Edit,
    undo: Vec<Edit>,
    redo: Vec<Edit>,
    marked: Option<Range<usize>>,
    layout: Rc<RefCell<Layout>>,
    pub dragging: bool,
}

fn utf8(text: &str, offset: usize) -> usize {
    let mut units = 0;
    for (i, c) in text.char_indices() {
        if units >= offset {
            return i;
        }
        units += c.len_utf16();
    }
    text.len()
}

impl Field {
    pub fn line(text: String) -> Self {
        Self {
            note: false,
            ..Self::note(text)
        }
    }
    pub fn note(text: String) -> Self {
        let caret = text.len();
        Self {
            note: true,
            edit: Edit {
                text,
                caret,
                anchor: caret,
            },
            ..Default::default()
        }
    }
    pub fn text(&self) -> &str {
        &self.edit.text
    }
    pub fn composing(&self) -> bool {
        self.marked.is_some()
    }
    pub fn unmark(&mut self) {
        self.marked = None;
    }
    pub fn selection(&self) -> Range<usize> {
        let Edit { anchor, caret, .. } = self.edit;
        anchor.min(caret)..anchor.max(caret)
    }
    pub fn selected(&self) -> &str {
        &self.text()[self.selection()]
    }
    fn units(&self, r: Range<usize>) -> Range<usize> {
        let len = |i| self.text()[..i].encode_utf16().count();
        len(r.start)..len(r.end)
    }
    fn bytes(&self, r: Range<usize>) -> Range<usize> {
        let start = utf8(self.text(), r.start);
        start..utf8(self.text(), r.end).max(start)
    }
    pub fn range_text(&self, r: Range<usize>, actual: &mut Option<Range<usize>>) -> String {
        let r = self.bytes(r);
        *actual = Some(self.units(r.clone()));
        self.text()[r].to_owned()
    }
    pub fn selected_range(&self) -> UTF16Selection {
        UTF16Selection {
            range: self.units(self.selection()),
            reversed: self.edit.caret < self.edit.anchor,
        }
    }
    pub fn select_range(&mut self, r: Range<usize>) {
        let range = self.bytes(r);
        self.edit.anchor = range.start;
        self.edit.caret = range.end;
    }
    pub fn marked_range(&self) -> Option<Range<usize>> {
        self.marked.clone().map(|r| self.units(r))
    }
    pub fn insert(
        &mut self,
        r: Option<Range<usize>>,
        s: &str,
        mark: bool,
        selection: Option<Range<usize>>,
    ) {
        let range = r
            .map(|r| self.bytes(r))
            .or(self.marked.clone())
            .unwrap_or_else(|| self.selection());
        if !self.composing() {
            if self.undo.len() == 100 {
                self.undo.remove(0);
            }
            self.undo.push(self.edit.clone());
            self.redo.clear();
        }
        let s = if self.note {
            s.replace("\r\n", "\n").replace('\r', "\n")
        } else {
            s.replace(['\n', '\r'], " ")
        };
        let start = range.start;
        self.edit.text.replace_range(range, &s);
        self.marked = (mark && !s.is_empty()).then_some(start..start + s.len());
        let next = selection
            .map(|r| utf8(&s, r.start)..utf8(&s, r.end))
            .unwrap_or(s.len()..s.len());
        self.edit.anchor = start + next.start;
        self.edit.caret = start + next.end;
    }
    pub fn undo(&mut self, redo: bool) {
        let (from, to) = if redo {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        if let Some(edit) = from.pop() {
            to.push(std::mem::replace(&mut self.edit, edit));
        }
    }
    pub(crate) fn move_to(&mut self, pos: usize, extend: bool) {
        if !extend {
            self.edit.anchor = pos;
        }
        self.edit.caret = pos;
    }
    pub fn edit_key(&mut self, key: &str, shift: bool) -> bool {
        let caret = self.edit.caret;
        let selection = self.selection();
        let range = match key {
            "up" | "down" if self.note => {
                let layout = self.layout.borrow();
                if layout.rows.is_empty() || layout.text != self.text() {
                    return false;
                }
                let p = layout.location(caret);
                let n = layout.row(caret);
                if key == "up" && n == 0 {
                    0
                } else if key == "down" && n + 1 == layout.rows.len() {
                    self.text().len()
                } else {
                    layout.position(point(
                        p.x,
                        p.y + layout.height * if key == "up" { -0.5 } else { 1.5 },
                    ))
                }
            }
            "home" if self.note => self.text()[..caret].rfind('\n').map_or(0, |i| i + 1),
            "end" if self.note => self.text()[caret..]
                .find('\n')
                .map_or(self.text().len(), |i| caret + i),
            "home" => 0,
            "end" => self.text().len(),
            "left" if !shift && !selection.is_empty() => selection.start,
            "right" if !shift && !selection.is_empty() => selection.end,
            "left" | "backspace" => self.text()[..caret]
                .grapheme_indices(true)
                .next_back()
                .map(|(i, _)| i)
                .unwrap_or(0),
            "right" | "delete" => self.text()[caret..]
                .graphemes(true)
                .next()
                .map_or(caret, |g| caret + g.len()),
            _ => return false,
        };
        if matches!(key, "backspace" | "delete") {
            if selection.is_empty() {
                self.move_to(range, true);
            }
            if !self.selection().is_empty() {
                self.insert(None, "", false, None)
            }
        } else {
            self.move_to(range, shift);
        }
        true
    }
    pub fn select_all(&mut self) {
        self.edit.anchor = 0;
        self.edit.caret = self.text().len();
    }
    pub fn position(&self, p: Point<Pixels>) -> usize {
        let layout = self.layout.borrow();
        if layout.text != self.text() {
            return self.edit.caret;
        }
        layout.position(p)
    }
    pub fn index(&self, p: Point<Pixels>) -> usize {
        self.units(0..self.position(p)).end
    }
    pub fn bounds(&self, range: Range<usize>) -> Option<Bounds<Pixels>> {
        let layout = self.layout.borrow();
        if layout.text != self.text() || layout.rows.is_empty() {
            return None;
        }
        let r = self.bytes(range);
        let mut b = layout.span(r.clone(), layout.row(r.start));
        b.size.width = b.size.width.max(px(1.));
        Some(b)
    }

    pub(crate) fn canvas<T: gpui::EntityInputHandler + 'static>(
        &self,
        label: &'static str,
        input: Option<(gpui::FocusHandle, gpui::Entity<T>)>,
    ) -> impl IntoElement + use<T> {
        let note = self.note;
        let text = self.text().to_owned();
        let selection = self.selection();
        let marked = self.marked.clone();
        let caret = self.edit.caret;
        let layout = self.layout.clone();
        canvas(
            |_, _, _| (),
            move |bounds, _, window, cx| {
                let active = input.is_some();
                if let Some((handle, entity)) = input {
                    window.handle_input(&handle, ElementInputHandler::new(bounds, entity), cx);
                }
                let Some(rows) = Layout::shape(&text, label, note, bounds.size.width, window)
                else {
                    return;
                };
                let height = pixels(window, SEARCH.1);
                let mut layout = layout.borrow_mut();
                let previous = layout.first;
                *layout = Layout {
                    text,
                    rows,
                    height,
                    ..Default::default()
                };
                let n = layout.row(caret);
                let count = if note { 2 } else { 1 };
                layout.first = previous.clamp(
                    (n + 1).saturating_sub(count),
                    n.min(layout.rows.len().saturating_sub(count)),
                );
                let x = layout.location(caret).x;
                layout.origin = point(
                    bounds.left() - (x - bounds.size.width + px(2.)).max(px(0.)),
                    bounds.top() - layout.height * layout.first as f32,
                );
                for (i, row) in layout
                    .rows
                    .iter()
                    .enumerate()
                    .skip(layout.first)
                    .take(count)
                {
                    for (range, underline) in [(Some(&selection), false), (marked.as_ref(), true)] {
                        let Some(range) = range else {
                            continue;
                        };
                        if range.is_empty()
                            || i < layout.row(range.start)
                            || i > layout.row(range.end)
                        {
                            continue;
                        }
                        let mut span = layout.span(range.clone(), i);
                        if underline {
                            span.origin.y += height - px(1.);
                            span.size.height = px(1.);
                        }
                        window
                            .paint_quad(fill(span, rgb(if underline { BLUE } else { SELECTION })));
                    }
                    let origin = layout.origin + point(px(0.), height * i as f32);
                    let _ = row
                        .line
                        .paint(origin, height, TextAlign::Left, None, window, cx);
                }
                if active {
                    let origin = layout.location(caret) + point(px(0.), px(2.));
                    window.paint_quad(fill(
                        Bounds::new(origin, size(px(1.), height - px(4.))),
                        rgb(BLUE),
                    ));
                }
            },
        )
        .size_full()
    }
}

impl Workbench {
    pub(crate) fn note_preview(
        &self,
        id: &str,
        label: &'static str,
        text: String,
        cx: &mut gpui::Context<Self>,
    ) -> ui::Action {
        use crate::{
            commands::{Intent, Layer},
            document::Op,
        };
        let mut preview = Field::note(text.clone());
        preview.move_to(0, false);
        let canvas = preview.canvas::<Workbench>("Add a note", None);
        let hash = self.view.documents[id].hash.clone();
        let intent = Intent::Review(id.to_owned(), hash.clone(), Op::Note);
        let pointer = intent.clone();
        let id = id.to_owned();
        let ready = self.layer() == Layer::Workbench && self.review_enabled(&id, &hash, &Op::Note);
        let editor = gpui::div().size_full().child(canvas).when(ready, |el| {
            el.on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &gpui::MouseDownEvent, window, cx| {
                    if this.layer() != Layer::Workbench
                        || !this.review_enabled(&id, &hash, &Op::Note)
                        || this.composing()
                    {
                        return;
                    }
                    this.focus.focus(window, cx);
                    this.navigating = false;
                    this.run(pointer.clone(), window, cx);
                    if let Editor::Note { field, .. } = &mut this.editor
                        && field.text() == preview.text()
                    {
                        field.move_to(preview.position(e.position), false);
                        field.dragging = true;
                    }
                }),
            )
        });
        self.bind(ui::Control::note(label, text, editor), intent, cx)
    }
    pub(crate) fn search_box(
        &self,
        label: &'static str,
        matches: Option<(usize, usize)>,
        cx: &mut gpui::Context<Self>,
    ) -> impl IntoElement + use<> {
        let blocked = self.field_blocked();
        let field = self.editor.field().expect("active search");
        let input = (!blocked).then(|| (self.focus.clone(), cx.entity()));
        ui::field_frame(
            field.note,
            if field.note { "review-field" } else { "search" },
            label,
            field.text().to_owned(),
            gpui::div()
                .size_full()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, e: &gpui::MouseDownEvent, window, cx| {
                        this.focus.focus(window, cx);
                        this.navigating = false;
                        if let Some(field) = this.editable_field()
                            && !field.composing()
                        {
                            let pos = field.position(e.position);
                            field.move_to(pos, e.modifiers.shift);
                            field.dragging = true;
                            cx.notify()
                        }
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, e: &gpui::MouseDownEvent, _, cx| {
                        this.edit_menu(e.position, cx)
                    }),
                )
                .on_mouse_move(cx.listener(|this, e: &gpui::MouseMoveEvent, _, cx| {
                    if let Some(field) = this.editable_field()
                        && field.dragging
                        && e.pressed_button == Some(MouseButton::Left)
                    {
                        let pos = field.position(e.position);
                        field.move_to(pos, true);
                        cx.notify()
                    }
                }))
                .child(field.canvas(if field.note { "Add a note" } else { label }, input)),
            matches,
            !blocked,
            !field.note,
        )
    }
}
