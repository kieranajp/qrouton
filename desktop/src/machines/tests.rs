use super::*;
use crate::{
    link::tests::scripted,
    session::{self, Endpoint, Mode, State, View},
    settings::Settings,
    window::Workbench,
};
use gpui::{Entity, TestAppContext, VisualTestContext};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

const ASK: &str = r#"take() { read -r line && say "$line" >> "$0.sent"; }
ask() { say "{\"format\":1,\"kind\":\"question\",\"id\":$1,\"question\":\"$2\"}"; }
up() { say "{\"format\":1,\"kind\":\"state\",\"state\":\"up\",\"socket\":\"${0%/*}/link-1-cd.grpc\",\"tried\":true}"; }
stopped() { say "{\"format\":1,\"kind\":\"state\",\"state\":\"stopped\",\"tried\":true,$1}"; }
hold() { cat > /dev/null; echo gone >> "$0.gone"; }
"#;

const TRUST: &str = "The authenticity of host 'forge' can't be established. Are you sure you want to continue connecting (yes/no/[fingerprint])? ";
const PASSWORD: &str = "me@forge's password: ";

/// A window with a qrouton beside it that does what a script says. Its own daemon and
/// link are only what the test sends it.
pub(crate) struct Rig {
    pub(crate) dir: tempfile::TempDir,
    _runtime: tokio::runtime::Runtime,
    /// What the window's real link says, which the test passes on when it wants to.
    real: watch::Receiver<Arc<View>>,
    pub(crate) root: Entity<Workbench>,
    /// Leads to a daemon that never answers.
    pub(crate) rpc: Rpc,
    pub(crate) views: watch::Sender<Arc<View>>,
}

/// forge is the script of its connect, and opens that of a launcher.
pub(crate) fn rig<'a>(
    host: Option<&str>,
    forge: &str,
    opens: &str,
    cx: &'a mut TestAppContext,
) -> (Rig, &'a mut VisualTestContext) {
    let dir = tempfile::tempdir().unwrap();
    let launcher = scripted(
        dir.path(),
        &format!(
            r#"{ASK}
case "$1 $4" in
"connect forge")
{forge}
hold ;;
"connect studio") while read -r line; do
  say "$line" >> "$0.own"
  case "$line" in *'"ask":true'*) ask 4 "{PASSWORD}" ;; esac
done; echo gone >> "$0.own" ;;
internal*)
  case "$3" in --forget=*) grep -vx "${{3#--forget=}}" "$0.hosts" > "$0.next"; mv "$0.next" "$0.hosts" ;; esac
  awk 'BEGIN {{ printf "[" }} {{ printf "%s\"%s\"", (NR > 1 ? "," : ""), $0 }} END {{ print "]" }}' "$0.hosts" ;;
possess*) echo "$*" >> "$0.restarts"
  . "$0.restart" ;;
--desktop*) echo "$*" >> "$0.opened"
{opens} ;;
esac"#
        ),
    );
    std::fs::write(dir.path().join("qrouton.hosts"), "forge\nstudio\n").unwrap();
    let socket = dir.path().join("link-1-ab.grpc");
    let endpoint = match host {
        Some(host) => Endpoint::linked(&socket, host, launcher, None),
        None => Endpoint::published(socket, launcher, None),
    };
    let runtime = tokio::runtime::Runtime::new().unwrap();
    // Its own worker ends if nobody wants its views.
    let (commands, real, task) = session::channels(endpoint, Mode::Normal);
    runtime.spawn(task);
    let machine = host.map_or_else(Machine::default, Machine::away);
    let rpc = Rpc::away(&runtime, machine.clone());
    let pane =
        crate::terminal::Terminal::new("agent".into(), "one".into(), Default::default()).pane;
    let mut view = View {
        status: State::Connected,
        instance: "daemon".into(),
        epoch: 1,
        active: pane.target.id.clone(),
        panes: vec![pane],
        rpc: Some(rpc.clone()),
        machine,
        ..Default::default()
    };
    view.chrome.slug = "first".into();
    view.chrome.terminal = view.active.clone();
    let (views, updates) = watch::channel(Arc::new(view));
    let (root, cx) = cx.add_window_view(|window, cx| Workbench::new(commands, updates, window, cx));
    cx.simulate_accessibility_activation();
    // The worker wakes the window from threads of its own.
    cx.executor().allow_parking();
    let rig = Rig {
        dir,
        _runtime: runtime,
        real,
        root,
        rpc,
        views,
    };
    rig.until(cx, "the worker", |rig, cx| {
        rig.root
            .read_with(cx, |w, _| w.swapping.news.idle.is_some())
    });
    (rig, cx)
}

