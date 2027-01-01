use super::*;
use crate::assembly::tests::Bench;
use gpui::{TestAppContext, VisualTestContext};
use std::sync::{Arc, Mutex};
use tonic::Status;

/// How the daemon treats the next save.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Answer {
    Yes,
    Refuse,
    /// The connection goes before the answer, with the change saved or not.
    Lose {
        saved: bool,
    },
}

type Rival = Box<dyn FnOnce(&mut v1::SettingsView) + Send>;

/// Settings as a daemon keeps them. It compares whole lists and gives new stickers an ID.
#[derive(Clone)]
pub(super) struct Daemon {
    view: Arc<Mutex<v1::SettingsView>>,
    answer: Arc<Mutex<Answer>>,
    /// Every save it was asked for.
    asked: Arc<Mutex<Vec<v1::SettingsInput>>>,
    /// What another window saves after the next save, before its result is read back.
    rival: Arc<Mutex<Option<Rival>>>,
    gate: Arc<tokio::sync::Semaphore>,
}

impl Daemon {
    fn new(view: v1::SettingsView) -> Self {
        Self {
            view: Arc::new(Mutex::new(view)),
            answer: Arc::new(Mutex::new(Answer::Yes)),
            asked: Default::default(),
            rival: Default::default(),
            gate: Arc::new(tokio::sync::Semaphore::new(1)),
        }
    }
    fn view(&self) -> v1::SettingsView {
        self.view.lock().unwrap().clone()
    }
    /// Saves something from another window.
    fn elsewhere(&self, change: impl FnOnce(&mut v1::SettingsView)) {
        change(&mut self.view.lock().unwrap());
    }
    fn overtakes(&self, change: impl FnOnce(&mut v1::SettingsView) + Send + 'static) {
        *self.rival.lock().unwrap() = Some(Box::new(change));
    }
    fn answers(&self, answer: Answer) {
        *self.answer.lock().unwrap() = answer;
    }
    fn asked(&self) -> usize {
        self.asked.lock().unwrap().len()
    }
    /// Keeps every save waiting until the permit is dropped.
    fn hold(&self) -> tokio::sync::OwnedSemaphorePermit {
        self.gate.clone().try_acquire_owned().unwrap()
    }
    fn store(&self, input: v1::SettingsInput) {
        let mut view = self.view.lock().unwrap();
        view.orgs = input.orgs;
        view.root = input.root;
        view.editor = input.editor;
        view.launch = input.launch;
        view.chime = input.chime;
        view.stickers = input.stickers;
        for (index, sticker) in view.stickers.iter_mut().enumerate() {
            if sticker.id.is_empty() {
                sticker.id = format!("new-{index}-{}", self.asked());
            }
        }
        let input = input.thoughts.unwrap_or_default();
        let thoughts = view.thoughts.get_or_insert_default();
        thoughts.default_root = input.default_root;
        thoughts.roots = input.roots;
    }
}

impl save::Store for Daemon {
    async fn load(&self) -> Result<v1::SettingsView, Status> {
        Ok(self.view())
    }
    async fn save(
        &self,
        base: &v1::SettingsView,
        draft: &v1::SettingsInput,
    ) -> Result<(bool, v1::SettingsView), Status> {
        let _turn = self.gate.acquire().await.unwrap();
        self.asked.lock().unwrap().push(draft.clone());
        let merged = merge(input_from(&self.view()), input_from(base), draft.clone())?;
        let answer = std::mem::replace(&mut *self.answer.lock().unwrap(), Answer::Yes);
        match answer {
            Answer::Refuse => return Err(Status::invalid_argument("editor: no such program")),
            Answer::Lose { saved: false } => return Err(Status::unavailable("gone")),
            Answer::Lose { saved: true } => {
                self.store(merged);
                return Err(Status::unavailable("gone"));
            }
            Answer::Yes => self.store(merged),
        }
        if let Some(change) = self.rival.lock().unwrap().take() {
            self.elsewhere(change);
        }
        Ok((false, self.view()))
    }
}

struct Rig {
    bench: Bench,
    daemon: Daemon,
    settings: Entity<Settings>,
    own: VisualTestContext,
}

fn sticker(id: &str, label: &str, symbol: &str) -> v1::Sticker {
    v1::Sticker {
        id: id.into(),
        label: label.into(),
        symbol: symbol.into(),
        colour: ui::COLOURS[0].0.into(),
    }
}

fn shared(id: &str, path: &str) -> v1::ThoughtsRow {
    v1::ThoughtsRow {
        id: id.into(),
        path: path.into(),
        orgs: "harbour".into(),
        missing: false,
    }
}

