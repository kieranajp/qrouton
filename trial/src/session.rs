mod terminals;
use crate::{
    strings,
    terminal::{Pane, Size, Target},
};
use qrouton_probe::v1::window_service_client::WindowServiceClient;
use qrouton_probe::{
    Caller, Connection, Identity, PROTOCOL,
    v1::{self, event::Payload, session_service_client::SessionServiceClient},
};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use terminals::Terminals;
use tokio::sync::mpsc;
use tokio::{sync::watch, time::timeout};
use tonic::{Code, Status};

pub const TRIAL: Caller = Caller {
    name: env!("CARGO_PKG_NAME"),
    build: env!("CARGO_PKG_VERSION"),
    protocol: PROTOCOL,
};

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Attach,
    Fixture,
}

#[derive(Clone, Default)]
pub struct View {
    pub mode: Mode,
    pub chrome: v1::ChromeFields,
    pub surfaces: v1::Surfaces,
    pub epoch: u64,
    pub selection: u64,
    pub status: State,
    pub active: String,
    pub panes: Vec<Pane>,
    pub notice: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub enum State {
    #[default]
    Connecting,
    Loading,
    Connected,
    Error(String),
}

#[derive(Default)]
pub struct Session {
    pub view: View,
    identity: Option<Identity>,
    after: u64,
    covered: u64,
    terminals: Terminals,
}

impl Session {
    pub async fn connect(&mut self, socket: &Path) -> Result<Connection, Status> {
        self.view.epoch += 1;
        let mut conn = TRIAL
            .connect(
                socket,
                self.identity.as_ref(),
                self.after,
                &self.view.chrome.slug,
            )
            .await?;
        if self
            .identity
            .as_ref()
            .is_some_and(|id| id.instance != conn.identity.instance)
        {
            self.view.chrome = Default::default();
            self.view.surfaces = Default::default();
            self.covered = 0;
            self.terminals = Terminals::default();
        }
        self.after = conn.after_seq;
        self.identity = Some(conn.identity.clone());
        self.refresh(&mut conn).await?;
        Ok(conn)
    }

    async fn refresh(&mut self, conn: &mut Connection) -> Result<(), Status> {
        self.snapshot(conn, None).await
    }

