use super::{Deck, SlideLayout, Source, layout::Item, media::Media};
use gpui::{Context, Pixels, Window, div, prelude::*};
use std::{collections::HashMap, rc::Rc};

/// One slide drawn without a daemon, from files already read.
pub struct Still {
    pub layout: Rc<SlideLayout>,
    media: Media,
    width: Pixels,
}

impl Still {
    /// `files` are by the path the deck writes, empty if missing, and `diagrams` by their d2 source.
    pub fn new(
        deck: &Deck,
        index: usize,
        width: Pixels,
        files: &HashMap<String, Vec<u8>>,
        diagrams: &HashMap<String, Result<String, String>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let owner = cx.entity_id();
        let mut media = Media::offline(files, diagrams, owner);
        let extent = |source: &Source| media.extent(source);
        let layout = SlideLayout::new(deck, index, &extent, cx.text_system());
        for item in &layout.items {
            if let Item::Picture {
                source: Source::Emoji(cluster, size),
                ..
            } = item
            {
                media.draw_emoji(cluster, *size, owner);
            }
        }
        Self {
            layout: Rc::new(layout),
            media,
            width,
        }
    }
}

impl Render for Still {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let pictures = |source: &Source| self.media.picture(source);
        div().child(self.layout.draw(self.width, &pictures))
    }
}
