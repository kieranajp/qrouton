use crate::{
    assembly::FAILED,
    commands::{Copied, Intent, Layer, Popup},
    document::{self, DocumentPane, Editing, Edits},
    field::Editor,
    full_screen::{FullScreen, Viewer},
    gallery::{self, Gallery},
    grid::Grids,
    input::{Composition, Mouse},
    machines::Leave,
    overview::{self, Panel},
    pane::{Controls, Draws, LinkTargets, Sink, Stamp},
    session::{Action, Choice, ChoiceResult, Commands, Mode, State, View},
    session_menu::Operation,
    strings,
    terminal::Target,
    theme::*,
    ui::{self, Button, Control, Tip as _},
};
use gpui::{
    Animation, AnimationExt, Bounds, ClipboardItem, Context, CursorStyle, Div, EntityInputHandler,
    FocusHandle, MouseButton, Pixels, Point, ScrollHandle, UTF16Selection, Window, div, prelude::*,
    px, rgb,
};
use std::{ops::Range, sync::Arc};
use tokio::sync::watch;

mod away;
mod layout;
mod lost;
use crate::forms::Behind;
pub(crate) use layout::Divider;
use layout::{COMPARISON, DIVIDER, Preferences, Viewport, WORK_RIGHT};

/// The pane that takes keys instead of the active terminal.
#[derive(Clone, Default, PartialEq)]
pub(crate) enum Keyboard {
    #[default]
    None,
    Gallery,
    Slides,
    Document(String),
    /// A document left the screen while someone was writing in it. Keys go nowhere until they
    /// choose where to type.
    Interrupted,
}

/// The note that was open when a new view arrived.
struct OpenNote {
    source: std::rc::Rc<document::Source>,
    drafted: bool,
    conflicted: bool,
    /// The new version is the one this window saved.
    own: bool,
}

impl Keyboard {
    pub fn document(&self) -> Option<&str> {
        match self {
            Self::Document(id) => Some(id),
            _ => None,
        }
    }
}

pub(crate) struct Pending {
    slug: String,
    delay: Option<gpui::Task<()>>,
}

#[derive(Default, Debug, Clone, Copy)]
pub struct DrawCounts {
    pub root: usize,
    pub rail: usize,
    pub reader: usize,
    pub overview: usize,
    pub gallery: usize,
    pub slides: usize,
    pub terminals: usize,
}

pub struct Workbench {
    pub(crate) draws: Draws,
    pub(crate) assembly: crate::assembly::Assembly,
    pub(crate) reports: crate::bug_report::Reports,
    pub(crate) form_origin: Option<crate::forms::Origin>,
    pub(crate) dash: crate::dashboard::Motion,
    pub(crate) setup: Option<gpui::Entity<crate::setup::Setup>>,
    pub(crate) settings: Option<gpui::WindowHandle<crate::settings::Settings>>,
    pub(crate) ticket: Option<String>,
    /// This window finished the tour, and has yet to open New session.
    pub(crate) first_session: bool,
    pub(crate) todo_session: Option<String>,
    #[cfg(target_os = "macos")]
    last_rem: Pixels,
    pub(crate) frame: crate::frame::Frame,
    pub(crate) rail: gpui::Entity<crate::switcher::Rail>,
    pub(crate) view: View,
    last: Option<Arc<View>>,
    pub(crate) commands: Commands,
    pub(crate) focus: FocusHandle,
    pub(crate) navigating: bool,
    pub(crate) held_control: Option<String>,
    pub(crate) held_key: crate::held::HeldKey,
    pub(crate) grids: Grids,
    pub(crate) composition: Composition,
    pub(crate) discarded_preedit: bool,
    panes: Preferences,
    pub(crate) warning: Option<String>,
    pub(crate) width: f32,
    pub(crate) height: f32,
    pub(crate) answers: crate::answers::Sheets,
    pub(crate) links: Arc<LinkTargets>,
    pub(crate) reader: gpui::Entity<DocumentPane>,
    pub(crate) gallery: gpui::Entity<Gallery>,
    pub(crate) slides: gpui::Entity<crate::slides::Slides>,
    pub(crate) keyboard: Keyboard,
    /// What had the keyboard and the focus before the last press on a document's text.
    pub(crate) before_press: Option<(Keyboard, Option<FocusHandle>)>,
    /// The document has the keyboard because of a note, so losing it must not reach a terminal.
    pub(crate) writing: bool,
    /// The document kept beside whichever one is selected.
    pub(crate) companion: Option<String>,
    wide: bool,
    pub(crate) full_screen: FullScreen,
    pub(crate) editor: Editor,
    pub(crate) editor_generation: u64,
    pub(crate) confirm: Option<crate::tabs::Confirmation>,
    pub(crate) copied: Option<(Copied, gpui::Task<()>)>,
    forward: Option<(String, gpui::Task<()>)>,
    pub(crate) popup: Option<Popup>,
    pub(crate) switching: Option<Pending>,
    pub(crate) recent_sessions: Vec<String>,
    pub(crate) menu_scroll: ScrollHandle,
    pub(crate) menu_focus: ui::MenuFocus,
    pub(crate) menu_origin: Option<FocusHandle>,
    pub(crate) docs_key: ui::MenuKey,
    pub(crate) title_key: ui::MenuKey,
    pub(crate) app_key: ui::MenuKey,
    pub(crate) host_key: ui::MenuKey,
    pub(crate) more_key: ui::MenuKey,
    pub(crate) update_key: ui::MenuKey,
    pub(crate) offer: crate::restart::Offer,
    pub(crate) strip_scroll: ScrollHandle,
    pub(crate) menu_search: Option<(gpui::Entity<ui::Input>, gpui::Subscription)>,
    pub(crate) menu_query: String,
    pub(crate) menu_point: Option<Point<Pixels>>,
    pub(crate) overview: gpui::Entity<Panel>,
    pub(crate) strip: crate::tabs::Strip,
    pub(crate) chimes: crate::capabilities::Chimes,
    #[cfg(test)]
    pub(crate) sounds: Vec<crate::capabilities::Sound>,
    #[cfg(test)]
    pub(crate) asked: Vec<(String, crate::session_menu::Operation)>,
    pub(crate) swapping: crate::machines::Swapping,
    pub(crate) lost: lost::Lost,
}

