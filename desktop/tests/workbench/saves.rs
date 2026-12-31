//! Types into a document while another process rewrites its file.
use super::{Action, Mode, State, View, channels, text};
use gpui::VisualTestContext;
use qrouton_window::{session::Commands, window::Workbench};
use std::{
    env, fs,
    io::{BufRead, BufReader, Read, Seek, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};
use tokio::sync::watch;

const AGENT: &str = "QROUTON_GPUI_REWRITER";
const PATIENCE: Duration = Duration::from_secs(8);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Style {
    Rename,
    InPlace,
    /// Stops for longer than the daemon's poll, just inside the item being edited.
    HalfWritten,
    /// The same, with nothing written yet.
    Emptied,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Timing {
    Before,
    During,
    After,
}

#[cfg(target_os = "linux")]
fn swap(from: &Path, to: &Path) {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let c = |path: &Path| CString::new(path.as_os_str().as_bytes()).unwrap();
    let (from, to) = (c(from), c(to));
    let done = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            from.as_ptr(),
            libc::AT_FDCWD,
            to.as_ptr(),
            libc::RENAME_EXCHANGE,
        )
    };
    assert_eq!(done, 0, "{}", std::io::Error::last_os_error());
}

/// Edits the file from what it holds now, so a save it raced with is never undone.
fn rewrite(path: &Path, style: &str, from: &str, to: &str) {
    let edit = |text: &str| text.replacen(from, to, 1);
    match style {
        #[cfg(target_os = "linux")]
        "Rename" => {
            let staged = path.with_extension("agent");
            let mut expected = fs::read_to_string(path).unwrap();
            let mut next = edit(&expected);
            loop {
                fs::write(&staged, &next).unwrap();
                swap(&staged, path);
                let replaced = fs::read_to_string(&staged).unwrap();
                if replaced == expected {
                    break;
                }
                expected = next;
                next = edit(&replaced);
            }
            fs::remove_file(staged).unwrap();
        }
        #[cfg(not(target_os = "linux"))]
        "Rename" => {
            let staged = path.with_extension("agent");
            fs::write(&staged, edit(&fs::read_to_string(path).unwrap())).unwrap();
            fs::rename(staged, path).unwrap();
        }
        _ => {
            // Writing through one handle leaves a file renamed over this one alone.
            let mut file = fs::File::options()
                .read(true)
                .write(true)
                .open(path)
                .unwrap();
            let mut text = String::new();
            file.read_to_string(&mut text).unwrap();
            let next = edit(&text);
            let cut = match style {
                "HalfWritten" => next.find("Mine").unwrap() + 2,
                _ => 0,
            };
            file.set_len(0).unwrap();
            file.rewind().unwrap();
            file.write_all(&next.as_bytes()[..cut]).unwrap();
            if style != "InPlace" {
                std::thread::sleep(Duration::from_millis(1300));
            }
            file.write_all(&next.as_bytes()[cut..]).unwrap();
        }
    }
}

/// The agent. It runs in a process of its own, and does nothing in an ordinary run.
#[test]
fn an_agent_rewrites_what_it_is_told_to() {
    if env::var_os(AGENT).is_none() {
        return;
    }
    let mut out = fs::File::create(env::var_os(AGENT).unwrap()).unwrap();
    for line in std::io::stdin().lock().lines() {
        let line = line.unwrap();
        let [path, style, delay, from, to] = Vec::from_iter(line.split('\t'))[..] else {
            panic!("{line}");
        };
        let path = Path::new(path);
        std::thread::sleep(Duration::from_micros(delay.parse().unwrap()));
        let mut undone = 0;
        // The daemon replaces the file a moment after it checks it, and can undo an edit made between.
        loop {
            rewrite(path, style, from, to);
            std::thread::sleep(Duration::from_millis(40));
            if !fs::read_to_string(path).unwrap().contains(from) {
                break;
            }
            undone += 1;
        }
        writeln!(out, "{undone}").unwrap();
    }
}

struct Agent {
    child: Child,
    orders: ChildStdin,
    _quiet: BufReader<ChildStdout>,
    done: PathBuf,
    count: usize,
}

