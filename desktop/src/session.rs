#[cfg(test)]
pub(crate) mod burst;
mod documents;
mod guided;
pub(crate) mod request;
mod review;
pub use guided::Ask;
pub use review::{Request, Review};
mod endpoint;
pub use endpoint::Endpoint;
mod scale;
pub use scale::Zoom;
mod terminals;
mod windows;
use crate::{
    link,
    machine::Machine,
    machines::{self, Desk},
    strings,
    terminal::{Pane, Size, Target},
};
use documents::Documents;
use qrouton_rpc::{
    Caller, Connection, Identity, PROTOCOL,
    v1::{self, event::Payload, session_service_client::SessionServiceClient},
};
use std::{
    collections::HashMap,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use terminals::{Change, Sync, Terminals};
use tokio::sync::mpsc;
use tokio::{sync::watch, time::timeout};
use tonic::{Code, Status};

pub const DESKTOP: Caller = Caller {
    // The daemon asks this client alone for a handoff summary, so the name is not the crate's.
    name: "qrouton-window",
    build: env!("QROUTON_BUILD"),
    protocol: PROTOCOL,
};

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Normal,
    Fixture,
}

#[derive(Clone)]
pub struct Rpc {
    pub identity: Identity,
    pub channel: tonic::transport::Channel,
    pub runtime: tokio::runtime::Handle,
    pub(crate) machine: Machine,
    live: ConnectionToken,
}

#[derive(Clone)]
struct ConnectionToken(Arc<AtomicBool>);

impl ConnectionToken {
    fn new() -> Self {
        Self(Arc::new(true.into()))
    }

    fn active(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }

    fn expire(&self) {
        self.0.store(false, Ordering::Release);
    }

    fn deliver<T>(&self, result: T, apply: impl FnOnce(T)) {
        if self.active() {
            apply(result);
        }
    }
}

#[cfg(test)]
#[test]
fn settings_and_placement_ignore_old_success_and_failure_after_disconnect() {
    let source = ConnectionToken::new();
    let pending = source.clone();
    source.expire();
    let current = ConnectionToken::new();
    let mut replies = Vec::new();
    for reply in [Ok("stale"), Err("closed")] {
        pending.deliver(reply, |r| replies.push(r));
    }
    current.deliver(Ok("fresh"), |r| replies.push(r));
    assert_eq!(replies, [Ok("fresh")]);
}

impl Rpc {
    #[cfg(test)]
    pub(crate) fn away(runtime: &tokio::runtime::Runtime, machine: Machine) -> Self {
        Self {
            machine,
            ..Self::unreachable(runtime)
        }
    }

    #[cfg(test)]
    pub(crate) fn unreachable(runtime: &tokio::runtime::Runtime) -> Self {
        let _guard = runtime.enter();
        let rpc = Self::idle(Machine::default());
        Self {
            live: ConnectionToken::new(),
            ..rpc
        }
    }

    /// Stands in where a window has not reached its daemon. It is never active.
    pub(crate) fn idle(machine: Machine) -> Self {
        let (identity, channel) = Identity::unreachable();
        let live = ConnectionToken::new();
        live.expire();
        Self {
            identity,
            channel,
            runtime: tokio::runtime::Handle::current(),
            machine,
            live,
        }
    }

    pub(crate) fn is_idle(&self) -> bool {
        self.identity.instance.is_empty()
    }

    pub(crate) fn same_connection(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.live.0, &other.live.0)
    }

    pub(crate) fn active(&self) -> bool {
        self.live.active()
    }
}

#[derive(Clone, Default)]
pub struct View {
    pub rpc: Option<Rpc>,
    pub dashboard: Arc<v1::DashboardStatus>,
    pub update: v1::UpdateState,
    #[cfg(test)]
    pub(crate) _copies: burst::ViewCopy,
    pub mode: Mode,
    pub machine: Machine,
    /// A remote window's link, and what ssh asks this window.
    pub link: Option<link::News>,
    pub ui_scale: Option<i32>,
    pub chrome: v1::ChromeFields,
    pub surfaces: v1::Surfaces,
    pub tree: v1::AgentTree,
    pub instance: String,
    pub diagrams: HashMap<String, crate::diagrams::Diagrams>,
    pub documents: HashMap<String, Arc<v1::Document>>,
    pub completed_saves: HashMap<String, u64>,
    pub document_errors: HashMap<String, String>,
    pub gallery_reply: Option<(u64, bool)>,
    pub epoch: u64,
    pub selection: u64,
    pub choice: Option<ChoiceResult>,
    pub status: State,
    pub active: String,
    pub terminal_focus: u64,
    pub panes: Vec<Pane>,
    pub notice: Option<String>,
}

#[derive(Clone, Debug)]
pub enum ChoiceResult {
    Opened,
    Rejected(String),
}

#[derive(Clone, Debug, Default)]
pub enum State {
    #[default]
    Connecting,
    Connected,
    /// The launcher is bringing back a daemon that went away.
    Restarting,
    Error(String),
}

#[derive(Default)]
pub struct Session {
    pub view: View,
    identity: Option<Identity>,
    desktop: Option<mpsc::UnboundedSender<(u64, Payload)>>,
    last_adjustment: Option<i32>,
    after: u64,
    covered: u64,
    terminals: Terminals,
    documents: Documents,
    content_after: u64,
}

pub(crate) fn editing_repos(row: &v1::SessionRow) -> impl Iterator<Item = &str> {
    row.repos
        .iter()
        .filter(|repo| matches!(repo.role.as_str(), "" | "editing") && !repo.name.is_empty())
        .map(|repo| repo.name.as_str())
}

/// A daemon too old to serve updates has none to show.
fn known_update(
    reply: Result<tonic::Response<v1::UpdateServiceStateResponse>, Status>,
) -> Result<v1::UpdateState, Status> {
    match reply {
        Ok(reply) => Ok(reply.into_inner().state.unwrap_or_default()),
        Err(status) if status.code() == Code::Unimplemented => Ok(Default::default()),
        Err(status) => Err(status),
    }
}

// Catches an older daemon refusing the window over a call it never had.
#[cfg(test)]
#[test]
fn a_daemon_without_the_update_service_means_no_notice_and_no_error() {
    let old = known_update(Err(Status::unimplemented("unknown service")));
    assert_eq!(old.unwrap(), v1::UpdateState::default());
    let lost = known_update(Err(Status::unavailable("closed")));
    assert_eq!(lost.unwrap_err().code(), Code::Unavailable);
}

impl Session {
    pub async fn connect(&mut self, socket: &Path) -> Result<Connection, Status> {
        self.invalidate_rpc();
        self.view.epoch += 1;
        self.view.choice = None;
        let normal = self.view.mode == Mode::Normal;
        let mut groups = crate::capabilities::supported(&self.view.machine);
        if !normal {
            groups.retain(|name| matches!(*name, "reveal" | "copyFile"));
        }
        let mut conn = DESKTOP
            .subscribe(
                socket,
                self.identity.as_ref(),
                self.after,
                &self.view.chrome.slug,
                &groups,
                normal,
            )
            .await?;
        if self
            .identity
            .as_ref()
            .is_some_and(|id| id.instance != conn.identity.instance)
        {
            self.view = View {
                epoch: self.view.epoch,
                selection: self.view.selection,
                mode: self.view.mode,
                machine: self.view.machine.clone(),
                link: self.view.link.clone(),
                notice: (!self.view.chrome.welcoming).then(|| strings::REPLACED.into()),
                ..Default::default()
            };
            self.covered = 0;
            self.terminals = Terminals::default();
        }
        self.after = conn.after_seq;
        self.load_scale(&mut conn).await?;
        self.view.instance = conn.identity.instance.clone();
        self.identity = Some(conn.identity.clone());
        self.refresh(&mut conn).await?;
        self.view.rpc = Some(Rpc {
            identity: conn.identity.clone(),
            channel: conn.channel.clone(),
            runtime: tokio::runtime::Handle::current(),
            machine: self.view.machine.clone(),
            live: ConnectionToken::new(),
        });
        if normal {
            self.load_desktop(&mut conn).await?;
        }
        Ok(conn)
    }
    async fn load_desktop(&mut self, conn: &mut Connection) -> Result<(), Status> {
        use v1::{
            assembly_service_client::AssemblyServiceClient,
            dashboard_service_client::DashboardServiceClient,
            update_service_client::UpdateServiceClient,
            workbench_service_client::WorkbenchServiceClient,
        };
        let id = &conn.identity;
        let ticket = AssemblyServiceClient::new(conn.channel.clone())
            .pending(id.request(v1::AssemblyServicePendingRequest {}))
            .await?
            .into_inner()
            .ticket;
        if !ticket.is_empty() {
            self.forward(Payload::AssemblyRequested(v1::AssemblyRequested { ticket }));
        }
        self.view.dashboard = Arc::new(
            DashboardServiceClient::new(conn.channel.clone())
                .snapshot(id.request(v1::DashboardServiceSnapshotRequest {}))
                .await?
                .into_inner()
                .status
                .unwrap_or_default(),
        );
        self.view.update = known_update(
            UpdateServiceClient::new(conn.channel.clone())
                .state(id.request(v1::UpdateServiceStateRequest {}))
                .await,
        )?;
        let mut workbench = WorkbenchServiceClient::new(conn.channel.clone());
        let request = id.request(v1::WorkbenchServiceCheckPlacementRequest {});
        tokio::spawn(async move {
            let _ = workbench.check_placement(request).await;
        });
        Ok(())
    }
    fn forward(&self, payload: Payload) {
        if let Some(sender) = &self.desktop {
            let _ = sender.send((self.view.epoch, payload));
        }
    }

    async fn refresh(&mut self, conn: &mut Connection) -> Result<(), Status> {
        self.snapshot(conn, None, true).await
    }

    async fn snapshot(
        &mut self,
        conn: &mut Connection,
        slug: Option<String>,
        reload_documents: bool,
    ) -> Result<(), Status> {
        let snapshot = conn.snapshot(slug).await?;
        if snapshot.chrome.is_none() {
            return Err(Status::data_loss(strings::NO_DASHBOARD));
        }
        self.covered = snapshot.seq;
        let chrome = snapshot.chrome.unwrap_or_default();
        if reload_documents || self.view.chrome.slug != chrome.slug {
            self.documents.hide(conn);
            self.reset_documents();
        }
        self.view.chrome = chrome;
        self.view.tree = snapshot.tree.unwrap_or_default();
        self.view.surfaces = snapshot.surfaces.unwrap_or_default();
        self.documents.sync(conn, &mut self.view);
        Ok(())
    }

    fn reset_documents(&mut self) {
        self.documents = Documents::default();
        self.view.diagrams.clear();
        self.view.documents.clear();
        self.view.completed_saves.clear();
        self.view.document_errors.clear();
        self.content_after = self.covered;
    }

    pub async fn show(&mut self, conn: &mut Connection, slug: String) -> Result<(), Status> {
        SessionServiceClient::new(conn.channel.clone())
            .show(
                conn.identity
                    .request(v1::SessionServiceShowRequest { slug }),
            )
            .await?;
        self.refresh(conn).await
    }

    pub async fn apply(&mut self, conn: &mut Connection, event: v1::Event) -> Result<bool, Status> {
        let newer = event.seq > self.covered;
        let mut changed = true;
        match event.payload {
            Some(Payload::Ollama(status))
                if matches!(status.state.as_str(), "failed" | "pulling")
                    && self.view.mode == Mode::Normal
                    && event.seq > self.after =>
            {
                self.forward(Payload::Ollama(status));
                changed = false;
            }
            Some(Payload::Dashboard(status)) if self.view.mode == Mode::Normal => {
                self.view.dashboard = Arc::new(status)
            }
            Some(Payload::Update(state)) if self.view.mode == Mode::Normal => {
                self.view.update = state
            }
            Some(
                payload @ Payload::CapabilityRequest(v1::CapabilityRequest {
                    call:
                        Some(
                            v1::capability_request::Call::Reveal(_)
                            | v1::capability_request::Call::CopyFile(_),
                        ),
                    ..
                }),
            ) => {
                self.forward(payload);
                changed = false;
            }
            Some(
                payload @ (Payload::CapabilityRequest(_)
                | Payload::AssemblyRequested(_)
                | Payload::RepositoryRefresh(_)
                | Payload::AssemblyProgress(_)),
            ) if self.view.mode == Mode::Normal => {
                if matches!(
                    &payload,
                    Payload::CapabilityRequest(v1::CapabilityRequest {
                        call: Some(v1::capability_request::Call::SessionShown(_)),
                        ..
                    })
                ) && newer
                {
                    self.snapshot(conn, None, false).await?;
                } else {
                    changed = false;
                }
                self.forward(payload);
            }
            Some(Payload::Chrome(fields))
                if newer && (fields.slug == self.view.chrome.slug || fields.slug.is_empty()) =>
            {
                if self.view.chrome.slug != fields.slug {
                    self.view.surfaces = Default::default();
                    self.view.tree = Default::default();
                    self.documents.hide(conn);
                    self.reset_documents();
                }
                self.view.chrome = fields;
            }
            Some(Payload::WindowsOpened(tabs))
                if newer && tabs.session == self.view.chrome.slug =>
            {
                self.view.surfaces = tabs;
                self.documents.sync(conn, &mut self.view);
            }
            Some(Payload::AgentTree(update)) if newer && update.slug == self.view.chrome.slug => {
                self.view.tree = update.tree.unwrap_or_default();
            }
            Some(Payload::WindowContent(v1::WindowContent {
                id,
                document: Some(document),
            })) if event.seq > self.content_after
                && self
                    .view
                    .surfaces
                    .tabs
                    .iter()
                    .any(|t| t.id == id && t.kind == "document") =>
            {
                self.content_after = event.seq;
                self.documents.update(&mut self.view, id, document);
            }
            Some(Payload::WindowDiagram(v1::WindowDiagram {
                id,
                diagram: Some(diagram),
            })) => {
                changed = self
                    .view
                    .diagrams
                    .get_mut(&id)
                    .is_some_and(|d| d.accept(diagram));
            }
            Some(Payload::UiScale(scale)) if scale.scale > 0 && event.seq > self.after => {
                self.view.ui_scale = Some(scale.scale);
            }
            Some(Payload::Resync(_)) => {
                self.refresh(conn).await?;
                if self.view.mode == Mode::Normal {
                    self.load_desktop(conn).await?;
                }
            }
            _ => changed = false,
        }
        self.covered = self.covered.max(event.seq);
        self.after = self.after.max(event.seq);
        Ok(changed)
    }
}

