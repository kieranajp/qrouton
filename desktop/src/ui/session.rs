use super::*;
use crate::session::editing_repos;
use gpui::{Bounds, SharedString, fill, point, size, svg};
use qrouton_rpc::v1::{AgentSummary, SessionRow, Sticker};
use std::{
    collections::HashMap,
    time::{Duration, Instant, SystemTime},
};

#[derive(Default)]
pub(crate) struct SelectionEdges(std::collections::HashMap<String, Transition>);

impl SelectionEdges {
    pub fn change(&mut self, old: &str, new: &str) {
        for (slug, target) in [(old, false), (new, true)] {
            if slug.is_empty() {
                continue;
            }
            let edge = self.0.entry(slug.to_owned()).or_insert_with(|| Transition {
                value: f32::from(!target),
                ..Default::default()
            });
            edge.start = Some((std::time::Instant::now(), edge.value));
            edge.target = target;
        }
    }

    pub fn sample(&mut self, window: &Window, reduced: bool) {
        self.0.retain(|_, edge| {
            edge.sample(window, reduced, 0.130, Ease::Out);
            edge.start.is_some()
        });
    }

    pub fn depth(&self, slug: &str, selected: bool) -> f32 {
        self.0
            .get(slug)
            .map_or(f32::from(selected), |edge| edge.value)
    }
}

fn highlighted(text: SharedString, marks: &[std::ops::Range<usize>]) -> gpui::StyledText {
    gpui::StyledText::new(text).with_highlights(marks.iter().cloned().map(|range| {
        (
            range,
            gpui::HighlightStyle {
                color: Some(rgb(BRIGHT).into()),
                background_color: Some(rgb(SELECTION).into()),
                ..Default::default()
            },
        )
    }))
}

impl Status {
    pub(crate) fn agent(state: &str) -> Self {
        let (text, tone) = match state {
            "waiting" => ("Waiting", Tone::Quiet),
            "needs_you" => ("Needs you", Tone::Warning),
            "failed" => ("Failed", Tone::Failure),
            "waiting_agents" => ("Waiting on agents", Tone::Quiet),
            "your_turn" => ("Your turn", Tone::YourTurn),
            "idle" => ("Idle", Tone::Idle),
            "working" => ("Working", Tone::Working),
            "done" => ("Finished", Tone::Success),
            "ended" => ("Ended", Tone::Quiet),
            _ => ("Unknown", Tone::Quiet),
        };
        Self(text.into(), tone)
    }

    /// An agent that is running. Some runners report no events, so a quiet one reads as waiting for the user.
    pub(crate) fn running(state: &str) -> Self {
        Self::agent(if state == "idle" { "your_turn" } else { state })
    }

    pub(crate) fn summary(summary: Option<&AgentSummary>) -> Self {
        let Some(s) = summary else {
            return Self::agent("unknown");
        };
        if !s.running {
            return Self::agent("idle");
        }
        match s.state.as_str() {
            "failed" | "needs_you" => Self::agent(&s.state),
            _ if s.attention == "unread" => Self("Unread".into(), Tone::Unread),
            _ if s.coverage == "full" && s.active > 1 => {
                let children = s.active - 1;
                Self(
                    format!("{children} agent{}", if children == 1 { "" } else { "s" }),
                    Tone::Working,
                )
            }
            "" => Self::agent("working"),
            _ => Self::running(&s.state),
        }
    }
}

