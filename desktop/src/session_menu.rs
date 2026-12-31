use crate::{
    commands::{Intent, Layer, Popup, SubmenuKind},
    session::Rpc,
    strings,
    tabs::Decision,
    theme::*,
    ui::{self, Control, MenuItem},
    window::Workbench,
};
use gpui::{Context, Div, Window, div, prelude::*};
use qrouton_rpc::v1::{self, session_service_client::SessionServiceClient};

#[derive(Clone, PartialEq)]
pub(crate) enum Operation {
    Reload,
    Unload,
    Profile(String),
    Clean,
    ShowFiles,
    Sticker,
    /// Takes the place this other session has.
    MoveTo(String),
    Add,
    Guided,
}

pub(crate) struct Request {
    pub slug: String,
    pub operation: Operation,
    pub check: Option<Check>,
}

/// The repositories with uncommitted changes, or why nobody knows.
type Check = Result<Vec<String>, String>;

/// Allows a deletion only where the dialog warned about everything that is there now.
fn may_delete(shown: Option<&Check>, now: &Check) -> Result<(), String> {
    match (shown, now) {
        (Some(Err(_)), Ok(found)) if !found.is_empty() => Err(strings::changes_found(found)),
        (Some(Err(_)), _) => Ok(()),
        (Some(Ok(shown)), Ok(found)) if shown == found => Ok(()),
        (_, Err(message)) => Err(message.clone()),
        _ => Err(strings::SESSION_CHANGED.into()),
    }
}

impl Request {
    pub fn ready(&self) -> bool {
        self.operation != Operation::Clean || self.check.is_some()
    }
    pub fn prompt(&self, name: &str) -> ui::Prompt {
        let (action, detail) = match self.operation {
            Operation::Clean => (
                "Clean up",
                "Its worktrees and session files will be deleted. Commits, branches and documents stay.",
            ),
            Operation::Profile(_) => (
                "Switch account",
                "Stops the agent, copies its saved conversation to the chosen account and resumes it there.",
            ),
            Operation::Unload => (
                "Stop session",
                "Stops the agent and running tabs. You can resume this session later.",
            ),
            _ => (
                "Reload",
                "Stops the agent and its running tabs, then resumes the saved conversation.",
            ),
        };
        let clean = self.operation == Operation::Clean;
        let dirty = clean && matches!(&self.check,Some(Ok(repos)) if !repos.is_empty());
        ui::Prompt {
            title: if clean {
                format!("Clean up {name}?")
            } else {
                format!("{action} · {name}?")
            },
            detail,
            id: "apply-session",
            action: if dirty {
                "Clean up and lose them"
            } else {
                action
            },
            safe: if clean { "Keep it" } else { "Cancel" },
        }
    }

    pub fn warning(&self, session: &v1::SessionRow) -> Option<Div> {
        (self.operation == Operation::Clean).then(|| {
            column()
                .children(ui::still_working(working(session.summary.as_ref())))
                .child(ui::cleanup_status(self.check.as_ref()))
        })
    }
}

/// Agents at work in a session. The main agent counts as active even at its prompt.
fn working(summary: Option<&v1::AgentSummary>) -> i32 {
    let Some(summary) = summary.filter(|summary| summary.running) else {
        return 0;
    };
    let main = matches!(
        summary.state.as_str(),
        "" | "working" | "waiting_agents" | "needs_you"
    );
    (summary.active - 1).max(0) + i32::from(main)
}

