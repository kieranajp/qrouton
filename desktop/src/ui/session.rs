use super::*;
use gpui::{Bounds, SharedString, fill, point, size, svg};
use qrouton_rpc::v1::{AgentSummary, SessionRow, Sticker};

impl Status {
    pub(crate) fn agent(state: &str) -> Self {
        let (text, tone) = match state {
            "needs_you" => ("Needs you", Tone::Warning),
            "failed" => ("Failed", Tone::Failure),
            "waiting_agents" => ("Waiting on agents", Tone::Quiet),
            "your_turn" => ("Your turn", Tone::Quiet),
            "idle" => ("Idle", Tone::Quiet),
            "working" => ("Working", Tone::Working),
            "done" => ("Finished", Tone::Success),
            "ended" => ("Ended", Tone::Quiet),
            _ => ("Unknown", Tone::Quiet),
        };
        Self(text.into(), tone)
    }

    fn summary(summary: Option<&AgentSummary>) -> Self {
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
            _ => Self::agent(&s.state),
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
        let colour = match s.colour.as_str() {
            "blue" => BLUE,
            "sapphire" => 0x7dc4e4,
            "teal" => TEAL,
            "green" => GREEN,
            "yellow" => GOLD,
            "orange" => PEACH,
            "red" => RED,
            "maroon" => 0xee99a0,
            "pink" => PINK,
            "mauve" => 0xc6a0f6,
            "lavender" => LAVENDER,
            _ => DIM,
        };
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
    fn render(&self, left: bool) -> Div {
        let (solid, line) = match self.glyph.as_ref() {
            "star" => (
                "M8 1.5l2 4 4.3.6-3.1 3 .7 4.3L8 11.3l-3.9 2.1.7-4.3-3.1-3L6 5.5Z",
                "",
            ),
            "bookmark" => ("M4 2h8v12l-4-3-4 3Z", ""),
            "question" => ("M7 12h2v2H7Z", "M5 5a3 2.5 0 1 1 6 0c0 2.5-3 2-3 4.5"),
            "exclamation" => ("M7 12h2v2H7Z", "M8 2.5v7"),
            "square" => ("M3 3h10v10H3Z", ""),
            "diamond" => ("M8 1.5 14.5 8 8 14.5 1.5 8Z", ""),
            "triangle" => ("M8 2 14.5 14h-13Z", ""),
            "heart" => ("M8 14 2.5 8.5A3.5 3.5 0 0 1 8 4a3.5 3.5 0 0 1 5.5 4.5Z", ""),
            "bolt" => ("M10 1 3 9h4l-1 6 7-8H9Z", ""),
            "flag" => ("M3 2h10l-2 3 2 3H5v6H3Z", ""),
            "check" => ("", "M3 8l3 3 7-7"),
            "cross" => ("", "M4 4l8 8M12 4l-8 8"),
            "pause" => ("M4 3h3v10H4ZM9 3h3v10H9Z", ""),
            _ => ("M3 8a5 5 0 1 0 10 0a5 5 0 1 0-10 0Z", ""),
        };
        let colour = rgb(self.colour);
        row().absolute().top_0().w(px(20.)).h(px(19.)).justify_center()
            .when(left, |d| d.left_0().rounded_tl(px(RADIUS)).rounded_br(px(RADIUS)))
            .when(!left, |d| d.right_0().rounded_tr(px(RADIUS)).rounded_bl(px(RADIUS)))
            .bg(colour).border_b(px(3.)).border_color(colour.blend(rgb(CHROME).opacity(0.35)))
            .child(svg().data(format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" width="16" height="16"><path d="{solid}" fill="white"/><path d="{line}" fill="none" stroke="white" stroke-width="2.2" stroke-linecap="round"/></svg>"#).as_bytes()).size(px(15.)).text_color(rgb(ON_TAG)))
    }
}

#[derive(Clone, Copy)]
struct Crumb {
    cells: u32,
    ink: u32,
}

impl Crumb {
    fn new(slug: &str) -> Self {
        let mut seeds: [_; 15] = std::array::from_fn(|i| {
            let hash = format!("{slug}{i}")
                .encode_utf16()
                .fold(2166136261u32, |h, c| {
                    (h ^ u32::from(c)).wrapping_mul(16777619)
                });
            let hash = (hash ^ (hash >> 13)).wrapping_mul(1540483477);
            (hash ^ (hash >> 15), i)
        });
        seeds.sort_unstable();
        let mut cells = 0;
        for (_, i) in &seeds[..8] {
            let x = i % 3;
            cells |= ((1 << x) | (1 << (4 - x))) << (5 * (i / 3));
        }
        let colours = [0xb4bbf0, 0x8fcdd0, 0xcfa9e0, GREEN, PEACH];
        Self {
            cells,
            ink: colours[seeds[0].0 as usize % colours.len()],
        }
    }
    fn tile(self, selected: bool) -> Div {
        let (face, edge) = if selected {
            (STRONG.hover, STANDARD.pressed)
        } else {
            (RAISED, CRUMB_EDGE)
        };
        row()
            .flex_none()
            .w(px(TILE))
            .h(px(28.))
            .rounded(px(2.))
            .justify_center()
            .bg(rgb(face))
            .shadow(vec![gpui::BoxShadow::new(px(0.), px(4.), rgb(edge).into())])
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        let scale = window.scale_factor();
                        let step = (bounds.size.width * scale / 5.).round();
                        let origin = (bounds.center() * scale - point(step * 2.5, step * 2.5))
                            .map(|p| p.round());
                        for i in 0..25 {
                            if self.cells & (1 << i) != 0 {
                                let top =
                                    origin + point(step * (i % 5) as f32, step * (i / 5) as f32);
                                window.paint_quad(fill(
                                    Bounds::new(top / scale, size(step / scale, step / scale)),
                                    rgb(self.ink),
                                ));
                            }
                        }
                    },
                )
                .size(px(20.)),
            )
    }
}