pub(crate) const COLOURS: [(&str, u32); 12] = [
    ("blue", BLUE),
    ("sapphire", 0x7dc4e4),
    ("teal", TEAL),
    ("green", GREEN),
    ("yellow", GOLD),
    ("orange", PEACH),
    ("red", RED),
    ("maroon", 0xee99a0),
    ("pink", PINK),
    ("mauve", 0xc6a0f6),
    ("lavender", PLAN),
    ("grey", 0xa5adcb),
];
pub(crate) fn ink(name: &str) -> u32 {
    COLOURS.iter().find(|c| c.0 == name).map_or(DIM, |c| c.1)
}
pub(crate) const SYMBOLS: [(&str, &str, &str); 14] = [
    (
        "star",
        "M8 1.5l1.9 3.85 4.25.62-3.08 3 .73 4.23L8 11.2l-3.8 2 .73-4.23-3.08-3 4.25-.62Z",
        "",
    ),
    ("bookmark", "M4 2.25h8v11.5L8 11.2l-4 2.55Z", ""),
    (
        "question",
        "M7.15 12.6a1.1 1.1 0 1 0 2.2 0a1.1 1.1 0 1 0-2.2 0Z",
        "M5.25 5.35A2.8 2.8 0 0 1 8.1 2.7c1.7 0 2.9 1.05 2.9 2.55 0 1.22-.68 1.87-1.64 2.48-.84.53-1.11.9-1.11 1.72",
    ),
    (
        "exclamation",
        "M6.9 12.6a1.1 1.1 0 1 0 2.2 0a1.1 1.1 0 1 0-2.2 0Z",
        "M8 2.5v7",
    ),
    ("dot", "M3 8a5 5 0 1 0 10 0a5 5 0 1 0-10 0Z", ""),
    ("square", "M3.25 3.25h9.5v9.5h-9.5Z", ""),
    ("diamond", "M8 1.75 14.25 8 8 14.25 1.75 8Z", ""),
    ("triangle", "M8 2.25 14.5 13.5h-13Z", ""),
    (
        "heart",
        "M8 13.75 2.7 8.6A3.15 3.15 0 0 1 8 4.15a3.15 3.15 0 0 1 5.3 4.45Z",
        "",
    ),
    ("bolt", "M9.75 1.25 3.5 9h4.1l-1.35 5.75L12.5 7H8.4Z", ""),
    (
        "flag",
        "M3.25 1.75h1.6v12.5h-1.6ZM4.85 2.5h7.9l-2.1 3.1 2.1 3.1h-7.9Z",
        "",
    ),
    ("check", "", "M3 8.5l3 3 7-7"),
    ("cross", "", "M4 4l8 8M12 4l-8 8"),
    ("pause", "M4 3h3v10H4ZM9 3h3v10H9Z", ""),
];
pub(crate) fn glyph(name: &str, colour: u32) -> gpui::Svg {
    let (_, solid, line) = SYMBOLS.iter().find(|s| s.0 == name).unwrap_or(&SYMBOLS[4]);
    svg().data(format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" width="16" height="16"><path d="{solid}" fill="white"/><path d="{line}" fill="none" stroke="white" stroke-width="2.2" stroke-linecap="round"/></svg>"#).as_bytes()).size(units(16.)).text_color(rgb(colour))
}

/// Where a corner mark sits on a session's row.
#[derive(Clone, Copy)]
enum Spot {
    Top,
    Foot { idle: bool },
}

impl Spot {
    fn size(self) -> (f32, f32) {
        match self {
            Self::Foot { idle: true } => (15., 11.),
            _ => (20., 19.),
        }
    }
}

struct Corner {
    colour: u32,
    glyph: SharedString,
    label: String,
}

impl Corner {
    fn sticker(s: &Sticker) -> Self {
        let colour = ink(&s.colour);
        let label = if s.label.is_empty() {
            s.symbol.clone()
        } else {
            s.label.clone()
        };
        Self {
            colour,
            glyph: s.symbol.clone().into(),
            label,
        }
    }
    fn face(&self, spot: Spot) -> Div {
        let colour = rgb(self.colour);
        let (width, height) = spot.size();
        let (crust, symbol) = match spot {
            Spot::Foot { idle: true } => (2., 9.),
            _ => (3., 15.),
        };
        row()
            .absolute()
            .w(units(width))
            .h(units(height))
            .justify_center()
            .bg(colour)
            .border_b(units(crust))
            .border_color(colour.blend(rgb(CHROME).opacity(0.35)))
            .child(glyph(&self.glyph, ON_TAG).size(units(symbol)))
    }
    fn render(&self) -> Div {
        self.face(Spot::Top)
            .top_0()
            .right_0()
            .rounded_tr(units(RADIUS))
            .rounded_bl(units(RADIUS))
    }
    /// In a collapsed row, under the crumb.
    fn foot(&self, left: bool, idle: bool) -> Div {
        let face = self.face(Spot::Foot { idle }).bottom_0();
        if left {
            face.left_0()
                .rounded_bl(units(RADIUS))
                .rounded_tr(units(RADIUS))
        } else {
            face.right_0()
                .rounded_br(units(RADIUS))
                .rounded_tl(units(RADIUS))
        }
    }
}

// Changing this hash redraws and recolours every session.
fn crumb_hash(text: &str) -> u32 {
    // Only the first UTF-16 unit of each Unicode scalar counts.
    let hash = text
        .chars()
        .map(|c| c.encode_utf16(&mut [0; 2])[0])
        .fold(2166136261u32, |h, c| {
            (h ^ u32::from(c)).wrapping_mul(16777619)
        });
    let hash = (hash ^ (hash >> 13)).wrapping_mul(1540483477);
    hash ^ (hash >> 15)
}

#[derive(Clone, Copy)]
struct Crumb {
    cells: u32,
    ink: u32,
}

/// A mirrored pattern of five by five cells, one bit each.
pub(crate) fn crumb_cells(name: &str) -> u32 {
    let mut seeds: [_; 15] = std::array::from_fn(|i| (crumb_hash(&format!("{name}{i}")), i));
    seeds.sort_unstable();
    let mut cells = 0;
    for (_, i) in &seeds[..8] {
        let x = i % 3;
        cells |= ((1 << x) | (1 << (4 - x))) << (5 * (i / 3));
    }
    cells
}

impl Crumb {
    fn new(slug: &str) -> Self {
        let ink = crumb_hash(&format!("{slug}ink")) as usize % CRUMB_INKS.len();
        Self {
            cells: crumb_cells(slug),
            ink: CRUMB_INKS[ink],
        }
    }
    fn tile(self, selected: bool, idle: bool) -> Div {
        let (face, edge) = if selected {
            (STRONG.face, MENU)
        } else {
            (RAISED, CRUMB_EDGE)
        };
        self.block((TILE, 28.), face, (4., edge)).child(
            div()
                .size(units(20.))
                .when(idle, |d| {
                    d.opacity(0.5).group_hover("session", |s| s.opacity(1.))
                })
                .child(self.pattern()),
        )
    }

    fn block(self, (width, height): (f32, f32), face: u32, (depth, edge): (f32, u32)) -> Div {
        row()
            .flex_none()
            .w(units(width))
            .h(units(height))
            .rounded(units(2.))
            .justify_center()
            .bg(rgb(face))
            .shadow(vec![gpui::BoxShadow::new(
                px(0.),
                px(depth),
                rgb(edge).into(),
            )])
    }

    fn pattern(self) -> impl IntoElement {
        canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let scale = window.scale_factor();
                let step = (bounds.size.width * scale / 5.).round();
                let origin =
                    (bounds.center() * scale - point(step * 2.5, step * 2.5)).map(|p| p.round());
                for i in 0..25 {
                    if self.cells & (1 << i) != 0 {
                        let top = origin + point(step * (i % 5) as f32, step * (i / 5) as f32);
                        window.paint_quad(fill(
                            Bounds::new(top / scale, size(step / scale, step / scale)),
                            rgb(self.ink),
                        ));
                    }
                }
            },
        )
        .size_full()
    }
}

