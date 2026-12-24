use gpui::{App, Div, FontFeatures, FontWeight, Svg, div, font, prelude::*, px, rgb, svg};
use std::{
    borrow::Cow,
    sync::{LazyLock, OnceLock},
};

pub const SHELL: u32 = 0x1f2029;
pub const CHROME: u32 = 0x181920;
pub const PANEL: u32 = 0x282a35;
pub const HOVER: u32 = 0x31333f;
pub const LINE: u32 = RAISED;
pub const EDGE: u32 = 0x454957;
pub const TEXT: u32 = 0xd9dae4;
pub const DIM: u32 = 0xa6a8b8;
pub const BLUE: u32 = 0x8aadf4;
pub const RED: u32 = 0xe08995;
pub const GREEN: u32 = 0xa0c795;
pub const TEAL: u32 = 0x8bd5ca;
pub const GOLD: u32 = 0xeed49f;
pub const LAVENDER: u32 = 0xb7bdf8;
pub const PINK: u32 = 0xf5bde6;
pub const SKY: u32 = 0x91d7e3;
pub const PEACH: u32 = 0xf5a97f;
const SYSTEM: &str = ".SystemUIFont";
static UI_FACE: OnceLock<&str> = OnceLock::new();
const HEADING: &str = "Space Grotesk";
const MONO: &str = "JetBrains Mono";
static HEADING_FACE: OnceLock<&str> = OnceLock::new();
static MONO_FACE: OnceLock<&str> = OnceLock::new();

pub fn install_fonts(cx: &App) {
    let system = cx.text_system();
    let install = |name, fallback, files| {
        if let Err(error) = system.add_fonts(files) {
            eprintln!("Could not load {name}, using {fallback}: {error}");
            return fallback;
        }
        let id = system.resolve_font(&font(name));
        if system
            .get_font_for_id(id)
            .is_some_and(|face| face.family == name)
        {
            name
        } else {
            eprintln!("Could not resolve {name}, using {fallback}");
            fallback
        }
    };
    let mac = cfg!(target_os = "macos");
    UI_FACE.get_or_init(|| {
        if mac {
            return SYSTEM;
        }
        // GPUI can map every weight of a missing or variable system face to regular.
        [SYSTEM, "Noto Sans", "DejaVu Sans"]
            .into_iter()
            .find(|&family| {
                let mut face = font(family);
                let normal = system.resolve_font(&face);
                face.weight = FontWeight::BOLD;
                system.resolve_font(&face) != normal
            })
            .unwrap_or(SYSTEM)
    });
    HEADING_FACE.get_or_init(|| {
        install(
            HEADING,
            if mac { ".SystemUIFont" } else { "Noto Sans" },
            vec![Cow::Borrowed(include_bytes!(
                "../assets/fonts/SpaceGrotesk-Bold.ttf"
            ))],
        )
    });
    MONO_FACE.get_or_init(|| {
        install(
            MONO,
            if mac { "Menlo" } else { "DejaVu Sans Mono" },
            vec![
                Cow::Borrowed(include_bytes!("../assets/fonts/JetBrainsMono-Regular.ttf")),
                Cow::Borrowed(include_bytes!("../assets/fonts/JetBrainsMono-Bold.ttf")),
            ],
        )
    });
}

pub fn interface(el: Div) -> Div {
    BODY.apply(el)
        .font_family(*UI_FACE.get().unwrap_or(&SYSTEM))
        .font_features(FIGURES.clone())
}
static FIGURES: LazyLock<FontFeatures> =
    LazyLock::new(|| FontFeatures(vec![("tnum".into(), 1)].into()));
static MACHINE: LazyLock<FontFeatures> = LazyLock::new(|| {
    FontFeatures(vec![("tnum".into(), 1), ("calt".into(), 0), ("liga".into(), 0)].into())
});
pub fn mono_font() -> gpui::Font {
    let mut face = font(*MONO_FACE.get().unwrap_or(&MONO));
    face.features = MACHINE.clone();
    face
}
pub fn mono(el: Div) -> Div {
    el.font_family(*MONO_FACE.get().unwrap_or(&MONO))
        .font_features(MACHINE.clone())
}

