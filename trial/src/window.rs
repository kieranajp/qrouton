use crate::grid::grid;
use alacritty_terminal::grid::Scroll;
use gpui::{
    Bounds, ClipboardItem, Context, CursorStyle, Div, EntityInputHandler, FocusHandle,
    KeyDownEvent, MouseButton, Pixels, Point, Role, Stateful, UTF16Selection, Window, div,
    prelude::*, px, relative, rgb,
};
use qrouton_gpui::{
    input::{self, Composition, Key},
    session::{Action, Choice, Commands, Mode, State, View},
    strings,
    terminal::{Pane, Target},
};
use std::{cell::Cell, ops::Range, rc::Rc};
use tokio::sync::watch;

pub struct Workbench {
    view: View,
    pub commands: Commands,
    pub focus: FocusHandle,
    pub caret: Rc<Cell<Bounds<Pixels>>>,
    pub selecting: Option<String>,
    composition: Composition,
    split: f32,
    dragging: bool,
    warning: Option<String>,
}

impl Workbench {
    pub fn new(
        commands: Commands,
        mut updates: watch::Receiver<View>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        cx.spawn(async move |this, cx| {
            while updates.changed().await.is_ok() {
                let next = updates.borrow_and_update().clone();
                if this
                    .update(cx, |this, cx| {
                        let epoch = this.view.epoch;
                        if this.view.accept(next) {
                            if this.view.epoch != epoch
                                || matches!(this.view.status, State::Error(_))
                            {
                                this.composition = Composition::default();
                                this.selecting = None;
                                this.warning = None;
                            }
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        Self {
            view: View::default(),
            commands,
            focus,
            caret: Default::default(),
            selecting: None,
            composition: Composition::default(),
            split: 0.54,
            dragging: false,
            warning: None,
        }
    }

    fn choose(&mut self, slug: Option<String>, cx: &mut Context<Self>) {
        self.warning = None;
        self.commands
            .choices
            .send_replace(Choice::next(&mut self.view, slug));
        cx.notify();
    }

    pub fn dispatch(&mut self, action: Action, cx: &mut Context<Self>) {
        self.warning = None;
        if !matches!(self.view.status, State::Connected) || !self.commands.send(&self.view, action)
        {
            self.warning = Some(strings::QUEUE_FULL.into());
            cx.notify();
        }
    }

    fn target(&self) -> Option<Target> {
        if !matches!(self.view.status, State::Connected) {
            return None;
        }
        self.view
            .current()
            .filter(|p| p.writable())
            .map(|p| p.target.clone())
    }

    fn write(&mut self, bytes: Vec<u8>, cx: &mut Context<Self>) {
        if let Some(target) = self.target() {
            if let Some(pane) = self.view.current() {
                pane.screen.lock().unwrap().scroll(Scroll::Bottom);
            }
            self.dispatch(Action::Write(target, bytes), cx);
        }
    }

    fn copy(&self, cx: &mut Context<Self>) {
        if let Some(pane) = self.view.current()
            && let Some(text) = pane.screen.lock().unwrap().term.selection_to_string()
            && !text.is_empty()
        {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn paste(&mut self, cx: &mut Context<Self>) {
        if self.target().is_some()
            && let Some(item) = cx.read_from_clipboard()
            && let Some(text) = item.text()
        {
            self.paste_text(&text, cx);
        }
    }

    fn paste_text(&mut self, text: &str, cx: &mut Context<Self>) {
        if let Some(pane) = self.view.current() {
            let mode = *pane.screen.lock().unwrap().term.mode();
            self.write(input::paste(text, mode), cx);
        }
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.view.status, State::Loading) {
            self.warning = Some(strings::LOADING_INPUT.into());
            window.prevent_default();
            cx.stop_propagation();
            cx.notify();
            return;
        }
        let Some(pane) = self.view.current() else {
            return;
        };
        if e.prefer_character_input || !self.composition.marked.is_empty() {
            return;
        }
        let mode = *pane.screen.lock().unwrap().term.mode();
        match input::key(&e.keystroke, mode, cfg!(target_os = "macos")) {
            Key::Text => return,
            Key::Copy => self.copy(cx),
            Key::Paste => self.paste(cx),
            Key::Reserved => (),
            Key::Bytes(bytes) => self.write(bytes, cx),
        }
        window.prevent_default();
        cx.stop_propagation();
    }

    fn pane(&self, pane: &Pane, label: &str, cx: &mut Context<Self>) -> Div {
        let active = pane.target.id == self.view.active;
        let status = match pane.exit {
            Some(code) => strings::exit(code),
            None if active && pane.writable() => strings::DRIVER.into(),
            None if active && self.view.mode == Mode::Attach && !pane.started => {
                strings::IDLE_LABEL.into()
            }
            None if active && self.view.mode == Mode::Attach => strings::OBSERVING.into(),
            None if active => strings::OBSERVER.into(),
            _ => strings::ACTIVE_LABEL.into(),
        };
        let target = pane.target.clone();
        let accent = if active { 0x79dcb7 } else { 0xabb7c8 };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .child(
                div()
                    .id(format!("focus-{}", target.id))
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_3()
                    .py_2()
                    .cursor_pointer()
                    .text_sm()
                    .text_color(rgb(accent))
                    .child(label.to_owned())
                    .child(status)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.dispatch(Action::Activate(target.clone()), cx)
                    })),
            )
            .child(grid(pane.clone(), active, self, cx))
    }

    fn tabs(&self, cx: &mut Context<Self>) -> Div {
        let mut tabs = div()
            .flex()
            .flex_wrap()
            .gap_1()
            .items_center()
            .px_2()
            .py_1();
        for tab in &self.view.surfaces.tabs {
            let id = tab.id.clone();
            let close = id.clone();
            let active = self.view.selected_tab() == Some(&id);
            let label =
                div()
                    .id(id.clone())
                    .role(Role::Button)
                    .aria_label(tab.label.clone())
                    .cursor_pointer()
                    .px_2()
                    .py_1()
                    .child(tab.label.clone())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.dispatch(Action::Select(id.clone()), cx)
                    }));
            let mut item = div()
                .flex()
                .items_center()
                .rounded_md()
                .when(active, |item| item.bg(rgb(0x354459)))
                .child(label);
            if self.view.can_close(&close) {
                item = item.child(
                    div()
                        .id(format!("close-{close}"))
                        .role(Role::Button)
                        .aria_label(strings::CLOSE_TAB)
                        .cursor_pointer()
                        .px_2()
                        .hover(|el| el.text_color(rgb(0xff988b)))
                        .child(strings::CLOSE_MARK)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.dispatch(Action::Close(close.clone()), cx)
                        })),
                );
            }
            tabs = tabs.child(item);
        }
        tabs.child(
            button(strings::NEW_SHELL)
                .on_click(cx.listener(|this, _, _, cx| this.dispatch(Action::NewShell, cx))),
        )
    }

    fn session(&self, cx: &mut Context<Self>) -> Div {
        let mut left = div().flex().flex_col().w(relative(self.split)).min_w_0();
        let provider = self
            .view
            .chrome
            .sessions
            .iter()
            .find(|row| row.slug == self.view.chrome.slug)
            .map(|row| row.runner.as_str())
            .filter(|runner| !runner.is_empty())
            .unwrap_or(strings::CONVERSATION);
        if let Some(p) = self
            .view
            .panes
            .iter()
            .find(|p| p.target.id == self.view.chrome.terminal)
        {
            left = left.child(self.pane(p, provider, cx));
        } else {
            left = left.child(div().p_4().child(strings::NOT_RUNNING));
        }
        let divider = div()
            .id("divider")
            .w(px(6.))
            .h_full()
            .cursor(CursorStyle::ResizeColumn)
            .bg(rgb(if self.dragging { 0x79dcb7 } else { 0x2a3240 }))
            .hover(|el| el.bg(rgb(0x79dcb7)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.dragging = true;
                    cx.notify();
                }),
            );
        let mut right = div()
            .flex()
            .flex_1()
            .min_w_0()
            .flex_col()
            .child(self.tabs(cx));
        if let Some(p) = self
            .view
            .panes
            .iter()
            .find(|p| Some(p.target.id.as_str()) == self.view.selected_tab())
        {
            let label = self
                .view
                .surfaces
                .tabs
                .iter()
                .find(|t| t.id == p.target.id)
                .map(|t| t.label.as_str())
                .unwrap_or_default();
            right = right.child(self.pane(p, label, cx));
        } else {
            right = right.child(
                div()
                    .p_4()
                    .child(div().text_xl().child(self.view.chrome.slug.clone()))
                    .child(div().mt_2().text_color(rgb(0xabb7c8)).child(
                        if self.view.surfaces.tabs.iter().any(|t| {
                            Some(t.id.as_str()) == self.view.selected_tab() && t.kind != "overview"
                        }) {
                            strings::UNSUPPORTED
                        } else {
                            strings::OVERVIEW_HINT
                        },
                    )),
            );
        }
        div()
            .flex()
            .size_full()
            .child(left)
            .child(divider)
            .child(right)
    }
}

