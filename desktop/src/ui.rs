use crate::theme::*;
use gpui::{
    App, ClickEvent, Div, ElementId, FocusHandle, FontWeight, MouseButton, MouseDownEvent, Role,
    ScrollHandle, Stateful, Window, canvas, div, prelude::*, px, rgb,
};

#[derive(Clone, Copy)]
pub enum Button {
    Primary,
    Neutral,
    Destructive,
    Quiet,
}
#[derive(Clone, Copy)]
pub enum Tone {
    Quiet,
    Info,
    Warning,
    Failure,
    Working,
    Success,
}
impl Tone {
    pub(crate) fn color(self) -> u32 {
        match self {
            Self::Quiet => DIM,
            Self::Info => BLUE,
            Self::Warning => GOLD,
            Self::Failure => RED,
            Self::Working => TEAL,
            Self::Success => GREEN,
        }
    }
}

pub struct Status(pub String, pub Tone);
impl Status {
    pub(crate) fn inline(self) -> Div {
        div().text_color(rgb(self.1.color())).child(self.0)
    }
    pub(crate) fn label(self) -> Div {
        small().text_color(rgb(self.1.color())).child(self.0)
    }
}

pub enum ActionIcon {
    Find,
    Split(bool),
    CloseTab,
    More(bool),
    NewShell,
    Settings,
    Dashboard,
    Add,
    Previous,
    Next,
    CloseFind,
}

pub enum TabIcon {
    Tree,
    Shell,
    Document,
    Working,
    Waiting,
    Failed,
    Done,
    Badge(String),
}
pub struct Tab {
    pub name: String,
    pub caption: String,
    pub selected: bool,
    pub held: bool,
    pub icon: TabIcon,
    pub status: Option<Status>,
}

pub struct Navigation {
    pub name: String,
    pub initials: String,
    pub detail: String,
    pub status: Status,
    pub sticker: Option<String>,
    pub documents: i32,
    pub todos: i32,
    pub selected: bool,
}

pub struct OptionRow {
    pub name: String,
    pub detail: Option<(String, String, Status)>,
    pub current: bool,
    pub index: usize,
    pub count: usize,
    pub selected: bool,
}

pub enum MenuItem {
    Action,
    Destructive,
    Detail(Status),
    Shortcut(String),
}

pub struct Control {
    body: Stateful<Div>,
    variant: Button,
    role: Role,
    tab_selected: bool,
}
#[derive(IntoElement)]
pub struct Action {
    control: Control,
    enabled: bool,
    scroll: Option<ScrollHandle>,
}
impl RenderOnce for Action {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Control {
            body,
            variant,
            role,
            ..
        } = self.control;
        let body = match variant {
            Button::Primary => body
                .bg(rgb(cx
                    .try_global::<Buttons>()
                    .copied()
                    .unwrap_or_default()
                    .primary))
                .text_color(rgb(TERMINAL)),
            Button::Neutral => body.bg(rgb(LINE)),
            Button::Destructive => body.bg(rgb(LINE)).text_color(rgb(RED)),
            Button::Quiet => body,
        };
        if !self.enabled {
            return body;
        }
        let hover = match variant {
            Button::Primary => SKY,
            Button::Quiet if matches!(role, Role::MenuItem | Role::ListBoxOption) => LINE,
            Button::Quiet => HOVER,
            _ => EDGE,
        };
        let body = if let Some(scroll) = self.scroll {
            reveal_on_focus(body, scroll, window, cx)
        } else {
            body
        };
        body.cursor_pointer()
            .hover(move |el| el.bg(rgb(hover)))
            .active(|el| el.bg(rgb(EDGE)).text_color(rgb(TEXT)))
            .when(role != Role::ListBoxOption, |el| {
                el.tab_index(0)
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                    .focus(|el| el.bg(rgb(FOCUS)).text_color(rgb(TEXT)))
            })
    }
}

