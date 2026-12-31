use super::*;
use crate::{
    link::tests::scripted,
    machines::{
        Step,
        tests::{Rig, click, draft, focused, press, rig, shown, tree},
    },
    strings,
};
use gpui::{TestAppContext, VisualTestContext};

/// Holds the restart, or the new window, until the test lets it go or ends.
const HOLD: &str = r#"while [ -e "$0" ] && [ ! -e "$0.go" ]; do sleep 0.02; done"#;
const HOLD_WINDOW: &str = r#"while [ ! -e "$0.ready" ]; do sleep 0.02; done"#;
const DONE: &str = r#"echo '{"result":"restarted","build":"1.8.0"}'"#;

fn session(slug: &str, agents: i32, working: i32, state: &str) -> v1::RunningSession {
    v1::RunningSession {
        slug: slug.into(),
        agents,
        working,
        state: state.into(),
        ..Default::default()
    }
}

/// A window with 1.8 waiting, and a stand-in for the qrouton that would restart it.
fn waiting<'a>(
    restart: &str,
    opens: &str,
    cx: &'a mut TestAppContext,
) -> (Rig, &'a mut VisualTestContext) {
    let (rig, cx) = rig(None, "", opens, cx);
    prove_stand_in(&rig, cx);
    std::fs::write(rig.dir.path().join("qrouton.restart"), restart).unwrap();
    rig.send(|view| {
        view.update.running = "1.7.0".into();
        view.update.installed = "1.8.0".into();
        let name = |slug: &str, name: &str| v1::SessionRow {
            slug: slug.into(),
            name: name.into(),
            ..Default::default()
        };
        view.chrome.sessions = vec![
            name("first", "First things"),
            name("squid", "Feed the squid"),
            name("crab", "Walk the crab"),
            name("gone", "Long gone"),
        ];
        // Only what a test says is running, and never the answer of a daemon that is not there.
        view.rpc = None;
    });
    cx.run_until_parked();
    (rig, cx)
}

/// A real qrouton would restart the daemon of whoever runs these tests, so none may
/// press the key until the window has shown whose launcher it runs.
fn prove_stand_in(rig: &Rig, cx: &mut VisualTestContext) {
    std::fs::write(rig.dir.path().join("qrouton.hosts"), "only-the-stand-in\n").unwrap();
    rig.root
        .read_with(cx, |w, _| w.commands.machines.list(None));
    rig.until(cx, "the stand-in to answer", |rig, cx| {
        rig.root.read_with(cx, |w, _| {
            w.commands.machines.news.borrow().hosts == ["only-the-stand-in"]
        })
    });
}

fn found(rig: &Rig, cx: &mut VisualTestContext, sessions: Vec<v1::RunningSession>) {
    rig.root.update(cx, |w, cx| {
        w.found_running(w.offer.round, Some(sessions));
        cx.notify();
    });
}

fn open(rig: &Rig, cx: &mut VisualTestContext) {
    click(cx, "restart");
    found(rig, cx, vec![session("first", 1, 1, "working")]);
    assert!(shown(cx, "restart-panel"));
}

fn tab_to(cx: &mut VisualTestContext, name: &str) {
    let found = (0..60).any(|_| {
        press(cx, "tab");
        focused(cx) == name
    });
    assert!(found, "Tab never reaches {name}");
}

fn runs(rig: &Rig) -> usize {
    rig.read("restarts").lines().count()
}

fn panel_open(rig: &Rig, cx: &mut VisualTestContext) -> bool {
    rig.root
        .read_with(cx, |w, _| matches!(w.popup, Some(Popup::Restart)))
}

// Catches a key with nothing to finish, one that a newer release hides, and one offered
// for another machine, whose qrouton this window cannot run.
#[gpui::test]
fn the_key_shows_for_a_waiting_build_and_comes_before_a_release(cx: &mut TestAppContext) {
    for host in [None, Some("studio")] {
        let (rig, cx) = rig(host, "", "", cx);
        for (installed, problem, release) in [
            ("", "", false),
            ("", "", true),
            ("1.8.0", "", false),
            ("1.8.0", "", true),
            ("", "exec format error", true),
        ] {
            rig.send(|view| {
                view.update = v1::UpdateState {
                    running: "1.7.0".into(),
                    installed: installed.into(),
                    problem: problem.into(),
                    release: release.then(|| v1::Release {
                        version: "1.9.0".into(),
                        url: "https://example.com".into(),
                        ..Default::default()
                    }),
                    ..Default::default()
                }
            });
            cx.run_until_parked();
            let here = host.is_none();
            let waits = here && !(installed.is_empty() && problem.is_empty());
            assert_eq!(shown(cx, "restart"), waits, "{installed} {problem}");
            assert_eq!(shown(cx, "update"), here && release && !waits);
            assert!(!shown(cx, "restart-panel"));
        }
    }
}

