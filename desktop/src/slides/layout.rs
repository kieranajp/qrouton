use super::{
    deck::{Deck, Layout, Slide},
    html::{Align, Block, Kind, Row, Tone},
};
use crate::{
    markdown::{Cell, layout::wrap},
    strings::slides as words,
    svg, theme,
    ui::Object,
};
use gpui::{
    Font, FontWeight, Hsla, SharedString, StrikethroughStyle, TextRun, TextSystem, UnderlineStyle,
    WindowTextSystem, px, rgb,
};
use std::{ops::Range, sync::Arc};
use unicode_segmentation::UnicodeSegmentation;

pub const WIDTH: f32 = 1280.;
pub const HEIGHT: f32 = 720.;
const TOP: f32 = 72.;
const SIDE: f32 = 84.;
/// The height between the top and bottom padding.
const ROOM: f32 = HEIGHT - TOP - 76.;
const STEPS: [f32; 4] = [1., 0.9, 0.8, 0.7];
/// Pictures shrink to this before the text does.
const LEAST_PICTURE: f32 = 150.;
/// The daemon draws at 0.875 of d2's size, and a slide allows twice that size.
const DIAGRAM_GROWTH: f32 = 2. / 0.875;
const LEAST_DIAGRAM_TEXT: f32 = 20.;
/// The room an emoji takes, in ems. The daemon allows the same.
pub(super) const EMOJI: f32 = 1.25;
/// How far an emoji's picture rises above the baseline, in ems.
const EMOJI_RISE: f32 = 1.;
const CODE_PAD: f32 = 10.;
const TITLE_TEXT: f32 = 680.;
const TITLE_OBJECT: Rect = Rect {
    x: WIDTH - 104. - 360.,
    y: 173.,
    w: 360.,
    h: 360.,
};
/// How far below a title's object its dark copy sits.
pub(super) const OBJECT_DEPTH: f32 = 14.;

const GROUND: u32 = theme::CHROME;
const BLOCK: u32 = 0x2a2d41;
const HOT_CRUST: u32 = 0xb8764f;
const HOT_TEXT: u32 = 0x4d2c1c;
const HOT_STRONG: u32 = 0x1c1e2d;
pub(super) const PICTURE_CRUST: u32 = 0x0c0e17;
const GREY: u32 = 0x60657e;

/// The slide body font. Every line on a slide is measured with it.
fn body_font() -> Font {
    theme::text_font()
}

/// Something the client draws as a picture.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Source {
    /// A path, as the deck writes it.
    File(String),
    /// A d2 fence's source.
    Diagram(String),
    /// An emoji and the size of the text around it.
    Emoji(String, u32),
}

/// What is known about a picture's size.
#[derive(Clone, Debug, PartialEq)]
pub enum Extent {
    Waiting,
    Ready {
        width: f32,
        height: f32,
        /// The smallest text in a drawing.
        text: Option<f32>,
    },
    Failed(String),
    /// A diagram that failed, kept from an audience.
    Hidden,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

pub(super) enum Item {
    Fill {
        at: Rect,
        colour: Hsla,
        radius: f32,
    },
    Text(Line),
    Picture {
        at: Rect,
        source: Source,
        radius: f32,
    },
    /// The deck's own object, drawn over a dark copy.
    Object {
        at: Rect,
        object: Object,
    },
}

/// One shaped piece of a line. Pieces never wrap again.
pub(super) struct Line {
    pub x: f32,
    pub baseline: f32,
    pub width: f32,
    pub size: f32,
    pub text: SharedString,
    pub runs: Vec<TextRun>,
    /// The right edge of the box that holds it.
    edge: f32,
}

/// A slide measured once at 1280 by 720.
pub struct SlideLayout {
    pub(super) index: usize,
    /// The width and height it was measured at.
    pub(super) size: (f32, f32),
    pub(super) items: Vec<Item>,
    pub(super) ground: Option<u32>,
    /// The size of the type, where 1 is full size.
    pub scale: f32,
    /// Whether the end is cut off even at the smallest size.
    pub clipped: bool,
    /// Whether a diagram's text is too small to read from a seat.
    pub small_diagram: bool,
    pub(super) links: Vec<(Rect, String)>,
    /// The paths of videos, in reading order.
    pub(super) videos: Vec<String>,
    /// The words on each line, from the top.
    pub lines: Vec<String>,
}

#[derive(Clone, Copy)]
enum Face {
    Body,
    Medium,
    Heading,
    Mono,
}

#[derive(Clone, Copy)]
struct Type {
    face: Face,
    size: f32,
    height: f32,
    ink: Hsla,
}

/// The colours and sizes that text takes from what surrounds it.
#[derive(Clone, Copy)]
struct Ink {
    layout: Layout,
    text: u32,
    strong: u32,
    muted: u32,
    link: u32,
    bullet: u32,
    code: u32,
    /// Whether text is at card size.
    card: bool,
    /// The line height of body text, and the gap between two paragraphs.
    leading: f32,
    apart: f32,
}

impl Ink {
    fn new(layout: Layout) -> Self {
        let plain = Self {
            layout,
            text: theme::TEXT,
            strong: theme::BRIGHT,
            muted: theme::DIM,
            link: 0xa9bdf0,
            bullet: GREY,
            code: BLOCK,
            card: false,
            leading: 53.,
            apart: 26.,
        };
        match layout {
            Layout::Content => plain,
            Layout::Title => plain,
            Layout::Statement => Self {
                text: HOT_TEXT,
                strong: HOT_STRONG,
                muted: HOT_TEXT,
                link: HOT_STRONG,
                bullet: HOT_CRUST,
                ..plain
            },
            Layout::Alt => Self {
                muted: theme::ON_KEY,
                bullet: 0x8f98ba,
                ..plain
            },
        }
    }
    /// Inside a block that stands on the slide.
    fn block(self, card: bool, hot: bool) -> Self {
        let plain = Self::new(Layout::Content);
        if hot {
            Self {
                card,
                layout: Layout::Content,
                ..Self::new(Layout::Statement)
            }
        } else {
            Self {
                text: if card { theme::ON_KEY } else { plain.text },
                code: theme::SHELL,
                card,
                ..plain
            }
        }
    }
}

struct Measure<'a> {
    system: WindowTextSystem,
    extent: &'a dyn Fn(&Source) -> Extent,
    /// The scale of all type and gaps.
    k: f32,
    /// The most height a picture may take.
    cap: f32,
    pictures: bool,
    small: bool,
    items: Vec<Item>,
    links: Vec<(Rect, String)>,
    videos: Vec<String>,
    lines: Vec<String>,
}

