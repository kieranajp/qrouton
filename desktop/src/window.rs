use crate::{
    commands::{Copied, Intent, Popup},
    document::Workspace,
    field::Editor,
    grid::{Selection, grid},
    input::Composition,
    session::{Action, Choice, ChoiceResult, Commands, Mode, State, View},
    strings,
    terminal::{Pane, Target},
    theme::*,
    ui::{self, Button, Control, SessionContent, Status, Tone},
};
use gpui::{
    Animation, AnimationExt, Bounds, ClipboardItem, Context, CursorStyle, Div, EntityInputHandler,
    FocusHandle, MouseButton, Pixels, Point, ScrollHandle, UTF16Selection, Window, div, prelude::*,
    px, rgb,
};
use std::{cell::Cell, ops::Range, rc::Rc, sync::Arc};
use tokio::sync::watch;

mod layout;
pub(crate) use layout::Divider;
use layout::{COMPARISON, DIVIDER, Preferences, Viewport, WORK_RIGHT};

pub(crate) struct Pending {
    slug: String,
    delay: Option<gpui::Task<()>>,
}

pub struct Workbench {
    pub(crate) assembly: crate::assembly::Assembly,
    pub(crate) dash: crate::dashboard::Motion,
    pub(crate) setup: Option<gpui::Entity<crate::setup::Setup>>,
    pub(crate) settings: Option<gpui::WindowHandle<crate::settings::Settings>>,
    pub(crate) ticket: Option<String>,
    pub(crate) todo_session: Option<String>,
    #[cfg(target_os = "macos")]
    last_rem: Pixels,
    pub(crate) frame: crate::frame::Frame,
    pub(crate) session_rows: Vec<SessionContent>,
    age_timer: Option<gpui::Task<()>>,
    pub(crate) view: View,
    last: Option<Arc<View>>,
    pub(crate) commands: Commands,
    pub(crate) focus: FocusHandle,
    pub(crate) navigating: bool,
    pub(crate) held_control: Option<String>,
    pub(crate) caret: Rc<Cell<Bounds<Pixels>>>,
    pub(crate) selecting: Option<Selection>,
    pub(crate) composition: Composition,
    pub(crate) discarded_preedit: bool,
    panes: Preferences,
    pub(crate) warning: Option<String>,
    pub(crate) width: f32,
    pub(crate) height: f32,
    pub(crate) answers: std::collections::HashMap<(String, String), crate::answers::Answers>,
    pub(crate) workspace: Workspace,
    pub(crate) editor: Editor,
    pub(crate) editor_generation: u64,
    pub(crate) confirm: Option<crate::tabs::Confirmation>,
    pub(crate) copied: Option<(Copied, gpui::Task<()>)>,
    pub(crate) popup: Option<Popup>,
    pub(crate) switching: Option<Pending>,
    pub(crate) recent_sessions: Vec<String>,
    pub(crate) edges: ui::SelectionEdges,
    pub(crate) rail_scroll: ScrollHandle,
    pub(crate) menu_scroll: ScrollHandle,
    pub(crate) menu_focus: ui::MenuFocus,
    pub(crate) menu_origin: Option<FocusHandle>,
    pub(crate) menu_point: Option<Point<Pixels>>,
    pub(crate) agents: crate::overview::Activity,
    pub(crate) overview_scroll: ScrollHandle,
    pub(crate) strip: crate::tabs::Strip,
    pub(crate) brief_closed: bool,
    pub(crate) brief: crate::overview::brief::Brief,
}