// Catches Enter stopping every agent, from the panel's first focus or on the key itself.
#[gpui::test]
fn later_has_the_focus_and_enter_never_restarts(cx: &mut TestAppContext) {
    let (rig, cx) = waiting(DONE, "", cx);
    open(&rig, cx);
    assert_eq!(focused(cx), words::LATER);
    press(cx, "enter");
    assert!(!panel_open(&rig, cx));

    open(&rig, cx);
    tab_to(cx, words::NOW);
    press(cx, "enter");
    assert!(!panel_open(&rig, cx));
    // Opened from the keyboard, the first thing in the panel is not what has the focus.
    press(cx, "f6");
    tab_to(cx, words::KEY);
    press(cx, "enter");
    cx.run_until_parked();
    assert_eq!(focused(cx), words::LATER);
    press(cx, "escape");
    assert_eq!(focused(cx), words::KEY);
    assert_eq!((runs(&rig), rig.step(cx)), (0, None));
}

// Catches a press that acts before the user could read what it stops.
#[gpui::test]
fn nothing_restarts_until_the_panel_says_what_would_stop(cx: &mut TestAppContext) {
    let (rig, cx) = waiting(HOLD, "", cx);
    click(cx, "restart");
    assert!(tree(cx).contains(words::CHECKING));
    click(cx, "restart-now");
    assert!(panel_open(&rig, cx) && !rig.root.read_with(cx, |w, _| w.restarting()));
    rig.root.update(cx, |w, cx| {
        w.found_running(w.offer.round, None);
        cx.notify();
    });
    assert!(tree(cx).contains(words::UNCHECKED));
    click(cx, "restart-now");
    rig.until(cx, "the restart", |rig, _| runs(rig) == 1);
    rig.write("go");
}

// Catches rows in the wrong order, a part of one left out, rows that stay as they were
// when the panel opened, and a list or a line with nothing in it.
#[gpui::test]
fn the_panel_lists_what_is_running_and_stays_current(cx: &mut TestAppContext) {
    let (rig, cx) = waiting("", "", cx);
    open(&rig, cx);
    let mut asks = session("squid", 1, 0, "needs_you");
    asks.commands = vec!["make\nwatch".into()];
    let mut works = session("first", 2, 2, "waiting_agents");
    (works.shells, works.commands) = (1, vec!["go test".into()]);
    let mut shells = session("gone", 0, 0, "");
    shells.shells = 1;
    let turn = session("crab", 1, 0, "your_turn");
    found(&rig, cx, vec![shells, turn, asks, works]);
    let said = tree(cx);
    let rows = [
        ("First things", "2 agents, a shell, go test. Working"),
        ("Feed the squid", "1 agent, make watch. Needs you"),
        ("Walk the crab", "1 agent. Not working"),
        ("Long gone", "1 shell. No agent"),
    ];
    let tops = [
        "running-first",
        "running-squid",
        "running-crab",
        "running-gone",
    ]
    .map(|id| cx.debug_bounds(id).unwrap().top());
    assert!(tops.is_sorted());
    for (name, line) in rows {
        assert!(said.contains(name) && said.contains(line), "{name}: {line}");
    }
    for line in [
        "4 agents will be stopped. Their 3 sessions will reopen where they left off. Those that were working will wait for you to continue. What 2 of them are doing right now is cut off.",
        "4 shells and commands will close, and won’t come back.",
    ] {
        assert!(said.contains(line), "{line}");
    }

    found(&rig, cx, vec![session("squid", 1, 0, "your_turn")]);
    assert!(!shown(cx, "running-first") && !shown(cx, "restart-tabs"));
    assert!(shown(cx, "running-squid") && shown(cx, "restart-agents"));
    found(&rig, cx, Vec::new());
    assert!(!tree(cx).contains(words::RUNNING_NOW));
    assert!(!shown(cx, "restart-sessions") && !shown(cx, "restart-agents"));
    assert!(shown(cx, "restart-now"));

    let many = (0..12).map(|n| session(&format!("s{n}"), 1, 0, "idle"));
    let many: Vec<_> = many.collect();
    rig.send(|view| {
        let row = |s: &v1::RunningSession| v1::SessionRow {
            slug: s.slug.clone(),
            ..Default::default()
        };
        view.chrome.sessions = many.iter().map(row).collect();
    });
    cx.run_until_parked();
    found(&rig, cx, many);
    let list = |cx: &mut VisualTestContext| {
        tree(cx);
        let last = cx.debug_bounds("running-s11").unwrap();
        (cx.debug_bounds("restart-sessions").unwrap(), last)
    };
    let (area, last) = list(cx);
    assert!(last.top() > area.bottom(), "the list does not scroll");
    for _ in 0..3 {
        press(cx, "up");
        tree(cx);
    }
    cx.run_until_parked();
    let (area, last) = list(cx);
    assert!(
        last.bottom() <= area.bottom(),
        "{last:?} is out of {area:?}"
    );
}