impl Agent {
    fn start(folder: &Path) -> Self {
        let done = folder.join("rewrites");
        let mut child = Command::new(env::current_exe().unwrap())
            .args(["--exact", "saves::an_agent_rewrites_what_it_is_told_to"])
            .env(AGENT, &done)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        Self {
            orders: child.stdin.take().unwrap(),
            _quiet: BufReader::new(child.stdout.take().unwrap()),
            child,
            done,
            count: 0,
        }
    }
    fn tell(&mut self, path: &Path, style: Style, delay: u64, from: &str, to: &str) {
        writeln!(
            self.orders,
            "{}\t{style:?}\t{delay}\t{from}\t{to}",
            path.display()
        )
        .unwrap();
        self.count += 1;
    }
    /// How often the daemon undid the last edit, once the agent has made it.
    fn undone(&self) -> Option<usize> {
        let log = fs::read_to_string(&self.done).unwrap_or_default();
        log.lines().nth(self.count - 1)?.parse().ok()
    }
}

impl Drop for Agent {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct Bench<'a> {
    cx: &'a mut VisualTestContext,
    commands: Commands,
    views: watch::Receiver<Arc<View>>,
    harbour: PathBuf,
    kind: &'static str,
    agent: Agent,
    terminal: String,
    case: String,
    seed: u64,
    cut: watch::Sender<()>,
}

/// Passes connections to the daemon until told to cut them all.
fn relay(path: &Path) -> (PathBuf, watch::Sender<()>) {
    use tokio::net::{UnixListener, UnixStream};
    let relay = path.with_extension("relay.grpc");
    let listener = UnixListener::bind(&relay).unwrap();
    let (cut, cuts) = watch::channel(());
    let daemon = path.to_owned();
    tokio::spawn(async move {
        while let Ok((mut client, _)) = listener.accept().await {
            let (daemon, mut cuts) = (daemon.clone(), cuts.clone());
            cuts.mark_unchanged();
            tokio::spawn(async move {
                let mut daemon = UnixStream::connect(daemon).await.unwrap();
                tokio::select! {
                    _ = tokio::io::copy_bidirectional(&mut client, &mut daemon) => (),
                    _ = cuts.changed() => (),
                }
            });
        }
    });
    (relay, cut)
}