/// A session's crumb at a size of its own. Its crust hangs below its height.
pub(crate) fn crumb(
    name: &str,
    size: (f32, f32),
    pattern: f32,
    face: u32,
    crust: (f32, u32),
) -> Div {
    let crumb = Crumb::new(name);
    crumb
        .block(size, face, crust)
        .child(div().size(units(pattern)).child(crumb.pattern()))
}

/// A session's crumb on a menu, whose colour would hide the usual tile.
pub(crate) fn small_crumb(slug: &str) -> Div {
    crumb(slug, (24., 23.), 16., EDGE, (KEY_DEPTH, STANDARD.edge)).mb(units(3.))
}

#[derive(Clone, Default)]
struct Pulse(Rc<RefCell<Option<gpui::Task<()>>>>);

impl Pulse {
    fn square(&self) -> impl IntoElement + use<> {
        let wake = self.0.clone();
        canvas(
            |_, _, _| (),
            move |bounds, _, window, cx| {
                if !window.content_mask().bounds.intersects(&bounds) {
                    return;
                }
                let mut opacity = 1.;
                if !cx.reduce_motion() {
                    static START: std::sync::LazyLock<Instant> =
                        std::sync::LazyLock::new(Instant::now);
                    let phase = START.elapsed().as_secs_f32() / 1.4;
                    opacity = 0.625 + 0.375 * (phase * std::f32::consts::TAU).cos();
                    let mut timer = wake.borrow_mut();
                    if timer.as_ref().is_none_or(gpui::Task::is_ready) {
                        let view = window.current_view();
                        *timer = Some(window.spawn(cx, async move |cx| {
                            cx.background_executor()
                                .timer(Duration::from_millis(50))
                                .await;
                            cx.update(move |_, cx| cx.notify(view)).ok();
                        }));
                    }
                }
                window.paint_quad(fill(bounds, rgb(WORKING).opacity(opacity)));
            },
        )
        .size(units(8.))
        .flex_none()
    }
}

fn basename(name: &str) -> &str {
    name.rsplit('/').next().unwrap_or(name)
}

/// Repository names without their owners, except where two repositories would look the same.
pub(crate) struct ShortNames<'a>(HashMap<&'a str, Option<&'a str>>);

