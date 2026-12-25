pub(crate) mod search;
use crate::{
    commands::{Intent, Layer},
    field::Editor,
    strings,
    theme::*,
    ui::{ActionIcon, Control, KeySize, OptionRow},
    window::{Divider, Workbench},
};
use gpui::{Context, Div, Role, prelude::*, rgb};
use qrouton_rpc::v1::SessionRow;
use search::{SessionMatch, session_matches};

#[derive(Default)]
pub(crate) struct Switcher {
    results: Vec<SessionMatch>,
    selected: Option<String>,
    scroll: gpui::ScrollHandle,
    query: String,
}

impl Switcher {
    pub fn new(sessions: &[SessionRow], current: &str, recent: &[String]) -> Self {
        let mut model = Self::default();
        model.refresh(sessions, None);
        let index = model.initial(sessions, current, recent);
        model.select(index, sessions);
        model
    }

    fn initial(&self, sessions: &[SessionRow], current: &str, recent: &[String]) -> usize {
        recent
            .iter()
            .rev()
            .filter(|s| *s != current)
            .find_map(|slug| self.index(slug, sessions))
            .or_else(|| {
                self.results
                    .iter()
                    .position(|hit| hit.session.is_some_and(|i| sessions[i].slug != current))
            })
            .unwrap_or(0)
    }

    pub fn filter(
        &mut self,
        query: &str,
        sessions: &[SessionRow],
        current: &str,
        recent: &[String],
    ) {
        if query == self.query {
            return;
        }
        self.query = query.to_owned();
        self.results = session_matches(query, sessions);
        self.scroll.set_offset(Default::default());
        let index = if query.trim().is_empty() {
            self.initial(sessions, current, recent)
        } else {
            self.results
                .iter()
                .position(|hit| {
                    hit.rank == self.results[0].rank
                        && hit.session.map_or("", |i| &sessions[i].slug) != current
                })
                .unwrap_or(0)
        };
        self.select(index, sessions);
    }

    pub fn refresh(&mut self, sessions: &[SessionRow], previous: Option<usize>) {
        self.results = session_matches(&self.query, sessions);
        if let Some(i) = self.position(sessions) {
            if Some(i) != previous {
                self.scroll.scroll_to_item(i);
            }
        } else {
            self.selected = None;
        }
    }

    pub fn reveal(&self, sessions: &[SessionRow]) {
        if let Some(index) = self.position(sessions) {
            self.scroll.scroll_to_item(index);
        }
    }

    pub fn highlight(&mut self, slug: &str, sessions: &[SessionRow]) {
        if let Some(index) = self.index(slug, sessions) {
            self.select(index, sessions);
        }
    }

    pub fn contains(&self, slug: &str, sessions: &[SessionRow]) -> bool {
        self.index(slug, sessions).is_some()
    }

    pub fn position(&self, sessions: &[SessionRow]) -> Option<usize> {
        self.index(self.selected.as_deref()?, sessions)
    }

    fn index(&self, slug: &str, sessions: &[SessionRow]) -> Option<usize> {
        self.results
            .iter()
            .position(|hit| hit.session.map_or("", |i| sessions[i].slug.as_str()) == slug)
    }