// Catches a panel that asks once and then goes stale, or that asks for ever.
#[gpui::test]
fn an_open_panel_goes_on_asking_and_a_closed_one_stops(cx: &mut TestAppContext) {
    let (rig, cx) = waiting("", "", cx);
    rig.send(|view| view.rpc = Some(rig.rpc.clone()));
    cx.run_until_parked();
    click(cx, "restart");
    let answered = |rig: &Rig, cx: &mut VisualTestContext| {
        rig.until(cx, "an answer", |rig, cx| {
            rig.root.read_with(cx, |w, _| w.offer.unchecked)
        })
    };
    answered(&rig, cx);
    found(&rig, cx, Vec::new());
    cx.executor().advance_clock(REFRESH);
    answered(&rig, cx);
    let asks = |cx: &mut VisualTestContext| rig.root.update(cx, |w, cx| w.ask_running(cx));
    assert!(asks(cx));
    cx.executor().advance_clock(REFRESH * 3);
    let asking = |w: &Workbench| !w.offer.asking.as_ref().unwrap().is_ready();
    cx.run_until_parked();
    assert!(rig.root.read_with(cx, |w, _| asking(w)));
    press(cx, "escape");
    cx.executor().advance_clock(REFRESH);
    cx.run_until_parked();
    assert!(!rig.root.read_with(cx, |w, _| asking(w)) && !asks(cx));
}

// Catches a row that leads nowhere or leaves the panel over the session it opened.
#[gpui::test]
fn a_row_opens_its_session_and_closes_the_panel(cx: &mut TestAppContext) {
    let (rig, cx) = waiting("", "", cx);
    open(&rig, cx);
    found(&rig, cx, vec![session("squid", 1, 1, "working")]);
    click(cx, "running-squid");
    assert!(!panel_open(&rig, cx));
    cx.executor().advance_clock(REFRESH);
    assert!(rig.root.read_with(cx, |w, _| w.opening("squid")));
    assert_eq!(runs(&rig), 0);
}

// Catches a second restart from an impatient press, a window that goes before the next is
// up or does not go at all, one that opens elsewhere, and typing that reaches the agent.
#[gpui::test]
fn a_restart_runs_once_and_ends_in_one_new_window_on_the_same_session(cx: &mut TestAppContext) {
    let restart = format!(
        r#"{HOLD}
echo '{{"result":"restarted","build":"1.8.0","unopened":["squid: no such folder"]}}'"#
    );
    let (rig, cx) = waiting(&restart, HOLD_WINDOW, cx);
    open(&rig, cx);
    let key = cx.debug_bounds("restart-now").unwrap().center();
    for _ in 0..3 {
        cx.simulate_click(key, Default::default());
    }
    cx.run_until_parked();
    rig.root.update_in(cx, |w, window, cx| {
        w.run(Intent::RestartNow, window, cx);
        assert!(w.layer() == Layer::Restarting);
        assert!(w.input_target().is_none());
    });
    rig.until(cx, "the restart", |rig, _| runs(rig) > 0);
    assert!(shown(cx, "restart-card") && !shown(cx, "restart-panel"));
    assert!(tree(cx).contains("Starting 1.8. Your sessions reopen by themselves."));
    for key in ["escape", "enter", "tab", "x"] {
        press(cx, key);
    }
    assert!(shown(cx, "restart-card"));

    // The daemon goes, and its successor knows nothing of an update.
    rig.send(|view| {
        view.epoch += 1;
        view.instance = "successor".into();
        view.update = Default::default();
        view.chrome.slug = String::new();
    });
    cx.run_until_parked();
    assert!(shown(cx, "restart-card"));
    assert_eq!((runs(&rig), rig.read("opened")), (1, String::new()));
    assert_eq!(rig.read("restarts"), "possess restart --force --json\n");

    rig.write("go");
    rig.until(cx, "the new window", |rig, _| {
        !rig.read("opened").is_empty()
    });
    assert_eq!(
        rig.read("opened"),
        "--desktop gpui --session=first --notice=“Feed the squid” did not reopen: no such folder\n"
    );
    let windows = cx.windows().len();
    cx.executor().advance_clock(REFRESH * 5);
    cx.run_until_parked();
    assert_eq!(cx.windows().len(), windows, "it went too soon");
    rig.write("ready");
    rig.reaches(cx, |step| *step == Step::Opened);
    cx.executor().advance_clock(REFRESH);
    cx.run_until_parked();
    assert_eq!(cx.windows().len(), windows - 1);
    assert_eq!((runs(&rig), rig.read("opened").lines().count()), (1, 1));
}