impl Control {
    fn new(id: impl Into<ElementId>, name: impl Into<gpui::SharedString>, role: Role) -> Self {
        let id = id.into();
        let body = row()
            .debug_selector(|| id.to_string())
            .id(id)
            .role(role)
            .aria_label(name)
            .flex_none()
            .h(px(CONTROL_HEIGHT))
            .px(px(PAD))
            .rounded(px(RADIUS))
            .justify_center()
            .whitespace_nowrap();
        Self {
            body,
            variant: Button::Quiet,
            role,
            tab_selected: false,
        }
    }
    fn content(mut self, f: impl FnOnce(Stateful<Div>) -> Stateful<Div>) -> Self {
        self.body = f(self.body);
        self
    }
    pub fn on_activate(
        self,
        listener: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Action {
        Action {
            control: self.content(|el| el.on_click(listener)),
            enabled: true,
            scroll: None,
        }
    }
    pub fn disabled(self) -> Action {
        self.content(|el| el.aria_description("Unavailable").opacity(0.55))
            .inert()
    }
    pub(crate) fn inert(self) -> Action {
        Action {
            control: self,
            enabled: false,
            scroll: None,
        }
    }
    pub fn button(id: impl Into<ElementId>, caption: &'static str, variant: Button) -> Self {
        let mut item = Self::new(id, caption, Role::Button);
        item.variant = variant;
        item.content(|el| el.child(caption))
    }
    pub fn shortcut(self, key: &'static str, show: bool) -> Self {
        self.content(|el| {
            el.aria_keyshortcuts(key)
                .when(show, |el| el.child(small().child(key)))
        })
    }
    pub fn hint(self, caption: String) -> Self {
        self.content(|el| el.child(small().child(caption)))
    }
    pub fn icon(
        id: impl Into<ElementId>,
        name: &'static str,
        kind: ActionIcon,
        caption: Option<&'static str>,
    ) -> Self {
        use ActionIcon::*;
        let item = Self::new(id, name, Role::Button);
        let (symbol, tone) = match kind {
            Find => (Icon::Find, DIM),
            Split(held) => (Icon::Split, if held { BLUE } else { DIM }),
            CloseTab => (Icon::Close, DIM),
            More(failed) => (Icon::More, if failed { RED } else { DIM }),
            NewShell | Add => (Icon::Plus, GOLD),
            Settings => (Icon::Settings, DIM),
            Dashboard => (Icon::Dashboard, DIM),
            Previous => return item.content(|el| el.child("↑")),
            Next => return item.content(|el| el.child("↓")),
            CloseFind => return item.content(|el| el.child("×")),
        };
        item.content(|el| {
            let el = match kind {
                CloseTab => el.px(px(TIGHT)),
                Dashboard => el
                    .justify_start()
                    .h(px(DASHBOARD_HEIGHT))
                    .gap(px(DASHBOARD_GAP)),
                Add => el.justify_start(),
                Settings => el,
                Split(held) => el.px(px(COMPACT)).aria_selected(held),
                _ => el.px(px(COMPACT)),
            };
            el.child(icon(symbol, tone)).children(caption)
        })
    }
    pub fn title(id: impl Into<ElementId>, name: &'static str, title: String) -> Self {
        Self::new(id, name, Role::Button).content(|el| {
            el.flex_shrink(1.)
                .min_w_0()
                .child(mark())
                .child(
                    PROMINENT
                        .apply(div())
                        .truncate()
                        .font_weight(FontWeight::BOLD)
                        .child(title),
                )
                .child(icon(Icon::Down, DIM))
        })
    }
    pub fn dropdown(id: impl Into<ElementId>, name: &'static str, count: usize) -> Self {
        Self::new(id, name, Role::Button).content(|el| {
            el.child(icon(Icon::Doc, DIM))
                .child(name)
                .child(small().child(count.to_string()))
                .child(icon(Icon::Down, DIM))
        })
    }
    pub fn disclosure(
        id: impl Into<ElementId>,
        name: &'static str,
        caption: &'static str,
        expanded: bool,
    ) -> Self {
        Self::new(id, name, Role::Button).content(|el| {
            el.justify_start()
                .px_0()
                .aria_expanded(expanded)
                .child(icon(if expanded { Icon::Down } else { Icon::Right }, DIM))
                .child(caption)
        })
    }
    pub fn link(
        id: impl Into<ElementId>,
        name: String,
        caption: String,
        badge: Option<&str>,
        todos: Option<i32>,
    ) -> Self {
        Self::new(id, name, Role::Button).content(|el| {
            el.justify_start()
                .w_full()
                .when_some(badge, |el, text| el.child(tag(text)))
                .child(div().min_w_0().truncate().child(caption))
                .when_some(todos, |el, n| {
                    el.child(icon(Icon::Todo, PEACH)).child(n.to_string())
                })
        })
    }
    pub fn menu(
        id: impl Into<ElementId>,
        name: impl Into<gpui::SharedString>,
        item: MenuItem,
    ) -> Self {
        let name = name.into();
        Self::new(id, name.clone(), Role::MenuItem).content(|el| {
            let el = el
                .justify_start()
                .child(div().min_w_0().flex_1().truncate().child(name));
            match item {
                MenuItem::Action => el,
                MenuItem::Destructive => el.text_color(rgb(RED)),
                MenuItem::Detail(status) => el.child(status.label()),
                MenuItem::Shortcut(key) => el.child(small().child(key)),
            }
        })
    }
    pub fn tab(id: impl Into<ElementId>, tab: Tab) -> Self {
        let mut item = Self::new(id, tab.name, Role::Tab);
        item.tab_selected = tab.selected;
        item.content(|el| {
            let el = el.aria_selected(tab.selected).gap(px(COMPACT)).px(px(GAP));
            let el = match tab.icon {
                TabIcon::Tree => el.child(icon(Icon::Tree, TEAL)),
                TabIcon::Shell => el.child(icon(Icon::Shell, BLUE)),
                TabIcon::Document => el.child(icon(Icon::Doc, DIM)),
                TabIcon::Working => el.child(icon(Icon::Working, TEAL)),
                TabIcon::Waiting => el.child(icon(Icon::Working, GOLD)),
                TabIcon::Failed => el.child(icon(Icon::Failed, RED)),
                TabIcon::Done => el.child(icon(Icon::Done, GREEN)),
                TabIcon::Badge(text) => el.child(tag(&text)),
            };
            el.child(
                div()
                    .max_w(px(TAB_CAPTION_MAX))
                    .truncate()
                    .child(tab.caption),
            )
            .when(tab.held, |d| d.child(icon(Icon::Split, BLUE)))
            .when_some(tab.status, |d, status| d.child(status.label()))
        })
    }
    pub fn navigation(id: impl Into<ElementId>, nav: Navigation, wide: bool) -> Self {
        let alert = matches!(nav.status.1, Tone::Failure);
        let name = format!("{}, {}", nav.name, nav.status.0);
        Self::new(id, name, Role::Button).content(|el| {
            let el = el
                .aria_selected(nav.selected)
                .h(px(if wide { NAV_HEIGHT } else { RAIL_HEIGHT }))
                .px(px(NAV_PAD))
                .gap(px(NAV_GAP))
                .when(wide, |d| d.items_start().py(px(NAV_PAD)))
                .when(alert, |d| d.bg(rgb(ALERT)))
                .when(nav.selected, |d| d.bg(rgb(CURRENT)))
                .child(tile(nav.initials, nav.selected));
            if wide {
                let mut facts = row()
                    .gap(px(COUNT_GAP))
                    .child(nav.status.label().flex_1().truncate());
                for (n, symbol, color) in [
                    (nav.documents, Icon::Doc, LAVENDER),
                    (nav.todos, Icon::Todo, PEACH),
                ] {
                    if n > 0 {
                        facts = facts
                            .child(icon(symbol, color).size(px(ICON_SMALL)))
                            .child(small().child(n.to_string()));
                    }
                }
                el.child(
                    column()
                        .flex_1()
                        .gap(px(NAV_LINE_GAP))
                        .child(
                            row()
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .truncate()
                                        .when(nav.selected, |el| el.font_weight(FontWeight::BOLD))
                                        .child(nav.name),
                                )
                                .children(nav.sticker),
                        )
                        .child(small().truncate().child(nav.detail))
                        .child(facts),
                )
            } else if let Some(text) = if alert { Some("!".into()) } else { nav.sticker } {
                el.child(
                    small()
                        .absolute()
                        .top_0()
                        .right_0()
                        .px_1()
                        .rounded_full()
                        .bg(rgb(if alert { RED } else { LINE }))
                        .text_color(rgb(if alert { TERMINAL } else { BLUE }))
                        .child(text),
                )
            } else {
                el
            }
        })
    }
    pub fn option(id: impl Into<ElementId>, option: OptionRow) -> Self {
        Self::new(id, option.name.clone(), Role::ListBoxOption).content(|el| {
            let el = el
                .aria_selected(option.selected)
                .aria_position_in_set(option.index + 1)
                .aria_size_of_set(option.count)
                .when(option.selected, |el| {
                    el.aria_active_descendant().bg(rgb(LINE))
                })
                .justify_start()
                .gap(px(OPTION_GAP))
                .h(px(OPTION_HEIGHT))
                .px(px(OPTION_PAD))
                .text_size(px(PROMINENT.0));
            let el = if let Some((initials, detail, state)) = option.detail {
                el.child(tile(initials, false))
                    .child(
                        column()
                            .flex_1()
                            .child(div().truncate().child(option.name))
                            .child(small().truncate().child(detail)),
                    )
                    .child(state.label())
            } else {
                el.child(
                    row()
                        .size(px(TILE))
                        .rounded(px(RADIUS))
                        .justify_center()
                        .bg(rgb(EDGE))
                        .child(icon(Icon::Dashboard, DIM)),
                )
                .child(div().flex_1().child(option.name))
            };
            el.when(option.current, |el| el.child(small().child("Current")))
        })
    }
}

