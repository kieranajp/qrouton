use qrouton_gpui::session::{Session, TRIAL};
use qrouton_rpc::{
    Caller, PROTOCOL,
    v1::{self, event::Payload},
};
use std::{env, path::PathBuf, time::Duration};
use tonic::Code;

fn socket() -> PathBuf {
    env::var_os("QROUTON_TRIAL_SOCKET")
        .expect("use make trial-check")
        .into()
}

#[tokio::test]
async fn incompatible_protocol_stops_before_registration() {
    let bad = Caller {
        protocol: PROTOCOL + 1,
        ..TRIAL
    };
    let err = bad
        .connect(&socket(), None, 0, "")
        .await
        .err()
        .expect("bad protocol accepted");
    assert_eq!(err.code(), Code::FailedPrecondition);
    assert!(!qrouton_rpc::transient(&err));
}

#[tokio::test]
async fn switching_sessions_leaves_other_clients_on_their_own_views() {
    let mut left = Session::default();
    let mut right = Session::default();
    let mut a = left.connect(&socket()).await.unwrap();
    let mut b = right.connect(&socket()).await.unwrap();
    assert!(left.view.chrome.slug.is_empty());
    let mut slugs: Vec<_> = left
        .view
        .chrome
        .sessions
        .iter()
        .map(|row| row.slug.as_str())
        .collect();
    slugs.sort_unstable();
    assert_eq!(slugs, ["harbour", "orchard"]);

    right.show(&mut b, "harbour".into()).await.unwrap();
    for slug in ["harbour", "orchard"] {
        left.show(&mut a, slug.into()).await.unwrap();
        assert_eq!(left.view.chrome.slug, slug);
        assert_eq!(left.view.surfaces.session, slug);
        let tab = left.view.surfaces.tabs.first().unwrap();
        assert!(tab.pinned);
        assert_eq!(tab.label, "Overview");
        assert_eq!(left.view.selected_tab(), Some(tab.id.as_str()));
    }
    assert_eq!(
        b.snapshot(None).await.unwrap().chrome.unwrap().slug,
        "harbour"
    );
    let id = a.identity.clone();
    assert_eq!(id.protocol, PROTOCOL);
    assert!(!id.build.is_empty());
    drop(a);
    let resumed = left.connect(&socket()).await.unwrap();
    assert_eq!(resumed.identity.id(), id.id());
    assert_eq!(left.view.chrome.slug, "orchard");

    drop(resumed);
    let other: PathBuf = env::var_os("QROUTON_TRIAL_OTHER").unwrap().into();
    let mut existing = Session::default();
    let mut another = existing.connect(&other).await.unwrap();
    existing.show(&mut another, "orchard".into()).await.unwrap();
    let replacement = left.connect(&other).await.unwrap();
    assert_ne!(replacement.identity.instance, id.instance);
    assert!(left.view.chrome.slug.is_empty());
    assert!(left.view.chrome.terminal.is_empty());
    assert!(left.view.surfaces.tabs.is_empty());
    assert_eq!(
        b.snapshot(None).await.unwrap().chrome.unwrap().slug,
        "harbour"
    );
}

#[tokio::test]
async fn snapshot_discards_stale_view_updates_but_keeps_sequence_gaps_and_resync() {
    let mut left = Session::default();
    let mut resumed = left.connect(&socket()).await.unwrap();
    let before = resumed.snapshot(None).await.unwrap().seq;
    left.show(&mut resumed, "orchard".into()).await.unwrap();
    let covered = resumed.snapshot(None).await.unwrap().seq;
    let mut fields = left.view.chrome.clone();
    fields.activity = "fresh".into();
    let event = |seq, payload| v1::Event {
        seq,
        payload: Some(payload),
    };
    assert!(
        !left
            .apply(
                &mut resumed,
                event(before, Payload::Chrome(Default::default()))
            )
            .await
            .unwrap()
    );
    assert_eq!(left.view.chrome.slug, "orchard");
    let gap = covered + 1_000_000;
    assert!(
        left.apply(&mut resumed, event(gap, Payload::Chrome(fields)))
            .await
            .unwrap()
    );
    assert_eq!(left.view.chrome.activity, "fresh");
    assert!(
        left.apply(&mut resumed, event(0, Payload::Resync(v1::Resync {})))
            .await
            .unwrap()
    );
    assert_ne!(left.view.chrome.activity, "fresh");
    drop(resumed);
    let mut resumed = left.connect(&socket()).await.unwrap();
    assert_eq!(resumed.after_seq, gap);
    // A cursor ahead of the daemon forces Resync only if it reached Subscribe.
    let response = tokio::time::timeout(Duration::from_secs(3), resumed.stream.message())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(matches!(
        response.event.unwrap().payload,
        Some(Payload::Resync(_))
    ));
}

