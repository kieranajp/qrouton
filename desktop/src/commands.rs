use crate::markdown::Page;
pub use crate::shortcuts::shortcut;
use crate::{
    artifacts::{Answer, Kind},
    document::{self, Scope},
    field::{Editor, Field},
    full_screen::Viewer,
    gallery::Op,
    input::{self, Key},
    machine::{Machine, Reach},
    machines::Leave,
    pane::{Drawn, Stamp},
    session::{Action, Choice, Mode, State, View, Zoom},
    tabs::Decision,
    terminal::Target,
    text_input::{Input, Outcome},
    ui::{self, Control},
    window::{Keyboard, Workbench},
};
use alacritty_terminal::grid::Scroll;
use gpui::{App, AppContext, ClipboardItem, Context, KeyDownEvent, Pixels, Point, Window};
use std::sync::Arc;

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
    Restart,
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
    Galleries,
    Repository(String),
    Profiles,
}

impl SubmenuKind {
    pub fn id(&self) -> gpui::ElementId {
        match self {
            Self::Galleries => "galleries".into(),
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
    /// The gallery’s generation, and the file the menu acts on.
    Gallery(u64, i32),
    Session(String, Option<Submenu>),
    Edit(Point<Pixels>, Address),
    More,
    Tab(String),
    Header {
        id: String,
        split: bool,
    },
    Docs(Option<Submenu>),
    Identity(Option<Submenu>),
    Link(Page, String, Option<String>),
    Image(Page, i32),
    App,
    Host,
    Update,
    Restart,
    Info(&'static str, String),
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd)]
pub(crate) enum Layer {
    Workbench,
    Menu,
    Switcher,
    Form,
    /// The card over a remote window that has lost its host.
    Lost,
    /// The card over a window whose daemon is restarting.
    Restarting,
    Confirm,
}

#[derive(Clone, PartialEq)]
pub(crate) enum Copied {
    Path(String),
    Code(Page, usize),
    Task(String, usize),
    Document(String),
    Link(String),
    Value(bool),
    Possess,
    Update,
}

#[derive(Clone, PartialEq)]
pub(crate) enum Intent {
    Gallery(u64, Op),
    Slides(u64, crate::slides::Op),
    Session(String, crate::session_menu::Operation),
    SessionMenu(String),
    Identity,
    CopyBranch,
    CopyWorkspace,
    /// Opens or folds a repository's files in the Clean up dialog.
    Unfold(String),
    RevealWorkspace,
    Submenu(SubmenuKind),
    RepositoryDocument(String, String),
    /// Opens the gallery at a session-relative folder.
    OpenGallery(String),
    Refresh,
    GitHubSettings,
    PullRequest(String),
    Todos(String),
    Switch,
    Choose(String),
    Retry,
    Desktop(Shortcut),
    AppMenu,
    HostMenu,
    ReviewReport,
    UseHere,
    Machines,
    StopSwap,
    Lost(crate::machines::Press),
    CopyPossess,
    Update,
    CopyUpdate,
    ReleasePage,
    Restart,
    RestartNow,
    RetryRestart,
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

impl Intent {
    /// Whether the editor must still be the one the control was drawn beside.
    pub fn edits(&self) -> bool {
        matches!(self, Self::Search(..) | Self::EndFind(_) | Self::Review(..))
    }
    fn opens_menu(&self) -> bool {
        matches!(
            self,
            Self::AppMenu
                | Self::HostMenu
                | Self::MoreTabs
                | Self::Identity
                | Self::Documents
                | Self::Update
                | Self::Restart
        )
    }
}

impl Popup {
    pub fn child(&self) -> Option<&Submenu> {
        match self {
            Self::Docs(child) | Self::Session(_, child) | Self::Identity(child) => child.as_ref(),
            _ => None,
        }
    }
}

/// Whether an address may open in the browser.
pub(crate) fn web_address(url: &str) -> bool {
    !url.contains(|c: char| c.is_whitespace() || c.is_control())
        && url.split_once("://").is_some_and(|(scheme, _)| {
            ["http", "https"]
                .iter()
                .any(|s| scheme.eq_ignore_ascii_case(s))
        })
        && url::Url::parse(url).is_ok()
}

/// Every address opens through here.
pub(crate) fn browse(url: &str, cx: &App) {
    if web_address(url) {
        cx.open_url(url)
    }
}

/// More tab stops than any window draws, so a search for one always ends.
const TAB_STOPS: usize = 4096;
const CLAUDE: &str = "claude";
/// Ctrl+X Ctrl+S, which Claude also takes as “send now”.
const SEND_NOW: [u8; 2] = [24, 19];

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
                        crate::documents::repository_key(&self.view.chrome.repository_documents, r)
                            .into(),
                    )
                })
                .chain([SubmenuKind::Galleries])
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
        } else if self.restarting() {
            Layer::Restarting
        } else if self.form_open() && !self.presenting() {
            Layer::Form
        } else if self.popup.is_some() {
            Layer::Menu
        } else if self.lost_card() {
            Layer::Lost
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
        if self.lost() && !self.enabled(&intent, cx) {
            // Dimming every key would flash on a brief drop.
            return control.inert();
        }
        if !self.enabled(&intent, cx) || layer == Layer::Menu && !self.available(&intent, cx) {
            return control.disabled();
        }
        let child = match (&self.popup, &intent) {
            (
                Some(popup),
                Intent::RepositoryDocument(..)
                | Intent::OpenGallery(_)
                | Intent::Session(_, crate::session_menu::Operation::Profile(_)),
            ) => popup.child(),
            _ => None,
        };
        let control = if let Some(child) = child {
            control.menu_focus(&child.focus)
        } else if layer == Layer::Menu && control.is_key() {
            control.menu_focus(&self.menu_focus)
        } else if layer == Layer::Menu {
            let kind = match &intent {
                Intent::Submenu(kind) => Some(kind.clone()),
                _ => None,
            };
            control
                .menu_focus(&self.menu_focus)
                .on_hover(cx.listener(move |this, hover, _, cx| {
                    if *hover {
                        this.show_submenu(kind.clone(), cx);
                    }
                }))
        } else {
            control
        };
        let drawn = Drawn {
            stamp: Stamp::new(&self.view),
            editor: intent.edits().then_some(self.editor_generation),
            dialog: self.confirm.as_ref().map(|d| (d.keep.clone(), d.version())),
        };
        let action = control.on_activate(cx.listener(
            move |this, event: &gpui::ClickEvent, window, cx| {
                // The first click may have put this key where another was.
                if intent == Intent::RestartNow && event.click_count() > 1 {
                    return;
                }
                // A second click may land on a list that nobody has read.
                if intent == Intent::Confirm && this.asks_to_clean_up() && event.click_count() > 1 {
                    return;
                }
                let folds = matches!(intent, Intent::Unfold(_));
                let intent = if layer == Layer::Confirm && !folds && ui::safe_enter(event) {
                    Intent::Keep
                } else if intent == Intent::RestartNow && ui::safe_enter(event) {
                    Intent::DismissInfo
                } else {
                    intent.clone()
                };
                let enters_menu = layer == Layer::Workbench
                    && intent.opens_menu()
                    && matches!(event, gpui::ClickEvent::Keyboard(k) if k.bounds == Default::default());
                if this.press(layer, &drawn, intent, event.is_keyboard(), window, cx)
                    && enters_menu
                    && this.menu_search.is_none()
                    && !matches!(this.popup, Some(Popup::Restart))
                {
                    this.menu_focus.enter(window, cx);
                }
            },
        ));
        if layer == Layer::Menu {
            action.reveal(child.map_or(&self.menu_scroll, |c| &c.scroll))
        } else {
            action
        }
    }
    /// Runs a control's intent if nothing it was drawn against has changed. Returns whether it did.
    pub(crate) fn press(
        &mut self,
        layer: Layer,
        drawn: &Drawn,
        intent: Intent,
        keyboard: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.layer() != layer
            || self.confirm.as_ref().map(|d| (d.keep.clone(), d.version())) != drawn.dialog
            || drawn.editor.is_some_and(|n| n != self.editor_generation)
            || drawn.stamp != Stamp::new(&self.view)
        {
            return false;
        }
        if layer == Layer::Confirm && matches!(intent, Intent::Keep) {
            self.keep_open(window, cx);
            return true;
        }
        if let (Layer::Confirm, Intent::Unfold(name)) = (&layer, &intent) {
            self.unfold(name, cx);
            return true;
        }
        let opens_menu = layer == Layer::Workbench && intent.opens_menu();
        let may_confirm = layer == Layer::Workbench
            && matches!(
                intent,
                Intent::Close(_)
                    | Intent::Review(_, _, crate::document::Op::Send(_))
                    | Intent::Desktop(Shortcut::CloseWindow)
            );
        let origin = if opens_menu || may_confirm && keyboard {
            window.focused(cx).filter(|handle| handle != &self.focus)
        } else {
            None
        };
        let from = match layer {
            Layer::Menu => self.menu_origin.clone(),
            Layer::Confirm => self.confirm.as_ref().and_then(|d| d.origin.clone()),
            _ => window.focused(cx).filter(|handle| handle != &self.focus),
        };
        // A box ticked from the keyboard keeps it, to tick again or move on from.
        let ticked = match &intent {
            Intent::Review(id, _, crate::document::Op::Tick(i, _)) if keyboard => {
                from.clone().map(|handle| (id.clone(), *i, handle))
            }
            _ => None,
        };
        self.focus.focus(window, cx);
        self.navigating = false;
        if opens_menu {
            self.menu_origin = origin.clone();
            self.menu_point = None;
            self.menu_scroll = Default::default();
        }
        self.run(intent, window, cx);
        if let Some((id, i, control)) = ticked {
            self.navigating = true;
            control.focus(window, cx);
            self.reader.update(cx, |pane, cx| {
                pane.change(cx, |ws| ws.keep_ticked(&id, i, control))
            });
        }
        self.form_opened_from(from);
        if let Some(dialog) = &mut self.confirm {
            if layer != Layer::Confirm {
                dialog.origin = origin;
            }
            dialog.keep.focus(window, cx);
        }
        true
    }
    pub(crate) fn keep_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.cleaning_up() {
            return;
        }
        let origin = self
            .confirm
            .as_ref()
            .and_then(|dialog| dialog.origin.clone());
        self.run(Intent::Keep, window, cx);
        self.navigating = origin.is_some();
        origin.as_ref().unwrap_or(&self.focus).focus(window, cx);
    }
    pub(crate) fn resolve(&self, command: Shortcut, cx: &App) -> Option<Intent> {
        use Shortcut::*;
        let tab = || self.view.selected_tab().map(str::to_owned);
        let intent = match command {
            Switch => Intent::Switch,
            Find => Intent::Find(
                self.editor
                    .finding()
                    .map(str::to_owned)
                    .or_else(|| self.keyboard.document().map(str::to_owned))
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
            Restart => Intent::Restart,
            TabMenu => Intent::MoreTabs,
            MoveTab(step) => {
                let id = tab()?;
                let index = self.view.surfaces.tabs.iter().position(|t| t.id == id)?;
                Intent::Move(id, index as i32 + step)
            }
            _ => Intent::Desktop(command),
        };
        self.available(&intent, cx).then_some(intent)
    }

    pub(crate) fn command_allowed(&self, command: Shortcut, cx: &App) -> bool {
        match command {
            Shortcut::CloseWindow | Shortcut::Quit if self.presenting() => self.confirm.is_none(),
            Shortcut::Settings if self.layer() == Layer::Form => {
                self.setup.is_none() && self.assembly.drafting(cx)
            }
            _ if self.form_open() || self.presenting() => false,
            Shortcut::CloseWindow | Shortcut::Quit => self.confirm.is_none() || self.cleaning_up(),
            _ if self.full_screen.shows(Viewer::Gallery) => false,
            _ if self.switching.is_some() || self.discarded_preedit || self.composing() => false,
            Shortcut::Edit(_) => {
                matches!(self.popup, Some(Popup::Edit(..)))
                    || (!self.navigating
                        && matches!(self.layer(), Layer::Workbench | Layer::Switcher))
            }
            // After a failed open, the shortcut starts the switcher afresh.
            Shortcut::Switch if self.layer() == Layer::Switcher => {
                self.editor.switcher().is_some_and(|model| model.failing())
            }
            Shortcut::Settings if self.layer() == Layer::Lost => true,
            _ => self.layer() == Layer::Workbench,
        }
    }

    pub(crate) fn invoke(
        &mut self,
        command: Shortcut,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.command_allowed(command, cx)
            && let Some(intent) = self.resolve(command, cx)
        {
            if matches!(
                intent,
                Intent::MoreTabs
                    | Intent::Documents
                    | Intent::Desktop(Shortcut::About)
                    | Intent::Restart
                    | Intent::SessionMenu(_)
            ) {
                self.menu_origin = None;
                self.menu_point = None;
                self.menu_scroll = Default::default();
            }
            let from = window.focused(cx).filter(|handle| handle != &self.focus);
            // A form keeps its own focus while Settings opens beside it.
            if self.layer() != Layer::Form {
                if !matches!(command, Shortcut::CloseWindow | Shortcut::Quit) || !self.navigating {
                    self.focus.focus(window, cx);
                }
                self.navigating = false;
            }
            self.run(intent, window, cx);
            self.form_opened_from(from);
            if let Some(dialog) = &self.confirm {
                dialog.keep.focus(window, cx);
            }
        }
    }

    fn enabled(&self, intent: &Intent, cx: &App) -> bool {
        use Intent::*;
        match intent {
            Confirm if matches!(self.confirm.as_ref().map(|d|&d.action),Some(crate::tabs::Decision::Session(r)) if !r.ready()) => {
                false
            }
            Desktop(Shortcut::Settings) | GitHubSettings => {
                self.view.mode == Mode::Normal
                    && (matches!(self.view.status, State::Connected)
                        || self.swapping.news.idle.is_some())
            }
            Desktop(Shortcut::NewSession) => {
                self.view.mode == Mode::Normal && matches!(self.view.status, State::Connected)
            }
            Retry => matches!(self.view.status, State::Error(_)),
            Desktop(Shortcut::FullScreen) => self.frame.controls.fullscreen,
            Desktop(Shortcut::Minimize) => self.frame.controls.minimize,
            Desktop(Shortcut::Maximize) => self.frame.controls.maximize,
            Desktop(Shortcut::Scale(_)) => matches!(self.view.status, State::Connected),
            Desktop(_) | AppMenu | DismissInfo | Keep | Confirm | Unfold(_) => true,
            UseHere | Machines | StopSwap | Lost(_) | CopyPossess => true,
            _ if !matches!(self.view.status, State::Connected) => false,
            RevealWorkspace | Session(_, crate::session_menu::Operation::ShowFiles)
                if self.view.machine.here().is_none() =>
            {
                false
            }
            Gallery(stamp, op) => self.gallery_enabled(*stamp, *op, cx),
            Slides(stamp, op) => self.slides_enabled(*stamp, *op, cx),
            Documents => self.listed_count() > 0,
            MoreTabs => self.strip.hidden(&self.view) > 0,
            CopyBranch => !self.view.chrome.branch.is_empty(),
            CopyWorkspace => !self.view.chrome.root.is_empty(),
            RevealWorkspace => {
                !self.view.chrome.root.is_empty() && !self.view.chrome.slug.is_empty()
            }
            Edit(at, cmd) => self.can_edit(at, *cmd, cx),
            Review(id, ..) | Search(id, _) => {
                let workspace = &self.reader.read(cx).workspace;
                workspace.enabled(&self.scope(id, cx), intent)
            }
            _ => true,
        }
    }
    fn available(&self, intent: &Intent, cx: &App) -> bool {
        use Intent::*;
        let view = &self.view;
        if !self.enabled(intent, cx) {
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
            Session(slug, crate::session_menu::Operation::MoveTo(target)) => {
                let has = |slug| view.chrome.sessions.iter().any(|r| &r.slug == slug);
                view.mode == Mode::Normal && slug != target && has(slug) && has(target)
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
                let model = &self.overview.read(cx).summary;
                view.selected_kind() == "overview"
                    && !model.brief_closed
                    && model.brief.revision == *rev
                    && model.brief.overflowing()
                    && model.brief.expanded == *expanded
            }
            Agent(rev, _) => {
                view.selected_kind() == "overview"
                    && *rev == self.overview.read(cx).summary.agents.revision
            }
            CopyBranch | CopyWorkspace | RevealWorkspace => {
                matches!(self.popup, Some(Popup::Identity(_)))
            }
            Submenu(SubmenuKind::Repository(name)) => {
                matches!(self.popup, Some(Popup::Docs(_))) && self.repository(name).is_some()
            }
            Submenu(SubmenuKind::Galleries) => {
                matches!(self.popup, Some(Popup::Docs(_))) && !view.chrome.galleries.is_empty()
            }
            OpenGallery(folder) => {
                matches!(self.popup, Some(Popup::Docs(_)))
                    && view.chrome.galleries.iter().any(|g| &g.folder == folder)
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
            OpenLink(page, url) => self.shows_page(page, cx) && web_address(url),
            ReviewReport => self.report_label().is_some(),
            Update | CopyUpdate => view.update_command().is_some(),
            Restart | RetryRestart => view.restart_waits(),
            RestartNow => self.may_restart(),
            ReleasePage => view
                .release()
                .is_some_and(|r| r.url.starts_with("https://")),
            Find(id) => self.visible_document(id),
            Compare(id) | Copy(id) => {
                matches!(&self.popup, Some(Popup::Header {id:target,..}) if target == id)
                    && self.visible_document(id)
            }
            CopyCode(page @ Page::Brief(_), i) => {
                self.shows_page(page, cx) && self.overview.read(cx).summary.brief.interactive(*i)
            }
            CopyImage(page @ Page::Document(id, _), line) => {
                self.shows_page(page, cx)
                    && self
                        .view
                        .diagrams
                        .get(id)
                        .and_then(|d| d.drawings.get(line))
                        .is_some_and(|image| !image.svg.is_empty())
            }
            CopyImage(Page::Brief(_), _) => false,
            CopyCode(page, _) | CopyAddress(page, _) => self.shows_page(page, cx),
            CopyPath(id, path) => {
                (self.visible_document(id) || self.shows_deck(id))
                    && crate::document::path(&self.view.documents[id]) == path
            }
            Patch(id, hash, _) => {
                self.visible_document(id)
                    && self.editor.finding().is_none()
                    && self.reader.read(cx).workspace.foldable(id)
                    && self.view.documents[id].hash == *hash
            }
            Search(id, _) | EndFind(id) => {
                self.editor.finding() == Some(id) && self.visible_document(id)
            }
            _ => true,
        }
    }
    fn gallery_enabled(&self, stamp: u64, op: Op, cx: &App) -> bool {
        self.gallery.read(cx).enabled(
            self.view.gallery_doc().map(|doc| &**doc),
            self.full_screen.shows(Viewer::Gallery),
            stamp,
            op,
        )
    }

    fn gallery_action(&mut self, op: Op, window: &mut Window, cx: &mut Context<Self>) {
        self.popup = None;
        match op {
            Op::Full => self.enter_viewer(Viewer::Gallery, Keyboard::Gallery, window, cx),
            Op::Leave => {
                self.close_viewer();
                self.settle_full_screen(window, cx);
                self.focus.focus(window, cx);
                self.navigating = false;
            }
            Op::All(_) | Op::Step(_) | Op::Choose(_) => self.keyboard = Keyboard::Gallery,
            Op::Copy(_) | Op::Path(_) | Op::Reveal(_) | Op::Play(_) => (),
        }
        let (view, commands) = (&self.view, &self.commands);
        let send = |index, token, request| {
            let id = view.selected_tab().unwrap().into();
            commands.send(
                view,
                Action::FocusAsset {
                    id,
                    index,
                    token,
                    request,
                },
            )
        };
        self.gallery.update(cx, |gallery, cx| {
            gallery.act(op, &view.chrome.root, &view.chrome.slug, send, cx)
        });
        cx.notify();
    }

    fn gallery_key(
        &mut self,
        stroke: &gpui::Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let full = self.full_screen.shows(Viewer::Gallery);
        if self.layer() != Layer::Workbench
            || self.searching()
            || self.keyboard != Keyboard::Gallery
            || (!full && self.navigating)
        {
            return false;
        }
        let gallery = self.gallery.read(cx);
        let (generation, index) = (gallery.generation(), gallery.index());
        let key = stroke.key.as_str();
        if key == "menu" || key == "f10" && stroke.modifiers.shift {
            self.context_menu(
                window.mouse_position(),
                Popup::Gallery(generation, index),
                window,
                cx,
            );
            self.menu_focus.enter(window, cx);
            return true;
        }
        if stroke.modifiers.modified() {
            return false;
        }
        let op = match key {
            "left" => Op::Step(-1),
            "right" => Op::Step(1),
            "escape" if full => Op::Leave,
            "escape" => {
                self.keyboard = Keyboard::None;
                cx.notify();
                return true;
            }
            _ => return false,
        };
        self.run(Intent::Gallery(generation, op), window, cx);
        true
    }
    /// The live values that decide whether a control on document `id` may act.
    pub(crate) fn scope(&self, id: &str, cx: &App) -> Scope<'_> {
        Scope {
            selected: self.view.selected_tab(),
            connected: matches!(self.view.status, State::Connected),
            instance: &self.view.instance,
            edits: self.shared_edits(id, cx).map(|edits| &**edits),
            target: self.view.send_target(),
        }
    }
    pub(crate) fn review_enabled(&self, id: &str, hash: &str, op: &document::Op, cx: &App) -> bool {
        let workspace = &self.reader.read(cx).workspace;
        workspace.review_enabled(&self.scope(id, cx), id, hash, op)
    }
    /// Whether a page is on screen with the content it was drawn from.
    pub(crate) fn shows_page(&self, page: &Page, cx: &App) -> bool {
        match page {
            Page::Brief(revision) => {
                let summary = &self.overview.read(cx).summary;
                self.view.selected_kind() == "overview"
                    && !summary.brief_closed
                    && summary.brief.revision == *revision
            }
            Page::Document(id, hash) => {
                (self.visible_document(id) || self.shows_deck(id))
                    && self.view.documents[id].hash == *hash
            }
        }
    }
    /// What a key does in the finding that has the keyboard.
    fn finding_step(&self, stroke: &gpui::Keystroke, cx: &App) -> Option<Intent> {
        let id = self.keyboard.document()?;
        if self.layer() != Layer::Workbench
            || self.searching()
            || stroke.modifiers.modified()
            || self.view.selected_tab() != Some(id)
        {
            return None;
        }
        let workspace = &self.reader.read(cx).workspace;
        let step = workspace.finding_step(id, &stroke.key)?;
        self.enabled(&step, cx).then_some(step)
    }
    fn dismiss_diagram(&self, cx: &mut Context<Self>) -> bool {
        self.view.selected_tab().is_some_and(|id| {
            self.reader.update(cx, |pane, cx| {
                let open = pane.workspace.dismiss_diagram(id);
                if open {
                    cx.notify();
                }
                open
            })
        })
    }
    /// Gives a document the keyboard. Another document's drag ends.
    pub(crate) fn read_document(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.keyboard.document() != Some(id) {
            self.leave_document(cx);
            self.keyboard = Keyboard::Document(id.to_owned());
        }
    }
    /// Undoes what the press on a link in document `id` did to the keyboard.
    pub(crate) fn return_keyboard(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((keyboard, focus)) = self.before_press.take() else {
            return;
        };
        if self.keyboard.document() != Some(id)
            || keyboard
                .document()
                .is_some_and(|id| !self.visible_document(id))
        {
            return;
        }
        self.keyboard = keyboard;
        if let Some(control) = focus.filter(|handle| handle != &self.focus) {
            self.navigating = true;
            control.focus(window, cx);
        }
        cx.notify();
    }
    fn review_action(
        &mut self,
        id: String,
        op: document::Op,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use document::Op;
        let workspace = &self.reader.read(cx).workspace;
        let (source, index) = (workspace.source(&id).unwrap(), workspace.index(&id));
        let d = &source.doc;
        let key = self.answer_key(d);
        if let Op::CopyTask(line, text) = op {
            self.copy_with_feedback(text, Copied::Task(id, line), cx);
            return;
        }
        if let Op::Locate(location) = op {
            self.dismiss(cx);
            self.resume_typing();
            self.dispatch(Action::OpenLocation(location), cx);
            return;
        }
        if let Op::CopyDraft(ref k) = op {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.answers[&key].drafts[k].copy(),
            ));
            return;
        }
        if let Op::CopyLost(finding) = op {
            cx.write_to_clipboard(ClipboardItem::new_string(finding.copy()));
            return;
        }
        if let Op::Send(Some(target)) = op {
            self.confirm_action(
                crate::tabs::Decision::Send {
                    id,
                    source: d.source.clone(),
                    hash: d.hash.clone(),
                    target,
                },
                cx,
            );
            return;
        }
        if !matches!(op, Op::Pick(_) | Op::Tick(..)) {
            self.dismiss(cx);
        }
        let (index, ticking) = match op {
            Op::Tick(i, _) => (i, true),
            _ => (index, false),
        };
        // Ticking a closed to-do leaves the open one to move on by itself.
        let beside = ticking
            && source.artifact.items.get(index).is_some_and(|item| {
                let workspace = &self.reader.read(cx).workspace;
                !workspace.note_visible(&id, &item.key)
            });
        if !matches!(op, Op::Save) && !beside {
            self.reader
                .update(cx, |pane, _| pane.workspace.advance(&id, None));
        }
        self.read_document(&id, cx);
        match op {
            Op::Pick(_) | Op::Tick(..) | Op::Note => {
                let Some(item) = source.artifact.items.get(index) else {
                    return;
                };
                let shown = self.scope(&id, cx).showing(d, item);
                let choice = match op {
                    Op::Pick(choice) => Some(choice),
                    Op::Tick(_, true) => Some("done".into()),
                    Op::Tick(_, false) => Some("open".into()),
                    _ => None,
                };
                let Some(choice) = choice else {
                    self.writing = true;
                    let field = Input::embedded(&self.focus, Field::note(shown.note));
                    self.transition(
                        Editor::Note {
                            document: id,
                            key: item.key.clone(),
                            field,
                            typed: false,
                        },
                        cx,
                    );
                    return;
                };
                if !item.accepts(&choice) {
                    return;
                }
                let cleared = choice == shown.choice && source.artifact.kind != Some(Kind::Todo);
                let value = Answer {
                    choice: if cleared { String::new() } else { choice },
                    note: shown.note,
                };
                let reopened = beside && value.choice == "open";
                if !beside && !value.choice.is_empty() && value.choice != "open" {
                    let next = Some(item.key.clone());
                    self.reader
                        .update(cx, |pane, _| pane.workspace.advance(&id, next));
                }
                let edits = Arc::make_mut(self.answers.entry(key).or_default());
                edits.edit(&self.view.instance, d, item, value);
                edits.commit(&item.key);
                self.dismiss(cx);
                self.flush(&id, cx);
                if reopened {
                    self.reader
                        .update(cx, |pane, cx| pane.change(cx, |ws| ws.unfold(&id, index)));
                }
            }
            Op::CopyDraft(_) | Op::CopyLost(_) | Op::Send(_) => (),
            Op::Discard(k) => {
                let edits = Arc::make_mut(self.answers.get_mut(&key).unwrap());
                edits.drafts.remove(&k);
                if !edits.pending() {
                    edits.message = None;
                }
                self.flush(&id, cx);
            }
            Op::DiscardLost(finding) => {
                let edits = Arc::make_mut(self.answers.get_mut(&key).unwrap());
                edits.lost.retain(|f| *f != finding);
            }
            Op::Reapply(k) => {
                let items = &source.artifact.items;
                if let Some(i) = items.iter().position(|item| item.key == k) {
                    let edits = Arc::make_mut(self.answers.entry(key).or_default());
                    edits.reapply(&self.view.instance, d, &items[i]);
                    self.reader
                        .update(cx, |pane, cx| pane.change(cx, |ws| ws.turn(&id, i)));
                    self.flush(&id, cx);
                }
            }
            Op::Save => {
                Arc::make_mut(self.answers.get_mut(&key).unwrap()).retry();
                self.flush(&id, cx);
            }
            op => {
                let focus = self.reader.update(cx, |pane, cx| {
                    let handle = cx.focus_handle().tab_stop(true);
                    pane.change(cx, |ws| ws.navigate(&id, op, handle))
                });
                if let Some(focus) = focus {
                    focus.focus(window, cx);
                    self.navigating = true;
                }
            }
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
                self.drop_confirm(cx);
            } else if matches!(intent, Intent::Confirm) && self.asks_to_clean_up() {
                if dialog.valid(self, cx) {
                    self.press_clean_up(cx);
                }
            } else if matches!(intent, Intent::Confirm) && dialog.valid(self, cx) {
                match self.confirm.take().unwrap().action {
                    Decision::Session(req) => self.apply_session(req, cx),
                    Decision::Stop { id, .. } => self.dispatch(Action::Close(id), cx),
                    Decision::Send { id, target, .. } => {
                        self.submit(&id, crate::session::Review::Send(target), cx)
                    }
                    Decision::Discard {
                        leave: Leave::Swap(id),
                    } => self.agree_to_lose(id, window, cx),
                    Decision::Discard { leave }
                        if !self.settings_let_go(leave == Leave::Quit, cx) =>
                    {
                        ()
                    }
                    Decision::Discard { leave: Leave::Quit } => cx.quit(),
                    Decision::Discard { .. } => window.remove_window(),
                }
            }
            cx.notify();
            return;
        }
        if self.switching.is_some()
            || !self.available(&intent, cx)
            || self.discarded_preedit
            || self.composing()
        {
            return;
        }
        use Intent::*;
        match intent {
            Gallery(_, op) => self.gallery_action(op, window, cx),
            Slides(_, op) => self.slides_action(op, window, cx),
            SessionMenu(slug) => {
                self.popup = Some(Popup::Session(slug, None));
                self.menu_scroll = Default::default();
            }
            Session(slug, op) => self.session_operation(slug, op, window, cx),
            Unfold(name) => self.unfold(&name, cx),
            Refresh => self.refresh_dashboard(cx),
            GitHubSettings => {
                self.open_settings(Some(crate::settings::Page::Connections), window, cx)
            }
            PullRequest(url) => browse(&url, cx),
            Todos(slug) => {
                self.todo_session = Some(slug.clone());
                self.choose(slug, cx);
            }
            Switch => self.open_switcher(cx),
            Choose(slug) => self.choose(slug, cx),
            Retry => {
                // Nothing in this pane could show a question.
                let _ = self
                    .commands
                    .link
                    .send(crate::link::Order::Try { ask: false });
                self.commands
                    .choices
                    .send_replace(Choice::next(&mut self.view, None));
            }
            DismissInfo => self.close_popup(window, cx),
            Desktop(command) => {
                self.popup = None;
                match command {
                    Shortcut::Settings => self.open_settings(None, window, cx),
                    Shortcut::NewSession => self.new_session(String::new(), cx),
                    Shortcut::Scale(zoom) => self.dispatch(Action::Zoom(zoom), cx),
                    Shortcut::FullScreen if window.window_controls().fullscreen => {
                        self.toggle_full_screen(window, cx)
                    }
                    Shortcut::Minimize => window.minimize_window(),
                    Shortcut::Maximize => window.zoom_window(),
                    Shortcut::About => {
                        self.popup = Some(Popup::Info(
                            "About qrouton",
                            format!("qrouton · {}", crate::session::DESKTOP.build),
                        ))
                    }
                    _ => (),
                }
            }
            AppMenu => self.popup = Some(Popup::App),
            HostMenu => self.popup = Some(Popup::Host),
            ReviewReport => self.open_report(cx),
            UseHere => {
                self.popup = None;
                self.change_machine(Machine::default(), false, window, cx);
            }
            Machines => {
                self.popup = None;
                self.open_settings(Some(crate::settings::Page::Machines), window, cx);
            }
            StopSwap => {
                if let Some(attempt) = self.swapping.unseen() {
                    self.end_swap(attempt.swap.id, cx);
                }
            }
            Lost(press) => self.press_lost(press, cx),
            CopyPossess => self.copy_with_feedback(
                crate::strings::machines::POSSESS.into(),
                Copied::Possess,
                cx,
            ),
            Update => self.popup = Some(Popup::Update),
            Restart => self.offer_restart(window, cx),
            RestartNow => self.restart(window, cx),
            RetryRestart => self.retry_restart(window, cx),
            CopyUpdate => {
                if let Some(command) = self.view.update_command() {
                    self.copy_with_feedback(command.to_owned(), Copied::Update, cx);
                }
            }
            ReleasePage => {
                if self.popup.is_some() {
                    self.close_popup(window, cx);
                }
                if let Some(release) = self.view.release() {
                    browse(&release.url, cx);
                }
            }
            Documents => {
                self.open_list(
                    Popup::Docs(None),
                    self.listed_count(),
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
                if self.popup.is_some() {
                    self.close_popup(window, cx);
                }
                match self.view.machine.reach(&url) {
                    Reach::Anywhere => browse(&url, cx),
                    Reach::There(port) => self.copy_forward(port, cx),
                    Reach::Unreadable => (),
                }
            }
            Edit(at, cmd) => self.edit(&at, cmd, cx),
            Select(id) => {
                self.dismiss(cx);
                self.leave_document(cx);
                self.resume_typing();
                self.dispatch(Action::Select(id), cx);
            }
            NewShell => {
                self.dismiss(cx);
                self.leave_document(cx);
                self.resume_typing();
                self.dispatch(Action::NewShell, cx);
            }
            Close(id) => self.close_tab(&id, cx),
            Keep | Confirm => return,
            Move(id, to) => {
                self.popup = None;
                self.dispatch(Action::Reorder(id, to), cx);
            }
            Brief => self.overview.update(cx, |pane, cx| {
                pane.change(cx, |model| model.brief_closed = !model.brief_closed)
            }),
            Preview(_, expanded) => self.overview.update(cx, |pane, cx| {
                pane.change(cx, |model| model.brief.expanded = !expanded)
            }),
            Agent(_, toggle) => self.overview.update(cx, |pane, cx| {
                pane.change(cx, |model| model.agents.toggle(toggle))
            }),
            Open(path) | RepositoryDocument(_, path) => {
                self.dismiss(cx);
                self.resume_typing();
                self.dispatch(Action::OpenDocument(path, None), cx);
            }
            OpenGallery(folder) => {
                self.dismiss(cx);
                self.resume_typing();
                self.dispatch(Action::OpenGallery(folder), cx);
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
                        .read(cx)
                        .summary
                        .brief
                        .blocks
                        .get(i)
                        .and_then(|b| b.copy.clone()),
                    Page::Document(id, _) => {
                        let workspace = &self.reader.read(cx).workspace;
                        workspace.code(id, i).map(str::to_owned)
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
            Patch(id, _, op) => self
                .reader
                .update(cx, |pane, cx| pane.change(cx, |ws| ws.patch(&id, op))),
            Search(_, step) => self.search(step, cx),
            EndFind(_) => self.dismiss(cx),
        }
        cx.notify();
    }

    pub fn address(&self) -> Address {
        let destination = if self.form_open()
            || self.confirm.is_some()
            || self.switching.is_some()
            || self.restarting()
        {
            Destination::Blocked
        } else if self.searching() {
            Destination::Search(self.editor.finding().map(str::to_owned))
        } else if matches!(
            self.keyboard,
            Keyboard::Gallery | Keyboard::Slides | Keyboard::Interrupted
        ) {
            Destination::Blocked
        } else if let Some(id) = self.keyboard.document() {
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
            Destination::Terminal(_) => {
                if let Some(target) = self.input_target() {
                    self.paste_into(target, text, cx)
                }
            }
            _ => (),
        }
    }
    fn paste_into(&mut self, target: Target, text: &str, cx: &mut Context<Self>) {
        let Some(pane) = self.view.panes.iter().find(|pane| pane.target == target) else {
            return;
        };
        let mut screen = pane.screen.lock().unwrap();
        screen.scroll(Scroll::Bottom);
        let bytes = input::paste(text, *screen.term.mode());
        drop(screen);
        self.dispatch(Action::Write(target, bytes), cx);
    }
    /// Pastes the primary selection into one terminal and gives it the keyboard.
    pub(crate) fn paste_primary(
        &mut self,
        target: &Target,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut panes = self.view.panes.iter();
        if !panes.any(|pane| pane.target == *target && pane.accepts_input()) {
            return;
        }
        let Some(text) = crate::platform::read_primary(cx).filter(|text| !text.is_empty()) else {
            return;
        };
        self.activate(target.clone(), window, cx);
        // The view names the old terminal as active until the daemon answers.
        self.paste_into(target.clone(), &text, cx);
    }
    pub(crate) fn can_edit(&self, at: &Address, cmd: EditCommand, cx: &App) -> bool {
        if self.composing() {
            return false;
        }
        if let Destination::Document(id) = &at.destination
            && cmd == EditCommand::Copy
            && self.reader.read(cx).workspace.selection(id).is_none()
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
                                || pane.screen.lock().unwrap().selected_text().is_some())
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
        if !self.can_edit(at, cmd, cx) {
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
                    self.reader
                        .update(cx, |pane, cx| pane.change(cx, |ws| ws.select_all(id)));
                }
                if cmd == EditCommand::Copy
                    && let Some(text) = self.reader.read(cx).workspace.selection(id)
                {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.into_owned()));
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
                    .selected_text()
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
            self.reader.update(cx, |pane, cx| {
                pane.change(cx, |ws| ws.find(document, field.text(), step))
            });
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
            self.note_changed(cx);
        }
        self.search(0, cx);
    }
    /// Whether this is Ctrl+Enter in Claude’s conversation. A terminal has no code of its own for
    /// that key, so Claude would take it for Enter and queue the message.
    fn sends_now(&self, stroke: &gpui::Keystroke) -> bool {
        let held = stroke.modifiers;
        stroke.key == "enter"
            && held.control
            && !(held.shift || held.alt || held.platform)
            && self.view.tree.provider == CLAUDE
            && self.view.active == self.view.chrome.terminal
    }

    pub(crate) fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.presenting_key(e, window, cx) {
            return;
        }
        if self.lost_key(e, window, cx) {
            return;
        }
        if self.layer() == Layer::Restarting {
            // Closing the window does not stop the restart.
            match shortcut(&e.keystroke, false, cfg!(target_os = "macos")) {
                Some(key @ (Shortcut::Quit | Shortcut::CloseWindow)) => {
                    self.invoke(key, window, cx)
                }
                _ => (),
            }
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        if self.confirm.is_none() && self.form_open() {
            if self.setup.is_some() {
            } else if self.reports.visible() {
                self.report_key(e, window, cx);
            } else if !e.is_held
                && shortcut(&e.keystroke, false, cfg!(target_os = "macos"))
                    == Some(Shortcut::Settings)
                && self.command_allowed(Shortcut::Settings, cx)
            {
                self.invoke(Shortcut::Settings, window, cx);
                window.prevent_default();
                cx.stop_propagation();
            } else {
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
        } else if self.gallery_key(stroke, window, cx) || self.slides_key(stroke, window, cx) {
        } else if traversal && self.layer() != Layer::Switcher {
            if !self.field_blocked() {
                self.blur_note(cx);
            }
            let start = window.focused(cx);
            for _ in 0..TAB_STOPS {
                if stroke.modifiers.shift {
                    window.focus_prev(cx)
                } else {
                    window.focus_next(cx)
                }
                // The controls of a form under a confirmation are still tab stops.
                if self
                    .confirm
                    .as_ref()
                    .is_none_or(|dialog| dialog.frame.contains_focused(window, cx))
                    || window.focused(cx) == start
                {
                    break;
                }
            }
            self.follow_submenu_focus(window, cx);
            self.navigating = !self.focus.is_focused(window);
            cx.notify();
        } else if key == "escape" && self.layer() == Layer::Confirm {
            self.keep_open(window, cx);
        } else if key == "escape" && self.dismiss_diagram(cx) {
            self.focus.focus(window, cx);
            cx.notify();
        } else if let Some(step) = self.finding_step(stroke, cx) {
            self.focus.focus(window, cx);
            self.navigating = false;
            self.run(step, window, cx);
            // The list gives its row the focus. Only someone moving by keyboard focus wants it.
            if key == "escape" && !control {
                self.focus.focus(window, cx);
                self.navigating = false;
            }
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
        } else if matches!(self.keyboard, Keyboard::Gallery | Keyboard::Slides) {
        } else if self.keyboard == Keyboard::Interrupted {
            if key == "escape" {
                self.resume_typing();
            }
        } else if let Some(id) = self.keyboard.document() {
            match key {
                "escape" => {
                    self.leave_document(cx);
                    self.resume_typing();
                }
                "pageup" | "pagedown" => {
                    let direction = if key == "pageup" { -1. } else { 1. };
                    self.reader
                        .update(cx, |pane, cx| pane.change(cx, |ws| ws.page(id, direction)));
                }
                _ => (),
            }
            cx.notify();
        } else if self.held_key.repeating && self.held_key.spent {
        } else if self.sends_now(stroke) {
            if !self.held_key.repeating {
                self.held_key.spent = true;
                self.write(SEND_NOW.to_vec(), cx);
            }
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
