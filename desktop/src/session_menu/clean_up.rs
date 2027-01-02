use super::{Operation, Request};
use crate::{
    commands::{Intent, Layer},
    session::{Rpc, State},
    strings::{self, clean_up as words},
    tabs::Decision,
    theme::*,
    ui::{self, Control},
    window::Workbench,
};
use gpui::{Context, Div, Role, div, prelude::*, rgb};
use qrouton_rpc::v1::{self, session_service_client::SessionServiceClient};
use std::collections::HashSet;
use tonic::{Code, Status};

const ROW: f32 = 31.;
/// How many files are listed outright, before each repository folds to one row.
const FEW: i32 = 8;

/// What a clean up would lose, as one check found it.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Found {
    pub repositories: Vec<String>,
    pub changes: Vec<v1::UncommittedRepository>,
    pub unchecked: Vec<String>,
    /// Empty from a daemon that names repositories only and doesn't check again.
    pub state: String,
}

impl Found {
    fn total(&self) -> i32 {
        self.changes.iter().map(|repo| repo.total).sum()
    }
}

/// What a check found, or why nobody knows.
pub(crate) type Check = Result<Found, String>;

#[derive(Default)]
pub(crate) enum Stage {
    /// Checking, or waiting for an answer once `Request::check` is there.
    #[default]
    Asking,
    Cleaning,
    /// The connection went during a clean up, which may still finish.
    Lost,
    Failed {
        reason: String,
        /// Nobody heard how it ended, so the session may still go.
        unheard: bool,
    },
}

#[derive(Default)]
pub(crate) struct Progress {
    pub stage: Stage,
    pub name: String,
    /// Why the last try deleted nothing.
    pub notice: Option<String>,
    /// A clean up was sent, which can move the window to another session.
    pub tried: bool,
    /// Moves whenever the dialog asks something else.
    pub version: u64,
    open: HashSet<String>,
    rpc: Option<Rpc>,
}

impl Progress {
    pub(crate) fn turn(&mut self, stage: Stage) {
        self.stage = stage;
        self.version += 1;
    }

    /// Opens a repository's files, or folds them again.
    pub(crate) fn unfold(&mut self, name: &str) {
        if !self.open.remove(name) {
            self.open.insert(name.to_owned());
        }
    }
}

/// Allows a deletion only where the dialog warned about everything that is there now.
pub(super) fn may_delete(shown: Option<&Check>, now: &Check) -> Result<(), String> {
    match (shown, now) {
        (Some(Err(_)), Ok(found)) if !found.repositories.is_empty() => {
            Err(strings::changes_found(&found.repositories))
        }
        (Some(Err(_)), _) => Ok(()),
        // The daemon now lists files, and nobody was shown them.
        (Some(Ok(shown)), Ok(found)) if shown.state != found.state => {
            Err(strings::SESSION_CHANGED.into())
        }
        (Some(Ok(shown)), Ok(found)) if shown.repositories == found.repositories => Ok(()),
        (_, Err(message)) => Err(message.clone()),
        _ => Err(strings::SESSION_CHANGED.into()),
    }
}

/// The daemon's part in a clean up.
pub(super) trait Cleaner: Sync {
    fn uncommitted(&self, slug: String) -> impl Future<Output = Check> + Send;
    fn cleanup(
        &self,
        request: v1::SessionServiceCleanupRequest,
    ) -> impl Future<Output = Result<(), Status>> + Send;
    fn active(&self) -> bool;
}

impl Cleaner for Rpc {
    async fn uncommitted(&self, slug: String) -> Check {
        let request = v1::SessionServiceUncommittedRequest { slug, files: true };
        SessionServiceClient::new(self.channel.clone())
            .uncommitted(self.identity.request(request))
            .await
            .map(|reply| {
                let reply = reply.into_inner();
                Found {
                    repositories: reply.repositories,
                    changes: reply.changes,
                    unchecked: reply.unchecked,
                    state: reply.state,
                }
            })
            .map_err(|error| error.message().to_string())
    }
    async fn cleanup(&self, request: v1::SessionServiceCleanupRequest) -> Result<(), Status> {
        SessionServiceClient::new(self.channel.clone())
            .cleanup(self.identity.request(request))
            .await
            .map(drop)
    }
    fn active(&self) -> bool {
        Rpc::active(self)
    }
}

