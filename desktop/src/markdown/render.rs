use super::*;
use crate::{
    commands::{Copied, Intent, web_address},
    pane::{Controls, Event, LinkTargets, MenuTarget},
    theme::*,
    ui::{self, Control, Tooltip},
};
use gpui::{
    AnyElement, App, AvailableSpace, Bounds, ClickEvent, Div, Element, ElementId, GlobalElementId,
    InspectorElementId, InteractiveText, LayoutId, MouseButton, Pixels, Role, Stateful, StyledText,
    TextStyle, UnderlineStyle, Window, div, prelude::*, px, rgb, size,
};

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Page {
    Brief(usize),
    Document(String, String),
}

fn listed_link(source: &str, url: &str, listed: impl Fn(&str) -> bool) -> Option<String> {
    use std::path::{Component, Path};
    let path = url.split('#').next()?;
    if path.is_empty() || path.contains(':') {
        return None;
    }
    let mut resolved = Path::new(source)
        .parent()
        .unwrap_or(Path::new(""))
        .to_owned();
    for component in Path::new(path).components() {
        match component {
            Component::Normal(name) => resolved.push(name),
            Component::CurDir => (),
            Component::ParentDir if resolved.pop() => (),
            _ => return None,
        }
    }
    let relative = resolved.to_str()?;
    if listed(relative) {
        Some(relative.to_owned())
    } else {
        listed(path).then(|| path.to_owned())
    }
}

#[test]
fn sibling_document_links_resolve_from_the_page_and_stay_on_the_list() {
    let source = "thoughts/shared/plans/P5.md";
    let target = "thoughts/shared/specs/S1.md";
    let listed = |p: &str| p == target || p == "specs/S1.md";
    assert_eq!(
        listed_link(source, "../specs/S1.md#notes", listed).as_deref(),
        Some(target)
    );
    assert_eq!(listed_link(source, target, listed).as_deref(), Some(target));
    assert_eq!(listed_link(source, "../specs/S2.md", listed), None);
    assert_eq!(listed_link(source, "../../../../specs/S1.md", listed), None);
    assert_eq!(
        listed_link(source, "https://example.test/a.md", |_| true),
        None
    );
}

#[derive(Default)]
pub(crate) struct Marks<'a> {
    pub hits: &'a [Range<usize>],
    pub active: Option<&'a Range<usize>>,
    pub selected: Range<usize>,
    pub pointed: bool,
    pub plan: bool,
    pub tight: bool,
    /// Whether the row is a line of a file, where comments are brighter than in a code block.
    pub file: bool,
    /// Whether the code block's delimiter shows above this row, and below it.
    pub joined: (bool, bool),
}

/// The parts of `range` outside `holes`, which are in order.
fn outside(range: &Range<usize>, holes: &[Range<usize>]) -> Vec<Range<usize>> {
    let mut parts = Vec::new();
    let mut start = range.start;
    for hole in holes {
        parts.push(start..hole.start.min(range.end));
        start = start.max(hole.end);
    }
    parts.push(start..range.end);
    parts.retain(|part| part.start < part.end);
    parts
}

impl Cell {
    /// GPUI merges overlapping colours in no fixed order, so these never overlap a match.
    fn inks(
        &self,
        hits: &[Range<usize>],
        selected: Option<&Range<usize>>,
        file: bool,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        let mut inks = Vec::new();
        for (range, token) in self.tokens.borrow().iter() {
            let ink = match token {
                Token::Comment if file => DIM,
                Token::Comment => CODE_COMMENT,
                Token::Keyword => CODE_KEYWORD,
                Token::String => CODE_STRING,
                Token::Constant => CODE_CONSTANT,
                Token::Type => CODE_TYPE,
            };
            for part in outside(range, hits) {
                let Some(selected) = selected.filter(|_| *token == Token::Comment) else {
                    inks.push((part, rgb(ink).into()));
                    continue;
                };
                let both = part.start.max(selected.start)..part.end.min(selected.end);
                for rest in outside(&part, std::slice::from_ref(selected)) {
                    inks.push((rest, rgb(ink).into()));
                }
                if both.start < both.end {
                    inks.push((both, rgb(CODE_COMMENT_SELECTED).into()));
                }
            }
        }
        inks
    }