#[tokio::test]
async fn expired_client_gets_a_new_identity_and_keeps_its_session() {
    let mut session = Session::default();
    let mut conn = session.connect(&socket()).await.unwrap();
    session.show(&mut conn, "orchard".into()).await.unwrap();
    let old = conn.identity.clone();
    drop(conn);
    tokio::time::sleep(Duration::from_secs(u64::from(old.grace_seconds) + 1)).await;
    let resumed = session.connect(&socket()).await.unwrap();
    assert_ne!(resumed.identity.id(), old.id());
    assert_eq!(resumed.identity.instance, old.instance);
    assert_eq!(session.view.chrome.slug, "orchard");
}

use qrouton_gpui::{
    session::{Action, Choice, Commands, Endpoint, Mode, State, View, channels},
    terminal::{Size, Target},
};
use qrouton_rpc::v1::{
    terminal_service_client::TerminalServiceClient, window_service_client::WindowServiceClient,
};
use tokio::{sync::watch, task::JoinHandle, time::timeout};

struct Desktop {
    commands: Commands,
    views: watch::Receiver<View>,
    worker: JoinHandle<()>,
}

impl Desktop {
    async fn dashboard(socket: &str, mode: Mode) -> Self {
        Self::connect(PathBuf::from(env::var_os(socket).unwrap()), mode).await
    }

    async fn connect(path: impl Into<Endpoint>, mode: Mode) -> Self {
        let (commands, views, task) = channels(path.into(), mode);
        let mut desktop = Self {
            commands,
            views,
            worker: tokio::spawn(task),
        };
        let view = desktop.wait(|_| true).await;
        assert!(view.chrome.slug.is_empty());
        desktop
    }

    async fn choose(&mut self, slug: &str) -> View {
        let mut view = self.views.borrow().clone();
        self.commands
            .choices
            .send_replace(Choice::next(&mut view, Some(slug.into())));
        self.wait(|v| v.selection == view.selection).await
    }

    async fn open(socket: &str, slug: &str) -> Self {
        let mut desktop = Self::dashboard(socket, Mode::Fixture).await;
        desktop.choose(slug).await;
        desktop
            .wait(|v| v.chrome.slug == slug && text(v).contains("started "))
            .await;
        desktop
    }

    async fn wait(&mut self, ready: impl Fn(&View) -> bool) -> View {
        let view = timeout(
            Duration::from_secs(12),
            self.views.wait_for(|v| {
                if let State::Error(e) = &v.status {
                    panic!("{e}");
                }
                matches!(v.status, State::Connected) && ready(v)
            }),
        )
        .await
        .expect("timed out waiting for desktop")
        .unwrap();
        view.clone()
    }

    fn send(&self, action: Action) {
        assert!(self.commands.send(&self.views.borrow(), action));
    }

    fn target(&self) -> Target {
        self.views.borrow().current().unwrap().target.clone()
    }

    async fn shutdown(self) {
        self.commands.shutdown();
        timeout(Duration::from_secs(2), self.worker)
            .await
            .unwrap()
            .unwrap();
    }
}

fn text(view: &View) -> String {
    view.current()
        .map(|pane| pane.screen.lock().unwrap().text())
        .unwrap_or_default()
}

