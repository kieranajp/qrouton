mod panel;
mod rpc;
#[cfg(test)]
pub(crate) mod tests;
mod ticket;

use crate::strings;
use crate::{
    picker::{Picker, Repositories, check_release},
    session::{DESKTOP, Mode, Rpc, State},
    session_menu::{Operation, Request},
    settings::Page,
    setup::Input,
    window::Workbench,
};
use gpui::{
    AnyElement, Context, Entity, EventEmitter, FocusHandle, KeyDownEvent, Window, prelude::*,
};
use qrouton_rpc::v1::{self, event::Payload, repository_service_client::RepositoryServiceClient};
use std::collections::HashMap;
use std::time::Duration;
use ticket::Source;
use tonic::Status;

#[derive(Default)]
pub(crate) struct Assembly {
    dialog: Option<Entity<Dialog>>,
    dismissed: Option<Picker>,
}

impl Assembly {
    pub(crate) fn claimed(&self, ticket: &str, cx: &gpui::App) -> bool {
        !ticket.is_empty()
            && self
                .dialog
                .as_ref()
                .is_some_and(|d| d.read(cx).seed.ticket == ticket)
    }

    pub fn visible(&self) -> bool {
        self.dialog.is_some()
    }

    pub(crate) fn panel(&self) -> Option<AnyElement> {
        self.dialog.clone().map(IntoElement::into_any_element)
    }

    /// Tells the form about the window it opens over. Returns the handle that holds its focus.
    pub(crate) fn stage(
        &self,
        space: crate::forms::Space,
        covered: bool,
        cx: &mut gpui::App,
    ) -> Option<FocusHandle> {
        let dialog = self.dialog.as_ref()?;
        Some(dialog.update(cx, |dialog, _| {
            dialog.stage.space = space;
            dialog.stage.covered = covered;
            dialog.frame.clone()
        }))
    }

    /// Asks the form to focus the control that last had it.
    pub(crate) fn refocus(&self, cx: &mut gpui::App) {
        if let Some(dialog) = &self.dialog {
            dialog.update(cx, |dialog, _| {
                let last = dialog.resting.take();
                dialog.focus = dialog.focus.take().or(last);
            });
        }
    }

    /// Whether a new session is half made.
    pub(crate) fn drafting(&self, cx: &gpui::App) -> bool {
        self.dialog
            .as_ref()
            .is_some_and(|dialog| dialog.read(cx).picker.is_none())
    }
}

impl Workbench {
    /// Has an open New session form ask again for the accounts.
    pub(crate) fn accounts_changed(&mut self, cx: &mut Context<Self>) {
        if let Some(dialog) = &self.assembly.dialog {
            dialog.update(cx, |dialog, cx| {
                dialog.stale = true;
                cx.notify();
            });
        }
    }

    pub(crate) fn assembly_can_close(
        &mut self,
        quit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(dialog) = self.assembly.dialog.clone() else {
            return true;
        };
        let state = dialog.read(cx);
        if state.picker.is_some() || !state.rpc.active() {
            return true;
        }
        let Some(handle) = window.window_handle().downcast::<Self>() else {
            return false;
        };
        dialog.update(cx, |dialog, cx| {
            dialog.window_close = Some((quit, handle));
            dialog.close(cx);
            cx.notify();
        });
        false
    }

    pub(crate) fn new_session(&mut self, ticket: String, cx: &mut Context<Self>) {
        if self.assembly.visible() {
            if !ticket.is_empty()
                && self
                    .assembly
                    .dialog
                    .as_ref()
                    .is_some_and(|d| d.read(cx).picker.is_some())
            {
                self.ticket = Some(ticket);
            }
            return;
        }
        self.open_assembly(None, cx);
    }

    pub(crate) fn add_repos(&mut self, cx: &mut Context<Self>) {
        let slug = self.view.chrome.slug.clone();
        if !slug.is_empty() {
            self.open_assembly(
                Some(Picker {
                    slug,
                    request: String::new(),
                }),
                cx,
            );
        }
    }

    pub(crate) fn switch_guided(&mut self, cx: &mut Context<Self>) {
        let switch = self.view.chrome.guided.clone().unwrap_or_default();
        if self.assembly.visible() || !matches!(&*switch.phase, "" | FAILED) {
            return;
        }
        if let Some(picker) = Picker::pending(&self.view.chrome) {
            self.open_assembly(Some(picker), cx);
        } else if !self.view.chrome.slug.is_empty() {
            self.add_repos(cx);
            if let Some(dialog) = &self.assembly.dialog {
                dialog.update(cx, |dialog, _| {
                    dialog.asks = true;
                    dialog.error = switch.error;
                    dialog.focus = Some(dialog.safe.clone());
                });
                if switch.phase == FAILED {
                    let slug = self.view.chrome.slug.clone();
                    self.apply_session(Request::new(slug, Operation::StopSwitch), cx);
                }
            }
        }
    }