    fn highlights(
        &self,
        marks: &Marks,
        links: Vec<(Range<usize>, HighlightStyle)>,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        let mut styles = self.emphasis.clone();
        styles.extend(links);
        let selected = self.project(&marks.selected);
        let hits: Vec<_> = marks
            .hits
            .iter()
            .filter_map(|hit| Some((hit, self.project(hit)?)))
            .collect();
        if !marks.pointed {
            let ranges: Vec<_> = hits.iter().map(|(_, range)| range.clone()).collect();
            styles.extend(self.inks(&ranges, selected.as_ref(), marks.file));
        }
        if let Some(selected) = selected {
            styles.push((
                selected,
                HighlightStyle {
                    background_color: Some(rgb(SELECTION).into()),
                    ..Default::default()
                },
            ));
        }
        let hits = hits
            .into_iter()
            .map(|(hit, range)| (range, ui::match_style(Some(hit) == marks.active)));
        gpui::combine_highlights(styles, hits).collect()
    }
}

pub(crate) const WELL_ABOVE: f32 = 12.;
const WELL_BELOW: f32 = 13.;
/// From a list item's square or number to its words.
const LIST_INDENT: f32 = 20.;
const COPY_RIGHT: f32 = 8.;
const COPY_WIDTH: f32 = 62.;

struct Column {
    cell: Rc<Cell>,
    outer: Stateful<Div>,
    layout: Layout,
    styles: Vec<(Range<usize>, HighlightStyle)>,
    tips: Rc<Vec<(Range<usize>, String)>>,
    icons: Vec<(usize, ui::TabIcon)>,
}

impl Column {
    fn text(&self, range: Range<usize>, height: Pixels) -> AnyElement {
        let start = range.start;
        let span = range.clone();
        let text = StyledText::new(self.cell.text[range.clone()].to_owned())
            .with_highlights(layout::highlights(&self.styles, range));
        self.layout.push(span, text.layout(), height);
        if self.tips.is_empty() {
            return text.into_any_element();
        }
        let hover = self.cell.hover.clone();
        let tips = self.tips.clone();
        let links = self.cell.clone();
        InteractiveText::new(("source-links", start), text)
            .on_hover(move |index, _, _, _| {
                hover
                    .set(index.is_some_and(|n| {
                        links.links.iter().any(|(r, _)| r.contains(&(start + n)))
                    }));
            })
            .tooltip(move |index, window, cx| {
                let (_, url) = tips.iter().find(|(r, _)| r.contains(&(start + index)))?;
                let tooltip = Tooltip::new(url.clone()).off_line(window);
                Some(cx.new(|_| tooltip).into())
            })
            .into_any_element()
    }
}

/// What a page's owner supplies to every row it draws.
pub(crate) struct Sheet<'a> {
    pub controls: &'a Controls,
    pub links: &'a LinkTargets,
    /// The document that relative links start from.
    pub source: &'a str,
    pub copied: Option<&'a Copied>,
    /// Whether the row's own controls work.
    pub interactive: bool,
    pub connected: bool,
}

impl Sheet<'_> {
    /// What a click on a link does, and the tooltip that says so.
    pub fn link(&self, page: &Page, url: &str) -> (Intent, String) {
        let path = listed_link(self.source, url, |path| self.links.has(path));
        let (action, label) = if let Some(path) = path {
            (Intent::Open(path), "Open document")
        } else if web_address(url) {
            (Intent::OpenLink(page.clone(), url.to_owned()), "Open link")
        } else {
            let copied = matches!(self.copied, Some(Copied::Link(address)) if address == url);
            (
                Intent::CopyAddress(page.clone(), url.to_owned()),
                if copied {
                    "Copied"
                } else {
                    "Copy link address"
                },
            )
        };
        (action, format!("{label} · {url}"))
    }
}

/// Lets the owner add behaviour to a cell, and an element that covers its row.
pub(crate) type Decorate<'a> = &'a dyn Fn(Div, &Rc<Cell>, &Layout) -> (Div, Option<AnyElement>);

