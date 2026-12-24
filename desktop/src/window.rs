use crate::{
    commands::{Intent, Popup},
    document::Reader,
    field::Field,
    grid::grid,
    input::Composition,
    session::{Action, Choice, Commands, State, View},
    strings,
    switcher::{Switcher, label},
    terminal::{Pane, Target},
    theme::*,
    ui::{self, ActionIcon, Button, Control, Status, Tone},
};
use gpui::{
    Bounds, ClipboardItem, Context, CursorStyle, Div, EntityInputHandler, FocusHandle, MouseButton,
    Pixels, Point, ScrollHandle, UTF16Selection, Window, div, prelude::*, px, rgb,
};
use std::{cell::Cell, collections::HashMap, ops::Range, rc::Rc};
use tokio::sync::watch;

pub struct Workbench {
    pub(crate) view: View,
    pub(crate) commands: Commands,
    pub(crate) focus: FocusHandle,
    pub(crate) navigating: bool,
    pub(crate) caret: Rc<Cell<Bounds<Pixels>>>,
    pub(crate) selecting: Option<String>,
    pub(crate) composition: Composition,
    pub(crate) discarded_preedit: bool,
    split: Option<f32>,
    dragging: bool,
    pub(crate) warning: Option<String>,
    pub(crate) width: f32,
    pub(crate) height: f32,
    pub(crate) readers: HashMap<String, Reader>,
    pub(crate) companion: Option<String>,
    pub(crate) reading: Option<String>,
    pub(crate) doc_drag: Option<String>,
    pub(crate) finding: Option<String>,
    pub(crate) field: Field,
    pub(crate) switcher: Option<Switcher>,
    pub(crate) confirm: Option<String>,
    pub(crate) popup: Option<Popup>,
    pub(crate) switching: Option<String>,
    pub(crate) rail_scroll: ScrollHandle,
    pub(crate) menu_scroll: ScrollHandle,
    pub(crate) overview_scroll: ScrollHandle,
    pub(crate) tab_scroll: ScrollHandle,
    pub(crate) brief_closed: bool,
}