#[tokio::test]
async fn attach_selects_only_loaded_sessions_and_never_starts_an_idle_provider() {
    const SOCKET: &str = "QROUTON_TRIAL_IDLE";
    let mut observer = Desktop::dashboard(SOCKET, Mode::Attach).await;
    let rejected = observer.choose("harbour").await;
    assert!(rejected.chrome.slug.is_empty());
    assert_eq!(
        rejected.notice.as_deref(),
        Some(qrouton_gpui::strings::UNLOADED)
    );
    assert!(rejected.panes.is_empty());

    let mut loader = Session::default();
    let mut conn = loader
        .connect(&PathBuf::from(env::var_os(SOCKET).unwrap()))
        .await
        .unwrap();
    assert_eq!(
        conn.snapshot(Some("harbour".into()))
            .await
            .unwrap_err()
            .code(),
        Code::NotFound
    );
    loader.show(&mut conn, "harbour".into()).await.unwrap();
    let idle = observer.choose("harbour").await;
    assert!(!idle.current().unwrap().started);
    let target = observer.target();
    observer.send(Action::Activate(target.clone()));
    observer.send(Action::TakeControl(target.clone()));
    observer
        .wait(|v| v.notice.as_deref() == Some(qrouton_gpui::strings::IDLE))
        .await;
    assert_eq!(observer.target().generation, 0);
    observer.shutdown().await;
    let listed = WindowServiceClient::new(conn.channel.clone())
        .list_terminals(conn.identity.request(v1::ListTerminalsRequest {
            session: "harbour".into(),
        }))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(listed.terminals.len(), 1);
    assert_eq!(listed.terminals[0].lifetime, target.lifetime);
    assert!(listed.terminals[0].size.is_none());
}

#[tokio::test]
async fn explicit_takeover_fences_stale_input_and_reopening_observes_the_same_child() {
    const SOCKET: &str = "QROUTON_TRIAL_HANDOFF";
    let mut owner = Desktop::open(SOCKET, "harbour").await;
    let driver = owner.target();
    let pid: u32 = text(&owner.views.borrow())
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    let mut guest = Desktop::dashboard(SOCKET, Mode::Attach).await;
    guest.choose("harbour").await;
    guest
        .wait(|v| text(v).contains(&format!("started {pid}")))
        .await;
    let watching = guest.target();
    assert_eq!(watching.generation, 0);
    guest.send(Action::Activate(watching.clone()));
    guest.send(Action::Write(watching.clone(), b"forbidden\r".to_vec()));
    guest.wait(|v| v.notice.is_some()).await;
    assert_eq!(owner.target(), driver);
    assert_eq!(guest.target(), watching);

    guest.send(Action::TakeControl(watching.clone()));
    guest.wait(|v| v.current().unwrap().writable()).await;
    owner.wait(|v| !v.current().unwrap().writable()).await;
    let first = guest.target();
    assert_eq!(first.generation, driver.generation + 1);
    guest.send(Action::Release(first.clone()));
    guest.wait(|v| !v.current().unwrap().writable()).await;
    guest.send(Action::Activate(watching.clone()));
    guest.send(Action::Write(watching.clone(), b"forbidden\r".to_vec()));
    guest.wait(|v| v.notice.is_some()).await;
    assert_eq!(guest.target(), watching);
    guest.send(Action::TakeControl(watching));
    guest.wait(|v| v.current().unwrap().writable()).await;
    let second = guest.target();
    assert!(second.generation > first.generation);
    guest.send(Action::Release(first.clone()));
    guest.send(Action::Write(first, b"stale\r".to_vec()));
    guest.wait(|v| v.notice.is_some()).await;
    guest.send(Action::Write(second, b"handoff\r".to_vec()));
    let output = owner
        .wait(|v| text(v).contains(&format!("child {pid} received handoff")))
        .await;
    assert!(!text(&output).contains("stale"));
    assert!(!text(&output).contains("forbidden"));
    guest.shutdown().await;

    let mut reopened = Desktop::dashboard(SOCKET, Mode::Attach).await;
    reopened.choose("harbour").await;
    reopened
        .wait(|v| text(v).contains("received handoff"))
        .await;
    assert_eq!(reopened.target().generation, 0);
    owner.send(Action::Activate(owner.target()));
    owner.wait(|v| v.current().unwrap().writable()).await;
    owner.send(Action::Write(owner.target(), b"returned\r".to_vec()));
    reopened
        .wait(|v| text(v).contains(&format!("child {pid} received returned")))
        .await;
    reopened.shutdown().await;
    owner.shutdown().await;
}