impl Bench<'_> {
    fn pump(&mut self) {
        std::thread::sleep(Duration::from_micros(200));
        self.cx.run_until_parked();
    }
    fn wait(&mut self, what: &str, ready: impl Fn(&mut Self) -> bool) {
        let start = Instant::now();
        while !ready(self) {
            assert!(
                start.elapsed() < PATIENCE,
                "{}: no {what}\nin {:?}, {:?}, {:?}\n{}",
                self.case,
                self.view().chrome.slug,
                self.view().selected_tab(),
                text(&self.view()),
                self.view()
                    .documents
                    .values()
                    .map(|d| d.text.as_str())
                    .collect::<Vec<_>>()
                    .join("\n---\n")
            );
            self.pump();
            self.draw();
        }
    }
    fn view(&self) -> Arc<View> {
        self.views.borrow().clone()
    }
    fn draw(&mut self) {
        self.cx.update(|window, cx| window.draw(cx).clear(cx));
    }
    fn click(&mut self, id: &'static str) {
        self.wait(id, |b| {
            b.draw();
            b.cx.debug_bounds(id).is_some()
        });
        let at = self.cx.debug_bounds(id).unwrap().center();
        self.cx.simulate_click(at, Default::default());
    }
    fn random(&mut self, below: u64) -> u64 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 7;
        self.seed ^= self.seed << 17;
        self.seed % below
    }
    /// Types one more character of the note, a different one each time.
    fn letter(&mut self, note: &mut String) {
        let key = char::from(b'a' + (note.len() % 26) as u8);
        note.push(key);
        self.cx.simulate_keystrokes(&key.to_string());
    }
    /// Opens a new document at its first item, with the note open.
    fn open(&mut self, number: usize) -> PathBuf {
        self.open_with(number, "- [ ] Mine\n")
    }
    fn open_with(&mut self, number: usize, first: &str) -> PathBuf {
        let (folder, letter) = match self.kind {
            "todo" => ("todos", 'T'),
            "audit" => ("audits", 'A'),
            _ => ("specs", 'S'),
        };
        let source = format!("thoughts/shared/{folder}/{letter}{number}-saves.md");
        let path = self.harbour.join(&source);
        let item = |n: usize, name: &str| match self.kind {
            "todo" => format!("- [ ] {name}\n"),
            "audit" => format!("### F{n} — {name}\nImpact: high\nEvidence: It is so.\nTriage:\n\n"),
            _ => format!("### Q{n} — {name}\n\n- A. Yes\n\nAnswer:\n\n"),
        };
        let heading = match self.kind {
            "todo" => "Release",
            "audit" => "Duplicated behaviour or facts",
            _ => "Open questions",
        };
        let mine = if self.kind == "todo" {
            first.into()
        } else {
            item(1, "Mine")
        };
        let body = mine + &item(2, "Theirs") + &item(3, "Last");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, format!("# Saves\n\n## {heading}\n\n{body}")).unwrap();
        self.wait("document in the list", |b| {
            let chrome = &b.view().chrome;
            let listed = chrome.documents.iter().any(|d| d.path == source);
            listed || chrome.todo_documents.iter().any(|d| d.path == source)
        });
        let open = Action::OpenDocument(source.clone(), None);
        assert!(self.commands.send(&self.view(), open));
        self.wait("document", |b| b.shown(&source).is_some());
        self.pump();
        match self.kind {
            // A finished item is closed, below the title, the heading and two blank lines.
            "todo" if !first.starts_with("- [ ]") => self.click("review-line-4"),
            "todo" => (),
            "audit" => self.click("finding-0"),
            _ => self.click("chapter-0"),
        }
        self.click("review-note");
        path
    }
    fn shown(&self, source: &str) -> Option<String> {
        let view = self.view();
        let doc = view.documents.get(view.selected_tab()?)?;
        (doc.source == source).then(|| doc.text.clone())
    }
    fn decide(&mut self) {
        self.click(match self.kind {
            "todo" => "done",
            "audit" => "accept",
            _ => "answer-option",
        });
    }
    fn saved(&self, name: &str, note: &str) -> String {
        match self.kind {
            "todo" => format!("- [x] {name} — {note}\n"),
            "audit" => {
                format!("— {name}\nImpact: high\nEvidence: It is so.\nTriage: accept\n{note}\n")
            }
            _ => format!("— {name}\n\n- A. Yes\n\nAnswer: A\n{note}\n"),
        }
    }
    fn unheard(&mut self) {
        let view = self.view();
        assert!(matches!(view.status, State::Connected));
        assert_eq!(
            text(&view),
            self.terminal,
            "{}: the agent's terminal changed",
            self.case
        );
    }
    /// Rewrites the item beside the one being edited, and expects both changes and the whole note.
    fn beside(&mut self, number: usize, style: Style, timing: Timing) -> usize {
        self.case = format!("{} {style:?} {timing:?}", self.kind);
        let path = self.open(number);
        let source = format!(
            "thoughts/shared/{}",
            path.strip_prefix(self.harbour.join("thoughts/shared"))
                .unwrap()
                .display()
        );
        let mut note = String::new();
        self.letter(&mut note);
        let delay = self.random(6000);
        let agent = |b: &mut Self, delay| b.agent.tell(&path, style, delay, "Theirs", "Changed");
        let read = || fs::read_to_string(&path).unwrap();
        if timing == Timing::Before {
            agent(self, 0);
            let start = Instant::now();
            // Letters land before, while and after the new file reaches the window.
            while self.agent.undone().is_none()
                || !self.shown(&source).is_some_and(|t| t.contains("Changed"))
            {
                assert!(start.elapsed() < PATIENCE, "{}: not shown", self.case);
                self.letter(&mut note);
                for _ in 0..200 {
                    self.pump();
                }
            }
        }
        self.letter(&mut note);
        if timing == Timing::During {
            agent(self, delay);
        }
        let quick = self.random(3000);
        std::thread::sleep(Duration::from_micros(quick));
        self.decide();
        let mine = self.saved("Mine", &note);
        self.wait("saved note", |_| read().contains(&mine));
        if timing == Timing::After {
            agent(self, delay);
        }
        self.wait("agent", |b| b.agent.undone().is_some());
        self.wait("both changes", |b| {
            let text = read();
            text.contains(&mine)
                && text.contains("Changed")
                && b.shown(&source).is_some_and(|shown| shown == text)
        });
        self.unheard();
        self.agent.undone().unwrap()
    }
    /// Rewrites the item being edited, and expects the agent's text and a note that can be copied.
    fn same(&mut self, number: usize, style: Style, timing: Timing, removed: bool) {
        self.case = format!("{} {style:?} {timing:?} removed {removed}", self.kind);
        let path = self.open(number);
        let read = || fs::read_to_string(&path).unwrap();
        let before = read();
        let start = before.find("Theirs").unwrap();
        let cut = before[..start].rfind('\n').unwrap();
        let first = before[..cut].rfind("Mine").unwrap();
        let line = before[..first].rfind('\n').unwrap() + 1;
        let end = before[first..].find('\n').unwrap() + first;
        // Removing the heading or the bullet line takes the item with it.
        let (from, to) = if removed {
            (&before[line..end], "Gone")
        } else {
            ("Mine", "Another")
        };
        let mut note = String::new();
        self.letter(&mut note);
        if timing == Timing::Before {
            self.agent.tell(&path, style, 0, from, to);
            let id = self.view().selected_tab().unwrap().to_owned();
            let start = Instant::now();
            while !self.view().documents[&id].text.contains(to) {
                assert!(start.elapsed() < PATIENCE, "{}: not shown", self.case);
                self.letter(&mut note);
                for _ in 0..200 {
                    self.pump();
                }
            }
            self.letter(&mut note);
        } else {
            self.letter(&mut note);
            let delay = self.random(6000);
            self.agent.tell(&path, style, delay, from, to);
            self.decide();
        }
        self.wait("agent", |b| b.agent.undone().is_some());
        // Whatever the client still wants to send has had time to arrive.
        for _ in 0..1500 {
            self.pump();
        }
        let text = read();
        assert!(text.contains(to) && !text.contains(from), "{}", self.case);
        if timing == Timing::Before {
            assert_eq!(text, before.replacen(from, to, 1), "{}", self.case);
        }
        if !text.contains(&note) {
            self.click("copy-draft");
            let copied = self.cx.read_from_clipboard().unwrap().text().unwrap();
            assert!(copied.ends_with(&note), "{}: {copied:?}", self.case);
        }
        self.unheard();
    }
}

