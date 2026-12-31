use crate::{
    commands::{Intent, Layer, Popup},
    machine::Machine,
    machines::{self, Halt, Order},
    session::{State, View},
    strings::{CLOSE, TRY_AGAIN, restart as words},
    theme::*,
    ui::{self, Action, Button, Control, KeySize},
    window::Workbench,
};
use gpui::{Context, Div, FocusHandle, FontWeight, Role, Stateful, Window, div, prelude::*, rgb};
use qrouton_rpc::v1::{self, update_service_client::UpdateServiceClient};
use std::time::Duration;

/// How often an open panel asks again what is running.
const REFRESH: Duration = Duration::from_secs(1);
/// Half a row shows that a longer list scrolls.
const LIST: f32 = 254.;

/// The panel that offers a restart, and what came of the last one.
pub(crate) struct Offer {
    /// Later, or Close after a failure. It has the focus, so that Enter restarts nothing.
    pub safe: FocusHandle,
    /// None until the daemon has answered.
    running: Option<Vec<v1::RunningSession>>,
    /// The daemon could not say, so nobody knows what a restart would stop.
    unchecked: bool,
    /// The user wants to try a build that the daemon found unfit.
    retrying: bool,
    /// What the open panel says went wrong.
    halt: Option<Halt>,
    /// What went wrong when there was no panel to say it.
    unsaid: Option<Halt>,
    /// The daemon that the last restart was to replace, and with which version.
    from: String,
    version: String,
    asking: Option<gpui::Task<()>>,
    /// Goes up when what is running must be asked afresh, which makes earlier answers stale.
    pub round: u64,
}

impl Offer {
    pub fn new(round: u64, cx: &mut Context<Workbench>) -> Self {
        Self {
            safe: cx.focus_handle().tab_stop(true),
            running: None,
            unchecked: false,
            retrying: false,
            halt: None,
            unsaid: None,
            from: String::new(),
            version: String::new(),
            asking: None,
            round,
        }
    }
}

/// What a session's own agent is doing, in the order the panel lists them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Doing {
    Working,
    NeedsYou,
    NotWorking,
    NoAgent,
}

impl Doing {
    fn of(session: &v1::RunningSession) -> Self {
        match session.state.as_str() {
            _ if session.agents == 0 => Self::NoAgent,
            "working" | "waiting_agents" => Self::Working,
            "needs_you" => Self::NeedsYou,
            _ => Self::NotWorking,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Working => words::WORKING,
            Self::NeedsYou => words::NEEDS_YOU,
            Self::NotWorking => words::NOT_WORKING,
            Self::NoAgent => words::NO_AGENT,
        }
    }
}

/// What a session holds, and which parts of it are commands.
fn holds(session: &v1::RunningSession) -> Vec<(String, bool)> {
    let mut parts = Vec::new();
    if session.agents > 0 {
        parts.push((words::agents(session.agents), false));
    }
    if session.shells > 0 {
        parts.push((words::shells(session.shells, parts.is_empty()), false));
    }
    let commands = session.commands.iter();
    parts.extend(commands.map(|name| (crate::tabs::one_line(name), true)));
    parts
}

impl View {
    /// Whether a build waits on this computer for a restart, or cannot start. A daemon
    /// elsewhere speaks of its own host, whose qrouton this window cannot run.
    pub(crate) fn restart_waits(&self) -> bool {
        self.machine.here().is_some()
            && !(self.update.installed.is_empty() && self.update.problem.is_empty())
    }
}

impl Workbench {
    pub(crate) fn restart_key(&self, wide: bool, cx: &mut Context<Self>) -> Option<Div> {
        if !self.view.restart_waits() {
            return None;
        }
        let installed = &self.view.update.installed;
        let name = if wide {
            words::KEY.to_owned()
        } else {
            words::key(installed)
        };
        let key = Control::restart(name, wide)
            .latched(matches!(self.popup, Some(Popup::Restart)))
            .menu_key(&self.update_key);
        let caption = CAPTION
            .apply(div())
            .ml(units(2.))
            .mb(units(7.))
            .truncate()
            .text_color(rgb(DIM))
            .child(machines::told(
                "restart-installed",
                words::installed(installed),
            ));
        Some(
            column()
                .pb(units(9.))
                .when(wide, |d| d.child(caption))
                .child(self.bind(key, Intent::Restart, cx)),
        )
    }

    /// Opens the panel afresh. Only a press leads here.
    pub(crate) fn offer_restart(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.offer = Offer::new(self.offer.round + 1, cx);
        self.show_offer(window, cx);
    }

