use gpui::{App, Div, FontFeatures, FontWeight, Svg, div, font, prelude::*, rgb, svg};
use std::{
    borrow::Cow,
    io::{self, Write},
    sync::{LazyLock, OnceLock},
};

pub const WELL_DEEP: u32 = 0x0f111b;
pub const STRIP: u32 = 0x11131d;
pub const CHROME: u32 = 0x161925;
pub const RAIL: u32 = 0x1d2031;
pub const WELL: u32 = 0x181b28;
pub const WELL_SHADE: u32 = STRIP;
pub const SHELL: u32 = 0x1d202f;
pub const FOOTER: u32 = 0x1e2131;
pub const PANEL: u32 = 0x26293c;
pub const HOVER: u32 = 0x2f3247;
pub const RAISED: u32 = 0x34384d;
pub const MENU_HOVER: u32 = 0x4e536a;
pub const MENU_CURRENT: u32 = 0x444960;
pub const MENU_ROW: f32 = 30.;
pub const MENU_INSET: f32 = 9.;
pub const MARK_COLUMN: f32 = 31.;
pub const MENU: u32 = 0x383c52;
pub const SWITCH_WELL: u32 = 0x131521;
pub const SWITCH_FACE: u32 = 0x484c64;
pub const DIALOG_EDGE: u32 = SWITCH_FACE;
pub const DIALOG_DEPTH: f32 = 6.;
/// White over the surface beneath: a flat row, a row in a dashboard block, an answer.
pub const TINT: u32 = 0xffffff0d;
pub const BLOCK_TINT: u32 = 0xffffff0a;
pub const ANSWER_TINT: u32 = 0xffffff08;
pub const MENU_EDGE: u32 = 0x24273a;
pub const LINE: u32 = RAISED;
pub const EDGE: u32 = 0x44485f;
pub const TAB: u32 = 0x191c29;
pub const TAB_HOVER: u32 = 0x202334;
pub const TAB_PRESSED: u32 = 0x141722;
pub const SESSION_SELECTED: u32 = 0x272a3d;
pub const CRUMB_EDGE: u32 = 0x232638;
pub const BRIGHT: u32 = 0xedf0fe;
pub const TEXT: u32 = 0xd3d9f7;
pub const ON_KEY: u32 = 0xc2c9ea;
pub const SESSION_DOC: u32 = 0xcfa9e0;
pub const WORKING: u32 = 0x8fcdd0;
pub const CRUMB_INKS: [u32; 8] = [
    PEACH, 0xcdd78a, 0x86c98f, 0x84d6cf, 0x7dbfe6, 0xb3b0f5, 0xd79be0, 0xf5b0cb,
];
/// Colours for code. None is red or green, which would look like a result.
pub const CODE_COMMENT: u32 = QUIET;
pub const CODE_COMMENT_SELECTED: u32 = ON_KEY;
pub const CODE_KEYWORD: u32 = CRUMB_INKS[5];
pub const CODE_STRING: u32 = CRUMB_INKS[1];
pub const CODE_CONSTANT: u32 = CRUMB_INKS[0];
pub const CODE_TYPE: u32 = CRUMB_INKS[3];
pub const DIM: u32 = 0xa1a8c5;
pub const QUIET: u32 = 0x8d93af;
pub const MARK: u32 = 0x7b819b;
pub const LIST_SQUARE: u32 = 0x60657e;
pub const SOFT: u32 = 0xafb5d4;
pub const BLUE: u32 = 0x8aadf4;
pub const ACCENT_TEXT: u32 = 0xa9c3f7;
pub const ON_BLUE: u32 = 0x1b2238;
pub const MATCH: u32 = 0x3b4c74;
pub const POINTED: u32 = 0x4b4534;
pub const WAITING_HOVER: u32 = 0x575039;
pub const BLOCK_HOVER: u32 = 0x3c4056;
pub const SELECTION: u32 = 0x3a4460;
pub const RED: u32 = 0xe08995;
pub const DANGER_ON_KEY: u32 = 0xf2b0b8;
pub const GREEN: u32 = 0xa0c795;
pub const READING: u32 = 0x8fc4d6;
pub const TEAL: u32 = 0x8fc4bc;
pub const GOLD: u32 = 0xeed49f;
pub const LAVENDER: u32 = 0xb7bdf8;
pub const PINK: u32 = 0xd8b1cf;
pub const PEACH: u32 = 0xf5a97f;
pub const RESEARCH: u32 = 0x92c1cd;
pub const PLAN: u32 = 0xadb4e2;
pub const TODO: u32 = 0xe6b08c;
pub const GALLERY: u32 = 0xc8cf9a;
pub const ON_TAG: u32 = 0x171926;
const SYSTEM: &str = ".SystemUIFont";
static UI_FACE: OnceLock<&str> = OnceLock::new();
const HEADING: &str = "Space Grotesk";
const TIGHT: &str = "Qrouton Grotesk";
const MONO: &str = "JetBrains Mono";
static HEADING_FACE: OnceLock<&str> = OnceLock::new();
static TIGHT_FACE: OnceLock<&str> = OnceLock::new();
static MONO_FACE: OnceLock<&str> = OnceLock::new();