fn saved() -> v1::SettingsView {
    let runner = |id: &str| v1::RunnerLegend {
        id: id.into(),
        label: id.into(),
        ..Default::default()
    };
    v1::SettingsView {
        orgs: vec!["harbour".into(), "orchard".into()],
        root: "~/qrouton".into(),
        editor: "zed {path}".into(),
        chime: true,
        stickers: vec![
            sticker("a", "Asked", ui::SYMBOLS[0].0),
            sticker("b", "Blocked", ui::SYMBOLS[1].0),
        ],
        thoughts: Some(v1::ThoughtsView {
            roots: vec![shared("team", "/team"), shared("home", "/home")],
            ..Default::default()
        }),
        runners: vec![runner("claude"), runner("codex")],
        supports_baseline: true,
        ..Default::default()
    }
}

/// Settings in its own window, on this page, with a daemon that answers.
fn rig(page: Page, cx: &mut TestAppContext) -> Rig {
    let (bench, main) = Bench::open(cx);
    bench.root.update_in(main, |w, window, cx| {
        w.open_settings(Some(page), window, cx)
    });
    main.run_until_parked();
    let handle = bench.root.read_with(main, |w, _| w.settings.unwrap());
    let settings = handle.root(main).unwrap();
    let mut own = VisualTestContext::from_window(handle.into(), main);
    let daemon = Daemon::new(saved());
    settings.update(&mut own, |s, cx| {
        s.store = Some(daemon.clone());
        s.loading = false;
        s.reload(cx);
    });
    let mut rig = Rig {
        bench,
        daemon,
        settings,
        own,
    };
    rig.draw();
    rig
}

impl Rig {
    fn draw(&mut self) {
        for _ in 0..3 {
            self.own.run_until_parked();
            if self.open() {
                self.own.update(|window, cx| window.draw(cx).clear(cx));
            }
        }
    }
    fn click(&mut self, id: &'static str) {
        let at = self.own.debug_bounds(id).expect(id).center();
        self.own.simulate_click(at, Default::default());
        self.draw();
    }
    fn press(&mut self, keys: &str) {
        self.own.simulate_keystrokes(keys);
        self.draw();
    }
    fn shown(&mut self, id: &'static str) -> bool {
        self.own.debug_bounds(id).is_some()
    }
    fn form<T>(&mut self, read: impl FnOnce(&Form, &App) -> T) -> T {
        self.settings
            .read_with(&self.own, |s, cx| read(s.form.as_ref().unwrap(), cx))
    }
    fn field(&mut self, find: impl FnOnce(&Form) -> &Entity<Input>) -> Entity<Input> {
        self.form(|f, _| find(f).clone())
    }
    /// Gives the field the keyboard and replaces its text, without leaving it.
    fn write(&mut self, field: &Entity<Input>, text: &str) {
        let focus = field.read_with(&self.own, |field, _| field.focus.clone());
        self.own.update(|window, cx| focus.focus(window, cx));
        self.draw();
        field.update(&mut self.own, |field, cx| {
            field.select_all(cx);
            field.replace(None, text, false, None);
            cx.notify();
        });
        self.draw();
    }
    fn text(&mut self, field: &Entity<Input>) -> String {
        field.read_with(&self.own, |field, _| field.text().to_owned())
    }
    fn go(&mut self, page: Page) {
        self.settings
            .update(&mut self.own, |s, cx| s.page(page, cx));
        self.draw();
    }
    fn troubles(&mut self) -> usize {
        self.settings.read_with(&self.own, |s, _| s.troubles.len())
    }
    fn open(&mut self) -> bool {
        let id = self.own.window_handle().window_id();
        let windows = self.own.windows();
        windows.iter().any(|window| window.window_id() == id)
    }
    /// Loses the connection and finds the same daemon again.
    fn reconnect(&mut self, runtime: &tokio::runtime::Runtime) {
        let rpc = Rpc::unreachable(runtime);
        self.bench
            .change(&mut self.own, |view| view.rpc = Some(rpc));
        self.draw();
    }
}

// Catches a save that rebuilds the fields and wipes text being typed in another one.
#[gpui::test]
fn saving_one_field_keeps_text_being_typed_in_another(cx: &mut TestAppContext) {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    for answer in [
        Answer::Yes,
        Answer::Refuse,
        Answer::Lose { saved: true },
        Answer::Lose { saved: false },
    ] {
        for reconnect in [false, true] {
            let mut rig = rig(Page::Folders, cx);
            rig.settings
                .update(&mut rig.own, |s, _| s.editing_root = true);
            rig.daemon.answers(answer);
            let held = rig.daemon.hold();
            let chosen = rig.field(|f| &f.thoughts);
            chosen.update(&mut rig.own, |field, cx| field.set("/new".into(), cx));
            rig.settings.update(&mut rig.own, |s, cx| {
                s.commit(&Target::Thoughts, true, cx);
            });
            let root = rig.field(|f| &f.root);
            rig.write(&root, "~/ha");
            if reconnect {
                rig.reconnect(&runtime);
            }
            drop(held);
            rig.draw();
            let case = format!("{answer:?}, reconnect {reconnect}");
            assert_eq!(rig.text(&root), "~/ha", "{case}");
            assert!(
                rig.own
                    .update(|window, cx| root.read(cx).focus.is_focused(window)),
                "{case}"
            );
            assert_eq!(rig.text(&chosen), "/new", "{case}");
            assert_eq!(rig.daemon.view().root, "~/qrouton", "{case}");
            if !reconnect {
                let failed = matches!(answer, Answer::Refuse | Answer::Lose { saved: false });
                assert_eq!(rig.troubles(), failed as usize, "{case}");
                assert_eq!(rig.daemon.asked(), 1, "{case}");
            }
        }
    }
}