    /// Goes from a failure to what a restart would stop now, so that nobody stops
    /// agents they were never told of.
    pub(crate) fn retry_restart(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.offer.retrying = true;
        self.offer.halt = None;
        self.offer.safe.focus(window, cx);
    }

    fn show_offer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.popup = Some(Popup::Restart);
        self.offer.safe.focus(window, cx);
        self.offer.asking = Some(cx.spawn(async move |this, cx| {
            while let Ok(true) = this.update(cx, |this, cx| this.ask_running(cx)) {
                cx.background_executor().timer(REFRESH).await;
            }
        }));
    }

    /// Restarts, unless that would lose what the user has not saved.
    pub(crate) fn restart(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.popup = None;
        self.offer.from = self.view.instance.clone();
        self.offer.version = self.view.update.installed.clone();
        let rows = self.view.chrome.sessions.iter();
        let restart = machines::Restart {
            session: self.view.chrome.slug.clone(),
            names: rows
                .map(|row| (row.slug.clone(), row.name.clone()))
                .collect(),
        };
        self.change_window(Machine::default(), false, Some(restart), window, cx);
    }

    /// Returns whether to go on asking.
    fn ask_running(&mut self, cx: &mut Context<Self>) -> bool {
        if !matches!(self.popup, Some(Popup::Restart)) {
            return false;
        }
        let round = self.offer.round;
        if let Some(rpc) = &self.view.rpc {
            rpc.dispatch(
                cx,
                |rpc| async move {
                    UpdateServiceClient::new(rpc.channel)
                        .running(rpc.identity.request(v1::UpdateServiceRunningRequest {}))
                        .await
                },
                move |this, reply, _| {
                    let found = reply.ok().map(|reply| reply.into_inner().sessions);
                    this.found_running(round, found);
                },
            );
        }
        true
    }

    pub(crate) fn found_running(&mut self, round: u64, found: Option<Vec<v1::RunningSession>>) {
        if round != self.offer.round {
            return;
        }
        self.offer.unchecked = found.is_none();
        self.offer.running = found.map(|mut sessions| {
            let rows = &self.view.chrome.sessions;
            let place = |slug: &str| rows.iter().position(|row| row.slug == slug);
            sessions.sort_by_key(|s| (Doing::of(s), place(&s.slug).unwrap_or(usize::MAX)));
            sessions
        });
    }

    /// Whether the user has been told what a restart would stop.
    pub(crate) fn may_restart(&self) -> bool {
        self.view.restart_waits() && (self.offer.running.is_some() || self.offer.unchecked)
    }

    /// Shows why a restart did not happen, or keeps it for settle_restart.
    pub(crate) fn halted(
        &mut self,
        id: u64,
        halt: Halt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.commands.machines.order(Order::Cancel(id));
        let done = matches!(halt, Halt::NoWindow(_));
        if done || !self.view.restart_waits() || !matches!(self.view.status, State::Connected) {
            self.offer.unsaid = Some(halt);
            self.settle_restart();
        } else {
            self.offer.halt = Some(halt);
            // The user saw that list before the restart, and others may run by now.
            (self.offer.running, self.offer.unchecked) = (None, false);
            self.offer.round += 1;
            self.show_offer(window, cx);
        }
    }

    /// Says what went wrong with a restart once this window has a daemon again. A
    /// restart that was done waits for the new one, whose arrival clears every warning.
    pub(crate) fn settle_restart(&mut self) {
        let same = self.view.instance == self.offer.from;
        let early = same && matches!(self.offer.unsaid, Some(Halt::NoWindow(_)));
        if early || !matches!(self.view.status, State::Connected) {
            return;
        }
        if let Some(halt) = self.offer.unsaid.take() {
            self.warning = Some(match halt {
                Halt::NoWindow(reason) => words::no_window(&reason),
                Halt::Unknown(reason) => {
                    format!("{}. {} {reason}", words::UNSURE, words::UNSURE_DETAIL)
                }
                Halt::Refused(reason) | Halt::Unusable(reason) => {
                    format!("{}. {reason}", words::NOT_RESTARTED)
                }
            });
        }
    }

    pub(crate) fn restart_panel(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        if !self.view.restart_waits() {
            return None;
        }
        let update = &self.view.update;
        let stopped = || words::nothing_stopped(&update.running);
        let unfit = || words::didnt_start(&update.installed);
        let failure = match &self.offer.halt {
            Some(Halt::Refused(reason)) => Some((words::NOT_RESTARTED.into(), stopped(), reason)),
            Some(Halt::Unknown(reason)) => {
                Some((words::UNSURE.into(), words::UNSURE_DETAIL.into(), reason))
            }
            Some(Halt::Unusable(reason)) => Some((unfit(), stopped(), reason)),
            _ if !update.problem.is_empty() && !self.offer.retrying => {
                Some((unfit(), stopped(), &update.problem))
            }
            _ => None,
        };
        let (label, body) = match failure {
            Some((title, detail, reason)) => {
                let well = machines::well(reason.trim().to_owned(), Some("restart-reason"));
                let again = Control::button("restart-again", TRY_AGAIN, Button::Neutral);
                let body = said(title.clone(), detail)
                    .child(well.mt(units(13.)))
                    .child(self.offer_keys(again, Intent::RetryRestart, CLOSE, cx));
                (title, body)
            }
            None => (words::KEY.to_owned(), self.offer_body(cx)),
        };
        let owner = cx.weak_entity();
        Some(
            ui::menu_cover("dismiss-restart", move |window, cx| {
                let _ = owner.update(cx, |this, cx| this.close_popup(window, cx));
            })
            .child(ui::menu_panel(
                "restart-panel",
                ui::Placement::Above(self.update_key.clone()),
                392.,
                move |panel| {
                    panel
                        .role(Role::Dialog)
                        .aria_label(label)
                        .p(units(18.))
                        .pt(units(17.))
                        .text_color(rgb(ON_KEY))
                        .child(body)
                },
            )),
        )
    }

    fn offer_body(&self, cx: &mut Context<Self>) -> Div {
        let update = &self.view.update;
        let running = self.offer.running.as_deref().unwrap_or_default();
        let mut body = said(
            words::QUESTION.into(),
            words::versions(&update.installed, &update.running),
        );
        let note = |id, text| {
            div()
                .flex_none()
                .mt(units(17.))
                .child(machines::told(id, text))
        };
        if self.offer.unchecked {
            body = body.child(note("restart-unchecked", words::UNCHECKED));
        } else if self.offer.running.is_none() {
            body = body.child(note("restart-checking", words::CHECKING));
        } else if !running.is_empty() {
            body = body
                .child(
                    CAPTION
                        .apply(div())
                        .flex_none()
                        .mt(units(17.))
                        .mb(units(5.))
                        .child(words::RUNNING_NOW),
                )
                .child(
                    column()
                        .id("restart-sessions")
                        .debug_selector(|| "restart-sessions".into())
                        .mx(units(-8.))
                        .max_h(units(LIST))
                        .flex_shrink_1()
                        .track_scroll(&self.menu_scroll)
                        .overflow_y_scroll()
                        .children(running.iter().map(|session| self.running_row(session, cx))),
                )
                .children(consequences(running));
        }
        let now = Control::button("restart-now", words::NOW, Button::Neutral);
        body.child(self.offer_keys(now, Intent::RestartNow, words::LATER, cx))
    }

    fn running_row(&self, session: &v1::RunningSession, cx: &mut Context<Self>) -> Action {
        let name = crate::tabs::one_line(self.session_name(&session.slug));
        let doing = Doing::of(session);
        let mut line = String::new();
        let mut commands = Vec::new();
        for (part, command) in holds(session) {
            if !line.is_empty() {
                line.push_str(", ");
            }
            let start = line.len();
            line.push_str(&part);
            if command {
                commands.push(start..line.len());
            }
        }
        // GPUI sets a font only on a whole run, which a highlight makes of a command.
        let detail = gpui::StyledText::new(line.clone())
            .with_highlights(commands.iter().cloned().map(|at| (at, rgb(ON_KEY).into())))
            .with_font_family_overrides(commands.into_iter().map(|at| (at, mono_font().family)));
        let row =
            Control::menu_row(format!("running-{}", session.slug), name.clone()).content(|el| {
                el.aria_description(format!("{line}. {}", doing.label()))
                    .h(units(46.))
                    .flex_none()
                    .px(units(8.))
                    .gap(units(10.))
                    .child(ui::small_crumb(&session.slug))
                    .child(
                        column()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(BRIGHT))
                                    .child(name),
                            )
                            .child(CAPTION.apply(div()).truncate().child(detail)),
                    )
                    .child(
                        CAPTION
                            .apply(row())
                            .flex_none()
                            .gap(units(7.))
                            .text_color(rgb(match doing {
                                Doing::Working => ON_KEY,
                                Doing::NeedsYou => GOLD,
                                _ => DIM,
                            }))
                            .when(doing == Doing::NeedsYou, |d| {
                                d.font_weight(FontWeight::MEDIUM)
                            })
                            .when(doing == Doing::Working, |d| {
                                d.child(ui::working("session-working"))
                            })
                            .child(doing.label()),
                    )
            });
        self.bind_in(Layer::Menu, row, Intent::Choose(session.slug.clone()), cx)
    }

    /// The key that acts, and the stronger one that does not.
    fn offer_keys(
        &self,
        act: Control,
        intent: Intent,
        leave: &'static str,
        cx: &mut Context<Self>,
    ) -> Div {
        let act = act.size(KeySize::Form);
        let leave = Control::button("restart-later", leave, Button::Strong)
            .size(KeySize::Form)
            .track(&self.offer.safe);
        let key = |key, intent| self.bind_in(Layer::Menu, key, intent, cx).unscrolled();
        row()
            .flex_none()
            .justify_end()
            .gap(units(9.))
            .mt(units(19.))
            .child(key(act, intent))
            .child(key(leave, Intent::DismissInfo))
    }

    pub(crate) fn restart_card(&self, cx: &mut Context<Self>) -> Option<Div> {
        if !self.restarting() {
            return None;
        }
        let line = words::starting(&self.offer.version);
        let edge = ui::Edge::Crust;
        let scale = self.view.scale();
        let card = ui::dialog(column(), "restart-card", words::FINISHING, edge, scale)
            .debug_selector(|| "restart-card".to_owned())
            .role(Role::AlertDialog)
            .flex_none()
            .w(units(392.))
            .max_w_full()
            .px(units(24.))
            .pt(units(20.))
            .pb(units(24.))
            .rounded(units(RADIUS))
            .bg(rgb(RAISED))
            .text_color(rgb(ON_KEY))
            .child(title(words::FINISHING.into()))
            .child(
                row()
                    .id("restart-state")
                    .role(Role::Status)
                    .aria_label(line.clone())
                    .items_start()
                    .gap(units(9.))
                    .mt(units(5.))
                    .child(div().mt(units(5.)).child(ui::working("restarting")))
                    .child(div().min_w_0().flex_1().child(line)),
            );
        Some(self.over_everything(card, Layer::Restarting, cx))
    }
}