pub fn install_fonts(cx: &App) {
    let system = cx.text_system();
    let [ui, heading, mono] = load_fonts(system);
    let tight = install(
        system,
        TIGHT,
        heading,
        None,
        &[(
            FontWeight::BOLD,
            gpui::FontStyle::Normal,
            include_bytes!("../assets/fonts/QroutonGrotesk-Bold.ttf"),
        )],
    );
    UI_FACE.get_or_init(|| ui);
    HEADING_FACE.get_or_init(|| heading);
    TIGHT_FACE.get_or_init(|| tight);
    MONO_FACE.get_or_init(|| mono);
}

/// Adds one bundled family, and names the family to use for it.
fn install(
    system: &gpui::TextSystem,
    name: &'static str,
    fallback: &'static str,
    preferred: Option<&'static str>,
    faces: &[(FontWeight, gpui::FontStyle, &'static [u8])],
) -> &'static str {
    let resolves = |name: &'static str| {
        // Resolving a missing family panics when no usual system font is there either.
        if cfg!(target_os = "linux") && !system.all_font_names().iter().any(|n| n == name) {
            return false;
        }
        let mut ids = Vec::new();
        for &(weight, style, _) in faces {
            let mut face = font(name);
            face.weight = weight;
            face.style = style;
            let id = system.resolve_font(&face);
            if ids.contains(&id) || system.get_font_for_id(id).is_none_or(|f| f.family != name) {
                return false;
            }
            ids.push(id);
        }
        true
    };
    let files = faces
        .iter()
        .map(|(_, _, file)| Cow::Borrowed(*file))
        .collect();
    if let Err(error) = system.add_fonts(files) {
        let _ = writeln!(
            io::stderr(),
            "Couldn’t load {name}, using {fallback}: {error}"
        );
        return fallback;
    }
    if let Some(preferred) = preferred.filter(|name| resolves(name)) {
        return preferred;
    }
    if !resolves(name) {
        let _ = writeln!(io::stderr(), "Couldn’t resolve {name}, using {fallback}");
        return fallback;
    }
    name
}

/// Adds the bundled fonts, and names the interface, heading and mono families to use.
fn load_fonts(system: &gpui::TextSystem) -> [&'static str; 3] {
    use gpui::FontStyle::Normal;
    let ui = {
        #[cfg(target_os = "linux")]
        {
            install(
                system,
                "Inter",
                "Inter",
                Some("Adwaita Sans"),
                &[
                    (
                        FontWeight::NORMAL,
                        Normal,
                        include_bytes!("../assets/fonts/Inter-Regular.ttf"),
                    ),
                    (
                        FontWeight::MEDIUM,
                        Normal,
                        include_bytes!("../assets/fonts/Inter-Medium.ttf"),
                    ),
                    (
                        FontWeight::SEMIBOLD,
                        Normal,
                        include_bytes!("../assets/fonts/Inter-SemiBold.ttf"),
                    ),
                    (
                        FontWeight::NORMAL,
                        gpui::FontStyle::Italic,
                        include_bytes!("../assets/fonts/Inter-Italic.ttf"),
                    ),
                    (
                        FontWeight::SEMIBOLD,
                        gpui::FontStyle::Italic,
                        include_bytes!("../assets/fonts/Inter-SemiBoldItalic.ttf"),
                    ),
                ],
            )
        }
        #[cfg(not(target_os = "linux"))]
        {
            SYSTEM
        }
    };
    let heading = install(
        system,
        HEADING,
        ui,
        None,
        &[
            (
                FontWeight::MEDIUM,
                Normal,
                include_bytes!("../assets/fonts/SpaceGrotesk-Medium.ttf"),
            ),
            (
                FontWeight::SEMIBOLD,
                Normal,
                include_bytes!("../assets/fonts/SpaceGrotesk-SemiBold.ttf"),
            ),
            (
                FontWeight::BOLD,
                Normal,
                include_bytes!("../assets/fonts/SpaceGrotesk-Bold.ttf"),
            ),
        ],
    );
    let mono = install(
        system,
        MONO,
        if cfg!(target_os = "macos") {
            "Menlo"
        } else {
            ui
        },
        None,
        &[
            (
                FontWeight::NORMAL,
                Normal,
                include_bytes!("../assets/fonts/JetBrainsMono-Regular.ttf"),
            ),
            (
                FontWeight::MEDIUM,
                Normal,
                include_bytes!("../assets/fonts/JetBrainsMono-Medium.ttf"),
            ),
            (
                FontWeight::SEMIBOLD,
                Normal,
                include_bytes!("../assets/fonts/JetBrainsMono-SemiBold.ttf"),
            ),
            (
                FontWeight::BOLD,
                Normal,
                include_bytes!("../assets/fonts/JetBrainsMono-Bold.ttf"),
            ),
        ],
    );
    [ui, heading, mono]
}

