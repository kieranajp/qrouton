use super::{Action, Commands, View, bounded, terminals::TerminalRpc};
use crate::{
    artifacts::{Artifact, Kind},
    terminal::Target,
};
use qrouton_rpc::{
    Connection, Identity, MAX_MESSAGE,
    v1::{self, window_service_client::WindowServiceClient},
};
use tokio::{
    sync::oneshot,
    task::{JoinHandle, JoinSet},
};
use tonic::{Status, transport::Channel};

pub enum Review {
    Save(String),
    Send(Target),
}
pub type Receipt = Result<Option<String>, Status>;

pub struct Request {
    id: String,
    hash: String,
    source: String,
    reply: oneshot::Sender<Receipt>,
}
impl Commands {
    pub fn review(&self, view: &View, id: &str, action: Review) -> oneshot::Receiver<Receipt> {
        let (reply, receiver) = oneshot::channel();
        if let Some(doc) = view.documents.get(id) {
            self.send(
                view,
                Action::Review(
                    Request {
                        id: id.into(),
                        hash: doc.hash.clone(),
                        source: doc.source.clone(),
                        reply,
                    },
                    action,
                ),
            );
        }
        receiver
    }
}

pub(super) struct Completed {
    pub id: String,
    pub submitted: Option<std::sync::Arc<v1::Document>>,
    pub fresh: Option<v1::Document>,
    result: Receipt,
    reply: oneshot::Sender<Receipt>,
}

impl Completed {
    pub fn finish(self) {
        let _ = self.reply.send(self.result);
    }
}

impl Request {
    fn document<'a>(&self, view: &'a View) -> Option<&'a std::sync::Arc<v1::Document>> {
        view.documents.get(&self.id).filter(|d| {
            d.hash == self.hash
                && !d.hash.is_empty()
                && d.source == self.source
                && !d.source.is_empty()
                && view.selected_tab() == Some(self.id.as_str())
        })
    }

    /// The document this request was made against. One that has moved on is refused here, as the
    /// daemon would refuse it.
    fn current(self, view: &View) -> Option<(Self, std::sync::Arc<v1::Document>)> {
        if let Some(doc) = self.document(view).cloned() {
            return Some((self, doc));
        }
        let moved =
            |d: &std::sync::Arc<v1::Document>| d.source == self.source && d.hash != self.hash;
        if view.documents.get(&self.id).is_some_and(moved) {
            let _ = self.reply.send(Err(Status::aborted("document changed")));
        }
        None
    }

    pub(super) fn save(
        self,
        identity: &Identity,
        channel: &Channel,
        view: &View,
        text: String,
        tasks: &mut JoinSet<Completed>,
    ) {
        let Some((request, doc)) = self.current(view) else {
            return;
        };
        let identity = identity.clone();
        let mut api =
            WindowServiceClient::new(channel.clone()).max_decoding_message_size(MAX_MESSAGE);
        tasks.spawn(async move {
            let window_id = request.id.clone();
            let fresh;
            let req = identity.request(v1::WindowServiceSaveAnswersRequest {
                window_id: window_id.clone(),
                hash: request.hash.clone(),
                text: text.clone(),
            });
            let result = match bounded(api.save_answers(req)).await {
                Ok(saved) => {
                    let hash = saved.into_inner().hash;
                    fresh = Some(v1::Document {
                        text,
                        hash: hash.clone(),
                        ..doc.as_ref().clone()
                    });
                    Ok(Some(hash))
                }
                Err(error) => {
                    fresh =
                        bounded(api.content(
                            identity.request(v1::WindowServiceContentRequest { window_id }),
                        ))
                        .await
                        .ok()
                        .and_then(|r| r.into_inner().document);
                    Err(error)
                }
            };
            Completed {
                id: request.id,
                submitted: result.is_ok().then_some(doc),
                fresh,
                result,
                reply: request.reply,
            }
        });
    }

    pub(super) fn eligible(&self, view: &View) -> bool {
        !self.reply.is_closed()
            && self
                .document(view)
                .is_some_and(|doc| Artifact::parse(doc).can_send())
    }

    pub(super) fn dispatch(
        self,
        conn: &impl TerminalRpc,
        view: &View,
        target: Target,
    ) -> Option<JoinHandle<Result<(), Status>>> {
        if target.generation == 0 || view.conversation() != Some(&target) || self.reply.is_closed()
        {
            return None;
        }
        let artifact = Artifact::parse(self.document(view)?);
        let Some(kind) = artifact.kind.filter(|_| artifact.can_send()) else {
            let _ = self.reply.send(Err(Status::failed_precondition(
                "No saved decisions to send.",
            )));
            return None;
        };
        let rpc = conn.send(self.id, target, kind);
        Some(tokio::spawn(async move {
            let result = bounded(rpc).await;
            let _ = self.reply.send(result.clone().map(|_| None));
            result
        }))
    }
}

