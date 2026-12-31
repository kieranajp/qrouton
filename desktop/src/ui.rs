use crate::field::FieldKind;
use crate::strings;
pub use crate::text_input::Input;
mod menu;
pub(crate) use menu::*;
pub(crate) mod pulls;
mod session;
pub use crate::switcher::search::{SessionMatch, session_matches};
pub use crate::theme::install_fonts;
use crate::theme::*;
use gpui::{
    AnimationExt, App, ClickEvent, Div, ElementId, FocusHandle, FontWeight, HighlightStyle,
    MouseButton, Role, ScrollHandle, Stateful, Window, canvas, div, prelude::*, px, rgb,
};
pub(crate) use session::RowState;
pub(crate) use session::{COLOURS, SYMBOLS, glyph, ink};
pub use session::{OptionRow, SessionContent};
pub(crate) use session::{SelectionEdges, ShortNames, age, crumb_cells, row_ink, small_crumb};
use std::{cell::RefCell, rc::Rc};

pub const FEEDBACK_DURATION: std::time::Duration = std::time::Duration::from_millis(1400);
const TURN: std::time::Duration = std::time::Duration::from_millis(900);

#[derive(Clone, Copy)]
pub enum Button {
    Editing,
    Accepted,
    Decided,
    Primary,
    Neutral,
    Selected,
    /// The place the user is in, among keys that go elsewhere.
    Current,
    Danger,
    Strong,
    /// A strong key on a raised block, which would hide the usual crust.
    Lifted,
}
impl Button {
    fn style(self) -> KeyStyle {
        match self {
            Button::Primary => PRIMARY,
            Button::Strong => STRONG,
            Button::Lifted => KeyStyle {
                edge: MENU_EDGE,
                ..STRONG
            },
            Button::Selected => SELECTED,
            Button::Current => CURRENT,
            Button::Editing => KeyStyle {
                face: 0x202b26,
                hover: 0x26332d,
                pressed: 0x131a17,
                edge: 0x131a17,
                label: 0xa9d19e,
                weight: FontWeight::MEDIUM,
                ..STANDARD
            },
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
                label: 0x979dba,
                ..STANDARD
            },
            Button::Danger => DANGER,
            Button::Neutral => STANDARD,
        }
    }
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

pub(crate) fn match_style(current: bool) -> HighlightStyle {
    let (ink, bg) = if current {
        (ON_BLUE, BLUE)
    } else {
        (BRIGHT, MATCH)
    };
    HighlightStyle {
        color: Some(rgb(ink).into()),
        background_color: Some(rgb(bg).into()),
        ..Default::default()
    }
}

/// Text on a control, with what a search found in it.
#[derive(Clone, Default)]
pub struct Found {
    pub(crate) text: gpui::SharedString,
    pub(crate) matches: Vec<(std::ops::Range<usize>, HighlightStyle)>,
}
impl Found {
    pub(crate) fn after(mut self, prefix: &str) -> Self {
        self.text = format!("{prefix}{}", self.text).into();
        for (range, _) in &mut self.matches {
            *range = range.start + prefix.len()..range.end + prefix.len();
        }
        self
    }
}
impl From<String> for Found {
    fn from(text: String) -> Self {
        Self {
            text: text.into(),
            matches: Vec::new(),
        }
    }
}
impl From<&str> for Found {
    fn from(text: &str) -> Self {
        text.to_owned().into()
    }
}
impl IntoElement for Found {
    type Element = gpui::StyledText;
    fn into_element(self) -> gpui::StyledText {
        gpui::StyledText::new(self.text).with_highlights(self.matches)
    }
}

pub struct Status(pub String, pub Tone);
impl Status {
    pub(crate) fn inline(self) -> Div {
        div().text_color(rgb(self.1.color())).child(self.0)
    }
    pub(crate) fn label(self) -> Div {
        secondary().text_color(rgb(self.1.color())).child(self.0)
    }
}