    fn open_assembly(&mut self, picker: Option<Picker>, cx: &mut Context<Self>) {
        if self.view.mode != Mode::Normal
            || self.assembly.visible()
            || self.reports.visible()
            || !matches!(self.view.status, State::Connected)
        {
            return;
        }
        let Some(rpc) = self.view.rpc.clone() else {
            return;
        };
        let session_name = self
            .view
            .chrome
            .sessions
            .iter()
            .find(|r| r.slug == self.view.chrome.slug)
            .map(|r| r.name.clone())
            .unwrap_or_default();
        let dialog = cx.new(|cx| Dialog::new(rpc, picker, session_name, cx));
        cx.subscribe(&dialog, |this, dialog, _: &Closed, cx| {
            this.assembly.dismissed = dialog
                .read(cx)
                .picker
                .clone()
                .filter(|p| !p.request.is_empty());
            this.assembly.dialog = None;
            if dialog.read(cx).finished && dialog.read(cx).picker.is_none() {
                if let Some(origin) = &mut this.form_origin {
                    origin.control = None;
                }
                // The person asked for this session, so its terminal can have the keyboard.
                this.dismiss(cx);
                this.resume_typing();
            }
            if this.ticket.as_ref() == Some(&dialog.read(cx).seed.ticket) {
                this.ticket = None;
            }
            if let Some((quit, handle)) = dialog.read(cx).window_close {
                cx.defer(move |cx| {
                    _ = handle.update(cx, |this, window, cx| {
                        if this.allow_close(quit, window, cx) {
                            if quit {
                                cx.quit();
                            } else {
                                window.remove_window();
                            }
                        }
                    });
                });
            } else {
                this.offer_ticket(cx);
                this.assembly_sync(cx);
            }
            cx.notify();
        })
        .detach();
        cx.subscribe(&dialog, |_, _, manage: &Manage, cx| {
            let handle = manage.0;
            cx.defer(move |cx| {
                _ = handle.update(cx, |this, window, cx| {
                    this.open_settings(Some(Page::Agents), window, cx)
                });
            });
        })
        .detach();
        cx.subscribe(&dialog, |this, dialog, asked: &Asked, cx| {
            let slug = dialog.read(cx).slug().to_owned();
            let answer = this
                .commands
                .ask_for_summary(&this.view, slug, asked.0.clone());
            dialog.update(cx, |_, cx| {
                cx.spawn(async move |dialog, cx| {
                    let answer = answer.await.ok();
                    _ = dialog.update(cx, |dialog, cx| dialog.answered(answer, cx));
                })
                .detach();
            });
        })
        .detach();
        self.assembly.dialog = Some(dialog);
        self.make_way_for_form();
        cx.notify();
    }

    pub(crate) fn assembly_sync(&mut self, cx: &mut Context<Self>) {
        if self.view.mode != Mode::Normal || !matches!(self.view.status, State::Connected) {
            return;
        }
        let Some(rpc) = self.view.rpc.clone() else {
            return;
        };
        let current = Picker::pending(&self.view.chrome);
        if self.assembly.dismissed != current {
            self.assembly.dismissed = None;
        }
        if let Some(dialog) = &self.assembly.dialog {
            let state = dialog.read(cx);
            let expired = state.rpc.identity.instance != rpc.identity.instance
                || state
                    .picker
                    .as_ref()
                    .is_some_and(|p| !p.matches(&self.view.chrome));
            if (expired || !state.rpc.same_connection(&rpc))
                && let Some(pending) = &state.abort
            {
                pending.abort();
            }
            // The header follows a switch that has begun, whichever window asked for it.
            let begun = state.asks
                && (self.view.chrome.guided.as_ref()).is_some_and(|switch| switch.phase != FAILED);
            if expired || begun {
                self.assembly.dialog = None;
            } else {
                if !state.rpc.same_connection(&rpc) {
                    dialog.update(cx, |d, cx| {
                        d.rpc = rpc;
                        d.window_close = None;
                        d.fetching = false;
                        d.stale = true;
                        d.menu = None;
                        // Whatever was fetching went with the connection.
                        d.fetched &= !std::mem::take(&mut d.repos.refreshing);
                        d.abort = None;
                        d.preview_seq += 1;
                        let busy = d.busy.take();
                        if d.picker.is_some() {
                            if busy == Some(Busy::Asking) {
                                d.error = strings::MAYBE_ASKED.into();
                            }
                            if !d.ready || busy.is_some() {
                                d.load(cx);
                            }
                        } else if !d.finished {
                            d.uncertain |= busy == Some(Busy::Working);
                            if !d.uncertain {
                                d.ready = false;
                                d.error = crate::strings::RESUME_DRAFT.into();
                            }
                        }
                        cx.notify();
                    });
                }
                return;
            }
        }
        if current.is_some() && self.assembly.dismissed != current {
            self.open_assembly(current, cx);
        }
    }

