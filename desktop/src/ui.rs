use crate::theme::*;
use gpui::{
    App, ClickEvent, Div, ElementId, FocusHandle, FontWeight, MouseButton, MouseDownEvent, Role,
    ScrollHandle, Stateful, Window, canvas, div, prelude::*, px, rgb,
};
use std::{cell::RefCell, rc::Rc};

pub const FEEDBACK_DURATION: std::time::Duration = std::time::Duration::from_millis(1400);

#[derive(Clone, Copy)]
pub enum Button {
    Primary,
    Neutral,
    Destructive,
    Strong,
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

#[derive(Clone, Copy, Default)]
pub enum KeySize {
    Small,
    #[default]
    Standard,
    Large,
}

struct Key {
    face: Div,
    strength: Button,
    size: KeySize,
    square: bool,
    latched: bool,
}

#[derive(Default)]
struct Gesture {
    hover: Transition,
    press: Transition,
    keyboard: bool,
}

#[derive(Default)]
struct Transition {
    target: bool,
    start: Option<(std::time::Instant, f32)>,
    value: f32,
}

impl Transition {
    fn set(&mut self, target: bool, window: &mut Window) {
        if self.target != target {
            self.start = Some((std::time::Instant::now(), self.value));
            self.target = target;
            window.refresh();
        }
    }

    fn sample(&mut self, window: &Window, reduced: bool, duration: f32, bounce: bool) -> f32 {
        let target = f32::from(self.target);
        if !reduced && let Some((start, from)) = self.start {
            let t = start.elapsed().as_secs_f32() / duration;
            if t < 1. {
                window.request_animation_frame();
                let t = if bounce {
                    1. + (t - 1.).powi(2) * (2. * t - 1.)
                } else {
                    t
                };
                self.value = from + (target - from) * t;
                return self.value;
            }
        }
        self.start = None;
        self.value = target;
        target
    }
}

impl Key {
    fn render(
        self,
        mut body: Stateful<Div>,
        enabled: bool,
        focused: bool,
        window: &mut Window,
        cx: &App,
    ) -> Stateful<Div> {
        let style = match self.strength {
            Button::Primary => PRIMARY,
            Button::Strong => STRONG,
            Button::Destructive => KeyStyle {
                label: DANGER_ON_KEY,
                ..STANDARD
            },
            Button::Neutral => STANDARD,
        };
        let height = match self.size {
            KeySize::Small => KEY_SMALL,
            KeySize::Standard => CONTROL_HEIGHT,
            KeySize::Large => KEY_LARGE,
        };
        let pad = match (self.square, self.strength, self.size) {
            (true, _, _) => 0.,
            (_, Button::Primary, _) => 16.,
            (_, _, KeySize::Small) => 9.,
            _ => 11.,
        };
        let (mut drop, mut hover) = (f32::from(self.latched), 0.);
        if enabled {
            let state = window.with_global_id(gpui::Element::id(&body).unwrap(), |id, window| {
                window.with_element_state(id, |state: Option<Rc<RefCell<Gesture>>>, _| {
                    let state = state.unwrap_or_default();
                    (state.clone(), state)
                })
            });
            {
                let mut gesture = state.borrow_mut();
                if gesture.keyboard && !focused {
                    gesture.keyboard = false;
                    gesture.press.set(false, window);
                }
                let down = gesture.press.target;
                drop = gesture.press.sample(
                    window,
                    cx.reduce_motion(),
                    if down { 0.040 } else { 0.130 },
                    !down,
                );
                hover = gesture
                    .hover
                    .sample(window, cx.reduce_motion(), 0.120, false);
            }
            let over = state.clone();
            let down = state.clone();
            let up = state.clone();
            let outside = state.clone();
            let key = state.clone();
            body = body
                .on_hover(move |hover, window, _| over.borrow_mut().hover.set(*hover, window))
                .on_mouse_down(MouseButton::Left, move |_, window, _| {
                    down.borrow_mut().press.set(true, window)
                })
                .on_mouse_up(MouseButton::Left, move |_, window, _| {
                    up.borrow_mut().press.set(false, window)
                })
                .on_mouse_up_out(MouseButton::Left, move |_, window, _| {
                    outside.borrow_mut().press.set(false, window)
                })
                .on_key_down(move |event, window, _| {
                    let mut gesture = key.borrow_mut();
                    gesture.keyboard = matches!(event.keystroke.key.as_str(), "enter" | "space")
                        && !event.keystroke.modifiers.modified();
                    let pressed = gesture.keyboard;
                    gesture.press.set(pressed, window);
                })
                .on_key_up(move |_, window, _| {
                    let mut gesture = state.borrow_mut();
                    gesture.keyboard = false;
                    gesture.press.set(false, window);
                });
        }
        let fill = rgb(style.face)
            .blend(rgb(style.hover).opacity(hover))
            .blend(rgb(style.pressed).opacity(drop.clamp(0., 1.)));
        body.items_start()
            .when(self.square, |el| el.w(px(height)).self_center())
            .px_0()
            .h(px(height + style.depth))
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .h(px(height))
                    .rounded(px(RADIUS))
                    .bg(rgb(style.edge))
                    .shadow(vec![gpui::BoxShadow::new(
                        px(0.),
                        px(1.),
                        gpui::black().opacity(0.48),
                    )]),
            )
            .child(
                self.face
                    .flex_auto()
                    .relative()
                    .top(px(style.depth * drop))
                    .h(px(height))
                    .px(px(pad))
                    .gap(px(KEY_GAP))
                    .rounded(px(RADIUS))
                    .bg(fill)
                    .text_color(rgb(style.label))
                    .font_weight(style.weight),
            )
    }
}

