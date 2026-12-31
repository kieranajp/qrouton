use crate::{
    link::{self, Down, Link, Question, Reason, Secret, Status, trusted, words},
    machine::Machine,
    session::Rpc,
    strings,
};
use std::{
    path::{Path, PathBuf},
    process::Stdio,
};
use tokio::{
    process::{Child, Command},
    sync::{mpsc, watch},
    task::JoinHandle,
};

mod panel;
mod restart;
mod swap;
pub(crate) use panel::{Press, Prompt, busy, failure, headline, question, said, told, well, yes};
pub use restart::{Halt, Restart};
use restart::{Restarted, Restarting};
pub(crate) use swap::{Leave, Swapping};

/// What a window needs to reach any machine.
pub struct Tools {
    pub launcher: PathBuf,
    /// The private directory that every link's socket is in.
    pub dir: PathBuf,
}

pub enum Order {
    /// Sign in to a host, open a window on this computer, or restart its daemon first.
    Connect(Swap),
    /// Open the window that Ready waits with.
    Open,
    Answer(u64, Secret),
    /// Ends the attempt at this swap, and a window that has not opened yet.
    Cancel(u64),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    Connecting,
    Asked(Question),
    /// The daemon here is giving way to the installed build.
    Restarting,
    /// Signed in. The window that is about to go has the last word.
    Ready,
    Opening,
    Opened,
    Failed(Down),
    /// A restart that brought no new window.
    Halted(Halt),
}

impl Step {
    pub(crate) fn busy(&self) -> bool {
        matches!(
            self,
            Self::Connecting | Self::Restarting | Self::Ready | Self::Opening
        )
    }
}

/// One change of window that the user asked for, to reach another machine or to finish
/// an update. Its number tells it from any other, even to the same machine.
#[derive(Clone, Debug, PartialEq)]
pub struct Swap {
    pub id: u64,
    pub machine: Machine,
    /// Settings asked for it, and shows how it goes.
    pub picked: bool,
    /// The daemon here restarts before the new window opens.
    pub restart: Option<Restart>,
}

/// How far a swap has come. It only opens a window. Nothing here touches the
/// connection of the window it leaves.
#[derive(Clone, Debug, PartialEq)]
pub struct Attempt {
    pub swap: Swap,
    pub step: Step,
}

#[derive(Clone, Default)]
pub struct News {
    pub hosts: Vec<String>,
    /// Why the list could not be read or changed.
    pub trouble: Option<String>,
    pub attempt: Option<Attempt>,
    /// For Settings in a window with no daemon.
    pub(crate) idle: Option<Rpc>,
}

#[derive(Clone)]
pub struct Desk {
    pub orders: mpsc::UnboundedSender<Order>,
    pub news: watch::Receiver<News>,
    lists: mpsc::UnboundedSender<Option<String>>,
}

impl Desk {
    pub(crate) fn order(&self, order: Order) {
        let _ = self.orders.send(order);
    }

    /// Reads the list again, without a host if it names one to forget.
    pub fn list(&self, forget: Option<String>) {
        let _ = self.lists.send(forget);
    }
}

pub(crate) struct Worker {
    orders: mpsc::UnboundedReceiver<Order>,
    lists: mpsc::UnboundedReceiver<Option<String>>,
    news: watch::Sender<News>,
}

pub(crate) fn desk() -> (Desk, Worker) {
    let (orders, taken) = mpsc::unbounded_channel();
    let (lists, listed) = mpsc::unbounded_channel();
    let (sender, news) = watch::channel(News::default());
    (
        Desk {
            orders,
            news,
            lists,
        },
        Worker {
            orders: taken,
            lists: listed,
            news: sender,
        },
    )
}

/// An attempt and what it holds, all of which goes when it does.
struct Current {
    attempt: Attempt,
    link: Option<Link>,
    restarting: Option<Restarting>,
    restarted: Option<Restarted>,
    launch: Option<Launch>,
}

