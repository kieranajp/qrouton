mod menu;
pub(crate) use menu::MenuFocus;
mod session;
pub use crate::switcher::search::{SessionMatch, session_matches};
pub use crate::theme::install_fonts;
use crate::theme::*;
use gpui::{
    App, ClickEvent, Div, ElementId, FocusHandle, FontWeight, MouseButton, MouseDownEvent, Role,
    ScrollHandle, Stateful, Window, canvas, div, prelude::*, px, rgb,
};
pub use session::{OptionRow, SessionContent};
pub(crate) use session::{SelectionEdges, age};
use std::{cell::RefCell, rc::Rc};

pub const FEEDBACK_DURATION: std::time::Duration = std::time::Duration::from_millis(1400);

#[derive(Clone, Copy)]
pub enum Button {
    Accepted,
    Decided,
    Primary,
    Neutral,
    Selected,
    Danger,
    Strong,
}
#[derive(Clone, Copy)]
pub enum Tone {
    Idle,
    YourTurn,
    Quiet,
    Unread,
    Warning,
    Failure,
    Working,
    Success,
}
impl Tone {
    pub(crate) fn color(self) -> u32 {
        match self {
            Self::Quiet | Self::Idle | Self::YourTurn => DIM,
            Self::Unread => BRIGHT,
            Self::Warning => GOLD,
            Self::Failure => RED,
            Self::Working => TEXT,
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
    Copy(bool),
    Find,
    CloseTab,
    More(bool),
    NewShell,
    Settings,
    Menu,
    Switch,
    Dashboard,
    Add,
    Previous,
    Next,
    Left,
    Right,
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
    pub terminal: bool,
    pub held: bool,
    pub icon: TabIcon,
    pub status: Option<Status>,
}

#[derive(Clone, Copy)]
pub enum TaskState {
    Open,
    Done,
    Skipped,
}

pub fn checkbox(state: TaskState) -> Div {
    let checked = matches!(state, TaskState::Done);
    let style = if checked { SELECTED } else { STANDARD };
    row()
        .flex_none()
        .w(units(14.))
        .h(units(16.))
        .justify_center()
        .rounded(units(2.))
        .bg(rgb(style.face))
        .border_b(units(2.))
        .border_color(rgb(style.edge))
        .when(checked, |el| {
            el.child(icon(Icon::Done, style.label).size(units(13.)))
        })
        .when(matches!(state, TaskState::Skipped), |el| {
            el.bg(rgb(RAISED))
                .child(div().w(units(8.)).h(units(2.)).bg(rgb(QUIET)))
        })
}

pub fn segmented(
    first: &'static str,
    second: &'static str,
    second_active: bool,
    mut bind: impl FnMut(Control, bool) -> Action,
) -> Stateful<Div> {
    let mut group = row()
        .id("view-switch")
        .role(Role::TabList)
        .aria_label("View")
        .flex_none()
        .gap_0()
        .p(units(2.))
        .bg(rgb(WELL_DEEP))
        .rounded(units(RADIUS));
    for (second_tab, label) in [(false, first), (true, second)] {
        let active = second_tab == second_active;
        let id = if second_tab {
            "plain-document"
        } else {
            "structured-document"
        };
        let mut tab = Control::new(id, label, Role::Tab);
        if active {
            tab.hover = None;
        }
        tab = tab.content(|el| {
            el.aria_selected(active)
                .h(units(KEY_SMALL))
                .child(label)
                .text_color(rgb(if active { BRIGHT } else { DIM }))
                .when(active, |el| {
                    el.bg(rgb(EDGE)).border_b(units(2.)).border_color(rgb(BLUE))
                })
                .on_key_down(move |event, window, cx| {
                    match event.keystroke.key.as_str() {
                        "left" if second_tab => window.focus_prev(cx),
                        "right" if !second_tab => window.focus_next(cx),
                        _ => return,
                    }
                    window.prevent_default();
                    cx.stop_propagation();
                })
        });
        group = group.child(bind(tab, second_tab));
    }
    group
}

fn menu_item(el: Stateful<Div>) -> Stateful<Div> {
    el.h(units(30.)).px(units(9.))
}

pub fn menu_panel(id: &'static str) -> Stateful<Div> {
    column()
        .id(id)
        .role(Role::Menu)
        .shadow_lg()
        .border_b(units(5.))
        .border_color(rgb(PANEL))
        .rounded(units(RADIUS))
        .p(units(6.))
        .bg(rgb(MENU))
}

pub enum MenuItem {
    Action,
    Destructive,
    Detail(Status),
    Shortcut(String),
}

#[derive(Clone, Copy, Default)]
pub enum KeySize {
    Toolbar,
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
            Button::Selected => SELECTED,
            Button::Accepted => KeyStyle {
                face: 0x313d59,
                hover: 0x3b496a,
                edge: 0x252d42,
                label: ACCENT_TEXT,
                ..STANDARD
            },
            Button::Decided => KeyStyle {
                face: 0x2e3145,
                hover: MENU,
                edge: 0x212436,
                label: ON_KEY,
                ..STANDARD
            },
            Button::Danger => DANGER,
            Button::Neutral => STANDARD,
        };
        let height = match self.size {
            KeySize::Toolbar => 26.,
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
            .when(self.square, |el| el.w(units(height)).self_center())
            .px_0()
            .h(units(height + style.depth))
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .h(units(height))
                    .rounded(units(RADIUS))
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
                    .top(units(style.depth * drop))
                    .h(units(height))
                    .px(units(pad))
                    .gap(units(if matches!(self.size, KeySize::Small) {
                        GAP
                    } else {
                        KEY_GAP
                    }))
                    .when(style.depth == STRONG_DEPTH, |d| d.pt(units(2.)))
                    .rounded(units(RADIUS))
                    .bg(fill)
                    .text_color(rgb(style.label))
                    .font_weight(style.weight),
            )
    }
}

