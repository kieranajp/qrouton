use super::State;
use crate::{
    link::{self, Link, News, Order},
    machine::Machine,
    machines::Tools,
    strings,
};
use std::{
    ffi::OsString,
    os::unix::ffi::OsStringExt,
    path::{Path, PathBuf},
    process::{Output, Stdio},
    time::Duration,
};
use tokio::{
    process::Command,
    sync::mpsc,
    time::{sleep, timeout},
};
use tonic::Status;

/// The launcher's exit code for a daemon that the user stopped.
const DAEMON_STOPPED: i32 = 3;
/// How a daemon that the user stopped ends its windows' streams.
const STOPPED_REASON: &[u8] = b"WORKBENCH_STOPPED";
/// Outlasts the launcher's own wait for systemd and one start.
const REVIVE_TIMEOUT: Duration = Duration::from_secs(90);

/// How a window finds its daemon. One on another machine never looks here.
pub struct Endpoint {
    way: Way,
    pub(super) machine: Machine,
    pub(super) notice: Option<String>,
    /// The session to open on, in place of the dashboard.
    pub(super) session: Option<String>,
    revivals: Revivals,
    /// Whether the daemon last connected to said that the user stopped it.
    stopped: bool,
}

/// Counts the daemons a window has started, so one that crashes as it boots is not
/// started for ever.
#[derive(Default)]
struct Revivals(u32);

impl Revivals {
    const LIMIT: u32 = 3;
    const STEADY: Duration = Duration::from_secs(60);

    /// How long to wait before the next start, if there may be one.
    fn next(&mut self) -> Option<Duration> {
        (self.0 < Self::LIMIT).then(|| {
            self.0 += 1;
            Duration::from_secs(u64::from(self.0 - 1))
        })
    }

    fn connected_for(&mut self, time: Duration) {
        if time >= Self::STEADY {
            self.0 = 0;
        }
    }
}

enum Way {
    Socket(PathBuf),
    /// The daemon published at a socket, or the one that has since replaced it.
    Published {
        socket: PathBuf,
        launcher: PathBuf,
    },
    Link(Box<Link>),
}

impl From<PathBuf> for Endpoint {
    fn from(socket: PathBuf) -> Self {
        Self {
            way: Way::Socket(socket),
            machine: Machine::default(),
            notice: None,
            session: None,
            revivals: Revivals::default(),
            stopped: false,
        }
    }
}

fn sibling() -> std::io::Result<PathBuf> {
    Ok(std::env::current_exe()?.with_file_name("qrouton"))
}

impl Endpoint {
    pub fn launched(socket: PathBuf, notice: Option<String>) -> std::io::Result<Self> {
        Ok(Self::published(socket, sibling()?, notice))
    }

    pub(crate) fn published(socket: PathBuf, launcher: PathBuf, notice: Option<String>) -> Self {
        Self {
            way: Way::Published { socket, launcher },
            machine: Machine::default(),
            notice,
            session: None,
            revivals: Revivals::default(),
            stopped: false,
        }
    }

    /// The daemon on host, through the link whose sockets are beside socket.
    pub fn remote(socket: &Path, host: &str, notice: Option<String>) -> std::io::Result<Self> {
        Ok(Self::linked(socket, host, sibling()?, notice))
    }

    pub(crate) fn linked(
        socket: &Path,
        host: &str,
        launcher: PathBuf,
        notice: Option<String>,
    ) -> Self {
        let dir = socket.parent().unwrap_or(socket).to_owned();
        Self {
            // Nothing in a window that has only just opened can answer yet.
            way: Way::Link(Box::new(Link::new(host.into(), launcher, dir, false))),
            machine: Machine::away(host),
            notice,
            session: None,
            revivals: Revivals::default(),
            stopped: false,
        }
    }

    pub fn opening_on(self, session: Option<String>) -> Self {
        Self { session, ..self }
    }

    /// Why the window cannot attach yet, if a link says so.
    pub(super) fn waiting(&self) -> Option<State> {
        let Way::Link(link) = &self.way else {
            return None;
        };
        match &link.news().status {
            link::Status::Up(_) => None,
            link::Status::Connecting => Some(State::Connecting),
            link::Status::Down(down) => {
                let host = self.machine.host().unwrap_or_default();
                Some(State::Error(strings::link_down(
                    host, down.again, &down.text,
                )))
            }
        }
    }