    pub(crate) fn assembly_event(&mut self, payload: &Payload, cx: &mut Context<Self>) {
        if let Some(dialog) = &self.assembly.dialog {
            dialog.update(cx, |d, cx| {
                match payload {
                    Payload::RepositoryRefresh(update) => {
                        let current = d.highlight();
                        d.repos.refresh(update);
                        d.restore_highlight(current);
                    }
                    Payload::AssemblyProgress(update)
                        if d.busy == Some(Busy::Working) && update.session == d.slug() =>
                    {
                        d.progress.record(update);
                    }
                    _ => return,
                }
                cx.notify();
            });
        }
    }

    pub(crate) fn assembly_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(dialog) = &self.assembly.dialog {
            dialog.update(cx, |d, cx| d.key(event, window, cx));
        }
    }
}

#[cfg(test)]
impl Workbench {
    pub(crate) fn sample_draft(
        &mut self,
        name: &str,
        branch: &str,
        available: Vec<v1::Repository>,
        picked: &[&str],
        agent: bool,
        cx: &mut Context<Self>,
    ) {
        self.new_session(String::new(), cx);
        self.assembly.dialog.as_ref().unwrap().update(cx, |d, cx| {
            d.busy = None;
            d.ready = true;
            d.agent_step = agent;
            d.runners = vec![v1::Runner {
                id: "claude".into(),
                label: "Claude Code".into(),
                installed: true,
                ..Default::default()
            }];
            d.name.update(cx, |field, cx| field.set(name.into(), cx));
            d.preview = branch.into();
            d.repos.available = available;
            for id in picked {
                d.repos.toggle((*id).into());
            }
        });
    }

    pub(crate) fn sample_ticket(&mut self, github: bool, menu: bool, cx: &mut Context<Self>) {
        self.assembly.dialog.as_ref().unwrap().update(cx, |d, cx| {
            d.name.update(cx, |field, cx| field.set(String::new(), cx));
            let source = if github {
                Source::GitHub
            } else {
                Source::Linear
            };
            d.choose_source(source, cx);
            if menu {
                d.github = Some("harbour/payments-api".into());
                d.choose_issue_repo(d.issue_focus.clone(), cx);
            }
        });
    }

    pub(crate) fn sample_pick(&mut self, id: &str, cx: &mut Context<Self>) {
        let dialog = self.assembly.dialog.as_ref().unwrap();
        dialog.update(cx, |d, _| d.repos.toggle(id.into()));
    }

    pub(crate) fn sample_query(&mut self, query: &str, cx: &mut Context<Self>) {
        self.assembly.dialog.as_ref().unwrap().update(cx, |d, cx| {
            d.search.update(cx, |field, cx| field.set(query.into(), cx));
        });
    }

    /// A refresh that came to nothing, for this reason.
    pub(crate) fn sample_failed_refresh(&mut self, reason: &str, cx: &mut Context<Self>) {
        self.assembly.dialog.as_ref().unwrap().update(cx, |d, _| {
            d.repos.refreshing = false;
            d.repos.refresh_error = reason.into();
        });
    }

    /// Records news of a clone, then ends the attempt if it `failed`.
    pub(crate) fn sample_progress(
        &mut self,
        news: &[v1::AssemblyProgress],
        failed: bool,
        cx: &mut Context<Self>,
    ) {
        self.assembly.dialog.as_ref().unwrap().update(cx, |d, cx| {
            d.busy = Some(Busy::Working);
            for news in news {
                d.progress.record(news);
            }
            if failed {
                let error = news.last().unwrap().error.clone();
                d.complete(Err(Status::unknown(error)), cx);
            }
        });
    }

    pub(crate) fn sample_deleted_account(&mut self, cx: &mut Context<Self>) {
        self.assembly.dialog.as_ref().unwrap().update(cx, |d, _| {
            d.replaced = true;
        });
    }

    pub(crate) fn sample_refusal(&mut self, why: &str, cx: &mut Context<Self>) {
        let dialog = self.assembly.dialog.as_ref().unwrap();
        dialog.update(cx, |d, _| d.error = why.into());
    }

    pub(crate) fn sample_picker(
        &mut self,
        available: Vec<v1::Repository>,
        held: Vec<v1::HeldRepo>,
        cx: &mut Context<Self>,
    ) {
        self.assembly.dialog.as_ref().unwrap().update(cx, |d, _| {
            d.busy = None;
            d.ready = true;
            d.repos.available = available;
            d.repos.loaded(held);
        });
    }
}

/// A switch that ended without switching, as the daemon names it.
pub(crate) const FAILED: &str = "failed";

/// Asks this window to have the agent write its summary.
struct Asked(v1::PickerInput);
impl EventEmitter<Asked> for Dialog {}

struct Closed;
impl EventEmitter<Closed> for Dialog {}

/// Asks this window to open Settings on the accounts.
struct Manage(gpui::WindowHandle<Workbench>);
impl EventEmitter<Manage> for Dialog {}

#[derive(Clone, Copy, PartialEq)]
enum Busy {
    Loading,
    Checking,
    Working,
    Asking,
    Closing,
}

#[derive(Default)]
struct Progress(HashMap<String, Step>);