// Catches a change lost with the connection being sent again unasked, or called lost
// when it was saved.
#[gpui::test]
fn a_change_that_lost_its_answer_is_compared_and_never_resent(cx: &mut TestAppContext) {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    for saved in [true, false] {
        let mut rig = rig(Page::General, cx);
        let held = rig.daemon.hold();
        let editor = rig.field(|f| &f.editor);
        rig.write(&editor, "code {path}");
        rig.press("enter");
        if saved {
            rig.daemon
                .elsewhere(|view| view.editor = "code {path}".into());
        }
        rig.reconnect(&runtime);
        assert_eq!(rig.shown("save-again"), !saved);
        assert_eq!(rig.text(&editor), "code {path}");
        // The first save never reached the daemon, so only it may still ask.
        let asked = rig.daemon.asked();
        assert_eq!(asked, 0);
        drop(held);
        if !saved {
            rig.click("save-again");
            assert_eq!(rig.daemon.view().editor, "code {path}");
            assert!(!rig.shown("save-again"));
        }
    }
}

// Catches a change that is dropped, or replaces another, because a save was running.
#[gpui::test]
fn a_change_made_during_a_save_is_sent_after_it(cx: &mut TestAppContext) {
    let mut rig = rig(Page::General, cx);
    let held = rig.daemon.hold();
    let editor = rig.field(|f| &f.editor);
    for command in ["one {path}", "two {path}", "three {path}"] {
        rig.write(&editor, command);
        rig.press("enter");
    }
    rig.click("chime");
    drop(held);
    rig.draw();
    let view = rig.daemon.view();
    assert_eq!((view.editor.as_str(), view.chime), ("three {path}", false));
    let sent: Vec<_> = rig.daemon.asked.lock().unwrap().clone();
    let sent: Vec<_> = sent.iter().map(|s| (s.editor.as_str(), s.chime)).collect();
    assert_eq!(
        sent,
        [
            ("one {path}", true),
            ("three {path}", true),
            ("three {path}", false)
        ]
    );
    assert_eq!(rig.troubles(), 0);
}

// Catches a value put back while the new one was on its way, and then saved as the new one.
#[gpui::test]
fn putting_a_value_back_during_its_save_is_saved_too(cx: &mut TestAppContext) {
    let mut rig = rig(Page::General, cx);
    let held = rig.daemon.hold();
    let editor = rig.field(|f| &f.editor);
    for command in ["one {path}", "zed {path}"] {
        rig.write(&editor, command);
        rig.press("enter");
    }
    drop(held);
    rig.draw();
    assert_eq!(rig.daemon.view().editor, "zed {path}");
}

// Catches a whole list sent over what another window changed in it, or refused because of it.
#[gpui::test]
fn a_change_is_reapplied_when_another_item_in_its_list_changed(cx: &mut TestAppContext) {
    let mut rig = rig(Page::General, cx);
    rig.daemon.elsewhere(|view| {
        view.stickers[1].label = "Stuck".into();
        view.launch = r#"{"codex":["theirs"]}"#.into();
        let roots = &mut view.thoughts.as_mut().unwrap().roots;
        roots[1].path = "/theirs".into();
        roots.push(shared("third", "/third"));
        view.orgs.push("theirs".into());
    });
    let label = rig.field(|f| &f.stickers[0].label);
    let path = rig.field(|f| &f.shared[0].path);
    let command = rig.field(|f| &f.commands.fields[0].1);
    for (field, text) in [(&label, "Mine"), (&path, "/mine"), (&command, "mine")] {
        field.update(&mut rig.own, |field, cx| field.set(text.into(), cx));
    }
    rig.settings.update(&mut rig.own, |s, cx| {
        s.commit_all(cx);
        s.remove_owner(0, cx);
    });
    rig.draw();
    let view = rig.daemon.view();
    let labels: Vec<_> = view.stickers.iter().map(|s| s.label.as_str()).collect();
    assert_eq!(labels, ["Mine", "Stuck"]);
    let roots = view.thoughts.unwrap().roots;
    let paths: Vec<_> = roots.iter().map(|r| r.path.as_str()).collect();
    assert_eq!(paths, ["/mine", "/theirs", "/third"]);
    let launch = agents::parse(&view.launch).unwrap();
    assert_eq!(
        (&launch["claude"][0], &launch["codex"][0]),
        (&"mine".into(), &"theirs".into())
    );
    assert_eq!(view.orgs, ["orchard", "theirs"]);
    assert_eq!(rig.troubles(), 0);
    // The other window's changes show here too.
    let shown = rig.form(|f, cx| (f.shared.len(), f.stickers[1].name(cx).to_owned()));
    assert_eq!(shown, (3, "Stuck".into()));
}