    pub(super) fn news(&self) -> Option<News> {
        match &self.way {
            Way::Link(link) => Some(link.news().clone()),
            _ => None,
        }
    }

    /// What this window needs to reach another machine, or this one.
    pub(super) fn tools(&self) -> Option<Tools> {
        let (launcher, dir) = match &self.way {
            Way::Socket(_) => return None,
            Way::Published { socket, launcher } => (launcher, socket.parent()?),
            Way::Link(link) => (&link.launcher, link.dir.as_path()),
        };
        Some(Tools {
            launcher: launcher.clone(),
            dir: dir.to_owned(),
        })
    }

    /// Whether attaching goes on being tried for as long as the way is open.
    pub(super) fn persistent(&self) -> bool {
        matches!(self.way, Way::Link(_))
    }

    /// Returns when waiting or news may answer differently.
    pub(super) async fn changed(&mut self, orders: &mut mpsc::UnboundedReceiver<Order>) {
        let Way::Link(link) = &mut self.way else {
            return std::future::pending().await;
        };
        tokio::select! {
            Some(order) = orders.recv() => link.order(order),
            () = link.changed() => (),
        }
    }

    pub(super) async fn resolve(&self, reconnect: bool) -> Result<PathBuf, Status> {
        let (socket, bin) = match &self.way {
            Way::Socket(socket) => return Ok(socket.clone()),
            Way::Published { socket, .. } if !reconnect => return Ok(socket.clone()),
            Way::Published { socket, launcher } => (socket, launcher),
            Way::Link(link) => {
                return match &link.news().status {
                    link::Status::Up(socket) => Ok(socket.clone()),
                    _ => Err(Status::unavailable(strings::CLOSED)),
                };
            }
        };
        let output = ask(bin, "--gpui-endpoint", true).await?;
        if !output.status.success() {
            return Err(Status::unavailable(strings::NO_DAEMON));
        }
        published(socket, output.stdout)
    }

    /// Whether this window may start the daemon again. One on another machine never may.
    pub(super) fn revives(&self) -> bool {
        matches!(self.way, Way::Published { .. })
    }

    /// Has the launcher find or start a daemon, unless the user stopped it or it keeps
    /// stopping. Neither of those errors is worth retrying.
    pub(super) async fn revive(&mut self) -> Result<PathBuf, Status> {
        let Way::Published { socket, launcher } = &self.way else {
            return Err(Status::unavailable(strings::CLOSED));
        };
        let stopped = || Status::failed_precondition(strings::DAEMON_STOPPED);
        if self.stopped {
            return Err(stopped());
        }
        let mut reason = String::new();
        while let Some(wait) = self.revivals.next() {
            sleep(wait).await;
            // Left to finish even if this window closes. Killed, it would free the launch
            // lock while its daemon still booted, and another window could start a second.
            let answer = ask(launcher, "--gpui-revive", false);
            let Ok(answer) = timeout(REVIVE_TIMEOUT, answer).await else {
                reason = strings::REVIVE_TIMEOUT.into();
                continue;
            };
            let output = answer?;
            if output.status.success() {
                return published(socket, output.stdout);
            }
            if output.status.code() == Some(DAEMON_STOPPED) {
                return Err(stopped());
            }
            reason = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        }
        Err(Status::failed_precondition(strings::keeps_stopping(
            &reason,
        )))
    }

    pub(super) fn disconnected(&mut self, after: Duration, error: &Status) {
        self.revivals.connected_for(after);
        self.stopped = error
            .details()
            .windows(STOPPED_REASON.len())
            .any(|part| part == STOPPED_REASON);
    }

    /// The person asked again, which earns a full set of starts.
    pub(super) fn retry(&mut self) {
        self.revivals = Revivals::default();
        self.stopped = false;
    }
}

fn invalid() -> Status {
    Status::permission_denied(strings::BAD_LAUNCHER)
}

async fn ask(launcher: &Path, flag: &str, kill_on_drop: bool) -> Result<Output, Status> {
    if !link::trusted(launcher) {
        return Err(invalid());
    }
    Command::new(launcher)
        .arg(flag)
        .stdin(Stdio::null())
        .kill_on_drop(kill_on_drop)
        .output()
        .await
        .map_err(|_| invalid())
}