pub(crate) struct Tooltip(pub gpui::SharedString);

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        BODY.apply(div())
            .px(units(PAD))
            .py(units(COMPACT))
            .bg(rgb(MENU))
            .text_color(rgb(TEXT))
            .rounded(units(RADIUS))
            .max_w(units(360.))
            .child(self.0.clone())
    }
}

pub struct Control {
    name: gpui::SharedString,
    menu: Option<MenuFocus>,
    body: Stateful<Div>,
    key: Option<Key>,
    role: Role,
    focus: Option<FocusHandle>,
    hover: Option<gpui::Rgba>,
    tab_surface: Option<u32>,
    fixed_tab: bool,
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
        .inset(units(-RING_OFFSET))
        .border(units(RING))
        .border_color(rgb(BLUE))
        .rounded(units(RADIUS + RING_OFFSET))
}

impl RenderOnce for Action {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Control {
            mut body,
            name,
            menu,
            key,
            hover,
            role,
            focus,
            ..
        } = self.control;
        let enabled = self.availability == Availability::Enabled;
        let mut focused = false;
        if enabled {
            body = body.when(role != Role::MultilineTextInput, |d| d.cursor_pointer());
        }
        if role != Role::ListBoxOption {
            let (handle, entered) =
                window.with_global_id(gpui::Element::id(&body).unwrap(), |id, window| {
                    window.with_element_state(
                        id,
                        |state: Option<(Option<FocusHandle>, bool)>, window| {
                            let (cached, previous) = state.unwrap_or_default();
                            let tracked = focus.is_some();
                            let handle = focus
                                .or(cached)
                                .unwrap_or_else(|| cx.focus_handle().tab_stop(true));
                            focused = handle.is_focused(window);
                            // A tracked handle can move to another row after a refresh.
                            (
                                (handle.clone(), focused && !previous),
                                ((!tracked).then_some(handle), focused),
                            )
                        },
                    )
                });
            if enabled && let Some(menu) = menu {
                menu.add(name, handle.clone());
            }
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
        } else if enabled && let Some(hover) = hover {
            body.hover(move |el| el.bg(hover))
        } else {
            body
        }
    }
}

pub(crate) fn tab_menu_width(hidden: usize) -> f32 {
    if hidden == 0 {
        KEY_SMALL
    } else {
        80. + 9. * hidden.ilog10() as f32
    }
}

