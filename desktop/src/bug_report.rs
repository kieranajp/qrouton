mod review;
#[cfg(test)]
pub(crate) mod tests;

use crate::{
    forms::{Space, Stage},
    session::{Rpc, State},
    strings::{self, bug_report as words},
    theme::*,
    ui::{self, Button, Control, KeySize},
    window::Workbench,
};
use gpui::{
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, KeyDownEvent, Role, ScrollHandle,
    Stateful, Window, div, prelude::*, px, rgb,
};
use qrouton_rpc::v1::{self, bug_report_service_client::BugReportServiceClient as Client};
use review::{CANCELLED, Call, Close, Review, Step};
use std::{collections::HashSet, time::Duration};
use tonic::Status;

const PATIENCE: Duration = Duration::from_secs(10);
const WIDTH: f32 = 680.;

#[derive(Default)]
pub(crate) struct Reports {
    dialog: Option<Entity<Dialog>>,
    /// Reports cancelled here, and those whose outcome was read here.
    done: HashSet<String>,
}

impl Reports {
    pub fn visible(&self) -> bool {
        self.dialog.is_some()
    }

    pub fn panel(&self) -> Option<AnyElement> {
        self.dialog.clone().map(IntoElement::into_any_element)
    }

    pub fn stage(&self, space: Space, covered: bool, cx: &mut App) -> Option<FocusHandle> {
        let dialog = self.dialog.as_ref()?;
        Some(dialog.update(cx, |dialog, _| {
            dialog.stage.space = space;
            dialog.stage.covered = covered;
            dialog.frame.clone()
        }))
    }

    pub fn refocus(&self, cx: &mut App) {
        if let Some(dialog) = &self.dialog {
            dialog.update(cx, |dialog, _| dialog.focus = true);
        }
    }

    /// Whether an issue was asked for and its outcome is still to come.
    pub fn creating(&self, cx: &App) -> bool {
        let dialog = self.dialog.as_ref();
        dialog.is_some_and(|dialog| dialog.read(cx).review.creating())
    }
}

impl Workbench {
    /// The daemon's name for the key, while there is a report to review.
    pub(crate) fn report_label(&self) -> Option<&str> {
        let chrome = &self.view.chrome;
        let shown = !chrome.bug_report_id.is_empty()
            && chrome.bug_report_status != CANCELLED
            && !self.reports.done.contains(&chrome.bug_report_id);
        shown.then_some(chrome.bug_report_label.as_str())
    }

    pub(crate) fn open_report(&mut self, cx: &mut Context<Self>) {
        let Some(rpc) = self.view.rpc.clone() else {
            return;
        };
        if self.form_open() {
            return;
        }
        let chrome = &self.view.chrome;
        let review = Review::new(
            chrome.slug.clone(),
            chrome.bug_report_id.clone(),
            chrome.bug_report_status.clone(),
        );
        let label = chrome.bug_report_label.clone();
        let dialog = cx.new(|cx| Dialog::new(rpc, review, label, cx));
        cx.subscribe(&dialog, |this, dialog, closed: &Closed, cx| {
            if closed.done {
                let id = dialog.read(cx).review.id.clone();
                this.reports.done.insert(id);
            }
            this.reports.dialog = None;
            this.offer_ticket(cx);
            this.assembly_sync(cx);
            cx.notify();
        })
        .detach();
        self.reports.dialog = Some(dialog);
        self.make_way_for_form();
        cx.notify();
    }

    pub(crate) fn report_sync(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = &self.reports.dialog else {
            return;
        };
        let rpc = self.view.rpc.as_ref();
        let rpc = rpc.filter(|_| matches!(self.view.status, State::Connected));
        let chrome = &self.view.chrome;
        let keep = dialog.update(cx, |dialog, cx| {
            let review = &mut dialog.review;
            let same = rpc.is_some_and(|rpc| rpc.same_connection(&dialog.rpc));
            let here = rpc.is_some_and(|rpc| {
                rpc.identity.instance == dialog.rpc.identity.instance
                    && chrome.slug == review.slug
                    && chrome.bug_report_id == review.id
            });
            if !(same && here) && !review.lost() {
                return false;
            }
            if let Some(rpc) = rpc.filter(|_| here) {
                let mut call = review.noticed(&chrome.bug_report_status);
                if !same {
                    dialog.rpc = rpc.clone();
                    call = (review.step == Step::Unknown).then(|| review.load());
                }
                if let Some(call) = call {
                    dialog.send(call, cx);
                }
            }
            cx.notify();
            true
        });
        if !keep {
            self.reports.dialog = None;
        }
    }