impl Rig {
    pub(crate) fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.dir.path().join(format!("qrouton.{name}"))).unwrap_or_default()
    }

    pub(crate) fn write(&self, name: &str) {
        std::fs::write(self.dir.path().join(format!("qrouton.{name}")), "").unwrap();
    }

    pub(crate) fn until(
        &self,
        cx: &mut VisualTestContext,
        what: &str,
        mut done: impl FnMut(&Self, &mut VisualTestContext) -> bool,
    ) {
        let limit = Instant::now() + Duration::from_secs(10);
        loop {
            cx.run_until_parked();
            if done(self, cx) {
                return;
            }
            if Instant::now() > limit {
                let step = self.step(cx);
                panic!("still waiting for {what} at {step:?}");
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    pub(crate) fn step(&self, cx: &mut VisualTestContext) -> Option<Step> {
        let attempt = |w: &Workbench| w.swapping.news.attempt.clone();
        self.root
            .read_with(cx, |w, _| attempt(w))
            .map(|attempt| attempt.step)
    }

    pub(crate) fn reaches(&self, cx: &mut VisualTestContext, step: impl Fn(&Step) -> bool) {
        self.until(cx, "the next step", |rig, cx| {
            rig.step(cx).is_some_and(|now| step(&now))
        });
    }

    pub(crate) fn send(&self, change: impl FnOnce(&mut View)) {
        self.views.send_modify(|view| change(Arc::make_mut(view)));
    }

    /// Settings on its Machines pane, with the hosts it lists.
    pub(crate) fn settings(
        &self,
        cx: &mut VisualTestContext,
    ) -> (Entity<Settings>, VisualTestContext) {
        self.root.update_in(cx, |w, window, cx| {
            w.open_settings(Some(crate::settings::Page::Machines), window, cx)
        });
        cx.run_until_parked();
        let handle = self.root.read_with(cx, |w, _| w.settings.unwrap());
        let settings = handle.root(cx).unwrap();
        let mut own = VisualTestContext::from_window(handle.into(), cx);
        own.simulate_accessibility_activation();
        let mut hosts = self.read("hosts");
        hosts.truncate(hosts.trim_end().len());
        self.until(&mut own, "the hosts", |rig, cx| {
            let listed = rig
                .root
                .read_with(cx, |w, _| w.swapping.news.hosts.join("\n"));
            listed == hosts
        });
        (settings, own)
    }

    /// What the window must keep through any swap that does not happen.
    fn kept(&self, cx: &mut VisualTestContext) -> (String, u64, crate::terminal::Target, bool) {
        self.root.read_with(cx, |w, _| {
            (
                w.view.chrome.slug.clone(),
                w.view.epoch,
                w.view.current().unwrap().target.clone(),
                w.view.rpc.as_ref().unwrap().active(),
            )
        })
    }
}

pub(crate) fn tree(cx: &mut VisualTestContext) -> String {
    cx.update(|window, cx| {
        window.draw(cx).clear(cx);
        window.debug_a11y_tree_json().unwrap()
    })
}

pub(crate) fn focused(cx: &mut VisualTestContext) -> String {
    let tree: serde_json::Value = serde_json::from_str(&tree(cx)).unwrap();
    let node = &tree["nodes"][tree["gpui_focus"].as_str().unwrap()]["aria"];
    node["label"].as_str().unwrap_or_default().to_owned()
}

pub(crate) fn shown(cx: &mut VisualTestContext, id: &'static str) -> bool {
    tree(cx);
    cx.debug_bounds(id).is_some()
}

pub(crate) fn click(cx: &mut VisualTestContext, id: &'static str) {
    assert!(shown(cx, id), "{id} is not there");
    let at = cx.debug_bounds(id).unwrap().center();
    cx.simulate_click(at, Default::default());
    cx.run_until_parked();
}

pub(crate) fn press(cx: &mut VisualTestContext, key: &'static str) {
    cx.simulate_keystrokes(key);
    cx.simulate_event(gpui::KeyUpEvent {
        keystroke: gpui::Keystroke::parse(key).unwrap(),
    });
}

/// The keys that Tab reaches, in order, until it comes round.
fn stops(cx: &mut VisualTestContext) -> Vec<String> {
    let mut seen = Vec::new();
    for _ in 0..40 {
        press(cx, "tab");
        let name = focused(cx);
        if seen.contains(&name) {
            break;
        }
        seen.push(name);
    }
    seen
}

fn mod_key(key: &str) -> String {
    let held = if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "ctrl"
    };
    format!("{held}-{key}")
}

// Catches a window that leaves before the next one is up, lets go of the host first,
// trusts a host on Enter, or shows an answer to anything but ssh.
#[gpui::test]
fn the_picker_asks_and_swaps_once_the_new_window_is_up(cx: &mut TestAppContext) {
    let script = format!("take; ask 1 \"{TRUST}\"; take; ask 2 \"{PASSWORD}\"; take; up");
    let opens = r#"while [ ! -e "$0.ready" ]; do sleep 0.02; done"#;
    let (rig, cx) = rig(None, &script, opens, cx);
    let kept = rig.kept(cx);
    let (settings, mut own) = rig.settings(cx);
    let own = &mut own;
    click(own, "connect-1");
    rig.reaches(own, |step| matches!(step, Step::Asked(q) if q.id == 1));
    let words = tree(own);
    assert!(words.contains("hasn’t connected to forge before") && words.contains("(yes/no/"));
    assert!(!shown(own, "secret"));
    assert_eq!(focused(own), strings::CANCEL);
    click(own, "trust");
    rig.reaches(own, |step| matches!(step, Step::Asked(q) if q.id == 2));
    assert!(!shown(own, "trust"));
    assert!(tree(own).contains("me@forge's password:"));
    assert_eq!(focused(own), strings::machines::ANSWER);

    own.write_to_clipboard(gpui::ClipboardItem::new_string("before".into()));
    own.simulate_input("sesame");
    let debug = rig.root.read_with(own, |w, _| {
        format!("{:?} {:?}", w.swapping.news.attempt, w.view.link)
    });
    assert!(debug.contains("password") && !debug.contains("sesame"));
    for keys in [mod_key("a"), mod_key("c"), mod_key("x")] {
        own.simulate_keystrokes(&keys);
    }
    assert_eq!(
        own.read_from_clipboard().and_then(|c| c.text()).as_deref(),
        Some("before")
    );
    let words = tree(own);
    assert!(!words.contains("sesame") && !words.contains("••"));
    own.simulate_keystrokes(&mod_key("z"));
    press(own, "enter");
    rig.reaches(own, |step| *step == Step::Opening);
    assert!(settings.read_with(own, |s, _| s.prompt.is_none()));
    let sent: Vec<serde_json::Value> = rig
        .read("sent")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(sent[0]["ask"], true);
    assert_eq!(
        (&sent[1]["id"], &sent[1]["text"]),
        (&1.into(), &"yes".into())
    );
    assert_eq!(
        (&sent[2]["id"], &sent[2]["text"]),
        (&2.into(), &"sesame".into())
    );

    assert!(shown(own, "cancel-connect"));
    assert_eq!(rig.kept(cx), kept);
    rig.write("ready");
    rig.reaches(own, |step| *step == Step::Opened);
    assert_eq!(rig.read("opened"), "--desktop gpui --host=forge\n");
    assert!(tree(own).contains("This window closes and forge’s takes its place."));
    assert_eq!(rig.read("gone"), "", "it let go of forge too soon");
    let main = cx.windows().len();
    own.executor().advance_clock(swap::FAREWELL);
    own.run_until_parked();
    assert_eq!(cx.windows().len(), main - 1);
}

// Catches a cancel that leaves the sign-in, the launcher or its window behind, or
// that costs the user the window they are in.
#[gpui::test]
fn a_cancel_at_any_step_ends_only_the_attempt(cx: &mut TestAppContext) {
    let asks = format!("take; ask 1 \"{PASSWORD}\"");
    let opens = r#"trap 'echo stopped >> "$0.stopped"; exit 1' TERM; while :; do sleep 0.02; done"#;
    for (script, busy) in [("take", true), (&asks, false), ("take; up", true)] {
        let (rig, cx) = rig(Some("studio"), script, opens, cx);
        let kept = rig.kept(cx);
        let (_settings, mut own) = rig.settings(cx);
        let own = &mut own;
        click(own, "connect-1");
        let opening = script.ends_with("up");
        rig.reaches(own, |step| match step {
            Step::Asked(_) => !busy,
            Step::Opening => opening,
            Step::Connecting => busy && !opening,
            _ => false,
        });
        rig.until(own, "the script", |rig, _| {
            !rig.read("sent").is_empty() && (!opening || !rig.read("opened").is_empty())
        });
        click(
            own,
            if busy {
                "cancel-connect"
            } else {
                "cancel-answer"
            },
        );
        rig.until(own, "the end of the attempt", |rig, cx| {
            rig.step(cx).is_none() && rig.read("gone") == "gone\n"
        });
        if opening {
            rig.until(own, "the launcher to stop", |rig, _| {
                rig.read("stopped") == "stopped\n"
            });
        }
        assert!(shown(own, "connect-1"));
        assert_eq!(rig.kept(cx), kept);
        assert!(!rig.read("own").contains("cancel") && !rig.read("own").contains("gone"));
    }
}

// Catches a sign-in or a launcher that goes on after the window that asked for it.
#[gpui::test]
fn closing_settings_ends_an_attempt_that_only_it_shows(cx: &mut TestAppContext) {
    let (rig, cx) = rig(None, "take", "", cx);
    let (settings, mut own) = rig.settings(cx);
    click(&mut own, "connect-1");
    rig.until(&mut own, "the script", |rig, _| {
        !rig.read("sent").is_empty()
    });
    drop(settings);
    own.update(|window, _| window.remove_window());
    rig.until(cx, "the end of the attempt", |rig, cx| {
        rig.step(cx).is_none() && rig.read("gone") == "gone\n"
    });
}

// Catches a failure without its reason or far from the keyboard, one that changes
// ssh's words, and a launcher whose failure costs the window or goes unsaid.
#[gpui::test]
fn a_failure_stays_in_its_row_with_ssh_words_unchanged(cx: &mut TestAppContext) {
    use strings::machines as said;
    let ssh = "ssh: connect to host forge port 22: No route to host";
    let version = said::builds("forge", "0.20.1", session::DESKTOP.build);
    let cases = [
        (
            r#""reason":"refused","text":"me@forge: Permission denied (publickey)."#,
            said::refused("forge"),
            vec!["me@forge: Permission denied (publickey)."],
        ),
        (
            r#""reason":"unreachable","text":"ssh: connect to host forge port 22: No route to host"#,
            said::unreachable("forge"),
            vec![ssh],
        ),
        (
            r#""reason":"host_key","text":"@@@ REMOTE HOST IDENTIFICATION HAS CHANGED! @@@"#,
            said::host_key("forge"),
            vec!["@@@ REMOTE HOST IDENTIFICATION HAS CHANGED! @@@"],
        ),
        (
            r#""reason":"no_daemon","own":true,"text":"the host has no daemon running"#,
            said::not_running("forge"),
            vec![said::RUN_THERE, said::POSSESS],
        ),
        (
            r#""reason":"version","own":true,"build":"0.20.1","text":"protocol 1"#,
            said::version("forge"),
            vec![&version],
        ),
        (
            r#""reason":"version","own":true,"text":"it speaks protocol 1"#,
            said::version("forge"),
            vec!["it speaks protocol 1"],
        ),
    ];
    for (state, headline, words) in cases {
        let script = format!("take; stopped '{state}\"'; take; stopped '\"text\":\"again\"'");
        let (rig, cx) = rig(None, &script, "", cx);
        let kept = rig.kept(cx);
        let (_settings, mut own) = rig.settings(cx);
        let own = &mut own;
        click(own, "connect-1");
        rig.reaches(own, |step| matches!(step, Step::Failed(_)));
        let tree = serde_json::from_str::<serde_json::Value>(&tree(own)).unwrap();
        let texts = strings_in(&tree);
        for want in words.iter().copied().chain([headline.as_str()]) {
            assert!(
                texts.iter().any(|text| text == want),
                "{want} is not in {texts:?}"
            );
        }
        assert_eq!(focused(own), strings::TRY_AGAIN);
        assert!(!shown(own, "trust"));
        assert_eq!(shown(own, "copy-possess"), state.contains("no_daemon"));
        click(own, "try-again");
        rig.until(own, "a second attempt", |rig, _| {
            rig.read("sent").lines().count() == 2
        });
        rig.reaches(own, |step| matches!(step, Step::Failed(_)));
        click(own, "close-failure");
        rig.until(own, "the row to close", |rig, cx| rig.step(cx).is_none());
        assert_eq!(rig.kept(cx), kept);
    }

    let opens = "echo 'qrouton: the window said no' >&2; exit 1";
    let (rig, cx) = rig(None, "take; up", opens, cx);
    let kept = rig.kept(cx);
    let (_settings, mut own) = rig.settings(cx);
    let own = &mut own;
    click(own, "connect-1");
    rig.reaches(own, |step| matches!(step, Step::Failed(_)));
    let words = tree(own);
    assert!(words.contains(&said::no_window("forge")) && words.contains("the window said no"));
    rig.until(own, "the hold to end", |rig, _| {
        rig.read("gone") == "gone\n"
    });
    assert_eq!(rig.kept(cx), kept);
}

fn strings_in(value: &serde_json::Value) -> Vec<String> {
    match value {
        serde_json::Value::String(text) => vec![text.clone()],
        serde_json::Value::Array(all) => all.iter().flat_map(strings_in).collect(),
        serde_json::Value::Object(all) => all.values().flat_map(strings_in).collect(),
        _ => Vec::new(),
    }
}

/// Settings with an edit that nobody has saved.
fn edit(settings: &Entity<Settings>, cx: &mut VisualTestContext) {
    settings.update(cx, |s, cx| s.edit_for_test(cx));
    cx.run_until_parked();
}

// Catches a swap that loses a Settings edit, whether it was there before the sign-in
// or typed during it, and one that goes ahead after the user kept the edit.
#[gpui::test]
fn unsaved_settings_stop_a_swap_until_they_are_given_up(cx: &mut TestAppContext) {
    let script = r#"take; while [ ! -e "$0.go" ]; do sleep 0.02; done; up"#;
    let opens = r#"while [ ! -e "$0.ready" ]; do sleep 0.02; done"#;
    let (rig, cx) = rig(None, script, opens, cx);
    let (settings, mut own) = rig.settings(cx);
    let own = &mut own;
    edit(&settings, own);
    click(own, "connect-1");
    assert!(shown(own, "discard-settings"));
    click(own, "keep");
    assert_eq!((rig.step(own), rig.read("sent")), (None, String::new()));
    assert!(settings.read_with(own, |s, cx| s.dirty_for_test(cx)));

    click(own, "connect-1");
    click(own, "discard-settings");
    rig.reaches(own, |step| *step == Step::Connecting);
    assert!(settings.read_with(own, |s, cx| s.dirty_for_test(cx)));
    settings.update(own, |s, cx| s.edit_more_for_test(cx));
    rig.write("go");
    rig.reaches(own, |step| *step == Step::Ready);
    assert!(shown(own, "discard-settings"));
    assert_eq!(rig.read("opened"), "");
    click(own, "keep");
    rig.until(own, "the end of the attempt", |rig, cx| {
        rig.step(cx).is_none() && rig.read("gone") == "gone\n"
    });
    assert!(settings.read_with(own, |s, cx| s.dirty_for_test(cx)));

    click(own, "connect-1");
    click(own, "discard-settings");
    rig.reaches(own, |step| *step == Step::Opening);
    rig.until(own, "the launcher", |rig, _| !rig.read("opened").is_empty());

    // Another edit while the window opens, which must not leave the swap stuck.
    settings.update(own, |s, cx| s.edit_for_test(cx));
    rig.write("ready");
    rig.reaches(own, |step| *step == Step::Opened);
    own.executor().advance_clock(swap::FAREWELL);
    let windows = own.windows().len();
    assert!(shown(own, "discard-settings"));
    click(own, "discard-settings");
    assert_eq!(own.windows().len(), windows - 1);
}

// Catches an agreement to lose edits that outlives the swap it was for, and a swap
// stuck for good because its question turned into one about closing the window.
#[gpui::test]
fn agreeing_to_lose_edits_covers_one_swap(cx: &mut TestAppContext) {
    let script =
        r#"take; if [ -e "$0.fails" ]; then stopped '"reason":"refused","text":"no"'; else up; fi"#;
    let opens = r#"while [ ! -e "$0.ready" ]; do sleep 0.02; done"#;
    let (rig, cx) = rig(Some("studio"), script, opens, cx);
    rig.write("fails");
    let (settings, mut own) = rig.settings(cx);
    edit(&settings, &mut own);
    click(&mut own, "connect-1");
    click(&mut own, "discard-settings");
    rig.reaches(cx, |step| matches!(step, Step::Failed(_)));
    click(cx, "machine");
    click(cx, "use-here");
    assert!(shown(&mut own, "discard-settings"));
    assert_eq!(rig.read("opened"), "");
    click(&mut own, "keep");

    std::fs::remove_file(rig.dir.path().join("qrouton.fails")).unwrap();
    click(&mut own, "try-again");
    click(&mut own, "discard-settings");
    rig.reaches(cx, |step| *step == Step::Opening);
    settings.update(&mut own, |s, cx| s.edit_more_for_test(cx));
    rig.write("ready");
    rig.reaches(cx, |step| *step == Step::Opened);
    cx.executor().advance_clock(swap::FAREWELL);
    assert!(shown(&mut own, "discard-settings"));
    rig.root.update_in(cx, |w, window, cx| {
        assert!(!w.allow_close(false, window, cx));
    });
    rig.until(cx, "the end of the attempt", |rig, cx| {
        rig.step(cx).is_none()
    });
}

// Catches a swap left waiting for ever because the question it waited on was taken
// away, as a tab opened by an agent does.
#[gpui::test]
fn a_swap_ends_when_its_question_goes(cx: &mut TestAppContext) {
    let script = r#"take; while [ ! -e "$0.go" ]; do sleep 0.02; done; up"#;
    let (rig, cx) = rig(None, script, "", cx);
    let (_settings, mut own) = rig.settings(cx);
    click(&mut own, "connect-1");
    rig.reaches(cx, |step| *step == Step::Connecting);
    draft(&rig, cx, "one");
    rig.write("go");
    rig.reaches(cx, |step| *step == Step::Ready);
    assert!(shown(cx, "discard"));
    rig.send(|view| {
        view.surfaces.tabs.push(qrouton_rpc::v1::Tab {
            id: "new".into(),
            kind: "overview".into(),
            ..Default::default()
        });
        view.surfaces.selected = "new".into();
    });
    rig.until(cx, "the end of the attempt", |rig, cx| {
        rig.step(cx).is_none() && rig.read("gone") == "gone\n"
    });
    assert_eq!(rig.read("opened"), "");
}

// Catches a question that outlives its swap, and signs in to the host again when the
// user answers it.
#[gpui::test]
fn a_question_goes_with_a_swap_that_is_cancelled_or_fails(cx: &mut TestAppContext) {
    let script = r#"take; while [ ! -e "$0.go" ]; do sleep 0.02; done; up
while [ ! -e "$0.fails" ]; do sleep 0.02; done; stopped '"reason":"refused","text":"no"'"#;
    for cancel in [true, false] {
        let (rig, cx) = rig(None, script, "", cx);
        let (_settings, mut own) = rig.settings(cx);
        click(&mut own, "connect-1");
        rig.reaches(cx, |step| *step == Step::Connecting);
        draft(&rig, cx, "one");
        rig.write("go");
        rig.reaches(cx, |step| *step == Step::Ready);
        assert!(shown(cx, "discard"));
        if cancel {
            click(&mut own, "cancel-connect");
        }
        rig.write("fails");
        rig.until(cx, "the end of the swap", |rig, cx| match rig.step(cx) {
            None => cancel,
            Some(step) => !cancel && matches!(step, Step::Failed(_)),
        });
        assert!(!shown(cx, "discard"));
        assert_eq!(shown(&mut own, "try-again"), !cancel);
        assert_eq!(rig.read("sent").lines().count(), 1);
        assert_eq!(rig.read("opened"), "");
    }
}

// Catches a sign-in with no Settings left to show its password prompt, and a swap that
// the menu started and Settings had no part in ending with Settings.
#[gpui::test]
fn closing_settings_ends_only_the_swap_it_asked_for(cx: &mut TestAppContext) {
    let (rig, cx) = rig(Some("studio"), "take", "sleep 60", cx);
    draft(&rig, cx, "one");
    for picked in [true, false] {
        let (settings, mut own) = rig.settings(cx);
        if picked {
            click(&mut own, "connect-1");
        } else {
            click(cx, "machine");
            click(cx, "use-here");
        }
        assert!(shown(cx, "discard"));
        drop(settings);
        own.update(|window, _| window.remove_window());
        cx.run_until_parked();
        assert_eq!(shown(cx, "discard"), !picked);
        assert_eq!((rig.step(cx), rig.read("opened")), (None, String::new()));
    }
    click(cx, "discard");
    rig.reaches(cx, |step| *step == Step::Opening);
    assert_eq!(rig.read("sent"), "");
}

// Catches an answer about one swap that carries on another, and a question in Settings
// that stays after its swap has given way.
#[gpui::test]
fn a_newer_swap_takes_the_place_of_one_that_was_asking(cx: &mut TestAppContext) {
    let (rig, cx) = rig(Some("studio"), "take", "sleep 60", cx);
    let (settings, mut own) = rig.settings(cx);
    edit(&settings, &mut own);
    click(&mut own, "connect-1");
    assert!(shown(&mut own, "discard-settings"));
    draft(&rig, cx, "one");
    let first = rig.root.update_in(cx, |w, window, cx| {
        let first = w.swapping.last_for_test();
        w.change_machine(Machine::default(), false, window, cx);
        first
    });
    cx.run_until_parked();
    assert!(shown(&mut own, "discard-settings"));
    rig.root
        .update_in(cx, |w, window, cx| w.agree_to_lose(first, window, cx));
    assert!(rig.root.read_with(cx, |w, _| w.unsaved_answers()));
    rig.root.update(cx, |w, _| w.answers.clear());
    assert_eq!((rig.step(cx), rig.read("opened")), (None, String::new()));
    settings.update(&mut own, |s, cx| s.clean_for_test(cx));
    rig.root.update_in(cx, |w, window, cx| {
        w.change_machine(Machine::default(), false, window, cx)
    });
    assert!(!shown(&mut own, "discard-settings"));
    rig.reaches(cx, |step| *step == Step::Opening);
    assert_eq!(rig.read("sent"), "");
}

// Catches a yes to closing Settings that changes machine instead, and edits lost to an
// earlier agreement after the user chose to keep them.
#[gpui::test]
fn a_question_about_closing_settings_is_not_about_a_swap(cx: &mut TestAppContext) {
    let script = r#"take; while [ ! -e "$0.go" ]; do sleep 0.02; done; up"#;
    for agreed in [false, true] {
        let (rig, cx) = rig(None, script, "", cx);
        let (settings, mut own) = rig.settings(cx);
        let own = &mut own;
        if agreed {
            edit(&settings, own);
        }
        click(own, "connect-1");
        if agreed {
            click(own, "discard-settings");
        }
        rig.reaches(own, |step| *step == Step::Connecting);
        if !agreed {
            edit(&settings, own);
        }
        settings.update(own, |s, cx| assert!(!s.can_leave_for_test(cx)));
        assert!(shown(own, "discard-settings"));
        if agreed {
            click(own, "keep");
        }
        rig.write("go");
        if agreed {
            rig.reaches(own, |step| *step == Step::Ready);
            assert!(shown(own, "discard-settings"));
        } else {
            rig.until(own, "the end of the attempt", |rig, cx| {
                rig.step(cx).is_none() && rig.read("gone") == "gone\n"
            });
            let windows = own.windows().len();
            click(own, "discard-settings");
            assert_eq!(own.windows().len(), windows - 1);
        }
        assert_eq!(rig.read("opened"), "");
    }
}

// Catches a profile or an owner that was typed, never saved, and lost without a word,
// also when it was typed after the user agreed to lose what was there.
#[gpui::test]
fn what_is_typed_and_not_added_stops_a_swap(cx: &mut TestAppContext) {
    let opens = r#"while [ ! -e "$0.ready" ]; do sleep 0.02; done"#;
    for case in ["name", "folder", "rename", "owner"] {
        let (rig, cx) = rig(Some("studio"), "take; up", opens, cx);
        let (settings, mut own) = rig.settings(cx);
        let own = &mut own;
        settings.update(own, |s, cx| s.clean_for_test(cx));
        let named = if case == "rename" { "Work" } else { "" };
        let (name, folder) =
            settings.update_in(own, |s, window, cx| s.profile_for_test(named, window, cx));
        settings.update(own, |s, cx| assert!(s.can_leave_for_test(cx), "{case}"));
        let field = match case {
            "folder" => folder.unwrap(),
            "owner" => settings.read_with(own, |s, _| s.owner_for_test()),
            _ => name,
        };
        let typed = |own: &mut VisualTestContext, text: &str| {
            field.update(own, |field, cx| field.set(text.into(), cx));
            own.run_until_parked();
        };
        typed(own, "one");
        settings.update(own, |s, cx| assert!(!s.can_leave_for_test(cx), "{case}"));
        click(own, "keep");
        click(own, "connect-1");
        assert!(shown(own, "discard-settings"), "{case}");
        assert_eq!(rig.read("sent"), "");
        click(own, "discard-settings");
        rig.reaches(own, |step| *step == Step::Opening);
        typed(own, "two");
        rig.write("ready");
        rig.reaches(own, |step| *step == Step::Opened);
        own.executor().advance_clock(swap::FAREWELL);
        assert!(shown(own, "discard-settings"), "{case}");
        let windows = own.windows().len();
        click(own, "discard-settings");
        assert_eq!(own.windows().len(), windows - 1);
    }
}

// Catches part of an answer that stays in memory because ssh stopped waiting while
// another page was open.
#[gpui::test]
fn a_withdrawn_question_takes_the_answer_from_any_page(cx: &mut TestAppContext) {
    let script = format!(
        r#"take; ask 1 "{PASSWORD}"; while [ ! -e "$0.go" ]; do sleep 0.02; done; stopped '"text":"slow"'"#
    );
    let (rig, cx) = rig(None, &script, "", cx);
    let (settings, mut own) = rig.settings(cx);
    let own = &mut own;
    click(own, "connect-1");
    rig.reaches(own, |step| matches!(step, Step::Asked(_)));
    tree(own);
    own.simulate_input("ses");
    settings.update(own, |s, cx| s.leave_for_test(cx));
    tree(own);
    assert!(settings.read_with(own, |s, _| s.prompt.is_some()));
    rig.write("go");
    rig.reaches(own, |step| matches!(step, Step::Failed(_)));
    assert!(settings.read_with(own, |s, _| s.prompt.is_none()));
}

pub(crate) fn draft(rig: &Rig, cx: &mut VisualTestContext, name: &str) {
    rig.root.update(cx, |w, _| {
        let unsaved = crate::answers::Answers::unsaved();
        w.answers
            .insert(("first".into(), name.into()), Arc::new(unsaved));
    });
}

// Catches a swap that loses an answer nobody has saved, one that takes agreement to
// lose a draft as agreement to lose a later one, and a window that cannot be left.
#[gpui::test]
fn unsaved_answers_stop_a_swap_until_they_are_given_up(cx: &mut TestAppContext) {
    let opens = r#"while [ ! -e "$0.ready" ]; do sleep 0.02; done"#;
    let (rig, cx) = rig(Some("studio"), "take; up", opens, cx);
    draft(&rig, cx, "one");
    let (_settings, mut own) = rig.settings(cx);
    click(&mut own, "connect-1");
    assert_eq!((rig.step(cx), rig.read("sent")), (None, String::new()));
    assert_eq!(focused(cx), strings::KEEP_EDITING);
    press(cx, "enter");
    assert!(!shown(cx, "discard"));
    assert_eq!((rig.step(cx), rig.read("sent")), (None, String::new()));

    click(&mut own, "connect-1");
    click(cx, "discard");
    rig.reaches(cx, |step| *step == Step::Opening);
    // The same answer, edited since the user agreed to lose it.
    draft(&rig, cx, "one");
    rig.write("ready");
    rig.reaches(cx, |step| *step == Step::Opened);
    let windows = cx.windows().len();
    cx.executor().advance_clock(swap::FAREWELL);
    assert!(shown(cx, "discard"));
    click(cx, "keep");
    rig.until(cx, "the end of the attempt", |rig, cx| {
        rig.step(cx).is_none()
    });
    assert_eq!(cx.windows().len(), windows);
    assert_eq!(rig.root.read_with(cx, |w, _| w.answers.len()), 1);
}

// Catches a half-made session lost without a word, and one under the card that keeps
// the user in a window that has lost its host.
#[gpui::test]
fn an_unfinished_session_is_not_lost_in_silence(cx: &mut TestAppContext) {
    let (rig, cx) = rig(Some("studio"), "", "sleep 60", cx);
    rig.root
        .update(cx, |w, cx| w.new_session(String::new(), cx));
    rig.root.update_in(cx, |w, window, cx| {
        w.change_machine(Machine::default(), false, window, cx);
        assert_eq!(
            w.warning.as_deref(),
            Some(strings::machines::FINISH_SESSION)
        );
    });
    drop_link(&rig, retrying(Reason::Lost, ""));
    patience(cx);
    click(cx, "card-here");
    assert!(tree(cx).contains(strings::machines::DISCARD_SESSION));
    assert_eq!((rig.step(cx), rig.read("opened")), (None, String::new()));
    click(cx, "keep");
    draft(&rig, cx, "one");
    click(cx, "card-here");
    assert!(tree(cx).contains(strings::DISCARD_ANSWERS));
    click(cx, "discard");
    assert!(tree(cx).contains(strings::machines::DISCARD_SESSION));
    assert_eq!(rig.read("opened"), "");
    click(cx, "discard");
    rig.reaches(cx, |step| *step == Step::Opening);
}

// Catches a new session lost to an agreement from before its host came back, and an old
// failure on the card for a new loss.
#[gpui::test]
fn what_belongs_to_the_card_goes_when_the_host_is_back(cx: &mut TestAppContext) {
    let opens = r#"[ -e "$0.works" ] || { echo 'no daemon' >&2; exit 1; }
while [ ! -e "$0.ready" ]; do sleep 0.02; done"#;
    let (rig, cx) = rig(Some("studio"), "", opens, cx);
    let live = rig.views.borrow().clone();
    let lose = |cx: &mut VisualTestContext| {
        drop_link(&rig, retrying(Reason::Lost, ""));
        patience(cx);
    };
    lose(cx);
    click(cx, "card-here");
    rig.reaches(cx, |step| matches!(step, Step::Failed(_)));
    assert!(tree(cx).contains("no daemon"));
    rig.views.send_replace(live.clone());
    rig.until(cx, "the failure to go", |rig, cx| rig.step(cx).is_none());

    rig.root
        .update(cx, |w, cx| w.new_session(String::new(), cx));
    lose(cx);
    assert!(!tree(cx).contains("no daemon"));
    rig.write("works");
    click(cx, "card-here");
    click(cx, "discard");
    rig.reaches(cx, |step| *step == Step::Opening);
    rig.views.send_replace(live);
    cx.run_until_parked();
    lose(cx);
    rig.write("ready");
    rig.reaches(cx, |step| *step == Step::Opened);
    let windows = cx.windows().len();
    cx.executor().advance_clock(swap::FAREWELL);
    assert!(tree(cx).contains(strings::machines::DISCARD_SESSION));
    assert_eq!(cx.windows().len(), windows);
}

// Catches a host that cannot be reached because its row has gone, or a forgotten one
// that stays, and a typed name that loses its case or keeps its spaces.
#[gpui::test]
fn hosts_can_be_forgotten_and_typed(cx: &mut TestAppContext) {
    let (rig, cx) = rig(
        None,
        "take; stopped '\"reason\":\"refused\",\"text\":\"no\"'",
        "",
        cx,
    );
    let (settings, mut own) = rig.settings(cx);
    let own = &mut own;
    let names = tree(own);
    for name in [
        "Connect to forge",
        "Connect to studio",
        "Forget forge",
        "This window",
    ] {
        assert!(names.contains(name), "{name}");
    }
    click(own, "forget-1");
    rig.until(own, "forge to go", |rig, _| rig.read("hosts") == "studio\n");
    rig.until(own, "its row to go", |_, cx| {
        !tree(cx).contains("Forget forge")
    });
    let field = settings.read_with(own, |s, cx| s.another_for_test().read(cx).focus.clone());
    own.update(|window, cx| field.focus(window, cx));
    own.simulate_input("  forge ");
    press(own, "enter");
    rig.reaches(own, |step| matches!(step, Step::Failed(_)));
    let words = tree(own);
    assert!(words.contains("forge turned down the sign-in"));
    click(own, "close-failure");
    rig.until(own, "its row to go", |_, cx| {
        !tree(cx).contains("forge turned down the sign-in")
    });
}

fn drop_link(rig: &Rig, news: link::News) {
    rig.send(|view| {
        view.status = State::Error("gone".into());
        view.link = Some(news);
        view.rpc = None;
        view.active.clear();
        view.panes.clear();
    });
}

fn down(down: Down) -> link::News {
    link::News {
        status: Status::Down(down),
        question: None,
    }
}

fn retrying(reason: Reason, text: &str) -> link::News {
    down(Down {
        again: true,
        ..Down::said(reason, text.into())
    })
}

fn patience(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(1001));
    cx.run_until_parked();
}