/// One repository's latest news, and how far it has come in this attempt.
#[derive(Clone, Default)]
struct Step {
    news: v1::AssemblyProgress,
    cloned: i32,
    /// How much of its bar is full, out of 100. It never falls.
    bar: i32,
}

/// How much of the bar cloning fills. Checking out holds it there.
const CLONED: i32 = 78;

impl Step {
    fn advance(&mut self, news: &v1::AssemblyProgress) {
        if news.status == "advanced" {
            let percent = news.percent.clamp(0, 100);
            self.cloned = self.cloned.max(match news.phase.as_str() {
                "Receiving objects" => percent * 9 / 10,
                "Resolving deltas" => 90 + percent / 10,
                _ => 0,
            });
        }
        self.bar = self.bar.max(match (&*news.step, &*news.status) {
            ("worktree", "completed") => 100,
            ("worktree", _) | ("mirror", "completed") => CLONED,
            _ => self.cloned * CLONED / 100,
        });
        self.news = news.clone();
    }

    fn ready(&self) -> bool {
        self.news.step == "worktree" && self.news.status == "completed"
    }

    fn status(&self) -> String {
        if self.news.status == "failed" {
            self.news.error.clone()
        } else if self.ready() {
            strings::READY.into()
        } else if self.news.step != "mirror" || self.news.status == "completed" {
            strings::CHECKING_OUT.into()
        } else if self.news.status == "advanced" {
            strings::cloning(self.cloned)
        } else {
            strings::CLONING.into()
        }
    }
}

impl Progress {
    fn start(&mut self) {
        self.0.clear();
    }

    fn record(&mut self, update: &v1::AssemblyProgress) {
        self.0
            .entry(update.repo.clone())
            .or_default()
            .advance(update);
    }

    fn failure(&self, id: &str) -> Option<&str> {
        self.0
            .get(id)
            .map(|step| &step.news)
            .filter(|p| p.status == "failed" && !p.error.is_empty())
            .map(|p| p.error.as_str())
    }
}

enum Menu {
    Owners,
    Runners,
    Bases(String, Option<Vec<String>>),
    /// The repository a ticket number belongs to, and what gets the keyboard back.
    Issue(FocusHandle),
}

struct Dialog {
    rpc: Rpc,
    picker: Option<Picker>,
    /// The person asked to switch, so the agent still has to be asked for its summary.
    asks: bool,
    seed: v1::AssemblySeed,
    repos: Repositories,
    /// Whether an empty list has been fetched without being asked.
    fetched: bool,
    name: Entity<Input>,
    description: Entity<Input>,
    branch: Entity<Input>,
    search: Entity<Input>,
    stage: crate::forms::Stage,
    /// Has focus while no control in the form does.
    frame: FocusHandle,
    focus: Option<FocusHandle>,
    /// The control in the form that last had focus.
    resting: Option<FocusHandle>,
    safe: FocusHandle,
    agent_focus: FocusHandle,
    accounts: Vec<v1::ProfileStatus>,
    /// The accounts changed, and this form has not asked for them since.
    stale: bool,
    /// The latest request for the accounts. Replies to older ones are dropped.
    asked: u64,
    /// The chosen account was deleted, and nobody has chosen another since.
    replaced: bool,
    window_close: Option<(bool, gpui::WindowHandle<Workbench>)>,
    uncertain: bool,
    query: String,
    highlighted: Option<usize>,
    session_name: String,
    owners_focus: FocusHandle,
    base_focus: std::cell::RefCell<std::collections::HashMap<String, FocusHandle>>,
    menu: Option<Menu>,
    menu_focus: crate::ui::MenuFocus,
    menu_scroll: gpui::ScrollHandle,
    first_item: FocusHandle,
    body_scroll: gpui::ScrollHandle,
    scroll: gpui::ScrollHandle,
    movement: Option<panel::Movement>,
    source: Source,
    github: Option<String>,
    issue_search: Entity<Input>,
    issue_focus: FocusHandle,
    ticket: String,
    fetching: bool,
    ticket_error: String,
    editing_branch: bool,
    prefixes: Vec<String>,
    prefix: usize,
    preview: String,
    preview_seq: u64,
    agent_step: bool,
    runners: Vec<v1::Runner>,
    runner: usize,
    guided: bool,
    busy: Option<Busy>,
    abort: Option<tokio::task::AbortHandle>,
    progress: Progress,
    error: String,
    ready: bool,
    finished: bool,
}