    pub(crate) fn report_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(dialog) = &self.reports.dialog {
            dialog.update(cx, |dialog, cx| dialog.key(event, window, cx));
        }
    }
}

struct Closed {
    done: bool,
}
impl EventEmitter<Closed> for Dialog {}

struct Dialog {
    rpc: Rpc,
    review: Review,
    label: String,
    stage: Stage,
    /// Has focus while no key in the form does.
    frame: FocusHandle,
    /// The key that sends nothing to GitHub.
    safe: FocusHandle,
    /// Moves focus to the safe key once it can be pressed.
    focus: bool,
    scroll: ScrollHandle,
    /// The end of the report has been on screen.
    read: bool,
    #[cfg(test)]
    calls: Vec<Call>,
    #[cfg(test)]
    written: Vec<gpui::TextLayout>,
}

impl Dialog {
    fn new(rpc: Rpc, mut review: Review, label: String, cx: &mut Context<Self>) -> Self {
        let load = review.load();
        let mut this = Self {
            rpc,
            review,
            label,
            stage: Default::default(),
            frame: cx.focus_handle(),
            safe: cx.focus_handle().tab_stop(true),
            focus: true,
            scroll: Default::default(),
            read: false,
            #[cfg(test)]
            calls: Vec::new(),
            #[cfg(test)]
            written: Vec::new(),
        };
        this.send(load, cx);
        this
    }

    fn send(&mut self, call: Call, cx: &mut Context<Self>) {
        #[cfg(test)]
        self.calls.push(call);
        let (slug, request_id) = (self.review.slug.clone(), self.review.id.clone());
        match call {
            Call::Load(load) => self.ask(
                move |rpc| async move {
                    let request = v1::BugReportServiceLoadRequest { slug, request_id };
                    let mut client = Client::new(rpc.channel);
                    let reply = client.load(rpc.identity.request(request)).await?;
                    Ok(reply.into_inner().preview)
                },
                move |this, result, _| this.review.loaded(load, result),
                cx,
            ),
            Call::Cancel => self.ask(
                move |rpc| async move {
                    let request = v1::BugReportServiceCancelRequest { slug, request_id };
                    let mut client = Client::new(rpc.channel);
                    let reply = client.cancel(rpc.identity.request(request)).await?;
                    Ok(reply.into_inner().report)
                },
                |this, result, cx| {
                    if this.review.cancelled(result) {
                        cx.emit(Closed { done: true });
                    }
                },
                cx,
            ),
            Call::Confirm => self.ask(
                move |rpc| async move {
                    let request = v1::BugReportServiceConfirmRequest { slug, request_id };
                    let mut client = Client::new(rpc.channel);
                    let reply = client.confirm(rpc.identity.request(request)).await?;
                    Ok(reply.into_inner().report)
                },
                |this, result, cx| {
                    if let Some(call) = this.review.confirmed(result) {
                        this.send(call, cx);
                    }
                },
                cx,
            ),
        }
    }