/// Deletes a session if it still holds only what `shown` says. A refusal is `Aborted`.
pub(super) async fn clean(on: &impl Cleaner, slug: String, shown: Check) -> Result<(), Status> {
    let mut request = v1::SessionServiceCleanupRequest {
        slug: slug.clone(),
        ..Default::default()
    };
    match &shown {
        Ok(found) if !found.state.is_empty() => request.state = found.state.clone(),
        // An older daemon ignores both fields and would delete without a look.
        _ => {
            let now = on.uncommitted(slug).await;
            may_delete(Some(&shown), &now).map_err(Status::aborted)?;
            request.unchecked = shown.is_err();
        }
    }
    if !on.active() {
        return Err(Status::aborted(strings::SESSION_CHANGED));
    }
    on.cleanup(request).await
}

/// Whether a call ended without the daemon saying how it went.
fn unheard(error: &Status, active: bool) -> bool {
    let answered = !error.details().is_empty()
        || active
            && std::error::Error::source(error).is_none()
            && matches!(error.code(), Code::Unknown | Code::Internal);
    qrouton_rpc::transient(error) && !answered
}

impl Request {
    pub fn cleaning(&self) -> bool {
        matches!(self.clean.stage, Stage::Cleaning)
    }

    /// Whether the dialog stays whatever the window shows behind it.
    pub fn stays(&self) -> bool {
        !matches!(self.clean.stage, Stage::Asking)
    }

    /// `listed` is whether the session is still there to try again.
    pub(super) fn clean_prompt(&self, name: &str, listed: bool) -> ui::Prompt {
        let loses = matches!(&self.check, Some(Ok(found)) if !found.repositories.is_empty());
        let mut prompt = ui::Prompt {
            title: format!("Clean up {name}?"),
            detail: words::DETAIL.into(),
            id: "apply-session",
            action: Some(if loses {
                words::LOSE_THEM
            } else {
                words::CLEAN_UP
            }),
            safe: words::KEEP_IT,
            destroys: true,
        };
        match &self.clean.stage {
            Stage::Asking => (),
            Stage::Cleaning => prompt.action = Some(words::CLEANING),
            Stage::Lost => {
                prompt.action = Some(words::CLEANING);
                prompt.safe = strings::CLOSE;
            }
            Stage::Failed { reason, .. } => {
                prompt.title = words::failed(name);
                prompt.detail = reason.clone().into();
                prompt.action = listed.then_some(strings::TRY_AGAIN);
                if !listed {
                    prompt.safe = strings::CLOSE;
                }
            }
        }
        prompt
    }
}

fn alert(id: &'static str, text: String) -> Div {
    div().child(
        div()
            .id(id)
            .role(Role::Alert)
            .aria_label(text.clone())
            .text_color(rgb(GOLD))
            .child(text),
    )
}

/// Shows on one line every character that could hide or reorder part of a name.
fn legible(path: &str) -> String {
    path.chars().fold(String::new(), |mut text, c| {
        let unseen = matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}');
        if c.is_control() || unseen {
            text.extend(c.escape_default());
        } else {
            text.push(c);
        }
        text
    })
}

fn file(entry: &v1::UncommittedFile) -> impl IntoElement + use<> {
    let path = legible(&entry.path);
    CODE.apply(mono(row()))
        .id(gpui::SharedString::from(entry.path.clone()))
        .role(Role::ListItem)
        .aria_label(format!("{} {path}", entry.state))
        .flex_none()
        .items_start()
        .min_h(units(ROW))
        .py(units(6.5))
        .gap_0()
        .child(
            div()
                .flex_none()
                .w(units(68.))
                .text_color(rgb(DIM))
                .child(entry.state.clone()),
        )
        // A long path wraps, because its end is the part that names the file.
        .child(
            div()
                .flex_1()
                .min_w_0()
                .whitespace_normal()
                .text_color(rgb(TEXT))
                .child(path),
        )
}

/// Files under a name, with a line between each. Any left out are counted.
fn files(repo: &v1::UncommittedRepository) -> Div {
    let more = repo.total - repo.files.len() as i32;
    column()
        .children(repo.files.iter().enumerate().map(|(i, entry)| {
            column()
                .flex_none()
                .when(i > 0, |d| d.border_t_1().border_color(rgb(LINE)))
                .child(file(entry))
        }))
        .when(more > 0, |d| {
            d.child(
                CODE.apply(mono(row()))
                    .id("more-files")
                    .role(Role::ListItem)
                    .aria_label(words::and_more(more))
                    .flex_none()
                    .h(units(ROW))
                    .text_color(rgb(DIM))
                    .child(words::and_more(more)),
            )
        })
}

impl Workbench {
    fn clean_request(&mut self) -> Option<&mut Request> {
        match &mut self.confirm.as_mut()?.action {
            Decision::Session(request) if request.operation == Operation::Clean => Some(request),
            _ => None,
        }
    }

