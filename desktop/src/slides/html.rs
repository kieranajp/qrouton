use crate::markdown::Cell;
use gpui::{FontStyle, FontWeight, HighlightStyle, StrikethroughStyle, UnderlineStyle, px};
use html5gum::{DefaultEmitter, Token, Tokenizer};

/// Tags that never have content.
const VOID: [&str; 13] = [
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track",
    "wbr",
];
/// Tags whose content is not for reading.
const HIDDEN: [&str; 8] = [
    "script", "style", "template", "title", "head", "link", "meta", "noscript",
];
/// Tags that only a browser can draw.
const FOREIGN: [&str; 6] = ["svg", "iframe", "canvas", "object", "embed", "audio"];
/// Elements nested further give up their contents, since reading the tree recurses.
const DEEPEST: usize = 64;
const BLOCKS: [&str; 41] = [
    "address",
    "article",
    "aside",
    "blockquote",
    "center",
    "dd",
    "details",
    "div",
    "dl",
    "dt",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hr",
    "img",
    "li",
    "main",
    "nav",
    "ol",
    "p",
    "pre",
    "section",
    "summary",
    "table",
    "tbody",
    "td",
    "tfoot",
    "th",
    "thead",
    "tr",
    "ul",
    "video",
];

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum Tone {
    #[default]
    Plain,
    Good,
    Warn,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum Align {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Kind {
    Heading(u8),
    Body,
    Note,
    Caption,
}

#[derive(Default)]
pub(crate) struct Row {
    pub head: bool,
    pub cells: Vec<(Cell, Align)>,
}

/// What a slide holds, in reading order.
pub(crate) enum Block {
    Text(Kind, Cell),
    /// Items, with the first number of an ordered list.
    List(Option<u64>, Vec<Vec<Block>>),
    Table(Vec<Row>),
    Code(String),
    Quote(Vec<Block>),
    /// A d2 fence and the document line it starts on.
    Diagram {
        source: String,
        line: usize,
    },
    Image {
        src: String,
        alt: String,
        framed: bool,
    },
    Video(String),
    /// Columns with their share of the width.
    Columns(Vec<(f32, Vec<Block>)>),
    /// Cards, and whether each is the promoted one.
    Cards(Vec<(bool, Vec<Block>)>),
    Callout(Tone, Vec<Block>),
    /// Something only a browser can draw.
    Foreign,
}

pub(super) enum Node {
    Text(String),
    Element(Element),
}

#[derive(Default)]
pub(super) struct Element {
    pub name: String,
    pub attributes: Vec<(String, String)>,
    pub children: Vec<Node>,
    /// Markdown closes its own elements, so a stray end tag cannot.
    markdown: bool,
}

impl Element {
    fn attribute(&self, name: &str) -> &str {
        self.attributes
            .iter()
            .find(|(key, _)| key == name)
            .map_or("", |(_, value)| value)
    }
    fn has_class(&self, class: &str) -> bool {
        self.attribute("class")
            .split_ascii_whitespace()
            .any(|c| c == class)
    }
    fn hidden(&self) -> bool {
        HIDDEN.contains(&self.name.as_str())
    }
    fn block(&self) -> bool {
        BLOCKS.contains(&self.name.as_str())
            || FOREIGN.contains(&self.name.as_str())
            || self
                .children
                .iter()
                .any(|node| matches!(node, Node::Element(e) if e.block()))
    }
}

/// Builds one tree from Markdown events and the HTML between them.
pub(super) struct Tree(Vec<Element>);

impl Default for Tree {
    fn default() -> Self {
        Self(vec![Element::default()])
    }
}

impl Tree {
    fn top(&mut self) -> &mut Element {
        self.0.last_mut().unwrap()
    }
    fn pop(&mut self) {
        let deep = self.0.len() > DEEPEST;
        let element = self.0.pop().unwrap();
        if deep && !element.hidden() {
            self.top().children.extend(element.children);
        } else if !deep {
            self.top().children.push(Node::Element(element));
        }
    }
    /// Whether no Markdown element is open. An open `<div>` does not count.
    pub fn top_level(&self) -> bool {
        self.0.iter().all(|e| !e.markdown)
    }
    pub fn open(&mut self, name: &str, attributes: &[(&str, &str)]) {
        self.end_paragraph(name);
        self.0.push(Element {
            name: name.into(),
            attributes: attributes
                .iter()
                .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
                .collect(),
            markdown: true,
            ..Default::default()
        });
    }
    /// Closes the innermost Markdown element and any HTML left open in it.
    pub fn close(&mut self) {
        if let Some(at) = self.0.iter().rposition(|e| e.markdown) {
            while self.0.len() > at {
                self.pop();
            }
        }
    }
    pub fn text(&mut self, text: &str) {
        self.top().children.push(Node::Text(text.into()));
    }
    pub fn line_break(&mut self) {
        self.top().children.push(Node::Element(Element {
            name: "br".into(),
            ..Default::default()
        }));
    }
    /// Reads a piece of HTML and returns its comments.
    pub fn html(&mut self, html: &str) -> Vec<String> {
        let mut comments = Vec::new();
        let mut emitter = DefaultEmitter::default();
        emitter.naively_switch_states(true);
        for Ok(token) in Tokenizer::new_with_emitter(html, emitter) {
            let string = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
            match token {
                Token::StartTag(tag) => {
                    let name = string(&tag.name);
                    self.end_paragraph(&name);
                    self.end_sibling(&name);
                    let closed = tag.self_closing || VOID.contains(&name.as_str());
                    self.0.push(Element {
                        attributes: tag
                            .attributes
                            .iter()
                            .map(|(key, value)| (string(key), string(value)))
                            .collect(),
                        name,
                        ..Default::default()
                    });
                    if closed {
                        self.pop();
                    }
                }
                Token::EndTag(tag) => self.end(&string(&tag.name)),
                Token::String(text) => self.text(&string(&text)),
                Token::Comment(text) => comments.push(string(&text)),
                _ => (),
            }
        }
        comments
    }
    fn end(&mut self, name: &str) {
        let html = self.0.iter().skip(1).rposition(|e| e.markdown);
        let from = html.map_or(1, |at| at + 2);
        if let Some(at) = self.0[from..].iter().rposition(|e| e.name == name) {
            while self.0.len() > from + at {
                self.pop();
            }
        }
    }
    /// A block ends the HTML paragraph it starts in, as in a browser.
    fn end_paragraph(&mut self, next: &str) {
        if BLOCKS.contains(&next)
            && !matches!(next, "img" | "video")
            && self.top().name == "p"
            && !self.top().markdown
        {
            self.pop();
        }
    }
    fn end_sibling(&mut self, next: &str) {
        let ends: &[&str] = match next {
            "li" => &["li"],
            "dt" | "dd" => &["dt", "dd"],
            "td" | "th" => &["td", "th"],
            "tr" => &["td", "th", "tr"],
            _ => return,
        };
        while !self.top().markdown && ends.contains(&self.top().name.as_str()) {
            self.pop();
        }
    }
    /// Closes everything and returns what was built.
    pub fn finish(&mut self) -> Vec<Node> {
        while self.0.len() > 1 {
            self.pop();
        }
        std::mem::take(&mut self.top().children)
    }
}

fn collect(nodes: &[Node], text: &mut String) {
    for node in nodes {
        match node {
            Node::Text(value) => text.push_str(value),
            Node::Element(e) if e.name == "br" => text.push('\n'),
            Node::Element(e) if !e.hidden() => collect(&e.children, text),
            Node::Element(_) => (),
        }
    }
}

fn squeezed(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The first heading's text, down to the third level.
pub(super) fn heading(nodes: &[Node]) -> Option<String> {
    nodes.iter().find_map(|node| {
        let Node::Element(e) = node else {
            return None;
        };
        if matches!(e.name.as_str(), "h1" | "h2" | "h3") {
            let mut text = String::new();
            collect(&e.children, &mut text);
            return Some(squeezed(&text)).filter(|t| !t.is_empty());
        }
        heading(&e.children)
    })
}

/// The first line of text in the blocks, leaving out code.
pub(super) fn first_line(blocks: &[Block]) -> Option<String> {
    let line = |cell: &Cell| cell.text.lines().map(squeezed).find(|l| !l.is_empty());
    blocks.iter().find_map(|block| match block {
        Block::Text(_, cell) => line(cell),
        Block::List(_, items) => items.iter().find_map(|item| first_line(item)),
        Block::Table(rows) => rows
            .iter()
            .flat_map(|r| &r.cells)
            .find_map(|(c, _)| line(c)),
        Block::Quote(inner) | Block::Callout(_, inner) => first_line(inner),
        Block::Columns(columns) => columns.iter().find_map(|(_, inner)| first_line(inner)),
        Block::Cards(cards) => cards.iter().find_map(|(_, inner)| first_line(inner)),
        Block::Code(_)
        | Block::Diagram { .. }
        | Block::Image { .. }
        | Block::Video(_)
        | Block::Foreign => None,
    })
}

/// Visits every block, whatever holds it.
pub(super) fn each<'a>(blocks: &'a [Block], visit: &mut dyn FnMut(&'a Block)) {
    for block in blocks {
        visit(block);
        match block {
            Block::List(_, items) => items.iter().for_each(|item| each(item, visit)),
            Block::Quote(inner) | Block::Callout(_, inner) => each(inner, visit),
            Block::Columns(columns) => columns.iter().for_each(|(_, inner)| each(inner, visit)),
            Block::Cards(cards) => cards.iter().for_each(|(_, inner)| each(inner, visit)),
            _ => (),
        }
    }
}

pub(super) fn blocks(nodes: &[Node]) -> Vec<Block> {
    Flow::read(nodes, Flow::default())
}

/// Turns the tree into blocks. Unknown elements give up their contents.
#[derive(Default)]
struct Flow {
    out: Vec<Block>,
    cell: Cell,
    kind: Option<Kind>,
    strong: usize,
    italic: usize,
    struck: usize,
    underlined: usize,
    code: usize,
    link: Option<String>,
    framed: bool,
    /// Keeps everything in one cell, for tables.
    flat: bool,
}

impl Flow {
    fn read(nodes: &[Node], mut flow: Self) -> Vec<Block> {
        flow.walk(nodes);
        flow.flush();
        flow.out
    }
    fn inner(&self, nodes: &[Node]) -> Vec<Block> {
        Self::read(
            nodes,
            Self {
                kind: self.kind,
                strong: self.strong,
                italic: self.italic,
                struck: self.struck,
                underlined: self.underlined,
                link: self.link.clone(),
                framed: self.framed,
                ..Default::default()
            },
        )
    }
    fn walk(&mut self, nodes: &[Node]) {
        for node in nodes {
            match node {
                Node::Text(text) => self.push(text),
                Node::Element(e) => self.element(e),
            }
        }
    }
    fn flush(&mut self) {
        if self.flat {
            if !self.cell.text.is_empty() && !self.cell.text.ends_with('\n') {
                self.cell.push("\n", 0..0);
            }
            return;
        }
        let cell = std::mem::take(&mut self.cell);
        if !cell.text.trim().is_empty() {
            let kind = self.kind.unwrap_or(Kind::Body);
            self.out.push(Block::Text(kind, cell));
        }
    }
    fn push(&mut self, text: &str) {
        let mut value = String::new();
        let mut blank = self.cell.text.is_empty()
            || self.cell.text.ends_with(|c: char| c.is_ascii_whitespace());
        for c in text.chars() {
            if c.is_ascii_whitespace() {
                if !blank {
                    value.push(' ');
                }
                blank = true;
            } else {
                value.push(c);
                blank = false;
            }
        }
        if value.is_empty() {
            return;
        }
        let range = self.cell.push(&value, 0..0);
        if self.code > 0 {
            match self.cell.code.last_mut() {
                Some(last) if last.end == range.start => last.end = range.end,
                _ => self.cell.code.push(range.clone()),
            }
        }
        if self.strong + self.italic + self.struck + self.underlined > 0 {
            self.cell.emphasis.push((
                range.clone(),
                HighlightStyle {
                    font_weight: (self.strong > 0).then_some(FontWeight::SEMIBOLD),
                    font_style: (self.italic > 0).then_some(FontStyle::Italic),
                    strikethrough: (self.struck > 0).then(|| StrikethroughStyle {
                        thickness: px(1.),
                        ..Default::default()
                    }),
                    underline: (self.underlined > 0).then(|| UnderlineStyle {
                        thickness: px(1.),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            ));
        }
        if let Some(url) = self.link.as_ref().filter(|url| !url.is_empty()) {
            match self.cell.links.last_mut() {
                Some((last, target)) if last.end == range.start && target == url => {
                    last.end = range.end
                }
                _ => self.cell.links.push((range, url.clone())),
            }
        }
    }
    /// Reads contents as text of one kind.
    fn part(&mut self, e: &Element, kind: Kind) {
        self.flush();
        let outer = self.kind.replace(kind);
        self.walk(&e.children);
        self.flush();
        self.kind = outer;
    }
    fn stack(&mut self, e: &Element) {
        self.flush();
        self.walk(&e.children);
        self.flush();
    }
    /// Child elements in order. Text between them stands alone.
    fn children(&self, e: &Element) -> Vec<(bool, Vec<Block>)> {
        let mut made = Vec::new();
        for node in &e.children {
            let accent = matches!(node, Node::Element(child) if child.has_class("accent"));
            let blocks = self.inner(std::slice::from_ref(node));
            if !blocks.is_empty() || matches!(node, Node::Element(e) if !e.hidden()) {
                made.push((accent, blocks));
            }
        }
        made
    }
    fn element(&mut self, e: &Element) {
        let name = e.name.as_str();
        if e.hidden() {
            return;
        }
        if FOREIGN.contains(&name) {
            if !self.flat {
                self.flush();
                self.out.push(Block::Foreign);
            }
            return;
        }
        match name {
            "br" => {
                if !self.cell.text.is_empty() {
                    self.cell.push("\n", 0..0);
                }
            }
            "strong" | "b" => self.styled(e, |f| &mut f.strong),
            "em" | "i" | "cite" | "var" | "dfn" => self.styled(e, |f| &mut f.italic),
            "del" | "s" | "strike" => self.styled(e, |f| &mut f.struck),
            "u" | "ins" => self.styled(e, |f| &mut f.underlined),
            "code" | "kbd" | "samp" | "tt" => self.styled(e, |f| &mut f.code),
            "a" => {
                let outer = self.link.replace(e.attribute("href").to_owned());
                if e.block() {
                    self.stack(e);
                } else {
                    self.walk(&e.children);
                }
                self.link = outer;
            }
            "img" | "video" if self.flat => {
                let (_, alt) = image(e);
                self.push(&alt);
            }
            "img" => {
                self.flush();
                let (src, alt) = image(e);
                self.out.push(Block::Image {
                    src,
                    alt,
                    framed: self.framed,
                });
            }
            "video" => {
                self.flush();
                let source = e.children.iter().find_map(|node| match node {
                    Node::Element(e) if e.name == "source" => Some(e.attribute("src")),
                    _ => None,
                });
                let src = Some(e.attribute("src")).filter(|src| !src.is_empty());
                self.out
                    .push(Block::Video(src.or(source).unwrap_or_default().into()));
            }
            _ if self.flat => {
                if e.block() {
                    self.stack(e);
                } else {
                    self.walk(&e.children);
                }
            }
            "h1" => self.part(e, Kind::Heading(1)),
            "h2" => self.part(e, Kind::Heading(2)),
            "h3" => self.part(e, Kind::Heading(3)),
            "h4" | "h5" | "h6" => self.part(e, Kind::Heading(4)),
            "p" if e.has_class("note") => self.part(e, Kind::Note),
            "figcaption" | "caption" => self.part(e, Kind::Caption),
            "figure" => {
                let outer = std::mem::replace(&mut self.framed, e.has_class("shot"));
                self.stack(e);
                self.framed = outer;
            }
            "dt" => {
                self.strong += 1;
                self.stack(e);
                self.strong -= 1;
            }
            "ul" | "ol" => self.list(e),
            "table" => {
                self.flush();
                let mut rows = Vec::new();
                self.rows(e, false, &mut rows);
                if !rows.is_empty() {
                    self.out.push(Block::Table(rows));
                }
            }
            "pre" => {
                self.flush();
                let mut text = String::new();
                collect(&e.children, &mut text);
                let text = text.replace('\r', "");
                let line = e.attribute("line").parse().unwrap_or(0);
                self.out.push(if line > 0 && e.markdown {
                    Block::Diagram { source: text, line }
                } else {
                    let text = text
                        .strip_prefix('\n')
                        .filter(|_| !e.markdown)
                        .unwrap_or(&text);
                    Block::Code(text.trim_end_matches('\n').to_owned())
                });
            }
            "blockquote" => {
                self.flush();
                let inner = self.inner(&e.children);
                if !inner.is_empty() {
                    self.out.push(Block::Quote(inner));
                }
            }
            "hr" => self.flush(),
            _ if e.has_class("cols") => {
                self.flush();
                let columns = self.children(e);
                let weights = match (e.has_class("wide-left"), e.has_class("wide-right")) {
                    (true, false) => [1.9, 1.],
                    (false, true) => [1., 1.9],
                    _ => [1., 1.],
                };
                let even = columns.len() != 2;
                self.out.push(Block::Columns(
                    columns
                        .into_iter()
                        .enumerate()
                        .map(|(i, (_, blocks))| (if even { 1. } else { weights[i] }, blocks))
                        .collect(),
                ));
            }
            _ if e.has_class("cards") => {
                self.flush();
                let cards = self.children(e);
                self.out.push(Block::Cards(cards));
            }
            _ if e.has_class("callout") => {
                self.flush();
                let tone = if e.has_class("good") {
                    Tone::Good
                } else if e.has_class("warn") {
                    Tone::Warn
                } else {
                    Tone::Plain
                };
                let inner = self.inner(&e.children);
                self.out.push(Block::Callout(tone, inner));
            }
            _ if e.block() => self.stack(e),
            _ => self.walk(&e.children),
        }
    }
    fn styled(&mut self, e: &Element, count: impl Fn(&mut Self) -> &mut usize) {
        *count(self) += 1;
        self.walk(&e.children);
        *count(self) -= 1;
    }
    fn list(&mut self, e: &Element) {
        self.flush();
        let first = (e.name == "ol").then(|| e.attribute("start").parse().unwrap_or(1));
        let mut items = Vec::new();
        for node in &e.children {
            match node {
                Node::Element(child) if child.name == "li" => {
                    items.push(self.inner(&child.children))
                }
                _ => {
                    let stray = self.inner(std::slice::from_ref(node));
                    if !stray.is_empty() {
                        items.push(stray);
                    }
                }
            }
        }
        if !items.is_empty() {
            self.out.push(Block::List(first, items));
        }
    }
    fn rows(&mut self, e: &Element, head: bool, rows: &mut Vec<Row>) {
        for node in &e.children {
            let Node::Element(child) = node else {
                continue;
            };
            match child.name.as_str() {
                "tr" => {
                    let mut row = Row {
                        head,
                        ..Default::default()
                    };
                    let mut named = true;
                    for cell in &child.children {
                        let Node::Element(cell) = cell else {
                            continue;
                        };
                        if !matches!(cell.name.as_str(), "td" | "th") {
                            continue;
                        }
                        named &= cell.name == "th";
                        let align = match cell.attribute("align") {
                            "right" => Align::Right,
                            "center" => Align::Center,
                            _ => Align::Left,
                        };
                        let mut flow = Self {
                            flat: true,
                            ..Default::default()
                        };
                        flow.walk(&cell.children);
                        row.cells.push((flow.cell, align));
                    }
                    row.head |= named && rows.is_empty();
                    if !row.cells.is_empty() {
                        rows.push(row);
                    }
                }
                "caption" => self.part(child, Kind::Caption),
                name => self.rows(child, name == "thead", rows),
            }
        }
    }
}

/// An image's path, and its alt text without Marp's size words.
fn image(e: &Element) -> (String, String) {
    let mut alt = String::new();
    collect(&e.children, &mut alt);
    if alt.is_empty() {
        alt = e.attribute("alt").to_owned();
    }
    const WORDS: [&str; 9] = [
        "w",
        "h",
        "width",
        "height",
        "blur",
        "brightness",
        "opacity",
        "left",
        "right",
    ];
    let background = alt.split_whitespace().next() == Some("bg");
    let alt = alt
        .split_whitespace()
        .filter(|word| {
            let (name, sized) = word
                .split_once(':')
                .map_or((*word, false), |(n, _)| (n, true));
            !(sized && WORDS.contains(&name)
                || background
                    && matches!(name, "bg" | "fit" | "cover" | "contain" | "left" | "right"))
        })
        .collect::<Vec<_>>()
        .join(" ");
    (e.attribute("src").to_owned(), alt)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::slides::Deck;

    fn shape(blocks: &[Block]) -> String {
        let list = |parts: Vec<String>| parts.join(" ");
        let text = |cell: &Cell| cell.text.trim_end().replace('\n', "/");
        list(
            blocks
                .iter()
                .map(|block| match block {
                    Block::Text(Kind::Heading(n), cell) => format!("h{n}[{}]", text(cell)),
                    Block::Text(kind, cell) => {
                        format!("{}[{}]", format!("{kind:?}").to_lowercase(), text(cell))
                    }
                    Block::List(first, items) => format!(
                        "{}({})",
                        first.map_or("list".into(), |n| format!("list{n}")),
                        items
                            .iter()
                            .map(|i| shape(i))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                    Block::Table(rows) => list(
                        rows.iter()
                            .map(|row| {
                                format!(
                                    "{}({})",
                                    if row.head { "head" } else { "row" },
                                    row.cells
                                        .iter()
                                        .map(|(c, align)| format!("{}:{align:?}", text(c)))
                                        .collect::<Vec<_>>()
                                        .join(", ")
                                )
                            })
                            .collect(),
                    ),
                    Block::Code(code) => format!("code[{}]", code.replace('\n', "/")),
                    Block::Quote(inner) => format!("quote({})", shape(inner)),
                    Block::Diagram { source, line } => format!("d2@{line}[{}]", source.trim()),
                    Block::Image { src, alt, framed } => {
                        format!("{}[{src}|{alt}]", if *framed { "shot" } else { "image" })
                    }
                    Block::Video(src) => format!("video[{src}]"),
                    Block::Columns(columns) => format!(
                        "cols({})",
                        columns
                            .iter()
                            .map(|(w, b)| format!("{w}: {}", shape(b)))
                            .collect::<Vec<_>>()
                            .join(" | ")
                    ),
                    Block::Cards(cards) => format!(
                        "cards({})",
                        cards
                            .iter()
                            .map(|(hot, b)| format!("{}{}", if *hot { "*" } else { "" }, shape(b)))
                            .collect::<Vec<_>>()
                            .join(" | ")
                    ),
                    Block::Callout(tone, inner) => format!("{tone:?}({})", shape(inner)),
                    Block::Foreign => "foreign".into(),
                })
                .collect(),
        )
    }
    fn read(text: &str) -> String {
        shape(&Deck::parse(text).slides[0].blocks)
    }

    #[test]
    fn components_hold_the_markdown_between_their_tags() {
        for (text, want) in [
            (
                "<div class=\"cols wide-left\"><div>\n\nThe **argument**\n\n- one\n\n</div><div>\n\nAside\n\n</div></div>\n\nAfter",
                "cols(1.9: body[The argument] list(body[one]) | 1: body[Aside]) body[After]",
            ),
            (
                "<div class=\"cards\">\n<div>Research</div>\n<div class=\"accent\"><h3>Plan</h3><p>Now</p></div>\n</div>",
                "cards(body[Research] | *h3[Plan] body[Now])",
            ),
            (
                "<div class=\"callout warn\">Mind this.</div>\n\n<div class=\"callout\">\n\nPlain\n\n</div>",
                "Warn(body[Mind this.]) Plain(body[Plain])",
            ),
            (
                "<figure class=\"shot\">\n<img src=\"a.png\" alt=\"A\">\n<figcaption>Cap</figcaption>\n</figure>\n\n<p class=\"note\">Small</p>",
                "shot[a.png|A] caption[Cap] note[Small]",
            ),
            (
                "<video controls><source src=\"b.mp4\"></video>\n\ntext",
                "video[b.mp4] body[text]",
            ),
        ] {
            assert_eq!(read(text), want);
        }
    }

    // Authors write HTML the theme does not know. Its words must still be read.
    #[test]
    fn unknown_html_keeps_its_words_in_order_and_drops_what_nobody_reads() {
        for (text, want) in [
            (
                "<div class=\"ledger\" style=\"display:grid\"><span>In</span> <b>5</b><section><p>One<p>Two</section></div>",
                "body[In 5] body[One] body[Two]",
            ),
            (
                "<style>.a{color:red}</style>\n\n<script>alert('<b>x</b>')</script>\n\nKept",
                "body[Kept]",
            ),
            (
                "<svg viewBox=\"0 0 1 1\"><text>hidden</text></svg>\n\nKept",
                "foreign body[Kept]",
            ),
            (
                "Press <kbd>Esc</kbd> &amp; <blink>wait</blink><br>here",
                "body[Press Esc & wait/here]",
            ),
            (
                "- item </div> more\n- two",
                "list(body[item more], body[two])",
            ),
            (
                "<table><tr><th>A<th>B<tr><td>1<td>2</table>",
                "head(A:Left, B:Left) row(1:Left, 2:Left)",
            ),
            ("Line one\nline two", "body[Line one/line two]"),
            (&format!("{}deep", "<b>".repeat(50_000)), "body[deep]"),
        ] {
            assert_eq!(read(text), want);
        }
        assert!(read(&format!("{}deep", "> ".repeat(500))).contains("body[deep]"));
    }

    #[test]
    fn markdown_blocks_keep_their_meaning() {
        for (text, want) in [
            (
                "3. a\n4. b\n   - c",
                "list3(body[a], body[b] list(body[c]))",
            ),
            (
                "A | B | C\n--|:-:|--:\n1 | **2** | `a|b`",
                "head(A:Left, B:Center, C:Right) row(1:Left, 2:Center, `a:Right)",
            ),
            ("> quoted\n> again", "quote(body[quoted/again])"),
            (
                "```d2\na -> b\n```\n\n- x\n\n  ```d2\n  c\n  ```",
                "d2@1[a -> b] list(body[x] code[c])",
            ),
            ("```mermaid\ngraph TD\n\n  a\n```", "code[graph TD//  a]"),
            (
                "![bg right:40% A chart](x%20y.png) and ![w:200 Logo](l.svg)",
                "image[x%20y.png|A chart] body[and] image[l.svg|Logo]",
            ),
        ] {
            assert_eq!(read(text), want);
        }
    }
}