impl Control {
    pub(crate) fn dashboard(id: String, name: String, body: Div, height: f32) -> Self {
        Self::new(id, name, Role::Button).content(|d| {
            d.w_full()
                .h(units(height))
                .px_0()
                .justify_start()
                .child(body)
        })
    }
    fn new(id: impl Into<ElementId>, name: impl Into<gpui::SharedString>, role: Role) -> Self {
        let id = id.into();
        let name = name.into();
        let body = row()
            .debug_selector(|| id.to_string())
            .id(id)
            .role(role)
            .aria_label(name.clone())
            .flex_none()
            .h(units(CONTROL_HEIGHT))
            .px(units(PAD))
            .rounded(units(RADIUS))
            .justify_center()
            .whitespace_nowrap();
        Self {
            name,
            menu: None,
            body,
            key: None,
            focus: None,
            role,
            hover: Some(rgb(if role == Role::MenuItem { EDGE } else { HOVER })),
            tab_surface: None,
            fixed_tab: false,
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
    pub(crate) fn named(self, label: String) -> Self {
        self.content(|el| el.aria_label(label))
    }

    pub fn note(label: &'static str, text: String, preview: impl IntoElement) -> Self {
        let mut item = Self::new("review-note", label, Role::MultilineTextInput);
        item.hover = None;
        item.body = field_frame(
            true,
            "review-note",
            label,
            text,
            preview,
            None,
            false,
            false,
        );
        item
    }
    pub fn answer_option(
        id: impl Into<ElementId>,
        key: String,
        label: String,
        recommendation: String,
        selected: bool,
    ) -> Self {
        let style = if selected { SELECTED } else { STANDARD };
        let mut option = Self::new(id, format!("{key}. {label}"), Role::Button);
        if selected {
            option.hover = None;
        }
        option.content(|el| {
            let mut caption = column()
                .flex_1()
                .min_w_0()
                .gap(units(4.))
                .child(PROSE.apply(div()).child(label));
            if !recommendation.is_empty() {
                caption = caption.child(small().child(format!("Recommended · {recommendation}")));
            }
            el.h_auto()
                .min_h(units(50.))
                .w_full()
                .py(units(12.))
                .px(units(14.))
                .gap(units(14.))
                .aria_selected(selected)
                .justify_start()
                .whitespace_normal()
                .when(selected, |d| d.bg(rgb(SELECTION)))
                .child(
                    mono(row())
                        .flex_none()
                        .size(units(KEY_SMALL))
                        .justify_center()
                        .rounded(units(RADIUS))
                        .bg(rgb(style.face))
                        .shadow(vec![gpui::BoxShadow::new(
                            px(0.),
                            px(style.depth),
                            rgb(style.edge).into(),
                        )])
                        .text_color(rgb(style.label))
                        .child(key),
                )
                .child(caption)
        })
    }
    pub fn agent_row(
        id: String,
        name: String,
        open: bool,
        label: String,
        status: String,
        time: String,
        stage: Option<u32>,
    ) -> Self {
        let group = stage.is_some() && !status.is_empty();
        Self::new(id, name, Role::Button).content(|d| {
            d.aria_expanded(open)
                .px_0()
                .h_auto()
                .w_full()
                .min_h(units(if group {
                    36.
                } else if stage.is_some() {
                    20.
                } else {
                    26.
                }))
                .when_some(stage, |d, color| {
                    d.child(div().flex_none().size(units(8.)).bg(rgb(color)))
                })
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .flex()
                        .items_center()
                        .overflow_hidden()
                        .text_color(rgb(if stage.is_some() { BRIGHT } else { ON_KEY }))
                        .child(div().truncate().child(label))
                        .when(!status.is_empty(), |d| {
                            d.child(small().ml(units(4.)).child(status))
                        }),
                )
                .when(!time.is_empty(), |d| {
                    d.child(CODE.apply(mono(small())).child(time))
                })
                .when(group || open, |d| {
                    d.child(icon(if open { Icon::Down } else { Icon::Right }, QUIET))
                })
        })
    }
    pub fn section_toggle(
        id: impl Into<ElementId>,
        label: String,
        detail: String,
        open: bool,
    ) -> Self {
        Self::disclosure(id, label.clone(), "", open).content(|d| {
            d.aria_description(detail.clone())
                .h_auto()
                .w_full()
                .min_h(units(44.))
                .px_0()
                .py(units(8.))
                .whitespace_normal()
                .child(
                    crate::theme::heading(READER_SUBHEADING)
                        .flex_1()
                        .min_w_0()
                        .child(label),
                )
                .child(small().child(detail))
        })
    }
    pub fn marker(
        id: impl Into<ElementId>,
        name: String,
        selected: bool,
        color: Option<u32>,
        dense: bool,
    ) -> Self {
        let width = if dense { 16. } else { 19. };
        Self::new(id, name, Role::Button).content(|d| {
            d.aria_selected(selected)
                .w(units(width))
                .h(units(MARKER_HEIGHT))
                .px_0()
                .flex_col()
                .gap(units(1.))
                .pt(units(4.))
                .child(
                    div()
                        .w(units(width - 4.))
                        .h(units(7.))
                        .when_some(color, |d, c| d.bg(rgb(c)))
                        .when(color.is_none(), |d| d.border_1().border_color(rgb(QUIET))),
                )
                .child(
                    div()
                        .w(units(width - 4.))
                        .h(units(4.))
                        .when(selected, |d| d.bg(rgb(BLUE))),
                )
        })
    }
    pub fn checkbox_row(
        id: impl Into<ElementId>,
        label: impl Into<gpui::SharedString>,
        checked: bool,
    ) -> Self {
        let label = label.into();
        Self::new(id, label.clone(), Role::CheckBox).content(|d| {
            d.aria_toggled(checked.into())
                .justify_start()
                .px(units(8.))
                .child(checkbox(if checked {
                    TaskState::Done
                } else {
                    TaskState::Open
                }))
                .child(div().flex_1().min_w_0().truncate().child(label))
        })
    }

    pub fn follow(selected: bool) -> Self {
        Self::new("follow", "Follow", Role::Button).content(|d| {
            d.px(units(4.))
                .aria_selected(selected)
                .child(checkbox(if selected {
                    TaskState::Done
                } else {
                    TaskState::Open
                }))
                .child("Follow")
        })
    }
    pub fn chapter(
        id: impl Into<ElementId>,
        name: String,
        label: String,
        caption: String,
        detail: String,
        status: String,
        progress: Option<bool>,
    ) -> Self {
        Self::new(id, name, Role::Button).content(|d| {
            d.w_full()
                .h_auto()
                .min_h(units(44.))
                .px(units(14.))
                .py(units(8.))
                .whitespace_normal()
                .gap(units(12.))
                .justify_start()
                .when(!label.is_empty(), |d| {
                    d.child(mono(small()).min_w(units(24.)).child(label))
                })
                .child(
                    column()
                        .flex_1()
                        .child(PROSE.apply(div()).child(caption))
                        .when(!detail.is_empty(), |d| d.child(small().child(detail))),
                )
                .children(progress.map(|met| {
                    div()
                        .size(units(8.))
                        .flex_none()
                        .when(met, |d| d.bg(rgb(GREEN)))
                        .when(!met, |d| d.border_1().border_color(rgb(QUIET)))
                }))
                .when(!status.is_empty(), |d| {
                    d.child(small().flex_none().child(status))
                })
                .child(icon(Icon::Right, QUIET))
        })
    }
    pub fn task_row(
        id: impl Into<ElementId>,
        label: String,
        detail: String,
        selected: bool,
        task: TaskState,
    ) -> Self {
        let name = match task {
            TaskState::Done => format!("Done · {label}"),
            TaskState::Skipped => format!("Not needed · {label}"),
            TaskState::Open => label.clone(),
        };
        let open = matches!(task, TaskState::Open);
        Self::new(id, name, Role::Button).content(|el| {
            el.h_auto()
                .min_h(units(if open { 44. } else { 34. }))
                .w_full()
                .py(units(4.))
                .px(units(14.))
                .justify_start()
                .whitespace_normal()
                .aria_selected(selected)
                .gap(units(13.))
                .child(checkbox(task).w(units(16.)).h(units(17.)))
                .child(
                    PROSE
                        .apply(div())
                        .flex_1()
                        .min_w_0()
                        .line_height(units(21.))
                        .text_color(rgb(if open { STANDARD.label } else { QUIET }))
                        .when(open && selected, |d| {
                            d.font_weight(FontWeight::SEMIBOLD).text_color(rgb(BRIGHT))
                        })
                        .when(matches!(task, TaskState::Done), |d| d.line_through())
                        .child(label),
                )
                .when(!detail.is_empty(), |d| {
                    d.aria_description(detail.clone()).child(
                        small()
                            .max_w(gpui::relative(0.45))
                            .truncate()
                            .text_color(rgb(DIM))
                            .child(detail),
                    )
                })
        })
    }
    pub(crate) fn location(id: impl Into<ElementId>, path: String) -> Self {
        Self::new(id, format!("Copy {path}"), Role::Button)
            .key(
                Button::Neutral,
                mono(row()).child(div().truncate().child(path)),
                false,
            )
            .size(KeySize::Small)
    }
    pub fn finding_row(
        id: impl Into<ElementId>,
        key: String,
        title: String,
        caption: &'static str,
    ) -> Self {
        Self::new(id, format!("{key}    {title}"), Role::Button).content(|el| {
            let tooltip: gpui::SharedString = title.clone().into();
            el.w_full()
                .h(units(36.))
                .px(units(14.))
                .gap(units(10.))
                .tooltip(move |_, cx| cx.new(|_| Tooltip(tooltip.clone())).into())
                .child(
                    BODY.apply(mono(div()))
                        .flex_none()
                        .min_w(units(24.))
                        .text_color(rgb(DIM))
                        .child(key),
                )
                .child(
                    PROSE
                        .apply(div())
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .when(!caption.is_empty(), |d| d.text_color(rgb(QUIET)))
                        .child(title),
                )
                .when(!caption.is_empty(), |d| {
                    d.aria_description(caption).child(
                        BODY.apply(div())
                            .flex_none()
                            .text_color(rgb(if caption == "Accepted" {
                                ACCENT_TEXT
                            } else {
                                DIM
                            }))
                            .child(caption),
                    )
                })
                .child(icon(Icon::Right, QUIET).size(units(13.)))
        })
    }
    pub fn finding_number(
        id: impl Into<ElementId>,
        label: String,
        selected: bool,
        decision: &str,
    ) -> Self {
        let strength = match decision {
            "accept" => Button::Accepted,
            "" => Button::Neutral,
            _ => Button::Decided,
        };
        let square = label.len() <= 3;
        Self::new(id, label.clone(), Role::Button)
            .content(|el| el.when(!decision.is_empty(), |d| d.aria_description("Decided")))
            .key(
                strength,
                row().justify_center().child(
                    SIDEBAR
                        .apply(mono(div()))
                        .font_weight(if selected {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .child(label),
                ),
                square,
            )
            .size(KeySize::Small)
            .selected(selected)
    }
    pub fn group_jump(id: impl Into<ElementId>, name: String, caption: String) -> Self {
        Self::new(id, name, Role::Button).content(|el| {
            el.h(units(KEY_SMALL))
                .px(units(COMPACT))
                .text_color(rgb(DIM))
                .child(caption)
        })
    }
    pub fn number(id: impl Into<ElementId>, caption: String, selected: bool) -> Self {
        Self::new(id, caption.clone(), Role::Button)
            .key(
                Button::Neutral,
                row().justify_center().child(caption),
                false,
            )
            .size(KeySize::Small)
            .selected(selected)
    }
    pub fn button(
        id: impl Into<ElementId>,
        caption: impl Into<gpui::SharedString>,
        variant: Button,
    ) -> Self {
        let caption = caption.into();
        Self::new(id, caption.clone(), Role::Button).key(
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
    pub fn selected(mut self, selected: bool) -> Self {
        if selected && let Some(key) = &mut self.key {
            key.strength = Button::Selected;
        }
        self.content(|d| d.aria_selected(selected))
    }
    pub fn shortcut(self, key: &'static str) -> Self {
        self.content(|el| el.aria_keyshortcuts(key))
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
            Copy(true) => Icon::Done,
            Copy(false) => Icon::Copy,
            Find => Icon::Find,
            CloseTab | CloseFind => Icon::Close,
            More(_) => Icon::More,
            NewShell | Add => Icon::Plus,
            Settings => Icon::Settings,
            Menu => Icon::Menu,
            Switch => Icon::Switch,
            Dashboard => Icon::Dashboard,
            Previous => Icon::Previous,
            Next => Icon::Next,
            Left => Icon::Left,
            Right => Icon::Right,
        };
        let tone = match kind {
            More(true) => DANGER_ON_KEY,
            Add => ACCENT_TEXT,
            NewShell => BLUE,
            _ => STANDARD.label,
        };
        let item = item.content(|el| {
            el.when(caption.is_none(), |el| {
                el.tooltip(move |_, cx| cx.new(|_| Tooltip(name.into())).into())
            })
        });
        if matches!(kind, CloseTab) {
            return item.content(|el| {
                el.px_0()
                    .size(units(KEY_SMALL))
                    .child(icon(symbol, DIM).size(units(14.)))
            });
        }
        let strength = match kind {
            Add => Button::Strong,
            More(true) => Button::Danger,
            _ => Button::Neutral,
        };
        let size = match kind {
            Dashboard | Add => KeySize::Large,
            Find | Previous | Next | Left | Right | CloseFind => KeySize::Small,
            _ => KeySize::Standard,
        };
        item.key(
            strength,
            row()
                .justify_center()
                .child(icon(symbol, tone).size(units(if caption.is_some() {
                    15.
                } else {
                    ICON_SIZE
                })))
                .children(caption),
            caption.is_none() && !matches!(kind, Add | Dashboard),
        )
        .size(size)
    }
    pub fn title(id: impl Into<ElementId>, name: &'static str, title: gpui::SharedString) -> Self {
        Self::new(id, name, Role::Button).content(|el| {
            let text = title.clone();
            el.flex_shrink(1.)
                .min_w_0()
                .h(units(42.))
                .px_0()
                .gap(units(MAIN_GAP))
                .aria_description(title.clone())
                .tooltip(move |_, cx| cx.new(|_| Tooltip(text.clone())).into())
                .child(mark())
                .child(
                    crate::theme::heading(SESSION)
                        .min_w_0()
                        .whitespace_normal()
                        .line_clamp(2)
                        .text_ellipsis()
                        .child(title),
                )
                .child(
                    row()
                        .flex_none()
                        .size(units(20.))
                        .rounded(units(2.))
                        .bg(rgb(EDGE))
                        .justify_center()
                        .shadow(vec![gpui::BoxShadow::new(
                            px(0.),
                            px(KEY_DEPTH),
                            rgb(STANDARD.edge).into(),
                        )])
                        .child(icon(Icon::Down, ON_KEY).size(units(13.))),
                )
        })
    }
    pub fn dropdown(
        id: impl Into<ElementId>,
        name: &'static str,
        count: usize,
        compact: bool,
    ) -> Self {
        Self::new(id, name, Role::Button)
            .content(|el| {
                el.aria_description(count.to_string()).when(compact, |d| {
                    d.tooltip(move |_, cx| cx.new(|_| Tooltip(name.into())).into())
                })
            })
            .key(
                Button::Neutral,
                row()
                    .child(icon(Icon::Doc, ON_KEY).size(units(15.)))
                    .when(!compact, |d| d.child(name))
                    .child(small().text_color(rgb(ON_KEY)).child(count.to_string()))
                    .child(icon(Icon::Down, ON_KEY).size(units(13.)).ml(units(-2.))),
                false,
            )
    }
    pub fn disclosure(
        id: impl Into<ElementId>,
        name: impl Into<gpui::SharedString>,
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
                    el.child(icon(Icon::Todo, TODO)).child(n.to_string())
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
            let label = div().min_w_0().flex_1().child(name);
            let el = menu_item(el.justify_start());
            let el = match &item {
                MenuItem::Detail(status) => el
                    .h_auto()
                    .min_h(units(30.))
                    .py(units(COMPACT))
                    .whitespace_normal()
                    .aria_description(status.0.clone())
                    .child(label),
                _ => el.child(label.truncate()),
            };
            match item {
                MenuItem::Action => el,
                MenuItem::Destructive => el.text_color(rgb(DANGER_ON_KEY)),
                MenuItem::Detail(Status(label, tone)) => {
                    let color = match tone {
                        Tone::Failure => DANGER_ON_KEY,
                        Tone::Quiet => ON_KEY,
                        _ => tone.color(),
                    };
                    el.child(small().text_color(rgb(color)).flex_none().child(label))
                }
                MenuItem::Shortcut(key) => el.child(menu_caption().child(key)),
            }
        })
    }
    pub fn tab_menu(hidden: usize, failure: bool) -> Self {
        let id = "tabs-menu";
        if hidden == 0 {
            return Self::icon(id, "All tabs and actions", ActionIcon::More(false), None)
                .size(KeySize::Small);
        }
        let name = if failure {
            "More tabs, including failed runs"
        } else {
            "More tabs"
        };
        let tone = if failure { DANGER_ON_KEY } else { ON_KEY };
        let glyph = if failure { Icon::Alert } else { Icon::Down };
        Self::new(id, name, Role::Button)
            .content(|el| {
                el.w(units(tab_menu_width(hidden)))
                    .aria_description(hidden.to_string())
                    .tooltip(move |_, cx| cx.new(|_| Tooltip(name.into())).into())
            })
            .key(
                if failure {
                    Button::Danger
                } else {
                    Button::Neutral
                },
                row()
                    .child(
                        div()
                            .text_color(rgb(tone))
                            .child(crate::strings::more_tabs(hidden)),
                    )
                    .child(icon(glyph, tone).size(units(13.)).ml(units(-3.))),
                false,
            )
            .size(KeySize::Small)
    }
    pub fn tab(id: impl Into<ElementId>, tab: Tab) -> Self {
        let name: gpui::SharedString = tab.name.into();
        let mut item = Self::new(id, name.clone(), Role::Tab);
        item.tab_surface = tab
            .selected
            .then_some(if tab.terminal { SHELL } else { PANEL });
        item.hover = None;
        let compact = tab.caption.is_empty() && matches!(tab.icon, TabIcon::Tree);
        item.fixed_tab =
            matches!(tab.icon, TabIcon::Tree) || (tab.terminal && tab.status.is_some());
        item.content(|el| {
            let tone = tab.status.as_ref().map_or(DIM, |s| s.1.color());
            let el = el
                .aria_selected(tab.selected)
                .tooltip(move |_, cx| cx.new(|_| Tooltip(name.clone())).into())
                .gap(units(KEY_GAP))
                .px(units(PAD))
                .min_w_0()
                .flex_shrink_1()
                .text_color(rgb(if tab.selected { BRIGHT } else { DIM }))
                .when(!tab.selected, |d| {
                    d.group_hover("tab", |el| el.text_color(rgb(STANDARD.label)))
                });
            let symbol = |glyph| icon(glyph, tone).size(units(14.)).into_any_element();
            let glyph = match tab.icon {
                TabIcon::Badge(text) => tag(&text).into_any_element(),
                TabIcon::Tree => symbol(Icon::Tree),
                TabIcon::Shell => symbol(Icon::Shell),
                TabIcon::Document => symbol(Icon::Doc),
                TabIcon::Working | TabIcon::Waiting => symbol(Icon::Working),
                TabIcon::Failed => symbol(Icon::Alert),
                TabIcon::Done => symbol(Icon::Done),
            };
            let caption = if tab.terminal {
                tab.status.map_or(tab.caption, |s| sentence(&s.0))
            } else {
                tab.caption
            };
            el.child(glyph)
                .when(!compact, |d| d.child(tab_caption(caption)))
                .when(tab.held, |d| d.child(icon(Icon::Split, BLUE)))
        })
    }
}

fn tab_caption(caption: String) -> Div {
    div()
        .min_w_0()
        .max_w(units(TAB_CAPTION_MAX))
        .truncate()
        .child(caption)
}

pub fn safe_enter(event: &ClickEvent) -> bool {
    matches!(event, ClickEvent::Keyboard(key) if key.button == gpui::KeyboardButton::Enter)
}

pub struct Prompt {
    pub title: String,
    pub detail: &'static str,
    pub id: &'static str,
    pub action: &'static str,
    pub safe: &'static str,
}

impl Prompt {
    pub fn stop(name: &str) -> Self {
        Self {
            title: format!("Stop and close {name}?"),
            detail: "The process in this terminal will stop. The session and other tabs stay open.",
            id: "stop",
            action: "Stop and close",
            safe: "Keep open",
        }
    }
}

pub fn cleanup_status(check: Option<&Result<Vec<String>, String>>) -> Div {
    let area = column().mt(units(16.)).text_color(rgb(DIM));
    match check {
        None => area.child("Checking for uncommitted changes…"),
        Some(Err(message)) => area
            .text_color(rgb(GOLD))
            .child(format!("Couldn’t check for changes. {message}")),
        Some(Ok(list)) if list.is_empty() => area.child("No uncommitted changes."),
        Some(Ok(list)) => area
            .child(
                div()
                    .text_color(rgb(RED))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child("Uncommitted changes will be lost"),
            )
            .child(
                column()
                    .id("dirty-repositories")
                    .mt(units(8.))
                    .py(units(5.))
                    .bg(rgb(WELL))
                    .rounded(units(2.))
                    .max_h(units(124.))
                    .overflow_y_scroll()
                    .children(list.iter().map(|name| {
                        div()
                            .px(units(12.))
                            .py(units(4.))
                            .text_color(rgb(TEXT))
                            .flex_none()
                            .child(name.clone())
                    })),
            ),
    }
}

pub fn confirmation(
    prompt: Prompt,
    warning: Option<Div>,
    confirm: impl FnOnce(Control) -> Action,
    keep: impl FnOnce(Control) -> Action,
) -> Stateful<Div> {
    let Prompt {
        title,
        detail,
        id,
        action,
        safe,
    } = prompt;
    column()
        .id("confirm")
        .role(Role::AlertDialog)
        .aria_label(title.clone())
        .aria_description(detail)
        .shadow_lg()
        .occlude()
        .flex_none()
        .bg(rgb(RAISED))
        .rounded(units(RADIUS))
        .w(units(440.))
        .max_w_full()
        .p(units(DIALOG_PAD))
        .pb(units(DIALOG_PAD + 2.))
        .child(crate::theme::heading(DIALOG_TITLE).child(title))
        .child(div().mt(units(GAP)).text_color(rgb(DIM)).child(detail))
        .children(warning)
        .child(
            row()
                .mt(units(GROUP_GAP))
                .gap(units(MAIN_GAP))
                .justify_end()
                .flex_wrap()
                .child(confirm(Control::button(id, action, Button::Danger)))
                .child(keep(Control::button("keep", safe, Button::Strong))),
        )
}

pub fn search_frame(
    id: impl Into<ElementId>,
    label: &'static str,
    value: String,
    editor: impl IntoElement,
    matches: Option<(usize, usize)>,
) -> impl IntoElement {
    field_frame(false, id, label, value, editor, matches, true, true)
}
pub(crate) fn field_frame(
    note: bool,
    id: impl Into<ElementId>,
    label: &'static str,
    value: String,
    editor: impl IntoElement,
    matches: Option<(usize, usize)>,
    focused: bool,
    search: bool,
) -> Stateful<Div> {
    let count = matches.filter(|_| !value.is_empty());
    let id = id.into();
    row()
        .debug_selector(|| id.to_string())
        .id(id)
        .role(if note {
            Role::MultilineTextInput
        } else if search {
            Role::SearchInput
        } else {
            Role::TextInput
        })
        .bg(rgb(WELL))
        .aria_label(label)
        .aria_placeholder(label)
        .aria_value(value)
        .flex_1()
        .min_w_0()
        .h(units(if note {
            SEARCH_HEIGHT + SEARCH.1
        } else {
            SEARCH_HEIGHT
        }))
        .rounded(units(2.))
        .pl(units(11.))
        .pr(units(10.))
        .gap(units(MAIN_GAP))
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h(units(3.))
                .bg(gpui::black().opacity(0.35)),
        )
        .when(search, |d| d.child(icon(Icon::Find, DIM).flex_none()))
        .when(focused, |el| el.child(ring()))
        .cursor(gpui::CursorStyle::IBeam)
        .text_size(units(SEARCH.0))
        .line_height(units(SEARCH.1))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .h(units(if note { SEARCH.1 * 2. } else { SEARCH.1 }))
                .overflow_hidden()
                .child(editor),
        )
        .when_some(count, |el, (current, total)| {
            let count = if total == 0 {
                "No matches".to_owned()
            } else {
                format!("{current} of {total}")
            };
            el.child(
                small()
                    .flex_none()
                    .whitespace_nowrap()
                    .when(total == 0, |d| d.text_color(rgb(RED)))
                    .id("match-count")
                    .role(Role::Status)
                    .aria_label("Find matches")
                    .aria_value(count.clone())
                    .child(count),
            )
        })
}