impl SlideLayout {
    /// Breaks every line of slide `index`, counted from 0.
    pub fn new(
        deck: &Deck,
        index: usize,
        extent: &dyn Fn(&Source) -> Extent,
        system: &Arc<TextSystem>,
    ) -> Self {
        let slide = &deck.slides[index];
        let mut m = Measure {
            system: WindowTextSystem::new(system.clone()),
            extent,
            k: 1.,
            cap: ROOM,
            pictures: false,
            small: false,
            items: Vec::new(),
            links: Vec::new(),
            videos: Vec::new(),
            lines: Vec::new(),
        };
        let mut height = 0.;
        for k in STEPS {
            m.k = k;
            m.cap = ROOM;
            height = m.place(slide, 0.);
            if height <= ROOM {
                break;
            }
            if m.pictures {
                m.cap = LEAST_PICTURE * k;
                height = m.place(slide, 0.);
                if height <= ROOM {
                    let (mut fits, mut spills) = (m.cap, ROOM);
                    while spills - fits > 0.5 {
                        m.cap = (fits + spills) / 2.;
                        if m.place(slide, 0.) <= ROOM {
                            fits = m.cap;
                        } else {
                            spills = m.cap;
                        }
                    }
                    m.cap = fits;
                    height = m.place(slide, 0.);
                    break;
                }
            }
        }
        let centred = matches!(slide.layout, Layout::Title | Layout::Statement);
        let down = if centred {
            ((ROOM - height) / 2.).max(0.)
        } else {
            0.
        };
        m.place(slide, down);
        let scale = m.k;
        let mut items = std::mem::take(&mut m.items);
        match slide.layout {
            Layout::Title => items.push(Item::Object {
                at: TITLE_OBJECT,
                object: Object::titled(&deck.title),
            }),
            Layout::Content | Layout::Alt => {
                let alt = slide.layout == Layout::Alt;
                let ink = rgb(if alt { 0xa9b0cb } else { 0x7b819b }).into();
                m.k = 1.;
                items.push(m.page_number(index + 1, ink));
            }
            Layout::Statement => (),
        }
        Self {
            index,
            size: (WIDTH, HEIGHT),
            items,
            ground: Some(match slide.layout {
                Layout::Content | Layout::Title => GROUND,
                Layout::Statement => theme::PEACH,
                Layout::Alt => 0x39415c,
            }),
            scale,
            clipped: height > ROOM,
            small_diagram: m.small,
            links: m.links,
            videos: m.videos,
            lines: m.lines,
        }
    }

    /// The words of the notes window, `width` wide in the interface's units: a title, then the
    /// note if one is given. Emoji are pictures, as on a slide.
    pub(super) fn spoken(
        index: usize,
        title: &str,
        note: Option<&[Block]>,
        width: f32,
        system: &Arc<TextSystem>,
    ) -> Self {
        const SCALE: f32 = 20. / 37.;
        let mut m = Measure {
            system: WindowTextSystem::new(system.clone()),
            extent: &|_| Extent::Failed(words::NOT_IN_NOTES.into()),
            k: SCALE,
            cap: ROOM,
            pictures: false,
            small: false,
            items: Vec::new(),
            links: Vec::new(),
            videos: Vec::new(),
            lines: Vec::new(),
        };
        let ink = Ink {
            leading: 31. / SCALE,
            apart: 16. / SCALE,
            ..Ink::new(Layout::Content)
        };
        let cell = |text: &str| {
            let mut cell = Cell::default();
            cell.push(text, 0..0);
            cell
        };
        let (face, size, height) = match note {
            Some(_) => (Face::Heading, 27., 33.),
            None => (Face::Medium, 15., 21.),
        };
        let style = Type {
            face,
            size: size / SCALE,
            height: height / SCALE,
            ink: rgb(theme::BRIGHT).into(),
        };
        let mut tall = m.text(&cell(title), style, (0., 0., width), Align::Left, ink);
        if let Some(blocks) = note {
            tall += 16.;
            tall += if blocks.is_empty() {
                let quiet = Ink {
                    text: theme::QUIET,
                    ..ink
                };
                m.styled(Kind::Body, &cell(words::NO_NOTE), 0., tall, width, quiet)
            } else {
                m.flow(blocks, 0., tall, width, ink)
            };
        }
        Self {
            index,
            size: (width, tall),
            items: m.items,
            ground: None,
            scale: 1.,
            clipped: false,
            small_diagram: false,
            links: m.links,
            videos: m.videos,
            lines: m.lines,
        }
    }

    /// The pictures it draws.
    pub(super) fn pictures(&self) -> impl Iterator<Item = &Source> {
        self.items.iter().filter_map(|item| match item {
            Item::Picture { source, .. } => Some(source),
            _ => None,
        })
    }

    /// Text that leaves its box, with how far it goes.
    pub fn strays(&self) -> Vec<(String, f32)> {
        self.items
            .iter()
            .filter_map(|item| match item {
                Item::Text(line) => Some((line.text.to_string(), line.x + line.width - line.edge)),
                _ => None,
            })
            .filter(|(_, over)| *over > 0.5)
            .collect()
    }
}

fn crusted(block: &Block) -> bool {
    matches!(
        block,
        Block::Cards(_) | Block::Callout(..) | Block::Image { framed: true, .. }
    )
}