// Catches one window writing over the other's change to the same item, and typed text
// lost to the refusal.
#[gpui::test]
fn a_change_to_the_same_item_is_refused_and_keeps_the_typed_text(cx: &mut TestAppContext) {
    let mut rig = rig(Page::Stickers, cx);
    rig.daemon
        .elsewhere(|view| view.stickers[0].label = "Theirs".into());
    let label = rig.field(|f| &f.stickers[0].label);
    rig.write(&label, "Mine");
    rig.press("enter");
    assert_eq!(rig.daemon.view().stickers[0].label, "Theirs");
    assert_eq!(rig.text(&label), "Mine");
    let elsewhere = rig.form(|f, _| f.elsewhere(&f.stickers[0].target()));
    assert!(elsewhere.unwrap().starts_with("Theirs"));
    // Leaving the field, and Enter again, are not a decision to replace it.
    rig.press("enter");
    rig.go(Page::General);
    rig.go(Page::Stickers);
    assert_eq!(rig.daemon.view().stickers[0].label, "Theirs");
    assert_eq!(rig.text(&label), "Mine");

    rig.click("save-again");
    assert_eq!(rig.daemon.view().stickers[0].label, "Mine");
    assert!(!rig.shown("save-again"));
}

// Catches another window's change, made between a save and the read after it, taken for
// what this window saved and then written over.
#[gpui::test]
fn a_change_that_overtakes_the_read_after_a_save_is_kept(cx: &mut TestAppContext) {
    type Find = fn(&Form) -> &Entity<Input>;
    type Get = fn(&v1::SettingsView) -> String;
    let cases: [(Page, Find, [&str; 3], Get, fn(&mut v1::SettingsView)); 6] = [
        (
            Page::Stickers,
            |f| &f.stickers[0].label,
            ["One", "Two", "Theirs"],
            |view| view.stickers[0].label.clone(),
            |view| view.stickers[0].label = "Theirs".into(),
        ),
        (
            Page::Folders,
            |f| &f.shared[0].path,
            ["/one", "/two", "/theirs"],
            |view| view.thoughts.as_ref().unwrap().roots[0].path.clone(),
            |view| view.thoughts.as_mut().unwrap().roots[0].path = "/theirs".into(),
        ),
        (
            Page::General,
            |f| &f.editor,
            ["one {path}", "two {path}", "theirs {path}"],
            |view| view.editor.clone(),
            |view| view.editor = "theirs {path}".into(),
        ),
        (
            Page::Folders,
            |f| &f.thoughts,
            ["/one", "/two", "/theirs"],
            |view| view.thoughts.as_ref().unwrap().default_root.clone(),
            |view| view.thoughts.as_mut().unwrap().default_root = "/theirs".into(),
        ),
        (
            Page::Agents,
            |f| &f.commands.fields[0].1,
            ["one", "two", "theirs"],
            |view| agents::parse(&view.launch).unwrap()["claude"].join(" "),
            |view| view.launch = r#"{"claude":["theirs"]}"#.into(),
        ),
        (
            Page::Agents,
            |f| &f.commands.raw,
            [
                r#"{"claude":["one"]}"#,
                r#"{"claude":["two"]}"#,
                r#"{"claude":["theirs"]}"#,
            ],
            |view| view.launch.clone(),
            |view| view.launch = r#"{"claude":["theirs"]}"#.into(),
        ),
    ];
    for (case, (page, find, [one, two, theirs], get, change)) in cases.into_iter().enumerate() {
        for queued in [true, false] {
            let mut rig = rig(page, cx);
            if case == 5 {
                rig.click("advanced-launch");
            }
            let field = rig.field(find);
            let commit = |rig: &mut Rig| {
                let target = rig.form(|f, _| {
                    let mut fields = f.fields();
                    fields.find(|(_, own)| **own == field).unwrap().0
                });
                rig.settings
                    .update(&mut rig.own, |s, cx| s.commit(&target, true, cx));
            };
            let set = |rig: &mut Rig, text: &str| {
                field.update(&mut rig.own, |field, cx| field.set(text.into(), cx))
            };
            let held = rig.daemon.hold();
            rig.daemon.overtakes(change);
            set(&mut rig, one);
            commit(&mut rig);
            set(&mut rig, two);
            if queued {
                commit(&mut rig);
            }
            drop(held);
            rig.draw();
            if !queued {
                commit(&mut rig);
                rig.draw();
            }
            let case = format!("{case}, queued {queued}");
            assert_eq!(get(&rig.daemon.view()), theirs, "{case}");
            assert_eq!(rig.troubles(), 1, "{case}");
            assert_eq!(rig.text(&field), two, "{case}");
        }
    }
}