#[derive(Clone, Default)]
pub struct Choice {
    epoch: u64,
    selection: u64,
    slug: Option<String>,
}

impl Choice {
    pub fn next(view: &mut View, slug: Option<String>) -> Self {
        view.selection += 1;
        view.choice = None;
        if slug.is_none() {
            view.status = State::Connecting;
        }
        Self {
            epoch: view.epoch,
            selection: view.selection,
            slug,
        }
    }
}

async fn bounded<T>(rpc: impl Future<Output = Result<T, Status>>) -> Result<T, Status> {
    timeout(Duration::from_secs(8), rpc)
        .await
        .map_err(|_| Status::deadline_exceeded(strings::TIMEOUT))?
}

pub enum Action {
    Review(Request, Review),
    Guide(Ask),
    Draw(String, String),
    Viewport(String, v1::ViewportReport),
    Zoom(Zoom),
    Activate(Target),
    Click(Target),
    Write(Target, Vec<u8>),
    Mouse(Target, crate::input::Mouse),
    NewShell,
    Select(String),
    Close(String),
    OpenDocument(String, Option<i32>),
    /// The session-relative folder of a listed gallery.
    OpenGallery(String),
    /// A path that a document names, which may end in a line.
    OpenLocation(String),
    FocusAsset {
        id: String,
        index: i32,
        token: String,
        request: u64,
    },
    Reorder(String, i32),
}

impl Action {
    fn motion(&self) -> bool {
        matches!(self, Self::Mouse(_, report) if report.motion)
    }

    /// Whether losing it loses something the user meant for a terminal.
    fn typed(&self) -> bool {
        matches!(self, Self::Write(..) | Self::Review(_, Review::Send(_)))
    }

    fn change(&self) -> Change {
        if self.motion() || matches!(self, Self::Viewport(..)) {
            Change::Ignored
        } else {
            Change::Structural
        }
    }
}

struct Scope {
    slug: String,
    epoch: u64,
    selection: u64,
}

impl Scope {
    fn matches(&self, view: &View) -> bool {
        self.slug == view.chrome.slug
            && self.epoch == view.epoch
            && self.selection == view.selection
    }
}

struct Command {
    scope: Scope,
    action: Action,
}

#[derive(Clone, Copy)]
pub enum Slot {
    Agent,
    Shell,
}

impl Slot {
    pub(crate) fn for_terminal(view: &View, id: &str) -> Self {
        if id == view.chrome.terminal {
            Self::Agent
        } else {
            Self::Shell
        }
    }
}

#[derive(Clone, Default)]
struct Slots<T> {
    agent: T,
    shell: T,
}

type Resize = Option<(Target, Size)>;

impl Slots<watch::Receiver<Resize>> {
    async fn next(&mut self) -> Resize {
        tokio::select! {
            Ok(()) = self.agent.changed() => self.agent.borrow_and_update().clone(),
            Ok(()) = self.shell.changed() => self.shell.borrow_and_update().clone(),
            else => None,
        }
    }
}

#[derive(Clone)]
pub struct Commands {
    pub choices: watch::Sender<Choice>,
    pub(crate) desktop: Arc<std::sync::Mutex<Option<mpsc::UnboundedReceiver<(u64, Payload)>>>>,
    actions: mpsc::Sender<Command>,
    resize: Slots<watch::Sender<Resize>>,
    stop: watch::Sender<bool>,
    /// For the link of a remote window.
    pub link: mpsc::UnboundedSender<link::Order>,
    pub machines: Desk,
}

/// What a window asked of the daemon, for tests that never run one.
#[cfg(test)]
pub(crate) struct Sent {
    actions: mpsc::Receiver<Command>,
    resize: Slots<watch::Sender<Resize>>,
}

#[cfg(test)]
impl Sent {
    pub fn new(commands: &mut Commands) -> Self {
        let (sender, actions) = mpsc::channel(256);
        commands.actions = sender;
        Self {
            actions,
            resize: commands.resize.clone(),
        }
    }

    pub fn take(&mut self) -> Vec<String> {
        std::iter::from_fn(|| self.actions.try_recv().ok())
            .map(|command| match command.action {
                Action::Write(target, data) => format!("{} {}", target.id, data.escape_ascii()),
                Action::Activate(target) => format!("{} activate", target.id),
                Action::Mouse(target, _) => format!("{} mouse", target.id),
                Action::Guide(ask) => format!("{} guide", ask.slug),
                _ => "other".into(),
            })
            .collect()
    }

    pub fn sizes(&self) -> [Option<Size>; 2] {
        [&self.resize.agent, &self.resize.shell]
            .map(|slot| slot.borrow().as_ref().map(|(_, size)| *size))
    }
}

impl Commands {
    pub fn send(&self, view: &View, action: Action) -> bool {
        // Hovering must leave room for keys and clicks.
        if action.motion() && self.actions.capacity() * 2 <= self.actions.max_capacity() {
            return false;
        }
        self.actions
            .try_send(Command {
                scope: Scope {
                    slug: view.chrome.slug.clone(),
                    epoch: view.epoch,
                    selection: view.selection,
                },
                action,
            })
            .is_ok()
    }
    pub fn resize(&self, slot: Slot, target: Target, size: Size) {
        let sender = match slot {
            Slot::Agent => &self.resize.agent,
            Slot::Shell => &self.resize.shell,
        };
        sender.send_if_modified(|previous| {
            if previous
                .as_ref()
                .is_some_and(|(t, s)| t == &target && *s == size)
            {
                return false;
            }
            *previous = Some((target, size));
            true
        });
    }
    pub fn shutdown(&self) {
        self.stop.send_replace(true);
    }
}

pub fn channels(
    endpoint: Endpoint,
    mode: Mode,
) -> (
    Commands,
    watch::Receiver<Arc<View>>,
    impl Future<Output = ()>,
) {
    let (desktop, events) = mpsc::unbounded_channel();
    let mut session = Session::new(mode, endpoint.machine.clone());
    session.desktop = Some(desktop);
    let (choices, select) = watch::channel(Choice::default());
    let (actions, recv) = mpsc::channel(256);
    let (agent, agent_sizes) = watch::channel(None);
    let (shell, shell_sizes) = watch::channel(None);
    let resize = Slots { agent, shell };
    let sizes = Slots {
        agent: agent_sizes,
        shell: shell_sizes,
    };
    let (stop, shutdown) = watch::channel(false);
    let (views, updates) = watch::channel(Arc::new(session.view.clone()));
    let (link, orders) = mpsc::unbounded_channel();
    let (machines, mut desk) = machines::desk();
    let (tools, machine) = (endpoint.tools(), endpoint.machine.clone());
    (
        Commands {
            choices,
            desktop: Arc::new(std::sync::Mutex::new(Some(events))),
            actions,
            resize,
            stop,
            link,
            machines,
        },
        updates,
        async move {
            // Dropping the desk ends a swap that is under way.
            tokio::select! {
                () = run(endpoint, session, select, recv, sizes, orders, shutdown, views) => (),
                () = desk.work(tools, machine) => (),
            }
        },
    )
}

impl Session {
    fn new(mode: Mode, machine: Machine) -> Self {
        Self {
            view: View {
                mode,
                machine,
                ..Default::default()
            },
            ..Default::default()
        }
    }

    fn admits(&mut self, cmd: &Command) -> bool {
        let current = cmd.scope.matches(&self.view);
        if !current && !matches!(cmd.action, Action::Mouse(..)) {
            self.view.notice = Some(strings::CANCELLED.into());
        }
        current
    }

    async fn action(&mut self, conn: &mut Connection, cmd: Command) -> Result<(), Status> {
        if !self.admits(&cmd) {
            return Ok(());
        }
        let returns = windows::returns_to_agent(&self.view, &cmd.action);
        match cmd.action {
            Action::Review(request, Review::Save(text)) => request.save(
                &conn.identity,
                &conn.channel,
                &self.view,
                text,
                &mut self.documents.reviews,
            ),
            Action::Draw(id, hash) => self.documents.draw(conn, &mut self.view, id, hash),
            Action::Viewport(id, report) => self.documents.report(conn, &self.view, id, report),
            Action::Zoom(zoom) => self.adjust_scale(conn, zoom).await?,
            Action::FocusAsset {
                id,
                index,
                token,
                request,
            } => {
                self.documents
                    .focus_asset(conn, &mut self.view, id, index, token, request)
                    .await;
            }
            Action::OpenDocument(name, line) => {
                self.documents
                    .open(conn, &mut self.view, name, line)
                    .await?;
                self.move_keyboard(conn, None, returns).await?
            }
            Action::OpenGallery(folder) => {
                self.documents
                    .open_gallery(conn, &mut self.view, folder)
                    .await?;
                self.move_keyboard(conn, None, returns).await?
            }
            Action::OpenLocation(location) => {
                self.documents
                    .locate(conn, &mut self.view, &location)
                    .await?;
                self.move_keyboard(conn, None, returns).await?
            }
            action @ (Action::NewShell
            | Action::Select(_)
            | Action::Reorder(..)
            | Action::Close(_)) => {
                let chosen = windows::apply(conn, &mut self.view, action).await?;
                self.move_keyboard(conn, chosen, returns).await?
            }
            action @ (Action::Activate(_)
            | Action::Click(_)
            | Action::Mouse(..)
            | Action::Review(_, Review::Send(_))
            | Action::Guide(_)
            | Action::Write(..)) => {
                self.terminals
                    .action(conn, &mut self.view, cmd.scope, action)
                    .await?
            }
        }
        Ok(())
    }

    /// Gives the keyboard to the terminal the person chose, or back to the agent once the active
    /// terminal is hidden.
    async fn move_keyboard(
        &mut self,
        conn: &mut Connection,
        chosen: Option<String>,
        returns: bool,
    ) -> Result<(), Status> {
        if chosen.is_none() && !returns {
            return Ok(());
        }
        self.snapshot(conn, None, false).await?;
        let hidden = self.view.selected_tab() != Some(self.view.active.as_str());
        let agent = (returns && hidden).then(|| self.view.chrome.terminal.clone());
        self.terminals
            .sync(
                conn,
                &mut self.view,
                Sync::Update,
                chosen.or(agent).as_deref(),
            )
            .await
    }

    fn publish(&mut self, views: &watch::Sender<Arc<View>>, change: Change) -> bool {
        let next = match change {
            Change::Ignored => return true,
            Change::Screen => views.borrow().clone(),
            Change::Structural => {
                self.terminals.publish(&mut self.view);
                #[cfg(test)]
                burst::count(|c| c.snapshots += 1);
                Arc::new(self.view.clone())
            }
        };
        views.send(next).is_ok()
    }

    async fn terminal_event(
        &mut self,
        conn: &mut impl terminals::TerminalRpc,
        event: &v1::Event,
    ) -> Result<Change, Status> {
        let Some(payload) = &event.payload else {
            return Ok(Change::Ignored);
        };
        let change = self.terminals.event(conn, &mut self.view, payload).await?;
        if change != Change::Ignored {
            self.after = self.after.max(event.seq);
        }
        Ok(change)
    }

    async fn update(&mut self, conn: &mut Connection, event: v1::Event) -> Result<Change, Status> {
        let change = self.terminal_event(conn, &event).await?;
        if change != Change::Ignored {
            return Ok(change);
        }
        let previous = self.view.chrome.slug.clone();
        if self.apply(conn, event).await? {
            let switched = previous != self.view.chrome.slug;
            self.terminals
                .sync(
                    conn,
                    &mut self.view,
                    if switched { Sync::Enter } else { Sync::Update },
                    None,
                )
                .await?;
            return Ok(Change::Structural);
        }
        Ok(Change::Ignored)
    }