pub struct SessionContent {
    pub(crate) name: SharedString,
    detail: SharedString,
    description: SharedString,
    status: Status,
    crumb: Crumb,
    sticker: Option<Corner>,
    face: gpui::Rgba,
    selected: gpui::Rgba,
    hover: gpui::Rgba,
    documents: i32,
    todos: i32,
}

impl SessionContent {
    pub fn new(session: &SessionRow, stickers: &[Sticker]) -> Self {
        let name = if session.name.is_empty() {
            &session.slug
        } else {
            &session.name
        };
        let detail = match session.repos.as_slice() {
            [] => session.slug.clone(),
            [one] => one.name.clone(),
            [one, rest @ ..] => format!("{} +{}", one.name, rest.len()),
        };
        let status = Status::summary(session.summary.as_ref());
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
        let mut description = format!(
            "{name}, {}, {}, {detail}, {} documents, {todos} to-dos",
            session.slug, status.0, session.docs
        );
        if let Some(s) = &sticker {
            description.push_str(&format!(", {}", s.label));
        }
        Self {
            name: name.clone().into(),
            detail: detail.into(),
            description: description.into(),
            status,
            crumb: Crumb::new(&session.slug),
            face: tint(CHROME),
            selected: tint(SESSION_SELECTED),
            hover: tint(HOVER),
            sticker,
            documents: session.docs,
            todos,
        }
    }

    fn facts(&self, selected: bool) -> Div {
        let unread = matches!(self.status.1, Tone::Unread);
        let tone = match self.status.1 {
            Tone::Warning => GOLD,
            Tone::Unread => BRIGHT,
            Tone::Failure => DANGER_ON_KEY,
            _ => SESSION_DETAIL,
        };
        let mut facts = SIDEBAR
            .apply(mono(row()))
            .text_color(rgb(SESSION_DETAIL))
            .mt(px(3.))
            .when(unread, |d| d.child(unread_square()))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .text_color(rgb(tone))
                    .when(unread, |d| d.font_weight(FontWeight::SEMIBOLD))
                    .when(matches!(self.status.1, Tone::Warning), |d| {
                        d.font_weight(FontWeight::MEDIUM)
                    })
                    .child(self.status.0.clone()),
            );
        for (n, symbol) in [(self.documents, Icon::Doc), (self.todos, Icon::Todo)] {
            if n > 0 {
                facts = facts.child(
                    row()
                        .gap(px(COUNT_GAP))
                        .flex_none()
                        .child(icon(symbol, SESSION_DETAIL).size(px(ICON_SMALL)))
                        .child(n.to_string()),
                );
            }
        }
        column()
            .flex_1()
            .child(
                div()
                    .truncate()
                    .when(self.sticker.is_some(), |d| d.pr(px(13.)))
                    .font_weight(if unread {
                        FontWeight::BOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(rgb(if selected || unread { BRIGHT } else { TEXT }))
                    .child(self.name.clone()),
            )
            .child(
                SIDEBAR
                    .apply(mono(div()))
                    .text_color(rgb(SESSION_DETAIL))
                    .truncate()
                    .child(self.detail.clone()),
            )
            .child(facts)
    }
    fn render(&self, el: Stateful<Div>, selected: bool, wide: bool) -> Stateful<Div> {
        let description = self.description.clone();
        let height = if wide { NAV_HEIGHT } else { RAIL_HEIGHT };
        let el = el
            .aria_selected(selected)
            .aria_description(description.clone())
            .tooltip(move |_, cx| cx.new(|_| Tooltip(description.clone())).into())
            .px(px(PAD))
            .gap(px(NAV_GAP))
            .h(px(height))
            .bg(if selected { self.selected } else { self.face })
            .when(selected, |d| {
                d.h(px(height + STRONG_DEPTH))
                    .mb(px(2.))
                    .border_b(px(STRONG_DEPTH))
                    .border_color(rgb(BLUE))
            })
            .when(wide, |d| d.items_start().pt(px(9.)))
            .when(!wide, |d| d.items_end().pb(px(10.)))
            .child(self.crumb.tile(selected))
            .when_some(self.sticker.as_ref(), |d, s| d.child(s.render(false)));
        if wide {
            return el.child(self.facts(selected));
        }
        match self.status.1 {
            Tone::Warning => el.child(
                Corner {
                    glyph: "exclamation".into(),
                    colour: GOLD,
                    label: String::new(),
                }
                .render(true),
            ),
            Tone::Unread => el.child(unread_square().absolute().top(px(6.)).left(px(6.))),
            Tone::Failure => el.child(icon(Icon::Failed, RED).absolute().top(px(2.)).left(px(2.))),
            _ => el,
        }
    }
}

fn unread_square() -> Div {
    div().flex_none().size(px(7.)).bg(rgb(BRIGHT))
}

pub struct OptionRow<'a> {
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
        let name = format!("{}, {}", session.name, session.status.0);
        let mut item = Self::new(id, name, Role::Button);
        item.hover = (!selected).then_some(session.hover);
        item.content(|el| session.render(el, selected, wide))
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
                .gap(px(NAV_GAP));
            let el = if let Some(session) = option.session {
                session.render(el, option.selected, true)
            } else {
                el.h(px(50.))
                    .child(icon(Icon::Dashboard, DIM))
                    .child(div().flex_1().child(crate::strings::DASHBOARD))
            };
            el.when(option.current, |el| {
                el.child(
                    small()
                        .text_color(rgb(SESSION_DETAIL))
                        .flex_none()
                        .self_center()
                        .child("Current"),
                )
            })
        })
    }
}
