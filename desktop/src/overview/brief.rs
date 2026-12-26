use crate::{
    commands::{Intent, Layer},
    markdown::{self, Block, Page},
    theme::*,
    ui::Control,
    window::Workbench,
};
use gpui::{Context, Div, Pixels, div, linear_color_stop, linear_gradient, prelude::*, rgb};
use qrouton_rpc::v1::SessionBrief;
use std::collections::HashSet;

const PREVIEW: f32 = BRIEF.1 * 8.;
#[derive(Clone, Copy, PartialEq)]
struct Measure {
    width: Pixels,
    scale: Pixels,
    overflow: bool,
    visible: usize,
}

#[derive(Default)]
pub(crate) struct Brief {
    pub revision: usize,
    measured: Option<Measure>,
    pub expanded: bool,
    pub blocks: Vec<Block>,
}

impl Brief {
    pub fn update(&mut self, brief: Option<&SessionBrief>) {
        self.revision += 1;
        self.measured = None;
        self.blocks = match brief.filter(|b| !b.text.is_empty()) {
            Some(b) if b.plain_text => vec![Block::literal(&b.text, 0)],
            Some(b) => markdown::parse(&b.text, true)
                .into_iter()
                .filter(|b| !b.empty())
                .collect(),
            None => Vec::new(),
        };
    }

    pub fn overflowing(&self) -> bool {
        self.measured.is_some_and(|m| m.overflow)
    }
    pub fn interactive(&self, i: usize) -> bool {
        self.expanded || self.measured.is_some_and(|m| !m.overflow || i < m.visible)
    }
    fn cells(&self) -> impl Iterator<Item = &markdown::Cell> {
        self.blocks.iter().flat_map(|b| &b.cells).map(AsRef::as_ref)
    }

    pub fn has_link(&self, url: &str) -> bool {
        self.cells()
            .flat_map(|b| &b.links)
            .any(|(_, target)| target == url)
    }

    pub fn is_empty(&self) -> bool {
        self.blocks.is_empty()
    }
}

impl Workbench {
    pub(super) fn brief_links(&self, mut menu: Div, cx: &Context<Self>) -> Div {
        let mut seen = HashSet::new();
        for block in self.overview.read().brief.cells() {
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

    pub(super) fn brief_content(&self, generation: usize, cx: &mut Context<Self>) -> Div {
        let brief = &self.overview.read().brief;
        let revision = brief.revision;
        let owner = self.overview.view.downgrade();
        let mut content =
            column()
                .w_full()
                .flex_none()
                .on_children_prepainted(move |children, window, cx| {
                    let (Some(first), Some(last)) = (children.first(), children.last()) else {
                        return;
                    };
                    let height = pixels(window, PREVIEW);
                    let measure = Measure {
                        width: first.size.width,
                        scale: window.rem_size(),
                        overflow: last.bottom() - first.top() > height,
                        visible: children
                            .iter()
                            .take_while(|b| b.bottom() - first.top() <= height)
                            .count(),
                    };
                    let _ = owner.update(cx, |this, cx| {
                        let brief = &mut this.model.borrow_mut().brief;
                        if this.generation == generation
                            && brief.revision == revision
                            && brief.measured != Some(measure)
                        {
                            brief.measured = Some(measure);
                            cx.notify();
                        }
                    });
                });
        for (i, block) in brief.blocks.iter().enumerate() {
            let gap = if i == 0 || block.well && block.copy.is_none() {
                0.
            } else if block.level > 0 {
                15.
            } else if brief.blocks[i - 1].level > 0 {
                3.
            } else {
                6.
            };
            let line = BRIEF
                .apply(div())
                .flex_none()
                .mt(units(gap))
                .text_color(rgb(ON_KEY));
            content = content.child(self.page_row(
                Page::Brief(revision),
                i,
                block,
                line,
                Default::default(),
                cx,
            ));
        }
        let expanded = brief.expanded;
        let overflow = brief.overflowing();
        let mut preview = column()
            .w_full()
            .flex_none()
            .when(!expanded, |d| d.max_h(units(PREVIEW)).overflow_hidden())
            .child(content);
        if overflow && !expanded {
            preview = preview.child(
                div()
                    .absolute()
                    .bottom_0()
                    .left_0()
                    .right_0()
                    .h(units(46.))
                    .bg(linear_gradient(
                        180.,
                        linear_color_stop(rgb(PANEL).opacity(0.), 0.),
                        linear_color_stop(rgb(PANEL), 1.),
                    )),
            );
        }
        let mut body = column().ml(units(22.)).mt(units(8.)).child(preview);
        if overflow {
            let key = Control::button(
                "brief-preview",
                if expanded { "Show less" } else { "Show more" },
                crate::ui::Button::Neutral,
            )
            .size(crate::ui::KeySize::Small);
            body = body.child(row().mt(units(8.)).child(self.bind(
                key,
                Intent::Preview(revision, expanded),
                cx,
            )));
        }
        body
    }
}
