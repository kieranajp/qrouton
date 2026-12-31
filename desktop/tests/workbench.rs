use qrouton_gpui::session::{DESKTOP, Session};
use qrouton_rpc::{
    Caller, PROTOCOL,
    v1::{self, event::Payload},
};
use std::{
    env,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tonic::Code;

#[path = "workbench/saves.rs"]
mod saves;

fn socket() -> PathBuf {
    env::var_os("QROUTON_GPUI_SOCKET")
        .expect("use make gpui-check")
        .into()
}

#[tokio::test]
async fn incompatible_protocol_stops_before_registration() {
    let bad = Caller {
        protocol: PROTOCOL + 1,
        ..DESKTOP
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

    let stale = a.snapshot(None).await.unwrap();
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
    let rejected = left.show(&mut a, "missing".into()).await.unwrap_err();
    assert_eq!(rejected.code(), Code::NotFound);
    assert_eq!(left.view.chrome.slug, "orchard");
    assert!(
        !left
            .apply(
                &mut a,
                v1::Event {
                    seq: stale.seq,
                    payload: stale.chrome.map(Payload::Chrome),
                }
            )
            .await
            .unwrap()
    );
    assert_eq!(left.view.chrome.slug, "orchard");
    let id = a.identity.clone();
    assert_eq!(id.protocol, PROTOCOL);
    assert!(!id.build.is_empty());
    drop(a);
    let resumed = left.connect(&socket()).await.unwrap();
    assert_eq!(resumed.identity.id(), id.id());
    assert_eq!(left.view.chrome.slug, "orchard");

    drop(resumed);
    let other: PathBuf = env::var_os("QROUTON_GPUI_OTHER").unwrap().into();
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
    session.view.mode = Mode::Fixture;
    let mut conn = session.connect(&socket()).await.unwrap();
    session.show(&mut conn, "orchard".into()).await.unwrap();
    let old = conn.identity.clone();
    // A resumed window recovers its private zoom. A new identity starts at the configured size.
    let initial = session.view.ui_scale.unwrap();
    session
        .adjust_scale(&mut conn, qrouton_gpui::session::Zoom::In)
        .await
        .unwrap();
    assert_eq!(session.view.ui_scale, Some(initial));
    drop(conn);
    let same = session.connect(&socket()).await.unwrap();
    assert_eq!(same.identity.id(), old.id());
    assert!(session.view.ui_scale.is_some_and(|s| s > initial));
    drop(same);
    tokio::time::sleep(Duration::from_secs(u64::from(old.grace_seconds) + 1)).await;
    let resumed = session.connect(&socket()).await.unwrap();
    assert_ne!(resumed.identity.id(), old.id());
    assert_eq!(resumed.identity.instance, old.instance);
    assert_eq!(session.view.ui_scale, Some(initial));
    assert_eq!(session.view.chrome.slug, "orchard");
}

use qrouton_gpui::{
    session::{
        Action, Choice, ChoiceResult, Commands, Endpoint, Mode, Slot, State, View, channels,
    },
    terminal::{Size, Target},
};
use qrouton_rpc::v1::{
    terminal_service_client::TerminalServiceClient, window_service_client::WindowServiceClient,
};
use tokio::{sync::watch, task::JoinHandle, time::timeout};

struct Desktop {
    commands: Commands,
    views: watch::Receiver<Arc<View>>,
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
        let mut view = self.views.borrow().as_ref().clone();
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
        view.as_ref().clone()
    }

    fn send(&self, action: Action) {
        assert!(self.commands.send(&self.views.borrow(), action));
    }

    /// Drops the connection through `relay`, then connects straight to the daemon.
    async fn reconnect(&mut self, relay: &Path, daemon: &Path, bridge: JoinHandle<()>) {
        bridge.abort();
        let mut offline = timeout(
            Duration::from_secs(5),
            self.views.wait_for(|v| matches!(v.status, State::Error(_))),
        )
        .await
        .unwrap()
        .unwrap()
        .as_ref()
        .clone();
        std::fs::remove_file(relay).unwrap();
        std::os::unix::fs::symlink(daemon, relay).unwrap();
        self.commands
            .choices
            .send_replace(Choice::next(&mut offline, None));
        timeout(
            Duration::from_secs(10),
            self.views.wait_for(|v| v.epoch > offline.epoch),
        )
        .await
        .unwrap()
        .unwrap();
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
async fn dashboard_leaves_saved_sessions_unloaded_until_selected() {
    const SOCKET: &str = "QROUTON_GPUI_IDLE";
    let mut observer = Desktop::dashboard(SOCKET, Mode::Normal).await;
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
    let opened = observer.choose("harbour").await;
    assert!(matches!(opened.choice, Some(ChoiceResult::Opened)));
    observer.wait(|v| text(v).contains("started ")).await;
    let target = observer.target();
    assert_ne!(target.generation, 0);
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
    assert!(listed.terminals[0].size.is_some());
}

#[tokio::test]
async fn switching_focus_keeps_both_visible_grants_and_sizes_until_takeover_or_hide() {
    const SOCKET: &str = "QROUTON_GPUI_FOCUS";
    let mut owner = Desktop::open(SOCKET, "orchard").await;
    let overview = owner.views.borrow().selected_tab().unwrap().to_owned();
    let agent = owner.target();
    owner.send(Action::NewShell);
    owner
        .wait(|v| v.active != agent.id && text(v).contains("shell "))
        .await;
    let shell = owner.target();
    let path: PathBuf = env::var_os(SOCKET).unwrap().into();
    let other = DESKTOP.connect(&path, None, 0, "orchard").await.unwrap();
    let mut api = TerminalServiceClient::new(other.channel.clone());
    for target in [&agent, &shell] {
        api.attach(other.identity.request(v1::AttachRequest {
            terminal_id: target.id.clone(),
            lifetime: target.lifetime.clone(),
            ..Default::default()
        }))
        .await
        .unwrap();
    }
    let small = Size { cols: 36, rows: 18 };
    let request = |target: &Target, takeover| {
        other.identity.request(v1::AcquireControlRequest {
            terminal_id: target.id.clone(),
            lifetime: target.lifetime.clone(),
            size: Some(small.into()),
            takeover,
        })
    };
    let sized = |v: &View, target: &Target, size| {
        v.panes
            .iter()
            .any(|p| p.target == *target && p.screen.lock().unwrap().size == size)
    };
    for cols in [71, 98] {
        let left = Size { cols, rows: 30 };
        let right = Size {
            cols: cols - 23,
            rows: 28,
        };
        owner.commands.resize(Slot::Agent, agent.clone(), left);
        owner.commands.resize(Slot::Shell, shell.clone(), right);
        owner
            .wait(|v| sized(v, &agent, left) && sized(v, &shell, right))
            .await;
        for focus in [&agent, &shell, &agent] {
            owner.send(Action::Activate(focus.clone()));
            let view = owner.wait(|v| v.active == focus.id).await;
            assert!(sized(&view, &agent, left) && sized(&view, &shell, right));
            for target in [&agent, &shell] {
                assert_eq!(
                    api.acquire_control(request(target, false))
                        .await
                        .unwrap_err()
                        .code(),
                    Code::AlreadyExists
                );
            }
        }
    }
    api.acquire_control(request(&shell, true)).await.unwrap();
    owner
        .wait(|v| {
            v.panes.iter().any(|p| {
                p.target.id == shell.id && !p.writable() && p.screen.lock().unwrap().size == small
            })
        })
        .await;
    owner
        .commands
        .resize(Slot::Shell, shell.clone(), Size::default());
    let observer = owner
        .views
        .borrow()
        .panes
        .iter()
        .find(|p| p.target.id == shell.id)
        .unwrap()
        .target
        .clone();
    owner.send(Action::Activate(observer.clone()));
    owner.wait(|v| v.active == shell.id).await;
    owner.send(Action::Click(observer));
    owner
        .wait(|v| v.current().is_some_and(|p| p.writable()))
        .await;
    owner.send(Action::Activate(agent.clone()));
    owner.wait(|v| v.active == agent.id).await;
    owner.send(Action::Select(overview));
    let hidden = owner.wait(|v| v.panes.len() == 1).await;
    assert_eq!(hidden.current().unwrap().target, agent);
    api.acquire_control(request(&shell, false)).await.unwrap();
    assert_eq!(
        api.acquire_control(request(&agent, false))
            .await
            .unwrap_err()
            .code(),
        Code::AlreadyExists
    );
    owner.shutdown().await;
    api.acquire_control(request(&agent, false)).await.unwrap();
}

#[tokio::test]
async fn closing_a_second_window_returns_control_without_restarting_the_provider() {
    const SOCKET: &str = "QROUTON_GPUI_HANDOFF";
    let mut owner = Desktop::dashboard(SOCKET, Mode::Normal).await;
    owner.choose("harbour").await;
    owner.wait(|v| text(v).contains("started ")).await;
    let driver = owner.target();
    let pid: u32 = text(&owner.views.borrow())
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    let mut guest = Desktop::dashboard(SOCKET, Mode::Normal).await;
    guest.choose("harbour").await;
    guest
        .wait(|v| text(v).contains(&format!("started {pid}")))
        .await;
    let watching = guest.target();
    assert_eq!(watching.generation, 0);
    assert_eq!(owner.target(), driver);
    guest.send(Action::Click(watching));
    guest.wait(|v| v.current().unwrap().writable()).await;
    owner.wait(|v| !v.current().unwrap().writable()).await;
    let first = guest.target();
    assert_eq!(first.generation, driver.generation + 1);
    owner.send(Action::Write(driver, b"stale\r".to_vec()));
    owner.wait(|v| v.notice.is_some()).await;
    guest.send(Action::Write(first, b"handoff\r".to_vec()));
    let output = owner
        .wait(|v| text(v).contains(&format!("child {pid} received handoff")))
        .await;
    assert!(!text(&output).contains("stale"));
    guest.shutdown().await;

    owner.send(Action::Activate(owner.target()));
    owner.wait(|v| v.current().unwrap().writable()).await;
    let mut reopened = Desktop::dashboard(SOCKET, Mode::Normal).await;
    reopened.choose("harbour").await;
    reopened
        .wait(|v| text(v).contains("received handoff"))
        .await;
    assert_eq!(reopened.target().generation, 0);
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
    let path = PathBuf::from(env::var_os("QROUTON_GPUI_REPLACE").unwrap());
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
    let replacement = PathBuf::from(env::var_os("QROUTON_GPUI_NEXT").unwrap());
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
    let mut inspector = DESKTOP.connect(&replacement, None, 0, "").await.unwrap();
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
    let mut stale = client.views.borrow().as_ref().clone();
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
    const SOCKET: &str = "QROUTON_GPUI_RETRY";
    let mut owner = Desktop::open(SOCKET, "harbour").await;
    let path = PathBuf::from(env::var_os(SOCKET).unwrap());
    let (relay, bridge) = forward(&path);
    let mut guest = Desktop::connect(relay.clone(), Mode::Normal).await;
    guest.choose("harbour").await;
    guest.wait(|v| text(v).contains("started ")).await;
    guest.send(Action::Click(guest.target()));
    guest.wait(|v| v.current().unwrap().writable()).await;
    owner.wait(|v| !v.current().unwrap().writable()).await;
    let previous = guest.target();
    guest.reconnect(&relay, &path, bridge).await;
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

fn remote_endpoint() -> Endpoint {
    let socket = PathBuf::from(env::var_os("QROUTON_GPUI_REMOTE").unwrap());
    Endpoint::remote(&socket, "forge", None).unwrap()
}

// Catches a dropped link that costs a remote window its terminal or its place at
// the daemon, and typing that is repeated when it returns.
#[tokio::test]
async fn remote_window_resumes_the_same_terminal_after_its_ssh_dies() {
    let mut desktop = Desktop::connect(remote_endpoint(), Mode::Normal).await;
    assert_eq!(desktop.views.borrow().machine.host(), Some("forge"));
    desktop.choose("octopus").await;
    desktop
        .wait(|v| v.current().is_some_and(|p| p.writable()))
        .await;
    desktop.send(Action::Write(desktop.target(), b"before\r".to_vec()));
    let live = desktop.wait(|v| text(v).contains("heard before 1")).await;
    let old = desktop.target();
    let client = live.rpc.as_ref().unwrap().identity.id().to_owned();

    let pids = std::fs::read_to_string(env::var_os("QROUTON_GPUI_SSHS").unwrap()).unwrap();
    let ssh = pids.lines().next().unwrap();
    let killed = std::process::Command::new("kill")
        .args(["-9", ssh])
        .status();
    assert!(killed.unwrap().success());
    desktop.send(Action::Write(desktop.target(), b"lost\r".to_vec()));
    let lost = desktop.views.wait_for(
        |v| matches!(&v.status, State::Error(e) if e.starts_with("Lost the connection to forge.")),
    );
    timeout(Duration::from_secs(10), lost)
        .await
        .unwrap()
        .unwrap();
    let back = desktop
        .views
        .wait_for(|v| matches!(v.status, State::Connected) && v.current().is_some());
    let back = timeout(Duration::from_secs(20), back)
        .await
        .unwrap()
        .unwrap();
    assert!(back.notice.is_some(), "nothing says that input was lost");
    drop(back);
    desktop.send(Action::Write(desktop.target(), b"after\r".to_vec()));
    let back = desktop.wait(|v| text(v).contains("heard after 2")).await;
    assert_eq!(desktop.target().lifetime, old.lifetime);
    assert_eq!(back.rpc.as_ref().unwrap().identity.id(), client);
    assert_eq!(back.machine.host(), Some("forge"));
    desktop.shutdown().await;
}

#[tokio::test]
async fn remote_window_waits_to_be_killed() {
    let _desktop = Desktop::connect(remote_endpoint(), Mode::Normal).await;
    println!("\nholding");
    std::future::pending::<()>().await;
}

/// One window of a journey from here to forge and back, and there and back again.
/// Each opens the next through the launcher beside it, as the picker does.
#[tokio::test]
async fn remote_window_swaps_there_and_back() {
    use qrouton_gpui::{
        link::Down,
        machine::Machine,
        machines::{Order, Step, Swap},
    };
    let path = |name: &str| PathBuf::from(env::var_os(name).unwrap());
    let (endpoint, log) = (path("QROUTON_TRIP_ENDPOINT"), path("QROUTON_TRIP_LOG"));
    let host = env::var("QROUTON_TRIP_HOST").unwrap_or_default();
    let place = if host.is_empty() { "here" } else { "there" };
    let endpoint = match place {
        "here" => Endpoint::launched(endpoint, None),
        _ => Endpoint::remote(&endpoint, &host, None),
    };
    let mut desktop = Desktop::connect(endpoint.unwrap(), Mode::Normal).await;
    if let Some(ready) = env::var_os("QROUTON_TRIP_READY") {
        std::fs::write(ready, "1").unwrap();
    }
    desktop.choose("octopus").await;
    desktop
        .wait(|v| v.current().is_some_and(|p| p.writable()))
        .await;
    let before = std::fs::read_to_string(&log).unwrap_or_default();
    let visits = before.lines().filter(|line| *line == place).count() + 1;
    desktop.send(Action::Write(
        desktop.target(),
        format!("{place}\r").into_bytes(),
    ));
    // The agent counts its lines, so a new process would start again.
    let heard = format!("heard {place} {visits}");
    desktop.wait(|v| text(v).contains(&heard)).await;
    std::fs::write(&log, format!("{before}{place}\n")).unwrap();
    if before.lines().count() < 3 {
        let next = if host.is_empty() {
            Machine::away("forge")
        } else {
            Machine::default()
        };
        let desk = desktop.commands.machines.clone();
        let mut news = desk.news.clone();
        let swap = Swap {
            id: 1,
            machine: next,
            picked: false,
            restart: None,
        };
        assert!(desk.orders.send(Order::Connect(swap)).is_ok());
        loop {
            timeout(Duration::from_secs(20), news.changed())
                .await
                .expect("the swap stalled")
                .unwrap();
            let step = news.borrow_and_update().attempt.clone().map(|a| a.step);
            match step {
                Some(Step::Ready) => assert!(desk.orders.send(Order::Open).is_ok()),
                Some(Step::Opened) => break,
                Some(Step::Failed(Down { text, .. })) => panic!("{text}"),
                _ => (),
            }
        }
    }
    desktop.shutdown().await;
}

const TERMINALS: &str = "QROUTON_GPUI_TERMINALS";

#[tokio::test]
async fn ordinary_input_takes_control_once_and_fences_old_bursts_on_the_same_child() {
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
    owner
        .commands
        .resize(Slot::Agent, driver.clone(), dimensions);
    owner
        .wait(|v| v.current().unwrap().screen.lock().unwrap().size == dimensions)
        .await;
    let mut observer = Desktop::open(TERMINALS, "harbour").await;
    let watching = observer.target();
    assert_eq!(watching.generation, 0);
    assert_eq!(watching.lifetime, driver.lifetime);
    let path: PathBuf = env::var_os(TERMINALS).unwrap().into();
    let mut monitor = DESKTOP.connect(&path, None, 0, "harbour").await.unwrap();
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
    owner
        .commands
        .resize(Slot::Agent, driver.clone(), dimensions);
    observer
        .wait(|v| v.current().unwrap().screen.lock().unwrap().size == dimensions)
        .await;
    let size = Size { cols: 39, rows: 11 };
    observer
        .commands
        .resize(Slot::Agent, watching.clone(), size);
    observer.send(Action::Activate(watching.clone()));
    owner.send(Action::Write(driver.clone(), b"or".to_vec()));
    owner.send(Action::Write(driver.clone(), b"dered\r".to_vec()));
    let output = observer
        .wait(|v| text(v).contains(&format!("child {pid} received ordered")))
        .await;
    assert_eq!(output.current().unwrap().target, watching);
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

    for bytes in [b"f".as_slice(), b"ir", b"st", b"\r"] {
        observer.send(Action::Write(watching.clone(), bytes.to_vec()));
    }
    owner
        .wait(|v| text(v).contains("received first") && !v.current().unwrap().writable())
        .await;
    let acquired = observer.target();
    assert_eq!(acquired.generation, driver.generation + 1);
    let watch_owner = owner.target();
    owner.send(Action::Click(watch_owner.clone()));
    owner.wait(|v| v.current().unwrap().writable()).await;
    observer.wait(|v| !v.current().unwrap().writable()).await;
    observer.send(Action::Write(
        watching.clone(),
        b"stale observer\r".to_vec(),
    ));
    observer.send(Action::Write(acquired, b"stale driver\r".to_vec()));
    observer.wait(|v| v.notice.is_some()).await;
    owner.send(Action::Write(watch_owner, b"returned\r".to_vec()));
    let output = observer
        .wait(|v| text(v).contains("received returned"))
        .await;
    assert!(!text(&output).contains("stale"));
    assert_eq!(text(&output).matches("received first").count(), 1);
    owner.shutdown().await;
    observer.send(Action::Activate(observer.target()));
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

    let mut replacement = Desktop::open("QROUTON_GPUI_OTHER", "harbour").await;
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
    let mut monitor = DESKTOP.connect(&path, None, 0, "orchard").await.unwrap();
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

fn plan_path(view: &View) -> String {
    view.chrome
        .documents
        .iter()
        .find(|doc| doc.id == "P1")
        .unwrap()
        .path
        .clone()
}

fn diff_id(view: &View) -> Option<&str> {
    view.documents
        .iter()
        .find(|(_, doc)| doc.format == "diff")
        .map(|(id, _)| id.as_str())
}

#[tokio::test]
async fn nested_agent_activity_and_repository_roles_survive_a_snapshot() {
    const SOCKET: &str = "QROUTON_GPUI_TREE";
    let mut client = Desktop::open(SOCKET, "harbour").await;
    let active = client
        .wait(|v| {
            v.tree
                .nodes
                .iter()
                .any(|node| node.id == "retry" && node.parent == "refunds")
        })
        .await;
    assert_eq!(active.tree.provider, "codex");
    assert!(active.chrome.documents.iter().any(|doc| doc.id == "R1"));
    assert!(
        active
            .chrome
            .repos
            .iter()
            .any(|r| r.role == "editing" && r.name.ends_with("billing"))
    );
    assert!(
        active
            .chrome
            .repos
            .iter()
            .any(|r| r.role == "reference" && r.name.ends_with("gateway"))
    );
    let mut observer = Desktop::dashboard(SOCKET, Mode::Normal).await;
    let snapshot = observer.choose("harbour").await;
    assert!(
        snapshot
            .tree
            .nodes
            .iter()
            .any(|node| node.id == "retry" && node.parent == "refunds")
    );
    let rejected = observer.choose("missing").await;
    assert_eq!(rejected.chrome.slug, "harbour");
    assert!(matches!(rejected.choice, Some(ChoiceResult::Rejected(_))));
    assert_eq!(
        rejected.current().unwrap().target,
        snapshot.current().unwrap().target
    );
    assert_eq!(rejected.surfaces.session, "harbour");
    let dashboard = observer.choose("").await;
    assert!(
        dashboard.tree.nodes.is_empty()
            && dashboard.surfaces.tabs.is_empty()
            && dashboard.documents.is_empty()
    );
    observer.shutdown().await;
    client.shutdown().await;
}

#[tokio::test]
async fn two_views_share_tab_order_and_close_but_keep_their_own_selection() {
    const SOCKET: &str = "QROUTON_GPUI_TABS";
    let mut left = Desktop::open(SOCKET, "harbour").await;
    let mut right = Desktop::open(SOCKET, "harbour").await;
    let initial = left.wait(|v| diff_id(v).is_some()).await;
    let diff = diff_id(&initial).unwrap().to_owned();
    left.send(Action::Select(diff.clone()));
    left.wait(|v| v.selected_tab() == Some(&diff)).await;
    right.send(Action::OpenDocument(plan_path(&initial), None));
    let opened = right
        .wait(|v| {
            v.selected_tab().is_some_and(|id| {
                v.documents
                    .get(id)
                    .is_some_and(|doc| doc.source == plan_path(&initial))
            })
        })
        .await;
    let plan = opened.selected_tab().unwrap().to_owned();
    right.send(Action::Reorder(plan.clone(), 1));
    let shared = left
        .wait(|v| v.surfaces.tabs.get(1).is_some_and(|t| t.id == plan))
        .await;
    assert!(shared.surfaces.tabs[0].pinned);
    assert_eq!(shared.selected_tab(), Some(diff.as_str()));
    assert_eq!(shared.active, shared.chrome.terminal);
    left.send(Action::Close(plan.clone()));
    let closed = right.wait(|v| !v.can_close(&plan)).await;
    assert_ne!(closed.selected_tab(), Some(plan.as_str()));
    assert!(!closed.documents.contains_key(&plan));
    left.shutdown().await;
    right.shutdown().await;
}

#[tokio::test]
async fn ordered_document_updates_keep_per_client_positions_and_ignore_late_content() {
    const SOCKET: &str = "QROUTON_GPUI_DOCUMENT";
    let mut client = Desktop::open(SOCKET, "harbour").await;
    let path = plan_path(&client.views.borrow());
    client.send(Action::OpenDocument(path.clone(), Some(3)));
    let opened = client
        .wait(|v| {
            v.selected_tab()
                .is_some_and(|id| v.documents.get(id).is_some_and(|doc| doc.line == 3))
        })
        .await;
    let id = opened.selected_tab().unwrap().to_owned();
    let mut observer = Desktop::open(SOCKET, "harbour").await;
    observer.send(Action::OpenDocument(path.clone(), Some(7)));
    observer
        .wait(|v| v.documents.get(&id).is_some_and(|doc| doc.line == 7))
        .await;
    client.send(Action::OpenDocument(path.clone(), Some(5)));
    client
        .wait(|v| {
            v.documents[&id].line == 5 && v.documents[&id].focus > opened.documents[&id].focus
        })
        .await;
    let socket = PathBuf::from(env::var_os(SOCKET).unwrap());
    let file = socket
        .parent()
        .unwrap()
        .join("harbour")
        .join("thoughts/shared/plans/P1-refunds.md");
    let provider = text(&client.wait(|v| text(v).contains("PASS")).await);
    let plan = "# Revised plan\n\n## Phase 3b — First\n### Verify\n- [ ] One\n## Phase 4b — Second\n### Verify\n- [ ] Two\n";
    std::fs::write(&file, plan).unwrap();
    client.wait(|v| v.documents[&id].text == plan).await;
    observer.wait(|v| v.documents[&id].text == plan).await;
    let met = plan.replacen("[ ]", "[x]", 1);
    std::fs::write(file, &met).unwrap();
    let revised = client.wait(|v| v.documents[&id].text == met).await;
    let other = observer.wait(|v| v.documents[&id].text == met).await;
    assert_eq!(revised.documents[&id].line, 5);
    assert_eq!(other.documents[&id].line, 7);
    for (view, phase) in [(&revised, "3b"), (&other, "4b")] {
        let d = &view.documents[&id];
        let a = qrouton_gpui::artifacts::Artifact::parse(d);
        assert!(
            a.sections
                .iter()
                .any(|s| s.phase.as_deref() == Some(phase)
                    && s.lines.contains(&(d.line as usize - 1)))
        );
        assert_eq!(a.sections[0].met, 1);
        assert_eq!(text(view), provider);
    }
    let mut reader = Session::default();
    let mut conn = reader.connect(&socket).await.unwrap();
    reader.show(&mut conn, "harbour".into()).await.unwrap();
    let seq = conn.snapshot(None).await.unwrap().seq + 10;
    let content = |seq, doc| v1::Event {
        seq,
        payload: Some(Payload::WindowContent(v1::WindowContent {
            id: id.clone(),
            document: Some(doc),
        })),
    };
    assert!(
        reader
            .apply(&mut conn, content(seq, (*revised.documents[&id]).clone()))
            .await
            .unwrap()
    );
    assert!(
        !reader
            .apply(
                &mut conn,
                content(seq - 1, (*opened.documents[&id]).clone())
            )
            .await
            .unwrap()
    );
    assert!(reader.view.documents[&id].text.contains("Revised plan"));
    reader.show(&mut conn, "orchard".into()).await.unwrap();
    assert!(
        !reader
            .apply(
                &mut conn,
                content(seq + 100, (*opened.documents[&id]).clone())
            )
            .await
            .unwrap()
    );
    assert!(reader.view.documents.is_empty());
    observer.shutdown().await;
    client.shutdown().await;
}

#[tokio::test]
async fn background_failure_and_review_keep_provider_focus_but_never_redirect_shell_input() {
    let mut client = Desktop::open("QROUTON_GPUI_BACKGROUND", "harbour").await;
    let provider = client.target();
    client.send(Action::Write(provider.clone(), b"draft".to_vec()));
    let failed = client
        .wait(|v| {
            v.surfaces.tabs.iter().any(|t| t.status == "failed")
                && text(v).contains("draft")
                && diff_id(v).is_some()
        })
        .await;
    assert_eq!(
        failed.selected_tab(),
        Some(failed.surfaces.tabs[0].id.as_str())
    );
    assert!(
        failed.documents[diff_id(&failed).unwrap()]
            .text
            .contains("+\treceipts.Save")
    );
    let command = failed
        .surfaces
        .tabs
        .iter()
        .find(|t| t.status == "failed")
        .unwrap()
        .id
        .clone();
    // A live supervisor refuses Show. The original provider must still receive the draft.
    let refused = client.choose("orchard").await;
    assert!(matches!(refused.choice, Some(ChoiceResult::Rejected(_))));
    assert_eq!(client.target(), provider);
    client.send(Action::Write(
        provider.clone(),
        b" continued\rreview\r".to_vec(),
    ));
    client
        .wait(|v| {
            text(v).contains("received draft continued")
                && v.selected_tab().is_some_and(|id| {
                    v.documents
                        .get(id)
                        .is_some_and(|doc| doc.text.contains("before merging"))
                })
        })
        .await;
    assert_eq!(client.target(), provider);
    client.send(Action::Select(command.clone()));
    let terminal = client
        .wait(|v| {
            v.active == provider.id
                && v.selected_tab() == Some(command.as_str())
                && v.panes
                    .iter()
                    .any(|pane| pane.target.id == command && pane.exit == Some(7))
        })
        .await;
    assert_eq!(terminal.panes.len(), 2);
    assert!(
        terminal
            .panes
            .iter()
            .any(|pane| pane.target.id == provider.id)
    );
    client.send(Action::NewShell);
    let shell = client
        .wait(|v| v.active != provider.id && v.current().is_some_and(|p| p.writable()))
        .await;
    let dimensions = shell
        .panes
        .iter()
        .find(|p| p.target == provider)
        .unwrap()
        .screen
        .lock()
        .unwrap()
        .size;
    client.send(Action::OpenDocument(plan_path(&shell), None));
    let displaced = client
        .wait(|v| {
            v.selected_tab()
                .is_some_and(|id| v.documents.contains_key(id))
        })
        .await;
    assert!(displaced.current().is_none());
    assert_eq!(displaced.panes.len(), 1);
    assert_eq!(displaced.panes[0].target, provider);
    assert_eq!(displaced.panes[0].screen.lock().unwrap().size, dimensions);
    client.send(Action::Activate(provider.clone()));
    client
        .wait(|v| {
            v.current()
                .is_some_and(|p| p.target == provider && p.writable())
        })
        .await;
    client.shutdown().await;
}

/// Catches a location that opens at the wrong line, reuses a tab at another line, leaves the
/// session, or is refused in a way that drops the connection.
#[tokio::test]
async fn a_location_opens_the_editor_at_its_line() {
    const SOCKET: &str = "QROUTON_GPUI_LOCATION";
    let folder = PathBuf::from(env::var_os(SOCKET).unwrap());
    let folder = std::fs::canonicalize(folder.parent().unwrap()).unwrap();
    let mut client = Desktop::open(SOCKET, "harbour").await;
    let locate = |client: &Desktop, at: &str| client.send(Action::OpenLocation(at.into()));
    let editors = |v: &View| {
        let tabs = v.surfaces.tabs.iter();
        tabs.filter(|t| t.label == "Editor").count()
    };
    let mut opened = Vec::new();
    for (n, at) in ["refund.go:3", "refund.go:7-9", "refund.go:3"]
        .into_iter()
        .enumerate()
    {
        locate(&client, at);
        let view = client
            .wait(|v| {
                editors(v) == (n + 1).min(2)
                    && v.selected_tab() != opened.last().map(String::as_str)
                    && v.panes
                        .iter()
                        .any(|p| Some(p.target.id.as_str()) == v.selected_tab())
            })
            .await;
        opened.push(view.selected_tab().unwrap().to_owned());
    }
    assert_eq!(opened[0], opened[2]);
    let log = folder.join("editor.log");
    let file = folder.join("harbour/src/billing/refund.go");
    let expected = [3, 7].map(|line| format!("+{line} {}\n", file.display()));
    timeout(Duration::from_secs(5), async {
        while std::fs::read_to_string(&log).unwrap_or_default() != expected.concat() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{:?}", std::fs::read_to_string(&log)));

    let epoch = client.views.borrow().epoch;
    for (at, reason) in [
        ("gone.go:1", "Couldn’t find gone.go"),
        ("../orchard/qrouton.json:1", "outside the qrouton session"),
    ] {
        locate(&client, at);
        let refused = client
            .wait(|v| v.notice.as_ref().is_some_and(|n| n.contains(reason)))
            .await;
        assert_eq!((editors(&refused), refused.epoch), (2, epoch));
    }
    client.shutdown().await;
}

/// Catches keys for a command reaching the agent, or the agent losing the keyboard for good.
#[tokio::test]
async fn a_clicked_command_takes_the_keyboard_and_overview_gives_it_back() {
    const SOCKET: &str = "QROUTON_GPUI_COMMAND";
    let path = PathBuf::from(env::var_os(SOCKET).unwrap());
    let (relay, bridge) = forward(&path);
    let mut client = Desktop::connect(relay.clone(), Mode::Fixture).await;
    client.choose("harbour").await;
    client
        .wait(|v| {
            text(v).contains("started ") && v.surfaces.tabs.iter().any(|t| t.status == "failed")
        })
        .await;
    let agent = client.target();
    let mut tabs = client.views.borrow().surfaces.tabs.clone().into_iter();
    let finished = tabs.find(|t| t.status == "failed").unwrap().id;
    let overview = client.views.borrow().surfaces.tabs[0].id.clone();
    let plan = plan_path(&client.views.borrow());
    let write = |client: &Desktop, line: &str| {
        client.send(Action::Write(client.target(), format!("{line}\r").into()))
    };
    let asking = |v: &View| {
        let mut tabs = v.surfaces.tabs.iter();
        tabs.find(|t| t.label == "Migration" && t.status == "running")
            .map(|t| t.id.clone())
    };
    write(&client, "ask");
    let opened = client.wait(|v| asking(v).is_some()).await;
    assert_eq!(opened.active, agent.id);
    let command = asking(&opened).unwrap();

    let leaving = [
        ("one", Action::Select(overview)),
        ("two", Action::Select(finished)),
        ("three", Action::OpenDocument(plan, None)),
        ("four", Action::Close(command.clone())),
    ];
    for (word, leave) in leaving {
        client.send(Action::Select(command.clone()));
        client
            .wait(|v| {
                v.active == command
                    && text(v).contains("Apply it?")
                    && v.current().is_some_and(|p| p.writable())
            })
            .await;
        write(&client, word);
        let answered = format!("answered {word}");
        client.wait(|v| text(v).contains(&answered)).await;
        client.send(leave);
        client
            .wait(|v| v.active == agent.id && v.selected_tab() != Some(&command))
            .await;
        write(&client, &format!("back from {word}"));
        let back = client
            .wait(|v| text(v).contains(&format!("received back from {word}")))
            .await;
        assert!(!text(&back).contains(&format!("received {word}")));
    }
    client.send(Action::NewShell);
    client
        .wait(|v| v.active != agent.id && v.current().is_some_and(|p| p.writable()))
        .await;
    client.send(Action::Close(client.target().id));
    client.wait(|v| v.active == agent.id).await;

    // Nobody has the keyboard once a command ends and the agent covers it.
    client.wait(|v| asking(v).is_none()).await;
    write(&client, "ask");
    let opened = client.wait(|v| asking(v).is_some()).await;
    let command = asking(&opened).unwrap();
    client.send(Action::Select(command.clone()));
    client
        .wait(|v| v.active == command && v.current().is_some_and(|p| p.writable()))
        .await;
    write(&client, "done");
    client
        .wait(|v| v.active == command && v.current().is_some_and(|p| p.exit == Some(0)))
        .await;
    let other = Desktop::open(SOCKET, "harbour").await;
    write(&other, "review");
    let covered = client.wait(|v| v.selected_tab() != Some(&command)).await;
    assert!(covered.current().is_none());
    client.reconnect(&relay, &path, bridge).await;
    let returned = client.wait(|v| !v.panes.is_empty()).await;
    assert!(returned.current().is_none());
    other.shutdown().await;
    client.shutdown().await;
}

#[tokio::test]
async fn vanished_tab_keeps_provider_writable() {
    const SOCKET: &str = "QROUTON_GPUI_VANISHED";
    let mut driver = Desktop::open(SOCKET, "harbour").await;
    let provider = driver.target();
    let epoch = driver.views.borrow().epoch;
    let path: PathBuf = env::var_os(SOCKET).unwrap().into();
    let mut client = DESKTOP.connect(&path, None, 0, "").await.unwrap();
    client.snapshot(Some("harbour".into())).await.unwrap();
    let mut windows = WindowServiceClient::new(client.channel.clone());
    let id = windows
        .open_shell(client.identity.request(v1::WindowServiceOpenShellRequest {
            session: "harbour".into(),
        }))
        .await
        .unwrap()
        .into_inner()
        .window_id;
    driver.wait(|view| view.can_close(&id)).await;
    let listed = windows
        .list_terminals(client.identity.request(v1::ListTerminalsRequest {
            session: "harbour".into(),
        }))
        .await
        .unwrap()
        .into_inner()
        .terminals
        .into_iter()
        .find(|t| t.terminal_id == id)
        .unwrap();
    assert!(!listed.lifetime.is_empty());
    driver.send(Action::Close(id.clone()));
    let closed = driver.wait(|view| !view.can_close(&id)).await;
    assert!(!closed.panes.iter().any(|pane| pane.target.id == id));
    let err = TerminalServiceClient::new(client.channel.clone())
        .attach(client.identity.request(v1::AttachRequest {
            terminal_id: id,
            lifetime: listed.lifetime,
            acks: true,
            ..Default::default()
        }))
        .await
        .unwrap_err();
    assert_eq!(err.code(), Code::NotFound);
    driver.send(Action::Write(provider.clone(), b"still driving\r".to_vec()));
    let echoed = driver
        .wait(|view| text(view).contains("received still driving"))
        .await;
    assert_eq!(echoed.epoch, epoch);
    assert_eq!(driver.target(), provider);
    driver.shutdown().await;
}

#[tokio::test]
async fn zoom_is_private_and_keeps_the_same_provider_grant() {
    use qrouton_gpui::session::Zoom;
    const SOCKET: &str = "QROUTON_GPUI_SCALE";
    let mut driver = Desktop::open(SOCKET, "harbour").await;
    let mut observer = Desktop::dashboard(SOCKET, Mode::Normal).await;
    let initial = observer.choose("harbour").await.ui_scale.unwrap();
    let grant = driver.target();
    driver.send(Action::Zoom(Zoom::In));
    let enlarged = driver.wait(|v| v.ui_scale > Some(initial)).await;
    assert_eq!(enlarged.current().unwrap().target, grant);
    observer.send(Action::Zoom(Zoom::Out));
    let smaller = observer
        .wait(|v| v.ui_scale.is_some_and(|s| s < initial))
        .await;
    driver.send(Action::Write(grant.clone(), b"scaled\r".to_vec()));
    observer.wait(|v| text(v).contains("received scaled")).await;
    assert_eq!(observer.views.borrow().ui_scale, smaller.ui_scale);
    assert_eq!(observer.target().generation, 0);
    assert_eq!(driver.views.borrow().ui_scale, enlarged.ui_scale);
    driver.send(Action::Zoom(Zoom::Reset));
    driver.wait(|v| v.ui_scale == Some(initial)).await;
    assert_eq!(driver.target(), grant);
    observer.shutdown().await;
    driver.shutdown().await;
}

impl Desktop {
    async fn review_document(&mut self, code: &str) -> (View, String) {
        let path = {
            let view = self.views.borrow();
            view.chrome
                .documents
                .iter()
                .find(|doc| doc.id == code)
                .map(|d| d.path.clone())
                .or_else(|| {
                    view.chrome
                        .todo_documents
                        .iter()
                        .find(|d| d.path.contains(&format!("/{code}-")))
                        .map(|d| d.path.clone())
                })
                .unwrap()
        };
        self.send(Action::OpenDocument(path.clone(), None));
        let opened = self
            .wait(|v| {
                v.selected_tab()
                    .and_then(|id| v.documents.get(id))
                    .is_some_and(|doc| doc.source == path)
            })
            .await;
        let id = opened.selected_tab().unwrap().to_owned();
        (opened, id)
    }
}

#[tokio::test]
async fn concurrent_review_preserves_drafts_rejects_stale_saves_and_sends_only_with_control() {
    use qrouton_gpui::{
        answers::Answers,
        artifacts::{Answer, Artifact},
        session::Review,
    };
    const SOCKET: &str = "QROUTON_GPUI_ANSWERS";
    let path = PathBuf::from(env::var_os(SOCKET).unwrap());
    let root = path.parent().unwrap().join("harbour");
    let captured = root.join("spec-notices");
    let mut left = Desktop::open(SOCKET, "harbour").await;
    let (before, id) = left.review_document("S1").await;
    let grant = before.conversation().unwrap().clone();
    let doc = &before.documents[&id];
    let mut drafts = Answers::default();
    let parsed = Artifact::parse(doc);
    drafts.edit(
        &before.instance,
        doc,
        &parsed.items[0],
        Answer {
            choice: "A".into(),
            note: "Local".into(),
        },
    );
    let mut right = Desktop::dashboard(SOCKET, Mode::Normal).await;
    right.choose("harbour").await;
    let (other, shared) = right.review_document("S1").await;
    assert_eq!(id, shared);
    assert_eq!(other.conversation().unwrap().generation, 0);
    let theirs = doc.text.replace("Answer:", "Answer: B");
    let hash = right
        .commands
        .review(&other, &id, Review::Save(theirs.clone()))
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let pushed = left.wait(|v| v.documents[&id].hash == hash).await;
    let fresh = &pushed.documents[&id];
    assert_eq!(fresh.text, theirs);
    let parsed = Artifact::parse(fresh);
    assert!(drafts.prepare(&before.instance, fresh, &parsed).is_none());
    assert_eq!(drafts.drafts["Q1"].copy(), "A\nLocal");
    let observed = right.wait(|v| v.documents[&id].hash == hash).await;
    assert!(
        right
            .commands
            .review(&observed, &id, Review::Send(grant.clone()))
            .await
            .is_err()
    );
    let mut old = grant.clone();
    old.generation += 1;
    assert!(
        left.commands
            .review(&pushed, &id, Review::Send(old))
            .await
            .is_err()
    );
    assert!(!captured.exists());
    let external = theirs.replacen("Answer: B", "Answer: A", 1);
    assert_ne!(external, theirs);
    let path_on_disk = root.join(&doc.source);
    let previous = path_on_disk.metadata().unwrap().modified().unwrap();
    // The poller compares size and mtime. Only the save should discover the edit.
    let replacement = path_on_disk.with_extension("tmp");
    std::fs::write(&replacement, &external).unwrap();
    std::fs::File::options()
        .write(true)
        .open(&replacement)
        .unwrap()
        .set_modified(previous)
        .unwrap();
    std::fs::rename(replacement, &path_on_disk).unwrap();
    let conflict = left
        .commands
        .review(&pushed, &id, Review::Save("stale".into()))
        .await
        .unwrap()
        .unwrap_err();
    assert_eq!(conflict.code(), Code::Aborted);
    assert_eq!(std::fs::read_to_string(&path_on_disk).unwrap(), external);
    let recovered = left
        .wait(|v| {
            v.documents[&id].text == external
                && v.documents[&id].viewport_epoch > fresh.viewport_epoch
        })
        .await;
    let fresh = &recovered.documents[&id];
    let parsed = Artifact::parse(fresh);
    assert!(drafts.prepare(&before.instance, fresh, &parsed).is_none());
    assert_eq!(drafts.drafts["Q1"].copy(), "A\nLocal");
    for line in [2, 4] {
        left.send(Action::Viewport(
            id.clone(),
            v1::ViewportReport {
                epoch: fresh.viewport_epoch,
                selected: true,
                available: true,
                intervals: vec![v1::LineInterval { line, to: line + 1 }],
                ..Default::default()
            },
        ));
        timeout(Duration::from_secs(3), async {
            while daemon_viewport(&path, &id)["intervals"]
                != serde_json::json!([{"line":line,"to":line+1}])
            {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
    }
    drafts.reapply(&before.instance, fresh, &parsed.items[0]);
    let mine = drafts.prepare(&before.instance, fresh, &parsed).unwrap();
    let saved = left
        .commands
        .review(&recovered, &id, Review::Save(mine.clone()))
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    right.wait(|v| v.documents[&id].text == mine).await;
    let latest = left.wait(|v| v.documents[&id].hash == saved).await;
    assert!(
        left.commands
            .review(&pushed, &id, Review::Send(grant.clone()))
            .await
            .is_err()
    );
    assert!(!captured.exists());
    left.send(Action::Write(grant.clone(), b"draft".to_vec()));
    left.send(Action::Write(grant.clone(), vec![0x15]));
    assert_eq!(
        left.commands
            .review(&latest, &id, Review::Send(grant.clone()))
            .await
            .unwrap()
            .unwrap(),
        None
    );
    left.send(Action::Write(grant, b"barrier\r".to_vec()));
    left.wait(|v| text(v).contains("received barrier")).await;
    assert_eq!(
        std::fs::read_to_string(captured).unwrap(),
        format!(
            "\x1b[200~I've answered the design questions in {}. Please fold them into Decisions.\x1b[201~\n",
            doc.source
        )
    );
    let mut observer = Desktop::open(SOCKET, "harbour").await;
    let (observed, shared) = observer.review_document("S1").await;
    let target = observed.conversation().unwrap().clone();
    assert_eq!(target.generation, 0);
    assert!(left.target().generation != 0);
    assert_eq!(
        observer
            .commands
            .review(&observed, &shared, Review::Send(target))
            .await
            .unwrap()
            .unwrap(),
        None
    );
    left.wait(|v| !v.current().unwrap().writable()).await;
    observer.send(Action::Write(observer.target(), b"sent again\r".to_vec()));
    left.wait(|v| text(v).contains("received sent again")).await;
    assert_eq!(
        std::fs::read_to_string(root.join("spec-notices"))
            .unwrap()
            .lines()
            .count(),
        2
    );
    let captured = root.join("other-notices");
    let mut notices = String::new();
    for (code, choice, line) in [
        (
            "A1",
            "accept",
            "I've triaged the findings in thoughts/shared/audits/A1-retries.md. Please plan the accepted findings.",
        ),
        (
            "T1",
            "done",
            "I've updated the todos in thoughts/shared/todos/T1-launch.md.",
        ),
    ] {
        let (opened, id) = observer.review_document(code).await;
        let doc = &opened.documents[&id];
        let a = Artifact::parse(doc);
        let item = &a.items[0];
        let mut edits = Answers::default();
        edits.edit(
            &opened.instance,
            doc,
            item,
            Answer {
                choice: choice.into(),
                note: "Confirmed".into(),
            },
        );
        edits.commit(&item.key);
        let saved = edits.begin(&opened.instance, doc, &a, 0).unwrap();
        let hash = observer
            .commands
            .review(&opened, &id, Review::Save(saved.clone()))
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        edits.acknowledge(hash.clone());
        let latest = observer.wait(|v| v.documents[&id].hash == hash).await;
        assert!(edits.reconcile(&latest.instance, Some(&latest.documents[&id]), 1));
        assert!(edits.drafts.is_empty());
        let shared = right
            .wait(|v| v.documents.get(&id).is_some_and(|d| d.text == saved))
            .await;
        assert_eq!(
            std::fs::read_to_string(root.join(&doc.source)).unwrap(),
            saved
        );
        let target = latest.conversation().unwrap().clone();
        observer.send(Action::Write(
            target.clone(),
            format!("saved {code}\r").into_bytes(),
        ));
        observer
            .wait(|v| text(v).contains(&format!("received saved {code}")))
            .await;
        assert_eq!(
            std::fs::read_to_string(&captured).unwrap_or_default(),
            notices
        );
        assert!(
            observer
                .commands
                .review(&latest, &id, Review::Send(target.clone()))
                .await
                .unwrap()
                .unwrap()
                .is_none()
        );
        observer.send(Action::Write(target, format!("done {code}\r").into_bytes()));
        observer
            .wait(|v| text(v).contains(&format!("received done {code}")))
            .await;
        notices.push_str(&format!("\x1b[200~{line}\x1b[201~\n"));
        assert_eq!(std::fs::read_to_string(&captured).unwrap(), notices);
        let saved_doc = &shared.documents[&id];
        let parsed = Artifact::parse(saved_doc);
        let mut answer = parsed.items[0].saved.clone();
        answer.note = "Unsaved".into();
        edits.edit(&shared.instance, saved_doc, &parsed.items[0], answer);
        let removed = String::from("# All clear\n");
        observer
            .commands
            .review(&latest, &id, Review::Save(removed.clone()))
            .await
            .unwrap()
            .unwrap();
        right.wait(|v| v.documents[&id].text == removed).await;
        right.shutdown().await;
        right = Desktop::dashboard(SOCKET, Mode::Normal).await;
        right.choose("harbour").await;
        let reopened = right
            .wait(|v| v.documents.get(&id).is_some_and(|d| d.text == removed))
            .await;
        let gone = &reopened.documents[&id];
        let missing = Artifact::parse(gone);
        assert!(missing.items.is_empty());
        assert_eq!(
            edits
                .conflicts(&reopened.instance, gone, &missing)
                .unwrap()
                .1
                .answer
                .note,
            "Unsaved"
        );
        assert!(edits.prepare(&reopened.instance, gone, &missing).is_none());
    }
    observer.shutdown().await;
    right.shutdown().await;
    left.shutdown().await;
}

fn daemon_viewport(path: &std::path::Path, id: &str) -> serde_json::Value {
    daemon_window(path, serde_json::json!({"op":"viewport","id":id}))["viewport"].clone()
}

fn daemon_window(path: &std::path::Path, request: serde_json::Value) -> serde_json::Value {
    use serde_json::Value;
    use std::{
        io::{BufRead, BufReader, Write},
        os::unix::net::UnixStream,
    };
    let provider =
        std::fs::read_to_string(path.parent().unwrap().join("harbour/provider-socket")).unwrap();

    let mut connection = UnixStream::connect(&provider).unwrap();
    connection
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    writeln!(connection, "{request}").unwrap();
    let mut reply = String::new();
    BufReader::new(connection).read_line(&mut reply).unwrap();
    let response: Value = serde_json::from_str(&reply).unwrap();
    assert!(response.get("error").is_none(), "{response}");
    response
}

#[tokio::test]
async fn diagram_replies_and_visible_lines_expire_with_their_request_and_epoch() {
    use serde_json::json;
    const SOCKET: &str = "QROUTON_GPUI_DRAW";
    let path = PathBuf::from(env::var_os(SOCKET).unwrap());
    let mut client = Desktop::open(SOCKET, "harbour").await;
    let (opened, id) = client.review_document("R1").await;
    let doc = &opened.documents[&id];
    client.send(Action::Draw(id.clone(), doc.hash.clone()));
    let mut rendered = client
        .wait(|v| v.diagrams.get(&id).is_some_and(|d| !d.drawings.is_empty()))
        .await;
    let drawings = rendered.diagrams.get_mut(&id).unwrap();
    let line = doc.text.lines().position(|l| l == "```d2").unwrap() as i32 + 1;
    let drawing = qrouton_gpui::svg::Drawing::parse(&drawings.drawings[&line].svg).unwrap();
    assert_eq!(drawing.families(), ["Inter".to_owned()].into());
    let (width, _) = drawing.size();
    let image = drawing.image(width * 2.).unwrap();
    assert!(
        image
            .as_bytes(0)
            .unwrap()
            .chunks_exact(4)
            .any(|pixel| pixel == [0x4d, 0x38, 0x34, 0xff])
    );
    let mut late = (*drawings.drawings[&line]).clone();
    late.request = late.request.wrapping_add(1);
    late.svg.clear();
    late.error = "earlier failure".into();
    assert!(!drawings.accept(late));
    assert!(!drawings.accept(v1::RenderedDiagram {
        line,
        request: drawings.request,
        ..Default::default()
    }));
    assert!(drawings.drawings[&line].error.is_empty());
    let viewport = || daemon_viewport(&path, &id);
    let report = v1::ViewportReport {
        epoch: doc.viewport_epoch,
        seq: 1,
        selected: true,
        available: true,
        intervals: vec![v1::LineInterval { line, to: line + 2 }],
    };
    client.send(Action::Viewport(id.clone(), report.clone()));
    timeout(Duration::from_secs(3), async {
        while viewport()["available"] != true {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(viewport()["intervals"], json!([{"line":line,"to":line+2}]));
    client.send(Action::Select(opened.surfaces.tabs[0].id.clone()));
    timeout(Duration::from_secs(3), async {
        while viewport()["selected"] != false {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let mut observer = Session::default();
    let mut connection = observer.connect(&path).await.unwrap();
    observer
        .show(&mut connection, "harbour".into())
        .await
        .unwrap();
    let mut api = WindowServiceClient::new(connection.channel.clone());
    let fresh = api
        .content(
            connection
                .identity
                .request(v1::WindowServiceContentRequest {
                    window_id: id.clone(),
                }),
        )
        .await
        .unwrap()
        .into_inner()
        .document
        .unwrap();
    assert_ne!(fresh.viewport_epoch, report.epoch);
    api.report_viewport(
        connection
            .identity
            .request(v1::WindowServiceReportViewportRequest {
                window_id: id.clone(),
                report: Some(v1::ViewportReport { seq: 100, ..report }),
            }),
    )
    .await
    .unwrap();
    assert_eq!(viewport()["available"], false);
    client.shutdown().await;
}

#[tokio::test]
async fn first_run_ticket_ownership_empty_draft_refusal_clone_retry_roles_and_cleanup() {
    use v1::{
        assembly_service_client::AssemblyServiceClient,
        first_run_service_client::FirstRunServiceClient,
        picker_service_client::PickerServiceClient, session_service_client::SessionServiceClient,
        workbench_service_client::WorkbenchServiceClient,
    };
    let path = PathBuf::from(env::var_os("QROUTON_GPUI_SETUP").unwrap());
    let mut desktop = Desktop::dashboard("QROUTON_GPUI_SETUP", Mode::Normal).await;
    let first = desktop.views.borrow().clone();
    assert!(first.chrome.welcoming);
    let rpc = first.rpc.as_ref().unwrap();
    let id = &rpc.identity;
    let chan = rpc.channel.clone();
    let mut setup = FirstRunServiceClient::new(chan.clone());
    setup
        .save(id.request(v1::FirstRunServiceSaveRequest {
            input: Some(v1::FirstRunInput {
                root: path.parent().unwrap().to_str().unwrap().into(),
                orgs: vec!["fixture".into()],
                ..Default::default()
            }),
        }))
        .await
        .unwrap();
    desktop.wait(|v| !v.chrome.welcoming).await;
    let peer = Caller {
        name: "wails",
        ..DESKTOP
    }
    .subscribe(&path, None, 0, "", &["window"], true)
    .await
    .unwrap();
    // A second stale editor draft must reach the daemon and return a conflict.
    {
        use qrouton_gpui::settings::{input_from, save_changes};
        let load = || async {
            v1::settings_service_client::SettingsServiceClient::new(chan.clone())
                .load(id.request(v1::SettingsServiceLoadRequest {}))
                .await
                .unwrap()
                .into_inner()
                .view
                .unwrap()
        };
        let first = load().await;
        let mut writer = Session::default();
        let connection = writer.connect(&path).await.unwrap();
        let old = writer.view.rpc.clone().unwrap();
        let second = load().await;
        assert!(second.supports_baseline);
        let mut original = input_from(&first);
        original.editor = "code {path}".into();
        let mut draft = input_from(&second);
        draft.editor = "zed {path}".into();
        save_changes(rpc.clone(), &first, &original).await.unwrap();
        drop(connection);
        let _resumed = writer.connect(&path).await.unwrap();
        let resumed = writer.view.rpc.clone().unwrap();
        assert_eq!(resumed.identity.instance, old.identity.instance);
        assert_eq!(
            save_changes(old, &second, &draft).await.unwrap_err().code(),
            Code::Unavailable
        );
        assert_eq!(load().await.editor, original.editor);
        let mut disjoint = input_from(&second);
        disjoint.chime = !second.chime;
        let (_, merged) = save_changes(resumed.clone(), &second, &disjoint)
            .await
            .unwrap();
        assert_eq!(merged.editor, original.editor);
        assert_eq!(merged.chime, disjoint.chime);
        let conflict = save_changes(resumed, &second, &draft).await.unwrap_err();
        assert_eq!(conflict.code(), Code::Aborted);
        assert!(conflict.message().contains("Reload"));
        assert!(!conflict.details().is_empty());
        assert_eq!(load().await.editor, original.editor);
    }
    let mut workbench = WorkbenchServiceClient::new(chan.clone());
    let mut assembly = AssemblyServiceClient::new(chan.clone());
    let mut other = AssemblyServiceClient::new(peer.channel.clone());
    let ticket = "https://github.com/fixture/api/issues/42";
    for _ in 0..2 {
        assert_eq!(
            workbench
                .offer(id.request(v1::WorkbenchServiceOfferRequest {
                    url: ticket.into(),
                    ..Default::default()
                }))
                .await
                .unwrap()
                .into_inner()
                .outcome,
            "queued"
        );
    }
    assert!(
        assembly
            .pending(id.request(v1::AssemblyServicePendingRequest {}))
            .await
            .unwrap()
            .into_inner()
            .ticket
            .is_empty()
    );
    let claim = other
        .begin(peer.identity.request(v1::AssemblyServiceBeginRequest {}))
        .await
        .unwrap()
        .into_inner()
        .seed
        .unwrap();
    assert_eq!(claim.ticket, ticket);
    assert!(
        assembly
            .begin(id.request(v1::AssemblyServiceBeginRequest {}))
            .await
            .is_err()
    );
    other
        .end(peer.identity.request(v1::AssemblyServiceEndRequest {
            generation: claim.generation as u64,
        }))
        .await
        .unwrap();
    let seed = assembly
        .begin(id.request(v1::AssemblyServiceBeginRequest {}))
        .await
        .unwrap()
        .into_inner()
        .seed
        .unwrap();
    assert!(
        other
            .begin(peer.identity.request(v1::AssemblyServiceBeginRequest {}))
            .await
            .is_err()
    );
    assert!(
        workbench
            .offer(id.request(v1::WorkbenchServiceOfferRequest {
                url: ticket.into(),
                ..Default::default()
            }))
            .await
            .is_err()
    );
    let repo = |id: &str, role: &str| v1::RepoPick {
        id: format!("fixture/{id}"),
        role: role.into(),
        base: String::new(),
    };
    let draft = v1::DraftInput {
        name: "Scratch".into(),
        mode: "assistant".into(),
        runner: "codex".into(),
        profile: "offline".into(),
        prefix: "feat".into(),
        entropy: seed.entropy.clone(),
        repos: vec![repo("api", "editing")],
        ..Default::default()
    };
    let scratch = format!("scratch-{}", seed.entropy);
    for mode in ["rpi", "assistant"] {
        let refused = assembly
            .create(id.request(v1::AssemblyServiceCreateRequest {
                draft: Some(v1::DraftInput {
                    mode: mode.into(),
                    repos: Vec::new(),
                    ..draft.clone()
                }),
            }))
            .await
            .unwrap_err();
        assert_eq!(refused.code(), Code::InvalidArgument);
        assert!(refused.message().contains("Pick a repository"));
    }
    assembly
        .create(id.request(v1::AssemblyServiceCreateRequest {
            draft: Some(draft.clone()),
        }))
        .await
        .unwrap();
    assembly
        .end(id.request(v1::AssemblyServiceEndRequest {
            generation: seed.generation as u64,
        }))
        .await
        .unwrap();
    desktop
        .wait(|v| {
            v.chrome.slug == scratch
                && v.chrome
                    .sessions
                    .iter()
                    .any(|row| row.slug == scratch && row.profile == "offline")
        })
        .await;
    let mut picker = PickerServiceClient::new(chan.clone());
    picker
        .escalate(id.request(v1::PickerServiceEscalateRequest {
            slug: scratch.clone(),
        }))
        .await
        .unwrap();
    let request_id = desktop.wait(|v| v.chrome.picker).await.chrome.picker_id;
    picker
        .cancel(id.request(v1::PickerServiceCancelRequest {
            slug: scratch.clone(),
            request_id,
        }))
        .await
        .unwrap();
    desktop.wait(|v| !v.chrome.picker).await;
    let seed = assembly
        .begin(id.request(v1::AssemblyServiceBeginRequest {}))
        .await
        .unwrap()
        .into_inner()
        .seed
        .unwrap();
    let mut retry = v1::DraftInput {
        name: "Pair".into(),
        entropy: seed.entropy.clone(),
        repos: vec![repo("broken", "editing")],
        ..draft
    };
    assert!(
        assembly
            .create(id.request(v1::AssemblyServiceCreateRequest {
                draft: Some(retry.clone())
            }))
            .await
            .is_err()
    );
    let pair = format!("pair-{}", seed.entropy);
    assert!(
        !path
            .parent()
            .unwrap()
            .join(&pair)
            .join("qrouton.json")
            .exists()
    );
    retry.repos = vec![repo("api", "editing"), repo("docs", "reference")];
    assembly
        .create(id.request(v1::AssemblyServiceCreateRequest { draft: Some(retry) }))
        .await
        .unwrap();
    assembly
        .end(id.request(v1::AssemblyServiceEndRequest {
            generation: seed.generation as u64,
        }))
        .await
        .unwrap();
    let shown = desktop
        .wait(|v| v.chrome.slug == pair && v.chrome.repos.len() == 2)
        .await;
    assert_eq!(shown.chrome.repos[0].role, "editing");
    assert_eq!(shown.chrome.repos[1].role, "reference");
    let mut sessions = SessionServiceClient::new(chan);
    let root = path.parent().unwrap().join(&pair);
    std::fs::write(root.join("src/api/pending"), "local").unwrap();
    let dirty = sessions
        .uncommitted(id.request(v1::SessionServiceUncommittedRequest { slug: pair.clone() }))
        .await
        .unwrap()
        .into_inner()
        .repositories;
    assert_eq!(dirty, ["fixture/api"]);
    sessions
        .cleanup(id.request(v1::SessionServiceCleanupRequest { slug: pair }))
        .await
        .unwrap();
    assert!(!root.exists());
    assert!(path.parent().unwrap().join(&scratch).exists());
    let request = v1::WorkbenchServiceOfferRequest {
        url: ticket.into(),
        ..Default::default()
    };
    workbench.offer(id.request(request)).await.unwrap();
    let interrupted = other
        .begin(peer.identity.request(v1::AssemblyServiceBeginRequest {}))
        .await
        .unwrap()
        .into_inner()
        .seed
        .unwrap();
    drop(peer);
    drop(other);
    let reclaimed = tokio::time::timeout(std::time::Duration::from_secs(3), async {
        loop {
            let waiting = assembly
                .pending(id.request(v1::AssemblyServicePendingRequest {}))
                .await
                .unwrap()
                .into_inner();
            if !waiting.ticket.is_empty() {
                assert_eq!(waiting.ticket, ticket);
                return assembly
                    .begin(id.request(v1::AssemblyServiceBeginRequest {}))
                    .await
                    .unwrap()
                    .into_inner()
                    .seed
                    .unwrap();
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(reclaimed.ticket, ticket);
    assert_eq!(reclaimed.entropy, interrupted.entropy);
    assert!(reclaimed.generation > interrupted.generation);
    assembly
        .end(id.request(v1::AssemblyServiceEndRequest {
            generation: reclaimed.generation as u64,
        }))
        .await
        .unwrap();
    desktop.shutdown().await;
}

#[test]
fn raw_socket_arguments_cannot_open_an_unlaunched_desktop() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("host.grpc");
    for name in [None, Some("window-1")] {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_qrouton-gpui"))
            .arg(&socket)
            .args(name)
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert_eq!(
            String::from_utf8_lossy(&output.stderr).trim(),
            qrouton_gpui::strings::USAGE
        );
    }
    // Catches a host that is dropped, which would open this computer's daemon.
    for host in [&["--host"][..], &["--host", ""], &["--hots", "forge"]] {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_qrouton-gpui"))
            .arg(&socket)
            .args(["window-1", "--start", ""])
            .args(host)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1));
        assert_eq!(
            String::from_utf8_lossy(&output.stderr).trim(),
            qrouton_gpui::strings::USAGE
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
fn startup_with_full_stderr_returns_failure_without_panicking() {
    let dir = tempfile::tempdir().unwrap();
    let full = std::fs::File::options()
        .write(true)
        .open("/dev/full")
        .unwrap();
    let status = std::process::Command::new(env!("CARGO_BIN_EXE_qrouton-gpui"))
        .arg(dir.path().join("host.grpc"))
        .args(["window-1", "--start", ""])
        .stderr(full)
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(1));
}

// Catches a drag that moves the wrong session, or lands on the other side of the one it met.
#[gpui::test]
fn dragging_a_session_asks_the_daemon_to_move_it(cx: &mut gpui::TestAppContext) {
    use gpui::{Modifiers, MouseButton::Left, point, px};
    use qrouton_gpui::window::Workbench;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let path = PathBuf::from(env::var_os("QROUTON_GPUI_MOVE").unwrap());
    let mut other = rt.block_on(Desktop::connect(path.clone(), Mode::Normal));
    let _guard = rt.enter();
    let (commands, updates, task) = channels(path.into(), Mode::Normal);
    let worker = rt.spawn(task);
    let (_root, cx) =
        cx.add_window_view(|window, cx| Workbench::new(commands, updates, window, cx));
    let order = |view: &View| Vec::from_iter(view.chrome.sessions.iter().map(|s| s.slug.clone()));
    let mut expected = order(&other.views.borrow());
    assert_eq!(expected.len(), 4);
    // Rows are read from the screen, so this waits for the daemon's order to be drawn.
    let settle = |cx: &mut gpui::VisualTestContext, expected: &[String]| {
        let start = std::time::Instant::now();
        loop {
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear(cx));
            let rows = expected.iter().map(|slug| {
                let id: &'static str = Box::leak(format!("session-{slug}").into_boxed_str());
                cx.debug_bounds(id).map(|bounds| bounds.center())
            });
            let rows = Vec::from_iter(rows);
            if rows.iter().all(Option::is_some) && rows.is_sorted_by_key(|at| at.unwrap().y) {
                return Vec::from_iter(rows.into_iter().flatten());
            }
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "{expected:?} was not drawn"
            );
            rt.block_on(async { tokio::time::sleep(Duration::from_millis(5)).await });
        }
    };
    for (from, to) in [(0, 2), (3, 1), (3, 0), (0, 3)] {
        let rows = settle(cx, &expected);
        cx.simulate_mouse_down(rows[from], Left, Modifiers::default());
        for at in [rows[from] + point(px(0.), px(9.)), rows[to]] {
            cx.simulate_mouse_move(at, Some(Left), Modifiers::default());
        }
        cx.simulate_mouse_up(rows[to], Left, Modifiers::default());
        let moved = expected.remove(from);
        expected.insert(to, moved);
        settle(cx, &expected);
        rt.block_on(other.wait(|view| order(view) == expected));
    }
    assert!(cx.debug_bounds("workbench-notice").is_none());
    worker.abort();
    rt.block_on(other.shutdown());
}

// Catches files that appear after a failed check being deleted, and a check that keeps failing
// leaving the session stuck.
#[gpui::test]
fn clean_up_after_a_failed_check_spares_files_it_then_finds(cx: &mut gpui::TestAppContext) {
    use gpui::{Modifiers, MouseButton};
    use qrouton_gpui::{strings, window::Workbench};
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let path = PathBuf::from(env::var_os("QROUTON_GPUI_CLEANUP").unwrap());
    let sessions = path.parent().unwrap().canonicalize().unwrap();
    let checkout = sessions.join("harbour/src/api");
    let index = std::process::Command::new("git")
        .arg("-C")
        .arg(&checkout)
        .args(["rev-parse", "--path-format=absolute", "--git-path", "index"])
        .output()
        .unwrap();
    let index = PathBuf::from(String::from_utf8(index.stdout).unwrap().trim());
    assert!(index.starts_with(&sessions), "{index:?}");
    let sound = std::fs::read(&index).unwrap();

    let _guard = rt.enter();
    let (commands, updates, task) = channels(path.into(), Mode::Normal);
    let worker = rt.spawn(task);
    let (_root, cx) =
        cx.add_window_view(|window, cx| Workbench::new(commands, updates, window, cx));
    cx.simulate_accessibility_activation();
    let until = |cx: &mut gpui::VisualTestContext,
                 what: &str,
                 ready: &dyn Fn(&mut gpui::VisualTestContext) -> bool| {
        let start = std::time::Instant::now();
        loop {
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear(cx));
            if ready(cx) {
                return;
            }
            assert!(start.elapsed() < Duration::from_secs(8), "no {what}");
            rt.block_on(async { tokio::time::sleep(Duration::from_millis(5)).await });
        }
    };
    let says = |cx: &mut gpui::VisualTestContext, text: &str| {
        cx.update(|window, _| window.debug_a11y_tree_json().unwrap())
            .contains(text)
    };
    let fail_the_check = |cx: &mut gpui::VisualTestContext| {
        std::fs::write(&index, "not an index").unwrap();
        until(cx, "session", &|cx| {
            cx.debug_bounds("session-harbour").is_some()
        });
        let row = cx.debug_bounds("session-harbour").unwrap().center();
        cx.simulate_mouse_down(row, MouseButton::Right, Modifiers::default());
        cx.simulate_mouse_up(row, MouseButton::Right, Modifiers::default());
        until(cx, "menu", &|cx| {
            cx.debug_bounds("session-Clean up…").is_some()
        });
        let clean = cx.debug_bounds("session-Clean up…").unwrap().center();
        cx.simulate_click(clean, Modifiers::default());
        until(cx, "warning", &|cx| says(cx, strings::CHANGES_UNKNOWN));
    };
    let press = |cx: &mut gpui::VisualTestContext| {
        let clean = cx.debug_bounds("apply-session").unwrap().center();
        cx.simulate_click(clean, Modifiers::default());
    };

    fail_the_check(cx);
    std::fs::write(&index, &sound).unwrap();
    let pending = checkout.join("pending");
    std::fs::write(&pending, "local").unwrap();
    press(cx);
    until(cx, "refusal", &|cx| {
        says(
            cx,
            "harbour/api has uncommitted changes, so nothing was deleted.",
        )
    });
    assert_eq!(std::fs::read_to_string(&pending).unwrap(), "local");

    fail_the_check(cx);
    press(cx);
    until(cx, "deletion", &|_| !sessions.join("harbour").exists());
    assert!(sessions.join("orchard").exists());
    worker.abort();
}

// Catches a report whose text changes on its way here, and a cancel that never reaches the daemon.
#[gpui::test]
fn a_queued_bug_report_can_be_read_and_cancelled(cx: &mut gpui::TestAppContext) {
    use qrouton_gpui::window::Workbench;
    const SOCKET: &str = "QROUTON_GPUI_REPORT";
    const TITLE: &str = "Reload leaves a closed tab on screen";
    const BODY: &str = "First line.\n\n![shot](https://example.com/shot.png)\n\t<b>“quoted”</b>\n";
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let path = PathBuf::from(env::var_os(SOCKET).unwrap());
    let other = rt.block_on(Desktop::open(SOCKET, "harbour"));
    let ask = |op: &str, report: serde_json::Value| {
        let request = serde_json::json!({"op": op, "id": "one", "bug_report": report});
        daemon_window(&path, request)["bug_report"]["status"].clone()
    };
    let report = serde_json::json!({
        "id": "one", "title": TITLE, "body": BODY, "deadline": "2999-01-01T00:00:00Z",
    });
    assert_eq!(ask("queue-bug-report", report), "pending");
    let _guard = rt.enter();
    let (commands, updates, task) = channels(path.clone().into(), Mode::Normal);
    let worker = rt.spawn(task);
    let (_root, cx) =
        cx.add_window_view(|window, cx| Workbench::new(commands, updates, window, cx));
    cx.simulate_accessibility_activation();
    let until = |cx: &mut gpui::VisualTestContext,
                 what: &str,
                 ready: &dyn Fn(&mut gpui::VisualTestContext) -> bool| {
        let start = std::time::Instant::now();
        loop {
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear(cx));
            if ready(cx) {
                return;
            }
            assert!(start.elapsed() < Duration::from_secs(8), "no {what}");
            rt.block_on(async { tokio::time::sleep(Duration::from_millis(5)).await });
        }
    };
    for id in ["session-harbour", "review-bug-report"] {
        until(cx, id, &|cx| cx.debug_bounds(id).is_some());
        let at = cx.debug_bounds(id).unwrap().center();
        cx.simulate_click(at, Default::default());
    }
    until(cx, "report", &|cx| {
        cx.debug_bounds("bug-report-body").is_some()
    });
    let tree = cx.update(|window, _| window.debug_a11y_tree_json().unwrap());
    let tree: serde_json::Value = serde_json::from_str(&tree).unwrap();
    for text in [TITLE, BODY] {
        let mut nodes = tree["nodes"].as_object().unwrap().values();
        assert!(nodes.any(|node| node["aria"]["label"] == text), "{text}");
    }
    cx.simulate_keystrokes("escape");
    until(cx, "end to the report", &|cx| {
        cx.debug_bounds("bug-report-body").is_none()
            && cx.debug_bounds("review-bug-report").is_none()
    });
    assert_eq!(
        ask("bug-report-status", serde_json::Value::Null),
        "cancelled"
    );
    worker.abort();
    rt.block_on(other.shutdown());
}

/// Ends turns in "harbour" while "orchard" is on screen, and checks what the stand-in player was given.
#[cfg(target_os = "linux")]
fn chimes_play(cx: &mut gpui::TestAppContext, turns: usize, line: &str, state: &str, file: &str) {
    use qrouton_gpui::window::Workbench;
    // The client runs on its own threads, as in the app. Sharing this one slows it until the daemon always wins.
    cx.executor().allow_parking();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let path = PathBuf::from(env::var_os("QROUTON_GPUI_CHIMES").unwrap());
    let log = PathBuf::from(env::var_os("QROUTON_GPUI_PLAYED").unwrap());
    let sound = PathBuf::from(env::var_os("XDG_CACHE_HOME").unwrap())
        .join("qrouton/sounds")
        .join(file);
    let played = || std::fs::read_to_string(&log).unwrap_or_default();
    let _guard = rt.enter();
    let typist = rt.block_on(Desktop::open("QROUTON_GPUI_CHIMES", "harbour"));
    let (commands, updates, task) = channels(path.clone().into(), Mode::Normal);
    let worker = rt.spawn(task);
    let views = updates.clone();
    let (_root, cx) =
        cx.add_window_view(|window, cx| Workbench::new(commands, updates, window, cx));
    cx.update(|window, _| window.activate_window());
    // The client's own clock stands still in a test, so keep it with the real one.
    let clock = std::cell::Cell::new(std::time::Instant::now());
    let pump = |cx: &mut gpui::VisualTestContext| {
        std::thread::sleep(Duration::from_micros(50));
        let now = std::time::Instant::now();
        cx.executor()
            .advance_clock(now.duration_since(clock.replace(now)));
        cx.run_until_parked();
    };
    let wait = |cx: &mut gpui::VisualTestContext, what: &str, ready: &dyn Fn(&View) -> bool| {
        let start = std::time::Instant::now();
        while !ready(&views.borrow()) {
            assert!(start.elapsed() < Duration::from_secs(5), "no {what}");
            pump(cx);
        }
    };
    let harbour = |view: &View, state: &str| {
        let row = view.chrome.sessions.iter().find(|s| s.slug == "harbour");
        row.and_then(|row| row.summary.as_ref())
            .is_some_and(|s| s.running && s.state == state)
    };
    // A row's height follows its agent, so the click waits for the agent to start.
    wait(cx, "agent", &|v| harbour(v, "your_turn"));
    pump(cx);
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let row = cx.debug_bounds("session-orchard").unwrap().center();
    cx.simulate_click(row, Default::default());
    wait(cx, "orchard", &|v| v.chrome.slug == "orchard");
    let mut expected = String::new();
    for turn in 1..=turns {
        typist.send(Action::Write(
            typist.target(),
            format!("{line}\r").into_bytes(),
        ));
        wait(cx, "work", &|v| harbour(v, "working"));
        std::fs::write(path.with_file_name("harbour").join("end"), "").unwrap();
        wait(cx, state, &|v| harbour(v, state));
        expected += &format!("-f {}\n", sound.display());
        wait(cx, &format!("sound for turn {turn}"), &|_| {
            played().len() >= expected.len()
        });
        assert_eq!(played(), expected);
    }
    let settled = std::time::Instant::now();
    while settled.elapsed() < Duration::from_millis(300) {
        pump(cx);
    }
    assert_eq!(played(), expected);
    worker.abort();
    rt.block_on(typist.shutdown());
}

// Catches silence when the chime beats the state it is for.
#[cfg(target_os = "linux")]
#[gpui::test]
fn a_turn_that_finishes_off_screen_plays_the_finished_sound_once(cx: &mut gpui::TestAppContext) {
    chimes_play(cx, 8, "finish", "your_turn", "finished.wav");
}

// Catches the same silence, or the wrong sound, for a question.
#[cfg(target_os = "linux")]
#[gpui::test]
fn a_question_asked_off_screen_plays_the_needs_you_sound_once(cx: &mut gpui::TestAppContext) {
    chimes_play(cx, 8, "ask", "needs_you", "needs-you.wav");
}

// Catches silence when an agent calls `notify` and works on. Each sound takes the full wait.
#[cfg(target_os = "linux")]
#[gpui::test]
fn an_agent_that_calls_notify_off_screen_plays_the_needs_you_sound_once(
    cx: &mut gpui::TestAppContext,
) {
    chimes_play(cx, 2, "notify", "working", "needs-you.wav");
}

#[gpui::test]
fn picker_enter_replaces_query_and_retains_role_after_resize(cx: &mut gpui::TestAppContext) {
    use qrouton_gpui::window::Workbench;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let mut session = Session::default();
    let path = PathBuf::from(env::var_os("QROUTON_GPUI_PICK").unwrap());
    let _conn = rt.block_on(session.connect(&path)).unwrap();
    session.view.chrome.welcoming = false;
    session.view.status = State::Connected;
    let (_sender, updates) = watch::channel(Arc::new(session.view));
    let (commands, _, _task) = channels(path.into(), Mode::Fixture);
    let (_root, cx) =
        cx.add_window_view(|window, cx| Workbench::new(commands, updates, window, cx));
    cx.simulate_accessibility_activation();
    cx.simulate_resize(gpui::size(gpui::px(1440.), gpui::px(900.)));
    let click = |cx: &mut gpui::VisualTestContext, id: &'static str| {
        let bounds = cx
            .debug_bounds(id)
            .unwrap_or_else(|| panic!("missing {id}"));
        cx.simulate_click(bounds.center(), Default::default());
    };
    click(cx, "new-session");
    let start = std::time::Instant::now();
    while cx.debug_bounds("pick-fixture/api").is_none() {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "cached repositories not displayed"
        );
        rt.block_on(async { tokio::time::sleep(Duration::from_millis(5)).await });
        cx.run_until_parked();
    }
    cx.simulate_keystrokes("n a m e");
    // Catches a draft with no repositories reaching the agent step or failing silently.
    click(cx, "assembly-next");
    let start = std::time::Instant::now();
    let refused = loop {
        let tree = cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            window.debug_a11y_tree_json().unwrap()
        });
        if tree.contains("Pick a repository") {
            break tree;
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "a draft with no repositories was not refused"
        );
        rt.block_on(async { tokio::time::sleep(Duration::from_millis(5)).await });
        cx.run_until_parked();
    };
    assert!(refused.contains(qrouton_gpui::strings::CHOOSE_AGENT));
    assert_eq!(
        cx.debug_bounds("search").unwrap().size.height,
        gpui::px(34.)
    );
    click(cx, "search");
    cx.simulate_keystrokes("a p");
    click(cx, "owners");
    assert!(cx.debug_bounds("org-fixture").is_some());
    cx.simulate_keystrokes("escape");
    assert!(cx.debug_bounds("org-fixture").is_none());
    cx.simulate_keystrokes("escape");
    assert!(cx.debug_bounds("pick-fixture/docs").is_some());
    cx.simulate_keystrokes("z z enter");
    assert!(cx.debug_bounds("picked").is_none());
    cx.simulate_keystrokes("escape a p i enter");
    assert!(cx.debug_bounds("picked").is_some());
    cx.simulate_keystrokes("o");
    let second = if cx.debug_bounds("pick-fixture/docs").unwrap().top()
        > cx.debug_bounds("pick-fixture/broken").unwrap().top()
    {
        "fixture/docs"
    } else {
        "fixture/broken"
    };
    cx.simulate_keystrokes("down enter escape");
    click(cx, "edit-fixture/api");
    cx.simulate_resize(gpui::size(gpui::px(640.), gpui::px(900.)));
    assert!(
        cx.debug_bounds("search").unwrap().bottom()
            < cx.debug_bounds("assembly-next").unwrap().top()
    );
    let tree = cx.update(|window, cx| {
        window.draw(cx).clear(cx);
        window.debug_a11y_tree_json().unwrap()
    });
    assert!(tree.contains("fixture/api · Read only"), "lost role");
    assert!(
        tree.contains(&format!("{second} · Edit")),
        "lost second pick"
    );
    let parsed: serde_json::Value = serde_json::from_str(&tree).unwrap();
    assert!(
        parsed["nodes"]
            .as_object()
            .unwrap()
            .values()
            .any(|n| n["aria"]["value"] == "name"),
        "lost draft"
    );
}

#[gpui::test]
fn settings_preserves_cross_page_drafts_and_close_focus_while_managing_profiles_and_targeting_login(
    cx: &mut gpui::TestAppContext,
) {
    use gpui::{VisualTestContext, px, size};
    use qrouton_gpui::{platform, window::Workbench};
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let path = PathBuf::from(env::var_os("QROUTON_GPUI_SETTINGS").unwrap());
    let mut session = Session::default();
    let mut conn = rt.block_on(session.connect(&path)).unwrap();
    session.view.chrome.welcoming = false;
    session.view.status = State::Connected;
    let (sender, updates) = watch::channel(Arc::new(session.view.clone()));
    let (commands, _, _task) = channels(path.clone().into(), Mode::Fixture);
    let (_, main) = cx.add_window_view(|w, cx| Workbench::new(commands, updates, w, cx));
    main.simulate_resize(size(px(1200.), px(900.)));
    main.update(|w, cx| {
        platform::install_menus(cx);
        w.refresh()
    });
    main.run_until_parked();
    main.dispatch_action(platform::Settings);
    main.run_until_parked();
    let window = main
        .windows()
        .into_iter()
        .find(|w| w.downcast::<qrouton_gpui::settings::Settings>().is_some())
        .expect("Settings window");
    let cx = &mut VisualTestContext::from_window(window, main);
    cx.simulate_accessibility_activation();
    cx.simulate_resize(size(px(920.), px(690.)));
    let start = std::time::Instant::now();
    while cx.debug_bounds("chime").is_none() {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "settings did not load"
        );
        rt.block_on(async { tokio::time::sleep(Duration::from_millis(5)).await });
        cx.run_until_parked()
    }
    let click = |cx: &mut VisualTestContext, id: &'static str| {
        let bounds = cx
            .debug_bounds(id)
            .unwrap_or_else(|| panic!("missing {id}"));
        cx.simulate_click(bounds.center(), Default::default())
    };
    assert!(cx.debug_bounds("settings-save").is_none());
    cx.simulate_keystrokes("tab tab tab tab tab tab enter");
    cx.simulate_event(gpui::KeyUpEvent {
        keystroke: gpui::Keystroke::parse("enter").unwrap(),
    });
    assert!(cx.debug_bounds("add-sticker").is_some());
    click(cx, "input");
    cx.simulate_keystrokes("x");
    assert!(cx.debug_bounds("settings-save").is_some());
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-z"
    } else {
        "ctrl-z"
    });
    assert!(cx.debug_bounds("settings-save").is_none());
    cx.simulate_keystrokes("x escape");
    assert!(cx.debug_bounds("discard-settings").is_some());
    cx.simulate_keystrokes("escape");
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-z"
    } else {
        "ctrl-z"
    });
    assert!(cx.debug_bounds("settings-save").is_none());
    cx.simulate_keystrokes("x");
    click(cx, "settings-0");
    assert!(cx.debug_bounds("settings-save").is_some());
    cx.simulate_resize(size(px(520.), px(690.)));
    click(cx, "settings-picker");
    click(cx, "settings-5");
    assert!(cx.debug_bounds("settings-save").is_some());
    click(cx, "settings-reload");
    while cx.debug_bounds("add-sticker").is_none() {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "settings did not reload"
        );
        rt.block_on(async { tokio::time::sleep(Duration::from_millis(5)).await });
        cx.run_until_parked()
    }
    assert!(cx.debug_bounds("settings-save").is_none());
    cx.simulate_resize(size(px(920.), px(960.)));
    click(cx, "settings-0");
    click(cx, "chime");
    click(cx, "settings-1");
    let pump = |cx: &mut VisualTestContext| {
        rt.block_on(async { tokio::time::sleep(Duration::from_millis(8)).await });
        cx.run_until_parked()
    };
    let wait = |cx: &mut VisualTestContext, id: &'static str, shown: bool| {
        let start = std::time::Instant::now();
        while cx.debug_bounds(id).is_some() != shown {
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "expected {id} visible={shown}"
            );
            pump(cx)
        }
    };
    let tree = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            window.debug_a11y_tree_json().unwrap()
        })
    };
    wait(cx, "add-profile", true);
    assert!(cx.debug_bounds("profile-codex-").is_none());
    assert!(
        cx.debug_bounds("runner-2").is_none(),
        "profile duplicated the command editor"
    );
    let dashboard: serde_json::Value = serde_json::from_str(&tree(cx)).unwrap();
    assert!(
        dashboard["nodes"]
            .as_object()
            .unwrap()
            .values()
            .any(|n| n["aria"]["label"] == "Sign in · Codex · Default"
                && n["aria"]["description"] == "Unavailable")
    );
    click(cx, "login-codex-");
    pump(cx);
    assert!(
        cx.debug_bounds("retry-profiles").is_none(),
        "attempted dashboard login"
    );
    click(cx, "input");
    cx.simulate_keystrokes("f a k e");
    wait(cx, "reset-command-0", true);
    click(cx, "add-profile");
    cx.simulate_keystrokes("w escape");
    assert!(cx.debug_bounds("submit-profile").is_none());
    click(cx, "add-profile");
    cx.simulate_keystrokes("o f f l i n e");
    wait(cx, "profile-suggestion", true);
    cx.simulate_keystrokes("enter");
    wait(cx, "profile-error", true);
    let rejected: serde_json::Value = serde_json::from_str(&tree(cx)).unwrap();
    assert!(
        rejected["nodes"]
            .as_object()
            .unwrap()
            .values()
            .any(|n| n["aria"]["value"] == "offline")
    );
    click(cx, "cancel-profile");
    click(cx, "add-profile");
    cx.simulate_keystrokes("w a i t");
    wait(cx, "profile-suggestion", true);
    cx.simulate_keystrokes("enter");
    wait(cx, "profile-codex-wait", true);
    click(cx, "profile-codex-wait");
    click(cx, "rename-profile");
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-a w o r k enter"
    } else {
        "ctrl-a w o r k enter"
    });
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while !tree(cx).contains("More options · Codex · work") {
        assert!(
            std::time::Instant::now() < deadline,
            "rename did not commit"
        );
        pump(cx);
    }
    click(cx, "profile-codex-wait");
    click(cx, "delete-profile");
    cx.simulate_keystrokes("enter");
    cx.simulate_event(gpui::KeyUpEvent {
        keystroke: gpui::Keystroke::parse("enter").unwrap(),
    });
    wait(cx, "keep-profile", false);
    assert!(cx.debug_bounds("profile-codex-wait").is_some());
    assert!(cx.debug_bounds("reset-command-0").is_some());
    assert!(cx.debug_bounds("settings-save").is_some());
    let mut other = Session::default();
    let mut b = rt.block_on(other.connect(&path)).unwrap();
    rt.block_on(other.show(&mut b, "orchard".into())).unwrap();
    rt.block_on(session.show(&mut conn, "harbour".into()))
        .unwrap();
    sender.send(Arc::new(session.view.clone())).unwrap();
    pump(cx);
    for (index, (action, expected)) in [
        ("login-codex-", "succeeded"),
        ("login-codex-offline", "failed"),
        ("login-codex-wait", "running"),
    ]
    .into_iter()
    .enumerate()
    {
        click(cx, action);
        click(cx, action);
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            pump(cx);
            let tabs = rt.block_on(conn.snapshot(None)).unwrap().surfaces.unwrap();
            let done = tabs
                .tabs
                .iter()
                .any(|t| t.id == tabs.selected && t.status == expected);
            assert!(
                std::time::Instant::now() < deadline,
                "expected {expected} in {tabs:?}"
            );
            session.view.surfaces = tabs;
            sender.send(Arc::new(session.view.clone())).unwrap();
            pump(cx);
            if done {
                assert_eq!(session.view.surfaces.tabs.len(), index + 2);
                break;
            }
        }
        let peer = rt.block_on(b.snapshot(None)).unwrap();
        assert_eq!(peer.chrome.unwrap().slug, "orchard");
        assert_eq!(peer.surfaces.unwrap().tabs.len(), 1);
    }
    rt.block_on(session.show(&mut conn, "orchard".into()))
        .unwrap();
    sender.send(Arc::new(session.view.clone())).unwrap();
    pump(cx);
    assert!(tree(cx).contains("Signing in… · Codex · work"));
    std::fs::write(path.parent().unwrap().join("resume"), "").unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while !tree(cx).contains("Sign in again · Codex · work") {
        assert!(
            std::time::Instant::now() < deadline,
            "login never rechecked"
        );
        session.view.surfaces = rt.block_on(conn.snapshot(None)).unwrap().surfaces.unwrap();
        sender.send(Arc::new(session.view.clone())).unwrap();
        pump(cx);
    }
    assert_eq!(
        rt.block_on(conn.snapshot(None))
            .unwrap()
            .chrome
            .unwrap()
            .slug,
        "orchard"
    );
    assert!(cx.debug_bounds("retry-profiles").is_none());
    click(cx, "settings-save");
    wait(cx, "add-profile", true);
    let saved = rt.block_on(async {
        v1::settings_service_client::SettingsServiceClient::new(conn.channel.clone())
            .load(conn.identity.request(v1::SettingsServiceLoadRequest {}))
            .await
            .unwrap()
            .into_inner()
            .view
            .unwrap()
    });
    assert!(!saved.chime);
    assert!(saved.launch.contains("fake"));
    assert!(cx.debug_bounds("settings-save").is_none());
    assert!(tree(cx).contains("fake"));
    click(cx, "settings-reload");
    wait(cx, "profile-codex-wait", true);
    let profiles = rt.block_on(async {
        v1::profile_service_client::ProfileServiceClient::new(conn.channel.clone())
            .view(conn.identity.request(v1::ProfileServiceViewRequest {}))
            .await
            .unwrap()
            .into_inner()
            .view
            .unwrap()
    });
    let profile = profiles.runners[0]
        .profiles
        .iter()
        .find(|p| p.id == "wait")
        .unwrap();
    assert_eq!(profile.label, "work");
    click(cx, "profile-codex-wait");
    click(cx, "delete-profile");
    click(cx, "confirm-delete");
    wait(cx, "profile-codex-wait", false);
    assert!(std::path::Path::new(&profile.dir).is_dir());
}