impl<'a> ShortNames<'a> {
    pub fn new(repos: impl Iterator<Item = &'a str>) -> Self {
        let mut names = HashMap::new();
        for full in repos {
            let first = names.entry(basename(full)).or_insert(Some(full));
            if *first != Some(full) {
                *first = None;
            }
        }
        Self(names)
    }
    pub fn of(&self, full: &'a str) -> &'a str {
        match self.0.get(basename(full)) {
            Some(None) => full,
            _ => basename(full),
        }
    }
}

pub(crate) fn age(opened: SystemTime, now: SystemTime) -> Option<SharedString> {
    let minutes = now.duration_since(opened).ok()?.as_secs() / 60;
    let (interval, suffix) = match minutes {
        0 => return Some(crate::strings::NOW.into()),
        1..60 => (1, "m"),
        60..1440 => (60, "h"),
        1440..10080 => (1440, "d"),
        10080..43200 => (10080, "w"),
        _ => (43200, "mo"),
    };
    Some(format!("{}{suffix}", minutes / interval).into())
}

pub struct SessionContent {
    slug: SharedString,
    pub(crate) name: SharedString,
    detail: SharedString,
    /// The detail is the folder's name, for want of a repository.
    folder: bool,
    opened: Option<SystemTime>,
    age: Option<SharedString>,
    pulse: Pulse,
    description: SharedString,
    status: Status,
    crumb: Crumb,
    sticker: Option<Corner>,
    face: gpui::Rgba,
    rail_face: gpui::Rgba,
    heading: Option<gpui::Rgba>,
    selected: gpui::Rgba,
    hover: gpui::Rgba,
    documents: i32,
    todos: i32,
}

impl SessionContent {
    pub(crate) fn sticker_control(&self, slug: &str, wide: bool, opening: bool) -> Control {
        let idle = !opening && self.idle();
        let spot = if wide { Spot::Top } else { Spot::Foot { idle } };
        let (width, height) = spot.size();
        let top = if wide { 0. } else { row_height(idle) - height };
        let mut item = Control::new(
            format!("sticker-{slug}"),
            format!("Change sticker for {}", self.name),
            Role::Button,
        );
        item.hover = None;
        item.content(|el| {
            el.absolute()
                .block_mouse_except_scroll()
                .top(units(top))
                .right_0()
                .w(units(width))
                .h(units(height))
                .px_0()
                .when(self.sticker.is_none(), |el| {
                    el.bg(rgb(EDGE))
                        .opacity(0.)
                        .group_hover("rail-row", |d| d.opacity(1.))
                        .hover(|d| d.opacity(1.).bg(rgb(MENU)))
                        .focus(|d| d.opacity(1.))
                        .child(icon(Icon::Plus, ON_KEY).size(units(13f32.min(height))))
                })
        })
    }

    pub(crate) fn dashboard_tile(&self) -> Div {
        self.crumb.tile(false, false)
    }
    /// The sticker’s tint for a Dashboard heading, clear enough for a hover to show beneath it.
    pub(crate) fn dashboard_tint(&self) -> Option<gpui::Rgba> {
        self.heading
    }
    pub(crate) fn dashboard_sticker(&self) -> Option<Div> {
        self.sticker.as_ref().map(Corner::render)
    }
    pub(crate) fn prepare(sessions: &[SessionRow], stickers: &[Sticker]) -> Vec<Self> {
        let names = ShortNames::new(sessions.iter().flat_map(editing_repos));
        let pulse = Pulse::default();
        sessions
            .iter()
            .map(|session| {
                let label = editing_repos(session).next().map(|full| names.of(full));
                Self::build(session, stickers, label, pulse.clone())
            })
            .collect()
    }

    pub(crate) fn refresh_age(&mut self, now: SystemTime) -> bool {
        let next = self.opened.and_then(|opened| age(opened, now));
        if self.age == next {
            return false;
        }
        self.age = next;
        true
    }

    pub fn new(session: &SessionRow, stickers: &[Sticker]) -> Self {
        let label = editing_repos(session).next().map(basename);
        Self::build(session, stickers, label, Pulse::default())
    }

    fn build(
        session: &SessionRow,
        stickers: &[Sticker],
        label: Option<&str>,
        pulse: Pulse,
    ) -> Self {
        let name = if session.name.is_empty() {
            &session.slug
        } else {
            &session.name
        };
        let detail = match label {
            None => session.slug.clone().into(),
            Some(name) => repository_label(session, name),
        };
        let status = Status::summary(session.summary.as_ref());
        let opened = session
            .opened
            .as_ref()
            .filter(|t| {
                matches!(status.1, Tone::Idle)
                    && t.seconds > 0
                    && (0..1_000_000_000).contains(&t.nanos)
            })
            .and_then(|t| SystemTime::try_from(*t).ok());
        let age = opened.and_then(|opened| age(opened, SystemTime::now()));
        let sticker = stickers
            .iter()
            .find(|s| !s.id.is_empty() && s.id == session.sticker)
            .map(Corner::sticker);
        let tint = |base| {
            sticker
                .as_ref()
                .map_or(rgb(base), |s| rgb(base).blend(rgb(s.colour).opacity(0.10)))
        };
        let todos = session.todos.as_ref().map_or(0, |t| t.open);
        let repositories = editing_repos(session).collect::<Vec<_>>().join(", ");
        let mut description = format!("{name}, {}, {}", session.slug, status.0);
        if !repositories.is_empty() {
            description.push_str(&format!(", {repositories}"));
        }
        description.push_str(&format!(", {} documents, {todos} to-dos", session.docs));
        if let Some(s) = &sticker {
            description.push_str(&format!(", {}", s.label));
        }
        Self {
            slug: session.slug.clone().into(),
            name: name.clone().into(),
            detail,
            folder: label.is_none(),
            age,
            opened,
            pulse,
            description: description.into(),
            status,
            crumb: Crumb::new(&session.slug),
            face: tint(CHROME),
            rail_face: tint(RAIL),
            heading: sticker.as_ref().map(|s| rgb(s.colour).opacity(0.12)),
            selected: tint(RAISED),
            hover: tint(SESSION_SELECTED),
            sticker,
            documents: session.docs,
            todos,
        }
    }