pub const TERMINAL_TEXT: u32 = 0xcad3f5;
pub const BRIGHT: u32 = 0xf3f1ea;
pub const QUIET: u32 = 0x9193a4;
pub const ON_KEY: u32 = 0xc9cad6;
pub const DANGER_ON_KEY: u32 = 0xf2b0b8;
pub const ON_BLUE: u32 = 0x1b2238;
pub const MENU: u32 = 0x3a3d4a;
pub const RAISED: u32 = 0x363945;
pub const KEY_GAP: f32 = 7.;
pub const DIALOG_PAD: f32 = 22.;
pub const DIALOG_TITLE: Metrics = Metrics(18., 24.);
pub const KEY_SMALL: f32 = 24.;
pub const KEY_LARGE: f32 = 32.;
pub const KEY_DEPTH: f32 = 3.;
pub const STRONG_DEPTH: f32 = 5.;
pub const RING: f32 = 2.;
pub const RING_OFFSET: f32 = RING + 2.;

#[derive(Clone, Copy)]
pub struct KeyStyle {
    pub face: u32,
    pub hover: u32,
    pub pressed: u32,
    pub edge: u32,
    pub label: u32,
    pub weight: FontWeight,
    pub depth: f32,
}
pub const STANDARD: KeyStyle = KeyStyle {
    face: EDGE,
    hover: 0x4f5363,
    pressed: 0x3d404d,
    edge: 0x30333f,
    label: 0xe3e3ea,
    weight: FontWeight::NORMAL,
    depth: KEY_DEPTH,
};
pub const STRONG: KeyStyle = KeyStyle {
    face: 0x505365,
    hover: 0x5b5f72,
    pressed: EDGE,
    edge: 0x363947,
    label: BRIGHT,
    weight: FontWeight::MEDIUM,
    depth: STRONG_DEPTH,
};
pub const PRIMARY: KeyStyle = KeyStyle {
    face: BLUE,
    hover: 0xa3c0f8,
    pressed: BLUE,
    edge: 0x56739f,
    label: ON_BLUE,
    weight: FontWeight::SEMIBOLD,
    depth: STRONG_DEPTH,
};
pub const SCRIM: u32 = 0x10111b75;
pub const ADDITION: u32 = 0x263936;
pub const DELETION: u32 = 0x3c2938;
pub const MATCH: u32 = 0x655341;
pub const CONTROL_HEIGHT: f32 = 28.;
pub const RADIUS: f32 = 3.;
pub const GAP: f32 = 6.;
pub const PAD: f32 = 8.;
pub const COMPACT: f32 = 4.;
pub const ICON_SIZE: f32 = 16.;
pub const ICON_SMALL: f32 = 12.;
pub const TILE: f32 = 30.;
pub const NAV_GAP: f32 = 9.;
pub const COUNT_GAP: f32 = 3.;
pub const HEADER: f32 = 50.;
pub const AGENT_MARGIN: f32 = 20.;
pub const GROUP_GAP: f32 = 22.;
pub const MAIN_GAP: f32 = 9.;
pub const TAB_HEIGHT: f32 = 38.;
pub const TAB_MIN: f32 = 95.;
pub const TAB_GAP: f32 = 2.;
pub const TAB_CAPTION_MAX: f32 = 144.;
pub const BADGE_PAD: f32 = 4.;
pub const BADGE_RADIUS: f32 = 1.;
pub const NAV_HEIGHT: f32 = 73.;
pub const RAIL_HEIGHT: f32 = 60.;
pub const SEARCH_PAD: f32 = 4.;

#[derive(Clone, Copy)]
pub struct Metrics(pub f32, pub f32);
impl Metrics {
    pub fn apply(self, el: Div) -> Div {
        el.text_size(px(self.0)).line_height(px(self.1))
    }
}
pub const BODY: Metrics = Metrics(13., 18.);
pub const CAPTION: Metrics = Metrics(12., 17.);
pub const SESSION: Metrics = Metrics(16., 20.);
pub const TITLE: Metrics = Metrics(27., 32.);
pub const SUMMARY: Metrics = Metrics(20., 27.);
pub const BRIEF: Metrics = Metrics(14., 21.);
pub const PROSE: Metrics = Metrics(15., 23.);
pub const SUBHEAD: Metrics = Metrics(17., 22.);
pub const CODE: Metrics = Metrics(12., 18.);
pub const TERMINAL: Metrics = Metrics(13., 22.);
pub const LABEL: Metrics = Metrics(11.5, 17.);
pub const SIDEBAR: Metrics = Metrics(11., 17.);
pub const SEARCH: Metrics = Metrics(15., 22.);
pub const BADGE: Metrics = Metrics(10., 15.);