    fn ask<T: Send + 'static, F: Future<Output = Result<Option<T>, Status>> + Send + 'static>(
        &self,
        run: impl FnOnce(Rpc) -> F,
        finish: impl FnOnce(&mut Self, Result<T, String>, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let bounded = |rpc| {
            let reply = run(rpc);
            async move {
                tokio::time::timeout(PATIENCE, reply)
                    .await
                    .map_err(|_| Status::deadline_exceeded(strings::TIMEOUT))??
                    .ok_or_else(|| Status::data_loss(strings::INTERRUPTED))
            }
        };
        self.rpc.dispatch(cx, bounded, |this, result, cx| {
            let result = result.map_err(|failure| failure.message().to_owned());
            finish(this, result, cx);
            this.focus = true;
        });
    }

    fn can_create(&self) -> bool {
        self.read && self.review.can_create()
    }

    fn create(&mut self, cx: &mut Context<Self>) {
        if self.can_create()
            && let Some(call) = self.review.create()
        {
            self.send(call, cx);
            cx.notify();
        }
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        match self.review.close() {
            Close::Call(call) => self.send(call, cx),
            Close::Now(done) => cx.emit(Closed { done }),
            Close::Wait => (),
        }
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let line = pixels(window, CODE.1);
        let page = self.scroll.bounds().size.height * 0.85;
        let most = self.scroll.max_offset().y;
        let down = match event.keystroke.key.as_str() {
            "tab" if event.keystroke.modifiers.shift => {
                window.focus_prev(cx);
                px(0.)
            }
            "tab" => {
                window.focus_next(cx);
                px(0.)
            }
            "escape" => {
                if !event.is_held {
                    self.close(cx);
                }
                px(0.)
            }
            "up" => -line,
            "down" => line,
            "pageup" => -page,
            "pagedown" => page,
            "home" => -most,
            "end" => most,
            _ => return,
        };
        let mut at = self.scroll.offset();
        at.y = (at.y - down).clamp(-most, px(0.));
        self.scroll.set_offset(at);
        window.prevent_default();
        cx.stop_propagation();
        cx.notify();
    }

    fn more_below(&self) -> bool {
        self.scroll.max_offset().y + self.scroll.offset().y > px(1.)
    }

    /// The report exactly as it would be sent.
    fn text(&mut self, preview: &v1::BugReportPreview, cx: &mut Context<Self>) -> gpui::Div {
        let texts = [&preview.title, &preview.body];
        let [title, body] = texts.map(|text| gpui::StyledText::new(text.clone()));
        #[cfg(test)]
        {
            self.written = vec![title.layout().clone(), body.layout().clone()];
        }
        let written = |id: &'static str, text: &str, styled| {
            div()
                .id(id)
                .debug_selector(move || id.to_owned())
                .role(Role::Label)
                .aria_label(text.to_owned())
                .child(styled)
        };
        let title = written("bug-report-title", &preview.title, title)
            .text_color(rgb(BRIGHT))
            .font_weight(gpui::FontWeight::BOLD);
        let body = written("bug-report-body", &preview.body, body).mt(units(12.));
        let below = self.more_below();
        let dialog = cx.weak_entity();
        // Its length is known only once it has been laid out.
        let measure = gpui::canvas(
            move |_, window, cx| {
                let changed = dialog.update(cx, |dialog, _| {
                    let more = dialog.more_below();
                    let first = !more && !dialog.read;
                    dialog.read |= first;
                    first || more != below
                });
                if changed.unwrap_or_default() {
                    window.on_next_frame(move |_, cx| {
                        let _ = dialog.update(cx, |_, cx| cx.notify());
                    });
                }
            },
            |_, _, _, _| (),
        );
        column()
            .relative()
            .child(
                CODE.apply(mono(div()))
                    .id("bug-report-text")
                    .debug_selector(|| "bug-report-text".to_owned())
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .p(units(13.))
                    .rounded(units(2.))
                    .bg(rgb(WELL))
                    .text_color(rgb(TEXT))
                    .child(title)
                    .child(body),
            )
            .child(measure.absolute().size_0())
    }

    fn message(&self) -> Option<String> {
        let preview = self.review.preview.as_ref();
        Some(match &self.review.step {
            Step::Loading => strings::LOADING.into(),
            Step::Pending => return None,
            Step::Cancelling => words::CANCELLING.into(),
            Step::Sent | Step::Posting => words::CREATING.into(),
            Step::Unknown => preview?.unknown_message.clone(),
            Step::Finished => preview?.report.as_ref()?.message.clone(),
            Step::Failed(message) => message.clone(),
        })
    }

