use qrouton_window::{
    session::{Action, Choice, Commands, Endpoint, Mode, State, View, channels},
    strings,
};
use std::{env, path::PathBuf, sync::Arc, time::Duration};
use tokio::{sync::watch, time::timeout};

struct Desktop {
    commands: Commands,
    views: watch::Receiver<Arc<View>>,
}

impl Desktop {
    async fn see(&self, what: &str, ready: impl Fn(&View) -> bool) -> View {
        let mut views = self.views.clone();
        let wait = views.wait_for(|view| ready(view));
        match timeout(Duration::from_secs(40), wait).await {
            Ok(view) => view.unwrap().as_ref().clone(),
            Err(_) => panic!("never saw {what}: {:?}", self.views.borrow().status),
        }
    }

    async fn choose(&self) -> View {
        let mut view = self.views.borrow().as_ref().clone();
        let choice = Choice::next(&mut view, Some("octopus".into()));
        self.commands.choices.send_replace(choice);
        self.see("a terminal to type in", |v| {
            v.current().is_some_and(|pane| pane.writable()) && text(v).contains("started ")
        })
        .await
    }

    fn write(&self, view: &View, typed: &str) {
        let target = view.current().unwrap().target.clone();
        let action = Action::Write(target, typed.as_bytes().to_vec());
        assert!(self.commands.send(view, action));
    }
}

fn text(view: &View) -> String {
    let pane = view.current();
    pane.map(|pane| pane.screen.lock().unwrap().text())
        .unwrap_or_default()
}

/// The qrouton that the test put beside this program.
fn launcher() -> PathBuf {
    env::current_exe().unwrap().with_file_name("qrouton")
}

/// Has the test that started this one act on its own daemon.
fn ask(step: &str) {
    println!("\n{step}");
}

#[tokio::test]
async fn a_window_outlives_a_crash_and_respects_a_stop() {
    let Some(endpoint) = env::var_os("QROUTON_CRASH_ENDPOINT") else {
        panic!("use make window-crash-check");
    };
    let endpoint = Endpoint::published(PathBuf::from(endpoint), launcher(), None);
    let (commands, views, task) = channels(endpoint, Mode::Normal);
    let worker = tokio::spawn(task);
    let desktop = Desktop { commands, views };
    desktop
        .see("the dashboard", |v| matches!(v.status, State::Connected))
        .await;
    let live = desktop.choose().await;
    desktop.write(&live, "before\r");
    desktop
        .see("the first line", |v| text(v).contains("received before"))
        .await;
    desktop.write(&live, "unsent");
    let live = desktop
        .see("the draft", |v| text(v).contains("unsent"))
        .await;

    ask("crash");
    desktop
        .see("that it is starting again", |v| {
            matches!(v.status, State::Restarting)
        })
        .await;
    desktop.write(&live, "late\r");
    let back = desktop
        .see("the new daemon", |v| {
            v.epoch > live.epoch && matches!(v.status, State::Connected)
        })
        .await;
    assert_ne!(back.instance, live.instance);
    assert!(back.chrome.slug.is_empty() && back.panes.is_empty());
    assert_eq!(back.notice.as_deref(), Some(strings::REPLACED));

    let resumed = desktop.choose().await;
    desktop.write(&live, "stale\r");
    desktop.write(&resumed, "fresh\r");
    let resumed = desktop
        .see("the resumed session", |v| {
            text(v).contains("received fresh")
        })
        .await;
    for old in ["unsent", "late", "stale"] {
        assert!(!text(&resumed).contains(old), "{old} was typed again");
    }

    ask("break");
    let failed = desktop
        .see(
            "why it keeps stopping",
            |v| matches!(&v.status, State::Error(e) if e.starts_with("The workbench keeps stopping.")),
        )
        .await;
    let State::Error(reason) = &failed.status else {
        unreachable!()
    };
    assert!(reason.contains(".log"), "{reason}");
    ask("mend");
    let retry = Choice::next(&mut failed.clone(), None);
    desktop.commands.choices.send_replace(retry);
    desktop
        .see("the daemon that Retry started", |v| {
            v.epoch > failed.epoch && matches!(v.status, State::Connected)
        })
        .await;

    ask("stop");
    desktop
        .see(
            "that it was stopped",
            |v| matches!(&v.status, State::Error(e) if e == strings::DAEMON_STOPPED),
        )
        .await;
    desktop.commands.shutdown();
    worker.await.unwrap();
}