pub(super) fn send(
    conn: &Connection,
    window_id: String,
    target: Target,
    kind: Kind,
) -> impl Future<Output = Result<(), Status>> + Send + 'static {
    let identity = conn.identity.clone();
    let mut api = WindowServiceClient::new(conn.channel.clone());
    async move {
        let Target {
            id: terminal_id,
            lifetime,
            generation,
            ..
        } = target;
        match kind {
            Kind::Spec => api
                .send_spec_answers(identity.request(v1::WindowServiceSendSpecAnswersRequest {
                    window_id,
                    terminal_id,
                    lifetime,
                    generation,
                }))
                .await
                .map(|_| ()),
            Kind::Audit => api
                .send_audit_triage(identity.request(v1::WindowServiceSendAuditTriageRequest {
                    window_id,
                    terminal_id,
                    lifetime,
                    generation,
                }))
                .await
                .map(|_| ()),
            Kind::Todo => api
                .send_todo_update(identity.request(v1::WindowServiceSendTodoUpdateRequest {
                    window_id,
                    terminal_id,
                    lifetime,
                    generation,
                }))
                .await
                .map(|_| ()),
            _ => unreachable!(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        commands::Intent,
        document::Op,
        pane::{Event, Stamp},
        session::{Command, Mode, State, channels},
        window::Workbench,
    };
    use gpui::{Entity, EntityInputHandler, TestAppContext, VisualTestContext, px, size};
    use std::{path::PathBuf, sync::Arc};
    use tokio::sync::{mpsc, watch};

    struct ReviewWindow<'a> {
        root: Entity<Workbench>,
        cx: &'a mut VisualTestContext,
        updates: watch::Sender<Arc<View>>,
        sent: mpsc::Receiver<Command>,
    }
    const TASKS: &str = "# Ship\n\n## Deploy\n- [ ] First\n- [ ] Next\n";

    impl<'a> ReviewWindow<'a> {
        fn open(cx: &'a mut TestAppContext) -> Self {
            let (mut commands, _, _task) = channels(PathBuf::new().into(), Mode::Fixture);
            let (actions, sent) = mpsc::channel(32);
            commands.actions = actions;
            let mut view = View {
                status: State::Connected,
                ..Default::default()
            };
            view.chrome.slug = "first".into();
            view.surfaces.tabs.push(v1::Tab {
                id: "work".into(),
                kind: "document".into(),
                ..Default::default()
            });
            view.documents.insert(
                "work".into(),
                v1::Document {
                    text: TASKS.into(),
                    kind: Some("TODO".into()),
                    format: "markdown".into(),
                    source: "tasks.md".into(),
                    hash: "old".into(),
                    ..Default::default()
                }
                .into(),
            );
            let (updates, rx) = watch::channel(Arc::new(view));
            let (root, cx) =
                cx.add_window_view(|window, cx| Workbench::new(commands, rx, window, cx));
            cx.simulate_resize(size(px(1440.), px(900.)));
            Self {
                root,
                cx,
                updates,
                sent,
            }
        }
        fn at(&mut self, selector: &'static str) -> gpui::Point<gpui::Pixels> {
            self.cx.run_until_parked();
            self.cx.update(|window, cx| window.draw(cx).clear(cx));
            self.cx
                .debug_bounds(selector)
                .unwrap_or_else(|| panic!("missing {selector}"))
                .center()
        }
        fn click(&mut self, selector: &'static str) {
            let at = self.at(selector);
            self.cx.simulate_click(at, Default::default());
        }
        /// Presses a control, runs `change`, then lets go in the same place.
        fn hold(&mut self, selector: &'static str, change: impl FnOnce(&mut Self)) {
            let at = self.at(selector);
            self.cx
                .simulate_mouse_down(at, gpui::MouseButton::Left, Default::default());
            change(self);
            self.cx.run_until_parked();
            self.cx.update(|window, cx| window.draw(cx).clear(cx));
            self.cx
                .simulate_mouse_up(at, gpui::MouseButton::Left, Default::default());
        }
        fn show(&mut self, kind: &str, text: &str) {
            self.updates.send_modify(|v| {
                let doc = Arc::make_mut(Arc::make_mut(v).documents.get_mut("work").unwrap());
                doc.kind = Some(kind.into());
                doc.tells = vec!["Duplicated".into()];
            });
            self.push("shown", text);
        }
        fn save(&mut self) -> Option<(Request, String)> {
            self.cx.run_until_parked();
            while let Ok(command) = self.sent.try_recv() {
                match command.action {
                    Action::Review(request, Review::Save(text)) => return Some((request, text)),
                    Action::Viewport(..) => (),
                    _ => panic!("only saves and viewport reports are allowed"),
                }
            }
            None
        }
        fn push(&mut self, hash: &str, text: &str) {
            self.updates.send_modify(|v| {
                let d = Arc::make_mut(Arc::make_mut(v).documents.get_mut("work").unwrap());
                d.hash = hash.into();
                d.text = text.into();
            });
            self.cx.run_until_parked();
        }
        fn visible_lines(&mut self) -> Vec<v1::LineInterval> {
            self.cx.update(|window, cx| window.draw(cx).clear(cx));
            let mut visible = Vec::new();
            while let Ok(command) = self.sent.try_recv() {
                if let Action::Viewport(_, report) = command.action {
                    visible = report.intervals;
                }
            }
            visible
        }
        /// The role and name of the control that has the keyboard.
        fn focused(&mut self) -> (String, String) {
            self.cx.run_until_parked();
            let json = self.cx.update(|window, cx| {
                window.draw(cx).clear(cx);
                window.debug_a11y_tree_json().unwrap()
            });
            let tree: serde_json::Value = serde_json::from_str(&json).unwrap();
            let aria = &tree["nodes"][tree["gpui_focus"].as_str().unwrap()]["aria"];
            let text = |name: &str| aria[name].as_str().unwrap_or_default().to_owned();
            (text("role"), text("label"))
        }
        fn note(&mut self) -> String {
            self.click("review-note");
            self.root.read_with(self.cx, |w, _| w.query().into())
        }
    }

    #[gpui::test]
    fn hidden_reader_stops_reporting_and_returning_republishes_its_visible_lines(
        cx: &mut TestAppContext,
    ) {
        let mut w = ReviewWindow::open(cx);
        w.push("first", TASKS);
        assert!(!w.visible_lines().is_empty());
        w.updates
            .send_modify(|v| Arc::make_mut(v).surfaces.tabs[0].kind = "overview".into());
        w.push("changed", TASKS);
        assert!(w.visible_lines().is_empty());
        w.updates
            .send_modify(|v| Arc::make_mut(v).surfaces.tabs[0].kind = "document".into());
        w.cx.run_until_parked();
        assert!(!w.visible_lines().is_empty());
    }

    #[gpui::test]
    fn reader_reports_visible_prose_but_excludes_a_section_when_only_its_gap_fits(
        cx: &mut TestAppContext,
    ) {
        let mut w = ReviewWindow::open(cx);
        w.updates.send_modify(|v| {
            let doc = Arc::make_mut(Arc::make_mut(v).documents.get_mut("work").unwrap());
            doc.kind = None;
        });
        w.push("short", "Intro\n\n## Next\n\nDetails");
        w.cx.simulate_resize(size(px(540.), px(300.)));
        w.cx.run_until_parked();
        assert_eq!(w.visible_lines(), [v1::LineInterval { line: 1, to: 1 }]);
        w.cx.simulate_resize(size(px(540.), px(900.)));
        w.cx.run_until_parked();
        assert!(w.visible_lines().iter().any(|r| r.line == 3));
    }

    #[gpui::test]
    fn audit_disclosure_reports_no_hidden_lines_and_pointing_at_triage_reveals_reasons(
        cx: &mut TestAppContext,
    ) {
        let mut w = ReviewWindow::open(cx);
        let audit =
            "## Duplicated\n### F8 — Retry\nConfidence: high\nEvidence: Same check\nTriage: accept";
        let updates = w.updates.clone();
        let point = |line| {
            updates.send_modify(|v| {
                let d = Arc::make_mut(Arc::make_mut(v).documents.get_mut("work").unwrap());
                d.kind = Some("AUDIT".into());
                d.tells = vec!["Duplicated".into()];
                d.hash = "audit".into();
                d.text = audit.into();
                d.line = line;
            });
        };
        point(2);
        w.cx.run_until_parked();
        let hidden = w.visible_lines();
        assert!(
            hidden.iter().any(|r| r.line == 4 && r.to == 4),
            "{hidden:?}"
        );
        point(5);
        w.cx.run_until_parked();
        let visible = w.visible_lines();
        assert!(
            visible.iter().any(|r| r.line <= 3 && r.to == 5),
            "{visible:?}"
        );
    }

    // Catches a location that copies its path, or opens as a document the list must name.
    #[gpui::test]
    fn pressing_a_location_asks_for_it_as_the_finding_writes_it(cx: &mut TestAppContext) {
        let mut w = ReviewWindow::open(cx);
        w.updates.send_modify(|v| {
            let d = Arc::make_mut(Arc::make_mut(v).documents.get_mut("work").unwrap());
            d.kind = Some("AUDIT".into());
            d.tells = vec!["Duplicated".into()];
            d.hash = "audit".into();
            d.text =
                "## Duplicated\n### F8 — Retry\nLocations: `pay/send.go:41-50`, main.go\nTriage:"
                    .into();
            d.line = 2;
        });
        w.cx.run_until_parked();
        w.click("location-0");
        let mut asked = Vec::new();
        while let Ok(command) = w.sent.try_recv() {
            match command.action {
                Action::OpenLocation(location) => asked.push(location),
                Action::Viewport(..) => (),
                _ => panic!("only the location and viewport reports are allowed"),
            }
        }
        assert_eq!(asked, ["pay/send.go:41-50"]);
    }

    #[gpui::test]
    fn repeated_run_fields_report_only_the_commands_visible_in_a_tall_card(
        cx: &mut TestAppContext,
    ) {
        let mut w = ReviewWindow::open(cx);
        let mut text = String::from("- [ ] Deploy\n");
        for i in 1..=40 {
            text.push_str(&format!("  - Run: `step {i}`\n"));
        }
        w.push("tall", &text);
        let visible = w.visible_lines();
        assert!(
            visible.iter().any(|r| r.line <= 2 && r.to >= 3),
            "{visible:?}"
        );
        assert!(visible.iter().all(|r| r.to < 41), "{visible:?}");
    }

    #[gpui::test]
    fn one_click_saves_note_with_decision_once_and_retries_before_advancing(
        cx: &mut TestAppContext,
    ) {
        let mut w = ReviewWindow::open(cx);
        w.note();
        w.cx.simulate_keystrokes("n o w");
        assert!(w.save().is_none());
        w.click("done");
        let (first, text) = w.save().unwrap();
        assert_eq!(text, TASKS.replace("[ ] First", "[x] First — now"));
        assert!(w.save().is_none());
        first.reply.send(Err(Status::unavailable("retry"))).unwrap();
        w.click("save-review");
        let (second, retried) = w.save().unwrap();
        assert_eq!(retried, text);
        w.push("mine", &retried);
        assert!(w.save().is_none());
        second.reply.send(Ok(Some("mine".into()))).unwrap();
        assert_eq!(w.note(), "");
        w.cx.simulate_keystrokes("n escape");
        let (_, text) = w.save().unwrap();
        assert!(text.contains("Next — n"));
        assert!(w.save().is_none());
    }

    #[gpui::test]
    fn a_held_press_picks_an_option_only_if_its_wording_stays(cx: &mut TestAppContext) {
        let spec =
            "## Open questions\n\n### Q1 — When?\n\n- A. Now\n- B. Later\n  30 days\n\nAnswer:\n";
        for (from, to, answers) in [
            ("B. Later", "B. Never", false),
            ("30 days", "90 days", false),
            ("- A. Now\n- B. Later", "- A. Later\n- B. Now", false),
            ("## Open", "Intro\n\n## Open", true),
            ("Answer:\n", "Answer:\n\n### Q2 — Who?\n\nAnswer:\n", true),
        ] {
            let mut w = ReviewWindow::open(cx);
            w.show("SPEC", spec);
            w.click("chapter-0");
            w.hold("answer-option", |w| {
                w.push("edited", &spec.replace(from, to))
            });
            assert_eq!(w.save().is_some(), answers, "{from} to {to}");
        }
    }

    #[gpui::test]
    fn a_press_held_while_a_save_moves_to_the_next_finding_leaves_it_undecided(
        cx: &mut TestAppContext,
    ) {
        let mut w = ReviewWindow::open(cx);
        w.show(
            "AUDIT",
            "## Duplicated\n### F1 — One\nImpact: low\nTriage:\n\n### F2 — Two\nImpact: low\nTriage:\n",
        );
        w.click("finding-0");
        w.click("accept");
        let (request, text) = w.save().unwrap();
        w.hold("accept", |w| {
            w.push("saved", &text);
            request.reply.send(Ok(Some("saved".into()))).unwrap();
            w.cx.run_until_parked();
            let reader = w.root.read_with(w.cx, |w, _| w.reader.clone());
            assert_eq!(reader.read_with(w.cx, |r, _| r.workspace.index("work")), 1);
        });
        assert!(w.save().is_none());
    }

    #[gpui::test]
    fn a_press_held_on_done_survives_an_edit_to_another_task(cx: &mut TestAppContext) {
        let mut w = ReviewWindow::open(cx);
        w.hold("done", |w| {
            w.push("edited", &TASKS.replace("Next", "Other"))
        });
        let (_, text) = w.save().unwrap();
        assert_eq!(text, "# Ship\n\n## Deploy\n- [x] First\n- [ ] Other\n");
    }

    // Catches a note lost, or moved to another item, by a tick.
    #[gpui::test]
    fn ticking_a_finished_todo_reopens_it_and_keeps_its_note(cx: &mut TestAppContext) {
        let list = "- [ ] Next\n- [x] First — Kept\n- [-] Second — Why\n- [ ] Last — Mine\n";
        for (box_, from, to) in [
            ("tick-1", "[x] First", "[ ] First"),
            ("tick-2", "[-] Second", "[ ] Second"),
        ] {
            let mut w = ReviewWindow::open(cx);
            w.show("TODO", list);
            w.click(box_);
            let (request, text) = w.save().unwrap();
            assert_eq!(text, list.replace(from, to));
            w.push("saved", &text);
            request.reply.send(Ok(Some("saved".into()))).unwrap();
            let note = if to.contains("First") { "Kept" } else { "Why" };
            assert_eq!(w.note(), note);
        }
        // A note half typed on the open item is saved with it.
        let mut w = ReviewWindow::open(cx);
        w.show("TODO", list);
        w.note();
        w.cx.simulate_keystrokes("n o w");
        w.click("tick-3");
        let typed = list.replace("Next", "Next — now");
        assert_eq!(w.save().unwrap().1, typed.replace("[ ] Last", "[x] Last"));
        let mut w = ReviewWindow::open(cx);
        w.show("TODO", list);
        w.note();
        w.cx.simulate_keystrokes("n o w");
        w.click("tick-0");
        assert_eq!(w.save().unwrap().1, typed.replace("[ ] Next", "[x] Next"));
    }

    // Catches a press that lands on whatever item took the place of the one pressed.
    #[gpui::test]
    fn a_todo_press_held_across_an_edit_cannot_tick_another_item(cx: &mut TestAppContext) {
        let twins = "- [ ] Same\n- [ ] Same\n- [ ] Other\n";
        for (list, from, to, ticks) in [
            (TASKS, "First", "Else", false),
            (TASKS, "- [ ] First\n", "", false),
            (
                TASKS,
                "- [ ] First\n- [ ] Next",
                "- [ ] Next\n- [ ] First",
                false,
            ),
            (TASKS, "- [ ] First", "- [ ] First\n  - Run: `new`", false),
            (twins, "Other", "Changed", false),
            (TASKS, "[ ] First", "[x] First", false),
            (TASKS, "Next", "Other", true),
        ] {
            let mut w = ReviewWindow::open(cx);
            w.show("TODO", list);
            let edited = list.replacen(from, to, 1);
            assert_ne!(edited, list);
            let first = if list == TASKS { "tick-3" } else { "tick-0" };
            w.hold(first, |w| w.push("edited", &edited));
            let expected = ticks.then(|| edited.replacen("[ ]", "[x]", 1));
            assert_eq!(
                w.save().map(|(_, text)| text),
                expected,
                "{from:?} to {to:?}"
            );
        }
    }

    // Catches a held key ticking again, or ticking what an edit put in the item's place.
    #[gpui::test]
    fn a_key_held_on_a_todo_box_ticks_that_item_once(cx: &mut TestAppContext) {
        let key = |w: &mut ReviewWindow, down: bool| {
            let keystroke = gpui::Keystroke::parse("space").unwrap();
            if down {
                w.cx.simulate_event(gpui::KeyDownEvent {
                    keystroke,
                    is_held: false,
                    prefer_character_input: false,
                });
            } else {
                w.cx.simulate_event(gpui::KeyUpEvent { keystroke });
            }
        };
        fn open(cx: &mut TestAppContext) -> ReviewWindow<'_> {
            let mut w = ReviewWindow::open(cx);
            w.cx.simulate_accessibility_activation();
            w.show("TODO", TASKS);
            w.cx.simulate_keystrokes("f6");
            for _ in 0..60 {
                if w.focused() == ("CheckBox".into(), "Next".into()) {
                    return w;
                }
                w.cx.simulate_keystrokes("tab");
            }
            panic!("cannot reach the box");
        }
        let mut w = open(cx);
        for _ in 0..3 {
            key(&mut w, true);
        }
        key(&mut w, false);
        let (request, text) = w.save().unwrap();
        assert_eq!(text, TASKS.replace("[ ] Next", "[x] Next"));
        w.push("saved", &text);
        request.reply.send(Ok(Some("saved".into()))).unwrap();
        assert!(w.save().is_none());
        // The box keeps the keyboard, so another press takes the tick back.
        assert_eq!(w.focused(), ("CheckBox".into(), "Next".into()));
        key(&mut w, true);
        key(&mut w, false);
        assert_eq!(w.save().unwrap().1, TASKS);
        for (from, to) in [("Next", "Else"), ("[ ] Next", "[x] Next")] {
            let mut w = open(cx);
            key(&mut w, true);
            w.push("edited", &TASKS.replace(from, to));
            w.cx.update(|window, cx| window.draw(cx).clear(cx));
            key(&mut w, false);
            assert!(w.save().is_none(), "{from} to {to}");
        }
    }

    // Catches the second of two quick clicks ticking the item that moved under the pointer.
    #[gpui::test]
    fn a_double_click_on_a_todo_box_ticks_once(cx: &mut TestAppContext) {
        let mut w = ReviewWindow::open(cx);
        w.show("TODO", TASKS);
        let position = w.at("tick-4");
        for click_count in [1, 2] {
            w.cx.simulate_event(gpui::MouseDownEvent {
                position,
                click_count,
                ..Default::default()
            });
            w.cx.simulate_event(gpui::MouseUpEvent {
                position,
                click_count,
                ..Default::default()
            });
        }
        let (request, text) = w.save().unwrap();
        w.push("saved", &text);
        request.reply.send(Ok(Some("saved".into()))).unwrap();
        assert!(w.save().is_none());
    }

    // Catches a tick beside the open item moving it, or stopping it from moving on.
    #[gpui::test]
    fn ticking_a_closed_todo_leaves_the_open_one_alone(cx: &mut TestAppContext) {
        let list = "- [ ] One\n- [ ] Two\n- [ ] Three\n";
        let mut w = ReviewWindow::open(cx);
        w.show("TODO", list);
        let at = |w: &ReviewWindow| {
            let reader = w.root.read_with(w.cx, |w, _| w.reader.clone());
            reader.read_with(w.cx, |r, _| r.workspace.index("work"))
        };
        let settle = |w: &mut ReviewWindow, hash: &str| {
            let (request, text) = w.save().unwrap();
            w.push(hash, &text);
            request.reply.send(Ok(Some(hash.into()))).unwrap();
            w.cx.run_until_parked();
        };
        w.click("tick-1");
        settle(&mut w, "two");
        assert_eq!(at(&w), 0);
        w.click("tick-1");
        settle(&mut w, "reopened");
        assert_eq!(at(&w), 1);
        w.click("review-line-0");
        w.click("tick-0");
        w.click("tick-1");
        settle(&mut w, "one");
        settle(&mut w, "both");
        assert_eq!(at(&w), 2);
    }

    #[gpui::test]
    fn an_unrelated_snapshot_leaves_the_reader_alone_while_a_save_is_pending(
        cx: &mut TestAppContext,
    ) {
        let mut w = ReviewWindow::open(cx);
        w.click("done");
        let (request, text) = w.save().unwrap();
        let update = |w: &mut ReviewWindow, name: &str| {
            let draws = |w: &ReviewWindow| w.root.read_with(w.cx, |w, _| w.draw_counts());
            let before = draws(w);
            w.updates
                .send_modify(|v| Arc::make_mut(v).chrome.branch = name.into());
            w.cx.run_until_parked();
            let after = draws(w);
            assert!(after.root > before.root);
            assert_eq!(after.reader, before.reader, "{name}");
        };
        update(&mut w, "before the receipt or the document");
        w.push("saved", &text);
        w.root.read_with(w.cx, |w, _| {
            let (doc, edits) = (
                &w.view.documents["work"],
                w.answers.values().next().unwrap(),
            );
            assert!(edits.pending() && edits.drafts.values().all(|d| d.current("", doc)));
        });
        update(&mut w, "after the document");
        request.reply.send(Ok(Some("saved".into()))).unwrap();
        w.cx.run_until_parked();
        w.root.read_with(w.cx, |w, _| {
            assert!(
                w.answers
                    .values()
                    .all(|e| !e.pending() && e.drafts.is_empty())
            )
        });
        update(&mut w, "after the save");
    }

    #[gpui::test]
    fn a_decision_delivered_after_its_document_changed_saves_nothing(cx: &mut TestAppContext) {
        for replaced in [true, false] {
            let mut w = ReviewWindow::open(cx);
            let mut next = w.updates.borrow().clone();
            let doc = Arc::make_mut(&mut next).documents.get_mut("work").unwrap();
            Arc::make_mut(doc).hash = "new".into();
            w.cx.update(|_, cx| {
                let reader = w.root.read(cx).reader.clone();
                let press = Event::Press {
                    stamp: Stamp::new(&w.root.read(cx).view),
                    editor: Some(w.root.read(cx).editor_generation),
                    intent: Intent::Review("work".into(), "old".into(), Op::Pick("done".into())),
                    keyboard: false,
                };
                reader.update(cx, |_, cx| cx.emit(press));
                if replaced {
                    w.root.update(cx, |w, cx| w.receive(next, cx));
                }
            });
            assert_eq!(w.save().is_none(), replaced);
        }
    }

    #[gpui::test]
    fn a_viewport_report_refused_by_a_full_queue_is_sent_after_the_next_snapshot(
        cx: &mut TestAppContext,
    ) {
        let mut w = ReviewWindow::open(cx);
        assert!(!w.visible_lines().is_empty());
        w.root.read_with(
            w.cx,
            |w, _| {
                while w.commands.send(&w.view, Action::NewShell) {}
            },
        );
        w.push("longer", &format!("{TASKS}- [ ] Last\n"));
        while let Ok(command) = w.sent.try_recv() {
            assert!(matches!(command.action, Action::NewShell));
        }
        w.updates
            .send_modify(|v| Arc::make_mut(v).chrome.branch = "other".into());
        w.cx.run_until_parked();
        let report = w.sent.try_recv().unwrap();
        assert!(matches!(report.action, Action::Viewport(..)));
    }

    #[gpui::test]
    fn choosing_a_document_by_mouse_saves_the_open_note_before_opening_it(cx: &mut TestAppContext) {
        for repository in [false, true] {
            let mut w = ReviewWindow::open(cx);
            w.updates.send_modify(|v| {
                let chrome = &mut Arc::make_mut(v).chrome;
                let doc = v1::SessionDocument {
                    name: "Next".into(),
                    path: "next.md".into(),
                    ..Default::default()
                };
                if repository {
                    chrome.repository_documents = vec![v1::RepositoryDocuments {
                        name: "project".into(),
                        documents: vec![doc],
                    }];
                } else {
                    chrome.documents = vec![doc];
                }
            });
            w.note();
            w.cx.simulate_keystrokes("n o w");
            w.click("documents");
            if repository {
                w.click("repository-project");
            }
            assert!(w.save().is_none());
            w.click("document-next.md");
            let mut sent = Vec::new();
            while let Ok(command) = w.sent.try_recv() {
                match command.action {
                    Action::Review(_, Review::Save(text)) => sent.push(text),
                    Action::OpenDocument(path, None) => sent.push(path),
                    Action::Viewport(..) => (),
                    _ => panic!("only the save, the open and viewport reports are allowed"),
                }
            }
            let saved = TASKS.replace("First", "First — now");
            assert_eq!(
                sent,
                [saved.as_str(), "next.md"],
                "repository: {repository}"
            );
        }
    }

    #[gpui::test]
    fn rapid_reopen_waits_for_the_acknowledged_base_and_preserves_later_typing(
        cx: &mut TestAppContext,
    ) {
        let mut w = ReviewWindow::open(cx);
        w.click("done");
        let (first, done) = w.save().unwrap();
        w.click("open");
        w.note();
        w.cx.simulate_keystrokes("l a");
        assert!(w.save().is_none());
        first.reply.send(Ok(Some("mine".into()))).unwrap();
        assert!(w.save().is_none());
        w.push("mine", &done);
        let (second, reopened) = w.save().unwrap();
        assert_eq!(second.hash, "mine");
        assert_eq!(reopened, TASKS);

        w.push("old", &reopened);
        w.cx.simulate_keystrokes("t e");
        second.reply.send(Ok(Some("old".into()))).unwrap();
        assert!(w.save().is_none());
        w.cx.simulate_keystrokes("escape");
        let (third, blurred) = w.save().unwrap();
        assert_eq!(third.hash, "old");
        assert_eq!(blurred, TASKS.replace("First", "First — late"));
        w.push("note", &blurred);
        third.reply.send(Ok(Some("note".into()))).unwrap();
        assert_eq!(w.note(), "late");
        assert!(w.save().is_none());
    }

    #[gpui::test]
    fn a_replaced_document_cannot_save_preedit_or_receive_the_late_blur(cx: &mut TestAppContext) {
        let mut w = ReviewWindow::open(cx);
        w.note();
        w.cx.simulate_keystrokes("a");
        w.cx.update(|window, cx| {
            w.root.update(cx, |w, cx| {
                w.replace_and_mark_text_in_range(None, "候", None, window, cx)
            })
        });
        assert!(w.save().is_none());
        w.push("external", &TASKS.replace("First", "Removed"));
        assert!(w.save().is_none());
        w.cx.simulate_keystrokes("escape");
        w.click("copy-draft");
        assert_eq!(w.cx.read_from_clipboard().unwrap().text().unwrap(), "a");
        assert!(w.save().is_none());
    }

    // Catches two copies of an open note, where a click in one lands by the other's layout.
    #[gpui::test]
    fn a_note_on_a_rewritten_finding_is_drawn_once(cx: &mut TestAppContext) {
        let audit = "## Duplicated\n### F1 — One\nEvidence: So.\nTriage:\n";
        let mut w = ReviewWindow::open(cx);
        w.show("AUDIT", audit);
        w.click("finding-0");
        w.note();
        w.cx.simulate_keystrokes("a b c d e f");
        w.push("edited", &audit.replace("So.", "Not so."));
        let field = {
            w.at("review-field");
            w.cx.debug_bounds("review-field").unwrap()
        };
        let notice = w.at("copy-draft");
        assert!(field.bottom() < notice.y, "the field is below its notice");
        // The far end of the line is after the last letter.
        let end = gpui::point(field.right() - px(20.), field.top() + px(12.));
        w.cx.simulate_click(end, Default::default());
        w.cx.simulate_keystrokes("x");
        assert_eq!(
            w.root.read_with(w.cx, |w, _| w.query().to_owned()),
            "abcdefx"
        );
        // A composition in the notice outlives an update that leaves the document alone.
        let compose = |w: &mut ReviewWindow, text: &str, mark: bool| {
            w.cx.update(|window, cx| {
                w.root.update(cx, |w, cx| {
                    if mark {
                        w.replace_and_mark_text_in_range(None, text, None, window, cx)
                    } else {
                        w.replace_text_in_range(None, text, window, cx)
                    }
                })
            })
        };
        compose(&mut w, "か", true);
        w.updates
            .send_modify(|v| Arc::make_mut(v).chrome.branch = "other".into());
        w.cx.run_until_parked();
        compose(&mut w, "仮", false);
        w.click("copy-draft");
        let copied = w.cx.read_from_clipboard().unwrap().text().unwrap();
        assert_eq!(copied, "abcdefx仮");
    }

    // Catches a newer decision stranded when a save ends in another session.
    #[gpui::test]
    fn a_decision_waiting_behind_a_save_can_be_saved_after_a_switch(cx: &mut TestAppContext) {
        let mut w = ReviewWindow::open(cx);
        w.click("done");
        let (request, _) = w.save().unwrap();
        w.click("open");
        w.updates
            .send_modify(|v| Arc::make_mut(v).chrome.slug = "second".into());
        w.cx.run_until_parked();
        request.reply.send(Ok(Some("saved".into()))).unwrap();
        w.cx.run_until_parked();
        w.root.read_with(w.cx, |w, _| {
            let edits = &w.answers[&("first".to_owned(), "tasks.md".to_owned())];
            assert!(!edits.pending() && edits.retryable());
        });
    }

    // Catches a decision left with no way to save it when a send ends in another session.
    #[gpui::test]
    fn a_decision_made_during_a_send_can_be_saved_after_a_switch(cx: &mut TestAppContext) {
        // The send ends in the other session, or back in this one with the list not yet drawn.
        for returned in [false, true] {
            let mut w = ReviewWindow::open(cx);
            let key = ("first".to_owned(), "tasks.md".to_owned());
            w.cx.run_until_parked();
            w.root.update(w.cx, |w, _| {
                Arc::make_mut(w.answers.get_mut(&key).unwrap()).sending = true
            });
            w.click("done");
            assert!(w.save().is_none());
            let show = |w: &mut ReviewWindow, slug: &str, tab: &str| {
                w.updates.send_modify(|v| {
                    let v = Arc::make_mut(v);
                    v.chrome.slug = slug.into();
                    v.surfaces.selected = tab.into();
                    if v.surfaces.tabs.len() == 1 {
                        v.surfaces.tabs.push(v1::Tab {
                            id: "other".into(),
                            kind: "overview".into(),
                            ..Default::default()
                        });
                    }
                });
                w.cx.run_until_parked();
            };
            show(&mut w, "second", "other");
            if returned {
                show(&mut w, "first", "other");
            }
            w.root.update(w.cx, |w, cx| {
                let edits = Arc::make_mut(w.answers.get_mut(&key).unwrap());
                edits.sending = false;
                edits.message = Some("Send unconfirmed.");
                w.after_send(&key, cx);
                assert_eq!(w.answers[&key].message, Some("Send unconfirmed."));
            });
            show(&mut w, "first", "work");
            w.click("save-review");
            let (_, text) = w.save().unwrap();
            assert!(text.contains("[x] First"));
        }
    }

    // Catches a save given up because the file changed on its way to the daemon.
    #[gpui::test]
    fn a_save_overtaken_by_a_new_version_goes_again(cx: &mut TestAppContext) {
        let mut w = ReviewWindow::open(cx);
        w.click("done");
        let (request, text) = w.save().unwrap();
        let mut next = w.updates.borrow().as_ref().clone();
        Arc::make_mut(next.documents.get_mut("work").unwrap()).hash = "new".into();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let _guard = runtime.enter();
        let (identity, channel) = Identity::unreachable();
        let mut tasks = JoinSet::new();
        request.save(&identity, &channel, &next, text, &mut tasks);
        assert!(tasks.is_empty());
        assert!(w.save().is_none());
        w.push("new", &TASKS.replace("Next", "Changed"));
        let (_, text) = w.save().unwrap();
        assert!(text.contains("[x] First") && text.contains("Changed"));
    }

    // Catches typing cut off when the agent rewrites the question, and a note that cannot be copied.
    #[gpui::test]
    fn a_note_on_a_rewritten_question_stays_open_and_can_be_copied(cx: &mut TestAppContext) {
        let spec = "## Open questions\n\n### Q1 — When?\n\n- A. Now\n\nAnswer:\n\n### Q2 — Who?\n\nAnswer:\n";
        let mut w = ReviewWindow::open(cx);
        w.show("SPEC", spec);
        w.click("chapter-0");
        w.note();
        w.cx.simulate_keystrokes("a b");
        w.push("edited", &spec.replace("When", "Where"));
        w.at("copy-draft");
        w.cx.simulate_keystrokes("c");
        w.click("copy-draft");
        let copied = w.cx.read_from_clipboard().unwrap().text().unwrap();
        assert_eq!(copied, "abc");
        assert!(w.save().is_none());
    }

    #[gpui::test]
    fn returning_to_the_document_before_ack_does_not_resume_automatic_advance(
        cx: &mut TestAppContext,
    ) {
        let mut w = ReviewWindow::open(cx);
        w.note();
        w.cx.simulate_keystrokes("n");
        w.click("done");
        let (first, text) = w.save().unwrap();
        for selected in ["other", "work"] {
            w.updates.send_modify(|v| {
                let v = Arc::make_mut(v);
                if selected == "other" {
                    v.surfaces.tabs.push(v1::Tab {
                        id: "other".into(),
                        kind: "overview".into(),
                        ..Default::default()
                    });
                }
                v.surfaces.selected = selected.into();
            });
            w.cx.run_until_parked();
        }
        w.push("mine", &text);
        first.reply.send(Ok(Some("mine".into()))).unwrap();
        assert_eq!(w.note(), "n");
        assert!(w.save().is_none());
    }
}
