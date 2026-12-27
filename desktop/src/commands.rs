use crate::markdown::Page;
pub use crate::shortcuts::shortcut;
use crate::{
    field::Editor,
    input::{self, Key},
    session::{Action, Choice, Mode, State, View, Zoom},
    terminal::Target,
    text_input::{Input, Outcome},
    ui::{self, Control},
    window::Workbench,
};
use alacritty_terminal::grid::Scroll;
use gpui::{
    AppContext, ClipboardItem, Context, KeyDownEvent, Pixels, Point, StatefulInteractiveElement,
    Window,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Destination {
    Terminal(Target),
    Document(String),
    Search(Option<String>),
    Blocked,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Address {
    epoch: u64,
    selection: u64,
    slug: String,
    editor_generation: Option<u64>,
    terminal_focus: u64,
    pub destination: Destination,
}

impl Address {
    pub fn new(view: &View, destination: Destination) -> Self {
        Self {
            epoch: view.epoch,
            selection: view.selection,
            slug: view.chrome.slug.clone(),
            editor_generation: None,
            terminal_focus: if matches!(destination, Destination::Terminal(_)) {
                view.terminal_focus
            } else {
                0
            },
            destination,
        }
    }
    pub(crate) fn current_session(&self, view: &View) -> bool {
        matches!(view.status, State::Connected)
            && self.epoch == view.epoch
            && self.selection == view.selection
            && self.slug == view.chrome.slug
    }
    pub fn valid(&self, view: &View) -> bool {
        self.current_session(view)
            && match &self.destination {
                Destination::Terminal(target) => {
                    self.terminal_focus == view.terminal_focus
                        && view.current().is_some_and(|p| p.target == *target)
                }
                Destination::Document(id) => view.documents.contains_key(id),
                Destination::Search(_) => true,
                Destination::Blocked => false,
            }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EditCommand {
    Copy,
    Cut,
    Paste,
    Undo,
    Redo,
    SelectAll,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shortcut {
    Switch,
    Find,
    Edit(EditCommand),
    Settings,
    Scale(Zoom),
    FullScreen,
    Quit,
    About,
    CloseWindow,
    Minimize,
    Maximize,
    NewSession,
    SessionActions,
    NewShell,
    TabMenu,
    Documents,
    MoveTab(i32),
}

#[derive(Clone, PartialEq)]
pub(crate) enum SubmenuKind {
    Repository(String),
    Profiles,
}

impl SubmenuKind {
    pub fn id(&self) -> gpui::ElementId {
        match self {
            Self::Repository(name) => format!("repository-{name}").into(),
            Self::Profiles => "profiles".into(),
        }
    }
}

pub(crate) struct Submenu {
    pub kind: SubmenuKind,
    pub focus: ui::MenuFocus,
    pub scroll: gpui::ScrollHandle,
}

pub(crate) enum Popup {
    Gallery(u64),
    Session(String, Option<Submenu>),
    Edit(Point<Pixels>, Address),
    More,
    Tab(String),
    Header { id: String, split: bool },
    Docs(Option<Submenu>),
    Identity(Option<Submenu>),
    Link(Page, String, Option<String>),
    Image(Page, i32),
    App,
    Info(&'static str, String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Layer {
    Workbench,
    Menu,
    Switcher,
    Confirm,
}

pub(crate) enum Copied {
    Path(String),
    Code(Page, usize),
    Task(String, usize),
    Document(String),
    Link(String),
    Value(bool),
}

#[derive(Clone, PartialEq)]
pub(crate) enum Intent {
    Gallery(u64, crate::gallery::Op),
    Session(String, crate::session_menu::Operation),
    SessionMenu(String),
    Identity,
    CopyBranch,
    CopyWorkspace,
    RevealWorkspace,
    Submenu(SubmenuKind),
    RepositoryDocument(String, String),
    Refresh,
    PullRequest(String),
    Todos(String),
    Switch,
    Choose(String),
    Retry,
    Desktop(Shortcut),
    AppMenu,
    DismissInfo,
    Documents,

    MoreTabs,
    OpenLink(Page, String),
    Edit(Address, EditCommand),
    Select(String),
    Close(String),
    Confirm,
    Keep,
    Move(String, i32),
    NewShell,
    Brief,
    Preview(usize, bool),
    Agent(usize, crate::overview::Toggle),
    Open(String),
    Find(String),
    Compare(String),
    Copy(String),

    CopyAddress(Page, String),
    CopyCode(Page, usize),
    CopyImage(Page, i32),
    CopyPath(String, String),
    Review(String, String, crate::document::Op),
    Patch(String, String, crate::document::Patch),
    Search(String, isize),
    EndFind(String),
}

impl Popup {
    pub fn child(&self) -> Option<&Submenu> {
        match self {
            Self::Docs(child) | Self::Session(_, child) | Self::Identity(child) => child.as_ref(),
            _ => None,
        }
    }
}

impl Workbench {
    pub(crate) fn show_submenu(&mut self, kind: Option<SubmenuKind>, cx: &mut Context<Self>) {
        if let Some(Popup::Docs(child) | Popup::Session(_, child) | Popup::Identity(child)) =
            &mut self.popup
            && child.as_ref().map(|c| &c.kind) != kind.as_ref()
        {
            *child = kind.map(|kind| Submenu {
                kind,
                focus: Default::default(),
                scroll: Default::default(),
            });
            cx.notify();
        }
    }

    fn follow_submenu_focus(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(id) = self.menu_focus.focused(window) else {
            return;
        };
        let kind = match self.popup {
            Some(Popup::Docs(_)) => self
                .view
                .chrome
                .repository_documents
                .iter()
                .map(|r| {
                    SubmenuKind::Repository(
                        crate::overview::repository_key(&self.view.chrome.repository_documents, r)
                            .into(),
                    )
                })
                .find(|kind| kind.id() == id),
            Some(Popup::Session(..) | Popup::Identity(_)) => {
                (id == SubmenuKind::Profiles.id()).then_some(SubmenuKind::Profiles)
            }
            _ => return,
        };
        self.show_submenu(kind, cx);
    }

    fn submenu_key(
        &mut self,
        stroke: &gpui::Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if stroke.key == "right" && self.popup.as_ref().and_then(Popup::child).is_none() {
            self.follow_submenu_focus(window, cx);
        }
        let Some(child) = self.popup.as_ref().and_then(Popup::child) else {
            return false;
        };
        match stroke.key.as_str() {
            "left" | "escape" => {
                self.menu_focus.focus(&child.kind.id(), window, cx);
                self.show_submenu(None, cx);
                true
            }
            "right" => {
                child.focus.enter(window, cx);
                true
            }
            _ if child.focus.focused(window).is_some() => child.focus.navigate(stroke, window, cx),
            _ => false,
        }
    }

    pub(crate) fn accepts_grid(&self, epoch: u64, selection: u64, target: &Target) -> bool {
        self.view.epoch == epoch
            && self.view.selection == selection
            && self.layer() == Layer::Workbench
            && self.switching.is_none()
            && !self.form_open()
            && !self.composing()
            && (target.id == self.view.chrome.terminal
                || self.view.selected_tab() == Some(target.id.as_str()))
            && self.view.panes.iter().any(|pane| pane.target == *target)
    }

    pub(crate) fn layer(&self) -> Layer {
        if self.confirm.is_some() {
            Layer::Confirm
        } else if self.popup.is_some() {
            Layer::Menu
        } else if self.editor.switcher().is_some() {
            Layer::Switcher
        } else {
            Layer::Workbench
        }
    }
    pub(crate) fn bind(
        &self,
        control: Control,
        intent: Intent,
        cx: &mut Context<Self>,
    ) -> ui::Action {
        self.bind_in(Layer::Workbench, control, intent, cx)
    }
    pub(crate) fn bind_in(
        &self,
        layer: Layer,
        control: Control,
        intent: Intent,
        cx: &Context<Self>,
    ) -> ui::Action {
        if self.switching.is_some() && layer != Layer::Confirm || self.layer() != layer {
            return control.inert();
        }
        if !self.enabled(&intent) || layer == Layer::Menu && !self.available(&intent) {
            return control.disabled();
        }
        let child = match (&self.popup, &intent) {
            (
                Some(popup),
                Intent::RepositoryDocument(..)
                | Intent::Session(_, crate::session_menu::Operation::Profile(_)),
            ) => popup.child(),
            _ => None,
        };
        let control = if let Some(child) = child {
            control.menu_focus(&child.focus)
        } else if layer == Layer::Menu {
            let kind = match &intent {
                Intent::Submenu(kind) => Some(kind.clone()),
                _ => None,
            };
            control.menu_focus(&self.menu_focus).content(|el| {
                el.on_hover(cx.listener(move |this, hover, _, cx| {
                    if *hover {
                        this.show_submenu(kind.clone(), cx);
                    }
                }))
            })
        } else {
            control
        };
        let generation = matches!(
            intent,
            Intent::Search(..) | Intent::EndFind(_) | Intent::Review(..)
        )
        .then_some(self.editor_generation);
        let dialog = self.confirm.as_ref().map(|d| d.keep.clone());
        let epoch = self.view.epoch;
        let selection = self.view.selection;
        let slug = self.view.chrome.slug.clone();
        let overview;
        let scroll = match (&layer, &intent) {
            (Layer::Menu, _) => Some(child.map_or(&self.menu_scroll, |c| &c.scroll)),
            (
                Layer::Workbench,
                Intent::Session(_, crate::session_menu::Operation::Add)
                | Intent::Brief
                | Intent::Preview(..)
                | Intent::Agent(..)
                | Intent::Open(_),
            ) => {
                overview = self.overview.read();
                Some(&overview.scroll)
            }
            _ => None,
        };
        let action = control.on_activate(cx.listener(
            move |this, event: &gpui::ClickEvent, window, cx| {
                if this.layer() == layer
                    && this.confirm.as_ref().map(|d| &d.keep) == dialog.as_ref()
                    && generation.is_none_or(|n| n == this.editor_generation)
                    && this.view.epoch == epoch
                    && this.view.selection == selection
                    && this.view.chrome.slug == slug
                {
                    if layer == Layer::Confirm
                        && (matches!(intent, Intent::Keep) || ui::safe_enter(event))
                    {
                        this.keep_open(window, cx);
                        return;
                    }
                    let opens_menu = layer == Layer::Workbench
                        && matches!(
                            intent,
                            Intent::AppMenu
                                | Intent::MoreTabs
                                | Intent::Identity
                                | Intent::Documents
                        );
                    let origin = if (opens_menu
                        || layer == Layer::Workbench
                            && matches!(
                                intent,
                                Intent::Close(_)
                                    | Intent::Review(_, _, crate::document::Op::Send(_))
                                    | Intent::Desktop(Shortcut::CloseWindow)
                            ))
                        && (opens_menu || event.is_keyboard())
                    {
                        window.focused(cx).filter(|handle| handle != &this.focus)
                    } else {
                        None
                    };
                    this.focus.focus(window, cx);
                    this.navigating = false;
                    if opens_menu {
                        this.menu_origin = origin.clone();
                        this.menu_point = None;
                        this.menu_scroll = Default::default();
                    }
                    this.run(intent.clone(), window, cx);
                    if opens_menu && matches!(event,gpui::ClickEvent::Keyboard(k) if k.bounds==Default::default()) && this.menu_search.is_none() {
                        this.menu_focus.enter(window,cx);
                    }
                    if let Some(dialog) = &mut this.confirm {
                        dialog.origin = origin;
                        dialog.keep.focus(window, cx);
                    }
                }
            },
        ));
        if let Some(handle) = scroll {
            action.reveal(handle)
        } else {
            action
        }
    }
    pub(crate) fn keep_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let origin = self
            .confirm
            .as_ref()
            .and_then(|dialog| dialog.origin.clone());
        self.run(Intent::Keep, window, cx);
        self.navigating = origin.is_some();
        origin.as_ref().unwrap_or(&self.focus).focus(window, cx);
    }
    pub(crate) fn resolve(&self, command: Shortcut) -> Option<Intent> {
        use Shortcut::*;
        let tab = || self.view.selected_tab().map(str::to_owned);
        let intent = match command {
            Switch => Intent::Switch,
            Find => Intent::Find(
                self.editor
                    .finding()
                    .map(str::to_owned)
                    .or_else(|| self.reader.query(|ws| ws.reading().map(str::to_owned)))
                    .or_else(tab)?,
            ),
            Edit(cmd) => Intent::Edit(
                match &self.popup {
                    Some(Popup::Edit(_, address)) => address.clone(),
                    _ => self.address(),
                },
                cmd,
            ),
            SessionActions
                if self.view.mode != Mode::Normal || self.view.chrome.slug.is_empty() =>
            {
                return None;
            }
            SessionActions => Intent::SessionMenu(self.view.chrome.slug.clone()),
            NewShell if self.view.chrome.slug.is_empty() => return None,
            NewShell => Intent::NewShell,
            Documents if self.view.chrome.slug.is_empty() => return None,
            Documents => Intent::Documents,
            TabMenu => Intent::MoreTabs,
            MoveTab(step) => {
                let id = tab()?;
                let index = self.view.surfaces.tabs.iter().position(|t| t.id == id)?;
                Intent::Move(id, index as i32 + step)
            }
            _ => Intent::Desktop(command),
        };
        self.available(&intent).then_some(intent)
    }

    pub(crate) fn command_allowed(&self, command: Shortcut) -> bool {
        match command {
            _ if self.form_open() => false,
            Shortcut::CloseWindow | Shortcut::Quit => self.confirm.is_none(),
            _ if self.gallery.fullscreen() => false,
            _ if self.switching.is_some() || self.discarded_preedit || self.composing() => false,
            Shortcut::Edit(_) => {
                matches!(self.popup, Some(Popup::Edit(..)))
                    || (!self.navigating
                        && matches!(self.layer(), Layer::Workbench | Layer::Switcher))
            }
            _ => self.layer() == Layer::Workbench,
        }
    }

    pub(crate) fn invoke(
        &mut self,
        command: Shortcut,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.command_allowed(command)
            && let Some(intent) = self.resolve(command)
        {
            if matches!(
                intent,
                Intent::MoreTabs
                    | Intent::Documents
                    | Intent::Desktop(Shortcut::About)
                    | Intent::SessionMenu(_)
            ) {
                self.menu_origin = None;
                self.menu_point = None;
                self.menu_scroll = Default::default();
            }
            if !matches!(command, Shortcut::CloseWindow | Shortcut::Quit) || !self.navigating {
                self.focus.focus(window, cx);
            }
            self.navigating = false;
            self.run(intent, window, cx);
            if let Some(dialog) = &self.confirm {
                dialog.keep.focus(window, cx);
            }
        }
    }

    fn enabled(&self, intent: &Intent) -> bool {
        use Intent::*;
        match intent {
            Confirm if matches!(self.confirm.as_ref().map(|d|&d.action),Some(crate::tabs::Decision::Session(r)) if !r.ready()) => {
                false
            }
            Desktop(Shortcut::Settings | Shortcut::NewSession) => {
                self.view.mode == Mode::Normal && matches!(self.view.status, State::Connected)
            }
            Retry => matches!(self.view.status, State::Error(_)),
            Desktop(Shortcut::FullScreen) => self.frame.controls.fullscreen,
            Desktop(Shortcut::Minimize) => self.frame.controls.minimize,
            Desktop(Shortcut::Maximize) => self.frame.controls.maximize,
            Desktop(Shortcut::Scale(_)) => matches!(self.view.status, State::Connected),
            Desktop(_) | AppMenu | DismissInfo | Keep | Confirm => true,
            _ if !matches!(self.view.status, State::Connected) => false,
            Gallery(stamp, op) => self.gallery_enabled(*stamp, *op),
            Documents => self.document_count() > 0,
            MoreTabs => self.strip.hidden(&self.view) > 0,
            CopyBranch => !self.view.chrome.branch.is_empty(),
            CopyWorkspace => !self.view.chrome.root.is_empty(),
            RevealWorkspace => {
                !self.view.chrome.root.is_empty() && !self.view.chrome.slug.is_empty()
            }
            Edit(at, cmd) => self.can_edit(at, *cmd),
            Review(id, hash, op) => self.review_enabled(id, hash, op),
            Search(id, _) => self.reader.query(|ws| ws.has_matches(id)),
            _ => true,
        }
    }
    fn available(&self, intent: &Intent) -> bool {
        use Intent::*;
        let view = &self.view;
        if !self.enabled(intent) {
            return false;
        }
        match intent {
            Session(slug, crate::session_menu::Operation::Profile(profile)) => {
                view.mode == Mode::Normal
                    && view.chrome.sessions.iter().any(|r| {
                        &r.slug == slug
                            && &r.profile != profile
                            && (profile.is_empty()
                                || self.profiles(&r.runner).iter().any(|p| &p.id == profile))
                    })
            }
            Session(
                slug,
                crate::session_menu::Operation::Add | crate::session_menu::Operation::Guided,
            ) => view.mode == Mode::Normal && !slug.is_empty() && &view.chrome.slug == slug,
            Session(slug, crate::session_menu::Operation::Unload) => {
                view.mode == Mode::Normal
                    && view
                        .chrome
                        .sessions
                        .iter()
                        .any(|r| &r.slug == slug && !r.terminal.is_empty())
            }
            Session(slug, _) | SessionMenu(slug) | Todos(slug) => {
                view.mode == Mode::Normal && view.chrome.sessions.iter().any(|r| &r.slug == slug)
            }
            Choose(slug) => match self.editor.switcher() {
                Some(model) => model.contains(slug, &view.chrome.sessions),
                None => slug.is_empty() || view.chrome.sessions.iter().any(|s| &s.slug == slug),
            },
            Select(id) => {
                view.surfaces.tabs.iter().any(|t| t.id == *id)
                    && (!matches!(self.popup, Some(Popup::More)) || self.strip.is_hidden(view, id))
            }
            Close(id) => {
                view.can_close(id)
                    && (!matches!(self.popup, Some(Popup::More)) || self.strip.is_hidden(view, id))
            }
            Move(id, to) => {
                view.can_close(id)
                    && *to >= 0
                    && view
                        .surfaces
                        .tabs
                        .get(*to as usize)
                        .is_some_and(|other| !other.pinned && &other.id != id)
            }
            Preview(rev, expanded) => {
                let model = self.overview.read();
                view.selected_kind() == "overview"
                    && !model.brief_closed
                    && model.brief.revision == *rev
                    && model.brief.overflowing()
                    && model.brief.expanded == *expanded
            }
            Agent(rev, _) => {
                view.selected_kind() == "overview" && *rev == self.overview.read().agents.revision
            }
            CopyBranch | CopyWorkspace | RevealWorkspace => {
                matches!(self.popup, Some(Popup::Identity(_)))
            }
            Submenu(SubmenuKind::Repository(name)) => {
                matches!(self.popup, Some(Popup::Docs(_))) && self.repository(name).is_some()
            }
            Submenu(SubmenuKind::Profiles) => {
                matches!(self.popup, Some(Popup::Session(..) | Popup::Identity(_)))
            }
            RepositoryDocument(name, path) => {
                matches!(&self.popup, Some(Popup::Docs(Some(child))) if child.kind == SubmenuKind::Repository(name.clone()))
                    && self
                        .repository(name)
                        .is_some_and(|repo| repo.documents.iter().any(|doc| &doc.path == path))
            }
            Open(path) if matches!(self.popup, Some(Popup::Docs(_))) => {
                view.chrome.documents.iter().any(|doc| &doc.path == path)
                    || !self.menu_query.is_empty()
                        && view
                            .chrome
                            .repository_documents
                            .iter()
                            .flat_map(|r| &r.documents)
                            .any(|doc| &doc.path == path)
            }
            Open(path) => view.has_document(path),
            OpenLink(page, url) => {
                page.current(self) && (url.starts_with("https://") || url.starts_with("http://"))
            }
            Find(id) => self.visible_document(id),
            Compare(id) | Copy(id) => {
                matches!(&self.popup, Some(Popup::Header {id:target,..}) if target == id)
                    && self.visible_document(id)
            }
            CopyCode(page @ Page::Brief(_), i) => {
                page.current(self) && self.overview.read().brief.interactive(*i)
            }
            CopyImage(page @ Page::Document(id, _), line) => {
                page.current(self)
                    && self
                        .view
                        .diagrams
                        .get(id)
                        .and_then(|d| d.drawings.get(line))
                        .is_some_and(|image| !image.svg.is_empty())
            }
            CopyImage(Page::Brief(_), _) => false,
            CopyCode(page, _) | CopyAddress(page, _) => page.current(self),
            CopyPath(id, path) => {
                self.visible_document(id) && crate::document::path(&self.view.documents[id]) == path
            }
            Patch(id, hash, _) => {
                self.can_toggle_patch(id) && self.view.documents[id].hash == *hash
            }
            Search(id, _) | EndFind(id) => {
                self.editor.finding() == Some(id) && self.visible_document(id)
            }
            _ => true,
        }
    }
    pub(crate) fn run(&mut self, intent: Intent, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(intent, Intent::Desktop(Shortcut::Quit)) {
            if self.allow_close(true, window, cx) {
                cx.quit();
            }
            return;
        }
        if matches!(intent, Intent::Desktop(Shortcut::CloseWindow)) {
            if self.allow_close(false, window, cx) {
                window.remove_window();
            }
            return;
        }
        if let Some(dialog) = &self.confirm {
            if matches!(intent, Intent::Keep) {
                self.confirm = None;
            } else if matches!(intent, Intent::Confirm) && dialog.valid(self) {
                use crate::tabs::Decision;
                match self.confirm.take().unwrap().action {
                    Decision::Session(req) => self.apply_session(req, cx),
                    Decision::Stop { id, .. } => self.dispatch(Action::Close(id), cx),
                    Decision::Send { id, target, .. } => {
                        self.submit(&id, crate::session::Review::Send(target), cx)
                    }
                    Decision::Discard { .. } if !self.settings_can_close(cx) => (),
                    Decision::Discard { quit: true } => cx.quit(),
                    Decision::Discard { quit: false } => window.remove_window(),
                }
            }
            cx.notify();
            return;
        }
        if self.switching.is_some()
            || !self.available(&intent)
            || self.discarded_preedit
            || self.composing()
        {
            return;
        }
        use Intent::*;
        match intent {
            Gallery(_, op) => self.gallery_action(op, window, cx),
            SessionMenu(slug) => {
                self.popup = Some(Popup::Session(slug, None));
                self.menu_scroll = Default::default();
            }
            Session(slug, op) => self.session_operation(slug, op, window, cx),
            Refresh => self.refresh_dashboard(cx),
            PullRequest(url) => cx.open_url(&url),
            Todos(slug) => {
                self.todo_session = Some(slug.clone());
                self.choose(slug, cx);
            }
            Switch => self.open_switcher(cx),
            Choose(slug) => self.choose(slug, cx),
            Retry => {
                self.commands
                    .choices
                    .send_replace(Choice::next(&mut self.view, None));
            }
            DismissInfo => self.close_popup(window, cx),
            Desktop(command) => {
                self.popup = None;
                match command {
                    Shortcut::Settings => self.open_settings(window, cx),
                    Shortcut::NewSession => self.new_session(String::new(), cx),
                    Shortcut::Scale(zoom) => self.dispatch(Action::Zoom(zoom), cx),
                    Shortcut::FullScreen if window.window_controls().fullscreen => {
                        window.toggle_fullscreen()
                    }
                    Shortcut::Minimize => window.minimize_window(),
                    Shortcut::Maximize => window.zoom_window(),
                    Shortcut::About => {
                        self.popup = Some(Popup::Info(
                            "About qrouton",
                            format!("GPUI desktop · {}", crate::session::DESKTOP.build),
                        ))
                    }
                    _ => (),
                }
            }
            AppMenu => self.popup = Some(Popup::App),
            Documents => {
                self.open_list(
                    Popup::Docs(None),
                    self.document_count(),
                    "Find a document",
                    window,
                    cx,
                );
            }
            Identity => self.popup = Some(Popup::Identity(None)),
            CopyBranch | CopyWorkspace => {
                let chrome = &self.view.chrome;
                let value = if intent == CopyBranch {
                    &chrome.branch
                } else {
                    &chrome.root
                };
                self.copy_with_feedback(value.clone(), Copied::Value(intent == CopyBranch), cx);
            }
            RevealWorkspace => self.session_operation(
                self.view.chrome.slug.clone(),
                crate::session_menu::Operation::ShowFiles,
                window,
                cx,
            ),
            Submenu(kind) => {
                self.show_submenu(Some(kind), cx);
                if let Some(child) = self.popup.as_ref().and_then(Popup::child) {
                    child.focus.enter(window, cx);
                }
            }
            MoreTabs => self.open_list(
                Popup::More,
                self.strip.hidden(&self.view),
                "Find a tab",
                window,
                cx,
            ),
            OpenLink(_, url) => {
                self.close_popup(window, cx);
                cx.open_url(&url);
            }
            Edit(at, cmd) => self.edit(&at, cmd, cx),
            Select(id) => {
                self.dismiss(cx);
                self.reader.update(|ws| ws.blur());
                self.dispatch(Action::Select(id), cx);
            }
            NewShell => {
                self.dismiss(cx);
                self.reader.update(|ws| ws.blur());
                self.dispatch(Action::NewShell, cx);
            }
            Close(id) => self.close_tab(&id, cx),
            Keep | Confirm => return,
            Move(id, to) => {
                self.popup = None;
                self.dispatch(Action::Reorder(id, to), cx);
            }
            Brief => self
                .overview
                .update(|model| model.brief_closed = !model.brief_closed),
            Preview(_, expanded) => self
                .overview
                .update(|model| model.brief.expanded = !expanded),
            Agent(_, toggle) => self.overview.update(|model| model.agents.toggle(toggle)),
            Open(path) | RepositoryDocument(_, path) => {
                self.popup = None;
                self.dispatch(Action::OpenDocument(path, None), cx);
            }
            Find(id) => self.open_find(&id, cx),
            Compare(id) => {
                self.popup = None;
                self.compare(&id, cx);
            }
            Copy(id) => {
                self.popup = None;
                self.copy_with_feedback(
                    self.view.documents[&id].text.clone(),
                    Copied::Document(id),
                    cx,
                );
            }
            CopyPath(id, path) => self.copy_with_feedback(path, Copied::Path(id), cx),
            CopyImage(page, line) => {
                if let Page::Document(id, _) = page {
                    let image = gpui::Image::from_bytes(
                        gpui::ImageFormat::Svg,
                        self.view.diagrams[&id].drawings[&line]
                            .svg
                            .as_bytes()
                            .to_vec(),
                    );
                    cx.write_to_clipboard(gpui::ClipboardItem::new_image(&image));
                    self.close_popup(window, cx);
                }
            }
            CopyCode(page, i) => {
                let code = match &page {
                    Page::Brief(_) => self
                        .overview
                        .read()
                        .brief
                        .blocks
                        .get(i)
                        .and_then(|b| b.copy.clone()),
                    Page::Document(id, _) => {
                        self.reader.query(|ws| ws.code(id, i).map(str::to_owned))
                    }
                };
                if let Some(code) = code {
                    self.copy_with_feedback(code, Copied::Code(page, i), cx);
                }
            }
            CopyAddress(_, url) => {
                self.popup = None;
                self.copy_with_feedback(url.clone(), Copied::Link(url), cx);
            }
            Review(id, _, op) => self.review_action(id, op, window, cx),
            Patch(id, _, op) => self.reader.update(|ws| ws.patch(&id, op)),
            Search(_, step) => self.search(step, cx),
            EndFind(_) => self.dismiss(cx),
        }
        cx.notify();
    }

    pub fn address(&self) -> Address {
        let destination = if self.form_open() || self.confirm.is_some() || self.switching.is_some()
        {
            Destination::Blocked
        } else if self.searching() {
            Destination::Search(self.editor.finding().map(str::to_owned))
        } else if self.gallery.focused {
            Destination::Blocked
        } else if let Some(id) = self.reader.query(|ws| ws.reading().map(str::to_owned)) {
            Destination::Document(id.to_owned())
        } else if let Some(pane) = self.view.current() {
            Destination::Terminal(pane.target.clone())
        } else {
            Destination::Blocked
        };
        let mut at = Address::new(&self.view, destination);
        if matches!(at.destination, Destination::Search(_)) {
            at.editor_generation = Some(self.editor_generation);
        }
        at
    }
    pub(crate) fn open_list(
        &mut self,
        popup: Popup,
        count: usize,
        label: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.popup = Some(popup);
        self.menu_scroll = Default::default();
        self.menu_search = None;
        self.menu_query.clear();
        if count > 12 {
            let input = cx.new(|cx| Input::menu_search(label, cx));
            let subscription = cx.observe(&input, |this, field, cx| {
                let query = field.read(cx).text().trim().to_lowercase();
                if query != this.menu_query {
                    this.menu_query = query;
                    this.menu_scroll.set_offset(Default::default());
                    this.show_submenu(None, cx);
                    cx.notify();
                }
            });
            input.read(cx).focus.clone().focus(window, cx);
            self.menu_search = Some((input, subscription));
        }
    }

    pub(crate) fn context_menu(
        &mut self,
        point: Point<Pixels>,
        popup: Popup,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.popup.is_none() {
            self.menu_origin = window.focused(cx).filter(|h| h != &self.focus);
        }
        self.focus.focus(window, cx);
        self.navigating = false;
        self.menu_point = Some(point);
        self.menu_scroll = Default::default();
        self.popup = Some(popup);
        cx.notify();
    }

    pub(crate) fn close_popup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.popup = None;
        self.menu_search = None;
        let origin = self.menu_origin.take();
        self.navigating = origin.is_some();
        origin.as_ref().unwrap_or(&self.focus).focus(window, cx);
        cx.notify();
    }
    pub(crate) fn edit_menu(&mut self, point: Point<Pixels>, cx: &mut Context<Self>) {
        if self.switching.is_none() && !self.composing() {
            self.menu_origin = None;
            self.menu_scroll = Default::default();
            self.popup = Some(Popup::Edit(point, self.address()));
            cx.notify();
        }
    }
    pub(crate) fn input_target(&self) -> Option<Target> {
        if self.navigating || self.popup.is_some() || !matches!(self.view.status, State::Connected)
        {
            return None;
        }
        match self.address().destination {
            Destination::Terminal(target) if self.view.current()?.accepts_input() => Some(target),
            _ => None,
        }
    }
    pub(crate) fn write(&mut self, bytes: Vec<u8>, cx: &mut Context<Self>) {
        if let Some(target) = self.input_target() {
            self.view
                .current()
                .unwrap()
                .screen
                .lock()
                .unwrap()
                .scroll(Scroll::Bottom);
            self.dispatch(Action::Write(target, bytes), cx);
        }
    }
    pub(crate) fn copy_with_feedback(
        &mut self,
        text: String,
        target: Copied,
        cx: &mut Context<Self>,
    ) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.copied = Some((
            target,
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(ui::FEEDBACK_DURATION).await;
                let _ = this.update(cx, |this, cx| {
                    this.copied = None;
                    cx.notify();
                });
            }),
        ));
    }
    pub fn paste_text(&mut self, at: &Address, text: &str, cx: &mut Context<Self>) {
        if text.is_empty()
            || self.navigating
            || self.popup.is_some()
            || !at.valid(&self.view)
            || *at != self.address()
            || self.composing()
        {
            return;
        }
        match at.destination {
            Destination::Search(_) => {
                if let Some(field) = self.editor.field_mut() {
                    let outcome = field.replace(None, text, false, None);
                    self.changed(outcome, cx);
                }
            }
            Destination::Terminal(_) if self.input_target().is_some() => {
                let mode = *self
                    .view
                    .current()
                    .unwrap()
                    .screen
                    .lock()
                    .unwrap()
                    .term
                    .mode();
                self.write(input::paste(text, mode), cx)
            }
            _ => (),
        }
    }
    pub(crate) fn can_edit(&self, at: &Address, cmd: EditCommand) -> bool {
        if self.composing() {
            return false;
        }
        if let Destination::Document(id) = &at.destination
            && cmd == EditCommand::Copy
            && !self.reader.query(|ws| ws.selection(id).is_some())
        {
            return false;
        }
        if matches!(at.destination, Destination::Search(_))
            && matches!(cmd, EditCommand::Cut | EditCommand::Copy)
            && !self.editor.field().is_some_and(|f| f.has_selection())
        {
            return false;
        }
        if matches!(at.destination, Destination::Document(_))
            && !matches!(cmd, EditCommand::Copy | EditCommand::SelectAll)
        {
            return false;
        }
        if let Destination::Terminal(target) = &at.destination {
            if !matches!(
                cmd,
                EditCommand::Copy | EditCommand::Paste | EditCommand::SelectAll
            ) {
                return false;
            }
            if matches!(cmd, EditCommand::Copy | EditCommand::SelectAll) {
                return at.current_session(&self.view)
                    && self.view.panes.iter().any(|pane| {
                        pane.target == *target
                            && (cmd == EditCommand::SelectAll
                                || pane
                                    .screen
                                    .lock()
                                    .unwrap()
                                    .term
                                    .selection_to_string()
                                    .is_some_and(|s| !s.is_empty()))
                    });
            }
            if !self.view.current().is_some_and(|pane| pane.accepts_input()) {
                return false;
            }
        }
        at.valid(&self.view) && *at == self.address()
    }
    pub(crate) fn edit(&mut self, at: &Address, cmd: EditCommand, cx: &mut Context<Self>) {
        self.popup = None;
        cx.notify();
        if !self.can_edit(at, cmd) {
            return;
        }
        if cmd == EditCommand::Paste && self.navigating {
            return;
        }
        if cmd == EditCommand::Paste && matches!(at.destination, Destination::Terminal(_)) {
            if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                self.paste_text(at, &text, cx);
            }
            return;
        }
        match &at.destination {
            Destination::Search(_) => {
                let Some(field) = self.editor.field_mut() else {
                    return;
                };
                let outcome = field.edit(cmd, cx);
                self.changed(outcome, cx)
            }
            Destination::Document(id) => {
                if cmd == EditCommand::SelectAll {
                    self.reader.update(|ws| ws.select_all(id));
                }
                if cmd == EditCommand::Copy
                    && let Some(text) = self.reader.query(|ws| ws.selection(id).map(str::to_owned))
                {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
                }
            }
            Destination::Terminal(target) if cmd == EditCommand::SelectAll => {
                if let Some(pane) = self.view.panes.iter().find(|p| p.target == *target) {
                    pane.screen.lock().unwrap().select_all();
                    self.grids.wake(cx);
                }
            }
            Destination::Terminal(target) if cmd == EditCommand::Copy => {
                if let Some(text) = self
                    .view
                    .panes
                    .iter()
                    .find(|p| p.target == *target)
                    .unwrap()
                    .screen
                    .lock()
                    .unwrap()
                    .term
                    .selection_to_string()
                    .filter(|s| !s.is_empty())
                {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                }
            }
            _ => (),
        }
    }
    pub fn open_find(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.visible_document(id)
            && self.editor.switcher().is_none()
            && !self.composing()
            && self.editor.finding() != Some(id)
        {
            self.transition(
                Editor::Find {
                    document: id.into(),
                    field: Input::embedded(&self.focus, Default::default()),
                },
                cx,
            );
        }
    }
    fn search(&mut self, step: isize, cx: &mut Context<Self>) {
        if let Editor::Find { field, document } = &self.editor {
            self.reader
                .update(|ws| ws.find(document, field.text(), step));
        }
        cx.notify();
    }
    pub(crate) fn changed(&mut self, outcome: Outcome, cx: &mut Context<Self>) {
        if outcome == Outcome::Selection {
            cx.notify();
            return;
        }
        if let Editor::Switcher { model, field } = &mut self.editor {
            model.filter(
                field.text(),
                &self.view.chrome.sessions,
                &self.view.chrome.slug,
                &self.recent_sessions,
            );
        }
        if outcome == Outcome::Changed {
            self.note_changed();
        }
        self.search(0, cx);
    }
    pub(crate) fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.confirm.is_none() && self.form_open() {
            if self.setup.is_none() {
                self.assembly_key(e, window, cx);
            }
            return;
        }
        if self.confirm.is_none() && self.switching.is_some() {
            if e.keystroke.key == "enter" {
                self.held_control = Some(e.keystroke.key.clone());
            }
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        if self.confirm.is_none() && self.discarded_preedit {
            if e.keystroke.key == "escape" {
                self.discarded_preedit = false;
                cx.notify();
            } else if e.keystroke.key_char.is_some() {
                return;
            }
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        if self.confirm.is_none() && (e.prefer_character_input || self.composing()) {
            return;
        }
        let stroke = &e.keystroke;
        let key = stroke.key.as_str();
        let at = self.address();
        let terminal = matches!(at.destination, Destination::Terminal(_));
        let control = !self.focus.is_focused(window);
        if matches!(key, "enter" | "space") {
            if e.is_held && self.held_control.as_deref() == Some(key) {
                window.prevent_default();
                cx.stop_propagation();
                return;
            }
            self.held_control = (control || key == "enter" && self.editor.switcher().is_some())
                .then(|| key.to_owned());
        }
        let terminal_shortcuts = match &self.popup {
            Some(Popup::Edit(_, at)) => matches!(at.destination, Destination::Terminal(_)),
            Some(Popup::App) => terminal && self.menu_origin.is_none(),
            _ => terminal && !control,
        };
        let shortcut = shortcut(stroke, terminal_shortcuts, cfg!(target_os = "macos"));
        let traversal = key == "f6"
            || key == "tab" && (control || !terminal || self.layer() != Layer::Workbench);
        if self.layer() == Layer::Switcher
            && let Editor::Switcher { model, .. } = &mut self.editor
            && matches!(key, "tab" | "up" | "down")
        {
            model.advance(
                if key == "up" || stroke.modifiers.shift {
                    -1
                } else {
                    1
                },
                &self.view.chrome.sessions,
            );
            cx.notify();
        } else if matches!(self.popup, Some(Popup::More | Popup::Docs(_)))
            && self.confirm.is_none()
            && let Some((field, _)) = &self.menu_search
            && field.read(cx).focus.is_focused(window)
            && !matches!(
                key,
                "down" | "up" | "home" | "end" | "escape" | "tab" | "f6"
            )
        {
            if key != "enter" {
                return;
            }
            if let Some(action) = self.first_match() {
                self.focus.focus(window, cx);
                self.run(action, window, cx);
            }
        } else if self.confirm.is_none() && self.submenu_key(stroke, window, cx) {
            cx.notify();
        } else if self.layer() == Layer::Menu && key == "escape" {
            self.close_popup(window, cx);
        } else if self.layer() == Layer::Menu && self.menu_focus.navigate(stroke, window, cx) {
            self.follow_submenu_focus(window, cx);
            cx.notify();
        } else if self.gallery_key(stroke, window, cx) {
        } else if traversal && self.layer() != Layer::Switcher {
            if !self.field_blocked() {
                self.blur_note(cx);
            }
            if stroke.modifiers.shift {
                window.focus_prev(cx)
            } else {
                window.focus_next(cx)
            }
            self.follow_submenu_focus(window, cx);
            self.navigating = !self.focus.is_focused(window);
            cx.notify();
        } else if key == "escape" && self.layer() == Layer::Confirm {
            self.keep_open(window, cx);
        } else if key == "escape" && self.dismiss_diagram() {
            self.focus.focus(window, cx);
            cx.notify();
        } else if key == "escape" && control {
            self.focus.focus(window, cx);
            self.navigating = false;
            self.popup = None;
            cx.notify();
        } else if let Some(command) = shortcut {
            if !e.is_held || matches!(command, Shortcut::Scale(_)) {
                if matches!(self.popup, Some(Popup::App))
                    && !matches!(command, Shortcut::Edit(_) | Shortcut::Find)
                {
                    self.popup = None;
                    cx.notify();
                }
                self.invoke(command, window, cx);
            }
        } else if control {
            // GPUI pairs Enter or Space with key-up to emit one click.
        } else if self.popup.is_some() {
            cx.notify();
        } else if self.confirm.is_some() {
            if key == "enter" {
                self.keep_open(window, cx);
            }
        } else if !matches!(self.view.status, State::Connected) {
            window.prevent_default();
            cx.stop_propagation();
            return;
        } else if self.searching() {
            match key {
                "escape" => self.dismiss(cx),
                "enter" if self.editor.switcher().is_some() => {
                    if let Some(slug) = self.selected_session() {
                        self.run(Intent::Choose(slug.into()), window, cx);
                    }
                }
                "enter" | "down" | "up" if self.editor.finding().is_some() => {
                    if let Some(id) = self.editor.finding() {
                        let step = if key == "up" || stroke.modifiers.shift {
                            -1
                        } else {
                            1
                        };
                        self.run(Intent::Search(id.to_owned(), step), window, cx);
                    }
                }
                _ => match self.editor.field_mut().unwrap().edit_key(
                    key,
                    stroke.modifiers.shift,
                    true,
                ) {
                    Some(Outcome::Submit) => self.dismiss(cx),
                    Some(outcome) => self.changed(outcome, cx),
                    None => return,
                },
            }
        } else if self.gallery.focused {
        } else if self.reader.query(|ws| ws.reading().is_some()) {
            match key {
                "escape" => self.reader.update(|ws| ws.blur()),
                "pageup" => self.reader.update(|ws| ws.page(-1.)),
                "pagedown" => self.reader.update(|ws| ws.page(1.)),
                _ => (),
            }
            cx.notify();
        } else if let Some(pane) = self.view.current() {
            let mode = *pane.screen.lock().unwrap().term.mode();
            match input::key(stroke, mode, cfg!(target_os = "macos")) {
                Key::Text => return,
                Key::Bytes(bytes) => self.write(bytes, cx),
                _ => (),
            }
        }
        window.prevent_default();
        cx.stop_propagation();
    }
}