    async fn snapshot(
        &mut self,
        conn: &mut Connection,
        slug: Option<String>,
    ) -> Result<(), Status> {
        let snapshot = conn.snapshot(slug).await?;
        if snapshot.chrome.is_none() {
            return Err(Status::data_loss(strings::NO_DASHBOARD));
        }
        self.covered = snapshot.seq;
        self.view.chrome = snapshot.chrome.unwrap_or_default();
        self.view.surfaces = snapshot.surfaces.unwrap_or_default();
        Ok(())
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
            Some(Payload::Chrome(fields)) if newer => {
                if self.view.chrome.slug != fields.slug {
                    self.view.surfaces = Default::default();
                }
                self.view.chrome = fields;
            }
            Some(Payload::WindowsOpened(tabs))
                if newer && tabs.session == self.view.chrome.slug =>
            {
                self.view.surfaces = tabs
            }
            Some(Payload::Resync(_)) => self.refresh(conn).await?,
            _ => changed = false,
        }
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
        view.status = if slug.is_some() {
            State::Loading
        } else {
            State::Connecting
        };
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

#[derive(Clone)]
pub enum Action {
    Activate(Target),
    TakeControl(Target),
    Release(Target),
    Write(Target, Vec<u8>),
    NewShell,
    Select(String),
    Close(String),
}

struct Command {
    epoch: u64,
    selection: u64,
    action: Action,
}

#[derive(Clone)]
pub struct Commands {
    pub choices: watch::Sender<Choice>,
    actions: mpsc::Sender<Command>,
    resize: watch::Sender<Option<(Target, Size)>>,
    stop: watch::Sender<bool>,
}

impl Commands {
    pub fn send(&self, view: &View, action: Action) -> bool {
        self.actions
            .try_send(Command {
                epoch: view.epoch,
                selection: view.selection,
                action,
            })
            .is_ok()
    }
    pub fn resize(&self, target: Target, size: Size) {
        self.resize.send_if_modified(|previous| {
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
    socket: PathBuf,
    mode: Mode,
) -> (Commands, watch::Receiver<View>, impl Future<Output = ()>) {
    let (choices, select) = watch::channel(Choice::default());
    let (actions, recv) = mpsc::channel(256);
    let (resize, sizes) = watch::channel(None);
    let (stop, shutdown) = watch::channel(false);
    let (views, updates) = watch::channel(View::default());
    (
        Commands {
            choices,
            actions,
            resize,
            stop,
        },
        updates,
        run(socket, mode, select, recv, sizes, shutdown, views),
    )
}

impl Session {
    async fn action(&mut self, conn: &mut Connection, cmd: Command) -> Result<(), Status> {
        if cmd.epoch != self.view.epoch || cmd.selection != self.view.selection {
            self.view.notice = Some(strings::CANCELLED.into());
            return Ok(());
        }
        let mut api = WindowServiceClient::new(conn.channel.clone());
        let slug = self.view.chrome.slug.clone();
        let new_shell = matches!(cmd.action, Action::NewShell);
        let select = match cmd.action {
            Action::Write(target, data) => {
                self.terminals.write(conn, &mut self.view, &target, data);
                return Ok(());
            }
            Action::Activate(target) => {
                if self.view.panes.iter().any(|pane| pane.target == target) {
                    self.view.notice = None;
                    self.terminals
                        .activate(conn, &mut self.view, &target.id)
                        .await?;
                }
                return Ok(());
            }
            Action::TakeControl(ref target) | Action::Release(ref target) => {
                if self.view.mode == Mode::Attach
                    && self.view.current().is_some_and(|p| {
                        &p.target == target
                            && p.writable() == matches!(cmd.action, Action::Release(_))
                    })
                {
                    self.view.notice = None;
                    self.terminals
                        .change_control(conn, &mut self.view, target)
                        .await?;
                }
                return Ok(());
            }
            Action::NewShell if !slug.is_empty() => {
                let reply = api
                    .open_shell(conn.identity.request(v1::WindowServiceOpenShellRequest {
                        session: slug.clone(),
                    }))
                    .await?
                    .into_inner();
                Some(reply.window_id)
            }
            Action::Select(id) if self.view.surfaces.tabs.iter().any(|t| t.id == id) => Some(id),
            Action::Close(id) if self.view.can_close(&id) => {
                api.close(
                    conn.identity
                        .request(v1::WindowServiceCloseRequest { window_id: id }),
                )
                .await?;
                None
            }
            _ => return Ok(()),
        };
        if let Some(id) = &select {
            api.select(conn.identity.request(v1::WindowServiceSelectRequest {
                session: slug,
                window_id: id.clone(),
            }))
            .await?;
        }
        self.refresh(conn).await?;
        self.terminals
            .sync(conn, &mut self.view, false, select.as_deref())
            .await?;
        if self.view.mode == Mode::Attach
            && new_shell
            && let Some(id) = select
        {
            self.terminals.drive_new_shell(conn, &id).await?;
        }
        Ok(())
    }

    async fn update(&mut self, conn: &mut Connection, event: v1::Event) -> Result<bool, Status> {
        if let Some(payload) = &event.payload
            && self.terminals.event(conn, &mut self.view, payload).await?
        {
            self.after = self.after.max(event.seq);
            return Ok(true);
        }
        if self.apply(conn, event).await? {
            self.terminals
                .sync(conn, &mut self.view, false, None)
                .await?;
            return Ok(true);
        }
        Ok(false)
    }

    async fn enter(&mut self, conn: &mut Connection, slug: String) -> Result<(), Status> {
        self.view.notice = None;
        match self.view.mode {
            Mode::Fixture => self.show(conn, slug).await?,
            Mode::Attach => match self.snapshot(conn, Some(slug)).await {
                Err(err) if err.code() == Code::NotFound => {
                    self.snapshot(conn, Some(String::new())).await?;
                    self.view.notice = Some(strings::UNLOADED.into());
                }
                result => result?,
            },
        }
        self.terminals.sync(conn, &mut self.view, true, None).await
    }

    async fn leave(&mut self, conn: &mut Connection) {
        let _ = timeout(
            Duration::from_millis(450),
            self.terminals.shutdown(conn, &mut self.view),
        )
        .await;
        self.terminals.forget();
    }
}

async fn run(
    socket: PathBuf,
    mode: Mode,
    mut choices: watch::Receiver<Choice>,
    mut actions: mpsc::Receiver<Command>,
    mut sizes: watch::Receiver<Option<(Target, Size)>>,
    mut shutdown: watch::Receiver<bool>,
    views: watch::Sender<View>,
) {
    let mut session = Session::default();
    session.view.mode = mode;
    let mut connection: Option<Connection> = None;
    let mut resume = None;
    loop {
        let result = if let Some(conn) = &mut connection {
            tokio::select! {
                _=shutdown.changed()=>break,
                command = choices.changed() => {
                    if command.is_err() { break; }
                    let choice = choices.borrow_and_update().clone();
                    session.view.selection = choice.selection;
                    match choice.slug {
                        Some(slug) if choice.epoch == session.view.epoch => bounded(session.enter(conn,slug)).await,
                        _ => Ok(()),
                    }
                }
                Some(cmd)=actions.recv()=>bounded(session.action(conn,cmd)).await,
                result=session.terminals.written()=>{
                    session.terminals.finish_write(conn,&mut session.view,result);
                    if session.view.notice.is_none() {continue;}
                    Ok(())
                },
                Ok(())=sizes.changed()=>{
                    let size=sizes.borrow_and_update().clone();
                    let Some((target,size))=size else {continue};
                    bounded(session.terminals.resize(conn,&target,size)).await
                }
                message = conn.stream.message() => {
                    match message {
                        Ok(Some(reply)) => {
                            let Some(event) = reply.event else {continue};
                            match bounded(session.update(conn,event)).await {
                                Ok(false) => continue,
                                Ok(true) => Ok(()),
                                Err(err) => Err(err),
                            }
                        }
                        Ok(None) => Err(Status::unavailable(strings::CLOSED)),
                        Err(err) => Err(err),
                    }
                }
            }
        } else {
            tokio::select! {
                _=shutdown.changed()=>break,
                opened=bounded(session.connect(&socket))=>match opened {
                    Ok(conn)=>{
                        let conn=connection.insert(conn);
                        bounded(session.terminals.sync(conn,&mut session.view,true,resume.as_deref())).await
                    }
                    Err(err)=>Err(err),
                }
            }
        };
        match result {
            Ok(()) => session.view.status = State::Connected,
            Err(error) => {
                if let Some(mut conn) = connection.take() {
                    if !session.view.active.is_empty() {
                        resume = Some(session.view.active.clone());
                    }
                    session.leave(&mut conn).await;
                }
                session.view.status = State::Error(strings::connection_error(&error));
            }
        }
        session.terminals.publish(&mut session.view);
        loop {
            if views.send(session.view.clone()).is_err() {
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
                result=choices.changed()=>if result.is_err(){return}
            }
            let choice = choices.borrow_and_update();
            session.view.selection = choice.selection;
            if choice.slug.is_none() {
                break;
            }
        }
    }
    if let Some(conn) = &mut connection {
        session.leave(conn).await;
    }
}
impl View {
    pub fn can_close(&self, id: &str) -> bool {
        self.surfaces
            .tabs
            .iter()
            .any(|t| t.id == id && t.kind == "terminal" && !t.pinned)
    }
    pub fn current(&self) -> Option<&Pane> {
        self.panes.iter().find(|p| p.target.id == self.active)
    }

    pub fn selected_tab(&self) -> Option<&str> {
        if self.surfaces.selected.is_empty() {
            self.surfaces.tabs.first().map(|tab| tab.id.as_str())
        } else {
            Some(&self.surfaces.selected)
        }
    }

    pub fn accept(&mut self, next: View) -> bool {
        if next.epoch < self.epoch || next.selection < self.selection {
            return false;
        }
        *self = next;
        true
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
        assert!(!visible.accept(delayed.clone()));
        delayed.selection = latest.selection;
        visible.epoch += 1;
        assert!(!visible.accept(delayed.clone()));
        delayed.epoch = visible.epoch;
        assert!(visible.accept(delayed));
    }

    #[tokio::test]
    async fn a_selection_queued_during_disconnect_does_not_trigger_a_retry() {
        let (commands, mut updates, worker) = channels(PathBuf::new(), Mode::Attach);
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
        assert!(visible.accept(failure));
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

    #[test]
    fn only_a_named_unpinned_terminal_tab_can_be_closed() {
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
        assert!(!view.can_close("doc"));
        assert!(!view.can_close("missing"));
        assert!(view.can_close("shell"));
    }
}