impl Dialog {
    fn new(rpc: Rpc, picker: Option<Picker>, session_name: String, cx: &mut Context<Self>) -> Self {
        let name = cx.new(|cx| Input::name(strings::SESSION_NAME, String::new(), cx));
        let description = cx.new(|cx| Input::description(strings::DESCRIPTION, String::new(), cx));
        let branch = cx.new(|cx| Input::new(strings::BRANCH, String::new(), cx));
        let search = cx.new(|cx| Input::search(strings::SEARCH_REPOS, cx));
        let issue_search = cx.new(|cx| Input::menu_search(strings::SEARCH_REPOS, cx));
        cx.observe(&issue_search, |this, _, cx| {
            this.menu_scroll.set_offset(Default::default());
            cx.notify();
        })
        .detach();
        for input in [&name, &branch] {
            cx.observe(input, |this, _, cx| {
                this.preview(cx);
                cx.notify();
            })
            .detach();
        }
        cx.observe(&search, |this, field, cx| {
            let q = field.read(cx).text();
            if this.query != q {
                this.query = q.into();
                this.movement = None;
                this.highlighted = Some(0);
                this.scroll.set_offset(Default::default());
                cx.notify();
            }
        })
        .detach();
        let focus = Some(
            if picker.is_some() { &search } else { &name }
                .read(cx)
                .focus
                .clone(),
        );
        let mut this = Self {
            rpc,
            picker,
            asks: false,
            seed: Default::default(),
            repos: Default::default(),
            fetched: false,
            name,
            description,
            branch,
            search,
            stage: Default::default(),
            frame: cx.focus_handle(),
            focus,
            resting: None,
            safe: cx.focus_handle().tab_stop(true),
            agent_focus: cx.focus_handle().tab_stop(true),
            accounts: Vec::new(),
            stale: false,
            asked: 0,
            replaced: false,
            window_close: None,
            uncertain: false,
            query: String::new(),
            highlighted: Some(0),
            session_name,
            owners_focus: cx.focus_handle().tab_stop(true),
            base_focus: Default::default(),
            first_item: cx.focus_handle().tab_stop(true),
            menu: None,
            menu_focus: Default::default(),
            menu_scroll: Default::default(),
            body_scroll: Default::default(),
            scroll: Default::default(),
            movement: None,
            source: Source::Name,
            github: None,
            issue_search,
            issue_focus: cx.focus_handle().tab_stop(true),
            ticket: String::new(),
            fetching: false,
            ticket_error: String::new(),
            editing_branch: false,
            prefixes: Vec::new(),
            prefix: 0,
            preview: String::new(),
            preview_seq: 0,
            agent_step: false,
            runners: Vec::new(),
            runner: 0,
            guided: true,
            busy: None,
            abort: None,
            progress: Progress::default(),
            error: String::new(),
            ready: false,
            finished: false,
        };
        cx.observe_self(Self::refresh_accounts).detach();
        this.load(cx);
        this
    }