fn forward(path: &std::path::Path) -> (PathBuf, JoinHandle<()>) {
    use tokio::net::{UnixListener, UnixStream};
    let relay = path.with_extension("relay.grpc");
    let listener = UnixListener::bind(&relay).unwrap();
    let host = path.to_owned();
    let bridge = tokio::spawn(async move {
        let (mut client, _) = listener.accept().await.unwrap();
        let mut daemon = UnixStream::connect(host).await.unwrap();
        let _ = tokio::io::copy_bidirectional(&mut client, &mut daemon).await;
    });
    (relay, bridge)
}

#[tokio::test]
async fn replacement_socket_discards_drafts_and_requires_explicit_resume() {
    let path = PathBuf::from(env::var_os("QROUTON_TRIAL_REPLACE").unwrap());
    let (relay, bridge) = forward(&path);
    let endpoint = Endpoint::launched(relay.clone(), Some("startup notice".into())).unwrap();
    let mut client = Desktop::connect(endpoint, Mode::Normal).await;
    assert_eq!(
        client.views.borrow().notice.as_deref(),
        Some("startup notice")
    );
    client.choose("harbour").await;
    let live = client.wait(|v| text(v).contains("started ")).await;
    let old = client.target();
    assert!(live.current().unwrap().writable());
    client.send(Action::Write(old.clone(), b"old draft".to_vec()));
    client.wait(|v| text(v).contains("old draft")).await;
    let replacement = PathBuf::from(env::var_os("QROUTON_TRIAL_NEXT").unwrap());
    std::fs::remove_file(&relay).unwrap();
    std::os::unix::fs::symlink(&replacement, path.with_extension("grpc.next.grpc")).unwrap();
    bridge.abort();
    let dashboard = timeout(
        Duration::from_secs(8),
        client
            .views
            .wait_for(|v| v.epoch > live.epoch && matches!(v.status, State::Connected)),
    )
    .await
    .unwrap()
    .unwrap()
    .clone();
    assert!(
        dashboard.chrome.slug.is_empty()
            && dashboard.panes.is_empty()
            && dashboard.surfaces.tabs.is_empty()
    );
    assert_eq!(
        dashboard.notice.as_deref(),
        Some(qrouton_gpui::strings::REPLACED)
    );
    let mut inspector = TRIAL.connect(&replacement, None, 0, "").await.unwrap();
    assert_eq!(
        inspector
            .snapshot(Some("harbour".into()))
            .await
            .unwrap_err()
            .code(),
        Code::NotFound
    );
    client.choose("harbour").await;
    client.wait(|v| text(v).contains("started ")).await;
    assert_ne!(client.target().lifetime, old.lifetime);
    assert!(
        client
            .commands
            .send(&live, Action::Write(old, b"late".to_vec()))
    );
    let mut stale = client.views.borrow().clone();
    stale.epoch = live.epoch;
    assert!(client.commands.send(&stale, Action::NewShell));
    client.send(Action::Write(client.target(), b"fresh\r".to_vec()));
    let output = client.wait(|v| text(v).contains("received fresh")).await;
    assert_eq!(output.surfaces.tabs.len(), 1);
    assert!(!text(&output).contains("old draft") && !text(&output).contains("late"));
    client.shutdown().await;
}

#[tokio::test]
async fn retry_during_grace_releases_the_retained_grant_and_resumes_as_observer() {
    const SOCKET: &str = "QROUTON_TRIAL_RETRY";
    let mut owner = Desktop::open(SOCKET, "harbour").await;
    let path = PathBuf::from(env::var_os(SOCKET).unwrap());
    let (relay, bridge) = forward(&path);
    let mut guest = Desktop::connect(relay.clone(), Mode::Attach).await;
    guest.choose("harbour").await;
    guest.wait(|v| text(v).contains("started ")).await;
    guest.send(Action::TakeControl(guest.target()));
    guest.wait(|v| v.current().unwrap().writable()).await;
    owner.wait(|v| !v.current().unwrap().writable()).await;
    let previous = guest.target();
    bridge.abort();
    let mut offline = timeout(
        Duration::from_secs(5),
        guest
            .views
            .wait_for(|v| matches!(v.status, State::Error(_))),
    )
    .await
    .unwrap()
    .unwrap()
    .clone();
    std::fs::remove_file(&relay).unwrap();
    std::os::unix::fs::symlink(path, relay).unwrap();
    guest
        .commands
        .choices
        .send_replace(Choice::next(&mut offline, None));
    timeout(
        Duration::from_secs(10),
        guest.views.wait_for(|v| v.epoch > offline.epoch),
    )
    .await
    .unwrap()
    .unwrap();
    guest
        .wait(|v| v.current().is_some_and(|p| p.ready()) && text(v).contains("started "))
        .await;
    assert_eq!(guest.target().lifetime, previous.lifetime);
    assert_eq!(guest.target().generation, 0);
    owner.send(Action::Activate(owner.target()));
    owner.wait(|v| v.current().unwrap().writable()).await;
    guest.shutdown().await;
    owner.shutdown().await;
}