pub enum FindAction {
    Previous,
    Next,
    Close,
}

pub fn find_bar(
    field: impl IntoElement,
    mut bind: impl FnMut(Control, FindAction) -> Action,
) -> impl IntoElement {
    row()
        .flex_1()
        .min_w_0()
        .gap(units(KEY_GAP))
        .child(field)
        .child(bind(
            Control::icon("previous", "Previous match", ActionIcon::Previous, None),
            FindAction::Previous,
        ))
        .child(bind(
            Control::icon("next", "Next match", ActionIcon::Next, None),
            FindAction::Next,
        ))
        .child(bind(
            Control::icon("end-find", "Close Find", ActionIcon::CloseFind, None),
            FindAction::Close,
        ))
}
pub fn surface() -> Div {
    interface(column()).bg(rgb(PANEL)).text_color(rgb(TEXT))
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
        .when(label.control.fixed_tab, |d| d.flex_none())
        .when(!label.control.fixed_tab, |d| d.min_w_0())
        .h(units(TAB_HEIGHT))
        .gap_0()
        .group("tab")
        .bg(rgb(TAB))
        .when_some(label.control.tab_surface, |el, surface| {
            el.bg(rgb(surface)).child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(units(3.))
                    .bg(rgb(BLUE)),
            )
        })
        .when(
            label.availability == Availability::Enabled && label.control.tab_surface.is_none(),
            |el| {
                el.hover(|el| el.bg(rgb(TAB_HOVER)))
                    .active(|el| el.bg(rgb(TAB_PRESSED)))
            },
        )
        .child(label)
        .children(close)
}

pub fn heading(text: &'static str) -> impl IntoElement {
    title().child(text)
}
pub fn caption(text: impl Into<gpui::SharedString>) -> impl IntoElement {
    small().child(text.into())
}

impl Control {
    pub(crate) fn window_button(button: gpui::WindowButton, maximized: bool) -> Self {
        use gpui::WindowButton::*;
        let (name, symbol) = match button {
            Close => ("Close window", Icon::Close),
            Minimize => ("Minimize", Icon::Minimize),
            Maximize if maximized => ("Restore", Icon::Restore),
            Maximize => ("Maximize", Icon::Maximize),
        };
        let mut control = Self::new(button.id(), name, Role::Button);
        control.hover = Some(rgb(EDGE));
        control.content(|el| {
            el.px_0()
                .size(units(KEY_SMALL))
                .rounded_full()
                .bg(rgb(RAISED))
                .tooltip(move |_, cx| cx.new(|_| Tooltip(name.into())).into())
                .child(icon(symbol, BRIGHT).size(units(14.)))
        })
    }
}