    fn footer(&self, edge: f32, cx: &mut Context<Self>) -> gpui::Div {
        let preview = self.review.preview.as_ref();
        let named = |name: Option<&String>, plain: &'static str| {
            let name = name.filter(|name| !name.is_empty()).cloned();
            name.unwrap_or_else(|| plain.into())
        };
        let open = self.review.open();
        let cancels = matches!(self.review.step, Step::Pending | Step::Cancelling);
        let label = if cancels {
            named(preview.map(|p| &p.cancel_label), strings::CANCEL)
        } else {
            named(preview.map(|p| &p.close_label), strings::CLOSE)
        };
        let close = Control::button("bug-report-close", label, Button::Neutral)
            .size(KeySize::Form)
            .track(&self.safe);
        let close = if self.closable() {
            close.on_activate(cx.listener(|this, _, _, cx| this.close(cx)))
        } else {
            close.disabled()
        };
        let main = if let Some(url) = self.review.url() {
            let url = url.to_owned();
            Some(
                Control::button("bug-report-open", words::OPEN_ISSUE, Button::Primary)
                    .size(KeySize::Form)
                    .on_activate(move |_, _, cx| crate::commands::browse(&url, cx)),
            )
        } else if open {
            let label = named(preview.map(|p| &p.create_label), words::CREATE);
            let create =
                Control::button("bug-report-create", label, Button::Primary).size(KeySize::Form);
            Some(if self.can_create() {
                create.on_activate(cx.listener(|this, _, _, cx| this.create(cx)))
            } else {
                create.disabled()
            })
        } else {
            None
        };
        row()
            .flex_none()
            .flex_wrap()
            .justify_end()
            .px(units(edge))
            .py(units(14.))
            .bg(rgb(RAIL))
            .child(
                small()
                    .flex_1()
                    .when(self.more_below(), |hint| hint.child(words::MORE_BELOW)),
            )
            .child(close)
            .children(main)
    }

    fn closable(&self) -> bool {
        !matches!(self.review.step, Step::Cancelling | Step::Sent)
    }
}

impl Render for Dialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.focus && self.closable() && !self.stage.covered {
            self.focus = false;
            self.safe.focus(window, cx);
        }
        let edge = if self.stage.space.narrow() { 18. } else { 40. };
        let preview = self.review.preview.clone();
        let mut body = column().px(units(edge)).py(units(28.)).child(
            tight(heading(Metrics(27., 32.)))
                .flex_none()
                .child(self.label.clone()),
        );
        if let Some(preview) = &preview {
            let line = words::public_issue(&preview.destination);
            body = body
                .when(self.review.open(), |body| {
                    body.child(
                        told("bug-report-destination", line)
                            .flex_none()
                            .mt(units(6.))
                            .text_color(rgb(DIM)),
                    )
                })
                .child(self.text(preview, cx).mt(units(18.)));
        }
        if let Some(message) = self.message() {
            let waiting = self.review.creating();
            let quiet = self.review.open();
            body = body.child(
                row()
                    .flex_none()
                    .mt(units(14.))
                    .when(waiting, |line| line.child(ui::working("creating-issue")))
                    .child(
                        told("bug-report-status", message)
                            .role(Role::Status)
                            .min_w_0()
                            .text_color(rgb(if quiet { DIM } else { TEXT })),
                    ),
            );
        }
        let main = ui::raised_panel().child(body).child(self.footer(edge, cx));
        let panel = ui::dialog(
            column(),
            "bug-report",
            self.label.clone(),
            ui::Edge::Outline,
            scale(window),
        )
        .rounded(units(DIALOG_RADIUS))
        .p(units(8.))
        .bg(rgb(CHROME))
        .child(main);
        let frame = self.frame.clone();
        self.stage.cover(panel, WIDTH, &frame, window, cx)
    }
}

fn told(id: &'static str, text: String) -> Stateful<gpui::Div> {
    crate::machines::told(id, text).debug_selector(move || id.to_owned())
}
