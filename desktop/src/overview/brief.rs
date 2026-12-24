use crate::{
    commands::{Copied, Intent, Layer},
    markdown,
    theme::*,
    ui::{Control, Tooltip},
    window::Workbench,
};
use gpui::{
    ClickEvent, Context, Div, FontWeight, HighlightStyle, InteractiveText, MouseButton, Role, div,
    prelude::*, rgb,
};
use pulldown_cmark::{Event, Parser, Tag, TagEnd};
use qrouton_rpc::v1::SessionBrief;
use std::{cell::Cell, collections::HashSet, ops::Range, rc::Rc};

#[derive(Default)]
struct Block {
    text: String,
    level: u8,
    depth: usize,
    marker: Option<String>,
    code: Vec<Range<usize>>,
    emphasis: Vec<(Range<usize>, HighlightStyle)>,
    links: Vec<(Range<usize>, String)>,
}

#[derive(Default)]
pub(crate) struct Brief {
    revision: usize,
    hover: Rc<Cell<Option<usize>>>,
    blocks: Vec<Block>,
}

impl Brief {
    pub fn update(&mut self, brief: Option<&SessionBrief>) {
        self.revision += 1;
        self.hover.set(None);
        self.blocks = brief
            .filter(|b| !b.text.is_empty())
            .map(parse)
            .unwrap_or_default();
    }

    pub fn has_link(&self, url: &str) -> bool {
        self.blocks
            .iter()
            .flat_map(|b| &b.links)
            .any(|(_, target)| target == url)
    }

    pub fn is_empty(&self) -> bool {
        self.blocks.is_empty()
    }
}

fn parse(brief: &SessionBrief) -> Vec<Block> {
    if brief.plain_text {
        return vec![Block {
            text: brief.text.clone(),
            ..Default::default()
        }];
    }
    let mut blocks = Vec::new();
    let mut block = Block::default();
    let mut lists = Vec::new();
    let mut strong = 0usize;
    let mut link = None;
    let mut fenced = false;
    let finish = |block: &mut Block, out: &mut Vec<Block>| {
        let current = std::mem::take(block);
        if !current.text.is_empty() {
            out.push(current);
        }
    };
    for event in Parser::new(&brief.text) {
        let start = block.text.len();
        match event {
            Event::Start(Tag::Heading { level, .. }) => block.level = level as u8,
            Event::Start(Tag::List(number)) => {
                finish(&mut block, &mut blocks);
                lists.push(number);
            }
            Event::End(TagEnd::List(_)) => {
                lists.pop();
            }
            Event::Start(Tag::Item) => {
                block.depth = lists.len();
                block.marker = Some(if let Some(Some(n)) = lists.last_mut() {
                    let marker = format!("{n}.");
                    *n += 1;
                    marker
                } else {
                    "▪".into()
                });
            }
            Event::Start(Tag::Link { dest_url, .. }) => link = Some((start, dest_url.to_string())),
            Event::End(TagEnd::Link) => {
                if let Some((from, url)) = link.take()
                    && from < start
                    && !url.is_empty()
                {
                    block.links.push((from..start, url));
                }
            }
            Event::Start(Tag::CodeBlock(_)) => fenced = true,
            Event::Start(Tag::Strong) => strong += 1,
            Event::End(TagEnd::Strong) => strong -= 1,
            Event::End(
                TagEnd::Heading(_)
                | TagEnd::Paragraph
                | TagEnd::Item
                | TagEnd::CodeBlock
                | TagEnd::HtmlBlock,
            ) => {
                finish(&mut block, &mut blocks);
                fenced = false;
            }
            Event::SoftBreak => block.text.push(' '),
            Event::HardBreak => block.text.push('\n'),
            Event::Text(ref s)
            | Event::InlineHtml(ref s)
            | Event::Html(ref s)
            | Event::Code(ref s) => {
                block.text.push_str(s);
                let range = start..block.text.len();
                if fenced || matches!(event, Event::Code(_)) {
                    block.code.push(range.clone());
                }
                if strong > 0 {
                    block.emphasis.push((
                        range,
                        HighlightStyle {
                            font_weight: Some(FontWeight::SEMIBOLD),
                            ..Default::default()
                        },
                    ));
                }
            }
            _ => {}
        }
    }
    finish(&mut block, &mut blocks);
    blocks
}

impl Workbench {
    pub(super) fn brief_links(&self, mut menu: Div, cx: &Context<Self>) -> Div {
        let mut seen = HashSet::new();
        for block in &self.brief.blocks {
            for (range, url) in &block.links {
                if !seen.insert(url) {
                    continue;
                }
                if seen.len() == 1 {
                    menu = menu.child(menu_caption().px_2().py_1().child("Copy Brief link"));
                }
                let label = format!("{} · {url}", &block.text[range.clone()]);
                menu = menu.child(self.bind_in(
                    Layer::Menu,
                    Control::link(
                        format!("copy-link-{url}"),
                        format!("Copy {label}"),
                        label,
                        None,
                        None,
                    ),
                    Intent::CopyLink(url.clone()),
                    cx,
                ));
            }
        }
        menu
    }