    async fn enter(&mut self, conn: &mut Connection, slug: String) -> Result<(), Status> {
        self.view.notice = None;
        let result = match self.view.mode {
            Mode::Normal if slug.is_empty() => {
                async {
                    SessionServiceClient::new(conn.channel.clone())
                        .show_dashboard(
                            conn.identity
                                .request(v1::SessionServiceShowDashboardRequest {}),
                        )
                        .await?;
                    self.refresh(conn).await
                }
                .await
            }
            _ if slug.is_empty() => self.snapshot(conn, Some(slug), true).await,
            Mode::Normal | Mode::Fixture => self.show(conn, slug).await,
        };
        if let Err(error) = result {
            // Show can report an application refusal as Unknown. Verify the old view still owns the connection.
            if qrouton_rpc::transient(&error)
                && !(error.code() == Code::Unknown
                    && conn
                        .snapshot(None)
                        .await?
                        .chrome
                        .is_some_and(|c| c.slug == self.view.chrome.slug))
            {
                return Err(error);
            }
            let reason = match error.code() {
                Code::NotFound => "This session is no longer available.".into(),
                _ => error.message().to_owned(),
            };
            self.view.choice = Some(ChoiceResult::Rejected(reason));
            return Ok(());
        }
        self.terminals
            .sync(conn, &mut self.view, Sync::Enter, None)
            .await?;
        self.view.choice = Some(ChoiceResult::Opened);
        Ok(())
    }

    /// Enters the session a new window was opened on. One that has gone, or that will not
    /// open, leaves the dashboard.
    async fn begin(&mut self, conn: &mut Connection, slug: String) -> Result<(), Status> {
        let notice = self.view.notice.take();
        let entered = self.enter(conn, slug).await;
        self.view.notice = notice;
        self.view.choice = None;
        entered
    }

    fn invalidate_rpc(&mut self) {
        if let Some(rpc) = self.view.rpc.take() {
            rpc.live.expire();
        }
    }

    async fn leave(&mut self, conn: &mut Connection) {
        self.invalidate_rpc();
        let clear = self.documents.hide(conn);
        let _ = timeout(
            Duration::from_millis(450),
            self.terminals.shutdown(conn, &mut self.view),
        )
        .await;
        self.terminals.forget();
        if let Some(clear) = clear {
            let _ = timeout(Duration::from_millis(100), clear).await;
        }
    }
}

/// Brings back the daemon while the window goes on being answered. It returns nothing
/// once the window has gone.
async fn revive(
    endpoint: &mut Endpoint,
    session: &mut Session,
    choices: &mut watch::Receiver<Choice>,
    actions: &mut mpsc::Receiver<Command>,
    shutdown: &mut watch::Receiver<bool>,
    views: &watch::Sender<Arc<View>>,
) -> Option<Result<std::path::PathBuf, Status>> {
    session.view.status = State::Restarting;
    let mut revived = std::pin::pin!(endpoint.revive());
    loop {
        if !session.publish(views, Change::Structural) {
            return None;
        }
        tokio::select! {
            _=shutdown.changed()=>return None,
            result=&mut revived=>return Some(result),
            Some(cmd)=actions.recv()=>if cmd.action.typed() {
                session.view.notice=Some(strings::CANCELLED.into());
            },
            changed=choices.changed()=>{
                changed.ok()?;
                session.view.selection=choices.borrow_and_update().selection;
                session.view.choice=None;
            }
        }
    }
}