    /// What the session is doing, with how long ago an idle one was opened.
    pub(crate) fn state(&self) -> String {
        match &self.age {
            Some(age) => format!("{}, {age}", self.status.0),
            None => self.status.0.to_string(),
        }
    }

    /// No agent is running, so the row is short and dimmed, and says when it was last opened.
    fn idle(&self) -> bool {
        matches!(self.status.1, Tone::Idle)
    }

    /// What a wide row says beside its crumb, and the lines to repeat where they are cut.
    fn facts(&self, state: RowState, idle: bool) -> (Div, Lines) {
        let RowState {
            selected,
            hit,
            current,
            opening,
            whole,
            ..
        } = state;
        let detail = hit.and_then(|m| m.detail.as_ref());
        let marks = hit.map_or(&[][..], |m| m.name.as_slice());
        // Without a repository the row falls back to the folder’s name, which the label leaves out.
        let place = Some(self.detail.clone()).filter(|_| !(whole && self.folder));
        let compact = idle && hit.is_none();
        let bright = selected || !idle;
        let name = highlighted(self.name.clone(), marks);
        let mut lines = Lines(vec![(self.name.clone(), name.layout().clone())]);
        let mut text = column().flex_1().child(
            row()
                .gap(units(MAIN_GAP))
                .when(self.sticker.is_some() && !whole, |d| d.pr(units(13.)))
                .child(
                    crate::theme::heading(ROW_NAME)
                        .min_w_0()
                        .when(!whole, |d| d.truncate())
                        .when(!bright, |d| {
                            d.font_weight(FontWeight::MEDIUM).text_color(rgb(ON_KEY))
                        })
                        .child(name),
                )
                .when(current, |el| el.child(small().flex_none().child("Current"))),
        );
        let mut facts = ROW_DETAIL
            .apply(mono(row()))
            .gap(units(7.))
            .text_color(rgb(DIM))
            .mt(units(2.));
        if compact {
            facts = facts
                .child(div().flex_1().min_w_0().truncate().children(place))
                .when_some(self.age.clone(), |d, age| {
                    d.child(
                        div()
                            .min_w_0()
                            .truncate()
                            .when(whole, |d| d.pl(units(GAP)))
                            .child(age),
                    )
                });
        } else {
            let detail = match detail {
                Some((text, ranges)) => {
                    let detail = highlighted(text.clone().into(), ranges);
                    lines.0.push((text.clone().into(), detail.layout().clone()));
                    detail
                }
                None => highlighted(place.clone().unwrap_or_default(), &[]),
            };
            let shown = hit.is_some() || place.is_some();
            text = text.children(shown.then(|| {
                ROW_DETAIL
                    .apply(mono(div()))
                    .mt(units(1.))
                    .text_color(rgb(DIM))
                    .truncate()
                    .debug_selector(|| "session-place".into())
                    .child(detail)
            }));
            let (label, tone) = if opening {
                (crate::strings::OPENING.to_owned(), Tone::Quiet)
            } else {
                (self.state(), self.status.1)
            };
            let mut status = div()
                .min_w_0()
                .flex_1()
                .truncate()
                .text_color(rgb(row_ink(tone)));
            match tone {
                Tone::Unread => {
                    facts = facts.child(unread_square());
                    status = status.font_weight(FontWeight::SEMIBOLD);
                }
                Tone::Warning => status = status.font_weight(FontWeight::MEDIUM),
                Tone::YourTurn => status = status.font_weight(FontWeight::BOLD),
                Tone::Working => {
                    facts = facts.child(self.pulse.square());
                }
                _ => {}
            }
            facts = facts.child(status.child(label));
        }
        if self.documents > 0 {
            facts = facts.child(count(self.documents, Icon::Doc, SESSION_DOC));
        }
        if self.todos > 0 {
            facts = facts.child(count(self.todos, Icon::Todo, TODO));
        }
        (text.child(facts), lines)
    }