impl Current {
    fn new(swap: Swap, tools: &Tools) -> Self {
        let host = swap.machine.host().map(str::to_owned);
        let link =
            host.map(|host| Link::new(host, tools.launcher.clone(), tools.dir.clone(), true));
        let mut current = Self {
            attempt: Attempt {
                swap,
                step: Step::Connecting,
            },
            link,
            restarting: None,
            restarted: None,
            launch: None,
        };
        match &current.attempt.swap.restart {
            Some(restart) => match Restarting::start(&tools.launcher, restart) {
                Ok(restarting) => {
                    current.restarting = Some(restarting);
                    current.attempt.step = Step::Restarting;
                }
                Err(halt) => current.attempt.step = Step::Halted(halt),
            },
            None if current.link.is_none() => current.open(tools),
            None => (),
        }
        current
    }

    fn open(&mut self, tools: &Tools) {
        let restarted = self.restarted.as_ref();
        // This window's own qrouton may be the old one, which would bring its daemon back.
        let program = restarted.and_then(|restarted| restarted.program.as_ref());
        let launcher = program.unwrap_or(&tools.launcher);
        match Launch::start(launcher, &self.attempt.swap.machine, restarted) {
            Ok(launch) => {
                self.launch = Some(launch);
                self.attempt.step = Step::Opening;
            }
            Err(down) => self.fail(down),
        }
    }

    fn fail(&mut self, down: Down) {
        (self.link, self.launch) = (None, None);
        self.attempt.step = if self.attempt.swap.restart.is_some() {
            Step::Halted(Halt::NoWindow(down.text))
        } else {
            Step::Failed(down)
        };
    }

    /// Returns when the step may have changed. Dropping the future loses nothing.
    async fn changed(&mut self, tools: &Tools) {
        if let Some(restarting) = &mut self.restarting {
            let ended = restarting.ended().await;
            self.restarting = None;
            match ended {
                Ok(restarted) => {
                    self.restarted = Some(restarted);
                    self.open(tools);
                }
                Err(halt) => self.attempt.step = Step::Halted(halt),
            }
            return;
        }
        if let Some(launch) = &mut self.launch {
            let ended = launch.ended().await;
            self.launch = None;
            match ended {
                Ok(()) => self.attempt.step = Step::Opened,
                Err(text) => self.fail(Down::said(Reason::Window, text)),
            }
            return;
        }
        let Some(link) = &mut self.link else {
            return std::future::pending().await;
        };
        link.changed().await;
        // Once its window is open, only that window follows the link.
        if self.attempt.step == Step::Opened {
            return;
        }
        let link::News { status, question } = link.news().clone();
        self.attempt.step = match (question, status) {
            (Some(question), _) => Step::Asked(question),
            (None, Status::Connecting) => Step::Connecting,
            (None, Status::Up(_)) => Step::Ready,
            (None, Status::Down(down)) => return self.fail(down),
        };
    }
}

async fn changed(current: &mut Option<Current>, tools: &Tools) {
    match current {
        Some(current) => current.changed(tools).await,
        None => std::future::pending().await,
    }
}

impl Worker {
    pub async fn work(&mut self, tools: Option<Tools>, machine: Machine) {
        let Some(tools) = tools else {
            return std::future::pending().await;
        };
        let idle = Rpc::idle(machine);
        self.news.send_modify(|news| news.idle = Some(idle));
        let Self {
            orders,
            lists,
            news,
        } = self;
        tokio::join!(attempts(&tools, orders, news), list(&tools, lists, news));
    }
}

