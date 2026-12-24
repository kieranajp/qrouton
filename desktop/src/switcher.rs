use crate::{
    commands::{Intent, Layer},
    strings,
    theme::*,
    ui::{ActionIcon, Control, Navigation, OptionRow, Status, Tone},
    window::Workbench,
};
use gpui::{Context, Div, Role, prelude::*, px, rgb};
use qrouton_rpc::v1::SessionRow;

pub(crate) fn label(row: &SessionRow) -> &str {
    if row.name.is_empty() {
        &row.slug
    } else {
        &row.name
    }
}
fn repos(row: &SessionRow) -> String {
    match row.repos.as_slice() {
        [] => row.slug.clone(),
        [one] => one.name.clone(),
        [one, rest @ ..] => format!("{} +{}", one.name, rest.len()),
    }
}
fn activity(row: &SessionRow) -> (String, Tone) {
    let Some(s) = row.summary.as_ref() else {
        return ("Unknown".into(), Tone::Quiet);
    };
    if !s.running {
        return ("Idle".into(), Tone::Quiet);
    }
    match s.state.as_str() {
        "needs_you" => ("Needs you".into(), Tone::Failure),
        _ if s.attention == "unread" => ("Unread".into(), Tone::Warning),
        "working" | "waiting_agents" | "" if s.coverage == "full" && s.active > 1 => (
            format!(
                "{} agent{}",
                s.active - 1,
                if s.active == 2 { "" } else { "s" }
            ),
            Tone::Quiet,
        ),
        "waiting_agents" => ("Waiting on agents".into(), Tone::Quiet),
        "your_turn" => ("Your turn".into(), Tone::Info),
        "failed" => ("Failed".into(), Tone::Failure),
        "idle" => ("Idle".into(), Tone::Quiet),
        "working" | "" => ("Working".into(), Tone::Working),
        "done" | "ended" => ("Ended".into(), Tone::Quiet),
        _ => ("Unknown".into(), Tone::Quiet),
    }
}
fn initials(session: &SessionRow) -> String {
    if session.initials.is_empty() {
        label(session)
            .split_whitespace()
            .filter_map(|s| s.chars().next())
            .take(2)
            .collect()
    } else {
        session.initials.clone()
    }
}
impl Workbench {
    pub(crate) fn rail(&self, wide: bool, cx: &mut Context<Self>) -> Div {
        let chrome = &self.view.chrome;
        let mut list = column()
            .id("sessions")
            .track_scroll(&self.rail_scroll)
            .flex_1()
            .gap(px(2.))
            .overflow_y_scroll();
        for session in &chrome.sessions {
            let slug = session.slug.clone();
            let active = slug == chrome.slug;
            let (state, tone) = activity(session);
            let name = label(session).to_owned();
            let item = Control::navigation(
                format!("session-{slug}"),
                Navigation {
                    name,
                    initials: initials(session),
                    detail: repos(session),
                    status: Status(state, tone),
                    sticker: chrome
                        .stickers
                        .iter()
                        .find(|s| s.id == session.sticker)
                        .map(|s| s.symbol.clone()),
                    documents: session.docs,
                    todos: session.todos.as_ref().map_or(0, |t| t.open),
                    selected: active,
                },
                wide,
            );
            list = list.child(
                self.bind(item, Intent::Choose(slug), cx)
                    .reveal(&self.rail_scroll),
            );
        }
        let mut rail = column()
            .flex_none()
            .w(px(self.rail_width()))
            .bg(rgb(CHROME))
            .border_r_1()
            .border_color(rgb(LINE))
            .p(px(if wide { 8. } else { 6. }))
            .gap(px(6.))
            .child(self.bind(
                Control::icon(
                    "dashboard",
                    strings::DASHBOARD,
                    ActionIcon::Dashboard,
                    wide.then_some(strings::DASHBOARD),
                ),
                Intent::Choose(String::new()),
                cx,
            ));
        if wide {
            rail = rail.child(small().px_2().mt_2().child(strings::SESSIONS));
        }
        rail.child(list).child(self.bind(
            Control::icon(
                "new-session",
                "New session in Wails",
                ActionIcon::Add,
                wide.then_some("New session"),
            ),
            Intent::Fallback,
            cx,
        ))
    }

    pub(crate) fn open_switcher(&mut self, cx: &mut Context<Self>) {
        if self.composition.marked.is_empty() && !self.field.composing() {
            self.dismiss(cx);
            self.switcher = true;
            self.choice = 0;
            self.results = Default::default();
            cx.notify();
        }
    }
    fn matches(&self) -> Vec<Option<&SessionRow>> {
        let query = self.field.text().trim().to_lowercase();
        let dashboard = "dashboard".contains(&query).then_some(None);
        dashboard
            .into_iter()
            .chain(
                self.view
                    .chrome
                    .sessions
                    .iter()
                    .filter(|s| {
                        [&s.name, &s.slug]
                            .into_iter()
                            .chain(s.repos.iter().map(|r| &r.name))
                            .any(|text| text.to_lowercase().contains(&query))
                    })
                    .map(Some),
            )
            .collect()
    }
    pub(crate) fn move_choice(&mut self, step: isize, cx: &mut Context<Self>) {
        let len = self.matches().len();
        if len > 0 {
            self.choice = (self.choice as isize + step).rem_euclid(len as isize) as usize;
            self.results.scroll_to_item(self.choice);
        }
        cx.notify();
    }
    pub fn selected_session(&self) -> Option<&str> {
        self.matches()
            .get(self.choice)
            .map(|result| result.map_or("", |s| s.slug.as_str()))
    }
    pub(crate) fn chooser(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let mut choices = column()
            .id("choices")
            .role(Role::ListBox)
            .overflow_y_scroll()
            .track_scroll(&self.results)
            .max_h(px((self.height * 0.55).max(64.)));
        let matches = self.matches();
        if matches.is_empty() {
            choices = choices.child(small().p_3().child("No matching sessions"));
        }
        for (i, s) in matches.iter().enumerate() {
            let slug = s.map(|s| s.slug.clone()).unwrap_or_default();
            let title = s.map(label).unwrap_or(strings::DASHBOARD);
            let current = slug == self.view.chrome.slug;
            let item = Control::option(
                format!("option-{slug}"),
                OptionRow {
                    name: title.to_owned(),
                    detail: s.map(|s| {
                        let (state, tone) = activity(s);
                        (initials(s), repos(s), Status(state, tone))
                    }),
                    current,
                    selected: i == self.choice,
                    index: i,
                    count: matches.len(),
                },
            );
            choices = choices.child(self.bind_in(Layer::Switcher, item, Intent::Choose(slug), cx));
        }
        column()
            .id("switcher")
            .role(Role::Dialog)
            .aria_label("Switch session")
            .w(px(560.))
            .max_w_full()
            .bg(rgb(HOVER))
            .border_1()
            .border_color(rgb(EDGE))
            .rounded(px(12.))
            .shadow_xl()
            .p(px(8.))
            .gap(px(4.))
            .occlude()
            .child(
                row()
                    .px_2()
                    .pb_2()
                    .border_b_1()
                    .border_color(rgb(EDGE))
                    .child(self.search_box("Search sessions", cx)),
            )
            .child(choices)
            .child(
                small()
                    .border_t_1()
                    .border_color(rgb(EDGE))
                    .p_2()
                    .child("↑ ↓ to choose, Enter to open, Esc to close"),
            )
    }
}