// Catches a removal that takes what another window has just made of the item with it.
#[gpui::test]
fn a_removal_keeps_what_overtook_the_read_after_a_save(cx: &mut TestAppContext) {
    let mut rig = rig(Page::Stickers, cx);
    let held = rig.daemon.hold();
    rig.daemon
        .overtakes(|view| view.stickers[0].label = "Theirs".into());
    let label = rig.field(|f| &f.stickers[0].label);
    rig.write(&label, "Mine");
    rig.press("enter");
    rig.click("remove-sticker-0");
    drop(held);
    rig.draw();
    assert_eq!(rig.daemon.view().stickers[0].label, "Theirs");
    assert!(rig.form(|f, cx| f.stickers.iter().any(|s| s.name(cx) == "Theirs")));
}

// Catches a sticker changed while it was being added losing the ID that its sessions use,
// and another window's change to a new one written over.
#[gpui::test]
fn a_sticker_changed_while_it_is_added_keeps_its_id(cx: &mut TestAppContext) {
    for overtaken in [false, true] {
        let mut rig = rig(Page::Stickers, cx);
        rig.click("add-sticker");
        let label = rig.field(|f| &f.stickers[2].label);
        let held = rig.daemon.hold();
        if overtaken {
            rig.daemon
                .overtakes(|view| view.stickers[2].label = "Theirs".into());
        }
        for text in ["One", "Two"] {
            rig.write(&label, text);
            rig.press("enter");
        }
        drop(held);
        rig.draw();
        let stickers = rig.daemon.view().stickers;
        let want = if overtaken { "Theirs" } else { "Two" };
        assert_eq!(stickers.len(), 3);
        assert_eq!(
            (stickers[2].id.as_str(), stickers[2].label.as_str()),
            ("new-2-1", want)
        );
        assert_eq!(rig.troubles(), overtaken as usize);
        assert_eq!(rig.text(&label), "Two");
    }
}

// Catches a list of owners that the daemon tidied read as another window's change.
#[gpui::test]
fn a_folder_the_daemon_tidied_can_be_changed_again(cx: &mut TestAppContext) {
    let mut rig = rig(Page::Folders, cx);
    let held = rig.daemon.hold();
    rig.daemon.overtakes(|view| {
        view.thoughts.as_mut().unwrap().roots[0].orgs = "harbour, orchard".into();
    });
    let (orgs, target) = rig.form(|f, _| (f.shared[0].orgs.clone(), f.shared[0].target()));
    for text in ["harbour,orchard, harbour", "harbour"] {
        orgs.update(&mut rig.own, |field, cx| field.set(text.into(), cx));
        rig.settings
            .update(&mut rig.own, |s, cx| s.commit(&target, true, cx));
    }
    drop(held);
    rig.draw();
    let roots = rig.daemon.view().thoughts.unwrap().roots;
    assert_eq!((roots[0].orgs.as_str(), rig.troubles()), ("harbour", 0));
}

// Catches half a path saved, and its folder made, because the user looked at another app.
#[gpui::test]
fn switching_apps_does_not_save_a_half_typed_folder(cx: &mut TestAppContext) {
    let mut rig = rig(Page::Folders, cx);
    rig.settings
        .update(&mut rig.own, |s, _| s.editing_root = true);
    let root = rig.field(|f| &f.root);
    rig.write(&root, "~/ha");
    for _ in 0..2 {
        rig.own.deactivate_window();
        rig.draw();
        rig.daemon.elsewhere(|view| view.chime = false);
        rig.own.update(|window, _| window.activate_window());
        rig.draw();
    }
    // So does the menu of the field itself.
    let at = rig.own.debug_bounds("input").unwrap().center();
    rig.own
        .simulate_mouse_down(at, gpui::MouseButton::Right, Default::default());
    rig.draw();
    rig.press("down escape");
    assert_eq!((rig.daemon.asked(), rig.text(&root)), (0, "~/ha".into()));
    assert!(rig.own.update(|w, cx| root.read(cx).focus.is_focused(w)));

    // Its key to choose a folder is part of the same item.
    rig.press("shift-tab");
    assert_eq!(rig.daemon.asked(), 0);
    rig.press("shift-tab");
    assert_eq!(rig.daemon.view().root, "~/ha");
}

// Catches a composition saved half way.
#[gpui::test]
fn unfinished_text_from_an_input_method_is_not_saved(cx: &mut TestAppContext) {
    let mut rig = rig(Page::General, cx);
    let editor = rig.field(|f| &f.editor);
    rig.write(&editor, "zed {path}:1");
    editor.update(&mut rig.own, |field, _| {
        field.replace(None, "に", true, None);
    });
    rig.go(Page::Folders);
    assert_eq!(rig.daemon.asked(), 0);
    let left = rig.settings.update(&mut rig.own, |s, cx| s.allow_close(cx));
    assert!(!left && rig.daemon.asked() == 0);
}