pub(crate) fn page_row(
    sheet: &Sheet,
    page: Page,
    i: usize,
    block: &Block,
    line: Div,
    marks: Marks,
    decorate: Decorate,
) -> AnyElement {
    let brief = matches!(page, Page::Brief(_));
    let id = match &page {
        Page::Brief(_) => format!("brief-line-{i}"),
        Page::Document(id, _) => format!("document-{id}-{i}"),
    };
    let label = block
        .cells
        .iter()
        .map(|c| c.text.as_str())
        .collect::<Vec<_>>()
        .join("  ");
    let mut line = line
        .flex()
        .items_start()
        .min_w_0()
        .debug_selector(|| id.clone())
        .id(id)
        .aria_label(label)
        .role(if block.level > 0 {
            Role::Heading
        } else if block.marker.is_some() {
            Role::ListItem
        } else {
            Role::Paragraph
        })
        .when(marks.pointed, |d| d.aria_description("Agent pointed here"))
        .when(block.level > 0, |d| d.aria_level(block.level as usize));
    let mut body = div().flex().flex_1().min_w_0().items_start().ml(units(
        block.depth.saturating_sub(1).min(5) as f32 * LIST_INDENT,
    ));
    body = match (brief, block.level) {
        (_, 0) => body.when(block.depth > 0 && !marks.pointed, |d| {
            d.text_color(rgb(TEXT))
        }),
        _ if marks.tight => tight(heading_text(TASK_GROUP.apply(body))),
        (false, 1) => heading_text(READER_TITLE.apply(body)),
        (false, 2) => heading_text(READER_SECTION.apply(body)),
        _ => heading_text(READER_SUBHEADING.apply(body))
            .when(marks.plan, |d| d.text_color(rgb(PLAN))),
    };
    if block.quote {
        body = body
            .bg(rgb(SHELL))
            .px(units(16.))
            .py(units(GAP))
            .text_color(rgb(ON_KEY));
    }
    if block.well {
        let top = block.top && !marks.joined.0;
        let bottom = block.bottom && !marks.joined.1;
        let (above, below) = (
            if top { WELL_ABOVE } else { 0. },
            if bottom { WELL_BELOW } else { 0. },
        );
        let shade = gpui::BoxShadow::new(px(0.), px(2.), rgb(WELL_SHADE).into()).inset();
        body = CODE_BLOCK
            .apply(mono(body))
            .debug_selector(|| format!("code-row-{i}"))
            .bg(rgb(WELL))
            .text_color(rgb(if marks.pointed { BRIGHT } else { TEXT }))
            .pt(units(above))
            .pb(units(below))
            .pl(units(14.))
            .pr(units(if brief || sheet.interactive {
                COPY_RIGHT + COPY_WIDTH + 8.
            } else {
                14.
            }))
            .min_h(units(above + CODE_BLOCK.1 + below))
            .when(top, |d| d.rounded_t(units(2.)).shadow(vec![shade]))
            .when(bottom, |d| d.rounded_b(units(2.)));
    }
    if block.table_head {
        body = layout::HEADER
            .apply(body)
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(DIM))
            .pb(units(7.))
            .border_b_1()
            .border_color(rgb(0x4e536a));
    } else if block.table.is_some() {
        body = body
            .pt(units(9.))
            .pb(units(10.))
            .border_b_1()
            .border_color(rgb(0xffffff).opacity(0.07));
    }
    if let Some(done) = block.task {
        body = body.child(
            div()
                .pt(units(3.))
                .mr(units(GAP))
                .child(ui::checkbox(if done {
                    ui::TaskState::Done
                } else {
                    ui::TaskState::Open
                })),
        );
    } else if let Some(marker) = &block.marker {
        body = body.child(
            div()
                .min_w(units(LIST_INDENT))
                .flex_none()
                .text_color(rgb(DIM))
                .map(|d| {
                    if marker != BULLET {
                        return d.pr(units(GAP)).child(marker.clone());
                    }
                    // The space gives the square the height of the first line to sit in.
                    d.flex()
                        .items_center()
                        .pl(units(2.))
                        .child(" ")
                        .child(div().absolute().size(units(6.)).bg(rgb(LIST_SQUARE)))
                }),
        );
    }
    let measured = block.table.is_some()
        || block
            .cells
            .iter()
            .any(|c| !c.code.is_empty() || !c.links.is_empty());
    let mut columns = Vec::new();
    let mut reveal = None;
    for (j, cell) in block.cells.iter().enumerate() {
        let mut actions = Vec::new();
        let mut tips = Vec::new();
        let mut links = Vec::new();
        let mut icons = Vec::new();
        for (range, url) in &cell.links {
            let (action, tip) = sheet.link(&page, url);
            if let Intent::Open(path) = &action {
                let icon = sheet.links.icon(path);
                let start = range.end - cell.text[range.clone()].trim_start().len();
                if start < range.end {
                    icons.push((start, icon));
                }
            }
            actions.push(action);
            tips.push((range.clone(), tip));
            links.push((
                range.clone(),
                HighlightStyle {
                    color: Some(rgb(ACCENT_TEXT).into()),
                    underline: Some(UnderlineStyle {
                        thickness: px(1.),
                        color: Some(rgb(ACCENT_TEXT).opacity(0.4).into()),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            ));
        }
        let layout = Layout::default();
        let (column, cover) = decorate(div().min_w_0(), cell, &layout);
        reveal = reveal.or(cover);
        if !marks.pointed && !tips.is_empty() {
            line = line.aria_description(
                tips.iter()
                    .map(|(_, url)| url.as_str())
                    .collect::<Vec<_>>()
                    .join(", "),
            );
        }
        // GPUI retains a press by ID across document list changes.
        let targets = actions
            .iter()
            .map(|action| match action {
                Intent::Open(path) => Some(path),
                _ => None,
            })
            .collect::<Vec<_>>();
        let key = if tips.is_empty() {
            ElementId::from(("column", j))
        } else {
            ElementId::from(format!("source-links-{page:?}-{i}-{j}-{targets:?}"))
        };
        let mut column = column
            .id(key)
            .when(cell.hover.get(), |d| d.cursor_pointer());
        if !cell.links.is_empty() && sheet.controls.top {
            let hit = layout.clone();
            let links = cell.links.clone();
            let target = page.clone();
            let stamp = sheet.controls.stamp.clone();
            let sink = sheet.controls.sink.clone();
            let paths = actions
                .iter()
                .map(|action| match action {
                    Intent::Open(path) => Some(path.clone()),
                    _ => None,
                })
                .collect::<Vec<_>>();
            column = column.on_mouse_down(
                MouseButton::Right,
                move |e: &gpui::MouseDownEvent, w, cx| {
                    if let Ok(index) = hit.index_for_position(e.position)
                        && let Some(n) = links.iter().position(|(r, _)| r.contains(&index))
                    {
                        // Keeps focus in place until the menu has recorded where to return it.
                        w.prevent_default();
                        cx.stop_propagation();
                        let menu = Event::Menu {
                            stamp: stamp.clone(),
                            at: e.position,
                            on: MenuTarget::Link(
                                target.clone(),
                                links[n].1.clone(),
                                paths[n].clone(),
                            ),
                        };
                        sink(menu, w, cx);
                    }
                },
            );
            let web: Vec<_> = cell
                .links
                .iter()
                .zip(&actions)
                .filter(|(_, action)| matches!(action, Intent::OpenLink(..)))
                .map(|((range, _), _)| range.clone())
                .collect();
            let hit = layout.clone();
            column = column.on_mouse_down(MouseButton::Left, move |e, window, _| {
                // Opening a page leaves focus where it was.
                if let Ok(index) = hit.index_for_position(e.position)
                    && web.iter().any(|range| range.contains(&index))
                {
                    window.prevent_default();
                }
            });
            let layout = layout.clone();
            let ranges: Vec<_> = cell.links.iter().map(|(range, _)| range.clone()).collect();
            let page = page.clone();
            let stamp = sheet.controls.stamp.clone();
            let sink = sheet.controls.sink.clone();
            column = column.on_click(move |event: &ClickEvent, window, cx| {
                if let ClickEvent::Mouse(click) = event
                    && click.up.button == MouseButton::Left
                    && let Ok(start) = layout.index_for_position(click.down.position)
                    && let Ok(end) = layout.index_for_position(click.up.position)
                    && let Some(index) = ranges
                        .iter()
                        .position(|r| r.contains(&start) && r.contains(&end))
                    && (brief || start == end)
                {
                    let link = Event::Link {
                        stamp: stamp.clone(),
                        page: page.clone(),
                        intent: actions[index].clone(),
                    };
                    sink(link, window, cx);
                }
            });
        }
        let column = Column {
            cell: cell.clone(),
            outer: column,
            layout,
            styles: cell.highlights(&marks, links),
            tips: Rc::new(tips),
            icons,
        };
        if measured {
            columns.push(column);
        } else {
            let text = column.text(0..cell.text.len(), px(0.));
            body = body.child(column.outer.flex_1().child(text));
        }
    }
    if measured {
        body = body.child(Measured {
            columns: Some(columns),
            table: block.table.clone(),
        });
    }
    body = body.children(reveal);
    if block.copy.is_some() && sheet.interactive {
        let copied = matches!(sheet.copied, Some(Copied::Code(p,n)) if p == &page && *n == i);
        // A document names the key by the line that opens the block. A brief has dropped that line.
        let opened = i - usize::from(block.fenced && !brief);
        let key = Control::feedback(format!("copy-code-{opened}"), "Copy", "Copied", copied)
            .size(ui::KeySize::Small);
        body = body.child(
            div()
                .id(format!("code-{page:?}"))
                .absolute()
                // The next row paints over anything lower.
                .top(units(if marks.joined.0 { -6. } else { 6. }))
                .right(units(COPY_RIGHT))
                .child(
                    sheet
                        .controls
                        .bind(key, Intent::CopyCode(page, i), sheet.connected),
                ),
        );
    }
    line.child(body).into_any_element()
}

struct Measured {
    columns: Option<Vec<Column>>,
    table: Option<Rc<layout::Table>>,
}

struct Row {
    style: TextStyle,
    cells: Vec<(Rc<Cell>, Vec<usize>)>,
    table: Option<Rc<layout::Widths>>,
    line_height: Pixels,
}

impl Row {
    fn flow(
        &self,
        width: Pixels,
        window: &Window,
    ) -> (Pixels, Vec<(Pixels, Rc<Vec<layout::Piece>>)>, bool) {
        let widths = self.table.as_ref().map(|t| t.at(width)).unwrap_or_default();
        let stacked = widths.is_empty();
        let mut height = px(0.);
        let mut columns = Vec::new();
        for (i, (cell, marks)) in self.cells.iter().enumerate() {
            let width = widths.get(i).copied().unwrap_or(width);
            let pieces = cell.pieces(width, &self.style, window, marks);
            let h = self.line_height * pieces.last().map_or(1., |p| (p.line + 1) as f32);
            height = if stacked { height + h } else { height.max(h) };
            columns.push((width, pieces));
        }
        (height, columns, stacked)
    }
}

impl Element for Measured {
    type RequestLayoutState = Rc<Row>;
    type PrepaintState = AnyElement;
    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }
    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        _: &mut App,
    ) -> (LayoutId, Rc<Row>) {
        let style = window.text_style();
        let row = Rc::new(Row {
            table: self.table.as_ref().map(|table| table.widths(window)),
            cells: self
                .columns
                .as_ref()
                .unwrap()
                .iter()
                .map(|c| {
                    (
                        c.cell.clone(),
                        c.icons.iter().map(|(start, _)| *start).collect(),
                    )
                })
                .collect(),
            line_height: style.line_height_in_pixels(window.rem_size()),
            style,
        });
        let measure = row.clone();
        let mut style = gpui::Style::default();
        style.size.width = gpui::relative(1.).into();
        style.min_size.width = px(0.).into();
        let id = window.request_measured_layout(style, move |known, available, window, _| {
            let width = known.width.unwrap_or_else(|| match available.width {
                AvailableSpace::Definite(w) => w,
                _ => window.viewport_size().width,
            });
            size(width, measure.flow(width, window).0)
        });
        (id, row)
    }
    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        row: &mut Rc<Row>,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let (_, columns, stacked) = row.flow(bounds.size.width, window);
        let mut body = div()
            .flex()
            .items_start()
            .w(bounds.size.width)
            .when(stacked, |d| d.flex_col())
            .when(!stacked, |d| d.gap(units(layout::GAP)));
        let numeric = self.table.as_ref().filter(|_| !stacked);
        let numeric = |j: usize| numeric.is_some_and(|t| t.numeric.get(j) == Some(&true));
        let cells = self.columns.take().unwrap().into_iter().zip(columns);
        for (j, (col, (width, pieces))) in cells.enumerate() {
            let mut lines = column().w_full();
            let numeric = numeric(j);
            let start = || {
                div()
                    .flex()
                    .items_center()
                    .when(numeric, |d| d.justify_end())
                    .h(row.line_height)
                    .flex_none()
                    .whitespace_nowrap()
            };
            let mut line = start();
            let mut n = 0;
            for piece in pieces.iter() {
                while n < piece.line {
                    lines = lines.child(line);
                    line = start();
                    n += 1;
                }
                if let Some((_, icon)) = col
                    .icons
                    .iter()
                    .find(|(offset, _)| *offset == piece.range.start)
                {
                    line = line.child(
                        icon.render(true)
                            .mr(units(layout::PAD))
                            .debug_selector(|| format!("reference-mark-{}", piece.range.start)),
                    );
                }
                let text = col.text(piece.range.clone(), row.line_height);
                line = line.child(
                    div()
                        .flex_none()
                        .when(piece.code, |d| {
                            layout::INLINE
                                .apply(mono(d))
                                .debug_selector(|| {
                                    format!(
                                        "inline-{}",
                                        col.cell.source_offset(piece.range.start, false).unwrap()
                                    )
                                })
                                .px(units(layout::PAD))
                                .bg(rgb(WELL))
                                .rounded(units(2.))
                                .text_color(rgb(RESEARCH))
                        })
                        .child(text),
                );
            }
            body = body.child(col.outer.flex_none().w(width).child(lines.child(line)));
        }
        let mut child = body.into_any_element();
        child.prepaint_as_root(
            bounds.origin,
            bounds.size.map(AvailableSpace::Definite),
            window,
            cx,
        );
        child
    }
    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Rc<Row>,
        child: &mut AnyElement,
        window: &mut Window,
        cx: &mut App,
    ) {
        child.paint(window, cx);
    }
}

