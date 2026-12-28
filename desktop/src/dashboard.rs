use crate::strings;
use crate::{
    commands::Intent,
    session::{Mode, State, View},
    theme::*,
    ui::{Button, Control, Status, Tone},
    window::Workbench,
};
use gpui::{Context, Div, ScrollHandle, Window, div, prelude::*, rgb};
use qrouton_rpc::v1::GitHubPullRequest as Pull;
use qrouton_rpc::v1::{self, dashboard_service_client::DashboardServiceClient};
use std::{
    collections::HashMap,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

fn freshness(d: &v1::DashboardStatus, now: i64) -> String {
    if d.signed_out {
        return "Signed out of GitHub".into();
    }
    if let Some(until) = d.paused_until
        && until.seconds > now
    {
        return format!(
            "GitHub paused · retry in {} min",
            (until.seconds - now + 59) / 60
        );
    }
    if d.refreshing {
        return strings::CHECKING_GITHUB.into();
    }
    let age = d.checked_at.map(|t| (now - t.seconds).max(0) / 60);
    let checked = match age {
        None => "Not checked yet".into(),
        Some(0) => "Checked just now".into(),
        Some(n) => format!("Checked {n} min ago"),
    };
    if d.failed {
        format!("Couldn’t refresh · {checked}")
    } else {
        checked
    }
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
    !matches!(pr.state.as_str(), "merged" | "closed")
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
}

#[derive(Default)]
pub(crate) struct Motion {
    opened: Option<Instant>,
    groups: Vec<Group>,
    held: Option<(Instant, Vec<Group>)>,
    transitions: HashMap<String, Transition>,
    scroll: ScrollHandle,
}

impl Motion {
    pub(crate) fn receive(&mut self, previous: &View, next: &View) {
        if !next.chrome.slug.is_empty() || !matches!(next.status, State::Connected) {
            if self.opened.is_some() {
                *self = Self::default();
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
                let change = if !open(pr) {
                    if pr.state == "merged" && prior.is_some_and(open) {
                        Change::Merged
                    } else {
                        continue;
                    }
                } else if !prior.is_some_and(open) {
                    Change::New
                } else if prior != Some(pr) {
                    Change::Update
                } else {
                    continue;
                };
                changes.push((group.pull_key(pr), change));
            }
            if group.waiting && before.is_none_or(|g| !g.waiting) {
                changes.push((group.wait_key(), Change::Waiting))
            }
        }
        let bulk = changes.len() > 5;
        for (i, (key, change)) in changes.into_iter().enumerate() {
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
                < Duration::from_millis(if t.change == Change::Merged {
                    1840
                } else {
                    1400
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
fn pull_row(pr: &Pull, width: f32, light: f32) -> Div {
    let (review, ink) = match (pr.state.as_str(), pr.review.as_str()) {
        ("merged", _) => ("Merged", SESSION_DOC),
        ("closed", _) => ("Closed", DIM),
        (_, "changes-requested") => ("Changes requested", GOLD),
        (_, "approved") => ("Approved", GREEN),
        ("draft", _) => ("Draft", DIM),
        _ => ("In review", QUIET),
    };
    let reference = format!(
        "{}#{}",
        pr.repo.rsplit('/').next().unwrap_or(&pr.repo),
        pr.number
    );
    let age = pr
        .updated_at
        .and_then(|at| SystemTime::try_from(at).ok())
        .and_then(|at| crate::ui::age(at, SystemTime::now()))
        .unwrap_or_default();
    let checks = pr.checks_failing && open(pr);
    row()
        .size_full()
        .gap(units(12.))
        .px(units(14.))
        .border_t_1()
        .border_color(gpui::white().opacity(0.06))
        .bg(gpui::white().opacity(0.13 * light))
        .child(icon(
            Icon::Tree,
            if pr.state == "merged" {
                SESSION_DOC
            } else if pr.state == "draft" {
                DIM
            } else {
                GREEN
            },
        ))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(rgb(STANDARD.label))
                .font_weight(gpui::FontWeight::MEDIUM)
                .child(pr.title.clone()),
        )
        .child(
            small()
                .w(units(if width > 580. { 132. } else { 90. }))
                .truncate()
                .child(reference),
        )
        .when(width > 580. || checks, |d| {
            d.child(
                small()
                    .w(units(if width > 500. { 104. } else { 15. }))
                    .text_color(rgb(DANGER_ON_KEY))
                    .when(checks, |d| {
                        if width > 500. {
                            d.child("Checks failing")
                        } else {
                            d.child(icon(Icon::Warning, DANGER_ON_KEY))
                        }
                    }),
            )
        })
        .child(
            small()
                .w(units(if width > 500. { 122. } else { 76. }))
                .truncate()
                .text_color(rgb(ink))
                .child(review),
        )
        .when(width > 500., |d| {
            d.child(small().w(units(30.)).text_right().child(age))
        })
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
    pub(crate) fn refresh_dashboard(&self, cx: &mut Context<Self>) {
        let Some(rpc) = self.view.rpc.clone() else {
            return;
        };
        rpc.dispatch(
            cx,
            |rpc| async move {
                DashboardServiceClient::new(rpc.channel)
                    .refresh(rpc.identity.request(v1::DashboardServiceRefreshRequest {}))
                    .await
            },
            |this, result, _| {
                if let Err(err) = result {
                    this.warning = Some(err.message().into());
                }
            },
        );
    }

    pub(crate) fn dashboard(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let d = &self.view.dashboard;
        let rows = &self.view.chrome.sessions;
        let mut panel = crate::ui::raised_panel().flex_1().mx_2().mb_3();
        let mut head = row()
            .px(units(28.))
            .py(units(22.))
            .flex_wrap()
            .flex_none()
            .child(heading(READER_TITLE).flex_1().child(strings::DASHBOARD));
        if self.view.mode == Mode::Normal {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs() as i64;
            head = head
                .child(
                    secondary()
                        .when(
                            d.signed_out
                                || d.failed
                                || d.paused_until.is_some_and(|at| at.seconds > now),
                            |d| d.text_color(rgb(GOLD)),
                        )
                        .child(freshness(d, now)),
                )
                .when(d.signed_out, |head| {
                    head.child(self.bind(
                        Control::button("github-settings", strings::SETTINGS, Button::Neutral),
                        Intent::Desktop(crate::commands::Shortcut::Settings),
                        cx,
                    ))
                })
                .child(self.bind(
                    Control::button("refresh-dashboard", strings::REFRESH, Button::Neutral),
                    Intent::Refresh,
                    cx,
                ));
        }
        panel = panel.child(head);
        if self.dash.layout().is_empty() {
            return panel.child(
                column()
                    .p_6()
                    .items_start()
                    .gap_3()
                    .child(title().child("Start your first session"))
                    .child("Start with a description and at least one repository to edit. You can add more later.")
                    .child(self.bind(
                        Control::button("start-first", strings::NEW_SESSION, Button::Primary),
                        Intent::Desktop(crate::commands::Shortcut::NewSession),
                        cx,
                    )),
            );
        }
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
        let (pulls, attention, tasks) = self.dash.counts();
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
                prs = prs.child(div().flex_none().h(units(
                    47. + 37. * g.pulls.iter().filter(|pr| open(pr)).count() as f32,
                )));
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
            let state = d.sessions.get(slug).map_or("", |s| s.pull_state.as_str());
            let note = match state {
                "none" => "No repositories",
                "unavailable" => "Pull requests unavailable",
                _ if d.signed_out || d.failed => "Pull requests unavailable",
                "pending" => strings::CHECKING_GITHUB,
                _ if s.repos.is_empty() => "No repositories",
                _ => "No open pull requests",
            };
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
                .child(tile())
                .child(heading(ROW_NAME).min_w_0().truncate().child(name.clone()))
                .child(
                    small()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(rgb(status.1.color()))
                        .child(status.0.clone()),
                )
                .when(!current.pulls.iter().any(open), |d| {
                    d.child(small().min_w_0().truncate().child(note))
                })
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
            for old in &g.pulls {
                let key = g.pull_key(old);
                let (change, t) = self.dash.effect(&key, now);
                if !open(old) && change != Some(Change::Merged) {
                    continue;
                }
                let live = current.find(old);
                let pr = live.unwrap_or(old);
                let (gap, fade) = match change {
                    Some(Change::New) => ((t / 0.26).min(1.), ((t - 0.156) / 0.104).clamp(0., 1.)),
                    Some(Change::Merged) => (
                        ((1.84 - t) / 0.24).clamp(0., 1.),
                        ((1.696 - t) / 0.096).clamp(0., 1.),
                    ),
                    _ => (1., 1.),
                };
                if gap == 0. {
                    continue;
                }
                let light = if t > 0. { (1. - t / 1.4).max(0.) } else { 0. };
                let label = format!(
                    "{} #{} · {} · {} {} {}",
                    pr.repo,
                    pr.number,
                    pr.title,
                    pr.state,
                    pr.review,
                    if pr.checks_failing {
                        "Checks failing"
                    } else {
                        ""
                    }
                );
                let intent = if pr.url.starts_with("https://github.com/") {
                    Intent::PullRequest(pr.url.clone())
                } else {
                    choose.clone()
                };
                let control = Control::dashboard(key, label, pull_row(pr, left, light), 37.);
                let action = if live.is_some() {
                    bind(control, intent, cx)
                } else {
                    control.inert()
                };
                group = group.child(
                    div()
                        .flex_none()
                        .h(units(37. * gap))
                        .when(gap < 1., |d| d.overflow_hidden())
                        .opacity(fade)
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
                                    .text_color(rgb(BRIGHT))
                                    .child(status.0.clone()),
                            )
                            .child(small().truncate().child(name.clone())),
                    );
                let (mut fill, hover, edge) = if matches!(status.1, Tone::Warning) {
                    (rgb(POINTED), WAITING_HOVER, GOLD)
                } else {
                    (rgb(RAISED), BLOCK_HOVER, SHELL)
                };
                if change == Some(Change::Update) {
                    let light = 0.13 * (1. - t / 1.4).max(0.);
                    fill = rgb(RAISED).blend(rgb(BRIGHT).opacity(light));
                }
                let button = Control::raised(
                    key,
                    format!("{} · {name}", status.0),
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
                    .px(units(10.))
                    .gap(units(9.))
                    .child(tile())
                    .child(div().min_w_0().flex_1().truncate().child(name.clone()))
                    .child(icon(Icon::Todo, DIM))
                    .child(n.to_string());
                let button = Control::dashboard(
                    format!("todo-{slug}"),
                    format!("{name}, {n} to-dos"),
                    body,
                    42.,
                );
                todos = todos.child(if n > 0 {
                    bind(button, Intent::Todos(slug.clone()), cx)
                } else {
                    button.inert()
                });
            }
        }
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
                    .child(section("Open pull requests", pulls))
                    .child(prs),
            )
            .child(
                column()
                    .flex_none()
                    .when(wide, |d| d.w(units(320.)))
                    .child(section("Waiting for you", attention))
                    .child(waiting)
                    .child(section("To-dos", tasks).mt(units(18.)))
                    .when(self.dash.layout().iter().any(|g| g.todos > 0), |d| {
                        d.child(todos)
                    }),
            );
        panel.child(body)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failed_refresh_keeps_the_age_and_rate_limits_expire() {
        let mut d = v1::DashboardStatus {
            failed: true,
            checked_at: Some(prost_types::Timestamp {
                seconds: 60,
                nanos: 0,
            }),
            ..Default::default()
        };
        d.paused_until = Some(prost_types::Timestamp {
            seconds: 181,
            nanos: 0,
        });
        assert!(freshness(&d, 180).contains("paused"));
        assert!(freshness(&d, 181).contains("2 min ago"));
        d.signed_out = true;
        assert!(freshness(&d, 181).contains("Signed out"));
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
}