// Catches the old install's window opened over the new daemon, or none of the notice
// and session passed on to the right one.
#[gpui::test]
fn the_new_window_comes_from_the_program_that_took_over(cx: &mut TestAppContext) {
    let (rig, cx) = waiting(DONE, "", cx);
    let other = tempfile::tempdir().unwrap();
    let program = scripted(other.path(), r#"echo "$*" >> "$0.opened""#);
    let report = serde_json::json!({
        "result": "restarted", "program": program, "unopened": ["first: gone"],
    });
    let script = format!("echo '{report}'");
    std::fs::write(rig.dir.path().join("qrouton.restart"), script).unwrap();
    open(&rig, cx);
    click(cx, "restart-now");
    rig.reaches(cx, |step| *step == Step::Opened);
    assert_eq!(
        std::fs::read_to_string(other.path().join("qrouton.opened")).unwrap(),
        "--desktop gpui --session= --notice=“First things” did not reopen: gone\n"
    );
    assert_eq!(rig.read("opened"), "");
}

// Catches a failure that costs the window, goes unexplained, says that nothing was
// stopped when nobody knows, or is told again once the update is done, and a Try again
// that stops agents without listing them, or goes by the list from before.
#[gpui::test]
fn a_restart_that_did_not_happen_says_why_and_changes_nothing(cx: &mut TestAppContext) {
    let safe = "qrouton is still running 1.7, and nothing was stopped.";
    for (result, title, detail, reason) in [
        (
            r#"echo '{"result":"unusable","reason":"exec format error"}'; exit 1"#,
            "1.8 didn’t start",
            safe,
            "exec format error",
        ),
        (
            r#"echo '{"result":"refused","reason":"systemd runs this daemon"}'; exit 1"#,
            words::NOT_RESTARTED,
            safe,
            "systemd runs this daemon",
        ),
        (
            "echo 'the socket closed' >&2; exit 1",
            words::UNSURE,
            words::UNSURE_DETAIL,
            "the socket closed",
        ),
    ] {
        let (rig, cx) = waiting(result, "", cx);
        let kept = |cx: &mut VisualTestContext| {
            rig.root.read_with(cx, |w, _| {
                let target = w.view.current().unwrap().target.clone();
                (w.view.chrome.slug.clone(), w.view.epoch, target)
            })
        };
        let before = kept(cx);
        open(&rig, cx);
        click(cx, "restart-now");
        rig.until(cx, "the reason", |rig, cx| panel_open(rig, cx));
        let said = tree(cx);
        for words in [title, detail, reason] {
            assert!(said.contains(words), "{words}");
        }
        assert_eq!(said.contains(safe), detail == safe);
        assert!(!shown(cx, "restart-card"));
        assert_eq!(focused(cx), strings::CLOSE);
        assert_eq!((kept(cx), rig.read("opened")), (before, String::new()));
        click(cx, "restart-again");
        // The answer to a question from before the restart.
        rig.root.update(cx, |w, cx| {
            w.found_running(w.offer.round - 1, Some(Vec::new()));
            cx.notify();
        });
        let said = tree(cx);
        assert!(said.contains(words::QUESTION) && said.contains(words::CHECKING));
        assert!(!shown(cx, "running-first"));
        click(cx, "restart-now");
        assert!(panel_open(&rig, cx) && !rig.root.read_with(cx, |w, _| w.restarting()));
        assert_eq!((focused(cx).as_str(), runs(&rig)), (words::LATER, 1));
        found(&rig, cx, vec![session("squid", 1, 1, "working")]);
        assert!(shown(cx, "running-squid"));
        click(cx, "restart-now");
        rig.until(cx, "another try", |rig, cx| {
            runs(rig) == 2 && panel_open(rig, cx)
        });
        press(cx, "enter");
        assert!(!panel_open(&rig, cx));
        // Another window finishes the update later.
        rig.send(|view| {
            view.epoch += 1;
            view.instance = "successor".into();
        });
        cx.run_until_parked();
        assert_eq!(rig.root.read_with(cx, |w, _| w.warning.clone()), None);
        click(cx, "restart");
        assert!(tree(cx).contains(words::QUESTION));
    }
}

// Catches a restart that worked reported as one that stopped nothing, and an outcome
// that is never said because it came before or after this window had a daemon again.
#[gpui::test]
fn what_went_wrong_while_no_panel_could_say_it_is_still_said(cx: &mut TestAppContext) {
    let gone = "echo 'the socket closed' >&2; exit 1";
    let refused = r#"echo '{"result":"refused","reason":"a session is starting"}'; exit 1"#;
    let unsure = format!(
        "{}. {} the socket closed",
        words::UNSURE,
        words::UNSURE_DETAIL
    );
    let no_window = words::no_window("no display");
    let kept = format!("{}. a session is starting", words::NOT_RESTARTED);
    for (result, daemon, back_first, said) in [
        (DONE, "successor", true, &no_window),
        (DONE, "successor", false, &no_window),
        (gone, "successor", true, &unsure),
        (gone, "successor", false, &unsure),
        (refused, "daemon", false, &kept),
    ] {
        let opens = "echo 'no display' >&2; exit 1";
        let (rig, cx) = waiting(&format!("{HOLD}\n{result}"), opens, cx);
        open(&rig, cx);
        click(cx, "restart-now");
        rig.until(cx, "the restart", |rig, _| runs(rig) == 1);
        rig.send(|view| view.status = State::Error("gone".into()));
        cx.run_until_parked();
        let back = |cx: &mut VisualTestContext| {
            rig.send(|view| {
                view.epoch += 1;
                view.instance = daemon.into();
                view.status = State::Connected;
                if daemon == "successor" {
                    view.update = Default::default();
                }
            });
            cx.run_until_parked();
        };
        if back_first {
            back(cx);
        }
        rig.write("go");
        rig.until(cx, "its end", |rig, cx| {
            !rig.root.read_with(cx, |w, _| w.restarting())
        });
        if !back_first {
            back(cx);
        }
        assert!(!panel_open(&rig, cx));
        let warning = rig.root.read_with(cx, |w, _| w.warning.clone());
        assert_eq!(warning.as_ref(), Some(said));
    }
}

// Catches a setting typed while qrouton restarts going with the window that it closes.
#[gpui::test]
fn settings_edited_during_a_restart_keep_the_window(cx: &mut TestAppContext) {
    let (rig, cx) = waiting(&format!("{HOLD}\n{DONE}"), "", cx);
    let (settings, mut own) = rig.settings(cx);
    settings.update(&mut own, |settings, cx| settings.clean_for_test(cx));
    open(&rig, cx);
    click(cx, "restart-now");
    rig.until(cx, "the restart", |rig, _| runs(rig) == 1);
    settings.update(&mut own, |settings, cx| settings.edit_for_test(cx));
    rig.write("go");
    rig.reaches(cx, |step| *step == Step::Opened);
    let windows = cx.windows().len();
    cx.executor().advance_clock(REFRESH);
    cx.run_until_parked();
    assert_eq!(cx.windows().len(), windows);
    assert!(tree(&mut own).contains(strings::DISCARD_SETTINGS));
}

// Catches a build known to be unfit offered as if it would start, and a Try again that
// stops agents the panel never listed.
#[gpui::test]
fn a_build_known_to_be_unfit_says_so_before_anything_is_tried(cx: &mut TestAppContext) {
    let (rig, cx) = waiting(HOLD, "", cx);
    rig.send(|view| view.update.problem = "exec format error".into());
    cx.run_until_parked();
    open(&rig, cx);
    let said = tree(cx);
    assert!(said.contains("1.8 didn’t start") && said.contains("exec format error"));
    assert_eq!(focused(cx), strings::CLOSE);
    let key = cx.debug_bounds("restart-again").unwrap().center();
    cx.simulate_click(key, Default::default());
    assert!(tree(cx).contains(words::QUESTION) && shown(cx, "running-first"));
    assert_eq!((focused(cx).as_str(), runs(&rig)), (words::LATER, 0));
    let twice = gpui::ClickEvent::Mouse(gpui::MouseClickEvent {
        down: gpui::MouseDownEvent {
            position: key,
            click_count: 2,
            ..Default::default()
        },
        up: gpui::MouseUpEvent {
            position: key,
            click_count: 2,
            ..Default::default()
        },
    });
    if let gpui::ClickEvent::Mouse(click) = twice {
        assert!(cx.debug_bounds("restart-now").unwrap().contains(&key));
        cx.simulate_event(click.down);
        cx.simulate_event(click.up);
    }
    cx.run_until_parked();
    assert!(panel_open(&rig, cx) && !rig.root.read_with(cx, |w, _| w.restarting()));
    click(cx, "restart-now");
    rig.until(cx, "the restart", |rig, _| runs(rig) == 1);
}

// Catches a restart that throws away an answer, a setting or a half-made session.
#[gpui::test]
fn what_is_unsaved_is_asked_about_before_anything_stops(cx: &mut TestAppContext) {
    let (rig, cx) = waiting(&format!("{HOLD}\n{DONE}"), "", cx);
    draft(&rig, cx, "one");
    open(&rig, cx);
    click(cx, "restart-now");
    let said = tree(cx);
    assert!(said.contains(strings::DISCARD_ANSWERS) && said.contains(strings::DISCARD_RESTART));
    assert!(!shown(cx, "restart-card"));
    press(cx, "enter");
    assert!(!shown(cx, "discard"));
    assert_eq!((runs(&rig), rig.step(cx)), (0, None));
    assert_eq!(rig.root.read_with(cx, |w, _| w.answers.len()), 1);

    let (settings, mut own) = rig.settings(cx);
    settings.update(&mut own, |settings, cx| settings.edit_for_test(cx));
    open(&rig, cx);
    click(cx, "restart-now");
    assert!(tree(&mut own).contains(strings::DISCARD_SETTINGS));
    assert_eq!((runs(&rig), rig.step(cx)), (0, None));
    settings.update(&mut own, |settings, cx| settings.clean_for_test(cx));
    own.update(|window, _| window.remove_window());

    open(&rig, cx);
    click(cx, "restart-now");
    click(cx, "discard");
    rig.until(cx, "the restart", |rig, _| runs(rig) == 1);
    assert!(shown(cx, "restart-card"));
    rig.send(|view| view.rpc = Some(rig.rpc.clone()));
    cx.run_until_parked();
    rig.root
        .update(cx, |w, cx| w.new_session(String::new(), cx));
    assert!(
        rig.root
            .read_with(cx, |w, _| w.layer() == Layer::Restarting)
    );
}

// Catches a half-made session stopped by a restart nobody warned about.
#[gpui::test]
fn a_new_session_form_stops_a_restart(cx: &mut TestAppContext) {
    let (rig, cx) = waiting(DONE, "", cx);
    rig.send(|view| view.rpc = Some(rig.rpc.clone()));
    cx.run_until_parked();
    rig.root.update(cx, |w, cx| {
        w.found_running(w.offer.round, Some(Vec::new()));
        w.new_session(String::new(), cx);
    });
    rig.root
        .update_in(cx, |w, window, cx| w.restart(window, cx));
    let warning = rig.root.read_with(cx, |w, _| w.warning.clone());
    assert_eq!(warning.as_deref(), Some(strings::machines::FINISH_SESSION));
    assert_eq!((runs(&rig), rig.step(cx)), (0, None));
}

// Catches a menu that offers a restart with none waiting, or that restarts outright.
#[gpui::test]
fn the_main_menu_leads_to_the_panel_only_while_a_restart_waits(cx: &mut TestAppContext) {
    let (rig, cx) = waiting(DONE, "", cx);
    let menu = |rig: &Rig, cx: &mut VisualTestContext| {
        rig.root
            .update_in(cx, |w, window, cx| w.run(Intent::AppMenu, window, cx));
        cx.run_until_parked();
    };
    menu(&rig, cx);
    click(cx, "restart-menu");
    assert!(panel_open(&rig, cx));
    assert_eq!((focused(cx).as_str(), runs(&rig)), (words::LATER, 0));
    rig.send(|view| view.update.installed.clear());
    cx.run_until_parked();
    assert!(!panel_open(&rig, cx));
    menu(&rig, cx);
    assert!(shown(cx, "quit") && !shown(cx, "restart-menu"));
}
