use crate::{
    field::Editor,
    session::{Action, State},
    theme::*,
    ui::{self, eased},
    window::Workbench,
};
use gpui::{
    App, Bounds, Context, Div, Element, ElementId, FocusHandle, GlobalElementId,
    InspectorElementId, LayoutId, Pixels, Role, Stateful, Window, accesskit, div, prelude::*,
};
use std::time::Instant;

const MARGIN: f32 = 20.;
const HEIGHT: f32 = 540.;
const NARROW: f32 = 790.;

/// Where typing returns when a form closes.
pub(crate) struct Origin {
    /// The focused control, or none while keys went to a terminal or document.
    pub control: Option<FocusHandle>,
    pub terminal: bool,
}

/// The window a form opens over, in interface units.
#[derive(Clone, Copy, Default)]
pub(crate) struct Space {
    pub width: f32,
    pub height: f32,
    /// The panes beside the rail.
    pub left: f32,
    pub right: f32,
}

impl Space {
    pub fn narrow(self) -> bool {
        self.width < NARROW
    }

    /// The left edge and width of a form that asks for `width`.
    fn place(self, width: f32) -> (f32, f32) {
        let width = width.min(self.width - 2. * MARGIN).max(0.);
        let centred = (self.left + self.right - width) / 2.;
        let last = (self.width - MARGIN - width).max(MARGIN);
        (centred.clamp(MARGIN, last), width)
    }

    /// The tallest a form can be. Short windows give up the margin first.
    pub fn tallest(self) -> f32 {
        self.height - 2. * ((self.height - HEIGHT) / 2.).clamp(12., 60.)
    }
}

/// What a form was last told about the window, and how far its opening has played.
#[derive(Default)]
pub(crate) struct Stage {
    pub space: Space,
    /// A confirmation is open above the form.
    pub covered: bool,
    opened: Option<Instant>,
    width: Option<(f32, f32, Instant)>,
}

impl Stage {
    fn risen(&mut self, window: &Window, cx: &App) -> f32 {
        let start = *self.opened.get_or_insert_with(Instant::now);
        eased(start, 0.22, 4, window, cx)
    }

    fn width(&mut self, target: f32, window: &Window, cx: &App) -> f32 {
        let now = Instant::now();
        let (from, to, start) = *self.width.get_or_insert((target, target, now));
        let at = from + (to - from) * eased(start, 0.24, 3, window, cx);
        if to != target {
            self.width = Some((at, target, now));
        }
        at
    }

    /// Dims the window and floats `panel` over the panes.
    pub fn cover(
        &mut self,
        panel: Stateful<Div>,
        width: f32,
        frame: &FocusHandle,
        window: &Window,
        cx: &App,
    ) -> Div {
        let risen = self.risen(window, cx);
        let (left, width) = self.space.place(self.width(width, window, cx));
        // A press beside a control would otherwise take focus from the field in use.
        ui::scrim()
            .track_focus(frame)
            .items_center()
            .justify_start()
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .on_any_mouse_down(|_, window, _| window.prevent_default()),
            )
            .child(
                panel
                    .on_any_mouse_down(|_, window, _| window.prevent_default())
                    .flex_none()
                    .ml(units(left))
                    .w(units(width))
                    .max_h(units(self.space.tallest()))
                    .opacity(risen)
                    .top(units(5. * (1. - risen))),
            )
    }
}

impl Workbench {
    pub(crate) fn form_open(&self) -> bool {
        self.setup.is_some()
            || (self.assembly.visible() || self.reports.visible())
                && matches!(self.view.status, State::Connected)
    }

    /// The welcome tour covers the window. Other forms leave the session showing.
    pub(crate) fn touring(&self, cx: &App) -> bool {
        self.setup
            .as_ref()
            .is_some_and(|setup| setup.read(cx).placement.is_none())
    }

    /// Drops whatever would otherwise wait under a form or take its keys.
    pub(crate) fn make_way_for_form(&mut self) {
        if self.popup.take().is_some() && self.form_origin.is_none() {
            self.form_origin = Some(Origin {
                control: self.menu_origin.take(),
                terminal: self.view.current().is_some(),
            });
        }
        self.menu_search = None;
        if self.editor.switcher().is_some() {
            self.editor = Editor::Closed;
            self.editor_generation += 1;
        }
        self.composition = Default::default();
    }