// Catches a window that closes on an edit it has not saved, or stays open once it has.
#[gpui::test]
fn closing_saves_first_and_stays_open_when_it_cannot(cx: &mut TestAppContext) {
    let leave = |rig: &mut Rig, swap: bool| {
        if swap {
            let machine = Machine::away("forge");
            rig.bench
                .root
                .clone()
                .update_in(&mut main_of(rig), |w, window, cx| {
                    w.change_machine(machine, true, window, cx)
                });
        } else {
            let close = platform::CloseWindow;
            rig.own.dispatch_action(close);
        }
        rig.draw();
    };
    for swap in [false, true] {
        let mut rig = rig(Page::General, cx);
        let editor = rig.field(|f| &f.editor);
        let held = rig.daemon.hold();
        rig.write(&editor, "code {path}");
        leave(&mut rig, swap);
        assert!(rig.open() && !rig.shown("discard-settings"));
        drop(held);
        rig.draw();
        assert_eq!(rig.daemon.view().editor, "code {path}");
        assert_eq!(rig.open(), swap);
        if swap {
            assert!(!rig.shown("discard-settings"));
            assert!(
                rig.settings
                    .read_with(&rig.own, |s, _| s.after.is_none() && s.swap.is_none())
            );
        }

        for case in ["refused", "invalid", "half", "owner", "profile"] {
            let mut rig = self::rig(Page::General, cx);
            match case {
                "refused" => {
                    rig.daemon.answers(Answer::Refuse);
                    let editor = rig.field(|f| &f.editor);
                    rig.write(&editor, "code {path}");
                }
                "invalid" => {
                    let editor = rig.field(|f| &f.editor);
                    rig.write(&editor, "code");
                }
                "half" => {
                    rig.go(Page::Folders);
                    rig.click("add-shared");
                    let name = rig.field(|f| &f.shared.last().unwrap().name);
                    rig.write(&name, "new");
                }
                "owner" => {
                    rig.go(Page::Connections);
                    let owner = rig.field(|f| &f.new_owner);
                    rig.write(&owner, "wharf");
                }
                _ => {
                    rig.settings.update_in(&mut rig.own, |s, window, cx| {
                        let (name, _) = s.profile_for_test("", window, cx);
                        name.update(cx, |name, cx| name.set("Work".into(), cx));
                        s.focus.focus(window, cx);
                    });
                    rig.draw();
                }
            }
            let before = rig.daemon.view();
            leave(&mut rig, swap);
            assert!(rig.open() && rig.shown("discard-settings"), "{case} {swap}");
            assert_eq!(rig.daemon.view(), before, "{case}");
            rig.click("keep");
            assert!(!rig.shown("discard-settings"), "{case}");
            assert!(rig.settings.update(&mut rig.own, |s, cx| s.unsaved(cx)));
        }
    }
}

fn main_of(rig: &mut Rig) -> VisualTestContext {
    let main = rig.settings.read_with(&rig.own, |s, _| s.main);
    VisualTestContext::from_window(main, &mut rig.own)
}

// Catches the main window closing before Settings has saved, or not closing after.
#[gpui::test]
fn closing_the_main_window_saves_settings_first(cx: &mut TestAppContext) {
    let mut rig = rig(Page::General, cx);
    let editor = rig.field(|f| &f.editor);
    rig.write(&editor, "code {path}");
    let mut main = main_of(&mut rig);
    let windows = main.windows().len();
    rig.bench.root.update_in(&mut main, |w, window, cx| {
        let close = crate::commands::Intent::Desktop(Shortcut::CloseWindow);
        w.run(close, window, cx)
    });
    rig.draw();
    assert_eq!(rig.daemon.view().editor, "code {path}");
    assert_eq!(rig.own.windows().len(), windows - 1);
}

// Catches a removed sticker that comes back as a new one, which its sessions no longer show.
#[gpui::test]
fn undo_restores_a_sticker_with_its_id(cx: &mut TestAppContext) {
    let before = saved();
    for held in [false, true] {
        let mut rig = rig(Page::Stickers, cx);
        let gate = held.then(|| rig.daemon.hold());
        rig.click("remove-sticker-0");
        assert_eq!(rig.daemon.view().stickers.len(), if held { 2 } else { 1 });
        rig.click("undo-remove");
        drop(gate);
        rig.draw();
        assert_eq!(rig.daemon.view().stickers, before.stickers);
        assert!(!rig.shown("undo-remove"));
        let shown = rig.form(|f, _| f.stickers.iter().map(|s| s.id.clone()).collect::<Vec<_>>());
        assert_eq!(shown, ["a", "b"]);

        rig.go(Page::Connections);
        rig.click("remove-owner-0");
        rig.click("undo-remove");
        rig.go(Page::Folders);
        rig.click("remove-folder-0");
        rig.click("undo-remove");
        assert_eq!(input_from(&rig.daemon.view()), input_from(&before));
    }
}

