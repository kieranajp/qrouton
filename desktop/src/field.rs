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

#[derive(Default)]
pub struct Field {
    note: bool,
    edit: Edit,
    undo: Vec<Edit>,
    redo: Vec<Edit>,
    marked: Option<Range<usize>>,
    layout: Rc<RefCell<Option<(Bounds<Pixels>, ShapedLine)>>>,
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
    fn move_to(&mut self, pos: usize, extend: bool) {
        if !extend {
            self.edit.anchor = pos;
        }
        self.edit.caret = pos;
    }
    pub fn edit_key(&mut self, key: &str, shift: bool) -> bool {
        let caret = self.edit.caret;
        let selection = self.selection();
        let range = match key {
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
        let Some((b, line)) = layout.as_ref() else {
            return 0;
        };
        if self.text().replace('\n', " ") != line.text.as_ref() {
            return 0;
        }
        line.closest_index_for_x(p.x - b.left())
    }
    pub fn index(&self, p: Point<Pixels>) -> usize {
        self.units(0..self.position(p)).end
    }
    pub fn bounds(&self, range: Range<usize>) -> Option<Bounds<Pixels>> {
        let layout = self.layout.borrow();
        let (b, line) = layout.as_ref()?;
        let r = self.bytes(range);
        if self.text().replace('\n', " ") != line.text.as_ref() {
            return None;
        }
        let start = line.x_for_index(r.start);
        Some(Bounds::new(
            point(b.left() + start, b.top()),
            size((line.x_for_index(r.end) - start).max(px(1.)), b.size.height),
        ))
    }
}

impl Workbench {
    pub(crate) fn search_box(
        &self,
        label: &'static str,
        matches: Option<(usize, usize)>,
        cx: &mut gpui::Context<Self>,
    ) -> impl IntoElement + use<> {
        let blocked = self.switching.is_some() || self.popup.is_some() || self.navigating;
        let field = self.editor.field().expect("active search");
        let text = field.text().to_owned();
        let caret = field.edit.caret;
        let selection = field.selection();
        let marked = field.marked.clone();
        let handle = self.focus.clone();
        let entity = cx.entity();
        let layout = field.layout.clone();
        ui::field_frame(
            field.note,
            if field.note { "review-field" } else { "search" },
            label,
            text.clone(),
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
                .child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, _, window, cx| {
                            if !blocked {
                                window.handle_input(
                                    &handle,
                                    ElementInputHandler::new(bounds, entity),
                                    cx,
                                );
                            }
                            let empty = text.is_empty();
                            let shown = if empty {
                                label.to_owned()
                            } else {
                                text.replace('\n', " ")
                            };
                            let run = TextRun {
                                len: shown.len(),
                                font: window.text_style().font(),
                                color: rgb(if empty { QUIET } else { TEXT }).into(),
                                background_color: None,
                                underline: None,
                                strikethrough: None,
                            };
                            let line = window.text_system().shape_line(
                                shown.into(),
                                pixels(window, SEARCH.0),
                                &[run],
                                None,
                            );
                            let x = line.x_for_index(caret);
                            let origin = point(
                                bounds.left() - (x - bounds.size.width + px(2.)).max(px(0.)),
                                bounds.center().y - pixels(window, SEARCH.1 / 2.),
                            );
                            if !selection.is_empty() {
                                let left = line.x_for_index(selection.start);
                                window.paint_quad(fill(
                                    Bounds::new(
                                        point(origin.x + left, origin.y),
                                        size(
                                            line.x_for_index(selection.end) - left,
                                            pixels(window, SEARCH.1),
                                        ),
                                    ),
                                    rgb(SELECTION),
                                ));
                            }
                            if let Some(r) = marked {
                                let left = line.x_for_index(r.start);
                                window.paint_quad(fill(
                                    Bounds::new(
                                        point(
                                            origin.x + left,
                                            origin.y + pixels(window, SEARCH.1 - 1.),
                                        ),
                                        size(line.x_for_index(r.end) - left, px(1.)),
                                    ),
                                    rgb(BLUE),
                                ));
                            }
                            let _ = line.paint(
                                origin,
                                pixels(window, SEARCH.1),
                                TextAlign::Left,
                                None,
                                window,
                                cx,
                            );
                            if !blocked {
                                window.paint_quad(fill(
                                    Bounds::new(
                                        point(origin.x + x, origin.y + px(2.)),
                                        size(px(1.), pixels(window, SEARCH.1 - 4.)),
                                    ),
                                    rgb(BLUE),
                                ));
                            }
                            *layout.borrow_mut() = Some((
                                Bounds::new(
                                    origin,
                                    size(bounds.size.width, pixels(window, SEARCH.1)),
                                ),
                                line,
                            ));
                        },
                    )
                    .size_full(),
                ),
            matches,
        )
    }
}