// GPUI merges overlapping colours in no fixed order, and a pale ink on a match can't be read.
#[test]
fn find_ink_wins_over_syntax_ink() {
    let source = "```rs\nlet a = 1; // note\n```";
    let page = parse(source, false);
    let snippet = (
        syntax::Code::Block("rs".into()),
        "let a = 1; // note\n".to_owned(),
    );
    let mut inks = Inks::default();
    assert_eq!(
        inks.want([(&page[..], None)].into_iter()),
        [snippet.clone()]
    );
    let lines = syntax::read(&snippet.0, &snippet.1).unwrap();
    assert!(inks.learn(vec![(snippet, lines)]));
    inks.paint(&page, None);
    let cell = &page[1].cells[0];
    let at = |text: &str| {
        let start = source.find(text).unwrap();
        start..start + text.len()
    };
    let ink = |marks: &Marks, text: &str| {
        let range = cell.project(&at(text)).unwrap();
        let styles = cell.highlights(marks, Vec::new());
        for (_, style) in &styles {
            let plain = HighlightStyle {
                color: style.color,
                background_color: style.background_color,
                ..Default::default()
            };
            assert_eq!(*style, plain, "only the colour may change");
        }
        let mut found = styles.iter().filter(|(r, _)| r.contains(&range.start));
        let color = found.next().and_then(|(_, style)| style.color);
        assert!(found.next().is_none());
        color
    };
    let colour = |ink: u32| Some(rgb(ink).into());
    let hits = [at("et a"), at("no")];
    let marks = Marks {
        hits: &hits,
        active: Some(&hits[1]),
        selected: at("note"),
        ..Default::default()
    };
    let found: Vec<_> = hits.iter().map(|hit| cell.project(hit).unwrap()).collect();
    for (range, _) in cell.inks(&found, None, false) {
        let clear = |hit: &Range<usize>| range.end <= hit.start || hit.end <= range.start;
        assert!(found.iter().all(clear), "{range:?}");
    }
    assert_eq!(ink(&marks, "let"), colour(CODE_KEYWORD));
    assert_eq!(ink(&marks, "et a"), colour(BRIGHT));
    assert_eq!(ink(&marks, "1"), colour(CODE_CONSTANT));
    assert_eq!(ink(&marks, "//"), colour(CODE_COMMENT));
    assert_eq!(ink(&marks, "no"), colour(ON_BLUE));
    assert_eq!(ink(&marks, "te"), colour(CODE_COMMENT_SELECTED));
    let pointed = Marks {
        pointed: true,
        ..Default::default()
    };
    assert_eq!(ink(&pointed, "let"), None);
}