async fn attempts(
    tools: &Tools,
    orders: &mut mpsc::UnboundedReceiver<Order>,
    news: &watch::Sender<News>,
) {
    let mut current: Option<Current> = None;
    loop {
        tokio::select! {
            order = orders.recv() => {
                let opened = current.as_ref().is_some_and(|c| c.attempt.step == Step::Opened);
                match (order, &mut current) {
                    (None, _) => return,
                    (Some(Order::Cancel(id)), current) => {
                        current.take_if(|current| current.attempt.swap.id == id);
                    }
                    // The new window is up, and this one is about to go.
                    _ if opened => (),
                    (Some(Order::Connect(swap)), current) => {
                        // The last one lets go before another holds the same host.
                        drop(current.take());
                        *current = Some(Current::new(swap, tools));
                    }
                    (Some(Order::Open), Some(current)) if current.attempt.step == Step::Ready => {
                        current.open(tools);
                    }
                    (Some(Order::Answer(id, text)), Some(current)) => {
                        let asked = matches!(&current.attempt.step, Step::Asked(q) if q.id == id);
                        if asked && let Some(link) = &mut current.link {
                            link.order(link::Order::Answer(id, text));
                            current.attempt.step = Step::Connecting;
                        }
                    }
                    _ => (),
                }
            }
            () = changed(&mut current, tools) => (),
        }
        let attempt = current.as_ref().map(|current| current.attempt.clone());
        news.send_if_modified(|news| {
            let changed = news.attempt != attempt;
            news.attempt = attempt;
            changed
        });
    }
}

async fn list(
    tools: &Tools,
    lists: &mut mpsc::UnboundedReceiver<Option<String>>,
    news: &watch::Sender<News>,
) {
    while let Some(forget) = lists.recv().await {
        let listed = hosts(&tools.launcher, forget.as_deref()).await;
        news.send_modify(|news| match listed {
            Ok(hosts) => (news.hosts, news.trouble) = (hosts, None),
            Err(text) => news.trouble = Some(text),
        });
    }
}

async fn hosts(launcher: &Path, forget: Option<&str>) -> Result<Vec<String>, String> {
    if !trusted(launcher) {
        return Err(strings::BAD_LAUNCHER.into());
    }
    let mut command = Command::new(launcher);
    command.args(["internal", "hosts"]);
    if let Some(host) = forget {
        command.arg(format!("--forget={host}"));
    }
    let output = command
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output()
        .await
        .map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
    }
    serde_json::from_slice(&output.stdout).map_err(|_| strings::REOPEN.to_owned())
}

/// A qrouton that is opening a window. Dropping it tells it to stop, and it takes
/// a window that is not ready with it.
struct Launch {
    child: Child,
    said: JoinHandle<String>,
}

impl Launch {
    fn start(
        launcher: &Path,
        machine: &Machine,
        restarted: Option<&Restarted>,
    ) -> Result<Self, Down> {
        if !trusted(launcher) {
            return Err(Down::said(Reason::Window, strings::BAD_LAUNCHER.into()));
        }
        let mut command = Command::new(launcher);
        command.args(["--desktop", "gpui"]);
        if let Some(host) = machine.host() {
            command.arg(format!("--host={host}"));
        }
        if let Some(restarted) = restarted {
            command.arg(format!("--session={}", restarted.session));
            if let Some(notice) = &restarted.notice {
                command.arg(format!("--notice={notice}"));
            }
        }
        let mut child = command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| Down::said(Reason::Window, error.to_string()))?;
        let said = tokio::spawn(words(child.stderr.take().unwrap()));
        Ok(Self { child, said })
    }

    async fn ended(&mut self) -> Result<(), String> {
        let ended = self.child.wait().await;
        if matches!(&ended, Ok(status) if status.success()) {
            return Ok(());
        }
        // Something it started can keep stderr open after it has gone.
        let wait = std::time::Duration::from_secs(1);
        let said = tokio::time::timeout(wait, &mut self.said).await;
        let said = said.ok().and_then(Result::ok).unwrap_or_default();
        let said = said.trim();
        Err(if said.is_empty() {
            strings::LAUNCH_ENDED.into()
        } else {
            said.into()
        })
    }
}

impl Drop for Launch {
    fn drop(&mut self) {
        // It has no id once it has been waited for, when the number may be another's.
        if let Some(pid) = self.child.id() {
            unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) };
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