pub fn row() -> Div {
    div().flex().items_center().gap(px(GAP))
}
pub fn column() -> Div {
    div().flex().flex_col().min_w_0().min_h_0()
}
pub fn small() -> Div {
    CAPTION.apply(div()).text_color(rgb(DIM))
}
pub fn heading(metrics: Metrics) -> Div {
    heading_text(metrics.apply(div()))
}
pub fn heading_text(el: Div) -> Div {
    el.font_family(*HEADING_FACE.get().unwrap_or(&HEADING))
        .font_weight(FontWeight::BOLD)
        .text_color(rgb(BRIGHT))
}
pub fn title() -> Div {
    heading(TITLE)
}
pub fn tab_header() -> Div {
    row()
        .flex_none()
        .h(px(TAB_HEIGHT))
        .bg(rgb(0x121318))
        .child(
            div()
                .absolute()
                .inset_0()
                .bg(gpui::pattern_slash(rgb(0x1c1d25), 1.5, 5.)),
        )
        .pr(px(PAD))
}

#[derive(Clone, Copy)]
pub enum Icon {
    Dashboard,
    Tree,
    Shell,
    Doc,
    Todo,
    Plus,
    Down,
    Previous,
    Next,
    Right,
    Working,
    Done,
    Failed,
    Alert,
    Edit,
    Lock,
    Settings,
    Menu,
    Switch,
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
        Icon::Previous => "M8 13V3M3.5 7.5 8 3l4.5 4.5",
        Icon::Next => "M8 3v10M3.5 8.5 8 13l4.5-4.5",
        Icon::Down => "M4 6l4 4 4-4",
        Icon::Right => "M6 4l4 4-4 4",
        Icon::Working => "M8 2a6 6 0 1 1-6 6",
        Icon::Done => "M3 8.5l3 3 7-7",
        Icon::Alert => "M8 2.5a5.5 5.5 0 1 0 0 11 5.5 5.5 0 0 0 0-11M8 5.2v3.4M8 10.8v.1",
        Icon::Failed | Icon::Close => "M4.5 4.5l7 7M11.5 4.5l-7 7",
        Icon::Edit => "M2.5 13.5l.8-3.3 8-8 2.5 2.5-8 8zM10 3.5l2.5 2.5",
        Icon::Lock => "M4 7h8v6H4zM5.5 7V5a2.5 2.5 0 0 1 5 0v2",
        Icon::Menu => "M3 4h10M3 8h10M3 12h10",
        Icon::Switch => "M2 5h11l-3-3M14 11H3l3 3",
        Icon::Settings => "M2 5h12M2 11h12M5 3v4M11 9v4",
        Icon::Find => "M10.5 10.5l3 3M11.5 7a4.5 4.5 0 1 1-9 0 4.5 4.5 0 0 1 9 0",
        Icon::Split => "M2 2.5h12v11H2zM8 2.5v11",
        Icon::More => "M3 8h.5M7.75 8h.5M12.5 8h.5",
    };
    svg().data(format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" width="16" height="16"><path d="{path}" fill="none" stroke="white" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round"/></svg>"#).as_bytes()).size(px(ICON_SIZE)).flex_none().text_color(rgb(color))
}
pub fn mark() -> Div {
    div().size(px(ICON_SIZE)).flex_none()
        .child(svg().data(br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" width="16" height="16"><path d="M1.8 0H10.2A1.8 1.8 0 0 1 12 1.8V9H9V3H3V9H9V12H1.8A1.8 1.8 0 0 1 0 10.2V1.8A1.8 1.8 0 0 1 1.8 0Z" fill="white"/></svg>"#).size_full().text_color(rgb(GOLD)))
        .child(div().absolute().bottom_0().right_0().size(px(6.)).rounded(px(1.)).bg(rgb(PEACH)))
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
    BADGE
        .apply(mono(div()))
        .flex_none()
        .bg(rgb(tone))
        .text_color(rgb(CHROME))
        .font_weight(FontWeight::BOLD)
        .px(px(BADGE_PAD))
        .rounded(px(BADGE_RADIUS))
        .child(text.to_uppercase())
}