/// Accepts only an endpoint beside the one this window was opened with.
fn published(socket: &Path, answer: Vec<u8>) -> Result<PathBuf, Status> {
    let path = PathBuf::from(OsString::from_vec(answer));
    if !path.is_absolute()
        || path.parent() != socket.parent()
        || path.extension().is_none_or(|ext| ext != "grpc")
    {
        return Err(invalid());
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::link::tests::scripted;

    // Catches a daemon that crashes as it boots being started for ever.
    #[test]
    fn a_crash_loop_stops_after_three_starts() {
        let mut revivals = Revivals::default();
        let mut waits = Vec::new();
        while let Some(wait) = revivals.next() {
            waits.push(wait.as_secs());
            revivals.connected_for(Duration::from_secs(59));
            assert!(waits.len() < 9, "the starts never end");
        }
        assert_eq!(waits, [0, 1, 2]);
    }

    // Catches a window that gives up for good on a daemon that had recovered.
    #[test]
    fn a_steady_daemon_earns_new_starts() {
        let mut revivals = Revivals::default();
        while revivals.next().is_some() {}
        revivals.connected_for(Duration::from_secs(60));
        assert_eq!(revivals.next(), Some(Duration::ZERO));
    }

    fn asks(dir: &Path) -> String {
        std::fs::read_to_string(dir.join("asks")).unwrap_or_default()
    }

    fn local(dir: &Path, script: &str) -> Endpoint {
        let script = format!("echo \"$1\" >> \"${{0%/*}}/asks\"\n{script}");
        Endpoint::published(dir.join("old.grpc"), scripted(dir, &script), None)
    }

    // Catches a loop that undoes the user's stop.
    #[tokio::test]
    async fn a_stopped_daemon_is_not_retried() {
        let dir = tempfile::tempdir().unwrap();
        let error = local(dir.path(), "exit 3").revive().await.unwrap_err();
        assert_eq!(error.message(), strings::DAEMON_STOPPED);
        assert!(!qrouton_rpc::transient(&error));
        assert_eq!(asks(dir.path()), "--gpui-revive\n");
    }

    // Catches a window that takes a stop for a crash while the stop is still under way.
    #[tokio::test]
    async fn a_daemon_that_said_it_was_stopped_is_left_down_until_retry() {
        let dir = tempfile::tempdir().unwrap();
        let mut endpoint = local(dir.path(), "exit 1");
        let details = [b"\x0a\x11", STOPPED_REASON].concat().into();
        let farewell = Status::with_details(tonic::Code::Unavailable, "stopped", details);
        endpoint.disconnected(Duration::ZERO, &farewell);
        let error = endpoint.revive().await.unwrap_err();
        assert_eq!(error.message(), strings::DAEMON_STOPPED);
        assert_eq!(asks(dir.path()), "");
        endpoint.retry();
        assert!(!endpoint.stopped);
    }

    // Catches the launcher's reason being thrown away, and Retry doing nothing.
    #[tokio::test]
    async fn a_daemon_that_never_boots_leaves_the_launchers_reason() {
        let dir = tempfile::tempdir().unwrap();
        let mut endpoint = local(dir.path(), "echo 'the disk is full' >&2; exit 1");
        let error = endpoint.revive().await.unwrap_err();
        assert_eq!(error.message(), strings::keeps_stopping("the disk is full"));
        assert!(!qrouton_rpc::transient(&error));
        assert_eq!(asks(dir.path()).lines().count(), 3);
        assert!(endpoint.revive().await.is_err());
        assert_eq!(asks(dir.path()).lines().count(), 3);
        endpoint.retry();
        assert_eq!(endpoint.revivals.next(), Some(Duration::ZERO));
    }

    // Catches a window on another machine starting a daemon here, or there.
    #[tokio::test]
    async fn a_remote_window_never_starts_a_daemon() {
        let dir = tempfile::tempdir().unwrap();
        let script = r#"echo "$1" >> "${0%/*}/asks""#;
        let launcher = scripted(dir.path(), script);
        let socket = dir.path().join("link-1-ab.grpc");
        let mut remote = Endpoint::linked(&socket, "forge", launcher, None);
        assert!(!remote.revives());
        assert!(remote.revive().await.is_err());
        assert!(!asks(dir.path()).contains("revive"));
    }
}
