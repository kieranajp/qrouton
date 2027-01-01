use crate::{
    commands::{EditCommand, Shortcut},
    field::{Field, FieldKind, Register},
    link::Secret,
    platform, shortcuts, ui,
};
use gpui::{
    Bounds, ClipboardItem, Context, ElementInputHandler, EntityInputHandler, FocusHandle,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Point, UTF16Selection,
    Window, prelude::*,
};
use std::{ops::Range, rc::Rc};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Outcome {
    Selection,
    Preedit,
    Changed,
    Submit,
}

/// Sends text input to this entity whenever `focus` has the keyboard.
pub(crate) fn register<T: EntityInputHandler + 'static>(
    focus: FocusHandle,
    cx: &Context<T>,
) -> Register {
    let owner = cx.weak_entity();
    Rc::new(move |bounds, window, cx| {
        if let Some(owner) = owner.upgrade() {
            window.handle_input(&focus, ElementInputHandler::new(bounds, owner), cx);
        }
    })
}

pub struct Input {
    pub focus: FocusHandle,
    label: &'static str,
    /// Shown while the field is empty, in place of its label.
    hint: Option<gpui::SharedString>,
    pub(crate) field: Field,
    pub(crate) error: Option<&'static str>,
    pub(crate) scroll: Option<gpui::ScrollHandle>,
    was_focused: bool,
    menu: Option<Point<Pixels>>,
    menu_focus: ui::MenuFocus,
}

