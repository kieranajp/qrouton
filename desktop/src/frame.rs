use crate::{
    commands::{Intent, Shortcut},
    theme::*,
    ui::Control,
    window::Workbench,
};
use gpui::{
    App, Context, CursorStyle, Decorations, Div, MouseButton, ResizeEdge, Window, WindowButton,
    WindowControls, div, prelude::*, px,
};

#[derive(Default, PartialEq, Clone, Copy)]
pub(crate) struct Frame {
    left: [Option<WindowButton>; 3],
    right: [Option<WindowButton>; 3],
    maximized: bool,
    resize: bool,
    pub controls: WindowControls,
}

impl Frame {
    pub fn read(window: &Window, cx: &App) -> Self {
        let controls = window.window_controls();
        let bare = Self {
            controls,
            ..Self::default()
        };
        let Decorations::Client { tiling } = window.window_decorations() else {
            return bare;
        };
        let maximized = window.is_maximized();
        if window.is_fullscreen() || (tiling.is_tiled() && !maximized) {
            return bare;
        }
        #[cfg(target_os = "linux")]
        {
            let layout = cx
                .button_layout()
                .unwrap_or_else(gpui::WindowButtonLayout::linux_default);
            let available = |button| match button {
                Some(WindowButton::Minimize) if !controls.minimize || !window.is_minimizable() => {
                    None
                }
                Some(WindowButton::Maximize) if !controls.maximize || !window.is_resizable() => {
                    None
                }
                other => other,
            };
            Self {
                left: layout.left.map(available),
                right: layout.right.map(available),
                maximized,
                resize: !maximized && window.is_resizable(),
                controls,
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = cx;
            bare
        }
    }

    pub fn left_width(&self, scale: f32) -> f32 {
        if cfg!(target_os = "macos") {
            82. / scale
        } else {
            self.left.iter().flatten().count() as f32 * (KEY_SMALL + PAD)
        }
    }

    pub fn right_width(&self) -> f32 {
        self.right.iter().flatten().count() as f32 * (KEY_SMALL + PAD)
    }

    pub fn edges(&self) -> impl Iterator<Item = Div> {
        use CursorStyle::*;
        use ResizeEdge::*;
        [
            (Left, ResizeLeftRight),
            (Right, ResizeLeftRight),
            (Top, ResizeUpDown),
            (Bottom, ResizeUpDown),
            (TopLeft, ResizeUpLeftDownRight),
            (TopRight, ResizeUpRightDownLeft),
            (BottomLeft, ResizeUpRightDownLeft),
            (BottomRight, ResizeUpLeftDownRight),
        ]
        .into_iter()
        .take(if self.resize { 8 } else { 0 })
        .map(|(edge, cursor)| {
            let strip = div().absolute().occlude().cursor(cursor).on_mouse_down(
                MouseButton::Left,
                move |_, window, cx| {
                    cx.stop_propagation();
                    window.start_window_resize(edge);
                },
            );
            match edge {
                Left => strip.left_0().top_0().h_full().w(px(4.)),
                Right => strip.right_0().top_0().h_full().w(px(4.)),
                Top => strip.top_0().left_0().w_full().h(px(4.)),
                Bottom => strip.bottom_0().left_0().w_full().h(px(4.)),
                TopLeft => strip.top_0().left_0().size(px(8.)),
                TopRight => strip.top_0().right_0().size(px(8.)),
                BottomLeft => strip.bottom_0().left_0().size(px(8.)),
                BottomRight => strip.bottom_0().right_0().size(px(8.)),
            }
        })
    }
}

pub(crate) fn header(bar: Div) -> Div {
    bar.on_mouse_down(MouseButton::Left, |event, window, _| {
        if window.default_prevented() || window.is_fullscreen() {
            return;
        }
        if event.click_count == 2 {
            if cfg!(target_os = "macos") {
                window.titlebar_double_click();
            } else if window.window_controls().maximize {
                window.zoom_window();
            }
        } else {
            window.start_window_move();
        }
    })
    .on_mouse_down(MouseButton::Right, |event, window, _| {
        if cfg!(target_os = "linux")
            && window.window_controls().window_menu
            && !window.default_prevented()
        {
            window.show_window_menu(event.position);
        }
    })
}

impl Workbench {
    pub(crate) fn separate_frame(&self) -> bool {
        (self.frame.left_width(self.view.scale()) > 0.
            && (!self.wide_rail()
                || self.rail_width() < self.frame.left_width(self.view.scale()) + 106.)
            && cfg!(target_os = "linux"))
            || (self.frame.right_width() > 0.
                && self.work_width() - self.frame.right_width() < 264.)
    }

    pub(crate) fn frame_buttons(&self, left: bool, cx: &mut Context<Self>) -> Option<Div> {
        let frame = self.frame;
        let buttons = if left { frame.left } else { frame.right };
        let mut group = row().gap(units(PAD)).flex_none();
        if buttons.iter().all(Option::is_none) {
            return None;
        }
        for button in buttons.into_iter().flatten() {
            let action = match button {
                WindowButton::Minimize => Shortcut::Minimize,
                WindowButton::Maximize => Shortcut::Maximize,
                WindowButton::Close => Shortcut::CloseWindow,
            };
            let layer = if self.lost_card() {
                crate::commands::Layer::Lost
            } else {
                crate::commands::Layer::Workbench
            };
            group = group.child(self.bind_in(
                layer,
                Control::window_button(button, frame.maximized),
                Intent::Desktop(action),
                cx,
            ));
        }
        Some(group)
    }
}