fn bench(
    cx: &mut gpui::TestAppContext,
    kind: &'static str,
    daemon: &str,
    run: impl FnOnce(&mut Bench),
) {
    // The client runs on its own threads, as in the app. Sharing one hides every race.
    cx.executor().allow_parking();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let path = PathBuf::from(env::var_os(format!("QROUTON_GPUI_{daemon}_{kind}")).unwrap());
    let harbour = path.parent().unwrap().join("harbour");
    let _guard = rt.enter();
    let (relay, cut) = relay(&path);
    let (commands, updates, task) = channels(relay.into(), Mode::Normal);
    let worker = rt.spawn(task);
    let (sent, views) = (commands.clone(), updates.clone());
    let (_root, cx) =
        cx.add_window_view(|window, cx| Workbench::new(commands, updates, window, cx));
    cx.simulate_resize(gpui::size(gpui::px(1440.), gpui::px(900.)));
    let seed = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos() as u64;
    let mut bench = Bench {
        cx,
        commands: sent,
        views,
        agent: Agent::start(path.parent().unwrap()),
        harbour,
        kind,
        terminal: String::new(),
        case: kind.into(),
        seed: seed | 1,
        cut,
    };
    bench.click("session-harbour");
    bench.wait("agent terminal", |b| text(&b.view()).contains("PASS"));
    bench.terminal = text(&bench.view());
    run(&mut bench);
    worker.abort();
}

fn beside(cx: &mut gpui::TestAppContext, kind: &'static str) {
    bench(cx, kind, "BESIDE", |bench| {
        let mut undone = 0;
        let mut number = 100;
        for (style, timing) in [
            (Style::Rename, Timing::Before),
            (Style::InPlace, Timing::Before),
            (Style::HalfWritten, Timing::Before),
            (Style::Emptied, Timing::Before),
            (Style::Rename, Timing::During),
            (Style::InPlace, Timing::During),
            (Style::Rename, Timing::During),
            (Style::InPlace, Timing::During),
            (Style::Rename, Timing::After),
            (Style::InPlace, Timing::After),
        ] {
            number += 1;
            let count = bench.beside(number, style, timing);
            assert!(timing == Timing::During || count == 0, "{}", bench.case);
            undone += count;
        }
        eprintln!("{kind}: the daemon undid {undone} edits made while it was saving");
    });
}

fn same(cx: &mut gpui::TestAppContext, kind: &'static str) {
    bench(cx, kind, "SAME", |bench| {
        let mut number = 200;
        for (style, timing, removed) in [
            (Style::Rename, Timing::Before, false),
            (Style::InPlace, Timing::Before, true),
            (Style::Rename, Timing::During, false),
            (Style::InPlace, Timing::During, true),
        ] {
            number += 1;
            bench.same(number, style, timing, removed);
        }
    });
}

// These catch a note cut short, an agent's edit saved over, and typing that reaches the agent.
#[gpui::test]
fn a_todo_note_and_an_agents_edit_both_reach_the_file(cx: &mut gpui::TestAppContext) {
    beside(cx, "todo");
}
#[gpui::test]
fn a_triage_note_and_an_agents_edit_both_reach_the_file(cx: &mut gpui::TestAppContext) {
    beside(cx, "audit");
}
#[gpui::test]
fn an_answer_and_an_agents_edit_both_reach_the_file(cx: &mut gpui::TestAppContext) {
    beside(cx, "spec");
}