// Catches a card that flashes on a brief drop, one that lets a key through to what is
// under it, and a keyboard that does not come back to the terminal.
#[gpui::test]
fn a_lost_link_shows_its_card_after_a_second_and_blocks_the_window(cx: &mut TestAppContext) {
    let (rig, cx) = rig(Some("studio"), "", "", cx);
    let live = rig.views.borrow().clone();
    drop_link(&rig, retrying(Reason::Lost, ""));
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(900));
    assert!(!shown(cx, "lost-card") && !shown(cx, "retry"));
    assert!(shown(cx, "documents"), "the window flashed");
    rig.views.send_replace(live.clone());
    patience(cx);
    assert!(!shown(cx, "lost-card"));

    drop_link(&rig, retrying(Reason::Lost, ""));
    patience(cx);
    assert!(shown(cx, "lost-card"));
    let words = tree(cx);
    for want in [
        "studio is out of reach",
        "Trying again. Agents on studio keep working.",
    ] {
        assert!(words.contains(want), "{want}");
    }
    // As it is while a daemon that was replaced has yet to answer.
    rig.send(|view| view.instance.clear());
    cx.run_until_parked();
    assert!(shown(cx, "lost-card") && !shown(cx, "retry"));
    assert_eq!(focused(cx), strings::TITLE);
    assert!(rig.root.read_with(cx, |w, _| w.input_target().is_none()));
    let dashboard = cx.debug_bounds("dashboard").unwrap().center();
    cx.simulate_click(dashboard, Default::default());
    cx.run_until_parked();
    assert!(rig.root.read_with(cx, |w, _| w.switching.is_none()));
    let reached = stops(cx);
    let all = [
        strings::machines::MENU,
        strings::machines::USE_HERE,
        strings::machines::TRY_NOW,
    ];
    for key in all {
        assert!(
            reached.iter().any(|name| name == key),
            "{key} is not in {reached:?}"
        );
    }
    assert!(
        !reached
            .iter()
            .any(|name| name == "Documents" || name == "Session actions")
    );
    while focused(cx) != strings::machines::TRY_NOW {
        press(cx, "tab");
    }
    rig.views.send_replace(live);
    cx.run_until_parked();
    assert!(!shown(cx, "lost-card"));
    cx.run_until_parked();
    assert_eq!(focused(cx), strings::TITLE);
    tree(cx);
    assert!(rig.root.read_with(cx, |w, _| w.typing("agent")));
}

