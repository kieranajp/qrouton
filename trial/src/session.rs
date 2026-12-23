use crate::strings;
use qrouton_probe::{
    Caller, Connection, Identity, PROTOCOL,
    v1::{self, event::Payload, session_service_client::SessionServiceClient},
};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{sync::watch, time::timeout};
use tonic::Status;

pub const TRIAL: Caller = Caller {
    name: env!("CARGO_PKG_NAME"),
    build: env!("CARGO_PKG_VERSION"),
    protocol: PROTOCOL,
};

#[derive(Clone, Debug, Default)]
pub struct View {
    pub chrome: v1::ChromeFields,
    pub surfaces: v1::Surfaces,
    pub epoch: u64,
    pub selection: u64,
    pub status: State,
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
        }
        self.after = conn.after_seq;
        self.identity = Some(conn.identity.clone());
        self.refresh(&mut conn).await?;
        Ok(conn)
    }

    async fn refresh(&mut self, conn: &mut Connection) -> Result<(), Status> {
        let snapshot = conn.snapshot(None).await?;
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

pub async fn run(
    socket: PathBuf,
    mut choices: watch::Receiver<Choice>,
    views: watch::Sender<View>,
) {
    let mut session = Session::default();
    let mut connection: Option<Connection> = None;
    loop {
        let result = if let Some(conn) = &mut connection {
            tokio::select! {
                command = choices.changed() => {
                    if command.is_err() { return; }
                    let choice = choices.borrow_and_update().clone();
                    session.view.selection = choice.selection;
                    match choice.slug {
                        Some(slug) if choice.epoch == session.view.epoch => bounded(session.show(conn, slug)).await,
                        _ => Ok(()),
                    }
                }
                message = conn.stream.message() => {
                    match message {
                        Ok(Some(reply)) => {
                            let Some(event) = reply.event else {continue};
                            match bounded(session.apply(conn,event)).await {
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
            bounded(session.connect(&socket))
                .await
                .map(|conn| connection = Some(conn))
        };
        match result {
            Ok(()) => session.view.status = State::Connected,
            Err(error) => {
                connection = None;
                session.view.status = State::Error(strings::connection_error(&error));
            }
        }
        loop {
            if views.send(session.view.clone()).is_err() {
                return;
            }
            if connection.is_some() {
                break;
            }
            if choices.changed().await.is_err() {
                return;
            }
            let choice = choices.borrow_and_update();
            session.view.selection = choice.selection;
            if choice.slug.is_none() {
                break;
            }
        }
    }
}

impl View {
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
        let (commands, choices) = watch::channel(Choice::default());
        let (views, mut updates) = watch::channel(View::default());
        let mut visible = View::default();
        commands.send_replace(Choice::next(&mut visible, Some("pending".into())));
        let worker = tokio::spawn(run(PathBuf::new(), choices, views));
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
        commands.send_replace(Choice::next(&mut visible, None));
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
}