pub enum ActionIcon {
    Copy(bool),
    Find,
    CloseTab {
        selected: bool,
    },
    /// Close a tab from the menu of hidden tabs.
    CloseRow,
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

#[derive(Clone, Debug, PartialEq)]
pub enum TabIcon {
    Tree,
    Shell,
    Page(u32),
    Note,
    Changes,
    Gallery,
    Slides,
    Running,
    Waiting,
    Failed(Option<i32>),
    Done,
    Stopped,
    Badge(String),
}
pub struct Tab {
    pub name: String,
    pub caption: String,
    pub selected: bool,
    pub terminal: bool,
    pub held: bool,
    pub icon: TabIcon,
}

/// How far a part of a document has got.
#[derive(Clone, Copy, PartialEq)]
pub enum Stage {
    /// Nothing to do in it.
    Other,
    Open,
    /// The phase the agent is on.
    Agent,
    Met,
    Answered,
}

impl Stage {
    pub fn ink(self) -> Option<u32> {
        match self {
            Self::Other => None,
            Self::Open => Some(MARK),
            Self::Agent => Some(WORKING),
            Self::Met => Some(GREEN),
            Self::Answered => Some(BLUE),
        }
    }
}

/// The square beside a phase, hollow until it is reached.
pub fn stage_square(stage: Stage) -> Div {
    let ink = stage.ink().filter(|_| stage != Stage::Open);
    div()
        .flex_none()
        .size(units(8.))
        .when_some(ink, |d, ink| d.bg(rgb(ink)))
        .when(ink.is_none(), |d| d.border_1().border_color(rgb(QUIET)))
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
        .w(units(16.))
        .h(units(17.))
        .justify_center()
        .rounded(units(2.))
        .bg(rgb(style.face))
        .border_b(units(2.))
        .border_color(rgb(style.edge))
        .when(checked, |el| {
            el.child(icon_line(Icon::Done, style.label, 2.2).size(units(11.)))
        })
        .when(matches!(state, TaskState::Skipped), |el| {
            el.bg(rgb(RAISED))
                .child(div().w(units(8.)).h(units(2.)).bg(rgb(QUIET)))
        })
}

/// Two views of one thing.
pub fn segmented(
    first: &'static str,
    second: &'static str,
    second_active: bool,
    bind: impl FnMut(Control, bool) -> Action,
) -> Stateful<Div> {
    let side = |id: &'static str, label: &'static str| Side {
        id: id.into(),
        label,
        name: label.into(),
        ink: BRIGHT,
    };
    let sides = [
        side("structured-document", first),
        side("plain-document", second),
    ];
    switch(
        "view-switch",
        "View",
        (Role::TabList, Role::Tab),
        sides,
        second_active,
        bind,
    )
}

/// One half of a switch. `ink` colours its label while it is chosen.
pub(crate) struct Side {
    pub id: ElementId,
    pub label: &'static str,
    pub name: gpui::SharedString,
    pub ink: u32,
}

pub(crate) fn switch(
    id: impl Into<ElementId>,
    name: impl Into<gpui::SharedString>,
    (group, part): (Role, Role),
    sides: [Side; 2],
    second_active: bool,
    mut bind: impl FnMut(Control, bool) -> Action,
) -> Stateful<Div> {
    let mut group = row()
        .id(id)
        .role(group)
        .aria_label(name)
        .flex_none()
        .gap(units(2.))
        .p(units(2.))
        .bg(rgb(SWITCH_WELL))
        .rounded(units(RADIUS));
    for (second_tab, side) in [false, true].into_iter().zip(sides) {
        let active = second_tab == second_active;
        let mut tab = Control::new(side.id, side.name, part);
        if active {
            tab.hover = None;
        }
        tab = tab.content(|el| {
            let el = if part == Role::Tab {
                el.aria_selected(active)
            } else {
                el.aria_toggled(active.into())
            };
            el.h(units(26.))
                .px(units(10.))
                .child(side.label)
                .text_color(rgb(if active { side.ink } else { SOFT }))
                .border_b(units(3.))
                .when(active, |el| el.bg(rgb(SWITCH_FACE)).border_color(rgb(BLUE)))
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

pub enum MenuItem {
    Action,
    Destructive,
    Shortcut(String),
    Submenu,
}

#[derive(Clone, Copy, Default)]
pub enum KeySize {
    /// Copy path, in the header of a document or gallery.
    Path,
    /// Find, in the header of a document.
    Toolbar,
    Small,
    #[default]
    Standard,
    /// The keys that end a form.
    Form,
    /// The main action when it stands alone.
    Large,
}

impl KeySize {
    fn height(self) -> f32 {
        match self {
            Self::Path => 22.,
            Self::Toolbar | Self::Small => KEY_SMALL,
            Self::Standard => CONTROL_HEIGHT,
            Self::Form => KEY_FORM,
            Self::Large => KEY_LARGE,
        }
    }
    /// The width of a key that holds only an icon.
    fn icon_width(self) -> f32 {
        match self {
            Self::Path => 24.,
            Self::Toolbar => 26.,
            _ => self.height(),
        }
    }
}

struct Key {
    face: Div,
    strength: Button,
    size: KeySize,
    square: bool,
    latched: bool,
    label: bool,
    disabled: bool,
}

#[derive(Default)]
struct Gesture {
    hover: Transition,
    press: Transition,
    keyboard: bool,
}

/// How far a control has got into being hovered and pressed, from 0 to 1.
#[derive(Clone, Copy, Default)]
pub(crate) struct Held {
    hover: f32,
    pub drop: f32,
}

impl Held {
    /// The face of a block that drops onto its crust, inside a control that keeps its size.
    fn block(self, face: Div, (fill, hover): (gpui::Rgba, gpui::Rgba), edge: u32) -> Div {
        let depth = STRONG_DEPTH;
        let sunk = depth * self.drop;
        div()
            .w_full()
            .relative()
            .top(units(sunk))
            .mb(units(sunk))
            .border_b(units(depth - sunk))
            .border_color(rgb(edge))
            .rounded(units(RADIUS))
            .bg(fill.blend(hover.opacity(self.hover)))
            .child(face)
    }
}

type Draw = Box<dyn FnOnce(Held, &mut Window, &App) -> Div>;
type HoverListener = Box<dyn Fn(&bool, &mut Window, &mut App)>;

/// Follows the pointer and the keyboard over a control, and says how far each change has got.
fn gesture(
    mut body: Stateful<Div>,
    listener: Option<HoverListener>,
    focused: bool,
    window: &mut Window,
    cx: &App,
) -> (Stateful<Div>, Held) {
    let state = window.with_global_id(gpui::Element::id(&body).unwrap(), |id, window| {
        window.with_element_state(id, |state: Option<Rc<RefCell<Gesture>>>, _| {
            let state = state.unwrap_or_default();
            (state.clone(), state)
        })
    });
    // Notifying only this view leaves the cached panes alone.
    let view = window.current_view();
    let held = {
        let mut gesture = state.borrow_mut();
        if gesture.keyboard && !focused {
            gesture.keyboard = false;
            gesture.press.set(false);
        }
        let reduced = cx.reduce_motion();
        let (time, ease) = if gesture.press.target {
            (0.040, Ease::Linear)
        } else {
            (0.130, Ease::Bounce)
        };
        Held {
            drop: gesture.press.sample(window, reduced, time, ease),
            hover: gesture.hover.sample(window, reduced, 0.120, Ease::Linear),
        }
    };
    let change = move |state: &Rc<RefCell<Gesture>>,
                       hover: Option<bool>,
                       press: Option<bool>,
                       cx: &mut App| {
        let mut gesture = state.borrow_mut();
        if hover.is_some_and(|hover| gesture.hover.set(hover))
            | press.is_some_and(|press| gesture.press.set(press))
        {
            cx.notify(view);
        }
    };
    let [over, moved, down, up, outside, key] = std::array::from_fn(|_| state.clone());
    // GPUI reports no hover while the button is down, so the area itself follows each move.
    let area = gpui::canvas(
        |bounds, window, _| window.insert_hitbox(bounds, gpui::HitboxBehavior::Normal),
        move |_, area, window, _| {
            window.on_mouse_event(move |_: &gpui::MouseMoveEvent, phase, window, cx| {
                if phase == gpui::DispatchPhase::Capture {
                    let held = moved.borrow().press.target;
                    let hover = area.is_hovered(window) && (held || !cx.has_active_drag());
                    change(&moved, Some(hover), None, cx);
                }
            });
        },
    );
    // The crust is a border, which an inset of zero would leave out.
    let crust = match body.style().border_widths.bottom {
        Some(gpui::AbsoluteLength::Rems(width)) => gpui::rems(-width.0),
        _ => gpui::rems(0.),
    };
    let body = body
        .child(area.absolute().inset_0().bottom(crust))
        .on_hover(move |hover, window, cx| {
            if !over.borrow().press.target {
                change(&over, Some(*hover), None, cx);
            }
            if let Some(listener) = &listener {
                listener(hover, window, cx);
            }
        })
        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
            change(&down, Some(true), Some(true), cx)
        })
        // A drop ends the event before it reaches ordinary release listeners.
        .capture_any_mouse_up(move |event, _, cx| {
            if event.button == MouseButton::Left {
                change(&up, None, Some(false), cx)
            }
        })
        .on_mouse_up_out(MouseButton::Left, move |_, _, cx| {
            change(&outside, Some(false), Some(false), cx)
        })
        .on_key_down(move |event, _, cx| {
            let press = matches!(event.keystroke.key.as_str(), "enter" | "space")
                && !event.keystroke.modifiers.modified();
            key.borrow_mut().keyboard = press;
            change(&key, Some(false), Some(press), cx);
        })
        .on_key_up(move |_, _, cx| {
            state.borrow_mut().keyboard = false;
            change(&state, None, Some(false), cx);
        });
    (body, held)
}

/// Fades a hover colour in over whatever fill the element already has.
fn fade(mut body: Stateful<Div>, hover: gpui::Rgba, held: Held) -> Stateful<Div> {
    if held.hover == 0. {
        return body;
    }
    let tint = hover.opacity(held.hover);
    let fill = body.style().background.as_ref().and_then(|fill| {
        let gpui::Fill::Color(colour) = fill;
        colour.as_solid()
    });
    body.bg(fill.map_or(tint, |fill| gpui::Rgba::from(fill).blend(tint)))
}

/// Moves a value to its target at a steady pace, starting from wherever it is.
pub(crate) fn glide(
    id: impl Into<ElementId>,
    target: f32,
    duration: f32,
    window: &mut Window,
    cx: &App,
) -> f32 {
    let reduced = cx.reduce_motion();
    window.with_global_id(id.into(), |id, window| {
        window.with_element_state(
            id,
            |state: Option<(f32, f32, std::time::Instant)>, window| {
                let now = std::time::Instant::now();
                let (mut from, mut to, mut start) = state.unwrap_or((target, target, now));
                let at = |from: f32, to: f32, start: std::time::Instant| {
                    part_way(from, to, (now - start).as_secs_f32() / duration)
                };
                if to != target {
                    (from, to, start) = (at(from, to, start), target, now);
                }
                let value = if reduced { target } else { at(from, to, start) };
                if value != target {
                    window.request_animation_frame();
                }
                (value, (from, to, start))
            },
        )
    })
}

/// How far something that began at `start` has travelled, fast then slow.
pub(crate) fn eased(
    start: std::time::Instant,
    duration: f32,
    power: i32,
    window: &Window,
    cx: &App,
) -> f32 {
    let t = start.elapsed().as_secs_f32() / duration;
    if t >= 1. || cx.reduce_motion() {
        return 1.;
    }
    window.request_animation_frame();
    1. - (1. - t).powi(power)
}

/// Ends on exactly `to`, which rounding would otherwise miss.
fn part_way(from: f32, to: f32, t: f32) -> f32 {
    if t < 1. { from + (to - from) * t } else { to }
}

#[derive(Clone, Copy)]
enum Ease {
    Linear,
    Out,
    Bounce,
}

impl Ease {
    fn at(self, t: f32) -> f32 {
        match self {
            Self::Linear => t,
            Self::Out => 1. - (1. - t).powi(2),
            Self::Bounce => 1. + (t - 1.).powi(2) * (2. * t - 1.),
        }
    }
}

#[derive(Default)]
struct Transition {
    target: bool,
    start: Option<(std::time::Instant, f32)>,
    value: f32,
}

impl Transition {
    /// Returns whether the target changed.
    fn set(&mut self, target: bool) -> bool {
        let changed = self.target != target;
        if changed {
            self.start = Some((std::time::Instant::now(), self.value));
            self.target = target;
        }
        changed
    }

    fn sample(&mut self, window: &Window, reduced: bool, duration: f32, ease: Ease) -> f32 {
        let target = f32::from(self.target);
        if !reduced && let Some((start, from)) = self.start {
            let t = start.elapsed().as_secs_f32() / duration;
            if t < 1. {
                window.request_animation_frame();
                self.value = from + (target - from) * ease.at(t);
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
        let style = self.strength.style();
        let height = self.size.height();
        let pad = match (self.square, self.strength, self.size) {
            (true, _, _) => 0.,
            (_, Button::Primary, _) => 16.,
            (_, Button::Strong, KeySize::Form) => 18.,
            (_, _, KeySize::Small) => 9.,
            _ => 11.,
        };
        let mut held = Held::default();
        if enabled {
            (body, held) = gesture(body, None, focused, window, cx);
        }
        let Held { hover, mut drop } = held;
        if self.latched {
            drop = 1.;
        }
        let fill = rgb(style.face)
            .blend(rgb(style.hover).opacity(hover))
            .blend(rgb(style.pressed).opacity(drop.clamp(0., 1.)));
        let editing = matches!(self.strength, Button::Editing);
        let rise = units(style.depth * if editing { 1. } else { drop });
        let edged = move |el: Div| {
            el.when(editing, |el| {
                el.border_t(units(2.)).border_color(rgb(style.edge))
            })
        };
        // Faded parts must not overlap, or the crust shows through the face.
        let faded = self.disabled.then(|| {
            div()
                .absolute()
                .inset_0()
                .opacity(DISABLED)
                .child(
                    edged(div())
                        .absolute()
                        .top(rise)
                        .left_0()
                        .right_0()
                        .h(units(height))
                        .rounded_t(units(RADIUS))
                        .when(editing, |el| el.rounded_b(units(RADIUS)))
                        .bg(rgb(style.face)),
                )
                .when(!editing, |el| {
                    el.child(
                        div()
                            .absolute()
                            .top(units(height))
                            .left_0()
                            .right_0()
                            .h(units(style.depth))
                            .rounded_b(units(RADIUS))
                            .bg(rgb(style.edge)),
                    )
                    .child(
                        div()
                            .absolute()
                            .top(units(height + style.depth))
                            .left(units(RADIUS))
                            .right(units(RADIUS))
                            .h(units(1.))
                            .bg(gpui::black().opacity(0.48)),
                    )
                })
        });
        // The face has faded already, so a dark label on it needs no fade of its own.
        let label_opacity = if style.label == ON_BLUE { 1. } else { DISABLED };
        body.items_start()
            .when(self.square, |el| {
                el.w(units(self.size.icon_width())).self_center()
            })
            .px_0()
            .h(units(height + style.depth))
            .when(!editing && !self.disabled, |el| {
                el.child(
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
            })
            .children(faded)
            .child(
                self.face
                    .flex_auto()
                    .relative()
                    .top(rise)
                    .when_else(self.disabled, |el| el.opacity(label_opacity), edged)
                    .h(units(height))
                    .px(units(pad))
                    .gap(units(if matches!(self.size, KeySize::Small) {
                        GAP
                    } else {
                        KEY_GAP
                    }))
                    .when(style.depth == STRONG_DEPTH, |d| d.pt(units(2.)))
                    .rounded(units(RADIUS))
                    .when(!self.disabled, |el| el.bg(fill))
                    .text_color(if editing {
                        rgb(style.label).blend(rgb(0xb4d8a9).opacity(hover))
                    } else {
                        rgb(style.label)
                    })
                    .font_weight(style.weight)
                    .when(self.label, |el| {
                        key_text(
                            el,
                            matches!(
                                self.strength,
                                Button::Primary | Button::Strong | Button::Lifted
                            ),
                            matches!(self.size, KeySize::Small),
                        )
                    }),
            )
    }
}

/// Words beside whatever the pointer rests on. GPUI puts them at the pointer, so the space
/// above or below keeps them off what they describe.
#[derive(Default)]
pub(crate) struct Tooltip {
    text: gpui::SharedString,
    above: gpui::Pixels,
    below: gpui::Pixels,
}

impl Tooltip {
    pub fn new(text: impl Into<gpui::SharedString>) -> Self {
        Self {
            text: text.into(),
            ..Self::default()
        }
    }

    fn clear_of(mut self, area: gpui::Bounds<gpui::Pixels>, window: &Window) -> Self {
        let (at, gap) = (window.mouse_position().y, pixels(window, GAP));
        self.above = (at - area.top() + gap).max(px(0.));
        self.below = (area.bottom() - at + gap).max(px(0.));
        self
    }

    /// Clear of one line of text at the pointer.
    pub fn off_line(self, window: &Window) -> Self {
        let line = gpui::size(px(0.), pixels(window, PROSE.1));
        self.clear_of(
            gpui::Bounds::centered_at(window.mouse_position(), line),
            window,
        )
    }
}

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        div().pt(self.below).pb(self.above).child(
            interface(div())
                .debug_selector(|| "tooltip".into())
                .px(units(PAD))
                .py(units(COMPACT))
                .bg(rgb(MENU))
                .text_color(rgb(TEXT))
                .rounded(units(RADIUS))
                .max_w(units(360.))
                .child(self.text.clone()),
        )
    }
}

pub(crate) trait Tip: StatefulInteractiveElement + ParentElement {
    fn tip(self, text: impl Into<gpui::SharedString>) -> Self {
        let text = text.into();
        self.tip_with(move || Some(text.clone()))
    }

    /// Asks for the words when the tooltip is due, and shows none without them.
    fn tip_with(self, text: impl Fn() -> Option<gpui::SharedString> + 'static) -> Self {
        let area = Rc::new(std::cell::Cell::new(gpui::Bounds::default()));
        let drawn = area.clone();
        self.child(
            gpui::canvas(move |bounds, _, _| drawn.set(bounds), |_, _, _, _| ())
                .absolute()
                .inset_0(),
        )
        .tooltip(move |window, cx| match text() {
            Some(text) => {
                let tooltip = Tooltip::new(text).clear_of(area.get(), window);
                cx.new(|_| tooltip).into()
            }
            None => cx.new(|_| gpui::Empty).into(),
        })
    }
}

impl<E: StatefulInteractiveElement + ParentElement> Tip for E {}

pub struct Control {
    name: gpui::SharedString,
    menu: Option<MenuFocus>,
    body: Stateful<Div>,
    key: Option<Key>,
    role: Role,
    focus: Option<FocusHandle>,
    hover: Option<gpui::Rgba>,
    on_hover: Option<HoverListener>,
    draw: Option<Draw>,
    tab_surface: Option<u32>,
    fixed_tab: bool,
    opens_menu: bool,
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
    scroll: Option<(ScrollHandle, f32)>,
}

pub(crate) fn ring() -> Div {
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
            on_hover,
            draw,
            role,
            focus,
            ..
        } = self.control;
        let enabled = self.availability == Availability::Enabled;
        let mut focused = false;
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
            let is_menu = menu.is_some();
            if enabled && let Some(menu) = menu {
                menu.add(
                    name,
                    handle.clone(),
                    gpui::Element::id(&body).unwrap(),
                    window,
                    cx,
                );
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
                if enabled && is_menu && key.is_none() {
                    body = body
                        .when(focused, |el| el.bg(rgb(MENU_HOVER)).text_color(rgb(BRIGHT)))
                        .hover(|el| el.text_color(rgb(BRIGHT)));
                } else if focused && window.last_input_was_keyboard() {
                    body = body.child(ring());
                }
                if entered && let Some((scroll, heading)) = self.scroll {
                    body = reveal_below(body, scroll, heading);
                }
            }
        }
        if let Some(key) = key {
            return key.render(body, enabled, focused, window, cx);
        }
        let mut held = Held::default();
        if enabled && (hover.is_some() || on_hover.is_some() || draw.is_some()) {
            (body, held) = gesture(body, on_hover, focused, window, cx);
        }
        if let Some(hover) = hover {
            body = fade(body, hover, held);
        }
        let id = gpui::Element::id(&body).unwrap();
        let drawn = draw.map(|draw| window.with_global_id(id, |_, window| draw(held, window, cx)));
        body.children(drawn)
    }
}

pub(crate) fn tab_menu_width(hidden: usize, compact: bool) -> f32 {
    if hidden == 0 {
        KEY_SMALL
    } else {
        (if compact { 52. } else { 86. }) + 9. * hidden.ilog10() as f32
    }
}

impl Control {
    pub(crate) fn dashboard(id: String, name: String, body: Div, height: f32) -> Self {
        Self::new(id, name, Role::Button)
            .hovered(gpui::rgba(BLOCK_TINT))
            .content(|d| {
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
            hover: Some(if role == Role::MenuItem {
                rgb(MENU_HOVER)
            } else {
                gpui::rgba(TINT)
            }),
            on_hover: None,
            draw: None,
            tab_surface: None,
            fixed_tab: false,
            opens_menu: false,
        }
    }
    pub(crate) fn feature(id: impl Into<ElementId>, name: impl Into<gpui::SharedString>) -> Self {
        Self::new(id, name, Role::Button)
    }
    /// A block that drops onto its crust when pressed. The area that takes the press stays still.
    pub(crate) fn raised(
        id: impl Into<ElementId>,
        name: impl Into<gpui::SharedString>,
        face: Div,
        fill: (gpui::Rgba, gpui::Rgba),
        edge: u32,
    ) -> Self {
        Self::new(id, name, Role::Button)
            .quiet_when(true)
            .content(|el| el.w_full().h_auto().p_0().whitespace_normal())
            .drawn(move |held, _, _| held.block(face, fill, edge))
    }
    pub(crate) fn hovered(mut self, fill: gpui::Rgba) -> Self {
        self.hover = Some(fill);
        self
    }
    /// Document panes light a row with one solid colour, whatever is beneath it.
    pub(crate) fn on_pane(mut self) -> Self {
        if self.hover == Some(gpui::rgba(TINT)) {
            self.hover = Some(rgb(HOVER));
        }
        self
    }
    pub(crate) fn on_hover(
        mut self,
        listener: impl Fn(&bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_hover = Some(Box::new(listener));
        self
    }
    /// Adds a last child that is drawn again as the pointer or keyboard holds the control.
    pub(crate) fn drawn(
        mut self,
        draw: impl FnOnce(Held, &mut Window, &App) -> Div + 'static,
    ) -> Self {
        self.draw = Some(Box::new(draw));
        self
    }
    pub(crate) fn quiet_when(mut self, selected: bool) -> Self {
        if selected {
            self.hover = None;
        }
        self
    }
    pub(crate) fn content(mut self, f: impl FnOnce(Stateful<Div>) -> Stateful<Div>) -> Self {
        self.body = f(self.body);
        self
    }
    pub fn on_activate(
        self,
        listener: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Action {
        let control = if self.opens_menu {
            let listener = Rc::new(listener);
            let down = listener.clone();
            self.content(|el| {
                el.on_key_down(move |event, w, cx| {
                    if event.keystroke.key == "down" && !event.keystroke.modifiers.modified() {
                        down(&ClickEvent::default(), w, cx);
                        w.prevent_default();
                        cx.stop_propagation();
                    }
                })
                .on_click(move |e, w, cx| listener(e, w, cx))
            })
        } else {
            self.content(|el| el.on_click(listener))
        };
        Action {
            control,
            availability: Availability::Enabled,
            scroll: None,
        }
    }
    pub fn disabled(mut self) -> Action {
        let menu = self.role == Role::MenuItem;
        let key = self.key.as_mut().map(|key| key.disabled = true).is_some();
        self.content(|el| {
            el.aria_description(strings::UNAVAILABLE)
                .when(menu, |d| d.text_color(rgb(QUIET)))
                .when(!menu && !key, |d| d.opacity(DISABLED))
        })
        .inert()
    }
    /// Looks disabled but keeps the keyboard, for a key that will soon work again.
    pub(crate) fn resting(self) -> Action {
        let mut action = self.disabled();
        action.availability = Availability::Busy;
        action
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
            label: true,
            disabled: false,
        });
        self
    }
    pub(crate) fn value(mut self) -> Self {
        if let Some(key) = &mut self.key {
            key.label = false;
        }
        self
    }
    pub(crate) fn named(self, label: String) -> Self {
        self.content(|el| el.aria_label(label))
    }

    pub fn note(label: &'static str, text: String, preview: impl IntoElement) -> Self {
        let mut item = Self::new("review-note", label, Role::MultilineTextInput);
        item.hover = None;
        item.body = field_frame(
            FieldKind::Note,
            "review-note",
            label,
            text,
            preview,
            None,
            false,
        );
        item
    }
    pub fn section_toggle(
        id: impl Into<ElementId>,
        label: Found,
        detail: String,
        ink: u32,
        open: bool,
    ) -> Self {
        let arrow = if open { Icon::Down } else { Icon::Right };
        Self::new(id, label.text.clone(), Role::Button).content(|d| {
            d.aria_expanded(open)
                .aria_description(detail.clone())
                .justify_start()
                .gap(units(9.))
                .h_auto()
                .w_full()
                .min_h(units(44.))
                .px_0()
                .py(units(8.))
                .whitespace_normal()
                .child(icon(arrow, DIM).size(units(13.)))
                .child(
                    crate::theme::heading(READER_SUBHEADING)
                        .flex_1()
                        .min_w_0()
                        .child(label),
                )
                .child(secondary().text_color(rgb(ink)).child(detail))
        })
    }
    pub fn marker(
        id: impl Into<ElementId>,
        name: String,
        selected: bool,
        stage: Stage,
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
                        .when_some(stage.ink(), |d, c| d.bg(rgb(c)))
                        .when(stage == Stage::Other, |d| {
                            d.border_1().border_color(rgb(QUIET))
                        }),
                )
                .child(
                    div()
                        .w(units(width - 4.))
                        .h(units(4.))
                        .when(selected, |d| d.bg(rgb(BLUE))),
                )
        })
    }
    pub fn switch(id: impl Into<ElementId>, label: &'static str, checked: bool) -> Self {
        Self::new(id, label, Role::Switch)
            .quiet_when(true)
            .content(|d| {
                d.aria_toggled(checked.into())
                    .w(units(46.))
                    .h(units(24.))
                    .p(units(3.))
                    .justify_start()
                    .bg(rgb(WELL_DEEP))
            })
            .drawn(move |_, window, cx| {
                let slid = glide("thumb", f32::from(checked), 0.130, window, cx);
                div()
                    .relative()
                    .left(units(20. * slid))
                    .w(units(20.))
                    .h(units(18.))
                    .rounded(units(2.))
                    .bg(rgb(if checked { BLUE } else { STRONG.hover }))
                    .border_b(units(3.))
                    .border_color(rgb(if checked { PRIMARY.edge } else { STRONG.edge }))
            })
    }
    pub fn add_item(id: &'static str, label: &'static str) -> Self {
        Self::new(id, label, Role::Button).key(
            Button::Primary,
            row().child(icon(Icon::Plus, ON_BLUE)).child(label),
            false,
        )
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
                .child(div().min_w_0().truncate().child(label))
        })
    }

    /// The box that ticks a to-do, beside the row that opens it.
    pub fn task_box(
        id: impl Into<ElementId>,
        title: impl Into<gpui::SharedString>,
        task: TaskState,
    ) -> Self {
        Self::new(id, title, Role::CheckBox).content(|el| {
            el.size(units(TASK_BOX))
                .px_0()
                .aria_toggled(matches!(task, TaskState::Done).into())
                .when(matches!(task, TaskState::Skipped), |el| {
                    el.aria_description(strings::NOT_NEEDED)
                })
                .child(checkbox(task))
        })
    }
    /// Opens the pull request that a to-do names.
    pub(crate) fn pull(id: impl Into<ElementId>, pull: &pulls::Reference) -> Self {
        Self::new(id, pull.label(), Role::Button)
            .key(Button::Neutral, row().child(pull.caption()), false)
            .size(KeySize::Small)
            .value()
    }
    pub fn follow(selected: bool) -> Self {
        Self::checkbox_row("follow", strings::FOLLOW, selected).content(|d| d.px(units(4.)))
    }
    pub(crate) fn location(id: impl Into<ElementId>, path: Found) -> Self {
        Self::new(id, format!("Open {}", path.text), Role::Button)
            .content(|el| el.tip(strings::OPEN_IN_EDITOR))
            .key(
                Button::Neutral,
                mono(row()).child(div().truncate().child(path)),
                false,
            )
            .size(KeySize::Small)
            .value()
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
            .content(|el| {
                el.when(!decision.is_empty(), |d| {
                    d.aria_description(strings::DECIDED)
                })
            })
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
            .value()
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
            .value()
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
    /// A key watches the pointer itself, and an element takes one hover listener.
    pub(crate) fn is_key(&self) -> bool {
        self.key.is_some()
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
        } else if open {
            let fill = if self.role == Role::MenuItem {
                MENU_HOVER
            } else {
                PANEL
            };
            self.body = self.body.bg(rgb(fill)).text_color(rgb(BRIGHT));
        }
        self.content(|el| el.aria_expanded(open))
    }
    pub fn selected(mut self, selected: bool) -> Self {
        if selected && let Some(key) = &mut self.key {
            key.strength = Button::Selected;
        }
        let current = self.role == Role::MenuItem && selected;
        self.content(|d| {
            d.aria_selected(selected).when(current, |el| {
                el.bg(rgb(MENU_CURRENT))
                    .text_color(rgb(BRIGHT))
                    .font_weight(FontWeight::MEDIUM)
            })
        })
    }
    /// Marks the key for the place the user is in.
    pub(crate) fn current(mut self, current: bool) -> Self {
        if current && let Some(key) = &mut self.key {
            key.strength = Button::Current;
        }
        self.content(|d| d.aria_selected(current))
    }
    pub(crate) fn refresh(turning: bool) -> Self {
        let glyph = icon(Icon::Refresh, STANDARD.label).size(units(14.));
        let turn = gpui::TimedTransformation::rotation(TURN, Default::default());
        Self::new("refresh-dashboard", strings::REFRESH, Role::Button).key(
            Button::Neutral,
            row()
                .justify_center()
                .child(if turning {
                    glyph.with_timed_transformation(turn)
                } else {
                    glyph
                })
                .child(strings::REFRESH),
            false,
        )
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
            CloseTab { .. } | CloseRow | CloseFind => Icon::Close,

            NewShell | Add => Icon::Plus,
            Settings => Icon::Settings,
            Menu => Icon::Menu,
            Switch => Icon::Switch,
            Dashboard => Icon::Dashboard,
            Previous => Icon::Up,
            Next => Icon::Down,
            Left => Icon::Left,
            Right => Icon::Right,
        };
        let tone = match kind {
            Add | NewShell => BLUE,
            _ => STANDARD.label,
        };
        let item = item.content(|el| el.when(caption.is_none(), |el| el.tip(name)));
        if let CloseTab { selected } = kind {
            let mut item = item.content(|el| {
                el.px_0()
                    .size(units(TAB_CLOSE))
                    .mr(units(TAB_CLOSE_GAP))
                    .rounded(units(2.))
                    .group("close-tab")
                    .child(
                        icon(symbol, if selected { SOFT } else { MARK })
                            .size(units(12.))
                            .group_hover("close-tab", |el| el.text_color(rgb(BRIGHT))),
                    )
            });
            item.hover = Some(rgb(STRONG.face));
            return item;
        }
        if matches!(kind, CloseRow) {
            return item.content(|el| {
                el.px_0()
                    .size(units(KEY_SMALL))
                    .child(icon(symbol, DIM).size(units(12.)))
            });
        }
        let strength = match kind {
            Add | NewShell => Button::Strong,
            _ => Button::Neutral,
        };
        let size = match kind {
            Dashboard | Add => KeySize::Large,
            Copy(_) => KeySize::Path,
            Find => KeySize::Toolbar,
            NewShell => KeySize::Small,
            _ => KeySize::Standard,
        };
        item.key(
            strength,
            row()
                .justify_center()
                .child(icon(symbol, tone).size(units(match kind {
                    Copy(_) => 13.,
                    Find | CloseFind => 14.,
                    NewShell if caption.is_some() => 14.,
                    Add | Dashboard => ICON_SIZE,
                    _ if caption.is_some() => 15.,
                    _ => ICON_SIZE,
                })))
                .children(caption),
            caption.is_none() && !matches!(kind, Add | Dashboard),
        )
        .size(size)
    }
    /// The upgrade key. In the icon rail one arrow stands for both kinds.
    pub(crate) fn update(name: String, opens_page: bool, wide: bool) -> Self {
        let name = gpui::SharedString::from(name);
        let face = row().justify_center();
        let face = if wide {
            face.child(name.clone()).when(opens_page, |el| {
                el.child(icon(Icon::External, ON_KEY).size(units(14.)))
            })
        } else {
            face.child(icon(Icon::Upgrade, STANDARD.label))
        };
        let tooltip = name.clone();
        Self::new("update", name, Role::Button)
            .content(|el| el.when(!wide, |el| el.tip(tooltip)))
            .key(Button::Neutral, face, false)
    }
    pub(crate) fn restart(name: String, wide: bool) -> Self {
        let glyph = icon(Icon::Restart, if wide { ON_KEY } else { STANDARD.label });
        let face = row().justify_center();
        let face = if wide {
            face.child(glyph.size(units(15.))).child(name.clone())
        } else {
            face.child(glyph)
        };
        let tooltip = name.clone();
        Self::new("restart", name, Role::Button)
            .content(|el| el.when(!wide, |el| el.tip(tooltip)))
            .key(Button::Neutral, face, false)
            .size(KeySize::Large)
    }
    pub fn title(id: impl Into<ElementId>, name: &'static str, title: gpui::SharedString) -> Self {
        Self::new(id, name, Role::Button).content(|el| {
            el.flex_shrink(1.)
                .min_w_0()
                .h(units(32.))
                .ml(units(-6.))
                .px(units(6.))
                .gap(units(MAIN_GAP))
                .aria_description(title.clone())
                .child(
                    tight(crate::theme::heading(SESSION))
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
    pub(crate) fn select(id: &'static str, caption: String) -> Self {
        Self::new(id, caption.clone(), Role::Button)
            .key(
                Button::Neutral,
                row()
                    .child(div().min_w_0().flex_1().truncate().child(caption))
                    .child(icon(Icon::Down, ON_KEY).size(units(13.))),
                false,
            )
            .value()
    }

    pub(crate) fn host(id: &'static str, host: String, compact: bool) -> Self {
        let tip = strings::showing(&host);
        Self::new(id, host.clone(), Role::Button)
            .content(|el| el.aria_description(tip.clone()).tip(tip))
            .key(
                Button::Neutral,
                row()
                    .justify_center()
                    .child(icon(Icon::Machine, STANDARD.label).size(units(14.)))
                    .when(!compact, |d| {
                        d.child(
                            div()
                                .max_w(units(160.))
                                .truncate()
                                .text_color(rgb(BRIGHT))
                                .child(host),
                        )
                        .child(icon(Icon::Down, ON_KEY).size(units(13.)).ml(units(-2.)))
                    }),
                compact,
            )
    }

    pub fn dropdown(
        id: impl Into<ElementId>,
        name: &'static str,
        count: usize,
        compact: bool,
    ) -> Self {
        Self::new(id, name, Role::Button)
            .content(|el| {
                el.aria_description(count.to_string())
                    .when(compact, |d| d.tip(name))
            })
            .key(
                Button::Neutral,
                row()
                    .child(icon(Icon::Doc, ON_KEY).size(units(15.)))
                    .when(!compact, |d| d.child(name))
                    .child(
                        div()
                            .flex_none()
                            .text_color(rgb(ON_KEY))
                            .child(count.to_string()),
                    )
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
    pub fn tab_menu(hidden: usize, compact: bool) -> Self {
        let id = "tabs-menu";
        let name = strings::MORE_TABS;
        Self::new(id, name, Role::Button)
            .content(|el| {
                el.w(units(tab_menu_width(hidden, compact)))
                    .aria_description(hidden.to_string())
                    .tip(name)
            })
            .key(
                Button::Neutral,
                row()
                    .justify_center()
                    .child(div().flex_none().text_color(rgb(ON_KEY)).child(if compact {
                        hidden.to_string()
                    } else {
                        strings::more_tabs(hidden)
                    }))
                    .child(icon(Icon::Down, ON_KEY).size(units(13.)).ml(units(-3.))),
                false,
            )
            .size(KeySize::Standard)
    }
    pub fn tab(id: impl Into<ElementId>, tab: Tab) -> Self {
        let name: gpui::SharedString = tab.name.into();
        let mut item = Self::new(id, name.clone(), Role::Tab);
        item.tab_surface = tab
            .selected
            .then_some(if tab.terminal { SHELL } else { PANEL });
        item.hover = None;
        let tree = matches!(tab.icon, TabIcon::Tree);
        let compact = tab.caption.is_empty() && tree;
        item.fixed_tab = tree || (tab.selected && tab.caption.chars().count() <= 6);
        item.content(|el| {
            let el = el
                .aria_selected(tab.selected)
                .tip(name)
                .gap(units(6.))
                .px(units(if compact { 10. } else { TAB_PAD }))
                .when(!tree, |el| el.pr(units(TAB_CLOSE_GAP)))
                .font_weight(FontWeight::MEDIUM)
                .h_full()
                .min_w_0()
                .flex_shrink_1()
                .text_color(rgb(if tab.selected { BRIGHT } else { DIM }))
                .when(!tab.selected, |d| {
                    d.group_hover("tab", |el| el.text_color(rgb(STANDARD.label)))
                });
            el.child(tab.icon.render(false))
                .when(!compact, |d| d.child(tab_caption(tab.caption)))
                .when(tab.held, |d| d.child(icon(Icon::Split, BLUE)))
        })
    }
}

impl TabIcon {
    pub fn document(kind: &str, badge: &str) -> Self {
        let (name, _, code, color) = DOCUMENT_TYPES[document_type(kind, badge)];
        if name == "slides" {
            Self::Slides
        } else if name == "note" {
            Self::Note
        } else if badge.len() > 1
            && badge.starts_with(code)
            && badge[1..].bytes().all(|b| b.is_ascii_digit())
        {
            Self::Badge(badge.into())
        } else {
            Self::Page(color)
        }
    }
    pub fn state(&self) -> Option<String> {
        Some(match self {
            Self::Running => "Running".into(),
            Self::Waiting => "Needs you".into(),
            Self::Done => "Finished".into(),
            Self::Stopped => "Stopped".into(),
            Self::Failed(Some(code)) => format!("Exited {code}"),
            Self::Failed(None) => "Failed".into(),
            _ => return None,
        })
    }
    pub fn render(&self, list: bool) -> Div {
        let size = if list { 15. } else { 14. };
        let shape = match self {
            Self::Badge(text) => {
                return tag(text).when(list, |el| el.px_0().w(units(MARK_COLUMN)).text_center());
            }
            Self::Tree => (Icon::Tree, DIM),
            Self::Shell => (Icon::Shell, DIM),
            Self::Page(color) => (Icon::Doc, *color),
            Self::Note => (Icon::Note, DOCUMENT_TYPES[document_type("note", "")].3),
            Self::Changes => (Icon::Changes, DIM),
            Self::Gallery => (Icon::Gallery, DIM),
            Self::Slides => (Icon::Slides, DIM),
            Self::Running => (Icon::Box, WORKING),
            Self::Waiting => (Icon::CommandWaiting, GOLD),
            Self::Failed(_) => (Icon::CommandFailed, RED),
            Self::Done => (Icon::CommandDone, GREEN),
            Self::Stopped => (Icon::CommandStopped, QUIET),
        };
        row()
            .justify_center()
            .flex_none()
            .w(units(if list { MARK_COLUMN } else { size }))
            .h(units(size))
            .child(icon(shape.0, shape.1).size(units(size)))
            .when(matches!(self, Self::Running), |el| {
                el.child(
                    canvas(
                        |_, _, _| (),
                        |bounds, _, window, cx| {
                            let opacity = if cx.reduce_motion() {
                                1.
                            } else {
                                static START: std::sync::LazyLock<std::time::Instant> =
                                    std::sync::LazyLock::new(std::time::Instant::now);
                                window.request_animation_frame();
                                0.625
                                    + 0.375
                                        * (START.elapsed().as_secs_f32() * std::f32::consts::TAU
                                            / 1.4)
                                            .cos()
                            };
                            window.paint_quad(gpui::fill(bounds, rgb(WORKING).opacity(opacity)));
                        },
                    )
                    .absolute()
                    .size(units(size / 3.)),
                )
            })
    }
}

fn tab_caption(caption: String) -> Div {
    div()
        .debug_selector(|| format!("tab-caption-{caption}"))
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
            detail: strings::STOP_DETAIL,
            id: "stop",
            action: strings::STOP_AND_CLOSE,
            safe: strings::KEEP_OPEN,
        }
    }
}

const REPOSITORY_ROW: f32 = 31.;

/// Says how many agents a clean up will stop.
pub(crate) fn still_working(agents: i32) -> Option<Div> {
    let text = match agents {
        ..=0 => return None,
        1 => "1 agent is still working. It will be stopped.".to_owned(),
        n => format!("{n} agents are still working. They will be stopped."),
    };
    Some(
        div()
            .debug_selector(|| "still-working".to_owned())
            .mt(units(10.))
            .text_color(rgb(TEXT))
            .child(text),
    )
}

pub fn cleanup_status(check: Option<&Result<Vec<String>, String>>) -> Div {
    let area = column().mt(units(16.)).text_color(rgb(DIM));
    match check {
        None => area.child(strings::CHECKING_CHANGES),
        Some(Err(_)) => area.child(
            div()
                .id("changes-unknown")
                .role(Role::Alert)
                .aria_label(strings::CHANGES_UNKNOWN)
                .text_color(rgb(GOLD))
                .child(strings::CHANGES_UNKNOWN),
        ),
        Some(Ok(list)) if list.is_empty() => area.child(strings::NO_CHANGES),
        Some(Ok(list)) => area
            .child(
                div()
                    .text_color(rgb(RED))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(strings::CHANGES_LOST),
            )
            .child(
                column()
                    .mt(units(8.))
                    .py(units(2.))
                    .bg(rgb(WELL))
                    .rounded(units(2.))
                    .child(
                        column()
                            .id("dirty-repositories")
                            // Half a row shows that a longer list scrolls.
                            .max_h(units(4.5 * REPOSITORY_ROW))
                            .overflow_y_scroll()
                            .children(list.iter().map(|name| {
                                CODE.apply(mono(row()))
                                    .flex_none()
                                    .h(units(REPOSITORY_ROW))
                                    .px(units(12.))
                                    .text_color(rgb(TEXT))
                                    .child(div().min_w_0().truncate().child(name.clone()))
                            })),
                    )
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .right_0()
                            .h(units(2.))
                            .rounded_t(units(2.))
                            .bg(rgb(STRIP)),
                    ),
            ),
    }
}

pub fn confirmation(
    prompt: Prompt,
    warning: Option<Div>,
    confirm: impl FnOnce(Control) -> Action,
    keep: impl FnOnce(Control) -> Action,
    scale: f32,
) -> Stateful<Div> {
    let Prompt {
        title,
        detail,
        id,
        action,
        safe,
    } = prompt;
    dialog(column(), "confirm", title.clone(), Edge::Crust, scale)
        .role(Role::AlertDialog)
        .aria_description(detail)
        .flex_none()
        .bg(rgb(RAISED))
        .rounded(units(RADIUS))
        .w(units(440.))
        .max_w_full()
        .p(units(DIALOG_PAD))
        .pb(units(DIALOG_PAD + 2.))
        .child(tight(crate::theme::heading(DIALOG_TITLE)).child(title))
        .child(div().mt(units(GAP)).text_color(rgb(DIM)).child(detail))
        .children(warning)
        .child(
            row()
                .mt(units(20.))
                .gap(units(8.))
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
    field_frame(FieldKind::Search, id, label, value, editor, matches, true)
}
/// The shadow along the top of a field.
fn shade() -> Div {
    div()
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .h(units(2.))
        .bg(rgb(STRIP))
}

/// Holds a `FieldKind::Ticket` field and the controls beside it, drawn as one field.
pub(crate) fn field_group(focused: bool) -> Div {
    row()
        .w_full()
        .flex_none()
        .h(units(FieldKind::Ticket.height()))
        .rounded(units(2.))
        .bg(rgb(WELL))
        .pl(units(14.))
        .pr(units(10.))
        .gap(units(10.))
        .child(shade())
        .when(focused, |el| el.child(ring()))
}

pub(crate) fn field_frame(
    kind: FieldKind,
    id: impl Into<ElementId>,
    label: &'static str,
    value: String,
    editor: impl IntoElement,
    matches: Option<(usize, usize)>,
    focused: bool,
) -> Stateful<Div> {
    let count = matches.filter(|_| !value.is_empty());
    let id = id.into();
    let menu_search = kind == FieldKind::MenuSearch;
    let search = kind == FieldKind::Search || menu_search;
    let metrics = kind.metrics();
    let wide = matches!(kind, FieldKind::Name | FieldKind::Description);
    let bare = kind == FieldKind::Ticket;
    let secret = kind == FieldKind::Secret;
    metrics
        .apply(row())
        .when(matches!(kind, FieldKind::Name | FieldKind::Ticket), |el| {
            tight(heading_text(el))
        })
        .debug_selector(|| id.to_string())
        .id(id)
        .role(if kind.multiline() {
            Role::MultilineTextInput
        } else if search {
            Role::SearchInput
        } else if secret {
            Role::PasswordInput
        } else {
            Role::TextInput
        })
        .when(!bare, |el| {
            el.bg(rgb(if search && !menu_search {
                WELL_DEEP
            } else {
                WELL
            }))
        })
        .aria_label(label)
        .when(!secret, |d| d.aria_placeholder(label).aria_value(value))
        .flex_1()
        .min_w_0()
        .h(units(kind.height()))
        .rounded(units(2.))
        .pl(units(if wide { 14. } else { 11. }))
        .pr(units(if wide { 14. } else { 10. }))
        .when(bare, |d| d.px_0())
        .when(wide || bare, |d| d.pt(units(2.)))
        .gap(units(MAIN_GAP))
        .when(!bare, |d| d.child(shade()))
        .when(search, |d| d.child(icon(Icon::Find, DIM).flex_none()))
        .when(menu_search, |d| d.pl(units(10.)).gap(units(7.)))
        .when(focused && !menu_search && !bare, |el| el.child(ring()))
        .cursor(gpui::CursorStyle::IBeam)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .h(units(metrics.1 * kind.rows() as f32))
                .overflow_hidden()
                .child(editor),
        )
        .when_some(count, |el, (current, total)| {
            let count = if total == 0 {
                strings::NO_MATCHES.to_owned()
            } else {
                format!("{current} of {total}")
            };
            el.child(
                secondary()
                    .flex_none()
                    .whitespace_nowrap()
                    .when(total == 0, |d| d.text_color(rgb(RED)))
                    .id("match-count")
                    .role(Role::Status)
                    .aria_label(strings::FIND_MATCHES)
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
            Control::icon(
                "previous",
                strings::PREVIOUS_MATCH,
                ActionIcon::Previous,
                None,
            ),
            FindAction::Previous,
        ))
        .child(bind(
            Control::icon("next", strings::NEXT_MATCH, ActionIcon::Next, None),
            FindAction::Next,
        ))
        .child(bind(
            Control::icon("end-find", strings::CLOSE_FIND, ActionIcon::CloseFind, None),
            FindAction::Close,
        ))
}
pub fn surface() -> Div {
    interface(column()).bg(rgb(PANEL)).text_color(rgb(TEXT))
}

pub(crate) fn reveal_on_focus(body: Stateful<Div>, scroll: ScrollHandle) -> Stateful<Div> {
    reveal_below(body, scroll, 0.)
}

fn reveal_below(body: Stateful<Div>, scroll: ScrollHandle, heading: f32) -> Stateful<Div> {
    body.child(
        canvas(
            move |bounds, window, _| {
                let viewport = scroll.bounds();
                let delta = gpui::point(
                    (viewport.left() - bounds.left()).max(px(0.))
                        + (viewport.right() - bounds.right()).min(px(0.)),
                    (viewport.top() + pixels(window, heading) - bounds.top()).max(px(0.))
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
    pub(crate) fn menu_accessory(mut self) -> Self {
        // Arrow keys choose rows. Tab reaches the secondary action.
        self.control.menu = None;
        self.control.hover = None;
        self.control.body = self.control.body.px_0();
        self
    }

    /// Whether this is a tab that can be chosen and is not the current one.
    pub fn idle_tab(&self) -> bool {
        self.availability == Availability::Enabled && self.control.tab_surface.is_none()
    }

    pub(crate) fn below_heading(mut self, height: f32) -> Self {
        if let Some((_, heading)) = &mut self.scroll {
            *heading = height;
        }
        self
    }
    /// For a control in a menu that is not in the part that scrolls.
    pub(crate) fn unscrolled(mut self) -> Self {
        self.scroll = None;
        self
    }
    pub(crate) fn reveal(mut self, handle: &ScrollHandle) -> Self {
        self.scroll = Some((handle.clone(), 0.));
        self
    }
}
pub fn tab_group(id: impl Into<ElementId>, label: Action, close: Option<Action>) -> Stateful<Div> {
    row()
        .id(id)
        .when(label.control.fixed_tab, |d| d.flex_none())
        // Only the selected tab may shrink. The strip has measured the others at full width.
        .when(!label.control.fixed_tab, |d| {
            d.min_w_0()
                .when(label.control.tab_surface.is_none(), |d| d.flex_none())
        })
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
        .child(label)
        .children(close)
}

/// A tab that fades to its hover colour, unless it is the selected one.
#[derive(IntoElement)]
pub struct FadingTab {
    group: Stateful<Div>,
    idle: bool,
}

impl FadingTab {
    pub fn new(group: Stateful<Div>, idle: bool) -> Self {
        Self { group, idle }
    }
}

impl RenderOnce for FadingTab {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        if !self.idle {
            return self.group;
        }
        let (group, held) = gesture(self.group, None, false, window, cx);
        let pressed = rgb(TAB_PRESSED).opacity(held.drop.clamp(0., 1.));
        fade(group, rgb(TAB_HOVER).blend(pressed), held)
    }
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
            Close => (strings::CLOSE_WINDOW, Icon::Close),
            Minimize => (strings::MINIMIZE, Icon::Minimize),
            Maximize if maximized => (strings::RESTORE, Icon::Restore),
            Maximize => (strings::MAXIMIZE, Icon::Maximize),
        };
        let mut control = Self::new(button.id(), name, Role::Button);
        control.hover = Some(rgb(EDGE));
        control.content(|el| {
            el.px_0()
                .size(units(KEY_SMALL))
                .rounded_full()
                .bg(rgb(RAISED))
                .tip(name)
                .child(icon(symbol, BRIGHT).size(units(14.)))
        })
    }
}

/// The square that beats while something is under way.
pub(crate) fn working(id: &'static str) -> impl IntoElement {
    div()
        .flex_none()
        .size(units(8.))
        .bg(rgb(WORKING))
        .with_animation(
            id,
            gpui::Animation::new(std::time::Duration::from_millis(2400))
                .repeat_synced()
                .with_max_fps(24.),
            |el, t| el.opacity(0.675 + 0.325 * (t * std::f32::consts::TAU).cos()),
        )
}

pub fn notice(id: impl Into<ElementId>) -> Stateful<Div> {
    column()
        .id(id)
        .role(Role::Alert)
        .bg(rgb(POINTED))
        .border_b(units(STRONG_DEPTH))
        .border_color(rgb(GOLD))
        .rounded(units(RADIUS))
}
pub fn raised_panel() -> Div {
    column()
        .bg(rgb(PANEL))
        .rounded(units(RADIUS))
        .border_b(units(PANEL_DEPTH))
        .border_color(rgb(MENU))
}

pub(crate) fn scrim() -> Div {
    div()
        .absolute()
        .inset_0()
        .occlude()
        .bg(gpui::rgba(SCRIM))
        .flex()
        .justify_center()
}
#[derive(Clone, Copy)]
pub(crate) enum Edge {
    /// The dimmed cover around a form that draws its own panel.
    Bare,
    /// A solid block that asks a question.
    Crust,
    /// A form that floats like a window.
    Outline,
}

impl Edge {
    fn shadows(self, scale: f32) -> Vec<gpui::BoxShadow> {
        let shadow = |y: f32, colour: gpui::Hsla| {
            gpui::BoxShadow::new(px(0.), px((y * scale).round()), colour)
        };
        match self {
            Self::Bare => Vec::new(),
            Self::Crust => vec![
                shadow(20., gpui::black().opacity(0.5)).blur_radius(px(50. * scale)),
                shadow(DIALOG_DEPTH + 1., gpui::black().opacity(0.5)),
                shadow(DIALOG_DEPTH, rgb(DIALOG_EDGE).into()),
            ],
            Self::Outline => vec![
                shadow(30., gpui::black().opacity(0.65)).blur_radius(px(80. * scale)),
                shadow(0., gpui::white().opacity(0.09)).spread_radius(px(1.)),
            ],
        }
    }
}

/// Lifts a panel into place as it opens.
pub(crate) fn rise<E: Styled + IntoElement + 'static>(panel: E, cx: &App) -> gpui::AnyElement {
    if cx.reduce_motion() {
        return panel.into_any_element();
    }
    use gpui::AnimationExt;
    panel
        .with_animation(
            "rise",
            gpui::Animation::new(std::time::Duration::from_millis(220)),
            |el, t| {
                el.opacity(1. - (1. - t).powi(4))
                    .relative()
                    .top(units(5. * (1. - t).powi(4)))
            },
        )
        .into_any_element()
}

pub(crate) fn dialog(
    body: Div,
    id: &'static str,
    label: impl Into<gpui::SharedString>,
    edge: Edge,
    scale: f32,
) -> Stateful<Div> {
    body.id(id)
        .role(Role::Dialog)
        .aria_label(label)
        .occlude()
        .shadow(edge.shadows(scale))
}
pub fn setting(name: &str, detail: &str) -> Div {
    row()
        .flex_none()
        .min_h(units(54.))
        .py(units(11.))
        .gap(units(14.))
        .child(
            column()
                .flex_1()
                .child(name.to_owned())
                .when(!detail.is_empty(), |d| {
                    d.child(small().child(detail.to_owned()))
                }),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;

    struct Keys(Vec<Button>);
    impl Render for Keys {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            column().children(self.0.iter().enumerate().map(|(i, &strength)| {
                Control::button(("key", i), "Send answers", strength)
                    .size(KeySize::Large)
                    .disabled()
            }))
        }
    }

    // Catches a crust showing through the face of a disabled key.
    #[gpui::test]
    fn a_disabled_key_fades_as_one_piece(cx: &mut TestAppContext) {
        use Button::*;
        for strength in [Primary, Strong, Neutral, Danger, Selected] {
            let (_, cx) = cx.add_window_view(|_, _| Keys(vec![strength]));
            cx.update(|window, cx| {
                window.draw(cx).clear(cx);
                let parts: Vec<_> = window
                    .painted_quads()
                    .into_iter()
                    .filter(|quad| quad.background.as_solid().is_some_and(|c| c.a > 0.))
                    .collect();
                let faded = |colour: u32| {
                    let colour = gpui::Hsla::from(rgb(colour)).opacity(DISABLED);
                    parts
                        .iter()
                        .any(|part| part.background.as_solid() == Some(colour))
                };
                let style = strength.style();
                assert!(faded(style.face) && faded(style.edge));
                let drawn: Vec<_> = parts
                    .iter()
                    .map(|part| part.bounds.intersect(&part.content_mask.bounds))
                    .collect();
                for (i, part) in drawn.iter().enumerate() {
                    for other in &drawn[i + 1..] {
                        let shared = part.intersect(other).size;
                        let overlap = shared.width.as_f32().min(shared.height.as_f32());
                        assert!(overlap <= 0., "{part:?} overlaps {other:?}");
                    }
                }
            });
        }
    }

    // Catches a finished glide that never equals its target and so asks for frames forever.
    #[test]
    fn a_glide_ends_exactly_on_its_target() {
        let steps = || (0..=100).map(|percent| percent as f32 / 100.);
        for (from, to) in steps().flat_map(|from| steps().map(move |to| (from, to))) {
            assert_eq!(part_way(from, to, 1.), to);
        }
    }

    struct Moves(bool);
    impl Render for Moves {
        fn render(&mut self, _: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
            let row = Control::feature("row", "Row").content(|el| el.w(px(100.)));
            column()
                .size_full()
                .pt(px(if self.0 { 200. } else { 0. }))
                .child(row.on_activate(cx.listener(|this, _, _, cx| {
                    this.0 = true;
                    cx.notify();
                })))
        }
    }

    // Catches a row that stays lit after a click with a slight drag moves it from under the pointer.
    #[gpui::test]
    fn a_row_that_moves_when_clicked_does_not_stay_lit(cx: &mut TestAppContext) {
        let (view, cx) = cx.add_window_view(|_, _| Moves(false));
        cx.update(|_, cx| cx.set_reduce_motion(true));
        let lit = |cx: &mut gpui::VisualTestContext| {
            cx.run_until_parked();
            cx.update(|window, cx| {
                window.draw(cx).clear(cx);
                let tint = gpui::Hsla::from(gpui::rgba(TINT));
                let quads = window.painted_quads();
                quads.iter().any(|q| q.background.as_solid() == Some(tint))
            })
        };
        let at = |x| gpui::point(px(x), px(10.));
        lit(cx);
        cx.simulate_mouse_move(at(20.), None, Default::default());
        cx.simulate_mouse_down(at(20.), MouseButton::Left, Default::default());
        cx.simulate_mouse_move(at(21.), Some(MouseButton::Left), Default::default());
        assert!(lit(cx));
        cx.simulate_mouse_up(at(21.), MouseButton::Left, Default::default());
        lit(cx);
        assert!(view.read_with(cx, |view, _| view.0));
        cx.simulate_mouse_move(at(22.), None, Default::default());
        assert!(!lit(cx));
    }

    struct Block;
    impl Render for Block {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            let fill = (rgb(RAISED), rgb(BLOCK_HOVER));
            let block = Control::raised("block", "Block", div().h(px(50.)), fill, SHELL);
            column().size_full().child(block.on_activate(|_, _, _| ()))
        }
    }

    // Catches a press that leaves the block standing, or that moves the area taking the click.
    #[gpui::test]
    fn a_pressed_block_drops_onto_its_crust_and_keeps_its_area(cx: &mut TestAppContext) {
        let (_, cx) = cx.add_window_view(|_, _| Block);
        cx.update(|_, cx| cx.set_reduce_motion(true));
        let drawn = |cx: &mut gpui::VisualTestContext| {
            cx.run_until_parked();
            let top = cx.update(|window, cx| {
                window.draw(cx).clear(cx);
                window.painted_quads()[0].bounds.top()
            });
            (top, cx.debug_bounds("block").unwrap())
        };
        let (top, area) = drawn(cx);
        let at = area.center();
        cx.simulate_mouse_move(at, None, Default::default());
        cx.simulate_mouse_down(at, MouseButton::Left, Default::default());
        let (pressed, held) = drawn(cx);
        assert!(pressed > top);
        assert_eq!(held, area);
        cx.simulate_mouse_up(at, MouseButton::Left, Default::default());
        assert_eq!(drawn(cx), (top, area));
    }

    struct Swatch;
    impl Render for Swatch {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            let swatch = Control::feature("swatch", "Swatch")
                .content(|el| el.w(px(100.)).h(px(30.)).border_b(units(10.)));
            column().size_full().child(swatch.on_activate(|_, _, _| ()))
        }
    }

    // Catches a control going dark while the pointer crosses its crust.
    #[gpui::test]
    fn a_crust_lights_its_control(cx: &mut TestAppContext) {
        let (_, cx) = cx.add_window_view(|_, _| Swatch);
        cx.update(|_, cx| cx.set_reduce_motion(true));
        for (y, lit) in [(10., true), (26., true), (27., true), (90., false)] {
            cx.simulate_mouse_move(gpui::point(px(20.), px(y)), None, Default::default());
            cx.run_until_parked();
            cx.update(|window, cx| {
                window.draw(cx).clear(cx);
                let tint = gpui::Hsla::from(gpui::rgba(TINT));
                let quads = window.painted_quads();
                let found = quads.iter().any(|q| q.background.as_solid() == Some(tint));
                assert_eq!(found, lit, "at {y}");
            });
        }
    }
}