impl Input {
    pub fn new(label: &'static str, text: String, cx: &mut Context<Self>) -> Self {
        Self::form(FieldKind::Line, label, text, cx)
    }
    pub(crate) fn setting(label: &'static str, text: String, cx: &mut Context<Self>) -> Self {
        Self::form(FieldKind::Setting, label, text, cx)
    }
    pub(crate) fn secret(label: &'static str, cx: &mut Context<Self>) -> Self {
        Self::form(FieldKind::Secret, label, String::new(), cx)
    }
    /// Empties the field, along with everything that could bring its text back.
    pub(crate) fn take(&mut self, cx: &mut Context<Self>) -> Secret {
        let kind = self.field.kind;
        let taken = std::mem::replace(&mut self.field, Field::new(kind, String::new()));
        cx.notify();
        Secret::new(taken.text().to_owned())
    }
    /// Whether the keyboard is in the field, or in the menu it opened.
    pub(crate) fn in_use(&self, window: &Window) -> bool {
        self.menu.is_some() || self.focus.is_focused(window)
    }
    pub(crate) fn has_selection(&self) -> bool {
        !self.field.selected().is_empty()
    }
    pub(crate) fn menu_search(label: &'static str, cx: &mut Context<Self>) -> Self {
        Self::form(FieldKind::MenuSearch, label, String::new(), cx)
    }
    pub fn search(label: &'static str, cx: &mut Context<Self>) -> Self {
        Self::form(FieldKind::Search, label, String::new(), cx)
    }
    pub fn name(label: &'static str, text: String, cx: &mut Context<Self>) -> Self {
        Self::form(FieldKind::Name, label, text, cx)
    }
    pub fn description(label: &'static str, text: String, cx: &mut Context<Self>) -> Self {
        Self::form(FieldKind::Description, label, text, cx)
    }
    fn form(kind: FieldKind, label: &'static str, text: String, cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle().tab_stop(true),
            field: Field::new(kind, text),
            label,
            hint: None,
            error: None,
            scroll: None,
            was_focused: false,
            menu: None,
            menu_focus: Default::default(),
        }
    }
    pub(crate) fn hint(mut self, hint: impl Into<gpui::SharedString>) -> Self {
        self.hint = Some(hint.into());
        self
    }
    #[cfg(test)]
    pub(crate) fn placeholder(&self) -> &str {
        self.hint.as_deref().unwrap_or(self.label)
    }
    pub(crate) fn embedded(focus: &FocusHandle, mut field: Field) -> Self {
        if field.kind == FieldKind::Line {
            field.kind = FieldKind::Search;
        }
        Self {
            focus: focus.clone(),
            field,
            label: "",
            hint: None,
            error: None,
            scroll: None,
            was_focused: false,
            menu: None,
            menu_focus: Default::default(),
        }
    }
    pub fn multiline(mut self) -> Self {
        self.field = Field::note(self.text().to_owned());
        self
    }
    pub(crate) fn composing(&self) -> bool {
        self.field.composing()
    }
    pub fn text(&self) -> &str {
        self.field.text()
    }
    /// Drops an unfinished composition and brings back what it replaced.
    pub(crate) fn cancel_composition(&mut self) {
        if self.composing() {
            self.field.unmark();
            self.field.undo(false);
        }
    }
    pub(crate) fn set_label(&mut self, label: &'static str, cx: &mut Context<Self>) {
        self.label = label;
        cx.notify();
    }
    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        if !self.composing() {
            self.field.select_all();
            cx.notify();
        }
    }
    pub fn set(&mut self, text: String, cx: &mut Context<Self>) {
        self.error = None;
        if self.text() != text {
            self.field = Field::new(self.field.kind, text);
            cx.notify();
        }
    }
    pub(crate) fn replace(
        &mut self,
        r: Option<Range<usize>>,
        s: &str,
        mark: bool,
        selection: Option<Range<usize>>,
    ) -> Outcome {
        self.error = None;
        self.field.insert(r, s, mark, selection);
        if self.composing() {
            Outcome::Preedit
        } else {
            Outcome::Changed
        }
    }

    pub(crate) fn edit(&mut self, command: EditCommand, cx: &mut gpui::App) -> Outcome {
        use EditCommand::*;
        if self.composing() {
            return Outcome::Selection;
        }
        match command {
            Cut | Copy => {
                let text = self.field.selected();
                if !text.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
                    if command == Cut {
                        return self.replace(None, "", false, None);
                    }
                }
            }
            Paste => {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text())
                    && !text.is_empty()
                {
                    return self.replace(None, &text, false, None);
                }
            }
            SelectAll => self.field.select_all(),
            Undo | Redo => {
                self.field.undo(command == Redo);
                return Outcome::Changed;
            }
        }
        Outcome::Selection
    }

    pub(crate) fn edit_key(
        &mut self,
        key: &str,
        shift: bool,
        submit_on_enter: bool,
    ) -> Option<Outcome> {
        if key == "enter" {
            return Some(
                if self.field.kind.multiline() && (!submit_on_enter || shift) {
                    self.replace(None, "\n", false, None)
                } else {
                    Outcome::Submit
                },
            );
        }
        self.field
            .edit_key(key, shift)
            .then_some(if matches!(key, "backspace" | "delete") {
                Outcome::Changed
            } else {
                Outcome::Selection
            })
    }

    pub(crate) fn press(&mut self, event: &MouseDownEvent, position: usize) {
        if self.composing() {
            return;
        }
        if event.click_count > 1 {
            self.field.select_all();
        } else {
            self.field.move_to(position, event.modifiers.shift);
        }
        self.field.dragging = true;
    }

    pub(crate) fn frame<T: EntityInputHandler + 'static>(
        &self,
        embedded_label: Option<&'static str>,
        matches: Option<(usize, usize)>,
        focused: bool,
        access: fn(&mut T, bool) -> Option<&mut Self>,
        cx: &mut Context<T>,
    ) -> gpui::Stateful<gpui::Div> {
        let focus = self.focus.clone();
        let input = focused.then(|| register(focus.clone(), cx));
        let drawn = self.field.drawn();
        drawn
            .frame(
                embedded_label.is_some(),
                embedded_label.unwrap_or(self.label),
                self.hint.clone(),
                matches,
                input,
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, w, cx| {
                    focus.focus(w, cx);
                    if let Some(input) = access(this, true) {
                        input.press(e, input.field.position(e.position));
                        cx.stop_propagation();
                        cx.notify()
                    }
                }),
            )
            .on_mouse_move(cx.listener(move |this, e: &MouseMoveEvent, _, cx| {
                if let Some(input) = access(this, false)
                    && input.field.dragging
                    && e.pressed_button == Some(MouseButton::Left)
                {
                    input.field.move_to(input.field.position(e.position), true);
                    cx.notify()
                }
            }))
    }
    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.error = None;
        let key = &e.keystroke;
        if self.menu.is_some() {
            if matches!(key.key.as_str(), "escape" | "tab") {
                self.menu = None;
                self.focus.focus(window, cx);
            } else if matches!(key.key.as_str(), "enter" | "space") {
                if self.menu_focus.focused(window).is_some() {
                    return;
                }
            } else {
                self.menu_focus.navigate(key, window, cx);
            }
            cx.stop_propagation();
            window.prevent_default();
            cx.notify();
            return;
        }
        if self.field.kind == FieldKind::MenuSearch
            && !self.field.composing()
            && (matches!(key.key.as_str(), "up" | "down" | "enter")
                || (self.text().is_empty() && matches!(key.key.as_str(), "home" | "end")))
        {
            return;
        }
        if self.field.composing() {
            cx.stop_propagation();
            return;
        }
        if let Some(Shortcut::Edit(command)) =
            shortcuts::shortcut(key, false, cfg!(target_os = "macos"))
        {
            self.edit(command, cx);
        } else if key.modifiers.control || key.modifiers.platform || key.modifiers.alt {
            return;
        } else if matches!(
            self.edit_key(&key.key, key.modifiers.shift, false),
            None | Some(Outcome::Submit)
        ) {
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
        let mut frame = self
            .frame(None, None, focused, |this, _| Some(this), cx)
            .when(
                self.field.kind == FieldKind::MenuSearch
                    && focused
                    && window.last_input_was_keyboard(),
                |el| el.child(ui::ring().inset(crate::theme::units(-2.))),
            )
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, e: &MouseDownEvent, w, cx| {
                    if !this.composing() {
                        this.focus.focus(w, cx);
                        this.menu = Some(e.position);
                        cx.stop_propagation();
                        cx.notify();
                    }
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.field.dragging = false),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.field.dragging = false),
            );
        if focused
            && !self.was_focused
            && let Some(scroll) = &self.scroll
        {
            frame = ui::reveal_on_focus(frame, scroll.clone())
        }
        self.was_focused = focused;
        for &(command, action) in platform::ACTIONS {
            if let Shortcut::Edit(edit) = command {
                frame = frame.on_boxed_action(
                    action,
                    cx.listener(move |this, _: &dyn gpui::Action, _, cx| {
                        this.edit(edit, cx);
                        cx.notify();
                        cx.stop_propagation()
                    }),
                );
            }
        }
        self.menu_focus.clear();
        if let Some(point) = self.menu {
            let mut list = crate::theme::column().flex_none();
            for (cmd, label) in ui::edit_items(true, false) {
                if cmd == EditCommand::SelectAll {
                    list = list.child(ui::separator());
                }
                let row = ui::Control::menu(label, label, ui::MenuItem::Action);
                list = list.child(
                    if matches!(cmd, EditCommand::Copy | EditCommand::Cut) && !self.has_selection()
                    {
                        row.disabled()
                    } else {
                        row.menu_focus(&self.menu_focus).on_activate(cx.listener(
                            move |this, _, w, cx| {
                                this.menu = None;
                                this.edit(cmd, cx);
                                this.focus.focus(w, cx);
                                cx.stop_propagation();
                                cx.notify();
                            },
                        ))
                    },
                );
            }
            let owner = cx.weak_entity();
            frame = frame.child(ui::floating_menu(
                "field-menu",
                ui::Placement::Pointer(point),
                160.,
                move |d| d.overflow_y_scroll().child(list),
                move |w, cx| {
                    let _ = owner.update(cx, |this, cx| {
                        this.menu = None;
                        this.focus.focus(w, cx);
                        cx.notify();
                    });
                },
            ));
        }
        crate::theme::column()
            .flex_1()
            .min_h(crate::theme::units(self.field.kind.height()))
            .child(frame)
            .when_some(self.error, |d, e| {
                d.child(
                    crate::theme::secondary()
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
        self.replace(r, s, false, None);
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
        self.replace(r, s, true, selection);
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
        if !self.composing()
            && let Some(s) = item.text()
        {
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

#[gpui::test]
fn double_click_replaces_all_form_text_and_undo_restores_it(cx: &mut gpui::TestAppContext) {
    let (input, cx) = cx.add_window_view(|window, cx| {
        let input = Input::new("Editor", "code {path}".to_owned(), cx);
        input.focus.focus(window, cx);
        input
    });
    cx.run_until_parked();
    let position = cx.debug_bounds("input").unwrap().center();
    cx.simulate_event(MouseDownEvent {
        position,
        button: MouseButton::Left,
        click_count: 2,
        modifiers: Default::default(),
        first_mouse: false,
    });
    cx.simulate_mouse_up(position, MouseButton::Left, Default::default());
    cx.simulate_keystrokes("x");
    assert_eq!(input.read_with(cx, |field, _| field.text().to_owned()), "x");
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-z"
    } else {
        "ctrl-z"
    });
    assert_eq!(
        input.read_with(cx, |field, _| field.text().to_owned()),
        "code {path}"
    );
}

// Catches an answer to ssh that input methods can read, that Undo brings back after
// it was sent, or whose caret lands inside a character under the dots.
#[gpui::test]
fn a_secret_shows_dots_and_keeps_nothing_once_taken(cx: &mut gpui::TestAppContext) {
    let (input, cx) = cx.add_window_view(|window, cx| {
        let input = Input::secret("Answer", cx);
        input.focus.focus(window, cx);
        input
    });
    cx.simulate_input("aé👍z");
    let read = |cx: &mut gpui::VisualTestContext| {
        input.update_in(cx, |input, window, cx| {
            input.text_for_range(0..20, &mut None, window, cx)
        })
    };
    assert_eq!(read(cx).as_deref(), Some("•••••"));
    cx.run_until_parked();
    let field = cx.debug_bounds("secret").unwrap();
    let start = field.left() + gpui::px(11.);
    cx.simulate_click(gpui::point(start, field.center().y), Default::default());
    cx.simulate_keystrokes("right right right backspace");
    assert_eq!(
        input.read_with(cx, |input, _| input.text().to_owned()),
        "aéz"
    );
    input.update(cx, |input, cx| {
        input.edit(EditCommand::SelectAll, cx);
        assert!(!input.has_selection());
        input.take(cx);
        input.edit(EditCommand::Undo, cx);
        assert_eq!(input.text(), "");
    });
}