impl Measure<'_> {
    fn s(&self, value: f32) -> f32 {
        value * self.k
    }

    /// Lays the slide out from `down` below the top padding and returns its height.
    fn place(&mut self, slide: &Slide, down: f32) -> f32 {
        self.items.clear();
        self.links.clear();
        self.videos.clear();
        self.lines.clear();
        self.pictures = false;
        self.small = false;
        let width = match slide.layout {
            Layout::Title => TITLE_TEXT,
            _ => WIDTH - 2. * SIDE,
        };
        let ink = Ink::new(slide.layout);
        self.flow(&slide.blocks, SIDE, TOP + down, width, ink)
    }

    fn gap(&self, above: &Block, below: &Block, ink: Ink) -> f32 {
        let gap = match (above, below) {
            (Block::Text(Kind::Heading(_), _), _) if ink.card => 10.,
            (Block::Text(Kind::Heading(1 | 2), _), _) => match ink.layout {
                Layout::Title => 28.,
                Layout::Statement => 34.,
                _ if matches!(below, Block::Image { .. } | Block::Video(_)) => 24.,
                _ => 40.,
            },
            (Block::Text(Kind::Heading(_), _), _) => 10.,
            (_, Block::Text(Kind::Caption, _)) => 30.,
            (Block::Callout(..), Block::Callout(..)) => 32.,
            (_, Block::Text(Kind::Note, _)) if crusted(above) => 52.,
            (_, Block::Text(Kind::Note, _)) if !ink.card => 44.,
            _ if ink.card => 12.,
            _ if crusted(above) => 44.,
            (Block::Text(Kind::Body, _), Block::Text(Kind::Body, _)) => ink.apart,
            _ => 32.,
        };
        self.s(gap)
    }

    fn flow(&mut self, blocks: &[Block], x: f32, y: f32, width: f32, ink: Ink) -> f32 {
        let mut at = y;
        for (i, block) in blocks.iter().enumerate() {
            if i > 0 {
                at += self.gap(&blocks[i - 1], block, ink);
            }
            at += self.block(block, x, at, width, ink);
        }
        at - y
    }

    fn fill(&mut self, at: Rect, colour: u32, radius: f32) -> usize {
        self.items.push(Item::Fill {
            at,
            colour: rgb(colour).into(),
            radius,
        });
        self.items.len() - 1
    }

    /// Sets the height of a fill placed before its contents were measured.
    fn stretch(&mut self, index: usize, height: f32) {
        if let Item::Fill { at, .. } = &mut self.items[index] {
            at.h = height;
        }
    }

    /// Places contents on a padded block with a crust and returns its fills and height.
    fn raised(
        &mut self,
        blocks: &[Block],
        at: (f32, f32, f32),
        pad: (f32, f32, f32),
        colours: (u32, u32, f32),
        ink: Ink,
    ) -> ([usize; 2], f32) {
        let (x, y, w) = at;
        let (top, side, bottom) = (self.s(pad.0), self.s(pad.1), self.s(pad.2));
        let (face, edge, depth) = colours;
        let radius = self.s(6.);
        let rect = |y| Rect { x, y, w, h: 0. };
        let crust = self.fill(rect(y + self.s(depth)), edge, radius);
        let block = self.fill(rect(y), face, radius);
        let inner = (w - 2. * side).max(1.);
        let height = top + self.flow(blocks, x + side, y + top, inner, ink) + bottom;
        self.stretch(crust, height);
        self.stretch(block, height);
        ([crust, block], height)
    }

    fn block(&mut self, block: &Block, x: f32, y: f32, width: f32, ink: Ink) -> f32 {
        match block {
            Block::Text(kind, cell) => self.styled(*kind, cell, x, y, width, ink),
            Block::List(first, items) => self.list(*first, items, x, y, width, ink),
            Block::Table(rows) => self.table(rows, x, y, width, ink),
            Block::Code(code) => self.code(code, x, y, width, None, 1.),
            Block::Quote(inner) => {
                let ink = Ink {
                    text: theme::ON_KEY,
                    ..ink.block(false, false)
                };
                let colours = (theme::SHELL, theme::SHELL, 0.);
                self.raised(inner, (x, y, width), (24., 32., 26.), colours, ink)
                    .1
            }
            Block::Callout(tone, inner) => {
                let edge = match tone {
                    Tone::Plain => GREY,
                    Tone::Good => theme::GREEN,
                    Tone::Warn => theme::GOLD,
                };
                let ink = ink.block(false, false);
                let at = (x, y, width);
                self.raised(inner, at, (20., 30., 24.), (BLOCK, edge, 9.), ink)
                    .1
            }
            Block::Cards(cards) => self.cards(cards, x, y, width, ink),
            Block::Columns(columns) => {
                let gap = self.s(48.);
                let shares: f32 = columns.iter().map(|(share, _)| share).sum();
                let room = width - gap * columns.len().saturating_sub(1) as f32;
                let (mut left, mut height) = (x, 0f32);
                for (share, inner) in columns {
                    let w = (room * share / shares).max(1.);
                    height = height.max(self.flow(inner, left, y, w, ink));
                    left += w + gap;
                }
                height
            }
            Block::Image { src, alt, framed } => {
                let source = Source::File(src.clone());
                self.image(source, alt, *framed, x, y, width)
            }
            Block::Diagram { source, .. } => self.diagram(source, x, y, width, ink),
            Block::Video(src) => {
                self.videos.push(src.clone());
                self.notice(words::VIDEO, "", x, y, width)
            }
            Block::Foreign => self.notice(words::FOREIGN, "", x, y, width),
        }
    }

    fn styled(&mut self, kind: Kind, cell: &Cell, x: f32, y: f32, width: f32, ink: Ink) -> f32 {
        let (strong, body) = (rgb(ink.strong).into(), rgb(ink.text).into());
        let muted = rgb(ink.muted).into();
        let heading = |size, height| Type {
            face: Face::Heading,
            size,
            height,
            ink: strong,
        };
        let plain = |size, height, ink| Type {
            face: Face::Body,
            size,
            height,
            ink,
        };
        let (kind, width) = match (ink.layout, kind) {
            (Layout::Title, Kind::Heading(1)) => (heading(92., 94.), width),
            (Layout::Title, Kind::Heading(2) | Kind::Body) => {
                (plain(34., 46., muted), width.min(640.))
            }
            (Layout::Statement, Kind::Heading(1 | 2)) => (heading(112., 112.), width.min(1020.)),
            (Layout::Statement, Kind::Body) => (plain(38., 50., body), width),
            (_, Kind::Heading(_)) if ink.card => (heading(38., 46.), width),
            (_, Kind::Heading(1 | 2)) => (heading(66., 72.), width),
            (_, Kind::Heading(3)) => (heading(38., 46.), width),
            (_, Kind::Heading(_)) => (heading(32., 42.), width),
            (_, Kind::Body) if ink.card => (plain(30., 42., body), width),
            (_, Kind::Body) => (plain(37., ink.leading, body), width),
            (_, Kind::Note) => (plain(30., 42., muted), width),
            (_, Kind::Caption) => (plain(29., 38., muted), width),
        };
        self.text(cell, kind, (x, y, width), Align::Left, ink)
    }

    fn font(&self, face: Face) -> Font {
        match face {
            Face::Body => body_font(),
            Face::Medium => Font {
                weight: FontWeight::MEDIUM,
                ..body_font()
            },
            Face::Heading => theme::heading_font(),
            Face::Mono => theme::mono_font(),
        }
    }

    fn runs(&self, cell: &Cell, range: Range<usize>, style: Type, ink: Ink) -> Vec<TextRun> {
        let font = self.font(style.face);
        let link = cell.links.iter().any(|(r, _)| r.contains(&range.start));
        let base = TextRun {
            len: 0,
            font,
            color: if link {
                rgb(ink.link).into()
            } else {
                style.ink
            },
            background_color: None,
            underline: (link && ink.link == ink.strong).then(|| UnderlineStyle {
                thickness: px(2.),
                ..Default::default()
            }),
            strikethrough: None,
        };
        let mut runs = Vec::new();
        let mut at = range.start;
        let mut push = |to: usize, run: &TextRun| {
            if to > at {
                runs.push(TextRun {
                    len: to - at,
                    ..run.clone()
                });
                at = to;
            }
        };
        for (r, mark) in &cell.emphasis {
            let (from, to) = (r.start.max(range.start), r.end.min(range.end));
            if from >= to {
                continue;
            }
            push(from, &base);
            let mut run = base.clone();
            if let Some(weight) = mark.font_weight {
                run.font.weight = run.font.weight.0.max(weight.0).into();
                if !link && !matches!(style.face, Face::Mono) {
                    run.color = rgb(ink.strong).into();
                }
            }
            if let Some(slant) = mark.font_style {
                run.font.style = slant;
            }
            if mark.strikethrough.is_some() {
                run.strikethrough = Some(StrikethroughStyle {
                    thickness: px(2.),
                    ..Default::default()
                });
            }
            if mark.underline.is_some() {
                run.underline = Some(UnderlineStyle {
                    thickness: px(2.),
                    ..Default::default()
                });
            }
            push(to, &run);
        }
        push(range.end, &base);
        runs
    }

    fn shaped(&self, text: &str, runs: &[TextRun], size: f32) -> f32 {
        let line = self
            .system
            .layout_line(text.to_owned(), px(size), runs, None);
        f32::from(line.width)
    }

    /// The parts of a range that are drawn apart: emoji, and links.
    fn parts<'t>(
        cell: &'t Cell,
        range: Range<usize>,
    ) -> impl Iterator<Item = (Range<usize>, bool)> + 't {
        let text = &cell.text[range.clone()];
        let mut cuts = Vec::new();
        let mut plain = range.start;
        if !text.is_ascii() {
            for (i, cluster) in text.grapheme_indices(true) {
                if svg::is_emoji(cluster) {
                    let from = range.start + i;
                    if plain < from {
                        cuts.push((plain..from, false));
                    }
                    plain = from + cluster.len();
                    cuts.push((from..plain, true));
                }
            }
        }
        if plain < range.end {
            cuts.push((plain..range.end, false));
        }
        cuts.into_iter().flat_map(|(part, emoji)| {
            let mut pieces = Vec::new();
            let mut at = part.start;
            if !emoji {
                for edge in cell.links.iter().flat_map(|(r, _)| [r.start, r.end]) {
                    if edge > at && edge < part.end {
                        pieces.push((at..edge, false));
                        at = edge;
                    }
                }
            }
            pieces.push((at..part.end, emoji));
            pieces
        })
    }

    fn advance(&self, cell: &Cell, range: Range<usize>, style: Type, ink: Ink) -> f32 {
        Self::parts(cell, range)
            .map(|(part, emoji)| {
                if emoji {
                    return EMOJI * style.size;
                }
                let runs = self.runs(cell, part.clone(), style, ink);
                self.shaped(&cell.text[part], &runs, style.size)
            })
            .sum()
    }

    /// Breaks a cell into lines at `at`, which is a left edge, a top and a width.
    fn text(
        &mut self,
        cell: &Cell,
        style: Type,
        at: (f32, f32, f32),
        align: Align,
        ink: Ink,
    ) -> f32 {
        let (x, y, width) = at;
        let style = Type {
            size: self.s(style.size),
            height: self.s(style.height),
            ..style
        };
        let code = Type {
            face: Face::Mono,
            size: style.size * 27. / 37.,
            ink: rgb(0xdee3f9).into(),
            ..style
        };
        let pad = self.s(CODE_PAD);
        let advance =
            |range, mono| px(self.advance(cell, range, if mono { code } else { style }, ink));
        let broken = |width: f32| wrap(cell, px(width), px(pad), &[], advance);
        let count = |pieces: &[_]| {
            pieces
                .last()
                .map_or(1, |p: &crate::markdown::layout::Piece| p.line + 1)
        };
        let mut pieces = broken(width);
        let lines = count(&pieces);
        // Headings share their words evenly between the lines.
        if matches!(style.face, Face::Heading) && lines > 1 {
            let (mut narrow, mut wide) = (width / lines as f32 * 0.5, width);
            while wide - narrow > 2. {
                let half = (narrow + wide) / 2.;
                let tried = broken(half);
                let whole = tried
                    .iter()
                    .all(|p| f32::from(advance(p.range.clone(), p.code)) <= half);
                if whole && count(&tried) == lines {
                    wide = half;
                    pieces = tried;
                } else {
                    narrow = half;
                }
            }
        }
        let font = self.system.resolve_font(&self.font(style.face));
        let up = f32::from(self.system.ascent(font, px(style.size)));
        let below = f32::from(self.system.descent(font, px(style.size))).abs();
        let rise = (style.height - up - below) / 2. + up;
        let edge = x + width;
        for line in 0..lines {
            let row = || pieces.iter().filter(|p| p.line == line);
            let top = y + line as f32 * style.height;
            let baseline = top + rise;
            let used: f32 = row()
                .map(|p| {
                    let (style, inset) = if p.code {
                        (code, 2. * pad)
                    } else {
                        (style, 0.)
                    };
                    self.advance(cell, p.range.clone(), style, ink) + inset
                })
                .sum();
            let mut left = match align {
                Align::Left => x,
                Align::Center => x + (width - used) / 2.,
                Align::Right => x + width - used,
            };
            let mut words = String::new();
            for piece in row() {
                let range = piece.range.clone();
                words.push_str(&cell.text[range.clone()]);
                if !piece.code {
                    left += self.put(cell, range, (left, baseline, edge), style, ink);
                    continue;
                }
                let inside = self.advance(cell, range.clone(), code, ink);
                let at = Rect {
                    x: left,
                    y: baseline - code.size * 1.02 - self.s(2.),
                    w: inside + 2. * pad,
                    h: code.size * 1.32 + self.s(6.),
                };
                self.fill(at, ink.code, self.s(4.));
                self.put(cell, range, (left + pad, baseline, edge), code, ink);
                left += at.w;
            }
            self.lines.push(words);
        }
        lines as f32 * style.height
    }

    /// Places a range on its baseline and returns its width. `at` ends with the box's right edge.
    fn put(
        &mut self,
        cell: &Cell,
        range: Range<usize>,
        at: (f32, f32, f32),
        style: Type,
        ink: Ink,
    ) -> f32 {
        let (x, baseline, edge) = at;
        let mut left = x;
        for (part, emoji) in Self::parts(cell, range) {
            let runs = self.runs(cell, part.clone(), style, ink);
            let text = &cell.text[part.clone()];
            let width = if emoji {
                EMOJI * style.size
            } else {
                self.shaped(text, &runs, style.size)
            };
            if let Some((_, url)) = cell.links.iter().find(|(r, _)| r.contains(&part.start)) {
                let hit = Rect {
                    x: left,
                    y: baseline - style.size,
                    w: width,
                    h: style.size * 1.3,
                };
                self.links.push((hit, url.clone()));
            }
            self.items.push(if emoji {
                Item::Picture {
                    at: Rect {
                        x: left,
                        y: baseline - EMOJI_RISE * style.size,
                        w: width,
                        h: width,
                    },
                    source: Source::Emoji(text.into(), style.size.round() as u32),
                    radius: 0.,
                }
            } else {
                Item::Text(Line {
                    x: left,
                    baseline,
                    width,
                    size: style.size,
                    text: text.to_owned().into(),
                    runs,
                    edge,
                })
            });
            left += width;
        }
        left - x
    }

    fn list(
        &mut self,
        first: Option<u64>,
        items: &[Vec<Block>],
        x: f32,
        y: f32,
        width: f32,
        ink: Ink,
    ) -> f32 {
        let (size, height, gap) = if ink.card {
            (30., 42., 10.)
        } else {
            (37., ink.leading, 26.)
        };
        let style = Type {
            face: Face::Body,
            size,
            height,
            ink: rgb(ink.muted).into(),
        };
        let number = |i: usize| {
            let mut cell = Cell::default();
            cell.push(&format!("{}.", first.unwrap_or(1) + i as u64), 0..0);
            cell
        };
        let mut indent = self.s(46.) * size / 37.;
        if first.is_some() {
            let last = number(items.len().saturating_sub(1));
            let scaled = Type {
                size: self.s(size),
                ..style
            };
            let widest = self.advance(&last, 0..last.text.len(), scaled, ink);
            indent = indent.max(widest + self.s(16.));
        }
        let mut at = y;
        for (i, item) in items.iter().enumerate() {
            if i > 0 {
                at += self.s(gap);
            }
            if first.is_some() {
                let place = (x, at, indent);
                self.text(&number(i), style, place, Align::Left, ink);
            } else {
                let side = self.s(16.) * size / 37.;
                let bullet = Rect {
                    x: x + self.s(2.),
                    y: at + (self.s(height) - side) / 2. + self.s(0.5),
                    w: side,
                    h: side,
                };
                self.fill(bullet, ink.bullet, 0.);
            }
            let inner = (width - indent).max(1.);
            let mut below = at;
            for (j, block) in item.iter().enumerate() {
                if j > 0 {
                    below += self.s(if matches!(block, Block::List(..)) {
                        14.
                    } else {
                        gap
                    });
                }
                below += self.block(block, x + indent, below, inner, ink);
            }
            at = below.max(at + self.s(height));
        }
        at - y
    }

    fn table(&mut self, rows: &[Row], x: f32, y: f32, width: f32, ink: Ink) -> f32 {
        let style = |head: bool| Type {
            face: if head { Face::Medium } else { Face::Body },
            size: if head { 28. } else { 36. },
            height: 50.,
            ink: rgb(if head { ink.muted } else { ink.text }).into(),
        };
        let columns = rows.iter().map(|r| r.cells.len()).max().unwrap_or(0);
        let gap = self.s(32.);
        let room = width - gap * columns.saturating_sub(1) as f32;
        let mut natural = vec![0f32; columns];
        for row in rows {
            for (j, (cell, _)) in row.cells.iter().enumerate() {
                let mut style = style(row.head);
                style.size = self.s(style.size);
                let wide = self.advance(cell, 0..cell.text.len(), style, ink);
                let pads = 2. * self.s(CODE_PAD) * cell.code.len() as f32;
                natural[j] = natural[j].max(wide + pads + 1.);
            }
        }
        let widths = shares(&natural, room);
        let mut at = y;
        for (i, row) in rows.iter().enumerate() {
            let head = row.head;
            let (above, below) = if head { (0., 14.) } else { (12., 13.) };
            if i > 0 {
                let line = Rect {
                    x,
                    y: at,
                    w: width,
                    h: self.s(2.),
                };
                self.items.push(Item::Fill {
                    at: line,
                    colour: Hsla::from(rgb(0xffffff)).opacity(0.09),
                    radius: 0.,
                });
                at += self.s(2.);
            }
            at += self.s(above);
            let (mut left, mut tall) = (x, 0f32);
            for (j, (cell, align)) in row.cells.iter().enumerate() {
                let place = (left, at, widths[j]);
                tall = tall.max(self.text(cell, style(head), place, *align, ink));
                left += widths[j] + gap;
            }
            at += tall + self.s(below);
        }
        at - y
    }

    /// Long lines shrink a little, then break anywhere, so none are lost.
    fn code(
        &mut self,
        code: &str,
        x: f32,
        y: f32,
        width: f32,
        most: Option<f32>,
        opacity: f32,
    ) -> f32 {
        const LEAST: f32 = 20. / 28.;
        let (side, top, bottom) = (self.s(32.), self.s(28.), self.s(30.));
        let inner = (width - 2. * side).max(1.);
        let ink = Ink::new(Layout::Content);
        let mut style = Type {
            face: Face::Mono,
            size: self.s(28.),
            height: self.s(48.),
            ink: Hsla::from(rgb(theme::TEXT)).opacity(opacity),
        };
        let cells: Vec<Cell> = code
            .lines()
            .map(|line| {
                let mut cell = Cell::default();
                cell.push(&line.replace('\t', "    "), 0..0);
                cell
            })
            .collect();
        let widest = cells
            .iter()
            .map(|cell| self.advance(cell, 0..cell.text.len(), style, ink))
            .fold(0., f32::max);
        let shrink = (inner / widest.max(1.)).clamp(LEAST, 1.) * 0.999;
        style.size *= shrink;
        style.height *= shrink;
        let font = self.system.resolve_font(&self.font(style.face));
        let up = f32::from(self.system.ascent(font, px(style.size)));
        let below = f32::from(self.system.descent(font, px(style.size))).abs();
        let rise = (style.height - up - below) / 2. + up;
        let radius = self.s(5.);
        let rect = |y| Rect {
            x,
            y,
            w: width,
            h: 0.,
        };
        let shade = self.fill(rect(y), 0x070910, radius);
        let well = self.fill(rect(y + self.s(6.)), 0x0e1019, radius);
        let rows = most.map_or(usize::MAX, |most| {
            ((most - top - bottom) / style.height).floor().max(1.) as usize
        });
        let mut row = 0;
        'code: for cell in &cells {
            let mut start = 0;
            loop {
                if row == rows {
                    break 'code;
                }
                let rest = start..cell.text.len();
                let mut end = rest.end;
                if self.advance(cell, rest.clone(), style, ink) > inner {
                    let mut used = 0.;
                    for (i, cluster) in cell.text[rest.clone()].grapheme_indices(true) {
                        let part = start + i..start + i + cluster.len();
                        used += self.advance(cell, part.clone(), style, ink);
                        if used > inner && i > 0 {
                            end = part.start;
                            break;
                        }
                    }
                }
                let baseline = y + top + row as f32 * style.height + rise;
                self.lines.push(cell.text[start..end].to_owned());
                let at = (x + side, baseline, x + side + inner);
                self.put(cell, start..end, at, style, ink);
                row += 1;
                start = end;
                if start == cell.text.len() {
                    break;
                }
            }
        }
        let height = top + row.max(1) as f32 * style.height + bottom;
        self.stretch(shade, height);
        self.stretch(well, height - self.s(6.));
        height
    }

    /// Up to four cards stand in a row.
    fn cards(&mut self, cards: &[(bool, Vec<Block>)], x: f32, y: f32, width: f32, ink: Ink) -> f32 {
        let gap = self.s(28.);
        let across = cards.len().div_ceil(cards.len().div_ceil(4).max(1)).max(1);
        let w = (width - gap * (across - 1) as f32) / across as f32;
        let mut at = y;
        for (i, row) in cards.chunks(across).enumerate() {
            if i > 0 {
                at += self.s(38.);
            }
            let mut fills = Vec::new();
            let mut tall = 0f32;
            for (j, (hot, inner)) in row.iter().enumerate() {
                let left = x + j as f32 * (w + gap);
                let colours = if *hot {
                    (theme::PEACH, HOT_CRUST, 10.)
                } else {
                    (BLOCK, theme::WELL_DEEP, 10.)
                };
                let ink = ink.block(true, *hot);
                let (made, height) =
                    self.raised(inner, (left, at, w), (28., 32., 32.), colours, ink);
                fills.extend(made);
                tall = tall.max(height);
            }
            for fill in fills {
                self.stretch(fill, tall);
            }
            at += tall;
        }
        at - y
    }

    fn image(
        &mut self,
        source: Source,
        alt: &str,
        framed: bool,
        x: f32,
        y: f32,
        width: f32,
    ) -> f32 {
        self.pictures = true;
        match (self.extent)(&source) {
            Extent::Ready {
                width: w,
                height: h,
                ..
            } => {
                let fit = (width / w).min(self.cap / h).min(1.);
                let at = Rect {
                    x,
                    y,
                    w: w * fit,
                    h: h * fit,
                };
                let radius = self.s(6.);
                if framed {
                    let crust = Rect {
                        y: y + self.s(10.),
                        ..at
                    };
                    self.fill(crust, PICTURE_CRUST, radius);
                }
                self.items.push(Item::Picture { at, source, radius });
                at.h
            }
            Extent::Failed(reason) => self.notice(&reason, alt, x, y, width),
            Extent::Waiting | Extent::Hidden => self.notice(words::LOADING, alt, x, y, width),
        }
    }

    fn diagram(&mut self, source: &str, x: f32, y: f32, width: f32, ink: Ink) -> f32 {
        self.pictures = true;
        let key = Source::Diagram(source.to_owned());
        match (self.extent)(&key) {
            Extent::Ready {
                width: w,
                height: h,
                text,
            } => {
                // Grey lines are too faint on the other grounds.
                let pad = if ink.bullet == GREY { 0. } else { self.s(28.) };
                let fit = ((width - 2. * pad) / w)
                    .min((self.cap - 2. * pad).max(1.) / h)
                    .min(DIAGRAM_GROWTH);
                self.small |= text.is_some_and(|size| size * fit < LEAST_DIAGRAM_TEXT);
                let at = Rect {
                    x: x + pad,
                    y: y + pad,
                    w: w * fit,
                    h: h * fit,
                };
                let tall = at.h + 2. * pad;
                if pad > 0. {
                    let ground = Rect {
                        x,
                        y,
                        w: at.w + 2. * pad,
                        h: tall,
                    };
                    self.fill(ground, GROUND, self.s(6.));
                }
                self.items.push(Item::Picture {
                    at,
                    source: key,
                    radius: 0.,
                });
                tall
            }
            Extent::Failed(reason) => {
                let mut cell = Cell::default();
                cell.push(&reason, 0..0);
                let above = self.styled(Kind::Note, &cell, x, y, width, ink) + self.s(16.);
                let most = (self.cap - above).max(0.);
                above + self.code(source, x, y + above, width, Some(most), 1.)
            }
            Extent::Hidden => self.notice(words::NO_DIAGRAM, "", x, y, width),
            Extent::Waiting => self.code(source, x, y, width, Some(self.cap), 0.5),
        }
    }

    /// Stands in for something the slide cannot show.
    fn notice(&mut self, reason: &str, detail: &str, x: f32, y: f32, width: f32) -> f32 {
        let text = |kind, text: &str| {
            let mut cell = Cell::default();
            cell.push(text, 0..0);
            Block::Text(kind, cell)
        };
        let mut blocks = vec![text(Kind::Body, reason)];
        if !detail.is_empty() {
            blocks.push(text(Kind::Note, detail));
        }
        let ink = Ink::new(Layout::Content).block(true, false);
        let colours = (theme::SHELL, theme::SHELL, 0.);
        self.raised(&blocks, (x, y, width), (40., 40., 42.), colours, ink)
            .1
    }

    fn page_number(&self, number: usize, ink: Hsla) -> Item {
        let mut font = theme::mono_font();
        font.weight = FontWeight::MEDIUM;
        let text = number.to_string();
        let runs = vec![TextRun {
            len: text.len(),
            font: font.clone(),
            color: ink,
            background_color: None,
            underline: None,
            strikethrough: None,
        }];
        let width = self.shaped(&text, &runs, 20.);
        let font = self.system.resolve_font(&font);
        let up = f32::from(self.system.ascent(font, px(20.)));
        let below = f32::from(self.system.descent(font, px(20.))).abs();
        let edge = WIDTH - 44.;
        Item::Text(Line {
            x: edge - width,
            baseline: HEIGHT - 34. - 24. + (24. - up - below) / 2. + up,
            width,
            size: 20.,
            text: text.into(),
            runs,
            edge,
        })
    }
}