const RAIL: f32 = 164.;

fn button(label: &'static str) -> Stateful<Div> {
    div()
        .id(label)
        .role(Role::Button)
        .aria_label(label)
        .cursor_pointer()
        .rounded_md()
        .px_2()
        .py_1()
        .bg(rgb(0x303743))
        .hover(|el| el.bg(rgb(0x455063)))
        .child(label)
}

impl Render for Workbench {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (status, color) = match self.view.status {
            State::Connecting => (strings::CONNECTING, 0xf3c878),
            State::Loading => (strings::OPENING, 0xf3c878),
            State::Connected => (strings::CONNECTED, 0x79dcb7),
            State::Error(_) => (strings::OFFLINE, 0xff988b),
        };
        let mut bar =
            div()
                .flex()
                .gap_3()
                .items_center()
                .px_4()
                .py_2()
                .bg(rgb(0x242a34))
                .child(div().flex_1().min_w_0().truncate().child(
                    if self.view.mode == Mode::Fixture {
                        strings::FIXTURE.to_owned()
                    } else if self.view.chrome.slug.is_empty() {
                        strings::TITLE.to_owned()
                    } else {
                        self.view.chrome.slug.clone()
                    },
                ))
                .child(div().text_color(rgb(color)).child(status));
        if matches!(self.view.status, State::Connected) && self.view.current().is_some() {
            if self.view.mode != Mode::Fixture
                && let Some(pane) = self.view.current().filter(|p| p.ready())
            {
                let target = pane.target.clone();
                let (label, action) = if pane.writable() {
                    (strings::RELEASE, Action::Release(target))
                } else {
                    (strings::TAKE, Action::TakeControl(target))
                };
                bar = bar.child(button(label).on_click(
                    cx.listener(move |this, _, _, cx| this.dispatch(action.clone(), cx)),
                ));
            }
            bar = bar
                .child(button(strings::COPY).on_click(cx.listener(|this, _, _, cx| this.copy(cx))));
            bar = if self.target().is_some() {
                bar.child(
                    button(strings::PASTE).on_click(cx.listener(|this, _, _, cx| this.paste(cx))),
                )
            } else {
                bar.child(div().px_2().text_color(rgb(0x929cab)).child(strings::PASTE))
            };
        }
        bar = bar.child(button(strings::QUIT).on_click(|_, _, cx| cx.quit()));
        let mut rail = div()
            .id("sessions")
            .w(px(RAIL))
            .flex_none()
            .h_full()
            .bg(rgb(0x1d2129))
            .flex()
            .flex_col()
            .p_2()
            .gap_2()
            .overflow_y_scroll()
            .child(
                div()
                    .px_2()
                    .py_2()
                    .text_color(rgb(0xabb7c8))
                    .child(strings::SESSIONS),
            );
        let chrome = &self.view.chrome;
        let mut detail = div().flex_1().min_w_0().flex().flex_col();
        if let State::Error(message) = &self.view.status {
            detail = detail.p_6().gap_4().child(message.clone()).child(
                div().flex().child(
                    button(strings::RETRY)
                        .on_click(cx.listener(|this, _, _, cx| this.choose(None, cx))),
                ),
            );
        } else if matches!(self.view.status, State::Connected | State::Loading) {
            for row in &chrome.sessions {
                let slug = row.slug.clone();
                let selected = slug == chrome.slug;
                let label = if row.name.is_empty() {
                    slug.clone()
                } else {
                    row.name.clone()
                };
                rail = rail.child(
                    div()
                        .id(slug.clone())
                        .role(Role::Button)
                        .aria_label(label.clone())
                        .aria_selected(selected)
                        .rounded_md()
                        .px_2()
                        .py_2()
                        .cursor_pointer()
                        .truncate()
                        .flex_none()
                        .when(selected, |row| {
                            row.bg(rgb(0x28483f)).text_color(rgb(0x96edcc))
                        })
                        .hover(|row| row.bg(rgb(0x344354)))
                        .child(label)
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.choose(Some(slug.clone()), cx)),
                        ),
                );
            }
            detail = if matches!(self.view.status, State::Loading) {
                detail.p_6().child(strings::OPENING)
            } else if chrome.slug.is_empty() {
                detail
                    .p_6()
                    .gap_4()
                    .child(div().text_xl().child(strings::DASHBOARD))
                    .child(if chrome.sessions.is_empty() {
                        strings::EMPTY
                    } else if self.view.mode == Mode::Attach {
                        strings::ATTACH_HINT
                    } else {
                        strings::PICK
                    })
            } else {
                detail.child(self.session(cx))
            };
        }
        let mut root = div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(0x15181e))
            .text_color(rgb(0xe4ebf3))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_mouse_move(cx.listener(|this, e: &gpui::MouseMoveEvent, window, cx| {
                if this.dragging && e.pressed_button == Some(MouseButton::Left) {
                    let width = window.viewport_size().width - px(RAIL + 6.);
                    this.split = ((e.position.x - px(RAIL)) / width).clamp(0.2, 0.8);
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.dragging = false;
                    this.selecting = None;
                    cx.notify();
                }),
            )
            .child(bar);
        let notice = self
            .warning
            .as_deref()
            .or(self.view.notice.as_deref())
            .or_else(|| {
                self.view
                    .current()
                    .filter(|p| p.exit.is_none() && !p.writable())
                    .map(|p| {
                        if self.view.mode == Mode::Attach && !p.started {
                            strings::IDLE
                        } else {
                            strings::BUSY
                        }
                    })
            });
        if let Some(text) = notice {
            root = root.child(
                div()
                    .px_3()
                    .py_1()
                    .text_sm()
                    .text_color(rgb(0xf3c878))
                    .child(text.to_owned()),
            );
        }
        if !self.composition.marked.is_empty() {
            root = root.child(div().px_3().child(self.composition.marked.clone()));
        }
        root.child(div().flex().flex_1().min_h_0().child(rail).child(detail))
    }
}

impl EntityInputHandler for Workbench {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let chars: Vec<_> = self.composition.marked.encode_utf16().collect();
        let slice = chars.get(range.clone())?;
        *actual = Some(range);
        Some(String::from_utf16_lossy(slice))
    }
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let end = self.composition.marked.encode_utf16().count();
        Some(UTF16Selection {
            range: end..end,
            reversed: false,
        })
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        (!self.composition.marked.is_empty())
            .then(|| 0..self.composition.marked.encode_utf16().count())
    }
    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.composition = Composition::default();
        cx.notify();
    }
    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(target) = self.target()
            && let Some(bytes) = self.composition.commit(&target, text)
        {
            self.write(bytes, cx);
        }
        cx.notify();
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(target) = self.target() {
            self.composition.mark(target, text);
        }
        cx.notify();
    }
    fn paste(&mut self, item: ClipboardItem, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = item.text() {
            self.paste_text(&text, cx);
        }
    }
    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        Some(self.caret.get())
    }
    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}