// These catch a save over an item the agent changed or removed, and a note with no way to copy it.
#[gpui::test]
fn a_todo_the_agent_changed_keeps_its_text_and_the_note(cx: &mut gpui::TestAppContext) {
    same(cx, "todo");
}
#[gpui::test]
fn a_finding_the_agent_changed_keeps_its_text_and_the_note(cx: &mut gpui::TestAppContext) {
    same(cx, "audit");
}
#[gpui::test]
fn a_question_the_agent_changed_keeps_its_text_and_the_answer(cx: &mut gpui::TestAppContext) {
    same(cx, "spec");
}

// Catches a finished item that cannot be reopened, or loses its note on the way.
#[gpui::test]
fn a_reopened_todo_is_saved_as_open_and_keeps_its_note(cx: &mut gpui::TestAppContext) {
    bench(cx, "todo", "REOPEN", |bench| {
        let path = bench.open_with(301, "- [x] Mine — Kept\n");
        bench.click("open");
        bench.wait("reopened item", |_| {
            fs::read_to_string(&path)
                .unwrap()
                .contains("- [ ] Mine — Kept\n")
        });
        bench.wait("open choices", |b| {
            b.draw();
            b.cx.debug_bounds("done").is_some()
                && b.cx.debug_bounds("skipped").is_some()
                && b.cx.debug_bounds("open").is_none()
        });
        bench.unheard();
    });
}

// Catches a second window's save closing the note here, or being saved over.
#[gpui::test]
fn two_windows_answer_one_document_without_losing_either(cx: &mut gpui::TestAppContext) {
    use super::Desktop;
    use qrouton_window::session::Review;
    bench(cx, "todo", "WINDOWS", |bench| {
        let rt = tokio::runtime::Handle::current();
        let mut other = rt.block_on(Desktop::dashboard(
            "QROUTON_GPUI_WINDOWS_todo",
            Mode::Normal,
        ));
        rt.block_on(other.choose("harbour"));
        let mut answer = |path: &Path, from: &str, to: &str| {
            let name = path.file_name().unwrap().to_str().unwrap();
            let code = name.split('-').next().unwrap();
            let (view, id) = rt.block_on(other.review_document(code));
            let text = view.documents[&id].text.replacen(from, to, 1);
            let sent = other.commands.review(&view, &id, Review::Save(text));
            rt.block_on(sent).unwrap().unwrap();
        };
        for (number, from, to) in [
            (401, "[ ] Theirs", "[x] Theirs — other"),
            (402, "[ ] Mine", "[-] Mine — other"),
        ] {
            let path = bench.open(number);
            let mut note = String::new();
            bench.letter(&mut note);
            answer(&path, from, to);
            let source = format!("thoughts/shared/todos/T{number}-saves.md");
            bench.wait("other answer", |b| {
                b.shown(&source).is_some_and(|text| text.contains(to))
            });
            bench.letter(&mut note);
            let read = || fs::read_to_string(&path).unwrap();
            if number == 401 {
                bench.decide();
                bench.wait("both answers", |_| {
                    read().contains(to) && read().contains("- [x] Mine — ab\n")
                });
            } else {
                bench.click("copy-draft");
                let copied = bench.cx.read_from_clipboard().unwrap().text().unwrap();
                assert_eq!(copied, "open\nab");
                assert!(read().contains(to));
            }
        }
        bench.unheard();
        rt.block_on(other.shutdown());
    });
}

// Catches a note lost with the connection, and keys that reach the agent when it returns.
#[gpui::test]
fn a_note_outlives_a_dropped_connection(cx: &mut gpui::TestAppContext) {
    bench(cx, "todo", "DROPPED", |bench| {
        let path = bench.open(501);
        let mut note = String::new();
        bench.letter(&mut note);
        bench.letter(&mut note);
        bench.cut.send_replace(());
        bench.wait("dropped connection", |b| {
            !matches!(b.view().status, State::Connected)
        });
        bench.cx.simulate_keystrokes("x enter");
        bench.wait("connection", |b| {
            matches!(b.view().status, State::Connected)
                && b.shown("thoughts/shared/todos/T501-saves.md").is_some()
                && text(&b.view()).contains("PASS")
        });
        bench.cx.simulate_keystrokes("y enter");
        bench.click("review-note");
        bench.letter(&mut note);
        bench.decide();
        // A letter typed while the connection is down is kept if the note is still open.
        bench.wait("note", |_| {
            let text = fs::read_to_string(&path).unwrap();
            text.contains("- [x] Mine — abc\n") || text.contains("- [x] Mine — abxc\n")
        });
        bench.unheard();
    });
}
