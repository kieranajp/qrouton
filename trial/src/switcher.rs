use crate::{strings, theme::*, window::Workbench};
use gpui::{Context, Div, FontWeight, Role, div, prelude::*, px, rgb};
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
fn activity(row: &SessionRow) -> (String, u32) {
    let Some(s) = row.summary.as_ref() else {
        return ("Unknown".into(), DIM);
    };
    if !s.running {
        return ("Idle".into(), DIM);
    }
    match s.state.as_str() {
        "needs_you" => ("Needs you".into(), RED),
        _ if s.attention == "unread" => ("Unread".into(), GOLD),
        "working" | "waiting_agents" | "" if s.coverage == "full" && s.active > 1 => (
            format!(
                "{} agent{}",
                s.active - 1,
                if s.active == 2 { "" } else { "s" }
            ),
            DIM,
        ),
        "waiting_agents" => ("Waiting on agents".into(), DIM),
        "your_turn" => ("Your turn".into(), BLUE),
        "failed" => ("Failed".into(), RED),
        "idle" => ("Idle".into(), DIM),
        "working" | "" => ("Working".into(), TEAL),
        "done" | "ended" => ("Ended".into(), DIM),
        _ => ("Unknown".into(), DIM),
    }
}
fn tile(session: &SessionRow, active: bool) -> Div {
    let initials = if session.initials.is_empty() {
        label(session)
            .split_whitespace()
            .filter_map(|s| s.chars().next())
            .take(2)
            .collect()
    } else {
        session.initials.clone()
    };
    row()
        .flex_none()
        .size(px(26.))
        .rounded(px(6.))
        .justify_center()
        .text_size(px(11.))
        .font_weight(FontWeight::MEDIUM)
        .bg(rgb(if active { BLUE } else { LINE }))
        .text_color(rgb(if active { TERMINAL } else { TEXT }))
        .child(initials)
}
impl Workbench {
    pub(crate) fn rail(&self, wide: bool, cx: &mut Context<Self>) -> Div {
        let chrome = &self.view.chrome;
        let mut list = column()
            .id("sessions")
            .flex_1()
            .gap(px(2.))
            .overflow_y_scroll();
        for session in &chrome.sessions {
            let slug = session.slug.clone();
            let active = slug == chrome.slug;
            let (state, tone) = activity(session);
            let name = label(session).to_owned();
            let mut item = control(slug.clone(), format!("{name}, {state}"))
                .aria_selected(active)
                .h(px(if wide { 66. } else { 40. }))
                .px(px(7.))
                .gap(px(9.))
                .when(wide, |d| d.items_start().py(px(7.)))
                .when(tone == RED, |d| d.bg(rgb(0x302c38)))
                .when(active, |d| d.bg(rgb(0x3d455c)))
                .child(tile(session, active))
                .on_click(cx.listener(move |this, _, _, cx| this.choose(slug.clone(), cx)));
            let sticker = chrome.stickers.iter().find(|s| s.id == session.sticker);
            if wide {
                let mut facts = row().gap(px(3.)).child(
                    small()
                        .flex_1()
                        .truncate()
                        .text_color(rgb(tone))
                        .child(state),
                );
                if session.docs > 0 {
                    facts = facts
                        .child(icon(Icon::Doc, LAVENDER).size(px(12.)))
                        .child(small().child(session.docs.to_string()));
                }
                if let Some(todos) = &session.todos
                    && todos.open > 0
                {
                    facts = facts
                        .child(icon(Icon::Todo, PEACH).size(px(12.)))
                        .child(small().child(todos.open.to_string()));
                }
                item = item.child(
                    column()
                        .flex_1()
                        .gap(px(1.))
                        .child(
                            row()
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .truncate()
                                        .when(active, |d| d.font_weight(FontWeight::BOLD))
                                        .child(name),
                                )
                                .when_some(sticker, |d, s| d.child(s.symbol.clone())),
                        )
                        .child(small().truncate().child(repos(session)))
                        .child(facts),
                );
            } else if tone == RED || sticker.is_some() {
                item = item.child(
                    small()
                        .absolute()
                        .top_0()
                        .right_0()
                        .px_1()
                        .rounded_full()
                        .bg(rgb(if tone == RED { RED } else { LINE }))
                        .text_color(rgb(if tone == RED { TERMINAL } else { BLUE }))
                        .child(if tone == RED {
                            "!".into()
                        } else {
                            sticker.unwrap().symbol.clone()
                        }),
                );
            }
            list = list.child(item);
        }
        let mut rail = column()
            .flex_none()
            .w(px(self.rail_width()))
            .bg(rgb(CHROME))
            .border_r_1()
            .border_color(rgb(LINE))
            .p(px(if wide { 8. } else { 6. }))
            .gap(px(6.))
            .child(
                control("dashboard", strings::DASHBOARD)
                    .h(px(36.))
                    .justify_start()
                    .gap(px(10.))
                    .child(icon(Icon::Dashboard, DIM))
                    .when(wide, |d| d.child(strings::DASHBOARD))
                    .on_click(cx.listener(|this, _, _, cx| this.choose(String::new(), cx))),
            );
        if wide {
            rail = rail.child(small().px_2().mt_2().child(strings::SESSIONS));
        }
        rail.child(list).child(
            control("new-session", "New session in Wails")
                .justify_start()
                .child(icon(Icon::Plus, GOLD))
                .when(wide, |d| d.child("New session"))
                .on_click(cx.listener(|this, _, _, cx| this.fallback(cx))),
        )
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
    pub(crate) fn pick(&mut self, cx: &mut Context<Self>) {
        if let Some(slug) = self.selected_session() {
            self.choose(slug.to_owned(), cx);
        }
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
            let mut item = control(format!("option-{i}"), title.to_owned())
                .role(Role::ListBoxOption)
                .aria_selected(i == self.choice)
                .aria_position_in_set(i + 1)
                .aria_size_of_set(matches.len())
                .when(i == self.choice, |d| {
                    d.aria_active_descendant().bg(rgb(LINE))
                })
                .justify_start()
                .gap(px(11.))
                .h(px(50.))
                .px(px(10.))
                .text_size(px(14.))
                .on_click(cx.listener(move |this, _, _, cx| this.choose(slug.clone(), cx)));
            if let Some(s) = s {
                let (state, tone) = activity(s);
                item = item
                    .child(tile(s, false))
                    .child(
                        column()
                            .flex_1()
                            .child(div().truncate().child(title.to_owned()))
                            .child(small().truncate().child(repos(s))),
                    )
                    .child(small().text_color(rgb(tone)).child(state));
            } else {
                item = item
                    .child(
                        row()
                            .size(px(26.))
                            .rounded(px(6.))
                            .justify_center()
                            .bg(rgb(EDGE))
                            .child(icon(Icon::Dashboard, DIM)),
                    )
                    .child(div().flex_1().child(title.to_owned()));
            }
            if current {
                item = item.child(small().child("Current"));
            }
            choices = choices.child(item);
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
