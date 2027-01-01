use crate::strings;
use crate::{
    commands::Intent,
    session::{Mode, State, View},
    theme::*,
    ui::{
        Button, Control, Status, Tone,
        pulls::{PullState, pull_label, pull_page, pull_row},
        row_ink,
    },
    window::Workbench,
};
use gpui::{Context, Div, FontWeight, ScrollHandle, Task, Window, div, prelude::*, rgb};
use qrouton_rpc::v1::GitHubPullRequest as Pull;
use qrouton_rpc::v1::{self, dashboard_service_client::DashboardServiceClient};
use std::{
    cmp::Reverse,
    collections::HashMap,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

/// The reader's local time, for a moment on or after 1970.
fn local(seconds: i64) -> Option<libc::tm> {
    let mut out = std::mem::MaybeUninit::uninit();
    // SAFETY: both pointers are valid for the call, which fills `out` unless it returns null.
    unsafe { (!libc::localtime_r(&seconds, out.as_mut_ptr()).is_null()).then(|| out.assume_init()) }
}

/// “12:58” for a time today, and “28 Dec, 12:58” for one on another day.
fn clock(seconds: i64, now: i64) -> Option<String> {
    let (at, today) = (local(seconds)?, local(now)?);
    let time = format!("{:02}:{:02}", at.tm_hour, at.tm_min);
    if (at.tm_year, at.tm_yday) == (today.tm_year, today.tm_yday) {
        return Some(time);
    }
    let month = strings::MONTHS.get(at.tm_mon as usize)?;
    Some(format!("{} {month}, {time}", at.tm_mday))
}

/// When GitHub’s rate limit ends, while it lasts.
fn limited(d: &v1::DashboardStatus, now: i64) -> Option<i64> {
    d.paused_until
        .map(|until| until.seconds)
        .filter(|until| *until > now)
}

fn freshness(d: &v1::DashboardStatus, now: i64) -> String {
    if d.signed_out {
        return "Signed out of GitHub".into();
    }
    if let Some(until) = limited(d, now) {
        return match clock(until, now) {
            Some(time) => format!("GitHub rate limit, trying again at {time}"),
            None => "GitHub rate limit".into(),
        };
    }
    if d.refreshing {
        return strings::CHECKING_GITHUB.into();
    }
    if d.failed {
        return match d.checked_at.and_then(|at| clock(at.seconds, now)) {
            Some(time) => format!("Couldn’t reach GitHub, showing {time}"),
            None => "Couldn’t reach GitHub".into(),
        };
    }
    match d.checked_at.map(|at| (now - at.seconds).max(0) / 60) {
        None => "Not checked yet".into(),
        Some(0) => "Checked just now".into(),
        Some(n) => format!("Checked {n} min ago"),
    }
}

/// What a session without a pull request says about that. The header alone speaks for a
/// check that is still going and for a sign-in that is missing.
fn note(d: &v1::DashboardStatus, state: &str, repos: bool) -> Option<&'static str> {
    Some(match state {
        _ if d.signed_out => return None,
        "pending" => return None,
        "unavailable" => "Pull requests unavailable",
        "none" => "No repositories",
        _ if !repos => "No repositories",
        _ => "No pull requests",
    })
}

#[derive(Clone, Default)]
struct Group {
    slug: String,
    pulls: Vec<Pull>,
    waiting: bool,
    todos: i32,
}

fn waiting(s: &v1::SessionRow) -> bool {
    matches!(
        Status::summary(s.summary.as_ref()).1,
        Tone::Warning | Tone::Unread | Tone::Failure
    )
}
fn open(pr: &Pull) -> bool {
    PullState::of(pr).live()
}

/// Where a pull request comes in its session: live before finished, newest update first.
type Rank = (bool, Reverse<(i64, i32)>);

fn rank(pr: &Pull) -> Rank {
    let updated = pr.updated_at.map_or((0, 0), |at| (at.seconds, at.nanos));
    (!open(pr), Reverse(updated))
}

