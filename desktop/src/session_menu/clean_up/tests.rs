use super::*;
use crate::{
    pane::{Drawn, Stamp},
    session::{self, Mode, View},
};
use gpui::{Entity, TestAppContext, VisualTestContext};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};
use tokio::{runtime::Runtime, sync::watch};

fn repo(name: &str, total: i32, paths: &[&str]) -> v1::UncommittedRepository {
    v1::UncommittedRepository {
        name: name.into(),
        total,
        files: paths
            .iter()
            .map(|path| v1::UncommittedFile {
                path: (*path).into(),
                state: "changed".into(),
            })
            .collect(),
    }
}

fn found(state: &str, changes: Vec<v1::UncommittedRepository>, unchecked: &[&str]) -> Found {
    Found {
        repositories: changes.iter().map(|repo| repo.name.clone()).collect(),
        changes,
        unchecked: unchecked.iter().map(|name| (*name).into()).collect(),
        state: state.into(),
    }
}

/// What an older daemon says.
fn names(names: &[&str]) -> Found {
    Found {
        repositories: names.iter().map(|name| (*name).into()).collect(),
        ..Default::default()
    }
}

struct Daemon {
    now: Check,
    live: bool,
    calls: Mutex<Vec<String>>,
}

impl Cleaner for Daemon {
    async fn uncommitted(&self, _: String) -> Check {
        self.calls.lock().unwrap().push("check".into());
        self.now.clone()
    }
    async fn cleanup(&self, request: v1::SessionServiceCleanupRequest) -> Result<(), Status> {
        let sent = format!("delete state={} {}", request.state, request.unchecked);
        self.calls.lock().unwrap().push(sent);
        Ok(())
    }
    fn active(&self) -> bool {
        self.live
    }
}

// Catches a delete sent without the state that was shown, an older daemon left to delete files
// it names only when asked again, and files listed after a failed check going unseen.
#[test]
fn a_delete_carries_what_was_shown_or_is_checked_here_first() {
    let files = || vec![repo("harbour/api", 1, &["a.go"])];
    let failed = || Err::<Found, _>("offline".to_owned());
    let runtime = Runtime::new().unwrap();
    for (what, shown, now, live, calls) in [
        (
            "a list",
            Ok(found("s1", files(), &[])),
            failed(),
            true,
            &["delete state=s1 false"][..],
        ),
        (
            "an empty list",
            Ok(found("s0", vec![], &[])),
            failed(),
            true,
            &["delete state=s0 false"],
        ),
        (
            "an older daemon, the same names",
            Ok(names(&["a"])),
            Ok(names(&["a"])),
            true,
            &["check", "delete state= false"],
        ),
        (
            "an older daemon, more names",
            Ok(names(&[])),
            Ok(names(&["a"])),
            true,
            &["check"],
        ),
        (
            "an older daemon that then fails",
            Ok(names(&["a"])),
            failed(),
            true,
            &["check"],
        ),
        (
            "an older daemon since replaced",
            Ok(names(&["harbour/api"])),
            Ok(found("s1", files(), &[])),
            true,
            &["check"],
        ),
        (
            "a failed check, twice",
            failed(),
            failed(),
            true,
            &["check", "delete state= true"],
        ),
        (
            "a failed check, then names",
            failed(),
            Ok(found("s2", vec![], &["a"])),
            true,
            &["check", "delete state= true"],
        ),
        (
            "a failed check, then files",
            failed(),
            Ok(found("s1", files(), &[])),
            true,
            &["check"],
        ),
        (
            "a replaced connection",
            Ok(found("s1", files(), &[])),
            failed(),
            false,
            &[],
        ),
    ] {
        let daemon = Daemon {
            now,
            live,
            calls: Default::default(),
        };
        let sent = runtime.block_on(clean(&daemon, "first".into(), shown));
        assert_eq!(*daemon.calls.lock().unwrap(), calls, "{what}");
        let deleted = calls.last().is_some_and(|call| call.starts_with("delete"));
        match sent {
            Ok(()) => assert!(deleted, "{what}"),
            Err(error) => assert!(!deleted && error.code() == Code::Aborted, "{what}: {error}"),
        }
    }
}

struct Bench<'a> {
    _runtime: Runtime,
    sender: watch::Sender<Arc<View>>,
    root: Entity<Workbench>,
    cx: &'a mut VisualTestContext,
}

impl<'a> Bench<'a> {
    /// A window on a session, asking whether to clean it up.
    fn new(cx: &'a mut TestAppContext) -> Self {
        let runtime = Runtime::new().unwrap();
        let (commands, _, _task) = session::channels(PathBuf::new().into(), Mode::Fixture);
        let mut view = View {
            status: State::Connected,
            rpc: Some(Rpc::unreachable(&runtime)),
            ..Default::default()
        };
        view.chrome.slug = "first".into();
        view.chrome.sessions.push(v1::SessionRow {
            slug: "first".into(),
            name: "Settle rounding".into(),
            ..Default::default()
        });
        let (sender, updates) = watch::channel(Arc::new(view));
        let (root, cx) =
            cx.add_window_view(|window, cx| Workbench::new(commands, updates, window, cx));
        cx.simulate_accessibility_activation();
        root.update_in(cx, |w, window, cx| {
            let mut request = Request::new("first".into(), Operation::Clean);
            request.clean.name = "Settle rounding".into();
            request.clean.rpc = w.view.rpc.clone();
            w.confirm_session(request, window, cx);
        });
        Self {
            _runtime: runtime,
            sender,
            root,
            cx,
        }
    }