impl Workbench {
    pub fn new(
        commands: Commands,
        mut updates: watch::Receiver<Arc<View>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        if let Some(mut events) = commands.desktop.lock().unwrap().take() {
            let mut ready = updates.clone();
            cx.spawn_in(window, async move |this, cx| {
                while let Some((epoch, payload)) = events.recv().await {
                    let Ok(next) = ready
                        .wait_for(|v| v.epoch >= epoch)
                        .await
                        .map(|v| v.clone())
                    else {
                        break;
                    };
                    if next.epoch != epoch {
                        continue;
                    }
                    if this
                        .update_in(cx, |this, window, cx| {
                            this.receive(next, cx);
                            if this.view.epoch == epoch {
                                this.desktop_event(payload, window, cx);
                            }
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
        }
        let owner = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            owner
                .update(cx, |this, cx| this.allow_close(false, window, cx))
                .unwrap_or(true)
        });
        let focus = cx.focus_handle();
        cx.on_focus(&focus, window, |this, _, cx| {
            this.navigating = false;
            cx.notify();
        })
        .detach();
        cx.on_focus_lost(window, |this, window, cx| this.focus.focus(window, cx))
            .detach();
        cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                this.panes.end();
            }
            if !window.is_window_active() && !this.field_blocked() {
                this.blur_note(cx);
                cx.notify();
            }
        })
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
            #[cfg(target_os = "macos")]
            last_rem: px(0.),
            assembly: Default::default(),
            dash: Default::default(),
            setup: None,
            settings: None,
            ticket: None,
            todo_session: None,
            frame: Default::default(),
            session_rows: Vec::new(),
            age_timer: None,
            view: View::default(),
            last: None,
            commands,
            focus,
            navigating: false,
            held_control: None,
            caret: Default::default(),
            selecting: None,
            composition: Composition::default(),
            discarded_preedit: false,
            panes: Preferences::default(),
            warning: None,
            width: 1120.,
            height: 680.,
            answers: Default::default(),
            workspace: Workspace::default(),
            editor: Editor::Closed,
            editor_generation: 0,
            confirm: None,
            copied: None,
            popup: None,
            switching: None,
            recent_sessions: Vec::new(),
            edges: Default::default(),
            rail_scroll: Default::default(),
            menu_scroll: Default::default(),
            menu_focus: Default::default(),
            menu_origin: None,
            menu_point: None,
            agents: Default::default(),
            overview_scroll: Default::default(),
            strip: Default::default(),
            brief_closed: false,
            brief: Default::default(),
        };
        this.receive(view, cx);
        this
    }
    pub(crate) fn allow_close(
        &mut self,
        quit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.confirm.is_some()
            || !self.settings_can_close(cx)
            || !self.assembly_can_close(quit, window, cx)
        {
            return false;
        }
        if !self
            .answers
            .values()
            .any(|a| !a.drafts.is_empty() || a.pending())
        {
            return true;
        }
        self.confirm_action(crate::tabs::Decision::Discard { quit }, cx);
        let dialog = self.confirm.as_mut().unwrap();
        dialog.origin = window.focused(cx).filter(|handle| handle != &self.focus);
        dialog.keep.focus(window, cx);
        false
    }
    fn receive(&mut self, next: Arc<View>, cx: &mut Context<Self>) {
        if !self.view.accepts(&next) {
            return;
        }
        if self
            .last
            .as_ref()
            .is_some_and(|last| Arc::ptr_eq(last, &next))
        {
            cx.notify();
            return;
        }
        let connected = matches!(next.status, State::Connected);
        if self.switching.is_some()
            && self.view.epoch == next.epoch
            && connected
            && next.choice.is_none()
        {
            return;
        }
        let switched = self.view.chrome.slug != next.chrome.slug;
        if switched && connected {
            let old = &self.view.chrome.slug;
            if !old.is_empty() {
                self.recent_sessions.retain(|slug| slug != old);
                self.recent_sessions.push(old.clone());
            }
            self.edges.change(old, &next.chrome.slug);
            if let Some(index) = next
                .chrome
                .sessions
                .iter()
                .position(|row| row.slug == next.chrome.slug)
            {
                self.rail_scroll.scroll_to_item(index);
            }
        }
        let reset =
            switched || self.view.epoch != next.epoch || matches!(next.status, State::Error(_));
        let changed = self.view.selected_tab() != next.selected_tab();
        let rows_changed = self.view.chrome.sessions != next.chrome.sessions;
        if rows_changed {
            self.recent_sessions
                .retain(|slug| next.chrome.sessions.iter().any(|row| row.slug == *slug));
            if let Editor::Switcher { model, .. } = &mut self.editor {
                let previous = model.position(&self.view.chrome.sessions);
                model.refresh(&next.chrome.sessions, previous);
            }
        }
        if rows_changed
            || self.view.chrome.stickers != next.chrome.stickers
            || !Arc::ptr_eq(&self.view.repo_colours, &next.repo_colours)
        {
            self.session_rows = SessionContent::prepare(
                &next.chrome.sessions,
                &next.chrome.stickers,
                &next.repo_colours,
            );
        }
        if self.age_timer.is_none()
            && (next.chrome.slug.is_empty()
                || !next.tree.nodes.is_empty()
                || next.chrome.session_summary.is_some()
                || next.chrome.session_brief.is_some()
                || next.chrome.sessions.iter().any(|row| row.opened.is_some()))
        {
            self.age_timer = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(std::time::Duration::from_secs(60))
                        .await;
                    if this
                        .update(cx, |this, cx| {
                            let now = std::time::SystemTime::now();
                            let mut changed = false;
                            for row in &mut this.session_rows {
                                changed |= row.refresh_age(now);
                            }
                            if changed
                                || this.view.chrome.slug.is_empty()
                                || this.view.selected_kind() == "overview"
                            {
                                cx.notify();
                            }
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            }));
        }
        if reset
            || self.view.tree != next.tree
            || self.view.chrome.stages_live != next.chrome.stages_live
            || self.view.chrome.session_summary != next.chrome.session_summary
        {
            self.agents.update(&next, reset);
        }
        if reset || self.view.chrome.session_brief != next.chrome.session_brief {
            self.brief.update(next.chrome.session_brief.as_ref());
        }
        if changed || reset {
            self.workspace.cancel_advance();
        }
        if let Editor::Note { document, key, .. } = &self.editor
            && let Some(old) = self.view.documents.get(document)
            && (reset
                || changed
                || next.instance != self.view.instance
                || next.documents.get(document).is_none_or(|d| {
                    d.source != old.source
                        || (d.hash != old.hash
                            && !self
                                .edits(old)
                                .is_some_and(|e| e.matches_save(&next.instance, d)))
                }))
        {
            if let Some(edits) = self
                .answers
                .get_mut(&(self.view.chrome.slug.clone(), old.source.clone()))
                && edits.drafts.contains_key(key)
                && !edits.pending()
            {
                edits.failed();
            }
            self.replace_editor(Editor::Closed, cx);
        }
        if let Some(Popup::Document { id, .. }) = &self.popup
            && (changed
                || self.view.selection != next.selection
                || !connected
                || self
                    .view
                    .documents
                    .get(id)
                    .zip(next.documents.get(id))
                    .is_none_or(|(old, new)| {
                        old.source != new.source || old.path != new.path || old.hash != new.hash
                    }))
        {
            self.popup = None;
        }
        if next.instance != self.view.instance {
            self.ticket = None;
        }
        self.dash.receive(&self.view, &next);
        self.view = next.as_ref().clone();
        self.last = Some(next);
        if let Some(target) = self.composition.target.as_mut() {
            if let Some(pane) = self
                .view
                .current()
                .filter(|pane| pane.accepts_source(target))
            {
                target.clone_from(&pane.target);
            } else {
                self.discarded_preedit |= !self.composition.marked.is_empty();
                self.composition = Composition::default();
            }
        }
        if reset {
            self.panes.end();
            self.dismiss(cx);
            self.selecting = None;
            self.warning = None;
            self.workspace = Workspace::default();
            self.copied = None;
            self.discarded_preedit |= !self.composition.marked.is_empty();
            self.composition = Composition::default();
            self.switching = None;
            self.brief_closed = false;
            self.brief.expanded = false;
            self.overview_scroll = Default::default();
        } else if connected && let Some(pending) = self.switching.take() {
            self.dismiss(cx);
            if let Some(ChoiceResult::Rejected(reason)) = &self.view.choice {
                let name = self.session_name(&pending.slug);
                self.warning = Some(format!("Couldn’t open {name}. {reason}"));
            }
        }
        let open = |id: &String| self.view.surfaces.tabs.iter().any(|t| &t.id == id);
        if self
            .confirm
            .as_ref()
            .is_some_and(|confirm| changed || !confirm.valid(self))
        {
            self.confirm = None;
        }
        if let Some(Popup::Tabs(id)) = &self.popup
            && !open(id)
        {
            self.popup = None;
        }
        self.workspace.sync(&self.view);
        self.sync_answers(cx);
        if let Editor::Note { document, key, .. } = &self.editor
            && (self.view.selected_tab() != Some(document)
                || !self.workspace.note_visible(document, key))
        {
            self.dismiss(cx);
        }
        self.start_setup(cx);
        if self.setup.is_none() && connected {
            self.offer_ticket(cx);
            self.assembly_sync(cx);
        }
        if self.switching.is_none()
            && let Some(slug) = self.todo_session.take()
            && self.view.chrome.slug == slug
            && let Some(todo) = self
                .view
                .chrome
                .todo_documents
                .iter()
                .find(|doc| doc.open > 0)
        {
            self.dispatch(Action::OpenDocument(todo.path.clone(), None), cx);
        }
        self.sync_diagrams(cx);
        self.reconcile_documents(cx);
        cx.notify();
    }

    pub(crate) fn visible_document(&self, id: &str) -> bool {
        self.workspace.visible(&self.view, id)
    }

    pub(crate) fn reconcile_documents(&mut self, cx: &mut Context<Self>) {
        self.panes.reconcile(self.viewport());
        let width = self.work_width();
        let tab_width = if self.separate_frame() {
            width
        } else {
            width - self.frame.right_width()
        };
        self.strip = crate::tabs::Strip::layout(&self.view, tab_width);
        let wide = width >= COMPARISON;
        self.workspace.layout(&self.view, wide);
        if let Some(Popup::Document { id, split }) = &self.popup
            && (!self.visible_document(id) || *split != self.comparing())
        {
            self.popup = None;
        }
        if self
            .editor
            .finding()
            .is_some_and(|id| !self.visible_document(id))
        {
            self.dismiss(cx);
        }
    }
    pub(crate) fn form_open(&self) -> bool {
        self.setup.is_some()
            || self.assembly.visible() && matches!(self.view.status, State::Connected)
    }
    pub(crate) fn field_blocked(&self) -> bool {
        self.form_open()
            || self.confirm.is_some()
            || self.switching.is_some()
            || self.popup.is_some()
            || self.navigating
    }
    pub(crate) fn editable_field(&mut self) -> Option<&mut crate::field::Field> {
        if self.field_blocked() {
            return None;
        }
        self.editor.field_mut()
    }
    pub fn searching(&self) -> bool {
        self.editor.field().is_some()
    }
    pub fn query(&self) -> &str {
        self.editor.field().map_or("", |f| f.text())
    }
    pub(crate) fn composing(&self) -> bool {
        self.editor.composing() || !self.composition.marked.is_empty()
    }
    pub(crate) fn transition(&mut self, editor: Editor, cx: &mut Context<Self>) {
        if !matches!(editor, Editor::Closed) {
            self.workspace.cancel_advance();
        }
        self.blur_note(cx);
        self.replace_editor(editor, cx);
    }
    fn replace_editor(&mut self, editor: Editor, cx: &mut Context<Self>) {
        self.popup = None;
        self.confirm = None;
        if let Some(id) = self.editor.finding() {
            self.workspace.find(id, "", 0);
        }
        self.discarded_preedit |= self.editor.composing();
        self.editor = editor;
        self.editor_generation += 1;
        cx.notify();
    }
    pub(crate) fn dismiss(&mut self, cx: &mut Context<Self>) {
        self.transition(Editor::Closed, cx);
    }
    pub(crate) fn choose(&mut self, slug: String, cx: &mut Context<Self>) {
        self.warning = None;
        if self.view.chrome.slug == slug {
            self.dismiss(cx);
            return;
        }
        if let Editor::Switcher { model, .. } = &mut self.editor {
            model.highlight(&slug, &self.view.chrome.sessions);
        } else {
            self.dismiss(cx);
        }
        self.switching = Some(Pending {
            slug: slug.clone(),
            delay: Some(cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(150))
                    .await;
                let _ = this.update(cx, |this, cx| {
                    if let Some(pending) = &mut this.switching {
                        pending.delay = None;
                        cx.notify();
                    }
                });
            })),
        });
        self.commands
            .choices
            .send_replace(Choice::next(&mut self.view, Some(slug)));
    }
    fn session_name<'a>(&'a self, slug: &'a str) -> &'a str {
        if slug.is_empty() {
            return strings::DASHBOARD;
        }
        self.view
            .chrome
            .sessions
            .iter()
            .find(|row| row.slug == slug)
            .map(|row| row.name.as_str())
            .filter(|name| !name.is_empty())
            .unwrap_or(slug)
    }
    pub(crate) fn opening_label(&self) -> Option<String> {
        let pending = self.switching.as_ref()?;
        (pending.delay.is_none() && (!self.wide_rail() || pending.slug.is_empty()))
            .then(|| format!("Opening {}…", self.session_name(&pending.slug)))
    }
    pub(crate) fn opening(&self, slug: &str) -> bool {
        self.switching
            .as_ref()
            .is_some_and(|p| p.delay.is_none() && p.slug == slug)
    }
    pub(crate) fn dispatch(&mut self, action: Action, cx: &mut Context<Self>) {
        self.warning = None;
        if !matches!(self.view.status, State::Connected) || !self.commands.send(&self.view, action)
        {
            self.warning = Some(strings::QUEUE_FULL.into());
        }
        cx.notify();
    }
    fn viewport(&self) -> Viewport {
        Viewport {
            width: self.width,
            native_inset: if cfg!(target_os = "macos") {
                self.frame.left_width(self.view.scale())
            } else {
                0.
            },
            comparison: self.workspace.comparison_requested(&self.view),
        }
    }
    pub(crate) fn wide_rail(&self) -> bool {
        self.panes.expanded_width(self.viewport()).is_some()
    }
    pub(crate) fn rail_width(&self) -> f32 {
        self.panes.layout(self.viewport()).rail
    }
    pub(crate) fn stacked(&self) -> bool {
        self.panes.layout(self.viewport()).stacked
    }
    pub(crate) fn agent_height(&self) -> f32 {
        366f32.min(self.height * 0.46)
    }
    pub(crate) fn work_width(&self) -> f32 {
        self.panes.layout(self.viewport()).work
    }
    pub(crate) fn agent_width(&self) -> f32 {
        self.panes.layout(self.viewport()).agent
    }
    pub(crate) fn agent_header(&self) -> f32 {
        if self.viewport().large() { 54. } else { HEADER }
    }
    pub(crate) fn divider(
        &self,
        divider: Divider,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let id = match divider {
            Divider::Rail => "rail-divider",
            Divider::Work => "divider",
        };
        div()
            .id(id)
            .debug_selector(move || id.to_owned())
            .cursor(CursorStyle::ResizeColumn)
            .flex_none()
            .w(units(DIVIDER))
            .when(matches!(divider, Divider::Rail), |d| {
                d.absolute().right_0().top_0().bottom_0()
            })
            .hover(|el| el.bg(rgb(BLUE)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &gpui::MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    this.panes
                        .begin(divider, f32::from(e.position.x) / this.view.scale());
                }),
            )
    }
    fn comparing(&self) -> bool {
        self.workspace.comparison(&self.view).is_some()
    }
    pub(crate) fn activate(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss(cx);
        self.workspace.blur();
        self.navigating = false;
        self.focus.focus(window, cx);
        if self.view.active != target.id {
            self.dispatch(Action::Activate(target), cx);
        }
    }
    pub(crate) fn typing(&self, id: &str) -> bool {
        !self.form_open()
            && !self.navigating
            && self.switching.is_none()
            && self.view.active == id
            && self.workspace.reading().is_none()
            && !self.searching()
            && self.confirm.is_none()
            && self.popup.is_none()
    }
    fn terminal(&self, p: &Pane, cx: &mut Context<Self>) -> Div {
        let active = self.view.active == p.target.id;
        let mut body = column().flex_1().bg(rgb(p.ground)).overflow_hidden();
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
        } else if self.view.mode == Mode::Attach && active && !p.writable() {
            let mut banner = row()
                .flex_none()
                .px(units(12.))
                .py_2()
                .bg(rgb(CHROME))
                .border_b_1()
                .border_color(rgb(LINE))
                .child(icon(Icon::Lock, QUIET));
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
                .when_else(
                    p.target.id == self.view.chrome.terminal,
                    |d| {
                        if self.viewport().large() {
                            d.pl(units(22.)).pr(units(18.))
                        } else {
                            d.px(units(AGENT_MARGIN))
                        }
                    },
                    |d| d.px(units(16.)),
                )
                .py(units(14.))
                .overflow_hidden()
                .child(grid(p.clone(), self.typing(&p.target.id), self, cx)),
        )
    }
    fn agent(&self, cx: &mut Context<Self>) -> Div {
        let c = &self.view.chrome;
        let width = self.agent_width();
        let title = c
            .sessions
            .iter()
            .zip(&self.session_rows)
            .find(|(s, _)| s.slug == c.slug)
            .map(|(_, row)| row.name.clone())
            .unwrap_or_else(|| c.slug.clone().into());
        let release_target = self
            .view
            .current()
            .filter(|p| self.view.mode == Mode::Attach && p.ready() && p.writable());
        let controls_width = if c.mode == "RPI" { 320. } else { 170. }
            + if release_target.is_some() { 150. } else { 0. };
        let inline = width >= controls_width + 330.;
        let bar = row()
            .flex_none()
            .h(units(self.agent_header()))
            .pl(units(if self.viewport().large() {
                22.
            } else {
                AGENT_MARGIN
            }))
            .pr(units(14.))
            .gap(units(MAIN_GAP))
            .justify_between()
            .child(self.bind(
                Control::title("title", "Switch session", title),
                Intent::Switch,
                cx,
            ));
        let documents = self.bind(
            Control::dropdown(
                "documents",
                "Documents",
                c.documents.len(),
                !self.viewport().resizable_rail() || width < 440.,
            )
            .latched(matches!(self.popup, Some(Popup::Docs))),
            Intent::Documents,
            cx,
        );
        let mut workflow = row().flex_none().gap(units(18.)).min_h(units(24.));
        let stages = c.stages.as_ref();
        let current = c.stages_live.as_ref();
        let visible = [
            (
                "Research",
                RESEARCH,
                stages.is_some_and(|s| s.research),
                current.is_some_and(|s| s.research),
            ),
            (
                "Plan",
                PLAN,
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
            for (i, (name, colour, done, live)) in visible.into_iter().enumerate() {
                let show_name = width >= 432. || Some(i) == last.or(Some(0));
                let square = div()
                    .size(units(8.))
                    .border_1()
                    .border_color(rgb(if done || live { colour } else { QUIET }))
                    .when(done, |d| d.bg(rgb(colour)))
                    .when(live, |d| {
                        d.child(
                            div()
                                .absolute()
                                .inset(units(-4.))
                                .border_1()
                                .border_color(rgb(colour)),
                        )
                    });
                let square = if live {
                    square
                        .with_animation(
                            name,
                            Animation::new(std::time::Duration::from_millis(2400))
                                .repeat_synced()
                                .with_max_fps(24.),
                            |el, t| el.opacity(0.675 + 0.325 * (t * std::f32::consts::TAU).cos()),
                        )
                        .into_any_element()
                } else {
                    square.into_any_element()
                };
                let state = match (name, done) {
                    ("Plan", true) => "written",
                    ("Plan", false) => "not written yet",
                    (_, true) => "finished",
                    (_, false) => "unfinished",
                };
                let label = format!(
                    "{name}, {state}{}",
                    if live { ", agent running" } else { "" }
                );
                workflow = workflow.child(
                    LABEL
                        .apply(mono(row()))
                        .id(name)
                        .role(gpui::Role::Group)
                        .aria_label(label.clone())
                        .tooltip(move |_, cx| cx.new(|_| ui::Tooltip(label.clone().into())).into())
                        .gap(units(8.))
                        .text_color(rgb(if live {
                            BRIGHT
                        } else if done {
                            DIM
                        } else {
                            QUIET
                        }))
                        .child(square)
                        .when(show_name, |d| d.child(name)),
                );
            }
        } else {
            workflow = workflow.child(LABEL.apply(mono(small())).child("Open-ended"));
            if self.view.mode == Mode::Normal && width >= 392. {
                workflow = workflow.child(
                    self.bind(
                        Control::button("guide", "Switch to guided", Button::Neutral)
                            .size(ui::KeySize::Small),
                        Intent::Session(c.slug.clone(), crate::session_menu::Operation::Guided),
                        cx,
                    ),
                );
            }
        }
        let provider = self.provider().to_owned();
        let mut controls = row()
            .gap(units(MAIN_GAP))
            .when_else(
                inline,
                |d| d.flex_grow(1.).min_w(units(controls_width)),
                |d| d.flex_none().pl(units(AGENT_MARGIN)).pr(units(14.)),
            )
            .child(workflow)
            .child(
                small()
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .text_right()
                    .id("provider-name")
                    .when(
                        self.typing(&c.terminal)
                            && self
                                .view
                                .current()
                                .is_some_and(|p| p.accepts_input(self.view.mode)),
                        |d| {
                            d.text_color(rgb(TEXT))
                                .font_weight(gpui::FontWeight::MEDIUM)
                        },
                    )
                    .child(provider.clone())
                    .tooltip(move |_, cx| cx.new(|_| ui::Tooltip(provider.clone().into())).into()),
            );
        if let Some(pane) = release_target {
            let target = pane.target.clone();
            let mut release = Control::button(
                format!("release-{target:?}"),
                strings::RELEASE,
                Button::Neutral,
            )
            .size(ui::KeySize::Small);
            if target.id != c.terminal {
                release = release.hint("shell".into());
            }
            controls = controls.child(self.bind(release, Intent::Release(target), cx));
        }
        let (bar, second) = if inline {
            (bar.child(controls).child(documents), None)
        } else {
            (bar.child(documents), Some(controls))
        };
        let mut left = column()
            .flex_none()
            .overflow_hidden()
            .bg(rgb(CHROME))
            .when(self.stacked(), |d| d.h(units(self.agent_height())))
            .when(!self.stacked(), |d| d.w(units(width)))
            .child(if self.stacked() {
                bar
            } else {
                crate::frame::header(bar)
            })
            .children(second);
        if let Some(p) = self.view.panes.iter().find(|p| p.target.id == c.terminal) {
            left = left.child(self.terminal(p, cx));
        } else {
            let info = if self.view.mode == Mode::Normal {
                "No active provider. Use Session Actions to reload the session."
            } else {
                strings::NOT_RUNNING
            };
            left = left.child(div().p_4().child(info));
        }
        left
    }
    pub(crate) fn provider(&self) -> &str {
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
        let mut work = column()
            .flex_1()
            .mt(units(8.))
            .mr(units(WORK_RIGHT))
            .mb(units(if self.viewport().large() { 13. } else { 15. }))
            .rounded(units(RADIUS))
            .bg(rgb(PANEL))
            .shadow(vec![
                gpui::BoxShadow::new(
                    px(0.),
                    px((7. * self.view.scale()).round()),
                    gpui::black().opacity(0.48),
                ),
                gpui::BoxShadow::new(
                    px(0.),
                    px((6. * self.view.scale()).round()),
                    rgb(MENU).into(),
                ),
            ])
            .overflow_hidden()
            .child(self.tabs(cx));
        let room = self.work_width();
        match self.view.selected_kind() {
            "terminal" => {
                if let Some(p) = self.view.panes.iter().find(|p| p.target.id == selected) {
                    work = work.child(self.terminal(p, cx));
                }
            }
            "document" => {
                let mut docs = div().flex().flex_1().min_h_0().min_w_0();
                if let Some(id) = self.workspace.comparison(&self.view) {
                    docs = docs
                        .child(self.document(id, true, cx))
                        .child(div().w(units(1.)).bg(rgb(LINE)));
                }
                work = work.child(docs.child(self.document(
                    selected,
                    self.comparing() || room < 500.,
                    cx,
                )));
            }
            "overview" => work = work.child(self.overview(room < 470., cx)),
            _ => work = work.child(div().p_4().child(strings::UNSUPPORTED)),
        }
        if self.stacked() {
            return column().size_full().child(work).child(self.agent(cx));
        }
        div()
            .flex()
            .size_full()
            .child(self.agent(cx))
            .child(self.divider(Divider::Work, cx))
            .child(work)
    }
}
impl Render for Workbench {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let previous = self.width;
        let old_height = self.height;
        let scale = self.view.scale();
        set_scale(window, scale);
        self.width = f32::from(window.viewport_size().width) / scale;
        self.height = f32::from(window.viewport_size().height) / scale;
        if old_height != self.height
            && let Some(model) = self.editor.switcher()
        {
            model.reveal(&self.view.chrome.sessions);
        }
        self.edges.sample(window, cx.reduce_motion());
        let frame = crate::frame::Frame::read(window, cx);
        #[cfg(target_os = "macos")]
        if window.rem_size() != self.last_rem {
            self.last_rem = window.rem_size();
            window.set_traffic_light_position(gpui::point(
                px(10.),
                px((HEADER * scale / 2. - 7.).round()),
            ));
        }
        if self.width != previous || self.frame != frame {
            self.frame = frame;
            self.reconcile_documents(cx);
        }
        let mut root = ui::surface()
            .id(format!(
                "workbench-{}-{}-{}",
                self.view.epoch, self.view.selection, self.view.chrome.slug
            ))
            .role(gpui::Role::Group)
            .aria_label(strings::TITLE)
            .size_full()
            .bg(rgb(CHROME))
            .overflow_hidden()
            .tab_group()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_key_up(cx.listener(|this, event: &gpui::KeyUpEvent, _, _| {
                if this.held_control.as_deref() == Some(&event.keystroke.key) {
                    this.held_control = None;
                }
            }))
            .on_mouse_move(cx.listener(|this, e: &gpui::MouseMoveEvent, _, cx| {
                if e.pressed_button != Some(MouseButton::Left) {
                    this.panes.end();
                } else if this
                    .panes
                    .drag_to(f32::from(e.position.x) / this.view.scale())
                {
                    this.reconcile_documents(cx);
                    cx.notify();
                }
            }))
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.panes.end()),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if let Editor::Note { field, .. } = &this.editor
                        && !field.dragging
                        && !field.composing()
                        && !this.field_blocked()
                    {
                        let generation = this.editor_generation;
                        // A decision clicked in the same gesture includes the note.
                        cx.spawn(async move |owner, cx| {
                            let _ = owner.update(cx, |this, cx| {
                                if generation == this.editor_generation && !this.field_blocked() {
                                    this.dismiss(cx);
                                }
                            });
                        })
                        .detach();
                    }
                    this.panes.end();
                    this.selecting = None;
                    if let Some(field) = this.editor.field_mut() {
                        field.dragging = false;
                    }
                    this.workspace.end_drag();
                }),
            );
        if cx.has_global::<crate::platform::NativeMenus>() {
            root = self.native_actions(root, cx);
        }
        if self.view.mode == Mode::Normal {
            let title = if self.view.chrome.slug.is_empty() {
                strings::DASHBOARD
            } else {
                self.session_name(&self.view.chrome.slug)
            };
            window.set_window_title(&format!("{title} · Qrouton"));
        }
        if self.form_open() && self.confirm.is_none() {
            let panel = if self.setup.is_some() {
                self.setup_panel(window, cx)
            } else {
                self.assembly_overlay(window, cx)
            };
            return root.child(panel).children(self.frame.edges());
        }
        let mut detail = column().flex_1().overflow_hidden();
        match &self.view.status {
            State::Connecting => detail = detail.p_6().child(strings::CONNECTING),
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
            State::Connected
                if self.view.chrome.slug.is_empty() && self.view.mode == Mode::Normal =>
            {
                detail = detail.child(self.dashboard(window, cx))
            }
            State::Connected if self.view.chrome.slug.is_empty() => {
                detail = detail
                    .bg(rgb(PANEL))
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
                    .child(
                        self.bind(
                            Control::button("dashboard-switch", "Switch session", Button::Primary)
                                .size(ui::KeySize::Large),
                            Intent::Switch,
                            cx,
                        ),
                    )
            }
            State::Connected => detail = detail.child(self.session(cx)),
        }
        if self.separate_frame() {
            root = root.child(crate::frame::header(
                row()
                    .h(units(38.))
                    .px_3()
                    .flex_none()
                    .children(self.frame_buttons(true, cx))
                    .child(div().flex_1())
                    .children(self.frame_buttons(false, cx)),
            ));
        } else if self.view.chrome.slug.is_empty() || !matches!(self.view.status, State::Connected)
        {
            detail = column()
                .flex_1()
                .child(crate::frame::header(
                    row()
                        .flex_none()
                        .h(units(HEADER))
                        .pr_3()
                        .justify_end()
                        .children(self.frame_buttons(false, cx)),
                ))
                .child(detail);
        }
        root = root.child(
            div()
                .flex()
                .flex_1()
                .min_h_0()
                .child(self.rail(self.viewport().resizable_rail(), cx))
                .child(detail),
        );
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
                    .id("workbench-notice")
                    .debug_selector(|| "workbench-notice".to_string())
                    .role(gpui::Role::Alert)
                    .aria_label(text.clone())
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
        root.children(self.frame.edges())
            .children(self.expanded_diagram(cx))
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
        if let Some(field) = self.editor.field() {
            return Some(field.range_text(range, actual));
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
        if let Some(field) = self.editor.field() {
            return Some(field.selected_range());
        }
        let end = self.composition.marked.encode_utf16().count();
        Some(UTF16Selection {
            range: end..end,
            reversed: false,
        })
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        if let Some(field) = self.editor.field() {
            return field.marked_range();
        }
        (!self.composition.marked.is_empty())
            .then(|| 0..self.composition.marked.encode_utf16().count())
    }
    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.discarded_preedit = false;
        if let Some(field) = self.editable_field() {
            field.unmark();
            self.note_changed();
        }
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
        if let Some(field) = self.editable_field() {
            field.insert(range, text, false, None);
            self.changed(cx);
            return;
        }
        if let Some(target) = self.input_target()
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
        if let Some(field) = self.editable_field() {
            field.insert(range, text, true, selection);
            self.changed(cx);
            return;
        }
        if let Some(target) = self.input_target() {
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
        if let Some(field) = self.editor.field() {
            field.bounds(range)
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
        self.editor.field().map(|field| field.index(p))
    }
    fn set_selected_text_range(
        &mut self,
        range: Range<usize>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(field) = self.editable_field() {
            field.select_range(range);
            cx.notify();
        }
    }
}