fn tile(initials: String, selected: bool) -> Div {
    BADGE
        .apply(row())
        .flex_none()
        .size(px(TILE))
        .rounded(px(RADIUS))
        .justify_center()
        .font_weight(FontWeight::MEDIUM)
        .bg(rgb(if selected { BLUE } else { LINE }))
        .text_color(rgb(if selected { TERMINAL } else { TEXT }))
        .child(initials)
}

pub fn search_frame(
    id: impl Into<ElementId>,
    label: &'static str,
    value: String,
    editor: impl IntoElement,
) -> impl IntoElement {
    row()
        .id(id)
        .role(Role::SearchInput)
        .aria_label(label)
        .aria_placeholder(label)
        .aria_value(value)
        .flex_1()
        .min_w_0()
        .h(px(SEARCH.1 + SEARCH_PAD * 2.))
        .overflow_hidden()
        .cursor(gpui::CursorStyle::IBeam)
        .text_size(px(SEARCH.0))
        .line_height(px(SEARCH.1))
        .child(editor)
}

pub(crate) fn find_bar() -> Div {
    row()
        .px_2()
        .bg(rgb(TERMINAL))
        .rounded(px(RADIUS))
        .border_1()
        .border_color(rgb(BLUE))
}
pub fn surface() -> Div {
    BODY.apply(column()).bg(rgb(PANEL)).text_color(rgb(TEXT))
}