// Catches a removal that failed and still shows as done.
#[gpui::test]
fn a_removal_that_fails_puts_the_item_back(cx: &mut TestAppContext) {
    let mut rig = rig(Page::Connections, cx);
    rig.daemon.answers(Answer::Refuse);
    rig.click("remove-owner-0");
    assert_eq!(rig.form(|f, _| f.owners.clone()), saved().orgs);
    let said = rig.settings.read_with(&rig.own, |s, _| s.status());
    assert_eq!(said, "Couldn’t remove harbour. No such program.");
    assert!(!rig.shown("undo-remove"));
}

// Catches a sticker refused before it has a meaning, or saved twice when it changes after.
#[gpui::test]
fn a_new_sticker_waits_for_its_meaning(cx: &mut TestAppContext) {
    let mut rig = rig(Page::Stickers, cx);
    rig.click("add-sticker");
    let (index, name) = rig.form(|f, cx| (f.selected, f.stickers[f.selected].name(cx).to_owned()));
    assert_eq!((index, name.as_str()), (2, UNTITLED));
    assert!(!rig.form(|f, cx| f.sticker_invalid(cx)));
    rig.click("swatch-dot");
    assert_eq!(rig.daemon.asked(), 0);
    let label = rig.field(|f| &f.stickers[2].label);
    rig.write(&label, "Later");
    rig.press("enter");
    rig.click("swatch-star");
    let stickers = rig.daemon.view().stickers;
    assert_eq!(stickers.len(), 3);
    assert_eq!(
        (stickers[2].label.as_str(), stickers[2].symbol.as_str()),
        ("Later", "star")
    );

    rig.click("add-sticker");
    let left = rig.settings.update(&mut rig.own, |s, cx| s.allow_close(cx));
    assert!(left, "an untouched sticker was asked about");
}

// Catches Escape closing the window on a changed field, or an owner's name that goes
// when it could not be added.
#[gpui::test]
fn escape_puts_the_saved_value_back_before_it_closes(cx: &mut TestAppContext) {
    let mut rig = rig(Page::Connections, cx);
    let owner = rig.field(|f| &f.new_owner);
    rig.daemon.answers(Answer::Refuse);
    rig.write(&owner, "wharf");
    rig.press("enter");
    assert_eq!(rig.text(&owner), "wharf");
    rig.click("save-again");
    assert_eq!(rig.text(&owner), "");
    assert_eq!(rig.daemon.view().orgs, ["harbour", "orchard", "wharf"]);

    rig.go(Page::General);
    let editor = rig.field(|f| &f.editor);
    rig.write(&editor, "code");
    rig.press("escape");
    assert_eq!(rig.text(&editor), "zed {path}");
    assert!(rig.open());
    rig.press("escape");
    assert!(!rig.open());
    assert_eq!(rig.daemon.asked(), 2);
}

// Catches settings changed by hand or in another window that never show here.
#[gpui::test]
fn settings_are_read_again_when_the_window_comes_back(cx: &mut TestAppContext) {
    let mut rig = rig(Page::General, cx);
    rig.own.deactivate_window();
    rig.daemon.elsewhere(|view| {
        view.editor = "subl {path}".into();
        view.restart_required = Some(true);
    });
    rig.own.update(|window, _| window.activate_window());
    rig.draw();
    let editor = rig.field(|f| &f.editor);
    assert_eq!(rig.text(&editor), "subl {path}");
    rig.go(Page::Folders);
    assert!(rig.shown("restart-notice"));
}

