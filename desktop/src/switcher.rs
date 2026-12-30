mod drag;
mod label;
pub(crate) mod search;
use crate::{
    commands::{Intent, Layer},
    field::Editor,
    session::View,
    strings,
    theme::*,
    ui::{ActionIcon, Button, Control, KeySize, OptionRow},
    ui::{RowState, SelectionEdges, SessionContent},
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
    failed: Option<Failure>,
}

/// A session that would not open.
struct Failure {
    slug: String,
    reason: String,
}

impl Switcher {
    pub fn fail(&mut self, slug: String, reason: String) {
        self.failed = Some(Failure { slug, reason });
    }

    pub fn failing(&self) -> bool {
        self.failed.is_some()
    }

    pub fn retry(&mut self) {
        self.failed = None;
    }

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
        self.failed = None;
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
        self.failed.take_if(|failed| {
            !failed.slug.is_empty() && !sessions.iter().any(|row| row.slug == failed.slug)
        });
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
        self.failed = None;
        let len = self.results.len();
        if len > 0 {
            let from = self
                .position(sessions)
                .map_or(if step > 0 { -1 } else { 0 }, |i| i as isize);
            self.select((from + step).rem_euclid(len as isize) as usize, sessions);
        }
    }
}

pub(crate) struct Rail {
    owner: gpui::WeakEntity<Workbench>,
    pub(crate) rows: std::rc::Rc<[SessionContent]>,
    scroll: gpui::ScrollHandle,
    edges: SelectionEdges,
    moving: Option<drag::Moving>,
    dragged: bool,
    press: gpui::Point<gpui::Pixels>,
    /// The sessions in the order last drawn, and the space between them.
    drawn: Vec<String>,
    gap: gpui::Pixels,
    label: label::Label,
}

impl Rail {
    pub fn new(cx: &mut Context<Workbench>) -> gpui::Entity<Self> {
        let main = cx.entity();
        cx.new(move |cx: &mut Context<Self>| {
            cx.observe(&main, |_, _, cx| cx.notify()).detach();
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(std::time::Duration::from_secs(60))
                        .await;
                    if this.update(cx, |rail, cx| rail.tick(cx)).is_err() {
                        break;
                    }
                }
            })
            .detach();
            Self {
                owner: main.downgrade(),
                rows: Default::default(),
                scroll: Default::default(),
                edges: Default::default(),
                moving: None,
                dragged: false,
                press: Default::default(),
                drawn: Vec::new(),
                gap: Default::default(),
                label: Default::default(),
            }
        })
    }

    pub fn reconcile(&mut self, old: &View, next: &View, switched: bool, rows_changed: bool) {
        if switched {
            self.edges.change(&old.chrome.slug, &next.chrome.slug);
            if let Some(index) = next
                .chrome
                .sessions
                .iter()
                .position(|row| row.slug == next.chrome.slug)
            {
                self.scroll.scroll_to_item(index);
            }
        }
        if rows_changed || old.chrome.stickers != next.chrome.stickers {
            self.rows =
                SessionContent::prepare(&next.chrome.sessions, &next.chrome.stickers).into();
        }
    }

    fn tick(&mut self, cx: &mut Context<Self>) {
        let now = std::time::SystemTime::now();
        let mut changed = false;
        if let Some(rows) = std::rc::Rc::get_mut(&mut self.rows) {
            for row in rows {
                changed |= row.refresh_age(now);
            }
        }
        if changed {
            cx.notify();
        }
        if let Some(entity) = self.owner.upgrade() {
            let main = entity.read(cx);
            if main.view.chrome.slug.is_empty() || (changed && main.editor.switcher().is_some()) {
                gpui::App::notify(cx, entity.entity_id());
            }
        }
    }
}