async fn run(
    mut endpoint: Endpoint,
    mut session: Session,
    mut choices: watch::Receiver<Choice>,
    mut actions: mpsc::Receiver<Command>,
    mut sizes: Slots<watch::Receiver<Resize>>,
    mut orders: mpsc::UnboundedReceiver<link::Order>,
    mut shutdown: watch::Receiver<bool>,
    views: watch::Sender<Arc<View>>,
) {
    session.view.notice = endpoint.notice.take();
    let mut first = endpoint.session.take();
    let mut retries = 0;
    let mut connected_since = None;
    const BACKOFF: [u64; 3] = [300, 900, 2400];
    let mut connection: Option<Connection> = None;
    let mut resume: Option<String> = None;
    loop {
        let mut change = Change::Structural;
        let result = if let Some(conn) = &mut connection {
            tokio::select! {
                _=shutdown.changed()=>break,
                command = choices.changed() => {
                    if command.is_err() { break; }
                    let choice = choices.borrow_and_update().clone();
                    session.view.selection = choice.selection;
                    session.view.choice = None;
                    match choice.slug {
                        Some(slug) if choice.epoch == session.view.epoch => bounded(session.enter(conn,slug)).await,
                        _ => Ok(()),
                    }
                }
                Some(cmd)=actions.recv()=>{
                    change=cmd.action.change();
                    let typed=cmd.action.typed();
                    let result=bounded(session.action(conn,cmd)).await;
                    if typed && result.is_err() {
                        session.view.notice=Some(strings::CANCELLED.into());
                    }
                    result
                },
                ()=endpoint.changed(&mut orders)=>continue,
                changed=session.documents.receive(&mut session.view)=>{
                    if !changed {continue;}
                    Ok(())
                },
                result=session.terminals.written()=>{
                    change=session.terminals.finish_write(conn,&mut session.view,result);
                    Ok(())
                },
                Some((target,size))=sizes.next()=>{
                    bounded(session.terminals.resize_driver(conn,&mut session.view,&target,size)).await
                }
                message = conn.stream.message() => {
                    match message {
                        Ok(Some(reply)) => {
                            let Some(event) = reply.event else {continue};
                            match bounded(session.update(conn,event)).await {
                                Ok(Change::Ignored) => continue,
                                Ok(next) => { change = next; Ok(()) },
                                Err(err) => Err(err),
                            }
                        }
                        Ok(None) => Err(Status::unavailable(strings::CLOSED)),
                        Err(err) => Err(err),
                    }
                }
            }
        } else if endpoint.waiting().is_some() {
            Err(Status::unavailable(strings::CLOSED))
        } else {
            let mut found = tokio::select! {
                _=shutdown.changed()=>break,
                found=bounded(endpoint.resolve(session.view.epoch!=0))=>found,
            };
            let lost = found.as_ref().is_err_and(qrouton_rpc::transient);
            if lost && session.identity.is_some() && endpoint.revives() {
                let revived = revive(
                    &mut endpoint,
                    &mut session,
                    &mut choices,
                    &mut actions,
                    &mut shutdown,
                    &views,
                );
                let Some(revived) = revived.await else { return };
                retries = 0;
                found = revived;
            }
            tokio::select! {
                _=shutdown.changed()=>break,
                opened=bounded(async { session.connect(&found?).await })=>match opened {
                    Ok(conn)=>{
                        if session.view.chrome.slug.is_empty() {resume=None;}
                        let conn=connection.insert(conn);
                        let synced=bounded(session.terminals.sync(conn,&mut session.view,Sync::Reconnect,resume.as_deref())).await;
                        match first.take() {
                            Some(slug) if synced.is_ok()=>bounded(session.begin(conn,slug)).await,
                            _=>synced,
                        }
                    }
                    Err(err)=>Err(err),
                }
            }
        };
        let mut retry_at = None;
        match result {
            Ok(()) => {
                connected_since.get_or_insert_with(tokio::time::Instant::now);
                session.view.status = State::Connected;
            }
            Err(error) => {
                if let Some(mut conn) = connection.take() {
                    // With terminals on screen, an empty name means that typing was paused.
                    if !session.view.active.is_empty() || !session.view.panes.is_empty() {
                        resume = Some(session.view.active.clone());
                    }
                    session.leave(&mut conn).await;
                }
                if let Some(start) = connected_since.take() {
                    let time = start.elapsed();
                    if time >= Duration::from_secs(5) {
                        retries = 0;
                    }
                    endpoint.disconnected(time, &error);
                }
                let waiting = endpoint.waiting();
                let retry = if endpoint.persistent() {
                    waiting.is_none()
                } else {
                    session.identity.is_some() && retries < BACKOFF.len()
                };
                if retry && qrouton_rpc::transient(&error) {
                    let pause = BACKOFF[retries.min(BACKOFF.len() - 1)];
                    retry_at = Some(tokio::time::Instant::now() + Duration::from_millis(pause));
                    retries += 1;
                }
                let machine = &session.view.machine;
                session.view.status = waiting.unwrap_or_else(|| {
                    State::Error(match machine.host() {
                        Some(host) if retry_at.is_some() => {
                            strings::link_down(host, true, error.message())
                        }
                        _ => error.message().to_owned(),
                    })
                });
            }
        }
        session.view.link = endpoint.news();
        loop {
            if !session.publish(&views, change) {
                if let Some(conn) = &mut connection {
                    session.leave(conn).await;
                }
                return;
            }
            if connection.is_some() {
                break;
            }
            tokio::select! {
                _=shutdown.changed()=>return,
                Some(cmd)=actions.recv()=>{
                    if cmd.action.typed() {
                        session.view.notice=Some(strings::CANCELLED.into());
                    }
                    continue
                },
                result=choices.changed()=>if result.is_err(){return},
                ()=endpoint.changed(&mut orders)=>{
                    session.view.link=endpoint.news();
                    let Some(status)=endpoint.waiting() else {break};
                    session.view.status=status;
                    continue
                },
                _=async {tokio::time::sleep_until(retry_at.unwrap()).await}, if retry_at.is_some()=>break,
            }
            let choice = choices.borrow_and_update();
            session.view.selection = choice.selection;
            session.view.choice = None;
            if choice.slug.is_none() {
                retries = 0;
                endpoint.retry();
                break;
            }
        }
    }
    if let Some(conn) = &mut connection {
        session.leave(conn).await;
    }
}
impl View {
    fn command_result<T>(&mut self, result: Result<T, Status>) -> Result<Option<T>, Status> {
        match result {
            Ok(value) => Ok(Some(value)),
            Err(error) if !qrouton_rpc::transient(&error) => {
                self.notice = Some(error.message().to_owned());
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }

    /// Every document with an icon of its own, the likeliest owner of a shared path first.
    pub(crate) fn document_entries(
        &self,
    ) -> impl Iterator<Item = &qrouton_rpc::v1::SessionDocument> {
        self.chrome
            .documents
            .iter()
            .chain(
                self.chrome
                    .repository_documents
                    .iter()
                    .flat_map(|repo| &repo.documents),
            )
            .chain(self.tree.nodes.iter().flat_map(|node| &node.documents))
    }

    pub(crate) fn has_document(&self, path: &str) -> bool {
        self.document_entries()
            .any(|document| document.path == path)
            || self
                .chrome
                .todo_documents
                .iter()
                .any(|document| document.path == path)
    }

    /// Whether an open tab shows a document the reader draws.
    pub(crate) fn document_tab(&self, id: &str) -> bool {
        self.surfaces
            .tabs
            .iter()
            .any(|t| t.kind == "document" && t.id == id && t.format != "assets")
            && self.documents.get(id).is_none_or(|d| d.format != "assets")
    }

    pub fn can_close(&self, id: &str) -> bool {
        self.surfaces.tabs.iter().any(|t| t.id == id && !t.pinned)
    }
    pub fn current(&self) -> Option<&Pane> {
        self.panes.iter().find(|p| p.target.id == self.active)
    }

    pub(crate) fn selected_kind(&self) -> &str {
        let selected = self.selected_tab().unwrap_or_default();
        self.surfaces
            .tabs
            .iter()
            .find(|t| t.id == selected)
            .map(|t| t.kind.as_str())
            .unwrap_or("overview")
    }

    pub fn selected_tab(&self) -> Option<&str> {
        if self.surfaces.selected.is_empty() {
            self.surfaces.tabs.first().map(|tab| tab.id.as_str())
        } else {
            Some(&self.surfaces.selected)
        }
    }

    pub(crate) fn accepts(&self, next: &View) -> bool {
        next.epoch >= self.epoch && next.selection >= self.selection
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn superseded_selection_and_old_connection_cannot_replace_the_visible_view() {
        let mut visible = View::default();
        let first = Choice::next(&mut visible, Some("first".into()));
        let mut delayed = visible.clone();
        let latest = Choice::next(&mut visible, Some("second".into()));
        assert!(latest.selection > first.selection);
        assert!(!visible.accepts(&delayed));
        delayed.selection = latest.selection;
        visible.epoch += 1;
        assert!(!visible.accepts(&delayed));
        delayed.epoch = visible.epoch;
        assert!(visible.accepts(&delayed));
    }

    #[tokio::test]
    async fn a_selection_queued_during_disconnect_does_not_trigger_a_retry() {
        let (commands, mut updates, worker) =
            channels(std::path::PathBuf::new().into(), Mode::Normal);
        let mut visible = View::default();
        commands
            .choices
            .send_replace(Choice::next(&mut visible, Some("pending".into())));
        let worker = tokio::spawn(worker);
        let failure = timeout(
            Duration::from_secs(2),
            updates.wait_for(|v| v.selection == 1),
        )
        .await
        .unwrap()
        .unwrap()
        .clone();
        assert!(matches!(failure.status, State::Error(_)));
        assert_eq!(failure.epoch, 1);
        assert!(visible.accepts(&failure));
        visible
            .documents
            .insert("review".into(), v1::Document::default().into());
        let target = Target {
            id: "provider".into(),
            lifetime: "original".into(),
            generation: 1,
            revision: 1,
        };
        let receipt = commands.review(&visible, "review", Review::Send(target));
        assert!(
            timeout(Duration::from_secs(2), receipt)
                .await
                .unwrap()
                .is_err()
        );
        commands
            .choices
            .send_replace(Choice::next(&mut visible, None));
        let retry = timeout(
            Duration::from_secs(2),
            updates.wait_for(|v| v.selection == 2),
        )
        .await
        .unwrap()
        .unwrap()
        .clone();
        assert_eq!(retry.epoch, 2);
        drop(commands);
        worker.await.unwrap();
    }

    fn linked(dir: &Path, script: &str) -> Endpoint {
        let launcher = crate::link::tests::scripted(dir, script);
        Endpoint::linked(&dir.join("link-1-ab.grpc"), "forge", launcher, None)
    }

    async fn seen(
        updates: &mut watch::Receiver<Arc<View>>,
        ready: impl Fn(&View) -> bool,
    ) -> Arc<View> {
        let wait = updates.wait_for(|v| ready(v));
        let view = timeout(Duration::from_secs(20), wait).await;
        view.expect("the window never got there").unwrap().clone()
    }

    // Catches ssh's words changed on their way to the window, a Try now that does not
    // reach the link, and a remote window that looks for a daemon here.
    #[tokio::test]
    async fn a_remote_window_shows_what_the_link_says_until_it_tries_again() {
        let dir = tempfile::tempdir().unwrap();
        let endpoint = linked(
            dir.path(),
            r#"[ "$1" = connect ] || { echo "$*" >> "$0.wrong"; exit 1; }
read -r try
say '{"format":1,"kind":"state","state":"stopped","text":"a: Permission denied.","tried":true}'
read -r try
say '{"format":1,"kind":"state","state":"retrying","text":"No route to host","tried":true}'
read -r end"#,
        );
        let (commands, mut updates, worker) = channels(endpoint, Mode::Normal);
        assert_eq!(updates.borrow().machine.host(), Some("forge"));
        let worker = tokio::spawn(worker);
        let says = |v: &View, want: &str| matches!(&v.status, State::Error(e) if e == want);
        let first = "Not connected to forge.\n\na: Permission denied.";
        let view = seen(&mut updates, |v| says(v, first)).await;
        assert_eq!(view.epoch, 0);
        let _ = commands.link.send(link::Order::Try { ask: true });
        let second = "Lost the connection to forge. Trying again.\n\nNo route to host";
        let view = seen(&mut updates, |v| says(v, second)).await;
        assert_eq!(view.machine.host(), Some("forge"));
        commands.shutdown();
        worker.await.unwrap();
        assert!(!dir.path().join("qrouton.wrong").exists());
    }

    // Catches the local limit of three attempts leaving a remote window dead while
    // its link is up.
    #[tokio::test]
    async fn a_remote_window_goes_on_attaching_while_its_link_is_up() {
        let dir = tempfile::tempdir().unwrap();
        let script = format!(
            r#"read -r try
say '{{"format":1,"kind":"state","state":"up","socket":"{}/link-1-ab.grpc","tried":true}}'
read -r end"#,
            dir.path().display()
        );
        let endpoint = linked(dir.path(), &script);
        let (commands, mut updates, worker) = channels(endpoint, Mode::Normal);
        let worker = tokio::spawn(worker);
        seen(&mut updates, |v| v.epoch > 4).await;
        commands.shutdown();
        worker.await.unwrap();
    }

    // Catches a closing window that waits for its launcher, or that kills it and so
    // frees the launch lock while a daemon is still booting.
    #[tokio::test]
    async fn closing_a_window_leaves_its_launcher_to_finish() {
        let dir = tempfile::tempdir().unwrap();
        let script = r#"touch "$0.began"; sleep 1; touch "$0.done""#;
        let launcher = crate::link::tests::scripted(dir.path(), script);
        let mut endpoint = Endpoint::published(dir.path().join("old.grpc"), launcher, None);
        let mut session = Session::new(Mode::Normal, Machine::default());
        let (_choices, mut choices) = watch::channel(Choice::default());
        let (_actions, mut actions) = mpsc::channel(1);
        let (stop, mut shutdown) = watch::channel(false);
        let (views, _updates) = watch::channel(Arc::new(View::default()));
        let exists = |name: &str| dir.path().join(name).exists();
        let until = async |name: &str| {
            while !exists(name) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        let revived = revive(
            &mut endpoint,
            &mut session,
            &mut choices,
            &mut actions,
            &mut shutdown,
            &views,
        );
        let closes = async {
            until("qrouton.began").await;
            stop.send_replace(true);
        };
        let (revived, ()) = tokio::join!(revived, closes);
        assert!(revived.is_none() && !exists("qrouton.done"));
        let finished = timeout(Duration::from_secs(10), until("qrouton.done"));
        finished.await.expect("the launcher was killed");
    }

    // Catches a key pressed as the connection drops that vanishes without a warning.
    #[tokio::test]
    async fn typing_that_arrives_after_a_disconnect_warns() {
        let endpoint = Endpoint::from(std::path::PathBuf::new());
        let (commands, mut updates, worker) = channels(endpoint, Mode::Normal);
        let worker = tokio::spawn(worker);
        let view = seen(&mut updates, |v| matches!(v.status, State::Error(_))).await;
        assert_eq!(view.notice, None);
        let target = Target {
            id: "provider".into(),
            lifetime: "original".into(),
            generation: 1,
            revision: 1,
        };
        assert!(commands.send(&view, Action::Write(target, b"x".to_vec())));
        let warned = |v: &View| v.notice.as_deref() == Some(strings::CANCELLED);
        seen(&mut updates, warned).await;
        commands.shutdown();
        worker.await.unwrap();
    }

    #[test]
    fn only_a_named_unpinned_tab_can_be_closed() {
        let mut view = View::default();
        for (id, kind, pinned) in [
            ("overview", "terminal", true),
            ("doc", "document", false),
            ("shell", "terminal", false),
        ] {
            view.surfaces.tabs.push(v1::Tab {
                id: id.into(),
                kind: kind.into(),
                pinned,
                ..Default::default()
            });
        }
        assert!(!view.can_close("overview"));
        assert!(view.can_close("doc"));
        assert!(!view.can_close("missing"));
        assert!(view.can_close("shell"));
    }

    #[gpui::test]
    fn switcher_dispatches_the_chosen_slug_and_rejects_filtered_pointer_actions(
        cx: &mut gpui::TestAppContext,
    ) {
        use crate::{commands::Intent, window::Workbench};
        let (commands, _, _task) = channels(std::path::PathBuf::new().into(), Mode::Fixture);
        let choices = commands.choices.clone();
        let mut view = View {
            status: State::Connected,
            ..Default::default()
        };
        let row = |slug: &str| v1::SessionRow {
            slug: slug.into(),
            ..Default::default()
        };
        view.chrome.sessions.push(row("second"));
        let (sender, updates) = watch::channel(Arc::new(view));
        let (root, cx) =
            cx.add_window_view(|window, cx| Workbench::new(commands, updates, window, cx));
        cx.update(|window, cx| root.update(cx, |w, cx| w.run(Intent::Switch, window, cx)));
        sender.send_modify(|v| Arc::make_mut(v).chrome.sessions.insert(0, row("new")));
        cx.run_until_parked();
        sender.send_modify(|v| Arc::make_mut(v).chrome.sessions.push(row("last")));
        cx.run_until_parked();
        cx.simulate_keystrokes("enter");
        assert_eq!(choices.borrow().slug.as_deref(), Some("second"));
        sender.send_modify(|v| {
            let v = Arc::make_mut(v);
            v.selection = 1;
            v.choice = Some(ChoiceResult::Rejected("Unavailable".into()));
        });
        cx.run_until_parked();
        cx.update(|window, cx| root.update(cx, |w, cx| w.run(Intent::Switch, window, cx)));
        cx.simulate_keystrokes("s e c");
        cx.update(|window, cx| {
            root.update(cx, |w, cx| w.run(Intent::Choose("new".into()), window, cx))
        });
        sender.send_modify(|v| {
            Arc::make_mut(v).chrome.sessions.remove(1);
        });
        cx.run_until_parked();
        cx.simulate_keystrokes("enter");
        assert_eq!(choices.borrow().selection, 1);
        assert!(root.read_with(cx, |w, _| w.searching()));
    }

    #[gpui::test]
    fn overflow_pins_overview_and_reveals_the_selected_gallery_between_fixed_controls(
        cx: &mut gpui::TestAppContext,
    ) {
        use crate::window::Workbench;
        use gpui::{point, px, size};
        let (mut commands, _, _task) = channels(std::path::PathBuf::new().into(), Mode::Fixture);
        let (actions, mut sent) = mpsc::channel(16);
        commands.actions = actions;
        let mut view = View {
            status: State::Connected,
            ..Default::default()
        };
        view.chrome.slug = "first".into();
        view.surfaces.tabs = (0..10)
            .map(|i| v1::Tab {
                id: format!("t{i}"),
                label: match i {
                    0 => "Overview",
                    9 => "GPUI critique",
                    _ => "Verify Overview order",
                }
                .into(),
                pinned: i == 0,
                kind: match i {
                    0 => "overview",
                    1..=4 => "terminal",
                    _ => "document",
                }
                .into(),
                status: match i {
                    1..=3 => "failed",
                    4 => "waiting",
                    _ => "",
                }
                .into(),
                format: if i == 9 { "assets" } else { "" }.into(),
                ..Default::default()
            })
            .collect();
        view.surfaces.selected = "t9".into();
        let (sender, updates) = watch::channel(Arc::new(view));
        let (root, cx) =
            cx.add_window_view(|window, cx| Workbench::new(commands, updates, window, cx));
        let draw =
            |cx: &mut gpui::VisualTestContext| cx.update(|window, cx| window.draw(cx).clear(cx));
        let handle = root.read_with(cx, |w, _| w.strip_scroll.clone());
        for width in [514., 480., 544.] {
            cx.simulate_resize(size(px(width), px(860.)));
            cx.run_until_parked();
            draw(cx);
            let fixed = |cx: &mut gpui::VisualTestContext| {
                ["t0", "tabs-menu", "shell"].map(|id| cx.debug_bounds(id).unwrap())
            };
            let bounds = fixed(cx);
            assert_eq!(
                bounds[0].size.width,
                px(if width < 484. { 34. } else { 105. })
            );
            assert_eq!(root.read_with(cx, |w, _| w.strip.hidden(&w.view)), 4);
            let strip = cx.debug_bounds("scrolling-tabs").unwrap();
            let gallery = cx.debug_bounds("t9").unwrap();
            assert!(handle.offset().x < px(0.));
            assert!(
                gallery.left() >= strip.left() && gallery.right() <= strip.right(),
                "{gallery:?} vs {strip:?}"
            );
            for x in [px(0.), -handle.max_offset().x] {
                handle.set_offset(point(x, px(0.)));
                draw(cx);
                assert_eq!(handle.offset().x, x);
                assert_eq!(fixed(cx), bounds);
                cx.simulate_click(bounds[0].center(), Default::default());
                assert!(matches!(sent.try_recv().unwrap().action,Action::Select(id) if id=="t0"));
            }
            for first in [true, false] {
                sender.send_modify(|v| Arc::make_mut(v).surfaces.tabs.swap(1, 9));
                cx.run_until_parked();
                draw(cx);
                assert_eq!(handle.offset().x == px(0.), first);
                assert_eq!(fixed(cx), bounds);
            }
            sender.send_modify(|v| Arc::make_mut(v).surfaces.selected = "t1".into());
            cx.run_until_parked();
            draw(cx);
            assert_eq!(handle.offset().x, px(0.));
            cx.simulate_click(bounds[1].center(), Default::default());
            draw(cx);
            assert!(cx.debug_bounds("menu-t5").is_some());
            cx.simulate_keystrokes("home");
            draw(cx);
            cx.simulate_keystrokes("enter");
            cx.simulate_event(gpui::KeyUpEvent {
                keystroke: gpui::Keystroke::parse("enter").unwrap(),
            });
            assert!(matches!(sent.try_recv().unwrap().action,Action::Select(id) if id=="t5"));
            sender.send_modify(|v| Arc::make_mut(v).surfaces.selected = "t5".into());
            cx.run_until_parked();
            draw(cx);
            assert!(handle.offset().x < px(0.));
            sender.send_modify(|v| Arc::make_mut(v).surfaces.selected = "t9".into());
            cx.run_until_parked();
            draw(cx);
            assert!(handle.offset().x < px(0.));
        }
    }

    #[gpui::test]
    fn overflow_rejects_stale_rows_closes_background_tabs_and_confirms_live_stops(
        cx: &mut gpui::TestAppContext,
    ) {
        use crate::window::Workbench;
        let (mut commands, _, _task) = channels(std::path::PathBuf::new().into(), Mode::Fixture);
        let (actions, mut sent) = mpsc::channel(8);
        commands.actions = actions;
        let mut view = View {
            status: State::Connected,
            ..Default::default()
        };
        view.chrome.slug = "first".into();
        view.surfaces.tabs = (0..10)
            .map(|i| v1::Tab {
                id: format!("doc-{i}"),
                label: format!("Report {i}"),
                kind: if i == 0 { "overview" } else { "document" }.into(),
                pinned: i == 0,
                ..Default::default()
            })
            .collect();
        view.surfaces.selected = "doc-9".into();
        let (sender, updates) = watch::channel(Arc::new(view));
        let (_root, cx) =
            cx.add_window_view(|window, cx| Workbench::new(commands, updates, window, cx));
        let position = |cx: &mut gpui::VisualTestContext, id: &'static str| {
            cx.update(|window, cx| window.draw(cx).clear(cx));
            cx.debug_bounds(id).unwrap().center()
        };
        let menu = position(cx, "tabs-menu");
        cx.simulate_click(menu, Default::default());
        let stale = position(cx, "menu-doc-5");
        cx.simulate_mouse_down(stale, gpui::MouseButton::Middle, Default::default());
        sender.send_modify(|view| Arc::make_mut(view).surfaces.tabs[5].id = "changed".into());
        cx.run_until_parked();
        position(cx, "menu-changed");
        cx.simulate_mouse_up(stale, gpui::MouseButton::Middle, Default::default());
        assert!(sent.is_empty());
        let target = position(cx, "menu-doc-6");
        cx.simulate_mouse_down(target, gpui::MouseButton::Left, Default::default());
        sender.send_modify(|view| Arc::make_mut(view).surfaces.tabs[6].id = "replacement".into());
        cx.run_until_parked();
        let replacement = position(cx, "menu-replacement");
        cx.simulate_mouse_up(target, gpui::MouseButton::Left, Default::default());
        assert!(sent.is_empty());
        cx.simulate_click(replacement, Default::default());
        assert!(
            matches!(sent.try_recv().unwrap().action, Action::Select(id) if id == "replacement")
        );
        use gpui::MouseButton::{Left, Middle};
        cx.simulate_resize(gpui::size(gpui::px(2300.), gpui::px(900.)));
        cx.run_until_parked();
        let menu = position(cx, "tabs-menu");
        cx.simulate_click(menu, Default::default());
        for (row, button, expected) in [
            ("menu-replacement", Middle, "replacement"),
            ("menu-close-changed", Left, "changed"),
        ] {
            assert!(cx.debug_bounds("menu-doc-0").is_none());
            let point = position(cx, row);
            cx.simulate_mouse_move(point, None, Default::default());
            cx.simulate_mouse_down(point, button, Default::default());
            cx.simulate_mouse_up(point, button, Default::default());
            assert!(matches!(sent.try_recv().unwrap().action,Action::Close(id) if id==expected));
            assert!(sent.is_empty());
            assert!(_root.read_with(cx, |w, _| w.view.selected_tab() == Some("doc-9")));
        }
        sender.send_modify(|view| {
            let shell = &mut Arc::make_mut(view).surfaces.tabs[7];
            shell.kind = "terminal".into();
            shell.status = "running".into();
        });
        cx.run_until_parked();
        for choice in ["keep", "stop"] {
            let point = position(cx, "menu-doc-7");
            cx.simulate_mouse_down(point, Middle, Default::default());
            cx.simulate_mouse_up(point, Middle, Default::default());
            let point = position(cx, choice);
            assert!(sent.is_empty());
            cx.simulate_click(point, Default::default());
            if choice == "stop" {
                assert!(matches!(sent.try_recv().unwrap().action,Action::Close(id) if id=="doc-7"));
            }
            assert!(sent.is_empty());
        }
        cx.simulate_keystrokes("escape");
        let start = position(cx, "doc-9");
        let target = position(cx, "doc-1");
        let home = position(cx, "doc-0");
        for (from, to, expected) in [
            (start, target, Some(("doc-9", 1))),
            (target, start, Some(("doc-1", 9))),
            (start, home, None),
            (home, target, None),
        ] {
            cx.simulate_mouse_down(from, Left, Default::default());
            cx.simulate_mouse_move(to, Some(Left), Default::default());
            cx.run_until_parked();
            cx.simulate_mouse_up(to, Left, Default::default());
            if let Some((source, dest)) = expected {
                assert!(
                    matches!(sent.try_recv().unwrap().action, Action::Reorder(id, index) if id == source && index == dest),
                    "{source} -> {dest}"
                );
            }
            assert!(sent.is_empty());
        }
        for point in [home, target] {
            cx.simulate_mouse_down(point, Middle, Default::default());
            cx.simulate_mouse_up(point, Middle, Default::default());
        }
        assert!(matches!(sent.try_recv().unwrap().action, Action::Close(id) if id == "doc-1"));
        cx.simulate_mouse_down(start, Left, Default::default());
        cx.simulate_mouse_move(target, Some(Left), Default::default());
        sender.send_modify(|view| Arc::make_mut(view).selection += 1);
        cx.run_until_parked();
        cx.simulate_mouse_up(target, Left, Default::default());
        assert!(sent.is_empty());
    }

    #[gpui::test]
    fn filtered_overflow_preserves_scroll_across_removal_and_confirmed_stop_until_it_empties(
        cx: &mut gpui::TestAppContext,
    ) {
        use crate::window::Workbench;
        use gpui::{MouseButton, point, px};
        let (mut commands, _, _task) = channels(std::path::PathBuf::new().into(), Mode::Fixture);
        let (actions, mut sent) = mpsc::channel(8);
        commands.actions = actions;
        let mut view = View {
            status: State::Connected,
            ..Default::default()
        };
        view.chrome.slug = "first".into();
        view.surfaces.tabs = (0..35)
            .map(|i| v1::Tab {
                id: format!("t{i}"),
                label: if i == 10 {
                    "Excluded".into()
                } else {
                    format!("Report {i}")
                },
                pinned: i == 0,
                kind: match i {
                    0 => "overview",
                    13 => "terminal",
                    _ => "document",
                }
                .into(),
                status: if i == 13 { "running" } else { "" }.into(),
                ..Default::default()
            })
            .collect();
        view.surfaces.selected = "t1".into();
        let (sender, updates) = watch::channel(Arc::new(view));
        let (root, cx) =
            cx.add_window_view(|window, cx| Workbench::new(commands, updates, window, cx));
        let draw = |cx: &mut gpui::VisualTestContext| cx.update(|w, cx| w.draw(cx).clear(cx));
        draw(cx);
        let key = cx.debug_bounds("tabs-menu").unwrap().center();
        cx.simulate_click(key, Default::default());
        draw(cx);
        cx.simulate_keystrokes("r e p");
        draw(cx);
        root.read_with(cx, |w, _| w.menu_scroll.set_offset(point(px(0.), px(-90.))));
        draw(cx);
        for (row, target, button) in [
            ("menu-close-t11", "t11", MouseButton::Left),
            ("menu-t12", "t12", MouseButton::Middle),
            ("menu-t13", "t13", MouseButton::Middle),
        ] {
            let at = cx.debug_bounds(row).unwrap().center();
            cx.simulate_mouse_move(at, None, Default::default());
            cx.simulate_mouse_down(at, button, Default::default());
            cx.simulate_mouse_up(at, button, Default::default());
            if target == "t13" {
                draw(cx);
                let stop = cx.debug_bounds("stop").unwrap().center();
                cx.simulate_click(stop, Default::default());
            }
            assert!(matches!(sent.try_recv().unwrap().action,Action::Close(id) if id==target));
            sender.send_modify(|view| Arc::make_mut(view).surfaces.tabs.retain(|t| t.id != target));
            cx.run_until_parked();
            draw(cx);
            assert!(cx.debug_bounds("menu-search").is_some());
            assert!(cx.debug_bounds("menu-t10").is_none());
            assert!(cx.debug_bounds(row).is_none());
            root.read_with(cx, |w, _| {
                assert_eq!(w.view.selected_tab(), Some("t1"));
                assert_eq!(w.menu_query, "rep");
                assert_eq!(w.menu_scroll.offset().y, px(-90.));
            });
        }
        sender.send_modify(|view| Arc::make_mut(view).surfaces.tabs.truncate(2));
        cx.run_until_parked();
        draw(cx);
        assert!(cx.debug_bounds("popover").is_none());
        assert!(sent.is_empty());
    }

    #[gpui::test]
    fn repository_menu_rejects_replaced_leaves_and_opens_the_current_full_path(
        cx: &mut gpui::TestAppContext,
    ) {
        use crate::window::Workbench;
        let (mut commands, _, _task) = channels(std::path::PathBuf::new().into(), Mode::Fixture);
        let (actions, mut sent) = mpsc::channel(8);
        commands.actions = actions;
        let mut view = View {
            status: State::Connected,
            ..Default::default()
        };
        view.chrome.slug = "first".into();
        view.chrome
            .repository_documents
            .push(v1::RepositoryDocuments {
                name: "project".into(),
                documents: vec![v1::SessionDocument {
                    name: "Readme".into(),
                    path: "project/old.md".into(),
                    ..Default::default()
                }],
            });
        let (sender, updates) = watch::channel(Arc::new(view));
        let (_root, cx) =
            cx.add_window_view(|window, cx| Workbench::new(commands, updates, window, cx));
        let position = |cx: &mut gpui::VisualTestContext, id: &'static str| {
            cx.update(|window, cx| window.draw(cx).clear(cx));
            cx.debug_bounds(id).unwrap().center()
        };
        sender.send_modify(|view| {
            let view = Arc::make_mut(view);
            view.surfaces.tabs.push(v1::Tab {
                id: "home".into(),
                kind: "overview".into(),
                pinned: true,
                ..Default::default()
            });
            view.chrome.documents.push(v1::SessionDocument {
                name: "P9-project.md".into(),
                path: "plans/project.md".into(),
                kind: "plan".into(),
                id: "P9".into(),
                ..Default::default()
            });
        });
        cx.simulate_resize(gpui::size(gpui::px(1908.), gpui::px(1080.)));
        cx.run_until_parked();
        for menu in [false, true] {
            if menu {
                let trigger = position(cx, "documents");
                cx.simulate_click(trigger, Default::default());
            }
            let point = position(cx, "document-plans/project.md");
            cx.simulate_click(point, Default::default());
            assert!(
                matches!(sent.try_recv().unwrap().action,Action::OpenDocument(path,None) if path=="plans/project.md")
            );
        }
        let trigger = position(cx, "documents");
        cx.simulate_click(trigger, Default::default());
        let parent = position(cx, "repository-project");
        cx.simulate_mouse_move(parent, None, Default::default());
        let old = position(cx, "document-project/old.md");
        cx.simulate_mouse_down(old, gpui::MouseButton::Left, Default::default());
        sender.send_modify(|view| {
            Arc::make_mut(view).chrome.repository_documents[0].documents[0].path =
                "project/new.md".into()
        });
        cx.run_until_parked();
        let new = position(cx, "document-project/new.md");
        cx.simulate_mouse_up(old, gpui::MouseButton::Left, Default::default());
        assert!(sent.is_empty());
        cx.simulate_click(new, Default::default());
        assert!(
            matches!(sent.try_recv().unwrap().action, Action::OpenDocument(path, None) if path == "project/new.md")
        );
        assert!(sent.is_empty());
    }

    // Catches the arrow keys missing the Galleries submenu, a row or a search opening the wrong
    // folder, and a search that finds only a gallery doing nothing on Enter.
    #[gpui::test]
    fn gallery_rows_and_searches_open_their_own_folder(cx: &mut gpui::TestAppContext) {
        use crate::window::Workbench;
        let (mut commands, _, _task) = channels(std::path::PathBuf::new().into(), Mode::Fixture);
        let (actions, mut sent) = mpsc::channel(8);
        commands.actions = actions;
        let mut view = View {
            status: State::Connected,
            ..Default::default()
        };
        view.chrome.slug = "first".into();
        let gallery = |name: &str, folder: &str| v1::Gallery {
            name: name.into(),
            folder: folder.into(),
            count: 2,
        };
        view.chrome.galleries = vec![
            gallery("Unsorted", "thoughts/assets/Unsorted"),
            gallery("platform", "thoughts/assets/platform"),
            gallery("Unsorted", "thoughts/assets"),
        ];
        let (sender, updates) = watch::channel(Arc::new(view));
        let (_root, cx) =
            cx.add_window_view(|window, cx| Workbench::new(commands, updates, window, cx));
        cx.simulate_resize(gpui::size(gpui::px(1908.), gpui::px(1080.)));
        let mut opened = |cx: &mut gpui::VisualTestContext, keys: &str| {
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear(cx));
            let documents = cx.debug_bounds("documents").unwrap().center();
            cx.simulate_click(documents, Default::default());
            for key in keys.split(' ') {
                cx.update(|window, cx| window.draw(cx).clear(cx));
                cx.simulate_keystrokes(key);
            }
            cx.simulate_event(gpui::KeyUpEvent {
                keystroke: gpui::Keystroke::parse("enter").unwrap(),
            });
            let Action::OpenGallery(folder) = sent.try_recv().expect(keys).action else {
                panic!("{keys} opened something else");
            };
            folder
        };
        for (keys, folder) in [
            ("down right enter", "thoughts/assets/Unsorted"),
            ("down right down enter", "thoughts/assets/platform"),
            ("down right end enter", "thoughts/assets"),
        ] {
            assert_eq!(opened(cx, keys), folder, "{keys}");
        }
        sender.send_modify(|view| {
            Arc::make_mut(view).chrome.documents = (0..10)
                .map(|i| v1::SessionDocument {
                    title: format!("Report {i}"),
                    path: format!("report-{i}"),
                    ..Default::default()
                })
                .collect();
        });
        assert_eq!(opened(cx, "p l a t enter"), "thoughts/assets/platform");
        sender.send_modify(|view| {
            let chrome = &mut Arc::make_mut(view).chrome;
            chrome.documents.clear();
            chrome.galleries = (0..13)
                .map(|i| gallery("numbered", &format!("thoughts/assets/{i}")))
                .collect();
        });
        assert_eq!(opened(cx, "enter"), "thoughts/assets/0");
    }

    #[gpui::test]
    fn held_space_stops_only_the_confirmed_terminal_once_on_release(cx: &mut gpui::TestAppContext) {
        use crate::window::Workbench;
        let (mut commands, _, _task) = channels(std::path::PathBuf::new().into(), Mode::Fixture);
        let (actions, mut sent) = mpsc::channel(8);
        commands.actions = actions;
        let mut view = View {
            status: State::Connected,
            ..Default::default()
        };
        view.chrome.slug = "first".into();
        for id in ["job", "other"] {
            view.surfaces.tabs.push(v1::Tab {
                id: id.into(),
                label: id.into(),
                kind: "terminal".into(),
                status: "running".into(),
                ..Default::default()
            });
        }
        let (sender, updates) = watch::channel(Arc::new(view));
        let (_root, cx) =
            cx.add_window_view(|window, cx| Workbench::new(commands, updates, window, cx));
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let close = cx.debug_bounds("close-job").unwrap().center();
        cx.simulate_mouse_down(close, gpui::MouseButton::Middle, Default::default());
        cx.simulate_mouse_up(close, gpui::MouseButton::Middle, Default::default());
        cx.simulate_keystrokes("escape");
        assert!(sent.is_empty());
        cx.simulate_mouse_down(close, gpui::MouseButton::Middle, Default::default());
        cx.simulate_mouse_up(close, gpui::MouseButton::Middle, Default::default());
        cx.simulate_keystrokes("tab space");
        let space = gpui::Keystroke::parse("space").unwrap();
        cx.simulate_event(gpui::KeyDownEvent {
            keystroke: space.clone(),
            is_held: true,
            prefer_character_input: false,
        });
        sender.send_modify(|view| {
            let tabs = &mut Arc::make_mut(view).surfaces;
            tabs.selected = "job".into();
            tabs.tabs.reverse();
        });
        cx.run_until_parked();
        assert!(sent.is_empty());
        cx.simulate_event(gpui::KeyUpEvent { keystroke: space });
        assert!(matches!(sent.try_recv().unwrap().action, Action::Close(id) if id == "job"));
        assert!(sent.is_empty());
    }

    struct Mice<'a> {
        root: gpui::Entity<crate::window::Workbench>,
        sender: watch::Sender<Arc<View>>,
        sent: mpsc::Receiver<Command>,
        agent: crate::terminal::Terminal,
        shell: crate::terminal::Terminal,
        cx: &'a mut gpui::VisualTestContext,
    }