    pub(super) fn brief_content(&self, cx: &Context<Self>) -> Div {
        let mut content = column().ml(units(GROUP_GAP)).mt(units(GAP));
        for (i, block) in self.brief.blocks.iter().enumerate() {
            let item = block.marker.is_some();
            let gap = if i == 0 {
                0.
            } else if block.level > 0 {
                14.
            } else if item || self.brief.blocks[i - 1].level > 0 {
                GAP
            } else {
                MAIN_GAP
            };
            let mut line = BRIEF
                .apply(div())
                .flex()
                .items_start()
                .min_w_0()
                .flex_none()
                .ml(units(block.depth.saturating_sub(1).min(5) as f32 * 16.))
                .mt(units(gap))
                .debug_selector(|| format!("brief-line-{i}"))
                .id(("brief-line", i))
                .aria_label(block.text.clone());
            if block.level > 0 {
                line = line
                    .role(Role::Heading)
                    .aria_level(block.level as usize)
                    .text_color(rgb(BRIGHT))
                    .font_weight(FontWeight::SEMIBOLD)
                    .when(block.level == 1, |d| {
                        d.text_size(units(SUBHEAD.0)).line_height(units(SUBHEAD.1))
                    });
            } else if let Some(marker) = &block.marker {
                line = line.role(Role::ListItem).child(
                    div()
                        .min_w(units(18.))
                        .pr(units(GAP))
                        .flex_none()
                        .text_color(rgb(DIM))
                        .child(marker.clone()),
                );
            } else {
                line = line.role(Role::Paragraph);
            }
            let mut actions = Vec::new();
            let mut tips = Vec::new();
            let mut marks = block.emphasis.clone();
            for (range, url) in &block.links {
                let path = url.split('#').next().unwrap_or_default();
                let path = path.strip_prefix("../").unwrap_or(path);
                let open = self.view.has_document(path);
                let label = if open {
                    actions.push(Intent::Open(path.to_owned()));
                    "Open document"
                } else {
                    actions.push(Intent::CopyLink(url.clone()));
                    if matches!(&self.copied, Some((Copied::Link(address), _)) if address == url) {
                        "Copied"
                    } else {
                        "Copy link address"
                    }
                };
                tips.push((range.clone(), format!("{label} · {url}")));
                marks.push((
                    range.clone(),
                    HighlightStyle {
                        color: Some(rgb(if open { ACCENT_TEXT } else { BRIGHT }).into()),
                        underline: Some(markdown::underline()),
                        ..Default::default()
                    },
                ));
            }
            let text = markdown::inline(
                &block.text,
                &block.code,
                gpui::combine_highlights(marks, []),
            );
            let body = div().flex_1().min_w_0();
            if block.links.is_empty() {
                line = line.child(body.child(text));
            } else {
                let revision = self.brief.revision;
                line = line.aria_description(
                    tips.iter()
                        .map(|(_, url)| url.as_str())
                        .collect::<Vec<_>>()
                        .join(", "),
                );
                // GPUI retains a press by ID across document list changes.
                let mut key = format!("source-links-{revision}-");
                key.extend(actions.iter().map(|action| match action {
                    Intent::Open(_) => 'o',
                    _ => 'c',
                }));
                let layout = text.layout().clone();
                let mut text =
                    InteractiveText::new("source-links", text).tooltip(move |index, _, cx| {
                        let (_, url) = tips.iter().find(|(range, _)| range.contains(&index))?;
                        Some(cx.new(|_| Tooltip(url.clone().into())).into())
                    });
                let mut body = body.id(key);
                if self.layer() == Layer::Workbench {
                    let ranges: Rc<[_]> =
                        block.links.iter().map(|(range, _)| range.clone()).collect();
                    let hover = self.brief.hover.clone();
                    let links = ranges.clone();
                    text = text.on_hover(move |index, _, _, _| {
                        hover.set(
                            index
                                .filter(|n| links.iter().any(|r| r.contains(n)))
                                .map(|_| i),
                        );
                    });
                    let epoch = self.view.epoch;
                    let selection = self.view.selection;
                    body = body
                        .when(self.brief.hover.get() == Some(i), |d| d.cursor_pointer())
                        .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                            if let ClickEvent::Mouse(click) = event
                                && click.up.button == MouseButton::Left
                                && this.layer() == Layer::Workbench
                                && this.brief.revision == revision
                                && !this.brief_closed
                                && this.view.epoch == epoch
                                && this.view.selection == selection
                                && let Ok(start) = layout.index_for_position(click.down.position)
                                && let Ok(end) = layout.index_for_position(click.up.position)
                                && let Some(index) = ranges
                                    .iter()
                                    .position(|r| r.contains(&start) && r.contains(&end))
                            {
                                this.run(actions[index].clone(), window, cx);
                            }
                        }));
                }
                line = line.child(body.child(text));
            }
            content = content.child(line);
        }
        content
    }
}