impl Render for Rail {
    fn render(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.edges.sample(window, cx.reduce_motion());
        self.check_drag(window, cx);
        self.gap = pixels(window, ROW_GAP);
        let owner = self.owner.clone();
        owner
            .update(cx, |main, cx| {
                let sessions = &main.view.chrome.sessions;
                self.drawn = sessions.iter().map(|row| row.slug.clone()).collect();
                let named = self.named(main, window, cx);
                main.rail_body(self, main.resizable_rail(), named, cx)
            })
            .unwrap_or_else(|_| column())
    }
}
impl Workbench {
    fn rail_body(
        &self,
        rail: &Rail,
        resizable: bool,
        named: Option<usize>,
        cx: &mut Context<Self>,
    ) -> Div {
        self.count_draw(|counts| counts.rail += 1);
        let wide = self.wide_rail();
        let chrome = &self.view.chrome;
        let mut list = column()
            .id("sessions")
            .role(Role::Group)
            .aria_label(strings::SESSIONS)
            .track_scroll(&rail.scroll)
            .flex_1()
            .gap(units(ROW_GAP))
            .px(units(RING_OFFSET))
            .py(units(RING_OFFSET))
            .overflow_y_scroll();
        let narrow = wide && self.rail_width() < 220.;
        let movable = self.can_move_sessions();
        let opening = |slug: &str| self.editor.switcher().is_none() && self.opening(slug);
        for (session, content) in chrome.sessions.iter().zip(rail.rows.iter()) {
            let slug = session.slug.clone();
            let selected = slug == chrome.slug;
            let opening = opening(&slug);
            let item = Control::rail_item(
                format!("session-{slug}"),
                content,
                RowState {
                    selected,
                    wide,
                    narrow,
                    opening,
                    edge: rail.edges.depth(&slug, selected),
                    tip: self.popup.is_none(),
                    ..Default::default()
                },
            );
            let item = match rail.label.key(&slug) {
                Some(key) => item.track(key),
                None => item,
            };
            let corner = (self.view.mode == crate::session::Mode::Normal
                && !chrome.stickers.is_empty())
            .then(|| {
                self.bind(
                    content.sticker_control(&slug, wide, opening),
                    Intent::Session(slug.clone(), crate::session_menu::Operation::Sticker),
                    cx,
                )
                .reveal(&rail.scroll)
            });
            let lit = matches!(&self.popup,Some(crate::commands::Popup::Session(target,_)) if *target==slug);
            let item = item
                .content(|el| el.when(lit, |el| el.bg(rgb(if selected { RAISED } else { HOVER }))));
            let item = if movable {
                self.draggable(item, &slug)
            } else {
                item
            };
            let select = self
                .bind(item, Intent::Choose(slug.clone()), cx)
                .reveal(&rail.scroll);
            let mark = rail.mark(&slug, &chrome.sessions);
            let press = cx.listener(|this, event: &gpui::MouseDownEvent, _, cx| {
                this.rail.update(cx, |rail, _| rail.pressed(event.position))
            });
            list = list.child(
                drag::marked(column(), mark)
                    .flex_none()
                    .group("rail-row")
                    .child(select)
                    .children(corner)
                    .on_mouse_down(gpui::MouseButton::Left, press)
                    .on_mouse_down(
                        gpui::MouseButton::Right,
                        cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                            if this.view.mode == crate::session::Mode::Normal
                                && this.layer() == Layer::Workbench
                                && !this.composing()
                            {
                                this.context_menu(
                                    event.position,
                                    crate::commands::Popup::Session(slug.clone(), None),
                                    window,
                                    cx,
                                );
                            }
                        }),
                    ),
            );
        }
        let size = if wide {
            KeySize::Standard
        } else {
            KeySize::Small
        };
        let pad = if wide { 11. } else { SIDE };
        let separate = self.separate_frame();
        let native = cfg!(target_os = "macos");
        // The window's own buttons fill a collapsed sidebar's header on macOS.
        let low = native && !wide;
        let switch = self.bind(
            Control::icon("switch", strings::SWITCH_SESSION, ActionIcon::Switch, None).size(size),
            Intent::Switch,
            cx,
        );
        let (switch, low_switch) = if low {
            (None, Some(switch))
        } else {
            (Some(switch), None)
        };
        let header = row()
            .h(units(HEADER))
            .flex_none()
            .justify_center()
            .gap(units(MAIN_GAP))
            .when(wide, |d| d.px(units(pad)).justify_start())
            .when(!separate, |d| {
                d.children(self.frame_buttons(crate::commands::Layer::Workbench, true, cx))
            })
            .when(native && wide, |d| {
                d.pl(units(self.frame.left_width(self.view.scale())))
            })
            .children(switch)
            .when(!native, |d| {
                d.child(
                    self.bind(
                        Control::icon("app", strings::MAIN_MENU, ActionIcon::Menu, None)
                            .size(size)
                            .latched(matches!(self.popup, Some(crate::commands::Popup::App)))
                            .menu_key(&self.app_key),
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
            .size_full()
            .bg(rgb(RAIL))
            .pb(units(13.))
            .child(crate::frame::header(header))
            .child(column().px(units(pad)).flex_none().child(dashboard))
            .child(
                column()
                    .flex_1()
                    .px(units(pad - RING_OFFSET))
                    .mt(units(13.))
                    .mb(units(5.))
                    .child(list)
                    .child(self.drag_tracker(cx))
                    .when(!wide, |d| d.child(self.label_tracker())),
            )
            .children(named.map(|index| {
                let slug = &chrome.sessions[index].slug;
                rail.label(index, *slug == chrome.slug, opening(slug))
            }))
            .children(
                low_switch.map(|key| row().justify_center().pb(units(8.)).flex_none().child(key)),
            )
            .children(
                self.update_control(wide, cx)
                    .map(|key| column().px(units(pad)).pb(units(8.)).flex_none().child(key)),
            )
            .child(column().px(units(pad)).flex_none().child(self.bind(
                Control::icon(
                    "new-session",
                    strings::NEW_SESSION,
                    ActionIcon::Add,
                    wide.then_some(strings::NEW_SESSION),
                ),
                Intent::Desktop(crate::commands::Shortcut::NewSession),
                cx,
            )))
            .when(resizable, |d| d.child(self.divider(Divider::Rail, cx)))
    }

    pub(crate) fn open_switcher(&mut self, cx: &mut Context<Self>) {
        self.transition(
            Editor::Switcher {
                field: crate::text_input::Input::embedded(&self.focus, Default::default()),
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
            strings::NO_SESSIONS.to_owned()
        } else if model.results.is_empty() {
            strings::NO_MATCHING_SESSIONS.to_owned()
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
        let rows = self.rail.read(cx).rows.clone();
        for (i, hit) in model.results.iter().enumerate() {
            let slug = hit
                .session
                .map(|j| sessions[j].slug.clone())
                .unwrap_or_default();
            let current = slug == self.view.chrome.slug;
            let item = Control::option(
                format!("option-{slug}"),
                OptionRow {
                    session: hit.session.map(|j| &rows[j]),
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
        crate::ui::dialog(
            column(),
            "switcher",
            strings::SWITCH_SESSION,
            crate::ui::Edge::Outline,
            self.view.scale(),
        )
        .w(units(440.))
        .max_w_full()
        .max_h_full()
        .bg(rgb(CHROME))
        .rounded(units(DIALOG_RADIUS))
        .p(units(16.))
        .pb(units(15.))
        .child(row().flex_none().mb(units(10.)).child(self.search_box(
            strings::SEARCH_SESSIONS,
            None,
            cx,
        )))
        .child(choices)
        .child(if let Some(failed) = &model.failed {
            self.open_failed(failed, cx)
        } else {
            small()
                .id("session-count")
                .role(Role::Status)
                .aria_label(strings::SESSION_RESULTS)
                .aria_value(summary.clone())
                .flex_none()
                .h(units(28.))
                .line_height(units(28.))
                .pl(units(6.))
                .mt(units(7.))
                .when(!model.results.is_empty(), |el| el.child(summary))
        })
    }
    fn open_failed(&self, failed: &Failure, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let title = format!("Couldn’t open {}", self.session_name(&failed.slug));
        row()
            .id("switch-failed")
            .role(Role::Alert)
            .aria_label(format!("{title}. {}", failed.reason))
            .flex_none()
            .min_h(units(28.))
            .mt(units(7.))
            .pl(units(6.))
            .gap(units(MAIN_GAP))
            .child(
                column()
                    .flex_1()
                    .child(gpui::div().text_color(rgb(RED)).child(title))
                    .when(!failed.reason.is_empty(), |el| {
                        el.child(small().child(failed.reason.clone()))
                    }),
            )
            .child(self.bind_in(
                Layer::Switcher,
                Control::button("switch-again", strings::TRY_AGAIN, Button::Neutral),
                Intent::Choose(failed.slug.clone()),
                cx,
            ))
    }
}