impl Group {
    fn find(&self, pr: &Pull) -> Option<&Pull> {
        self.pulls
            .iter()
            .find(|p| p.repo == pr.repo && p.number == pr.number)
    }
    fn pull_key(&self, pr: &Pull) -> String {
        format!("pr-{}-{}-{}", self.slug, pr.repo, pr.number)
    }
    fn wait_key(&self) -> String {
        format!("wait-{}", self.slug)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Change {
    New,
    Update,
    Merged,
    Waiting,
}
struct Transition {
    change: Change,
    start: Instant,
    /// Where a merged pull request waits before it moves.
    from: Option<Rank>,
}

// A merged row waits, closes where it was, and opens among the finished ones.
const MERGED_WAIT: f32 = 1.6;
const CLOSE: f32 = 0.24;
const OPEN: f32 = 0.26;

/// How long after a press the daemon has to say that it is checking.
const CHECK_STARTS: Duration = Duration::from_secs(1);

/// A gap opening for a row, and the row fading in once there is room.
fn opening(t: f32) -> (f32, f32) {
    (
        (t / OPEN).clamp(0., 1.),
        ((t - 0.156) / 0.104).clamp(0., 1.),
    )
}

struct Row<'a> {
    pr: &'a Pull,
    rank: Rank,
    gap: f32,
    fade: f32,
    light: f32,
    /// A merged pull request closing where it was, already drawn in its new place.
    leaving: bool,
}

#[derive(Default)]
pub(crate) struct Motion {
    opened: Option<Instant>,
    groups: Vec<Group>,
    held: Option<(Instant, Vec<Group>)>,
    transitions: HashMap<String, Transition>,
    scroll: ScrollHandle,
    /// When Refresh was pressed, until GitHub answers it.
    asked: Option<Instant>,
    /// Draws the page again when a rate limit ends.
    wake: Option<(i64, Task<()>)>,
}

impl Motion {
    pub(crate) fn receive(&mut self, previous: &View, next: &View) {
        if previous.epoch != next.epoch
            || !matches!(next.status, State::Connected)
            || previous.dashboard.refreshing && !next.dashboard.refreshing
        {
            self.asked = None;
        }
        if !next.chrome.slug.is_empty() || !matches!(next.status, State::Connected) {
            if self.opened.is_some() {
                *self = Self {
                    asked: self.asked,
                    ..Self::default()
                };
            }
            return;
        }
        let entering = self.opened.is_none() || previous.epoch != next.epoch;
        if !entering
            && previous.chrome.sessions == next.chrome.sessions
            && std::sync::Arc::ptr_eq(&previous.dashboard, &next.dashboard)
        {
            return;
        }
        let now = Instant::now();
        let old = std::mem::replace(
            &mut self.groups,
            next.chrome
                .sessions
                .iter()
                .map(|s| Group {
                    slug: s.slug.clone(),
                    pulls: next
                        .dashboard
                        .sessions
                        .get(&s.slug)
                        .map(|d| d.pull_requests.clone())
                        .unwrap_or_default(),
                    waiting: waiting(s),
                    todos: s.todos.as_ref().map_or(0, |t| t.open.max(0)),
                })
                .collect(),
        );
        if entering {
            self.opened = Some(now);
            self.held = None;
            self.transitions.clear()
        } else if self.held.is_none() {
            self.schedule(&old, now)
        }
    }

    fn hover(&mut self, inside: bool, now: Instant) {
        if inside {
            if self.held.is_none() {
                self.held = Some((now, self.groups.clone()))
            }
        } else if let Some((at, old)) = self.held.take() {
            for transition in self.transitions.values_mut() {
                transition.start += now.saturating_duration_since(at)
            }
            self.schedule(&old, now);
        }
    }
    fn schedule(&mut self, old: &[Group], now: Instant) {
        let mut changes = Vec::new();
        for group in &self.groups {
            let before = old.iter().find(|g| g.slug == group.slug);
            for pr in &group.pulls {
                let prior = before.and_then(|g| g.find(pr));
                let key = group.pull_key(pr);
                let moving = self
                    .transitions
                    .get(&key)
                    .is_some_and(|t| t.change == Change::Merged);
                let (change, from) = match prior {
                    None => (Change::New, None),
                    Some(prior) if prior == pr || moving => continue,
                    Some(prior) if open(prior) && pr.state == "merged" => {
                        (Change::Merged, Some(rank(prior)))
                    }
                    Some(_) => (Change::Update, None),
                };
                changes.push((key, change, from));
            }
            if group.waiting && before.is_none_or(|g| !g.waiting) {
                changes.push((group.wait_key(), Change::Waiting, None))
            }
        }
        let bulk = changes.len() > 5;
        for (i, (key, change, from)) in changes.into_iter().enumerate() {
            let (change, delay) = if bulk {
                (Change::Update, 0)
            } else {
                (change, i as u64)
            };
            self.transitions.insert(
                key,
                Transition {
                    change,
                    start: now + Duration::from_secs(delay),
                    from,
                },
            );
        }
    }
    fn counts(&self) -> (usize, usize, i32) {
        (
            self.groups
                .iter()
                .flat_map(|g| &g.pulls)
                .filter(|p| open(p))
                .count(),
            self.groups.iter().filter(|g| g.waiting).count(),
            self.groups.iter().map(|g| g.todos).sum(),
        )
    }
    fn layout(&self) -> &[Group] {
        self.held
            .as_ref()
            .map_or(&self.groups, |(_, groups)| groups)
    }
    fn sample(&mut self, now: Instant, reduced: bool) -> bool {
        if reduced {
            self.transitions.clear();
            return false;
        }
        if self.held.is_some() {
            return false;
        }
        self.transitions.retain(|_, t| {
            now.saturating_duration_since(t.start)
                < Duration::from_secs_f32(if t.change == Change::Merged {
                    MERGED_WAIT + OPEN
                } else {
                    1.4
                })
        });
        !self.transitions.is_empty()
    }
    fn effect(&self, key: &str, now: Instant) -> (Option<Change>, f32) {
        let Some(event) = self.transitions.get(key) else {
            return (None, 0.);
        };
        let clock = self.held.as_ref().map_or(now, |(at, _)| *at);
        (
            Some(event.change),
            clock.saturating_duration_since(event.start).as_secs_f32(),
        )
    }

    /// A session’s pull requests from top to bottom, part way through any change.
    fn rows<'a>(&self, group: &'a Group, now: Instant) -> Vec<Row<'a>> {
        let mut rows = Vec::new();
        for pr in &group.pulls {
            let key = group.pull_key(pr);
            let (change, t) = self.effect(&key, now);
            let mut row = Row {
                pr,
                rank: rank(pr),
                gap: 1.,
                fade: 1.,
                light: if t > 0. { (1. - t / 1.4).max(0.) } else { 0. },
                leaving: false,
            };
            match change {
                Some(Change::New) => (row.gap, row.fade) = opening(t),
                Some(Change::Merged) => {
                    let from = self.transitions[&key].from.unwrap_or(row.rank);
                    let moved = t - MERGED_WAIT;
                    if moved < 0. {
                        row.rank = from;
                    } else {
                        rows.push(Row {
                            rank: from,
                            gap: (1. - moved / CLOSE).max(0.),
                            fade: (1. - moved / 0.096).max(0.),
                            leaving: true,
                            ..row
                        });
                        (row.gap, row.fade) = opening(moved);
                    }
                }
                _ => {}
            }
            rows.push(row);
        }
        rows.sort_by_key(|row| row.rank);
        // A row already in its new place has nowhere to move.
        while let Some(i) = rows
            .windows(2)
            .position(|pair| pair[0].leaving && std::ptr::eq(pair[0].pr, pair[1].pr))
        {
            rows.remove(i);
            (rows[i].gap, rows[i].fade) = (1., 1.);
        }
        rows
    }
}