impl Workbench {
    pub fn draw_counts(&self) -> DrawCounts {
        self.draws.get()
    }
    pub(crate) fn count_draw(&self, count: impl FnOnce(&mut DrawCounts)) {
        self.draws.count(count);
    }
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
                            this.sound_chimes(window);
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
        cx.on_focus_lost(window, |this, window, cx| {
            let dialog = this.confirm.as_ref().map(|dialog| &dialog.keep);
            dialog.unwrap_or(&this.focus).focus(window, cx);
            this.navigating = false;
            // GPUI schedules no frame here, and ignores a notify made while it draws.
            let workbench = cx.entity_id();
            cx.defer(move |cx| cx.notify(workbench));
        })
        .detach();
        cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                this.panes.end();
                this.held_key.forget();
                this.rail
                    .update(cx, |rail, cx| rail.cancel_drag(window, cx));
            }
            if !window.is_window_active() && !this.field_blocked() {
                this.blur_note(cx);
                cx.notify();
            }
        })
        .detach();
        cx.observe_window_bounds(window, Self::settle_full_screen)
            .detach();
        focus.focus(window, cx);
        let view = updates.borrow_and_update().clone();
        cx.spawn_in(window, async move |this, cx| {
            while updates.changed().await.is_ok() {
                let next = updates.borrow_and_update().clone();
                let received = this.update_in(cx, |this, window, cx| {
                    this.receive(next, cx);
                    this.sound_chimes(window);
                });
                if received.is_err() {
                    break;
                }
            }
        })
        .detach();
        cx.observe_self(|this, cx| this.push(false, cx)).detach();
        let draws = Draws::default();
        let gallery = cx.new(|cx| Gallery::new(draws.clone(), cx));
        cx.subscribe_in(&gallery, window, |this, _, event, window, cx| {
            this.on_pane(event, window, cx)
        })
        .detach();
        let slides = cx.new(|cx| crate::slides::Slides::new(draws.clone(), cx));
        cx.subscribe_in(&slides, window, |this, _, event, window, cx| {
            this.on_slides(event, window, cx)
        })
        .detach();
        let register = crate::text_input::register(focus.clone(), cx);
        let reader = cx.new(|cx| DocumentPane::new(draws.clone(), register, cx));
        cx.subscribe_in(&reader, window, |this, _, event, window, cx| {
            this.on_pane(event, window, cx)
        })
        .detach();
        let overview = cx.new(|cx| Panel::new(draws.clone(), cx));
        cx.subscribe_in(&overview, window, |this, _, event, window, cx| {
            this.on_pane(event, window, cx)
        })
        .detach();
        let mut this = Self {
            #[cfg(target_os = "macos")]
            last_rem: px(0.),
            assembly: Default::default(),
            reports: Default::default(),
            form_origin: None,
            dash: Default::default(),
            setup: None,
            settings: None,
            ticket: None,
            first_session: false,
            todo_session: None,
            frame: Default::default(),
            draws,
            rail: crate::switcher::Rail::new(cx),
            view: View::default(),
            last: None,
            commands,
            focus,
            navigating: false,
            held_control: None,
            held_key: Default::default(),
            grids: Default::default(),
            composition: Composition::default(),
            discarded_preedit: false,
            panes: Preferences::default(),
            warning: None,
            width: 1120.,
            height: 680.,
            answers: Default::default(),
            links: Default::default(),
            reader,
            gallery,
            slides,
            keyboard: Default::default(),
            before_press: None,
            writing: false,
            companion: None,
            wide: false,
            full_screen: Default::default(),
            editor: Editor::Closed,
            editor_generation: 0,
            confirm: None,
            copied: None,
            forward: None,
            popup: None,
            switching: None,
            recent_sessions: Vec::new(),
            menu_scroll: Default::default(),
            menu_focus: Default::default(),
            menu_origin: None,
            docs_key: Default::default(),
            title_key: Default::default(),
            app_key: Default::default(),
            host_key: Default::default(),
            more_key: Default::default(),
            update_key: Default::default(),
            offer: crate::restart::Offer::new(0, cx),
            strip_scroll: Default::default(),
            menu_search: None,
            menu_query: String::new(),
            menu_point: None,
            overview,
            strip: Default::default(),
            chimes: Default::default(),
            #[cfg(test)]
            sounds: Vec::new(),
            #[cfg(test)]
            asked: Vec::new(),
            swapping: Default::default(),
            lost: Default::default(),
        };
        this.watch_machines(window, cx);
        this.receive(view, cx);
        this.push(false, cx);
        this
    }
    pub(crate) fn allow_close(
        &mut self,
        quit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.may_leave(if quit { Leave::Quit } else { Leave::Close }, window, cx)
    }
    pub(crate) fn receive(&mut self, next: Arc<View>, cx: &mut Context<Self>) {
        if !self.view.accepts(&next) {
            return;
        }
        if self
            .last
            .as_ref()
            .is_some_and(|last| Arc::ptr_eq(last, &next))
        {
            if self.switching.is_none() {
                self.grids.wake(cx);
            }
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
        self.accept(next, connected, cx);
    }
    fn accept(&mut self, next: Arc<View>, connected: bool, cx: &mut Context<Self>) {
        let latest = next.clone();
        // What the window showed stays under the card, with nothing to type into.
        self.lost.reached |= connected;
        let lost = !connected && next.machine.host().is_some() && self.lost.reached;
        let mut next = next;
        if lost && next.panes.is_empty() {
            Arc::make_mut(&mut next).panes = self.view.panes.clone();
        }
        let switched = self.view.chrome.slug != next.chrome.slug;
        if switched && let Some(origin) = &mut self.form_origin {
            origin.control = None;
        }
        if switched && connected {
            let old = &self.view.chrome.slug;
            if !old.is_empty() {
                self.recent_sessions.retain(|slug| slug != old);
                self.recent_sessions.push(old.clone());
            }
        }
        let reset = !lost
            && (switched
                || self.view.epoch != next.epoch
                || matches!(next.status, State::Error(_)));
        if matches!(
            self.popup,
            Some(
                Popup::Identity(_)
                    | Popup::Docs(_)
                    | Popup::More
                    | Popup::Tab(_)
                    | Popup::Link(..)
                    | Popup::Image(..)
                    | Popup::Host
            )
        ) && (!connected || self.view.selection != next.selection)
        {
            self.popup = None;
        }
        if matches!(self.popup, Some(Popup::Update)) && next.update_command().is_none() {
            self.popup = None;
        }
        if matches!(self.popup, Some(Popup::Restart)) && !next.restart_waits() {
            self.popup = None;
        }
        if self.view.restart_waits() != next.restart_waits() {
            crate::platform::offer_restart(next.restart_waits(), cx);
        }
        if let Some(Popup::Docs(child)) = &mut self.popup
            && child.as_ref().is_some_and(|child| {
                !next.chrome.repository_documents.iter().any(|r| {
                    crate::commands::SubmenuKind::Repository(
                        crate::documents::repository_key(&next.chrome.repository_documents, r)
                            .into(),
                    ) == child.kind
                        && !r.documents.is_empty()
                })
            })
        {
            *child = None;
        }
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
        self.rail.update(cx, |rail, _| {
            rail.reconcile(&self.view, &next, switched && connected, rows_changed)
        });
        self.overview
            .update(cx, |pane, cx| pane.reconcile(&self.view, &next, reset, cx));
        self.reconcile_gallery(&next, cx);
        self.reconcile_slides(&next, cx);
        if changed || reset {
            self.reader
                .update(cx, |pane, _| pane.workspace.cancel_advance());
        }
        let writing = self.writing && self.keyboard.document().is_some();
        self.interrupt_note(&next, reset || changed, cx);
        let note = self.open_note(&next, cx);
        if let Some(Popup::Header { id, .. }) = &self.popup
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
        if !lost {
            self.grids.sync(&next, reset, cx);
        }
        let focus_changed = self.view.terminal_focus != next.terminal_focus;
        self.view = next.as_ref().clone();
        let links = LinkTargets::new(&self.view);
        if *self.links != links {
            self.links = Arc::new(links);
        }
        self.overview.update(cx, |pane, cx| {
            pane.sync(&self.view, self.provider(), &self.links, cx)
        });
        self.last = Some(latest);
        self.reconcile_session(reset, connected, changed, focus_changed, note, cx);
        if writing && self.keyboard == Keyboard::None {
            self.keyboard = Keyboard::Interrupted;
        }
    }

    /// Closes an open note whose document is leaving the screen, and keeps its text as a draft.
    fn interrupt_note(&mut self, next: &View, leaving: bool, cx: &mut Context<Self>) {
        let Editor::Note { document, key, .. } = &self.editor else {
            return;
        };
        let Some(old) = self.view.documents.get(document) else {
            return;
        };
        let same = |d: &Arc<qrouton_rpc::v1::Document>| d.source == old.source;
        if !leaving
            && next.instance == self.view.instance
            && next.documents.get(document).is_some_and(same)
        {
            return;
        }
        if let Some(edits) = self
            .answers
            .get_mut(&(self.view.chrome.slug.clone(), old.source.clone()))
            && edits.drafts.contains_key(key)
        {
            Arc::make_mut(edits).abandon(key);
        }
        self.replace_editor(Editor::Closed, cx);
    }

    fn open_note(&self, next: &View, cx: &gpui::App) -> Option<OpenNote> {
        let Editor::Note { document, key, .. } = &self.editor else {
            return None;
        };
        let source = self.reader.read(cx).workspace.source(document)?;
        let edits = self.edits(&source.doc);
        Some(OpenNote {
            drafted: edits.is_some_and(|e| e.drafts.contains_key(key)),
            conflicted: edits.is_some_and(|e| {
                e.conflicted(&self.view.instance, &source.doc, &source.artifact, key)
            }),
            own: next
                .documents
                .get(document)
                .is_some_and(|d| edits.is_some_and(|e| e.matches_save(&next.instance, d))),
            source,
        })
    }

    /// Keeps an open note in place while its own item is unchanged. If the item changed or went,
    /// what was typed stays open as a conflict, and a note nobody typed in closes.
    fn keep_note(&mut self, before: OpenNote, cx: &mut Context<Self>) {
        let Editor::Note {
            document,
            key,
            typed,
            ..
        } = &self.editor
        else {
            return;
        };
        let workspace = &self.reader.read(cx).workspace;
        let Some(source) = workspace.source(document) else {
            return self.replace_editor(Editor::Closed, cx);
        };
        let now = source.artifact.items.iter().position(|i| i.key == *key);
        let item = now.map(|n| &source.artifact.items[n]);
        let conflicted = self.edits(&source.doc).is_some_and(|edits| {
            edits.conflicted(&self.view.instance, &source.doc, &source.artifact, key)
        });
        let unchanged = if before.drafted || before.own {
            !conflicted && item.is_some()
        } else {
            source.doc.hash == before.source.doc.hash
                || item
                    .zip(before.source.artifact.item(key))
                    .is_some_and(|(new, old)| new.same(old))
        };
        if unchanged {
            if !workspace.note_visible(document, key) {
                let (document, key, n) = (document.clone(), key.clone(), now.unwrap());
                let shown = self.reader.update(cx, |pane, cx| {
                    pane.change(cx, |ws| ws.turn(&document, n));
                    pane.workspace.note_visible(&document, &key)
                });
                if !shown {
                    self.dismiss(cx);
                }
            }
        } else if conflicted && *typed {
            if !before.conflicted
                && let Some(field) = self.editor.field_mut()
                && field.composing()
            {
                field.cancel_composition();
                self.discarded_preedit = true;
            }
        } else {
            self.replace_editor(Editor::Closed, cx);
        }
    }

    /// Lets keys reach the terminal again after a note was interrupted.
    pub(crate) fn resume_typing(&mut self) {
        self.writing = false;
        if self.keyboard == Keyboard::Interrupted {
            self.keyboard = Keyboard::None;
        }
    }
    fn reconcile_session(
        &mut self,
        reset: bool,
        connected: bool,
        changed: bool,
        focus_changed: bool,
        note: Option<OpenNote>,
        cx: &mut Context<Self>,
    ) {
        if let Some(target) = self.composition.target.as_mut() {
            if let Some(pane) = self
                .view
                .current()
                .filter(|pane| !reset && !focus_changed && pane.accepts_source(target))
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
            self.warning = None;
            self.leave_document(cx);
            self.reader.update(cx, |pane, cx| pane.reset(cx));
            self.companion = None;
            self.wide = false;
            self.copied = None;
            self.forward = None;
            self.switching = None;
        } else if connected && let Some(pending) = self.switching.take() {
            match (&self.view.choice, &mut self.editor) {
                (Some(ChoiceResult::Rejected(reason)), Editor::Switcher { model, .. }) => {
                    model.fail(pending.slug, reason.clone());
                }
                (Some(ChoiceResult::Rejected(reason)), _) => {
                    let name = self.session_name(&pending.slug);
                    let warning = format!("Couldn’t open {name}. {reason}");
                    self.dismiss(cx);
                    self.warning = Some(warning);
                }
                _ => self.dismiss(cx),
            }
        }
        if self
            .confirm
            .as_ref()
            .is_some_and(|confirm| changed && !confirm.moves() || !confirm.valid(self, cx))
        {
            self.drop_confirm(cx);
        }
        self.settle_clean_up(cx);
        if let Some(Popup::Session(slug, _)) = &self.popup
            && !self
                .view
                .chrome
                .sessions
                .iter()
                .any(|row| row.slug == *slug)
        {
            self.popup = None;
        }
        let open = |id: &String| self.view.surfaces.tabs.iter().any(|t| &t.id == id);
        if let Some(Popup::Tab(id)) = &self.popup
            && !open(id)
        {
            self.popup = None;
        }
        if self
            .companion
            .as_ref()
            .is_some_and(|id| !self.view.document_tab(id))
        {
            self.companion = None;
        }
        self.reader.update(cx, |pane, cx| {
            pane.sync(&self.view, self.companion.as_deref(), &self.links, cx)
        });
        self.sync_answers(cx);
        if let Some(note) = note {
            self.keep_note(note, cx);
        }
        self.watch_loss(cx);
        self.settle_restart();
        self.start_setup(cx);
        self.report_sync(cx);
        if self.setup.is_none() && connected {
            self.offer_ticket(cx);
            self.assembly_sync(cx);
            self.open_first_session(cx);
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
        let requests = self
            .reader
            .update(cx, |pane, cx| pane.sync_diagrams(&self.view, cx));
        for (id, hash) in requests {
            self.commands.send(&self.view, Action::Draw(id, hash));
        }
        self.request_slide_diagrams(cx);
        self.reconcile_documents(cx);
        cx.notify();
    }

    pub(crate) fn controls(&self, sink: Sink) -> Controls {
        Controls {
            stamp: Stamp::new(&self.view),
            editor: None,
            top: self.layer() == Layer::Workbench,
            switching: self.switching.is_some(),
            scale: self.view.scale(),
            sink,
        }
    }
    fn push(&self, drawing: bool, cx: &mut Context<Self>) {
        let inputs = gallery::Inputs {
            menu: match self.popup {
                Some(Popup::Gallery(_, index)) => Some(index),
                _ => None,
            },
            controls: self.controls(self.gallery.read(cx).sink()),
            width: self.work_width(),
            full: self.full_screen.shows(Viewer::Gallery),
        };
        self.gallery
            .update(cx, |gallery, cx| gallery.accept(inputs, drawing, cx));
        self.push_slides(drawing, cx);
        let editing = match &self.editor {
            Editor::Find { field, document } => Some((field, document, None)),
            Editor::Note {
                field,
                document,
                key,
                ..
            } => Some((field, document, Some(key.clone()))),
            Editor::Closed | Editor::Switcher { .. } => None,
        };
        let selected = self.view.selected_tab();
        let inputs = document::Inputs {
            controls: Controls {
                editor: Some(self.editor_generation),
                ..self.controls(self.reader.read(cx).sink())
            },
            width: self.work_width(),
            selected: selected.map(str::to_owned),
            companion: self.companion.clone(),
            comparing: self.comparing(),
            copied: self.copied.as_ref().map(|(copied, _)| copied.clone()),
            editing: editing.map(|(input, document, note)| Editing {
                document: document.clone(),
                note,
                field: input.field.drawn(),
                blocked: self.field_blocked(),
            }),
            edits: selected
                .and_then(|id| self.shared_edits(id, cx))
                .cloned()
                .map(Edits),
            target: self.view.send_target().cloned(),
        };
        self.reader
            .update(cx, |reader, cx| reader.accept(inputs, drawing, cx));
        let inputs = overview::Inputs {
            controls: self.controls(self.overview.read(cx).sink()),
            width: self.work_width(),
            copied: self.copied.as_ref().map(|(copied, _)| copied.clone()),
            on_screen: !self.touring(cx)
                && matches!(self.view.status, State::Connected)
                && !self.view.chrome.slug.is_empty()
                && self.view.selected_kind() == "overview",
        };
        self.overview
            .update(cx, |pane, cx| pane.accept(inputs, drawing, cx));
    }

    fn reconcile_gallery(&mut self, next: &View, cx: &mut Context<Self>) {
        let replaced = self
            .gallery
            .update(cx, |gallery, cx| gallery.reconcile(&self.view, next, cx));
        if replaced {
            if self.full_screen.shows(Viewer::Gallery) {
                self.close_viewer();
            }
            if self.keyboard == Keyboard::Gallery {
                self.keyboard = Keyboard::None;
            }
        }
        let live = self.gallery.read(cx).generation();
        if matches!(self.popup, Some(Popup::Gallery(stamp, _)) if stamp != live) {
            self.popup = None
        }
    }

    pub(crate) fn visible_document(&self, id: &str) -> bool {
        self.view.document_tab(id)
            && self.view.documents.get(id).is_some_and(|doc| !doc.deck)
            && (self.view.selected_tab() == Some(id) || self.comparison() == Some(id))
    }
    fn comparison_requested(&self) -> bool {
        self.companion.as_deref().is_some_and(|id| {
            self.view.selected_tab().is_some_and(|current| {
                id != current
                    && self.view.document_tab(current)
                    && self.view.documents.contains_key(current)
            })
        })
    }
    pub(crate) fn comparison(&self) -> Option<&str> {
        self.companion
            .as_deref()
            .filter(|_| self.wide && self.comparison_requested())
    }
    pub(crate) fn comparing(&self) -> bool {
        self.comparison().is_some()
    }
    pub fn compare(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.visible_document(id) {
            self.companion = (self.companion.as_deref() != Some(id)).then(|| id.to_owned());
            self.reconcile_documents(cx);
            cx.notify();
        }
    }
    /// Takes the keyboard from a document and leaves it with a gallery.
    pub(crate) fn leave_document(&mut self, cx: &mut Context<Self>) {
        if self.keyboard.document().is_some() {
            self.keyboard = Keyboard::None;
        }
        self.reader.update(cx, |pane, _| pane.workspace.end_drag());
    }

    pub(crate) fn reconcile_documents(&mut self, cx: &mut Context<Self>) {
        self.panes.reconcile(self.viewport());
        let width = self.work_width();
        if let Some(Popup::Link(page, ..) | Popup::Image(page, _)) = &self.popup
            && !self.shows_page(page, cx)
        {
            self.popup = None;
        }
        self.wide = width >= COMPARISON;
        if self
            .keyboard
            .document()
            .is_some_and(|id| !self.visible_document(id))
        {
            self.leave_document(cx);
        }
        if let Some(Popup::Header { id, split }) = &self.popup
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
    pub(crate) fn form_space(&self) -> crate::forms::Space {
        let viewport = self.viewport();
        let left = self.panes.layout(viewport).rail;
        crate::forms::Space {
            width: self.width,
            height: self.height,
            left,
            right: left + viewport.room(left),
        }
    }
    pub(crate) fn field_blocked(&self) -> bool {
        self.form_open()
            || self.confirm.is_some()
            || self.switching.is_some()
            || self.restarting()
            || self.popup.is_some()
            || self.navigating
    }
    pub(crate) fn editable_field(&mut self) -> Option<&mut crate::text_input::Input> {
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
            self.reader
                .update(cx, |pane, _| pane.workspace.cancel_advance());
        }
        self.blur_note(cx);
        self.replace_editor(editor, cx);
    }
    fn replace_editor(&mut self, editor: Editor, cx: &mut Context<Self>) {
        self.popup = None;
        if !self.confirm.as_ref().is_some_and(|dialog| dialog.moves()) {
            self.drop_confirm(cx);
        }
        if let Some(id) = self.editor.finding() {
            self.reader
                .update(cx, |pane, cx| pane.change(cx, |ws| ws.end_find(id)));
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
        self.resume_typing();
        if self.view.chrome.slug == slug {
            self.dismiss(cx);
            return;
        }
        if let Editor::Switcher { model, .. } = &mut self.editor {
            model.retry();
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
    pub(crate) fn session_name<'a>(&'a self, slug: &'a str) -> &'a str {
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
    pub(crate) fn report(&mut self, target: Target, report: Mouse, cx: &mut Context<Self>) -> bool {
        let motion = report.motion;
        let sent = matches!(self.view.status, State::Connected)
            && self
                .commands
                .send(&self.view, Action::Mouse(target, report));
        let warning = (!sent).then(|| strings::QUEUE_FULL.into());
        if !motion && self.warning != warning {
            self.warning = warning;
            cx.notify();
        }
        sent
    }
    // The platform can lose a release that happens outside the window.
    pub(crate) fn release_missed(&mut self, e: &gpui::MouseMoveEvent, cx: &mut Context<Self>) {
        if e.pressed_button.is_none() && self.grids.pressed(cx) {
            self.release_grids(None, e.position, e.modifiers, cx);
        }
    }
    fn button_up(&mut self, e: &gpui::MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.release_grids(Some(e.button), e.position, e.modifiers, cx);
    }
    pub(crate) fn release_grids(
        &mut self,
        up: Option<MouseButton>,
        position: Point<Pixels>,
        modifiers: gpui::Modifiers,
        cx: &mut Context<Self>,
    ) {
        if let Some((target, report)) = self.grids.release(up, position, modifiers, cx) {
            self.report(target, report, cx);
        }
    }
    pub(crate) fn large(&self) -> bool {
        self.viewport().large()
    }
    pub(crate) fn resizable_rail(&self) -> bool {
        self.viewport().resizable_rail()
    }
    fn viewport(&self) -> Viewport {
        Viewport {
            width: self.width,
            native_inset: if cfg!(target_os = "macos") {
                self.frame.left_width(self.view.scale())
            } else {
                0.
            },
            comparison: self.comparison_requested(),
        }
    }
    #[cfg(test)]
    pub(crate) fn collapse_rail(&mut self) {
        self.panes.collapse();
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
    pub(crate) fn activate(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss(cx);
        self.leave_document(cx);
        self.resume_typing();
        self.keyboard = Keyboard::None;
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
            && !self.restarting()
            && self.view.active == id
            && self.keyboard == Keyboard::None
            && !self.searching()
            && self.confirm.is_none()
            && self.popup.is_none()
    }
    pub(crate) fn title_margin(&self) -> f32 {
        if self.viewport().large() {
            22.
        } else {
            AGENT_MARGIN
        }
    }
    fn agent(&self, cx: &mut Context<Self>) -> Div {
        let c = &self.view.chrome;
        let width = self.agent_width();
        let title = c
            .sessions
            .iter()
            .zip(self.rail.read(cx).rows.iter())
            .find(|(s, _)| s.slug == c.slug)
            .map(|(_, row)| row.name.clone())
            .unwrap_or_else(|| c.slug.clone().into());
        let controls_width = if c.mode == "RPI" { 320. } else { 170. };
        let open_ended = !matches!(c.mode.as_str(), "" | "RPI");
        let failed = (c.guided.as_ref())
            .filter(|switch| open_ended && switch.phase == FAILED)
            .map(|switch| switch.error.clone());
        let named = if self.view.machine.host().is_some() {
            190.
        } else {
            0.
        };
        let inline = !open_ended && width >= controls_width + 330. + named;
        let bar = row()
            .flex_none()
            .h(units(self.agent_header()))
            .pl(units(self.title_margin()))
            .pr(units(14.))
            .gap(units(MAIN_GAP))
            .justify_between()
            .child(
                row().min_w_0().gap(units(MAIN_GAP)).child(mark()).child(
                    self.bind(
                        Control::title("title", "Session actions", title)
                            .latched(matches!(self.popup, Some(Popup::Identity(_))))
                            .menu_key(&self.title_key),
                        Intent::Identity,
                        cx,
                    ),
                ),
            );
        let compact = !self.viewport().resizable_rail() || width < 440.;
        let machine = self.host_menu(compact, cx);
        let documents = self.bind(
            Control::dropdown("documents", "Documents", c.documents.len(), compact)
                .latched(matches!(self.popup, Some(Popup::Docs(_))))
                .menu_key(&self.docs_key),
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
                let show_name = width >= 240. || Some(i) == last.or(Some(0));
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
                        .tip(label)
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
            let step = match c.guided.as_ref().map_or("", |switch| &switch.phase) {
                "" | FAILED => "Open-ended",
                "writing" => strings::WRITING_SUMMARY,
                _ => strings::SWITCHING,
            };
            workflow = workflow.child(LABEL.apply(mono(small())).child(step));
            let key = match step {
                strings::SWITCHING => None,
                strings::WRITING_SUMMARY => {
                    Some(("stop-switch", strings::CANCEL, Operation::StopSwitch))
                }
                _ if failed.is_some() => None,
                _ => Some(("guide", strings::SWITCH_GUIDED, Operation::Guided)),
            };
            if let Some((id, label, operation)) = key.filter(|_| self.view.mode == Mode::Normal) {
                workflow = workflow.child(self.switch_key(id, label, operation, cx));
            }
        }
        let provider = self.provider().to_owned();
        let controls = row()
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
                            && self.view.current().is_some_and(|p| p.accepts_input()),
                        |d| {
                            d.text_color(rgb(TEXT))
                                .font_weight(gpui::FontWeight::MEDIUM)
                        },
                    )
                    .child(provider.clone())
                    .tip(provider),
            );
        let (bar, second) = if inline {
            (bar.child(controls).children(machine).child(documents), None)
        } else {
            (
                bar.child(div().flex_1()).children(machine).child(documents),
                Some(controls),
            )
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
            .children(second)
            .children(failed.map(|why| {
                row()
                    .flex_none()
                    .debug_selector(|| "switch-failed".to_owned())
                    .pl(units(AGENT_MARGIN))
                    .pr(units(14.))
                    .pt(units(6.))
                    .pb(units(10.))
                    .gap(units(18.))
                    .child(
                        small()
                            .id("switch-failure")
                            .role(gpui::Role::Status)
                            .aria_label(why.clone())
                            .min_w_0()
                            .flex_1()
                            .line_clamp(3)
                            .text_color(rgb(GOLD))
                            .tip(why.clone())
                            .child(why),
                    )
                    .child(self.switch_key(
                        "switch-again",
                        strings::TRY_AGAIN,
                        Operation::Guided,
                        cx,
                    ))
            }))
            .children(self.report_label().map(|label| {
                let key = Control::button("review-bug-report", label.to_owned(), Button::Neutral)
                    .size(ui::KeySize::Small);
                row()
                    .flex_none()
                    .debug_selector(|| "bug-report-row".to_owned())
                    .pl(units(AGENT_MARGIN))
                    .pr(units(14.))
                    .pt(units(6.))
                    .pb(units(10.))
                    .child(self.bind(key, Intent::ReviewReport, cx))
            }));
        if let Some(grid) = self.grids.get(&c.terminal, cx) {
            left = left.child(grid);
        } else {
            let info = if self.view.mode == Mode::Normal {
                "No active provider. Use Session Actions to reload the session."
            } else {
                "No active provider."
            };
            left = left.child(div().p_4().child(info));
        }
        left
    }
    fn switch_key(
        &self,
        id: &'static str,
        label: &'static str,
        operation: Operation,
        cx: &mut Context<Self>,
    ) -> ui::Action {
        self.bind(
            Control::button(id, label, Button::Neutral).size(ui::KeySize::Small),
            Intent::Session(self.view.chrome.slug.clone(), operation),
            cx,
        )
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
    fn session(&mut self, window: &Window, cx: &mut Context<Self>) -> Div {
        let selected = self.view.selected_tab().unwrap_or_default();
        let mut work = column()
            .flex_1()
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
        match self.view.selected_kind() {
            "terminal" => {
                work = work.children(self.grids.get(selected, cx));
            }
            "document" if self.view.gallery_tab() => {
                work = work.child(layout::fill(&self.gallery, window));
            }
            "document" if self.view.deck_doc().is_some() => {
                work = work.child(layout::fill(&self.slides, window));
            }
            "document" => {
                work = work.child(layout::fill(&self.reader, window));
            }
            "overview" => {
                work = work.child(layout::fill(&self.overview, window));
            }
            _ => work = work.child(div().p_4().child(strings::UNSUPPORTED)),
        }
        work = work.children(self.forward_notice());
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
        self.count_draw(|counts| counts.root += 1);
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
        let width = self.work_width();
        let tab_width = if self.separate_frame() {
            width
        } else {
            width
                - self.frame.right_width()
                - if self.frame.right_width() > 0. {
                    TAB_CONTROL_GAP - PAD
                } else {
                    0.
                }
        };
        self.layout_strip(tab_width, window);
        if matches!(self.popup, Some(Popup::More)) && self.strip.hidden(&self.view) == 0
            || matches!(self.popup, Some(Popup::Docs(_))) && self.document_count() == 0
        {
            self.close_popup(window, cx);
        }
        if !matches!(self.popup, Some(Popup::More | Popup::Docs(_))) {
            self.menu_search = None;
            self.menu_query.clear();
        }
        let id = if self.presenting() {
            // The window behind a talk can change between a press and its release.
            "workbench-presenting".into()
        } else {
            format!(
                "workbench-{}-{}-{}",
                self.view.epoch, self.view.selection, self.view.chrome.slug
            )
        };
        let mut root = ui::surface()
            .id(id)
            .role(gpui::Role::Group)
            .aria_label(strings::TITLE)
            .size_full()
            .bg(rgb(CHROME))
            .overflow_hidden()
            .tab_group()
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(Self::hold_key))
            .capture_key_up(cx.listener(|this, event, _, _| this.held_key.release(event)))
            .on_key_down(cx.listener(Self::key))
            .on_key_up(cx.listener(|this, event: &gpui::KeyUpEvent, _, _| {
                if this.held_control.as_deref() == Some(&event.keystroke.key) {
                    this.held_control = None;
                }
            }))
            .on_mouse_move(cx.listener(|this, e: &gpui::MouseMoveEvent, _, cx| {
                this.release_missed(e, cx);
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
                cx.listener(|this, e: &gpui::MouseUpEvent, _, cx| {
                    this.panes.end();
                    this.release_grids(Some(e.button), e.position, e.modifiers, cx);
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, e: &gpui::MouseUpEvent, _, cx| {
                    if let Editor::Note { field: input, .. } = &this.editor
                        && !input.field.dragging
                        && !input.composing()
                        && !this.field_blocked()
                        && !this.rail.read(cx).dragged()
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
                    this.release_grids(Some(e.button), e.position, e.modifiers, cx);
                    if let Some(input) = this.editor.field_mut() {
                        input.field.dragging = false;
                    }
                    this.reader.update(cx, |pane, _| pane.workspace.end_drag());
                }),
            );
        for button in [MouseButton::Right, MouseButton::Middle] {
            root = root
                .on_mouse_up(button, cx.listener(Self::button_up))
                .on_mouse_up_out(button, cx.listener(Self::button_up));
        }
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
        self.settle_full_screen(window, cx);
        self.sync_prompt(window, cx);
        self.push(true, cx);
        if self.presenting() {
            return root
                .child(layout::fill(&self.slides, window))
                .children(self.modal(cx));
        }
        self.hold_form(window, cx);
        let form = if let Some(setup) = &self.setup {
            Some(setup.clone().into_any_element())
        } else if self.form_open() {
            self.reports.panel().or_else(|| self.assembly.panel())
        } else {
            None
        };
        if self.touring(cx) {
            return root
                .children(form)
                .children(self.frame.edges())
                .children(self.modal(cx));
        }
        let covered = form.is_some();
        let content = self.content(window, cx);
        root.child(Behind {
            content,
            hidden: covered,
        })
        .children(form.map(|form| Behind {
            content: div().id("form").absolute().inset_0().child(form),
            hidden: self.confirm.is_some(),
        }))
        .when(covered, |root| root.children(self.frame.edges()))
        .children(self.lost_overlay(cx))
        .children(self.restart_card(cx))
        .children(self.modal(cx))
        .children(self.popover(cx))
    }
}
impl Workbench {
    /// The session, or whatever stands in for it, without the layers above.
    fn content(&mut self, window: &mut Window, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let mut root = column().id("content").size_full();
        if self.full_screen.shows(Viewer::Gallery) {
            return root.child(layout::fill(&self.gallery, window));
        }
        let mut detail = column().flex_1().overflow_hidden();
        let mut on_dashboard = false;
        match &self.view.status {
            State::Connecting if !self.lost() => {
                let text = strings::connecting(self.view.machine.host());
                detail = detail.p_6().child(text)
            }
            State::Restarting => detail = detail.p_6().child(strings::RESTARTING),
            State::Error(message) if !self.lost() => {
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
            _ if self.view.chrome.slug.is_empty() && self.view.mode == Mode::Normal => {
                on_dashboard = true;
                detail = detail.child(self.dashboard(window, cx))
            }
            _ if self.view.chrome.slug.is_empty() => {
                detail = detail
                    .bg(rgb(PANEL))
                    .p_6()
                    .gap_3()
                    .items_start()
                    .child(title().child(strings::DASHBOARD))
                    .child(if self.view.chrome.sessions.is_empty() {
                        strings::EMPTY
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
            _ => detail = detail.child(self.session(window, cx)),
        }
        if self.separate_frame() {
            root = root.child(crate::frame::header(
                row()
                    .h(units(38.))
                    .px_3()
                    .flex_none()
                    .children(self.frame_buttons(crate::commands::Layer::Workbench, true, cx))
                    .child(div().flex_1())
                    .children(self.frame_buttons(crate::commands::Layer::Workbench, false, cx)),
            ));
        } else if (self.view.chrome.slug.is_empty()
            || !matches!(self.view.status, State::Connected) && !self.lost())
            && (!on_dashboard || self.dashboard_strip())
        {
            detail = column()
                .flex_1()
                .child(crate::frame::header(
                    row()
                        .flex_none()
                        .h(units(HEADER))
                        .pr_3()
                        .justify_end()
                        .children(self.frame_buttons(crate::commands::Layer::Workbench, false, cx)),
                ))
                .child(detail);
        }
        root = root.child(
            div()
                .flex()
                .flex_1()
                .min_h_0()
                .child(
                    div()
                        .w(units(self.rail_width()))
                        .flex_none()
                        .h_full()
                        .child(layout::pane(&self.rail, window)),
                )
                .child(detail),
        );
        if self.discarded_preedit {
            root = root.child(
                secondary()
                    .px_3()
                    .py_1()
                    .child("Composition cancelled. Press Escape to resume typing."),
            );
        }
        let ended = |pane: &crate::terminal::Pane| {
            pane.exit.is_some() && pane.target.id != self.view.chrome.terminal
        };
        if (self.view.active.is_empty() && !self.view.panes.is_empty()
            || self.view.current().is_some_and(ended))
            && matches!(self.view.status, State::Connected)
        {
            root = root.child(
                secondary()
                    .debug_selector(|| "input-paused".to_string())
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
        root.children(self.swap_notice(cx))
            .children(self.frame.edges())
            .children(
                self.reader
                    .read(cx)
                    .expanded_diagram(self.width, self.height),
            )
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
        if let Some(input) = self.editor.field() {
            return Some(input.field.range_text(range, actual));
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
        if let Some(input) = self.editor.field() {
            return Some(input.field.selected_range());
        }
        let end = self.composition.marked.encode_utf16().count();
        Some(UTF16Selection {
            range: end..end,
            reversed: false,
        })
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        if let Some(input) = self.editor.field() {
            return input.field.marked_range();
        }
        (!self.composition.marked.is_empty())
            .then(|| 0..self.composition.marked.encode_utf16().count())
    }
    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.discarded_preedit = false;
        if let Some(input) = self.editable_field() {
            input.field.unmark();
            self.note_changed(cx);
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
        if let Some(input) = self.editable_field() {
            let outcome = input.replace(range, text, false, None);
            self.changed(outcome, cx);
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
        if let Some(input) = self.editable_field() {
            let outcome = input.replace(range, text, true, selection);
            self.changed(outcome, cx);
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
        cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        if let Some(input) = self.editor.field() {
            input.field.bounds(range)
        } else {
            self.grids.caret(&self.view.active, cx)
        }
    }
    fn character_index_for_point(
        &mut self,
        p: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        self.editor.field().map(|input| input.field.index(p))
    }
    fn set_selected_text_range(
        &mut self,
        range: Range<usize>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(input) = self.editable_field() {
            input.field.select_range(range);
            cx.notify();
        }
    }
}