pub fn interface_font() -> gpui::Font {
    font(*UI_FACE.get().unwrap_or(&SYSTEM))
}
/// The interface font with figures of one width, as `interface` sets it.
pub fn text_font() -> gpui::Font {
    let mut face = interface_font();
    face.features = FIGURES.clone();
    face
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
pub fn heading_font() -> gpui::Font {
    let mut face = font(*HEADING_FACE.get().unwrap_or(&HEADING));
    face.weight = FontWeight::BOLD;
    face.features = FIGURES.clone();
    face
}
pub fn mono_font() -> gpui::Font {
    let mut face = font(*MONO_FACE.get().unwrap_or(&MONO));
    face.features = MACHINE.clone();
    face
}
pub fn mono(el: Div) -> Div {
    el.font_family(*MONO_FACE.get().unwrap_or(&MONO))
        .font_features(MACHINE.clone())
}

const BASE_REM: f32 = 16.;

pub fn units(value: f32) -> gpui::Rems {
    gpui::rems(value / BASE_REM)
}

pub fn pixels(window: &gpui::Window, value: f32) -> gpui::Pixels {
    units(value).to_pixels(window.rem_size())
}

pub fn scale(window: &gpui::Window) -> f32 {
    window.rem_size() / gpui::px(BASE_REM)
}

pub fn set_scale(window: &mut gpui::Window, scale: f32) {
    window.set_rem_size(gpui::px(BASE_REM * scale));
}

pub const MARKER_HEIGHT: f32 = 30.;
pub const KEY_GAP: f32 = 7.;
pub const DIALOG_PAD: f32 = 22.;
pub const DIALOG_TITLE: Metrics = Metrics(18., 24.);
pub const KEY_SMALL: f32 = 24.;
pub const KEY_FORM: f32 = 30.;
pub const KEY_LARGE: f32 = 32.;
pub const KEY_DEPTH: f32 = 3.;
pub const STRONG_DEPTH: f32 = 5.;
pub const SELECTED_MARGIN: f32 = 7.;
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
    hover: 0x4e526a,
    pressed: 0x3b3f55,
    edge: 0x2e3246,
    label: 0xdee3f9,
    weight: FontWeight::NORMAL,
    depth: KEY_DEPTH,
};
pub const SELECTED: KeyStyle = KeyStyle {
    weight: STANDARD.weight,
    depth: STANDARD.depth,
    ..PRIMARY
};
pub const CURRENT: KeyStyle = KeyStyle {
    face: STANDARD.hover,
    hover: STRONG.hover,
    edge: BLUE,
    depth: STRONG_DEPTH,
    ..STANDARD
};
pub const DANGER: KeyStyle = KeyStyle {
    label: DANGER_ON_KEY,
    ..STANDARD
};
pub const STRONG: KeyStyle = KeyStyle {
    face: 0x4e536a,
    hover: 0x5a5f77,
    pressed: EDGE,
    edge: RAISED,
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
pub const PANEL_DEPTH: f32 = 6.;
pub const DIALOG_RADIUS: f32 = 10.;
pub const SCRIM: u32 = 0x0c0d1280;
pub const CONTROL_HEIGHT: f32 = 28.;
/// The target around a to-do’s box.
pub const TASK_BOX: f32 = 28.;
pub const RADIUS: f32 = 3.;
pub const DISABLED: f32 = 0.40;
pub const GAP: f32 = 6.;
pub const PAD: f32 = 8.;
pub const COMPACT: f32 = 4.;
pub const ICON_SIZE: f32 = 16.;
pub const ICON_SMALL: f32 = 12.;
/// Between the edge of a collapsed sidebar and its keys.
pub const SIDE: f32 = 9.;
pub const TILE: f32 = 30.;
pub const NAV_GAP: f32 = 10.;
pub const COUNT_GAP: f32 = 3.;
pub const HEADER: f32 = 50.;
pub const AGENT_MARGIN: f32 = 20.;
pub const MAIN_GAP: f32 = 9.;
pub const TAB_HEIGHT: f32 = 38.;

pub const TAB_INSET: f32 = 8.;
pub const TAB_CONTROL_GAP: f32 = 10.;
pub const TAB_GAP: f32 = 2.;
pub const TAB_PAD: f32 = 11.;
pub const TAB_CLOSE: f32 = 17.;
pub const TAB_CLOSE_GAP: f32 = 4.;
pub const TAB_CAPTION_MAX: f32 = 147.;

pub const BADGE_RADIUS: f32 = 1.;
pub const ROW_NAME: Metrics = Metrics(14., 19.);
pub const ROW_DETAIL: Metrics = Metrics(11.5, 16.);
pub const ROW_GAP: f32 = 2.;
pub const IDLE_HEIGHT: f32 = 8. + ROW_NAME.1 + 2. + ROW_DETAIL.1 + 9.;
pub const NAV_HEIGHT: f32 = IDLE_HEIGHT + 1. + ROW_DETAIL.1;
pub const READER_HEADER: f32 = 62.;
pub const READING_MARGIN: f32 = 44.;
pub const SEARCH_HEIGHT: f32 = 34.;

#[derive(Clone, Copy)]
pub struct Metrics(pub f32, pub f32);
impl Metrics {
    pub fn apply(self, el: Div) -> Div {
        el.text_size(units(self.0)).line_height(units(self.1))
    }
}
pub const BODY: Metrics = Metrics(13., 18.);
pub const CAPTION: Metrics = Metrics(12., 17.);
pub const SESSION: Metrics = Metrics(16., 20.);
pub const TASK_GROUP: Metrics = Metrics(17., 22.);
pub const TITLE: Metrics = Metrics(27., 32.);
pub const SUMMARY: Metrics = Metrics(21., 28.);
pub const BRIEF: Metrics = PROSE;
pub const READER_TITLE: Metrics = Metrics(27., 33.);
pub const READER_SECTION: Metrics = Metrics(19., 25.);
pub const SUBSECTION_BEFORE: f32 = 26.;
pub const SUBSECTION_AFTER: f32 = 8.;
pub const READER_SUBHEADING: Metrics = Metrics(15., 23.);
pub const READER_NUMBER: Metrics = Metrics(11., PROSE.1);
pub const PROSE: Metrics = Metrics(15., 23.);
pub const CODE: Metrics = Metrics(12., 18.);
pub const DIFF: Metrics = Metrics(12., 23.);
pub const CODE_BLOCK: Metrics = Metrics(12., 20.);
pub const SOURCE: Metrics = Metrics(13., 22.);
pub const TERMINAL: Metrics = Metrics(13., 18.);
pub const LABEL: Metrics = Metrics(11.5, 17.);
pub const SIDEBAR: Metrics = Metrics(11., 17.);
pub const SEARCH: Metrics = BODY;
pub const BADGE: Metrics = Metrics(10., 15.);

pub fn row() -> Div {
    div().flex().items_center().gap(units(GAP))
}
pub fn column() -> Div {
    div().flex().flex_col().min_w_0().min_h_0()
}
pub fn small() -> Div {
    CAPTION.apply(div()).text_color(rgb(DIM))
}
pub fn secondary() -> Div {
    BODY.apply(div()).text_color(rgb(DIM))
}
pub fn menu_caption() -> Div {
    CAPTION.apply(div()).text_color(rgb(ON_KEY))
}
pub fn heading(metrics: Metrics) -> Div {
    heading_text(metrics.apply(div()))
}
pub(crate) fn key_text(el: Div, strong: bool, small: bool) -> Div {
    let (size, weight) = if strong {
        (14., FontWeight::BOLD)
    } else {
        (if small { 13. } else { 13.5 }, FontWeight::SEMIBOLD)
    };
    Metrics(size, 18.)
        .apply(el)
        .font_family(*HEADING_FACE.get().unwrap_or(&HEADING))
        .font_weight(weight)
}
pub fn heading_text(el: Div) -> Div {
    el.font_family(*HEADING_FACE.get().unwrap_or(&HEADING))
        .font_weight(FontWeight::BOLD)
        .text_color(rgb(BRIGHT))
}
/// Sets a bold heading with its letters 2.5 percent closer.
pub fn tight(el: Div) -> Div {
    el.font_family(*TIGHT_FACE.get().unwrap_or(&TIGHT))
}
pub fn title() -> Div {
    heading(TITLE)
}
pub fn tab_header() -> Div {
    row()
        .flex_none()
        .h(units(TAB_HEIGHT + TAB_INSET))
        .pt(units(TAB_INSET))
        .bg(rgb(STRIP))
        .overflow_hidden()
        .child(
            gpui::canvas(
                |_, _, _| (),
                |bounds, _, window, _| {
                    let mut hatch = gpui::PathBuilder::stroke(pixels(window, 1.5));
                    let step = pixels(window, 5. * std::f32::consts::SQRT_2);
                    let mut x = bounds.left() - bounds.size.height;
                    while x < bounds.right() {
                        hatch.move_to(gpui::point(x, bounds.top()));
                        hatch.line_to(gpui::point(x + bounds.size.height, bounds.bottom()));
                        x += step;
                    }
                    if let Ok(path) = hatch.build() {
                        window.paint_path(path, rgb(0x1a1d2b));
                    }
                },
            )
            .absolute()
            .inset_0()
            .size_full(),
        )
        .pr(units(PAD))
}

#[derive(Clone, Copy, PartialEq)]
pub enum Icon {
    PullOpen,
    PullDraft,
    PullMerged,
    PullClosed,
    Profile,
    Stop,
    Bin,
    Folder,
    Copy,
    Dashboard,
    Note,
    Changes,
    Gallery,
    Slides,
    Box,
    CommandDone,
    CommandFailed,
    CommandWaiting,
    CommandStopped,
    Tree,
    Shell,
    Doc,
    Todo,
    Plus,
    Up,
    Upgrade,
    Down,
    Next,
    Left,
    Right,
    Working,
    Done,
    Failed,
    Alert,
    Warning,
    Edit,
    Lock,
    Settings,
    Play,
    Link,
    External,
    Star,
    Menu,
    Switch,
    Refresh,
    Restart,
    Agent,
    Find,
    Split,
    Minimize,
    Maximize,
    Restore,
    Close,
    More,
    Machine,
    Computer,
}
pub fn icon(kind: Icon, color: u32) -> Svg {
    icon_line(kind, color, 1.35)
}
pub fn icon_line(kind: Icon, color: u32, line: f32) -> Svg {
    let path = match kind {
        Icon::PullOpen => {
            "M4 5.5v5M4 2.5a1.5 1.5 0 100 3 1.5 1.5 0 000-3zM4 10.5a1.5 1.5 0 100 3 1.5 1.5 0 000-3zM12 10.5a1.5 1.5 0 100 3 1.5 1.5 0 000-3zM12 10.5V6a2 2 0 00-2-2H8M9.7 2.3L8 4l1.7 1.7"
        }
        Icon::PullDraft => {
            "M4 5.5v5M4 2.5a1.5 1.5 0 100 3 1.5 1.5 0 000-3zM4 10.5a1.5 1.5 0 100 3 1.5 1.5 0 000-3zM12 10.5a1.5 1.5 0 100 3 1.5 1.5 0 000-3zM12 10.5V8M12 6V4.5"
        }
        Icon::PullMerged => {
            "M4 5.5v5M4 2.5a1.5 1.5 0 100 3 1.5 1.5 0 000-3zM4 10.5a1.5 1.5 0 100 3 1.5 1.5 0 000-3zM12 6.5a1.5 1.5 0 100 3 1.5 1.5 0 000-3zM4 5.5C4 7.2 5.8 8 7.5 8h3"
        }
        Icon::PullClosed => {
            "M4 5.5v5M4 2.5a1.5 1.5 0 100 3 1.5 1.5 0 000-3zM4 10.5a1.5 1.5 0 100 3 1.5 1.5 0 000-3zM12 10.5a1.5 1.5 0 100 3 1.5 1.5 0 000-3zM12 10.5V7.5M10.5 2.5l3 3M13.5 2.5l-3 3"
        }
        Icon::Profile => {
            "M8 8a2.7 2.7 0 100-5.4A2.7 2.7 0 008 8zM3 13.6c.5-2.4 2.4-3.6 5-3.6s4.5 1.2 5 3.6"
        }
        Icon::Stop => "M4 4h8v8H4z",
        Icon::Bin => "M3 4.5h10M6 4.5V3h4v1.5M4.5 4.5l.6 8.5h5.8l.6-8.5",
        Icon::Folder => "M2 4h4l1.5 2H14v7H2z",
        Icon::Dashboard => {
            "M2.5 2.5h4.5v4.5H2.5zM9 2.5h4.5v4.5H9zM2.5 9h4.5v4.5H2.5zM9 9h4.5v4.5H9z"
        }
        Icon::Note => "M3 2.5h10.5V10L10 13.5H3zM10 13.5V10h3.5M5.5 5.5H11M5.5 8h3",
        Icon::Changes => "M3 2h6l4 4v8H3zM8 5.5V9M6.3 7.2h3.4M6.3 11.5h3.4",
        Icon::Gallery => "M2.5 3h11v10h-11zM2.5 11 6 7.5 8.5 10 10.5 8l3 3M10.2 5.8v.1",
        Icon::Slides => "M2 3h12v8H2zM8 11v3M5.5 14h5",
        Icon::Box => "M2.5 2.5h11v11h-11z",
        Icon::CommandDone => "M2.5 2.5h11v11h-11zM5.3 8.2l1.9 1.9 3.5-4",
        Icon::CommandFailed => "M2.5 2.5h11v11h-11zM6 6l4 4M10 6l-4 4",
        Icon::CommandWaiting => "M2.5 2.5h11v11h-11zM8 5.3v3.2M8 10.6v.1",
        Icon::CommandStopped => "M2.5 2.5h11v11h-11zM5.8 8h4.4",
        Icon::Tree => "M2.5 1.5h6v5h-6zM5.5 6.5v7h4M5.5 9.5h4M9.5 8h4v3h-4zM9.5 12h4v3h-4z",
        Icon::Shell => "M3 4l4 4-4 4M9 12h4",
        Icon::Doc => "M3 2h6l4 4v8H3zM9 2v4h4",
        Icon::Todo => "M3 3h10v11H3zM6 1.5h4V4H6zM5.5 8h5M5.5 11h5",
        Icon::Plus => "M8 3v10M3 8h10",
        Icon::Next => "M8 3v10M3.5 8.5 8 13l4.5-4.5",
        Icon::Up => "M4 10l4-4 4 4",
        Icon::Upgrade => "M8 13V3.5M4 7.5l4-4 4 4",
        Icon::Down => "M4 6l4 4 4-4",
        Icon::Left => "M10 4l-4 4 4 4",
        Icon::Right => "M6 4l4 4-4 4",
        Icon::Working => "M8 2a6 6 0 1 1-6 6",
        Icon::Done => "M3 8.5l3 3 7-7",
        Icon::Warning => "M8 2.3l6 10.9H2zM8 6.5v3M8 11.3v.1",
        Icon::Alert => "M8 2.5a5.5 5.5 0 1 0 0 11 5.5 5.5 0 0 0 0-11M8 5.2v3.4M8 10.8v.1",
        Icon::Minimize => "M4 11h8",
        Icon::Maximize => "M4 4h8v8H4Z",
        Icon::Restore => "M4 6h6v6H4ZM6 4h6v6",
        Icon::Failed | Icon::Close => "M4.5 4.5l7 7M11.5 4.5l-7 7",
        Icon::Edit => "M3 13l.7-3L10.8 2.9a1.1 1.1 0 011.6 0l.7.7a1.1 1.1 0 010 1.6L6 12.3 3 13z",
        Icon::Lock => "M4 7.2h8v6H4zM5.6 7.2V5a2.4 2.4 0 014.8 0v2.2",
        Icon::Menu => "M3 4.5h10M3 8h10M3 11.5h10",
        Icon::Switch => "M3 5.5h10L10.5 3M13 10.5H3L5.5 13",
        Icon::Play => "M5 3l7 5-7 5z",
        Icon::Link => {
            "M6.5 9.5l3-3M7 4.5l1.3-1.3a2.7 2.7 0 013.9 3.9L10.8 8.4M9 11.5l-1.3 1.3a2.7 2.7 0 01-3.9-3.9L5.2 7.6"
        }
        Icon::External => "M6 3H3v10h10v-3M9 2.5h4.5V7M13.5 2.5 7.5 8.5",
        Icon::Star => "M8 2l1.8 3.8 4.2.5-3.1 2.9.8 4.1L8 11.3l-3.7 2 .8-4.1L2 6.3l4.2-.5z",
        Icon::Settings => "M2 5h12M2 11h12M5 3v4M11 9v4",
        Icon::Copy => "M5.5 5.5h8v8h-8zM3 10.5h-.5v-8h8V3",
        Icon::Refresh => "M13 8a5 5 0 11-1.6-3.7M13 2.5V5h-2.6",
        Icon::Restart => "M12.9 9.5A5.2 5.2 0 1 1 11.7 4.3L13.5 6M13.5 2.5V6H10",
        Icon::Agent => "M8 2.5v2M3.5 4.5h9v8h-9zM6.2 7.5v1.5M9.8 7.5v1.5",
        Icon::Find => "M7 2.5a4.5 4.5 0 100 9 4.5 4.5 0 000-9zM10.3 10.3L14 14",
        Icon::Split => "M2 2.5h12v11H2zM8 2.5v11",
        Icon::More => "M3 8h.5M7.75 8h.5M12.5 8h.5",
        Icon::Computer => "M3.5 3.5h9v6.5h-9zM1.5 12.5h13",
        Icon::Machine => "M2.5 3h11v4h-11zM2.5 9h11v4h-11zM5 5h.1M5 11h.1",
    };
    svg().data(format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" width="16" height="16"><path d="{path}" fill="none" stroke="white" stroke-width="{line}" stroke-linecap="round" stroke-linejoin="round"/></svg>"#).as_bytes()).size(units(ICON_SIZE)).flex_none().text_color(rgb(color))
}
pub fn mark() -> Div {
    mark_at(ICON_SIZE)
}

pub fn mark_at(size: f32) -> Div {
    div().size(units(size)).flex_none()
        .child(svg().data(br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" width="16" height="16"><path d="M1.8 0H10.2A1.8 1.8 0 0 1 12 1.8V9H9V3H3V9H9V12H1.8A1.8 1.8 0 0 1 0 10.2V1.8A1.8 1.8 0 0 1 1.8 0Z" fill="white"/></svg>"#).size_full().text_color(rgb(GOLD)))
        .child(div().absolute().bottom_0().right_0().size(units(6. * size / ICON_SIZE)).rounded(units(1.)).bg(rgb(PEACH)))
}
pub fn sentence(text: &str) -> String {
    let mut letters = text.chars();
    let first = letters
        .next()
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_default();
    first + &letters.as_str().to_lowercase()
}

pub const DOCUMENT_TYPES: [(&str, &str, char, u32); 8] = [
    ("research", "Research", 'R', RESEARCH),
    ("spec", "Specs", 'S', PINK),
    ("plan", "Plans", 'P', PLAN),
    ("explainer", "Explainers", 'E', 0xdc9f9a),
    ("audit", "Audits", 'A', 0xd3a6b4),
    ("todo", "To-dos", 'T', TODO),
    ("slides", "Slides", 'S', DIM),
    ("note", "Notes", 'N', 0xd9c2c0),
];

pub fn document_type(kind: &str, badge: &str) -> usize {
    let code = badge.chars().next().map(|c| c.to_ascii_uppercase());
    DOCUMENT_TYPES
        .iter()
        .position(|(_, _, letter, _)| {
            Some(*letter) == code
                && badge.len() > 1
                && badge[1..].bytes().all(|b| b.is_ascii_digit())
        })
        .or_else(|| {
            DOCUMENT_TYPES
                .iter()
                .position(|(name, _, _, _)| kind.eq_ignore_ascii_case(name))
        })
        .unwrap_or(DOCUMENT_TYPES.len() - 1)
}

pub fn tag(text: &str) -> Div {
    let tone = DOCUMENT_TYPES[document_type("", text)].3;
    BADGE
        .apply(mono(div()))
        .flex_none()
        .bg(rgb(tone))
        .text_color(rgb(ON_TAG))
        .font_weight(FontWeight::BOLD)
        .px(units(5.))
        .pb(units(2.))
        .rounded(units(BADGE_RADIUS))
        .child(
            div()
                .absolute()
                .bottom_0()
                .left_0()
                .right_0()
                .h(units(2.))
                .bg(gpui::black().opacity(0.24)),
        )
        .child(text.to_uppercase())
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use gpui::{AppContext, HeadlessAppContext, px, size};
    use gpui_renderer_wgpu::CosmicTextSystem;
    use std::sync::Arc;

    // Catches the font falling back, or being rebuilt with the wrong step.
    #[test]
    fn tight_headings_match_the_boards_and_keep_figures_aligned() {
        let mut cx = HeadlessAppContext::new(crate::captures::TEXT.clone());
        cx.update(|cx| install_fonts(cx));
        let window = cx
            .open_window(size(px(100.), px(100.)), |_, cx| cx.new(|_| gpui::Empty))
            .unwrap();
        let mut width = |text: &'static str, points: f32| {
            let mut face = font(*TIGHT_FACE.get().unwrap());
            face.weight = FontWeight::BOLD;
            face.features = FIGURES.clone();
            let run = gpui::TextRun {
                len: text.len(),
                font: face,
                color: rgb(TEXT).into(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            cx.update_window(window.into(), |_, window, _| {
                let line = window
                    .text_system()
                    .layout_line(text, px(points), &[run], None);
                f32::from(line.width)
            })
            .unwrap()
        };
        for (text, points, board) in [
            ("Clean up Settle ledger rounding?", 18., 273.),
            ("What are you working on?", 27., 321.),
        ] {
            let drawn = width(text, points);
            assert!(
                (drawn - board).abs() <= board * 0.015,
                "{text} is {drawn} wide, and {board} on the board"
            );
        }
        assert_eq!(width("11111", 18.), width("00000", 18.));
    }

    fn no_fonts() -> gpui::TextSystem {
        gpui::TextSystem::new(Arc::new(CosmicTextSystem::new_without_system_fonts(
            "IBM Plex Sans",
        )))
    }

    /// The same font, naming its family Adwaita Sans.
    fn as_adwaita(font: &[u8]) -> Vec<u8> {
        let mut font = font.to_vec();
        let word = |font: &[u8], at: usize| u16::from_be_bytes([font[at], font[at + 1]]) as usize;
        let names = (12..)
            .step_by(16)
            .find(|&at| &font[at..at + 4] == b"name")
            .unwrap();
        let names = word(&font, names + 8) << 16 | word(&font, names + 10);
        let records: Vec<_> = (0..word(&font, names + 2))
            .map(|n| names + 6 + 12 * n)
            .filter(|&at| word(&font, at) == 3)
            .collect();
        let family: Vec<u8> = "Adwaita Sans"
            .encode_utf16()
            .flat_map(u16::to_be_bytes)
            .collect();
        // The longest string makes room for the new name.
        let longest = records.iter().max_by_key(|&&at| word(&font, at + 8));
        let place = word(&font, longest.unwrap() + 10);
        let start = names + word(&font, names + 4) + place;
        font[start..start + family.len()].copy_from_slice(&family);
        for at in records {
            if matches!(word(&font, at + 6), 1 | 16) {
                font[at + 8..at + 10].copy_from_slice(&(family.len() as u16).to_be_bytes());
                font[at + 10..at + 12].copy_from_slice(&(place as u16).to_be_bytes());
            }
        }
        font
    }

    // Catches a crash at start on a machine with none of GPUI's usual fonts.
    #[test]
    fn a_machine_without_fonts_gets_the_bundled_ones() {
        let system = no_fonts();
        let families = load_fonts(&system);
        assert_eq!(families, ["Inter", HEADING, MONO]);
        for family in families {
            system.resolve_font(&font(family));
        }
    }

    // Catches a crash at the first hover or tab drag, which GPUI draws outside the window's
    // own elements and so without its font.
    #[test]
    fn what_follows_the_pointer_draws_on_a_machine_without_fonts() {
        let platform = CosmicTextSystem::new_without_system_fonts("IBM Plex Sans");
        let mut cx = gpui::HeadlessAppContext::new(Arc::new(platform));
        cx.update(|cx| install_fonts(cx));
        let size = gpui::size(gpui::px(300.), gpui::px(60.));
        cx.open_window(size, |_, cx| cx.new(|_| crate::ui::Tooltip::new("Copy")))
            .unwrap();
        cx.open_window(size, |_, cx| {
            cx.new(|_| crate::tabs::Preview("Shell".into()))
        })
        .unwrap();
        cx.run_until_parked();
    }

    // Catches bundled fonts that change the look of a desktop with its own.
    #[test]
    fn an_installed_adwaita_sans_wins() {
        let system = no_fonts();
        let installed = [
            include_bytes!("../assets/fonts/Inter-Regular.ttf").as_slice(),
            include_bytes!("../assets/fonts/Inter-Medium.ttf"),
            include_bytes!("../assets/fonts/Inter-SemiBold.ttf"),
            include_bytes!("../assets/fonts/Inter-Italic.ttf"),
            include_bytes!("../assets/fonts/Inter-SemiBoldItalic.ttf"),
        ];
        system
            .add_fonts(installed.map(|file| as_adwaita(file).into()).into())
            .unwrap();
        assert_eq!(system.all_font_names(), ["Adwaita Sans"]);
        assert_eq!(load_fonts(&system), ["Adwaita Sans", HEADING, MONO]);
    }
}