// Catches an update for another machine offered here, where its command would change
// this computer, and one for this computer that goes missing.
#[gpui::test]
fn a_remote_window_offers_no_update_for_its_host(cx: &mut TestAppContext) {
    use crate::commands::{Intent, Popup};
    for host in [Some("studio"), None] {
        let (rig, cx) = rig(host, "", "", cx);
        rig.send(|view| {
            view.update.release = Some(qrouton_rpc::v1::Release {
                version: "9.9.0".into(),
                url: "https://example.com/v9.9.0".into(),
                command: "brew upgrade --cask qrouton".into(),
            });
        });
        cx.run_until_parked();
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("before".into()));
        let here = host.is_none();
        assert_eq!(shown(cx, "update"), here);
        let run = |intent, cx: &mut VisualTestContext| {
            rig.root
                .update_in(cx, |w, window, cx| w.run(intent, window, cx));
            cx.run_until_parked();
        };
        run(Intent::Update, cx);
        assert_eq!(
            rig.root
                .read_with(cx, |w, _| matches!(w.popup, Some(Popup::Update))),
            here
        );
        assert_eq!(shown(cx, "update-panel"), here);
        run(Intent::CopyUpdate, cx);
        let copied = cx.read_from_clipboard().and_then(|c| c.text()).unwrap();
        assert_eq!(copied != "before", here);
        run(Intent::ReleasePage, cx);
        assert_eq!(cx.opened_url().is_some(), here);
    }
}