impl Workbench {
    pub fn new(
        commands: Commands,
        mut updates: watch::Receiver<View>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        cx.on_focus(&focus, window, |this, _, cx| {
            this.navigating = false;
            cx.notify();
        })
        .detach();
        cx.on_focus_lost(window, |this, window, cx| this.focus.focus(window, cx))
            .detach();
        focus.focus(window, cx);
        let view = updates.borrow_and_update().clone();
        cx.spawn(async move |this, cx| {
            while updates.changed().await.is_ok() {
                let next = updates.borrow_and_update().clone();
                if this.update(cx, |this, cx| this.receive(next, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        let mut this = Self {
            view: View::default(),
            commands,
            focus,
            navigating: false,
            caret: Default::default(),
            selecting: None,
            composition: Composition::default(),
            discarded_preedit: false,
            split: None,
            dragging: false,
            warning: None,
            width: 1120.,
            height: 680.,
            readers: HashMap::new(),
            companion: None,
            reading: None,
            doc_drag: None,
            finding: None,
            field: Field::default(),
            switcher: None,
            confirm: None,
            popup: None,
            switching: None,
            rail_scroll: Default::default(),
            menu_scroll: Default::default(),
            overview_scroll: Default::default(),
            tab_scroll: Default::default(),
            brief_closed: false,
        };
        this.receive(view, cx);
        this
    }
    fn receive(&mut self, next: View, cx: &mut Context<Self>) {
        let switched = self.view.chrome.slug != next.chrome.slug;
        let reset =
            switched || self.view.epoch != next.epoch || matches!(next.status, State::Error(_));
        let changed = self.view.selected_tab() != next.selected_tab();
        let previous_choice = self
            .switcher
            .as_ref()
            .and_then(|model| model.position(&self.view.chrome.sessions));
        if !self.view.accept(next) {
            return;
        }
        if let Some(model) = &mut self.switcher {
            model.refresh(&self.view.chrome.sessions, previous_choice);
        }
        if self.composition.target.as_ref().is_some_and(|target| {
            self.view
                .current()
                .is_none_or(|pane| pane.target != *target)
        }) {
            self.discarded_preedit |= !self.composition.marked.is_empty();
            self.composition = Composition::default();
        }
        if reset {
            self.dismiss(cx);
            self.selecting = None;
            self.warning = None;
            self.reading = None;
            self.doc_drag = None;
            self.discarded_preedit |= !self.composition.marked.is_empty();
            self.composition = Composition::default();
            self.switching = None;
            self.readers.clear();
            self.companion = None;
            self.brief_closed = false;
            self.overview_scroll = Default::default();
            self.tab_scroll = Default::default();
        }
        if matches!(self.view.status, State::Connected) {
            self.switching = None;
        }
        if changed
            && let Some(i) = self
                .view
                .surfaces
                .tabs
                .iter()
                .position(|t| Some(t.id.as_str()) == self.view.selected_tab())
        {
            self.tab_scroll.scroll_to_item(i);
        }
        let open = |id: &String| self.view.surfaces.tabs.iter().any(|t| &t.id == id);
        self.readers.retain(|id, _| open(id));
        if self.companion.as_ref().is_some_and(|id| !open(id)) {
            self.companion = None;
        }
        if self
            .confirm
            .as_ref()
            .is_some_and(|id| !self.view.can_close(id))
        {
            self.confirm = None;
        }
        if let Some(Popup::Tabs(id)) = &self.popup
            && !open(id)
        {
            self.popup = None;
        }
        for (id, doc) in &self.view.documents {
            if let Some(reader) = self.readers.get_mut(id) {
                reader.refresh(doc.clone());
            } else if self.view.selected_tab() == Some(id) || self.companion.as_ref() == Some(id) {
                self.readers.insert(id.clone(), Reader::new(doc.clone()));
            }
        }
        self.reconcile_documents(cx);
        cx.notify();
    }
    pub(crate) fn visible_document(&self, id: &str) -> bool {
        self.readers.get(id).is_some_and(Reader::supported)
            && (self.view.selected_tab() == Some(id)
                || (self.comparing() && self.companion.as_deref() == Some(id)))
    }
    fn reconcile_documents(&mut self, cx: &mut Context<Self>) {
        if self
            .reading
            .as_ref()
            .is_some_and(|id| !self.visible_document(id))
        {
            self.reading = None;
            self.doc_drag = None;
        }
        if self
            .finding
            .as_ref()
            .is_some_and(|id| !self.visible_document(id))
        {
            self.dismiss(cx);
        }
    }
    pub fn searching(&self) -> bool {
        self.switcher.is_some() || self.finding.is_some()
    }
    pub fn query(&self) -> &str {
        self.field.text()
    }
    pub(crate) fn dismiss(&mut self, cx: &mut Context<Self>) {
        self.popup = None;
        self.confirm = None;
        self.switcher = None;
        if let Some(reader) = self
            .finding
            .take()
            .as_ref()
            .and_then(|id| self.readers.get_mut(id))
        {
            reader.find("", 0);
        }
        self.discarded_preedit |= self.field.composing();
        self.field = Field::default();
        cx.notify();
    }
    pub(crate) fn choose(&mut self, slug: String, cx: &mut Context<Self>) {
        self.dismiss(cx);
        self.warning = None;
        if self.view.chrome.slug == slug || !matches!(self.view.status, State::Connected) {
            return;
        }
        self.switching = Some(slug.clone());
        self.commands
            .choices
            .send_replace(Choice::next(&mut self.view, Some(slug)));
    }
    pub(crate) fn dispatch(&mut self, action: Action, cx: &mut Context<Self>) {
        self.warning = None;
        if !matches!(self.view.status, State::Connected) || !self.commands.send(&self.view, action)
        {
            self.warning = Some(strings::QUEUE_FULL.into());
        }
        cx.notify();
    }
    pub(crate) fn fallback(&mut self, cx: &mut Context<Self>) {
        self.dismiss(cx);
        self.warning = Some("For settings and new sessions, run qrouton --desktop wails.".into());
    }
    pub(crate) fn rail_width(&self) -> f32 {
        if self.width >= 1230. { 250. } else { 56. }
    }
    pub(crate) fn stacked(&self) -> bool {
        self.width < 890.
    }
    pub(crate) fn agent_height(&self) -> f32 {
        300f32.min(self.height * 0.46)
    }
    pub(crate) fn agent_width(&self) -> f32 {
        let room = self.width - self.rail_width();
        if self.stacked() {
            return room;
        }
        let default = if self.comparing() {
            (room - 750.).max(440.)
        } else if room >= 1080. {
            room - 640.
        } else {
            (room * 0.43).max(380.)
        };
        self.split
            .map_or(default, |f| room * f)
            .clamp(320., room - 320.)
    }
    fn comparing(&self) -> bool {
        self.width >= 1220.
            && self
                .split
                .is_none_or(|f| (self.width - self.rail_width()) * (1. - f) >= 620.)
            && self
                .companion
                .as_ref()
                .is_some_and(|id| self.view.selected_tab() != Some(id))
            && self
                .view
                .selected_tab()
                .is_some_and(|id| self.view.documents.contains_key(id))
    }
    pub(crate) fn companion_hidden(&self) -> bool {
        !self.comparing()
    }
    pub(crate) fn activate(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss(cx);
        self.reading = None;
        self.focus.focus(window, cx);
        if self.view.active != target.id {
            self.dispatch(Action::Activate(target), cx);
        }
    }
    pub(crate) fn typing(&self, id: &str) -> bool {
        !self.navigating
            && self.view.active == id
            && self.reading.is_none()
            && !self.searching()
            && self.confirm.is_none()
            && self.popup.is_none()
    }
    fn terminal(&self, p: &Pane, cx: &mut Context<Self>) -> Div {
        let active = self.view.active == p.target.id;
        let mut body = column().flex_1().bg(rgb(TERMINAL)).overflow_hidden();
        if let Some(code) = p.exit {
            body = body.child(
                Status(
                    strings::exit(code),
                    if code == 0 {
                        Tone::Success
                    } else {
                        Tone::Failure
                    },
                )
                .label()
                .px_4()
                .pt_2(),
            );
        } else if active && !p.writable() {
            let mut banner = row()
                .flex_none()
                .px(px(12.))
                .py_2()
                .bg(rgb(CHROME))
                .border_b_1()
                .border_color(rgb(LINE))
                .child(icon(Icon::Lock, BLUE));
            let hint = if p.started {
                "Read only. You can copy text. Take control to type or paste."
            } else {
                strings::IDLE
            };
            banner = banner.child(small().flex_1().min_w_0().child(hint));
            if p.ready() {
                let target = p.target.clone();
                banner = banner.child(self.bind(
                    Control::button(format!("take-{target:?}"), strings::TAKE, Button::Neutral),
                    Intent::Take(target),
                    cx,
                ));
            }
            body = body.child(banner);
        }
        body.child(
            column()
                .flex_1()
                .px(px(16.))
                .py(px(12.))
                .overflow_hidden()
                .child(grid(p.clone(), self.typing(&p.target.id), self, cx)),
        )
    }
    fn agent(&self, cx: &mut Context<Self>) -> Div {
        let c = &self.view.chrome;
        let active = self.typing(&c.terminal);
        let width = self.agent_width();
        let mut bar = header(active).gap(px(4.));
        let stages = c.stages.as_ref();
        let current = c.stages_live.as_ref();
        let visible = [
            (
                "Research",
                SKY,
                stages.is_some_and(|s| s.research),
                current.is_some_and(|s| s.research),
            ),
            (
                "Plan",
                LAVENDER,
                stages.is_some_and(|s| s.plan),
                current.is_some_and(|s| s.plan),
            ),
            (
                "Implement",
                GREEN,
                stages.is_some_and(|s| s.implement),
                current.is_some_and(|s| s.implement),
            ),
        ];
        let last = visible
            .iter()
            .rposition(|s| s.3)
            .or_else(|| visible.iter().rposition(|s| s.2));
        if c.mode == "RPI" {
            for (i, (name, color, exists, live)) in visible.into_iter().enumerate() {
                if width < 490. && Some(i) != last {
                    continue;
                }
                let stage = div()
                    .flex_none()
                    .size(px(9.))
                    .rounded(px(2.))
                    .border_1()
                    .border_color(rgb(if exists || live { color } else { DIM }))
                    .when(exists, |d| d.bg(rgb(color)));
                bar = bar.child(
                    row().pl(px(6.)).child(stage).child(
                        div()
                            .when(live, |d| d.font_weight(gpui::FontWeight::BOLD))
                            .text_color(rgb(if exists || live { TEXT } else { DIM }))
                            .child(name),
                    ),
                );
                if i < 2 && width >= 490. {
                    bar = bar.child(icon(Icon::Right, DIM).size(px(ICON_SMALL)));
                }
            }
        }
        if c.mode != "RPI" || width < 490. && last.is_none() {
            bar = bar.child(div().pl_2().truncate().child(self.provider().to_owned()));
        }
        bar = bar.child(div().flex_1()).child(self.bind(
            Control::dropdown("documents", "Documents", c.documents.len()),
            Intent::Documents,
            cx,
        ));
        let mut left = column()
            .flex_none()
            .overflow_hidden()
            .bg(rgb(TERMINAL))
            .when(self.stacked(), |d| d.h(px(self.agent_height())))
            .when(!self.stacked(), |d| d.w(px(width)))
            .child(bar);
        if let Some(p) = self.view.panes.iter().find(|p| p.target.id == c.terminal) {
            left = left.child(self.terminal(p, cx));
        } else {
            left = left.child(div().p_4().child(strings::NOT_RUNNING));
        }
        left
    }
    fn provider(&self) -> &str {
        let tree = &self.view.tree;
        if !tree.provider_label.is_empty() {
            return &tree.provider_label;
        }
        self.view
            .chrome
            .sessions
            .iter()
            .find(|s| s.slug == self.view.chrome.slug)
            .map(|s| s.runner.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(strings::CONVERSATION)
    }
    fn session(&self, cx: &mut Context<Self>) -> Div {
        let selected = self.view.selected_tab().unwrap_or_default();
        let tab = self.view.surfaces.tabs.iter().find(|t| t.id == selected);
        let focused = self.reading.is_some() || self.finding.is_some() || self.typing(selected);
        let mut work = column()
            .flex_1()
            .overflow_hidden()
            .child(self.tabs(focused, cx));
        let room = if self.stacked() {
            self.agent_width()
        } else {
            self.width - self.rail_width() - self.agent_width()
        };
        match tab.map(|t| t.kind.as_str()) {
            Some("terminal") => {
                if let Some(p) = self.view.panes.iter().find(|p| p.target.id == selected) {
                    work = work.child(self.terminal(p, cx));
                }
            }
            Some("document") => {
                let mut docs = div().flex().flex_1().min_h_0().min_w_0();
                if self.comparing()
                    && let Some(id) = &self.companion
                {
                    docs = docs
                        .child(self.document(id, true, cx))
                        .child(div().w(px(1.)).bg(rgb(LINE)));
                }
                work = work.child(docs.child(self.document(
                    selected,
                    self.comparing() || room < 500.,
                    cx,
                )));
            }
            Some("overview") | None => work = work.child(self.overview(room < 470., cx)),
            _ => work = work.child(div().p_4().child(strings::UNSUPPORTED)),
        }
        if self.stacked() {
            return column().size_full().child(work).child(self.agent(cx));
        }
        let divider = div()
            .id("divider")
            .cursor(CursorStyle::ResizeColumn)
            .flex_none()
            .w(px(3.))
            .bg(rgb(LINE))
            .hover(|el| el.bg(rgb(BLUE)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.dragging = true),
            );
        div()
            .flex()
            .size_full()
            .child(self.agent(cx))
            .child(divider)
            .child(work)
    }
    fn titlebar(&self, cx: &mut Context<Self>) -> Div {
        let c = &self.view.chrome;
        let title = c
            .sessions
            .iter()
            .find(|s| s.slug == c.slug)
            .map(label)
            .unwrap_or(strings::TITLE);
        let hint = if cfg!(target_os = "macos") {
            "⌘K"
        } else if self.reading.is_some() || self.view.current().is_none() {
            "Ctrl+K"
        } else {
            "Ctrl+Shift+K"
        };
        let mut bar = row()
            .h(px(44.))
            .flex_none()
            .px(px(8.))
            .border_b_1()
            .border_color(rgb(LINE))
            .bg(rgb(CHROME))
            .child(
                self.bind(
                    Control::button("switch", "Switch session", Button::Quiet)
                        .shortcut(hint, self.width >= 600.),
                    Intent::Switch,
                    cx,
                ),
            )
            .child(div().flex_1())
            .child(self.bind(
                Control::title("title", "Switch session", title.to_owned()),
                Intent::Switch,
                cx,
            ))
            .child(div().flex_1());
        if let Some(pane) = self.view.current().filter(|p| p.ready() && p.writable()) {
            let target = pane.target.clone();
            let mut release = Control::button(
                format!("release-{target:?}"),
                strings::RELEASE,
                Button::Quiet,
            );
            if self.width >= 820. {
                release = release.hint(if target.id == self.view.chrome.terminal {
                    self.provider().to_owned()
                } else {
                    "shell".into()
                });
            }
            bar = bar.child(self.bind(release, Intent::Release(target), cx));
        }
        bar.child(self.bind(
            Control::icon(
                "app",
                "Settings and Quit",
                ActionIcon::Settings,
                (self.width >= 900.).then_some("Settings"),
            ),
            Intent::AppMenu,
            cx,
        ))
    }
}
impl Render for Workbench {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.width = window.viewport_size().width.into();
        self.height = window.viewport_size().height.into();
        let wide = self.rail_width() > 100.;
        self.reconcile_documents(cx);
        let mut root = ui::surface()
            .id(format!(
                "workbench-{}-{}-{}",
                self.view.epoch, self.view.selection, self.view.chrome.slug
            ))
            .role(gpui::Role::Group)
            .aria_label(strings::TITLE)
            .size_full()
            .overflow_hidden()
            .tab_group()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_mouse_move(cx.listener(|this, e: &gpui::MouseMoveEvent, _, cx| {
                if this.dragging && e.pressed_button == Some(MouseButton::Left) && !this.stacked() {
                    this.split = Some(
                        ((f32::from(e.position.x) - this.rail_width())
                            / (this.width - this.rail_width()))
                        .clamp(0.2, 0.8),
                    );
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| {
                    this.dragging = false;
                    this.selecting = None;
                    this.field.dragging = false;
                    this.doc_drag = None;
                }),
            )
            .child(self.titlebar(cx));
        let mut detail = column().flex_1().overflow_hidden();
        match &self.view.status {
            State::Connecting => detail = detail.p_6().child(strings::CONNECTING),
            State::Loading => detail = detail.p_6().child(strings::OPENING),
            State::Error(message) => {
                detail = detail
                    .p_6()
                    .gap_3()
                    .items_start()
                    .child(strings::OFFLINE)
                    .child(message.clone())
                    .child(self.bind(
                        Control::button("retry", strings::RETRY, Button::Neutral),
                        Intent::Retry,
                        cx,
                    ))
            }
            State::Connected if self.view.chrome.slug.is_empty() => {
                detail = detail
                    .p_6()
                    .gap_3()
                    .items_start()
                    .child(title().child(strings::DASHBOARD))
                    .child(if self.view.chrome.sessions.is_empty() {
                        strings::EMPTY
                    } else if self.view.mode == crate::session::Mode::Attach {
                        strings::ATTACH_HINT
                    } else {
                        strings::PICK
                    })
                    .child(self.bind(
                        Control::button("dashboard-switch", "Switch session", Button::Primary),
                        Intent::Switch,
                        cx,
                    ))
            }
            State::Connected => detail = detail.child(self.session(cx)),
        }
        if self.discarded_preedit {
            root = root.child(
                small()
                    .px_3()
                    .py_1()
                    .child("Composition cancelled. Press Escape to resume typing."),
            );
        }
        if self.view.active.is_empty()
            && !self.view.panes.is_empty()
            && matches!(self.view.status, State::Connected)
        {
            root = root.child(
                small()
                    .px_3()
                    .py_1()
                    .child("Input paused. Click a terminal to resume typing."),
            );
        }
        if let Some(text) = self.warning.as_ref().or(self.view.notice.as_ref()) {
            root = root.child(
                div()
                    .debug_selector(|| "workbench-notice".to_string())
                    .px_3()
                    .py_1()
                    .flex_none()
                    .text_color(rgb(GOLD))
                    .child(text.clone()),
            );
        }
        if !self.composition.marked.is_empty() {
            root = root.child(div().px_3().child(self.composition.marked.clone()));
        }
        root.child(
            div()
                .flex()
                .flex_1()
                .min_h_0()
                .child(self.rail(wide, cx))
                .child(detail),
        )
        .children(self.modal(cx))
        .children(self.popover(cx))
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
        if self.searching() {
            return Some(self.field.range_text(range, actual));
        }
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
        if self.searching() {
            return Some(self.field.selected_range());
        }
        let end = self.composition.marked.encode_utf16().count();
        Some(UTF16Selection {
            range: end..end,
            reversed: false,
        })
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        if self.searching() {
            return self.field.marked_range();
        }
        (!self.composition.marked.is_empty())
            .then(|| 0..self.composition.marked.encode_utf16().count())
    }
    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.discarded_preedit = false;
        self.field.unmark();
        self.composition = Composition::default();
        cx.notify();
    }
    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if std::mem::take(&mut self.discarded_preedit) {
            cx.notify();
            return;
        }
        if self.searching() {
            self.field.insert(range, text, false, None);
            self.changed(cx);
            return;
        }
        if let Some(target) = self.writable()
            && let Some(bytes) = self.composition.commit(&target, text)
        {
            self.write(bytes, cx);
        }
        cx.notify();
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selection: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.discarded_preedit {
            return;
        }
        if self.searching() {
            self.field.insert(range, text, true, selection);
            self.changed(cx);
            return;
        }
        if let Some(target) = self.writable() {
            self.composition.mark(target, text);
        }
        cx.notify();
    }
    fn paste(&mut self, item: ClipboardItem, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = item.text() {
            self.paste_text(&self.address(), &text, cx);
        }
    }
    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        if self.searching() {
            self.field.bounds(range)
        } else {
            Some(self.caret.get())
        }
    }
    fn character_index_for_point(
        &mut self,
        p: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        self.searching().then(|| self.field.index(p))
    }
    fn set_selected_text_range(
        &mut self,
        range: Range<usize>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.searching() {
            self.field.select_range(range);
            cx.notify();
        }
    }
}

#[cfg(test)]
#[gpui::test]
fn changing_primary_paints_only_dashboard_switch_and_keep_open(cx: &mut gpui::TestAppContext) {
    let (commands, _, _task) = crate::session::channels(
        std::path::PathBuf::new().into(),
        crate::session::Mode::Fixture,
    );
    let view = View {
        status: State::Connected,
        ..Default::default()
    };
    let (_sender, updates) = watch::channel(view);
    let (root, cx) = cx.add_window_view(|window, cx| Workbench::new(commands, updates, window, cx));
    let check = |cx: &mut gpui::VisualTestContext, id: &'static str| {
        let paint = |cx: &mut gpui::VisualTestContext, primary| {
            cx.update(|window, cx| {
                cx.set_global(Buttons { primary });
                window.draw(cx).clear(cx);
                window
                    .painted_quads()
                    .into_iter()
                    .map(|q| (q.bounds, q.background.as_solid()))
                    .collect::<Vec<_>>()
            })
        };
        let primary = Buttons::default().primary;
        let normal = paint(cx, primary);
        let sample = 0x65ef87;
        let changed = paint(cx, sample);
        let scale = cx.update(|window, _| window.scale_factor());
        let bounds = cx.debug_bounds(id).unwrap().scale(scale);
        assert_eq!(normal.len(), changed.len());
        let mut delta = normal
            .into_iter()
            .zip(changed)
            .filter(|(a, b)| a != b)
            .collect::<Vec<_>>();
        delta.dedup();
        assert_eq!(
            delta,
            vec![(
                (bounds, Some(rgb(primary).into())),
                (bounds, Some(rgb(sample).into()))
            )]
        );
    };
    check(cx, "dashboard-switch");
    root.update(cx, |w, cx| {
        w.view.chrome.slug = "first".into();
        w.view.surfaces.tabs.push(qrouton_rpc::v1::Tab {
            id: "job".into(),
            kind: "terminal".into(),
            status: "running".into(),
            ..Default::default()
        });
        w.close_tab("job", cx);
    });
    check(cx, "keep");
}