fn title(text: String) -> Div {
    tight(heading(Metrics(16., 22.)))
        .flex_none()
        .child(machines::told("restart-title", text))
}

fn said(heading: String, detail: String) -> Div {
    column()
        .min_h_0()
        .flex_shrink_1()
        .child(title(heading))
        .child(
            div()
                .flex_none()
                .mt(units(3.))
                .child(machines::told("restart-detail", detail)),
        )
}

fn consequences(running: &[v1::RunningSession]) -> Option<Div> {
    let sum = |of: fn(&v1::RunningSession) -> i32| running.iter().map(of).sum::<i32>();
    let agents = words::agents_stop(
        sum(|s| s.agents),
        sum(|s| i32::from(s.agents > 0)),
        sum(|s| s.working),
    );
    let tabs = words::tabs_close(sum(|s| s.shells), sum(|s| s.commands.len() as i32));
    let lines = [
        agents.map(|(bold, rest)| ("restart-agents", Icon::Agent, bold, rest)),
        tabs.map(|(bold, rest)| ("restart-tabs", Icon::Shell, bold, rest.to_owned())),
    ];
    Some(
        column()
            .flex_none()
            .mt(units(9.))
            .pt(units(4.))
            .border_t_1()
            .border_color(gpui::white().opacity(0.1))
            .children(lines.into_iter().flatten().map(|(id, glyph, bold, rest)| {
                let line = bold.clone() + &rest;
                let strong = gpui::HighlightStyle {
                    color: Some(rgb(BRIGHT).into()),
                    font_weight: Some(FontWeight::SEMIBOLD),
                    ..Default::default()
                };
                let text =
                    gpui::StyledText::new(line.clone()).with_highlights([(0..bold.len(), strong)]);
                row()
                    .items_start()
                    .gap(units(11.))
                    .mt(units(11.))
                    .child(icon(glyph, ON_KEY).mt(units(2.)))
                    .child(
                        Metrics(13., 19.)
                            .apply(div())
                            .id(id)
                            .debug_selector(|| id.to_owned())
                            .role(Role::Label)
                            .aria_label(line)
                            .flex_1()
                            .min_w_0()
                            .child(text),
                    )
            })),
    )
}

#[cfg(test)]
mod tests;