struct Tooltip(&'static str);

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        BODY.apply(div())
            .px(px(PAD))
            .py(px(COMPACT))
            .bg(rgb(MENU))
            .text_color(rgb(TEXT))
            .rounded(px(RADIUS))
            .child(self.0)
    }
}

pub struct Control {
    body: Stateful<Div>,
    key: Option<Key>,
    role: Role,
    focus: Option<FocusHandle>,
    tab_selected: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Availability {
    Enabled,
    Busy,
    Inert,
}

#[derive(IntoElement)]
pub struct Action {
    control: Control,
    availability: Availability,
    scroll: Option<ScrollHandle>,
}

fn ring() -> Div {
    div()
        .absolute()
        .inset(px(-RING_OFFSET))
        .border(px(RING))
        .border_color(rgb(BLUE))
        .rounded(px(RADIUS + RING_OFFSET))
}

impl RenderOnce for Action {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Control {
            mut body,
            key,
            role,
            focus,
            ..
        } = self.control;
        let enabled = self.availability == Availability::Enabled;
        let mut focused = false;
        if enabled {
            body = body.cursor_pointer();
        }
        if role != Role::ListBoxOption {
            let (handle, entered) =
                window.with_global_id(gpui::Element::id(&body).unwrap(), |id, window| {
                    window.with_element_state(id, |state: Option<(FocusHandle, bool)>, window| {
                        let (handle, previous) = state.unwrap_or_else(|| {
                            (
                                focus.unwrap_or_else(|| cx.focus_handle().tab_stop(true)),
                                false,
                            )
                        });
                        focused = handle.is_focused(window);
                        ((handle.clone(), focused && !previous), (handle, focused))
                    })
                });
            if self.availability != Availability::Inert {
                body = body
                    .track_focus(&handle)
                    .capture_key_down(|event, window, cx| {
                        if event.is_held
                            && matches!(event.keystroke.key.as_str(), "enter" | "space")
                        {
                            window.prevent_default();
                            cx.stop_propagation();
                        }
                    })
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default());
                if focused && window.last_input_was_keyboard() {
                    body = body.child(ring());
                }
                if entered && let Some(scroll) = self.scroll {
                    body = reveal_on_focus(body, scroll);
                }
            }
        }
        if let Some(key) = key {
            key.render(body, enabled, focused, window, cx)
        } else if enabled {
            let hover = if matches!(role, Role::MenuItem | Role::ListBoxOption) {
                EDGE
            } else {
                HOVER
            };
            body.hover(move |el| el.bg(rgb(hover)))
        } else {
            body
        }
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
            key: None,
            focus: None,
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
            availability: Availability::Enabled,
            scroll: None,
        }
    }
    pub fn disabled(self) -> Action {
        self.content(|el| el.aria_description("Unavailable").opacity(0.40))
            .inert()
    }
    pub(crate) fn inert(self) -> Action {
        Action {
            control: self,
            availability: Availability::Inert,
            scroll: None,
        }
    }
    fn key(mut self, strength: Button, face: Div, square: bool) -> Self {
        self.key = Some(Key {
            face,
            strength,
            square,
            size: KeySize::Standard,
            latched: false,
        });
        self
    }
    pub fn button(id: impl Into<ElementId>, caption: &'static str, variant: Button) -> Self {
        Self::new(id, caption, Role::Button).key(
            variant,
            row().justify_center().child(caption),
            false,
        )
    }
    pub fn feedback(
        id: impl Into<ElementId>,
        idle: &'static str,
        message: &'static str,
        active: bool,
    ) -> Self {
        let caption = if active { message } else { idle };
        let face = row().justify_center().child(
            div()
                .relative()
                .child(div().invisible().child(message))
                .child(row().absolute().inset_0().justify_center().child(caption)),
        );
        Self::new(id, caption, Role::Button).key(Button::Neutral, face, false)
    }
    pub fn busy(self) -> Action {
        Action {
            control: self.content(|el| el.aria_description("Working")),
            availability: Availability::Busy,
            scroll: None,
        }
    }
    pub fn size(mut self, size: KeySize) -> Self {
        if let Some(key) = &mut self.key {
            key.size = size;
        }
        self
    }
    pub(crate) fn track(mut self, focus: &FocusHandle) -> Self {
        self.focus = Some(focus.clone());
        self
    }
    pub(crate) fn latched(mut self, open: bool) -> Self {
        if let Some(key) = &mut self.key {
            key.latched = open;
        }
        self.content(|el| el.aria_expanded(open))
    }
    pub fn shortcut(self, key: &'static str) -> Self {
        self.content(|el| el.aria_keyshortcuts(key))
    }
    pub fn hint(mut self, caption: String) -> Self {
        self.key = self.key.map(|key| Key {
            face: key
                .face
                .child(small().text_color(rgb(ON_KEY)).child(caption)),
            ..key
        });
        self
    }
    pub fn icon(
        id: impl Into<ElementId>,
        name: &'static str,
        kind: ActionIcon,
        caption: Option<&'static str>,
    ) -> Self {
        use ActionIcon::*;
        let item = Self::new(id, name, Role::Button);
        let symbol = match kind {
            Find => Icon::Find,
            Split(_) => Icon::Split,
            CloseTab | CloseFind => Icon::Close,
            More(_) => Icon::More,
            NewShell | Add => Icon::Plus,
            Settings => Icon::Settings,
            Dashboard => Icon::Dashboard,
            Previous => Icon::Previous,
            Next => Icon::Next,
        };
        let tone = match kind {
            Split(true) => ON_BLUE,
            More(true) => DANGER_ON_KEY,
            _ => STANDARD.label,
        };
        let item = item.content(|el| {
            el.when(caption.is_none(), |el| {
                el.tooltip(move |_, cx| cx.new(|_| Tooltip(name)).into())
            })
            .when(matches!(kind, Split(_)), |el| {
                el.aria_selected(matches!(kind, Split(true)))
            })
        });
        let strength = match kind {
            Split(true) => Button::Primary,
            Add => Button::Strong,
            _ => Button::Neutral,
        };
        let size = match kind {
            Dashboard | Add => KeySize::Large,
            CloseTab | Find | Split(_) | Previous | Next | CloseFind => KeySize::Small,
            _ => KeySize::Standard,
        };
        item.key(
            strength,
            row()
                .justify_center()
                .child(icon(symbol, tone))
                .children(caption),
            caption.is_none(),
        )
        .size(size)
    }
    pub fn title(id: impl Into<ElementId>, name: &'static str, title: String) -> Self {
        Self::new(id, name, Role::Button)
            .content(|el| el.flex_shrink(1.).min_w_0())
            .key(
                Button::Neutral,
                row()
                    .min_w_0()
                    .child(mark())
                    .child(
                        PROMINENT
                            .apply(div())
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::BOLD)
                            .child(title),
                    )
                    .child(icon(Icon::Down, ON_KEY)),
                false,
            )
    }
    pub fn dropdown(id: impl Into<ElementId>, name: &'static str, count: usize) -> Self {
        Self::new(id, name, Role::Button).key(
            Button::Neutral,
            row()
                .child(icon(Icon::Doc, ON_KEY))
                .child(name)
                .child(small().text_color(rgb(ON_KEY)).child(count.to_string()))
                .child(icon(Icon::Down, ON_KEY)),
            false,
        )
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
                MenuItem::Destructive => el.text_color(rgb(DANGER_ON_KEY)),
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

pub fn safe_enter(event: &ClickEvent) -> bool {
    matches!(event, ClickEvent::Keyboard(key) if key.button == gpui::KeyboardButton::Enter)
}

pub fn terminal_confirmation(
    name: &str,
    stop: impl FnOnce(Control) -> Action,
    keep: impl FnOnce(Control) -> Action,
) -> Stateful<Div> {
    let title = format!("Stop and close {name}?");
    column()
        .id("confirm")
        .role(Role::AlertDialog)
        .aria_label(title.clone())
        .occlude()
        .flex_none()
        .bg(rgb(RAISED))
        .rounded(px(RADIUS))
        .w(px(440.))
        .max_w_full()
        .p(px(DIALOG_PAD))
        .pb(px(DIALOG_PAD + 2.))
        .child(crate::theme::heading(DIALOG_TITLE).child(title))
        .child(
            div().mt(px(GAP)).text_color(rgb(DIM)).child(
                "The process in this terminal will stop. The session and other tabs stay open.",
            ),
        )
        .child(
            row()
                .mt(px(20.))
                .gap(px(PAD))
                .justify_end()
                .flex_wrap()
                .child(stop(Control::button(
                    "stop",
                    "Stop and close",
                    Button::Destructive,
                )))
                .child(keep(Control::button("keep", "Keep open", Button::Strong))),
        )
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
        .child(ring())
        .cursor(gpui::CursorStyle::IBeam)
        .text_size(px(SEARCH.0))
        .line_height(px(SEARCH.1))
        .child(div().size_full().overflow_hidden().child(editor))
}

pub(crate) fn find_bar() -> Div {
    row().px_2().bg(rgb(CHROME)).rounded(px(RADIUS))
}
pub fn surface() -> Div {
    BODY.apply(column()).bg(rgb(PANEL)).text_color(rgb(TEXT))
}

fn reveal_on_focus(body: Stateful<Div>, scroll: ScrollHandle) -> Stateful<Div> {
    body.child(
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
        if self.availability == Availability::Enabled {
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
        .when(label.availability == Availability::Enabled, |el| {
            el.hover(|el| el.bg(rgb(HOVER)))
        })
        .child(label)
        .children(close)
}

pub fn heading(text: &'static str) -> impl IntoElement {
    title().child(text)
}
pub fn caption(text: impl Into<gpui::SharedString>) -> impl IntoElement {
    small().child(text.into())
}
