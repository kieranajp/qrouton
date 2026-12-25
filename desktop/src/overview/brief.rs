use crate::{
    commands::{Intent, Layer},
    markdown::{self, Block, Page},
    theme::*,
    ui::Control,
    window::Workbench,
};
use gpui::{Context, Div, div, prelude::*};
use qrouton_rpc::v1::SessionBrief;
use std::collections::HashSet;

#[derive(Default)]
pub(crate) struct Brief {
    pub revision: usize,
    pub blocks: Vec<Block>,
}

impl Brief {
    pub fn update(&mut self, brief: Option<&SessionBrief>) {
        self.revision += 1;
        self.blocks = match brief.filter(|b| !b.text.is_empty()) {
            Some(b) if b.plain_text => vec![Block::literal(&b.text, 0)],
            Some(b) => markdown::parse(&b.text, true)
                .into_iter()
                .filter(|b| !b.empty())
                .collect(),
            None => Vec::new(),
        };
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
        for block in self.brief.cells() {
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
            let gap = if i == 0 || block.well && block.copy.is_none() {
                0.
            } else if block.level > 0 {
                14.
            } else {
                GAP
            };
            let line = BRIEF.apply(div()).flex_none().mt(units(gap));
            content = content.child(self.page_row(
                Page::Brief(self.brief.revision),
                i,
                block,
                line,
                Default::default(),
                cx,
            ));
        }
        content
    }
}