    fn select(&mut self, i: usize, sessions: &[SessionRow]) {
        self.selected = self.results.get(i).map(|row| {
            row.session
                .map(|j| sessions[j].slug.clone())
                .unwrap_or_default()
        });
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
    pub(crate) fn rail(&self, resizable: bool, cx: &mut Context<Self>) -> Div {
        let wide = self.wide_rail();
        let chrome = &self.view.chrome;
        let mut list = column()
            .id("sessions")
            .role(Role::Group)
            .aria_label(strings::SESSIONS)
            .track_scroll(&self.rail_scroll)
            .flex_1()
            .gap(units(ROW_GAP))
            .px(units(RING_OFFSET))
            .py(units(RING_OFFSET))
            .overflow_y_scroll();
        let narrow = wide && self.rail_width() < 220.;
        for (session, content) in chrome.sessions.iter().zip(&self.session_rows) {
            let slug = session.slug.clone();
            let item = Control::rail_item(
                format!("session-{slug}"),
                content,
                slug == chrome.slug,
                wide,
                narrow,
                self.edges.depth(&slug, slug == chrome.slug),
                self.editor.switcher().is_none() && self.opening(&slug),
            );
            list = list.child(
                self.bind(item, Intent::Choose(slug.clone()), cx)
                    .on_context(cx.listener(
                        move |this, event: &gpui::MouseDownEvent, window, cx| {
                            if this.view.mode == crate::session::Mode::Normal
                                && this.layer() == Layer::Workbench
                            {
                                this.focus.focus(window, cx);
                                this.menu_point = Some(event.position);
                                this.menu_origin = None;
                                this.run(Intent::SessionMenu(slug.clone()), window, cx);
                            }
                        },
                    ))
                    .reveal(&self.rail_scroll),
            );
        }
        let size = if wide {
            KeySize::Standard
        } else {
            KeySize::Small
        };
        let pad = if wide { 11. } else { 9. };
        let separate = self.separate_frame();
        let native = cfg!(target_os = "macos");
        let header = row()
            .h(units(HEADER))
            .flex_none()
            .justify_center()
            .gap(units(MAIN_GAP))
            .when(wide, |d| d.px(units(pad)).justify_start())
            .when(!separate, |d| d.children(self.frame_buttons(true, cx)))
            .when(native && wide, |d| {
                d.pl(units(self.frame.left_width(self.view.scale())))
            })
            .child(self.bind(
                Control::icon("switch", "Switch session", ActionIcon::Switch, None).size(size),
                Intent::Switch,
                cx,
            ))
            .when(!native, |d| {
                d.child(
                    self.bind(
                        Control::icon("app", "Main menu", ActionIcon::Menu, None)
                            .size(size)
                            .latched(matches!(self.popup, Some(crate::commands::Popup::App))),
                        Intent::AppMenu,
                        cx,
                    ),
                )
            });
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
            .w(units(self.rail_width()))
            .bg(rgb(RAIL))
            .pb(units(13.))
            .when(native && !wide, |d| {
                d.child(crate::frame::header(
                    gpui::div().flex_none().h(units(HEADER)),
                ))
            })
            .child(crate::frame::header(header))
            .child(column().px(units(pad)).flex_none().child(dashboard))
            .child(
                column()
                    .flex_1()
                    .px(units(pad - RING_OFFSET))
                    .mt(units(13.))
                    .mb(units(5.))
                    .child(list),
            )
            .child(column().px(units(pad)).flex_none().child(self.bind(
                Control::icon(
                    "new-session",
                    if self.view.mode == crate::session::Mode::Normal {
                        "New session"
                    } else {
                        "New session in Wails"
                    },
                    ActionIcon::Add,
                    wide.then_some("New session"),
                ),
                if self.view.mode == crate::session::Mode::Normal {
                    Intent::Desktop(crate::commands::Shortcut::NewSession)
                } else {
                    Intent::Fallback
                },
                cx,
            )))
            .when(resizable, |d| d.child(self.divider(Divider::Rail, cx)))
    }

    pub(crate) fn open_switcher(&mut self, cx: &mut Context<Self>) {
        self.transition(
            Editor::Switcher {
                field: Default::default(),
                model: Switcher::new(
                    &self.view.chrome.sessions,
                    &self.view.chrome.slug,
                    &self.recent_sessions,
                ),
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
        let sessions = &self.view.chrome.sessions;
        let row_height = NAV_HEIGHT + STRONG_DEPTH;
        let list_height = if sessions.len() > 5 {
            KEY_LARGE + MAIN_GAP + 5.5 * row_height
        } else {
            52. + sessions.len() as f32 * row_height
        };
        let mut choices = column()
            .id("choices")
            .debug_selector(|| "choices".to_owned())
            .gap(units(STRONG_DEPTH))
            .role(Role::ListBox)
            .aria_label(strings::SESSIONS)
            .overflow_y_scroll()
            .track_scroll(&model.scroll)
            .h(units(list_height))
            .pt(units(3.))
            .pb(units(6.));
        let selected = model.position(sessions);
        let count = model
            .results
            .iter()
            .filter(|hit| hit.session.is_some())
            .count();
        let summary = if sessions.is_empty() {
            "No sessions yet".to_owned()
        } else if model.results.is_empty() {
            "No matching sessions".to_owned()
        } else {
            format!("{count} session{}", if count == 1 { "" } else { "s" })
        };
        if model.results.is_empty() {
            choices = choices.child(
                gpui::div()
                    .px(units(14.))
                    .py(units(18.))
                    .text_color(rgb(DIM))
                    .child(summary.clone()),
            );
        }
        for (i, hit) in model.results.iter().enumerate() {
            let slug = hit
                .session
                .map(|j| sessions[j].slug.clone())
                .unwrap_or_default();
            let current = slug == self.view.chrome.slug;
            let item = Control::option(
                format!("option-{slug}"),
                OptionRow {
                    session: hit.session.map(|j| &self.session_rows[j]),
                    hit,
                    current,
                    selected: Some(i) == selected,
                    opening: self.opening(&slug),
                    index: i,
                    count: model.results.len(),
                },
            );
            let action = if self.switching.is_some() && Some(i) != selected {
                item.disabled()
            } else {
                self.bind_in(Layer::Switcher, item, Intent::Choose(slug), cx)
            };
            choices = choices.child(action);
        }
        column()
            .id("switcher")
            .role(Role::Dialog)
            .aria_label("Switch session")
            .w(units(440.))
            .max_w_full()
            .max_h_full()
            .bg(rgb(CHROME))
            .rounded(units(10.))
            .shadow_xl()
            .p(units(16.))
            .pb(units(15.))
            .occlude()
            .child(row().flex_none().mb(units(10.)).child(self.search_box(
                "Search sessions",
                None,
                cx,
            )))
            .child(choices)
            .child(
                small()
                    .id("session-count")
                    .role(Role::Status)
                    .aria_label("Session results")
                    .aria_value(summary.clone())
                    .flex_none()
                    .h(units(28.))
                    .line_height(units(28.))
                    .pl(units(6.))
                    .mt(units(7.))
                    .when(!model.results.is_empty(), |el| el.child(summary)),
            )
    }
}