    /// Remembers the control that opened a form, before anything else takes focus.
    pub(crate) fn form_opened_from(&mut self, control: Option<FocusHandle>) {
        if self.form_open() && self.form_origin.is_none() {
            self.form_origin = Some(Origin {
                control,
                terminal: self.view.current().is_some(),
            });
        }
    }

    /// Keeps focus in an open form, and puts it back once the last one closes.
    pub(crate) fn hold_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let layout = self.form_space();
        let covered = self.confirm.is_some();
        let frame = if let Some(setup) = &self.setup {
            setup.update(cx, |setup, _| {
                setup.stage.space = layout;
                setup.stage.covered = covered;
                setup.focus.clone()
            })
        } else if self.form_open()
            && let Some(frame) = self
                .reports
                .stage(layout, covered, cx)
                .or_else(|| self.assembly.stage(layout, covered, cx))
        {
            frame
        } else {
            if !covered && !self.assembly.visible() && !self.reports.visible() {
                self.leave_form(window, cx);
            }
            return;
        };
        if covered {
            return;
        }
        let focused = window.focused(cx);
        self.form_opened_from(focused.clone().filter(|handle| handle != &self.focus));
        // A handle focused since the last frame is not in the tree yet. Leave it alone.
        if focused.is_none_or(|handle| {
            self.focus.contains(&handle, window) && !frame.contains(&handle, window)
        }) {
            if self.setup.is_none() {
                self.assembly.refocus(cx);
                self.reports.refocus(cx);
            }
            frame.focus(window, cx);
        }
    }

    fn leave_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(origin) = self.form_origin.take() else {
            return;
        };
        self.navigating = origin.control.is_some();
        origin
            .control
            .as_ref()
            .unwrap_or(&self.focus)
            .focus(window, cx);
        // Opening another tab over the one being typed in leaves no terminal active.
        if origin.terminal
            && self.view.current().is_none()
            && let Some(agent) = self
                .view
                .panes
                .iter()
                .find(|pane| pane.target.id == self.view.chrome.terminal)
        {
            let target = agent.target.clone();
            self.commands.send(&self.view, Action::Activate(target));
        }
    }
}

/// Keeps what lies under a form on screen and out of the accessibility tree.
pub(crate) struct Behind {
    pub content: Stateful<Div>,
    pub hidden: bool,
}

impl Element for Behind {
    type RequestLayoutState = <Stateful<Div> as Element>::RequestLayoutState;
    type PrepaintState = <Stateful<Div> as Element>::PrepaintState;
    fn id(&self) -> Option<ElementId> {
        Element::id(&self.content)
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        self.content.source_location()
    }
    fn a11y_role(&self) -> Option<Role> {
        self.hidden.then_some(Role::Group)
    }
    fn write_a11y_info(&self, node: &mut accesskit::Node) {
        node.set_hidden();
    }
    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        self.content.request_layout(id, inspector, window, cx)
    }
    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.content
            .prepaint(id, inspector, bounds, layout, window, cx)
    }
    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.content
            .paint(id, inspector, bounds, layout, prepaint, window, cx)
    }
}

// Catches the cover over a session no longer hiding it from a screen reader.
#[test]
fn only_what_a_form_covers_is_hidden_from_a_screen_reader() {
    let behind = |hidden| Behind {
        content: div().id("content"),
        hidden,
    };
    assert_eq!(behind(false).a11y_role(), None);
    let covered = behind(true);
    let mut node = accesskit::Node::new(covered.a11y_role().unwrap());
    covered.write_a11y_info(&mut node);
    assert!(node.is_hidden());
}

// Catches a form drifting from the boards' position, or running past the edge of a small window.
#[test]
fn forms_centre_over_the_panes_and_keep_a_margin() {
    let space = |width: f32, height, rail| Space {
        width,
        height,
        left: rail,
        right: width - 12.,
    };
    assert_eq!(space(1440., 900., 262.).place(940.), (375., 940.));
    assert_eq!(space(1100., 874., 262.).place(940.), (140., 940.));
    let narrow = space(640., 900., 66.);
    assert_eq!(narrow.place(940.), (20., 600.));
    assert_eq!(narrow.tallest(), 780.);
    assert_eq!(space(427., 400., 66.).tallest(), 376.);
}
