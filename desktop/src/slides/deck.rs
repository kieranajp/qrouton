use super::{
    Source,
    html::{self, Block, Tree},
};
use crate::strings::slides as words;
use pulldown_cmark::{Alignment, CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use std::ops::RangeInclusive;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Layout {
    #[default]
    Content,
    Title,
    Statement,
    Alt,
}

impl Layout {
    fn named(name: &str) -> Option<Self> {
        Some(match name {
            "content" => Self::Content,
            "title" => Self::Title,
            "statement" => Self::Statement,
            "alt" => Self::Alt,
            _ => return None,
        })
    }
}

pub struct Slide {
    pub layout: Layout,
    pub title: String,
    /// Each speaker note, as Markdown.
    pub notes: Vec<String>,
    /// Its lines in the document, from 1. A blank slide has the one after its break.
    pub lines: RangeInclusive<usize>,
    pub(crate) blocks: Vec<Block>,
    source: String,
}

impl Slide {
    pub fn note(&self) -> String {
        self.notes.join("\n\n")
    }

    /// The files and diagrams it shows.
    pub fn sources(&self) -> Vec<Source> {
        let mut found = Vec::new();
        html::each(&self.blocks, &mut |block| match block {
            Block::Image { src, .. } => found.push(Source::File(src.clone())),
            Block::Diagram { source, .. } => found.push(Source::Diagram(source.clone())),
            _ => (),
        });
        found
    }
}

/// One parsed version of the file. An edit makes a new one.
pub struct Deck {
    pub title: String,
    pub slides: Vec<Slide>,
}

/// Marp's directives. A name can start with `_` to apply to one slide.
const DIRECTIVES: [&str; 24] = [
    "author",
    "backgroundColor",
    "backgroundImage",
    "backgroundPosition",
    "backgroundRepeat",
    "backgroundSize",
    "class",
    "color",
    "description",
    "footer",
    "header",
    "headingDivider",
    "image",
    "keywords",
    "lang",
    "marp",
    "math",
    "paginate",
    "size",
    "style",
    "theme",
    "title",
    "transition",
    "url",
];

/// The names and values in a comment, or none if any line is speech.
fn directives(comment: &str) -> Option<Vec<(&str, &str)>> {
    comment
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(|line| {
            let (name, value) = line.split_once(':')?;
            let name = name.trim_end();
            DIRECTIVES
                .contains(&name.strip_prefix('_').unwrap_or(name))
                .then_some((name, value.trim()))
        })
        .collect()
}

/// The body and its first line, by the daemon's own rule for frontmatter.
fn body(text: &str) -> (&str, usize) {
    let mut fenced = false;
    let mut at = 0;
    for (i, line) in text.split_inclusive('\n').enumerate() {
        at += line.len();
        match (line.trim(), fenced) {
            ("", false) => (),
            ("---", false) => fenced = true,
            ("---", true) => return (&text[at..], i + 2),
            (_, false) => return (text, 1),
            (_, true) => (),
        }
    }
    if fenced { ("", 1) } else { (text, 1) }
}

#[derive(Default)]
struct Draft {
    tree: Tree,
    layout: Layout,
    notes: Vec<String>,
}

impl Draft {
    fn html(&mut self, html: &str) {
        for comment in self.tree.html(html) {
            let comment = comment.replace("\r\n", "\n");
            let comment = comment.trim();
            if comment.is_empty() {
                continue;
            }
            let Some(found) = directives(comment) else {
                self.notes.push(comment.to_owned());
                continue;
            };
            for (_, value) in found.iter().filter(|(name, _)| *name == "_class") {
                self.layout = value
                    .split(|c: char| c.is_whitespace() || "[],\"'".contains(c))
                    .find_map(Layout::named)
                    .unwrap_or_default();
            }
        }
    }
    /// `first` is the source's first line and `last` the document's last.
    fn finish(&mut self, number: usize, source: &str, first: usize, last: usize) -> Slide {
        let nodes = self.tree.finish();
        let blocks = html::blocks(&nodes);
        let title = html::heading(&nodes)
            .or_else(|| html::first_line(&blocks))
            .unwrap_or_else(|| words::page(number));
        let filled = |line: &&str| !line.trim().is_empty();
        let above = source.lines().take_while(|line| !filled(&line)).count();
        let from = if source.trim().is_empty() {
            first.min(last)
        } else {
            first + above
        };
        Slide {
            layout: std::mem::take(&mut self.layout),
            title,
            notes: std::mem::take(&mut self.notes),
            lines: from..=from + source.trim().lines().count().saturating_sub(1),
            blocks,
            source: source.trim().to_owned(),
        }
    }
}

/// The blocks of a speaker note.
pub(super) fn note(text: &str) -> Vec<Block> {
    let last = text.lines().count().max(1);
    let slides = split(text, 1, last).into_iter();
    slides.flat_map(|slide| slide.blocks).collect()
}

/// Splits Markdown at its top-level breaks. `first` is its first line and `last` the document's
/// last.
fn split(body: &str, first: usize, last: usize) -> Vec<Slide> {
    let starts: Vec<_> = std::iter::once(0)
        .chain(body.match_indices('\n').map(|(i, _)| i + 1))
        .collect();
    let line = |byte: usize| first + starts.partition_point(|s| *s <= byte) - 1;
    let mut slides = Vec::new();
    let mut draft = Draft::default();
    let mut from = 0;
    let mut html: Option<String> = None;
    let mut columns: Vec<Alignment> = Vec::new();
    let mut column = 0;
    let mut head = false;
    // Metadata blocks stay off. With them on, a break followed by text hides
    // everything up to the next break.
    let options = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH;
    for (event, span) in Parser::new_ext(body, options).into_offset_iter() {
        let top = draft.tree.top_level();
        let tree = &mut draft.tree;
        match event {
            Event::Rule if top => {
                let source = &body[from..span.start];
                let slide = draft.finish(slides.len() + 1, source, line(from), last);
                slides.push(slide);
                from = body[span.start..]
                    .find('\n')
                    .map_or(body.len(), |n| span.start + n + 1);
            }
            Event::Rule => (),
            Event::Start(Tag::HtmlBlock) => html = Some(String::new()),
            Event::End(TagEnd::HtmlBlock) => {
                if let Some(html) = html.take() {
                    draft.html(&html);
                }
            }
            Event::Html(part) | Event::InlineHtml(part) => match &mut html {
                Some(html) => html.push_str(&part),
                None => draft.html(&part),
            },
            Event::Start(tag) => match tag {
                Tag::Paragraph => tree.open("p", &[]),
                Tag::Heading { level, .. } => tree.open(&level.to_string(), &[]),
                Tag::BlockQuote(_) => tree.open("blockquote", &[]),
                Tag::CodeBlock(kind) => {
                    let d2 = matches!(&kind, CodeBlockKind::Fenced(info)
                            if info.split_whitespace().next() == Some("d2"));
                    if d2 && top {
                        tree.open("pre", &[("line", &line(span.start).to_string())]);
                    } else {
                        tree.open("pre", &[]);
                    }
                }
                Tag::List(None) => tree.open("ul", &[]),
                Tag::List(Some(n)) => tree.open("ol", &[("start", &n.to_string())]),
                Tag::Item => tree.open("li", &[]),
                Tag::Table(alignments) => {
                    columns = alignments;
                    tree.open("table", &[]);
                }
                Tag::TableHead | Tag::TableRow => {
                    column = 0;
                    head = matches!(tag, Tag::TableHead);
                    tree.open("tr", &[]);
                }
                Tag::TableCell => {
                    let align = match columns.get(column) {
                        Some(Alignment::Right) => "right",
                        Some(Alignment::Center) => "center",
                        _ => "left",
                    };
                    column += 1;
                    tree.open(if head { "th" } else { "td" }, &[("align", align)]);
                }
                Tag::Emphasis => tree.open("em", &[]),
                Tag::Strong => tree.open("strong", &[]),
                Tag::Strikethrough => tree.open("del", &[]),
                Tag::Link { dest_url, .. } => tree.open("a", &[("href", &dest_url)]),
                Tag::Image { dest_url, .. } => tree.open("img", &[("src", &dest_url)]),
                _ => tree.open("div", &[]),
            },
            Event::End(_) => tree.close(),
            Event::Text(text) => tree.text(&text),
            Event::Code(text) => {
                tree.open("code", &[]);
                tree.text(&text);
                tree.close();
            }
            Event::SoftBreak | Event::HardBreak => tree.line_break(),
            _ => (),
        }
    }
    let slide = draft.finish(slides.len() + 1, &body[from..], line(from), last);
    slides.push(slide);
    slides
}

impl Deck {
    pub fn parse(text: &str) -> Self {
        let (body, first) = body(text);
        let slides = split(body, first, text.lines().count().max(1));
        Self {
            title: slides[0].title.clone(),
            slides,
        }
    }

    /// The first line and source of each d2 fence the daemon draws.
    pub fn diagrams(&self) -> Vec<(usize, &str)> {
        let mut found = Vec::new();
        for slide in &self.slides {
            html::each(&slide.blocks, &mut |block| {
                if let Block::Diagram { source, line } = block {
                    found.push((*line, source.as_str()));
                }
            });
        }
        found
    }

    /// Where slide `at` of an older version is now.
    pub fn follow(&self, old: &Self, at: usize) -> usize {
        let (new, old) = (&self.slides, &old.slides);
        let most = new.len().min(old.len());
        let same = |(a, b): &(&Slide, &Slide)| a.source == b.source;
        let start = new.iter().zip(old).take_while(same).count();
        let end = new
            .iter()
            .rev()
            .zip(old.iter().rev())
            .take(most - start)
            .take_while(same)
            .count();
        if at < start {
            return at;
        }
        if at >= old.len() - end {
            return new.len() - (old.len() - at);
        }
        (0..new.len())
            .filter(|&i| new[i].source == old[at].source)
            .min_by_key(|i| i.abs_diff(at))
            .unwrap_or(at.min(new.len() - 1))
    }

    /// The slide that holds a line of the document.
    pub fn slide_at(&self, line: usize) -> usize {
        self.slides
            .partition_point(|slide| *slide.lines.start() <= line)
            .saturating_sub(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn deck(slides: &[&str]) -> Deck {
        Deck::parse(&format!(
            "---\nmarp: true\n---\n\n{}",
            slides.join("\n\n---\n\n")
        ))
    }

    // Catches a separator read as a slide of its own, or a slide lost.
    #[test]
    fn shared_decks_split_into_the_expected_slides() {
        let cases: serde_json::Value = serde_json::from_str(include_str!(
            "../../../internal/markdown/testdata/slide-decks.json"
        ))
        .unwrap();
        for case in cases.as_array().unwrap() {
            let found: Vec<_> = Deck::parse(case["text"].as_str().unwrap())
                .slides
                .iter()
                .map(|slide| {
                    serde_json::json!({
                        "title": slide.title,
                        "notes": slide.notes,
                        "layout": format!("{:?}", slide.layout).to_lowercase(),
                        "line": slide.lines.start(),
                        "to": slide.lines.end(),
                    })
                })
                .collect();
            assert_eq!(serde_json::json!(found), case["slides"], "{}", case["name"]);
        }
    }

    // A wrong slide after a save would lose the presenter's place.
    #[test]
    fn the_current_slide_follows_edits_to_the_deck() {
        let old = deck(&["# A", "# B", "# C", "# D"]);
        for (what, next, at, want) in [
            (
                "inserted before",
                deck(&["# A", "# New", "# B", "# C", "# D"]),
                2,
                3,
            ),
            (
                "inserted after",
                deck(&["# A", "# B", "# C", "# New", "# D"]),
                1,
                1,
            ),
            ("removed before", deck(&["# B", "# C", "# D"]), 2, 1),
            ("removed itself", deck(&["# A", "# B", "# D"]), 2, 2),
            ("reordered", deck(&["# A", "# D", "# B", "# C"]), 3, 1),
            ("edited", deck(&["# A", "# B", "# C, again", "# D"]), 2, 2),
            ("shortened", deck(&["# A"]), 3, 0),
            ("emptied", Deck::parse(""), 3, 0),
        ] {
            assert_eq!(next.follow(&old, at), want, "{what}");
        }
        let old = deck(&["# A", "# Same", "# B", "# Same", "# C"]);
        let next = deck(&["# X", "# Same", "# Y", "# Z", "# Same", "# W"]);
        assert_eq!(next.follow(&old, 1), 1);
        assert_eq!(next.follow(&old, 3), 4);
        let (old, next) = (
            deck(&["# X", "# Same"]),
            deck(&["# Same", "# P", "# Q", "# Same"]),
        );
        assert_eq!(
            next.follow(&old, 1),
            3,
            "a copy nearer than the slide itself"
        );
        let blank = deck(&["", "", "# A"]);
        assert_eq!(deck(&["", "", "", "# A"]).follow(&blank, 2), 3);
    }

    #[test]
    fn a_line_in_the_document_finds_its_slide() {
        let deck = deck(&["# A\n\ntext", "", "# B"]);
        let found: Vec<_> = (1..=20).map(|line| deck.slide_at(line)).collect();
        assert_eq!(found[..7], [0; 7]);
        assert_eq!(*deck.slides[2].lines.start(), 15);
        assert_eq!((found[9], found[10], found[14], found[19]), (1, 1, 2, 2));
    }
}
