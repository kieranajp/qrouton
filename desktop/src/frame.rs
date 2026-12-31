use crate::{
    commands::{Intent, Layer, Shortcut},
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
        // A collapsed sidebar cannot hold keys on the left, and collapsing must not move its rows.
        (self.frame.left_width(self.view.scale()) > 0. && cfg!(target_os = "linux"))
            || (self.frame.right_width() > 0.
                && self.work_width() - self.frame.right_width() < 264.)
    }

    /// The window's own keys, on the layer that draws them. A copy under another is inert.
    pub(crate) fn frame_buttons(
        &self,
        layer: Layer,
        left: bool,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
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

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    // Catches window keys on the left pushing the sidebar down only while it is collapsed.
    #[gpui::test]
    fn window_keys_on_the_left_keep_their_own_bar_in_both_widths(cx: &mut gpui::TestAppContext) {
        let (bench, cx) = crate::assembly::tests::Bench::open(cx);
        bench.root.update(cx, |w, _| {
            w.frame.left[0] = Some(WindowButton::Close);
            assert!(w.wide_rail() && w.separate_frame());
            w.collapse_rail();
            assert!(w.separate_frame());
        });
    }

    // Catches the pane drawn under the window's own buttons, or an empty strip kept over it.
    #[gpui::test]
    fn the_dashboard_keeps_a_strip_only_for_window_buttons(cx: &mut gpui::TestAppContext) {
        let (bench, cx) = crate::assembly::tests::Bench::open(cx);
        bench.change(cx, |view| view.chrome.slug.clear());
        let key = cx.debug_bounds("refresh-dashboard").unwrap();
        assert!(key.top() < px(HEADER), "{key:?}");
        bench.root.update(cx, |w, _| {
            assert!(!w.dashboard_strip());
            w.frame.right[2] = Some(WindowButton::Close);
            assert!(w.dashboard_strip());
        });
    }
}
