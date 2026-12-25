use crate::{
    commands::{EditCommand, Shortcut},
    field::Field,
    platform, shortcuts, ui,
};
use gpui::{
    Bounds, ClipboardItem, Context, EntityInputHandler, FocusHandle, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, Pixels, Point, UTF16Selection, Window, div, prelude::*,
};
use std::ops::Range;

pub struct Input {
    pub focus: FocusHandle,
    label: &'static str,
    field: Field,
    multiline: bool,
    pub(super) error: Option<&'static str>,
}
impl Input {
    pub fn new(label: &'static str, text: String, cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle().tab_stop(true),
            field: Field::line(text),
            label,
            multiline: false,
            error: None,
        }
    }
    pub fn multiline(mut self) -> Self {
        self.multiline = true;
        self.field = Field::note(self.text().to_owned());
        self
    }
    pub fn text(&self) -> &str {
        self.field.text()
    }
    pub fn set(&mut self, text: String, cx: &mut Context<Self>) {
        self.error = None;
        if self.text() != text {
            self.field = if self.multiline {
                Field::note(text)
            } else {
                Field::line(text)
            };
            cx.notify();
        }
    }
    fn edit(&mut self, command: EditCommand, cx: &mut Context<Self>) {
        use EditCommand::*;
        if self.field.composing() {
            return;
        }
        match command {
            Cut | Copy => {
                let text = self.field.selected();
                if !text.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
                    if command == Cut {
                        self.field.insert(None, "", false, None)
                    }
                }
            }
            Paste => {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    self.field.insert(None, &text, false, None)
                }
            }
            SelectAll => self.field.select_all(),
            Undo | Redo => self.field.undo(command == Redo),
        }
        cx.notify()
    }
    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.error = None;
        let key = &e.keystroke;
        if self.field.composing() {
            cx.stop_propagation();
            return;
        }
        if let Some(Shortcut::Edit(command)) =
            shortcuts::shortcut(key, false, cfg!(target_os = "macos"))
        {
            self.edit(command, cx)
        } else if key.modifiers.control || key.modifiers.platform || key.modifiers.alt {
            return;
        } else if key.key == "enter" && self.multiline {
            self.field.insert(None, "\n", false, None)
        } else if !self.field.edit_key(&key.key, key.modifiers.shift) {
            return;
        }
        window.prevent_default();
        cx.stop_propagation();
        cx.notify()
    }
}
impl Render for Input {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus.is_focused(window);
        let input = focused.then(|| (self.focus.clone(), cx.entity()));
        let mut frame = ui::field_frame(
            self.multiline,
            "input",
            self.label,
            self.text().to_owned(),
            div()
                .size_full()
                .child(self.field.canvas(self.label, input)),
            None,
            focused,
            false,
        )
        .track_focus(&self.focus)
        .on_key_down(cx.listener(Self::key))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, e: &MouseDownEvent, w, cx| {
                this.focus.focus(w, cx);
                if !this.field.composing() {
                    if e.click_count > 1 {
                        this.field.select_all()
                    } else {
                        this.field
                            .move_to(this.field.position(e.position), e.modifiers.shift);
                        this.field.dragging = true
                    }
                }
                cx.stop_propagation();
                cx.notify()
            }),
        )
        .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
            if this.field.dragging && e.pressed_button == Some(MouseButton::Left) {
                this.field.move_to(this.field.position(e.position), true);
                cx.notify()
            }
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|this, _, _, _| this.field.dragging = false),
        )
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(|this, _, _, _| this.field.dragging = false),
        );
        for &(command, action) in platform::ACTIONS {
            if let Shortcut::Edit(edit) = command {
                frame = frame.on_boxed_action(
                    action,
                    cx.listener(move |this, _: &dyn gpui::Action, _, cx| {
                        this.edit(edit, cx);
                        cx.stop_propagation()
                    }),
                );
            }
        }
        crate::theme::column()
            .flex_1()
            .min_h(crate::theme::units(if self.multiline { 52. } else { 34. }))
            .child(frame)
            .when_some(self.error, |d, e| {
                d.child(
                    crate::theme::small()
                        .text_color(gpui::rgb(crate::theme::DANGER_ON_KEY))
                        .child(e),
                )
            })
    }
}
impl EntityInputHandler for Input {
    fn text_for_range(
        &mut self,
        r: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        Some(self.field.range_text(r, actual))
    }
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(self.field.selected_range())
    }
    fn set_selected_text_range(&mut self, r: Range<usize>, _: &mut Window, cx: &mut Context<Self>) {
        self.field.select_range(r);
        cx.notify()
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.field.marked_range()
    }
    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.field.unmark();
        cx.notify()
    }
    fn replace_text_in_range(
        &mut self,
        r: Option<Range<usize>>,
        s: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.field.insert(r, s, false, None);
        cx.notify()
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        r: Option<Range<usize>>,
        s: &str,
        selection: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.field.insert(r, s, true, selection);
        cx.notify()
    }
    fn bounds_for_range(
        &mut self,
        r: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        self.field.bounds(r)
    }
    fn character_index_for_point(
        &mut self,
        p: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.field.index(p))
    }
    fn paste(&mut self, item: ClipboardItem, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(s) = item.text() {
            self.replace_text_in_range(None, &s, w, cx)
        }
    }
}

#[gpui::test]
fn edit_shortcuts_apply_to_the_focused_form_field_without_erasing_its_initial_value(
    cx: &mut gpui::TestAppContext,
) {
    let (input, cx) = cx.add_window_view(|window, cx| {
        let input = Input::new("Editor", "zed".to_owned(), cx);
        input.focus.focus(window, cx);
        input
    });
    let undo = if cfg!(target_os = "macos") {
        "cmd-z"
    } else {
        "ctrl-z"
    };
    cx.simulate_keystrokes(undo);
    assert_eq!(
        input.read_with(cx, |field, _| field.text().to_owned()),
        "zed"
    );
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-a x"
    } else {
        "ctrl-a x"
    });
    assert_eq!(input.read_with(cx, |field, _| field.text().to_owned()), "x");
    cx.simulate_keystrokes(undo);
    assert_eq!(
        input.read_with(cx, |field, _| field.text().to_owned()),
        "zed"
    );
}