impl Rpc {
    async fn dirty(&self, slug: String) -> Result<Vec<String>, tonic::Status> {
        Ok(SessionServiceClient::new(self.channel.clone())
            .uncommitted(self.identity.request(v1::SessionServiceUncommittedRequest {
                slug,
                ..Default::default()
            }))
            .await?
            .into_inner()
            .repositories)
    }
    async fn execute(&self, req: Request) -> Result<(), tonic::Status> {
        let mut client = SessionServiceClient::new(self.channel.clone());
        let id = &self.identity;
        let slug = req.slug;
        match req.operation {
            Operation::Reload => {
                client
                    .reload(id.request(v1::SessionServiceReloadRequest { slug }))
                    .await?;
            }
            Operation::Unload => {
                client
                    .unload(id.request(v1::SessionServiceUnloadRequest { slug }))
                    .await?;
            }
            Operation::Profile(profile) => {
                client
                    .switch_profile(
                        id.request(v1::SessionServiceSwitchProfileRequest { slug, profile }),
                    )
                    .await?;
            }
            Operation::Sticker => {
                client
                    .cycle_sticker(id.request(v1::SessionServiceCycleStickerRequest { slug }))
                    .await?;
            }
            Operation::MoveTo(target_slug) => {
                client
                    .reorder(id.request(v1::SessionServiceReorderRequest { slug, target_slug }))
                    .await?;
            }
            Operation::ShowFiles if self.machine.here().is_none() => {
                return Err(tonic::Status::failed_precondition(strings::ELSEWHERE));
            }
            Operation::ShowFiles => {
                client
                    .reveal(id.request(v1::SessionServiceRevealRequest { slug }))
                    .await?;
            }
            Operation::Clean => {
                let now = self.dirty(slug.clone()).await;
                let now = now.map_err(|e| e.message().to_string());
                may_delete(req.check.as_ref(), &now).map_err(tonic::Status::aborted)?;
                if !self.active() {
                    return Err(tonic::Status::aborted(strings::SESSION_CHANGED));
                }
                client
                    .cleanup(id.request(v1::SessionServiceCleanupRequest {
                        slug,
                        ..Default::default()
                    }))
                    .await?;
            }
            _ => (),
        }
        Ok(())
    }
}

impl Workbench {
    pub(crate) fn profiles(&self, runner: &str) -> &[v1::Profile] {
        self.view
            .chrome
            .profiles
            .iter()
            .find(|g| g.runner == runner)
            .map_or(&[], |g| g.profiles.as_slice())
    }