// Catches a command saved from one view over a change that only the other had seen.
#[gpui::test]
fn the_json_box_keeps_what_another_window_changed(cx: &mut TestAppContext) {
    let mut rig = rig(Page::Agents, cx);
    rig.click("advanced-launch");
    let raw = rig.field(|f| &f.commands.raw);
    rig.write(&raw, r#"{"claude":["mine"]}"#);
    rig.daemon
        .elsewhere(|view| view.launch = r#"{"codex":["theirs"]}"#.into());
    rig.go(Page::General);
    let launch = agents::parse(&rig.daemon.view().launch).unwrap();
    assert_eq!(launch.len(), 2);
    assert_eq!(rig.troubles(), 0);
}

// Catches Save again removing a command that the message never mentioned.
#[gpui::test]
fn saving_the_json_box_again_replaces_only_the_command_that_clashed(cx: &mut TestAppContext) {
    let mut rig = rig(Page::Agents, cx);
    rig.click("advanced-launch");
    let raw = rig.field(|f| &f.commands.raw);
    rig.daemon.elsewhere(|view| {
        view.launch = r#"{"claude":["theirs"],"codex":["theirs"]}"#.into();
    });
    rig.write(&raw, r#"{"claude":["mine"]}"#);
    rig.go(Page::General);
    rig.go(Page::Agents);
    assert_eq!(rig.troubles(), 1);
    rig.click("save-again");
    let launch = agents::parse(&rig.daemon.view().launch).unwrap();
    assert_eq!(launch["claude"], ["mine"]);
    assert_eq!(launch["codex"], ["theirs"]);
    assert_eq!(rig.troubles(), 0);
}

// Catches Restart offered while something would refuse it, and wrong counts.
#[test]
fn a_restart_waits_for_everything_that_runs() {
    for (counts, said) in [
        ((0, 0, 0), None),
        (
            (1, 0, 0),
            Some("1 agent is running. Finish or unload it first."),
        ),
        (
            (2, 1, 0),
            Some("2 agents and 1 shell are running. Finish or unload them first."),
        ),
        (
            (1, 2, 1),
            Some("1 agent, 2 shells and 1 command are running. Finish or unload them first."),
        ),
    ] {
        assert_eq!(running_now(counts.0, counts.1, counts.2).as_deref(), said);
    }
}
#[test]
fn changing_chime_keeps_another_windows_zoom_and_folders() {
    let base = v1::SettingsInput {
        chime: true,
        ..Default::default()
    };
    let mut fresh = base.clone();
    fresh.ui_scale = 130;
    fresh.root = "~/projects".into();
    let mut draft = base.clone();
    draft.chime = false;
    let merged = merge(fresh.clone(), base, draft).unwrap();
    fresh.chime = false;
    assert_eq!(merged, fresh);
}
#[test]
fn a_second_window_cannot_overwrite_a_concurrent_editor_change() {
    let base = v1::SettingsInput::default();
    let mut fresh = base.clone();
    fresh.editor = "zed {path}".into();
    let mut draft = base.clone();
    draft.editor = "code {path}".into();
    assert!(merge(fresh, base, draft).is_err());
}

// Catches the Dashboard's key landing on whichever page Settings opens at, or was left on.
#[gpui::test]
fn github_settings_opens_on_connections(cx: &mut gpui::TestAppContext) {
    let (bench, main) = crate::assembly::tests::Bench::open(cx);
    bench.change(main, |view| {
        view.chrome.slug.clear();
        std::sync::Arc::make_mut(&mut view.dashboard).signed_out = true;
    });
    for _ in 0..2 {
        let key = main.debug_bounds("github-settings").unwrap().center();
        main.simulate_click(key, Default::default());
        main.run_until_parked();
        let settings = bench.root.read_with(main, |w, _| w.settings.unwrap());
        let settings = settings.root(main).unwrap();
        settings.update(main, |s, _| {
            assert!(s.page == Page::Connections);
            s.page = Page::General;
        });
    }
}

// Catches a Settings window that opens, picks or installs something on this
// computer for a daemon that is on another.
#[gpui::test]
fn remote_settings_have_no_control_that_acts_here(cx: &mut gpui::TestAppContext) {
    use crate::{session, session::View};
    let runtime = tokio::runtime::Runtime::new().unwrap();
    for (machine, here) in [(Machine::default(), true), (Machine::away("forge"), false)] {
        let endpoint = std::path::PathBuf::new().into();
        let (commands, _, _task) = session::channels(endpoint, Mode::Normal);
        let mut view = View {
            status: State::Connected,
            rpc: Some(Rpc::away(&runtime, machine.clone())),
            machine,
            ..Default::default()
        };
        view.chrome.slug = "first".into();
        let (_sender, updates) = tokio::sync::watch::channel(std::sync::Arc::new(view));
        let (root, main) =
            cx.add_window_view(|window, cx| Workbench::new(commands, updates, window, cx));
        root.update_in(main, |w, window, cx| w.open_settings(None, window, cx));
        main.run_until_parked();
        let handle = root.read_with(main, |w, _| w.settings.unwrap());
        let settings = handle.root(main).unwrap();
        let cx = &mut gpui::VisualTestContext::from_window(handle.into(), main);
        // A request has nowhere to go, so sending one leaves its failure behind.
        let spoke = |cx: &mut gpui::VisualTestContext| {
            for _ in 0..40 {
                std::thread::sleep(std::time::Duration::from_millis(10));
                cx.run_until_parked();
                if settings.update(cx, |s, _| !std::mem::take(&mut s.message).is_empty()) {
                    return true;
                }
            }
            false
        };
        assert!(spoke(cx), "the first load is still going");
        settings.update(cx, |s, cx| {
            s.loading = false;
            s.profiles = Some(v1::ProfilesView {
                can_choose_folder: true,
                ..Default::default()
            });
            let view = v1::SettingsView {
                linear: Some(Default::default()),
                ..Default::default()
            };
            s.form = Some(Form::new(view, cx));
            assert_eq!(s.picker().is_some(), here);
            let root = s.form.as_ref().unwrap().root.clone();
            assert_eq!(s.choose(Target::Root, &root, CHOOSE, cx).is_some(), here);
            s.page = Page::Connections;
            cx.notify();
        });
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(cx.debug_bounds("add-owner").is_some());
        for control in ["open-config", "show-linear", "linear"] {
            assert_eq!(cx.debug_bounds(control).is_some(), here, "{control}");
        }
        settings.update(cx, |s, cx| {
            s.install_linear(cx);
            assert_eq!(s.installing, here);
            s.installing = false;
            s.open_config(cx);
        });
        assert_eq!(spoke(cx), here);
    }
}