    fn request(&mut self, change: impl FnOnce(&mut Request)) {
        self.root.update(self.cx, |w, cx| {
            change(w.clean_request().unwrap());
            cx.notify();
        });
    }

    /// Answers the check that is running.
    fn finds(&mut self, found: Found) {
        self.request(|request| {
            assert!(request.check.is_none() && !request.ready());
            request.check = Some(Ok(found));
            request.clean.turn(Stage::Asking);
        });
    }

    /// Presses the first key, without the call that it would make.
    fn cleaning(&mut self) {
        self.request(|request| {
            request.clean.turn(Stage::Cleaning);
            request.clean.tried = true;
        });
    }

    fn ends(&mut self, result: Result<(), Status>, active: bool) {
        self.root
            .update(self.cx, |w, cx| w.cleaned_up(result, active, cx));
    }

    fn view(&mut self, change: impl FnOnce(&mut View)) {
        self.sender.send_modify(|view| change(Arc::make_mut(view)));
        self.cx.run_until_parked();
    }

    fn look(&mut self) -> String {
        self.cx.run_until_parked();
        self.cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            window.debug_a11y_tree_json().unwrap()
        })
    }

    fn shown(&mut self) -> bool {
        self.root.read_with(self.cx, |w, _| w.confirm.is_some())
    }

    fn keep_has_focus(&mut self) -> bool {
        self.root.update_in(self.cx, |w, window, _| {
            w.confirm.as_ref().unwrap().keep.is_focused(window)
        })
    }

    fn enter(&mut self) {
        self.cx.simulate_keystrokes("enter");
        self.cx.simulate_event(gpui::KeyUpEvent {
            keystroke: gpui::Keystroke::parse("enter").unwrap(),
        });
    }

    fn click(&mut self, id: &'static str) {
        self.look();
        let at = self.cx.debug_bounds(id).unwrap().center();
        self.cx.simulate_click(at, Default::default());
    }

    fn deletes(&mut self) -> usize {
        self.root.read_with(self.cx, |w, _| w.asked.len())
    }
}

// Catches the dialog going when its session does, a failure with nowhere to show, keys that
// work during a clean up, and a Try again that deletes.
#[gpui::test]
fn a_failure_shows_after_the_window_has_moved_to_the_dashboard(cx: &mut TestAppContext) {
    let mut bench = Bench::new(cx);
    bench.finds(found("s1", vec![repo("harbour/api", 1, &["a.go"])], &[]));
    bench.cleaning();
    assert!(bench.look().contains(words::CLEANING));
    bench.click("keep");
    bench.click("apply-session");
    bench.enter();
    bench.cx.simulate_keystrokes("escape");
    assert!(bench.shown() && bench.deletes() == 0);

    bench.view(|view| {
        view.chrome.slug.clear();
        view.selection += 1;
    });
    assert!(bench.shown());
    bench.ends(Err(Status::unknown("permission denied")), true);
    let shown = bench.look();
    for text in [
        "Couldn’t clean up Settle rounding",
        "permission denied",
        strings::TRY_AGAIN,
        "Keep it",
    ] {
        assert!(shown.contains(text), "{text}");
    }
    assert!(bench.keep_has_focus());

    bench.root.update(bench.cx, |w, cx| w.press_clean_up(cx));
    bench.request(|request| {
        assert!(matches!(request.clean.stage, Stage::Asking) && request.check.is_none())
    });
    assert_eq!(bench.deletes(), 0);

    // The session can leave the list before its folder fails to go.
    bench.finds(found("s1", vec![], &[]));
    bench.cleaning();
    bench.view(|view| view.chrome.sessions.clear());
    bench.ends(Err(Status::unknown("folder in use")), true);
    let shown = bench.look();
    assert!(shown.contains("folder in use") && shown.contains("Couldn’t clean up Settle rounding"));
    assert!(!shown.contains(strings::TRY_AGAIN));
    assert!(bench.keep_has_focus());
    bench.enter();
    assert!(!bench.shown());
}