    /// The wide row's words, for beside the crumb of a collapsed one.
    pub(crate) fn label(&self, selected: bool, opening: bool) -> Div {
        let idle = !opening && self.idle();
        let state = RowState {
            selected,
            opening,
            whole: true,
            ..Default::default()
        };
        row()
            .items_start()
            .min_h(units(row_height(idle)))
            .px(units(12.))
            .pt(units(8.))
            .pb(units(9.))
            .rounded(units(RADIUS))
            .bg(if selected { self.selected } else { self.hover })
            .child(self.facts(state, idle).0)
    }
    fn render(&self, el: Stateful<Div>, state: RowState) -> Stateful<Div> {
        let RowState {
            selected,
            wide,
            current,
            opening,
            hit,
            edge,
            tip,
            ..
        } = state;
        let mut description = self.description.clone();
        if let Some((text, _)) = hit.and_then(|m| m.detail.as_ref()) {
            description = format!("{description}, {text}").into();
        }
        if current {
            description = format!("{description}, Current").into();
        }
        if opening {
            description = format!("{description}, {}", crate::strings::OPENING).into();
        }
        let idle = !opening && self.idle();
        let el = el
            .aria_selected(selected)
            .aria_description(description)
            .group("session")
            .px(units(9.))
            .gap(units(NAV_GAP))
            .h(units(row_height(idle && hit.is_none())))
            .when(hit.is_none(), |el| el.mb(units(SELECTED_MARGIN * edge)))
            .bg(if hit.is_none() {
                self.rail_face.blend(self.selected.opacity(edge))
            } else if selected {
                self.selected
            } else {
                self.face
            })
            .when(edge > 0., |el| {
                el.child(
                    div()
                        .absolute()
                        .bottom(units(-STRONG_DEPTH * edge))
                        .left_0()
                        .right_0()
                        .h(units(STRONG_DEPTH * edge))
                        .bg(rgb(BLUE))
                        .rounded_b(units(RADIUS)),
                )
            })
            .items_start()
            .when(!wide, |d| d.justify_center())
            .pt(units(8.))
            .child(
                self.crumb
                    .tile(selected, idle)
                    .debug_selector(|| format!("crumb-{}", self.slug))
                    .mt(units(2.)),
            )
            .when_some(self.sticker.as_ref(), |d, s| {
                d.child(if wide {
                    s.render()
                } else {
                    s.foot(false, idle)
                })
            });
        if wide {
            let (facts, lines) = self.facts(state, idle);
            return el.child(facts).when(tip, |el| lines.tip(el));
        }
        match self.status.1 {
            Tone::Warning => el.child(
                Corner {
                    glyph: "exclamation".into(),
                    colour: GOLD,
                    label: String::new(),
                }
                .foot(true, idle),
            ),
            Tone::Unread => el.child(unread_square().absolute().bottom(units(6.)).left(units(9.))),
            Tone::Failure => el.child(
                icon(Icon::Failed, RED)
                    .absolute()
                    .bottom(units(2.))
                    .left(units(2.)),
            ),
            _ => el,
        }
    }
}

fn row_height(idle: bool) -> f32 {
    if idle { IDLE_HEIGHT } else { NAV_HEIGHT }
}

/// Lines a row may cut short, as they were laid out.
struct Lines(Vec<(SharedString, gpui::TextLayout)>);

impl Lines {
    /// Repeats in a tooltip only the lines that are cut.
    fn tip(self, el: Stateful<Div>) -> Stateful<Div> {
        el.tip_with(move || {
            let cut = self.0.iter().filter(|(full, drawn)| drawn.text() != **full);
            let cut: Vec<_> = cut.map(|(full, _)| full.as_ref()).collect();
            (!cut.is_empty()).then(|| cut.join("\n").into())
        })
    }
}

fn count(n: i32, symbol: Icon, colour: u32) -> Div {
    ROW_DETAIL
        .apply(mono(row()))
        .gap(units(COUNT_GAP))
        .flex_none()
        .text_color(rgb(DIM))
        .debug_selector(|| format!("session-count-{n}"))
        .child(icon(symbol, colour).size(units(ICON_SMALL)))
        .child(n.to_string())
}

fn repository_label(session: &SessionRow, label: &str) -> SharedString {
    let extra = editing_repos(session).skip(1).count();
    if extra > 0 {
        format!("{label} +{extra}").into()
    } else {
        label.to_owned().into()
    }
}

/// The colour of a session’s status words, in the sidebar and on the Dashboard.
pub(crate) fn row_ink(tone: Tone) -> u32 {
    match tone {
        Tone::Unread | Tone::Warning => GOLD,
        Tone::YourTurn | Tone::Working => BRIGHT,
        Tone::Failure => DANGER_ON_KEY,
        Tone::Quiet | Tone::Idle | Tone::Success => DIM,
    }
}

fn unread_square() -> Div {
    div()
        .debug_selector(|| "unread".into())
        .flex_none()
        .size(units(7.))
        .bg(rgb(GOLD))
}

#[derive(Default)]
pub(crate) struct RowState<'a> {
    pub selected: bool,
    pub wide: bool,
    pub current: bool,
    pub opening: bool,
    pub hit: Option<&'a SessionMatch>,
    pub edge: f32,
    /// Has a tooltip for the lines it cuts.
    pub tip: bool,
    /// Wraps long lines and does not cut them.
    pub whole: bool,
}

