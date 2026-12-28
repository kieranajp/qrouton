use super::Panel;
use crate::{
    commands::Intent,
    markdown::{self, Block, Page, Sheet, page_row},
    theme::*,
    ui::Control,
};
use gpui::{Context, Div, Pixels, div, linear_color_stop, linear_gradient, prelude::*, rgb};
use qrouton_rpc::v1::SessionBrief;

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
    pub fn is_empty(&self) -> bool {
        self.blocks.is_empty()
    }
}

impl Panel {
    pub(super) fn brief_content(&self, cx: &Context<Self>) -> Div {
        let brief = &self.summary.brief;
        let generation = self.generation;
        let revision = brief.revision;
        let owner = cx.weak_entity();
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
                        let brief = &mut this.summary.brief;
                        if this.generation == generation
                            && brief.revision == revision
                            && brief.measured != Some(measure)
                        {
                            brief.measured = Some(measure);
                            // GPUI schedules no frame for a notify made during a draw.
                            let panel = cx.entity_id();
                            cx.defer(move |cx| cx.notify(panel));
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
            let sheet = Sheet {
                controls: &self.inputs.controls,
                links: &self.shown.links,
                source: ".qrouton/brief.md",
                copied: self.inputs.copied.as_ref(),
                interactive: brief.interactive(i),
                connected: self.shown.connected,
            };
            let page = Page::Brief(revision);
            content = content.child(page_row(
                &sheet,
                page,
                i,
                block,
                line,
                Default::default(),
                &|cell, _, _| (cell, None),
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
            body = body.child(
                row()
                    .mt(units(8.))
                    .child(self.bind(key, Intent::Preview(revision, expanded))),
            );
        }
        body
    }
}