// Catches a close key that the lost card draws and the covered one takes the press from,
// and a covered one that the keyboard still reaches.
#[cfg(target_os = "linux")]
#[gpui::test]
fn the_window_closes_from_under_the_card(cx: &mut TestAppContext) {
    let (rig, cx) = rig(Some("studio"), "", "", cx);
    let window = cx.update(|window, _| window.window_handle());
    cx.simulate_window_decorations_change(
        window,
        gpui::Decorations::Client {
            tiling: Default::default(),
        },
    );
    drop_link(&rig, retrying(Reason::Lost, ""));
    patience(cx);
    assert!(shown(cx, "lost-card"));
    let mut first = None;
    let mut reached = 0;
    for _ in 0..20 {
        press(cx, "tab");
        let tree: serde_json::Value = serde_json::from_str(&tree(cx)).unwrap();
        let at = tree["gpui_focus"].as_str().unwrap().to_owned();
        if first.as_ref() == Some(&at) {
            break;
        }
        first.get_or_insert(at.clone());
        let name = &tree["nodes"][at.as_str()]["aria"]["label"];
        reached += usize::from(name == strings::CLOSE_WINDOW);
    }
    assert_eq!(reached, 1, "Tab reaches a key that the card covers");
    let windows = cx.windows().len();
    click(cx, "close");
    assert_eq!(cx.windows().len(), windows - 1);
}

