use gpui::{Div, Role, Stateful, Svg, div, prelude::*, px, rgb, svg};

pub const TERMINAL: u32 = 0x181926;
pub const CHROME: u32 = 0x1e2030;
pub const PANEL: u32 = 0x24273a;
pub const HOVER: u32 = 0x2d3146;
pub const LINE: u32 = 0x363a4f;
pub const EDGE: u32 = 0x494d64;
pub const TEXT: u32 = 0xcad3f5;
pub const DIM: u32 = 0xa5adcb;
pub const BLUE: u32 = 0x8aadf4;
pub const RED: u32 = 0xed8796;
pub const GREEN: u32 = 0xa6da95;
pub const TEAL: u32 = 0x8bd5ca;
pub const GOLD: u32 = 0xeed49f;
pub const LAVENDER: u32 = 0xb7bdf8;
pub const PINK: u32 = 0xf5bde6;
pub const SKY: u32 = 0x91d7e3;
pub const PEACH: u32 = 0xf5a97f;
pub const MONO: &str = if cfg!(target_os = "macos") {
    "Menlo"
} else {
    "DejaVu Sans Mono"
};

pub fn row() -> Div {
    div().flex().items_center().gap(px(6.))
}
pub fn column() -> Div {
    div().flex().flex_col().min_w_0().min_h_0()
}
pub fn small() -> Div {
    div()
        .text_size(px(12.))
        .line_height(px(16.))
        .text_color(rgb(DIM))
}
pub fn control(
    id: impl Into<gpui::ElementId>,
    label: impl Into<gpui::SharedString>,
) -> Stateful<Div> {
    row()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .cursor_pointer()
        .flex_none()
        .h(px(28.))
        .px(px(8.))
        .rounded(px(6.))
        .justify_center()
        .whitespace_nowrap()
        .hover(|el| el.bg(rgb(HOVER)))
}
pub fn button(label: &'static str) -> Stateful<Div> {
    control(label, label).child(label)
}
pub fn header(focused: bool) -> Div {
    row()
        .flex_none()
        .h(px(40.))
        .bg(rgb(CHROME))
        .px(px(8.))
        .border_b_1()
        .border_color(rgb(LINE))
        .when(focused, |el| {
            el.child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(2.))
                    .bg(rgb(BLUE)),
            )
        })
}

pub enum Icon {
    Dashboard,
    Tree,
    Shell,
    Doc,
    Todo,
    Plus,
    Down,
    Right,
    Working,
    Done,
    Failed,
    Edit,
    Lock,
    Settings,
    Find,
    Split,
    Close,
    More,
}
pub fn icon(kind: Icon, color: u32) -> Svg {
    let path = match kind {
        Icon::Dashboard => {
            "M2.5 2.5h4.5v4.5H2.5zM9 2.5h4.5v4.5H9zM2.5 9h4.5v4.5H2.5zM9 9h4.5v4.5H9z"
        }
        Icon::Tree => "M2.5 1.5h6v5h-6zM5.5 6.5v7h4M5.5 9.5h4M9.5 8h4v3h-4zM9.5 12h4v3h-4z",
        Icon::Shell => "M3 4l4 4-4 4M9 12h4",
        Icon::Doc => "M3 2h6l4 4v8H3zM9 2v4h4",
        Icon::Todo => "M5 3H3v11h10V3h-2M5.5 2h5v3h-5zM6 8h4M6 11h4",
        Icon::Plus => "M8 3v10M3 8h10",
        Icon::Down => "M4 6l4 4 4-4",
        Icon::Right => "M6 4l4 4-4 4",
        Icon::Working => "M8 2a6 6 0 1 1-6 6",
        Icon::Done => "M3 8.5l3 3 7-7",
        Icon::Failed | Icon::Close => "M4.5 4.5l7 7M11.5 4.5l-7 7",
        Icon::Edit => "M2.5 13.5l.8-3.3 8-8 2.5 2.5-8 8zM10 3.5l2.5 2.5",
        Icon::Lock => "M4 7h8v6H4zM5.5 7V5a2.5 2.5 0 0 1 5 0v2",
        Icon::Settings => "M2 5h12M2 11h12M5 3v4M11 9v4",
        Icon::Find => "M10.5 10.5l3 3M11.5 7a4.5 4.5 0 1 1-9 0 4.5 4.5 0 0 1 9 0",
        Icon::Split => "M2 2.5h12v11H2zM8 2.5v11",
        Icon::More => "M3 8h.5M7.75 8h.5M12.5 8h.5",
    };
    svg().data(format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" width="16" height="16"><path d="{path}" fill="none" stroke="white" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/></svg>"#).as_bytes()).size(px(16.)).flex_none().text_color(rgb(color))
}
pub fn mark() -> Div {
    div()
        .size(px(16.))
        .flex_none()
        .child(
            div()
                .size(px(12.))
                .rounded(px(2.))
                .border(px(3.))
                .border_color(rgb(GOLD)),
        )
        .child(
            div()
                .absolute()
                .bottom_0()
                .right_0()
                .size(px(6.))
                .rounded(px(1.))
                .bg(rgb(PEACH)),
        )
}
pub fn sentence(text: &str) -> String {
    let mut letters = text.chars();
    let first = letters
        .next()
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_default();
    first + &letters.as_str().to_lowercase()
}

pub fn tag(text: &str) -> Div {
    let tone = match text.chars().next() {
        Some('R') => SKY,
        Some('P') => LAVENDER,
        Some('S') => PINK,
        Some('T') => PEACH,
        _ => GOLD,
    };
    div()
        .flex_none()
        .bg(rgb(tone))
        .text_color(rgb(TERMINAL))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_size(px(11.))
        .line_height(px(16.))
        .px(px(5.))
        .rounded(px(3.))
        .child(sentence(text))
}
