use super::*;
use crate::{
    commands::{Copied, Intent, Layer},
    theme::*,
    ui::{self, Control, Tooltip},
    window::Workbench,
};
use gpui::{
    AnyElement, ClickEvent, Context, Div, InteractiveText, MouseButton, Role, StyledText,
    UnderlineStyle, div, prelude::*, px, rgb,
};

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Page {
    Brief(usize),
    Document(String, String),
}

impl Page {
    pub fn current(&self, w: &Workbench) -> bool {
        match self {
            Self::Brief(n) => !w.brief_closed && w.brief.revision == *n,
            Self::Document(id, hash) => {
                w.visible_document(id) && w.view.documents[id].hash == *hash
            }
        }
    }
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
}

impl Cell {
    fn styled(&self, marks: &Marks, links: Vec<(Range<usize>, HighlightStyle)>) -> StyledText {
        let mut styles = self.emphasis.clone();
        styles.extend(links);
        for range in &self.code {
            styles.push((range.clone(), HighlightStyle::default()));
        }
        if let Some(selected) = self.project(&marks.selected) {
            styles.push((
                selected,
                HighlightStyle {
                    background_color: Some(rgb(SELECTION).into()),
                    ..Default::default()
                },
            ));
        }
        let hits = marks.hits.iter().filter_map(|hit| {
            let (ink, bg) = if Some(hit) == marks.active {
                (ON_BLUE, BLUE)
            } else {
                (BRIGHT, MATCH)
            };
            Some((
                self.project(hit)?,
                HighlightStyle {
                    color: Some(rgb(ink).into()),
                    background_color: Some(rgb(bg).into()),
                    ..Default::default()
                },
            ))
        });
        let runs = gpui::combine_highlights(styles, hits).map(|(range, mut style)| {
            let i = self.code.partition_point(|c| c.end <= range.start);
            if self.code.get(i).is_some_and(|c| c.contains(&range.start)) {
                style.background_color.get_or_insert(rgb(WELL).into());
            }
            (range, style)
        });
        StyledText::new(self.text.clone())
            .with_highlights(runs)
            .with_font_family_overrides(self.code.iter().cloned().map(|r| (r, mono_font().family)))
    }
}

impl Workbench {
    pub(crate) fn page_row(
        &self,
        page: Page,
        i: usize,
        block: &Block,
        line: Div,
        marks: Marks,
        cx: &Context<Self>,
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
        let mut body = div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_start()
            .ml(units(block.depth.saturating_sub(1).min(5) as f32 * 16.));
        if block.level > 0 {
            body = match (brief, block.level) {
                (true, 1) => SUBHEAD.apply(body),
                (false, 1) => heading_text(TITLE.apply(body)),
                (false, 2) => heading_text(DIALOG_TITLE.apply(body)),
                _ => body,
            }
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(BRIGHT));
        }
        if block.quote {
            body = body
                .bg(rgb(SHELL))
                .px(units(16.))
                .py(units(GAP))
                .text_color(rgb(ON_KEY));
        }
        if block.well {
            body = CODE
                .apply(mono(body))
                .bg(rgb(WELL))
                .px(units(12.))
                .min_h(units(CODE.1));
        }
        if block.table_head {
            body = LABEL.apply(body).text_color(rgb(DIM)).pb(units(GAP));
        } else if block.cells.len() > 1 {
            body = body.py(units(GAP)).border_t_1().border_color(rgb(LINE));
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
                    .min_w(units(18.))
                    .pr(units(GAP))
                    .flex_none()
                    .text_color(rgb(DIM))
                    .child(marker.clone()),
            );
        }
        for (j, cell) in block.cells.iter().enumerate() {
            let mut actions = Vec::new();
            let mut tips = Vec::new();
            let mut links = Vec::new();
            for (range, url) in &cell.links {
                let source = match &page {
                    Page::Brief(_) => ".qrouton/brief.md",
                    Page::Document(id, _) => &self.view.documents[id].source,
                };
                let path = listed_link(source, url, |candidate| self.view.has_document(candidate));
                let open = path.is_some();
                let label = if let Some(path) = path {
                    actions.push(Intent::Open(path));
                    "Open document"
                } else {
                    actions.push(Intent::CopyAddress(page.clone(), url.clone()));
                    if matches!(&self.copied, Some((Copied::Link(address), _)) if address == url) {
                        "Copied"
                    } else {
                        "Copy link address"
                    }
                };
                tips.push((range.clone(), format!("{label} · {url}")));
                links.push((
                    range.clone(),
                    HighlightStyle {
                        color: Some(rgb(if open { ACCENT_TEXT } else { BRIGHT }).into()),
                        underline: Some(UnderlineStyle {
                            thickness: px(1.),
                            ..Default::default()
                        }),
                        ..Default::default()
                    },
                ));
            }
            let text = cell.styled(&marks, links);
            let layout = text.layout().clone();
            let column = div()
                .flex_1()
                .min_w_0()
                .when(j + 1 < block.cells.len(), |d| d.pr(units(14.)));
            let selectable = |column| match &page {
                Page::Document(id, _) => self.selectable(column, id, cell, &layout, cx),
                Page::Brief(_) => column,
            };
            if cell.links.is_empty() {
                body = body.child(selectable(column.child(text)));
                continue;
            }
            if !marks.pointed {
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
            let key = format!("source-links-{page:?}-{i}-{j}-{targets:?}");
            let hover = cell.hover.clone();
            let links: Vec<_> = cell.links.iter().map(|(range, _)| range.clone()).collect();
            let text = InteractiveText::new("source-links", text)
                .on_hover(move |index, _, _, _| {
                    hover.set(index.is_some_and(|n| links.iter().any(|r| r.contains(&n))));
                })
                .tooltip(move |index, _, cx| {
                    let (_, url) = tips.iter().find(|(range, _)| range.contains(&index))?;
                    Some(cx.new(|_| Tooltip(url.clone().into())).into())
                });
            let mut column = selectable(column.child(text))
                .id(key)
                .when(cell.hover.get(), |d| d.cursor_pointer());
            if self.layer() == Layer::Workbench {
                let ranges: Vec<_> = cell.links.iter().map(|(range, _)| range.clone()).collect();
                let epoch = self.view.epoch;
                let selection = self.view.selection;
                let page = page.clone();
                column =
                    column.on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                        if let ClickEvent::Mouse(click) = event
                            && click.up.button == MouseButton::Left
                            && this.layer() == Layer::Workbench
                            && page.current(this)
                            && this.view.epoch == epoch
                            && this.view.selection == selection
                            && let Ok(start) = layout.index_for_position(click.down.position)
                            && let Ok(end) = layout.index_for_position(click.up.position)
                            && let Some(index) = ranges
                                .iter()
                                .position(|r| r.contains(&start) && r.contains(&end))
                            && (brief || start == end)
                        {
                            this.run(actions[index].clone(), window, cx);
                        }
                    }));
            }
            body = body.child(column);
        }
        if block.copy.is_some() {
            let copied =
                matches!(&self.copied, Some((Copied::Code(p,n),_)) if p == &page && *n == i);
            body = body.py(units(GAP)).child(
                div().id(format!("code-{page:?}")).child(
                    self.bind_in(
                        Layer::Workbench,
                        Control::feedback(format!("copy-code-{i}"), "Copy", "Copied", copied)
                            .size(ui::KeySize::Small),
                        Intent::CopyCode(page, i),
                        cx,
                    ),
                ),
            );
        }
        line.child(body).into_any_element()
    }
}
