use crate::{
    commands::{Intent, Layer},
    field::Editor,
    strings,
    theme::*,
    ui::{ActionIcon, Control, KeySize, OptionRow},
    window::Workbench,
};
use gpui::{Context, Div, Role, prelude::*, px, rgb};
use qrouton_rpc::v1::SessionRow;

#[derive(Default)]
pub(crate) struct Switcher {
    results: Vec<Option<usize>>,
    selected: Option<String>,
    scroll: gpui::ScrollHandle,
    query: String,
}

impl Switcher {
    pub fn new(sessions: &[SessionRow]) -> Self {
        let mut model = Self::default();
        model.refresh(sessions, None);
        model.select(0, sessions);
        model
    }

    pub fn filter(&mut self, query: &str, sessions: &[SessionRow]) {
        if query != self.query {
            self.query = query.to_owned();
            self.refresh(sessions, None);
            self.select(0, sessions);
        }
    }

    pub fn refresh(&mut self, sessions: &[SessionRow], previous: Option<usize>) {
        let query = self.query.trim().to_lowercase();
        self.results.clear();
        if "dashboard".contains(&query) {
            self.results.push(None);
        }
        self.results
            .extend(sessions.iter().enumerate().filter_map(|(i, s)| {
                [&s.name, &s.slug]
                    .into_iter()
                    .chain(s.repos.iter().map(|r| &r.name))
                    .any(|text| text.to_lowercase().contains(&query))
                    .then_some(Some(i))
            }));
        if let Some(i) = self.position(sessions) {
            if Some(i) != previous {
                self.scroll.scroll_to_item(i);
            }
        } else {
            self.selected = None;
        }
    }

    fn rows<'a>(
        &'a self,
        sessions: &'a [SessionRow],
    ) -> impl Iterator<Item = Option<&'a SessionRow>> {
        self.results.iter().map(|i| i.map(|i| &sessions[i]))
    }

    pub fn contains(&self, slug: &str, sessions: &[SessionRow]) -> bool {
        self.index(slug, sessions).is_some()
    }

    pub fn position(&self, sessions: &[SessionRow]) -> Option<usize> {
        self.index(self.selected.as_deref()?, sessions)
    }

    fn index(&self, slug: &str, sessions: &[SessionRow]) -> Option<usize> {
        self.rows(sessions)
            .position(|s| s.map_or("", |s| s.slug.as_str()) == slug)
    }

    fn select(&mut self, i: usize, sessions: &[SessionRow]) {
        self.selected = self
            .results
            .get(i)
            .map(|row| row.map(|j| sessions[j].slug.clone()).unwrap_or_default());
        self.scroll.scroll_to_item(i);
    }

    pub fn advance(&mut self, step: isize, sessions: &[SessionRow]) {
        let len = self.results.len();
        if len > 0 {
            let from = self
                .position(sessions)
                .map_or(if step > 0 { -1 } else { 0 }, |i| i as isize);
            self.select((from + step).rem_euclid(len as isize) as usize, sessions);
        }
    }
}

impl Workbench {
    pub(crate) fn rail(&self, wide: bool, cx: &mut Context<Self>) -> Div {
        let chrome = &self.view.chrome;
        let mut list = column()
            .id("sessions")
            .role(Role::Group)
            .aria_label(strings::SESSIONS)
            .track_scroll(&self.rail_scroll)
            .flex_1()
            .gap(px(3.))
            .px(px(RING_OFFSET))
            .py(px(RING_OFFSET))
            .overflow_y_scroll();
        for (session, content) in chrome.sessions.iter().zip(&self.session_rows) {
            let slug = session.slug.clone();
            let item = Control::navigation(
                format!("session-{slug}"),
                content,
                slug == chrome.slug,
                wide,
            );
            list = list.child(
                self.bind(item, Intent::Choose(slug), cx)
                    .reveal(&self.rail_scroll),
            );
        }
        let hint = if cfg!(target_os = "macos") {
            "⌘K"
        } else if self.workspace.reading().is_some() || self.view.current().is_none() {
            "Ctrl+K"
        } else {
            "Ctrl+Shift+K"
        };
        let size = if wide {
            KeySize::Standard
        } else {
            KeySize::Small
        };
        let pad = if wide { 10. } else { 9. };
        let header = row()
            .h(px(HEADER))
            .flex_none()
            .justify_center()
            .gap(px(MAIN_GAP))
            .when(wide, |d| d.px(px(pad)).justify_between())
            .child(
                self.bind(
                    Control::icon(
                        "switch",
                        "Switch session",
                        ActionIcon::Switch,
                        wide.then_some("Switch session"),
                    )
                    .size(size)
                    .shortcut(hint),
                    Intent::Switch,
                    cx,
                ),
            )
            .child(
                self.bind(
                    Control::icon("app", "Settings and Quit", ActionIcon::Menu, None)
                        .size(size)
                        .latched(matches!(self.popup, Some(crate::commands::Popup::App))),
                    Intent::AppMenu,
                    cx,
                ),
            );
        let dashboard = self.bind(
            Control::icon(
                "dashboard",
                strings::DASHBOARD,
                ActionIcon::Dashboard,
                wide.then_some(strings::DASHBOARD),
            )
            .selected(chrome.slug.is_empty()),
            Intent::Choose(String::new()),
            cx,
        );
        column()
            .flex_none()
            .w(px(self.rail_width()))
            .bg(rgb(CHROME))
            .pb(px(13.))
            .child(header)
            .child(column().px(px(pad)).flex_none().child(dashboard))
            .child(
                column()
                    .flex_1()
                    .px(px(pad - RING_OFFSET))
                    .mt(px(13.))
                    .mb(px(5.))
                    .child(list),
            )
            .child(column().px(px(pad)).flex_none().child(self.bind(
                Control::icon(
                    "new-session",
                    "New session in Wails",
                    ActionIcon::Add,
                    wide.then_some("New session"),
                ),
                Intent::Fallback,
                cx,
            )))
    }

    pub(crate) fn open_switcher(&mut self, cx: &mut Context<Self>) {
        self.transition(
            Editor::Switcher {
                field: Default::default(),
                model: Switcher::new(&self.view.chrome.sessions),
            },
            cx,
        );
    }
    pub fn selected_session(&self) -> Option<&str> {
        self.editor.switcher()?.selected.as_deref()
    }
    pub(crate) fn chooser(
        &self,
        model: &Switcher,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let mut choices = column()
            .id("choices")
            .gap(px(3.))
            .role(Role::ListBox)
            .overflow_y_scroll()
            .track_scroll(&model.scroll)
            .max_h(px((self.height * 0.55).max(64.)));
        let sessions = &self.view.chrome.sessions;
        let selected = model.position(sessions);
        if model.results.is_empty() {
            choices = choices.child(small().p_3().child("No matching sessions"));
        }
        for (i, index) in model.results.iter().enumerate() {
            let s = index.map(|j| &sessions[j]);
            let slug = s.map(|s| s.slug.clone()).unwrap_or_default();
            let current = slug == self.view.chrome.slug;
            let item = Control::option(
                format!("option-{slug}"),
                OptionRow {
                    session: index.map(|j| &self.session_rows[j]),
                    current,
                    selected: Some(i) == selected,
                    index: i,
                    count: model.results.len(),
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