// Catches a refusal that hides the new files, or a press aimed at the old list that deletes them.
#[gpui::test]
fn a_refusal_shows_the_new_files_and_needs_a_new_press(cx: &mut TestAppContext) {
    let mut bench = Bench::new(cx);
    bench.finds(found("s1", vec![repo("harbour/api", 1, &["a.go"])], &[]));
    let old = bench.root.read_with(bench.cx, |w, _| Drawn {
        stamp: Stamp::new(&w.view),
        editor: None,
        dialog: w.confirm.as_ref().map(|d| (d.keep.clone(), d.version())),
    });
    bench.cleaning();
    bench.ends(Err(Status::aborted("The uncommitted files changed.")), true);
    // Stopping the agent moves the window, maybe only after the refusal arrives.
    bench.view(|view| {
        view.chrome.slug.clear();
        view.selection += 1;
    });
    bench.request(|request| request.clean.turn(Stage::Asking));
    let shown = bench.look();
    assert!(shown.contains("The uncommitted files changed."));
    assert!(!shown.contains("changed a.go"));

    let new = vec![repo("harbour/api", 2, &["a.go", "b.go"])];
    bench.request(|request| {
        request.check = Some(Ok(found("s2", new, &[])));
        request.clean.turn(Stage::Asking);
    });
    let shown = bench.look();
    assert!(shown.contains("changed b.go") && shown.contains("2 uncommitted files will be lost"));
    assert!(bench.keep_has_focus());
    let stamp = bench.root.read_with(bench.cx, |w, _| Stamp::new(&w.view));
    let old = Drawn { stamp, ..old };
    let pressed = bench.root.update_in(bench.cx, |w, window, cx| {
        w.press(Layer::Confirm, &old, Intent::Confirm, false, window, cx)
    });
    assert!(!pressed && bench.deletes() == 0);

    let at = bench.cx.debug_bounds("apply-session").unwrap().center();
    for click_count in [2, 1] {
        assert_eq!(bench.deletes(), 0);
        bench.cx.simulate_event(gpui::MouseDownEvent {
            position: at,
            click_count,
            ..Default::default()
        });
        bench.cx.simulate_event(gpui::MouseUpEvent {
            position: at,
            click_count,
            ..Default::default()
        });
    }
    assert_eq!(bench.deletes(), 1);
}

// Catches a dropped connection read as a failure while the daemon still works, and a dialog
// that never learns how it ended.
#[gpui::test]
fn a_lost_connection_waits_to_see_whether_the_session_went(cx: &mut TestAppContext) {
    let mut bench = Bench::new(cx);
    let other = Runtime::new().unwrap();
    for gone in [true, false] {
        if !bench.shown() {
            bench.root.update_in(bench.cx, |w, window, cx| {
                let mut request = Request::new("first".into(), Operation::Clean);
                request.clean.rpc = w.view.rpc.clone();
                w.confirm_session(request, window, cx);
            });
        }
        bench.finds(found("s1", vec![], &[]));
        bench.cleaning();
        bench.ends(Err(Status::unavailable("closed")), false);
        assert!(bench.look().contains(words::LOST));
        bench.view(|view| view.status = State::Connecting);
        assert!(bench.shown());
        bench.view(|view| {
            view.status = State::Connected;
            view.epoch += 1;
            view.rpc = Some(Rpc::unreachable(&other));
            if gone {
                view.chrome.sessions.clear();
            }
        });
        assert_eq!(bench.shown(), !gone);
        if gone {
            bench.view(|view| {
                view.chrome.sessions.push(v1::SessionRow {
                    slug: "first".into(),
                    ..Default::default()
                })
            });
        }
    }
    let shown = bench.look();
    assert!(shown.contains(words::UNHEARD) && shown.contains(strings::TRY_AGAIN));
    bench.view(|view| view.chrome.sessions.clear());
    assert!(!bench.shown());
}

// Catches files left out without a count, a fold that Enter reads as Keep it, and a name that
// hides part of itself.
#[gpui::test]
fn long_lists_fold_and_every_name_can_be_read(cx: &mut TestAppContext) {
    let mut bench = Bench::new(cx);
    bench.finds(found(
        "s1",
        vec![
            repo("harbour/api", 1206, &["a.go", "two\nlines\u{202e}og.exe"]),
            repo("harbour/web", 1, &["b.ts"]),
        ],
        &["harbour/docs", "harbour/ops"],
    ));
    let shown = bench.look();
    assert!(shown.contains("1,207 uncommitted files will be lost"));
    assert!(shown.contains("Couldn’t check all of harbour/docs or harbour/ops"));
    assert!(shown.contains("1,206 files") && shown.contains("1 file\""));
    assert!(!shown.contains("changed a.go"));

    bench.click("files-harbour/api");
    let shown = bench.look();
    assert!(shown.contains("changed a.go") && shown.contains("and 1,204 more"));
    assert!(!shown.contains("changed b.ts"));
    let name: String = serde_json::to_string("two\\nlines\\u{202e}og.exe").unwrap();
    assert!(shown.contains(name.trim_matches('"')), "{shown}");

    bench.cx.simulate_keystrokes("tab");
    for _ in 0..8 {
        if bench.look().contains("changed b.ts") {
            break;
        }
        bench.enter();
        assert!(bench.shown() && bench.deletes() == 0);
        bench.cx.simulate_keystrokes("tab");
    }
    assert!(bench.look().contains("changed b.ts"));
}