const TERMINALS: &str = "QROUTON_TRIAL_TERMINALS";

#[tokio::test]
async fn observer_cannot_drive_and_reopening_keeps_the_same_child() {
    let mut owner = Desktop::open(TERMINALS, "harbour").await;
    let driver = owner.target();
    assert_ne!(driver.generation, 0);
    let initial = text(&owner.views.borrow());
    let pid = initial
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse::<u32>()
        .unwrap();
    let dimensions = Size { cols: 83, rows: 23 };
    owner.commands.resize(driver.clone(), dimensions);
    owner
        .wait(|v| v.current().unwrap().screen.lock().unwrap().size == dimensions)
        .await;
    let mut observer = Desktop::open(TERMINALS, "harbour").await;
    let watching = observer.target();
    assert_eq!(watching.generation, 0);
    assert_eq!(watching.lifetime, driver.lifetime);
    let path: PathBuf = env::var_os(TERMINALS).unwrap().into();
    let mut monitor = TRIAL.connect(&path, None, 0, "harbour").await.unwrap();
    TerminalServiceClient::new(monitor.channel.clone())
        .attach(monitor.identity.request(v1::AttachRequest {
            terminal_id: driver.id.clone(),
            lifetime: driver.lifetime.clone(),
            ..Default::default()
        }))
        .await
        .unwrap();
    owner.send(Action::Write(driver.clone(), b"before resize\r".to_vec()));
    observer
        .wait(|v| text(v).contains("received before resize"))
        .await;
    let dimensions = Size { cols: 86, rows: 25 };
    owner.commands.resize(driver.clone(), dimensions);
    observer
        .wait(|v| v.current().unwrap().screen.lock().unwrap().size == dimensions)
        .await;
    let size = Size { cols: 39, rows: 11 };
    observer.commands.resize(watching.clone(), size);
    observer.send(Action::Write(watching.clone(), b"forbidden\r".to_vec()));
    observer.wait(|v| v.notice.is_some()).await;
    owner.send(Action::Write(driver.clone(), b"or".to_vec()));
    owner.send(Action::Write(driver.clone(), b"dered\r".to_vec()));
    let output = observer
        .wait(|v| text(v).contains(&format!("child {pid} received ordered")))
        .await;
    assert!(!text(&output).contains("forbidden"));
    // A slow observer must parse the first line at 83 columns and the next at 86.
    let mut slow = qrouton_gpui::terminal::Terminal::new(
        driver.id.clone(),
        driver.lifetime.clone(),
        Size::default(),
    );
    timeout(Duration::from_secs(3), async {
        let mut saw_first = false;
        loop {
            let item = monitor.stream.message().await.unwrap().unwrap();
            match item.event.and_then(|event| event.payload) {
                Some(Payload::TerminalControl(control)) => slow.control(&control),
                Some(Payload::TerminalOutput(out)) => {
                    slow.output(&out);
                    let screen = slow.pane.screen.lock().unwrap();
                    if !saw_first && screen.text().contains("received before resize") {
                        assert_eq!(screen.size.cols, 83);
                        saw_first = true;
                    }
                    if screen.text().contains("received ordered") {
                        assert!(saw_first);
                        assert_eq!(screen.size, dimensions);
                        break;
                    }
                }
                _ => (),
            }
        }
    })
    .await
    .unwrap();
    let listed = WindowServiceClient::new(monitor.channel.clone())
        .list_terminals(monitor.identity.request(v1::ListTerminalsRequest {
            session: "harbour".into(),
        }))
        .await
        .unwrap()
        .into_inner();
    let terminal = listed
        .terminals
        .iter()
        .find(|t| t.terminal_id == driver.id)
        .unwrap();
    assert_eq!(terminal.size, Some(dimensions.into()));

    owner.shutdown().await;
    observer.send(Action::Activate(watching));
    observer.wait(|v| v.current().unwrap().writable()).await;
    assert!(observer.target().generation > driver.generation);
    observer.shutdown().await;

    let mut reopened = Desktop::open(TERMINALS, "harbour").await;
    assert!(text(&reopened.views.borrow()).contains("received ordered"));
    reopened.send(Action::Write(reopened.target(), b"again\r".to_vec()));
    reopened
        .wait(|v| text(v).contains(&format!("child {pid} received again")))
        .await;
    reopened.shutdown().await;

    let mut replacement = Desktop::open("QROUTON_TRIAL_OTHER", "harbour").await;
    let current = replacement.target();
    assert_ne!(current.lifetime, driver.lifetime);
    replacement.send(Action::Write(
        Target {
            lifetime: driver.lifetime,
            ..current
        },
        b"wrong\r".to_vec(),
    ));
    replacement.wait(|v| v.notice.is_some()).await;
    replacement.shutdown().await;
}