    pub(crate) fn session_menu(&self, slug: &str, identity: bool, cx: &Context<Self>) -> Div {
        let chrome = &self.view.chrome;
        let row = chrome.sessions.iter().find(|row| row.slug == slug);
        let item = |label: &str, glyph, op: Operation| {
            let kind = if op == Operation::Clean {
                MenuItem::Destructive
            } else {
                MenuItem::Action
            };
            let show = op == Operation::ShowFiles && identity;
            let enabled = row.is_some_and(|r| match &op {
                Operation::Unload => !r.terminal.is_empty(),
                Operation::MoveTo(target) => *target != r.slug,
                _ => true,
            }) || show && !chrome.root.is_empty();
            let control = Control::menu_icon(
                if show {
                    "show-files".into()
                } else {
                    format!("session-{label}")
                },
                label,
                glyph,
                kind,
                None,
                enabled,
            );
            self.bind_in(
                Layer::Menu,
                control,
                if show {
                    Intent::RevealWorkspace
                } else {
                    Intent::Session(slug.into(), op)
                },
                cx,
            )
        };
        // At an end of the list the session has nowhere to go but its own place.
        let step = |label, glyph, by: isize| {
            let at = chrome.sessions.iter().position(|row| row.slug == slug);
            let to = at.and_then(|at| chrome.sessions.get(at.checked_add_signed(by)?));
            let to = to.map_or(slug, |row| &row.slug);
            item(label, glyph, Operation::MoveTo(to.into()))
        };
        let here = self.view.machine.here().is_some();
        let show = || here.then(|| item("Show files", Icon::Folder, Operation::ShowFiles));
        let mut menu = column();
        if identity {
            let copied = |branch| matches!(&self.copied,Some((crate::commands::Copied::Value(which),_)) if *which==branch);
            if !chrome.branch.is_empty() {
                menu = menu.child(self.bind_in(
                    Layer::Menu,
                    Control::copy_value("copy-branch", "Branch", &chrome.branch, copied(true)),
                    Intent::CopyBranch,
                    cx,
                ));
            }
            let folder = dirs::home_dir()
                .filter(|_| here)
                .and_then(|home| {
                    std::path::Path::new(&chrome.root)
                        .strip_prefix(home)
                        .ok()
                        .map(|p| format!("~/{}", p.display()))
                })
                .unwrap_or_else(|| chrome.root.clone());
            menu = menu
                .child(self.bind_in(
                    Layer::Menu,
                    Control::copy_value("copy-workspace", "Folder", &folder, copied(false)),
                    Intent::CopyWorkspace,
                    cx,
                ))
                .child(ui::separator())
                .children(show());
        }
        menu = menu.child(item("Reload", Icon::Refresh, Operation::Reload));
        let profiles = row.map_or(&[][..], |row| self.profiles(&row.runner));
        let current = row.map_or("", |r| r.profile.as_str());
        let label = profiles.iter().find(|p| p.id == current).map_or(
            if current.is_empty() {
                "Default"
            } else {
                current
            },
            |p| p.label.as_str(),
        );
        let kind = SubmenuKind::Profiles;
        let enabled = !profiles.is_empty() || !current.is_empty();
        let mut switch = Control::menu_icon(
            kind.id(),
            "Switch profile",
            Icon::Profile,
            MenuItem::Submenu,
            Some(label.into()),
            enabled,
        );
        if enabled && let Some(child) = self.popup.as_ref().and_then(Popup::child) {
            let mut options = column();
            for (id, label) in std::iter::once(("", "Default"))
                .chain(profiles.iter().map(|p| (p.id.as_str(), p.label.as_str())))
            {
                let active = current == id;
                let choice =
                    Control::menu_row(format!("profile-{id}"), label.to_owned()).content(|el| {
                        el.aria_selected(active)
                            .child(
                                div()
                                    .size(units(15.))
                                    .flex_none()
                                    .when(active, |d| d.child(icon(Icon::Done, BLUE).size_full())),
                            )
                            .child(ui::menu_label(label.to_owned()))
                    });
                options = options.child(if active {
                    choice.inert()
                } else {
                    self.bind_in(
                        Layer::Menu,
                        choice,
                        Intent::Session(slug.into(), Operation::Profile(id.into())),
                        cx,
                    )
                });
            }
            switch = switch.submenu(168., options, &child.scroll);
        }
        menu = menu
            .child(if enabled {
                self.bind_in(Layer::Menu, switch, Intent::Submenu(kind), cx)
            } else {
                switch.disabled()
            })
            .child(item("Unload", Icon::Stop, Operation::Unload));
        if !identity {
            menu = menu
                .children(show())
                .child(ui::separator())
                .child(step("Move up", Icon::Up, -1))
                .child(step("Move down", Icon::Down, 1));
        }
        menu.child(ui::separator())
            .child(item("Clean up…", Icon::Bin, Operation::Clean))
    }