/// How many are open, once anything is known.
fn open_count(motion: &Motion, d: &v1::DashboardStatus) -> String {
    if d.checked_at.is_none() && motion.groups.iter().all(|g| g.pulls.is_empty()) {
        return String::new();
    }
    format!("{} open", motion.counts().0)
}
fn todo_label(name: &str, n: i32) -> String {
    format!("{name}, {n} to-do{}", if n == 1 { "" } else { "s" })
}
fn nothing(text: &'static str) -> Div {
    secondary().flex_none().child(text)
}
/// A waiting block’s colour, with the light of a change over it.
fn waiting_fill(tone: Tone, light: f32) -> gpui::Rgba {
    let face = if matches!(tone, Tone::Warning) {
        POINTED
    } else {
        RAISED
    };
    rgb(face).blend(rgb(BRIGHT).opacity(light))
}
fn section(name: &'static str, count: impl ToString) -> Div {
    row()
        .flex_none()
        .gap(units(9.))
        .mb(units(12.))
        .child(tight(heading(Metrics(17., 22.))).child(name))
        .child(div().text_color(rgb(DIM)).child(count.to_string()))
}
fn card() -> Div {
    column()
        .flex_none()
        .rounded(units(RADIUS))
        .bg(rgb(SHELL))
        .border_b(units(5.))
        .border_color(rgb(WELL_DEEP))
}
/// What a waiting block says. An agent’s question is its own words, so it is put on one line.
fn asking(summary: Option<&v1::AgentSummary>, status: &Status) -> String {
    let question = summary
        .filter(|_| matches!(status.1, Tone::Warning))
        .map(|s| {
            s.reason
                .split(|c: char| c.is_whitespace() || c.is_control())
                .filter(|word| !word.is_empty())
                .collect::<Vec<_>>()
                .join(" ")
        })
        .unwrap_or_default();
    if question.is_empty() {
        status.0.to_string()
    } else {
        question
    }
}

fn landing(t: f32) -> f32 {
    if t < 0.42 {
        -30.
    } else if t < 0.72 {
        -30. + 35. * (t - 0.42) / 0.3
    } else if t < 0.88 {
        5. - 7. * (t - 0.72) / 0.16
    } else {
        -2. * (1. - t) / 0.12
    }
}

