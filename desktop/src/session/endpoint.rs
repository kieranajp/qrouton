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
    process::Stdio,
};
use tokio::{process::Command, sync::mpsc};
use tonic::Status;

/// How a window finds its daemon. One on another machine never looks here.
pub struct Endpoint {
    way: Way,
    pub(super) machine: Machine,
    pub(super) notice: Option<String>,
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
        }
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
        let invalid = || Status::permission_denied(strings::BAD_LAUNCHER);
        if !link::trusted(bin) {
            return Err(invalid());
        }
        let output = Command::new(bin)
            .arg("--gpui-endpoint")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .output()
            .await
            .map_err(|_| invalid())?;
        if !output.status.success() {
            return Err(Status::unavailable(strings::NO_DAEMON));
        }
        let path = PathBuf::from(OsString::from_vec(output.stdout));
        if !path.is_absolute()
            || path.parent() != socket.parent()
            || path.extension().is_none_or(|ext| ext != "grpc")
        {
            return Err(invalid());
        }
        Ok(path)
    }
}