    pub(crate) fn asks_to_clean_up(&self) -> bool {
        matches!(&self.confirm, Some(dialog) if matches!(&dialog.action, Decision::Session(r) if r.operation == Operation::Clean))
    }

    pub(crate) fn cleaning_up(&self) -> bool {
        matches!(&self.confirm, Some(dialog) if matches!(&dialog.action, Decision::Session(r) if r.cleaning()))
    }

    fn listed(&self, slug: &str) -> bool {
        self.view.chrome.sessions.iter().any(|row| row.slug == slug)
    }

    /// Finds out what is there now, and then asks.
    pub(super) fn check_clean_up(&mut self, cx: &mut Context<Self>) {
        let Some(rpc) = self.view.rpc.clone() else {
            return;
        };
        let Some(request) = self.clean_request() else {
            return;
        };
        request.check = None;
        request.clean.turn(Stage::Asking);
        request.clean.open.clear();
        request.clean.rpc = Some(rpc.clone());
        let (slug, version) = (request.slug.clone(), request.clean.version);
        let keep = self.confirm.as_ref().map(|dialog| dialog.keep.clone());
        let task = rpc
            .runtime
            .clone()
            .spawn(async move { rpc.uncommitted(slug).await });
        cx.spawn(async move |this, cx| {
            let found = task.await.unwrap_or_else(|e| Err(e.to_string()));
            let _ = this.update(cx, |this, cx| {
                if this.confirm.as_ref().map(|dialog| &dialog.keep) == keep.as_ref()
                    && let Some(request) = this.clean_request()
                    && request.clean.version == version
                {
                    request.check = Some(found);
                    request.clean.turn(Stage::Asking);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// The dialog's first key: cleans up what was confirmed, or looks again after a failure.
    pub(crate) fn press_clean_up(&mut self, cx: &mut Context<Self>) {
        let Some(rpc) = self.view.rpc.clone() else {
            return;
        };
        let Some(request) = self.clean_request() else {
            return;
        };
        let stale = request
            .clean
            .rpc
            .as_ref()
            .is_some_and(|checked| !checked.same_connection(&rpc));
        let shown = match (&request.clean.stage, &request.check) {
            (Stage::Asking, Some(shown)) if !stale => shown.clone(),
            (Stage::Failed { .. }, _) | (Stage::Asking, Some(_)) => {
                request.clean.notice = None;
                return self.check_clean_up(cx);
            }
            _ => return,
        };
        request.clean.turn(Stage::Cleaning);
        request.clean.notice = None;
        request.clean.tried = true;
        request.clean.rpc = Some(rpc.clone());
        let slug = request.slug.clone();
        #[cfg(test)]
        self.asked.push((slug.clone(), Operation::Clean));
        let keep = self.confirm.as_ref().map(|dialog| dialog.keep.clone());
        let sent = rpc.clone();
        let task = rpc
            .runtime
            .spawn(async move { clean(&sent, slug, shown).await });
        cx.spawn(async move |this, cx| {
            let result = task
                .await
                .unwrap_or_else(|e| Err(Status::unknown(e.to_string())));
            let _ = this.update(cx, |this, cx| {
                if this.confirm.as_ref().map(|dialog| &dialog.keep) == keep.as_ref() {
                    this.cleaned_up(result, rpc.active(), cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn cleaned_up(
        &mut self,
        result: Result<(), Status>,
        active: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(request) = self.clean_request() else {
            return;
        };
        match result {
            Ok(()) => self.drop_confirm(cx),
            Err(error) if error.code() == Code::Aborted => {
                request.clean.notice = Some(error.message().into());
                self.check_clean_up(cx);
            }
            Err(error) if unheard(&error, active) => {
                request.clean.turn(Stage::Lost);
                self.settle_clean_up(cx);
            }
            Err(error) => request.clean.turn(Stage::Failed {
                reason: error.message().into(),
                unheard: false,
            }),
        }
        cx.notify();
    }

    /// Learns from the list how a clean up ended that nobody heard the end of.
    pub(crate) fn settle_clean_up(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.view.status, State::Connected) {
            return;
        }
        let rpc = self.view.rpc.clone();
        let Some(request) = self.clean_request() else {
            return;
        };
        let back = rpc.is_some_and(|rpc| {
            let sent = request.clean.rpc.as_ref();
            sent.is_none_or(|sent| !sent.same_connection(&rpc))
        });
        let waiting = match request.clean.stage {
            Stage::Lost => back,
            Stage::Failed { unheard, .. } => unheard,
            _ => false,
        };
        if !waiting {
            return;
        }
        let slug = request.slug.clone();
        if !self.listed(&slug) {
            self.drop_confirm(cx);
        } else if let Some(request) = self.clean_request()
            && matches!(request.clean.stage, Stage::Lost)
        {
            request.clean.turn(Stage::Failed {
                reason: words::UNHEARD.into(),
                unheard: true,
            });
        }
        cx.notify();
    }

    pub(crate) fn unfold(&mut self, name: &str, cx: &mut Context<Self>) {
        if let Some(request) = self.clean_request() {
            request.clean.unfold(name);
            cx.notify();
        }
    }

    pub(super) fn clean_warning(&self, request: &Request, cx: &Context<Self>) -> Option<Div> {
        if matches!(request.clean.stage, Stage::Failed { .. }) {
            return None;
        }
        let row = self.view.chrome.sessions.iter();
        let row = row
            .clone()
            .find(|row| row.slug == request.slug)
            .filter(|_| matches!(request.clean.stage, Stage::Asking));
        let working = row.map_or(0, |row| super::working(row.summary.as_ref()));
        Some(
            column()
                .children(ui::still_working(working))
                .children(
                    request
                        .clean
                        .notice
                        .clone()
                        .map(|text| alert("clean-up-refused", text).mt(units(12.))),
                )
                .child(self.losses(request, cx))
                .when(matches!(request.clean.stage, Stage::Lost), |d| {
                    d.child(alert("clean-up-lost", words::LOST.into()).mt(units(12.)))
                }),
        )
    }

    fn losses(&self, request: &Request, cx: &Context<Self>) -> Div {
        let area = column().mt(units(16.)).text_color(rgb(DIM));
        let found = match &request.check {
            None => return area.child(strings::CHECKING_CHANGES),
            Some(Err(_)) => {
                return area.child(alert("changes-unknown", strings::CHANGES_UNKNOWN.into()));
            }
            Some(Ok(found)) => found,
        };
        if found.repositories.is_empty() && found.unchecked.is_empty() {
            return area.child(strings::NO_CHANGES);
        }
        let heading = if found.changes.is_empty() {
            strings::CHANGES_LOST.into()
        } else {
            words::files_lost(found.total())
        };
        let list = column()
            .id("uncommitted-files")
            .role(Role::List)
            .aria_label(heading.clone())
            // Part of a row shows that a longer list scrolls.
            .max_h(units(8.5 * ROW))
            .overflow_y_scroll();
        let list = if found.changes.is_empty() {
            list.children(found.repositories.iter().map(|name| {
                CODE.apply(mono(row()))
                    .flex_none()
                    .h(units(ROW))
                    .px(units(12.))
                    .text_color(rgb(TEXT))
                    .child(div().min_w_0().truncate().child(name.clone()))
            }))
        } else if found.total() <= FEW {
            list.px(units(12.))
                .py(units(4.))
                .children(found.changes.iter().enumerate().map(|(i, repo)| {
                    column()
                        .flex_none()
                        .when(i > 0, |d| d.mt(units(8.)))
                        .child(
                            CODE.apply(mono(row()))
                                .flex_none()
                                .h(units(24.))
                                .border_b_1()
                                .border_color(rgb(LINE))
                                .child(div().min_w_0().truncate().child(repo.name.clone())),
                        )
                        .child(files(repo))
                }))
        } else {
            list.children(found.changes.iter().map(|repo| {
                let open = request.clean.open.contains(&repo.name);
                let toggle = Control::folded(
                    format!("files-{}", repo.name),
                    repo.name.clone(),
                    words::files(repo.total),
                    open,
                );
                column()
                    .flex_none()
                    .child(self.bind_in(
                        Layer::Confirm,
                        toggle,
                        Intent::Unfold(repo.name.clone()),
                        cx,
                    ))
                    .when(open, |d| {
                        d.child(files(repo).pl(units(34.)).pr(units(12.)).pb(units(6.)))
                    })
            }))
        };
        area.when(!found.repositories.is_empty(), |area| {
            area.child(
                div()
                    .text_color(rgb(RED))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(heading),
            )
            .child(ui::sunk(list).mt(units(8.)))
        })
        .when(!found.unchecked.is_empty(), |area| {
            let text = words::unchecked(&found.unchecked);
            let gap = if found.repositories.is_empty() {
                0.
            } else {
                12.
            };
            area.child(alert("repositories-unchecked", text).mt(units(gap)))
        })
    }
}

#[cfg(test)]
mod tests;