#[tokio::test]
async fn paced_shell_reaches_the_last_byte_before_exit_and_only_explicit_close_removes_it() {
    let mut client = Desktop::open(TERMINALS, "orchard").await;
    let overview = client.views.borrow().selected_tab().unwrap().to_owned();
    client.send(Action::NewShell);
    client
        .wait(|v| v.active != v.chrome.terminal && text(v).contains("shell "))
        .await;
    let shell = client.target();
    let path: PathBuf = env::var_os(TERMINALS).unwrap().into();
    let mut monitor = TRIAL.connect(&path, None, 0, "orchard").await.unwrap();
    let mut api = TerminalServiceClient::new(monitor.channel.clone());
    api.attach(monitor.identity.request(v1::AttachRequest {
        terminal_id: shell.id.clone(),
        lifetime: shell.lifetime.clone(),
        acks: true,
        ..Default::default()
    }))
    .await
    .unwrap();
    client.send(Action::Write(
        shell.clone(),
        b"exec /bin/sh ./burst.sh\r".to_vec(),
    ));
    let (mut asks, mut bytes, mut small) = (0, 0, 0);
    timeout(Duration::from_secs(15), async {
        loop {
            let item = monitor.stream.message().await.unwrap().unwrap();
            match item.event.and_then(|e| e.payload) {
                Some(Payload::TerminalOutput(out)) if out.terminal_id == shell.id => {
                    bytes += out.data.len();
                    if !out.replay && out.data.is_empty() {
                        asks += 1;
                    } else if out.data.len() < 64 {
                        small += 1;
                    }
                    if out.data.is_empty() || out.data.len() >= 64 {
                        api.ack(monitor.identity.request(v1::AckRequest {
                            terminal_id: out.terminal_id,
                            lifetime: out.lifetime,
                            offset: out.offset + out.data.len() as u64,
                        }))
                        .await
                        .unwrap();
                    }
                }
                Some(Payload::TerminalExit(e)) if e.terminal_id == shell.id => break,
                _ => (),
            }
        }
    })
    .await
    .unwrap();
    assert!(
        asks > 0 && bytes > 128 * 1024 && small > 256,
        "{asks} requests, {bytes} bytes, {small} small packets"
    );
    let done = client
        .wait(|v| v.current().is_some_and(|p| p.exit == Some(7)))
        .await;
    assert!(text(&done).contains("last line of burst"));
    client.send(Action::Select(overview.clone()));
    client.wait(|v| v.active == v.chrome.terminal).await;
    client.send(Action::Select(shell.id.clone()));
    client
        .wait(|v| v.active == shell.id && text(v).contains("last line of burst"))
        .await;
    client.shutdown().await;
    let mut reopened = Desktop::open(TERMINALS, "orchard").await;
    assert!(reopened.views.borrow().can_close(&shell.id));
    reopened.send(Action::Close(shell.id.clone()));
    let left = reopened.wait(|v| !v.can_close(&shell.id)).await;
    assert_eq!(left.selected_tab(), Some(overview.as_str()));
    assert_eq!(left.surfaces.tabs.len(), 1);
    reopened.shutdown().await;
}