    fn feed(terminal: &mut crate::terminal::Terminal, data: &[u8]) {
        terminal.output(&v1::TerminalOutput {
            terminal_id: terminal.pane.target.id.clone(),
            lifetime: terminal.pane.target.lifetime.clone(),
            replay: terminal.next.is_none(),
            offset: terminal.next.unwrap_or_default(),
            data: data.to_vec(),
            ..Default::default()
        });
    }

    fn mice<'a>(cx: &'a mut gpui::TestAppContext, modes: &[u8], capacity: usize) -> Mice<'a> {
        use crate::{terminal::Terminal, window::Workbench};
        let (mut commands, _, _task) = channels(std::path::PathBuf::new().into(), Mode::Fixture);
        let (actions, sent) = mpsc::channel(capacity);
        commands.actions = actions;
        let mut view = View {
            status: State::Connected,
            active: "provider".into(),
            ..Default::default()
        };
        view.chrome.slug = "first".into();
        view.chrome.terminal = view.active.clone();
        let mut shell = Terminal::new("shell".into(), "tab".into(), Size::default());
        let mut agent = Terminal::new("provider".into(), "one".into(), Size::default());
        for t in [&mut agent, &mut shell] {
            t.pane.target.generation = 1;
            feed(t, &[&b"line\r\n".repeat(40), modes].concat());
            view.panes.push(t.pane.clone());
        }
        view.surfaces.tabs.push(v1::Tab {
            id: "shell".into(),
            kind: "terminal".into(),
            ..Default::default()
        });
        let (sender, updates) = watch::channel(Arc::new(view));
        let (root, cx) =
            cx.add_window_view(|window, cx| Workbench::new(commands, updates, window, cx));
        cx.simulate_resize(gpui::size(gpui::px(1600.), gpui::px(900.)));
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        Mice {
            root,
            sender,
            sent,
            agent,
            shell,
            cx,
        }
    }

    impl Mice<'_> {
        fn cell(
            &mut self,
            grid: &'static str,
            col: usize,
            row: usize,
        ) -> gpui::Point<gpui::Pixels> {
            use gpui::{point, px};
            let width = self.cx.update(|window, _| {
                let system = window.text_system();
                let font = system.resolve_font(&crate::theme::mono_font());
                system
                    .ch_advance(font, crate::theme::pixels(window, crate::theme::TERMINAL.0))
                    .unwrap_or(px(9.))
                    .ceil()
            });
            self.cx.debug_bounds(grid).unwrap().origin
                + point(width * (col as f32 + 0.5), px(18. * (row as f32 + 0.5)))
        }

        fn reports(&mut self) -> Vec<String> {
            let mut reports = Vec::new();
            while let Ok(cmd) = self.sent.try_recv() {
                assert!(cmd.scope.matches(&self.sender.borrow()));
                reports.push(match cmd.action {
                    Action::Mouse(target, report) => {
                        let text = report.data.escape_ascii().to_string();
                        format!("{} {}", target.id, text.replace("\\x1b[", ""))
                    }
                    Action::Activate(target) => format!("{} activate", target.id),
                    Action::Click(target) => format!("{} click", target.id),
                    Action::Write(target, data) => {
                        format!("{} write {}", target.id, data.escape_ascii())
                    }
                    _ => panic!("unexpected action"),
                });
            }
            reports
        }

        fn selected(&self) -> bool {
            let screen = self.agent.pane.screen.lock().unwrap();
            screen
                .term
                .selection
                .as_ref()
                .is_some_and(|s| !s.is_empty())
        }

        fn warning(&self) -> Option<String> {
            self.root.read_with(self.cx, |w, _| w.warning.clone())
        }
    }

    const SHIFT: gpui::Modifiers = gpui::Modifiers {
        shift: true,
        control: false,
        alt: false,
        platform: false,
        function: false,
    };

    // Catches a drag going to the wrong owner.
    #[gpui::test]
    fn mouse_drag_belongs_to_the_program_unless_shift_observing_or_no_mode_claims_it(
        cx: &mut gpui::TestAppContext,
    ) {
        use gpui::MouseButton::Left;
        let mut mice = mice(cx, b"\x1b[?1002h\x1b[?1006h", 10);
        let from = mice.cell("grid-provider", 2, 1);
        let to = mice.cell("grid-provider", 6, 3);
        let drag = |mice: &mut Mice, down: gpui::Modifiers, rest: gpui::Modifiers| {
            mice.cx.simulate_mouse_down(from, Left, down);
            mice.cx.simulate_mouse_move(to, Some(Left), rest);
            mice.cx.simulate_mouse_up(to, Left, rest);
            mice.reports()
        };
        let none = gpui::Modifiers::default();

        assert!(drag(&mut mice, SHIFT, none).is_empty());
        assert!(mice.selected());

        assert_eq!(
            drag(&mut mice, none, SHIFT),
            ["provider <0;3;2M", "provider <36;7;4M", "provider <4;7;4m"]
        );
        assert!(!mice.selected());

        feed(&mut mice.agent, b"\x1b[?1002l");
        mice.cx.simulate_mouse_down(from, Left, none);
        feed(&mut mice.agent, b"\x1b[?1002h");
        mice.cx.simulate_mouse_move(to, Some(Left), none);
        mice.cx.simulate_mouse_up(to, Left, none);
        assert!(mice.reports().is_empty());
        assert!(mice.selected());

        mice.sender.send_modify(|view| {
            let target = &mut Arc::make_mut(view).panes[0].target;
            target.generation = 0;
            target.revision += 1;
        });
        mice.cx.run_until_parked();
        mice.cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(drag(&mut mice, none, none).is_empty());
        assert!(mice.selected());
        mice.cx.simulate_click(from, none);
        assert_eq!(mice.reports(), ["provider click"]);
    }

    // Catches a program left holding the button, and a release sent without a grant.
    #[gpui::test]
    fn mouse_release_follows_a_press_exactly_once_wherever_the_button_comes_up(
        cx: &mut gpui::TestAppContext,
    ) {
        use gpui::{
            MouseButton::{Left, Right},
            point, px,
        };
        let mut mice = mice(cx, b"\x1b[?1000h\x1b[?1006h", 10);
        let none = gpui::Modifiers::default();
        let start = mice.cell("grid-provider", 2, 1);
        let inside = mice.cell("grid-provider", 6, 3);
        let shell = mice.cell("grid-shell", 4, 2);
        let above = point(start.x, px(2.));
        let outside = point(px(-4.), px(-4.));
        for (end, expected) in [
            ("pane", Some("provider <0;3;1m")),
            ("window", Some("provider <0;1;1m")),
            ("menu", Some("provider <0;3;2m")),
            ("shift", Some("provider <4;3;2m")),
            ("lost", Some("provider <0;3;1m")),
            ("hover", Some("provider <0;7;4m")),
            ("encoding", Some(r#"provider M##\""#)),
            ("off", None),
            ("grant", None),
        ] {
            mice.cx.simulate_mouse_down(start, Left, none);
            assert_eq!(mice.reports(), ["provider <0;3;2M"], "{end}");
            match end {
                "pane" => mice.cx.simulate_mouse_up(above, Left, none),
                "window" => mice.cx.simulate_mouse_up(outside, Left, none),
                "menu" => {
                    mice.cx.simulate_mouse_down(start, Right, SHIFT);
                    mice.cx.update(|window, cx| window.draw(cx).clear(cx));
                    assert!(mice.root.read_with(mice.cx, |w, _| w.popup.is_some()));
                }
                "shift" => mice.cx.simulate_mouse_up(start, Left, SHIFT),
                "lost" => mice.cx.simulate_mouse_move(above, None, none),
                "hover" => {
                    feed(&mut mice.agent, b"\x1b[?1003h");
                    mice.cx.simulate_mouse_move(inside, None, none);
                }
                "encoding" => feed(&mut mice.agent, b"\x1b[?1006l"),
                "off" => feed(&mut mice.agent, b"\x1b[?1000l"),
                _ => {
                    mice.sender
                        .send_modify(|view| Arc::make_mut(view).panes[0].target.revision += 1);
                    mice.cx.run_until_parked();
                    mice.cx.update(|window, cx| window.draw(cx).clear(cx));
                }
            }
            for _ in 0..2 {
                mice.cx.simulate_mouse_up(start, Left, none);
            }
            assert_eq!(mice.reports(), Vec::from_iter(expected), "{end}");
            feed(&mut mice.agent, b"\x1b[?1000h\x1b[?1006h");
            if end == "menu" {
                mice.cx.simulate_keystrokes("escape");
                mice.cx.update(|window, cx| window.draw(cx).clear(cx));
            }
        }

        mice.cx.simulate_mouse_down(start, Left, none);
        mice.cx.simulate_mouse_down(shell, Left, none);
        mice.cx.simulate_mouse_up(shell, Left, none);
        assert_eq!(
            mice.reports(),
            [
                "provider <0;3;2M",
                "provider <0;80;3m",
                "shell activate",
                "shell <0;5;3M",
                "shell <0;5;3m"
            ]
        );
    }

    // Catches a click on old output reaching whatever the program shows in that row now.
    #[gpui::test]
    fn mouse_and_wheel_stay_local_while_scrolled_back_but_a_held_press_is_still_released(
        cx: &mut gpui::TestAppContext,
    ) {
        use alacritty_terminal::grid::Scroll;
        use gpui::{
            MouseButton::Left,
            ScrollDelta::{Lines, Pixels},
            point, px,
        };
        let mut mice = mice(cx, b"\x1b[?1003h\x1b[?1006h", 10);
        let none = gpui::Modifiers::default();
        let from = mice.cell("grid-provider", 2, 1);
        let to = mice.cell("grid-provider", 6, 3);
        let screen = mice.agent.pane.screen.clone();
        let offset = || screen.lock().unwrap().term.grid().display_offset();
        let notch = if cfg!(target_os = "linux") { 3. } else { 1. };
        let half = Pixels(point(px(0.), px(-9.)));
        let scroll = |mice: &mut Mice, delta| {
            mice.cx.simulate_event(gpui::ScrollEvent {
                position: to,
                delta,
                ..Default::default()
            });
        };

        // Released over the live screen, then over history above it.
        for (back, end, expected) in [(1, to, "provider <0;7;3m"), (2, from, "provider <0;3;1m")] {
            mice.cx.simulate_mouse_down(from, Left, none);
            assert_eq!(mice.reports(), ["provider <0;3;2M"]);
            screen.lock().unwrap().scroll(Scroll::Delta(back));
            mice.cx.simulate_mouse_move(to, Some(Left), none);
            assert!(mice.reports().is_empty(), "drag");
            mice.cx.simulate_mouse_up(end, Left, none);
            assert_eq!(mice.reports(), [expected]);
            screen.lock().unwrap().scroll(Scroll::Bottom);
        }

        screen.lock().unwrap().scroll(Scroll::Delta(2));
        mice.cx.simulate_mouse_move(from, None, none);
        assert!(mice.reports().is_empty(), "hover");
        mice.cx.simulate_mouse_down(from, Left, none);
        mice.cx.simulate_mouse_move(to, Some(Left), none);
        mice.cx.simulate_mouse_up(to, Left, none);
        assert!(mice.reports().is_empty(), "press");
        assert!(mice.selected());

        scroll(&mut mice, Lines(point(0., notch)));
        assert_eq!(offset(), 5);
        scroll(&mut mice, half);
        for remaining in [2, 0] {
            scroll(&mut mice, Lines(point(0., -notch)));
            assert_eq!(offset(), remaining);
        }
        scroll(&mut mice, half);
        assert!(mice.reports().is_empty(), "wheel");

        scroll(&mut mice, half);
        mice.cx.simulate_mouse_move(to, None, none);
        mice.cx.simulate_click(from, none);
        assert_eq!(
            mice.reports(),
            [
                "provider <65;7;4M",
                "provider <35;7;4M",
                "provider <0;3;2M",
                "provider <0;3;2m"
            ]
        );
    }

    // Catches a lost menu, and one press that does two things.
    #[gpui::test]
    fn mouse_right_and_middle_reach_a_program_and_shift_opens_the_menu(
        cx: &mut gpui::TestAppContext,
    ) {
        use alacritty_terminal::grid::Scroll;
        use gpui::MouseButton::{Left, Middle, Right};
        let mut mice = mice(cx, b"\x1b[?1002h\x1b[?1006h", 10);
        let none = gpui::Modifiers::default();
        let from = mice.cell("grid-provider", 2, 1);
        let to = mice.cell("grid-provider", 6, 3);
        let shell = mice.cell("grid-shell", 4, 2);
        let screen = mice.agent.pane.screen.clone();
        mice.cx.simulate_mouse_down(from, Left, SHIFT);
        mice.cx.simulate_mouse_move(to, Some(Left), SHIFT);
        mice.cx.simulate_mouse_up(to, Left, SHIFT);
        assert!(mice.selected());
        let menu = |mice: &mut Mice| {
            mice.cx.update(|window, cx| window.draw(cx).clear(cx));
            let open = mice.root.read_with(mice.cx, |w, _| w.popup.is_some());
            if open {
                mice.cx.simulate_keystrokes("escape");
                mice.cx.update(|window, cx| window.draw(cx).clear(cx));
            }
            open
        };
        let click = |mice: &mut Mice, button, modifiers| {
            mice.cx.simulate_mouse_down(from, button, modifiers);
            mice.cx.simulate_mouse_up(from, button, modifiers);
            menu(mice)
        };

        for (button, code) in [(Middle, 1), (Right, 2)] {
            mice.cx.simulate_mouse_down(from, button, none);
            mice.cx.simulate_mouse_move(to, Some(button), none);
            mice.cx.simulate_mouse_up(to, button, none);
            let drag = code + 32;
            assert_eq!(
                mice.reports(),
                [
                    format!("provider <{code};3;2M"),
                    format!("provider <{drag};7;4M"),
                    format!("provider <{code};7;4m"),
                ]
            );
            assert!(!menu(&mut mice), "{button:?}");
            assert!(mice.selected(), "{button:?}");
            assert_eq!(click(&mut mice, button, SHIFT), button == Right);
            let pasted = cfg!(target_os = "linux") && button == Middle;
            assert_eq!(mice.reports().len(), usize::from(pasted), "{button:?}");
        }

        mice.cx.simulate_mouse_down(shell, Right, SHIFT);
        assert!(menu(&mut mice));
        assert!(mice.reports().is_empty());
        mice.cx.simulate_mouse_down(shell, Right, none);
        mice.cx.simulate_mouse_up(shell, Right, none);
        assert_eq!(
            mice.reports(),
            ["shell activate", "shell <2;5;3M", "shell <2;5;3m"]
        );

        screen.lock().unwrap().scroll(Scroll::Delta(2));
        for button in [Middle, Right] {
            assert_eq!(click(&mut mice, button, none), button == Right);
        }
        screen.lock().unwrap().scroll(Scroll::Bottom);
        mice.sender.send_modify(|view| {
            let target = &mut Arc::make_mut(view).panes[0].target;
            target.generation = 0;
            target.revision += 1;
        });
        mice.cx.run_until_parked();
        mice.cx.update(|window, cx| window.draw(cx).clear(cx));
        for button in [Middle, Right] {
            assert_eq!(click(&mut mice, button, none), button == Right);
        }
        assert!(mice.reports().is_empty());
    }

    // Catches a program left holding a button.
    #[gpui::test]
    fn mouse_second_button_releases_the_first_once(cx: &mut gpui::TestAppContext) {
        use gpui::{
            MouseButton::{Left, Middle, Right},
            point, px,
        };
        let mut mice = mice(cx, b"\x1b[?1002h\x1b[?1006h", 10);
        let none = gpui::Modifiers::default();
        let at = mice.cell("grid-provider", 2, 1);
        let to = mice.cell("grid-provider", 6, 3);
        for (first, a, second, b) in [
            (Left, 0, Right, 2),
            (Middle, 1, Left, 0),
            (Middle, 1, Right, 2),
        ] {
            mice.cx.simulate_mouse_down(at, first, none);
            mice.cx.simulate_mouse_down(at, second, none);
            mice.cx.simulate_mouse_up(at, first, none);
            mice.cx.simulate_mouse_up(at, second, none);
            mice.cx.simulate_mouse_up(at, second, none);
            assert_eq!(
                mice.reports(),
                [
                    format!("provider <{a};3;2M"),
                    format!("provider <{a};3;2m"),
                    format!("provider <{b};3;2M"),
                    format!("provider <{b};3;2m"),
                ],
                "{first:?} then {second:?}"
            );
        }

        for button in [Right, Middle] {
            mice.cx.simulate_mouse_down(at, button, none);
            mice.cx
                .simulate_mouse_up(point(px(-4.), px(-4.)), button, none);
            assert_eq!(mice.reports().len(), 2, "{button:?} let go outside");
        }

        // A Mac calls the left button right while Ctrl is held.
        mice.cx.simulate_mouse_down(at, Right, none);
        mice.cx.simulate_mouse_move(to, Some(Left), none);
        assert_eq!(mice.reports(), ["provider <2;3;2M", "provider <34;7;4M"]);
        mice.cx.simulate_mouse_up(to, Left, none);
        let released = ["provider <2;7;4m"];
        assert_eq!(mice.reports() == released, cfg!(target_os = "macos"));
        mice.cx.simulate_mouse_up(to, Right, none);
        assert_eq!(mice.reports() == released, !cfg!(target_os = "macos"));
        assert!(crate::grid::ends(Right, Left, true));
        assert!(!crate::grid::ends(Right, Left, false));
        assert!(crate::grid::ends(Left, Right, true));
        assert!(!crate::grid::ends(Left, Right, false));
        assert!(!crate::grid::ends(Middle, Left, true));
    }

    #[cfg(target_os = "linux")]
    fn set_primary(mice: &mut Mice, text: &str) {
        let item = gpui::ClipboardItem::new_string(text.into());
        mice.cx.update(|_, cx| cx.write_to_primary(item));
    }

    // Catches a second copy, the wrong terminal and the wrong paste mode.
    #[cfg(target_os = "linux")]
    #[gpui::test]
    fn primary_paste_goes_once_to_the_terminal_under_the_pointer(cx: &mut gpui::TestAppContext) {
        use gpui::MouseButton::Middle;
        let mut mice = mice(cx, b"", 10);
        let none = gpui::Modifiers::default();
        feed(&mut mice.shell, b"\x1b[?2004h");
        set_primary(&mut mice, "one\n\x1b[201~two");
        let at = mice.cell("grid-shell", 4, 2);
        mice.cx.simulate_mouse_down(at, Middle, none);
        mice.cx.simulate_mouse_up(at, Middle, none);
        let mut next = || mice.sent.try_recv().map(|cmd| cmd.action);
        assert!(matches!(next(), Ok(Action::Activate(t)) if t == mice.shell.pane.target));
        let Ok(Action::Write(target, data)) = next() else {
            panic!("nothing was pasted");
        };
        assert!(target == mice.shell.pane.target);
        assert_eq!(data, b"\x1b[200~one\n[201~two\x1b[201~");
        assert!(next().is_err());

        let at = mice.cell("grid-provider", 4, 2);
        mice.cx.simulate_mouse_down(at, Middle, none);
        mice.cx.simulate_mouse_up(at, Middle, none);
        let reports = mice.reports();
        assert_eq!(reports, [r"provider write one\r\x1b[201~two"]);
    }

    // Catches a paste into a terminal that has moved on, or behind something that covers it.
    #[cfg(target_os = "linux")]
    #[gpui::test]
    fn primary_paste_is_dropped_when_the_terminal_changes(cx: &mut gpui::TestAppContext) {
        use gpui::MouseButton::{Middle, Right};
        let mut mice = mice(cx, b"", 10);
        let none = gpui::Modifiers::default();
        set_primary(&mut mice, "text");
        let at = mice.cell("grid-shell", 4, 2);
        for case in ["menu", "composing", "grant", "ended"] {
            match case {
                "menu" => mice.cx.simulate_mouse_down(at, Right, none),
                "composing" => mice.root.update(mice.cx, |w, _| {
                    w.composition.mark(mice.agent.pane.target.clone(), "e")
                }),
                // The window has the new grant, but still shows a frame drawn before it.
                "grant" => mice.root.update(mice.cx, |w, _| {
                    w.view.panes[1].target.generation += 1;
                }),
                _ => {
                    mice.sender
                        .send_modify(|view| Arc::make_mut(view).panes[1].exit = Some(0));
                    mice.cx.run_until_parked();
                }
            }
            if case != "grant" {
                mice.cx.update(|window, cx| window.draw(cx).clear(cx));
            }
            mice.cx.simulate_mouse_down(at, Middle, none);
            mice.cx.simulate_mouse_up(at, Middle, none);
            assert!(mice.reports().is_empty(), "{case}");
            match case {
                // A press beside a menu closes it, and that is all it does.
                "menu" => assert!(mice.root.read_with(mice.cx, |w, _| w.popup.is_none())),
                "composing" => mice
                    .root
                    .update(mice.cx, |w, _| w.composition = Default::default()),
                "grant" => mice.root.update(mice.cx, |w, _| {
                    w.view.panes[1].target.generation -= 1;
                }),
                _ => continue,
            }
            mice.cx.update(|window, cx| window.draw(cx).clear(cx));
            mice.cx.simulate_mouse_down(at, Middle, none);
            assert_eq!(
                mice.reports(),
                ["shell activate", "shell write text"],
                "after {case}"
            );
        }
    }

    // Catches a selection that middle-click cannot paste, and one that replaces a copy.
    #[cfg(target_os = "linux")]
    #[gpui::test]
    fn primary_holds_what_was_selected_and_leaves_the_clipboard_alone(
        cx: &mut gpui::TestAppContext,
    ) {
        use crate::commands::{Address, Destination, EditCommand};
        use gpui::{ClipboardItem, MouseButton::Left};
        let mut mice = mice(cx, b"", 10);
        let none = gpui::Modifiers::default();
        feed(&mut mice.agent, &b"\r\nred green".repeat(40));
        let at = mice.cell("grid-provider", 1, 1);
        let to = mice.cell("grid-provider", 5, 1);
        let kept = ClipboardItem::new_string("copied".into());
        mice.cx.update(|_, cx| cx.write_to_clipboard(kept));
        let primary = |mice: &mut Mice| {
            let copied = mice.cx.read_from_clipboard().and_then(|item| item.text());
            assert_eq!(copied.as_deref(), Some("copied"));
            let item = mice.cx.update(|_, cx| cx.read_from_primary());
            item.and_then(|item| item.text()).unwrap()
        };
        let press = |mice: &mut Mice, click_count| {
            mice.cx.simulate_event(gpui::MouseDownEvent {
                position: at,
                button: Left,
                click_count,
                ..Default::default()
            });
        };
        for (clicks, drag, expected) in [
            (1, true, "ed gr"),
            (2, false, "red"),
            (3, false, "red green"),
            (1, false, "before"),
        ] {
            // The press can bring a new grant before the button comes up.
            let regrant = |mice: &mut Mice| {
                mice.sender.send_modify(|view| {
                    let target = &mut Arc::make_mut(view).panes[0].target;
                    target.generation += 1;
                    target.revision += 1;
                });
                mice.cx.run_until_parked();
                mice.cx.update(|window, cx| window.draw(cx).clear(cx));
            };
            set_primary(&mut mice, "before");
            press(&mut mice, clicks);
            regrant(&mut mice);
            if drag {
                mice.cx.simulate_mouse_move(to, Some(Left), none);
            }
            assert_eq!(primary(&mut mice), "before", "still held");
            mice.cx.simulate_mouse_up(at, Left, none);
            assert_eq!(primary(&mut mice), expected, "{clicks} clicks");
        }
        mice.root.update(mice.cx, |w, cx| {
            let target = Destination::Terminal(w.view.panes[0].target.clone());
            let address = Address::new(&w.view, target);
            w.edit(&address, EditCommand::SelectAll, cx);
        });
        assert!(mice.selected());
        assert_eq!(primary(&mut mice), "before");
    }

    // Catches a release for a press that never left the window.
    #[gpui::test]
    fn mouse_press_that_cannot_be_sent_is_not_followed_by_a_drag_or_release(
        cx: &mut gpui::TestAppContext,
    ) {
        use gpui::MouseButton::Left;
        let mut mice = mice(cx, b"\x1b[?1002h\x1b[?1006h", 1);
        let none = gpui::Modifiers::default();
        let from = mice.cell("grid-provider", 2, 1);
        let to = mice.cell("grid-provider", 6, 3);
        mice.cx.simulate_keystrokes("a");
        mice.cx.simulate_mouse_down(from, Left, none);
        assert_eq!(mice.warning().as_deref(), Some(strings::QUEUE_FULL));
        assert_eq!(mice.reports(), ["provider write a"]);
        mice.cx.simulate_mouse_move(to, Some(Left), none);
        mice.cx.simulate_mouse_up(to, Left, none);
        assert!(mice.reports().is_empty());
    }

    // Catches hovering that blocks typing.
    #[gpui::test]
    fn mouse_motion_is_sent_once_per_cell_and_leaves_room_for_keys_and_clicks(
        cx: &mut gpui::TestAppContext,
    ) {
        use gpui::MouseButton::{Left, Right};
        let mut mice = mice(cx, b"\x1b[?1002h\x1b[?1006h", 8);
        let none = gpui::Modifiers::default();
        let at = |mice: &mut Mice, col| mice.cell("grid-provider", col, 0);
        let first = at(&mut mice, 0);
        mice.cx.simulate_mouse_move(first, None, none);
        assert!(mice.reports().is_empty());

        feed(&mut mice.agent, b"\x1b[?1003h");
        mice.cx.simulate_mouse_move(first, None, SHIFT);
        mice.cx.simulate_mouse_move(first, Some(Right), none);
        mice.cx.simulate_mouse_move(first, Some(Left), none);
        assert!(mice.reports().is_empty());
        for _ in 0..3 {
            mice.cx.simulate_mouse_move(first, None, none);
        }
        assert_eq!(mice.reports(), ["provider <35;1;1M"]);

        for col in 1..8 {
            let next = at(&mut mice, col);
            mice.cx.simulate_mouse_move(next, None, none);
        }
        assert_eq!(mice.warning(), None);
        mice.cx.simulate_click(first, none);
        mice.cx.simulate_keystrokes("a");
        assert_eq!(mice.warning(), None);
        assert_eq!(
            mice.reports(),
            [
                "provider <35;2;1M",
                "provider <35;3;1M",
                "provider <35;4;1M",
                "provider <35;5;1M",
                "provider <0;1;1M",
                "provider <0;1;1m",
                "provider write a"
            ]
        );
    }

    // Catches a view copied for every hovered cell, and a notice for reports the user never typed.
    #[test]
    fn mouse_motion_is_an_ignored_change_and_stale_reports_are_dropped_without_a_notice() {
        let mouse = |motion| {
            let target = crate::terminal::Terminal::new("a".into(), "b".into(), Size::default());
            let report = crate::input::Mouse {
                epoch: 0,
                motion,
                data: vec![1],
            };
            Action::Mouse(target.pane.target, report)
        };
        assert_eq!(mouse(true).change(), Change::Ignored);
        assert_eq!(mouse(false).change(), Change::Structural);
        let mut session = Session::default();
        for (action, notice) in [
            (mouse(true), None),
            (mouse(false), None),
            (Action::NewShell, Some(strings::CANCELLED)),
        ] {
            let scope = Scope {
                slug: String::new(),
                epoch: 0,
                selection: 1,
            };
            assert!(!session.admits(&Command { scope, action }));
            assert_eq!(session.view.notice.as_deref(), notice);
        }
    }

    #[gpui::test]
    fn wheel_accumulates_per_pane_and_scrolls_the_hovered_program_without_moving_focus(
        cx: &mut gpui::TestAppContext,
    ) {
        use gpui::{
            ScrollDelta::{Lines, Pixels},
            ScrollEvent, point, px,
        };
        let Mice {
            sender,
            mut sent,
            agent,
            mut shell,
            cx,
            ..
        } = mice(cx, b"\x1b[?1002h\x1b[?1006h", 10);
        let first = cx.debug_bounds("grid-provider").unwrap().origin + point(px(1.), px(1.));
        let second = cx.debug_bounds("grid-shell").unwrap().origin + point(px(1.), px(20.));
        let notch = if cfg!(target_os = "linux") { 3. } else { 1. };
        let mut scroll = |position, delta| {
            cx.simulate_mouse_move(position, None, Default::default());
            cx.simulate_event(ScrollEvent {
                position,
                delta,
                ..Default::default()
            });
        };
        let half = Pixels(point(px(0.), px(9.)));
        scroll(first, half);
        scroll(second, half);
        scroll(second, Lines(point(3., 0.)));
        assert!(sent.is_empty());
        scroll(second, half);
        scroll(first, half);
        scroll(second, half);
        scroll(second, Lines(point(0., -notch)));
        for (pane, bytes) in [
            (&shell.pane, b"\x1b[<64;1;2M"),
            (&agent.pane, b"\x1b[<64;1;1M"),
            (&shell.pane, b"\x1b[<65;1;2M"),
        ] {
            let cmd = sent.try_recv().unwrap();
            assert!(cmd.scope.matches(&sender.borrow()));
            assert!(
                matches!(cmd.action, Action::Mouse(target, report) if target == pane.target && report.data == bytes)
            );
            assert_eq!(pane.screen.lock().unwrap().term.grid().display_offset(), 0);
        }
        scroll(second, half);
        shell.output(&v1::TerminalOutput {
            terminal_id: "shell".into(),
            lifetime: "tab".into(),
            offset: shell.next.unwrap(),
            data: b"\x1b[?1002l".to_vec(),
            ..Default::default()
        });
        let offset = || {
            shell
                .pane
                .screen
                .lock()
                .unwrap()
                .term
                .grid()
                .display_offset()
        };
        scroll(second, half);
        assert_eq!(offset(), 0);
        scroll(second, half);
        assert_eq!(offset(), 1);
        scroll(second, Lines(point(0., notch)));
        assert_eq!(offset(), 4);
        scroll(first, half);
        sender.send_modify(|v| Arc::make_mut(v).panes[0].target.revision += 1);
        scroll(first, half);
        assert!(sent.is_empty());
        cx.simulate_keystrokes("right");
        assert!(
            matches!(sent.try_recv().unwrap().action, Action::Write(target, data) if target == sender.borrow().panes[0].target && data == b"\x1b[C")
        );
        assert!(sent.is_empty());
    }

    #[gpui::test]
    fn terminal_shift_right_reaches_only_the_focused_pty(cx: &mut gpui::TestAppContext) {
        use crate::{terminal::Terminal, window::Workbench};
        use gpui::EntityInputHandler;
        let (mut commands, _, _task) = channels(std::path::PathBuf::new().into(), Mode::Fixture);
        let (actions, mut sent) = mpsc::channel(10);
        commands.actions = actions;
        let sizes = commands.resize.clone();
        let mut view = View {
            status: State::Connected,
            active: "provider".into(),
            ..Default::default()
        };
        view.chrome.slug = "first".into();
        view.chrome.terminal = view.active.clone();
        for id in ["provider", "shell"] {
            let mut pane = Terminal::new(id.into(), id.into(), Size::default()).pane;
            pane.target.generation = 1;
            view.panes.push(pane);
        }
        view.surfaces.tabs.push(v1::Tab {
            id: "shell".into(),
            kind: "terminal".into(),
            ..Default::default()
        });
        view.surfaces.selected = "shell".into();
        let (sender, updates) = watch::channel(Arc::new(view));
        let (root, cx) =
            cx.add_window_view(|window, cx| Workbench::new(commands, updates, window, cx));
        cx.simulate_resize(gpui::size(gpui::px(1600.), gpui::px(900.)));
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let agent = sizes.agent.borrow().clone().unwrap();
        let shell = sizes.shell.borrow().clone().unwrap();
        assert_eq!(agent.0.id, "provider");
        assert_eq!(shell.0.id, "shell");
        assert_ne!(agent.1.cols, shell.1.cols);
        let paste = root.read_with(cx, |w, _| w.address());
        for id in ["provider", "shell"] {
            sender.send_modify(|v| Arc::make_mut(v).active = id.into());
            cx.run_until_parked();
            cx.simulate_keystrokes("shift-right");
            let expected = sender.borrow().current().unwrap().target.clone();
            assert!(
                matches!(sent.try_recv().unwrap().action, Action::Write(target, data) if target == expected && data == b"\x1b[1;2C")
            );
            assert!(sent.is_empty());
        }
        sender.send_modify(|v| {
            let v = Arc::make_mut(v);
            v.active = "provider".into();
            v.terminal_focus += 2;
        });
        cx.run_until_parked();
        root.update(cx, |w, cx| w.paste_text(&paste, "old", cx));
        cx.simulate_keystrokes(if cfg!(target_os = "macos") {
            "cmd-k"
        } else {
            "ctrl-shift-k"
        });
        cx.simulate_keystrokes("a left shift-right");
        cx.update(|window, cx| {
            root.update(cx, |w, cx| {
                assert_eq!(
                    w.selected_text_range(false, window, cx).unwrap().range,
                    0..1
                );
            })
        });
        cx.simulate_keystrokes("escape");
        cx.update(|window, cx| {
            root.update(cx, |w, cx| {
                w.replace_and_mark_text_in_range(None, "か", None, window, cx)
            })
        });
        cx.simulate_keystrokes("shift-right");
        sender.send_modify(|v| Arc::make_mut(v).terminal_focus += 2);
        cx.run_until_parked();
        cx.update(|window, cx| {
            root.update(cx, |w, cx| w.replace_text_in_range(None, "仮", window, cx))
        });
        assert!(sent.is_empty());
    }

    #[tokio::test]
    async fn driver_resize_coalesces_each_slot_without_repeating_fixed_bounds() {
        let (commands, _, _task) = channels(std::path::PathBuf::new().into(), Mode::Fixture);
        let mut agent = commands.resize.agent.subscribe();
        let mut shell = commands.resize.shell.subscribe();
        for (slot, id, cols) in [(Slot::Agent, "one", 73), (Slot::Shell, "two", 42)] {
            let target = crate::terminal::Terminal::new(id.into(), id.into(), Size::default())
                .pane
                .target;
            commands.resize(slot, target.clone(), Size::default());
            commands.resize(slot, target, Size { cols, rows: 30 });
        }
        for (slot, rx, cols) in [(Slot::Agent, &mut agent, 73), (Slot::Shell, &mut shell, 42)] {
            let (target, size) = rx.borrow_and_update().clone().unwrap();
            assert_eq!(size.cols, cols);
            commands.resize(slot, target, size);
            assert!(!rx.has_changed().unwrap());
        }
    }

    #[gpui::test]
    fn driver_resize_tracks_capacity_while_find_document_or_controls_have_focus(
        cx: &mut gpui::TestAppContext,
    ) {
        use crate::{terminal::Terminal, window::Workbench};
        use gpui::{px, size};
        let (commands, _, _task) = channels(std::path::PathBuf::new().into(), Mode::Fixture);
        let sizes = commands.resize.agent.clone();
        let mut terminal = Terminal::new("provider".into(), "one".into(), Size::default());
        let mut control = v1::TerminalControl {
            lifetime: "one".into(),
            revision: 1,
            generation: 7,
            size: Some(Size::default().into()),
            ..Default::default()
        };
        terminal.control(&control);
        let target = terminal.pane.target.clone();
        let mut view = View {
            status: State::Connected,
            active: target.id.clone(),
            panes: vec![terminal.pane.clone()],
            ..Default::default()
        };
        view.chrome.slug = "first".into();
        view.chrome.terminal = target.id.clone();
        view.surfaces.tabs.push(v1::Tab {
            id: "plan".into(),
            kind: "document".into(),
            ..Default::default()
        });
        view.documents
            .insert("plan".into(), v1::Document::default().into());
        let (sender, updates) = watch::channel(Arc::new(view));
        let (root, cx) =
            cx.add_window_view(|window, cx| Workbench::new(commands, updates, window, cx));
        let resize = |cx: &mut gpui::VisualTestContext, width, height| {
            cx.simulate_resize(size(px(width), px(height)));
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear(cx));
            sizes.borrow().clone()
        };
        let narrow = resize(cx, 520., 680.).unwrap();
        assert_eq!(narrow.0, target);
        for focus in ["find", "document", "controls"] {
            let wide = resize(cx, 1440., 900.).unwrap();
            assert!(wide.1.rows > narrow.1.rows && wide.1.cols > narrow.1.cols);
            match focus {
                "find" => root.update(cx, |w, cx| w.open_find("plan", cx)),
                "document" => root.update(cx, |w, _| {
                    w.keyboard = crate::window::Keyboard::Document("plan".into())
                }),
                _ => cx.simulate_keystrokes("f6"),
            }
            assert_eq!(resize(cx, 520., 680.).unwrap(), narrow, "{focus}");
            assert!(root.read_with(cx, |w, _| !w.typing("provider")));
            cx.simulate_keystrokes("escape");
            assert!(root.read_with(cx, |w, _| w.typing("provider")));
        }
        let original = resize(cx, 1440., 900.).unwrap();
        sender.send_modify(|v| Arc::make_mut(v).ui_scale = Some(150));
        let enlarged = resize(cx, 1440., 900.).unwrap();
        assert_eq!(enlarged.0, target);
        assert!(enlarged.1.rows < original.1.rows && enlarged.1.cols < original.1.cols);
        control.revision += 1;
        control.generation = 0;
        terminal.control(&control);
        sizes.send_replace(None);
        sender.send_modify(|v| Arc::make_mut(v).panes[0] = terminal.pane.clone());
        cx.run_until_parked();
        assert_eq!(resize(cx, 1440., 900.), None);
        sender.send_modify(|v| Arc::make_mut(v).ui_scale = Some(80));
        assert_eq!(resize(cx, 520., 680.), None);
        assert_eq!(terminal.pane.screen.lock().unwrap().size, Size::default());
    }
}