impl Workbench {
    pub(crate) fn refresh_dashboard(&mut self, cx: &mut Context<Self>) {
        let Some(rpc) = self.view.rpc.clone() else {
            return;
        };
        let pressed = Instant::now();
        self.dash.asked = Some(pressed);
        rpc.dispatch(
            cx,
            |rpc| async move {
                DashboardServiceClient::new(rpc.channel)
                    .refresh(rpc.identity.request(v1::DashboardServiceRefreshRequest {}))
                    .await
            },
            move |this, result, cx| {
                if let Err(err) = result {
                    this.warning = Some(err.message().into());
                    this.dash.asked = None;
                    return;
                }
                // The check starts just after this answer, or never without repositories.
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(CHECK_STARTS).await;
                    _ = this.update(cx, |this, cx| {
                        if this.dash.asked == Some(pressed) && !this.view.dashboard.refreshing {
                            this.dash.asked = None;
                            cx.notify();
                        }
                    });
                })
                .detach();
            },
        );
    }

    /// Draws again when the limit ends. Waiting a minute at most keeps up with a clock that jumps.
    fn wake_after(&mut self, limit: Option<i64>, now: i64, cx: &mut Context<Self>) {
        let Some(until) = limit else {
            self.dash.wake = None;
            return;
        };
        if self.dash.wake.as_ref().is_some_and(|(at, _)| *at == until) {
            return;
        }
        let wait = Duration::from_secs((until - now).clamp(1, 60) as u64);
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            _ = this.update(cx, |this, cx| {
                this.dash.wake = None;
                cx.notify();
            });
        });
        self.dash.wake = Some((until, task));
    }

    /// Whether the empty strip over the Dashboard holds window buttons, ours or the system’s.
    pub(crate) fn dashboard_strip(&self) -> bool {
        self.frame.right_width() > 0.
            || cfg!(target_os = "macos")
                && self.rail_width() < self.frame.left_width(self.view.scale())
    }

    /// The page before the first session. An empty strip keeps the window easy to drag.
    fn no_sessions(&self, panel: Div, bare: bool, cx: &mut Context<Self>) -> Div {
        let normal = self.view.mode == Mode::Normal;
        let strip = row()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(units(HEADER))
            .px(units(14.))
            .justify_end()
            .children(normal.then(|| self.host_menu(false, cx)).flatten());
        let message = column()
            .flex_1()
            .items_center()
            .justify_center()
            .px(units(28.))
            .child(title().text_center().child(strings::FIRST_SESSION))
            .child(
                BODY.apply(div())
                    .mt(units(10.))
                    .mb(units(24.))
                    .max_w(units(300.))
                    .text_center()
                    .child("Start with a description and at least one repository to edit. You can add more later."),
            )
            .child(self.bind(
                Control::button("start-first", strings::NEW_SESSION, Button::Primary),
                Intent::Desktop(crate::commands::Shortcut::NewSession),
                cx,
            ));
        panel.child(message).child(if bare {
            crate::frame::header(strip)
        } else {
            strip
        })
    }

    pub(crate) fn dashboard(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let clock = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        let limit = limited(&self.view.dashboard, clock);
        self.wake_after(limit, clock, cx);
        let d = &self.view.dashboard;
        let rows = &self.view.chrome.sessions;
        let bare = !self.separate_frame() && !self.dashboard_strip();
        let mut panel = crate::ui::raised_panel()
            .flex_1()
            .mr_2()
            .mb_3()
            .when(bare, |d| d.mt_2());
        if self.dash.layout().is_empty() {
            return self.no_sessions(panel, bare, cx);
        }
        let mut head = row()
            .px(units(28.))
            .py(units(22.))
            .flex_wrap()
            .flex_none()
            .child(heading(READER_TITLE).flex_1().child(strings::DASHBOARD));
        if self.view.mode == Mode::Normal {
            let refresh = Control::refresh(self.dash.asked.is_some());
            head = head
                .child(
                    secondary()
                        .when(d.signed_out || d.failed || limit.is_some(), |d| {
                            d.text_color(rgb(GOLD))
                        })
                        .child(freshness(d, clock)),
                )
                .when(d.signed_out, |head| {
                    head.child(self.bind(
                        Control::button(
                            "github-settings",
                            strings::GITHUB_SETTINGS,
                            Button::Neutral,
                        ),
                        Intent::GitHubSettings,
                        cx,
                    ))
                })
                .children(self.host_menu(false, cx))
                .child(if d.refreshing || limit.is_some() {
                    refresh.resting()
                } else {
                    self.bind(refresh, Intent::Refresh, cx)
                });
        }
        if bare {
            head = crate::frame::header(head);
        }
        panel = panel.child(head);
        let now = Instant::now();
        let reduced = cx.reduce_motion();
        if self.dash.sample(now, reduced) {
            window.request_animation_frame()
        }
        let opened = self.dash.opened.unwrap_or(now);
        let mut prs = column().gap(units(10.)).flex_none();
        let mut waiting = column().flex_none();
        let mut todos = card();
        let room = self.width - self.rail_width();
        let wide = room > 820.;
        let left = room - if wide { 408. } else { 56. };
        let (_, attention, tasks) = self.dash.counts();
        let bind = |control, intent, cx: &mut Context<Self>| {
            self.bind(control, intent, cx).reveal(&self.dash.scroll)
        };
        let sessions = self.rail.read(cx).rows.clone();
        let by_slug: HashMap<_, _> = rows
            .iter()
            .zip(sessions.iter())
            .zip(&self.dash.groups)
            .map(|((row, content), group)| (row.slug.as_str(), (row, content, group)))
            .collect();
        for (i, g) in self.dash.layout().iter().enumerate() {
            let slug = &g.slug;
            let Some(&(s, content, current)) = by_slug.get(slug.as_str()) else {
                prs = prs.child(div().flex_none().h(units(47. + 37. * g.pulls.len() as f32)));
                if g.waiting {
                    waiting = waiting.child(div().h(units(63.)))
                }
                if g.todos > 0 {
                    todos = todos.child(div().h(units(42.)))
                }
                continue;
            };
            let name = content.name.to_string();
            let choose = Intent::Choose(slug.clone());
            let status = Status::summary(s.summary.as_ref());
            let state = d
                .sessions
                .get(slug)
                .map_or("pending", |s| s.pull_state.as_str());
            let note = note(d, state, !s.repos.is_empty());
            let tile = || {
                content
                    .dashboard_tile()
                    .w(units(24.))
                    .h(units(23.))
                    .mb(units(3.))
            };
            let header = row()
                .size_full()
                .pl(units(10.))
                .pr(units(30.))
                .gap(units(11.))
                .rounded(units(RADIUS))
                .when_some(content.dashboard_tint(), |d, tint| d.bg(tint))
                .child(tile())
                .child(heading(ROW_NAME).min_w_0().truncate().child(name.clone()))
                .child(
                    LABEL
                        .apply(mono(div()))
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(rgb(row_ink(status.1)))
                        .when(matches!(status.1, Tone::Warning), |d| {
                            d.font_weight(FontWeight::MEDIUM)
                        })
                        .child(content.state()),
                )
                .children(
                    note.filter(|_| current.pulls.is_empty())
                        .map(|note| small().min_w_0().truncate().child(note)),
                )
                .children(content.dashboard_sticker());
            let entry = if reduced {
                1.
            } else {
                ((now.duration_since(opened).as_secs_f32() - 0.03 * i.min(8) as f32) / 0.19)
                    .clamp(0., 1.)
            };
            if entry < 1. {
                window.request_animation_frame()
            }
            let mut group = card()
                .relative()
                .top(units(-8. * (1. - entry).powi(2)))
                .opacity(entry)
                .child(bind(
                    Control::dashboard(format!("dash-{slug}"), format!("Open {name}"), header, 42.),
                    choose.clone(),
                    cx,
                ));
            for shown in self.dash.rows(g, now) {
                if shown.gap == 0. {
                    continue;
                }
                let mut key = g.pull_key(shown.pr);
                if shown.leaving {
                    key.push_str("-leaving")
                }
                let live = current.find(shown.pr);
                let pr = live.unwrap_or(shown.pr);
                let intent = pull_page(pr).unwrap_or_else(|| choose.clone());
                let control = Control::dashboard(
                    key,
                    pull_label(pr).to_string(),
                    pull_row(pr, left, Some(shown.light)),
                    37.,
                );
                let action = if live.is_some() && !shown.leaving {
                    bind(control, intent, cx)
                } else {
                    control.inert()
                };
                group = group.child(
                    div()
                        .flex_none()
                        .h(units(37. * shown.gap))
                        .when(shown.gap < 1., |d| d.overflow_hidden())
                        .opacity(shown.fade)
                        .child(action),
                );
            }
            prs = prs.child(group);
            if g.waiting {
                let key = g.wait_key();
                let (change, t) = self.dash.effect(&key, now);
                let k = if change == Some(Change::Waiting) {
                    (t / 0.52).min(1.)
                } else {
                    1.
                };
                let title = asking(s.summary.as_ref(), &status);
                let ink = match status.1 {
                    Tone::Unread => row_ink(Tone::Unread),
                    _ => BRIGHT,
                };
                let face = row()
                    .h(units(52.))
                    .px(units(11.))
                    .gap(units(12.))
                    .child(tile())
                    .child(
                        column()
                            .flex_1()
                            .child(
                                div()
                                    .truncate()
                                    .text_color(rgb(ink))
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(title.clone()),
                            )
                            .child(
                                small()
                                    .debug_selector(|| format!("wait-name-{slug}"))
                                    .truncate()
                                    .child(name.clone()),
                            ),
                    );
                let (hover, edge) = if matches!(status.1, Tone::Warning) {
                    (WAITING_HOVER, GOLD)
                } else {
                    (BLOCK_HOVER, SHELL)
                };
                let light = if change == Some(Change::Update) {
                    0.13 * (1. - t / 1.4).max(0.)
                } else {
                    0.
                };
                let fill = waiting_fill(status.1, light);
                let button = Control::raised(
                    key,
                    format!("{title} · {name}"),
                    face,
                    (fill, rgb(hover)),
                    edge,
                );
                let item = div()
                    .flex_none()
                    .relative()
                    .top(units(landing(k)))
                    .h(units(57.))
                    .child(bind(button, choose, cx));
                waiting = waiting.child(
                    div()
                        .flex_none()
                        .h(units(63. * (k / 0.42).min(1.)))
                        .opacity(((k - 0.42) / 0.30).clamp(0., 1.))
                        .child(item),
                );
            }
            if g.todos > 0 {
                let n = current.todos;
                let body = row()
                    .size_full()
                    .border_t_1()
                    .border_color(gpui::white().opacity(0.06))
                    .pl(units(10.))
                    .pr(units(13.))
                    .gap(units(9.))
                    .child(tile())
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(STANDARD.label))
                            .child(name.clone()),
                    )
                    .child(icon(Icon::Todo, DIM))
                    .child(
                        LABEL
                            .apply(mono(div()))
                            .flex_none()
                            .min_w(units(17.))
                            .text_right()
                            .child(n.to_string()),
                    );
                let button =
                    Control::dashboard(format!("todo-{slug}"), todo_label(&name, n), body, 42.);
                todos = todos.child(if n > 0 {
                    bind(button, Intent::Todos(slug.clone()), cx)
                } else {
                    button.inert()
                });
            }
        }
        let shown = self.dash.layout();
        let body = div()
            .flex()
            .flex_1()
            .min_h_0()
            .when(!wide, |d| d.flex_col())
            .gap(units(32.))
            .px(units(28.))
            .pt(units(6.))
            .pb(units(14.))
            .id("dashboard-columns")
            .track_scroll(&self.dash.scroll)
            .overflow_y_scroll()
            .on_hover(cx.listener(|this, inside: &bool, _, cx| {
                this.dash.hover(*inside, Instant::now());
                cx.notify()
            }))
            .child(
                column()
                    .when_else(wide, |d| d.flex_1(), |d| d.flex_none())
                    .child(section("Pull requests", open_count(&self.dash, d)))
                    .child(prs),
            )
            .child(
                column()
                    .flex_none()
                    .when(wide, |d| d.w(units(320.)))
                    .child(section("Waiting for you", attention))
                    .child(if shown.iter().any(|g| g.waiting) {
                        waiting
                    } else {
                        nothing("Nothing is waiting for you")
                    })
                    .child(section("To-dos", tasks).mt(units(18.)))
                    .child(if shown.iter().any(|g| g.todos > 0) {
                        todos
                    } else {
                        nothing("No to-dos")
                    }),
            );
        panel.child(body)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::assembly::tests::Bench;
    /// Midday on 28 December 2026, wherever the test runs, moved by some minutes.
    fn midday(minutes: i32) -> i64 {
        // SAFETY: every field of `tm` may be zero, and mktime only reads and writes it.
        unsafe {
            let mut at: libc::tm = std::mem::zeroed();
            (at.tm_year, at.tm_mon, at.tm_mday) = (126, 11, 28);
            (at.tm_hour, at.tm_min, at.tm_isdst) = (12, minutes, -1);
            libc::mktime(&mut at)
        }
    }

    fn known(change: impl FnOnce(&mut v1::DashboardStatus)) -> v1::DashboardStatus {
        let mut d = v1::DashboardStatus::default();
        change(&mut d);
        d
    }

    fn at(seconds: i64) -> Option<prost_types::Timestamp> {
        Some(prost_types::Timestamp { seconds, nanos: 0 })
    }

    /// Catches a state of GitHub that is hidden, given the wrong time, or repeated on every row.
    #[test]
    fn each_github_state_says_what_is_known() {
        let now = midday(100);
        let checked = at(midday(58));
        let none = Motion::default();
        let says = |d: &v1::DashboardStatus, state: &str| {
            (
                freshness(d, now),
                note(d, state, true),
                open_count(&none, d),
                limited(d, now).is_some(),
            )
        };
        let first = known(|d| d.refreshing = true);
        let blank = String::new;
        assert_eq!(
            says(&first, "pending"),
            ("Checking GitHub…".into(), None, blank(), false)
        );
        let checking = known(|d| (d.refreshing, d.checked_at) = (true, checked));
        assert_eq!(
            says(&checking, "answered"),
            (
                "Checking GitHub…".into(),
                Some("No pull requests"),
                "0 open".into(),
                false
            )
        );
        let out = known(|d| d.signed_out = true);
        for state in ["pending", "none", "unavailable"] {
            assert_eq!(
                says(&out, state),
                ("Signed out of GitHub".into(), None, blank(), false)
            );
        }
        let failed = known(|d| d.failed = true);
        assert_eq!(
            says(&failed, "pending"),
            ("Couldn’t reach GitHub".into(), None, blank(), false)
        );
        let stale = known(|d| (d.failed, d.checked_at) = (true, checked));
        assert_eq!(
            says(&stale, "answered"),
            (
                "Couldn’t reach GitHub, showing 12:58".into(),
                Some("No pull requests"),
                "0 open".into(),
                false
            )
        );
        assert_eq!(
            note(&stale, "unavailable", true),
            Some("Pull requests unavailable")
        );
        assert_eq!(
            freshness(&stale, now + 2 * 86400),
            "Couldn’t reach GitHub, showing 28 Dec, 12:58"
        );
        let paused = known(|d| (d.paused_until, d.checked_at) = (at(midday(140)), checked));
        assert_eq!(
            says(&paused, "answered"),
            (
                "GitHub rate limit, trying again at 14:20".into(),
                Some("No pull requests"),
                "0 open".into(),
                true
            )
        );
        assert_eq!(limited(&paused, midday(140)), None);
        assert_eq!(freshness(&paused, midday(140)), "Checked 82 min ago");
    }

    /// Catches a count hidden while an earlier answer is still on the page.
    #[test]
    fn pull_requests_on_the_page_are_counted_before_a_check() {
        let mut motion = Motion::default();
        let view = dashboard(&[(1, "A", "open")], 0);
        motion.receive(&View::default(), &view);
        assert_eq!(open_count(&motion, &view.dashboard), "1 open");
    }

    /// Catches an icon that turns with nobody waiting, or that turns on after a check ends.
    #[test]
    fn a_timed_refresh_never_turns_the_icon() {
        let mut motion = Motion::default();
        let still = dashboard(&[], 0);
        let mut checking = still.clone();
        std::sync::Arc::make_mut(&mut checking.dashboard).refreshing = true;
        motion.receive(&still, &checking);
        assert!(motion.asked.is_none());
        motion.receive(&checking, &still);

        motion.asked = Some(Instant::now());
        motion.receive(&still, &checking);
        assert!(motion.asked.is_some());
        let mut elsewhere = checking.clone();
        elsewhere.chrome.slug = "repo".into();
        motion.receive(&checking, &elsewhere);
        assert!(motion.asked.is_some());
        motion.receive(&elsewhere, &still);
        assert!(motion.asked.is_none());

        motion.asked = Some(Instant::now());
        let mut again = still.clone();
        again.epoch += 1;
        motion.receive(&still, &again);
        assert!(motion.asked.is_none());
    }

    /// Catches the most urgent colour lost at the busiest moment.
    #[test]
    fn a_burst_keeps_a_waiting_block_butter() {
        assert_eq!(waiting_fill(Tone::Warning, 0.), rgb(POINTED));
        let lit = waiting_fill(Tone::Warning, 0.13);
        assert_eq!(lit, rgb(POINTED).blend(rgb(BRIGHT).opacity(0.13)));
        assert_eq!(waiting_fill(Tone::Unread, 0.), rgb(RAISED));
    }

    #[test]
    fn one_to_do_is_not_called_several() {
        assert_eq!(todo_label("Refunds", 1), "Refunds, 1 to-do");
        assert_eq!(todo_label("Refunds", 2), "Refunds, 2 to-dos");
    }

    fn page(cx: &mut gpui::TestAppContext) -> (Bench, &mut gpui::VisualTestContext) {
        let (bench, cx) = Bench::open(cx);
        bench.change(cx, |view| view.chrome.slug.clear());
        (bench, cx)
    }

    /// Catches a Refresh that stays off after the limit, or that asks while the daemon ignores it.
    #[gpui::test]
    fn refresh_works_again_when_the_limit_ends(cx: &mut gpui::TestAppContext) {
        let (bench, cx) = page(cx);
        let press = |bench: &Bench, cx: &mut gpui::VisualTestContext| {
            let key = cx.debug_bounds("refresh-dashboard").unwrap().center();
            cx.simulate_click(key, Default::default());
            bench.root.update(cx, |w, _| w.dash.asked.take().is_some())
        };
        let status = |bench: &Bench, cx: &mut gpui::VisualTestContext, d| {
            bench.change(cx, |view| view.dashboard = std::sync::Arc::new(d));
        };
        status(&bench, cx, known(|d| d.signed_out = true));
        assert!(press(&bench, cx), "signed out");
        status(&bench, cx, known(|d| d.refreshing = true));
        assert!(!press(&bench, cx), "checking");
        let clock = || SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let until = clock().as_secs() as i64 + 2;
        status(&bench, cx, known(|d| d.paused_until = at(until)));
        assert!(!press(&bench, cx), "limited");
        while clock().as_secs() as i64 <= until {
            std::thread::sleep(Duration::from_millis(50));
        }
        cx.executor().advance_clock(Duration::from_secs(3));
        bench.draw(cx);
        assert!(press(&bench, cx), "the limit has ended");
    }

    // Catches an empty window that can't start a session, or that still has a page heading.
    #[gpui::test]
    fn a_window_without_sessions_starts_one_from_its_middle_or_the_sidebar(
        cx: &mut gpui::TestAppContext,
    ) {
        for key in ["start-first", "new-session"] {
            let (bench, cx) = page(cx);
            bench.change(cx, |view| {
                view.chrome.slug.clear();
                view.chrome.sessions.clear();
            });
            bench.draw(cx);
            assert!(cx.debug_bounds("refresh-dashboard").is_none());
            let (start, rail) = bench.root.read_with(cx, |w, _| (w.width, w.rail_width()));
            let middle = (start + rail - 8.) / 2.;
            let at = cx.debug_bounds("start-first").unwrap().center();
            assert!((f32::from(at.x) - middle).abs() < 2., "{at:?} {middle}");
            let dashboard = cx.debug_bounds("dashboard").unwrap().center();
            cx.simulate_click(dashboard, Default::default());
            bench.draw(cx);
            assert!(cx.debug_bounds("start-first").is_some());
            let at = cx.debug_bounds(key).unwrap().center();
            cx.simulate_click(at, Default::default());
            bench.draw(cx);
            assert!(
                bench.root.read_with(cx, |w, cx| w.assembly.drafting(cx)),
                "{key}"
            );
        }
    }

    #[test]
    fn a_waiting_block_shows_the_question_or_falls_back_to_needs_you() {
        let says = |state: &str, attention: &str, reason: &str| {
            let summary = v1::AgentSummary {
                running: true,
                state: state.into(),
                attention: attention.into(),
                reason: reason.into(),
                ..Default::default()
            };
            asking(Some(&summary), &Status::summary(Some(&summary)))
        };
        assert_eq!(
            says("needs_you", "", " Keep the key?\n\n- yes\u{1b}\t- no"),
            "Keep the key? - yes - no"
        );
        for empty in ["", " \n\t"] {
            assert_eq!(says("needs_you", "", empty), "Needs you");
        }
        assert_eq!(says("failed", "", "exit status 1"), "Failed");
        assert_eq!(says("your_turn", "unread", "All done"), "Unread");
    }

    fn dashboard(pulls: &[(i32, &str, &str)], todos: i32) -> View {
        let mut v = View {
            status: State::Connected,
            ..Default::default()
        };
        v.chrome.sessions.push(v1::SessionRow {
            slug: "repo".into(),
            todos: Some(v1::TodoRollup {
                open: todos,
                ..Default::default()
            }),
            ..Default::default()
        });
        std::sync::Arc::make_mut(&mut v.dashboard).sessions.insert(
            "repo".into(),
            v1::DashboardSession {
                pull_requests: pulls
                    .iter()
                    .map(|&(number, title, state)| Pull {
                        number,
                        title: title.into(),
                        state: state.into(),
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            },
        );
        v
    }

    #[test]
    fn hovering_keeps_existing_targets_in_place_but_updates_text_and_totals() {
        let mut motion = Motion::default();
        let old = dashboard(&[(1, "Old", "open")], 1);
        let new = dashboard(&[(2, "Added", "open"), (1, "Edited", "open")], 4);
        motion.receive(&View::default(), &old);
        motion.hover(true, Instant::now());
        motion.receive(&old, &new);
        let rows = &motion.layout()[0].pulls;
        assert_eq!(rows.len(), 1);
        assert_eq!(motion.groups[0].find(&rows[0]).unwrap().title, "Edited");
        assert_eq!(motion.counts(), (2, 0, 4));
        motion.hover(false, Instant::now());
        assert_eq!(motion.layout()[0].pulls[0].number, 2);
    }

    #[test]
    fn disappearance_never_implies_merge_and_reduced_motion_finishes_confirmed_merges_immediately()
    {
        let mut motion = Motion::default();
        let old = dashboard(&[(1, "A", "open"), (2, "B", "open")], 0);
        let new = dashboard(&[(1, "A", "merged")], 0);
        motion.receive(&View::default(), &old);
        motion.receive(&old, &new);
        assert_eq!(motion.counts(), (0, 0, 0));
        assert_eq!(motion.transitions.len(), 1);
        assert!(
            motion
                .transitions
                .values()
                .all(|effect| effect.change == Change::Merged)
        );
        assert!(!motion.sample(Instant::now(), true));
        assert!(motion.transitions.is_empty());
    }

    fn numbers(rows: &[Row]) -> Vec<i32> {
        rows.iter().map(|row| row.pr.number).collect()
    }

    fn timed(pulls: &[(i32, &str, i64)]) -> View {
        let states = pulls.iter().map(|&(n, state, _)| (n, "", state));
        let mut view = dashboard(&states.collect::<Vec<_>>(), 0);
        let sessions = &mut std::sync::Arc::make_mut(&mut view.dashboard).sessions;
        for (pr, &(_, _, seconds)) in sessions
            .get_mut("repo")
            .unwrap()
            .pull_requests
            .iter_mut()
            .zip(pulls)
        {
            pr.updated_at = Some(prost_types::Timestamp { seconds, nanos: 0 });
        }
        view
    }

    /// Catches finished pull requests being hidden, put first, or put in the daemon’s order.
    #[test]
    fn finished_pull_requests_stay_listed_after_live_ones() {
        let mut motion = Motion::default();
        let pulls = [
            (1, "merged", 90),
            (2, "open", 10),
            (3, "closed", 95),
            (4, "draft", 20),
            (5, "merged", 99),
        ];
        motion.receive(&View::default(), &timed(&pulls));
        let rows = motion.rows(&motion.groups[0], Instant::now());
        assert_eq!(numbers(&rows), [4, 2, 5, 3, 1]);
        assert!(rows.iter().all(|row| row.gap == 1. && row.fade == 1.));
    }

    /// Catches finished pull requests being counted as open.
    #[test]
    fn the_count_says_how_many_are_open() {
        let mut motion = Motion::default();
        let states = ["open", "merged", "draft", "closed"];
        let pulls: Vec<_> = (1..).zip(states).map(|(n, state)| (n, "", state)).collect();
        motion.receive(&View::default(), &dashboard(&pulls, 0));
        assert_eq!(
            open_count(&motion, &v1::DashboardStatus::default()),
            "2 open"
        );
    }

    /// Catches a merged row vanishing, or jumping to its new place before it is seen to merge.
    #[test]
    fn a_merged_pull_request_waits_where_it_was_then_moves_below_the_live_ones() {
        let mut motion = Motion::default();
        let old = timed(&[(1, "open", 30), (2, "open", 20), (3, "merged", 10)]);
        let new = timed(&[(1, "merged", 40), (2, "open", 20), (3, "merged", 10)]);
        motion.receive(&View::default(), &old);
        motion.receive(&old, &new);
        let start = motion.transitions["pr-repo--1"].start;
        let at = |motion: &Motion, seconds: f32| {
            let now = start + Duration::from_secs_f32(seconds);
            let rows = motion.rows(&motion.groups[0], now);
            let height: f32 = rows.iter().map(|row| row.gap).sum();
            (numbers(&rows), height)
        };
        assert_eq!(at(&motion, 1.5), (vec![1, 2, 3], 3.));
        let (order, height) = at(&motion, 1.7);
        assert_eq!(order, [1, 2, 1, 3]);
        assert!((height - 3.).abs() < 0.1, "the list jumps by {height}");

        // A second answer while it moves must not send it straight there.
        let mut again = new.clone();
        std::sync::Arc::make_mut(&mut again.dashboard)
            .sessions
            .get_mut("repo")
            .unwrap()
            .pull_requests[0]
            .review = "approved".into();
        motion.receive(&new, &again);
        assert_eq!(at(&motion, 1.5).0, [1, 2, 3]);

        assert!(motion.sample(start + Duration::from_secs_f32(1.85), false));
        assert!(!motion.sample(start + Duration::from_secs_f32(1.87), false));
        assert_eq!(at(&motion, 1.87), (vec![2, 1, 3], 3.));
    }

    /// Catches the only live row blinking when it merges and has nowhere to go.
    #[test]
    fn a_merged_pull_request_already_in_place_keeps_still() {
        let mut motion = Motion::default();
        let old = timed(&[(1, "open", 30), (2, "merged", 10)]);
        let new = timed(&[(1, "merged", 40), (2, "merged", 10)]);
        motion.receive(&View::default(), &old);
        motion.receive(&old, &new);
        let now = motion.transitions["pr-repo--1"].start + Duration::from_secs_f32(1.7);
        let rows = motion.rows(&motion.groups[0], now);
        assert_eq!(numbers(&rows), [1, 2]);
        assert!(rows.iter().all(|row| row.gap == 1. && row.fade == 1.));
    }

    /// Catches a row moving under the pointer because it merged, or its move being lost.
    #[test]
    fn a_merge_while_hovering_moves_only_once_the_pointer_leaves() {
        let mut motion = Motion::default();
        let old = timed(&[(1, "open", 30), (2, "open", 20)]);
        let new = timed(&[(1, "merged", 40), (2, "open", 20)]);
        motion.receive(&View::default(), &old);
        motion.hover(true, Instant::now());
        motion.receive(&old, &new);
        let later = Instant::now() + Duration::from_secs(9);
        assert_eq!(numbers(&motion.rows(&motion.layout()[0], later)), [1, 2]);
        motion.hover(false, later);
        let mut order = |seconds| {
            let now = later + Duration::from_secs(seconds);
            motion.sample(now, false);
            numbers(&motion.rows(&motion.layout()[0], now))
        };
        assert_eq!(order(1), [1, 2]);
        assert_eq!(order(2), [2, 1]);
    }

    /// Catches a big refresh playing its merges one by one.
    #[test]
    fn more_than_five_merges_take_their_places_at_once() {
        let mut motion = Motion::default();
        let all = |state| [1, 2, 3, 4, 5, 6].map(|n| (n, state, i64::from(n)));
        let old = timed(&[&all("open")[..], &[(7, "open", 0)]].concat());
        let new = timed(&[&all("merged")[..], &[(7, "open", 0)]].concat());
        motion.receive(&View::default(), &old);
        motion.receive(&old, &new);
        let rows = motion.rows(&motion.groups[0], Instant::now());
        assert_eq!(numbers(&rows), [7, 6, 5, 4, 3, 2, 1]);
    }
}