fn reveal_on_focus(
    body: Stateful<Div>,
    scroll: ScrollHandle,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let (focus, entered) =
        window.with_global_id(gpui::Element::id(&body).unwrap(), |id, window| {
            window.with_element_state(id, |state: Option<(FocusHandle, bool)>, window| {
                let (handle, previous) =
                    state.unwrap_or_else(|| (cx.focus_handle().tab_stop(true), false));
                let focused = handle.is_focused(window);
                ((handle.clone(), focused && !previous), (handle, focused))
            })
        });
    body.track_focus(&focus).when(entered, |el| {
        el.child(
            canvas(
                move |bounds, window, _| {
                    let viewport = scroll.bounds();
                    let delta = gpui::point(
                        (viewport.left() - bounds.left()).max(px(0.))
                            + (viewport.right() - bounds.right()).min(px(0.)),
                        (viewport.top() - bounds.top()).max(px(0.))
                            + (viewport.bottom() - bounds.bottom()).min(px(0.)),
                    );
                    if delta != Default::default() {
                        scroll.set_offset(scroll.offset() + delta);
                        window.on_next_frame(|window, _| window.refresh());
                    }
                },
                |_, _, _, _| (),
            )
            .absolute()
            .inset_0()
            .size_full(),
        )
    })
}

impl Action {
    pub(crate) fn reveal(mut self, handle: &ScrollHandle) -> Self {
        self.scroll = Some(handle.clone());
        self
    }

    pub(crate) fn on_context(
        mut self,
        listener: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        if self.enabled {
            self.control = self
                .control
                .content(|el| el.on_mouse_down(MouseButton::Right, listener));
        }
        self
    }
}
pub fn tab_group(
    id: impl Into<ElementId>,
    label: Action,
    close: Option<Action>,
) -> impl IntoElement {
    row()
        .id(id)
        .flex_none()
        .gap_0()
        .rounded(px(RADIUS))
        .when(label.control.tab_selected, |el| el.bg(rgb(LINE)))
        .when(label.enabled, |el| el.hover(|el| el.bg(rgb(HOVER))))
        .child(label)
        .children(close)
}

pub fn heading(text: &'static str) -> impl IntoElement {
    title().child(text)
}
pub fn caption(text: impl Into<gpui::SharedString>) -> impl IntoElement {
    small().child(text.into())
}