#[tokio::test]
async fn gallery_updates_host_without_selecting_another_view_and_reopens_with_fresh_pixels() {
    use serde_json::json;
    use v1::{asset_ref::Asset, asset_service_client::AssetServiceClient};
    const SOCKET: &str = "QROUTON_GPUI_GALLERY";
    let path = PathBuf::from(env::var_os(SOCKET).unwrap());
    let mut left = Desktop::open(SOCKET, "harbour").await;
    let mut right = Desktop::open(SOCKET, "harbour").await;
    let open = || {
        let request = json!({"op":"open","options":{
            "kind":"document","label":"GPUI critique","format":"assets","select":true,
            "assets":[{"source":"portrait.png"},{"source":"landscape.png"},{"source":"portrait.png"}]
        }});
        daemon_window(&path, request)["id"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let id = open();
    let loaded = left
        .wait(|v| v.documents.contains_key(&id) && diff_id(v).is_some())
        .await;
    let diff = diff_id(&loaded).unwrap().to_owned();
    right.send(Action::Select(diff.clone()));
    right.wait(|v| v.selected_tab() == Some(&diff)).await;
    left.send(Action::Select(id.clone()));
    let initial = left.wait(|v| v.selected_tab() == Some(&id)).await;
    let token = |id: &str, view: &View| {
        view.documents[id].assets[0]
            .url
            .split('/')
            .nth(2)
            .unwrap()
            .to_owned()
    };
    let pixels = async |key: String| {
        let rpc = initial.rpc.as_ref().unwrap();
        let mut api = AssetServiceClient::new(rpc.channel.clone());
        let asset = Some(v1::AssetRef {
            token: key,
            asset: Some(Asset::GalleryIndex(1)),
        });
        let stat = api
            .stat(rpc.identity.request(v1::AssetServiceStatRequest {
                asset: asset.clone(),
            }))
            .await
            .unwrap()
            .into_inner();
        let bytes = api
            .read(rpc.identity.request(v1::AssetServiceReadRequest {
                asset,
                version: stat.version,
                offset: 0,
                length: stat.size as i32,
            }))
            .await
            .unwrap()
            .into_inner()
            .data;
        image::load_from_memory(&bytes)
            .unwrap()
            .into_rgba8()
            .dimensions()
    };
    assert_eq!(pixels(token(&id, &initial)).await, (595, 842));
    left.send(Action::FocusAsset {
        id: id.clone(),
        index: 2,
        token: token(&id, &initial),
        request: 1,
    });
    left.wait(|v| v.gallery_reply == Some((1, true)) && v.documents[&id].current_index == 2)
        .await;
    let read = daemon_window(&path, json!({"op":"read","id":id}));
    assert!(
        read["text"]
            .as_str()
            .unwrap()
            .contains("3. portrait.png\nCurrent asset: 2 of 3")
    );
    let other = right.wait(|v| v.documents[&id].current_index == 2).await;
    assert_eq!(other.selected_tab(), Some(diff.as_str()));
    daemon_window(
        &path,
        json!({"op":"focus-asset","id":id,"asset_focus":{"index":3}}),
    );
    left.wait(|v| v.documents[&id].current_index == 3).await;
    daemon_window(&path, json!({"op":"close","id":id}));
    left.wait(|v| !v.documents.contains_key(&id)).await;
    let root = path.parent().unwrap().join("harbour");
    std::fs::copy(root.join("landscape.png"), root.join("portrait.png")).unwrap();
    let fresh = open();
    let renewed = left.wait(|v| v.documents.contains_key(&fresh)).await;
    assert_ne!(fresh, id);
    assert_eq!(renewed.documents[&fresh].current_index, 1);
    assert_eq!(pixels(token(&fresh, &renewed)).await, (1000, 460));
    left.shutdown().await;
    right.shutdown().await;
}

// The daemon guards the session's folder. The client only decides what to ask for.
#[tokio::test]
async fn deck_media_checks_type_size_path_and_deck_flag() {
    use qrouton_gpui::slides::{Deck, Probe};
    use serde_json::json;
    const SOCKET: &str = "QROUTON_GPUI_DECK";
    let path = PathBuf::from(env::var_os(SOCKET).unwrap());
    let root = path.parent().unwrap().join("harbour");
    let decks = root.join("thoughts/shared/decks");
    std::fs::create_dir_all(&decks).unwrap();
    let small = image::RgbaImage::from_pixel(40, 30, image::Rgba([200, 90, 20, 255]));
    small.save(decks.join("beside.png")).unwrap();
    std::fs::write(decks.join("words.png"), "not a picture").unwrap();
    let huge = std::fs::File::create(decks.join("huge.png")).unwrap();
    huge.set_len(33 << 20).unwrap();
    std::fs::write(
        decks.join("chart.svg"),
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="60" height="20"/>"#,
    )
    .unwrap();
    small
        .save(path.parent().unwrap().join("secret.png"))
        .unwrap();
    let text = "---\nmarp: true\n---\n\n# Talk\n\n```d2\na -> b\n```\n";
    let file = decks.join("talk.md");
    std::fs::write(&file, text).unwrap();

    let mut client = Desktop::open(SOCKET, "harbour").await;
    let request = json!({"op":"open","options":{
        "kind":"document","source":"thoughts/shared/decks/talk.md","select":true,
        "cwd":root,"format":"markdown"
    }});
    let id = daemon_window(&path, request)["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let view = client
        .wait(|v| v.documents.get(&id).is_some_and(|doc| doc.deck))
        .await;
    let doc = &view.documents[&id];
    let probe = |src: &'static str| {
        let (rpc, token) = (view.rpc.clone().unwrap(), doc.asset_token.clone());
        async move { Probe::read(rpc, token, src).await }
    };
    assert_eq!(probe("beside.png").await, Ok((40., 30.)));
    assert_eq!(probe("./chart.svg").await, Ok((60., 20.)));
    assert_eq!(probe("../../../landscape.png").await, Ok((1000., 460.)));
    const GONE: &str = "This file is unavailable.";
    for (src, reason) in [
        ("words.png", "Couldn’t decode this image."),
        ("huge.png", "This image is too large to display."),
        ("talk.md", "Unsupported media type."),
        ("gone.png", GONE),
        ("../../../../secret.png", GONE),
    ] {
        assert_eq!(probe(src).await, Err(reason.to_owned()), "{src}");
    }

    let line = Deck::parse(&doc.text).diagrams()[0].0 as i32;
    client.send(Action::Draw(id.clone(), doc.hash.clone()));
    client
        .wait(|v| {
            v.diagrams
                .get(&id)
                .and_then(|d| d.drawings.get(&line))
                .is_some_and(|d| !d.svg.is_empty())
        })
        .await;

    std::fs::write(&file, "# No longer a deck\n").unwrap();
    client
        .wait(|v| v.documents.get(&id).is_some_and(|doc| !doc.deck))
        .await;
    assert_eq!(probe("beside.png").await, Err(GONE.to_owned()));
    client.shutdown().await;
}

// Catches a window that never advertises updates, drops the event, or forgets the
// release when it connects again.
#[tokio::test]
async fn a_release_reaches_a_connected_window_and_one_that_reconnects() {
    let socket: PathBuf = env::var_os("QROUTON_GPUI_UPDATES").unwrap().into();
    let mut window = Session::default();
    let mut conn = window.connect(&socket).await.unwrap();
    assert_eq!(window.view.update.running, "1.7.0");
    assert!(window.view.update.release.is_none());
    std::fs::write(socket.with_file_name("release"), "").unwrap();
    tokio::time::timeout(Duration::from_secs(8), async {
        while window.view.update.release.is_none() {
            let item = conn.stream.message().await.unwrap().unwrap();
            window.apply(&mut conn, item.event.unwrap()).await.unwrap();
        }
    })
    .await
    .unwrap();
    let release = window.view.update.release.clone().unwrap();
    assert_eq!(
        (release.version.as_str(), release.url.as_str()),
        ("1.8.0", "https://example.com/v1.8.0")
    );
    drop(conn);
    let _again = window.connect(&socket).await.unwrap();
    assert_eq!(window.view.update.release.as_ref(), Some(&release));
    let mut late = Session::default();
    let _late = late.connect(&socket).await.unwrap();
    assert_eq!(late.view.update.release, Some(release));
}

// Catches a window that forgets the session it was opened for or what it had to say, one
// that stays shut over a session that has gone, and a panel with nothing to list.
#[tokio::test]
async fn a_window_opens_on_its_session_and_an_unknown_one_opens_the_dashboard() {
    use qrouton_rpc::v1::update_service_client::UpdateServiceClient;
    for (slug, shown) in [("harbour", "harbour"), ("missing", "")] {
        let socket = PathBuf::from(env::var_os("QROUTON_GPUI_SESSION").unwrap());
        let endpoint = Endpoint::launched(socket, Some("not reopened".into())).unwrap();
        let (_commands, mut views, task) =
            channels(endpoint.opening_on(Some(slug.into())), Mode::Normal);
        let worker = tokio::spawn(task);
        let first = timeout(
            Duration::from_secs(20),
            views.wait_for(|v| !matches!(v.status, State::Connecting)),
        );
        let view = first.await.unwrap().unwrap().as_ref().clone();
        assert!(matches!(view.status, State::Connected), "{:?}", view.status);
        assert_eq!(view.chrome.slug, shown);
        assert_eq!(view.notice.as_deref(), Some("not reopened"));
        let rpc = view.rpc.unwrap();
        let running = UpdateServiceClient::new(rpc.channel.clone())
            .running(rpc.identity.request(v1::UpdateServiceRunningRequest {}))
            .await
            .unwrap()
            .into_inner();
        let session = &running.sessions[0];
        assert_eq!((session.slug.as_str(), session.agents), ("harbour", 1));
        worker.abort();
    }
}