pub struct OptionRow<'a> {
    pub hit: &'a SessionMatch,
    pub opening: bool,
    pub session: Option<&'a SessionContent>,
    pub current: bool,
    pub index: usize,
    pub count: usize,
    pub selected: bool,
}

impl Control {
    pub fn navigation(
        id: impl Into<ElementId>,
        session: &SessionContent,
        selected: bool,
        wide: bool,
    ) -> Self {
        Self::rail_item(
            id,
            session,
            RowState {
                selected,
                wide,
                edge: f32::from(selected),
                ..Default::default()
            },
        )
    }
    pub(crate) fn rail_item(
        id: impl Into<ElementId>,
        session: &SessionContent,
        state: RowState,
    ) -> Self {
        let name = format!("{}, {}", session.name, session.status.0);
        let mut item = Self::new(id, name, Role::Button);
        item.hover = (!state.selected).then_some(session.hover);
        item.content(|el| session.render(el, state))
    }

    pub fn option(id: impl Into<ElementId>, option: OptionRow<'_>) -> Self {
        let name = option
            .session
            .map_or_else(|| crate::strings::DASHBOARD.into(), |s| s.name.clone());
        let mut item = Self::new(id, name, Role::ListBoxOption);
        item.hover = (!option.selected).then(|| option.session.map_or(rgb(HOVER), |s| s.hover));
        item.content(|el| {
            let el = el
                .aria_selected(option.selected)
                .aria_position_in_set(option.index + 1)
                .aria_size_of_set(option.count)
                .when(option.selected, |el| {
                    el.aria_active_descendant().bg(rgb(SESSION_SELECTED))
                })
                .justify_start()
                .gap(units(NAV_GAP));
            if let Some(session) = option.session {
                session.render(
                    el,
                    RowState {
                        selected: option.selected,
                        wide: true,
                        tip: true,
                        current: option.current,
                        opening: option.opening,
                        hit: Some(option.hit),
                        edge: f32::from(option.selected),
                        ..Default::default()
                    },
                )
            } else {
                el.h(units(KEY_LARGE))
                    .mb(units(9.))
                    .justify_center()
                    .bg(rgb(if option.selected {
                        STANDARD.hover
                    } else {
                        STANDARD.face
                    }))
                    .shadow(vec![gpui::BoxShadow::new(
                        px(0.),
                        px(if option.selected {
                            STRONG_DEPTH
                        } else {
                            KEY_DEPTH
                        }),
                        rgb(if option.selected { BLUE } else { STANDARD.edge }).into(),
                    )])
                    .child(icon(Icon::Dashboard, ON_KEY))
                    .child(
                        key_text(div(), false, false)
                            .text_color(rgb(STANDARD.label))
                            .child(highlighted(
                                crate::strings::DASHBOARD.into(),
                                &option.hit.name,
                            )),
                    )
                    .when(option.current, |el| {
                        el.aria_description("Current")
                            .child(menu_caption().child("Current"))
                    })
                    .when(option.opening, |el| {
                        el.aria_description(crate::strings::OPENING)
                            .child(menu_caption().child(crate::strings::OPENING))
                    })
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use qrouton_rpc::v1::SessionRepo;

    #[test]
    fn idle_uses_opening_time_and_yields_to_attention_or_active_children() {
        let start = SystemTime::UNIX_EPOCH + Duration::from_secs(12345);
        let mut row = SessionRow {
            opened: Some(start.into()),
            summary: Some(AgentSummary {
                running: true,
                state: "idle".into(),
                active: 3,
                coverage: "full".into(),
                attention: "unread".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let resolve = |row: &SessionRow| SessionContent::new(row, &[]);
        assert!(matches!(resolve(&row).status.1, Tone::Unread));
        row.summary.as_mut().unwrap().attention.clear();
        let working = resolve(&row);
        assert!(matches!(working.status.1, Tone::Working));
        assert!(working.age.is_none());
        row.summary.as_mut().unwrap().active = 1;
        let quiet = resolve(&row);
        assert!(matches!(quiet.status.1, Tone::YourTurn));
        assert!(quiet.age.is_none());
        row.summary.as_mut().unwrap().running = false;
        let mut idle = resolve(&row);
        assert!(matches!(idle.status.1, Tone::Idle));
        idle.refresh_age(SystemTime::UNIX_EPOCH);
        assert!(idle.age.is_none());
        for (minutes, expected) in [
            (0, "now"),
            (1, "1m"),
            (59, "59m"),
            (60, "1h"),
            (1440, "1d"),
            (10080, "1w"),
            (43199, "4w"),
            (43200, "1mo"),
        ] {
            let now = start + Duration::from_secs(minutes * 60);
            assert!(idle.refresh_age(now));
            assert_eq!(idle.age.as_deref(), Some(expected));
            assert!(!idle.refresh_age(now));
        }
        row.opened = Some(SystemTime::UNIX_EPOCH.into());
        assert!(resolve(&row).age.is_none());
    }

    /// Catches a running agent that reports no events looking like a session with none.
    #[test]
    fn a_running_agent_that_goes_quiet_is_your_turn_and_not_dimmed() {
        let looks = |running| {
            let row = SessionRow {
                opened: Some((SystemTime::now() - Duration::from_secs(7200)).into()),
                summary: Some(AgentSummary {
                    running,
                    state: "idle".into(),
                    ..Default::default()
                }),
                ..Default::default()
            };
            let row = SessionContent::new(&row, &[]);
            (row.status.0.clone(), row.idle(), row.age.clone())
        };
        assert_eq!(looks(true), ("Your turn".into(), false, None));
        assert_eq!(looks(false), ("Idle".into(), true, Some("2h".into())));
    }

    #[test]
    fn only_colliding_basenames_keep_the_owner() {
        let session = |slug: &str, repos: &[&str]| SessionRow {
            slug: slug.into(),
            repos: repos
                .iter()
                .map(|name| SessionRepo {
                    name: (*name).into(),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        let sessions = [
            session("a", &["one/api", "one/docs"]),
            session("b", &["two/api"]),
            session("c", &["one/docs"]),
            session("d", &[]),
        ];
        let rows = SessionContent::prepare(&sessions, &[]);
        assert_eq!(rows[0].detail.as_ref(), "one/api +1");
        assert_eq!(rows[1].detail.as_ref(), "two/api");
        assert_eq!(rows[2].detail.as_ref(), "docs");
        assert_eq!(rows[3].detail.as_ref(), "d");
        assert!(rows[0].description.contains("one/docs"));
    }

    #[test]
    fn mirrored_crumb_keeps_the_same_cells_even_for_non_bmp_folder_names() {
        assert_eq!(Crumb::new("gpui").cells, 0b10101_00100_00100_10101_10101);
        assert_eq!(Crumb::new("bread🍞").cells, 0b10001_01110_00100_01110_11011);
    }

    #[test]
    fn a_changed_hash_suffix_or_palette_order_cannot_recolour_sessions() {
        for (slug, ink) in [
            ("session-2", 0xf5a97f),
            ("session-1", 0xcdd78a),
            ("session-21", 0x86c98f),
            ("session-12", 0x84d6cf),
            ("session-4", 0x7dbfe6),
            ("session-7", 0xb3b0f5),
            ("session-0", 0xd79be0),
            ("session-3", 0xf5b0cb),
        ] {
            assert_eq!(Crumb::new(slug).ink, ink, "{slug}");
        }
    }

    /// Catches Unread fading back into the row, or Your turn borrowing its colour.
    #[test]
    fn unread_words_ask_for_attention_and_your_turn_does_not() {
        assert_eq!(row_ink(Tone::Unread), GOLD);
        assert_eq!(row_ink(Tone::Warning), GOLD);
        assert_eq!(row_ink(Tone::YourTurn), BRIGHT);
    }

    /// Catches a Dashboard heading losing its sticker’s colour, or gaining one without a sticker.
    #[test]
    fn a_dashboard_heading_takes_a_wash_of_its_sticker() {
        let mut session = SessionRow::default();
        let stickers = [Sticker {
            id: "star".into(),
            colour: "blue".into(),
            ..Default::default()
        }];
        let tint = |session: &_| SessionContent::new(session, &stickers).dashboard_tint();
        assert_eq!(tint(&session), None);
        session.sticker = "star".into();
        assert_eq!(tint(&session), Some(rgb(BLUE).opacity(0.12)));
    }

    #[test]
    fn editing_repos_cannot_change_a_session_ink() {
        for repo in [Some("one/api"), Some("two/web"), None] {
            let row = SessionRow {
                slug: "session-4".into(),
                repos: repo
                    .into_iter()
                    .map(|name| SessionRepo {
                        name: name.into(),
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            };
            let prepared = SessionContent::prepare(std::slice::from_ref(&row), &[]);
            assert_eq!(prepared[0].crumb.ink, 0x7dbfe6, "{repo:?}");
            assert_eq!(
                SessionContent::new(&row, &[]).crumb.ink,
                0x7dbfe6,
                "{repo:?}"
            );
        }
    }
}