    fn call<T: Send + 'static, F: Future<Output = Result<T, Status>> + Send + 'static>(
        &self,
        run: impl FnOnce(Rpc) -> F,
        finish: impl FnOnce(&mut Self, Result<T, Status>, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> tokio::task::AbortHandle {
        use crate::session::request::Failure;
        self.rpc.dispatch(cx, run, move |this, result, cx| {
            finish(
                this,
                result.map_err(|e| match e {
                    Failure::Service(status) => status,
                    Failure::Interrupted => Status::unavailable(crate::strings::INTERRUPTED),
                }),
                cx,
            )
        })
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        self.busy = Some(Busy::Loading);
        let generation = self.repos.generation;
        self.call(
            |rpc| async move {
                let list = RepositoryServiceClient::new(rpc.channel.clone())
                    .cached(rpc.identity.request(v1::RepositoryServiceCachedRequest {}))
                    .await?
                    .into_inner()
                    .repos;
                let owned = list.is_empty()
                    && crate::setup::load(rpc).await.is_ok_and(|settings| {
                        !settings.orgs.is_empty() || settings.pinned.is_some_and(|p| p.orgs)
                    });
                Ok((list, owned))
            },
            move |this, result, cx| {
                if generation == this.repos.generation {
                    match result {
                        Ok((list, owned)) => this.cached(list, owned, cx),
                        Err(error) => this.repos.refresh_error = error.message().into(),
                    }
                }
            },
            cx,
        );
        if let Some(picker) = self.picker.clone() {
            self.call(
                move |rpc| async move { picker.load(&rpc).await },
                |this, result, _| {
                    this.busy = None;
                    this.ready = result.is_ok();
                    match result {
                        Ok(fields) => {
                            this.preview = fields.branch;
                            this.repos.loaded(fields.repos);
                        }
                        Err(error) => this.error = error.message().into(),
                    }
                },
                cx,
            );
        } else {
            let connection = self.rpc.clone();
            self.call(
                rpc::begin,
                move |this, result, cx| {
                    this.busy = None;
                    this.ready = result.is_ok() && connection.active();
                    match result {
                        Ok(start) => {
                            let resumed = same_draft(&this.seed, &start.seed);
                            if !resumed && this.seed.generation > 0 {
                                this.reset_draft(cx);
                            }
                            this.seed = start.seed;
                            if !resumed {
                                this.prefixes = start.prefixes;
                                this.runners = start.runners;
                                if this.window_close.is_none() && !this.seed.ticket.is_empty() {
                                    this.fetch(this.seed.ticket.clone(), cx);
                                }
                            }
                        }
                        Err(error) => this.error = error.message().into(),
                    }
                    if this.window_close.is_some() {
                        this.close(cx);
                    }
                },
                cx,
            );
        }
    }

    /// Takes the saved list. An empty one is fetched, once, if there is an owner to ask about.
    fn cached(&mut self, list: Vec<v1::Repository>, owned: bool, cx: &mut Context<Self>) {
        let fetch = list.is_empty() && owned && !self.fetched && !self.repos.refreshing;
        let current = self.highlight();
        self.repos.available = list;
        self.restore_highlight(current);
        if fetch {
            self.fetched = true;
            self.refresh_repos(cx);
        }
    }

    fn refresh_repos(&mut self, cx: &mut Context<Self>) {
        self.repos.refreshing = true;
        self.repos.refresh_error.clear();
        self.call(
            |rpc| async move {
                RepositoryServiceClient::new(rpc.channel)
                    .refresh(rpc.identity.request(v1::RepositoryServiceRefreshRequest {}))
                    .await?;
                Ok(())
            },
            |d, result, _| {
                if let Err(error) = result {
                    d.repos.refreshing = false;
                    d.repos.refresh_error = error.message().into()
                }
            },
            cx,
        );
    }

    fn reset_draft(&mut self, cx: &mut Context<Self>) {
        for input in [&self.name, &self.description, &self.branch, &self.search] {
            input.update(cx, |field, cx| field.set(String::new(), cx));
        }
        self.repos.input = Default::default();
        self.ticket.clear();
        self.ticket_error.clear();
        self.github = None;
        self.choose_source(Source::Name, cx);
        self.editing_branch = false;
        self.menu = None;
        self.progress.start();
        self.movement = None;
        self.preview.clear();
        self.preview_seq += 1;
        self.runner = 0;
        self.prefix = 0;
        self.guided = true;
        self.accounts.clear();
        self.asked += 1;
        self.replaced = false;
        self.agent_step = false;
        self.focus = Some(self.name.read(cx).focus.clone());
        self.error =
            "The previous draft ended in another window. Review this new draft before continuing."
                .into();
    }

    /// Asks again once nothing else is going on, so a session being created keeps its account.
    fn refresh_accounts(&mut self, cx: &mut Context<Self>) {
        if !self.stale
            || !self.ready
            || self.busy.is_some()
            || self.uncertain
            || self.finished
            || self.picker.is_some()
        {
            return;
        }
        self.stale = false;
        self.asked += 1;
        let asked = self.asked;
        self.call(
            rpc::runners,
            move |this, result, cx| this.refreshed(asked, result, cx),
            cx,
        );
        self.load_accounts(cx);
    }

    fn refreshed(
        &mut self,
        asked: u64,
        result: Result<Vec<v1::Runner>, Status>,
        cx: &mut Context<Self>,
    ) {
        if self.asked != asked {
            return;
        }
        if self.busy.is_some() {
            self.stale = true;
            return;
        }
        let runners = match result {
            Ok(runners) if runners != self.runners => runners,
            Ok(_) => return,
            Err(error) => {
                if self.error.is_empty() {
                    self.error = error.message().into();
                }
                return;
            }
        };
        if matches!(self.menu, Some(Menu::Runners)) {
            self.dismiss_menu(cx);
        }
        let chosen = self.runners.get(self.runner);
        let kept = chosen.map(|r| {
            runners
                .iter()
                .position(|new| new.id == r.id && new.profile == r.profile)
        });
        self.replaced |= kept == Some(None);
        self.runner = kept.flatten().unwrap_or_default();
        self.runners = runners;
    }

    fn load_accounts(&mut self, cx: &mut Context<Self>) {
        use v1::profile_service_client::ProfileServiceClient;
        let asked = self.asked;
        self.call(
            |rpc| async move {
                Ok(ProfileServiceClient::new(rpc.channel)
                    .status(rpc.identity.request(v1::ProfileServiceStatusRequest {}))
                    .await?
                    .into_inner()
                    .statuses)
            },
            move |this, result, _| {
                if this.asked == asked {
                    this.accounts = result.unwrap_or_default();
                }
            },
            cx,
        );
    }

    fn draft(&self, cx: &gpui::App) -> v1::DraftInput {
        let runner = self.runners.get(self.runner);
        v1::DraftInput {
            name: self.name.read(cx).text().trim().into(),
            description: self.description.read(cx).text().into(),
            branch_description: self.branch.read(cx).text().trim().into(),
            entropy: self.seed.entropy.clone(),
            ticket: self.ticket.clone(),
            prefix: self.prefixes.get(self.prefix).cloned().unwrap_or_default(),
            repos: self.repos.input.repos.clone(),
            mode: if self.guided { "rpi" } else { "assistant" }.into(),
            runner: runner.map(|r| r.id.clone()).unwrap_or_default(),
            profile: runner.map(|r| r.profile.clone()).unwrap_or_default(),
        }
    }

    fn preview(&mut self, cx: &mut Context<Self>) {
        if self.picker.is_some()
            || !self.ready
            || self.busy.is_some()
            || self.uncertain
            || self.finished
        {
            return;
        }
        self.preview_seq += 1;
        let seq = self.preview_seq;
        let draft = self.draft(cx);
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(150))
                .await;
            _ = this.update(cx, |d, cx| {
                if d.preview_seq == seq && d.busy.is_none() {
                    d.call(
                        move |rpc| async move { rpc::preview(&rpc, draft).await },
                        move |d, result, _| {
                            if d.preview_seq == seq && d.busy.is_none() {
                                match result {
                                    Ok(branch) => d.preview = branch,
                                    Err(e) => d.error = e.message().into(),
                                }
                            }
                        },
                        cx,
                    );
                }
            });
        })
        .detach();
    }

    fn slug(&self) -> &str {
        self.picker
            .as_ref()
            .map_or_else(|| rpc::slug(&self.preview), |p| &p.slug)
    }

    fn next(&mut self, cx: &mut Context<Self>) {
        if self.busy.is_some() || self.fetching || !self.rpc.active() {
            return;
        }
        self.error.clear();
        self.menu = None;
        self.movement = None;
        if self.uncertain {
            self.busy = Some(Busy::Checking);
            let branch = self.preview.clone();
            self.call(move |rpc| rpc::reconcile(rpc, branch), Self::complete, cx);
            return;
        }
        if self.finished {
            self.close(cx);
            return;
        }
        if !self.ready {
            self.load(cx);
            return;
        }
        if self.asks {
            self.ask(DESKTOP.build, cx);
            return;
        }
        if let Some(picker) = self.picker.clone() {
            let input = self.repos.input.clone();
            if picker.request.is_empty() && input.repos.is_empty() && input.upgrades.is_empty() {
                self.error = "Choose a repository to add or edit.".into();
                return;
            }
            self.busy = Some(Busy::Working);
            self.progress.start();
            self.abort = Some(self.call(move |rpc| picker.confirm(rpc, input), Self::complete, cx));
            return;
        }
        let draft = self.draft(cx);
        if !self.agent_step
            && self.ticket.is_empty()
            && (self.source != Source::Name
                || draft.name.starts_with("https://")
                || draft.name.starts_with("http://"))
        {
            self.resolve(cx);
            return;
        }
        if self.agent_step && draft.runner.is_empty() {
            self.error = "Install a coding agent, then reopen New session.".into();
            return;
        }
        self.busy = Some(Busy::Checking);
        let check = draft.clone();
        let connection = self.rpc.clone();
        self.call(
            move |rpc| async move { rpc::check(&rpc, &check).await },
            move |d, result, cx| {
                d.busy = None;
                if d.window_close.is_some() {
                    d.close(cx);
                    return;
                }
                if !connection.active() {
                    d.error = "Connection changed. Review the session and try again.".into();
                    return;
                }
                match result {
                    Err(e) => d.error = e.message().into(),
                    Ok(branch) => {
                        d.preview = branch.clone();
                        if d.agent_step {
                            d.progress.start();
                            d.busy = Some(Busy::Working);
                            d.call(
                                move |rpc| rpc::create(rpc, draft, branch),
                                Self::complete,
                                cx,
                            );
                        } else {
                            d.agent_step = true;
                            d.focus = Some(if d.runners.is_empty() {
                                d.safe.clone()
                            } else {
                                d.agent_focus.clone()
                            });
                            d.load_accounts(cx);
                        }
                    }
                }
            },
            cx,
        );
    }

    fn ask(&mut self, build: &str, cx: &mut Context<Self>) {
        if let Err(error) = check_release(build, &self.rpc.identity.build, &self.rpc.machine) {
            self.error = error.message().into();
            return;
        }
        self.busy = Some(Busy::Asking);
        cx.emit(Asked(self.repos.input.clone()));
    }

    /// No answer, or a lost connection, can mean that the agent got the line.
    fn answered(&mut self, answer: Option<Result<(), Status>>, cx: &mut Context<Self>) {
        if self.busy != Some(Busy::Asking) {
            return;
        }
        let unsure = |error: &Status| {
            qrouton_rpc::transient(error)
                || matches!(
                    error.code(),
                    tonic::Code::DeadlineExceeded | tonic::Code::Cancelled
                )
        };
        self.complete(
            match answer {
                Some(Err(error)) if !unsure(&error) => Err(error),
                Some(Ok(())) => Ok(()),
                _ => Err(Status::unknown(strings::MAYBE_ASKED)),
            },
            cx,
        );
        cx.notify();
    }

    fn complete(&mut self, result: Result<(), Status>, cx: &mut Context<Self>) {
        self.abort = None;
        self.busy = None;
        match result {
            Ok(()) => {
                self.finished = true;
                self.close(cx);
            }
            Err(error) => {
                self.error = error.message().into();
                self.window_close = None;
                // A refusal can mean that the account has gone.
                self.stale = true;
                if self
                    .repos
                    .input
                    .repos
                    .iter()
                    .any(|pick| self.progress.failure(&pick.id).is_some())
                {
                    if self
                        .repos
                        .input
                        .repos
                        .iter()
                        .any(|p| self.progress.failure(&p.id) == Some(self.error.as_str()))
                    {
                        self.error.clear();
                    }
                    self.agent_step = false;
                    self.clear_query(cx);
                    self.scroll.set_offset(Default::default());
                }
                if self.picker.is_none() {
                    self.finished = error.code() == tonic::Code::AlreadyExists;
                    self.uncertain = error.code() == tonic::Code::Unavailable;
                    self.focus = Some(self.safe.clone());
                } else {
                    self.load(cx);
                }
            }
        }
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        self.busy = Some(Busy::Closing);
        let finish = |this: &mut Self, result: Result<(), Status>, cx: &mut Context<Self>| {
            this.busy = None;
            match result {
                Ok(()) => cx.emit(Closed),
                Err(error) => {
                    this.window_close = None;
                    this.error = error.message().into();
                }
            }
        };
        if let Some(picker) = self
            .picker
            .clone()
            .filter(|p| !self.finished && !p.request.is_empty())
        {
            self.call(move |rpc| picker.cancel(rpc), finish, cx);
        } else if self.seed.generation > 0 {
            let generation = self.seed.generation as u64;
            self.call(move |rpc| rpc::end(rpc, generation), finish, cx);
        } else {
            cx.emit(Closed);
        }
    }
}