    pub(crate) fn session_operation(
        &mut self,
        slug: String,
        operation: Operation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.popup = None;
        let Some(rpc) = self.view.rpc.clone() else {
            return;
        };
        if operation == Operation::Add {
            self.add_repos(cx);
            return;
        }
        if operation == Operation::Guided {
            self.switch_guided(cx);
            return;
        }
        let request = Request {
            slug: slug.clone(),
            operation: operation.clone(),
            check: None,
        };
        if matches!(
            operation,
            Operation::Sticker | Operation::ShowFiles | Operation::MoveTo(_)
        ) {
            self.apply_session(request, cx);
            return;
        }
        let keep = self.confirm_session(request, window, cx);
        if operation == Operation::Clean {
            let task = rpc
                .runtime
                .clone()
                .spawn(async move { rpc.dirty(slug).await.map_err(|e| e.message().to_string()) });
            cx.spawn(async move |this, cx| {
                let result = task.await.unwrap_or_else(|e| Err(e.to_string()));
                let _ = this.update(cx, |this, cx| {
                    if let Some(dialog) = &mut this.confirm
                        && dialog.keep == keep
                        && let Decision::Session(req) = &mut dialog.action
                    {
                        req.check = Some(result);
                        cx.notify();
                    }
                });
            })
            .detach();
        }
    }
    fn confirm_session(
        &mut self,
        request: Request,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::FocusHandle {
        self.confirm_action(Decision::Session(request), cx);
        let keep = self.confirm.as_ref().unwrap().keep.clone();
        keep.focus(window, cx);
        keep
    }

    pub(crate) fn apply_session(&mut self, request: Request, cx: &mut Context<Self>) {
        if !request.ready() {
            return;
        }
        let Some(rpc) = self.view.rpc.clone() else {
            return;
        };
        let slug = request.slug.clone();
        #[cfg(test)]
        self.asked.push((slug.clone(), request.operation.clone()));
        let task = rpc
            .runtime
            .clone()
            .spawn(async move { rpc.execute(request).await });
        cx.spawn(async move |this, cx| {
            if let Err(message) = task
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r.map_err(|e| e.message().to_string()))
            {
                let _ = this.update(cx, |this, cx| {
                    this.warning = Some(format!("{slug} · {message}"));
                    cx.notify();
                });
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        commands::Destination,
        session::{self, Mode, State, View},
    };
    use gpui::TestAppContext;
    use std::{path::PathBuf, sync::Arc};
    // Catches an agent waiting at its prompt being called busy.
    #[test]
    fn clean_up_counts_only_agents_that_are_working() {
        for (running, state, active, expected) in [
            (true, "working", 1, 1),
            (true, "needs_you", 1, 1),
            (true, "waiting_agents", 3, 3),
            (true, "", 1, 1),
            (true, "your_turn", 1, 0),
            (true, "idle", 1, 0),
            (true, "waiting", 1, 0),
            (true, "idle", 3, 2),
            (true, "failed", 0, 0),
            (false, "working", 2, 0),
        ] {
            let summary = v1::AgentSummary {
                running,
                state: state.into(),
                active,
                ..Default::default()
            };
            assert_eq!(working(Some(&summary)), expected, "{state} {active}");
        }
        assert_eq!(working(None), 0);
    }

    #[gpui::test]
    fn cleanup_blocks_typing_and_targets_the_original_slug_until_it_disappears(
        cx: &mut TestAppContext,
    ) {
        let (commands, _, _task) = session::channels(PathBuf::new().into(), Mode::Fixture);
        let mut view = View {
            status: State::Connected,
            ..Default::default()
        };
        view.chrome.slug = "first".into();
        view.chrome.sessions = ["first", "second"]
            .map(|slug| v1::SessionRow {
                slug: slug.into(),
                name: slug.into(),
                summary: Some(v1::AgentSummary {
                    running: true,
                    active: 1,
                    ..Default::default()
                }),
                ..Default::default()
            })
            .to_vec();
        let (sender, updates) = tokio::sync::watch::channel(Arc::new(view));
        let (root, cx) =
            cx.add_window_view(|window, cx| Workbench::new(commands, updates, window, cx));
        cx.run_until_parked();
        for (i, check) in [
            None,
            Some(Err("offline".to_owned())),
            Some(Ok(vec![])),
            Some(Ok((0..40).map(|i| format!("repo-{i}")).collect())),
        ]
        .into_iter()
        .enumerate()
        {
            cx.update(|window, cx| {
                root.update(cx, |w, cx| {
                    let req = Request {
                        slug: "second".into(),
                        operation: Operation::Clean,
                        check,
                    };
                    assert_eq!(req.ready(), i >= 1);
                    let prompt = req.prompt("second");
                    assert_eq!(prompt.safe, "Keep it");
                    assert_eq!(prompt.action == "Clean up and lose them", i == 3);
                    w.confirm_session(req, window, cx);
                })
            });
            sender.send_modify(|view| Arc::make_mut(view).chrome.sessions.reverse());
            cx.run_until_parked();
            assert!(cx.debug_bounds("still-working").is_some());
            cx.update(|window, cx| {
                root.read_with(cx, |w, cx| {
                    let dialog = w.confirm.as_ref().unwrap();
                    assert!(dialog.keep.is_focused(window));
                    assert!(dialog.valid(w, cx));
                    assert!(matches!(&dialog.action,Decision::Session(r) if r.slug=="second"));
                    assert_eq!(w.address().destination, Destination::Blocked);
                })
            });
            if i == 3 {
                sender.send_modify(|view| {
                    Arc::make_mut(view)
                        .chrome
                        .sessions
                        .retain(|row| row.slug != "second")
                });
            } else {
                cx.simulate_keystrokes("enter");
                cx.simulate_event(gpui::KeyUpEvent {
                    keystroke: gpui::Keystroke::parse("enter").unwrap(),
                });
            }
            cx.run_until_parked();
            assert!(root.read_with(cx, |w, _| w.confirm.is_none()), "case {i}");
        }
    }

    // Catches listed work deleted after a failed second check, and newly found work deleted
    // without a word.
    #[test]
    fn clean_up_deletes_only_what_the_dialog_warned_about() {
        let found = |names: &[&str]| Ok(names.iter().map(|n| (*n).to_owned()).collect());
        let failed = || Err("offline".to_owned());
        let one =
            "harbour/api has uncommitted changes, so nothing was deleted. Choose Clean up again.";
        let many = "3 repositories have uncommitted changes, so nothing was deleted. Choose Clean up again.";
        for (shown, now, refusal) in [
            (Some(failed()), failed(), None),
            (Some(failed()), found(&[]), None),
            (Some(failed()), found(&["harbour/api"]), Some(one)),
            (Some(failed()), found(&["a", "b", "c"]), Some(many)),
            (Some(found(&[])), found(&[]), None),
            (Some(found(&["a"])), found(&["a"]), None),
            (
                Some(found(&[])),
                found(&["a"]),
                Some(strings::SESSION_CHANGED),
            ),
            (
                Some(found(&["a"])),
                found(&["a", "b"]),
                Some(strings::SESSION_CHANGED),
            ),
            (
                Some(found(&["a"])),
                found(&[]),
                Some(strings::SESSION_CHANGED),
            ),
            (Some(found(&[])), failed(), Some("offline")),
            (Some(found(&["a"])), failed(), Some("offline")),
            (None, found(&[]), Some(strings::SESSION_CHANGED)),
            (None, failed(), Some("offline")),
        ] {
            assert_eq!(
                may_delete(shown.as_ref(), &now).err().as_deref(),
                refusal,
                "{shown:?} then {now:?}"
            );
        }
    }

    // Catches a delete sent on a connection that has since been replaced.
    #[test]
    fn clean_up_deletes_nothing_once_its_connection_is_replaced() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        for replaced in [true, false] {
            let rpc = if replaced {
                let _guard = runtime.enter();
                Rpc::idle(Default::default())
            } else {
                Rpc::unreachable(&runtime)
            };
            let request = Request {
                slug: "first".into(),
                operation: Operation::Clean,
                check: Some(Err("offline".into())),
            };
            let refused = runtime.block_on(rpc.execute(request)).unwrap_err();
            assert_eq!(refused.message() == strings::SESSION_CHANGED, replaced);
        }
    }

    // Catches a disabled key, the wrong words, and an Enter that deletes.
    #[gpui::test]
    fn a_failed_check_warns_and_leaves_enter_on_keep_it(cx: &mut TestAppContext) {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let (commands, _, _task) = session::channels(PathBuf::new().into(), Mode::Fixture);
        let mut view = View {
            status: State::Connected,
            rpc: Some(Rpc::unreachable(&runtime)),
            ..Default::default()
        };
        view.chrome.sessions.push(v1::SessionRow {
            slug: "second".into(),
            name: "second".into(),
            ..Default::default()
        });
        let (_sender, updates) = tokio::sync::watch::channel(Arc::new(view));
        let (root, cx) =
            cx.add_window_view(|window, cx| Workbench::new(commands, updates, window, cx));
        cx.simulate_accessibility_activation();
        for enter in [true, false] {
            root.update_in(cx, |w, window, cx| {
                let request = Request {
                    slug: "second".into(),
                    operation: Operation::Clean,
                    check: None,
                };
                w.confirm_session(request, window, cx);
            });
            let look = |cx: &mut gpui::VisualTestContext| {
                cx.run_until_parked();
                cx.update(|window, cx| {
                    window.draw(cx).clear(cx);
                    let dialog = root.read(cx).confirm.as_ref().unwrap();
                    assert!(dialog.keep.is_focused(window));
                    window.debug_a11y_tree_json().unwrap()
                })
            };
            assert!(!look(cx).contains(strings::CHANGES_UNKNOWN));
            let clean = cx.debug_bounds("apply-session").unwrap().center();
            cx.simulate_click(clean, Default::default());
            assert!(root.read_with(cx, |w, _| w.confirm.is_some() && w.asked.is_empty()));
            root.update(cx, |w, cx| {
                let Decision::Session(request) = &mut w.confirm.as_mut().unwrap().action else {
                    panic!("another dialog is open");
                };
                request.check = Some(Err("index file corrupt".into()));
                assert_eq!(request.prompt("second").action, "Clean up");
                cx.notify();
            });
            let shown = look(cx);
            assert!(shown.contains(
                "Couldn’t check for uncommitted files. Any that are there will be lost."
            ));
            assert!(!shown.contains("index file corrupt"));
            if enter {
                cx.simulate_keystrokes("enter");
                cx.simulate_event(gpui::KeyUpEvent {
                    keystroke: gpui::Keystroke::parse("enter").unwrap(),
                });
            } else {
                let clean = cx.debug_bounds("apply-session").unwrap().center();
                cx.simulate_click(clean, Default::default());
            }
            root.read_with(cx, |w, _| {
                assert!(w.confirm.is_none());
                assert_eq!(w.asked.is_empty(), enter);
            });
        }
        root.read_with(cx, |w, _| {
            assert!(w.asked == [("second".to_owned(), Operation::Clean)]);
        });
    }

    // Catches Show files left in a menu, or refused only where it is drawn.
    #[gpui::test]
    fn a_remote_window_has_no_show_files_in_either_menu_and_refuses_it(cx: &mut TestAppContext) {
        use crate::{commands::Shortcut, machine::Machine};
        let runtime = tokio::runtime::Runtime::new().unwrap();
        for (machine, shown) in [(Machine::default(), true), (Machine::away("forge"), false)] {
            let (commands, _, _task) = session::channels(PathBuf::new().into(), Mode::Normal);
            let rpc = Rpc::away(&runtime, machine.clone());
            let request = || Request {
                slug: "first".into(),
                operation: Operation::ShowFiles,
                check: None,
            };
            let refused = runtime.block_on(rpc.execute(request())).unwrap_err();
            assert_eq!(refused.message() == strings::ELSEWHERE, !shown);
            let mut view = View {
                status: State::Connected,
                rpc: Some(rpc),
                machine,
                ..Default::default()
            };
            view.chrome.slug = "first".into();
            view.chrome.root = dirs::home_dir().unwrap().to_str().unwrap().into();
            view.chrome.sessions.push(v1::SessionRow {
                slug: "first".into(),
                ..Default::default()
            });
            let (_sender, updates) = tokio::sync::watch::channel(Arc::new(view));
            let (root, cx) =
                cx.add_window_view(|window, cx| Workbench::new(commands, updates, window, cx));
            for (open, control) in [
                (Intent::Identity, "show-files"),
                (Intent::SessionMenu("first".into()), "session-Show files"),
            ] {
                root.update_in(cx, |w, window, cx| w.run(open, window, cx));
                cx.run_until_parked();
                cx.update(|window, cx| window.draw(cx).clear(cx));
                assert!(cx.debug_bounds("session-Reload").is_some());
                assert_eq!(cx.debug_bounds(control).is_some(), shown, "{control}");
                let still_open = |w: &Workbench| w.popup.is_some();
                for action in [
                    Intent::RevealWorkspace,
                    Intent::Session("first".into(), Operation::ShowFiles),
                ] {
                    if !shown {
                        root.update_in(cx, |w, window, cx| w.run(action, window, cx));
                        assert!(root.read_with(cx, |w, _| still_open(w)), "the action ran");
                    }
                }
                root.update_in(cx, |w, window, cx| w.close_popup(window, cx));
            }
            root.update_in(cx, |w, window, cx| {
                w.invoke(Shortcut::SessionActions, window, cx)
            });
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear(cx));
            assert_eq!(cx.debug_bounds("session-Show files").is_some(), shown);
        }
    }
}