/// Column widths that fill the room. Narrow columns keep their natural width
/// when the text has to wrap.
fn shares(natural: &[f32], room: f32) -> Vec<f32> {
    let total: f32 = natural.iter().sum();
    if total <= room {
        let grow = room / total.max(1.);
        return natural.iter().map(|w| w * grow).collect();
    }
    let mut order: Vec<_> = (0..natural.len()).collect();
    order.sort_by(|a, b| natural[*a].total_cmp(&natural[*b]));
    let mut widths = vec![0.; natural.len()];
    let mut left = room;
    for (i, &column) in order.iter().enumerate() {
        let fair = left / (order.len() - i) as f32;
        widths[column] = natural[column].min(fair).max(1.);
        left -= widths[column];
    }
    widths
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use gpui::HeadlessAppContext;
    use gpui_renderer_wgpu::CosmicTextSystem;

    /// Real shaping, with only the fonts that the test names.
    fn system() -> (HeadlessAppContext, Arc<TextSystem>) {
        let platform = Arc::new(CosmicTextSystem::new_without_system_fonts("Inter"));
        let mut cx = HeadlessAppContext::new(platform);
        let system = cx.update(|cx| cx.text_system().clone());
        let fonts = [
            include_bytes!("../../assets/fonts/Inter-Regular.ttf").as_slice(),
            include_bytes!("../../assets/fonts/Inter-Medium.ttf"),
            include_bytes!("../../assets/fonts/Inter-SemiBold.ttf"),
            include_bytes!("../../assets/fonts/SpaceGrotesk-Bold.ttf"),
            include_bytes!("../../assets/fonts/JetBrainsMono-Regular.ttf"),
            include_bytes!("../../assets/fonts/JetBrainsMono-Medium.ttf"),
            include_bytes!("../../tests/fixtures/fallback/TestSans.ttf"),
        ];
        system
            .add_fonts(fonts.into_iter().map(Into::into).collect())
            .unwrap();
        (cx, system)
    }
    fn lay(
        text: &str,
        system: &Arc<TextSystem>,
        extent: &dyn Fn(&Source) -> Extent,
    ) -> SlideLayout {
        SlideLayout::new(&Deck::parse(text), 0, extent, system)
    }
    fn none(_: &Source) -> Extent {
        Extent::Waiting
    }
    fn pictures(layout: &SlideLayout) -> Vec<(Rect, Source)> {
        let found = layout.items.iter().filter_map(|item| match item {
            Item::Picture { at, source, .. } => Some((*at, source.clone())),
            _ => None,
        });
        found.collect()
    }

    // Catches a title slide with no object, or one that moves over the words.
    #[test]
    fn a_title_slide_holds_one_object_clear_of_its_words() {
        let (_cx, system) = system();
        let title = "word ".repeat(40);
        let text = format!("<!-- _class: title -->\n\n# {title}\n\nA quiet line under it\n");
        let layout = lay(&text, &system, &none);
        let objects: Vec<_> = layout
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Object { at, .. } => Some(*at),
                _ => None,
            })
            .collect();
        let square = Rect {
            x: 816.,
            y: 173.,
            w: 360.,
            h: 360.,
        };
        assert_eq!(objects, [square]);
        let mut lines = 0;
        for item in &layout.items {
            if let Item::Text(line) = item {
                lines += 1;
                assert!(line.x + line.width <= square.x - 52., "{}", line.text);
            }
        }
        assert!(lines > 2);
    }

    // A font whose widths did not scale would push a line out of its box in a thumbnail.
    #[test]
    fn lines_break_alike_at_every_width() {
        let (_cx, system) = system();
        let text = "## Ship 🚀 the refund queue 服务 before the end of March 👨‍👩‍👧 for everyone\n\n\
            - Joined 👨‍👩‍👧 and 👍🏽 stay whole beside **strong words** and `code.go` in one long line that wraps\n\
            - 服务 and English 服务 share a line with 🇪🇸 1️⃣ ❤️ and enough words to need another one\n\n\
            A | B\n--|--:\nA longer cell that has to wrap because it says far too much for one line | 12 🚀\n";
        let layout = lay(text, &system, &none);
        assert!(layout.strays().is_empty(), "{:?}", layout.strays());
        let joined: Vec<_> = pictures(&layout)
            .into_iter()
            .map(|(_, source)| match source {
                Source::Emoji(cluster, _) => cluster,
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(joined, ["🚀", "👨‍👩‍👧", "👨‍👩‍👧", "👍🏽", "🇪🇸", "1️⃣", "❤️", "🚀"]);
        assert!(layout.lines.len() >= 8, "{:?}", layout.lines);
        let window = WindowTextSystem::new(system.clone());
        for width in [172., 552., 1440., 2560.] {
            let k = width / WIDTH;
            for item in &layout.items {
                let Item::Text(line) = item else { continue };
                let shaped =
                    window.layout_line(line.text.clone(), px(line.size * k), &line.runs, None);
                let drawn = f32::from(shaped.width) / k;
                assert!(
                    (drawn - line.width).abs() < 0.5,
                    "{} at {width}: {drawn}",
                    line.text
                );
            }
        }
    }

    // The words after a character that no font has must still be drawn.
    #[test]
    fn a_character_no_font_has_leaves_the_rest_of_its_line() {
        let (_cx, system) = system();
        let layout = lay("Before \u{10fffd} after 语 end", &system, &none);
        let Item::Text(line) = &layout.items[0] else {
            panic!()
        };
        let shaped = WindowTextSystem::new(system).layout_line(
            line.text.clone(),
            px(line.size),
            &line.runs,
            None,
        );
        let drawn = |at: usize| {
            let glyphs = shaped.runs.iter().flat_map(|run| run.glyphs.iter());
            glyphs.filter(|g| g.index == at).any(|g| g.id.0 != 0)
        };
        for (at, _) in line.text.match_indices(|c: char| c.is_ascii_alphabetic()) {
            assert!(drawn(at), "{at}");
        }
    }

    #[test]
    fn a_tall_slide_shrinks_in_steps_and_then_clips() {
        let (_cx, system) = system();
        for (bullets, scale, clipped) in [
            (6, 1., false),
            (7, 0.8, false),
            (8, 0.7, false),
            (9, 0.7, false),
            (10, 0.7, true),
        ] {
            let text = format!("## Heading\n\n{}", "- One line\n".repeat(bullets));
            let layout = lay(&text, &system, &none);
            assert_eq!(
                (layout.scale, layout.clipped),
                (scale, clipped),
                "{bullets}"
            );
        }
    }

    // Pictures give way first, so a caption never shrinks for a tall screenshot.
    #[test]
    fn a_picture_shrinks_into_the_room_the_text_leaves() {
        let (_cx, system) = system();
        let sized = |width, height, text| {
            move |_: &Source| Extent::Ready {
                width,
                height,
                text,
            }
        };
        let tall = lay(
            "## Tall\n\n![](a.png)\n\nBelow",
            &system,
            &sized(900., 2000., None),
        );
        let (at, _) = pictures(&tall)[0];
        assert_eq!(tall.scale, 1.);
        assert!((at.w / at.h - 0.45).abs() < 0.001);
        let below = tall.items.iter().rev().nth(1);
        let Some(Item::Text(line)) = below else {
            panic!()
        };
        assert!(
            line.baseline < HEIGHT - 76. && line.baseline > HEIGHT - 110.,
            "{}",
            line.baseline
        );

        let fence = "```d2\na -> b\n```";
        let small = lay(fence, &system, &sized(200., 80., Some(12.25)));
        let (at, _) = pictures(&small)[0];
        assert!((at.w - 200. * DIAGRAM_GROWTH).abs() < 0.01 && !small.small_diagram);
        let wide = lay(fence, &system, &sized(1112., 100., Some(12.25)));
        assert!(wide.small_diagram);
    }

    #[test]
    fn a_failed_picture_says_why_beside_its_alt_text() {
        let (_cx, system) = system();
        let gone = |_: &Source| Extent::Failed("Gone.".into());
        let layout = lay("![A chart](a.png)", &system, &gone);
        assert_eq!(layout.lines, ["Gone.", "A chart"]);
        let layout = lay("```d2\na -> b\n```", &system, &gone);
        assert_eq!(layout.lines, ["Gone.", "a -> b"]);
    }

    // GPUI's own fallback can draw an emoji in a font without colour.
    #[test]
    fn notes_draw_emoji_as_pictures_and_stay_inside_their_width() {
        let (_cx, system) = system();
        let text =
            "Smile 🚀 at the **front row** and wait\n\n- Then say `hello` ❤️ to everyone here";
        let blocks = super::super::deck::note(text);
        let notes = |title, note| SlideLayout::spoken(0, title, note, 200., &system);
        let layout = notes("A title 🚀 that wraps", Some(blocks.as_slice()));
        let found: Vec<_> = pictures(&layout).into_iter().map(|(_, s)| s).collect();
        let emoji = |text: &str, size| Source::Emoji(text.into(), size);
        assert_eq!(found, [emoji("🚀", 27), emoji("🚀", 20), emoji("❤️", 20)]);
        assert!(layout.strays().is_empty(), "{:?}", layout.strays());
        let lines = layout.lines.len() as f32;
        assert!(layout.size.1 > 31. * lines, "{:?}", layout.size);
        let empty = notes("Title", Some(&[]));
        assert_eq!(empty.lines, ["Title", words::NO_NOTE]);
        assert_eq!(empty.size, (200., 33. + 16. + 31.));
        let next = notes("Next 🚀", None);
        assert_eq!(pictures(&next)[0].1, emoji("🚀", 15));
    }

    #[test]
    fn long_code_and_words_break_inside_their_box() {
        let (_cx, system) = system();
        let text = format!(
            "<div class=\"cols\"><div>\n\n```\n{}\n```\n\n</div><div>\n\n{}\n\n</div></div>",
            "long_name(argument) ".repeat(9),
            "Donaudampfschifffahrtsgesellschaft".repeat(2)
        );
        let layout = lay(&text, &system, &none);
        assert!(layout.strays().is_empty(), "{:?}", layout.strays());
        let code: String = layout
            .lines
            .iter()
            .filter(|l| l.contains('('))
            .cloned()
            .collect();
        assert_eq!(code.matches("argument").count(), 9);
    }
}