fn same_draft(previous: &v1::AssemblySeed, next: &v1::AssemblySeed) -> bool {
    previous.generation > 0
        && next.generation > previous.generation
        && previous.entropy == next.entropy
        && previous.ticket == next.ticket
}

#[test]
fn reconnect_reuses_form_only_for_same_ticket_and_entropy_with_a_fresh_claim() {
    let seed = v1::AssemblySeed {
        generation: 1,
        ticket: "A".into(),
        entropy: "one".into(),
    };
    let mut next = seed.clone();
    assert!(!same_draft(&seed, &next));
    next.generation += 1;
    assert!(same_draft(&seed, &next));
    next.entropy = "two".into();
    assert!(!same_draft(&seed, &next));
    next.entropy = seed.entropy.clone();
    next.ticket = "B".into();
    assert!(!same_draft(&seed, &next));
}

// Catches a bar that empties between git's phases or at checkout, or starts a retry part full.
#[test]
fn a_clone_bar_never_goes_back() {
    let mut progress = Progress::default();
    let news = |step: &str, status: &str, phase: &str, percent| v1::AssemblyProgress {
        repo: "org/a".into(),
        step: step.into(),
        status: status.into(),
        phase: phase.into(),
        percent,
        ..Default::default()
    };
    let moving = |phase: &str, percent| news("mirror", "advanced", phase, percent);
    for (news, status, bar) in [
        (news("mirror", "started", "", 0), "Cloning", 0),
        (moving("Enumerating objects", 100), "Cloning, 0%", 0),
        (moving("Counting objects", 100), "Cloning, 0%", 0),
        (moving("Compressing objects", 100), "Cloning, 0%", 0),
        (moving("Receiving objects", 50), "Cloning, 45%", 35),
        (moving("Receiving objects", 100), "Cloning, 90%", 70),
        (moving("Resolving deltas", 0), "Cloning, 90%", 70),
        (moving("Resolving deltas", 100), "Cloning, 100%", 78),
        (moving("Checking connectivity", 3), "Cloning, 100%", 78),
        (moving("Receiving objects", 10), "Cloning, 100%", 78),
        (news("mirror", "completed", "", 0), "Checking out", 78),
        (news("worktree", "started", "", 0), "Checking out", 78),
        (news("worktree", "completed", "", 0), "Ready", 100),
    ] {
        progress.record(&news);
        let step = &progress.0["org/a"];
        let at = format!("{} {}", news.status, news.phase);
        assert_eq!((&*step.status(), step.bar), (status, bar), "{at}");
        assert_eq!(step.ready(), status == "Ready");
    }
    progress.start();
    progress.record(&news("mirror", "started", "", 0));
    assert_eq!(progress.0["org/a"].bar, 0);
}

#[test]
fn picker_interleaved_progress_keeps_each_failure_until_a_fresh_attempt() {
    let mut progress = Progress::default();
    for (repo, status, error) in [
        ("org/a", "started", ""),
        ("org/b", "failed", "denied"),
        ("org/a", "completed", ""),
    ] {
        progress.record(&v1::AssemblyProgress {
            repo: repo.into(),
            status: status.into(),
            error: error.into(),
            ..Default::default()
        });
    }
    assert_eq!(progress.failure("org/b"), Some("denied"));
    assert_eq!(progress.0["org/a"].news.status, "completed");
    assert_eq!(progress.failure("org/a"), None);
    progress.start();
    assert_eq!(progress.failure("org/b"), None);
}