// Catches a local window that is covered by a card about a machine it is not on, or
// that loses its own way to look for the daemon again.
#[gpui::test]
fn a_local_window_keeps_its_disconnected_pane(cx: &mut TestAppContext) {
    let (rig, cx) = rig(None, "", "", cx);
    rig.send(|view| view.status = State::Error("gone".into()));
    patience(cx);
    assert!(shown(cx, "retry") && !shown(cx, "lost-card"));
}

// Catches a Try now that may not ask, a question that a card cannot answer, and a
// reason that is missing or in other words than ssh's.
#[gpui::test]
fn the_card_says_why_and_answers_for_its_own_link(cx: &mut TestAppContext) {
    use strings::machines as said;
    let (rig, cx) = rig(Some("studio"), "", "", cx);
    let version = said::builds("studio", "0.20.1", session::DESKTOP.build);
    let refused = Down::said(Reason::Refused, "me@studio: Permission denied.".into());
    let mismatch = Down {
        own: true,
        build: "0.20.1".into(),
        ..Down::said(Reason::Version, "protocol 1".into())
    };
    for (news, want) in [
        (
            retrying(Reason::Lost, "Timeout, server studio not responding."),
            vec![
                said::lost("studio"),
                "Timeout, server studio not responding.".into(),
            ],
        ),
        (
            retrying(Reason::Unreachable, "ssh: No route to host"),
            vec![said::TRYING.into(), "ssh: No route to host".into()],
        ),
        (
            down(refused.clone()),
            vec![
                said::refused("studio"),
                said::STOPPED.into(),
                "me@studio: Permission denied.".into(),
                strings::TRY_AGAIN.into(),
            ],
        ),
        (down(mismatch), vec![said::version("studio"), version]),
        (
            down(Down::said(
                Reason::HostKey,
                "Host key verification failed.".into(),
            )),
            vec![
                said::host_key("studio"),
                "Host key verification failed.".into(),
            ],
        ),
        (
            down(Down::said(Reason::Unreachable, "ssh: timed out".into())),
            vec![said::unreachable("studio"), "ssh: timed out".into()],
        ),
    ] {
        drop_link(&rig, news);
        patience(cx);
        let words = tree(cx);
        let texts = strings_in(&serde_json::from_str(&words).unwrap());
        for want in want {
            assert!(texts.contains(&want), "{want} is not in {texts:?}");
        }
    }
    click(cx, "try-now");
    rig.until(cx, "the try", |rig, _| {
        rig.read("own").contains(r#""ask":true"#)
    });
    let asked = |rig: &Rig| {
        rig.real
            .borrow()
            .link
            .clone()
            .filter(|n| n.question.is_some())
    };
    rig.until(cx, "the question", |rig, _| asked(rig).is_some());
    drop_link(&rig, asked(&rig).unwrap());
    cx.run_until_parked();
    assert!(tree(cx).contains(said::NEEDS_ANSWER));
    assert_eq!(focused(cx), said::ANSWER);
    cx.simulate_input("open sesame");
    assert!(!tree(cx).contains("sesame"));
    press(cx, "enter");
    rig.until(cx, "the answer", |rig, _| {
        rig.read("own").contains(r#""text":"open sesame""#)
    });
    drop_link(&rig, down(refused));
    cx.run_until_parked();
    assert!(!shown(cx, "secret") && shown(cx, "try-now"));
}

// Catches the end of ssh's words, such as a changed key's fingerprint, out of reach of
// the keyboard, and a stop at words that all show.
#[gpui::test]
fn long_words_on_the_card_scroll_by_keyboard(cx: &mut TestAppContext) {
    let (rig, cx) = rig(Some("studio"), "", "", cx);
    let short = "Host key verification failed.";
    let long = format!("{}{short}", "@ WARNING: IT IS POSSIBLE @\n".repeat(30));
    for text in [short, &long] {
        drop_link(&rig, down(Down::said(Reason::HostKey, text.into())));
        patience(cx);
        // Its length is known from the frame before.
        tree(cx);
        let reached = stops(cx).iter().any(|name| name == text);
        assert_eq!(reached, text != short);
    }
    while focused(cx) != long {
        press(cx, "tab");
    }
    let top = |cx: &mut VisualTestContext| {
        tree(cx);
        cx.debug_bounds("ssh-text").unwrap().top()
    };
    let start = top(cx);
    press(cx, "down");
    let line = top(cx);
    press(cx, "pagedown");
    let page = top(cx);
    press(cx, "end");
    let end = top(cx);
    assert!(start > line && line > page && page > end);
    let (words, text) = (
        cx.debug_bounds("ssh-words").unwrap(),
        cx.debug_bounds("ssh-text").unwrap(),
    );
    assert!(text.bottom() <= words.bottom());
    press(cx, "home");
    assert_eq!(top(cx), start);
    press(cx, "end");
    drop_link(
        &rig,
        down(Down::said(Reason::HostKey, format!("{long}{long}"))),
    );
    cx.run_until_parked();
    assert_eq!(top(cx), start, "new words start where the old ones ended");
}

// Catches a card that cannot lead anywhere, because Settings wants a daemon, and
// Settings that never fills once there is one.
#[gpui::test]
fn machines_opens_without_a_daemon_and_the_rest_follows(cx: &mut TestAppContext) {
    let (rig, cx) = rig(Some("studio"), "take", "", cx);
    let live = rig.views.borrow().clone();
    drop_link(&rig, retrying(Reason::Lost, ""));
    patience(cx);
    click(cx, "card-machines");
    let (settings, mut own) = rig.settings(cx);
    let own = &mut own;
    let words = tree(own);
    assert!(words.contains("Connect to forge") && words.contains("This window"));
    let pages = settings.read_with(own, |s, _| s.pages_for_test());
    assert_eq!(pages, [strings::machines::NAME]);
    click(own, "connect-1");
    rig.until(own, "the attempt", |rig, _| !rig.read("sent").is_empty());
    rig.views.send_replace(live);
    rig.until(own, "the other pages", |_, cx| {
        settings.read_with(cx, |s, _| s.pages_for_test().len()) == 6
    });
    assert!(shown(own, "whose-settings") && !shown(own, "open-config"));
    assert_eq!(rig.step(own), Some(Step::Connecting));
}

// Catches a way back that needs the lost host, one that signs in to it, and a local
// window that fails to open and takes the remote one with it.
#[gpui::test]
fn use_this_computer_opens_a_local_window_and_nothing_else(cx: &mut TestAppContext) {
    let opens = r#"if [ -e "$0.works" ]; then exit 0; fi; echo 'no daemon' >&2; exit 1"#;
    let (rig, cx) = rig(Some("studio"), "", opens, cx);
    click(cx, "machine");
    assert!(shown(cx, "use-here") && shown(cx, "machines"));
    press(cx, "escape");
    assert_eq!(focused(cx), strings::TITLE);
    click(cx, "machine");
    click(cx, "use-here");
    rig.until(cx, "the failure", |rig, cx| {
        rig.root
            .read_with(cx, |w, _| w.warning.clone())
            .is_some_and(|text| text.contains("no daemon"))
    });
    assert_eq!(rig.read("opened"), "--desktop gpui\n");
    rig.until(cx, "the attempt to clear", |rig, cx| rig.step(cx).is_none());

    drop_link(&rig, retrying(Reason::Lost, ""));
    patience(cx);
    click(cx, "card-here");
    rig.reaches(cx, |step| matches!(step, Step::Failed(_)));
    let words = tree(cx);
    assert!(words.contains("no daemon") && shown(cx, "card-here"));
    rig.write("works");
    click(cx, "card-here");
    rig.reaches(cx, |step| *step == Step::Opened);
    let windows = cx.windows().len();
    cx.executor().advance_clock(swap::FAREWELL);
    cx.run_until_parked();
    assert_eq!(cx.windows().len(), windows - 1);
    assert_eq!(rig.read("sent"), "");
}

fn back(rig: &Rig, live: &Arc<View>, cx: &mut VisualTestContext) {
    let mut next = live.as_ref().clone();
    next.epoch = rig.views.borrow().epoch + 1;
    rig.views.send_replace(Arc::new(next));
    cx.run_until_parked();
    tree(cx);
}

fn hold(cx: &mut VisualTestContext, key: &'static str, is_held: bool) {
    cx.simulate_event(gpui::KeyDownEvent {
        keystroke: gpui::Keystroke::parse(key).unwrap(),
        is_held,
        prefer_character_input: false,
    });
    cx.run_until_parked();
}

// Catches a note lost with its host, and keys meant for it answering the agent once the
// host is back.
#[gpui::test]
fn a_note_open_when_the_host_goes_is_kept_and_its_keys_reach_nobody(cx: &mut TestAppContext) {
    for card in [false, true] {
        let (rig, cx) = rig(Some("studio"), "", "", cx);
        rig.send(|view| {
            view.surfaces.tabs.push(qrouton_rpc::v1::Tab {
                id: "work".into(),
                kind: "document".into(),
                ..Default::default()
            });
            let document = qrouton_rpc::v1::Document {
                text: "# Ship\n\n- [ ] First\n".into(),
                kind: Some("TODO".into()),
                format: "markdown".into(),
                source: "tasks.md".into(),
                hash: "old".into(),
                ..Default::default()
            };
            view.documents.insert("work".into(), document.into());
        });
        cx.simulate_resize(gpui::size(gpui::px(1440.), gpui::px(900.)));
        cx.run_until_parked();
        let live = rig.views.borrow().clone();
        click(cx, "review-note");
        cx.simulate_keystrokes("h a l f");
        drop_link(&rig, retrying(Reason::Lost, ""));
        cx.run_until_parked();
        if card {
            patience(cx);
        }
        assert_eq!(shown(cx, "lost-card"), card);
        cx.simulate_keystrokes("x y");
        back(&rig, &live, cx);
        rig.root.read_with(cx, |w, _| {
            let edits = &w.answers[&("first".to_owned(), "tasks.md".to_owned())];
            let notes: Vec<_> = edits.drafts.values().map(|d| &d.answer.note).collect();
            assert_eq!(notes, ["half"]);
            assert!(w.unsaved_answers() && !w.typing("agent"));
        });
        press(cx, "escape");
        assert!(rig.root.read_with(cx, |w, _| w.typing("agent")));
    }
}

// Catches a key held in the agent since before the link dropped sending again once the same
// agent is back, whether or not the card came up meanwhile.
#[gpui::test]
fn a_key_held_in_the_agent_across_a_lost_link_sends_once(cx: &mut TestAppContext) {
    for card in [false, true] {
        let (rig, cx) = rig(Some("studio"), "", "", cx);
        rig.send(|view| view.panes[0].target.generation = 1);
        cx.run_until_parked();
        let live = rig.views.borrow().clone();
        let mut sent = rig
            .root
            .update(cx, |w, _| session::Sent::new(&mut w.commands));
        hold(cx, "enter", false);
        hold(cx, "enter", true);
        assert_eq!(sent.take(), ["agent \\r", "agent \\r"]);
        drop_link(&rig, retrying(Reason::Lost, ""));
        cx.run_until_parked();
        if card {
            patience(cx);
            hold(cx, "enter", true);
        }
        assert_eq!(shown(cx, "lost-card"), card);
        back(&rig, &live, cx);
        assert!(rig.root.read_with(cx, |w, _| w.typing("agent")));
        for _ in 0..3 {
            hold(cx, "enter", true);
        }
        assert_eq!(sent.take(), Vec::<String>::new(), "card {card}");
        cx.simulate_event(gpui::KeyUpEvent {
            keystroke: gpui::Keystroke::parse("enter").unwrap(),
        });
        press(cx, "enter");
        assert_eq!(sent.take(), ["agent \\r"]);
    }
}

// Catches a key still held on the card typing into the agent once the host is back, and a
// held Enter sending nothing as the answer to ssh's next question.
#[gpui::test]
fn a_key_held_on_the_card_acts_once(cx: &mut TestAppContext) {
    let (rig, cx) = rig(Some("studio"), "", "", cx);
    rig.send(|view| view.panes[0].target.generation = 1);
    cx.run_until_parked();
    let live = rig.views.borrow().clone();
    let (link, mut orders) = mpsc::unbounded_channel();
    let mut sent = rig.root.update(cx, |w, _| {
        w.commands.link = link;
        session::Sent::new(&mut w.commands)
    });
    let ask = |id| link::News {
        status: Status::Connecting,
        question: Some(Question {
            id,
            text: PASSWORD.into(),
        }),
    };
    drop_link(&rig, ask(1));
    patience(cx);
    tree(cx);
    cx.simulate_input("sesame");
    hold(cx, "enter", false);
    assert!(matches!(orders.try_recv(), Ok(link::Order::Answer(1, _))));
    drop_link(&rig, ask(2));
    cx.run_until_parked();
    assert_eq!(focused(cx), strings::machines::ANSWER);
    hold(cx, "enter", true);
    assert!(orders.try_recv().is_err());

    drop_link(&rig, retrying(Reason::Lost, ""));
    cx.run_until_parked();
    while focused(cx) != strings::machines::TRY_NOW {
        press(cx, "tab");
    }
    hold(cx, "enter", false);
    sent.take();
    back(&rig, &live, cx);
    hold(cx, "enter", true);
    assert_eq!(sent.take(), Vec::<String>::new());
    cx.simulate_event(gpui::KeyUpEvent {
        keystroke: gpui::Keystroke::parse("enter").unwrap(),
    });
    press(cx, "enter");
    assert_eq!(sent.take(), ["agent \\r"]);
}

// Catches a session dropped into another place under the card, or after the host is back
// with a drag that began before it went.
#[gpui::test]
fn losing_the_host_ends_a_drag_in_the_sidebar(cx: &mut TestAppContext) {
    use gpui::{MouseButton::Left, point, px};
    let (rig, cx) = rig(Some("studio"), "", "", cx);
    rig.send(|view| {
        view.chrome.sessions = ["first", "second", "third"]
            .map(|slug| qrouton_rpc::v1::SessionRow {
                slug: slug.into(),
                name: slug.into(),
                ..Default::default()
            })
            .to_vec();
    });
    cx.simulate_resize(gpui::size(px(1440.), px(900.)));
    cx.run_until_parked();
    let live = rig.views.borrow().clone();
    for returned in [false, true] {
        tree(cx);
        let from = cx.debug_bounds("session-second").unwrap().center();
        let to = cx.debug_bounds("session-third").unwrap().center();
        cx.simulate_mouse_move(from, None, Default::default());
        cx.simulate_mouse_down(from, Left, Default::default());
        cx.simulate_mouse_move(from + point(px(0.), px(8.)), Some(Left), Default::default());
        cx.simulate_mouse_move(to, Some(Left), Default::default());
        tree(cx);
        let dragging = |w: &Workbench, cx: &gpui::App| w.rail.read(cx).dragging();
        assert!(rig.root.read_with(cx, dragging));
        drop_link(&rig, retrying(Reason::Lost, ""));
        if returned {
            back(&rig, &live, cx);
        } else {
            patience(cx);
        }
        cx.simulate_mouse_move(to + point(px(1.), px(1.)), Some(Left), Default::default());
        tree(cx);
        assert!(!rig.root.read_with(cx, dragging));
        cx.simulate_mouse_up(to, Left, Default::default());
        cx.run_until_parked();
        assert!(rig.root.read_with(cx, |w, _| w.asked.is_empty()));
        back(&rig, &live, cx);
    }
}

// Catches a half-made session that comes back without the keyboard, which would type the
// rest of its name into the agent.
#[gpui::test]
fn a_form_has_the_keyboard_again_when_the_host_is_back(cx: &mut TestAppContext) {
    let (rig, cx) = rig(Some("studio"), "", "", cx);
    let live = rig.views.borrow().clone();
    rig.root.update(cx, |w, cx| {
        w.sample_draft("Half made", "", Vec::new(), &[], false, cx)
    });
    cx.run_until_parked();
    let before = focused(cx);
    for card in [false, true] {
        drop_link(&rig, retrying(Reason::Lost, ""));
        cx.run_until_parked();
        if card {
            patience(cx);
            press(cx, "tab");
        }
        tree(cx);
        back(&rig, &live, cx);
        assert!(
            rig.root
                .read_with(cx, |w, _| w.form_open() && !w.typing("agent"))
        );
        assert_eq!(focused(cx), before, "card {card}");
        assert!(tree(cx).contains("Half made"));
    }
}

// Catches the Enter that answers one question in Settings, still held, sending nothing as
// the answer to the next.
#[gpui::test]
fn enter_held_in_settings_answers_one_question(cx: &mut TestAppContext) {
    let script = format!("take; ask 1 \"{PASSWORD}\"; take; ask 2 \"Code: \"; take");
    let (rig, cx) = rig(None, &script, "", cx);
    let (_settings, mut own) = rig.settings(cx);
    let own = &mut own;
    click(own, "connect-1");
    rig.reaches(own, |step| matches!(step, Step::Asked(q) if q.id == 1));
    tree(own);
    own.simulate_input("sesame");
    hold(own, "enter", false);
    rig.reaches(own, |step| matches!(step, Step::Asked(q) if q.id == 2));
    tree(own);
    hold(own, "enter", true);
    own.simulate_input("1234");
    hold(own, "enter", false);
    rig.until(own, "both answers", |rig, _| {
        rig.read("sent").lines().count() == 3
    });
    assert!(rig.read("sent").contains(r#""text":"1234""#));
}
